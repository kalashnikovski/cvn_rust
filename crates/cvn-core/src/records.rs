//! What a node keeps of its chain, wherever it keeps it.
//!
//! The rules read a chain through [`Records`] and never ask where the records
//! are. A chain held in memory answers from memory, and nothing is ever
//! missing there. A chain kept in a file answers from the file, where a
//! record can be gone or unreadable; this file says what is damage, and the
//! rules say what a node does about it.
//!
//! A change to a chain is worked out first, whole, as a [`Change`], and only
//! then made. So a block is stored whole or not at all, and so is the taking
//! off of blocks.
//!
//! The last part of this file is how each record is written: the same JSON
//! the Go program writes, field for field.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::amount::{Amount, MAX_AMOUNT_UNITS, add_units, format_units};
use crate::block::block_work;
use crate::json::{self, GoList, JsonError, Reader};
use crate::network::Network;
use crate::transfer::{Coin, SpentCoin, coin_key};
use crate::wire::{Block, read_amount};

/// A record is there and cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

/// Something in this node's own records is missing, cannot be read, or does
/// not fit the block it stands beside. No block and no other node is at
/// fault for it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Damage(pub String);

/// One coin a block's sweep touched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweptCoin {
    pub key: String,
    /// The coin as it was before the sweep. It is what lets the sweep be
    /// undone, and what puts back a coin the sweep took off the coins.
    pub before: Coin,
    /// The coin still exists after the sweep, and comes up again one
    /// interval later. It is false for a coin that was set aside whole one
    /// interval ago and that nobody came for.
    pub kept: bool,
}

/// One block of the chain and what storing it left behind.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredBlock {
    pub block: Block,
    /// The vault's balance after this block.
    pub vault_after: i64,
    /// The total work of the chain up to and including this block.
    pub work_through: u128,
    /// The coins this block's transfers spent, as they were, in the order
    /// the block names them.
    pub spent: Vec<SpentCoin>,
    /// What this block's sweep touched, in the order it came to the coins.
    pub swept: Vec<SweptCoin>,
}

/// A change to a chain, worked out whole before any of it is made.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// The height of the newest block once the change is made.
    pub height: i64,
    /// The heights of the blocks that go, with everything kept beside them,
    /// newest first.
    pub taken_off: Vec<i64>,
    /// The block that is put on, if one is.
    pub put_on: Option<StoredBlock>,
    /// Every coin the change touches, as it is afterwards: written, or
    /// (with nothing) removed.
    pub coins: BTreeMap<String, Option<Coin>>,
}

/// A chain's records, as the rules read them.
pub trait Records {
    /// The height of the newest block as the records themselves give it.
    /// A chain kept in a file checks here that the height it has written
    /// down is sound: that it is written as a node writes it, that it is the
    /// last block the file holds, and that this block can be read.
    fn newest_height(&self) -> Result<i64, Damage>;

    /// The block kept at a height, if one is.
    fn block(&self, height: i64) -> Result<Option<Cow<'_, Block>>, Unreadable>;

    /// An unspent coin, by the name it is kept under. A coin is handed over
    /// as it is written, even with an amount no coin can have.
    fn coin(&self, key: &str) -> Result<Option<Coin>, Unreadable>;

    /// The coins the block at a height spent, as they were. A block that
    /// spent nothing has no record, and that is not told apart here from a
    /// record that has gone: [`spent_coins_of`] holds the record to its
    /// block.
    fn spent(&self, height: i64) -> Result<Cow<'_, [SpentCoin]>, Unreadable>;

    /// What the sweep of the block at a height touched, if there is a
    /// record of it.
    fn swept(&self, height: i64) -> Result<Option<Cow<'_, [SweptCoin]>>, Unreadable>;

    /// The vault's balance after the block at a height, if a record of it is
    /// there, can be read, was written for the block with this identifier
    /// and is not below nought.
    fn vault_after(&self, height: i64, block_hash: &str) -> Option<i64>;

    /// The total work through the block at a height, if a record of it is
    /// there, can be read and was written for the block with this
    /// identifier.
    fn work_through(&self, height: i64, block_hash: &str) -> Option<u128>;
}

// ---------------------------------------------------------------------------
// Reading records and holding them to their blocks
// ---------------------------------------------------------------------------

/// Whether a coin kept in a record can be put back as it is: its amount is
/// an amount, and what is set aside on it is no less than nought and no more
/// than can exist.
pub fn coin_record_sound(coin: &Coin) -> bool {
    coin.amount.is_valid_fee() && (0..=MAX_AMOUNT_UNITS).contains(&coin.held_units)
}

/// The coins the block at `height` spent, as they were: nothing if it spent
/// none. A record that is there and cannot be read is damage, and so is one
/// that holds a coin whose amount is not an amount.
pub fn spent_coins<R: Records + ?Sized>(
    records: &R,
    height: i64,
) -> Result<Cow<'_, [SpentCoin]>, Damage> {
    let spent = records.spent(height).map_err(|Unreadable| {
        Damage(format!(
            "the record of the coins block #{height} spent cannot be read: this node's database is damaged"
        ))
    })?;
    if spent.iter().any(|record| !coin_record_sound(&record.coin)) {
        return Err(Damage(format!(
            "the record of the coins block #{height} spent holds a coin whose amount cannot be read: this node's database is damaged"
        )));
    }
    Ok(spent)
}

/// The coins `block` spent, as they were, with the record held to the block:
/// it must list the coins the block's transfers name, every one of them, in
/// the same order, and no other. A block names the coins it spends, and its
/// identifier covers that, so a record that has gone missing, lost a coin or
/// gained one is found out here and is never taken for the truth.
///
/// What this cannot tell is whether a coin in the record is written as it
/// was (its owner, its amount): no identifier covers that.
pub fn spent_coins_of<'a, R: Records + ?Sized>(
    records: &'a R,
    block: &Block,
) -> Result<Cow<'a, [SpentCoin]>, Damage> {
    let spent = spent_coins(records, block.height)?;
    let named = block
        .transactions
        .iter()
        .skip(1) // the reward spends nothing
        .flat_map(|transfer| transfer.inputs.iter())
        .map(|input| coin_key(&input.source_tx_id, input.index));
    if !named.eq(spent.iter().map(|record| record.key.clone())) {
        return Err(Damage(format!(
            "the record of the coins block #{} spent is missing or is not the coins the block names: this node's database is damaged",
            block.height
        )));
    }
    Ok(spent)
}

/// What the sweep of the block at `height` recorded. `height` must be a
/// block of the chain above the first.
///
/// On a network that sweeps, every block has a record, and a block whose
/// sweep touched no coin has an empty one. So a record that is missing is
/// damage, like one that cannot be read, and is never taken for "nothing".
pub fn swept_coins<'a, R: Records + ?Sized>(
    network: &Network,
    records: &'a R,
    height: i64,
) -> Result<Cow<'a, [SweptCoin]>, Damage> {
    if !network.sweeps() {
        return Ok(Cow::Borrowed(&[]));
    }
    let swept = match records.swept(height) {
        Ok(Some(swept)) => swept,
        Ok(None) => {
            return Err(Damage(format!(
                "the record of the sweep of block #{height} is missing: this node's database is damaged, or was written by an older version of the program"
            )));
        }
        Err(Unreadable) => {
            return Err(Damage(format!(
                "the record of the sweep of block #{height} cannot be read: this node's database is damaged"
            )));
        }
    };
    for record in swept.iter() {
        if !coin_record_sound(&record.before) {
            return Err(Damage(format!(
                "the record of the sweep of block #{height} holds a coin whose amount cannot be read: this node's database is damaged"
            )));
        }
        // A sweep keeps every coin it touches but one: a coin whose amount
        // was nought, all of it having been set aside one date before, is
        // taken. A record that says a coin with an amount was not kept would
        // keep that coin from ever being looked at again, on this node
        // alone, with every sum still right. So the mark is held to the coin
        // it stands beside.
        if record.kept != (record.before.amount.units() > 0) || record.before.spend_units() <= 0 {
            return Err(Damage(format!(
                "the record of the sweep of block #{height} does not agree with a coin it holds: this node's database is damaged"
            )));
        }
    }
    Ok(swept)
}

/// The vault's balance after the block at `height`, which must be the block
/// with this identifier. The vault is empty after the first block.
pub fn vault_units_after<R: Records + ?Sized>(
    records: &R,
    height: i64,
    block_hash: &str,
) -> Result<i64, Damage> {
    if height <= 0 {
        return Ok(0);
    }
    records
        .vault_after(height, block_hash)
        .ok_or_else(|| Damage(format!("vault record missing for block #{height}")))
}

/// Adds up the work of every block up to and including `height`, straight
/// from the blocks themselves. Every one of them must be there and be
/// readable. A total with a block left out is too low, and a node that went
/// by it would leave its own chain for one that proves less work.
pub fn work_from_blocks<R: Records + ?Sized>(records: &R, height: i64) -> Result<u128, Damage> {
    let mut total = 0u128;
    for at in 0..=height {
        match records.block(at) {
            Ok(Some(block)) if block.height == at => total += block_work(&block),
            _ => {
                return Err(Damage(format!(
                    "the total work cannot be worked out: block #{at} is missing or cannot be read: this node's database is damaged"
                )));
            }
        }
    }
    Ok(total)
}

/// The total work of a chain up to and including `height`: what is recorded
/// for the block held there, or else the sum over every block. Nought for a
/// height below the first block.
pub fn work_through_checked<R: Records + ?Sized>(records: &R, height: i64) -> Result<u128, Damage> {
    if height < 0 {
        return Ok(0);
    }
    if let Ok(Some(block)) = records.block(height)
        && let Some(recorded) = records.work_through(height, &block.hash)
    {
        return Ok(recorded);
    }
    work_from_blocks(records, height)
}

/// What a chain's coins and its vault come to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoinsHeld {
    /// What every coin gives when spent: its amount and whatever a sweep
    /// has set aside on it.
    pub coins_units: i64,
    /// The part of that which is set aside.
    pub set_aside_units: i64,
    pub vault_units: i64,
}

/// Everything the schedule has issued through the block at `height`.
pub fn issued_through(network: &Network, height: i64) -> i64 {
    (1..=height).fold(0i64, |issued, at| {
        issued.wrapping_add(network.block_reward_units(at))
    })
}

/// Adds up every coin a chain holds, with what sweeps have set aside on
/// coins, and holds that and the vault after the newest block to what has
/// been issued through that block: nothing created and nothing lost.
pub fn coins_held_against_issued(
    coins: impl Iterator<Item = Result<Coin, Unreadable>>,
    vault_after_newest: Option<i64>,
    issued: i64,
    height: i64,
) -> Result<CoinsHeld, Damage> {
    let mut coins_units = 0i64;
    let mut set_aside_units = 0i64;
    for coin in coins {
        let coin = coin
            .ok()
            .filter(coin_record_sound)
            .ok_or_else(|| Damage("a coin record cannot be read".to_string()))?;
        // Added up with a check at every step: a plain sum of figures too
        // large to be real could come round to the right total.
        coins_units = add_units(coins_units, coin.spend_units())
            .map_err(|_| Damage("the coins add up to more than can exist".to_string()))?;
        set_aside_units = set_aside_units.wrapping_add(coin.held_units);
    }
    let vault_units = vault_after_newest
        .ok_or_else(|| Damage("the vault's balance is missing for the newest block".to_string()))?;
    if coins_units.wrapping_add(vault_units) != issued {
        return Err(Damage(format!(
            "the coins do not add up: {} CVN held and {} in the vault, but {} issued by block #{height}",
            format_units(coins_units),
            format_units(vault_units),
            format_units(issued)
        )));
    }
    Ok(CoinsHeld {
        coins_units,
        set_aside_units,
        vault_units,
    })
}

// ---------------------------------------------------------------------------
// How each record is written
// ---------------------------------------------------------------------------

/// The name a block and everything beside it is kept under: its height as
/// sixteen digits, so that the names sort as the heights do.
pub fn height_key(height: i64) -> String {
    format!("{height:016}")
}

/// The height a name stands for, if it is written exactly as a node writes
/// it and is not below nought.
pub fn height_from_key(raw: &[u8]) -> Option<i64> {
    let height: i64 = std::str::from_utf8(raw).ok()?.parse().ok()?;
    (height >= 0 && raw == height_key(height).as_bytes()).then_some(height)
}

fn write_coin(out: &mut String, coin: &Coin) {
    out.push_str("{\"amount\":");
    out.push_str(&coin.amount.units().to_string());
    out.push_str(",\"recipient\":");
    json::write_text(out, &coin.recipient);
    // A date of nought and nothing set aside are not written at all.
    if coin.age != 0 {
        out.push_str(",\"age\":");
        out.push_str(&coin.age.to_string());
    }
    if coin.held_units != 0 {
        out.push_str(",\"held\":");
        out.push_str(&coin.held_units.to_string());
    }
    out.push('}');
}

fn read_coin(reader: &mut Reader, into: &mut Coin, field: &'static str) -> Result<(), JsonError> {
    json::read_object(reader, field, |reader, name| {
        if json::names_field(name, "amount") {
            read_amount(reader, &mut into.amount);
            Ok(())
        } else if json::names_field(name, "recipient") {
            json::read_text(reader, &mut into.recipient, "recipient")
        } else if json::names_field(name, "age") {
            json::read_i64(reader, &mut into.age, "age")
        } else if json::names_field(name, "held") {
            json::read_i64(reader, &mut into.held_units, "held")
        } else {
            Ok(())
        }
    })
}

/// A coin as it is kept.
pub fn coin_json(coin: &Coin) -> String {
    let mut out = String::new();
    write_coin(&mut out, coin);
    out
}

/// Reads a coin as it is kept. An amount that is not written as an amount is
/// read without an error, as an amount no coin can have.
pub fn coin_from_json(raw: &[u8]) -> Result<Coin, Unreadable> {
    let mut coin = Coin::default();
    let mut reader = Reader::new(raw).map_err(|_| Unreadable)?;
    read_coin(&mut reader, &mut coin, "coin").map_err(|_| Unreadable)?;
    Ok(coin)
}

/// The record of the coins a block spent.
pub fn spent_json(spent: &[SpentCoin]) -> String {
    let mut out = String::from("[");
    for (place, record) in spent.iter().enumerate() {
        if place > 0 {
            out.push(',');
        }
        out.push_str("{\"key\":");
        json::write_text(&mut out, &record.key);
        out.push_str(",\"record\":");
        write_coin(&mut out, &record.coin);
        out.push('}');
    }
    out.push(']');
    out
}

/// Reads the record of the coins a block spent.
pub fn spent_from_json(raw: &[u8]) -> Result<Vec<SpentCoin>, Unreadable> {
    let mut list: GoList<SpentCoin> = GoList::null();
    let mut reader = Reader::new(raw).map_err(|_| Unreadable)?;
    json::read_list(&mut reader, &mut list, "spent", |reader, into| {
        json::read_object(reader, "spent", |reader, name| {
            if json::names_field(name, "key") {
                json::read_text(reader, &mut into.key, "key")
            } else if json::names_field(name, "record") {
                read_coin(reader, &mut into.coin, "record")
            } else {
                Ok(())
            }
        })
    })
    .map_err(|_| Unreadable)?;
    Ok(list.to_vec())
}

/// The record of a block's sweep. A sweep that touched no coin is an empty
/// list, so that a record which has gone missing can be told from it.
pub fn swept_json(swept: &[SweptCoin]) -> String {
    let mut out = String::from("[");
    for (place, record) in swept.iter().enumerate() {
        if place > 0 {
            out.push(',');
        }
        out.push_str("{\"key\":");
        json::write_text(&mut out, &record.key);
        out.push_str(",\"before\":");
        write_coin(&mut out, &record.before);
        out.push_str(",\"kept\":");
        out.push_str(if record.kept { "true" } else { "false" });
        out.push('}');
    }
    out.push(']');
    out
}

/// Reads the record of a block's sweep.
pub fn swept_from_json(raw: &[u8]) -> Result<Vec<SweptCoin>, Unreadable> {
    let mut list: GoList<SweptCoin> = GoList::null();
    let mut reader = Reader::new(raw).map_err(|_| Unreadable)?;
    json::read_list(&mut reader, &mut list, "swept", |reader, into| {
        json::read_object(reader, "swept", |reader, name| {
            if json::names_field(name, "key") {
                json::read_text(reader, &mut into.key, "key")
            } else if json::names_field(name, "before") {
                read_coin(reader, &mut into.before, "before")
            } else if json::names_field(name, "kept") {
                json::read_bool(reader, &mut into.kept, "kept")
            } else {
                Ok(())
            }
        })
    })
    .map_err(|_| Unreadable)?;
    Ok(list.to_vec())
}

/// The record of the vault's balance after a block, with the block's
/// identifier.
pub fn vault_json(block_hash: &str, units: i64) -> String {
    let mut out = String::from("{\"h\":");
    json::write_text(&mut out, block_hash);
    out.push_str(",\"v\":");
    out.push_str(&units.to_string());
    out.push('}');
    out
}

/// Reads the record of the vault's balance after a block: nothing unless it
/// can be read, was written for the block with this identifier and is not
/// below nought.
pub fn vault_from_json(raw: &[u8], block_hash: &str) -> Option<i64> {
    let (mut hash, mut units) = (String::new(), 0i64);
    let mut reader = Reader::new(raw).ok()?;
    json::read_object(&mut reader, "vault", |reader, name| {
        if json::names_field(name, "h") {
            json::read_text(reader, &mut hash, "h")
        } else if json::names_field(name, "v") {
            json::read_i64(reader, &mut units, "v")
        } else {
            Ok(())
        }
    })
    .ok()?;
    (hash == block_hash && units >= 0).then_some(units)
}

/// The record of the total work through a block, with the block's
/// identifier. The total is written in plain digits.
pub fn work_json(block_hash: &str, work: u128) -> String {
    let mut out = String::from("{\"h\":");
    json::write_text(&mut out, block_hash);
    out.push_str(",\"w\":");
    json::write_text(&mut out, &work.to_string());
    out.push('}');
    out
}

/// The two texts of a record of total work, the identifier and the total,
/// if the record can be read as one.
fn work_texts(raw: &[u8]) -> Option<(String, String)> {
    let (mut hash, mut work) = (String::new(), String::new());
    let mut reader = Reader::new(raw).ok()?;
    json::read_object(&mut reader, "work", |reader, name| {
        if json::names_field(name, "h") {
            json::read_text(reader, &mut hash, "h")
        } else if json::names_field(name, "w") {
            json::read_text(reader, &mut work, "w")
        } else {
            Ok(())
        }
    })
    .ok()?;
    Some((hash, work))
}

/// The identifier a record of total work was written for, whatever its
/// total says, if the record can be read as one (Go: `latestTipID` reads
/// `entry.Hash` and looks no further).
pub fn work_hash_from_json(raw: &[u8]) -> Option<String> {
    work_texts(raw).map(|(hash, _)| hash)
}

/// The total of a record of total work as the text it is written in, if the
/// record can be read and was written for the block with this identifier. The
/// full check of a chain file compares totals as the Go program does, with
/// numbers of any size (`big.Int`), and a total too large for `u128` is
/// still a total there.
pub fn work_text_from_json(raw: &[u8], block_hash: &str) -> Option<String> {
    let (hash, work) = work_texts(raw)?;
    (hash == block_hash).then_some(work)
}

/// The identifier a record of total work was written for, and the total, if
/// the record can be read.
pub fn work_from_json(raw: &[u8]) -> Option<(String, u128)> {
    let (hash, work) = work_texts(raw)?;
    let digits = work.strip_prefix('+').unwrap_or(&work);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((hash, digits.parse().ok()?))
}

/// The coin of nought that a network's first block makes, and the name it is
/// kept under.
pub fn first_coin() -> (String, Coin) {
    (
        coin_key(crate::genesis::GENESIS_TRANSACTION_ID, 0),
        Coin {
            amount: Amount::from_units(0),
            recipient: crate::genesis::GENESIS_RECIPIENT.to_string(),
            age: 0,
            held_units: 0,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coin(units: i64, age: i64, held: i64) -> Coin {
        Coin {
            amount: Amount::from_units(units),
            recipient: "cvn1someone".to_string(),
            age,
            held_units: held,
        }
    }

    #[test]
    fn a_coin_is_written_as_the_go_program_writes_it() {
        // The form is the Go program's (UTXORecord): `age` and `held` are
        // left out at nought.
        assert_eq!(
            coin_json(&coin(5_000_000_000, 0, 0)),
            r#"{"amount":5000000000,"recipient":"cvn1someone"}"#
        );
        assert_eq!(
            coin_json(&coin(4_000_000_000, 6, 1_000_000_000)),
            r#"{"amount":4000000000,"recipient":"cvn1someone","age":6,"held":1000000000}"#
        );
    }

    #[test]
    fn every_record_reads_back_as_it_was_written() {
        let coins = [coin(0, 0, 0), coin(1, 3, 0), coin(0, 12, 7), coin(9, 1, 2)];
        for coin in &coins {
            assert_eq!(coin_from_json(coin_json(coin).as_bytes()), Ok(coin.clone()));
        }
        let spent: Vec<SpentCoin> = coins
            .iter()
            .enumerate()
            .map(|(place, coin)| SpentCoin {
                key: format!("tx{place}_0"),
                coin: coin.clone(),
            })
            .collect();
        assert_eq!(spent_from_json(spent_json(&spent).as_bytes()), Ok(spent));
        let swept: Vec<SweptCoin> = coins
            .iter()
            .enumerate()
            .map(|(place, coin)| SweptCoin {
                key: format!("tx{place}_1"),
                before: coin.clone(),
                kept: place % 2 == 0,
            })
            .collect();
        assert_eq!(swept_from_json(swept_json(&swept).as_bytes()), Ok(swept));
        assert_eq!(swept_json(&[]), "[]");
        assert_eq!(swept_from_json(b"[]"), Ok(Vec::new()));
        assert_eq!(vault_json("ab", 12), r#"{"h":"ab","v":12}"#);
        assert_eq!(
            vault_from_json(vault_json("ab", 12).as_bytes(), "ab"),
            Some(12)
        );
        assert_eq!(work_json("ab", 300), r#"{"h":"ab","w":"300"}"#);
        assert_eq!(
            work_from_json(work_json("ab", u128::MAX).as_bytes()),
            Some(("ab".to_string(), u128::MAX))
        );
    }

    #[test]
    fn a_record_for_another_block_or_one_that_is_spoilt_is_not_read() {
        assert_eq!(vault_from_json(br#"{"h":"ab","v":12}"#, "cd"), None);
        assert_eq!(vault_from_json(br#"{"h":"ab","v":-1}"#, "ab"), None);
        assert_eq!(vault_from_json(b"{", "ab"), None);
        assert_eq!(work_from_json(br#"{"h":"ab","w":"12x"}"#), None);
        // Found by a reviewer (review R3, finding 4). The Go program holds a
        // total of any size and of either sign. A total below nought, or one
        // that needs more than 128 bits, cannot be held here: the record is
        // taken for missing, and the blocks are added up again.
        assert_eq!(work_from_json(br#"{"h":"ab","w":"-5"}"#), None);
        assert_eq!(
            work_from_json(br#"{"h":"ab","w":"340282366920938463463374607431768211456"}"#),
            None
        );
        assert_eq!(
            work_from_json(br#"{"h":"ab","w":"+7"}"#),
            Some(("ab".to_string(), 7))
        );
        assert_eq!(work_from_json(br#"{"h":"ab","w":""}"#), None);
        assert_eq!(coin_from_json(b"{corrupt"), Err(Unreadable));
        assert_eq!(spent_from_json(b"{}"), Err(Unreadable));
        // An amount that is not a number is read, as an amount no coin can
        // have, and the record is then found unsound.
        let spoilt = coin_from_json(br#"{"amount":"not-a-number","recipient":"x"}"#)
            .expect("the record is read");
        assert!(!coin_record_sound(&spoilt));
        assert!(coin_record_sound(&coin(0, 0, 0)));
        assert!(!coin_record_sound(&coin(1, 0, -1)));
        assert!(!coin_record_sound(&coin(1, 0, MAX_AMOUNT_UNITS + 1)));
    }

    #[test]
    fn a_height_is_read_only_as_a_node_writes_it() {
        assert_eq!(height_key(0), "0000000000000000");
        assert_eq!(height_key(1234), "0000000000001234");
        assert_eq!(height_from_key(b"0000000000001234"), Some(1234));
        for wrong in [
            &b"1234"[..],
            b"damaged",
            b"",
            b"+000000000001234",
            b"-000000000000001",
        ] {
            assert_eq!(height_from_key(wrong), None, "{wrong:?}");
        }
    }
}
