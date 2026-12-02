//! Translated from missing_records_test.go: what a node does when a record it
//! keeps beside its blocks is missing or does not fit.

use cvn_core::chain::Verdict;
use cvn_core::records::{height_key, spent_from_json, spent_json};
use cvn_core::transfer::{SpentCoin, coin_key};
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::decode_stored_block;
use cvn_store::Table;

use crate::common::{cvn, generate_key_pair, test_address};
use crate::node::{TestNode, start_sweep_node};

/// Block 1 pays the owner, block 2 spends that coin, and the chain goes on
/// to `height` (Go: `chainWithOneTransfer`).
fn chain_with_one_transfer(height: i64) -> (TestNode, i64) {
    let (mut node, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    node.mine_next(&mut timestamp, &owner.address, &[]);
    let pay = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("10"),
        0,
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    node.mine_next(&mut timestamp, &test_address("other"), &[pay]);
    node.mine_to(&mut timestamp, height, &test_address("other"));
    (node, timestamp)
}

/// Blocks 1 and 2 pay the owner, block 3 spends both coins in one transfer.
/// The tip is block 3 (Go: `chainWithATransferOfTwoCoins`).
fn chain_with_a_transfer_of_two_coins() -> TestNode {
    let (mut node, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    node.mine_next(&mut timestamp, &owner.address, &[]);
    node.mine_next(&mut timestamp, &owner.address, &[]);
    let pay = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("70"),
        0,
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    assert_eq!(
        pay.inputs.len(),
        2,
        "set-up: the transfer should name 2 coins"
    );
    node.mine_next(&mut timestamp, &test_address("other"), &[pay]);
    node
}

/// The record of the coins the block at a height spent, as the file has it.
fn spent_record(node: &TestNode, height: i64) -> Vec<SpentCoin> {
    let raw = node
        .raw_at(Table::Spent, height)
        .unwrap_or_else(|| panic!("set-up: block {height} has no record of the coins it spent"));
    spent_from_json(&raw).expect("set-up: the record can be read")
}

// A. The record of the coins a block spent is gone: the block is not removed,
// since its coins could never be put back.
/// Go: `TestABlockWhoseRecordOfSpentCoinsIsMissingIsNotRemoved`.
#[test]
fn a_block_whose_record_of_spent_coins_is_missing_is_not_removed() {
    let (mut node, _) = chain_with_one_transfer(2);
    assert!(
        node.raw_at(Table::Spent, 2).is_some(),
        "set-up: block 2 has no record of the coins it spent"
    );
    node.delete_at(Table::Spent, 2);
    node.want_rollback_refused(1, "with block 2's record of spent coins missing");
}

// B. A record of spent coins that does not fit its block.
/// Go: `TestARecordOfSpentCoinsThatDoesNotFitItsBlockStopsTheRollback`.
#[test]
fn a_record_of_spent_coins_that_does_not_fit_its_block_stops_the_rollback() {
    type Change = fn(Vec<SpentCoin>) -> Vec<SpentCoin>;
    let cases: [(&str, Change); 4] = [
        ("one coin of two left out", |mut records| {
            records.truncate(1);
            records
        }),
        ("a coin named by another key", |mut records| {
            records[1].key = coin_key("TX_made_up", 0);
            records
        }),
        ("two coins in the other order", |mut records| {
            records.swap(0, 1);
            records
        }),
        (
            "a coin added that the block did not spend",
            |mut records| {
                records.push(SpentCoin {
                    key: coin_key("TX_made_up", 0),
                    coin: records[0].coin.clone(),
                });
                records
            },
        ),
    ];
    for (name, change) in cases {
        let mut node = chain_with_a_transfer_of_two_coins();
        let records = spent_record(&node, 3);
        assert_eq!(
            records.len(),
            2,
            "set-up: block 3 should have 2 spent coins on record"
        );
        node.put_at(Table::Spent, 3, spent_json(&change(records)));
        node.want_rollback_refused(1, name);
    }

    // A record present for a block that spent nothing.
    let mut node = chain_with_a_transfer_of_two_coins();
    let raw = node.raw_at(Table::Spent, 3).expect("block 3 spent coins");
    node.put_at(Table::Spent, 2, raw);
    node.want_rollback_refused(
        1,
        "with a record of spent coins under block 2, which spent nothing",
    );
}

// C. A block that cannot be read, or is gone, stops the whole rollback.
/// Go: `TestABlockThatCannotBeReadOrIsMissingStopsTheRollback`.
#[test]
fn a_block_that_cannot_be_read_or_is_missing_stops_the_rollback() {
    // A block that cannot be decoded.
    let (mut node, _) = chain_with_one_transfer(3);
    node.put_at(Table::Blocks, 2, "{");
    node.want_rollback_refused(1, "with block 2 unreadable");

    // A block missing in the middle.
    let (mut node, _) = chain_with_one_transfer(3);
    node.delete_at(Table::Blocks, 2);
    node.want_rollback_refused(0, "with block 2 missing");
    // Block 3 is still stored, and its coins are still there.
    assert!(
        node.raw_at(Table::Blocks, 3).is_some(),
        "block 3 was taken off though the rollback was refused"
    );
    assert_eq!(node.tip().height, 3, "the newest block");
}

// D. On a network that sweeps, every block has a sweep record, an empty list
// where the sweep touched no coin.
/// Go: `TestEveryBlockOfASweepingChainHasASweepRecordAndAnEmptyOneIsAnEmptyList`.
#[test]
fn every_block_of_a_sweeping_chain_has_a_sweep_record_and_an_empty_one_is_an_empty_list() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_next(&mut timestamp, &test_address("idle"), &[]);
    node.mine_to(&mut timestamp, 8, &test_address("other"));
    for height in 1..=8 {
        let Some(raw) = node.raw_at(Table::Sweeps, height) else {
            panic!("block {height} has no sweep record");
        };
        // Coins are first due five blocks after they are made.
        let touched = height >= 6;
        assert!(
            touched != (raw == b"[]"),
            "block {height}: the sweep {} and its record is {}",
            if touched {
                "touched a coin"
            } else {
                "touched nothing"
            },
            String::from_utf8_lossy(&raw)
        );
    }
}

// E. A sweep record that is missing stops the rollback, whether the sweep
// touched a coin or not.
/// Go: `TestABlockWhoseSweepRecordIsMissingIsNotRemoved`.
#[test]
fn a_block_whose_sweep_record_is_missing_is_not_removed() {
    for (name, missing, to, touched_coins) in [
        ("a sweep that touched a coin", 6, 5, true),
        ("a sweep that touched nothing", 3, 2, false),
    ] {
        let (mut node, mut timestamp) = start_sweep_node();
        node.mine_next(&mut timestamp, &test_address("idle"), &[]);
        node.mine_to(&mut timestamp, 6, &test_address("other"));
        let raw = node.raw_at(Table::Sweeps, missing);
        assert!(
            raw.as_ref()
                .is_some_and(|raw| (raw != b"[]") == touched_coins),
            "set-up, {name}: the record at {missing} is {raw:?}"
        );
        node.delete_at(Table::Sweeps, missing);
        node.want_rollback_refused(
            to,
            &format!("with the sweep record of block {missing} missing"),
        );
    }
}

// F. Going forward: the next block sweeps what the block one interval back
// made, and needs that block and its sweep record.
/// Go: `TestABlockIsRefusedWhenWhatItsSweepNeedsIsMissing`.
#[test]
fn a_block_is_refused_when_what_its_sweep_needs_is_missing() {
    type Remove = fn(&mut TestNode);
    let cases: [(&str, Remove); 3] = [
        (
            "the sweep record of the block one interval back is missing",
            |node| node.delete_at(Table::Sweeps, 2),
        ),
        ("the block one interval back is missing", |node| {
            node.delete_at(Table::Blocks, 2)
        }),
        ("the block one interval back cannot be read", |node| {
            node.put_at(Table::Blocks, 2, "{")
        }),
    ];
    for (name, remove) in cases {
        let (mut node, mut timestamp) = start_sweep_node();
        node.mine_next(&mut timestamp, &test_address("idle"), &[]);
        node.mine_to(&mut timestamp, 6, &test_address("other"));
        // Block 7 is due to sweep what block 2 made.
        timestamp += 45;
        let next = node.mine_test_block(timestamp, &test_address("other"), &[], 0);
        remove(&mut node);
        let before = node.state();
        assert!(
            node.validates(&next),
            "{name}: block 7 is not judged sound on its own, so this test would prove nothing about the store"
        );
        let refusal = node
            .try_store(next)
            .expect_err("block 7 was stored though what its sweep needs is missing");
        assert!(
            refusal.is_own_damage(),
            "{name}: the block was refused as if it were at fault: {refusal}"
        );
        node.want_nothing_changed(&before, "after the refused block");
    }
}

// G. A rival for the newest block's place is judged against the coins as they
// were before that block, which the record of its spent coins gives.
/// Go: `TestARivalBlockIsRefusedWhenTheTipsRecordOfSpentCoinsIsMissing`.
#[test]
fn a_rival_block_is_refused_when_the_tips_record_of_spent_coins_is_missing() {
    let (mut node, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    node.mine_next(&mut timestamp, &owner.address, &[]);
    // The rival is built while block 1 is the tip: same parent as block 2.
    let rival = node.mine_test_block(timestamp + 46, &test_address("rival"), &[], 0);
    let pay = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("10"),
        0,
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    node.mine_next(&mut timestamp, &test_address("other"), &[pay]);

    assert!(
        node.validates(&rival),
        "set-up: a sound rival for block 2 was refused with every record in place"
    );
    node.delete_at(Table::Spent, 2);
    let before = node.state();
    // The Go test asks only that the rival is not accepted. The node must
    // also say why: its own file, not the block.
    assert_eq!(
        node.judge(&rival),
        Verdict::OwnDamage,
        "a rival judged without the record of what block 2 spent"
    );
    // Why the store refuses it depends on which of the two blocks has the
    // lower identifier: the tie-break is asked before any record is read.
    assert!(!node.store(rival), "the rival was stored");
    node.want_nothing_changed(&before, "after the refused rival");
}

// G, directly: the coins as they were before the newest block cannot be
// worked out from a record that is missing.
/// Go: `TestTheCoinsBeforeABlockCannotBeWorkedOutFromAMissingRecord`. The Go
/// test asks `lookupWithBlockUndone` for the whole view; here a node is asked
/// for one coin as it stood before its newest block, which needs the same
/// records.
#[test]
fn the_coins_before_a_block_cannot_be_worked_out_from_a_missing_record() {
    let any_coin = coin_key("TX_any", 0);

    // The record of spent coins.
    let (mut node, _) = chain_with_one_transfer(2);
    assert_eq!(node.node().coin_before_newest(&any_coin), Ok(None));
    node.delete_at(Table::Spent, 2);
    assert!(
        node.node().coin_before_newest(&any_coin).is_err(),
        "the coins before block 2 were worked out without its record of spent coins"
    );

    // A record of spent coins that names another coin.
    let (mut node, _) = chain_with_one_transfer(2);
    let mut records = spent_record(&node, 2);
    records[0].key = coin_key("TX_made_up", 0);
    node.put_at(Table::Spent, 2, spent_json(&records));
    assert!(
        node.node().coin_before_newest(&any_coin).is_err(),
        "the coins before block 2 were worked out from a record naming another coin"
    );

    // The record of a sweep.
    let (mut node, _) = chain_with_one_transfer(6);
    assert_eq!(node.node().coin_before_newest(&any_coin), Ok(None));
    node.delete_at(Table::Sweeps, 6);
    assert!(
        node.node().coin_before_newest(&any_coin).is_err(),
        "the coins before block 6 were worked out without its sweep record"
    );
}

// H. If the block already stored at a height cannot be read, nothing says
// whether a block for that height is "the same again", so it is not saved.
/// Go: `TestASaveAtAHeightWhoseStoredBlockCannotBeReadIsRefused`.
#[test]
fn a_save_at_a_height_whose_stored_block_cannot_be_read_is_refused() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    // A rival for block 2, built while block 1 is the tip.
    let rival = node.mine_test_block(timestamp + 46, &test_address("rival"), &[], 0);
    node.mine_next(&mut timestamp, &test_address("other"), &[]); // the block that is stored at 2
    node.put_at(Table::Blocks, 2, "{");
    let before = node.state();
    let refusal = node
        .try_store(rival)
        .expect_err("a block was saved at a height whose stored block cannot be read");
    assert!(
        refusal.is_own_damage(),
        "refused as if the block were at fault: {refusal}"
    );
    node.want_nothing_changed(&before, "after the refused save");
    assert_eq!(
        node.raw(Table::Blocks, height_key(2)).as_deref(),
        Some(&b"{"[..]),
        "the block stored at 2 should be left as it was"
    );
}

// A coin that is due at a block's sweep and cannot be read is not passed
// over as if it were not there: the block is refused.
/// Go: `TestABlockIsRefusedWhenACoinDueAtItsSweepCannotBeRead`.
#[test]
fn a_block_is_refused_when_a_coin_due_at_its_sweep_cannot_be_read() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_next(&mut timestamp, &test_address("idle"), &[]);
    node.mine_to(&mut timestamp, 6, &test_address("other"));
    // Block 7 is due to sweep the coin that block 2 made.
    timestamp += 45;
    let next = node.mine_test_block(timestamp, &test_address("other"), &[], 0);
    let block2 = decode_stored_block(&node.raw_at(Table::Blocks, 2).expect("block 2"))
        .expect("block 2 can be read");
    let key = coin_key(&block2.transactions[0].id, 0);
    assert!(
        node.raw(Table::Coins, &key).is_some(),
        "set-up: block 2's reward coin is not there"
    );
    node.put(Table::Coins, &key, "{");
    let before = node.state();
    assert!(
        node.validates(&next),
        "block 7 is not judged sound on its own, so this test would prove nothing about the store"
    );
    let refusal = node
        .try_store(next)
        .expect_err("block 7 was stored though a coin due at its sweep cannot be read");
    assert!(
        refusal.is_own_damage(),
        "refused as if the block were at fault: {refusal}"
    );
    node.want_nothing_changed(&before, "after the refused block");
}
