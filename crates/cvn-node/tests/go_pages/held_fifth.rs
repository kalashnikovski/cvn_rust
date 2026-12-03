//! From `held_fifth_test.go`: the two tests that ask the node's running
//! balances, in full, on a node. Both are also in
//! `cvn-core\tests\go_sweep\held_fifth.rs` (and the part of the second about
//! waiting in `go_waiting\held_fifth.rs`), on a chain alone, with the chain's
//! own count of what is set aside in place of the running figure.
//!
//! Left out of this file, and what each needs that the Rust program does not
//! have:
//!
//! - `TestRivalBlocksAtACoinsDate`: it offers a rival block for a height the
//!   node already holds and reads `SetAsideTotalUnits` after each. The way into
//!   the node for a block that takes the place of one it holds is
//!   `Keeper::store`, which is private to the crate (`place_on_tip` takes only
//!   a block that stands on the newest). A test that stored the block through
//!   the file would have to count the balances itself, which asks nothing of the
//!   node. The test is in `cvn-core\tests\go_sweep\held_fifth.rs` on the chain
//!   alone.
//! - `TestTheWalletRenewsFreeAndSaysWhatItTakesBack` and
//!   `TestTheWindowWalletRenewsAndCombinesFreeUnlessAFeeIsNamed`: they serve
//!   the wallet from the node's pages (`serveTheWallet`) and are of the
//!   wallets' own code sending a transfer over HTTP and saying what it did.

use cvn_core::amount::format_units;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::{build_signed_renewal, build_signed_transfer};

use crate::common::{cvn, generate_key_pair, test_address};
use crate::helpers::{
    balance_of, get, mine_next, mine_to, pages_of, put_back, set_aside_total, take_off, text_of,
};
use crate::waiting_helpers::{
    DATED, coin_set_fingerprint, every_stored_coin, held_on_coins, is_waiting,
    nothing_created_or_lost, spendable, start_sweep_node, the_coin_of, vault_record,
    verdict_on_transfer, want_coin,
};

/// The explorer's figure, and the node's answer that carries it, are the sum
/// of every fifth set aside on a coin.
///
/// Go: TestTheFigureOfAllFifthsSetAside
#[test]
fn the_figure_of_all_fifths_set_aside() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let pages = pages_of(&mined.node.keeper);
    let owner = generate_key_pair();
    mine_next(&mut mined, &mut timestamp, &owner.address, &[]);
    mine_to(&mut mined, &mut timestamp, 12, &test_address("idle too"));
    let sum = |mined: &crate::node::Mined| -> i64 {
        every_stored_coin(mined)
            .values()
            .map(|coin| coin.held_units)
            .sum()
    };
    let answered = |mined: &crate::node::Mined| -> i64 {
        let body = text_of(&get(&pages, "/block"));
        let reply: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        let Some(held) = reply["held_units"].as_i64() else {
            panic!(
                "the node's answer about its newest block does not say what is set aside: {body}"
            );
        };
        let vault = reply["vault_units"].as_i64().unwrap_or(0);
        assert!(
            vault == vault_record(mined),
            "the node answers a vault of {vault} units; its record says {}",
            vault_record(mined)
        );
        held
    };
    let want = sum(&mined);
    assert!(
        want != 0 && set_aside_total(&mined) == want && answered(&mined) == want,
        "set aside on coins: {}; the program's figure is {} and the node answers {}",
        format_units(want),
        format_units(set_aside_total(&mined)),
        format_units(answered(&mined))
    );
    // After a rollback to before any date the figure is nought, and with
    // the blocks put back it is what it was.
    let at_twelve = sum(&mined);
    let removed = take_off(&mined, 5);
    assert!(
        set_aside_total(&mined) == 0 && sum(&mined) == 0 && answered(&mined) == 0,
        "rolled back to before any date, {} is still counted as set aside",
        format_units(set_aside_total(&mined))
    );
    put_back(&mined, &removed);
    assert!(
        set_aside_total(&mined) == at_twelve
            && sum(&mined) == at_twelve
            && answered(&mined) == at_twelve,
        "with the blocks put back the figure is {}; want {} again",
        format_units(set_aside_total(&mined)),
        format_units(at_twelve)
    );

    // A transfer that spends a coin with a fifth set aside takes it back.
    let (_, coin) = the_coin_of(&mined, &owner.address);
    assert!(
        coin.held_units != 0,
        "set-up: the owner's coin should have a fifth set aside"
    );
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
        &test_address("idle too"),
        std::slice::from_ref(&renewal),
    );
    // Block 13 also sweeps other coins; only the sum of what is on coins
    // now is asked of the figure.
    let want = sum(&mined);
    assert!(
        set_aside_total(&mined) == want && answered(&mined) == want,
        "after a renewal: set aside on coins {}; the program's figure is {} and the node answers {}",
        format_units(want),
        format_units(set_aside_total(&mined)),
        format_units(answered(&mined))
    );
    let (_, renewed) = the_coin_of(&mined, &owner.address);
    assert!(
        renewed.held_units == 0 && renewed.amount.units() == coin.amount.units() + coin.held_units,
        "the renewed coin holds {} with {} set aside; want {} and nothing",
        format_units(renewed.amount.units()),
        format_units(renewed.held_units),
        format_units(coin.amount.units() + coin.held_units)
    );
}

/// Removing a block that spent a coin with a fifth set aside puts the coin
/// back as it was, fifth and all, and the transfer that spent it goes back to
/// waiting and is still good. The transfer here pays a fee and spends an
/// ordinary coin beside the swept one.
///
/// Go: TestRemovingABlockThatSpentTheCoinPutsItsFifthBack
#[test]
fn removing_a_block_that_spent_the_coin_puts_its_fifth_back() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    let first = mine_next(&mut mined, &mut timestamp, &owner.address, &[]); // block 1: the coin that will be swept
    mine_to(&mut mined, &mut timestamp, 6, &test_address("idle too")); // its first date
    let second = mine_next(&mut mined, &mut timestamp, &owner.address, &[]); // block 7: a second coin, with nothing set aside
    let swept_key = coin_key(&first.transactions[0].id, 0);
    let plain_key = coin_key(&second.transactions[0].id, 0);
    let coins = every_stored_coin(&mined);
    let (swept, plain) = (coins.get(&swept_key), coins.get(&plain_key));
    assert!(
        swept.is_some_and(|coin| coin.amount.units() == cvn("40") && coin.held_units == cvn("10"))
            && plain.is_some_and(|coin| coin.amount.units() == cvn("50") && coin.held_units == 0),
        "set-up: the owner's coins are {swept:?} and {plain:?}; want 40 with 10 set aside, and 50"
    );
    let got = balance_of(&mined, &owner.address);
    assert!(
        got == cvn("100"),
        "set-up: the owner's address shows {} CVN, want 100",
        format_units(got)
    );

    // 80 CVN to a shop with a fee of 1: it takes both coins, each stated at
    // what it is worth to spend.
    let spendable_coins = spendable(&mut mined, &owner.address);
    let pay = build_signed_transfer(
        mined.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("80"),
        cvn("1"),
        &spendable_coins,
        DATED,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    assert!(
        pay.inputs.len() == 2
            && pay.inputs[0].amount_units == cvn("50")
            && pay.inputs[1].amount_units == cvn("50"),
        "the payment spends {:?}; want both coins, each stated at 50",
        pay.inputs
    );
    let (at_seven, held_at_seven) = (coin_set_fingerprint(&mined), held_on_coins(&mined));
    mine_next(
        &mut mined,
        &mut timestamp,
        &test_address("idle too"),
        std::slice::from_ref(&pay),
    ); // block 8
    let tip = mined.tip();
    assert!(
        tip.transactions.len() == 2,
        "block 8 does not hold the payment"
    );
    let coins = every_stored_coin(&mined);
    assert!(
        !coins.contains_key(&swept_key),
        "the swept coin is still there after it was spent"
    );
    want_coin(
        &mined,
        "after the payment",
        &test_address("shop"),
        cvn("80"),
        0,
        8,
    );
    want_coin(&mined, "after the payment", &owner.address, cvn("19"), 0, 8);
    nothing_created_or_lost(&mined, "after the payment");
    assert!(
        set_aside_total(&mined) == held_on_coins(&mined),
        "after the payment the program counts {} set aside and the coins hold {}",
        format_units(set_aside_total(&mined)),
        format_units(held_on_coins(&mined))
    );
    let at_eight = coin_set_fingerprint(&mined);

    // Block 8 is removed.
    let removed = take_off(&mined, 7);
    assert!(
        coin_set_fingerprint(&mined) == at_seven,
        "removing block 8 did not give back the coins of block 7"
    );
    let coins = every_stored_coin(&mined);
    let back = coins.get(&swept_key);
    assert!(
        back.is_some_and(|back| back.amount.units() == cvn("40")
            && back.held_units == cvn("10")
            && back.age == 6
            && back.recipient == owner.address),
        "with block 8 removed the swept coin reads {back:?}; want 40 with 10 set aside, age 6, its owner's"
    );
    let got = balance_of(&mined, &owner.address);
    assert!(
        got == cvn("100"),
        "with block 8 removed the owner's address shows {} CVN, want 100 again",
        format_units(got)
    );
    assert!(
        set_aside_total(&mined) == held_at_seven && held_on_coins(&mined) == held_at_seven,
        "with block 8 removed {} is counted as set aside; want {} again",
        format_units(set_aside_total(&mined)),
        format_units(held_at_seven)
    );
    nothing_created_or_lost(&mined, "with block 8 removed");
    // The payment goes back to waiting, and is good against the coin with
    // its fifth back on it. (The Go test waits up to ten seconds for the
    // thread that puts it back; `is_waiting` waits for that thread.)
    assert!(
        is_waiting(&mined, &pay.id),
        "the payment of the removed block did not go back to waiting"
    );
    if let Err(verdict) = verdict_on_transfer(&mined, &pay) {
        panic!("with block 8 removed its payment is no longer good: {verdict}");
    }

    // And put back.
    put_back(&mined, &removed);
    assert!(
        mined.tip().hash == tip.hash && coin_set_fingerprint(&mined) == at_eight,
        "putting block 8 back did not give back the same chain and the same coins"
    );
    assert!(
        !is_waiting(&mined, &pay.id),
        "the payment is still waiting after the block that holds it was put back"
    );
}
