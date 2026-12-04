//! The memory a node keeps for RandomX keys, and the key made ready ahead.
//!
//! A node keeps the memory for two keys: the one in use and the one before
//! it. Every thirty seconds it looks whether the key that is about to come
//! into use has its memory yet, and makes it if not, so that the first
//! block after the change does not wait for it (Go: `warmNextVerifyKey`).

use cvn_randomx::{Settings, Verifier};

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
