//! Proofs of work kept, and worked out on several cores ahead of the rules.
//!
//! Every block's proof of work is one RandomX hash. A node downloading the
//! chain would check them one after another on one core. The hashes do not
//! depend on each other, so when a few blocks have arrived their proofs are
//! worked out here first, on as many cores as the node may use, and kept.
//! Nothing about how a block is checked changes: the checking that follows
//! runs one block after another, and when it asks for a block's proof it
//! finds the answer ready.
//!
//! What is kept is only ever the RandomX hash of a key and a blob, filed
//! under that key and that blob. It is not a verdict. If the key guessed
//! here is not the one the checking uses, the answer is simply not found
//! and the proof is worked out the old way.
//!
//! A batch comes from another node and may be rubbish. So nothing is worked
//! out unless the blocks follow this node's newest block and the first of
//! them carries the difficulty the rules require there, and work stops at
//! the first block that does not join on to the one before, does not carry
//! its own identifier, or whose proof falls short of the difficulty the
//! block itself claims.
//!
//! This is the Go program's `proof_ahead.go`, and the two tables of
//! `randomXVerify` in `pow.go`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cvn_core::block::{block_hash, pow_commitment};
use cvn_core::difficulty::{HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS, target_hex};
use cvn_core::hash::decode_hex;
use cvn_core::network::{Network, PowAlgorithm};
use cvn_core::pow::{POW_NONCE_LIMIT, RandomX, pow_blob, work_value};
use cvn_core::wire::Block;
use cvn_store::StoredChain;
use cvn_store::replay::ProofsAhead;

/// How many proofs each core is given in one go.
pub const PROOFS_AT_ONCE_PER_THREAD: usize = 4;

/// How many answers are kept for repeat checks before the table is emptied.
const RESULTS_KEPT: usize = 4096;

/// One proof to work out: the key, the blob, and the target the block's own
/// difficulty sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub key: Vec<u8>,
    pub blob: Vec<u8>,
    pub target: String,
    /// Whether the block's height is one at which the network makes a
    /// key's programs as published RandomX makes them.
    pub published: bool,
}

#[derive(Default)]
struct Kept {
    /// Key and blob -> hash, for repeat checks.
    results: HashMap<Vec<u8>, [u8; 32]>,
    /// The same, for the blocks being added now: worked out ahead, and
    /// replaced with each group. Nothing when no download is using it.
    prepared: Option<HashMap<Vec<u8>, [u8; 32]>>,
}

/// The node's RandomX engine with what it has already worked out.
pub struct Proofs {
    engine: Box<dyn RandomX + Send + Sync>,
    /// How many cores may work on proofs at once: as many as mining may
    /// use.
    threads: usize,
    /// The name given to the threads that work proofs out together, if
    /// they are given one.
    workers_named: Option<String>,
    kept: Mutex<Kept>,
    /// How many proofs the checking found already worked out.
    found_ready: AtomicI64,
    /// How many proofs were worked out ahead, used or not.
    worked_out_ahead: AtomicI64,
}

/// Whether any of a network's blocks are mined with RandomX.
pub fn network_uses_random_x(network: &Network) -> bool {
    network
        .pow_schedule
        .iter()
        .any(|era| era.algorithm == PowAlgorithm::RandomX)
}

fn name_of(key: &[u8], blob: &[u8]) -> Vec<u8> {
    [key, blob].concat()
}

/// The name a hash is kept under: the key and the blob, and a mark after
/// them when the key's programs were made the published way, so that the
/// one is never given for the other.
fn name_as(published: bool, key: &[u8], blob: &[u8]) -> Vec<u8> {
    let mut name = name_of(key, blob);
    if published {
        name.extend_from_slice(b"|published");
    }
    name
}

impl Proofs {
    pub fn new(engine: Box<dyn RandomX + Send + Sync>, threads: usize) -> Self {
        Proofs {
            engine,
            threads,
            workers_named: None,
            kept: Mutex::new(Kept::default()),
            found_ready: AtomicI64::new(0),
            worked_out_ahead: AtomicI64::new(0),
        }
    }

    /// The same, with a name for the threads that work proofs out
    /// together. The program ends on a fault in any thread but a few it
    /// knows by name; the full check of a chain file reports a fault in
    /// itself as its answer, so its threads bear the name of one of those.
    pub fn with_workers_named(mut self, name: &str) -> Self {
        self.workers_named = Some(name.to_string());
        self
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    pub fn found_ready(&self) -> i64 {
        self.found_ready.load(Ordering::SeqCst)
    }

    pub fn worked_out_ahead(&self) -> i64 {
        self.worked_out_ahead.load(Ordering::SeqCst)
    }

    /// How many downloaded blocks have their proofs worked out together
    /// before they are checked and stored: one go for every core. Nought
    /// where proofs are not worked out ahead at all.
    pub fn at_once(&self, network: &Network) -> usize {
        if self.threads < 2 || !network_uses_random_x(network) {
            return 0;
        }
        self.threads * PROOFS_AT_ONCE_PER_THREAD
    }

    /// The proofs to work out for a few blocks that are about to be checked
    /// and added, by the chain as it stands. Nothing unless the blocks
    /// follow the newest block; and the list ends at the first block that
    /// could not be one of this chain. `now` is the clock, in seconds since
    /// 1970.
    ///
    /// None of this needs a proof, and all of it is checked again, with
    /// everything else, when each block itself is checked.
    pub fn wanted(&self, chain: &StoredChain, batch: &[Block], now: i64) -> Option<Vec<Wanted>> {
        let network = chain.network();
        if self.threads < 2 || batch.len() < 2 || !network_uses_random_x(network) {
            return None;
        }
        if !follows_newest_block(chain, &batch[0], now) {
            return None;
        }
        let mut wanted = Vec::new();
        let first = batch[0].height;
        for (i, block) in batch.iter().enumerate() {
            if block.height != first.wrapping_add(i as i64)
                || (i > 0 && block.prev_hash != batch[i - 1].hash)
            {
                break;
            }
            // Every block must carry its own identifier, those before
            // RandomX too: the identifier of a block here may be the key
            // for a later one.
            if block.hash != block_hash(network, block) {
                break;
            }
            if network.pow_algorithm_at(block.height) != PowAlgorithm::RandomX {
                continue;
            }
            if block.difficulty < network.min_difficulty_at(block.height)
                || block.nonce < 0
                || block.nonce >= POW_NONCE_LIMIT
            {
                break;
            }
            // The key is the identifier of an earlier block of the same
            // chain: one of the blocks in this batch, or one this node
            // already holds.
            let key_height = network.pow_key_height(block.height);
            let key_block_hash = if key_height >= first {
                match batch.get((key_height - first) as usize) {
                    Some(key_block) => key_block.hash.clone(),
                    None => break,
                }
            } else {
                chain
                    .block_at(key_height)
                    .map_or_else(String::new, |held| held.hash)
            };
            let Some(key) = decode_hex(&key_block_hash).filter(|key| !key.is_empty()) else {
                break;
            };
            let Some(blob) = u32::try_from(block.nonce)
                .ok()
                .and_then(|nonce| pow_blob(&pow_commitment(network, block), nonce))
            else {
                break;
            };
            wanted.push(Wanted {
                key,
                blob: blob.to_vec(),
                target: target_hex(block.difficulty),
                published: network.randomx_is_published_at(block.height),
            });
        }
        Some(wanted)
    }

    /// Works the proofs out, on several cores, and keeps them for the
    /// checking that follows. It reports how many it prepared. The proofs
    /// under one key are worked out together, one go for every core at
    /// most; and nothing more is worked out after a group in which a proof
    /// fell short of the difficulty its block claims.
    ///
    /// What was prepared for the blocks before these is let go first.
    pub fn work_out(&self, wanted: &[Wanted]) -> usize {
        self.kept().prepared = Some(HashMap::with_capacity(wanted.len()));
        let most = self.threads * PROOFS_AT_ONCE_PER_THREAD;
        let mut prepared = 0;
        let mut from = 0;
        while from < wanted.len() {
            let key = &wanted[from].key;
            let mut to = from;
            while to < wanted.len() && to - from < most.max(1) && &wanted[to].key == key {
                to += 1;
            }
            let group = &wanted[from..to];
            let Some(hashes) = self.together(key, group) else {
                return prepared;
            };
            prepared += group.len();
            let good = group
                .iter()
                .zip(&hashes)
                .all(|(wanted, hash)| work_value(hash) <= wanted.target);
            if !good {
                return prepared;
            }
            from = to;
        }
        prepared
    }

    /// The hashes of several blobs under one key, worked out on up to as
    /// many cores as this node may use, and kept. Nothing if no engine
    /// could be made for the key.
    fn together(&self, key: &[u8], group: &[Wanted]) -> Option<Vec<[u8; 32]>> {
        if key.is_empty() || group.is_empty() {
            return None;
        }
        // The first is worked out before the other cores join in. That
        // makes the memory for the key, once; and where none can be made it
        // is one try that fails, not one for every core.
        let first = self.hash_with_the_engine(group[0].published, key, &group[0].blob)?;
        // How many proofs a core takes at a time. A full group gives every
        // core its four. A shorter one is spread over the cores first: a
        // core works four out side by side in less time than four alone,
        // but in more time than one, so four are not given to one core
        // while another has none.
        let rest = group.len() - 1;
        let each = rest
            .div_ceil(self.threads.max(1))
            .clamp(1, PROOFS_AT_ONCE_PER_THREAD);
        let threads = self.threads.min(rest.div_ceil(each));
        let next = AtomicUsize::new(1);
        let done: Mutex<Vec<Option<[u8; 32]>>> = Mutex::new(vec![None; group.len()]);
        done.lock().unwrap_or_else(PoisonError::into_inner)[0] = Some(first);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let work = || {
                    loop {
                        // A core takes its proofs a few at a time and hands
                        // them to the engine together: an engine works out
                        // several side by side in far less time than one
                        // after another.
                        let from = next.fetch_add(each, Ordering::SeqCst);
                        let Some(taken) = group.get(from..) else {
                            return;
                        };
                        let taken = &taken[..taken.len().min(each)];
                        if taken.is_empty() {
                            return;
                        }
                        // Those made one way go together, and those made
                        // the other way after them.
                        let mut at = 0;
                        for alike in taken.chunk_by(|a, b| a.published == b.published) {
                            let blobs: Vec<&[u8]> =
                                alike.iter().map(|wanted| wanted.blob.as_slice()).collect();
                            // An answer with a hash too few or too many
                            // is no answer: which hash is whose cannot be
                            // known.
                            let hashes = self
                                .engine
                                .hash_each(alike[0].published, key, &blobs)
                                .filter(|hashes| hashes.len() == alike.len());
                            let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
                            for (i, place) in done[from + at..from + at + alike.len()]
                                .iter_mut()
                                .enumerate()
                            {
                                *place = hashes.as_ref().and_then(|hashes| hashes.get(i).copied());
                            }
                            at += alike.len();
                        }
                    }
                };
                match &self.workers_named {
                    // A thread that cannot be started leaves its share to
                    // the others, and to the judging if there are none.
                    Some(name) => {
                        let _ = std::thread::Builder::new()
                            .name(name.clone())
                            .spawn_scoped(scope, work);
                    }
                    None => {
                        scope.spawn(work);
                    }
                }
            }
        });
        let hashes: Vec<[u8; 32]> = done
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .into_iter()
            .collect::<Option<_>>()?;
        self.worked_out_ahead
            .fetch_add(group.len() as i64, Ordering::SeqCst);
        let mut kept = self.kept();
        let prepared = kept.prepared.get_or_insert_with(HashMap::new);
        for (wanted, hash) in group.iter().zip(&hashes) {
            prepared.insert(name_as(wanted.published, key, &wanted.blob), *hash);
        }
        Some(hashes)
    }

    fn hash_with_the_engine(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if published {
            self.engine.hash_published(key, input)
        } else {
            self.engine.hash(key, input)
        }
    }

    /// The hash, from what is kept if it is there. An answer worked out
    /// here is kept for repeat checks; one worked out ahead is counted as
    /// found ready each time it is used.
    fn kept_or_worked_out(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let name = name_as(published, key, input);
        {
            let kept = self.kept();
            if let Some(hash) = kept.results.get(&name) {
                return Some(*hash);
            }
            if let Some(hash) = kept
                .prepared
                .as_ref()
                .and_then(|prepared| prepared.get(&name))
            {
                self.found_ready.fetch_add(1, Ordering::SeqCst);
                return Some(*hash);
            }
        }
        let hash = self.hash_with_the_engine(published, key, input)?;
        let mut kept = self.kept();
        if kept.results.len() > RESULTS_KEPT {
            kept.results.clear();
        }
        kept.results.insert(name, hash);
        Some(hash)
    }

    /// Gives back what a download used: the answers kept for its last
    /// group of blocks.
    pub fn release(&self) {
        self.kept().prepared = None;
    }
}

impl RandomX for Proofs {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.kept_or_worked_out(false, key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.kept_or_worked_out(true, key, input)
    }

    fn makers_agree(&self, key: &[u8]) -> bool {
        self.engine.makers_agree(key)
    }

    /// A miner's hash is handed on and not kept: a miner never asks for
    /// one twice.
    fn mine(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.engine.mine(published, key, input)
    }

    fn mining_mode(&self) -> Option<cvn_core::pow::MiningMode> {
        self.engine.mining_mode()
    }
}

/// The full check of a chain file has its proofs worked out ahead as a
/// download has (`replay.rs` of `cvn-store`).
impl ProofsAhead for Proofs {
    fn at_once(&self, network: &Network) -> usize {
        Proofs::at_once(self, network)
    }

    fn work_out_ahead(&self, chain: &StoredChain, blocks: &[Block], now: i64) {
        if let Some(wanted) = self.wanted(chain, blocks, now) {
            self.work_out(&wanted);
        }
    }
}

/// Whether a block is one the rules could take next: it stands on this
/// node's newest block, is dated as a block there may be, and claims
/// exactly the difficulty required of it.
pub fn follows_newest_block(chain: &StoredChain, block: &Block, now: i64) -> bool {
    let Some(tip) = chain.tip().filter(|tip| !tip.hash.is_empty()) else {
        return false;
    };
    if block.height != tip.height.wrapping_add(1) || block.prev_hash != tip.hash {
        return false;
    }
    if block.timestamp <= tip.timestamp
        || block.timestamp > now.wrapping_add(HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS)
    {
        return false;
    }
    chain.next_difficulty(block.timestamp) == Some(block.difficulty)
}
