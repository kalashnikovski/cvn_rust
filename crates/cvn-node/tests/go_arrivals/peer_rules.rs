//! From `peer_rules_test.go`: the one test that asks `blockCarriesBadWork`.
//! The cvn-net translation (`go_standing\peer_rules.rs`) holds only the last
//! four checks, the refusal of one peer. Here it is in full.

use cvn_core::block::block_hash;

use crate::common::test_address;
use crate::neighbours::arriving;
use crate::node::start_test_node;

/// A peer is cut off for a block that claims to extend our tip but carries
/// invalid work, and never for a block we simply cannot judge.
///
/// Go: TestPeersAreJudgedOnlyOnWhatIsCertain
#[test]
fn peers_are_judged_only_on_what_is_certain() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..3 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let good = mined.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);
    assert!(
        !arriving.arrivals.block_carries_bad_work(&good),
        "a valid next block was counted against its sender"
    );

    // The same block with a nonce that was never mined.
    let mut unworked = good.clone();
    unworked.nonce = good.nonce + 1;
    loop {
        unworked.hash = block_hash(mined.network(), &unworked);
        if !mined.shadow.proof_valid(&unworked) {
            break;
        }
        unworked.nonce += 1;
    }
    assert!(
        arriving.arrivals.block_carries_bad_work(&unworked),
        "a block with no valid proof of work was not noticed"
    );
    let mut wrong_difficulty = good.clone();
    wrong_difficulty.difficulty = good.difficulty / 2;
    wrong_difficulty.hash = block_hash(mined.network(), &wrong_difficulty);
    assert!(
        arriving.arrivals.block_carries_bad_work(&wrong_difficulty),
        "a block claiming an easier difficulty than the rules give was not noticed"
    );
    let mut false_identifier = good.clone();
    false_identifier.hash = "0".repeat(64);
    assert!(
        arriving.arrivals.block_carries_bad_work(&false_identifier),
        "a block whose identifier is not its own was not noticed"
    );

    // Blocks from another branch, or further ahead, prove nothing against a
    // peer: we may be the one that is behind.
    let mut elsewhere = unworked.clone();
    elsewhere.prev_hash = "ab".repeat(32);
    let mut ahead = unworked.clone();
    ahead.height += 5;
    for (name, block) in [("from another branch", elsewhere), ("further ahead", ahead)] {
        assert!(
            !arriving.arrivals.block_carries_bad_work(&block),
            "a block {name} was held against its sender"
        );
    }

    assert!(
        !arriving.near.is_banned("203.0.113.7"),
        "a peer was refused before it did anything"
    );
    arriving
        .near
        .ban("203.0.113.7", "sent a block with invalid proof of work");
    assert!(
        arriving.near.is_banned("203.0.113.7") && !arriving.near.is_banned("203.0.113.8"),
        "refusing one peer should refuse that peer and no other"
    );
    // Go: the refusal is deleted from `MaliciousIPBlacklist` at the end. The
    // table of standing is this test's own, and goes with it.
}
