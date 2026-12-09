//! What the threads of a miner share: for the key in use, the whole
//! dataset, or where that cannot be had the low-memory form.
//!
//! This is `rxMiner`, `prepareRxMiner`, `newMiningDataset` and
//! `randomXMine` of the Go program's `pow.go`. With the whole dataset a
//! hash takes a small part of the time; the hashes are the same either
//! way, and the same as the checking engine's ([`crate::Verifier`]).
//!
//! Three things are not as in the Go program, and none changes a hash:
//!
//! - Large pages of memory are never asked for, and a thread is not given
//!   a machine of its own to keep.
//! - A table that was made is tried once against the low-memory form
//!   before it is used, and is let go if the two do not give one hash.
//! - The low-memory form's memory is let go once the table stands.

use std::sync::{PoisonError, RwLock};

use crate::Settings;
use crate::cache::Cache;
use crate::dataset::Dataset;
use crate::superscalar::Maker;

/// The free memory mining with the whole dataset needs: the table of
/// 2,080 MB and room to work in (Go: `rxFullMemoryNeededBytes`).
pub const FULL_MEMORY_NEEDED: u64 = 2300 << 20;

/// How a miner is hashing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Over the whole dataset.
    FullMemory,
    /// With each item worked out as it is asked for: many times slower.
    LowMemory,
}

impl Mode {
    /// The mode as the Go program names it.
    pub fn name(self) -> &'static str {
        match self {
            Mode::FullMemory => "full memory",
            Mode::LowMemory => "low memory",
        }
    }
}

/// Whether to make the whole table in ordinary memory, by how much memory
/// is free. A system hands such memory out whether or not the machine
/// has it, and a machine without enough would push the table onto its
/// disk and mine at almost nothing. Where the amount free is not known
/// the table is tried, and `forced` (the setting `CVN_RANDOMX_FULL`) has
/// it tried whatever is free (Go: `enoughMemoryForFullMining`).
pub fn enough_memory_for_full_mining(free: Option<u64>, forced: bool) -> bool {
    match free {
        Some(free) if !forced => free >= FULL_MEMORY_NEEDED,
        _ => true,
    }
}

/// What a miner asks of the machine it runs on.
pub struct Machine {
    /// A setting of the environment by its name, empty when it is not set.
    pub setting: Box<dyn Fn(&str) -> String + Send + Sync>,
    /// How much memory is free for programs to use, where that is known.
    pub free_memory: Box<dyn Fn() -> Option<u64> + Send + Sync>,
    /// How many threads work a table out together.
    pub threads: usize,
    /// Told what the person at the screen should know, a line at a time
    /// (Go: `announceNetworkStatus`).
    pub announce: Box<dyn Fn(&str) + Send + Sync>,
}

/// What is ready for one key.
struct Prepared {
    key: Vec<u8>,
    maker: Maker,
    with: With,
}

enum With {
    Table(Dataset),
    Memory(Cache),
}

impl Prepared {
    fn hash(&self, input: &[u8]) -> [u8; 32] {
        match &self.with {
            With::Table(dataset) => dataset.hash(input),
            With::Memory(cache) => cache.hash(input),
        }
    }

    fn mode(&self) -> Mode {
        match self.with {
            With::Table(_) => Mode::FullMemory,
            With::Memory(_) => Mode::LowMemory,
        }
    }
}

/// The engine the threads of a miner hash with.
pub struct Miner {
    settings: Settings,
    machine: Machine,
    prepared: RwLock<Option<Prepared>>,
}

/// What a table is tried with before it is used.
const TRIED_WITH: &[u8] = b"CVN mining table, tried before it is used";

impl Miner {
    pub fn new(settings: Settings, machine: Machine) -> Self {
        Miner {
            settings,
            machine,
            prepared: RwLock::new(None),
        }
    }

    /// How the miner is hashing, or nothing before its first hash (Go:
    /// `randomXMiningMode`).
    pub fn mode(&self) -> Option<Mode> {
        self.prepared
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(Prepared::mode)
    }

    /// The hash if the engine stands ready for this key, made this way.
    fn hash_if_ready(&self, maker: Maker, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let prepared = self.prepared.read().unwrap_or_else(PoisonError::into_inner);
        prepared
            .as_ref()
            .filter(|prepared| prepared.maker == maker && prepared.key == key)
            .map(|prepared| prepared.hash(input))
    }

    /// The RandomX hash of `input` under `key` with the key's programs
    /// made the way of one maker, the engine being made ready for the key
    /// first if it is not. Nothing is returned for no input, when no
    /// engine could be made, or when another thread had the engine made
    /// ready for another key meanwhile: the caller simply tries again
    /// (Go: `randomXMine`).
    ///
    /// Making ready takes a second for the low-memory form and a good
    /// deal longer for the table, and every thread waits for it.
    pub fn hash_as(&self, maker: Maker, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if input.is_empty() {
            return None;
        }
        if let Some(hash) = self.hash_if_ready(maker, key, input) {
            return Some(hash);
        }
        if !self.prepare(maker, key) {
            return None;
        }
        self.hash_if_ready(maker, key, input)
    }

    /// Makes the engine ready for a key, and says whether it is (Go:
    /// `prepareRxMiner`).
    fn prepare(&self, maker: Maker, key: &[u8]) -> bool {
        let mut prepared = self
            .prepared
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if prepared
            .as_ref()
            .is_some_and(|prepared| prepared.maker == maker && prepared.key == key)
        {
            return true;
        }
        // What was ready for the key before is let go first, so that two
        // tables are never held.
        *prepared = None;
        let Ok(cache) = Cache::made_by(maker, key, &self.settings) else {
            return false;
        };
        let mut with = None;
        if (self.machine.setting)("CVN_RANDOMX_LIGHT").is_empty() {
            let free = (self.machine.free_memory)();
            let forced = !(self.machine.setting)("CVN_RANDOMX_FULL").is_empty();
            if enough_memory_for_full_mining(free, forced) {
                with = Dataset::filled_from(&cache, self.machine.threads)
                    .filter(|dataset| {
                        let agrees = dataset.hash(TRIED_WITH) == cache.hash(TRIED_WITH);
                        if !agrees {
                            (self.machine.announce)("⚙️ [RANDOMX] The full mining table did not give the checking engine's answer and is not used. The miner is using low memory mode, which is many times slower. The node itself is not affected.");
                        }
                        agrees
                    })
                    .map(With::Table);
            } else {
                (self.machine.announce)(&format!(
                    "⚙️ [RANDOMX] This machine has about {} MB of memory free. Full-speed mining needs about {} MB, so the miner is using low memory mode, which is many times slower. The node itself is not affected.",
                    free.unwrap_or(0) >> 20,
                    FULL_MEMORY_NEEDED >> 20
                ));
            }
        }
        let ready = Prepared {
            key: key.to_vec(),
            maker,
            with: with.unwrap_or(With::Memory(cache)),
        };
        (self.machine.announce)(&format!(
            "⚙️ [RANDOMX] Mining engine ready ({} mode).",
            ready.mode().name()
        ));
        *prepared = Some(ready);
        true
    }
}
