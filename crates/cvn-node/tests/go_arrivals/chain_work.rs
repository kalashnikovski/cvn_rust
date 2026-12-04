//! From `chain_work_test.go`: the one test that hands a block to
//! `ProcessIncomingNetworkBlock`.

use std::time::Duration;

use cvn_core::block::block_hash;

use crate::common::test_address;
use crate::neighbours::arriving;
use crate::node::start_test_node;

/// A block at our own height from another branch must not cost us our tip.
/// Earlier code removed the tip, on the strength of the other block's date
/// alone and before checking it, and then could not attach the other block.
///
/// Go: TestBlockFromAnotherBranchDoesNotRemoveOurTip
#[test]
fn block_from_another_branch_does_not_remove_our_tip() {
    // Go: `for _, network := range []string{"devnet"}`.
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..4 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let tip = mined.tip();

    // Same height, another parent, and dated earlier than our tip.
    let mut foreign = tip.clone();
    foreign.prev_hash = "ab".repeat(32);
    foreign.timestamp = tip.timestamp - 30;
    foreign.hash = block_hash(mined.network(), &foreign);
    arriving.arrivals.process_incoming_network_block(&foreign);

    // The comparison of chains runs in the background; let it finish.
    std::thread::sleep(Duration::from_millis(200));
    for _ in 0..100 {
        if !keeper.is_changing() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    keeper.wait_for_background();
    let now = mined.tip();
    assert!(
        now.hash == tip.hash && now.height == tip.height,
        "our tip was #{} {:.12} and is now #{} {:.12}",
        tip.height,
        tip.hash,
        now.height,
        now.hash
    );
}
