//! What every address holds, kept beside the chain for the pages that show
//! it.
//!
//! The balances are kept two ways, as in the Go program
//! (`database_core.go`): a block that holds only its reward is added to
//! them, and at other times they are counted afresh from every coin. A
//! fresh count can also be asked for by anyone who looks at the page of
//! addresses, so it is made at most once in ten seconds on their behalf.
//!
//! A fresh count notes which block it reaches, from the same look at the
//! file it counted in, and a block it has already counted is not added a
//! second time.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{PoisonError, RwLock};

use cvn_core::wire::Block;
use cvn_store::StoredChain;

/// The least time between two fresh counts made on behalf of web
/// requests, in seconds (Go: `balanceRecountInterval`).
pub const BALANCE_RECOUNT_INTERVAL_SECONDS: i64 = 10;

#[derive(Default)]
struct Counted {
    /// Every address's balance in units.
    of: HashMap<String, i64>,
    /// The height of the newest block the balances include.
    through: i64,
    /// Every fifth that sweeps have set aside on coins and that is still
    /// there: part of the balances, shown apart.
    set_aside: i64,
}

/// The running balances (Go: `StateBalanceCache`, `setAsideTotalUnits`).
pub struct Balances {
    counted: RwLock<Counted>,
    /// When a fresh count was last made for a web request, in seconds
    /// since 1970.
    last_recount: AtomicI64,
}

impl Default for Balances {
    fn default() -> Self {
        Balances::new()
    }
}

impl Balances {
    pub fn new() -> Self {
        Balances {
            counted: RwLock::new(Counted {
                through: -1,
                ..Counted::default()
            }),
            last_recount: AtomicI64::new(0),
        }
    }

    /// Adds a block that holds nothing but its reward (Go:
    /// `ApplyIncrementalDeltaCacheUpdate`). There are no spent coins to
    /// take off: only the reward to add.
    pub fn add_reward_block(&self, block: &Block) {
        let mut counted = self.counted.write().unwrap_or_else(PoisonError::into_inner);
        if counted.through >= block.height {
            return;
        }
        counted.through = block.height;
        for transaction in block.transactions.iter() {
            for output in transaction.outputs.iter() {
                let recipient = output.recipient.trim();
                if !recipient.is_empty() {
                    let balance = counted.of.entry(recipient.to_string()).or_insert(0);
                    *balance = balance.wrapping_add(output.amount.units());
                }
            }
        }
    }

    /// Counts every balance afresh from the coins (Go:
    /// `RebuildStateBalanceCacheInternal`). A coin that cannot be read is
    /// left out. If the file cannot be looked at, nothing is counted.
    pub fn recount(&self, chain: &StoredChain) {
        let mut counted = self.counted.write().unwrap_or_else(PoisonError::into_inner);
        *counted = Counted {
            through: -1,
            ..Counted::default()
        };
        let mut fresh = Counted {
            through: -1,
            ..Counted::default()
        };
        let newest = chain.visit_readable_coins(&mut |_, coin| {
            // Go: a coin whose amount is not written as a node writes one
            // (below nought, with a fraction, in quotes, past the most
            // there can be) is counted as a coin of nought, and its address
            // is then "there" with a balance of nought. That is mended
            // here: such a coin is passed over, as a record that is no
            // record at all is (number 70 in `PARITY.md`).
            if !coin.amount.is_valid_fee() {
                return;
            }
            // Go: a coin with no address at all is counted under an empty
            // name, and listed under it on the page of addresses. That is
            // mended here: it is nobody's and is passed over, as the reward
            // of a block that names no address is above (number 75 in
            // `PARITY.md`).
            let recipient = coin.recipient.trim();
            if recipient.is_empty() {
                return;
            }
            // An address's balance is what its coins give when spent: what
            // a sweep has set aside on a coin is still its owner's.
            let balance = fresh.of.entry(recipient.to_string()).or_insert(0);
            *balance = balance.wrapping_add(coin.spend_units());
            fresh.set_aside = fresh.set_aside.wrapping_add(coin.held_units);
        });
        let Ok(newest) = newest else {
            return;
        };
        if let Some(newest) = newest {
            fresh.through = newest;
        }
        *counted = fresh;
    }

    /// Counts afresh unless that was done for a web request within the
    /// last ten seconds, and says whether it counted (Go:
    /// `recountBalancesIfStale`).
    pub fn recount_if_stale(&self, now_unix: i64, chain: &StoredChain) -> bool {
        let last = self.last_recount.load(Ordering::SeqCst);
        if now_unix.wrapping_sub(last) < BALANCE_RECOUNT_INTERVAL_SECONDS
            || self
                .last_recount
                .compare_exchange(last, now_unix, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return false;
        }
        self.recount(chain);
        true
    }

    /// What an address holds in units, if anything is counted for it. The
    /// address is looked up as it is written, to the letter.
    pub fn of(&self, address: &str) -> Option<i64> {
        self.counted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .of
            .get(address)
            .copied()
    }

    /// Every address that holds more than nothing, in the order of the
    /// addresses as bytes.
    pub fn holding_something(&self) -> BTreeMap<String, i64> {
        self.counted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .of
            .iter()
            .filter(|(_, units)| **units > 0)
            .map(|(address, units)| (address.clone(), *units))
            .collect()
    }

    /// The total that sweeps have set aside on coins for their owners, as
    /// of the last fresh count (Go: `SetAsideTotalUnits`).
    pub fn set_aside(&self) -> i64 {
        self.counted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .set_aside
    }

    /// The height of the newest block the balances include.
    pub fn counted_through(&self) -> i64 {
        self.counted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .through
    }
}
