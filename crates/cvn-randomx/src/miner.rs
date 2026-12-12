//! What the threads of a miner share: for the key in use, the whole
//! dataset, or where that cannot be had the low-memory form.
//!
//! This is `rxMiner`, `prepareRxMiner`, `newMiningDataset` and
//! `randomXMine` of the Go program's `pow.go`. With the whole dataset a
//! hash takes a small part of the time; the hashes are the same either
//! way, and the same as the checking engine's ([`crate::Verifier`]).
//!
//! Four things are not as in the Go program, and none changes a hash:
//!
//! - A thread is not given a machine of its own to keep: it keeps the
//!   2 MiB it hashes in.
//! - A table that was made is tried once against the low-memory form
//!   before it is used, and is let go if the two do not give one hash.
//! - The low-memory form's memory is let go once the table stands.
//! - Only over the table does the processor run the programs as code of
//!   its own ([`crate::made`]). The low-memory form, which is many times
//!   slower for another reason, carries them out an instruction at a time.

use std::sync::{Arc, PoisonError, RwLock};

use crate::Settings;
use crate::cache::Cache;
use crate::dataset::{Dataset, LargeWorkingMemory, Memory};
use crate::made::{CODE_BYTES, RunnableMemory};
use crate::superscalar::Maker;

/// The free memory mining with the whole dataset needs: the table of
/// 2,080 MB and room to work in (Go: `rxFullMemoryNeededBytes`).
pub const FULL_MEMORY_NEEDED: u64 = 2300 << 20;

/// How a miner is hashing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Over the whole dataset.
    FullMemory,
    /// Over the whole dataset, kept in large pages of memory.
    FullMemoryLargePages,
    /// With each item worked out as it is asked for: many times slower.
    LowMemory,
}

impl Mode {
    /// The mode as the Go program names it.
    pub fn name(self) -> &'static str {
        match self {
            Mode::FullMemory => "full memory",
            Mode::FullMemoryLargePages => "full memory, large pages",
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
    /// Memory in large pages for this many items of a table, where the
    /// system gives it (Go: `LargePageAllocator`). On Windows the account
    /// needs the right "Lock pages in memory"; on Linux large pages must
    /// be set aside.
    pub large_memory: Box<dyn Fn(usize) -> Option<Box<dyn Memory>> + Send + Sync>,
    /// Memory of so many bytes in large pages, for the 2 MiB a thread
    /// hashes in. It is asked for only when the table got large pages
    /// (Go: `largePageAllocator` in `NewVM`).
    pub large_working_memory: LargeWorkingMemory,
    /// Ties the thread that calls it to the processor thread of this
    /// number, and says whether it did (Go: `setCurrentThreadCPU`).
    pub tie_thread: Box<dyn Fn(usize) -> bool + Send + Sync>,
    /// Memory of so many bytes that the processor may run what is written
    /// in, for a thread to have its programs run in as the processor's
    /// own code (Go: the memory of `RANDOMX_FLAG_JIT`).
    pub runnable_memory: RunnableMemory,
}

/// What is ready for one key.
struct Prepared {
    key: Vec<u8>,
    maker: Maker,
    with: With,
}

enum With {
    Table { dataset: Dataset, large_pages: bool },
    Memory(Cache),
}

impl Prepared {
    fn hash(&self, input: &[u8]) -> [u8; 32] {
        match &self.with {
            With::Table { dataset, .. } => dataset.hash(input),
            With::Memory(cache) => cache.hash(input),
        }
    }

    fn mode(&self) -> Mode {
        match self.with {
            With::Table {
                large_pages: true, ..
            } => Mode::FullMemoryLargePages,
            With::Table { .. } => Mode::FullMemory,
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

    /// Ties the thread that calls it, a worker of this number, to a
    /// processor thread of its own, and says whether it did. The setting
    /// `CVN_NO_PINNING` turns it off (Go: `pinMiningThread`).
    pub fn settle_worker(&self, worker: usize) -> bool {
        if !(self.machine.setting)("CVN_NO_PINNING").is_empty() {
            return false;
        }
        (self.machine.tie_thread)(worker % self.machine.threads.max(1))
    }

    /// The table for a key in large pages of memory, where the system
    /// gives them and `CVN_NO_LARGE_PAGES` does not forbid the asking (Go:
    /// the first half of `newMiningDataset`). Such memory is the
    /// machine's own and never its disk, so how much is free is not
    /// looked at first: the system gives it or does not.
    fn table_in_large_pages(&self, cache: &Cache) -> Option<Dataset> {
        if !(self.machine.setting)("CVN_NO_LARGE_PAGES").is_empty() {
            return None;
        }
        let count = usize::try_from(self.settings.dataset_item_count()).ok()?;
        let memory = (self.machine.large_memory)(count)?;
        let table = Dataset::filled_in(cache, self.machine.threads, memory)?;
        Some(table.with_large_working_memory(Arc::clone(&self.machine.large_working_memory)))
    }

    /// The table with its threads having the processor run their programs
    /// as code of its own, where the system gives memory that may be run
    /// and the setting `CVN_NO_JIT` does not forbid the asking (Go:
    /// `RANDOMX_FLAG_JIT`, which a build of the Go program has or has not).
    fn with_programs_made(&self, table: Dataset) -> Dataset {
        if !(self.machine.setting)("CVN_NO_JIT").is_empty() {
            return table;
        }
        // Asked once here, so that a machine that gives none is told of
        // once and not by every thread.
        if (self.machine.runnable_memory)(CODE_BYTES).is_none() {
            (self.machine.announce)(
                "⚙️ [RANDOMX] This machine gave no memory to run mining programs in as its processor's own code, so the miner carries them out an instruction at a time, which is several times slower. The node itself is not affected.",
            );
            return table;
        }
        table.with_runnable_memory(Arc::clone(&self.machine.runnable_memory))
    }

    /// A key's memory as the table is to be filled from it: given the
    /// machine's memory to run, so that the items are worked out with the
    /// key's programs as the processor's own code
    /// ([`crate::made_items`]), unless the setting `CVN_NO_JIT` forbids
    /// the asking.
    fn with_items_made(&self, cache: Cache) -> Cache {
        if !(self.machine.setting)("CVN_NO_JIT").is_empty() {
            return cache;
        }
        cache.with_runnable_memory(Arc::clone(&self.machine.runnable_memory))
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
        // The table is filled with the key's programs as the processor's
        // own code where that can be had. What it is tried against below
        // is a hash worked out the plain way.
        let cache = self.with_items_made(cache);
        let mut with = None;
        if (self.machine.setting)("CVN_RANDOMX_LIGHT").is_empty() {
            let free = (self.machine.free_memory)();
            let forced = !(self.machine.setting)("CVN_RANDOMX_FULL").is_empty();
            let in_large_pages = self.table_in_large_pages(&cache);
            let large_pages = in_large_pages.is_some();
            if large_pages || enough_memory_for_full_mining(free, forced) {
                with = in_large_pages
                    .or_else(|| Dataset::filled_from(&cache, self.machine.threads))
                    .map(|dataset| self.with_programs_made(dataset))
                    .filter(|dataset| {
                        let agrees = dataset.hash(TRIED_WITH) == cache.hash(TRIED_WITH);
                        if !agrees {
                            (self.machine.announce)("⚙️ [RANDOMX] The full mining table did not give the checking engine's answer and is not used. The miner is using low memory mode, which is many times slower. The node itself is not affected.");
                        }
                        agrees
                    })
                    .map(|dataset| With::Table {
                        dataset,
                        large_pages,
                    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made::Runnable;
    use std::sync::Mutex;

    /// Memory that never holds anything, so that nothing is ever run in
    /// it: who asks for memory, and how often, can be told without any.
    struct Refusing;

    // SAFETY: `hold` never says yes, so nothing is promised of `start`.
    #[allow(unsafe_code)]
    unsafe impl Runnable for Refusing {
        fn hold(&mut self, _code: &[u8]) -> bool {
            false
        }

        fn start(&self) -> *const u8 {
            std::ptr::null()
        }
    }

    // The table is filled from a key's memory that was given the machine's
    // memory to run, so that the items are worked out with the code made
    // of the key's programs; with `CVN_NO_JIT` set nobody is asked and
    // there is no code.
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    #[test]
    fn the_table_is_filled_with_the_code_unless_told_not_to() {
        use crate::made::tried_in;
        for (setting, code) in [("", true), ("1", false)] {
            let asked = Arc::new(Mutex::new(0usize));
            let heard = Arc::clone(&asked);
            let miner = Miner::new(
                Settings::cvn(),
                Machine {
                    setting: Box::new(move |name| {
                        if name == "CVN_NO_JIT" {
                            setting.to_string()
                        } else {
                            String::new()
                        }
                    }),
                    free_memory: Box::new(|| Some(0)),
                    threads: 1,
                    announce: Box::new(|_| {}),
                    large_memory: Box::new(|_| None),
                    large_working_memory: Arc::new(|_| None),
                    tie_thread: Box::new(|_| false),
                    runnable_memory: Arc::new(move |bytes| {
                        *heard.lock().expect("a count") += 1;
                        tried_in::Memory::of(bytes)
                            .map(|memory| Box::new(memory) as Box<dyn Runnable>)
                    }),
                },
            );
            let cache = Cache::new(b"a key for the miner", &Settings::cvn()).expect("a cache");
            let cache = miner.with_items_made(cache);
            assert_eq!(cache.item_code().is_some(), code, "{setting:?}");
            assert_eq!(*asked.lock().expect("a count") > 0, code, "{setting:?}");
        }
    }

    // Go: a build with `RANDOMX_FLAG_JIT` has the processor run the
    // programs as code of its own. Here a table's threads ask the machine
    // for memory to run them in, unless the setting `CVN_NO_JIT` forbids
    // it, in which case nobody is asked. A machine that gives none is
    // asked once and the person at the screen is told once; the threads
    // then ask nobody. The hash is the same in every case.
    #[test]
    fn a_tables_threads_ask_for_memory_to_run_programs_in_unless_told_not_to() {
        let cache = Cache::new(b"a key for the miner", &Settings::cvn()).expect("a cache");
        let input = b"a block".as_slice();
        let (right, read) = crate::vm::hash_and_items_read(&cache, input);
        const NONE_GIVEN: &str = "⚙️ [RANDOMX] This machine gave no memory to run mining programs in as its processor's own code, so the miner carries them out an instruction at a time, which is several times slower. The node itself is not affected.";
        // The setting, whether the machine gives memory, how often it is
        // asked (by the miner, then by the thread), and what is announced.
        let cases: [(&str, bool, usize, &[&str]); 4] = [
            ("", true, 2, &[]),
            ("1", true, 0, &[]),
            ("", false, 1, &[NONE_GIVEN]),
            ("1", false, 0, &[]),
        ];
        for (setting, gives, asks, says) in cases {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let announced = Arc::new(Mutex::new(Vec::new()));
            let (heard, told) = (Arc::clone(&asked), Arc::clone(&announced));
            let miner = Miner::new(
                Settings::cvn(),
                Machine {
                    setting: Box::new(move |name| {
                        if name == "CVN_NO_JIT" {
                            setting.to_string()
                        } else {
                            String::new()
                        }
                    }),
                    free_memory: Box::new(|| Some(0)),
                    threads: 1,
                    announce: Box::new(move |line| {
                        told.lock().expect("a list").push(line.to_string());
                    }),
                    large_memory: Box::new(|_| None),
                    large_working_memory: Arc::new(|_| None),
                    tie_thread: Box::new(|_| false),
                    runnable_memory: Arc::new(move |bytes| {
                        heard.lock().expect("a list").push(bytes);
                        gives.then_some(Box::new(Refusing) as Box<dyn Runnable>)
                    }),
                },
            );
            let table = miner.with_programs_made(Dataset::with_only(&cache, &read));
            // A thread of its own, which has kept nothing yet.
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        assert_eq!(table.hash(input), right, "{setting:?}, gives: {gives}");
                        assert_eq!(table.hash(input), right, "{setting:?}, gives: {gives}");
                    })
                    .join()
                    .expect("the thread");
            });
            assert_eq!(
                *asked.lock().expect("a list"),
                vec![CODE_BYTES; asks],
                "{setting:?}, gives: {gives}"
            );
            assert_eq!(
                *announced.lock().expect("a list"),
                says,
                "{setting:?}, gives: {gives}"
            );
        }
    }
}
