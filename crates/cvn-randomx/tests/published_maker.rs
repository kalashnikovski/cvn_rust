//! Published RandomX's way of making a key's programs, beside the Go
//! program's.
//!
//! The Go program's RandomX leaves published RandomX in four places
//! (numbers 25, 26, 44 and 45 in `PARITY.md`). The first is the only one a
//! key has been found for: a divisor that is a power of two. For such a key
//! the two make other programs, and so other hashes for every block under
//! it. A network may name a height from which its blocks are checked the
//! published way; this holds what the engine then does.
//!
//! The hashes of published RandomX itself are from the second outside
//! review (3 December 2026), which built github.com/tevador/RandomX at
//! commit `9d3e606b3b1e3677210a88f35556340939ded527` and ran it on the key
//! number 25 names.

use cvn_randomx::cache::programs_of;
use cvn_randomx::superscalar::{MAX_PROGRAM_SIZE, Opcode};
use cvn_randomx::{Cache, Maker, Settings, Verifier};

/// The key number 25 in `PARITY.md` names: it draws a power of two as the
/// divisor of a reciprocal.
const ODD_KEY: &[u8] = b"CVN search for a key, number 2380390";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How many of a key's instructions multiply by the reciprocal of nought
/// or of a power of two.
fn odd_divisors(maker: Maker, key: &[u8]) -> usize {
    programs_of(maker, key)
        .expect("the programs can be made")
        .iter()
        .flat_map(|program| &program.instructions)
        .filter(|ins| ins.opcode == Opcode::ImulRcp && ins.imm32 & ins.imm32.wrapping_sub(1) == 0)
        .count()
}

#[test]
fn a_divisor_is_drawn_again_as_each_maker_draws_it() {
    // The Go program: only for 1.
    assert!(Maker::AsGo.draws_again(1));
    for kept in [0u32, 2, 3, 4, 6, 1 << 16, 1 << 31, u32::MAX] {
        assert!(!Maker::AsGo.draws_again(kept), "{kept}");
    }
    // Published RandomX: for nought and for every power of two.
    assert!(Maker::Published.draws_again(0));
    for power in 0..32 {
        assert!(Maker::Published.draws_again(1 << power), "2^{power}");
    }
    for kept in [3u32, 5, 6, 7, 12, (1 << 16) + 1, (1 << 31) + 1, u32::MAX] {
        assert!(!Maker::Published.draws_again(kept), "{kept}");
    }
}

#[test]
fn for_the_key_that_draws_a_power_of_two_the_two_make_other_programs() {
    let as_go = programs_of(Maker::AsGo, ODD_KEY).expect("the programs can be made");
    let published = programs_of(Maker::Published, ODD_KEY).expect("the programs can be made");
    assert_ne!(as_go, published);
    // The Go program multiplies by the reciprocal of a power of two there.
    // Published RandomX never does.
    assert!(odd_divisors(Maker::AsGo, ODD_KEY) >= 1);
    assert_eq!(odd_divisors(Maker::Published, ODD_KEY), 0);
    // No program is longer than published RandomX lets one be.
    for program in &published {
        assert!(program.instructions.len() <= MAX_PROGRAM_SIZE);
    }
}

#[test]
fn for_other_keys_the_two_make_the_same_programs() {
    for number in 0..400 {
        let key = format!("CVN search for a key, number {number}");
        assert_eq!(
            programs_of(Maker::AsGo, key.as_bytes()),
            programs_of(Maker::Published, key.as_bytes()),
            "key {key:?}"
        );
        assert_eq!(odd_divisors(Maker::Published, key.as_bytes()), 0);
    }
}

#[test]
fn the_published_maker_gives_published_randomxs_own_hashes_for_that_key() {
    let settings = Settings::published();
    let published = Cache::made_by(Maker::Published, ODD_KEY, &settings).expect("a cache");
    assert_eq!(published.maker(), Maker::Published);
    assert_eq!(
        hex(&published.hash(b"abc")),
        "83cf7e10027b640c0f30f537f764d63cf709c540b5725a0695faedd190318937"
    );
    assert_eq!(
        hex(&published.hash(b"")),
        "84c67c7f8aa4e80515ee537ec1e5255e2e12cd255022d73f04e66372a29e9914"
    );
    // The same memory with the programs made the Go program's way gives
    // the Go program's hashes, which are other hashes.
    let as_go = published
        .remade_by(Maker::AsGo, ODD_KEY)
        .expect("the programs can be made");
    assert_eq!(as_go.maker(), Maker::AsGo);
    assert_eq!(
        hex(&as_go.hash(b"abc")),
        "d3cf4df02971b2abb4866af1a81181c2fbb30f9f0e36df4c44e112b47aa924dc"
    );
    assert_eq!(
        hex(&as_go.hash(b"")),
        "6e97881f8d4b2447cd875fc8594dbcac012819c082f6da8f1e949a9779f55f7d"
    );
    // And it is the hash a cache made that way from the start gives.
    let from_the_start = Cache::new(ODD_KEY, &settings).expect("a cache");
    assert_eq!(from_the_start.hash(b"abc"), as_go.hash(b"abc"));
}

#[test]
fn the_published_maker_gives_randomxs_official_test_value() {
    let cache =
        Cache::made_by(Maker::Published, b"test key 000", &Settings::published()).expect("a cache");
    assert_eq!(
        hex(&cache.hash(b"This is a test")),
        "639183aae1bf4c9a35884cb46b09cad9175f04efd7684e7262a0ac1c2f0b4e3f"
    );
}

#[test]
fn a_node_asks_for_either_hash_of_a_key_and_keeps_the_key_once() {
    let verifier = Verifier::new(Settings::cvn());
    let as_go = verifier.hash(ODD_KEY, b"a block").expect("a hash");
    assert!(verifier.holds(ODD_KEY));
    let published = verifier
        .hash_published(ODD_KEY, b"a block")
        .expect("a hash");
    assert_ne!(as_go, published, "the key draws a power of two");
    // Asked the first way again, it is the first hash again.
    assert_eq!(verifier.hash(ODD_KEY, b"a block"), Some(as_go));
    assert_eq!(
        verifier.hash_as(Maker::Published, ODD_KEY, b"a block"),
        Some(published)
    );

    // The key counts once toward the two that are kept, whichever way its
    // programs were last made: a second key is kept beside it, and a third
    // lets the least lately used of the two go.
    let (second, third) = (b"a second key".as_slice(), b"a third key".as_slice());
    let ordinary = verifier.hash(second, b"a block").expect("a hash");
    assert!(verifier.holds(ODD_KEY) && verifier.holds(second));
    // For a key that draws no such divisor the two hashes are the same.
    assert_eq!(verifier.hash_published(second, b"a block"), Some(ordinary));
    assert!(verifier.holds(ODD_KEY) && verifier.holds(second));
    verifier.hash_published(third, b"a block").expect("a hash");
    assert!(verifier.holds(third) && verifier.holds(second));
    assert!(!verifier.holds(ODD_KEY));
}

// A node whose very first question about the odd key is the published way
// must be answered the published way. The key is not yet kept, so the
// verifier makes it, and it must make it with the maker that was asked for
// and not with the Go maker. Worked out: the same key and input, asked the
// Go way of another fresh verifier, give another hash (the key draws a
// power of two, as the test above shows), and the published answer equals
// what a cache made the published way gives with the same settings.
#[test]
fn a_node_whose_first_question_is_the_published_hash_gets_the_published_hash() {
    let input = b"a block";
    let asked_published_first = Verifier::new(Settings::cvn());
    let published = asked_published_first
        .hash_published(ODD_KEY, input)
        .expect("a hash");

    let asked_the_go_way = Verifier::new(Settings::cvn());
    let as_go = asked_the_go_way.hash(ODD_KEY, input).expect("a hash");
    assert_ne!(published, as_go, "the key draws a power of two");

    let by_hand = Cache::made_by(Maker::Published, ODD_KEY, &Settings::cvn()).expect("a cache");
    assert_eq!(published, by_hand.hash(input));

    // The key is kept after that first question, and asked the Go way next
    // it still gives the Go hash.
    assert!(asked_published_first.holds(ODD_KEY));
    assert_eq!(asked_published_first.hash(ODD_KEY, input), Some(as_go));
}
