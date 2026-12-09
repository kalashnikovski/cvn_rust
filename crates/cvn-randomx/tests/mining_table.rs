//! The engine a miner hashes with: the whole dataset where the machine has
//! the memory for it, and the low-memory form where it has not (Go:
//! `prepareRxMiner`, `newMiningDataset` and `randomXMine` of `pow.go`).
//!
//! Whichever it is, the hashes are the checking engine's. The whole table
//! takes about 2.1 GiB and a good while to work out, so the one test that
//! makes it is run by hand:
//!
//! ```text
//! cargo test -p cvn-randomx --test mining_table -- --ignored --nocapture
//! ```

use std::sync::{Arc, Mutex};

use cvn_randomx::dataset::fill;
use cvn_randomx::miner::{FULL_MEMORY_NEEDED, Machine, Mode, enough_memory_for_full_mining};
use cvn_randomx::{Cache, Maker, Miner, Settings, Verifier};

/// What a miner announced.
type Announced = Arc<Mutex<Vec<String>>>;

/// A miner on a machine with these settings and this much memory free.
fn miner(
    settings: &'static [(&'static str, &'static str)],
    free: Option<u64>,
) -> (Miner, Announced) {
    let announced = Announced::default();
    let heard = Arc::clone(&announced);
    let machine = Machine {
        setting: Box::new(move |name| {
            settings
                .iter()
                .find(|(known, _)| *known == name)
                .map_or_else(String::new, |(_, value)| value.to_string())
        }),
        free_memory: Box::new(move || free),
        threads: std::thread::available_parallelism().map_or(1, usize::from),
        announce: Box::new(move |line| heard.lock().expect("a list").push(line.to_string())),
    };
    (Miner::new(Settings::cvn(), machine), announced)
}

fn said(announced: &Announced) -> Vec<String> {
    std::mem::take(&mut *announced.lock().expect("a list"))
}

const READY_LOW: &str = "⚙️ [RANDOMX] Mining engine ready (low memory mode).";
const READY_FULL: &str = "⚙️ [RANDOMX] Mining engine ready (full memory mode).";

#[test]
fn a_stretch_of_the_table_holds_the_items_the_checking_engine_works_out() {
    let settings = Settings::cvn();
    let cache = Cache::new(b"a key for the mining table", &settings).expect("a cache");
    // A stretch longer than a thread takes in one go, and not a whole
    // number of them; one at the very end of the dataset; and one for a
    // single thread.
    let last = settings.dataset_item_count() - 1;
    for (first, length, threads) in [
        (1000u64, 9001usize, 3usize),
        (last - 99, 100, 8),
        (0, 17, 1),
    ] {
        let mut items = vec![[0u64; 8]; length];
        fill(&cache, first, &mut items, threads);
        for (i, item) in items.iter().enumerate() {
            assert_eq!(
                *item,
                cache.dataset_item(first + i as u64),
                "item {} of the stretch from {first}",
                i
            );
        }
    }
    // Nothing to work out is no fault.
    fill(&cache, 0, &mut [], 4);
}

#[test]
fn the_whole_table_is_made_only_where_there_is_memory_for_it() {
    // Go: `enoughMemoryForFullMining`. 2,300 MB free is enough.
    assert_eq!(FULL_MEMORY_NEEDED, 2300 * 1024 * 1024);
    assert!(enough_memory_for_full_mining(
        Some(FULL_MEMORY_NEEDED),
        false
    ));
    assert!(!enough_memory_for_full_mining(
        Some(FULL_MEMORY_NEEDED - 1),
        false
    ));
    assert!(!enough_memory_for_full_mining(Some(0), false));
    // Where what is free is not known it is tried, and it is tried
    // whatever is free when that is asked for.
    assert!(enough_memory_for_full_mining(None, false));
    assert!(enough_memory_for_full_mining(Some(0), true));
    assert!(enough_memory_for_full_mining(None, true));
}

#[test]
fn a_miner_without_the_memory_says_so_and_gives_the_checking_engines_hashes() {
    let (miner, announced) = miner(&[], Some(1000 << 20));
    assert_eq!(miner.mode(), None, "nothing is ready before the first hash");
    let verifier = Verifier::new(Settings::cvn());
    let key = b"the key in use".as_slice();

    let hash = miner.hash_as(Maker::AsGo, key, b"a block").expect("a hash");
    assert_eq!(Some(hash), verifier.hash(key, b"a block"));
    assert_eq!(miner.mode(), Some(Mode::LowMemory));
    assert_eq!(
        said(&announced),
        [
            "⚙️ [RANDOMX] This machine has about 1000 MB of memory free. Full-speed mining needs about 2300 MB, so the miner is using low memory mode, which is many times slower. The node itself is not affected.",
            READY_LOW,
        ]
    );

    // The engine stands ready: nothing more is said for the key.
    let another = miner.hash_as(Maker::AsGo, key, b"another block");
    assert_eq!(another, verifier.hash(key, b"another block"));
    assert!(another.is_some() && another != Some(hash));
    assert!(said(&announced).is_empty());

    // No input, no hash (Go: `randomXMine`).
    assert_eq!(miner.hash_as(Maker::AsGo, key, b""), None);

    // Another key: the engine is made ready again, and says so again.
    let next = b"the next key".as_slice();
    assert_eq!(
        miner.hash_as(Maker::AsGo, next, b"a block"),
        verifier.hash(next, b"a block")
    );
    assert_eq!(said(&announced).len(), 2);
}

#[test]
fn a_miner_told_to_use_little_memory_does_and_makes_a_keys_programs_either_way() {
    // `CVN_RANDOMX_LIGHT` is asked first: what is free is not said, and
    // `CVN_RANDOMX_FULL` does not undo it.
    let (miner, announced) = miner(
        &[("CVN_RANDOMX_LIGHT", "1"), ("CVN_RANDOMX_FULL", "1")],
        Some(u64::MAX),
    );
    let verifier = Verifier::new(Settings::cvn());
    // The key whose programs the two makers make differently (number 25
    // in `PARITY.md`).
    let key = b"CVN search for a key, number 2380390".as_slice();
    let as_go = miner.hash_as(Maker::AsGo, key, b"a block");
    assert_eq!(said(&announced), [READY_LOW]);
    let published = miner.hash_as(Maker::Published, key, b"a block");
    assert_eq!(said(&announced), [READY_LOW]);
    assert_eq!(as_go, verifier.hash(key, b"a block"));
    assert_eq!(published, verifier.hash_published(key, b"a block"));
    assert!(as_go.is_some() && published.is_some() && as_go != published);
    assert_eq!(miner.mode(), Some(Mode::LowMemory));
}

// The whole table: about 2.1 GiB, and minutes of every core. Run by hand
// (see the top of this file).
#[test]
#[ignore = "makes the whole 2.1 GiB table; run by hand"]
fn a_miner_with_the_memory_makes_the_whole_table_and_gives_the_checking_engines_hashes() {
    let (miner, announced) = miner(&[("CVN_RANDOMX_FULL", "1")], Some(0));
    let verifier = Verifier::new(Settings::cvn());
    let key = b"the key in use".as_slice();
    let started = std::time::Instant::now();
    let first = miner.hash_as(Maker::AsGo, key, b"a block");
    println!("the table took {:?}", started.elapsed());
    assert_eq!(first, verifier.hash(key, b"a block"));
    assert_eq!(miner.mode(), Some(Mode::FullMemory));
    assert_eq!(said(&announced), [READY_FULL]);
    let started = std::time::Instant::now();
    for i in 0u32..200 {
        let input = [b"a block ".as_slice(), &i.to_le_bytes()].concat();
        let hash = miner.hash_as(Maker::AsGo, key, &input);
        if i % 20 == 0 {
            assert_eq!(hash, verifier.hash(key, &input), "input {i}");
        }
    }
    println!("200 hashes on one thread took {:?}", started.elapsed());
}
