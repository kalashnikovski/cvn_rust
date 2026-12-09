//! RandomX, the proof-of-work hash, in the form a node checks blocks with.
//!
//! A node checks with the low-memory form: 256 MiB of memory is made from a
//! key, and each item of the dataset is worked out from it when a hash asks
//! for it. It is slow, a third of a second a hash, and it is all a node
//! needs to check a block. A miner keeps the whole dataset, 2 GiB of
//! prepared memory ([`Dataset`], [`Miner`]), and reads its items from that.
//! Programs turned into machine code, as the fastest miners have them, are
//! not here.
//!
//! It is a port of the engine inside the Go program (`internal/randomx`,
//! itself a copy of `go-randomx` 4.7.0), followed step by step. Nothing in
//! it is `unsafe`, and it asks nothing of the processor beyond ordinary
//! arithmetic, so it gives the same hashes on every machine.
//!
//! A RandomX network is told apart from every other by two settings, the
//! salt its memory is made with and the size of its dataset. Both are in
//! [`Settings`]. With the published values the hashes are RandomX's own;
//! with CVN's they are CVN's.

pub mod aes;
pub mod argon2;
pub mod blake;
pub mod cache;
pub mod dataset;
pub mod float;
pub mod miner;
pub mod superscalar;
pub mod verifier;
pub mod vm;

pub use cache::{Cache, CacheError, makers_agree};
pub use dataset::Dataset;
pub use miner::Miner;
pub use superscalar::Maker;
pub use verifier::Verifier;
pub use vm::Vm;

/// The size of the dataset before the extra part, in bytes.
pub const DATASET_BASE_SIZE: u64 = 2_147_483_648;
/// The size of one item of the dataset, in bytes.
pub const DATASET_ITEM_SIZE: u64 = 64;

/// The two settings that tell one RandomX network from another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The salt the memory is made with (Argon2d).
    pub argon_salt: Vec<u8>,
    /// The size of the dataset beyond its 2 GiB, in bytes. It must divide
    /// by 64.
    pub dataset_extra_size: u64,
}

impl Settings {
    /// CVN's settings. A hash worked out with them differs from the hash
    /// the same input gives on any other RandomX network.
    pub fn cvn() -> Self {
        Settings {
            argon_salt: b"RandomCVN\x01".to_vec(),
            dataset_extra_size: 33_554_368 - 64 * 2026,
        }
    }

    /// RandomX's published settings, for checking this engine against
    /// RandomX's official test values. No CVN network uses them.
    pub fn published() -> Self {
        Settings {
            argon_salt: b"RandomX\x03".to_vec(),
            dataset_extra_size: 33_554_368,
        }
    }

    /// How many items the dataset holds.
    pub fn dataset_item_count(&self) -> u64 {
        (DATASET_BASE_SIZE + self.dataset_extra_size) / DATASET_ITEM_SIZE
    }

    /// How many items the extra part of the dataset holds.
    pub(crate) fn dataset_extra_items(&self) -> u64 {
        self.dataset_extra_size / DATASET_ITEM_SIZE
    }
}
