//! Proofs of work kept, and worked out on several cores ahead of the rules.
//!
//! Every block's proof of work is one RandomX hash. A node downloading the
//! chain would check them one after another on one core. The hashes do not
//! depend on each other, so when a few blocks have arrived their proofs are
//! worked out here first, on as many cores as the node may use, and kept.
//! One core alone has the engine work eight out side by side, which takes
//! about a third of the time, and the chain is free meanwhile.
//! Nothing about how a block is checked changes: the checking that follows
//! runs one block after another, and when it asks for a block's proof it
//! finds the answer ready.
//!
//! What is kept is only ever the RandomX hash of a key and a blob, filed
//! under that key and that blob, and only where it meets what its block
//! asks for. It is not a verdict. If the key guessed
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

/// How many proofs one core alone has the engine work out side by side.
/// Eight together take about a third of the time of eight one after another
/// (`speed` of `cvn-randomx`); several cores are each given four.
pub const PROOFS_SIDE_BY_SIDE_ON_ONE_CORE: usize = 8;

/// How many proofs are worked out together where one core works alone: the
/// first by itself, which makes the memory for the key, and eight twice.
pub const PROOFS_AT_ONCE_ON_ONE_CORE: usize = 1 + 2 * PROOFS_SIDE_BY_SIDE_ON_ONE_CORE;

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

/// The name a hash is kept under: whether the key's programs were made the
/// published way, the key, and the blob, each by itself, so that no proof
/// is ever given for another.
///
/// Go: `string(key)+string(blob)`, run together. The keys and blobs of
/// real blocks are always of the same lengths, so there it comes to the
/// same; a key and a blob of other lengths could find another pair's
/// answer (number 127 in `PARITY.md`).
type Name = (bool, Vec<u8>, Vec<u8>);

#[derive(Default)]
struct Kept {
    /// Way, key and blob -> hash, for repeat checks.
    results: HashMap<Name, [u8; 32]>,
    /// The same, for the blocks being added now: worked out ahead, and
    /// replaced with each group. Nothing when no download is using it.
    prepared: Option<HashMap<Name, [u8; 32]>>,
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

fn name_as(published: bool, key: &[u8], blob: &[u8]) -> Name {
    (published, key.to_vec(), blob.to_vec())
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
    ///
    /// A thread's name can hold no byte of nought, and starting a thread
    /// under one that does is a fault; such bytes are left out of it.
    pub fn with_workers_named(mut self, name: &str) -> Self {
        self.workers_named = Some(name.replace('\0', ""));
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
    /// before they are checked and stored: one go for every core, and on
    /// one core seventeen. Nought where proofs are not worked out ahead at
    /// all.
    ///
    /// Go: nought on one core too. There the chain is then held still
    /// while every proof of an answer is worked out, 512 at the most, and
    /// no page of the node answers meanwhile. With this engine that is
    /// minutes, so one core works them out ahead as several do, with the
    /// chain free (`PORTING.md`, "One core").
    pub fn at_once(&self, network: &Network) -> usize {
        if !network_uses_random_x(network) {
            return 0;
        }
        self.most_together()
    }

    /// How many proofs under one key are worked out in one go.
    fn most_together(&self) -> usize {
        if self.threads < 2 {
            return PROOFS_AT_ONCE_ON_ONE_CORE;
        }
        self.threads.saturating_mul(PROOFS_AT_ONCE_PER_THREAD)
    }

    /// How many proofs a core is given at a time, at the most.
    fn most_to_a_core(&self) -> usize {
        if self.threads < 2 {
            return PROOFS_SIDE_BY_SIDE_ON_ONE_CORE;
        }
        PROOFS_AT_ONCE_PER_THREAD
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
        if batch.len() < 2 || !network_uses_random_x(network) {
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
        let most = self.most_together();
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
        // while another has none. One core alone takes eight at a time.
        let cores = self.threads.max(1);
        let rest = group.len() - 1;
        let each = rest.div_ceil(cores).clamp(1, self.most_to_a_core());
        let threads = cores.min(rest.div_ceil(each));
        let next = AtomicUsize::new(1);
        let done: Mutex<Vec<Option<[u8; 32]>>> = Mutex::new(vec![None; group.len()]);
        done.lock().unwrap_or_else(PoisonError::into_inner)[0] = Some(first);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let on_this_thread = self.threads < 2;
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
                if on_this_thread {
                    // One core starts no thread for it: the work is done
                    // where it was asked for.
                    work();
                    continue;
                }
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
            // An answer that falls short of what its block asks for is not
            // kept. The engine may work several out together by a quicker
            // way than it works one out alone (the Rust engine does, with
            // a key's programs as the processor's own code); the judging
            // that follows then finds no answer for this block and asks
            // for its hash alone, so that only the plain way ever refuses
            // a block for its proof. (Go keeps it: its two ways are one.)
            if work_value(hash) <= wanted.target {
                prepared.insert(name_as(wanted.published, key, &wanted.blob), *hash);
            }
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

    /// The hash of a miner's share, worked out the quick way: with the
    /// key's programs made into the processor's own code where the engine
    /// can ([`RandomX::hash_each`]), or from what is kept. On the project's
    /// pool, of one core, the plain way took 1.4 seconds a share (17
    /// December 2026). Nothing worked out here is kept: an answer kept is
    /// one a block may be judged by, and this one may only let a share in.
    /// Whoever asks refuses nothing on it, and asks [`RandomX::hash`]
    /// before refusing.
    pub fn hash_quickly(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if key.is_empty() || input.is_empty() {
            return None;
        }
        {
            let kept = self.kept();
            let name = name_as(published, key, input);
            if let Some(hash) = kept.results.get(&name) {
                return Some(*hash);
            }
        }
        self.engine.hash_each(published, key, &[input])?.pop()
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
