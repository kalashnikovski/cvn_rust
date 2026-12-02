//! Translated, in part, from `peer_rules_test.go`.

use crate::common::{a_standing, now};

// A peer is cut off for a block that claims to extend our tip but carries
// invalid work, and never for a block we simply cannot judge.
//
// Translated in part: the last four checks, the refusal of one peer. Left
// out, because they need a chain, the mining of blocks and the check of a
// block's work (`blockCarriesBadWork`, `mineTestBlock`, `BlockProofValid`):
// that a valid next block is not counted against its sender; that a block
// with a nonce that was never mined, one claiming an easier difficulty, and
// one whose identifier is not its own are each noticed; and that a block from
// another branch or further ahead is not held against its sender.
/// Go: `TestPeersAreJudgedOnlyOnWhatIsCertain`.
#[test]
fn peers_are_judged_only_on_what_is_certain() {
    let mut standing = a_standing();
    let now = now();

    assert!(
        !standing.is_refused("203.0.113.7", now),
        "a peer was refused before it did anything"
    );
    standing.ban(
        "203.0.113.7",
        "sent a block with invalid proof of work",
        now,
    );
    assert!(
        standing.is_refused("203.0.113.7", now) && !standing.is_refused("203.0.113.8", now),
        "refusing one peer should refuse that peer and no other"
    );
}
