//! From `round6_findings_test.go`: the one test that hands a block to
//! `ProcessIncomingWireBlockWithDelay` while a pass downloads. `go_pass\round6_findings.rs`
//! has it with the arrival stood in for by a store of the rival block;
//! here the rival block comes the way every block from a neighbour does.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cvn_core::block::sibling_wins;
use cvn_net::sync::SYNC_SOURCE_COOLDOWN;

use crate::common::test_address;
use crate::helpers::wait_for_passes_to_end;
use crate::neighbours::arriving;
use crate::node::start_test_node;
use crate::support::StandIn;

/// FINDING 1. A pass that is downloading from an honest source sets that source
/// aside for ten minutes when a rival of this node's newest block is adopted
/// (the sibling rule in placeWireBlock) while the download is in flight.
///
/// The node holds block 5 ("high"). The source holds the same block 5 and two
/// more on top of it. While the node is downloading blocks 6 and 7, the other
/// block 5 ("low", same parent, same work, lower identifier) arrives from a
/// neighbour. placeWireBlock replaces the newest block with it. The pass then
/// finds block 6 "not valid", the node's work has not grown, and the source,
/// which did nothing wrong, is set aside.
///
/// Go: TestRound6HonestSourceIsSetAsideWhenARivalBlockIsAdoptedDuringTheDownload
#[test]
fn round6_honest_source_is_set_aside_when_a_rival_block_is_adopted_during_the_download() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    mined.build_test_chain(4);

    // Two blocks at height 5 on the same parent, with the same date and so
    // the same difficulty: the lower identifier wins between them.
    let date = mined.network().genesis_timestamp + 100 + 5 * 45;
    let one = mined.mine_test_block(date, &test_address("miner-one"), &[], 0);
    let two = mined.mine_test_block(date, &test_address("miner-two"), &[], 0);
    let (mut high, mut low) = (one, two);
    if high.hash < low.hash {
        std::mem::swap(&mut high, &mut low);
    }
    assert!(
        sibling_wins(&low, &high),
        "the two blocks are not rivals in the way this test needs"
    );

    // The node, and the source, hold "high". The source has two more.
    assert!(keeper.place_on_tip(&high), "block 5 was not placed");
    mined.extend_test_chain(date + 45, &test_address("miner"), &[]);
    mined.extend_test_chain(date + 90, &test_address("miner"), &[]);
    let source_chain = mined.local_chain();
    mined.roll_back_to(5);
    let tip = mined.tip();
    assert!(
        tip.height == 5 && tip.hash == high.hash,
        "the node is not at block 5"
    );

    let peer = StandIn::honest("peer", &source_chain);
    let arrived = Arc::new(AtomicBool::new(false));
    {
        let (arrived, arrivals) = (arrived.clone(), Arc::clone(&arriving.arrivals));
        peer.on_request(move |path, _nth| {
            if path == "/blocks/batch" && !arrived.swap(true, Ordering::SeqCst) {
                // The rival block 5 arrives from a neighbour while the download
                // is in flight, by the path every block from a neighbour takes
                // (Go: `ProcessIncomingWireBlockWithDelay(low)`).
                arrivals.block_arrived(low.clone(), "");
            }
        });
    }
    let source = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        arrived.load(Ordering::SeqCst),
        "the pass never asked for blocks"
    );
    let tip = mined.tip();
    eprintln!(
        "after the pass the node is at block #{} ({:.12}); the source is at #7",
        tip.height, tip.hash
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source sent only valid blocks of the chain it holds, and was set aside for {} minutes; the node is left at block #{} with its only source refused",
        SYNC_SOURCE_COOLDOWN.as_secs() / 60,
        tip.height
    );
}
