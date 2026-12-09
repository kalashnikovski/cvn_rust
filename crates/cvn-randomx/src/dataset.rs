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
//! gives. This is the Go program's `InitDatasetParallel`, without the
//! large pages it asks the system for.

use std::cell::RefCell;
use std::sync::{Mutex, PoisonError};

use crate::cache::Cache;
use crate::superscalar::Maker;

thread_local! {
    /// The 2 MiB a thread's last hash over a table worked in, kept for its
    /// next: a miner's thread hashes without end, and asking the system
    /// for the memory afresh each time costs more than it seems (Go: a
    /// machine kept for each mining thread).
    static WORKED_IN: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// How many items a thread takes and works out in one go.
const ITEMS_AT_ONCE: usize = 4096;

/// Every item of the dataset for one key.
pub struct Dataset {
    items: Vec<[u64; 8]>,
    /// How many items the extra part of the dataset holds.
    extra_items: u64,
    maker: Maker,
}

/// Works out the items numbered from `first` on, one for each place in
/// `items`, on up to `threads` threads. Each is what
/// [`Cache::dataset_item`] gives for its number.
pub fn fill(cache: &Cache, first: u64, items: &mut [[u64; 8]], threads: usize) {
    // The threads take the table a stretch at a time, whichever is free
    // taking the next.
    let stretches = Mutex::new(items.chunks_mut(ITEMS_AT_ONCE).enumerate());
    let work = || {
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
            cache.dataset_items(numbers, stretch);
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
        fill(cache, 0, &mut items, threads);
        Some(Dataset {
            items,
            extra_items: cache.settings().dataset_extra_items(),
            maker: cache.maker(),
        })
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
            items,
            extra_items: cache.settings().dataset_extra_items(),
            maker: cache.maker(),
        }
    }

    /// Whose way the programs the items were worked out with were made.
    pub fn maker(&self) -> Maker {
        self.maker
    }

    /// How many items the table holds.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the table holds nothing.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn extra_items(&self) -> u64 {
        self.extra_items
    }

    /// The item with this number. A machine asks only for numbers the
    /// table holds.
    pub fn item(&self, number: u64) -> &[u64; 8] {
        &self.items[number as usize]
    }

    /// The RandomX hash of some bytes under the table's key: what
    /// [`Cache::hash`] gives, in a small part of the time.
    pub fn hash(&self, input: &[u8]) -> [u8; 32] {
        let kept = WORKED_IN.with(|kept| kept.borrow_mut().take());
        let mut machine = crate::vm::Vm::over_with(self, kept);
        let hash = machine.hash(input);
        WORKED_IN.with(|kept| *kept.borrow_mut() = Some(machine.into_scratchpad()));
        hash
    }
}
