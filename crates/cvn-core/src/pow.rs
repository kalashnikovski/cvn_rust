//! Proof of work: the key, the mining blob and the check.
//!
//! Whether a block carries enough work is decided by the mining algorithm in
//! force at its height:
//!
//! - SHA-256: the block's identifier itself must be at or below the target.
//! - RandomX: the RandomX hash of the block's mining blob, under the key for
//!   that height, must be at or below the target.
//!
//! The mining blob is 43 bytes: a 1, six noughts, the 32-byte commitment to
//! everything in the block except the nonce, and the nonce as four bytes,
//! lowest first. The RandomX result is read as a number with its last byte
//! the most significant. That layout is what widely used RandomX mining
//! software expects.
//!
//! The RandomX key changes on a fixed schedule: it is the identifier of an
//! earlier block, far enough back that it can no longer be replaced.

use crate::block::pow_commitment;
use crate::difficulty::{hash_meets_difficulty, target_hex};
use crate::hash::{decode_hex, hex_lower, reversed};
use crate::network::{Network, PowAlgorithm};
use crate::wire::Block;

/// The length of the mining blob, in bytes.
pub const POW_BLOB_SIZE: usize = 43;
/// Where the nonce starts in the mining blob.
pub const POW_BLOB_NONCE_OFFSET: usize = 39;
/// A nonce must be below this to fit the mining blob.
pub const POW_NONCE_LIMIT: i64 = 1 << 32;

/// How an engine works out the hashes of a miner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MiningMode {
    /// Over the whole dataset, about 2.1 GiB of it made ready for a key.
    FullMemory,
    /// The same, with the dataset in large pages of memory, which the
    /// processor finds its way about sooner.
    FullMemoryLargePages,
    /// With each item of the dataset worked out as it is asked for, as a
    /// block is checked: many times slower.
    LowMemory,
}

/// Something that can work out RandomX hashes under CVN's settings.
pub trait RandomX {
    /// The RandomX hash of `input` under `key`: 32 bytes in the order
    /// RandomX gives them. Nothing is returned when no engine could be made
    /// for the key (each needs about 256 MB of memory).
    ///
    /// The key's programs are made as the Go program makes them.
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]>;

    /// The same hash with the key's programs made as published RandomX
    /// makes them. For all but about one key in 530,000 the two are the
    /// same hash (number 25 in `PARITY.md`).
    ///
    /// An engine that stands in for RandomX in a test, and makes no
    /// programs at all, need not say this twice. An engine that hands the
    /// work to another must hand this on too.
    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.hash(key, input)
    }

    /// Whether a key's programs are the same made the Go way and made as
    /// published RandomX makes them, so that the two hashes above are one.
    /// A miner of another make works out the published hash alone.
    ///
    /// An engine that stands in for RandomX in a test, and makes no
    /// programs, says they are. An engine that hands the work to another
    /// must hand this on too.
    fn makers_agree(&self, _key: &[u8]) -> bool {
        true
    }

    /// The hashes of several inputs under one key, in their order: for
    /// each, what [`RandomX::hash`] gives, or [`RandomX::hash_published`]
    /// when `published` is set. Nothing if any of them could not be worked
    /// out.
    ///
    /// An engine may work them out together in less time than one after
    /// another; the answers are the same. An engine that hands the work to
    /// another must hand this on too, or the time is not saved.
    fn hash_each(&self, published: bool, key: &[u8], inputs: &[&[u8]]) -> Option<Vec<[u8; 32]>> {
        inputs
            .iter()
            .map(|input| {
                if published {
                    self.hash_published(key, input)
                } else {
                    self.hash(key, input)
                }
            })
            .collect()
    }

    /// The hash of one input by a quicker way than [`RandomX::hash`], or
    /// [`RandomX::hash_published`] when `published` is set, works it out:
    /// the same answer sooner, with more that could go wrong in it. Nothing
    /// where the engine has no quicker way, or none now; it then does no
    /// work, and the plain way is there to be asked. Nobody refuses
    /// anything on this answer, nor places a block on it.
    ///
    /// An engine that hands the work to another must hand this on too, or
    /// the time is not saved.
    fn hash_quick(&self, _published: bool, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        None
    }

    /// The hash a miner tries a nonce with: what [`RandomX::hash`] gives,
    /// or [`RandomX::hash_published`] when `published` is set. An engine
    /// may keep more ready for the key a miner is on than for a key a
    /// block is checked under, and give the same answer in less time (Go:
    /// `randomXMine`). Nothing where the engine is not ready and could not
    /// be made ready; a miner waits and tries again.
    ///
    /// An engine that hands the work to another must hand this on too, or
    /// the time is not saved.
    fn mine(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if published {
            self.hash_published(key, input)
        } else {
            self.hash(key, input)
        }
    }

    /// How the engine is mining, where it mines another way than it
    /// checks and has been asked for a miner's hash (Go:
    /// `randomXMiningMode`).
    fn mining_mode(&self) -> Option<MiningMode> {
        None
    }

    /// Ties the thread that calls it, a miner's worker of this number, to
    /// one processor thread, so that the 2 MiB the worker hashes in stay
    /// in one core's own memory and do not follow the thread about (Go:
    /// `pinMiningThread`). It says whether the thread was tied. An engine
    /// that cannot, or was asked not to, does nothing and says no.
    ///
    /// An engine that hands the work to another must hand this on too.
    fn settle_worker(&self, _worker: usize) -> bool {
        false
    }
}

/// What a node can say of a block's proof of work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProofVerdict {
    /// The block carries the work its difficulty asks for.
    pub valid: bool,
    /// The proof could be worked out at all. A proof that could not be
    /// checked is not a false proof, and is held against nobody.
    pub checked: bool,
}

impl Network {
    /// The RandomX hash of a block's mining blob at a height, with the
    /// key's programs made the way this network makes them there.
    pub fn randomx_hash(
        &self,
        engine: &dyn RandomX,
        height: i64,
        key: &[u8],
        input: &[u8],
    ) -> Option<[u8; 32]> {
        if self.randomx_is_published_at(height) {
            engine.hash_published(key, input)
        } else {
            engine.hash(key, input)
        }
    }

    /// The same hash, for a miner trying a nonce (see [`RandomX::mine`]).
    pub fn randomx_mine(
        &self,
        engine: &dyn RandomX,
        height: i64,
        key: &[u8],
        input: &[u8],
    ) -> Option<[u8; 32]> {
        engine.mine(self.randomx_is_published_at(height), key, input)
    }

    /// The height of the block whose identifier is the RandomX key for
    /// blocks at `height`. The key changes every `key_epoch_blocks`, and the
    /// key block is always more than `key_lag_blocks` behind. The earliest
    /// blocks use the genesis block.
    pub fn pow_key_height(&self, height: i64) -> i64 {
        let epoch = if self.key_epoch_blocks < 1 {
            1920
        } else {
            self.key_epoch_blocks
        };
        if height <= self.key_lag_blocks + 1 {
            return 0;
        }
        (height - self.key_lag_blocks - 1) / epoch * epoch
    }
}

/// The 43 bytes that are hashed with RandomX for a block with this
/// commitment and nonce, or nothing if the commitment is not 32 bytes of hex.
pub fn pow_blob(commitment_hex: &str, nonce: u32) -> Option<[u8; POW_BLOB_SIZE]> {
    let commitment = decode_hex(commitment_hex).filter(|bytes| bytes.len() == 32)?;
    let mut blob = [0u8; POW_BLOB_SIZE];
    blob[0] = 1;
    blob[7..POW_BLOB_NONCE_OFFSET].copy_from_slice(&commitment);
    blob[POW_BLOB_NONCE_OFFSET..].copy_from_slice(&nonce.to_le_bytes());
    Some(blob)
}

/// The number a RandomX result stands for, written as 64 hex digits with the
/// most significant first, so that it can be compared with a target directly.
pub fn work_value(hash: &[u8; 32]) -> String {
    hex_lower(&reversed(hash))
}

/// The target as mining software expects it in a job: the largest
/// acceptable value of the top eight bytes of the work, lowest byte first.
/// It is (2^64 - 1) divided by the difficulty, rounded down; a difficulty
/// below one counts as one.
///
/// This is the short form of the rule. A node judges a block by all 256
/// bits (`target_hex`).
pub fn job_target_hex(difficulty: i64) -> String {
    let difficulty = u64::try_from(difficulty).unwrap_or(0).max(1);
    hex_lower(&(u64::MAX / difficulty).to_le_bytes())
}

/// The work value of an input under a key, as a node checks one. An empty
/// key or an empty input is given no answer at all.
///
/// The key's programs are always made the Go program's way here, whatever
/// the height: this is that program's `randomXVerify`, kept for comparing
/// with it. The rules ask [`checked_work_value_at`], which makes them the
/// way the network makes them at the block's height.
pub fn checked_work_value(engine: &dyn RandomX, key: &[u8], input: &[u8]) -> Option<String> {
    if key.is_empty() || input.is_empty() {
        return None;
    }
    engine.hash(key, input).map(|hash| work_value(&hash))
}

/// The same for a block at a height of a network: with the key's programs
/// made the way the network makes them there.
pub fn checked_work_value_at(
    network: &Network,
    height: i64,
    engine: &dyn RandomX,
    key: &[u8],
    input: &[u8],
) -> Option<String> {
    if key.is_empty() || input.is_empty() {
        return None;
    }
    network
        .randomx_hash(engine, height, key, input)
        .map(|hash| work_value(&hash))
}

/// Judges a block's proof of work under the algorithm in force at its
/// height. `block.hash` must already be known to be the block's own
/// identifier. `key_block_hash` is the identifier of the block that is the
/// RandomX key for this block's height, on the chain the block belongs to.
pub fn judge_proof(
    network: &Network,
    block: &Block,
    difficulty: i64,
    key_block_hash: &str,
    engine: &dyn RandomX,
) -> ProofVerdict {
    let verdict = |valid, checked| ProofVerdict { valid, checked };
    if network.pow_algorithm_at(block.height) != PowAlgorithm::RandomX {
        return verdict(
            hash_meets_difficulty(network, &block.hash, block.height, difficulty),
            true,
        );
    }
    if difficulty < network.min_difficulty_at(block.height)
        || block.nonce < 0
        || block.nonce >= POW_NONCE_LIMIT
    {
        return verdict(false, true);
    }
    let Some(key) = decode_hex(key_block_hash).filter(|key| !key.is_empty()) else {
        return verdict(false, false);
    };
    let Some(blob) = u32::try_from(block.nonce)
        .ok()
        .and_then(|nonce| pow_blob(&pow_commitment(network, block), nonce))
    else {
        return verdict(false, true);
    };
    match checked_work_value_at(network, block.height, engine, &key, &blob) {
        Some(work) => verdict(work <= target_hex(difficulty), true),
        None => verdict(false, false),
    }
}
