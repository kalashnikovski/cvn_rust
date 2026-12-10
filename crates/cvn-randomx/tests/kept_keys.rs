//! The memory a node keeps for RandomX keys, and the key made ready ahead.
//!
//! A node keeps the memory for two keys: the one in use and the one before
//! it. Every thirty seconds it looks whether the key that is about to come
//! into use has its memory yet, and makes it if not, so that the first
//! block after the change does not wait for it (Go: `warmNextVerifyKey`).

use cvn_randomx::{Maker, Settings, Verifier};

#[test]
fn the_next_key_is_made_ready_behind_the_one_in_use_and_no_more_than_two_are_kept() {
    let verifier = Verifier::new(Settings::cvn());
    let (first, second, third) = (
        b"the key in use".as_slice(),
        b"the next key".as_slice(),
        b"a third key".as_slice(),
    );
    assert!(!verifier.holds(first));

    // A hash under a key makes its memory.
    let under_first = verifier.hash(first, b"a block").expect("a hash");
    assert!(verifier.holds(first));

    // The next key is made ready once, and not again.
    assert!(verifier.make_ready(second), "there was a key to make ready");
    assert!(verifier.holds(first) && verifier.holds(second));
    assert!(!verifier.make_ready(second), "it was made ready already");
    assert!(
        !verifier.make_ready(first),
        "the key in use needs no making"
    );

    // A key made ready stands behind the key in use. Another made ready
    // after it takes its place, and not the place of the key in use.
    assert!(verifier.make_ready(third));
    assert!(verifier.holds(first), "the key in use made way");
    assert!(verifier.holds(third));
    assert!(!verifier.holds(second), "three keys' memory is kept");

    // What was made ready is the memory a hash under that key uses: the
    // answer is the one a verifier that never heard of the other keys
    // gives.
    let under_third = verifier.hash(third, b"a block").expect("a hash");
    let fresh = Verifier::new(Settings::cvn());
    assert_eq!(fresh.hash(third, b"a block"), Some(under_third));
    assert_ne!(under_first, under_third);

    // The third key is now the one in use, so the first makes way for the
    // next one made ready.
    assert!(verifier.make_ready(second));
    assert!(verifier.holds(third) && verifier.holds(second));
    assert!(!verifier.holds(first));
    // The first key still gives its hash: its memory is made again.
    assert_eq!(verifier.hash(first, b"a block"), Some(under_first));
}

// Not in the Go program, which makes a key's programs one way only: a key
// made ready ahead has its programs made the way they will be asked for
// (the second outside review, part 1, F-07).
#[test]
fn a_key_is_made_ready_with_its_programs_made_the_way_asked() {
    let verifier = Verifier::new(Settings::cvn());
    let (in_use, next) = (b"the key in use".as_slice(), b"the next key".as_slice());
    verifier.hash(in_use, b"a block").expect("a hash");
    assert_eq!(verifier.programs_made_for(next), None);

    assert!(verifier.make_ready_as(Maker::Published, next));
    assert_eq!(verifier.programs_made_for(next), Some(Maker::Published));
    // A hash asked for that way uses them as they are, and the answer is
    // the one a verifier that made nothing ahead gives.
    let ahead = verifier.hash_published(next, b"a block").expect("a hash");
    assert_eq!(verifier.programs_made_for(next), Some(Maker::Published));
    let fresh = Verifier::new(Settings::cvn());
    assert_eq!(fresh.hash_published(next, b"a block"), Some(ahead));

    // Made ready the plain way, they are made as the Go program makes
    // them, as before.
    let third = b"a third key".as_slice();
    assert!(verifier.make_ready(third));
    assert_eq!(verifier.programs_made_for(third), Some(Maker::AsGo));
}

// The second outside review (part 1, section 8) had programs that were
// made again the other way not kept, so that they were made afresh at every
// hash, and no test noticed: the hashes are the same either way.
#[test]
fn programs_made_again_the_other_way_are_the_ones_kept_for_the_key() {
    let verifier = Verifier::new(Settings::cvn());
    let key = b"the key in use".as_slice();
    verifier.hash(key, b"a block").expect("a hash");
    assert_eq!(verifier.programs_made_for(key), Some(Maker::AsGo));

    verifier.hash_published(key, b"a block").expect("a hash");
    assert_eq!(verifier.programs_made_for(key), Some(Maker::Published));
    verifier
        .hash_published(key, b"another block")
        .expect("a hash");
    assert_eq!(verifier.programs_made_for(key), Some(Maker::Published));

    verifier.hash(key, b"a block").expect("a hash");
    assert_eq!(verifier.programs_made_for(key), Some(Maker::AsGo));
    assert!(verifier.holds(key));
}

// For all but about one key in 530,000 the two ways of making a key's
// programs give the same programs. (A key on which they part is not known
// here; that case is played with a stand-in in the node's tests.)
#[test]
fn the_two_ways_of_making_programs_agree_on_ordinary_keys() {
    for key in [b"the key in use".as_slice(), b"the next key", b""] {
        assert!(cvn_randomx::makers_agree(key), "{key:?}");
    }
}
