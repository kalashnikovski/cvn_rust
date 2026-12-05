//! Hashes, dataset items and programs worked out side by side give what
//! they give one at a time.
//!
//! The engine can work several hashes out together (`Cache::hash_each`,
//! `Verifier::hash_each_as`), several dataset items (`Cache::dataset_items`)
//! and run a program on several sets of registers (`Program::execute_each`).
//! Each must give, in the same order, exactly what the single call gives.
//! One hash costs about 0.3 seconds and a cache about 0.5, so the cache for
//! CVN's settings and the single hashes are made once and shared.

use std::sync::OnceLock;

use cvn_randomx::cache::{SIDE_BY_SIDE, programs_of};
use cvn_randomx::{Cache, Maker, Settings, Verifier};

const KEY: &[u8] = b"a key for the side by side tests";

/// How many inputs are worked out singly once.
const MANY: usize = 17;

/// The inputs: of different lengths, the first empty, and the sixth the
/// same as the fourth.
fn inputs() -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = (0..MANY)
        .map(|i| {
            let length = (i * 37) % 150;
            (0..length).map(|j| (i * 31 + j * 7) as u8).collect()
        })
        .collect();
    all[0] = Vec::new();
    all[5] = all[3].clone();
    all
}

fn as_slices(all: &[Vec<u8>]) -> Vec<&[u8]> {
    all.iter().map(Vec::as_slice).collect()
}

/// The cache, the inputs and the single hash of each.
type Shared = (Cache, Vec<Vec<u8>>, Vec<[u8; 32]>);

/// The cache for CVN's settings, with the single hash of each input.
fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        let cache = Cache::new(KEY, &Settings::cvn()).expect("a cache");
        let all = inputs();
        let singles = all.iter().map(|input| cache.hash(input)).collect();
        (cache, all, singles)
    })
}

#[test]
fn hash_each_gives_the_same_hashes_as_hash_in_order_for_every_count_around_a_full_group() {
    let (cache, all, singles) = shared();
    assert_eq!(SIDE_BY_SIDE, 8, "the counts below are chosen for eight");
    for count in [0usize, 1, 2, 7, 8, 9, 17] {
        let some = as_slices(&all[..count]);
        assert_eq!(
            cache.hash_each(&some),
            singles[..count].to_vec(),
            "{count} inputs"
        );
    }
}

#[test]
fn hash_each_keeps_an_empty_input_and_an_input_given_twice_where_they_are() {
    let (cache, all, singles) = shared();
    assert!(all[0].is_empty());
    assert_eq!(all[3], all[5]);
    let some = as_slices(all);
    let each = cache.hash_each(&some);
    assert_eq!(each[3], each[5], "the same input, the same hash");
    assert_ne!(each[0], each[1], "an empty input has a hash of its own");
    assert_eq!(each, *singles);
    // Also the same input twice, side by side, and alone.
    let twice = cache.hash_each(&[all[2].as_slice(), all[2].as_slice()]);
    assert_eq!(twice, vec![singles[2], singles[2]]);
}

#[test]
fn hash_each_with_the_published_settings_gives_the_same_hashes_as_hash() {
    let cache = Cache::new(KEY, &Settings::published()).expect("a cache");
    // Nine: a full group and one more.
    let all = &inputs()[..9];
    let some = as_slices(all);
    let singles: Vec<[u8; 32]> = all.iter().map(|input| cache.hash(input)).collect();
    assert_eq!(cache.hash_each(&some), singles);
    // The two settings do not give each other's hashes.
    assert_ne!(shared().2[1], singles[1]);
}

#[test]
fn verifier_hash_each_as_gives_the_same_hashes_as_hash_as_for_both_makers() {
    let verifier = Verifier::new(Settings::cvn());
    let all = &inputs()[..3];
    let some = as_slices(all);
    for maker in [Maker::AsGo, Maker::Published] {
        let singles: Vec<[u8; 32]> = all
            .iter()
            .map(|input| verifier.hash_as(maker, KEY, input).expect("a hash"))
            .collect();
        assert_eq!(
            verifier.hash_each_as(maker, KEY, &some),
            Some(singles),
            "{maker:?}"
        );
    }
    assert_eq!(
        verifier.hash_each_as(Maker::AsGo, KEY, &[]),
        Some(Vec::new())
    );
}

/// For nearly every key the two makers make the same programs, so the test
/// above would pass if the maker asked for were not the one used. This key
/// is the one number 25 in `PARITY.md` names: the two make other programs
/// for it, and so other hashes.
#[test]
fn verifier_hash_each_as_uses_the_maker_it_is_asked_for() {
    const ODD_KEY: &[u8] = b"CVN search for a key, number 2380390";
    let verifier = Verifier::new(Settings::cvn());
    let all = &inputs()[..2];
    let some = as_slices(all);
    let mut both = Vec::new();
    for maker in [Maker::Published, Maker::AsGo, Maker::Published] {
        let singles: Vec<[u8; 32]> = all
            .iter()
            .map(|input| verifier.hash_as(maker, ODD_KEY, input).expect("a hash"))
            .collect();
        assert_eq!(
            verifier.hash_each_as(maker, ODD_KEY, &some),
            Some(singles.clone()),
            "{maker:?}"
        );
        both.push(singles);
    }
    assert_ne!(both[0], both[1], "the two makers give other hashes");
    assert_eq!(both[0], both[2]);
}

#[test]
fn verifier_hash_each_as_gives_the_hashes_of_the_first_key_again_after_a_second_key() {
    let verifier = Verifier::new(Settings::cvn());
    let all = &inputs()[..3];
    let some = as_slices(all);
    let first = verifier
        .hash_each_as(Maker::AsGo, KEY, &some)
        .expect("hashes");
    let second = verifier
        .hash_each_as(Maker::AsGo, b"another key", &some)
        .expect("hashes");
    assert_ne!(first, second, "another key, other hashes");
    assert_eq!(
        verifier.hash_each_as(Maker::AsGo, KEY, &some),
        Some(first.clone())
    );
    // And they are what a hash alone gives.
    let singles: Vec<[u8; 32]> = all
        .iter()
        .map(|input| verifier.hash(KEY, input).expect("a hash"))
        .collect();
    assert_eq!(first, singles);
}

/// Numbers for items: the ends of the range, small ones, and one twice.
fn item_numbers(count: usize) -> Vec<u64> {
    let base = [
        0u64,
        u64::MAX,
        5,
        1 << 31,
        5,
        42,
        u64::MAX - 1,
        7_777_777,
        1,
        2,
        3,
        1 << 40,
        99,
        100,
        101,
        0,
        123_456_789,
        8,
        9,
        10,
    ];
    base[..count].to_vec()
}

#[test]
fn dataset_items_gives_the_same_items_as_dataset_item_for_every_length_around_a_full_group() {
    let (cache, _, _) = shared();
    for count in [0usize, 1, 7, 8, 9, 20] {
        let numbers = item_numbers(count);
        let mut items = vec![[0u64; 8]; count];
        cache.dataset_items(&numbers, &mut items);
        let singles: Vec<[u64; 8]> = numbers.iter().map(|n| cache.dataset_item(*n)).collect();
        assert_eq!(items, singles, "{count} numbers");
    }
}

#[test]
fn dataset_items_ignores_what_the_items_held_before() {
    let (cache, _, _) = shared();
    let numbers = item_numbers(9);
    let mut items = vec![[u64::MAX; 8]; 9];
    cache.dataset_items(&numbers, &mut items);
    let singles: Vec<[u64; 8]> = numbers.iter().map(|n| cache.dataset_item(*n)).collect();
    assert_eq!(items, singles);
}

#[test]
#[should_panic(expected = "an item for every number")]
fn dataset_items_stops_when_there_are_more_numbers_than_items() {
    let (cache, _, _) = shared();
    let mut items = vec![[0u64; 8]; 2];
    cache.dataset_items(&[1, 2, 3], &mut items);
}

#[test]
#[should_panic(expected = "an item for every number")]
fn dataset_items_stops_when_there_are_more_items_than_numbers() {
    let (cache, _, _) = shared();
    let mut items = vec![[0u64; 8]; 3];
    cache.dataset_items(&[1, 2], &mut items);
}

/// Sets of registers from a fixed simple generator (a linear congruential
/// one), so that every run uses the same.
fn register_sets(count: usize) -> Vec<[u64; 8]> {
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state
    };
    (0..count)
        .map(|_| {
            let mut set = [0u64; 8];
            for word in &mut set {
                *word = next();
            }
            set
        })
        .collect()
}

#[test]
fn execute_each_gives_the_same_registers_as_execute_for_each_of_the_eight_programs() {
    for maker in [Maker::AsGo, Maker::Published] {
        let programs = programs_of(maker, KEY).expect("programs");
        assert_eq!(programs.len(), 8);
        for (number, program) in programs.iter().enumerate() {
            for count in [0usize, 1, 3, 8] {
                let before = register_sets(count);
                let mut together = before.clone();
                program.execute_each(&mut together);
                let mut alone = before.clone();
                for set in &mut alone {
                    program.execute(set);
                }
                assert_eq!(together, alone, "{maker:?}, program {number}, {count} sets");
                if count > 0 {
                    assert_ne!(together, before, "the program changed the registers");
                }
            }
        }
    }
}
