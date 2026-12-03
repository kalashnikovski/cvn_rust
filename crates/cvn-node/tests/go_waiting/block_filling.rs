//! From `block_filling_test.go`: all three tests.

use std::collections::{HashMap, HashSet};

use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Transaction;
use cvn_node::waiting::{Candidate, FREE_LANE_MIN_AGE_BLOCKS, fill_block_from_candidates};

use crate::common::{network, test_address};
use crate::helpers::{DATED, count_by_prefix, no_fee, of, waiting};
use crate::node::start_test_node;

/// Go: `fillBlockFromCandidates(candidates, limit, budget, height, lanes)`.
fn fill(
    candidates: Vec<Candidate>,
    limit: usize,
    budget_bytes: i64,
    height: i64,
    lanes: bool,
) -> (Vec<Transaction>, i64) {
    fill_block_from_candidates(
        &network("devnet"),
        candidates,
        limit,
        budget_bytes,
        height,
        lanes,
        FREE_LANE_MIN_AGE_BLOCKS,
    )
}

/// Go: `TestBlockFillingLanes`.
#[test]
fn block_filling_lanes() {
    const HEIGHT: i64 = 10000;
    const LIMIT: usize = 499; // a block has 500 slots; one is the reward transaction
    let settled = HEIGHT - FREE_LANE_MIN_AGE_BLOCKS;
    let young = settled + 1;
    let rising = |i: i64| 1000 + i; // later entries pay more

    // Far more paid and free transfers than fit: four fifths paid, one fifth free.
    let mut crowded = waiting("P", 600, rising, young, 400);
    crowded.extend(waiting("F", 300, no_fee, settled, 400));
    let (chosen, fees) = fill(crowded, LIMIT, 0, HEIGHT, true);
    let counts = count_by_prefix(&chosen);
    assert!(
        chosen.len() == LIMIT && of(&counts, "P") == 400 && of(&counts, "F") == 99,
        "a crowded block holds {} paid and {} free of {}; want 400 and 99 of 499",
        of(&counts, "P"),
        of(&counts, "F"),
        chosen.len()
    );
    // The paid ones are the 400 highest fees; the free ones the 99 that waited longest.
    let want_fees: i64 = (200..600).map(rising).sum();
    assert_eq!(
        fees, want_fees,
        "the fees in the block are {fees}; the 400 highest add up to {want_fees}"
    );
    for tx in &chosen {
        assert!(
            !(tx.id.starts_with('F') && tx.id.as_str() > "F0098"),
            "free transfer {} was taken ahead of ones that waited longer",
            tx.id
        );
    }

    // Space the paid lane does not use goes to free transfers...
    let mut quiet = waiting("P", 10, rising, young, 400);
    quiet.extend(waiting("F", 600, no_fee, settled, 400));
    let (chosen, _) = fill(quiet, LIMIT, 0, HEIGHT, true);
    let counts = count_by_prefix(&chosen);
    assert!(
        of(&counts, "P") == 10 && of(&counts, "F") == 489,
        "with few paid transfers the block holds {} paid and {} free; want 10 and 489",
        of(&counts, "P"),
        of(&counts, "F")
    );
    // ...but space the free lane does not use cannot go to paid ones: by
    // rule at most 400 transfers in a block may pay (see paidTransferLimits),
    // so with no free transfers waiting the last fifth stays empty.
    let (chosen, _) = fill(
        waiting("P", 600, rising, young, 400),
        LIMIT,
        0,
        HEIGHT,
        true,
    );
    assert_eq!(
        chosen.len(),
        400,
        "with no free transfers waiting the block holds {} paid; want the 400 that may pay and no more",
        chosen.len()
    );

    // Fee-less transfers of young coins have no claim on the free lane: they
    // go in only after everything else, into whatever is left.
    let mut mixed = waiting("P", 450, rising, young, 400);
    mixed.extend(waiting("Y", 100, no_fee, young, 400));
    let (chosen, _) = fill(mixed, LIMIT, 0, HEIGHT, true);
    let counts = count_by_prefix(&chosen);
    assert!(
        of(&counts, "P") == 400 && of(&counts, "Y") == 99,
        "young free transfers: the block holds {} paid and {} young free; want 400 (all that may pay) and 99",
        of(&counts, "P"),
        of(&counts, "Y")
    );
    let mut flood = waiting("Y", 600, no_fee, young, 400);
    flood.extend(waiting("F", 50, no_fee, settled, 400));
    let (chosen, _) = fill(flood, LIMIT, 0, HEIGHT, true);
    let counts = count_by_prefix(&chosen);
    assert_eq!(
        of(&counts, "F"),
        50,
        "a flood of young free transfers pushed out settled ones: only {} of 50 got in",
        of(&counts, "F")
    );
    // On a quiet network a fee-less transfer of a young coin still confirms at once.
    let (chosen, _) = fill(waiting("Y", 3, no_fee, young, 400), LIMIT, 0, HEIGHT, true);
    assert_eq!(
        chosen.len(),
        3,
        "with the block nearly empty, {} of 3 young free transfers went in",
        chosen.len()
    );

    // The same split applies to the bytes of a block. Room for 10 transfers
    // of 1,000 bytes: eight paid, two free.
    let mut by_bytes = waiting("P", 50, rising, young, 1000);
    by_bytes.extend(waiting("F", 50, no_fee, settled, 1000));
    let (chosen, _) = fill(by_bytes, LIMIT, 10000, HEIGHT, true);
    let counts = count_by_prefix(&chosen);
    assert!(
        of(&counts, "P") == 8 && of(&counts, "F") == 2,
        "by bytes the block holds {} paid and {} free; want 8 and 2",
        of(&counts, "P"),
        of(&counts, "F")
    );

    // Two transfers spending the same coin never share a block.
    let mut rivals = waiting("P", 2, rising, young, 400);
    rivals[1].spent = rivals[0].spent.clone();
    let (chosen, _) = fill(rivals, LIMIT, 0, HEIGHT, true);
    assert!(
        chosen.len() == 1 && chosen[0].id == "P0001",
        "of two transfers spending one coin the block should hold the higher fee only: {:?}",
        chosen.iter().map(|tx| &tx.id).collect::<Vec<_>>()
    );
}

/// A network that does not record coin ages has no free lane: highest fee first.
///
/// Go: `TestBlockFillingWithoutLanes`.
#[test]
fn block_filling_without_lanes() {
    let mut list = waiting("P", 3, |i| 5 + i, 0, 400);
    list.extend(waiting("F", 3, no_fee, 0, 400));
    let (chosen, fees) = fill(list, 4, 0, 10000, false);
    assert!(
        chosen.len() == 4 && fees == 5 + 6 + 7 && chosen[0].id == "P0002",
        "without lanes the block should be the three paid transfers, highest first, then one free: {:?} (fees {fees})",
        chosen.iter().map(|tx| &tx.id).collect::<Vec<_>>()
    );
}

/// End to end on the launch rules: fee-less transfers of coins older than the
/// free-lane age get in ahead of fee-less transfers of young coins.
///
/// Go: `TestFreeLaneOnAChain`.
#[test]
fn free_lane_on_a_chain() {
    const FREE_LANE_MIN_AGE: i64 = 5;
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    keeper.waiting.set_free_lane_min_age(FREE_LANE_MIN_AGE);
    let key = crate::common::generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp;
    for _ in 0..8 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &owner, &[]);
    }
    mined.follow();
    // coins created at heights 1 to 8
    for coin in mined.shadow.chain.spendable_coins(&owner, &HashSet::new()) {
        let transfer = build_signed_transfer(
            mined.network(),
            &key.private_key,
            &key.public_key,
            &test_address("someone"),
            coin.amount.units(),
            0,
            std::slice::from_ref(&coin),
            DATED,
        )
        .unwrap_or_else(|error| panic!("{error}"));
        if let Err(error) = keeper.admit_transfer(transfer) {
            panic!("mempool refused a transfer: {error}");
        }
    }
    // The next block is #9, so the coins from heights 1 to 4 are old enough.
    let (chosen, fees) = keeper.transfers_for_block(4);
    assert!(
        chosen.len() == 4 && fees == 0,
        "the miner chose {} transfers with fees {fees}; want 4 fee-less ones",
        chosen.len()
    );
    let height = mined.tip().height + 1;
    let mut created = HashMap::new();
    for h in 1..height {
        created.insert(
            keeper.block_at(h).expect("a block").transactions[0]
                .id
                .clone(),
            h,
        );
    }
    for transfer in &chosen {
        let from = created[&transfer.inputs[0].source_tx_id];
        assert!(
            height - from >= FREE_LANE_MIN_AGE,
            "a coin made at height {from} was taken for block #{height} ahead of older ones"
        );
    }
    let block = mined.extend_test_chain(timestamp + 45, &test_address("other"), &chosen);
    assert_eq!(
        block.transactions.len(),
        5,
        "the block holds {} transactions, want the reward and 4 transfers",
        block.transactions.len()
    );
}
