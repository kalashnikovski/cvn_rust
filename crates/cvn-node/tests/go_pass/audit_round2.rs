//! From `audit_round2_test.go`: the two tests of whether a pass pauses the
//! node. The other tests of that file are not of this piece.

use crate::node::start_test_node;
use crate::support::StandIn;

/// Round 2 finding: a pass paused mining, and made the node ignore blocks
/// from its peers, from its first moment. A node that merely claimed a better
/// chain could therefore idle and deafen another at will. A pass now leaves
/// the node alone until it has blocks to add or remove.
///
/// Go: TestComparingChainsDoesNotPauseTheNode
#[test]
fn comparing_chains_does_not_pause_the_node() {
    let mut mined = start_test_node("devnet");
    let ours = mined.build_test_chain(6);
    let liar = StandIn::honest("liar", &ours);
    liar.claim(500000, "99999999999999999999999999999999");
    mined.as_only_seed(&liar);
    let keeper = &mined.node.keeper;

    let before = keeper.pauses();
    keeper.trigger_pass();
    assert_eq!(
        keeper.pauses(),
        before,
        "a pass against a node with nothing to give paused mining"
    );
    assert!(
        !keeper.is_changing() && !keeper.requests.is_running(),
        "the pass ended and left the node paused or busy"
    );
}

/// Go: TestCatchingUpDoesPauseTheNode
#[test]
fn catching_up_does_pause_the_node() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(8);
    mined.roll_back_to(3);
    mined.as_only_seed(&StandIn::honest("peer", &full));
    let keeper = &mined.node.keeper;

    let before = keeper.pauses();
    keeper.trigger_pass();
    assert_eq!(
        mined.tip().height,
        8,
        "the node did not catch up: at #{}",
        mined.tip().height
    );
    assert!(
        keeper.pauses() != before,
        "blocks were added without the node being asked to stand still"
    );
    assert!(
        !keeper.is_changing(),
        "the pass ended and left mining paused"
    );
}
