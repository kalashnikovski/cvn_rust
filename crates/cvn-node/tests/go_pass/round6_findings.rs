//! From `round6_findings_test.go`: three of the file's eight tests. The
//! others are of uplinks, announcers, large blocks, passwords and
//! `TestRound6TwoNodesBehindOneAddressAreBothSentABlock`, which is left out:
//! it needs `BroadcastNewBlock`, `registerRelaySubscriber` and connections
//! between nodes, none of which is in the Rust node yet.
//!
//! ROUND 6 FINDINGS
//!
//! These tests were written by a reviewer in the sixth review. Each failed on
//! commit ed1c62f because of the fault it names, and passes now.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cvn_core::block::sibling_wins;
use cvn_net::sync::SYNC_SOURCE_COOLDOWN;

use crate::common::{NoRandomX, test_address};
use crate::helpers::wait_for_passes_to_end;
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
/// What becomes of a block that arrives from another node
/// (`ProcessIncomingWireBlockWithDelay`) is not in the Rust node yet. The
/// rival is put in place of the newest block the way the sibling rule does
/// it: stored by the file, which takes the block with the lower identifier in
/// place of the newest one, with the chain held still. Nothing else that the
/// wire path does is done.
///
/// Go: TestRound6HonestSourceIsSetAsideWhenARivalBlockIsAdoptedDuringTheDownload
#[test]
fn round6_honest_source_is_set_aside_when_a_rival_block_is_adopted_during_the_download() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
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
    let arrived = std::sync::Arc::new(AtomicBool::new(false));
    let adopted = std::sync::Arc::new(AtomicBool::new(false));
    {
        let (arrived, adopted, keeper) = (arrived.clone(), adopted.clone(), keeper.clone());
        peer.on_request(move |path, _nth| {
            if path == "/blocks/batch" && !arrived.swap(true, Ordering::SeqCst) {
                // The rival block 5 arrives from a neighbour while the download
                // is in flight.
                let _still = keeper.hold_still();
                let stored = keeper
                    .with_file(|chain| chain.store(low.clone(), &NoRandomX))
                    .is_ok();
                adopted.store(stored, Ordering::SeqCst);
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
    assert!(
        adopted.load(Ordering::SeqCst),
        "set-up: the rival block was not put in place of the newest block"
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

/// FINDING 5. A block dropped during a pass is forgotten when the pass that
/// should fetch it would start within three seconds of the last such pass.
///
/// catchUpAfterMissedBlock clears the note that a block was missed before it
/// decides whether to run a pass. When it then declines (the last pass of
/// this kind began under missedBlockPassInterval ago) nothing remembers the
/// block: no pass runs now, and none runs when the three seconds are over.
/// This is fault 1 of section 2 again, for the second block dropped in a row.
///
/// The Go test writes `lastPassAfterMiss` as the moment a second ago. The
/// Rust table has no setter, so a pass for a missed block is run, and the
/// node's clock is moved on by a second after it (`SetClock::move_on`): the
/// last such pass then began a second ago, as in the Go test.
///
/// Go: TestRound6ASecondBlockMissedInARowIsForgotten
#[test]
fn round6_a_second_block_missed_in_a_row_is_forgotten() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(3);
    let keeper = mined.node.keeper.clone();
    let peer = StandIn::honest("peer", &mined.local_chain());
    mined.as_only_seed(&peer);

    // A pass that followed a missed block began one second ago...
    keeper.requests.note_missed();
    keeper.catch_up_after_missed_block();
    wait_for_passes_to_end(&keeper);
    mined.node.clock.move_on(Duration::from_secs(1));
    // ...and another block was dropped while it ran.
    keeper.requests.note_missed();
    let asked = |peer: &StandIn| -> i64 { peer.asked.lock().unwrap().values().sum() };
    let before = asked(&peer);

    keeper.catch_up_after_missed_block(); // what TriggerActiveReSyncPass does as it ends

    // Well past the three seconds: has anything gone to look for the block?
    let waited = cvn_net::sync::MISSED_BLOCK_PASS_EVERY + Duration::from_secs(2);
    std::thread::sleep(waited);
    assert!(
        !(asked(&peer) == before && !keeper.requests.has_missed()),
        "a block was dropped during a pass; {waited:?} later no pass has asked any node for it, and the node no longer remembers that one was dropped"
    );
    keeper.wait_for_background();
}

/// FINDING 5, second path. A block that cannot be placed asks for a pass and
/// uses up the thirty-second allowance for such passes even when no pass
/// starts, because one is already running. If the running pass is still only
/// comparing chains (so the block is not noted as missed) and ends without
/// fetching that block, the next block that cannot be placed starts nothing
/// either, for thirty seconds.
///
/// Go: TestRound6ARequestForAPassIsSpentWhenNoPassStarts
#[test]
fn round6_a_request_for_a_pass_is_spent_when_no_pass_starts() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let ours = mined.build_test_chain(3);
    // The only source is one block ahead of this node.
    mined.extend_test_chain(
        mined.network().genesis_timestamp + 100 + 4 * 45,
        &test_address("miner"),
        &[],
    );
    let theirs = mined.local_chain();
    mined.roll_back_to(ours.len() as i64 - 1);
    let peer = StandIn::honest("peer", &theirs);
    mined.as_only_seed(&peer);

    // A pass is running and has not begun changing the chain.
    assert!(keeper.requests.begin_pass());
    keeper.request_pass_for_block(); // a block arrives that does not fit
    std::thread::sleep(Duration::from_millis(200));
    keeper.requests.end_pass(); // that pass ends, having fetched nothing
    keeper.catch_up_after_missed_block(); // as every pass does when it ends

    keeper.request_pass_for_block(); // the next block that does not fit, a moment later
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && mined.tip().height < 4 {
        std::thread::sleep(Duration::from_millis(50));
    }
    let got = mined.tip().height;
    let requests: i64 = peer.asked.lock().unwrap().values().sum();
    assert!(
        got >= 4,
        "two blocks arrived that did not fit and no pass ran for either ({requests} requests reached the source); the node is still at block #{got} and will not ask for {} seconds",
        cvn_net::sync::SYNC_PASS_FROM_BLOCK_EVERY
    );
    keeper.wait_for_background();
}
