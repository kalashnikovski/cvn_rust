//! From `renew_record_test.go`: the wallet's notes of the renewals it sent,
//! and the file they are kept in. The tests that send a renewal to a node
//! are in `cvn-node\tests\go_waiting\wallet_renewals.rs` (see `main.rs`).

use std::path::PathBuf;

use cvn_core::amount::Amount;
use cvn_core::choosing::COMBINE_MAX_TRANSFERS;
use cvn_core::economics::TX_MAX_INPUTS;
use cvn_core::renewals::{
    RENEWAL_COINS_KEPT, RENEWAL_NOTE_LIFE, RENEWAL_NOTES_KEPT, RENEWAL_RECORD_MAX_SIZE,
    RENEWAL_RETRY_AFTER, RENEWAL_RETRY_FEE_UNITS,
};
use cvn_core::transfer::coin_key;
use cvn_core::wallet::SpendableCoin;
use cvn_core::wire::{Input, Transaction};
use cvn_wallet::record::RenewalRecord;

use crate::{cvn, test_address};

/// Makes the wallet keep its notes of renewals in a folder of the test's own
/// (Go: `keepRenewalNotesIn`). The folder goes when the test is over.
fn keep_renewal_notes_in() -> (tempfile::TempDir, RenewalRecord) {
    let folder = tempfile::tempdir().unwrap();
    let record = RenewalRecord::in_folder(folder.path());
    (folder, record)
}

/// A transfer that spends the coins named, as far as the notes are
/// concerned: only its inputs matter to them (Go: `renewalOf`).
fn renewal_of(coins: &[&SpendableCoin]) -> Transaction {
    let mut tx = Transaction::default();
    let inputs: Vec<Input> = coins
        .iter()
        .map(|coin| Input {
            source_tx_id: coin.tx_id.clone(),
            index: coin.index,
            amount_units: coin.amount.units(),
            ..Input::default()
        })
        .collect();
    tx.inputs = inputs.into();
    tx
}

/// Go: `noteCoin`.
fn note_coin(name: &str) -> SpendableCoin {
    SpendableCoin {
        tx_id: format!("TX_{name}"),
        index: 0,
        amount: Amount::from_units(cvn("50")),
        sweep_at: 1000,
        ..SpendableCoin::default()
    }
}

/// The bytes of the record, to show that looking at it changed nothing (Go:
/// `recordAsWritten`).
fn record_as_written(record: &RenewalRecord) -> String {
    match std::fs::read(&record.path) {
        Ok(raw) => String::from_utf8_lossy(&raw).into_owned(),
        Err(error) => panic!("the record could not be read: {error}"),
    }
}

/// The record's file with something written after its name (Go: `file +
/// ".unreadable"`).
fn with_ending(path: &std::path::Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(ending);
    PathBuf::from(name)
}

/// Go: TestARenewalIsOfferedAgainOnlyAfterThreeDaysAndOnlyWhileUnspent
#[test]
fn a_renewal_is_offered_again_only_after_three_days_and_only_while_unspent() {
    let (_folder, record) = keep_renewal_notes_in();
    let (owner, other) = (test_address("owner"), test_address("someone else"));
    let sent: i64 = 1_800_000_000;
    let (a, b, c) = (note_coin("a"), note_coin("b"), note_coin("c"));

    let waiting = record.not_gone_through(&owner, &[a.clone(), b.clone()], sent);
    assert!(
        !waiting.any(),
        "with nothing written down the wallet found {} coins waiting",
        waiting.coins.len()
    );
    record
        .note_sent(&owner, &[renewal_of(&[&a, &b])], 0, sent)
        .unwrap();
    record
        .note_sent(&other, &[renewal_of(&[&c])], 0, sent)
        .unwrap();
    let written = record_as_written(&record);

    // One second short of three days: nothing is said.
    let early = sent + RENEWAL_RETRY_AFTER - 1;
    let waiting = record.not_gone_through(&owner, &[a.clone(), b.clone()], early);
    assert!(
        !waiting.any(),
        "{} coins were offered again before three days had passed",
        waiting.coins.len()
    );

    // At three days, with both coins still unspent: both are offered, the
    // date is when the renewal was sent, and the question says how many
    // transfers a second try is and what they cost together.
    let due = sent + RENEWAL_RETRY_AFTER;
    let waiting = record.not_gone_through(&owner, &[b.clone(), a.clone(), c.clone()], due);
    assert!(
        waiting.coins.len() == 2 && waiting.first_sent == Some(sent) && waiting.fee_units == 0,
        "at three days: {} coins offered, sent {:?}, fee {}; want the 2 of this address, sent {sent}, no fee",
        waiting.coins.len(),
        waiting.first_sent,
        waiting.fee_units
    );
    let text = waiting.describe(due, 0);
    assert!(
        text.contains("2 coin(s)")
            && text.contains("3 days ago")
            && text.contains("Nothing is lost")
            && text.contains("with no fee"),
        "what the wallet says: {text:?}"
    );
    assert!(
        waiting.transfers() == 1 && waiting.proposed_fee_units() == RENEWAL_RETRY_FEE_UNITS,
        "a second try of 2 coins is {} transfer(s) at {} units; want 1 at {RENEWAL_RETRY_FEE_UNITS}",
        waiting.transfers(),
        waiting.proposed_fee_units()
    );
    let question = waiting.question(waiting.proposed_fee_units());
    assert!(
        question.contains("1 transfer(s)")
            && question.contains("0.001 CVN each")
            && question.contains("0.001 CVN in all"),
        "the question asked: {question:?}"
    );

    // One of them is no longer listed: only the other is offered.
    let waiting = record.not_gone_through(&owner, std::slice::from_ref(&b), due);
    assert!(
        waiting.coins.len() == 1 && waiting.coins[0].tx_id == b.tx_id,
        "with one coin not listed the wallet offered {:?}; want the other one only",
        waiting.coins
    );
    // A node that lists nothing at all (it is starting up, or behind, or
    // the coins are tied up in a waiting transfer) gets no offer, and
    // costs the wallet nothing: when the coins are listed again, the
    // reminder is still there.
    let waiting = record.not_gone_through(&owner, &[], due);
    assert!(
        !waiting.any(),
        "with no coin listed, {} were offered",
        waiting.coins.len()
    );
    let waiting = record.not_gone_through(&owner, &[a.clone(), b.clone()], due);
    assert!(
        waiting.coins.len() == 2,
        "after a node had listed no coins, {} of the 2 are offered; the reminder must not be lost",
        waiting.coins.len()
    );
    // A coin that cannot be renewed (it has no date, or holds nothing) is
    // not counted among those to send again.
    let mut undated = a.clone();
    undated.sweep_at = 0;
    let waiting = record.not_gone_through(&owner, &[undated, b.clone()], due);
    assert!(
        waiting.coins.len() == 1,
        "a coin with no date was offered for renewal: {:?}",
        waiting.coins
    );
    // Looking, however often and whatever was listed, wrote nothing.
    let now = record_as_written(&record);
    assert!(
        now == written,
        "looking at the record changed it:\n{now}\nwas\n{written}"
    );

    // A month after it was sent, the wallet stops offering.
    let waiting =
        record.not_gone_through(&owner, &[a.clone(), b.clone()], sent + RENEWAL_NOTE_LIFE);
    assert!(
        !waiting.any(),
        "a month on, {} coins are still offered",
        waiting.coins.len()
    );
    let waiting = record.not_gone_through(
        &owner,
        &[a.clone(), b.clone()],
        sent + RENEWAL_NOTE_LIFE - 1,
    );
    assert!(
        waiting.coins.len() == 2,
        "a second short of a month, {} coins are offered; want 2",
        waiting.coins.len()
    );
    // And the old notes go when the record is next written.
    let later = sent + RENEWAL_NOTE_LIFE + 3600;
    record
        .note_sent(&owner, &[renewal_of(&[&note_coin("d")])], 0, later)
        .unwrap();
    let notes = record.notes();
    assert!(
        notes.len() == 1 && notes[0].sent == later,
        "after a note was written a month on, the record holds {notes:?}; want that note alone"
    );
}

// Sending a renewal again is written down afresh, with its fee: the coins
// move to the newest note, the three days start again, and what the wallet
// says and proposes next time follows from the fee that was passed over.
/// Go: TestARenewalSentAgainIsNotedAfreshWithItsFee
#[test]
fn a_renewal_sent_again_is_noted_afresh_with_its_fee() {
    let (_folder, record) = keep_renewal_notes_in();
    let owner = test_address("owner");
    let first: i64 = 1_800_000_000;
    let (a, b) = (note_coin("a"), note_coin("b"));
    record
        .note_sent(&owner, &[renewal_of(&[&a, &b])], 0, first)
        .unwrap();
    let again = first + 4 * 24 * 3600;
    record
        .note_sent(&owner, &[renewal_of(&[&a])], RENEWAL_RETRY_FEE_UNITS, again)
        .unwrap();
    let notes = record.notes();
    assert!(
        notes.len() == 2
            && notes[0].coins.len() == 1
            && notes[0].coins[0] == coin_key(&b.tx_id, 0)
            && notes[0].fee_units == 0
            && notes[1].sent == again
            && notes[1].coins[0] == coin_key(&a.tx_id, 0)
            && notes[1].fee_units == RENEWAL_RETRY_FEE_UNITS,
        "after one coin was sent again the notes are {notes:?}"
    );
    // A day after the second sending: the coin sent again is not offered
    // (one day), the other still is (five days).
    let waiting = record.not_gone_through(&owner, &[a.clone(), b.clone()], again + 24 * 3600);
    assert!(
        waiting.coins.len() == 1 && waiting.coins[0].tx_id == b.tx_id,
        "a day after one coin was sent again the wallet offered {:?}; want only the other",
        waiting.coins
    );
    // Three days after the paid second try, with that coin still unspent:
    // the wallet says it paid a fee, and proposes twice as much.
    let waiting = record.not_gone_through(
        &owner,
        std::slice::from_ref(&a),
        again + RENEWAL_RETRY_AFTER,
    );
    assert!(
        waiting.coins.len() == 1
            && waiting.fee_units == RENEWAL_RETRY_FEE_UNITS
            && waiting.proposed_fee_units() == 2 * RENEWAL_RETRY_FEE_UNITS,
        "after a paid second try: {} coins, fee noted {}, proposed {}; want 1, {RENEWAL_RETRY_FEE_UNITS} and {}",
        waiting.coins.len(),
        waiting.fee_units,
        waiting.proposed_fee_units(),
        2 * RENEWAL_RETRY_FEE_UNITS
    );
    let text = waiting.describe(again + RENEWAL_RETRY_AFTER, 0);
    assert!(
        !text.contains("with no fee")
            && text.contains("a fee of 0.001 CVN")
            && text.contains("larger fee"),
        "what the wallet says of a paid renewal that did not go through: {text:?}"
    );
}

// A record that is damaged, empty, enormous or held by another program
// never stops the wallet: it is read as holding nothing. And it is not
// thrown away: it is set aside under another name before a new record is
// written.
/// Go: TestADamagedRecordOfRenewalsIsReadAsEmptyAndSetAside
#[test]
fn a_damaged_record_of_renewals_is_read_as_empty_and_set_aside() {
    let (folder, record) = keep_renewal_notes_in();
    let file = record.path.clone();
    let owner = test_address("owner");
    let now: i64 = 1_800_000_000;
    let one = r#"{"address":"x","sent":1,"coins":["c"]}"#;
    let huge = format!(
        "[{}{one}]",
        format!("{one},").repeat(RENEWAL_RECORD_MAX_SIZE / one.len() + 1)
    );
    assert!(
        huge.len() > RENEWAL_RECORD_MAX_SIZE,
        "set-up: the large record is {} bytes, not more than the {RENEWAL_RECORD_MAX_SIZE} that are read",
        huge.len()
    );
    let cases: [(&str, &str); 6] = [
        ("not JSON", "this is not a record"),
        ("empty", ""),
        ("another shape", r#"{"address": "CVN_x"}"#),
        ("larger than is read", &huge),
        ("cut short", r#"[{"address":"CVN_x","sent":17"#),
        (
            "numbers where text was",
            r#"[{"address":7,"sent":"soon","coins":"all"}]"#,
        ),
    ];
    for (name, contents) in cases {
        let _ = std::fs::remove_file(with_ending(&file, ".unreadable"));
        std::fs::write(&file, contents).unwrap();
        let (notes, unreadable) = record.read();
        assert!(
            notes.is_empty() && unreadable,
            "{name}: read as {} notes, unreadable {unreadable}; want none, and known to be unreadable",
            notes.len()
        );
        let waiting = record.not_gone_through(&owner, &[note_coin("a")], now + 10 * 24 * 3600);
        assert!(
            !waiting.any(),
            "{name}: {} coins offered",
            waiting.coins.len()
        );
        if let Err(error) = record.note_sent(&owner, &[renewal_of(&[&note_coin("a")])], 0, now) {
            panic!("{name}: a new note could not be written: {error}");
        }
        let notes = record.notes();
        assert!(
            notes.len() == 1 && notes[0].address == owner,
            "{name}: after a new note the record holds {notes:?}"
        );
        let kept = std::fs::read(with_ending(&file, ".unreadable"));
        assert!(
            kept.as_ref()
                .is_ok_and(|kept| kept.as_slice() == contents.as_bytes()),
            "{name}: the record that could not be read was not set aside as it was (err {:?}, {} bytes kept of {})",
            kept.as_ref().err(),
            kept.as_ref().map_or(0, Vec::len),
            contents.len()
        );
    }
    // Notes with parts missing are left out; the rest of the record is read.
    let partly = r#"[{"address":"","sent":5,"coins":["c"]},{"address":"a","sent":0,"coins":["c"]},{"address":"a","sent":5,"coins":[]},{"address":"a","sent":5,"fee":-1,"coins":["c"]},null,{"address":"good","sent":5,"coins":["c"]}]"#;
    std::fs::write(&file, partly).unwrap();
    let (notes, unreadable) = record.read();
    assert!(
        notes.len() == 1 && notes[0].address == "good" && !unreadable,
        "a record with some notes incomplete was read as {notes:?} (unreadable {unreadable}); want the one whole note"
    );
    // No file at all is not a damaged file. And where the record cannot be
    // written, the failure is reported, not hidden.
    // (Go also checks `notes != nil`: a missing record is nil there and an
    // empty list here, which Rust has no other way to say.)
    let missing = RenewalRecord::in_folder(&folder.path().join("no such folder"));
    let (notes, unreadable) = missing.read();
    assert!(
        notes.is_empty() && !unreadable,
        "a missing record was read as {notes:?}, unreadable {unreadable}"
    );
    assert!(
        missing
            .note_sent(&owner, &[renewal_of(&[&note_coin("a")])], 0, now)
            .is_err(),
        "a note that could not be written was reported as written"
    );
}

// The record never grows without limit: the newest notes are kept, and no
// more coins in all than can always be read back.
/// Go: TestTheRecordOfRenewalsKeepsOnlyTheNewestNotes
#[test]
fn the_record_of_renewals_keeps_only_the_newest_notes() {
    let (_folder, record) = keep_renewal_notes_in();
    let start: i64 = 1_800_000_000;
    for i in 0..RENEWAL_NOTES_KEPT + 25 {
        let owner = test_address(&format!("owner {i}"));
        record
            .note_sent(
                &owner,
                &[renewal_of(&[&note_coin(&format!("coin{i}"))])],
                0,
                start + i as i64 * 60,
            )
            .unwrap();
    }
    let notes = record.notes();
    assert!(
        notes.len() == RENEWAL_NOTES_KEPT,
        "{} notes are kept, want the newest {RENEWAL_NOTES_KEPT}",
        notes.len()
    );
    assert!(
        notes[0].sent == start + 25 * 60,
        "the oldest note kept was sent at {}; want the 26th",
        notes[0].sent
    );

    // Many large renewals, each of the most coins one renewing can spend,
    // with names as long as a coin's really is: the record stays within the
    // coins it may hold and small enough to be read back.
    std::fs::remove_file(&record.path).unwrap();
    let per_renewal = TX_MAX_INPUTS * COMBINE_MAX_TRANSFERS;
    for i in 0..12 {
        let mut transfer = Transaction::default();
        let inputs: Vec<Input> = (0..per_renewal)
            .map(|c| Input {
                source_tx_id: format!("TX_{:064x}", i * per_renewal + c),
                index: 49,
                ..Input::default()
            })
            .collect();
        transfer.inputs = inputs.into();
        record
            .note_sent(
                &test_address(&format!("large {i}")),
                &[transfer],
                0,
                start + i as i64 * 3600,
            )
            .unwrap();
    }
    let (notes, unreadable) = record.read();
    let coins: usize = notes.iter().map(|note| note.coins.len()).sum();
    let size = std::fs::metadata(&record.path).unwrap().len() as usize;
    assert!(
        !unreadable
            && notes.len() == RENEWAL_COINS_KEPT / per_renewal
            && coins <= RENEWAL_COINS_KEPT
            && size < RENEWAL_RECORD_MAX_SIZE,
        "after twelve large renewals: {} notes, {coins} coins, {size} bytes, unreadable {unreadable}; want the newest {} notes, within {RENEWAL_COINS_KEPT} coins and {RENEWAL_RECORD_MAX_SIZE} bytes",
        notes.len(),
        RENEWAL_COINS_KEPT / per_renewal
    );
    assert!(
        notes.is_empty() || notes[notes.len() - 1].address == test_address("large 11"),
        "the newest note is not the last one written"
    );
}
