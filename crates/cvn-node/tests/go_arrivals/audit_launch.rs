//! From `audit_launch_test.go`: the one test that asks `blockCarriesBadWork`.

use cvn_core::block::block_hash;
use cvn_core::chain::Verdict;

use crate::common::test_address;
use crate::neighbours::arriving;
use crate::node::start_test_node;

/// Audit finding: a rival to our newest block, on the same parent, with a
/// proof that does not hold up, cost a full proof check and was not held
/// against the peer that sent it.
///
/// Go: TestBadWorkBesideOurTipIsHeldAgainstThePeer
#[test]
fn bad_work_beside_our_tip_is_held_against_the_peer() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..3 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    // Two honest candidates for the next block; one becomes our tip.
    let ours = mined.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);
    let theirs = mined.mine_test_block(timestamp + 46, &test_address("rival"), &[], 0);
    // Go: `ValidateBlockSignatures(ours) || SaveBlockToStorageInternal(ours)`
    let extended = keeper.judge(&ours) == Verdict::Sound && {
        let _still = keeper.hold_still();
        keeper.store(&ours)
    };
    assert!(extended, "could not extend the chain");
    assert!(
        !arriving.arrivals.block_carries_bad_work(&theirs),
        "an honest rival to our tip was held against its sender"
    );
    let mut unworked = theirs.clone();
    unworked.nonce = theirs.nonce + 1;
    loop {
        unworked.hash = block_hash(mined.network(), &unworked);
        if !mined.shadow.proof_valid(&unworked) {
            break;
        }
        unworked.nonce += 1;
    }
    assert!(
        arriving.arrivals.block_carries_bad_work(&unworked),
        "a rival to our tip with no valid proof of work was not noticed"
    );
    let mut easier = theirs.clone();
    easier.difficulty = theirs.difficulty / 2;
    easier.hash = block_hash(mined.network(), &easier);
    assert!(
        arriving.arrivals.block_carries_bad_work(&easier),
        "a rival to our tip claiming an easier difficulty was not noticed"
    );
    // Our own tip, sent back to us, is nothing to hold against anyone.
    assert!(
        !arriving.arrivals.block_carries_bad_work(&ours),
        "our own tip was held against the peer that echoed it"
    );
}
