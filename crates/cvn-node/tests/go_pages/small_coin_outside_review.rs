//! From `small_coin_outside_review_test.go`:
//! `TestAnOwnerSeesAndRenewsACoinSetAsideWholeThroughTheNode`, in part. The
//! file's other tests are of the chain alone, of damaged or hand-written
//! records and of backups; `TestACoinOfAFewUnitsIsSetAsideWholeAndThenTaken` is
//! in `cvn-core\tests\go_sweep\small_coin_outside_review.rs`.

use cvn_core::wallet::build_signed_renewal;

use crate::common::test_address;
use crate::helpers::{
    ask_with, balance_of, get, mine_next, mine_to, pages_of, set_aside_total, text_of,
};
use crate::waiting_helpers::{
    DATED, a_small_coin, held_on_coins, nothing_created_or_lost, spendable, verdict_on_transfer,
    want_coin,
};

/// A coin set aside whole is its owner's, and the node says so to whoever asks:
/// the lists of coins and of addresses, the audit of the address and the total
/// set aside that the newest block reports. The wallet renews it with no fee,
/// the rules accept the renewal, and once it is mined the owner has a new coin
/// of 0.0001 CVN with nothing set aside.
///
/// In part. What the node says is asked of its pages, as in Go. The wallet's
/// own code (`RenewCoinsFromWallet`), which asks the node for the coins over
/// HTTP, builds the renewal and sends it, is not in the Rust program, so: the
/// renewal is built from the coins the node's page gave (`build_signed_renewal`
/// of `cvn_core::wallet`) and sent as a wallet sends it, POSTed to the node's
/// page that takes transfers. What the wallet reports of what it did
/// (`result.CoinsRenewed`, `len(result.Transfers)` and `result.TakenBackUnits`)
/// is left out, as it needs the wallet's code (`RenewCoinsFromWallet` and
/// `RenewResult`). The coin the page lists is checked to be the one coin,
/// all of it set aside, which is what the wallet would take back.
///
/// Go: TestAnOwnerSeesAndRenewsACoinSetAsideWholeThroughTheNode
#[test]
fn an_owner_sees_and_renews_a_coin_set_aside_whole_through_the_node() {
    let (mut mined, mut timestamp, owner) = a_small_coin(10000);
    let keeper = mined.node.keeper.clone();
    let pages = pages_of(&keeper);
    mine_to(&mut mined, &mut timestamp, 7, &test_address("other"));
    want_coin(&mined, "at its first date", &owner.address, 0, 10000, 7);
    let fetch = |path: &str| -> serde_json::Value {
        let answer = get(&pages, path);
        assert!(
            answer.status == 200,
            "{path} answered {}: {}",
            answer.status,
            text_of(&answer)
        );
        serde_json::from_slice(&answer.body)
            .unwrap_or_else(|error| panic!("{path} gave an answer that cannot be read: {error}"))
    };

    let got = balance_of(&mined, &owner.address);
    assert!(
        got == 10000,
        "the owner's balance is {got} units; want 10000, which is set aside and still theirs"
    );
    let spendable_coins = fetch(&format!("/utxos?address={}", owner.address));
    let listed = spendable_coins.as_array().cloned().unwrap_or_default();
    assert!(
        listed.len() == 1
            && listed[0]["amount"].as_i64() == Some(10000)
            && listed[0]["held_units"].as_i64() == Some(10000)
            && listed[0]["sweep_at"].as_i64() == Some(12),
        "/utxos gave {spendable_coins}; want the one coin of 10000 units, all set aside, with block 12 as its date"
    );
    let addresses = fetch("/addresses");
    // UnitsAmount(10000).CVN()
    let want_cvn = 10000_f64 / 100_000_000.0;
    assert!(
        addresses[&owner.address].as_f64() == Some(want_cvn),
        "/addresses shows the owner with {} CVN; want {want_cvn}",
        addresses[&owner.address]
    );
    let audit = fetch(&format!("/audit?address={}", owner.address));
    assert!(
        audit["exists"].as_bool() == Some(true) && audit["balance_units"].as_i64() == Some(10000),
        "/audit gave {audit}; want the address to exist with 10000 units"
    );
    let block = fetch("/block");
    let held = block["held_units"].as_i64().unwrap_or(0);
    assert!(
        held >= 10000 && held == set_aside_total(&mined) && held == held_on_coins(&mined),
        "/block reports {held} units set aside; want at least 10000, as the program counts ({}) and the coins hold ({})",
        set_aside_total(&mined),
        held_on_coins(&mined)
    );

    // Left out: `RenewCoinsFromWallet(privateKey, publicKey, 0, false)` and
    // what it reports. The renewal is built here from the coins as the wallet
    // would have them from the node, and sent to the node's page.
    let coins = spendable(&mut mined, &owner.address);
    let renewal = build_signed_renewal(
        mined.network(),
        &owner.private_key,
        &owner.public_key,
        0,
        &coins,
        DATED,
    )
    .unwrap_or_else(|error| panic!("the wallet could not renew a coin set aside whole: {error}"));
    let sent = ask_with(
        &pages,
        "POST",
        "/transaction",
        "127.0.0.1:50000",
        renewal.to_json().as_bytes(),
    );
    keeper.wait_for_background();
    assert!(
        sent.status == 201,
        "the node did not take the renewal: {} {}",
        sent.status,
        text_of(&sent)
    );
    if let Err(verdict) = verdict_on_transfer(&mined, &renewal) {
        panic!("the rules refuse the wallet's renewal: {verdict}");
    }
    let (chosen, _) = keeper.transfers_for_block(10);
    assert!(
        chosen.len() == 1 && chosen[0].id == renewal.id,
        "a miner would choose {} transfers; want the renewal",
        chosen.len()
    );
    mine_next(&mut mined, &mut timestamp, &test_address("other"), &chosen); // block 8
    want_coin(
        &mined,
        "after the renewal was mined",
        &owner.address,
        10000,
        0,
        8,
    );
    nothing_created_or_lost(&mined, "after the renewal was mined");
}
