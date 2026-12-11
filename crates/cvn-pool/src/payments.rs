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
//! So far the record makes no payment of its own: that comes with paying
//! out. What is here is the payment as it is kept, and the one way a
//! payment comes into the record without the pool making it, which is from
//! the chain (see [`crate::chain`]).
//!
//! The types are the Go program's (`node/pool_payments.go`).

use crate::{PoolRecord, State};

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
