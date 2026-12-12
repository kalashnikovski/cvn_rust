//! The dataset kept whole: the form a miner hashes with.
//!
//! A node that only checks blocks works each item of the dataset out when
//! a hash asks for it, and a hash asks for 16,384 of them, which is nearly
//! all of the third of a second a hash takes. A miner works every item out
//! once for a key, about 2.1 GiB of them, and a hash then reads its items
//! from that table.
//!
//! The table holds exactly what [`Cache::dataset_item`] gives for each
//! number, so a hash worked out over it is the hash the checking engine
//! gives. This is the Go program's `InitDatasetParallel`. The memory the
//! table is kept in may be handed in ([`Memory`]): a miner asks the system
//! for large pages of it, which this engine has no way to ask for itself.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

use crate::cache::Cache;
use crate::made::{CODE_BYTES, Made, RunnableMemory};
use crate::superscalar::Maker;

thread_local! {
    /// The 2 MiB a thread's last hash over a table worked in, kept for its
    /// next: a miner's thread hashes without end, and asking the system
    /// for the memory afresh each time costs more than it seems (Go: a
    /// machine kept for each mining thread).
    static WORKED_IN: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// The memory a thread keeps to hash in.
struct Kept {
    memory: Box<dyn Working>,
    /// Whether the system was asked for it in a large page, whether or not
    /// it gave one. A thread asks once, not at every hash.
    asked_for_large: bool,
    /// Memory the processor may run programs in, if the system gave any.
    made: Option<Made>,
    /// Whether the system was asked for that, whether or not it gave any.
    asked_for_code: bool,
}

/// The 2 MiB a hash works in. Ordinary memory is a `Vec`; a miner may have
/// other memory from the system and hand it in.
pub trait Working {
    /// The bytes, as many as the memory was asked for.
    fn bytes(&mut self) -> &mut [u8];
}

impl Working for Vec<u8> {
    fn bytes(&mut self) -> &mut [u8] {
        self
    }
}

/// Gives memory of so many bytes in large pages, or nothing where the
/// system has none to give.
pub type LargeWorkingMemory = Arc<dyn Fn(usize) -> Option<Box<dyn Working>> + Send + Sync>;

/// How many items a thread takes and works out in one go.
const ITEMS_AT_ONCE: usize = 4096;

/// Memory a table's items are kept in. Ordinary memory is a `Vec`; a
/// miner may have other memory from the system and hand it in.
pub trait Memory: Send + Sync {
    /// The items, as many as the memory was asked for.
    fn items(&self) -> &[[u64; 8]];
    /// The same, to be written.
    fn items_mut(&mut self) -> &mut [[u64; 8]];
}

impl Memory for Vec<[u64; 8]> {
    fn items(&self) -> &[[u64; 8]] {
        self
    }

    fn items_mut(&mut self) -> &mut [[u64; 8]] {
        self
    }
}

/// Every item of the dataset for one key.
pub struct Dataset {
    items: Box<dyn Memory>,
    /// How many items the extra part of the dataset holds.
    extra_items: u64,
    maker: Maker,
    /// Where a thread that hashes over the table asks for the memory it
    /// works in, if it is to ask for a large page.
    large_working_memory: Option<LargeWorkingMemory>,
    /// Where a thread that hashes over the table asks for memory the
    /// processor may run programs in, if it is to ask.
    runnable_memory: Option<RunnableMemory>,
}

/// Works out the items numbered from `first` on, one for each place in
/// `items`, on up to `threads` threads. Each is what
/// [`Cache::dataset_item`] gives for its number.
///
/// A thread works them out with the key's programs as the processor's
/// own code where the cache gives that ([`Cache::item_code`]), which is
/// several times sooner, and eight at a time the plain way where it does
/// not.
pub fn fill(cache: &Cache, first: u64, items: &mut [[u64; 8]], threads: usize) {
    // The threads take the table a stretch at a time, whichever is free
    // taking the next.
    let stretches = Mutex::new(items.chunks_mut(ITEMS_AT_ONCE).enumerate());
    let work = || {
        // Made once for the thread, and tried against the plain programs
        // as it is made.
        let code = cache.item_code();
        let mut numbers = vec![0u64; ITEMS_AT_ONCE];
        loop {
            let taken = stretches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .next();
            let Some((place, stretch)) = taken else {
                return;
            };
            let from = first.wrapping_add((place * ITEMS_AT_ONCE) as u64);
            let numbers = &mut numbers[..stretch.len()];
            for (number, i) in numbers.iter_mut().zip(0u64..) {
                *number = from.wrapping_add(i);
            }
            match &code {
                Some(code) => {
                    for (item, number) in stretch.iter_mut().zip(numbers.iter()) {
                        *item = cache.dataset_item_made(code, *number);
                    }
                }
                None => cache.dataset_items(numbers, stretch),
            }
        }
    };
    std::thread::scope(|scope| {
        // A thread that cannot be started leaves its share to the others,
        // and the thread that asked works with them.
        for _ in 1..threads {
            let _ = std::thread::Builder::new()
                .name("mining table".to_string())
                .spawn_scoped(scope, work);
        }
        work();
    });
}

impl Dataset {
    /// Works the whole dataset out from a key's memory and programs, on up
    /// to `threads` threads. Nothing is returned if the system has no room
    /// for the table.
    pub fn filled_from(cache: &Cache, threads: usize) -> Option<Dataset> {
        let count = usize::try_from(cache.settings().dataset_item_count()).ok()?;
        let mut items: Vec<[u64; 8]> = Vec::new();
        items.try_reserve_exact(count).ok()?;
        items.resize(count, [0u64; 8]);
        Dataset::filled_in(cache, threads, Box::new(items))
    }

    /// The same, in memory that is handed in. Nothing is returned if the
    /// memory is not for exactly as many items as the dataset holds.
    /// Whatever the memory held is written over.
    pub fn filled_in(cache: &Cache, threads: usize, mut items: Box<dyn Memory>) -> Option<Dataset> {
        let count = usize::try_from(cache.settings().dataset_item_count()).ok()?;
        if items.items().len() != count {
            return None;
        }
        fill(cache, 0, items.items_mut(), threads);
        Some(Dataset {
            items,
            extra_items: cache.settings().dataset_extra_items(),
            maker: cache.maker(),
            large_working_memory: None,
            runnable_memory: None,
        })
    }

    /// The same table, whose threads ask `give` for the 2 MiB each works
    /// in before they take ordinary memory (Go: with large pages given for
    /// the dataset, "each thread's working memory is requested in large
    /// pages too").
    pub fn with_large_working_memory(mut self, give: LargeWorkingMemory) -> Dataset {
        self.large_working_memory = Some(give);
        self
    }

    /// The same table, whose threads ask `give` for memory the processor
    /// may run code in, and have it run their programs there as code of its
    /// own (see [`crate::made`]; Go: `RANDOMX_FLAG_JIT`). A thread given
    /// none carries its programs out an instruction at a time.
    pub fn with_runnable_memory(mut self, give: RunnableMemory) -> Dataset {
        self.runnable_memory = Some(give);
        self
    }

    /// A table with only the items of some numbers worked out, and every
    /// other item nought. It is for trying the machine over a table
    /// without the time the whole of one takes: the memory of the items
    /// that are never written is handed out by the system only in name.
    #[cfg(test)]
    pub(crate) fn with_only(cache: &Cache, numbers: &[u64]) -> Dataset {
        let count = usize::try_from(cache.settings().dataset_item_count()).expect("a count");
        let mut items = vec![[0u64; 8]; count];
        for number in numbers {
            items[*number as usize] = cache.dataset_item(*number);
        }
        Dataset {
            items: Box::new(items),
            extra_items: cache.settings().dataset_extra_items(),
            maker: cache.maker(),
            large_working_memory: None,
            runnable_memory: None,
        }
    }

    /// Whose way the programs the items were worked out with were made.
    pub fn maker(&self) -> Maker {
        self.maker
    }

    /// How many items the table holds.
    pub fn len(&self) -> usize {
        self.items.items().len()
    }

    /// Whether the table holds nothing.
    pub fn is_empty(&self) -> bool {
        self.items.items().is_empty()
    }

    pub(crate) fn extra_items(&self) -> u64 {
        self.extra_items
    }

    /// Every item, in the order of their numbers.
    pub(crate) fn items(&self) -> &[[u64; 8]] {
        self.items.items()
    }

    /// The item with this number. A machine asks only for numbers the
    /// table holds.
    pub fn item(&self, number: u64) -> &[u64; 8] {
        &self.items.items()[number as usize]
    }

    /// Tells the processor that the item with this number will be read
    /// soon. An item is 64 bytes among two thousand million, and waiting
    /// for one costs more than running a hundred instructions.
    pub(crate) fn fetch_ahead(&self, number: u64) {
        if let Some(item) = self.items.items().get(number as usize) {
            crate::processor::fetch_ahead(item);
        }
    }

    /// The RandomX hash of some bytes under the table's key: what
    /// [`Cache::hash`] gives, in a small part of the time.
    pub fn hash(&self, input: &[u8]) -> [u8; 32] {
        let mut kept = self.memory_to_work_in();
        let mut machine =
            crate::vm::Vm::over_in(self, kept.memory.bytes()).with_made(kept.made.take());
        let hash = machine.hash(input);
        kept.made = machine.into_made();
        WORKED_IN.with(|keeping| *keeping.borrow_mut() = Some(kept));
        hash
    }

    /// The 2 MiB this thread hashes in, and the memory it has programs run
    /// in: what it kept from its last hash, if that was asked for as this
    /// table asks, and new memory if not.
    /// Memory that is not of the size is not used, whoever gave it.
    fn memory_to_work_in(&self) -> Kept {
        use crate::vm::SCRATCHPAD_SIZE;
        let asked_for_large = self.large_working_memory.is_some();
        let asked_for_code = self.runnable_memory.is_some();
        WORKED_IN
            .with(|keeping| keeping.borrow_mut().take())
            .filter(|kept| {
                kept.asked_for_large == asked_for_large && kept.asked_for_code == asked_for_code
            })
            .unwrap_or_else(|| Kept {
                memory: self
                    .large_working_memory
                    .as_ref()
                    .and_then(|give| give(SCRATCHPAD_SIZE))
                    .and_then(|mut given| (given.bytes().len() == SCRATCHPAD_SIZE).then_some(given))
                    .unwrap_or_else(|| Box::new(vec![0u8; SCRATCHPAD_SIZE])),
                asked_for_large,
                made: self
                    .runnable_memory
                    .as_ref()
                    .and_then(|give| give(CODE_BYTES))
                    .map(Made::in_memory),
                asked_for_code,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    // A table is made only in memory that is for exactly its items: memory
    // for fewer or for more is handed back unused, before anything is
    // worked out.
    /// Memory that counts how often its bytes were asked for.
    struct Counted(Vec<u8>, Arc<Mutex<usize>>);

    impl Working for Counted {
        fn bytes(&mut self) -> &mut [u8] {
            *self.1.lock().expect("a count") += 1;
            &mut self.0
        }
    }

    // Go: with large pages given for the dataset, each thread's working
    // memory is asked for in large pages too. A thread that hashes over
    // such a table asks once for its 2 MiB, hashes in what it is given
    // and keeps it; given nothing, or memory of another size, it takes
    // ordinary memory and does not ask again at every hash. The hash is
    // the same in every case.
    #[test]
    fn a_thread_asks_once_for_the_large_memory_it_hashes_in() {
        use crate::vm::SCRATCHPAD_SIZE;
        let cache = Cache::new(b"a key for working memory", &Settings::cvn()).expect("a cache");
        let input = b"a block".as_slice();
        // The items the hash reads, so that a table of them can be made.
        let (right, read) = crate::vm::hash_and_items_read(&cache, input);
        assert_eq!(right, cache.hash(input));
        type Given = fn(usize, &Arc<Mutex<usize>>) -> Option<Box<dyn Working>>;
        let cases: [(&str, Given, usize); 3] = [
            // Each hash asks the memory for its bytes once, and the giver
            // looks at them once to see their number.
            (
                "given",
                |bytes, used| Some(Box::new(Counted(vec![0xa5; bytes], Arc::clone(used)))),
                3 + 1,
            ),
            ("refused", |_, _| None, 0),
            (
                "of another size",
                |bytes, used| Some(Box::new(Counted(vec![0; bytes - 64], Arc::clone(used)))),
                1,
            ),
        ];
        for (name, give, uses) in cases {
            let (asked, used) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(0)));
            let table = Dataset::with_only(&cache, &read).with_large_working_memory({
                let (asked, used) = (Arc::clone(&asked), Arc::clone(&used));
                Arc::new(move |bytes| {
                    asked.lock().expect("a list").push(bytes);
                    give(bytes, &used)
                })
            });
            // A thread of its own, which has kept nothing yet.
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        for _ in 0..3 {
                            assert_eq!(table.hash(input), right, "{name}");
                        }
                    })
                    .join()
                    .expect("the thread");
            });
            assert_eq!(*asked.lock().expect("a list"), [SCRATCHPAD_SIZE], "{name}");
            assert_eq!(*used.lock().expect("a count"), uses, "{name}");
        }

        // A table that does not ask has its threads ask nobody, and a
        // thread that kept ordinary memory asks when it comes to a table
        // that does.
        let asked = Arc::new(Mutex::new(0));
        let plain = Dataset::with_only(&cache, &read);
        let asking = Dataset::with_only(&cache, &read).with_large_working_memory({
            let asked = Arc::clone(&asked);
            Arc::new(move |_| {
                *asked.lock().expect("a count") += 1;
                None
            })
        });
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    assert_eq!(plain.hash(input), right);
                    assert_eq!(*asked.lock().expect("a count"), 0);
                    assert_eq!(asking.hash(input), right);
                    assert_eq!(asking.hash(input), right);
                    assert_eq!(*asked.lock().expect("a count"), 1);
                })
                .join()
                .expect("the thread");
        });
    }

    // A thread that hashes over a table whose threads have their programs
    // run as the processor's own code asks once for memory to run them
    // in, and has every program of every hash run there; given none, it
    // carries the programs out the plain way and does not ask again. A
    // table that does not ask has its threads ask nobody. The hash is the
    // same in every case.
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    #[test]
    fn a_thread_asks_once_for_the_memory_its_programs_are_run_in() {
        use crate::made::Runnable;
        use crate::made::tried_in;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = Cache::new(b"a key for code memory", &Settings::cvn()).expect("a cache");
        let input = b"a block".as_slice();
        let (right, read) = crate::vm::hash_and_items_read(&cache, input);
        for gives in [true, false] {
            let (asked, held) = (
                Arc::new(Mutex::new(Vec::new())),
                Arc::new(AtomicUsize::new(0)),
            );
            let table = Dataset::with_only(&cache, &read).with_runnable_memory({
                let (asked, held) = (Arc::clone(&asked), Arc::clone(&held));
                Arc::new(move |bytes| {
                    asked.lock().expect("a list").push(bytes);
                    let mut memory = tried_in::Memory::of(bytes)?;
                    memory.held = Arc::clone(&held);
                    gives.then_some(Box::new(memory) as Box<dyn Runnable>)
                })
            });
            let plain = Dataset::with_only(&cache, &read);
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        assert_eq!(plain.hash(input), right);
                        assert!(asked.lock().expect("a list").is_empty());
                        for _ in 0..3 {
                            assert_eq!(table.hash(input), right, "gives: {gives}");
                        }
                    })
                    .join()
                    .expect("the thread");
            });
            assert_eq!(
                *asked.lock().expect("a list"),
                [CODE_BYTES],
                "gives: {gives}"
            );
            // Three hashes of eight programs each.
            let programs = if gives {
                3 * crate::vm::PROGRAM_COUNT
            } else {
                0
            };
            assert_eq!(held.load(Ordering::Relaxed), programs, "gives: {gives}");
        }
    }

    #[test]
    fn a_table_is_not_made_in_memory_of_another_size() {
        let cache = Cache::new(b"a key for the memory", &Settings::cvn()).expect("a cache");
        for count in [0usize, 1, 4096] {
            let memory: Box<dyn Memory> = Box::new(vec![[0u64; 8]; count]);
            assert!(Dataset::filled_in(&cache, 1, memory).is_none(), "{count}");
        }
    }
}
