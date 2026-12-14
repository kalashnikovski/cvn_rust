//! Paying out.
//!
//! A pool's node holds no key. It knows what each address is owed, and
//! which of the pool's coins are settled and free, and from those it
//! prepares the payments: who is paid what, from which coins
//! ([`Paying::prepare`]). Signing them is the work of a separate command,
//! run by the pool's operator or by a timer. The command asks the node on
//! the same machine for the payments it has prepared, looks at each
//! ([`payment_looks_right`]), signs it with the pool's key, and hands the
//! signed transfer back. The node checks that each is exactly the payment
//! it prepared, signed by the pool's address ([`Paying::accept_signed`]),
//! records it as sent, and passes it to the network. Then it looks after
//! the payment until its transfer is too deep in the chain to be replaced
//! ([`Paying::settle_payments`]).
//!
//! The command signs what the node says is owed. A node that had been
//! taken over could ask it to sign a wrong payment; what it could not do
//! is learn the key.
//!
//! The steps and the sentences are the Go program's (`node/pool_pay.go`).
//! What is here needs no node: the node is asked through [`Node`]. The
//! port the command and the node talk over, and the command itself, come
//! with the program that runs a pool.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use cvn_core::address::looks_like_address;
use cvn_core::amount::{add_units, format_units};
use cvn_core::economics::{TX_MAX_INPUTS, TX_MAX_OUTPUTS};
use cvn_core::wire::{Transaction, decode_transfer_from_peer};

use crate::chain::{Chain, read_chain, settle};
use crate::coding::coin_key;
use crate::payments::{Payment, PaymentPlan, PaymentState};
use crate::{Coin, PoolRecord};

/// The settings of a payment run. Times are in seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// An address owed this much or more is paid on every run (decided
    /// 23 November 2026: 1 CVN).
    pub minimum_payment_units: i64,
    /// An address owed less than the minimum does not wait until it is
    /// owed that much: once it has gone `pay_any_amount_after` without a
    /// payment, a run pays it whatever it is owed, if that is at least
    /// this (decided 25 November 2026: nothing owed waits past a day).
    /// 0.002 CVN is twice the fee of a payment, so that even an address
    /// paid alone keeps at least half.
    pub smallest_payment_units: i64,
    /// Twelve hours, not twenty-four: runs come some hours apart, and a
    /// run must reach an address within a day of its last payment
    /// whatever the hours between runs.
    pub pay_any_amount_after: i64,
    /// Runs do not begin to the second, and a run stamps its payments a
    /// little after it begins. So the node looks back half an hour less
    /// than the figure it gives out: it does a little better than it
    /// says, never worse.
    pub pay_run_slack: i64,
    /// The fee each payment transfer carries, shared equally among the
    /// addresses it pays (decided 23 November 2026: 0.001 CVN).
    pub payment_fee_units: i64,
    /// A payment prepared and not signed within this time is undone.
    pub prepared_for: i64,
    /// A payment sent and not yet mined is handed to the network again
    /// this often.
    pub resend_every: i64,
    /// How long a transfer may wait for a block before nodes drop it.
    pub mempool_max_age: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            minimum_payment_units: 100_000_000,
            smallest_payment_units: 200_000,
            pay_any_amount_after: 12 * 3_600,
            pay_run_slack: 30 * 60,
            payment_fee_units: 100_000,
            prepared_for: 10 * 60,
            resend_every: 5 * 60,
            mempool_max_age: 2 * 3_600,
        }
    }
}

/// The node a pool runs on, as far as paying out asks it.
pub trait Node: Chain {
    /// Whether the node is catching up with the network, or held from
    /// mining until it has.
    fn catching_up(&self) -> bool;
    /// The smallest coin the network lets a transfer make.
    fn min_output_units(&self) -> i64;
    /// Whether a coin in the pool's record is on the chain as the record
    /// says, belongs to the pool, is not already being spent by a waiting
    /// transfer, and is not about to be swept.
    fn coin_usable(&self, coin: &Coin) -> bool;
    /// Checks everything about a transfer that needs no coins (shape,
    /// identifier and signature) and gives the address that signed it.
    fn signer_of(&self, signed: &Transaction) -> Result<String, String>;
    /// Checks a transfer against the coins as the node would on taking
    /// it, without taking it.
    fn would_take(&self, signed: &Transaction) -> Result<(), String>;
    /// Puts a transfer among those waiting for a block and passes it to
    /// other nodes. Doing it again does no harm. An error is why this node
    /// did not take it just now; "already known" is none.
    fn hand_to_network(&self, signed: &Transaction) -> Result<(), String>;
}

/// What the pool's operator is to be told, in order, and whether a copy of
/// the record is to be made soon.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Told {
    pub said: Vec<String>,
    pub backup_soon: bool,
}

/// A run of payments as prepared: the payments, and why not everything
/// that is due is among them, if it is not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub payments: Vec<Payment>,
    pub reason: String,
}

/// When a payment under way was last handed to the network, and how far
/// the chain has been searched for it.
#[derive(Default)]
struct Resent {
    at: Option<i64>,
    searched: i64,
    /// The block at the height last looked at.
    searched_hash: String,
}

/// The paying out of one pool.
pub struct Paying {
    pub settings: Settings,
    pub pools_address: String,
    /// How many blocks must stand on a block before what is in it counts.
    pub depth: i64,
    resent: Mutex<BTreeMap<u64, Resent>>,
}

impl Paying {
    pub fn new(settings: Settings, pools_address: &str, depth: i64) -> Self {
        Paying {
            settings,
            pools_address: pools_address.to_string(),
            depth,
            resent: Mutex::new(BTreeMap::new()),
        }
    }

    /// Prepares a run of payments (see [`PoolRecord::prepare_payments`]).
    /// `now` is the moment, in seconds since 1970.
    pub fn prepare(
        &self,
        record: &PoolRecord,
        node: &dyn Node,
        now: i64,
        told: &mut Told,
    ) -> Result<Run, String> {
        if node.catching_up() {
            return Err(
                "the pool is catching up with the network; try again when it has".to_string(),
            );
        }
        // Nothing is paid from a record that does not know of everything
        // the pool's address has sent: it would show as owed what has been
        // paid already. The chain is read to its tip first, blocks that
        // have come to count being counted before that.
        told.said.extend(settle(record, node, self.depth).said);
        let reading = read_chain(record, node, &self.pools_address, self.depth, now);
        told.said.extend(reading.said);
        told.backup_soon |= reading.taken_in > 0;
        if !reading.read_to_tip {
            return Err(
                "the pool could not read the chain to its newest block just now; try again in a minute"
                    .to_string(),
            );
        }
        let unknown = record.unknown_transfers();
        if let Some(first) = unknown.first() {
            return Err(format!(
                "the pool's address has sent {} transfer(s) that the pool's record does not know of (the first is {}, in block #{}). That is what a record put back from an older copy looks like, or a transfer sent by hand with the pool's key. Nothing is paid until each is {} blocks deep and the pool has taken it into its record, so that nobody is paid twice",
                unknown.len(),
                first.transfer.id,
                first.height,
                self.depth
            ));
        }
        let settings = &self.settings;
        // Payments prepared earlier and never signed give their amounts
        // and coins back first.
        record.return_stale_payments(
            now.saturating_sub(settings.prepared_for),
            settings.prepared_for,
            settings.mempool_max_age,
            node.tip_height(),
        );
        let (payments, reason) = record
            .prepare_payments(&PaymentPlan {
                now,
                pool_address: &self.pools_address,
                minimum_units: settings.minimum_payment_units,
                fee_units: settings.payment_fee_units,
                smallest_units: settings.smallest_payment_units,
                not_paid_since: now
                    .saturating_add(settings.pay_run_slack)
                    .saturating_sub(settings.pay_any_amount_after),
                min_output_units: node.min_output_units(),
                usable: &|coin| node.coin_usable(coin),
            })
            .map_err(|error| error.to_string())?;
        Ok(Run { payments, reason })
    }

    /// Takes the signed transfer of a prepared payment, and gives its
    /// identifier. It is recorded as sent before it is handed to the
    /// network, so that a program stopped in between still knows of it and
    /// hands it over when it starts again. If this node itself would
    /// refuse the transfer, nothing has left the machine, and the payment
    /// is undone.
    pub fn accept_signed(
        &self,
        record: &PoolRecord,
        node: &dyn Node,
        serial: u64,
        signed: &Transaction,
        now: i64,
        told: &mut Told,
    ) -> Result<String, String> {
        let Some(payment) = record.payment(serial) else {
            return Err(format!("the pool has no payment number {serial}"));
        };
        if payment.state != PaymentState::Prepared {
            if !payment.txid.is_empty() && payment.txid == signed.id {
                return Ok(payment.txid); // handed in twice: once is enough
            }
            let state = match payment.state {
                PaymentState::Prepared => "prepared",
                PaymentState::Sent => "sent",
                PaymentState::Settled => "settled",
                PaymentState::Returned => "returned",
            };
            return Err(format!(
                "payment number {serial} is not waiting to be signed: it is {state}"
            ));
        }
        let signer = node
            .signer_of(signed)
            .map_err(|error| format!("the transfer is not validly signed: {error}"))?;
        if signer.trim() != self.pools_address {
            return Err(format!(
                "the transfer is signed by {signer}; the pool pays from {}",
                self.pools_address
            ));
        }
        payment_matches(&payment, signed, &self.pools_address)?;
        let height = node.tip_height();
        // Tried against the coins before anything is written, so that a
        // transfer this node would refuse is never recorded as sent.
        if let Err(error) = node.would_take(signed) {
            let _ = record.return_payment(serial, height);
            return Err(format!(
                "this node would not take the transfer ({error}). Nothing was sent, and the amounts are owed again"
            ));
        }
        match record.mark_sent(serial, &signed.id, signed.to_json(), now, height) {
            Err(error) => {
                return Err(format!(
                    "the payment could not be recorded as sent: {error}"
                ));
            }
            Ok(None) => {
                return Err(format!(
                    "payment number {serial} is no longer waiting to be signed"
                ));
            }
            Ok(Some(_)) => {}
        }
        self.hand_over(node, signed, told);
        self.resent().entry(serial).or_default().at = Some(now);
        // A copy of the record that knows of this payment.
        told.backup_soon = true;
        told.said.push(format!(
            "💸 [POOL] Payment {serial} sent: {} CVN to {} address(es). Transfer {}",
            format_units(payment.debits()),
            payment.lines.len(),
            signed.id
        ));
        Ok(signed.id.clone())
    }

    fn resent(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Resent>> {
        self.resent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hand_over(&self, node: &dyn Node, signed: &Transaction, told: &mut Told) {
        if let Err(error) = node.hand_to_network(signed) {
            told.said.push(format!(
                "⚠️ [POOL] Transfer {} was not taken by this node just now: {error}",
                signed.id
            ));
        }
    }

    /// Gives back payments the paying command will not sign after all, so
    /// that their amounts and coins need not wait out the ten minutes. It
    /// returns how many it gave back.
    pub fn release(&self, record: &PoolRecord, node: &dyn Node, serials: &[u64]) -> usize {
        let height = node.tip_height();
        serials
            .iter()
            .filter(|serial| record.return_payment(**serial, height).unwrap_or(false))
            .count()
    }

    /// Looks after the payments under way. One prepared and never signed
    /// is undone. One that was sent is looked for in the chain; until it
    /// is found it is handed to the network again from time to time, and
    /// once it is deep enough that it cannot be replaced it is settled. It
    /// returns how many it settled.
    pub fn settle_payments(
        &self,
        record: &PoolRecord,
        node: &dyn Node,
        now: i64,
        told: &mut Told,
    ) -> usize {
        if node.changing() {
            return 0;
        }
        let settings = &self.settings;
        let tip = node.tip_height();
        for serial in record.return_stale_payments(
            now.saturating_sub(settings.prepared_for),
            settings.prepared_for,
            settings.mempool_max_age,
            tip,
        ) {
            told.said.push(format!(
                "💸 [POOL] Payment {serial} was prepared and never signed. Its amounts are owed again."
            ));
        }
        let mut settled = 0;
        for mut payment in record.unsettled_payments() {
            if payment.state != PaymentState::Sent || payment.txid.is_empty() {
                continue;
            }
            if node.changing() {
                return settled;
            }
            let serial = payment.serial;
            // Is it still in the block it was found in? The chain may have
            // changed.
            if payment.mined_at_height > 0
                && node.hash_at(payment.mined_at_height) != payment.mined_in_block
            {
                // Go: where the record cannot be told, the payment goes on
                // with the height of the block that is gone, and is
                // settled on it once the chain is high enough: amounts
                // counted as paid for a transfer that is in no block. That
                // is mended here: it is left as it is and looked at again
                // (the third round of outside review, part R11, R-02).
                if let Err(error) = record.note_mined(serial, 0, "") {
                    told.said.push(format!(
                        "⚠️ [POOL] Payment {serial} is no longer in block #{}, and that could not be written into the pool's record: {error}. Nothing is settled; it is looked at again.",
                        payment.mined_at_height
                    ));
                    continue;
                }
                payment.mined_at_height = 0;
                payment.mined_in_block = String::new();
                if let Some(resent) = self.resent().get_mut(&serial) {
                    resent.searched = 0;
                }
            }
            if payment.mined_at_height == 0 {
                // The transfer is looked for from a little below where the
                // chain stood when it was sent: the block at that height
                // may itself be replaced by one that carries it. A height
                // already looked at is looked at again if the block there
                // has changed since.
                let floor = payment
                    .sent_at_height
                    .saturating_sub(self.depth)
                    .saturating_add(1)
                    .max(1);
                let (searched, last_sent, searched_hash) = {
                    let mut resent = self.resent();
                    let resent = resent.entry(serial).or_default();
                    (resent.searched, resent.at, resent.searched_hash.clone())
                };
                let from =
                    if searched == 0 || searched < floor || node.hash_at(searched) != searched_hash
                    {
                        floor
                    } else {
                        searched + 1
                    };
                let found = (from..=tip).find_map(|height| {
                    let block = node.block_at(height)?;
                    block
                        .transfers
                        .iter()
                        .any(|transfer| transfer.id == payment.txid)
                        .then_some((height, block.hash))
                });
                if let Some((height, hash)) = found {
                    if record.note_mined(serial, height, &hash).is_ok() {
                        payment.mined_at_height = height;
                        payment.mined_in_block = hash;
                    }
                } else {
                    {
                        let mut resent = self.resent();
                        let resent = resent.entry(serial).or_default();
                        resent.searched = tip;
                        resent.searched_hash = node.hash_at(tip);
                    }
                    let due =
                        last_sent.is_none_or(|at| now.saturating_sub(at) >= settings.resend_every);
                    if due {
                        match payment
                            .transfer
                            .as_deref()
                            .map(|text| decode_transfer_from_peer(text.as_bytes()))
                        {
                            Some(Ok(signed)) => self.hand_over(node, &signed, told),
                            Some(Err(_)) | None => told.said.push(format!(
                                "⚠️ [POOL] Payment {serial} was sent, and the pool's record does not hold its transfer {} to hand to the network again.",
                                payment.txid
                            )),
                        }
                        self.resent().entry(serial).or_default().at = Some(now);
                    }
                }
            }
            if payment.mined_at_height > 0
                && tip >= payment.mined_at_height.saturating_add(self.depth)
            {
                match record.settle_payment(serial, tip) {
                    Err(error) => told.said.push(format!(
                        "⚠️ [POOL] Payment {serial} could not be settled in the pool's record: {error}"
                    )),
                    Ok(None) => {}
                    Ok(Some(done)) => {
                        settled += 1;
                        self.resent().remove(&serial);
                        told.said.push(format!(
                            "✅ [POOL] Payment {} is settled: {} CVN paid to {} address(es), in block #{}.",
                            done.serial,
                            format_units(done.debits()),
                            done.lines.len(),
                            done.mined_at_height
                        ));
                    }
                }
            }
        }
        settled
    }
}

/// Whether a signed transfer is exactly the payment that was prepared: the
/// same coins, the same outputs in the same order, the same fee, from the
/// pool's address, and nothing besides.
pub fn payment_matches(
    payment: &Payment,
    signed: &Transaction,
    pools_address: &str,
) -> Result<(), String> {
    if signed.witness.trim() != pools_address {
        return Err("the transfer is not from the pool's address".to_string());
    }
    if signed.fee.units() != payment.fee_units {
        return Err(format!(
            "the transfer's fee is {} CVN; the payment was prepared with {}",
            format_units(signed.fee.units()),
            format_units(payment.fee_units)
        ));
    }
    if signed.data_size_kb != 0.0 || signed.size_oddly_written || !signed.extra.is_empty() {
        return Err("the transfer carries something the payment did not".to_string());
    }
    if signed.inputs.len() != payment.inputs.len() || signed.outputs.len() != payment.outputs.len()
    {
        return Err(format!(
            "the transfer spends {} coins into {} outputs; the payment was prepared with {} and {}",
            signed.inputs.len(),
            signed.outputs.len(),
            payment.inputs.len(),
            payment.outputs.len()
        ));
    }
    for (place, (input, got)) in payment.inputs.iter().zip(signed.inputs.iter()).enumerate() {
        if got.source_tx_id != input.txid
            || got.index != input.index
            || got.amount_units != input.units
        {
            return Err(format!(
                "coin {} of the transfer is not the coin the payment was prepared with",
                place + 1
            ));
        }
    }
    for (place, (output, got)) in payment
        .outputs
        .iter()
        .zip(signed.outputs.iter())
        .enumerate()
    {
        if got.recipient != output.recipient || got.amount.units() != output.units {
            return Err(format!(
                "output {} of the transfer is not what the payment was prepared with",
                place + 1
            ));
        }
    }
    Ok(())
}

/// The paying command's own look at a payment before it signs: the figures
/// add up, the fee is the small one a pool charges, and any change comes
/// back to the pool. It cannot know who is owed what; that is the node's
/// record. It can refuse to sign something that does not hang together.
/// `fee_units` is the fee the node says, and `own_fee_units` the one this
/// program knows.
///
/// Not as the Go program does in one thing: of a transfer that combines
/// the pool's own coins, too, no coin may be named twice and the coins are
/// added up without wrapping round. The Go program asks both only of a
/// payment that pays somebody.
pub fn payment_looks_right(
    payment: &Payment,
    own_address: &str,
    fee_units: i64,
    own_fee_units: i64,
    min_output_units: i64,
) -> Result<(), String> {
    let mut spent = 0i64;
    let mut coins_seen: BTreeSet<String> = BTreeSet::new();
    let mut problem_with_coins: Option<String> = None;
    for input in &payment.inputs {
        if input.units <= 0 {
            problem_with_coins = Some("it spends a coin of no amount".to_string());
            break;
        }
        if !coins_seen.insert(coin_key(&input.txid, input.index)) {
            problem_with_coins = Some("it spends one coin twice".to_string());
            break;
        }
        match add_units(spent, input.units) {
            Ok(sum) => spent = sum,
            Err(error) => {
                problem_with_coins = Some(error.to_string());
                break;
            }
        }
    }
    // A transfer that combines the pool's own coins pays nobody, carries
    // no fee, and sends all of it back to the pool's address.
    if payment.lines.is_empty() {
        if let Some(problem) = problem_with_coins {
            return Err(problem);
        }
        let to_the_pool = payment.outputs.len() == 1
            && payment.outputs[0].recipient == own_address
            && payment.outputs[0].units == spent;
        if payment.inputs.len() < 2
            || payment.inputs.len() > TX_MAX_INPUTS
            || payment.fee_units != 0
            || payment.change_units != spent
            || !to_the_pool
        {
            return Err(
                "it pays nobody and is not a combining of the pool's own coins".to_string(),
            );
        }
        // Go: the coin it makes is not held to the smallest a coin may be,
        // and no node would take it (the third round of outside review,
        // part R11, P-06).
        if spent < min_output_units.max(1) {
            return Err(format!(
                "it makes one coin of {} CVN, which is too small to be one",
                format_units(spent)
            ));
        }
        return Ok(());
    }
    if payment.inputs.is_empty()
        || payment.inputs.len() > TX_MAX_INPUTS
        || payment.outputs.len() > TX_MAX_OUTPUTS
    {
        return Err(format!(
            "it pays {} addresses from {} coins",
            payment.lines.len(),
            payment.inputs.len()
        ));
    }
    // The fee is the one this program knows, not whatever the node says.
    if payment.fee_units != fee_units || payment.fee_units != own_fee_units {
        return Err(format!(
            "its fee is {} CVN",
            format_units(payment.fee_units)
        ));
    }
    if let Some(problem) = problem_with_coins {
        return Err(problem);
    }
    let mut paid_seen: BTreeSet<&str> = BTreeSet::new();
    if payment
        .lines
        .iter()
        .any(|line| !paid_seen.insert(line.address.as_str()))
    {
        return Err("it pays one address twice".to_string());
    }
    // Go: change below nought is no output, and is taken from what the
    // transfer spends all the same, so that a payment that pays out more
    // than its coins hold adds up; and change too small to be a coin, which
    // no node takes, is let through. Change is nought, or a coin (the third
    // round of outside review, part R11, P-06).
    if payment.change_units < 0
        || (payment.change_units > 0 && payment.change_units < min_output_units.max(1))
    {
        return Err(format!(
            "its change is {} CVN",
            format_units(payment.change_units)
        ));
    }
    let has_change = payment.change_units > 0;
    if payment.outputs.len() != payment.lines.len() + usize::from(has_change) {
        return Err(format!(
            "it has {} outputs for {} addresses",
            payment.outputs.len(),
            payment.lines.len()
        ));
    }
    let (mut paid, mut debited) = (0i64, 0i64);
    for (place, (line, output)) in payment.lines.iter().zip(&payment.outputs).enumerate() {
        if output.recipient != line.address
            || output.units != line.receives
            || !looks_like_address(&line.address)
        {
            return Err(format!(
                "its output {} does not match the address it is for",
                place + 1
            ));
        }
        if line.receives < min_output_units.max(1) || line.receives > line.debit {
            return Err(format!(
                "it pays {} CVN against {} owed",
                format_units(line.receives),
                format_units(line.debit)
            ));
        }
        paid = add_units(paid, line.receives).map_err(|error| error.to_string())?;
        debited = add_units(debited, line.debit).map_err(|error| error.to_string())?;
    }
    if has_change
        && payment.outputs.last().is_none_or(|change| {
            change.recipient != own_address || change.units != payment.change_units
        })
    {
        return Err("its change does not come back to the pool's address".to_string());
    }
    let with_fee = paid.checked_add(payment.fee_units);
    let with_change = with_fee.and_then(|sum| sum.checked_add(payment.change_units));
    if with_fee != Some(debited) || with_change != Some(spent) {
        return Err(format!(
            "its figures do not add up: {} spent, {} paid, {} fee, {} change",
            format_units(spent),
            format_units(paid),
            format_units(payment.fee_units),
            format_units(payment.change_units)
        ));
    }
    Ok(())
}

/// Whether any coin is spent by two payments of one run: no more than one
/// of them could be mined, and the other would wait two hours with its
/// amounts on their way (the third round of outside review, part R11,
/// P-06; the Go program does not ask).
pub fn no_coin_in_two_payments(payments: &[Payment]) -> Result<(), String> {
    let mut spent_by: BTreeMap<String, u64> = BTreeMap::new();
    for payment in payments {
        for input in &payment.inputs {
            let coin = coin_key(&input.txid, input.index);
            match spent_by.get(&coin) {
                Some(first) if *first != payment.serial => {
                    return Err(format!(
                        "payments {first} and {} spend the same coin",
                        payment.serial
                    ));
                }
                Some(_) => {}
                None => {
                    spent_by.insert(coin, payment.serial);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::chain::SeenBlock;
    use crate::payments::PaymentPlan;
    use crate::{Found, Part};

    /// A chain of twenty blocks that carry no transfers, none of them the
    /// block the record says the payment was mined in.
    struct OtherBlocks;

    impl Chain for OtherBlocks {
        fn tip_height(&self) -> i64 {
            20
        }

        fn block_at(&self, height: i64) -> Option<SeenBlock> {
            (1..=20).contains(&height).then(|| SeenBlock {
                height,
                hash: format!("other{height}"),
                prev_hash: format!("other{}", height - 1),
                reward_tx: String::new(),
                transfers: Vec::new(),
            })
        }

        fn changing(&self) -> bool {
            false
        }
    }

    impl Node for OtherBlocks {
        fn catching_up(&self) -> bool {
            false
        }

        fn min_output_units(&self) -> i64 {
            10_000
        }

        fn coin_usable(&self, _: &Coin) -> bool {
            true
        }

        fn signer_of(&self, _: &Transaction) -> Result<String, String> {
            Err("nothing is signed in this test".to_string())
        }

        fn would_take(&self, _: &Transaction) -> Result<(), String> {
            Ok(())
        }

        fn hand_to_network(&self, _: &Transaction) -> Result<(), String> {
            Ok(())
        }
    }

    // The third round of outside review, part R11, R-02 (the Go program
    // has it too): a payment's block was replaced, and the record could
    // not be told. The payment went on with the height of the block that
    // is gone, and was settled on it: the amounts counted as paid, the
    // coins gone from the record and change recorded that is no coin,
    // for a transfer that is in no block.
    #[test]
    fn a_payment_whose_block_was_replaced_is_not_settled_when_the_record_cannot_be_told() {
        const CVN: i64 = 100_000_000;
        let folder = tempfile::tempdir().expect("a folder for the test");
        let record = PoolRecord::open(folder.path().join("pool_devnet.db"), 100).expect("a record");
        let address = |number: u32| {
            cvn_core::address::complete_older_address(&format!(
                "{}{number:040x}",
                cvn_core::address::ADDRESS_PREFIX
            ))
            .expect("an address")
        };
        let (miner, pool) = (address(1), address(2));
        record
            .add_block(Found {
                height: 7,
                hash: "h7".to_string(),
                at: 100,
                finder: miner.clone(),
                difficulty: 50,
                reward_units: 3 * CVN,
                window_work: 100,
                parts: vec![Part {
                    address: miner.clone(),
                    units: 3 * CVN,
                    work: 100,
                    in_block: false,
                }],
                pool_output: 0,
                pool_units: 3 * CVN,
            })
            .expect("the block is recorded");
        record
            .decide(7, "h7", true, 10, "reward-of-7")
            .expect("the block is counted");
        let settings = Settings::default();
        let (prepared, _) = record
            .prepare_payments(&PaymentPlan {
                now: 1_000,
                pool_address: &pool,
                minimum_units: settings.minimum_payment_units,
                fee_units: settings.payment_fee_units,
                smallest_units: 0,
                not_paid_since: 0,
                min_output_units: 10_000,
                usable: &|_| true,
            })
            .expect("a run");
        assert_eq!(prepared.len(), 1);
        record
            .mark_sent(1, "t1", "{}".to_string(), 1_010, 10)
            .expect("written")
            .expect("it was prepared");
        // Mined in block 11, which has since been replaced.
        record.note_mined(1, 11, "h11").expect("written");

        let paying = Paying::new(settings, &pool, 3);
        let mut told = Told::default();
        record.writings_to_fail.store(1, Ordering::SeqCst);
        let settled = paying.settle_payments(&record, &OtherBlocks, 1_020, &mut told);
        assert_eq!(settled, 0, "{:?}", told.said);
        let kept = record.payment(1).expect("kept");
        assert_eq!(kept.state, PaymentState::Sent);
        assert_eq!(record.account(&miner, 50).0.paid, 0);
        assert!(
            told.said
                .iter()
                .any(|line| line.contains("could not be written")),
            "{:?}",
            told.said
        );
        // Once the record can be written again, the transfer is looked for
        // afresh.
        paying.settle_payments(&record, &OtherBlocks, 1_030, &mut told);
        assert_eq!(record.payment(1).expect("kept").mined_at_height, 0);
    }
}
