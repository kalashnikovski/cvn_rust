//! From `round6_fixes_test.go`: one test,
//! `TestABlockFoundDuringADownloadDoesNotBlameTheSource`. The file's other
//! tests are of announced blocks, blocks kept for a parent and rewards.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::common::test_address;
use crate::node::start_test_node;
use crate::support::StandIn;

/// The node's own miner finds a block while a pass is fetching blocks from a
/// source that is ahead. The blocks that arrive no longer fit. The source sent
/// nothing wrong: it is not set aside, and the node ends on the chain with
/// more work.
///
/// Go: TestABlockFoundDuringADownloadDoesNotBlameTheSource
#[test]
fn a_block_found_during_a_download_does_not_blame_the_source() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(5);
    let date = mined.tip().timestamp;
    let keeper = mined.node.keeper.clone();

    // A block 6 of this node's own, made now and placed later.
    let own = mined.mine_test_block(date + 50, &test_address("this-node"), &[], 0);

    // The source holds another block 6 and two more.
    mined.extend_test_chain(date + 45, &test_address("miner"), &[]);
    mined.extend_test_chain(date + 90, &test_address("miner"), &[]);
    mined.extend_test_chain(date + 135, &test_address("miner"), &[]);
    let source_chain = mined.local_chain();
    let source_tip = mined.tip();
    mined.roll_back_to(5);

    let peer = StandIn::honest("peer", &source_chain);
    let placed = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    {
        let (placed, failed, keeper) = (placed.clone(), failed.clone(), keeper.clone());
        peer.on_request(move |path, _nth| {
            if path == "/blocks/batch" && !placed.swap(true, Ordering::SeqCst) {
                // Go: `t.Error("this node's own block 6 was not placed")`
                if !keeper.place_on_tip(&own) {
                    failed.store(true, Ordering::SeqCst);
                }
            }
        });
    }
    let source = mined.as_only_seed(&peer);

    keeper.trigger_pass();

    assert!(
        placed.load(Ordering::SeqCst),
        "the pass never asked for blocks"
    );
    assert!(
        !failed.load(Ordering::SeqCst),
        "this node's own block 6 was not placed"
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source was set aside, though it sent only valid blocks of its own chain"
    );
    // The pass that follows compares the chains as they now are, and takes
    // the source's, which has more work.
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && mined.tip().hash != source_tip.hash {
        std::thread::sleep(Duration::from_millis(100));
    }
    let tip = mined.tip();
    assert!(
        tip.hash == source_tip.hash,
        "the node is at block #{} ({:.12}); the chain with more work ends at #{} ({:.12})",
        tip.height,
        tip.hash,
        source_tip.height,
        source_tip.hash
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source was set aside by the pass that followed"
    );
    keeper.wait_for_background();
}
