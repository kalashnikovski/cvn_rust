//! Whether a file is a whole pool's record, and whether it adds up.
//!
//! The check is the Go program's (`checkPoolRecordFile` in
//! `node/pool_backup.go`): what the payments say each address has on its
//! way and has been paid is held against its account, and every coin set
//! aside against the payment it is set aside for.
//!
//! It does not compare the record with the chain: a copy may be checked on
//! a machine that has no chain. The file is not changed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cvn_core::amount::format_units;
use cvn_core::network::Network;
use cvn_core::transfer::transaction_id;
use cvn_core::wire::decode_transfer_from_peer;
use cvn_store::backup::{BACKUP_FOLDER, chain_file_is_held};
use cvn_store::check::{Called, open_file_to_read};
use redb::ReadableTable;

use crate::coding::{account_from, block_from, coin_from, coin_key, payment_from, share_from};
use crate::payments::{Payment, PaymentState};
use crate::{
    ACCOUNTS, BLOCKS, BlockState, COINS, Coin, KIND, KIND_IS, META, PAYMENTS, SHARES, read_to_in,
};

/// How a pool's record, and the program that runs on it, are named.
pub const POOL_RECORD: Called = Called {
    file: "pool's record",
    runner: "pool",
};

/// What the check found in a file that passed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub shares: usize,
    pub blocks: usize,
    pub waiting: usize,
    pub confirmed: usize,
    pub lost: usize,
    /// The height of the highest block the pool found, or nought.
    pub newest_block: i64,
    pub addresses: usize,
    pub earned_units: i64,
    pub owed_units: i64,
    pub pending_units: i64,
    pub paid_units: i64,
    /// Paid by the blocks themselves.
    pub in_block_units: i64,
    pub payments: usize,
    pub payments_under_way: usize,
    pub coins: usize,
    pub coin_units: i64,
    /// How far the record had read the chain for the pool's own transfers
    /// (see [`crate::chain`]), or nought if it does not say.
    pub read_to: i64,
}

impl Report {
    /// What the report says of the record, as the Go program says it.
    pub fn sentence(&self) -> String {
        format!(
            "{} address(es), paid {} CVN by the blocks themselves, owed {} CVN, with {} CVN on its way and {} CVN paid by the pool; {} block(s) found, of which {} count, {} are waiting and {} were lost; {} payment(s); {} recent share(s)",
            self.addresses,
            format_units(self.in_block_units),
            format_units(self.owed_units),
            format_units(self.pending_units),
            format_units(self.paid_units),
            self.blocks,
            self.confirmed,
            self.waiting,
            self.lost,
            self.payments,
            self.shares
        )
    }
}

/// Opens a pool's record without changing it and checks that it is whole
/// and that it adds up:
///
///   - every share, block, account and coin in it can be read, and lies
///     under its own name;
///   - the parts of every block that was not lost add up to its reward,
///     and those the block did not pay itself add up to what it paid the
///     pool;
///   - what each address has earned is its parts of the blocks that count,
///     and is what the blocks paid it and what it is owed together;
///   - the coins the record holds are what it owes.
///
/// What is wrong with the file itself comes straight after its name, and
/// what is wrong with what it holds after a colon.
pub fn check_record_file(path: impl AsRef<Path>) -> Result<Report, String> {
    let path = path.as_ref();
    let named = path.display();
    match std::fs::metadata(path) {
        Err(error) => return Err(format!("{named} cannot be read: {error}")),
        Ok(found) if found.len() == 0 => return Err(format!("{named} is empty")),
        Ok(_) => {}
    }
    if chain_file_is_held(path) {
        return Err(format!(
            "{named} is in use by a running pool. Check one of its copies in the {BACKUP_FOLDER} folder, or stop the pool first"
        ));
    }
    let opened = open_file_to_read(path, POOL_RECORD).map_err(|error| error.to_string())?;
    let reading = opened
        .begin_read()
        .map_err(|error| format!("{named} is not a pool's record, or is damaged: {error}"))?;
    check_tables(&reading).map_err(|problem| format!("{named}: {problem}"))
}

fn check_tables(reading: &redb::ReadTransaction) -> Result<Report, String> {
    let missing = "parts of the record are missing from the file (shares, blocks, accounts, payments or coins). It is not a usable copy";
    let unreadable =
        |error: &dyn std::fmt::Display| format!("the file could not be read through: {error}");
    let table = |definition| {
        reading
            .open_table(definition)
            .map_err(|_| missing.to_string())
    };
    let (shares, blocks, accounts, coins, meta, payments) = (
        table(SHARES)?,
        table(BLOCKS)?,
        table(ACCOUNTS)?,
        table(COINS)?,
        table(META)?,
        table(PAYMENTS)?,
    );
    let says = meta.get(KIND).map_err(|error| unreadable(&error))?;
    if says.as_ref().map(|kind| kind.value()) != Some(KIND_IS) {
        return Err("the file does not say that it is a pool's record".to_string());
    }
    let mut report = Report::default();

    for entry in shares.iter().map_err(|error| unreadable(&error))? {
        let (key, value) = entry.map_err(|error| unreadable(&error))?;
        share_from(key.value(), value.value()).ok_or("a share cannot be read")?;
        report.shares += 1;
    }

    // What the blocks say each address should have.
    let mut earned: BTreeMap<String, i64> = BTreeMap::new();
    let mut in_block: BTreeMap<String, i64> = BTreeMap::new();
    for entry in blocks.iter().map_err(|error| unreadable(&error))? {
        let (key, value) = entry.map_err(|error| unreadable(&error))?;
        let block = block_from(key.value(), value.value())
            .ok_or("a block the pool found cannot be read")?;
        report.blocks += 1;
        report.newest_block = report.newest_block.max(block.height);
        // The division of every block, waiting, counted or lost, adds up,
        // and no part is less than nothing.
        let (mut parts, mut kept) = (0i128, 0i128);
        for part in &block.parts {
            if part.units < 0 || part.address.is_empty() {
                return Err(format!("block #{} has a part that cannot be", block.height));
            }
            parts += i128::from(part.units);
            if !part.in_block {
                kept += i128::from(part.units);
            }
        }
        if block.state != BlockState::Lost && parts != i128::from(block.reward_units) {
            return Err(format!(
                "the parts of block #{} add up to {} CVN and its reward was {}",
                block.height,
                units_text(parts),
                format_units(block.reward_units)
            ));
        }
        if block.state != BlockState::Lost && kept != i128::from(block.pool_units) {
            return Err(format!(
                "block #{} paid the pool's address {} CVN, and the parts it did not pay itself add up to {}",
                block.height,
                format_units(block.pool_units),
                units_text(kept)
            ));
        }
        match block.state {
            BlockState::Waiting => report.waiting += 1,
            BlockState::Lost => report.lost += 1,
            BlockState::Confirmed => {
                report.confirmed += 1;
                for part in block.parts.iter().filter(|part| part.units > 0) {
                    add(&mut earned, &part.address, part.units)?;
                    if part.in_block {
                        add(&mut in_block, &part.address, part.units)?;
                    }
                }
            }
        }
    }

    // What the payments say each address has on its way and has been paid.
    let mut pending: BTreeMap<String, i64> = BTreeMap::new();
    let mut paid: BTreeMap<String, i64> = BTreeMap::new();
    let mut under_way: BTreeMap<u64, Payment> = BTreeMap::new();
    let mut taken_from_chain = false;
    for entry in payments.iter().map_err(|error| unreadable(&error))? {
        let (key, value) = entry.map_err(|error| unreadable(&error))?;
        let payment = payment_from(key.value(), value.value()).ok_or("a payment cannot be read")?;
        let serial = payment.serial;
        report.payments += 1;
        if payment.lines.iter().any(|line| {
            line.address.is_empty()
                || line.receives < 0
                || line.debit < line.receives
                || line.beyond < 0
                || line.beyond > line.debit
        }) {
            return Err(format!(
                "payment {serial} has a line that does not hang together"
            ));
        }
        // A payment that was sent is handed to the network again from its
        // transfer until it is mined. Without the transfer it would wait
        // for ever, with its coins set aside.
        if payment.state == PaymentState::Sent
            && (payment.transfer.is_none() || payment.txid.is_empty())
        {
            return Err(format!(
                "payment {serial} was sent, and the record no longer holds its transfer"
            ));
        }
        // A transfer kept with a payment is one that can be read, is the
        // one its identifier names, and is the payment's own. One that is
        // not could never be handed to the network again, and its coins
        // would stay set aside (the third round of outside review, part
        // R11, R-01; the Go program asks the same but for the coins).
        if let Some(problem) = transfer_problem(&payment) {
            return Err(format!("payment {serial} {problem}"));
        }
        if payment.state.under_way()
            && !payment.from_chain
            && let Some(problem) = outputs_problem(&payment)
        {
            return Err(format!("payment {serial} {problem}"));
        }
        match payment.state {
            PaymentState::Prepared | PaymentState::Sent => {
                report.payments_under_way += 1;
                for line in &payment.lines {
                    add(&mut pending, &line.address, line.debit)?;
                }
                under_way.insert(serial, payment);
            }
            PaymentState::Settled => {
                taken_from_chain = taken_from_chain || payment.from_chain;
                for line in &payment.lines {
                    add(&mut paid, &line.address, line.debit)?;
                    add(&mut earned, &line.address, line.beyond)?;
                }
            }
            PaymentState::Returned => {}
        }
    }

    let mut accounted: BTreeSet<String> = BTreeSet::new();
    for entry in accounts.iter().map_err(|error| unreadable(&error))? {
        let (key, value) = entry.map_err(|error| unreadable(&error))?;
        let address = String::from_utf8_lossy(key.value()).into_owned();
        let account = account_from(value.value())
            .filter(|_| std::str::from_utf8(key.value()).is_ok())
            .ok_or_else(|| format!("the account of {address} cannot be read"))?;
        let together = i128::from(account.in_block)
            + i128::from(account.owed)
            + i128::from(account.pending)
            + i128::from(account.paid);
        if account.owed < 0
            || account.pending < 0
            || account.paid < 0
            || account.in_block < 0
            || i128::from(account.earned) != together
        {
            return Err(format!(
                "the account of {address} does not add up: earned {} CVN, paid in blocks {}, owed {}, on its way {}, paid {}",
                format_units(account.earned),
                format_units(account.in_block),
                format_units(account.owed),
                format_units(account.pending),
                format_units(account.paid)
            ));
        }
        let by_blocks = in_block.get(&address).copied().unwrap_or(0);
        if account.in_block != by_blocks {
            return Err(format!(
                "the record says the blocks themselves paid {address} {} CVN, and the blocks that count paid it {}",
                format_units(account.in_block),
                format_units(by_blocks)
            ));
        }
        let by_blocks = earned.get(&address).copied().unwrap_or(0);
        if account.earned != by_blocks {
            return Err(format!(
                "the record says {address} has earned {} CVN, and the blocks that count give it {}",
                format_units(account.earned),
                format_units(by_blocks)
            ));
        }
        let pending = pending.get(&address).copied().unwrap_or(0);
        if account.pending != pending {
            return Err(format!(
                "the record says {address} has {} CVN on its way, and the payments under way hold {} for it",
                format_units(account.pending),
                format_units(pending)
            ));
        }
        let paid = paid.get(&address).copied().unwrap_or(0);
        if account.paid != paid {
            return Err(format!(
                "the record says {address} has been paid {} CVN, and the settled payments paid it {}",
                format_units(account.paid),
                format_units(paid)
            ));
        }
        report.addresses += 1;
        let sums = [
            (&mut report.earned_units, account.earned),
            (&mut report.in_block_units, account.in_block),
            (&mut report.owed_units, account.owed),
            (&mut report.pending_units, account.pending),
            (&mut report.paid_units, account.paid),
        ];
        for (sum, units) in sums {
            *sum = sum
                .checked_add(units)
                .ok_or("the accounts add up to more than there can be")?;
        }
        accounted.insert(address);
    }
    if let Some((address, _)) = earned
        .iter()
        .chain(&pending)
        .chain(&paid)
        .find(|(address, units)| **units != 0 && !accounted.contains(*address))
    {
        return Err(format!(
            "{address} has a part in a block or a payment and no account"
        ));
    }

    let mut held: BTreeMap<String, Coin> = BTreeMap::new();
    for entry in coins.iter().map_err(|error| unreadable(&error))? {
        let (key, value) = entry.map_err(|error| unreadable(&error))?;
        let coin = coin_from(key.value(), value.value())
            .ok_or("one of the pool's coins cannot be read")?;
        report.coins += 1;
        report.coin_units = report
            .coin_units
            .checked_add(coin.units)
            .ok_or("the coins add up to more than there can be")?;
        if coin.held_by != 0 {
            if !under_way.contains_key(&coin.held_by) {
                return Err(format!(
                    "a coin is set aside for payment {}, which is not under way",
                    coin.held_by
                ));
            }
            held.insert(coin_key(&coin.txid, coin.index), coin);
        }
    }
    for (serial, payment) in &under_way {
        let aside: Vec<&Coin> = held
            .values()
            .filter(|coin| coin.held_by == *serial)
            .collect();
        let aside_units = aside
            .iter()
            .fold(0i128, |sum, coin| sum + i128::from(coin.units));
        let spends = i128::from(payment.debits()) + i128::from(payment.change_units);
        if aside_units != spends {
            return Err(format!(
                "payment {serial} spends {} CVN and has coins of {} set aside for it",
                units_text(spends),
                units_text(aside_units)
            ));
        }
        // The coins set aside are exactly the coins it spends, one for
        // one.
        for input in &payment.inputs {
            let is_aside = held
                .get(&coin_key(&input.txid, input.index))
                .is_some_and(|coin| coin.held_by == *serial && coin.units == input.units);
            if !is_aside {
                return Err(format!(
                    "payment {serial} spends a coin that is not set aside for it"
                ));
            }
        }
        if aside.len() != payment.inputs.len() {
            return Err(format!(
                "payment {serial} has {} coins set aside for it and spends {}",
                aside.len(),
                payment.inputs.len()
            ));
        }
    }
    report.read_to = read_to_in(&meta);
    // A record that has taken a payment in from the chain may hold more or
    // less than it owes: such a payment may have spent coins the record
    // never knew.
    if !taken_from_chain
        && i128::from(report.coin_units)
            != i128::from(report.owed_units) + i128::from(report.pending_units)
    {
        return Err(format!(
            "the record holds coins of {} CVN, and owes {} with {} on its way",
            format_units(report.coin_units),
            format_units(report.owed_units),
            format_units(report.pending_units)
        ));
    }
    Ok(report)
}

/// What is wrong with a payment whose outputs are not its lines and its
/// change, in order. Nothing when they are.
fn outputs_problem(payment: &Payment) -> Option<&'static str> {
    let change = usize::from(payment.change_units > 0);
    if payment.outputs.len() != payment.lines.len() + change {
        return Some("has outputs that are not its lines and its change");
    }
    if payment
        .lines
        .iter()
        .zip(&payment.outputs)
        .any(|(line, output)| output.recipient != line.address || output.units != line.receives)
    {
        return Some("has an output that is not what its line says");
    }
    if change == 1
        && payment
            .outputs
            .last()
            .is_some_and(|output| output.units != payment.change_units)
    {
        return Some("has change that is not what it says");
    }
    None
}

/// What is wrong with the transfer a payment holds. Nothing when it holds
/// none, or holds its own.
///
/// A record does not say which network it is of, and a copy may be checked
/// on a machine that has no chain. So the transfer's identifier is worked
/// out for each network this program knows, and must be right for one.
fn transfer_problem(payment: &Payment) -> Option<&'static str> {
    let text = payment.transfer.as_deref()?;
    let Ok(transfer) = decode_transfer_from_peer(text.as_bytes()) else {
        return Some("holds a transfer that cannot be read");
    };
    if payment.state == PaymentState::Sent && transfer.id != payment.txid {
        return Some("was sent, and the record no longer holds its transfer");
    }
    let named_by_its_contents = Network::known_names().iter().any(|name| {
        Network::named(name).is_ok_and(|network| transaction_id(&network, &transfer) == transfer.id)
    });
    if !named_by_its_contents {
        return Some("holds a transfer that has been altered");
    }
    if !payment.state.under_way() || payment.from_chain {
        return None;
    }
    if transfer.outputs.len() != payment.outputs.len()
        || transfer.inputs.len() != payment.inputs.len()
        || transfer.fee.units() != payment.fee_units
    {
        return Some("holds a transfer that is not the payment");
    }
    if payment
        .outputs
        .iter()
        .zip(transfer.outputs.iter())
        .any(|(output, pays)| {
            pays.recipient.trim() != output.recipient || pays.amount.units() != output.units
        })
    {
        return Some("holds a transfer that pays something else");
    }
    if payment
        .inputs
        .iter()
        .zip(transfer.inputs.iter())
        .any(|(input, spends)| {
            spends.source_tx_id != input.txid
                || spends.index != input.index
                || spends.amount_units != input.units
        })
    {
        return Some("holds a transfer that spends other coins");
    }
    None
}

/// Adds units to what an address has, refusing a sum no account can hold.
fn add(sums: &mut BTreeMap<String, i64>, address: &str, units: i64) -> Result<(), String> {
    let sum = sums.entry(address.to_string()).or_default();
    *sum = sum
        .checked_add(units)
        .ok_or_else(|| format!("the parts of {address} add up to more than there can be"))?;
    Ok(())
}

/// A sum of units that may be more than any amount there can be.
fn units_text(units: i128) -> String {
    match i64::try_from(units) {
        Ok(units) => format_units(units),
        Err(_) => "more than there can be".to_string(),
    }
}
