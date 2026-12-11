//! Paying out: what the record keeps.
//!
//! What an address is owed is paid by an ordinary transfer from the pool's
//! address. The record keeps every payment and what stage it has reached,
//! so that whatever happens to the program in between, nobody is paid twice
//! and nobody's payment is forgotten.
//!
//! A payment goes through these states:
//!
//!   - prepared: the pool has worked out who is paid what and which of its
//!     coins pay for it, and set both aside. The transfer is not signed
//!     yet.
//!   - sent: the signed transfer was handed to the network.
//!   - settled: the transfer is in a block with enough blocks on it that it
//!     cannot be replaced. The amounts are paid.
//!   - returned: the amounts are owed again and the coins free.
//!
//! A payment that was sent is never returned. The coins it spends are
//! final, and only the pool's key can spend them, so the transfer stays
//! good until it is mined; making a second payment for the same amounts
//! could only ever pay somebody twice. There is one exception, and it
//! needs the pool's key used outside the pool: a transfer sent by hand
//! that spends one of the same coins and is too deep in the chain to be
//! replaced (see [`crate::chain`]).
//!
//! The record keeps its own list of the coins it may spend: the reward of
//! each block that has come to count, and the change of each payment that
//! has settled. Both are too deep in the chain to be replaced, so a
//! payment built on them cannot be undone by the chain changing. Anything
//! else that arrives at the pool's address is left alone.
//!
//! The steps are the Go program's (`node/pool_payments.go`). Where this
//! record does otherwise, the place says so.

use std::collections::{BTreeMap, BTreeSet};

use cvn_core::address::looks_like_address;
use cvn_core::amount::format_units;
use cvn_core::economics::{TX_MAX_INPUTS, TX_MAX_OUTPUTS};

use crate::coding::{account_bytes, coin_bytes, coin_key, payment_bytes, payment_key};
use crate::{ACCOUNTS, Account, COINS, Coin, PAYMENTS, PoolRecord, RecordError, State};

/// How many finished payments are kept in memory for the pool's page. All
/// of them stay in the file.
pub const PAYMENTS_KEPT: usize = 100;

/// What stage a payment has reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentState {
    Prepared,
    Sent,
    Settled,
    Returned,
}

impl PaymentState {
    /// Whether the payment is neither settled nor returned yet.
    pub fn under_way(self) -> bool {
        matches!(self, PaymentState::Prepared | PaymentState::Sent)
    }
}

/// One address in a payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentLine {
    pub address: String,
    /// What is taken from what the address was owed.
    pub debit: i64,
    /// What reaches it: the debit less its share of the transfer's fee.
    pub receives: i64,
    /// Only in a payment taken into the record from the chain: how much of
    /// the debit was more than the record said the address was owed.
    pub beyond: i64,
}

/// A coin a transfer spends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spent {
    pub txid: String,
    pub index: i64,
    pub units: i64,
}

/// What a transfer pays to one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pays {
    pub recipient: String,
    pub units: i64,
}

/// One transfer from the pool's address, paying the addresses of its
/// lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payment {
    /// Its number: the first payment is 1.
    pub serial: u64,
    pub state: PaymentState,
    pub prepared_at: i64,
    pub sent_at: i64,
    pub sent_at_height: i64,
    pub fee_units: i64,
    pub change_units: i64,
    pub lines: Vec<PaymentLine>,
    /// The transfer as prepared: the coins it spends and what it pays, one
    /// output for each line in order and then the change, if there is any.
    pub inputs: Vec<Spent>,
    pub outputs: Vec<Pays>,
    /// Once signed: the transfer's identifier, and the transfer itself as
    /// the network takes it, kept to hand to the network again.
    pub txid: String,
    pub transfer: Option<String>,
    /// Where it was mined, once it was.
    pub mined_at_height: i64,
    pub mined_in_block: String,
    pub decided_at_height: i64,
    /// A payment the record did not make: a transfer from the pool's
    /// address that was found in the chain and taken into the record.
    pub from_chain: bool,
}

impl Payment {
    /// What the payment takes from what its addresses were owed.
    pub fn debits(&self) -> i64 {
        self.lines
            .iter()
            .fold(0i64, |sum, line| sum.saturating_add(line.debit))
    }
}

impl State {
    /// Keeps in memory every payment still under way and the newest
    /// finished ones.
    pub(crate) fn forget_old_payments(&mut self) {
        let finished = self
            .payments
            .iter()
            .filter(|payment| !payment.state.under_way())
            .count();
        let mut drop = finished.saturating_sub(PAYMENTS_KEPT);
        self.payments.retain(|payment| {
            if drop > 0 && !payment.state.under_way() {
                drop -= 1;
                return false;
            }
            true
        });
    }
}

impl PoolRecord {
    /// The newest payments, newest first, and no more than `limit`.
    pub fn payments(&self, limit: usize) -> Vec<Payment> {
        self.state()
            .payments
            .iter()
            .rev()
            .take(limit)
            .cloned()
            .collect()
    }

    /// The payments still prepared or sent, oldest first.
    pub fn unsettled_payments(&self) -> Vec<Payment> {
        self.state()
            .payments
            .iter()
            .filter(|payment| payment.state.under_way())
            .cloned()
            .collect()
    }
}

/// How one run of payments is to be built.
pub struct PaymentPlan<'a> {
    /// The moment, in seconds since 1970.
    pub now: i64,
    pub pool_address: &'a str,
    /// An address owed this much or more is paid.
    pub minimum_units: i64,
    /// The fee of each transfer, shared among those it pays.
    pub fee_units: i64,
    /// An address owed less than the minimum is paid all the same if it is
    /// owed at least this and no payment to it has been prepared after
    /// `not_paid_since`. With nought there is no such second rule.
    pub smallest_units: i64,
    pub not_paid_since: i64,
    /// The smallest coin the network lets a transfer make.
    pub min_output_units: i64,
    /// Whether a coin the record holds is really there to be spent: on the
    /// chain, the pool's, and not already in a waiting transfer.
    pub usable: &'a dyn Fn(&Coin) -> bool,
}

const NOT_ENOUGH_COINS: &str = "the pool's address does not hold enough settled coins for everything that is owed; the rest is paid on a later run";

impl State {
    fn payment_place(&self, serial: u64) -> Option<usize> {
        self.payments
            .iter()
            .position(|payment| payment.serial == serial)
    }
}

impl PoolRecord {
    /// One payment, if it is among those kept in memory.
    pub fn payment(&self, serial: u64) -> Option<Payment> {
        let state = self.state();
        state
            .payment_place(serial)
            .map(|place| state.payments[place].clone())
    }

    /// The pool's coins in the record: how many are free, how many held by
    /// a payment under way, and what each kind adds up to.
    pub fn coins_held(&self) -> (usize, usize, i64, i64) {
        let state = self.state();
        let (mut free, mut held, mut free_units, mut held_units) = (0, 0, 0i64, 0i64);
        for coin in state.coins.values() {
            if coin.held_by == 0 {
                free += 1;
                free_units = free_units.saturating_add(coin.units);
            } else {
                held += 1;
                held_units = held_units.saturating_add(coin.units);
            }
        }
        (free, held, free_units, held_units)
    }

    /// Works out a run of payments and sets it aside: every address owed
    /// at least the minimum, and every address owed less that has gone
    /// long enough without a payment (see [`PaymentPlan`]), in transfers
    /// of up to 49 addresses each, the most owed first, for as far as the
    /// pool's free coins reach. It returns the payments prepared and, if
    /// some or all of what is due could not be prepared, why.
    ///
    /// Not as the Go program does, in three things. An address that is no
    /// address of the network is passed over: the Go program prepares a
    /// payment to it, the paying command refuses the whole run for it, and
    /// nobody is paid for as long as that address is owed. The pool's own
    /// address is passed over too: the Go program pays it, a share of the
    /// fee is spent on moving the pool's coin to the pool, and the coin
    /// that arrives is not in the record's list. And coins are combined
    /// only when there are more of them than one transfer may spend: the
    /// Go program combines any two or more whenever nobody could be paid,
    /// also when it is the change that would be too small to be a coin,
    /// which combining does not mend.
    pub fn prepare_payments(
        &self,
        plan: &PaymentPlan<'_>,
    ) -> Result<(Vec<Payment>, String), RecordError> {
        let smallest_coin = plan.min_output_units.max(1);
        let least = plan.fee_units.saturating_add(smallest_coin);
        if plan.fee_units < 0 || plan.minimum_units <= least {
            return Err(RecordError(
                "the minimum payment must be more than the fee and the smallest coin together"
                    .to_string(),
            ));
        }
        if plan.smallest_units != 0
            && (plan.smallest_units <= least || plan.smallest_units > plan.minimum_units)
        {
            return Err(RecordError(
                "the smallest payment must be more than the fee and the smallest coin together, and no more than the minimum payment"
                    .to_string(),
            ));
        }
        let mut state = self.state();
        // The addresses paid lately: those with a line in a payment
        // prepared after the time the plan names. A payment that was
        // undone paid nobody. A payment dated later than now was stamped
        // by a clock that has since been set back; it is not counted, or
        // its addresses would wait for as long as the clock had been
        // wrong. (Only the newest payments are kept in memory: a pool that
        // makes more than a hundred payments in twelve hours forgets the
        // oldest of them here, and may pay such an address a small amount
        // sooner than twelve hours on. That errs towards paying.)
        let mut paid_lately: BTreeSet<&str> = BTreeSet::new();
        if plan.smallest_units > 0 {
            for payment in &state.payments {
                if payment.state == PaymentState::Returned
                    || payment.prepared_at <= plan.not_paid_since
                    || payment.prepared_at > plan.now
                {
                    continue;
                }
                paid_lately.extend(payment.lines.iter().map(|line| line.address.as_str()));
            }
        }
        let mut due: Vec<(String, i64)> = Vec::new();
        // Owed enough to be paid, but paid too lately; and owed enough,
        // but not to be paid at all.
        let (mut waiting, mut passed_over) = (0usize, 0usize);
        for (address, account) in &state.accounts {
            let small = plan.smallest_units > 0 && account.owed >= plan.smallest_units;
            let lately = paid_lately.contains(address.as_str());
            let is_due = account.owed >= plan.minimum_units || (small && !lately);
            if is_due && (address == plan.pool_address || !looks_like_address(address)) {
                passed_over += 1;
            } else if is_due {
                due.push((address.clone(), account.owed));
            } else if small {
                waiting += 1;
            }
        }
        let with_passed_over = |reason: String| {
            if passed_over == 0 {
                return reason;
            }
            let passed = format!(
                "{passed_over} address(es) in the pool's record are owed and are not paid: one that is no address of this network, or the pool's own"
            );
            if reason.is_empty() {
                passed
            } else {
                format!("{reason}; {passed}")
            }
        };
        if due.is_empty() {
            let reason = if passed_over > 0 {
                String::new()
            } else if waiting > 0 {
                format!(
                    "nobody is owed {} CVN or more; {waiting} address(es) owed less were paid too lately to be paid again yet, and are paid on a later run",
                    format_units(plan.minimum_units)
                )
            } else if plan.smallest_units > 0 {
                format!(
                    "nobody is owed {} CVN or more, the least the pool pays",
                    format_units(plan.smallest_units)
                )
            } else {
                format!(
                    "nobody is owed {} CVN or more yet",
                    format_units(plan.minimum_units)
                )
            };
            return Ok((Vec::new(), with_passed_over(reason)));
        }
        due.sort_by(|one, other| other.1.cmp(&one.1).then_with(|| one.0.cmp(&other.0)));
        let smallest_due = due.last().map(|owing| owing.1).unwrap_or(0);

        let mut free: Vec<Coin> = state
            .coins
            .values()
            .filter(|coin| coin.held_by == 0 && coin.units > 0 && (plan.usable)(coin))
            .cloned()
            .collect();
        free.sort_by(|one, other| {
            other.units.cmp(&one.units).then_with(|| {
                coin_key(&one.txid, one.index).cmp(&coin_key(&other.txid, other.index))
            })
        });

        // One output is kept for the change.
        let per_transfer = TX_MAX_OUTPUTS - 1;
        let fits = |gathered: i64, need: i64| {
            gathered == need || gathered.saturating_sub(need) >= smallest_coin
        };
        let too_much = || RecordError("an account cannot hold what is on its way".to_string());
        let mut prepared: Vec<Payment> = Vec::new();
        let mut accounts: BTreeMap<String, Account> = BTreeMap::new();
        let mut held: BTreeMap<String, Coin> = BTreeMap::new();
        let mut reason = String::new();
        let mut serial = state.next_payment;
        let mut rest: &[(String, i64)] = &due;
        while !rest.is_empty() {
            // Coins for the group, the largest first. If they do not
            // reach, or would leave change too small to be a coin, the
            // address owed least is left for the next run and the rest
            // tried again.
            let mut size = rest.len().min(per_transfer);
            let (mut need, mut gathered) = (0i64, 0i64);
            let mut chosen = 0usize;
            while size > 0 {
                need = rest[..size]
                    .iter()
                    .fold(0i64, |sum, owing| sum.saturating_add(owing.1));
                (gathered, chosen) = (0, 0);
                for coin in &free {
                    if (gathered >= need && fits(gathered, need)) || chosen >= TX_MAX_INPUTS {
                        break;
                    }
                    chosen += 1;
                    gathered = gathered.saturating_add(coin.units);
                }
                if fits(gathered, need) {
                    break;
                }
                size -= 1;
            }
            if size == 0 {
                // The address owed most cannot be paid from the coins
                // there are. It waits, and the others are tried.
                reason = NOT_ENOUGH_COINS.to_string();
                rest = &rest[1..];
                continue;
            }
            let group = &rest[..size];
            let mut payment = Payment {
                serial,
                state: PaymentState::Prepared,
                prepared_at: plan.now,
                sent_at: 0,
                sent_at_height: 0,
                fee_units: plan.fee_units,
                change_units: gathered - need,
                lines: Vec::new(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                txid: String::new(),
                transfer: None,
                mined_at_height: 0,
                mined_in_block: String::new(),
                decided_at_height: 0,
                from_chain: false,
            };
            serial += 1;
            // The fee is shared equally; the units that do not divide fall
            // on the first addresses, one each.
            let count = size as i64;
            let (share, odd) = (plan.fee_units / count, plan.fee_units % count);
            for (place, (address, units)) in group.iter().enumerate() {
                let receives = units - share - i64::from((place as i64) < odd);
                payment.lines.push(PaymentLine {
                    address: address.clone(),
                    debit: *units,
                    receives,
                    beyond: 0,
                });
                payment.outputs.push(Pays {
                    recipient: address.clone(),
                    units: receives,
                });
                let mut account = accounts
                    .get(address)
                    .or_else(|| state.accounts.get(address))
                    .copied()
                    .unwrap_or_default();
                account.owed -= units;
                account.pending = account.pending.checked_add(*units).ok_or_else(too_much)?;
                accounts.insert(address.clone(), account);
            }
            if payment.change_units > 0 {
                payment.outputs.push(Pays {
                    recipient: plan.pool_address.to_string(),
                    units: payment.change_units,
                });
            }
            for mut coin in free.drain(..chosen) {
                payment.inputs.push(Spent {
                    txid: coin.txid.clone(),
                    index: coin.index,
                    units: coin.units,
                });
                coin.held_by = payment.serial;
                held.insert(coin_key(&coin.txid, coin.index), coin);
            }
            prepared.push(payment);
            rest = &rest[size..];
            // Addresses left out of this group for want of coins are not
            // tried again in this run.
            if size < per_transfer && !rest.is_empty() && free.is_empty() {
                reason = NOT_ENOUGH_COINS.to_string();
                break;
            }
        }
        // Nobody could be paid, though the pool holds enough in all: its
        // coins are too many and too small for the 200 a transfer may
        // spend. They are combined first, in a transfer to the pool's own
        // address with no fee and nobody paid, and the payment follows on
        // a later run.
        if prepared.is_empty() && free.len() > TX_MAX_INPUTS {
            let all = free
                .iter()
                .fold(0i64, |sum, coin| sum.saturating_add(coin.units));
            if all >= smallest_due {
                let mut combine = Payment {
                    serial,
                    state: PaymentState::Prepared,
                    prepared_at: plan.now,
                    sent_at: 0,
                    sent_at_height: 0,
                    fee_units: 0,
                    change_units: 0,
                    lines: Vec::new(),
                    inputs: Vec::new(),
                    outputs: Vec::new(),
                    txid: String::new(),
                    transfer: None,
                    mined_at_height: 0,
                    mined_in_block: String::new(),
                    decided_at_height: 0,
                    from_chain: false,
                };
                serial += 1;
                for mut coin in free.drain(..TX_MAX_INPUTS) {
                    combine.inputs.push(Spent {
                        txid: coin.txid.clone(),
                        index: coin.index,
                        units: coin.units,
                    });
                    combine.change_units = combine.change_units.saturating_add(coin.units);
                    coin.held_by = combine.serial;
                    held.insert(coin_key(&coin.txid, coin.index), coin);
                }
                combine.outputs.push(Pays {
                    recipient: plan.pool_address.to_string(),
                    units: combine.change_units,
                });
                prepared.push(combine);
                reason = "the pool's coins are too small to pay with; this run combines them, and the payments follow on a later run".to_string();
            }
        }
        if prepared.is_empty() {
            return Ok((Vec::new(), with_passed_over(reason)));
        }

        self.write(|writing| {
            let mut payments = writing.open_table(PAYMENTS)?;
            for payment in &prepared {
                payments.insert(
                    payment_key(payment.serial).as_slice(),
                    payment_bytes(payment).as_slice(),
                )?;
            }
            let mut coins = writing.open_table(COINS)?;
            for (key, coin) in &held {
                coins.insert(key.as_bytes(), coin_bytes(coin).as_slice())?;
            }
            let mut written = writing.open_table(ACCOUNTS)?;
            for (address, account) in &accounts {
                written.insert(address.as_bytes(), account_bytes(account).as_slice())?;
            }
            Ok(())
        })?;
        let reason = with_passed_over(reason);
        drop(paid_lately);
        state.next_payment = serial;
        state.payments.extend(prepared.iter().cloned());
        state.coins.extend(held);
        state.accounts.extend(accounts);
        Ok((prepared, reason))
    }

    /// Undoes a payment that was prepared and never sent: its amounts are
    /// owed again and its coins free. A payment in any other state is left
    /// as it is, and `false` returned.
    pub fn return_payment(&self, serial: u64, chain_height: i64) -> Result<bool, RecordError> {
        let mut state = self.state();
        self.return_payment_in(&mut state, serial, chain_height)
    }

    fn return_payment_in(
        &self,
        state: &mut State,
        serial: u64,
        chain_height: i64,
    ) -> Result<bool, RecordError> {
        let Some(place) = state.payment_place(serial) else {
            return Ok(false);
        };
        if state.payments[place].state != PaymentState::Prepared {
            return Ok(false);
        }
        let mut payment = state.payments[place].clone();
        payment.state = PaymentState::Returned;
        payment.decided_at_height = chain_height;
        let mut accounts: BTreeMap<String, Account> = BTreeMap::new();
        for line in &payment.lines {
            let mut account = accounts
                .get(&line.address)
                .or_else(|| state.accounts.get(&line.address))
                .copied()
                .unwrap_or_default();
            account.pending = account.pending.saturating_sub(line.debit);
            account.owed = account.owed.checked_add(line.debit).ok_or_else(|| {
                RecordError(format!(
                    "the account of {} cannot hold what payment {serial} gives back",
                    line.address
                ))
            })?;
            accounts.insert(line.address.clone(), account);
        }
        let freed: BTreeMap<String, Coin> = payment
            .inputs
            .iter()
            .map(|input| coin_key(&input.txid, input.index))
            .filter_map(|key| {
                let coin = state
                    .coins
                    .get(&key)
                    .filter(|coin| coin.held_by == serial)?;
                Some((
                    key,
                    Coin {
                        held_by: 0,
                        ..coin.clone()
                    },
                ))
            })
            .collect();
        self.write(|writing| {
            writing.open_table(PAYMENTS)?.insert(
                payment_key(serial).as_slice(),
                payment_bytes(&payment).as_slice(),
            )?;
            let mut coins = writing.open_table(COINS)?;
            for (key, coin) in &freed {
                coins.insert(key.as_bytes(), coin_bytes(coin).as_slice())?;
            }
            let mut written = writing.open_table(ACCOUNTS)?;
            for (address, account) in &accounts {
                written.insert(address.as_bytes(), account_bytes(account).as_slice())?;
            }
            Ok(())
        })?;
        state.payments[place] = payment;
        state.coins.extend(freed);
        state.accounts.extend(accounts);
        state.forget_old_payments();
        Ok(true)
    }

    /// Returns every payment prepared before `before` and never signed,
    /// and reports their numbers. `prepared_for` is how long a payment
    /// waits to be signed, and `mempool_max_age` how long a transfer may
    /// wait for a block, both in seconds.
    ///
    /// A payment prepared before this record was opened may have been
    /// signed and handed to the network by the program that ran before,
    /// from a record that was then lost; the copy put back knows it only
    /// as prepared. It is not given back until any transfer signed for it
    /// has had time to be mined, and so to be found in the chain and taken
    /// in.
    pub fn return_stale_payments(
        &self,
        before: i64,
        prepared_for: i64,
        mempool_max_age: i64,
        chain_height: i64,
    ) -> Vec<u64> {
        let mut state = self.state();
        let now = before.saturating_add(prepared_for);
        let opened_long_enough =
            now.saturating_sub(self.opened) >= mempool_max_age.saturating_add(prepared_for);
        let stale: Vec<u64> = state
            .payments
            .iter()
            .filter(|payment| {
                payment.state == PaymentState::Prepared
                    && payment.prepared_at < before
                    && (payment.prepared_at >= self.opened || opened_long_enough)
            })
            .map(|payment| payment.serial)
            .collect();
        stale
            .into_iter()
            .filter(|serial| {
                self.return_payment_in(&mut state, *serial, chain_height)
                    .unwrap_or(false)
            })
            .collect()
    }

    /// Records the signed transfer of a prepared payment: its identifier,
    /// and the transfer as the network takes it. From here on the payment
    /// is never returned. `None` is returned if the payment was not
    /// waiting to be signed.
    pub fn mark_sent(
        &self,
        serial: u64,
        txid: &str,
        transfer: String,
        now: i64,
        chain_height: i64,
    ) -> Result<Option<Payment>, RecordError> {
        if txid.is_empty() {
            return Err(RecordError(
                "a transfer that was sent has an identifier".to_string(),
            ));
        }
        let mut state = self.state();
        let Some(place) = state.payment_place(serial) else {
            return Ok(None);
        };
        if state.payments[place].state != PaymentState::Prepared {
            return Ok(None);
        }
        let mut payment = state.payments[place].clone();
        payment.state = PaymentState::Sent;
        payment.sent_at = now;
        payment.sent_at_height = chain_height;
        payment.txid = txid.to_string();
        payment.transfer = Some(transfer);
        self.write_payment(&payment)?;
        state.payments[place] = payment.clone();
        state.payment_tx.insert(txid.to_string(), serial);
        Ok(Some(payment))
    }

    fn write_payment(&self, payment: &Payment) -> Result<(), RecordError> {
        self.write(|writing| {
            writing.open_table(PAYMENTS)?.insert(
                payment_key(payment.serial).as_slice(),
                payment_bytes(payment).as_slice(),
            )?;
            Ok(())
        })
    }

    /// Records where a sent payment's transfer was mined, or, with a
    /// height of nought, that it is no longer there.
    pub fn note_mined(&self, serial: u64, height: i64, block: &str) -> Result<(), RecordError> {
        let mut state = self.state();
        let Some(place) = state.payment_place(serial) else {
            return Ok(());
        };
        if state.payments[place].state != PaymentState::Sent {
            return Ok(());
        }
        let mut payment = state.payments[place].clone();
        payment.mined_at_height = height;
        payment.mined_in_block = block.to_string();
        self.write_payment(&payment)?;
        state.payments[place] = payment;
        Ok(())
    }

    /// Records that a sent payment's transfer is too deep in the chain to
    /// be replaced. The amounts are paid; the coins it spent are gone from
    /// the record, and its change, if it left any, is a coin the pool may
    /// spend. All of it is written together or not at all. `None` is
    /// returned for a payment that was not sent or is not known to be
    /// mined.
    pub fn settle_payment(
        &self,
        serial: u64,
        chain_height: i64,
    ) -> Result<Option<Payment>, RecordError> {
        let mut state = self.state();
        let Some(place) = state.payment_place(serial) else {
            return Ok(None);
        };
        if state.payments[place].state != PaymentState::Sent
            || state.payments[place].mined_at_height <= 0
        {
            return Ok(None);
        }
        let mut payment = state.payments[place].clone();
        payment.state = PaymentState::Settled;
        payment.decided_at_height = chain_height;
        // In the chain now; the identifier is enough.
        payment.transfer = None;
        let mut accounts: BTreeMap<String, Account> = BTreeMap::new();
        for line in &payment.lines {
            let mut account = accounts
                .get(&line.address)
                .or_else(|| state.accounts.get(&line.address))
                .copied()
                .unwrap_or_default();
            account.pending = account.pending.saturating_sub(line.debit);
            account.paid = account.paid.checked_add(line.debit).ok_or_else(|| {
                RecordError(format!(
                    "the account of {} cannot hold what payment {serial} paid it",
                    line.address
                ))
            })?;
            accounts.insert(line.address.clone(), account);
        }
        let spent: Vec<String> = payment
            .inputs
            .iter()
            .map(|input| coin_key(&input.txid, input.index))
            .collect();
        let change = (payment.change_units > 0).then(|| Coin {
            txid: payment.txid.clone(),
            index: payment.lines.len() as i64,
            units: payment.change_units,
            held_by: 0,
        });
        self.write(|writing| {
            writing.open_table(PAYMENTS)?.insert(
                payment_key(serial).as_slice(),
                payment_bytes(&payment).as_slice(),
            )?;
            let mut coins = writing.open_table(COINS)?;
            for key in &spent {
                coins.remove(key.as_bytes())?;
            }
            if let Some(coin) = &change {
                coins.insert(
                    coin_key(&coin.txid, coin.index).as_bytes(),
                    coin_bytes(coin).as_slice(),
                )?;
            }
            let mut written = writing.open_table(ACCOUNTS)?;
            for (address, account) in &accounts {
                written.insert(address.as_bytes(), account_bytes(account).as_slice())?;
            }
            Ok(())
        })?;
        state.payments[place] = payment.clone();
        for key in &spent {
            state.coins.remove(key);
        }
        if let Some(coin) = change {
            state.coins.insert(coin_key(&coin.txid, coin.index), coin);
        }
        state.accounts.extend(accounts);
        state.payments_settled += 1;
        state.forget_old_payments();
        Ok(Some(payment))
    }
}
