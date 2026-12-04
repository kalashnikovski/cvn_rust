//! From `peer_standing_test.go`: the three tests that have the node place a
//! block from another node. The cvn-net translation (`go_standing\peer_standing.rs`)
//! has the third in part and leaves the first two out; here all three are in
//! full, on a node with a chain and the real tables of standing.

use cvn_core::chain::Verdict;
use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
use cvn_net::hosts::limit_key;
use cvn_net::moment::{MINUTE, Moment};
use cvn_net::standing::GOOD_RECORD_LASTS;
use cvn_node::Clock;

use crate::common::{cvn, test_address};
use crate::helpers::roll_back_checked;
use crate::neighbours::arriving;
use crate::node::{Mined, start_test_node};

/// Starts a test chain with `count` blocks on it and returns the time of the
/// last one (Go: `aChainOfBlocks`).
fn a_chain_of_blocks(count: usize) -> (Mined, i64) {
    let mut mined = start_test_node("devnet");
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..count {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("early"), &[]);
    }
    (mined, timestamp)
}

/// A block on the newest block, with its work, that breaks a rule is one no
/// honest node passes on, since every node checks a block before it does. Its
/// sender is refused, so it cannot send the same block again and again, each
/// time at the cost of a full check.
///
/// Go: TestABlockThatCarriesItsWorkAndBreaksARuleGetsItsSenderRefused
#[test]
fn a_block_that_carries_its_work_and_breaks_a_rule_gets_its_sender_refused() {
    const SENDER: &str = "203.0.113.20";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let arriving = arriving(&mined.node.keeper);
    let tip = mined.tip();
    let too_rich = mined.mine_test_block(timestamp + 45, &test_address("greedy"), &[], cvn("1000"));

    arriving.arrivals.place_wire_block(&too_rich, SENDER);

    assert!(
        arriving.near.is_banned(SENDER),
        "the sender of a block that pays too large a reward was not refused; want it refused"
    );
    let got = mined.tip();
    assert!(
        got.hash == tip.hash,
        "the newest block changed from #{} to #{}; want it unchanged",
        tip.height,
        got.height
    );
    assert!(
        !arriving.near.has_good_record(SENDER),
        "the sender of a block that breaks a rule has a good record; want none"
    );
}

/// An honest node can send a block from another branch, a block that is dated
/// a little ahead of this node's clock, or a block this node already has. None
/// of these is held against anyone.
///
/// Go: TestABlockFromAnotherBranchOrDatedAheadOfTheClockIsHeldAgainstNobody
#[test]
fn a_block_from_another_branch_or_dated_ahead_of_the_clock_is_held_against_nobody() {
    const STALE: &str = "203.0.113.21";
    const FORK: &str = "203.0.113.22";
    const AHEAD: &str = "203.0.113.23";
    const AGAIN: &str = "203.0.113.24";
    const FIRST_ONE: &str = "203.0.113.25";
    let (mut mined, mut timestamp) = a_chain_of_blocks(2);
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let old_two = mined.tip();
    // A block that stands on block 2, built now and kept back.
    let on_old_two = mined.mine_test_block(timestamp + 45, &test_address("other-branch"), &[], 0);

    // The chain goes another way from block 1: a different block 2 and 3.
    roll_back_checked(&mut mined, 1);
    mined.extend_test_chain(timestamp, &test_address("rival"), &[]);
    timestamp += 45;
    mined.extend_test_chain(timestamp, &test_address("rival"), &[]);
    let got = mined.tip().height;
    assert!(got == 3, "set-up: the chain is at block {got}, want 3");

    // (a) A block from the branch left behind, and a block that is one above
    // the newest and stands on a block this node no longer holds.
    arriving.arrivals.place_wire_block(&old_two, STALE);
    assert!(
        !arriving.near.is_banned(STALE),
        "the sender of a block that is below the newest block was refused; want nobody blamed"
    );
    // A block one above the newest that stands on a block of the branch
    // left behind: the chain goes back to the rival block 2 for this.
    assert!(
        on_old_two.prev_hash == old_two.hash,
        "set-up: the kept-back block does not stand on the old block 2"
    );
    roll_back_checked(&mut mined, 2);
    let rival_two = mined.tip();
    assert!(
        rival_two.hash != old_two.hash,
        "set-up: the rival block 2 is the old block 2"
    );
    let (placed, verdict) = keeper.place_on_tip_judged(&on_old_two);
    use cvn_node::arrivals::Networking;
    arriving
        .near
        .hold_sender_to_block(FORK, on_old_two.height, placed, verdict);
    assert!(
        !placed && verdict == Verdict::NotJudged,
        "a block that stands on a block this node does not hold gave placed {placed}, verdict {verdict:?}; want not placed and NotJudged ({:?})",
        Verdict::NotJudged
    );
    assert!(
        !arriving.near.is_banned(FORK),
        "the sender of a block from another branch was refused; want nobody blamed"
    );
    let got = keeper.judge(&on_old_two);
    assert!(
        got == Verdict::NotJudged,
        "a block from another branch was judged {got:?}; want NotJudged ({:?})",
        Verdict::NotJudged
    );

    // (b) A block on the newest block, dated further ahead than the clock
    // allows. It may be good in a moment, and is not held against its sender.
    let soon = mined.node.clock.unix() + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS + 3600;
    let early = mined.mine_test_block(soon, &test_address("early-bird"), &[], 0);
    let (placed, verdict) = keeper.place_on_tip_judged(&early);
    arriving
        .near
        .hold_sender_to_block(AHEAD, early.height, placed, verdict);
    assert!(
        !placed && verdict == Verdict::NotJudged,
        "a block dated ahead of the clock gave placed {placed}, verdict {verdict:?}; want not placed and NotJudged ({:?})",
        Verdict::NotJudged
    );
    assert!(
        !arriving.near.is_banned(AHEAD),
        "the sender of a block dated ahead of the clock was refused; want nobody blamed"
    );

    // (c) The same sound block, delivered by a second address after the first
    // delivered it and it was stored.
    let next = mined.mine_test_block(timestamp + 90, &test_address("late"), &[], 0);
    arriving.arrivals.place_wire_block(&next, FIRST_ONE);
    assert!(
        mined.tip().hash == next.hash,
        "set-up: the first delivery of the sound block was not stored"
    );
    arriving.arrivals.place_wire_block(&next, AGAIN);
    assert!(
        !(arriving.near.is_banned(AGAIN) || arriving.near.is_banned(FIRST_ONE)),
        "an address was refused for delivering a block this node already holds; want nobody blamed"
    );
    assert!(
        mined.tip().hash == next.hash,
        "the second delivery moved the newest block; want it unchanged"
    );
}

/// Delivering a block that this node places on its chain earns an address a
/// good record for a day. Being refused takes it away. An old record counts
/// for nothing.
///
/// Go: TestTheFirstToDeliverABlockHasAGoodRecordAndARefusalTakesItAway
#[test]
fn the_first_to_deliver_a_block_has_a_good_record_and_a_refusal_takes_it_away() {
    const SENDER: &str = "203.0.113.26";
    let (mut mined, timestamp) = a_chain_of_blocks(1);
    let arriving = arriving(&mined.node.keeper);
    let block = mined.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);
    assert!(
        !arriving.near.has_good_record(SENDER),
        "set-up: the address has a good record before it delivered anything"
    );

    arriving.arrivals.place_wire_block(&block, SENDER);

    assert!(
        mined.tip().hash == block.hash,
        "set-up: the block was not stored"
    );
    assert!(
        arriving.near.has_good_record(SENDER),
        "the address that delivered a block that was stored has no good record; want one"
    );
    arriving.near.ban(SENDER, "test");
    assert!(
        !arriving.near.has_good_record(SENDER),
        "an address that was refused still has a good record; want it taken away"
    );

    // While it is shut out it earns none (round 13, finding 11).
    arriving.near.note_good_block_from(SENDER);
    assert!(
        !arriving.near.has_good_record(SENDER),
        "an address that is shut out was given a good record"
    );

    // A record from before the day it lasts is over counts for nothing.
    arriving.near.forget_standing();
    arriving.near.note_good_block_from(SENDER);
    assert!(
        arriving.near.has_good_record(SENDER),
        "set-up: a record that was just made does not count"
    );
    arriving.near.standing.lock().unwrap().set_good_record_at(
        &limit_key(SENDER),
        Moment::now().plus(-GOOD_RECORD_LASTS - MINUTE),
    );
    assert!(
        !arriving.near.has_good_record(SENDER),
        "a record older than a day still counts; want it to count for nothing"
    );
}
