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
//!
//! While a count is made the balances counted before are still told, and
//! a count that cannot be finished changes nothing (the second outside
//! review, part 5, F-05; the Go program empties them first and holds them
//! locked for the whole count). A count made for a caller looks at the
//! file while blocks may still be added, so it is let go of if the
//! balances were changed by the chain since it began: what it counted is
//! older than what stands.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{PoisonError, RwLock};

use cvn_core::transfer::Coin;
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
    /// How often the chain has changed the balances: a block added, or a
    /// count made by whoever changed the chain.
    changes: u64,
    /// The last count of whoever changed the chain could not be finished,
    /// and none has been finished since: what sweeps set aside is not
    /// known.
    behind: bool,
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
        counted.changes = counted.changes.wrapping_add(1);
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
    /// left out. If the file cannot be looked at, the balances stay as
    /// they were. This is the count of whoever has just changed the
    /// chain, and holds it still: it always stands.
    pub fn recount(&self, chain: &StoredChain) {
        self.recount_of_the_chain_from(|visit| chain.visit_readable_coins(visit));
    }

    /// [`Balances::recount`], from what `look` shows of the coins, as
    /// [`Balances::recount_from`] has it. For tests.
    pub fn recount_of_the_chain_from<E>(
        &self,
        look: impl FnOnce(&mut dyn FnMut(&str, &Coin)) -> Result<Option<i64>, E>,
    ) {
        self.count_from(look, false);
    }

    /// Counts every balance afresh from what `look` shows of the coins:
    /// each coin that can be read, and then the height of the newest
    /// block, all from one look at the file. A node looks at its file
    /// (see [`Balances::recount`]); a test may show coins of its own.
    /// This is the count made for a caller: it is let go of if the chain
    /// changed the balances while it was made.
    pub fn recount_from<E>(
        &self,
        look: impl FnOnce(&mut dyn FnMut(&str, &Coin)) -> Result<Option<i64>, E>,
    ) {
        self.count_from(look, true);
    }

    fn count_from<E>(
        &self,
        look: impl FnOnce(&mut dyn FnMut(&str, &Coin)) -> Result<Option<i64>, E>,
        for_a_caller: bool,
    ) {
        // Nothing is locked while the coins are gone through.
        let began_at = self
            .counted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .changes;
        let mut fresh = Counted {
            through: -1,
            ..Counted::default()
        };
        let newest = look(&mut |_, coin| {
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
            // The balances stay as they were. What sweeps set aside is
            // then no longer known: it used to be told as it was, as if it
            // were of the newest block (the third round of outside review,
            // part R13, N-24). A caller's count that cannot be finished
            // leaves the balances no worse than they were.
            if !for_a_caller {
                self.counted
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .behind = true;
            }
            return;
        };
        if let Some(newest) = newest {
            fresh.through = newest;
        }
        let mut counted = self.counted.write().unwrap_or_else(PoisonError::into_inner);
        if for_a_caller {
            if counted.changes != began_at {
                return;
            }
            fresh.changes = counted.changes;
        } else {
            fresh.changes = counted.changes.wrapping_add(1);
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
        self.recount_from(|visit| chain.visit_readable_coins(visit));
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

    /// The same, or nothing if it is not known: when the last count of
    /// whoever changed the chain could not be finished, and none has been
    /// finished since. A count is made again with the next block that moves
    /// coins, and for the page of addresses at most every ten seconds.
    pub fn set_aside_if_known(&self) -> Option<i64> {
        let counted = self.counted.read().unwrap_or_else(PoisonError::into_inner);
        (!counted.behind).then_some(counted.set_aside)
    }

    /// The height of the newest block the balances include.
    pub fn counted_through(&self) -> i64 {
        self.counted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .through
    }
}
