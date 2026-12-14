//! The transfers a node keeps waiting, and which of them a miner puts in a
//! block.
//!
//! A transfer waits here from the moment a node takes it until a block
//! carries it. One door lets a transfer in, and it applies the checks a
//! block would, against the coins as they stand and against the transfers
//! already waiting, so that nothing is kept or passed on that could not be
//! mined.
//!
//! One thing in this file is a rule of the network: the transfers that pay
//! a fee may take at most four fifths of a block, which the rules hold
//! every block to (`Network::paid_transfer_limits`). Everything else is the
//! behaviour of this program: which transfers it keeps when it is full, and
//! which a miner chooses. What a miner left out cannot be seen from its
//! block.
//!
//! This is the part of the Go program's `tx_rules.go` headed "Mempool". The
//! coins are asked for through a function, and the moment is handed in.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::amount::format_units;
use cvn_core::block::transaction_size_bytes;
use cvn_core::economics::FREE_SHARE_OF_BLOCK;
use cvn_core::network::Network;
use cvn_core::transfer::{
    Coin, SpentCoin, TransferError, check_sound_transfer_against_coins,
    check_transfer_against_coins, check_transfer_standalone, coin_key, size_is_refused_at,
    version_is_refused_at,
};
use cvn_core::wire::{Block, Transaction};

/// How many transfers a node keeps waiting, unless it is told otherwise.
pub const WAITING_MAX_TRANSACTIONS: usize = 5000;
/// How long a transfer may wait before it is dropped.
pub const WAITING_MAX_AGE: Duration = Duration::from_secs(2 * 3600);
/// The part of the waiting transfers kept for transfers that pay no fee
/// and spend settled coins: one place in this many.
pub const WAITING_FREE_SHARE: usize = 5;
/// The part of the room for transfers that this program's miner keeps for
/// such transfers: one in this many slots and bytes. It is the share the
/// rule keeps from paying transfers.
pub const FREE_LANE_SHARE: i64 = FREE_SHARE_OF_BLOCK;
/// How old every coin a transfer without a fee spends must be for the free
/// lane, unless a node is told otherwise: one day of blocks.
pub const FREE_LANE_MIN_AGE_BLOCKS: i64 = 1920;
/// How long one choice of transfers is used again for the same newest
/// block.
pub const SELECTION_LIFE: Duration = Duration::from_secs(5);

/// A way to ask for a coin by the name it is kept under.
pub type Lookup<'a> = &'a dyn Fn(&str) -> Option<Coin>;

/// One look at the coins of the chain, all as they stood at one moment.
///
/// The Go program reads every coin a transfer names inside one view of its
/// database, and checks every waiting transfer inside one view when a miner
/// asks. A block stored meanwhile is then either seen whole or not at all.
pub trait CoinView {
    /// Hands `read` a way to ask for a coin, and says whether it could.
    /// False means the coins cannot be looked at at all, and `read` was not
    /// called (Go: the coin bucket is not there).
    fn look(&self, read: &mut dyn FnMut(Lookup<'_>)) -> bool;
}

/// A function that gives a coin is a look at coins that stand still.
impl<F: Fn(&str) -> Option<Coin>> CoinView for F {
    fn look(&self, read: &mut dyn FnMut(Lookup<'_>)) -> bool {
        read(self);
        true
    }
}

/// Why a transfer was not taken in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAdmitted {
    /// The transfer itself, or the coins it names, will not do.
    Transfer(TransferError),
    AlreadyKnown,
    TooLargeForABlock {
        size: usize,
        budget: i64,
    },
    /// Its coins are being spent by a waiting transfer of the same owner,
    /// and it pays no more than that one does.
    PaysNoMoreThanTheOneWaiting {
        waiting_fee_units: i64,
    },
    Full,
    /// The coins could not be looked at at all.
    CoinDatabaseMissing,
    /// Its size is one this node cannot write plainly (minus nought), and
    /// the network has named a height from which no block may carry a
    /// transfer whose size is written in a form no node writes. The
    /// next block is at or above that height
    /// (`Network::plain_sizes_from`). The Go program has no such rule, and
    /// no network names a height yet.
    SizeOddlyWritten,
    /// It is from an address three keys share, and the next block is below
    /// the height from which the network has such addresses
    /// (`Network::shared_addresses_from`). The Go program has no such
    /// rule, and no network names a height yet.
    SharedAddressesNotYet {
        from: i64,
    },
}

/// A transfer that was not taken in: why, and whether it passed the checks
/// that need nothing but the transfer itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub why: NotAdmitted,
    pub sound_in_itself: bool,
}

impl std::fmt::Display for NotAdmitted {
    /// The sentences are the Go program's. A wallet shows them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotAdmitted::Transfer(error) => error.fmt(f),
            NotAdmitted::AlreadyKnown => f.write_str("already known"),
            NotAdmitted::TooLargeForABlock { size, budget } => write!(
                f,
                "transfer is {size} bytes, more than a block can hold ({budget})"
            ),
            NotAdmitted::PaysNoMoreThanTheOneWaiting { waiting_fee_units } => write!(
                f,
                "these coins are already being spent by a waiting transfer; to replace it, pay a higher fee than its {} CVN",
                format_units(*waiting_fee_units)
            ),
            NotAdmitted::Full => f.write_str(
                "mempool is full; a transfer paying a higher fee than the lowest one waiting would be taken",
            ),
            NotAdmitted::CoinDatabaseMissing => f.write_str("coin database missing"),
            // This sentence is the Rust program's own.
            NotAdmitted::SizeOddlyWritten => f.write_str(
                "transfer gives its size in a form no node writes, and the next block may not carry such a transfer",
            ),
            // And this one.
            NotAdmitted::SharedAddressesNotYet { from } => write!(
                f,
                "transfers from a shared address are taken from block {from} on, and the next block is below it; send it again then"
            ),
        }
    }
}

impl std::error::Error for NotAdmitted {}

/// A waiting transfer, and what is remembered of it.
#[derive(Debug, Clone)]
struct Entry {
    tx: Transaction,
    arrived: Instant,
    fee: i64,
    /// A transfer without a fee whose coins are all old enough for a
    /// miner's free lane.
    settled: bool,
    /// The height the next block was to have when it was last asked
    /// whether the coins are old enough.
    settled_asked_at: i64,
}

/// A waiting transfer that is valid on the chain as it stands.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub tx: Transaction,
    pub fee: i64,
    pub spent: Vec<SpentCoin>,
    pub arrived: Instant,
    pub size: usize,
}

/// Whether every coin a transfer spends is at least `min_age` blocks old at
/// a height.
fn spends_only_settled_coins(spent: &[SpentCoin], height: i64, min_age: i64) -> bool {
    spent
        .iter()
        .all(|record| height.wrapping_sub(record.coin.age) >= min_age)
}

#[derive(Default)]
struct Selection {
    tip_hash: String,
    limit: usize,
    made: Option<Instant>,
    chosen: Vec<Transaction>,
    fee: i64,
}

/// The transfers a node keeps waiting.
pub struct Waiting {
    held: Mutex<HashMap<String, Entry>>,
    max: AtomicUsize,
    free_lane_min_age: AtomicI64,
    selection: Mutex<Selection>,
}

impl Default for Waiting {
    fn default() -> Self {
        Waiting::new()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Waiting {
    pub fn new() -> Self {
        Waiting {
            held: Mutex::new(HashMap::new()),
            max: AtomicUsize::new(WAITING_MAX_TRANSACTIONS),
            free_lane_min_age: AtomicI64::new(FREE_LANE_MIN_AGE_BLOCKS),
            selection: Mutex::new(Selection::default()),
        }
    }

    /// Makes room for so many transfers. The program keeps 5,000; a test
    /// makes it small.
    pub fn set_max(&self, max: usize) {
        self.max.store(max, Ordering::SeqCst);
    }

    /// Sets how old a coin must be for the free lane. The program keeps a
    /// day of blocks; a test shortens it.
    pub fn set_free_lane_min_age(&self, blocks: i64) {
        self.free_lane_min_age.store(blocks, Ordering::SeqCst);
    }

    pub fn len(&self) -> usize {
        locked(&self.held).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn holds(&self, id: &str) -> bool {
        locked(&self.held).contains_key(id)
    }

    /// Every waiting transfer, in the order of their identifiers.
    pub fn transactions(&self) -> Vec<Transaction> {
        let held = locked(&self.held);
        let mut ids: Vec<&String> = held.keys().collect();
        ids.sort();
        ids.into_iter().map(|id| held[id].tx.clone()).collect()
    }

    /// The fee a waiting transfer pays, in units, if it is held.
    pub fn fee_of(&self, id: &str) -> Option<i64> {
        locked(&self.held).get(id).map(|entry| entry.fee)
    }

    /// What is remembered of each waiting transfer: its identifier, the fee
    /// it pays in units, and whether it pays none and spends settled coins.
    /// In the order of the identifiers.
    pub fn remembered(&self) -> Vec<(String, i64, bool)> {
        let held = locked(&self.held);
        let mut all: Vec<(String, i64, bool)> = held
            .iter()
            .map(|(id, entry)| (id.clone(), entry.fee, entry.settled))
            .collect();
        all.sort();
        all
    }

    /// Takes a transfer in. This is the only way one enters. `next_height`
    /// is the height the next block will have; `coins` gives the coins as
    /// the chain holds them now, all from one look.
    pub fn admit(
        &self,
        network: &Network,
        tx: Transaction,
        next_height: i64,
        coins: &dyn CoinView,
        now: Instant,
    ) -> Result<(), NotAdmitted> {
        self.admit_judged(network, tx, next_height, coins, now)
            .map_err(|refused| refused.why)
    }

    /// [`Waiting::admit`], which also says of a transfer it does not take
    /// whether the transfer was sound in itself.
    ///
    /// Go: `holdSenderToTransfer` makes the check of the transfer itself a
    /// second time, to decide whether its sender is at fault. That is
    /// mended here: the answer of the check made at the door is kept and
    /// handed on with the refusal (number 93 in `PARITY.md`).
    pub fn admit_judged(
        &self,
        network: &Network,
        tx: Transaction,
        next_height: i64,
        coins: &dyn CoinView,
        now: Instant,
    ) -> Result<(), Refused> {
        let sender = match check_transfer_standalone(network, &tx) {
            Ok(sender) => sender,
            Err(error) => {
                return Err(Refused {
                    why: NotAdmitted::Transfer(error),
                    sound_in_itself: false,
                });
            }
        };
        self.admit_sound(network, tx, &sender, next_height, coins, now)
            .map_err(|why| Refused {
                why,
                sound_in_itself: true,
            })
    }

    /// Takes in a transfer that is sound in itself, if the coins and the
    /// transfers already waiting allow it. `sender` is the address the
    /// check of the transfer itself found to have signed it; that check
    /// is not made again here.
    fn admit_sound(
        &self,
        network: &Network,
        mut tx: Transaction,
        sender: &str,
        next_height: i64,
        coins: &dyn CoinView,
        now: Instant,
    ) -> Result<(), NotAdmitted> {
        // From here the transfer is this node's copy, and what counts is
        // how this node writes it. A size that came as `0.0`, say, is
        // written back and passed on as `0`: the neighbours hold it plain,
        // and a block that carries it carries it plain. Were the note
        // kept, this node would drop its own copy at the height the
        // network names, having refused the plain copy as already known.
        // A size of minus nought is written back as `-0`, and keeps its
        // note.
        //
        // The note is looked at before the height is, so that a node sent
        // such a transfer at the height takes it as a node that had it a
        // block earlier holds it (the second outside review, part 1,
        // F-06: the one mined it and the other refused it).
        if tx.size_is_written_plain() {
            tx.size_oddly_written = false;
        }
        // A transfer the next block could not carry for the way this node
        // writes its size is not kept for it. The Go program has no such
        // rule; on a network that names no height for it nothing is
        // refused here.
        if size_is_refused_at(network, next_height, &tx) {
            return Err(NotAdmitted::SizeOddlyWritten);
        }
        // Nor is a transfer from a shared address, while the next block
        // is below the height from which the network has such addresses.
        // On a network that names no height the transfer was refused
        // before it came here, for its version.
        if version_is_refused_at(network, next_height, &tx) {
            return Err(NotAdmitted::SharedAddressesNotYet {
                from: network.shared_addresses_from.unwrap_or(i64::MAX),
            });
        }
        let mut held = locked(&self.held);
        if held.contains_key(&tx.id) {
            return Err(NotAdmitted::AlreadyKnown);
        }
        let budget = network.block_transfer_budget_bytes();
        let size = transaction_size_bytes(network, &tx);
        if budget > 0 && i64::try_from(size).unwrap_or(i64::MAX) > budget {
            return Err(NotAdmitted::TooLargeForABlock { size, budget });
        }
        // Which waiting transfers spend a coin this one spends? Coins
        // belong to one key, so any such transfer is the same owner's.
        let wanted: HashSet<String> = tx
            .inputs
            .iter()
            .map(|input| coin_key(&input.source_tx_id, input.index))
            .collect();
        let replaced: Vec<String> = held
            .iter()
            .filter(|(_, waiting)| {
                waiting
                    .tx
                    .inputs
                    .iter()
                    .any(|input| wanted.contains(&coin_key(&input.source_tx_id, input.index)))
            })
            .map(|(id, _)| id.clone())
            .collect();
        // Go: `AdmitTransactionToMempool` hands the check a list of the
        // coins that waiting transfers are about to spend, and leaves out
        // of it every waiting transfer that shares a coin with this one.
        // The check asks the list one thing only: whether it holds a coin
        // this transfer spends (`check_transfer_against_coins`,
        // `already_spent.contains`). A waiting transfer whose coins are on
        // the list shares none with this one, so the list never holds such
        // a coin and the answer is always no. The list is not built here,
        // and the check is handed an empty one: what is admitted and what
        // is refused is the same (number 68 in `PARITY.md`). Two transfers
        // that spend one coin are told apart below, by the fee.
        let nothing_pending = HashSet::new();
        let mut checked = None;
        coins.look(&mut |lookup| {
            checked = Some(check_sound_transfer_against_coins(
                &tx,
                sender,
                lookup,
                &nothing_pending,
            ));
        });
        let Some(checked) = checked else {
            return Err(NotAdmitted::CoinDatabaseMissing);
        };
        let (fee_units, spent) = checked.map_err(NotAdmitted::Transfer)?;
        // An owner may replace their own waiting transfer with one that
        // pays more. Without this, someone whose transfer is stuck, or was
        // dropped by other nodes, could not offer a higher fee: their own
        // node would still hold the old one and refuse the new one as
        // spending the same coins twice.
        if !replaced.is_empty() {
            let replaced_fees = replaced.iter().fold(0i64, |sum, id| {
                sum.wrapping_add(held.get(id).map_or(0, |entry| entry.fee))
            });
            if fee_units <= replaced_fees {
                return Err(NotAdmitted::PaysNoMoreThanTheOneWaiting {
                    waiting_fee_units: replaced_fees,
                });
            }
            for id in &replaced {
                held.remove(id);
            }
        }
        let min_age = self.free_lane_min_age.load(Ordering::SeqCst);
        let settled = fee_units == 0
            && network.sweeps()
            && spends_only_settled_coins(&spent, next_height, min_age);
        let max = self.max.load(Ordering::SeqCst);
        if held.len() >= max {
            // Go: whether a waiting transfer spends settled coins is
            // decided when it arrives and never again, so one that arrived
            // a block too early is the first to make way for as long as it
            // waits. That is mended here: when a full table must choose,
            // the question is asked afresh of those it would otherwise
            // take to spend young coins (number 67 in `PARITY.md`).
            if network.sweeps() {
                ask_afresh_which_are_settled(&mut held, next_height, min_age, coins);
            }
            if !make_room(&mut held, max, fee_units, settled, now) {
                return Err(NotAdmitted::Full);
            }
        }
        held.insert(
            tx.id.clone(),
            Entry {
                tx,
                arrived: now,
                fee: fee_units,
                settled,
                settled_asked_at: next_height,
            },
        );
        Ok(())
    }

    /// The coins that waiting transfers are about to spend.
    pub fn pending_spends(&self) -> HashSet<String> {
        locked(&self.held)
            .values()
            .flat_map(|waiting| {
                waiting
                    .tx
                    .inputs
                    .iter()
                    .map(|input| coin_key(&input.source_tx_id, input.index))
            })
            .collect()
    }

    /// The waiting transfers a miner puts in its next block, at most
    /// `limit` of them, with their total fee in units. Transfers that have
    /// become invalid (confirmed, spent another way, or waiting too long)
    /// are dropped on the way. If the coins cannot be looked at at all,
    /// nothing is dropped and nothing is chosen.
    pub fn select_for_block(
        &self,
        network: &Network,
        limit: usize,
        next_height: i64,
        coins: &dyn CoinView,
        now: Instant,
    ) -> (Vec<Transaction>, i64) {
        let mut held = locked(&self.held);
        if held.is_empty() {
            return (Vec::new(), 0);
        }
        let mut candidates = Vec::new();
        let nothing_pending = HashSet::new();
        coins.look(&mut |lookup| {
            held.retain(|_, entry| {
                if now.saturating_duration_since(entry.arrived) > WAITING_MAX_AGE {
                    return false;
                }
                // One that was let in below the height a network names for
                // plainly written sizes, and is still waiting at it: no
                // block can carry it any more. Only a size of minus nought
                // is still noted here: any other is written back as `0`,
                // and lost its note when the transfer was let in.
                if size_is_refused_at(network, next_height, &entry.tx) {
                    return false;
                }
                // One from a shared address that was let in at the height
                // a network names for them, where the chain has since gone
                // back below it: no block there can carry it.
                if version_is_refused_at(network, next_height, &entry.tx) {
                    return false;
                }
                match check_transfer_against_coins(network, &entry.tx, lookup, &nothing_pending) {
                    Ok((fee, spent)) => {
                        candidates.push(Candidate {
                            tx: entry.tx.clone(),
                            fee,
                            spent,
                            arrived: entry.arrived,
                            size: transaction_size_bytes(network, &entry.tx),
                        });
                        true
                    }
                    Err(_) => false,
                }
            });
        });
        fill_block_from_candidates(
            network,
            candidates,
            limit,
            network.block_transfer_budget_bytes(),
            next_height,
            network.sweeps(),
            self.free_lane_min_age.load(Ordering::SeqCst),
        )
    }

    /// The transfers to put in a block on top of the given newest block.
    /// Choosing them means checking every waiting transfer against the
    /// coins, so it is done once for a newest block (and again every few
    /// seconds, to pick up new arrivals) and shared by every mining thread.
    /// `select` is [`Waiting::select_for_block`] with the chain as it
    /// stands. `now` gives the moment. It is asked once the choice is this
    /// thread's alone, to see how old the last one is, and again when a new
    /// choice has been made, which is when its five seconds begin.
    pub fn selection_for_tip(
        &self,
        tip_hash: &str,
        limit: usize,
        now: &dyn Fn() -> Instant,
        select: impl FnOnce() -> (Vec<Transaction>, i64),
    ) -> (Vec<Transaction>, i64) {
        let mut selection = locked(&self.selection);
        let stale = selection
            .made
            .is_none_or(|made| now().saturating_duration_since(made) > SELECTION_LIFE);
        if selection.tip_hash != tip_hash || selection.limit != limit || stale {
            let (chosen, fee) = select();
            *selection = Selection {
                tip_hash: tip_hash.to_string(),
                limit,
                made: Some(now()),
                chosen,
                fee,
            };
        }
        (selection.chosen.clone(), selection.fee)
    }

    /// Drops the transfers a stored block has included.
    pub fn remove_confirmed(&self, block: &Block) {
        if block.transactions.len() <= 1 {
            return;
        }
        let mut held = locked(&self.held);
        for tx in block.transactions.iter().skip(1) {
            held.remove(&tx.id);
        }
    }

    /// Forgets every waiting transfer.
    pub fn clear(&self) {
        locked(&self.held).clear();
    }
}

/// Asks afresh, of every waiting transfer that pays no fee and was found
/// to spend young coins, whether its coins are old enough by now, and
/// remembers the answer. Each is asked at most once for a height, so a
/// table that stays full is not gone through for every transfer that
/// arrives. A coin that is no longer there is not old enough: the transfer
/// that names it is dropped when a miner next chooses.
fn ask_afresh_which_are_settled(
    held: &mut HashMap<String, Entry>,
    next_height: i64,
    min_age: i64,
    coins: &dyn CoinView,
) {
    coins.look(&mut |lookup| {
        for entry in held.values_mut() {
            if entry.fee != 0 || entry.settled || entry.settled_asked_at >= next_height {
                continue;
            }
            entry.settled_asked_at = next_height;
            entry.settled = entry.tx.inputs.iter().all(|input| {
                lookup(&coin_key(&input.source_tx_id, input.index))
                    .is_some_and(|coin| next_height.wrapping_sub(coin.age) >= min_age)
            });
        }
    });
}

/// Removes one waiting transfer to make room for a new one, and says
/// whether it did.
///
/// A full table must not turn everything away, or anyone could keep it
/// full of transfers without a fee and shut everyone else out for nothing.
/// Nor may the smallest possible fee sweep every such transfer out, or
/// "nought is allowed" would mean nothing. So:
///
/// - A transfer that has waited too long goes first, whatever arrives.
/// - A transfer without a fee that spends young coins has no claim: it
///   never pushes anything out, and is the first to go.
/// - A fifth of the table is kept for transfers without a fee that spend
///   settled coins. While they hold less than that, one of them takes the
///   place of the cheapest paying transfer; while they hold more, a paying
///   transfer takes the place of the newest of them.
/// - Otherwise a paying transfer takes the place of a cheaper paying one.
///
/// (Of several that have waited too long the Go program drops whichever
/// its table gives first. Here it is the one whose identifier comes first.)
fn make_room(
    held: &mut HashMap<String, Entry>,
    max: usize,
    incoming_fee: i64,
    incoming_settled: bool,
    now: Instant,
) -> bool {
    #[derive(Clone)]
    struct Pick {
        id: String,
        arrived: Instant,
        fee: i64,
    }
    let mut ids: Vec<&String> = held.keys().collect();
    ids.sort();
    let mut expired: Option<String> = None;
    let (mut newest_young, mut newest_settled, mut cheapest_paid): (
        Option<Pick>,
        Option<Pick>,
        Option<Pick>,
    ) = (None, None, None);
    let mut settled_count = 0usize;
    for id in ids {
        let entry = &held[id];
        if now.saturating_duration_since(entry.arrived) > WAITING_MAX_AGE {
            expired = Some(id.clone());
            break;
        }
        let later = |pick: &Option<Pick>| match pick {
            None => true,
            Some(pick) => {
                entry.arrived > pick.arrived || (entry.arrived == pick.arrived && *id > pick.id)
            }
        };
        let this = || {
            Some(Pick {
                id: id.clone(),
                arrived: entry.arrived,
                fee: entry.fee,
            })
        };
        if entry.fee > 0 {
            let cheaper = match &cheapest_paid {
                None => true,
                Some(pick) => {
                    entry.fee < pick.fee || (entry.fee == pick.fee && later(&cheapest_paid))
                }
            };
            if cheaper {
                cheapest_paid = this();
            }
        } else if entry.settled {
            settled_count += 1;
            if later(&newest_settled) {
                newest_settled = this();
            }
        } else if later(&newest_young) {
            newest_young = this();
        }
    }
    let reserved = max / WAITING_FREE_SHARE;
    let victim: Option<String> = if expired.is_some() {
        expired
    } else if incoming_fee == 0 && !incoming_settled {
        None // no claim on anyone's place
    } else if let Some(young) = newest_young {
        Some(young.id)
    } else if incoming_fee == 0 {
        if settled_count < reserved {
            cheapest_paid.map(|pick| pick.id)
        } else {
            None
        }
    } else if newest_settled.is_some() && settled_count > reserved {
        newest_settled.map(|pick| pick.id)
    } else {
        cheapest_paid
            .filter(|pick| pick.fee < incoming_fee)
            .map(|pick| pick.id)
    };
    match victim {
        Some(id) => {
            held.remove(&id);
            true
        }
        None => false,
    }
}

/// Chooses which of the valid waiting transfers go into a block of at most
/// `limit` transfers and `budget_bytes` bytes (nought meaning no limit of
/// bytes). With `lanes` off it is highest fee first. However it is called,
/// it never chooses more paying transfers, or more bytes of them, than a
/// block may hold by rule.
///
/// A block's places for transfers, and its bytes, are split into two
/// lanes. The paid lane, four fifths of the room: transfers that pay a fee,
/// highest fee first. The free lane, one fifth: transfers that pay none,
/// longest waiting first, and only if every coin they spend is at least
/// `free_lane_min_age` blocks old. Room the paid lane does not use goes to
/// free transfers. Room the free lane does not use goes to paying
/// transfers only as far as the rule allows. Whatever is still free after
/// that takes transfers without a fee that spend younger coins.
pub fn fill_block_from_candidates(
    network: &Network,
    candidates: Vec<Candidate>,
    limit: usize,
    budget_bytes: i64,
    next_height: i64,
    lanes: bool,
    free_lane_min_age: i64,
) -> (Vec<Transaction>, i64) {
    let (mut paid, mut free_settled, mut free_young) = (Vec::new(), Vec::new(), Vec::new());
    for entry in candidates {
        if entry.fee > 0 || !lanes {
            paid.push(entry);
        } else if spends_only_settled_coins(&entry.spent, next_height, free_lane_min_age) {
            free_settled.push(entry);
        } else {
            free_young.push(entry);
        }
    }
    // Go: transfers that pay the same fee go in the order of their
    // identifiers. With `lanes` off that holds for those that pay nothing
    // too, which with lanes go longest waiting first. That is mended here
    // for a network without lanes: of those that pay the same, the one
    // that waited longest goes first, and the identifier decides only
    // between two that arrived at the same moment (number 69 in
    // `PARITY.md`). The paid lane of a network with lanes is as in Go.
    paid.sort_by(|a, b| {
        b.fee
            .cmp(&a.fee)
            .then_with(|| {
                if lanes {
                    std::cmp::Ordering::Equal
                } else {
                    a.arrived.cmp(&b.arrived)
                }
            })
            .then_with(|| a.tx.id.cmp(&b.tx.id))
    });
    let longest_waiting_first = |list: &mut Vec<Candidate>| {
        list.sort_by(|a, b| {
            a.arrived
                .cmp(&b.arrived)
                .then_with(|| a.tx.id.cmp(&b.tx.id))
        });
    };
    longest_waiting_first(&mut free_settled);
    longest_waiting_first(&mut free_young);

    let mut selected: Vec<Transaction> = Vec::new();
    let mut total_fee_units = 0i64;
    let mut used_bytes = 0i64;
    let mut chosen: HashSet<String> = HashSet::new();
    let mut taken: HashSet<String> = HashSet::new();
    // What the rule allows of transfers that pay, and how much of it the
    // block holds so far.
    let (paid_limit, paid_bytes_limit) = network.paid_transfer_limits();
    let (mut paid_count, mut paid_bytes) = (0usize, 0i64);
    // Adds transfers from a list until the block holds `count_limit`
    // transfers. One that would take it past `byte_limit` is passed over,
    // since a smaller one further down may still fit. A transfer that
    // pays, and would take the paying part of the block past what the rule
    // allows, is passed over in the same way. Whether a transfer pays is
    // told by its own fee, never by which list it stands in.
    let mut fill = |list: &[Candidate], count_limit: i64, byte_limit: i64| {
        for entry in list {
            if selected.len() as i64 >= count_limit {
                return;
            }
            let size = i64::try_from(entry.size).unwrap_or(i64::MAX);
            if chosen.contains(&entry.tx.id)
                || (byte_limit > 0 && used_bytes.saturating_add(size) > byte_limit)
            {
                continue;
            }
            if entry.fee > 0
                && (paid_count >= paid_limit
                    || (paid_bytes_limit > 0 && paid_bytes.saturating_add(size) > paid_bytes_limit))
            {
                continue;
            }
            if entry.spent.iter().any(|record| taken.contains(&record.key)) {
                continue;
            }
            taken.extend(entry.spent.iter().map(|record| record.key.clone()));
            chosen.insert(entry.tx.id.clone());
            selected.push(entry.tx.clone());
            total_fee_units = total_fee_units.wrapping_add(entry.fee);
            used_bytes = used_bytes.saturating_add(size);
            if entry.fee > 0 {
                paid_count += 1;
                paid_bytes = paid_bytes.saturating_add(size);
            }
        }
    };
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    if !lanes {
        fill(&paid, limit, budget_bytes);
    } else {
        // The paid lane.
        fill(
            &paid,
            limit - limit / FREE_LANE_SHARE,
            budget_bytes - budget_bytes / FREE_LANE_SHARE,
        );
        // The free lane, and what the paid lane left.
        fill(&free_settled, limit, budget_bytes);
        // Paying transfers into what the free lane left, as far as the rule
        // allows.
        fill(&paid, limit, budget_bytes);
        // Anything still free.
        fill(&free_young, limit, budget_bytes);
    }
    (selected, total_fee_units)
}
