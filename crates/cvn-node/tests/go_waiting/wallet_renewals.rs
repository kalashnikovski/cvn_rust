//! From `renew_record_test.go`: the tests of the wallet's renewals that need a
//! node that keeps waiting transfers and mines them into a block: a renewal
//! that is noted, goes through or does not, and is sent again.
//!
//! The renewals of the wallet are sent to a chain's node as the Go tests send
//! them: the node's own pages are served on a port of this machine and the
//! wallet asks them over a real connection (see `WalletRig` in `helpers.rs`).
//! The wallet's clock, `Wallet.now`, is the moment the node's own clock shows
//! (the Go tests' `time.Now()`), and the "days ago" of a test is that moment
//! with so many seconds taken off or put on.
//!
//! The window wallet's test of a renewal sent again,
//! `TestTheWindowWalletAsksBeforeSendingARenewalAgain`, is in `wallet_window.rs`
//! (`WindowWallet::renew`, built over the same rig).
//! `TestTheRecordOfRenewalsKeepsOnlyTheNewestNotes` needs no node and is in
//! `cvn-wallet\tests\go_wallet\renew_record.rs`.

use std::collections::HashSet;

use cvn_core::economics::{TX_MAX_INPUTS, TX_MAX_OUTPUTS, TX_MAX_PER_BLOCK};
use cvn_core::renewals::{RENEWAL_RECORD_FILE, RENEWAL_RETRY_AFTER, RENEWAL_RETRY_FEE_UNITS};
use cvn_core::transfer::coin_key;
use cvn_node::waiting::WAITING_MAX_TRANSACTIONS;
use cvn_wallet::record::RenewalRecord;

use crate::common::{TestKey, cvn, generate_key_pair, test_address};
use crate::helpers::{
    KEY_QUESTION, WalletRig, forget_waiting_transfers, mine_next, mine_to, nothing_created_or_lost,
    place_next, renewal_of, spendable, spendable_not_waiting, start_sweep_node, transfers_waiting,
    vault_record, want_coin,
};
use crate::node::{Mined, start_test_node};
use crate::paid_share::spend;

/// One day, in seconds.
const DAY: i64 = 24 * 3600;

/// The bytes of the record, to show that looking at it changed nothing (Go:
/// `recordAsWritten`).
fn record_as_written(record: &RenewalRecord) -> String {
    match std::fs::read(&record.path) {
        Ok(raw) => String::from_utf8_lossy(&raw).into_owned(),
        Err(error) => panic!("the record could not be read: {error}"),
    }
}

/// Starts a chain on which a coin's date is five blocks after it is made,
/// serves a wallet's requests from it, and gives a new wallet one coin (Go:
/// `walletWithOneCoinNearItsDate`). The wallet's notes of renewals are kept
/// in the folder of the rig (Go: `keepRenewalNotesIn`).
pub fn wallet_with_one_coin_near_its_date() -> (Mined, i64, TestKey, WalletRig) {
    let (mut mined, mut timestamp) = start_sweep_node();
    let rig = WalletRig::new(&mined);
    let key = generate_key_pair();
    mine_next(&mut mined, &mut timestamp, &key.address, &[]); // block 1: the coin
    mine_next(&mut mined, &mut timestamp, &test_address("other"), &[]);
    (mined, timestamp, key, rig)
}

/// End to end, against a chain: a renewal sent free is written down; if the
/// network drops it, the wallet sends it again with a fee after three days,
/// and not before; once it is mined there is nothing more to offer. A renewal
/// sent with a fee from the start is not written down.
///
/// Go: `TestARenewalThatDidNotGoThroughIsSentAgainWithAFee`.
#[test]
fn a_renewal_that_did_not_go_through_is_sent_again_with_a_fee() {
    let (mut mined, mut timestamp, key, rig) = wallet_with_one_coin_near_its_date();
    let owner = key.address.trim().to_string();
    let began = rig.now;
    let now = || rig.now;
    let record = rig.record();
    let wallet = rig.wallet(record.clone(), &now);

    // A renewal with no fee, as the wallet sends it.
    let (result, stopped) = wallet.renew_coins(&key.private_key, &key.public_key, 0, false);
    assert!(
        stopped.is_ok()
            && result.transfers.len() == 1
            && result.note_problem.is_none()
            && !result.sent_again,
        "the renewal: {} transfers, err {:?}, note problem {:?}, marked as a second try {}",
        result.transfers.len(),
        stopped,
        result.note_problem,
        result.sent_again
    );
    let free = result.transfers[0].clone();
    assert!(
        free.fee.units() == 0,
        "the renewal pays a fee of {} units, want none",
        free.fee.units()
    );
    let notes = record.notes();
    assert!(
        notes.len() == 1
            && notes[0].address == owner
            && notes[0].fee_units == 0
            && notes[0].coins.len() == 1
            && notes[0].coins[0] == coin_key(&free.inputs[0].source_tx_id, free.inputs[0].index),
        "after a free renewal the wallet's notes are {notes:?}"
    );

    // The network never mines it and, after two hours, forgets it.
    forget_waiting_transfers(&mined);
    let coins = spendable_not_waiting(&mut mined, &owner);
    assert!(
        coins.len() == 1,
        "set-up: the coin should be as it was; the wallet holds {}",
        coins.len()
    );

    // Two days on: too soon. Nothing is sent.
    let (again, stopped) = wallet.renew_again(
        &key.private_key,
        &key.public_key,
        RENEWAL_RETRY_FEE_UNITS,
        began + 2 * DAY,
    );
    assert!(
        stopped.is_err() && again.transfers.is_empty(),
        "two days on the wallet sent the renewal again ({} transfers, err {:?})",
        again.transfers.len(),
        stopped
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.is_empty(),
        "two days on, {} transfers were handed to the node",
        waiting.len()
    );

    // Three days and an hour on: it is sent again. No fee is named, so it
    // is the one the wallet proposes.
    let later = began + RENEWAL_RETRY_AFTER + 3600;
    let (again, stopped) = wallet.renew_again(&key.private_key, &key.public_key, 0, later);
    assert!(
        stopped.is_ok()
            && again.transfers.len() == 1
            && again.note_problem.is_none()
            && again.sent_again,
        "the second try: {} transfers, err {:?}, note problem {:?}, marked as a second try {}",
        again.transfers.len(),
        stopped,
        again.note_problem,
        again.sent_again
    );
    let summary = again.summary(&record.shown_path());
    assert!(
        summary.contains("Only the renewal that had not gone through was sent again"),
        "the summary of a second try does not say that other coins were not renewed: {summary:?}"
    );
    let paid = again.transfers[0].clone();
    assert!(
        paid.fee.units() == RENEWAL_RETRY_FEE_UNITS
            && paid.inputs[0].source_tx_id == free.inputs[0].source_tx_id,
        "the second try pays {} units and spends {}; want {} and the same coin",
        paid.fee.units(),
        paid.inputs[0].source_tx_id,
        RENEWAL_RETRY_FEE_UNITS
    );
    assert!(
        paid.outputs.len() == 1
            && paid.outputs[0].recipient.trim() == owner
            && paid.outputs[0].amount.units() == cvn("50") - RENEWAL_RETRY_FEE_UNITS,
        "the second try's outputs are {:?}; want the whole coin less the fee, back to its owner",
        paid.outputs
    );
    let notes = record.notes();
    assert!(
        notes.len() == 1 && notes[0].sent == later && notes[0].fee_units == RENEWAL_RETRY_FEE_UNITS,
        "after the second try the notes are {notes:?}; want it noted afresh with its fee"
    );

    // A miner takes it. Later still, there is nothing to offer.
    let (chosen, fees) = mined.node.keeper.transfers_for_block(TX_MAX_PER_BLOCK - 1);
    assert!(
        chosen.len() == 1 && chosen[0].id == paid.id && fees == RENEWAL_RETRY_FEE_UNITS,
        "the miner chose {} transfers with fees {fees}; want the second try",
        chosen.len()
    );
    place_next(&mut mined, &mut timestamp, &test_address("other"), &chosen);
    let coins = spendable_not_waiting(&mut mined, &owner);
    assert!(
        coins.len() == 1 && coins[0].tx_id == paid.id,
        "after the block the wallet holds {coins:?}; want the one renewed coin"
    );
    let waiting = record.not_gone_through(&owner, &coins, later + 10 * DAY);
    assert!(
        !waiting.any(),
        "after the renewal was mined, {} coins are still offered",
        waiting.coins.len()
    );

    // A renewal that pays a fee from the start is not written down: the
    // reminder begins with the free ones.
    let before = record_as_written(&record);
    let (with_fee, stopped) = wallet.renew_coins(&key.private_key, &key.public_key, 1000, true);
    assert!(
        stopped.is_ok() && with_fee.transfers.len() == 1,
        "a renewal with a fee: {} transfers, err {:?}",
        with_fee.transfers.len(),
        stopped
    );
    let after = record_as_written(&record);
    assert!(
        after == before,
        "a renewal sent with a fee was written down:\n{after}"
    );
}

/// A renewal goes through even when the wallet cannot write its note of it,
/// and the owner is told which file could not be written.
///
/// Go: `TestARenewalIsSentEvenIfItsNoteCannotBeWritten`.
#[test]
fn a_renewal_is_sent_even_if_its_note_cannot_be_written() {
    let (mined, _, key, rig) = wallet_with_one_coin_near_its_date();
    // Go: `renewalRecordFile = filepath.Join(t.TempDir(), "no such folder", "wallet_renewals.json")`.
    let record = RenewalRecord {
        path: rig
            .folder
            .path()
            .join("no such folder")
            .join(RENEWAL_RECORD_FILE),
    };
    let now = || rig.now;
    let wallet = rig.wallet(record.clone(), &now);
    let (result, stopped) = wallet.renew_coins(&key.private_key, &key.public_key, 0, false);
    assert!(
        stopped.is_ok() && result.transfers.len() == 1,
        "the renewal: {} transfers, err {:?}; it should have been sent",
        result.transfers.len(),
        stopped
    );
    assert!(
        transfers_waiting(&mined).len() == 1,
        "the renewal did not reach the node"
    );
    assert!(
        result.note_problem.is_some(),
        "the wallet could not write its note and did not say so"
    );
    let summary = result.summary(&record.shown_path());
    let shown = std::path::Path::new("no such folder")
        .join(RENEWAL_RECORD_FILE)
        .display()
        .to_string();
    assert!(
        summary.contains("could not write its note")
            && summary.contains(&shown)
            && summary.contains("Renewed 1 coin(s)"),
        "what the owner is told: {summary:?}"
    );
}

/// A wallet with more coins than one transfer spends: a renewal is several
/// transfers. Every coin of every transfer is noted. If the node refuses one
/// part-way, what was sent is still noted and the owner is told where it
/// stopped. A second try sends them all again, far from their date though
/// they are.
///
/// Go: `TestARenewalOfManyCoinsIsNotedAndSentAgainWhole`.
#[test]
fn a_renewal_of_many_coins_is_noted_and_sent_again_whole() {
    let mut mined = start_test_node("devnet"); // the launch figures: a coin's date is seven years off
    let rig = WalletRig::new(&mined);
    let key = generate_key_pair();
    let owner = key.address.trim().to_string();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..5 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &owner, &[]);
    }
    let cuts: Vec<_> = spendable(&mut mined, &owner)
        .iter()
        .map(|coin| spend(&mined, &key, coin, TX_MAX_OUTPUTS, 0))
        .collect();
    timestamp += 45;
    mined.extend_test_chain(timestamp, &test_address("a miner"), &cuts);
    let held = spendable_not_waiting(&mut mined, &owner).len();
    assert!(
        held == 250,
        "set-up: the wallet holds {held} coins, want 250"
    );
    let began = rig.now;
    let now = || rig.now;
    let record = rig.record();
    let wallet = rig.wallet(record.clone(), &now);

    // The node has room for one waiting transfer only, so it takes the
    // first of the two and refuses the second.
    mined.node.keeper.waiting.set_max(1);
    let (result, stopped) = wallet.renew_coins(&key.private_key, &key.public_key, 0, true);
    assert!(
        stopped.is_err() && result.transfers.len() == 1 && result.coins_renewed == TX_MAX_INPUTS,
        "with room for one transfer: {} sent, {} coins, err {:?}; want one transfer of {TX_MAX_INPUTS} coins and the refusal of the second",
        result.transfers.len(),
        result.coins_renewed,
        stopped
    );
    let notes = record.notes();
    assert!(
        notes.len() == 1 && notes[0].coins.len() == TX_MAX_INPUTS,
        "after a renewal that stopped part-way there are {} notes; want one, of the {TX_MAX_INPUTS} coins that were sent and no others",
        notes.len()
    );
    let sent_coins: HashSet<String> = result.transfers[0]
        .inputs
        .iter()
        .map(|input| coin_key(&input.source_tx_id, input.index))
        .collect();
    for coin in &notes[0].coins {
        assert!(
            sent_coins.contains(coin),
            "the note names coin {coin}, which was not in the transfer that was sent"
        );
    }

    // With room again, the whole wallet: two transfers, 250 coins noted.
    mined.node.keeper.waiting.set_max(WAITING_MAX_TRANSACTIONS);
    forget_waiting_transfers(&mined);
    let (result, stopped) = wallet.renew_coins(&key.private_key, &key.public_key, 0, true);
    assert!(
        stopped.is_ok() && result.transfers.len() == 2 && result.coins_renewed == 250,
        "the whole renewal: {} transfers, {} coins, err {:?}; want 2 and 250",
        result.transfers.len(),
        result.coins_renewed,
        stopped
    );
    let noted: usize = record.notes().iter().map(|note| note.coins.len()).sum();
    assert!(
        noted == 250,
        "{noted} coins are noted, want all 250, each once"
    );

    // The network drops both. Three days on, the wallet asks about all 250
    // as two transfers, and a second try sends two transfers that pay.
    forget_waiting_transfers(&mined);
    let later = began + RENEWAL_RETRY_AFTER + 3600;
    let coins = spendable_not_waiting(&mut mined, &owner);
    let waiting = record.not_gone_through(&owner, &coins, later);
    assert!(
        waiting.coins.len() == 250 && waiting.transfers() == 2,
        "three days on: {} coins waiting as {} transfers; want 250 as 2",
        waiting.coins.len(),
        waiting.transfers()
    );
    let question = waiting.question(waiting.proposed_fee_units());
    assert!(
        question.contains("2 transfer(s)") && question.contains("0.002 CVN in all"),
        "the question asked: {question:?}"
    );
    let (again, stopped) = wallet.renew_again(&key.private_key, &key.public_key, 0, later);
    assert!(
        stopped.is_ok() && again.transfers.len() == 2 && again.coins_renewed == 250,
        "the second try: {} transfers, {} coins, err {:?}; want 2 and 250",
        again.transfers.len(),
        again.coins_renewed,
        stopped
    );
    let mut spent: HashSet<String> = HashSet::new();
    for tx in &again.transfers {
        assert!(
            tx.fee.units() == RENEWAL_RETRY_FEE_UNITS,
            "a transfer of the second try pays {} units, want {RENEWAL_RETRY_FEE_UNITS}",
            tx.fee.units()
        );
        for input in tx.inputs.iter() {
            spent.insert(coin_key(&input.source_tx_id, input.index));
        }
    }
    assert!(
        spent.len() == 250,
        "the second try spends {} different coins, want all 250",
        spent.len()
    );
}

/// The text wallet's second try: it shows what would be sent and what it
/// costs in all, and sends only on a plain yes.
///
/// Go calls `textWalletRenewAgain(ask, ...)` by itself, with each answer given
/// by a function, and learns from what it gives back whether the matter was
/// dealt with there. The Rust menu has no such entry, so each case is played
/// through the whole menu (`TextWallet::run`): 4 to renew, the key, then the
/// answers of the case, and 7 to leave. The second try is the first thing the
/// menu does once it has the key and the coins, so its questions are the ones
/// right after the question for the key. It was dealt with there unless the
/// menu goes on to the ordinary renewal, which asks for its own fee ("Voluntary
/// fee per transfer"); where it does, that and its question "Renew these
/// coins?" are answered with Enter and "n", so that nothing is sent by them,
/// and are not among the questions counted. The wallet's coin lists are
/// asked of the node, which gives each caller only so many in a short time, so
/// each case begins with the allowance given back (Go starts each test with a
/// fresh one, and asks for fewer lists).
///
/// Go: `TestTheTextWalletSendsARenewalAgainOnlyOnAPlainYes`.
#[test]
fn the_text_wallet_sends_a_renewal_again_only_on_a_plain_yes() {
    let (mut mined, _, key, rig) = wallet_with_one_coin_near_its_date();
    let owner = key.address.trim().to_string();
    let now = rig.now;
    let coins = spendable_not_waiting(&mut mined, &owner);
    // A renewal sent free four days ago, whose coin is still unspent.
    let note = || {
        rig.record()
            .note_sent(&owner, &[renewal_of(&coins)], 0, now - 4 * DAY)
            .unwrap_or_else(|error| panic!("{error}"));
    };
    // (the name, the answers the owner gives, whether the matter ended here
    // and renewing does not go on, the fee of the one transfer sent, or -1
    // for none sent)
    let cases: [(&str, &[&str], bool, i64); 9] = [
        ("leave it", &["n"], false, -1),
        ("leave it, in full", &["No"], false, -1),
        (
            "the fee proposed, then yes",
            &["", "y"],
            true,
            RENEWAL_RETRY_FEE_UNITS,
        ),
        ("the fee proposed, then no", &["", "n"], true, -1),
        ("the fee proposed, then nothing typed", &["", ""], true, -1),
        ("another fee, then yes", &["0.002", "yes"], true, 200000),
        (
            "another fee, then anything but yes",
            &["0.002", "ok"],
            true,
            -1,
        ),
        ("not a number", &["plenty"], true, -1),
        ("nought", &["0"], true, -1),
    ];
    for (name, answers, want_dealt, want_fee_units) in cases {
        forget_waiting_transfers(&mined);
        rig.pages.forget_allowances();
        note();
        let mut typed = vec!["4", key.private_key.as_str()];
        typed.extend_from_slice(answers);
        if !want_dealt {
            typed.extend_from_slice(&["", "n"]);
        }
        typed.push("7");
        let played = rig.play(&typed);
        let questions = played.questions();
        let ordinary = questions
            .iter()
            .position(|asked| asked.question.starts_with("Voluntary fee per transfer"));
        let dealt = ordinary.is_none();
        let asked = ordinary.unwrap_or(questions.len());
        let waiting = transfers_waiting(&mined);
        assert!(
            dealt == want_dealt && asked == answers.len(),
            "{name}: dealt with here {dealt} after {asked} question(s); want {want_dealt} after {} ({:?})",
            answers.len(),
            questions
                .iter()
                .map(|asked| asked.question.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            dealt || questions.len() == asked + 2,
            "{name}: the ordinary renewal asked {} more question(s); want its fee and its yes or no",
            questions.len() - asked
        );
        if want_fee_units < 0 {
            assert!(
                waiting.is_empty(),
                "{name}: {} transfer(s) were sent; want none",
                waiting.len()
            );
        } else {
            assert!(
                waiting.len() == 1 && waiting[0].fee.units() == want_fee_units,
                "{name}: {} transfer(s) sent; want one paying {want_fee_units} units",
                waiting.len()
            );
        }
    }
    // With no such renewal noted, the wallet asks nothing and goes on.
    forget_waiting_transfers(&mined);
    rig.pages.forget_allowances();
    std::fs::remove_file(&rig.record().path).unwrap_or_else(|error| panic!("{error}"));
    let played = rig.play(&["4", &key.private_key, "", "n", "7"]);
    let questions = played.questions();
    assert!(
        played.place_of(KEY_QUESTION).is_some()
            && !played.screen.contains("Send it again")
            && questions
                .first()
                .is_some_and(|asked| asked.question.starts_with("Voluntary fee per transfer")),
        "with nothing noted, the wallet asked about a second try: {:?}",
        questions
            .iter()
            .map(|asked| asked.question.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        transfers_waiting(&mined).is_empty(),
        "with nothing noted, the wallet sent a transfer"
    );
}

/// The wallet's own renewing, from end to end against a node: a coin with a
/// fifth set aside is sent back to its owner with no fee, the wallet says how
/// much that takes back once it confirms, and when it is mined the coin is
/// whole again. With a date so near and no fee, the wallet also says to check
/// that it went through.
///
/// Go: `TestTheWalletRenewsFreeAndSaysWhatItTakesBack`.
#[test]
fn the_wallet_renews_free_and_says_what_it_takes_back() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let rig = WalletRig::new(&mined);
    let key = generate_key_pair();
    let owner = key.address.trim().to_string();
    mine_next(&mut mined, &mut timestamp, &key.address, &[]);
    mine_to(&mut mined, &mut timestamp, 7, &test_address("idle too")); // 40 with 10 set aside; its next date is block 11
    let now = || rig.now;
    let record = rig.record();
    let wallet = rig.wallet(record.clone(), &now);
    let (result, stopped) = wallet.renew_coins(&key.private_key, &key.public_key, 0, false);
    if let Err(error) = stopped {
        panic!("the renewal failed: {error}");
    }
    assert!(
        result.coins_renewed == 1
            && result.transfers.len() == 1
            && result.taken_back_units == cvn("10")
            && result.close_to_date,
        "the wallet renewed {} coin(s) in {} transfer(s), taking back {}, date close: {}; want 1, 1, 10 and true",
        result.coins_renewed,
        result.transfers.len(),
        cvn_core::amount::format_units(result.taken_back_units),
        result.close_to_date
    );
    // Go: `theOneWaiting`.
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.len() == 1,
        "{} transfers are waiting, want one",
        waiting.len()
    );
    let sent = waiting[0].clone();
    assert!(
        sent.id == result.transfers[0].id
            && sent.fee.units() == 0
            && sent.inputs.len() == 1
            && sent.inputs[0].amount_units == cvn("50")
            && sent.outputs[0].amount.units() == cvn("50"),
        "the node holds {sent:?}; want the wallet's renewal: no fee, the coin stated at 50, one new coin of 50"
    );
    let summary = result.summary(&record.shown_path());
    for want in [
        "Once they confirm",
        "10 CVN that had been set aside",
        "less than two days",
        "no fee",
    ] {
        assert!(
            summary.contains(want),
            "the wallet does not say {want:?}: {summary}"
        );
    }
    assert!(
        !summary.contains("This takes back"),
        "the wallet says the fifth is taken back before the renewal has confirmed: {summary}"
    );
    // With no date near, nothing is said about waiting.
    let mut far_off = result.clone();
    far_off.close_to_date = false;
    let far_off = far_off.summary(&record.shown_path());
    assert!(
        !far_off.contains("less than two days"),
        "the wallet warns of a near date when there is none to warn of: {far_off}"
    );

    let (chosen, _) = mined.node.keeper.transfers_for_block(10);
    place_next(
        &mut mined,
        &mut timestamp,
        &test_address("idle too"),
        &chosen,
    ); // block 8
    want_coin(
        &mined,
        "after the renewal was mined",
        &owner,
        cvn("50"),
        0,
        8,
    );
    let got = vault_record(&mined);
    assert!(
        got == 0,
        "the vault holds {}; want nothing",
        cvn_core::amount::format_units(got)
    );
    nothing_created_or_lost(&mined, "after the renewal was mined");
}
