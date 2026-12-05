//! From `small_coin_review_test.go`: two tests, both in full. The
//! others of the file are of the sweep, of backups and of the wallet, and are
//! with those (`cvn-core\tests\go_sweep\small_coin_review.rs`).
//!
//! THE SMALLEST COIN: TESTS ADDED AFTER THE REVIEWERS' LOOK

use cvn_core::wallet::build_signed_renewal;

use crate::common::test_address;
use crate::helpers::{
    DATED, a_backup_passes_both_checks, a_small_coin, coin_set_fingerprint, every_stored_coin,
    held_on_coins, is_waiting, mine_next, mine_to, nothing_created_or_lost, spendable,
    verdict_on_transfer, want_coin,
};
use cvn_core::amount::format_units;

/// Removing a block that spent a coin set aside whole puts the coin back as
/// it was: an amount of nought, all of it set aside. The record a block keeps
/// of the coins it spent must hold such a coin like any other. The same for
/// removing that block and the block of the sweep in one go, and for a copy
/// of the chain that holds the block.
///
/// In full. The last part, a copy of the chain (a backup) that must pass the
/// quick check and the full check (`writeBackup`, `checkChainFile`,
/// `replayChainFile`), is `a_backup_passes_both_checks`. Blocks are put back
/// by placing them one by one, each as a block is placed, which is what
/// `restoreChainLocked` does for them.
///
/// Go: `TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack`.
#[test]
fn removing_a_block_that_spent_a_small_coin_set_aside_whole_puts_it_back() {
    let (mut mined, mut timestamp, owner) = a_small_coin(10000);
    let keeper = mined.node.keeper.clone();
    let key = crate::helpers::the_coin_of(&mined, &owner.address).0;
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

    let removed = {
        let _still = keeper.hold_still();
        keeper.roll_back_to(7)
    };
    assert_eq!(
        removed.len(),
        1,
        "removing block 8 took off {} blocks",
        removed.len()
    );
    assert!(
        coin_set_fingerprint(&mined) == at_seven,
        "removing block 8 did not give back the coins of block 7"
    );
    want_coin(&mined, "with block 8 removed", &owner.address, 0, 10000, 7);
    let got = mined.balance_of(&owner.address);
    assert_eq!(
        got,
        10000,
        "with block 8 removed the address shows {} CVN; want 0.0001",
        format_units(got)
    );
    let set_aside = keeper
        .with_chain(|chain| chain.set_aside_units())
        .expect("the coins can be read");
    assert!(
        set_aside == held_at_seven && held_on_coins(&mined) == held_at_seven,
        "with block 8 removed {} is counted as set aside; want {}",
        format_units(set_aside),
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
    for block in &removed {
        assert!(
            keeper.place_on_tip(block),
            "block #{} was not put back",
            block.height
        );
    }
    assert!(
        mined.tip().hash == tip.hash && coin_set_fingerprint(&mined) == at_eight,
        "putting block 8 back did not give back the same chain and coins"
    );

    // Both blocks in one go: the spending is undone, and then the sweep
    // that set the coin aside.
    let removed = {
        let _still = keeper.hold_still();
        keeper.roll_back_to(6)
    };
    assert_eq!(
        removed.len(),
        2,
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
    for block in &removed {
        assert!(
            keeper.place_on_tip(block),
            "block #{} was not put back",
            block.height
        );
    }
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

/// A transfer left waiting for a small coin is no longer good once the sweep
/// has taken the coin. A miner filling its next block leaves it out, the node
/// stops keeping it, and it is not taken in again.
///
/// Go: `TestAWaitingTransferForASmallCoinTheSweepTakesIsDropped`.
#[test]
fn a_waiting_transfer_for_a_small_coin_the_sweep_takes_is_dropped() {
    let (mut mined, mut timestamp, owner) = a_small_coin(10000);
    let keeper = mined.node.keeper.clone();
    mine_to(&mut mined, &mut timestamp, 11, &test_address("other"));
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
    if let Err(error) = keeper.admit_transfer(renewal.clone()) {
        panic!(
            "set-up: the renewal of a small coin set aside whole was not taken among those waiting: {error}"
        );
    }
    let (chosen, _) = keeper.transfers_for_block(10);
    assert!(
        chosen.len() == 1 && chosen[0].id == renewal.id,
        "set-up: a miner would choose {} transfers; want the renewal",
        chosen.len()
    );
    mine_next(&mut mined, &mut timestamp, &test_address("other"), &[]); // block 12, mined by someone who left it out, takes the coin
    let (chosen, _) = keeper.transfers_for_block(10);
    assert!(
        chosen.is_empty(),
        "a miner would put in {} transfer(s) spending a coin that is gone",
        chosen.len()
    );
    assert!(
        !is_waiting(&mined, &renewal.id),
        "the node still keeps a transfer for a coin the sweep took"
    );
    assert!(
        keeper.admit_transfer(renewal).is_err(),
        "a transfer spending a coin the sweep took was taken among those waiting"
    );
    nothing_created_or_lost(&mined, "at the end");
}
