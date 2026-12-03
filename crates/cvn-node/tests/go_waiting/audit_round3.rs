//! From `audit_round3_test.go`: five tests of the waiting transfers.
//!
//! The Go tests of the table when it is full (`fillPool`, `tryRoom`,
//! `poolCounts`) write entries into the table by hand and call
//! `makeRoomInMempool` for an entry that is never put in. The Rust table
//! lets a test do neither, so the pool is filled with real transfers of the
//! kinds the Go entries stand for, and `Pool::try_room` offers a real
//! transfer and takes it out again if it was let in: what is left is what
//! making room leaves (see `helpers.rs`). Fees are the Go figures in units.

use cvn_core::wire::Transaction;

use crate::common::{cvn, generate_key_pair, signed, test_address};
use crate::helpers::{Kind, a_pool, spendable, transfer};
use crate::node::start_test_node;

/// Round 2.5 finding: with the pool full, a fee of one unit pushed out a
/// fee-less transfer, and 5,000 of them emptied every pool of every fee-less
/// transfer, for next to nothing.
///
/// Go: `TestTheSmallestFeeDoesNotSweepOutFreeTransfers`.
#[test]
fn the_smallest_fee_does_not_sweep_out_free_transfers() {
    // A pool of 10: two places are kept for fee-less transfers of settled coins.
    let mut pool = a_pool();
    pool.fill(10, 2, 0, 8, 5);
    assert!(
        !pool.try_room(Kind::Paid(1)),
        "a fee of one unit pushed a waiting transfer out"
    );
    let (settled, _, paid) = pool.counts();
    assert!(
        settled == 2 && paid == 8,
        "the pool changed: {settled} settled free, {paid} paying"
    );
    // A transfer that pays more than the cheapest paying one takes its place,
    // and the free ones are left alone.
    assert!(
        pool.try_room(Kind::Paid(6)),
        "a transfer paying more than the cheapest waiting found no room"
    );
    let (settled, _, paid) = pool.counts();
    assert!(
        settled == 2 && paid == 7,
        "after making room for a higher fee: {settled} settled free, {paid} paying; want 2 and 7"
    );
}

/// Go: `TestFreeTransfersKeepTheirShareAndNoMore`.
#[test]
fn free_transfers_keep_their_share_and_no_more() {
    // Free transfers of settled coins hold more than their two places.
    let mut pool = a_pool();
    pool.fill(10, 5, 0, 5, 5);
    for i in 0..3 {
        assert!(
            pool.try_room(Kind::Paid(1)),
            "with free transfers over their share, a paying one found no room (round {i})"
        );
        // Go writes a transfer paying 9 into the place made.
        pool.put_in(Kind::Paid(9));
    }
    let (settled, _, _) = pool.counts();
    assert_eq!(
        settled, 2,
        "free transfers were pushed down to {settled} places; their share is 2"
    );
    assert!(
        !pool.try_room(Kind::Paid(1)),
        "a small fee pushed a free transfer out of its reserved share"
    );

    // A free transfer of young coins has no claim, and is the first to go.
    pool.fill(10, 1, 2, 7, 5);
    assert!(
        !pool.try_room(Kind::Young),
        "a fee-less transfer of young coins pushed something out"
    );
    assert!(
        pool.try_room(Kind::Paid(1)),
        "a paying transfer found no room in a pool holding young free ones"
    );
    let (_, young, paid) = pool.counts();
    assert!(
        young == 1 && paid == 7,
        "a young free transfer should have gone first: {young} young, {paid} paying left"
    );
    // A free transfer of settled coins claims its reserved place, first from
    // a young free one, then from the cheapest paying one.
    assert!(
        pool.try_room(Kind::Settled),
        "a settled free transfer could not take a young free one's place"
    );
    assert!(
        pool.try_room(Kind::Settled),
        "with their share not full, a settled free transfer found no room"
    );
    let (_, young, paid) = pool.counts();
    assert!(
        young == 0 && paid == 6,
        "want the last young free and one paying transfer gone: {young} young, {paid} paying left"
    );
}

/// Round 2.5 finding: a sender could not replace their own waiting transfer
/// with one paying more: their node refused it as a double spend.
///
/// Go: `TestAnOwnerCanReplaceTheirWaitingTransferByPayingMore`.
#[test]
fn an_owner_can_replace_their_waiting_transfer_by_paying_more() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    mined.extend_test_chain(mined.network().genesis_timestamp + 60, &owner, &[]);
    let coins = spendable(&mut mined, &owner);
    let build = |fee: &str| transfer(&mined, &key, cvn("10"), cvn(fee), &coins);
    let first = build("0");
    if let Err(error) = keeper.admit_transfer(first.clone()) {
        panic!("{error}");
    }
    let _ = keeper.admit_transfer(build("0"));
    let mut same = build("0");
    same.timestamp += 1; // another transfer of the same coin, paying no more
    let same = signed(mined.network(), same, &key.private_key);
    let refused = keeper.admit_transfer(same);
    assert!(
        refused
            .as_ref()
            .err()
            .is_some_and(|error| error.to_string().contains("higher fee")),
        "a second transfer of the same coin paying no more was not refused for that reason: {refused:?}"
    );
    let better = build("0.01");
    if let Err(error) = keeper.admit_transfer(better.clone()) {
        panic!("a replacement paying more was refused: {error}");
    }
    let old_there = keeper.waiting.holds(&first.id);
    let new_there = keeper.waiting.holds(&better.id);
    let size = keeper.waiting.len();
    assert!(
        !old_there && new_there && size == 1,
        "after replacing: old one waiting {old_there}, new one waiting {new_there}, {size} in the pool"
    );
    // Only the replacement is mined.
    let (chosen, fees) = keeper.transfers_for_block(10);
    assert!(
        chosen.len() == 1 && chosen[0].id == better.id && fees == cvn("0.01"),
        "the miner chose {} transfers with fees {fees}",
        chosen.len()
    );
}

/// Round 2.5 finding: every mining thread checked the whole pool for itself.
///
/// Go: `TestTransfersAreChosenOncePerTip`.
#[test]
fn transfers_are_chosen_once_per_tip() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp;
    for _ in 0..2 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &owner, &[]);
    }
    let coins = spendable(&mut mined, &owner);
    let admit = |coin: usize| {
        let tx: Transaction = transfer(
            &mined,
            &key,
            cvn("1"),
            0,
            std::slice::from_ref(&coins[coin]),
        );
        if let Err(error) = keeper.admit_transfer(tx) {
            panic!("{error}");
        }
    };
    admit(0);
    let tip = mined.tip().hash;
    let (first, _) = keeper.transfers_for_block_on(&tip, 100);
    admit(1);
    let (second, _) = keeper.transfers_for_block_on(&tip, 100);
    assert!(
        first.len() == 1 && second.len() == 1,
        "the same tip moments later: {} then {} transfers chosen; the choice should have been reused",
        first.len(),
        second.len()
    );
    // A new tip means a new choice.
    let (fresh, _) = keeper.transfers_for_block_on("another tip", 100);
    assert_eq!(
        fresh.len(),
        2,
        "for a new tip {} transfers were chosen, want both",
        fresh.len()
    );
}

/// Round 2.5 finding: transfers in blocks that were removed in a
/// reorganisation were dropped, although their senders had been told "sent".
///
/// Go: `TestTransfersInRemovedBlocksGoBackToWaiting`.
#[test]
fn transfers_in_removed_blocks_go_back_to_waiting() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..3 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &owner, &[]);
    }
    let coins = spendable(&mut mined, &owner);
    let tx = transfer(&mined, &key, cvn("10"), cvn("0.1"), &coins);
    mined.extend_test_chain(
        timestamp + 45,
        &test_address("other"),
        std::slice::from_ref(&tx),
    );

    {
        let _still = keeper.hold_still();
        keeper.roll_back_to(3);
    }
    // The transfers go back on a thread of their own.
    keeper.wait_for_background();
    assert!(
        keeper.waiting.holds(&tx.id),
        "the transfer in the removed block was not put back in the pool"
    );
}
