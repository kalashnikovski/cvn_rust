//! From `small_coin_review_test.go`: the two tests that ask the node's running
//! balances. `TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack` is
//! translated in full, on a node; the other is left out. Both are also in
//! `go_waiting\small_coin_review.rs` (the first) and
//! `cvn-core\tests\go_sweep\small_coin_review.rs`, there with the chain's own
//! count of what is set aside in place of the running figure.
//!
//! THE SMALLEST COIN: TESTS ADDED AFTER THE REVIEWERS' LOOK
//!
//! Left out: `TestRivalBlocksAtTheSecondDateOfASmallCoin`, which offers a rival
//! block for a height the node already holds and then reads
//! `SetAsideTotalUnits`. The way into the node for such a block is
//! `Keeper::store`, which is private to the crate (see `held_fifth.rs`). It is
//! in `cvn-core\tests\go_sweep\small_coin_review.rs` on the chain alone.

use cvn_core::amount::format_units;
use cvn_core::wallet::build_signed_renewal;

use crate::common::test_address;
use crate::helpers::{balance_of, mine_next, mine_to, put_back, set_aside_total, take_off};
use crate::waiting_helpers::{
    DATED, a_backup_passes_both_checks, a_small_coin, coin_set_fingerprint, every_stored_coin,
    held_on_coins, is_waiting, nothing_created_or_lost, spendable, the_coin_of,
    verdict_on_transfer, want_coin,
};

/// Removing a block that spent a coin set aside whole puts the coin back as
/// it was: an amount of nought, all of it set aside. The record a block keeps
/// of the coins it spent must hold such a coin like any other. The same for
/// removing that block and the block of the sweep in one go, and for a copy
/// of the chain that holds the block.
///
/// In full. The last part, a copy of the chain (a backup) that must pass the
/// quick check and the full check (`writeBackup`, `checkChainFile`,
/// `replayChainFile`), is `a_backup_passes_both_checks`.
///
/// Go: TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack
#[test]
fn removing_a_block_that_spent_a_small_coin_set_aside_whole_puts_it_back() {
    let (mut mined, mut timestamp, owner) = a_small_coin(10000);
    let key = the_coin_of(&mined, &owner.address).0;
    mine_to(&mut mined, &mut timestamp, 7, &test_address("other"));
    let (at_seven, held_at_seven) = (coin_set_fingerprint(&mined), held_on_coins(&mined));
    want_coin(&mined, "set-up", &owner.address, 0, 10000, 7);

    let coins = spendable(&mut mined, &owner.address);
    let renewal = build_signed_renewal(
        mined.network(),
        &owner.private_key,
        &owner.public_key,
        0,
        &coins,
        DATED,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    mine_next(
        &mut mined,
        &mut timestamp,
        &test_address("other"),
        std::slice::from_ref(&renewal),
    ); // block 8 spends the coin set aside whole
    let (tip, at_eight) = (mined.tip(), coin_set_fingerprint(&mined));
    assert!(
        !every_stored_coin(&mined).contains_key(&key),
        "the spent small coin is still in the coin set"
    );
    want_coin(&mined, "after the renewal", &owner.address, 10000, 0, 8);

    let removed = take_off(&mined, 7);
    assert!(
        removed.len() == 1,
        "removing block 8 took off {} blocks",
        removed.len()
    );
    assert!(
        coin_set_fingerprint(&mined) == at_seven,
        "removing block 8 did not give back the coins of block 7"
    );
    want_coin(&mined, "with block 8 removed", &owner.address, 0, 10000, 7);
    let got = balance_of(&mined, &owner.address);
    assert!(
        got == 10000,
        "with block 8 removed the address shows {} CVN; want 0.0001",
        format_units(got)
    );
    assert!(
        set_aside_total(&mined) == held_at_seven && held_on_coins(&mined) == held_at_seven,
        "with block 8 removed {} is counted as set aside; want {}",
        format_units(set_aside_total(&mined)),
        format_units(held_at_seven)
    );
    nothing_created_or_lost(&mined, "with block 8 removed");
    assert!(
        is_waiting(&mined, &renewal.id),
        "the renewal of the removed block did not go back to waiting"
    );
    if let Err(verdict) = verdict_on_transfer(&mined, &renewal) {
        panic!("with block 8 removed its renewal is no longer good: {verdict}");
    }
    put_back(&mined, &removed);
    assert!(
        mined.tip().hash == tip.hash && coin_set_fingerprint(&mined) == at_eight,
        "putting block 8 back did not give back the same chain and coins"
    );

    // Both blocks in one go: the spending is undone, and then the sweep
    // that set the coin aside.
    let removed = take_off(&mined, 6);
    assert!(
        removed.len() == 2,
        "removing blocks 7 and 8 took off {} blocks",
        removed.len()
    );
    want_coin(
        &mined,
        "with blocks 7 and 8 removed",
        &owner.address,
        10000,
        0,
        2,
    );
    nothing_created_or_lost(&mined, "with blocks 7 and 8 removed");
    put_back(&mined, &removed);
    assert!(
        mined.tip().hash == tip.hash && coin_set_fingerprint(&mined) == at_eight,
        "putting blocks 7 and 8 back did not give back the same chain and coins"
    );

    // A copy of a chain with a block that spent such a coin passes both
    // checks.
    a_backup_passes_both_checks(
        &mined,
        "a backup with a block that spent a small coin set aside whole",
    );
}
