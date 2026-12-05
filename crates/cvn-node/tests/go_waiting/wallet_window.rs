//! From `giving_test.go`, `held_fifth_test.go` and `renew_record_test.go`: the
//! tests of the wallet in a window (Go: `App`, here
//! `cvn_wallet::window::WindowWallet`) that need a node that keeps waiting
//! transfers and mines them into a block.
//!
//! The window wallet is built over the same node as the text wallet of the
//! tests beside these: the node's own pages are served on a port of this
//! machine and the wallet asks them over a real connection (`WalletRig` in
//! `helpers.rs`, whose `window` gives the wallet). Its folder is new, so no
//! saved key of this machine is looked at (Go: `t.Chdir(t.TempDir())`), and
//! its notes of renewals are kept there too.

use cvn_core::amount::format_units;

use crate::common::{cvn, test_address};
use crate::helpers::{
    KEY_QUESTION, WalletRig, forget_waiting_transfers, is_waiting, mine_next, mine_to,
    nothing_created_or_lost, place_next, renewal_of, spendable_not_waiting, start_sweep_node,
    transfers_waiting,
};
use crate::node::start_test_node;
use crate::wallet_gifts::{giving_chain, mine};
use crate::wallet_renewals::wallet_with_one_coin_near_its_date;
use cvn_core::wire::Transaction;

/// One day, in seconds.
const DAY: i64 = 24 * 3600;

/// The window wallet, against a node. With both gift fields empty it sends
/// the ordinary transfer it always sent. With one of them filled it sends
/// nothing. With both it sends one transfer that pays the recipient in full
/// and the gift besides.
///
/// Go: `TestTheWindowWalletGivesOnlyWhenBothFieldsAreFilled`.
#[test]
fn the_window_wallet_gives_only_when_both_fields_are_filled() {
    let (mut mined, key, mut timestamp) = giving_chain(2);
    let owner = key.address.trim().to_string();
    let rig = WalletRig::new(&mined);
    let now = || rig.now;
    let args: Vec<String> = Vec::new();
    let wallet = rig.window(&now, &args);
    let (shop, church) = (test_address("shop"), test_address("church"));

    // (the address to give to, the gift, what the answer must speak of)
    let cases = [
        (church.as_str(), "", "no amount"),
        ("", "1", "no address"),
        ("", "10%", "no address"),
        ("not an address", "1", "not a CVN wallet address"),
        (church.as_str(), "0%", "share to give"),
        (shop.as_str(), "1", "same address"),
        (owner.as_str(), "1", "sent from"),
    ];
    for (gift_to, gift, want_in_the_answer) in cases {
        let answer = wallet.send_with_gift(&shop, "10", "0", gift_to, gift, &key.private_key);
        assert!(
            answer.starts_with("REJECTED") && answer.contains(want_in_the_answer),
            "giving {gift:?} to {gift_to:?} was answered: {answer}"
        );
        let waiting = transfers_waiting(&mined);
        assert!(
            waiting.is_empty(),
            "giving {gift:?} to {gift_to:?} was refused, and {} transfer(s) were sent all the same",
            waiting.len()
        );
    }

    // Both fields empty: the ordinary transfer, with no third party in it.
    let answer = wallet.send_with_gift(&shop, "10", "0", " ", "", &key.private_key);
    assert!(
        answer.starts_with("SUCCESS") && !answer.contains("given"),
        "with no gift named the wallet answered: {answer}"
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.len() == 1
            && waiting[0].outputs.len() == 2
            && waiting[0].outputs[0].recipient.trim() == shop
            && waiting[0].outputs[0].amount.units() == cvn("10")
            && waiting[0].outputs[1].recipient.trim() == owner,
        "with no gift named the wallet sent {waiting:?}; want one transfer paying the recipient 10 and the change back"
    );
    mine(
        &mut mined,
        &mut timestamp,
        std::slice::from_ref(&waiting[0]),
    );

    // Both filled: a tenth of the amount to the address named.
    let answer = wallet.send_with_gift(&shop, "10", "0.01", &church, "10%", &key.private_key);
    assert!(
        answer.starts_with("SUCCESS")
            && answer.contains(&format!(
                "10 CVN to the recipient and 1 CVN given to {church}"
            )),
        "with a gift named the wallet answered: {answer}"
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.len() == 1 && waiting[0].outputs.len() == 3,
        "with a gift named the wallet sent {waiting:?}; want one transfer with three outputs"
    );
    let sent = waiting[0].clone();
    assert!(
        sent.outputs[0].recipient.trim() == shop
            && sent.outputs[0].amount.units() == cvn("10")
            && sent.outputs[1].recipient.trim() == church
            && sent.outputs[1].amount.units() == cvn("1")
            && sent.outputs[2].recipient.trim() == owner
            && sent.fee.units() == cvn("0.01"),
        "the transfer sent is {sent:?}; want 10 to the recipient, 1 given, the change back and a fee of 0.01"
    );
    mine(&mut mined, &mut timestamp, std::slice::from_ref(&sent));
    let (got_shop, got_church, got_owner) = (
        mined.balance_of(&shop),
        mined.balance_of(&church),
        mined.balance_of(&owner),
    );
    assert!(
        got_shop == cvn("20")
            && got_church == cvn("1")
            && got_owner == cvn("100") - cvn("20") - cvn("1") - cvn("0.01"),
        "after both transfers: recipient {}, given {}, sender {}; want 20, 1 and 78.99",
        format_units(got_shop),
        format_units(got_church),
        format_units(got_owner)
    );
    crate::helpers::every_unit_is_there(&mined, "after both transfers");
}

/// What the window wallet shows before a transfer with a gift is sent: the
/// gift as a figure, a share worked out, and all that leaves the wallet. It
/// comes from the program, not from the screen, and needs no key.
///
/// The preview asks no node; the wallet is built over a node all the same,
/// as the wallet is always built over one.
///
/// Go: `TestTheWindowWalletShowsTheGiftInFiguresBeforeSending`.
#[test]
fn the_window_wallet_shows_the_gift_in_figures_before_sending() {
    let mined = start_test_node("devnet");
    let rig = WalletRig::new(&mined);
    let now = || rig.now;
    let args: Vec<String> = Vec::new();
    let wallet = rig.window(&now, &args);
    let (shop, church) = (test_address("shop"), test_address("church"));
    let shown = wallet.gift_preview(&shop, "10", "0.01", &format!(" {church} "), "10%");
    for want in [
        format!("GIFT: 1 CVN will be given to {church}"),
        "in addition to the amount".to_string(),
        "In all 11.01 CVN leaves this wallet".to_string(),
        "10 CVN to the recipient".to_string(),
        "1 CVN given".to_string(),
        "a fee of 0.01 CVN".to_string(),
    ] {
        assert!(
            shown.contains(&want),
            "before sending, the wallet does not say {want:?}: {shown}"
        );
    }
    let shown = wallet.gift_preview(&shop, "20", "", &church, "2.5");
    assert!(
        shown.starts_with("GIFT: 2.5 CVN will be given") && shown.contains("In all 22.5 CVN"),
        "for a gift of 2.5 CVN with 20 sent and no fee the wallet says: {shown}"
    );
    // (the amount, the fee, the address to give to, the gift, what the answer
    // must speak of)
    let cases = [
        ("10", "0", church.as_str(), "", "no amount"),
        ("10", "0", "", "1", "no address"),
        ("10", "0", "", "", "No gift was named"),
        ("10", "0", shop.as_str(), "1", "same address"),
        ("10", "0", church.as_str(), "200%", "share to give"),
        ("ten", "0", church.as_str(), "1", "Enter an amount"),
        ("10", "free", church.as_str(), "1", "The fee must be"),
        ("10", "0", "somewhere", "1", "not a CVN wallet address"),
    ];
    for (amount, fee, gift_to, gift, want_in_the_answer) in cases {
        let shown = wallet.gift_preview(&shop, amount, fee, gift_to, gift);
        assert!(
            shown.starts_with("REJECTED: ") && shown.contains(want_in_the_answer),
            "amount {amount:?}, fee {fee:?}, giving {gift:?} to {gift_to:?}: {shown}; want it refused, speaking of {want_in_the_answer:?}"
        );
    }
}

/// What is typed where the gift's address goes is never shown back when it is
/// not an address. Somebody who pastes their private key there by mistake must
/// not see it on the screen, and a refusal must not be taken for a success
/// because of a word that was typed.
///
/// Go asks the text wallet by calling `textWalletSend(ask, keyReader)` by
/// itself. The Rust menu has no such entry, so it is played through the whole
/// menu (`TextWallet::run`): 2 to send, then the same answers, then 7 to
/// leave. The key is the line typed at the question that begins "Private key,
/// 24 recovery words". The refusal comes at once, before "how much" is asked
/// (as `the_text_wallet_asks_about_a_gift_only_after_the_key` shows for the
/// sender's own address), so the script ends there.
///
/// Go: `TestWhatIsTypedAsAGiftsAddressIsNeverShownBack`.
#[test]
fn what_is_typed_as_a_gifts_address_is_never_shown_back() {
    let (mined, key, _) = giving_chain(1);
    let rig = WalletRig::new(&mined);
    let now = || rig.now;
    let args: Vec<String> = Vec::new();
    let wallet = rig.window(&now, &args);
    let shop = test_address("shop");
    let typed_as_the_address = [
        key.private_key.as_str(),
        "SUCCESS",
        "SUCCESS: sent",
        "a secret nobody should see",
    ];
    for typed in typed_as_the_address {
        for answer in [
            wallet.send_with_gift(&shop, "10", "0", typed, "1", &key.private_key),
            wallet.gift_preview(&shop, "10", "0", typed, "1"),
        ] {
            assert!(
                answer.starts_with("REJECTED: ") && !answer.contains(typed),
                "with {typed:?} typed as the address to give to, the wallet answered: {answer}"
            );
        }
    }
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.is_empty(),
        "{} transfer(s) were sent",
        waiting.len()
    );

    // The text wallet: the same text at its question about a gift. Nothing
    // is sent, and what it prints does not hold what was typed.
    let played = rig.play(&[
        "2",
        &shop,
        "10",
        "0",
        &key.private_key,
        &key.private_key,
        "7",
    ]);
    assert!(
        played.place_of(KEY_QUESTION).is_some() && played.place_of("Give something").is_some(),
        "the text wallet did not ask for the key and then about a gift: {:?}",
        played.asked
    );
    assert!(
        !played.screen.contains(&key.private_key) && played.screen.contains("Nothing was sent"),
        "with the private key typed as the address to give to, the text wallet printed: {}",
        played.screen
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.is_empty(),
        "the text wallet sent {} transfer(s)",
        waiting.len()
    );
}

/// The window wallet's Renew and Combine send with no fee when the screen
/// passes none (the box "pay a fee" unticked), and with the fee named when it
/// passes one.
///
/// Go: `TestTheWindowWalletRenewsAndCombinesFreeUnlessAFeeIsNamed`.
#[test]
fn the_window_wallet_renews_and_combines_free_unless_a_fee_is_named() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let rig = WalletRig::new(&mined);
    let key = crate::common::generate_key_pair();
    let now = || rig.now;
    let args: Vec<String> = Vec::new();
    let wallet = rig.window(&now, &args);
    mine_next(&mut mined, &mut timestamp, &key.address, &[]);
    mine_to(&mut mined, &mut timestamp, 7, &test_address("idle too")); // the owner's coin: 40 with 10 set aside
    // Go: `mineIt`, with `theOneWaiting`.
    let mine_it = |mined: &mut crate::node::Mined, timestamp: &mut i64| -> Transaction {
        let waiting = transfers_waiting(mined);
        assert!(
            waiting.len() == 1,
            "{} transfers are waiting, want one",
            waiting.len()
        );
        let sent = waiting[0].clone();
        place_next(
            mined,
            timestamp,
            &test_address("idle too"),
            std::slice::from_ref(&sent),
        );
        assert!(
            !is_waiting(mined, &sent.id),
            "the transfer is still waiting after it was mined"
        );
        sent
    };

    let answer = wallet.renew("", &key.private_key, "");
    assert!(
        answer.starts_with("SUCCESS") && answer.contains("10 CVN that had been set aside"),
        "renewing with no fee named answered: {answer}"
    );
    let sent = mine_it(&mut mined, &mut timestamp);
    assert!(
        sent.fee.units() == 0 && sent.outputs[0].amount.units() == cvn("50"),
        "renewing with no fee named sent a fee of {} and a new coin of {}; want none and 50",
        format_units(sent.fee.units()),
        format_units(sent.outputs[0].amount.units())
    );
    let answer = wallet.renew("0.25", &key.private_key, "");
    assert!(
        answer.starts_with("SUCCESS"),
        "renewing with a fee of 0.25 answered: {answer}"
    );
    let sent = mine_it(&mut mined, &mut timestamp);
    assert!(
        sent.fee.units() == cvn("0.25") && sent.outputs[0].amount.units() == cvn("49.75"),
        "renewing with a fee of 0.25 sent a fee of {} and a new coin of {}; want 0.25 and 49.75",
        format_units(sent.fee.units()),
        format_units(sent.outputs[0].amount.units())
    );

    // A second coin, so that there is something to combine.
    mine_next(&mut mined, &mut timestamp, &key.address, &[]);
    let answer = wallet.combine("", &key.private_key);
    assert!(
        answer.starts_with("SUCCESS"),
        "combining with no fee named answered: {answer}"
    );
    let sent = mine_it(&mut mined, &mut timestamp);
    assert!(
        sent.fee.units() == 0
            && sent.inputs.len() == 2
            && sent.outputs[0].amount.units() == cvn("99.75"),
        "combining with no fee named sent a fee of {}, {} coins in and a new coin of {}; want none, 2 and 99.75",
        format_units(sent.fee.units()),
        sent.inputs.len(),
        format_units(sent.outputs[0].amount.units())
    );
    mine_next(&mut mined, &mut timestamp, &key.address, &[]);
    let answer = wallet.combine("0.5", &key.private_key);
    assert!(
        answer.starts_with("SUCCESS"),
        "combining with a fee of 0.5 answered: {answer}"
    );
    let sent = mine_it(&mut mined, &mut timestamp);
    assert!(
        sent.fee.units() == cvn("0.5") && sent.outputs[0].amount.units() == cvn("149.25"),
        "combining with a fee of 0.5 sent a fee of {} and a new coin of {}; want 0.5 and 149.25",
        format_units(sent.fee.units()),
        format_units(sent.outputs[0].amount.units())
    );
    let answer = wallet.renew("a lot", &key.private_key, "");
    assert!(
        answer.starts_with("REJECTED"),
        "a fee that is not a number was answered: {answer}"
    );
    nothing_created_or_lost(&mined, "at the end");
}

/// The window wallet's second try. Asked plainly, it says a renewal has not
/// gone through and sends nothing; "again" sends it with the fee the question
/// named; "skip" and "all" renew as usual.
///
/// Go: `TestTheWindowWalletAsksBeforeSendingARenewalAgain`.
#[test]
fn the_window_wallet_asks_before_sending_a_renewal_again() {
    let (mut mined, _, key, rig) = wallet_with_one_coin_near_its_date();
    let owner = key.address.trim().to_string();
    let now_moment = rig.now;
    let now = || rig.now;
    let args: Vec<String> = Vec::new();
    let wallet = rig.window(&now, &args);
    let coins = spendable_not_waiting(&mut mined, &owner);
    let note = |mined: &crate::node::Mined| {
        forget_waiting_transfers(mined);
        rig.record()
            .note_sent(&owner, &[renewal_of(&coins)], 0, now_moment - 4 * DAY)
            .unwrap_or_else(|error| panic!("{error}"));
    };

    // Asked plainly: the question, with the number of transfers and the
    // cost in all, and nothing sent. The fee typed in the form is not
    // what a second try would pay, and the question does not name it.
    note(&mined);
    let answer = wallet.renew("0.5", &key.private_key, "");
    assert!(
        answer.starts_with("NOT THROUGH: ")
            && answer.contains("1 transfer(s)")
            && answer.contains("0.001 CVN each")
            && answer.contains("0.001 CVN in all")
            && !answer.contains("0.5"),
        "asked plainly, the wallet answered {answer:?}"
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.is_empty(),
        "asked plainly, the wallet sent {} transfer(s) before any answer",
        waiting.len()
    );

    // "again", as the screen sends it (with no fee of its own): the fee
    // that the question named.
    let answer = wallet.renew("", &key.private_key, "again");
    let waiting = transfers_waiting(&mined);
    assert!(
        answer.starts_with("SUCCESS: ")
            && waiting.len() == 1
            && waiting[0].fee.units() == cvn_core::renewals::RENEWAL_RETRY_FEE_UNITS,
        "\"again\": answered {answer:?} and sent {} transfer(s); want one paying {} units",
        waiting.len(),
        cvn_core::renewals::RENEWAL_RETRY_FEE_UNITS
    );
    // "again" with nothing waiting to be sent again: refused, nothing sent.
    forget_waiting_transfers(&mined);
    let answer = wallet.renew("", &key.private_key, "again");
    assert!(
        answer.starts_with("REJECTED: ") && transfers_waiting(&mined).is_empty(),
        "\"again\" with no renewal waiting: answered {answer:?}, {} transfer(s) sent",
        transfers_waiting(&mined).len()
    );

    // "skip" and "all": no question; an ordinary renewal with the fee typed.
    for mode in ["skip", "all"] {
        note(&mined);
        let answer = wallet.renew("0.25", &key.private_key, mode);
        let waiting = transfers_waiting(&mined);
        assert!(
            answer.starts_with("SUCCESS: ")
                && waiting.len() == 1
                && waiting[0].fee.units() == cvn("0.25"),
            "{mode:?}: answered {answer:?} and sent {} transfer(s); want an ordinary renewal paying 0.25 CVN",
            waiting.len()
        );
    }
    // With nothing noted, asked plainly: an ordinary renewal at once.
    forget_waiting_transfers(&mined);
    if let Err(error) = std::fs::remove_file(&rig.record().path) {
        assert!(
            error.kind() == std::io::ErrorKind::NotFound,
            "the record could not be removed: {error}"
        );
    }
    let answer = wallet.renew("", &key.private_key, "");
    assert!(
        answer.starts_with("SUCCESS: ") && transfers_waiting(&mined).len() == 1,
        "with nothing noted: answered {answer:?}, {} transfer(s) sent; want an ordinary renewal",
        transfers_waiting(&mined).len()
    );
}
