//! A renewal that did not go through.
//!
//! A wallet renews its coins with transfers that pay no fee. A fifth of
//! every block is kept from transfers that pay, so a free transfer normally
//! has room. But no rule can make a miner take one, and on a crowded
//! network a free renewal may wait. Nodes forget a transfer that has waited
//! two hours. Nothing is lost when that happens: the coins are exactly as
//! they were. Their owner is no better off either, and may not know.
//!
//! So the wallet remembers the renewals it sends free: the address, the
//! time, and which coins they spent. When it next looks at that address,
//! and three days or more have passed, and any of those coins is still
//! unspent, it says so and offers to send the renewal again with a small
//! fee. A second try is remembered in the same way, with its fee.
//!
//! The record holds nothing secret: an address and the names of coins, all
//! of which are on the chain. The wallet works the same without it, only
//! without the reminder. Looking never changes the record. A note is
//! dropped when it is a month old.
//!
//! This is the Go program's `renew_record.go`, less the file itself, which
//! is the wallet's to read and write, and less the sending again, which
//! asks a node.

use std::collections::{HashMap, HashSet};

use crate::amount::{MAX_AMOUNT_UNITS, format_units};
use crate::calendar::day_month_year;
use crate::choosing::COMBINE_MAX_TRANSFERS;
use crate::economics::TX_MAX_INPUTS;
use crate::json::{self, GoList, Reader, names_field};
use crate::transfer::coin_key;
use crate::wallet::SpendableCoin;
use crate::wire::Transaction;

/// The file the wallet keeps its notes of renewals in, in the folder it is
/// started in, where a saved key is also kept.
pub const RENEWAL_RECORD_FILE: &str = "wallet_renewals.json";

/// How long a renewal is given before the wallet offers to send it again
/// with a fee, in seconds: three days.
pub const RENEWAL_RETRY_AFTER: i64 = 3 * 24 * 3600;

/// How long a note is kept, in seconds: thirty days. After that the wallet
/// stops offering, and the note goes when the record is next written.
pub const RENEWAL_NOTE_LIFE: i64 = 30 * 24 * 3600;

/// The fee the wallet proposes for each transfer of a second try: 0.001
/// CVN. The owner may name another.
pub const RENEWAL_RETRY_FEE_UNITS: i64 = 100_000;

/// The record is kept small whatever happens to it: this many notes and
/// this many coins in all at most (the oldest notes go first), and no more
/// of the file than [`RENEWAL_RECORD_MAX_SIZE`] is ever read.
pub const RENEWAL_NOTES_KEPT: usize = 200;
pub const RENEWAL_COINS_KEPT: usize = 40_000;
pub const RENEWAL_RECORD_MAX_SIZE: usize = 4 << 20;

/// One renewal a wallet sent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenewalNote {
    pub address: String,
    /// When, in seconds since 1970.
    pub sent: i64,
    /// The fee each of its transfers paid: nought for a renewal sent free,
    /// which is the usual kind.
    pub fee_units: i64,
    /// The coins the renewal spent, each written as its transaction and its
    /// place in it ("TX_..._0").
    pub coins: Vec<String>,
}

/// How many seconds lie between Go's first moment and 1 January 1970. Go
/// counts a moment from the year 1, and a count that does not fit wraps.
const GO_SECONDS_BEFORE_1970: i64 = 62_135_596_800;

/// How long ago a note was sent, in seconds, as the Go program counts it
/// (`now.Sub(time.Unix(sent, 0))`, compared with a span of days). A time in
/// a file may be any number above nought. One so large that Go's own count
/// of it wraps is, to Go, long ago, and so it is here.
fn age(now: i64, sent: i64) -> i128 {
    let now = i128::from(now) + i128::from(GO_SECONDS_BEFORE_1970);
    now - i128::from(sent.wrapping_add(GO_SECONDS_BEFORE_1970))
}

/// Reads the record, as the Go program's JSON library reads it. Nothing
/// when it is not a record this program can read: damaged or too large
/// (Go: `readRenewalRecord`, once the file is read). A note with no
/// address, no time, a fee below nought or no coins is left out.
pub fn read_renewal_notes(raw: &[u8]) -> Option<Vec<RenewalNote>> {
    #[derive(Default)]
    struct AsRead {
        address: String,
        sent: i64,
        fee_units: i64,
        coins: GoList<String>,
    }
    if raw.len() > RENEWAL_RECORD_MAX_SIZE {
        return None;
    }
    let mut reader = Reader::new(raw).ok()?;
    let mut list: GoList<AsRead> = GoList::default();
    json::read_list(&mut reader, &mut list, "notes", |reader, into| {
        json::read_object(reader, "notes", |reader, name| {
            if names_field(name, "address") {
                json::read_text(reader, &mut into.address, "address")
            } else if names_field(name, "sent") {
                json::read_i64(reader, &mut into.sent, "sent")
            } else if names_field(name, "fee") {
                json::read_i64(reader, &mut into.fee_units, "fee")
            } else if names_field(name, "coins") {
                json::read_list(reader, &mut into.coins, "coins", |reader, coin| {
                    json::read_text(reader, coin, "coins")
                })
            } else {
                Ok(())
            }
        })
    })
    .ok()?;
    Some(
        list.iter()
            .filter(|note| {
                !note.address.is_empty()
                    && note.sent > 0
                    && note.fee_units >= 0
                    && !note.coins.is_empty()
            })
            .map(|note| RenewalNote {
                address: note.address.clone(),
                sent: note.sent,
                fee_units: note.fee_units,
                coins: note.coins.to_vec(),
            })
            .collect(),
    )
}

/// The record as it is written: the newest notes, within the limits above
/// (Go: `saveRenewalNotes`, before the file is written). Nothing when there
/// are no notes: the file is then taken away.
pub fn renewal_record_text(mut notes: Vec<RenewalNote>) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    notes.sort_by_key(|note| note.sent);
    if notes.len() > RENEWAL_NOTES_KEPT {
        notes.drain(..notes.len() - RENEWAL_NOTES_KEPT);
    }
    // From the newest back, as many notes as keep the coins within the
    // limit; always the newest note itself.
    let mut first = notes.len() - 1;
    let mut coins = notes[first].coins.len();
    while first > 0 && coins + notes[first - 1].coins.len() <= RENEWAL_COINS_KEPT {
        first -= 1;
        coins += notes[first].coins.len();
    }
    let written: Vec<String> = notes[first..]
        .iter()
        .map(|note| {
            let mut text = format!(
                " {{\n  \"address\": {},\n  \"sent\": {},\n",
                json::quoted(&note.address),
                note.sent
            );
            if note.fee_units != 0 {
                text.push_str(&format!("  \"fee\": {},\n", note.fee_units));
            }
            if note.coins.is_empty() {
                // The Go program's empty list is one never made, which its
                // library writes so. No note is written without coins.
                text.push_str("  \"coins\": null\n }");
            } else {
                let coins: Vec<String> = note
                    .coins
                    .iter()
                    .map(|coin| format!("   {}", json::quoted(coin)))
                    .collect();
                text.push_str(&format!("  \"coins\": [\n{}\n  ]\n }}", coins.join(",\n")));
            }
            text
        })
        .collect();
    Some(format!("[\n{}\n]\n", written.join(",\n")))
}

impl RenewalNote {
    /// The note of these transfers, each paying `fee_units`, sent for this
    /// address at `now`. Nothing when there is nothing to note: no address,
    /// or no coin spent (Go: the first part of `noteRenewalSent`).
    pub fn of_sending(
        address: &str,
        transfers: &[Transaction],
        fee_units: i64,
        now: i64,
    ) -> Option<RenewalNote> {
        let address = address.trim();
        let mut spent = HashSet::new();
        let mut coins = Vec::new();
        for input in transfers.iter().flat_map(|transfer| transfer.inputs.iter()) {
            let key = coin_key(&input.source_tx_id, input.index);
            if spent.insert(key.clone()) {
                coins.push(key);
            }
        }
        if address.is_empty() || coins.is_empty() {
            return None;
        }
        Some(RenewalNote {
            address: address.to_string(),
            sent: now,
            fee_units,
            coins,
        })
    }
}

/// The notes as they stand once a renewal has been sent: the coins of the
/// new note are taken out of every earlier note of the same address, since
/// the newest sending is the one that counts, and notes a month old are
/// dropped on the way (Go: the second part of `noteRenewalSent`).
pub fn notes_after_sending(
    earlier: Vec<RenewalNote>,
    note: RenewalNote,
    now: i64,
) -> Vec<RenewalNote> {
    let spent: HashSet<&str> = note.coins.iter().map(String::as_str).collect();
    let mut notes = Vec::with_capacity(earlier.len() + 1);
    for mut earlier in earlier {
        if age(now, earlier.sent) >= i128::from(RENEWAL_NOTE_LIFE) {
            continue;
        }
        if earlier.address == note.address {
            earlier.coins.retain(|coin| !spent.contains(coin.as_str()));
            if earlier.coins.is_empty() {
                continue;
            }
        }
        notes.push(earlier);
    }
    drop(spent);
    notes.push(note);
    notes
}

/// A renewal, or several, that this wallet sent some days ago and whose
/// coins are still unspent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenewalWaiting {
    /// The coins, as a node has just listed them.
    pub coins: Vec<SpendableCoin>,
    /// When the earliest of those renewals was sent, in seconds since 1970.
    pub first_sent: Option<i64>,
    /// The highest fee any of them paid for each transfer.
    pub fee_units: i64,
}

/// Looks through the notes of renewals this wallet sent for an address at
/// least [`RENEWAL_RETRY_AFTER`] ago (and less than [`RENEWAL_NOTE_LIFE`]
/// ago), and gives the coins among them that are still unspent and can be
/// renewed. `unspent` must be the address's coins as a node has just listed
/// them (Go: `renewalsNotGoneThrough`).
pub fn renewals_not_gone_through(
    notes: &[RenewalNote],
    address: &str,
    unspent: &[SpendableCoin],
    now: i64,
) -> RenewalWaiting {
    let mut waiting = RenewalWaiting::default();
    let address = address.trim();
    if address.is_empty() {
        return waiting;
    }
    // Only a coin that a renewal can spend: one with an amount and a
    // seven-year date. Of two coins of one name the later listed stands.
    let held: HashMap<String, &SpendableCoin> = unspent
        .iter()
        .filter(|coin| coin.amount.is_spendable() && coin.sweep_at > 0)
        .map(|coin| (coin_key(&coin.tx_id, coin.index), coin))
        .collect();
    let mut listed: HashSet<&str> = HashSet::new();
    for note in notes {
        let age = age(now, note.sent);
        if note.address != address
            || age < i128::from(RENEWAL_RETRY_AFTER)
            || age >= i128::from(RENEWAL_NOTE_LIFE)
        {
            continue;
        }
        for key in &note.coins {
            let Some(coin) = held.get(key) else {
                continue;
            };
            if !listed.insert(key.as_str()) {
                continue;
            }
            waiting.coins.push((*coin).clone());
            if waiting.first_sent.is_none_or(|first| note.sent < first) {
                waiting.first_sent = Some(note.sent);
            }
            waiting.fee_units = waiting.fee_units.max(note.fee_units);
        }
    }
    waiting
}

impl RenewalWaiting {
    /// Whether there is anything to send again.
    pub fn any(&self) -> bool {
        !self.coins.is_empty()
    }

    /// How many transfers a second try sends at once: one for every
    /// [`TX_MAX_INPUTS`] coins, and no more than one renewing sends.
    pub fn transfers(&self) -> usize {
        self.coins
            .len()
            .div_ceil(TX_MAX_INPUTS)
            .min(COMBINE_MAX_TRANSFERS)
    }

    /// The fee the wallet proposes for each transfer of a second try: the
    /// small one, or twice what the last try paid if that is more, since
    /// the same fee has already been passed over.
    pub fn proposed_fee_units(&self) -> i64 {
        let doubled = self.fee_units.wrapping_mul(2);
        if doubled > RENEWAL_RETRY_FEE_UNITS && doubled <= MAX_AMOUNT_UNITS {
            doubled
        } else {
            RENEWAL_RETRY_FEE_UNITS
        }
    }

    /// What all the transfers of a second try cost together at a fee.
    pub fn total_fee_units(&self, fee_units: i64) -> i64 {
        fee_units.wrapping_mul(i64::try_from(self.transfers()).unwrap_or(i64::MAX))
    }

    /// Says, for the owner, that a renewal has not gone through. The date
    /// is the machine's own: `east_of_utc` is how many seconds its time is
    /// ahead of UTC.
    pub fn describe(&self, now: i64, east_of_utc: i64) -> String {
        let first_sent = self.first_sent.unwrap_or(0);
        let days = now.wrapping_sub(first_sent) / 86_400;
        let text = format!(
            "A renewal of {} coin(s) sent {days} days ago, on {}, has not gone through. Nothing is lost: the coins are as they were. ",
            self.coins.len(),
            day_month_year(first_sent.wrapping_add(east_of_utc)),
        );
        if self.fee_units == 0 {
            return text
                + "It was sent with no fee, and a miner does not have to take a transfer that pays nothing. It can be sent again with a small fee, which a miner has more reason to take";
        }
        text + &format!(
            "It was sent with a fee of {} CVN for each transfer, and no miner took it in that time. It can be sent again with a larger fee",
            format_units(self.fee_units)
        )
    }

    /// Asks whether to send it again at a given fee, saying how many
    /// transfers that is and what they cost together.
    pub fn question(&self, fee_units: i64) -> String {
        format!(
            "Send it again as {} transfer(s) with a fee of {} CVN each, {} CVN in all?",
            self.transfers(),
            format_units(fee_units),
            format_units(self.total_fee_units(fee_units)),
        )
    }
}
