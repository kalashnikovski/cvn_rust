//! From `held_fifth_test.go`: two tests of the waiting transfers, and the part
//! about waiting of a third. The other tests of the file are of the sweep, of
//! backups, of the wallets and of a damaged file, and are with those.
//!
//! These tests run on a chain where a coin's date is five blocks after it was
//! made or last swept, and read coins as the node holds them.
//!
//! Not here: `TestTheWalletRenewsFreeAndSaysWhatItTakesBack` is in
//! `wallet_renewals.rs` and `TestTheWindowWalletRenewsAndCombinesFreeUnlessAFeeIsNamed`
//! is in `wallet_window.rs`, as they use the wallet (its words, and its
//! window). Left out: `TestThePoolAndACoinWithAFifthSetAside`, which uses the
//! pool.

use cvn_core::wallet::{build_signed_renewal, build_signed_transfer};

use crate::common::{cvn, generate_key_pair, test_address};
use crate::helpers::{
    DATED, block_paying, checked_and_stored, is_waiting, mine_next, mine_to,
    nothing_created_or_lost, spend_stating, spendable, start_sweep_node, verdict_on_transfer,
    want_coin,
};
use cvn_core::wire::Output;

/// Go: `TestATransferSignedBeforeADate`.
#[test]
fn a_transfer_signed_before_a_date() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let keeper = mined.node.keeper.clone();
    let owner = generate_key_pair();
    mine_next(&mut mined, &mut timestamp, &owner.address, &[]);
    mine_to(&mut mined, &mut timestamp, 5, &test_address("idle too"));
    let signed_before_first = spend_stating(&mined, &owner, cvn("50"));
    mine_next(&mut mined, &mut timestamp, &test_address("idle too"), &[]); // block 6: the first date passes
    want_coin(
        &mined,
        "after its first date",
        &owner.address,
        cvn("40"),
        cvn("10"),
        6,
    );
    if let Err(verdict) = verdict_on_transfer(&mined, &signed_before_first) {
        panic!("a transfer signed before the coin's first date was refused after it: {verdict}");
    }

    mine_to(&mut mined, &mut timestamp, 10, &test_address("idle too"));
    let signed_before_second = spend_stating(&mined, &owner, cvn("50"));
    if let Err(verdict) = verdict_on_transfer(&mined, &signed_before_second) {
        panic!("set-up: before the second date the transfer should be good: {verdict}");
    }
    mine_next(&mut mined, &mut timestamp, &test_address("idle too"), &[]); // block 11: the fifth goes to the vault
    want_coin(
        &mined,
        "after its second date",
        &owner.address,
        cvn("32"),
        cvn("8"),
        11,
    );
    assert!(
        verdict_on_transfer(&mined, &signed_before_second).is_err(),
        "a transfer signed for 50 before the second date was accepted after it, when the coin is worth 40"
    );
    assert!(
        keeper.admit_transfer(signed_before_second).is_err(),
        "a node took such a transfer among those waiting"
    );
    // Signed afresh for what the coin is now worth, it is good.
    if let Err(verdict) = verdict_on_transfer(&mined, &spend_stating(&mined, &owner, cvn("40"))) {
        panic!("a transfer for the coin's present worth of 40 was refused: {verdict}");
    }
}

/// Two blocks compete for the place at a coin's date. One holds the owner's
/// renewal and the other does not. Whichever holds the place, the coins and
/// the vault must be exactly what that block alone would have left, with no
/// trace of the block it replaced: at the first date a fifth set aside or
/// not, at the second the fifth gone to the vault or taken back.
///
/// Go: `TestARenewalThatWaitedPastTheSecondDateIsDropped`.
#[test]
fn a_renewal_that_waited_past_the_second_date_is_dropped() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let keeper = mined.node.keeper.clone();
    let owner = generate_key_pair();
    mine_next(&mut mined, &mut timestamp, &owner.address, &[]);
    mine_to(&mut mined, &mut timestamp, 10, &test_address("idle too"));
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
        panic!("set-up: the renewal was not taken among those waiting: {error}");
    }
    let (chosen, _) = keeper.transfers_for_block(10);
    assert!(
        chosen.len() == 1 && chosen[0].id == renewal.id,
        "set-up: a miner filling block 11 would choose {} transfers; want the renewal",
        chosen.len()
    );
    mine_next(&mut mined, &mut timestamp, &test_address("idle too"), &[]); // block 11, mined by someone who left it out
    want_coin(
        &mined,
        "after its second date",
        &owner.address,
        cvn("32"),
        cvn("8"),
        11,
    );
    let (chosen, _) = keeper.transfers_for_block(10);
    assert!(
        chosen.is_empty(),
        "a miner filling block 12 would put in {} transfer(s); the renewal is no longer good and must be left out",
        chosen.len()
    );
    assert!(
        !is_waiting(&mined, &renewal.id),
        "the node still keeps the renewal, which can never be mined now"
    );
    // The block the miner would have built with it is refused.
    timestamp += 45;
    let bad = block_paying(
        &mut mined,
        timestamp,
        &test_address("idle too"),
        vec![Output {
            recipient: test_address("idle too"),
            amount: cvn_core::amount::Amount::from_units(cvn("50")),
        }],
        std::slice::from_ref(&renewal),
    );
    assert!(
        !checked_and_stored(&mined, &bad),
        "a block holding the stale renewal was accepted"
    );
    nothing_created_or_lost(&mined, "at the end");
}

/// Removing a block that spent a coin with a fifth set aside puts the coin
/// back as it was, fifth and all, and the transfer that spent it goes back to
/// waiting and is still good. The transfer here pays a fee and spends an
/// ordinary coin beside the swept one.
///
/// Go: `TestRemovingABlockThatSpentTheCoinPutsItsFifthBack`. This is the part
/// about waiting, which `cvn-core\tests\go_sweep\held_fifth.rs` leaves out:
/// that the payment of the removed block goes back to waiting, and that it is
/// no longer waiting once the block that holds it is put back. The set-up is
/// the Go test's; what the coins are said to be is checked there.
#[test]
fn removing_a_block_that_spent_the_coin_puts_its_fifth_back_the_part_about_waiting() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let keeper = mined.node.keeper.clone();
    let owner = generate_key_pair();
    mine_next(&mut mined, &mut timestamp, &owner.address, &[]); // block 1: the coin that will be swept
    mine_to(&mut mined, &mut timestamp, 6, &test_address("idle too")); // its first date
    mine_next(&mut mined, &mut timestamp, &owner.address, &[]); // block 7: a second coin, with nothing set aside
    let coins = spendable(&mut mined, &owner.address);
    // 80 CVN to a shop with a fee of 1: it takes both coins, each stated at
    // what it is worth to spend.
    let pay = build_signed_transfer(
        mined.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("80"),
        cvn("1"),
        &coins,
        DATED,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    let block = mine_next(
        &mut mined,
        &mut timestamp,
        &test_address("idle too"),
        std::slice::from_ref(&pay),
    ); // block 8
    assert_eq!(
        block.transactions.len(),
        2,
        "block 8 does not hold the payment"
    );

    // Block 8 is removed.
    let removed = {
        let _still = keeper.hold_still();
        keeper.roll_back_to(7)
    };
    // The payment goes back to waiting.
    assert!(
        is_waiting(&mined, &pay.id),
        "the payment of the removed block did not go back to waiting"
    );

    // And put back.
    for block in &removed {
        assert!(
            keeper.place_on_tip(block),
            "block #{} was not put back",
            block.height
        );
    }
    assert!(
        !is_waiting(&mined, &pay.id),
        "the payment is still waiting after the block that holds it was put back"
    );
}
