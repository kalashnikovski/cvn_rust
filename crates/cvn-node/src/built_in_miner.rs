//! The built-in miner.
//!
//! The miner that is part of this program: one worker for each processor
//! thread it is allowed, each building a block on the newest one and trying
//! nonces until one of them, or somebody else, finds the next block. A
//! worker needs no telling when a block arrives from elsewhere: it looks at
//! the newest block as it goes.
//!
//! This is `miningWorker` of the Go program's `builtin_miner.go`, step for
//! step. What it decides before it tries a nonce is in `miner`.
//!
//! Six things are not as in the Go program, and none changes a block:
//!
//! - A worker's claim is of the block after one newest block, named by its
//!   height and the identifier of the block it stands on, and it is over
//!   once that block is placed or refused. The Go program's claim is of a
//!   height alone and is never lowered, so that when the newest block gives
//!   way to a lower one its workers throw every block they find away until
//!   other nodes carry the chain past the height once claimed (the third
//!   round of outside review, part R12, F-01).
//! - A worker whose block was refused gives back the claim only if it is
//!   still its own. The Go worker lowers the claim whatever it is by then,
//!   and can so take it from a worker that has claimed the block after a
//!   newer one, which a third worker may then claim too (R12, F-02).
//! - A worker can be told to stop. The Go program's workers run until the
//!   program ends.
//! - The RandomX engine is handed in, and asked for a miner's hash
//!   (`RandomX::mine`). The Go program keeps one engine for all workers,
//!   over the whole dataset where the machine has the memory; the engine
//!   of the program `cvn_miner` does the same (`Miner` of `cvn-randomx`).
//!   A block found is checked with the checking engine before it is
//!   stored, as any other block is.
//! - What the Go program prints and writes into its window's list of
//!   events is handed to the caller. The line for the window also names
//!   the speed of mining, which is the window's to add.
//! - A worker whose node cannot read its own chain file waits and looks
//!   again. The Go worker goes on with whatever difficulty it comes to, and
//!   the block it finds is then refused when it is checked.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cvn_core::block::{
    EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash_with_digest, transactions_digest,
};
use cvn_core::difficulty::target_hex;
use cvn_core::economics::TX_MAX_PER_BLOCK;
use cvn_core::hash::decode_hex;
use cvn_core::json::GoList;
use cvn_core::network::PowAlgorithm;
use cvn_core::pow::{RandomX, pow_blob, work_value};
use cvn_core::wire::Block;

use crate::keeper::Keeper;
use crate::miner::{
    MINER_TEMPLATE_LIFE, build_block_contents, miner_block_date, must_wait_for_clock,
};

const GREEN: char = char::from_u32(0x1f7e9).unwrap();
const PARTY: char = char::from_u32(0x1f389).unwrap();

/// How long a worker stands by before it looks again whether it may mine.
pub const STAND_BY: Duration = Duration::from_millis(100);
/// How long a worker waits for its clock, or for the block that gives the
/// RandomX key, before it looks again.
pub const WAIT_FOR_CLOCK: Duration = Duration::from_millis(250);
/// How long a worker waits after the engine could give no hash.
pub const WAIT_FOR_ENGINE: Duration = Duration::from_millis(200);
/// How many nonces a worker tries on one block before it builds another.
pub const NONCES_PER_TEMPLATE: i64 = 100_000;
/// How far apart the nonces of two workers begin.
pub const NONCES_PER_WORKER: i64 = 100_000_000;

/// What the workers of one miner share, and what tells them to stand by.
#[derive(Debug, Default)]
pub struct MinerSwitches {
    /// The miner is being held back (Go: `MiningHoldActive`).
    pub hold: AtomicBool,
    /// How many miners of other makes are connected to the work server
    /// (Go: `externalMinersConnected`). While any is, the workers stand by.
    pub external_miners: AtomicI32,
    /// The separate fast miner is expected to do the mining (Go:
    /// `fastMinerActive`).
    pub fast_miner: AtomicBool,
    /// The hashes tried since they were last counted (Go:
    /// `globalHashCount`).
    pub hashes: AtomicU64,
    /// The height of the block one of the workers claimed last, or of the
    /// stored chain where the miner began (Go: `heightClaimedByMiner`).
    /// Several workers can find a block at the same height within a moment
    /// of each other; only one may store it. The claim is this height with
    /// the block it stands on, which is kept beside it.
    pub claimed: AtomicU64,
    /// The identifier of the block the claimed one stands on, for as long
    /// as a worker is placing it, and nothing when none is. Every change
    /// to the claim is made with this held. Not in the Go program.
    claimed_on: Mutex<String>,
    /// Tells every worker to end. Not in the Go program.
    pub stop: AtomicBool,
    /// How many of the miners connected to the work server are on this
    /// machine. A fast miner the node started is one of them, and a miner
    /// on another machine is not. Not in the Go program, which takes any
    /// miner at all for the fast miner having connected.
    pub own_machine_miners: AtomicI32,
    /// The work server hands out no work now, because the key in use is
    /// one whose programs the network does not make as published RandomX
    /// does, and a miner of another make would work in vain. The workers
    /// here then mine, whoever is connected. Not in the Go program.
    pub outside_work_refused: AtomicBool,
}

impl MinerSwitches {
    /// Whether the mining is left to miners of other makes, and the
    /// workers here stand by: one is connected or the fast miner is
    /// expected, and the work server has work for them.
    pub fn outside_miners_do_the_mining(&self) -> bool {
        !self.outside_work_refused.load(Ordering::SeqCst)
            && (self.external_miners.load(Ordering::SeqCst) > 0
                || self.fast_miner.load(Ordering::SeqCst))
    }

    /// The block the claimed one stands on, held so that the claim can be
    /// looked at and changed by one worker at a time.
    fn claim_held(&self) -> MutexGuard<'_, String> {
        self.claimed_on
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Claims the block after `parent` for one worker, and says whether it
    /// has it. It has not if a block was stored after `parent` or in its
    /// place, which is looked at again with the claim held, or if another
    /// worker holds the claim to a block on `parent`. A claim to a block on
    /// any other parent is given up to this one: that worker's block does
    /// not stand on the newest block, and will not be stored.
    fn claim(&self, keeper: &Keeper, parent: &Block) -> bool {
        let next_height = parent.height.wrapping_add(1);
        let mut claimed_on = self.claim_held();
        let stored_tip = keeper.tip_while_still();
        if stored_tip.height >= next_height
            || (stored_tip.height == parent.height && stored_tip.hash != parent.hash)
        {
            return false;
        }
        if *claimed_on == parent.hash && self.claimed.load(Ordering::SeqCst) == next_height as u64 {
            return false;
        }
        self.claimed.store(next_height as u64, Ordering::SeqCst);
        claimed_on.clone_from(&parent.hash);
        true
    }

    /// Ends the claim to the block after `parent` once it has been stored.
    /// The claim then names the stored block's height, and no block it
    /// stands on, so that a block on `parent` may be claimed again if
    /// `parent` is ever the newest block again.
    fn stored(&self, parent: &Block) {
        let mut claimed_on = self.claim_held();
        let next_height = parent.height.wrapping_add(1) as u64;
        if *claimed_on == parent.hash && self.claimed.load(Ordering::SeqCst) == next_height {
            claimed_on.clear();
        }
    }

    /// Gives the claim to the block after `parent` back, when that block
    /// was not stored, if it is still this worker's own (Go:
    /// `atomic.StoreUint64(&heightClaimedByMiner, uint64(nextIndex-1))`,
    /// whatever the claim is by then). Another worker may have claimed a
    /// block on a newer block meanwhile, and that claim is left as it is.
    fn refused(&self, parent: &Block) {
        let mut claimed_on = self.claim_held();
        let next_height = parent.height.wrapping_add(1) as u64;
        if *claimed_on == parent.hash && self.claimed.load(Ordering::SeqCst) == next_height {
            self.claimed.store(parent.height as u64, Ordering::SeqCst);
            claimed_on.clear();
        }
    }
}

/// What a worker tells the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MinerSaid {
    /// A nonce was found. Printed at once, before the block is checked.
    Mined {
        height: i64,
        worker: i64,
        hash: String,
    },
    /// The block was checked and stored. This goes into the list of events
    /// the miner's window shows.
    Stored { height: i64, hash: String },
}

/// The first sixteen characters of an identifier.
fn short(hash: &str) -> &str {
    hash.get(..16).unwrap_or(hash)
}

impl MinerSaid {
    /// What the Go program prints or lists. For a stored block the caller
    /// gives the time of day (as `15:04:05`) and the speed of mining as its
    /// window writes it; a mined block is printed as it stands, after an
    /// empty line.
    pub fn printed(&self, time_of_day: &str, performance: &str) -> String {
        match self {
            MinerSaid::Mined {
                height,
                worker,
                hash,
            } => format!(
                "\n{GREEN} [SUCCESS] Block #{height} Mined by Worker {worker} | Hash: {}",
                short(hash)
            ),
            MinerSaid::Stored { height, hash } => format!(
                "[{time_of_day}] {PARTY} [SUCCESS] Solved valid block #{height:<3} | Hash: {} | Performance: {performance}",
                short(hash)
            ),
        }
    }
}

/// The RandomX key for blocks at `height`: the identifier of the key block
/// on this node's chain, or nothing if that block is not held (Go:
/// `powKeyFor`).
fn pow_key_for(keeper: &Keeper, height: i64) -> Option<Vec<u8>> {
    let key_block = keeper.hash_at(keeper.network().pow_key_height(height));
    decode_hex(&key_block).filter(|key| !key.is_empty())
}

/// Whether the newest block is still the one a worker is building on.
fn still_on(keeper: &Keeper, parent: &Block) -> bool {
    let tip = keeper.tip_while_still();
    tip.height == parent.height && tip.hash == parent.hash
}

/// One worker. It builds a block on the newest one, tries nonces until one
/// has the work or the newest block changes, and begins again, until it is
/// told to stop.
pub fn mining_worker(
    keeper: &Keeper,
    engine: &dyn RandomX,
    switches: &MinerSwitches,
    miner_address: &str,
    worker_id: i64,
    say: &dyn Fn(MinerSaid),
) {
    let network = keeper.network();
    let clock = &keeper.clock;
    let mut nonce: i64 = worker_id.wrapping_mul(NONCES_PER_WORKER);
    // Whether the worker has been tied to a processor thread of its own.
    // It is, once, when it first comes to mine with RandomX (Go:
    // `pinMiningThread`).
    let mut settled = false;
    while !switches.stop.load(Ordering::SeqCst) {
        if keeper.is_changing()
            || switches.hold.load(Ordering::SeqCst)
            || switches.outside_miners_do_the_mining()
        {
            std::thread::sleep(STAND_BY);
            continue;
        }
        let parent = keeper.tip_while_still();
        let next_height = parent.height.wrapping_add(1);
        // The difficulty a block on this parent would need at a date. A
        // file that cannot be read gives none, and the worker waits.
        let difficulty_at =
            |date: i64| keeper.with_chain(|chain| chain.next_difficulty_after(&parent, date));
        if difficulty_at(parent.timestamp.wrapping_add(1)).is_none() {
            std::thread::sleep(WAIT_FOR_CLOCK);
            continue;
        }
        // Blocks are spaced by proof of work, not by waiting. The newest
        // block read above is the one mined on; it is not read again here.
        let block_date = miner_block_date(parent.timestamp, clock.unix(), |date| {
            difficulty_at(date).unwrap_or(i64::MAX)
        });
        // Other nodes refuse blocks dated too far ahead of their clock. If
        // the newest block is already dated ahead, wait for real time to
        // catch up instead of stacking another block dated ahead on it.
        if must_wait_for_clock(block_date, clock.unix()) {
            std::thread::sleep(WAIT_FOR_CLOCK);
            continue;
        }
        let Some(difficulty) = difficulty_at(block_date) else {
            std::thread::sleep(WAIT_FOR_CLOCK);
            continue;
        };
        let target = target_hex(difficulty);
        let (transfers, fee_units) =
            keeper.transfers_for_block_on(&parent.hash, TX_MAX_PER_BLOCK - 1);
        let vault_units = keeper.with_chain(|chain| chain.vault_units_after(&parent));
        let contents = GoList::from(build_block_contents(
            network,
            next_height,
            miner_address,
            block_date,
            &nonce.to_string(),
            transfers,
            fee_units,
            vault_units,
            None,
        ));
        // The transactions are fixed for this block, so they are digested
        // once.
        let digest = transactions_digest(network, next_height, &contents);
        let uses_randomx = network.pow_algorithm_at(next_height) == PowAlgorithm::RandomX;
        if uses_randomx && !settled {
            settled = true;
            engine.settle_worker(usize::try_from(worker_id).unwrap_or(0));
        }
        // The free text in a block's header is empty in every block but the
        // first. Everything but the nonce is fixed from here on.
        let mut candidate = Block {
            version: 1,
            height: next_height,
            timestamp: block_date,
            transactions: contents,
            prev_hash: parent.hash.clone(),
            hash: String::new(),
            difficulty,
            nonce: 0,
            guard_matrix: String::new(),
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        };
        let mut key = Vec::new();
        let mut commitment = String::new();
        if uses_randomx {
            let Some(known) = pow_key_for(keeper, next_height) else {
                std::thread::sleep(WAIT_FOR_CLOCK);
                continue;
            };
            key = known;
            // The block with its nonce at nought is committed to once;
            // only the nonce changes from one attempt to the next.
            commitment = block_hash_with_digest(&candidate, &digest);
        }
        let template_built = clock.instant();
        for attempt in 0..NONCES_PER_TEMPLATE {
            if switches.stop.load(Ordering::SeqCst) {
                return;
            }
            // A RandomX hash takes milliseconds, so a hundred thousand of
            // them is minutes. The block's date, and the transfers in it,
            // are renewed at least this often.
            if uses_randomx
                && attempt % 64 == 0
                && clock.instant().saturating_duration_since(template_built) > MINER_TEMPLATE_LIFE
            {
                break;
            }
            nonce = nonce.wrapping_add(1);
            switches.hashes.fetch_add(1, Ordering::SeqCst);
            // The block is given up if the newest block moved or was
            // replaced by another at the same height; otherwise the worker
            // would mine on a block that is no longer the newest. Under
            // RandomX this is looked at every few hashes.
            if (!uses_randomx || attempt % 4 == 0) && !still_on(keeper, &parent) {
                break;
            }
            // Under RandomX the nonce is four bytes.
            candidate.nonce = if uses_randomx {
                i64::from(nonce as u32)
            } else {
                nonce
            };
            // Under RandomX the identifier is needed only for a nonce that
            // has the work; under SHA-256 it is the work itself.
            let mut identifier = String::new();
            let solved = if uses_randomx {
                let work = pow_blob(&commitment, candidate.nonce as u32)
                    .and_then(|blob| network.randomx_mine(&*engine, next_height, &key, &blob));
                match work {
                    Some(work) => {
                        let solved = work_value(&work) <= target;
                        if solved {
                            identifier = block_hash_with_digest(&candidate, &digest);
                        }
                        solved
                    }
                    None => {
                        std::thread::sleep(WAIT_FOR_ENGINE);
                        false
                    }
                }
            } else {
                identifier = block_hash_with_digest(&candidate, &digest);
                identifier <= target
            };
            if !solved {
                continue;
            }
            // Each worker claims the block first, and one that finds it
            // claimed, or a block stored after or in place of the one it
            // built on, drops its own. Blocks from other nodes count
            // through the stored chain.
            if !switches.claim(keeper, &parent) {
                break;
            }
            candidate.hash = identifier;
            say(MinerSaid::Mined {
                height: candidate.height,
                worker: worker_id,
                hash: candidate.hash.clone(),
            });
            // The miner's own block is checked exactly as another node's
            // would be before it is stored, and placed the same way, with
            // the chain held still.
            if keeper.place_on_tip(&candidate) {
                switches.stored(&parent);
                say(MinerSaid::Stored {
                    height: candidate.height,
                    hash: candidate.hash.clone(),
                });
            } else {
                // The block was not stored: give the claim back.
                switches.refused(&parent);
            }
            break;
        }
    }
}

/// How many processor threads mining may use: all of them, unless
/// `--threads` asks for fewer and at least one (Go: `miningThreads`).
/// `all` is how many the machine has.
pub fn mining_threads(args: &[String], all: usize) -> usize {
    let all = all.max(1);
    let asked = crate::anchor_wait::argument_value(args, "--threads");
    match atoi_as_go(&asked) {
        Some(asked) if asked >= 1 && (asked as u128) < all as u128 => asked as usize,
        _ => all,
    }
}

/// A whole number as Go's `strconv.Atoi` reads one: digits with at most
/// one sign before them, and nothing that does not fit 64 bits.
pub(crate) fn atoi_as_go(text: &str) -> Option<i64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}
