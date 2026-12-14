//! The record of a pool.
//!
//! A pool has to remember two things: who did how much work lately, and
//! which blocks it found. Both are kept in a file of the pool's own, beside
//! the chain and separate from it, so that nothing a pool writes can ever
//! touch what the node believes about the chain.
//!
//! A share is one answer from a miner that met the easy difficulty the pool
//! gave it. It is recorded with the address to credit and its weight, which
//! is that difficulty: an answer at difficulty 40,000 stands for twice the
//! work of one at 20,000, however fast or slow the machine that found it.
//!
//! When the pool finds a block, the reward is divided among the most recent
//! shares, counted back from the winning one until their weights add up to
//! the work of [`WINDOW_BLOCKS`] blocks at the network's difficulty
//! ([`split`]). The division is worked out once, at that moment, and
//! written down with the block. The block is recorded as waiting. When
//! enough blocks stand on it that the node would never replace it, it is
//! confirmed and its parts are owed; if another block stands at its height
//! by then, it is lost and nothing is owed for it ([`PoolRecord::decide`]).
//!
//! The rules are the Go program's (`node/pool_ledger.go`). The file is not:
//! it is a redb database, as this program's chain file is, and its entries
//! are written in a form of their own ([`coding`]). Where this record does
//! something the Go program's does not, the place says so.
//!
//! A node mines for itself unless its owner asks it to run a pool or to
//! mine at one. Nothing here runs by itself.

#![forbid(unsafe_code)]

pub mod backup;
pub mod chain;
pub mod check;
pub mod coding;
pub mod local;
pub mod pay;
pub mod payments;
pub mod work;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};

use coding::{
    account_bytes, account_from, block_bytes, block_from, block_key, coin_bytes, coin_from,
    coin_key, share_bytes, share_from, share_key,
};

pub(crate) type Definition = TableDefinition<'static, &'static [u8], &'static [u8]>;

pub(crate) const SHARES: Definition = TableDefinition::new("shares");
pub(crate) const BLOCKS: Definition = TableDefinition::new("blocks");
pub(crate) const ACCOUNTS: Definition = TableDefinition::new("accounts");
pub(crate) const COINS: Definition = TableDefinition::new("coins");
pub(crate) const META: Definition = TableDefinition::new("meta");
pub(crate) const PAYMENTS: Definition = TableDefinition::new("payments");

/// The six tables of a pool's record.
pub(crate) const TABLES: [Definition; 6] = [SHARES, BLOCKS, ACCOUNTS, COINS, META, PAYMENTS];

/// The name under which a record says what kind of file it is, and what it
/// says. A chain file has tables called `blocks` and `meta` too, and must
/// never be taken for a pool's record and written into.
pub(crate) const KIND: &[u8] = b"kind";
pub(crate) const KIND_IS: &[u8] = b"cvn pool record 1";

/// The name under which a record says how far it has read the chain for
/// its own address's transfers (see [`chain`]): a height, in eight bytes.
pub(crate) const READ_TO: &[u8] = b"read_to";

/// How many blocks' worth of work a reward is shared over.
pub const WINDOW_BLOCKS: i64 = 2;

/// The pool's speed is read from the shares of this many seconds.
pub const SPEED_OVER_SECONDS: i64 = 600;

/// The record never holds more shares than this, whatever the difficulty
/// does.
pub const SHARES_KEPT_AT_MOST: usize = 2_000_000;

/// How many windows' worth of shares are kept. One is needed; the rest is
/// room for the network's difficulty to rise.
pub const KEEP_WINDOWS: i64 = 4;

/// How many decided blocks are kept in memory for the pool's page. A pool
/// that runs for a year finds a great many. All of them stay in the file.
pub const BLOCKS_KEPT: usize = 200;

/// The record is looked over for shares to forget once in this many.
const FORGET_EVERY: u64 = 500;

/// A share is written into the file with the others that came in the same
/// second or so: no share waits longer than this to be written, once
/// another share comes or the pool's own clock asks
/// ([`PoolRecord::write_shares`]).
pub const SHARES_WRITTEN_WITHIN: Duration = Duration::from_secs(1);

/// Nor do more than this many wait.
pub const SHARES_WRITTEN_TOGETHER: u64 = 1_000;

/// Where the file cannot be written, no more shares than this are taken
/// and held in memory alone.
pub const SHARES_UNWRITTEN_AT_MOST: u64 = 20_000;

/// One accepted answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    /// Its place in the record: the first share is 0.
    pub seq: u64,
    /// When it came, in seconds since 1970.
    pub at: i64,
    /// The address to credit.
    pub address: Arc<str>,
    /// The work it stands for: the difficulty it met.
    pub weight: i64,
}

/// One address's part of a block's reward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub address: String,
    pub units: i64,
    pub work: i64,
    /// Whether the block itself paid this part to its address. A part that
    /// was not went to the pool's address in the block, and is owed.
    pub in_block: bool,
}

/// What has become of a block the pool found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockState {
    Waiting,
    Confirmed,
    Lost,
}

/// What the record says of one address: its parts of every confirmed
/// block, how much of that the blocks themselves paid it, how much the pool
/// has paid, how much is in a payment on its way, and how much is owed.
/// `earned` is always `in_block`, `paid`, `pending` and `owed` together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Account {
    pub earned: i64,
    pub in_block: i64,
    pub owed: i64,
    pub pending: i64,
    pub paid: i64,
}

/// A block the pool has just found, with the division of its reward as it
/// was written into the block's work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub height: i64,
    pub hash: String,
    /// When it was found, in seconds since 1970.
    pub at: i64,
    /// The address whose share won it.
    pub finder: String,
    pub difficulty: i64,
    /// Everything the block's reward pays, to anybody.
    pub reward_units: i64,
    pub window_work: i64,
    pub parts: Vec<Part>,
    /// The pool's own output in the block's reward: where it is among the
    /// outputs, and how much it holds. That is the parts the block did not
    /// pay to their addresses, and nothing when the block paid them all.
    pub pool_output: i64,
    pub pool_units: i64,
}

/// A block the pool found, as the record keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundBlock {
    pub height: i64,
    pub hash: String,
    pub at: i64,
    pub finder: String,
    pub difficulty: i64,
    pub reward_units: i64,
    pub window_work: i64,
    pub state: BlockState,
    pub parts: Vec<Part>,
    pub pool_output: i64,
    pub pool_units: i64,
    /// The height of the chain when the block was confirmed or lost, and
    /// nought while it waits.
    pub decided_at_height: i64,
}

/// A coin the pool may spend on what it owes: what a confirmed block paid
/// to the pool's own address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coin {
    pub txid: String,
    pub index: i64,
    pub units: i64,
    /// The number of the payment the coin is set aside for, or nought.
    pub held_by: u64,
}

/// Why a pool's record could not be opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("the pool's record {0} is in use by a running pool")]
    InUse(String),
    /// The file is not one this program wrote as a pool's record. It is
    /// left exactly as it is.
    #[error(
        "{path} could not be opened as a pool's record: {reason}. A record the Go program wrote is of another kind, and this program does not read it"
    )]
    CannotOpen { path: String, reason: String },
    /// Something in the record cannot be read. The pool must not run on
    /// it: what it owes is in there.
    #[error(
        "the pool's record {path} is damaged: {reason}. Put back one of its copies; nothing in it was changed"
    )]
    Damaged { path: String, reason: String },
    /// A restore was ended between its two moves. A pool that began a new
    /// record here would owe nobody anything.
    #[error(
        "there is no pool's record {path}, and a restore of it was cut off: the copy it was putting back lies beside it as {working_copy}{}. Rename one of them to the record's name before starting the pool",
        .set_aside.as_ref().map(|name| format!(", and the record it set aside as {name}")).unwrap_or_default()
    )]
    RestoreCutOff {
        path: String,
        working_copy: String,
        set_aside: Option<String>,
    },
}

/// The record could not take what it was given, or could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RecordError(pub String);

fn fault(error: impl std::fmt::Display) -> RecordError {
    RecordError(format!("the pool's record could not be written: {error}"))
}

/// The work the reward of a block is shared over.
pub fn window_work(network_difficulty: i64) -> i64 {
    // A difficulty no network will ever see, but one that would otherwise
    // wrap round to a window of less than nothing.
    network_difficulty.max(1).saturating_mul(WINDOW_BLOCKS)
}

/// Divides a reward among the most recent shares: those at or before
/// `winning`, counted back until their weights add up to `window_work`.
/// `newest_first` gives the shares, the newest first. The oldest share
/// reached counts only for the part of it inside the window, so that the
/// window is exact. Each address's part is rounded down to whole units, and
/// the units left over go to the address with the most work (between
/// equals, the one that sorts first), so the parts always add up to the
/// reward. It returns the parts, most work first, and the work they share.
pub fn split<'a>(
    newest_first: impl Iterator<Item = &'a Share>,
    winning: u64,
    window_work: i64,
    reward_units: i64,
) -> (Vec<Part>, i64) {
    let mut work: BTreeMap<&'a str, i64> = BTreeMap::new();
    let mut remaining = window_work;
    for share in newest_first {
        if remaining <= 0 {
            break;
        }
        if share.seq > winning || share.weight <= 0 {
            continue;
        }
        let counted = share.weight.min(remaining);
        *work.entry(&share.address).or_default() += counted;
        remaining -= counted;
    }
    let total = window_work.max(0) - remaining.max(0);
    let mut parts: Vec<Part> = work
        .into_iter()
        .map(|(address, done)| Part {
            address: address.to_string(),
            units: 0,
            work: done,
            in_block: false,
        })
        .collect();
    // The order decides who gets the units left over.
    parts.sort_by(|one, other| {
        other
            .work
            .cmp(&one.work)
            .then_with(|| one.address.cmp(&other.address))
    });
    if total <= 0 || reward_units <= 0 || parts.is_empty() {
        return (parts, total);
    }
    let mut paid = 0i64;
    for part in &mut parts {
        let units = i128::from(reward_units) * i128::from(part.work) / i128::from(total);
        // No part is more than the whole reward.
        part.units = i64::try_from(units).unwrap_or(0);
        paid += part.units;
    }
    parts[0].units += reward_units - paid;
    (parts, total)
}

/// Works the pool's speed out from its shares, in hashes a second. A share
/// of weight w stands for w hashes on average, so the speed is the weight
/// of the shares of the last ten minutes over those ten minutes, or over
/// the time the pool has been running if that is less (and never over less
/// than thirty seconds). `opened` and `now` are seconds since 1970.
pub fn speed_from<'a>(newest_first: impl Iterator<Item = &'a Share>, opened: i64, now: i64) -> f64 {
    let over = now.saturating_sub(opened).clamp(30, SPEED_OVER_SECONDS);
    let since = now.saturating_sub(over);
    let work: i64 = newest_first
        .take_while(|share| share.at >= since)
        .fold(0i64, |work, share| work.saturating_add(share.weight));
    work as f64 / over as f64
}

/// What one address has done lately, and its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressWork {
    pub address: String,
    pub work: i64,
    /// When its newest share came, or nought if it has none in the window.
    pub last_share: i64,
    pub account: Account,
    /// What blocks still waiting have paid the address themselves. It is
    /// on the chain already, and counted once those blocks are deep enough.
    pub waiting_in_block: i64,
}

/// The record as the pool's page shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// The newest first, and no more than were asked for.
    pub blocks: Vec<FoundBlock>,
    /// All of them.
    pub blocks_found: usize,
    /// Those mining, most work first, and then those owed who are not.
    pub addresses: Vec<AddressWork>,
    /// Every other address the record knows, in the order of their names:
    /// those with an account that holds nothing owed or on its way, and
    /// those a block still waiting has paid. The page for one address is
    /// answered from these and the others, as they were read together.
    pub others: Vec<AddressWork>,
    /// The work those addresses share.
    pub window_work: i64,
    /// Hashes a second, over the last ten minutes.
    pub speed: f64,
    /// Shares held.
    pub shares: usize,
    pub waiting: usize,
    pub confirmed: usize,
    pub lost: usize,
    pub earned: i64,
    pub owed: i64,
    pub pending: i64,
    pub paid: i64,
    /// Paid by the blocks themselves.
    pub in_block: i64,
    /// The same, by blocks still waiting.
    pub waiting_in_block: i64,
    /// How many payments have been settled, of all there ever were.
    pub payments_settled: usize,
}

/// The work of each address in the window, kept until the next share.
/// Anybody may ask the pool's page for an address's work, as often as they
/// like.
struct Worked {
    /// Each address's work, and when its newest share came.
    by_address: BTreeMap<String, (i64, i64)>,
    next_seq: u64,
    shares: usize,
    window_work: i64,
}

struct State {
    /// Oldest first.
    shares: VecDeque<Share>,
    next_seq: u64,
    /// One copy of each address for all the shares that carry it, so that a
    /// long record does not hold the same text a hundred thousand times.
    names: BTreeSet<Arc<str>>,
    /// The blocks the pool found, oldest first: every one still waiting,
    /// and the newest of those decided.
    blocks: Vec<FoundBlock>,
    found: usize,
    confirmed: usize,
    lost: usize,
    accounts: BTreeMap<String, Account>,
    coins: BTreeMap<String, Coin>,
    added: u64,
    /// Every share below this place is in the file, or forgotten; those
    /// from it on are in memory alone, and are written together.
    written_to: u64,
    /// When the oldest of those came, if there is one, or when they were
    /// last tried and could not be written.
    unwritten_since: Option<Instant>,
    /// The last try to write them failed: they are tried again once a
    /// second, and not at every share.
    shares_unwritable: bool,
    worked: Option<Worked>,
    /// The division of a block found now, kept until the next share (see
    /// [`work`]).
    divided: Option<work::Divided>,
    /// Paying out (see [`payments`]): the payments under way and the
    /// newest finished ones, oldest first; the number the next payment
    /// gets; how many have settled in all; and the transfer of every
    /// payment that has one, with the payment's number.
    payments: Vec<payments::Payment>,
    next_payment: u64,
    payments_settled: usize,
    payment_tx: BTreeMap<String, u64>,
    /// Reading the chain (see [`chain`]): the lowest height of any block
    /// in the file; how far the chain had been read when the file last
    /// said; whether it has been read in this run, how far, and the block
    /// read at each recent height; and the transfers found that the record
    /// does not know.
    first_block: i64,
    read_to: i64,
    read_begun: bool,
    read_memory: i64,
    read_blocks: BTreeMap<i64, String>,
    unknown: BTreeMap<String, chain::UnknownTransfer>,
}

impl State {
    fn same_name(&mut self, address: &str) -> Arc<str> {
        if let Some(kept) = self.names.get(address) {
            return kept.clone();
        }
        let kept: Arc<str> = Arc::from(address);
        self.names.insert(kept.clone());
        kept
    }

    fn newest(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }

    /// Keeps in memory every block still waiting and the newest of those
    /// decided.
    fn forget_old_blocks(&mut self) {
        let decided = self
            .blocks
            .iter()
            .filter(|block| block.state != BlockState::Waiting)
            .count();
        let mut drop = decided.saturating_sub(BLOCKS_KEPT);
        self.blocks.retain(|block| {
            if drop > 0 && block.state != BlockState::Waiting {
                drop -= 1;
                return false;
            }
            true
        });
    }

    /// For each address, what the blocks still waiting have paid it
    /// themselves.
    fn waiting_in_blocks(&self) -> BTreeMap<&str, i64> {
        let mut paid: BTreeMap<&str, i64> = BTreeMap::new();
        for block in &self.blocks {
            if block.state != BlockState::Waiting {
                continue;
            }
            for part in block.parts.iter().filter(|part| part.in_block) {
                let sum = paid.entry(&part.address).or_default();
                *sum = sum.saturating_add(part.units);
            }
        }
        paid
    }
}

/// The record of the pool a node runs.
pub struct PoolRecord {
    pub(crate) path: PathBuf,
    pub(crate) database: Database,
    /// When the record was opened, in seconds since 1970.
    opened: i64,
    state: Mutex<State>,
    /// One reading of the chain runs at a time.
    reading: Mutex<()>,
    /// One writing of the shares runs at a time. It is taken before
    /// `state`, and never while `state` is held.
    share_writing: Mutex<()>,
    /// In this crate's own tests only: how many of the next writings are
    /// to fail, as a full disk would fail them.
    #[cfg(test)]
    pub(crate) writings_to_fail: std::sync::atomic::AtomicUsize,
}

impl PoolRecord {
    /// Opens the pool's record, making it if there is none, and reads what
    /// it holds. `now` is the moment, in seconds since 1970: the pool's
    /// speed is measured from it until the pool has run ten minutes.
    ///
    /// Not as the Go program does, in three things. A record in which
    /// something cannot be read is not opened: the Go program passes such
    /// an entry over, so an address whose account was unreadable is owed
    /// nothing from then on and nobody is told. A file that is not a pool's
    /// record is refused and left as it is. And no new record is begun
    /// where a restore was cut off between its two moves, with the record
    /// lying beside its place under two other names.
    pub fn open(path: impl AsRef<Path>, now: i64) -> Result<Self, OpenError> {
        let path = path.as_ref();
        let path_text = path.display().to_string();
        if let Some(cut) = cvn_store::backup::restore_cut_off(path) {
            return Err(OpenError::RestoreCutOff {
                path: path_text,
                working_copy: cut.working_copy,
                set_aside: cut.set_aside,
            });
        }
        let cannot = |reason: String| OpenError::CannotOpen {
            path: path_text.clone(),
            reason,
        };
        let of_database = |error: redb::DatabaseError| match error {
            redb::DatabaseError::DatabaseAlreadyOpen => OpenError::InUse(path_text.clone()),
            other => cannot(other.to_string()),
        };
        // A file that is there is opened and never made anew, so that one
        // of another kind is not written over.
        let is_new = !std::fs::metadata(path).is_ok_and(|file| file.len() > 0);
        let refused = |refusal: Refusal| match refusal {
            Refusal::AnotherKind(reason) => cannot(reason),
            Refusal::Damaged(reason) => OpenError::Damaged {
                path: path_text.clone(),
                reason,
            },
        };
        let database = if is_new {
            Database::create(path).map_err(of_database)?
        } else {
            let database = Database::open(path).map_err(of_database)?;
            // Asked before anything is written into the file.
            says_it_is_a_record(&database).map_err(refused)?;
            database
        };
        // A record made before a table was added is given it.
        begin(&database).map_err(|error| cannot(error.to_string()))?;
        let state = read(&database).map_err(refused)?;
        Ok(PoolRecord {
            path: path.to_path_buf(),
            database,
            opened: now,
            state: Mutex::new(state),
            reading: Mutex::new(()),
            share_writing: Mutex::new(()),
            #[cfg(test)]
            writings_to_fail: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// Where the record's file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One writing to the file: all of it is kept, or none.
    fn write<A>(
        &self,
        work: impl FnOnce(&redb::WriteTransaction) -> Result<A, redb::Error>,
    ) -> Result<A, RecordError> {
        #[cfg(test)]
        {
            use std::sync::atomic::Ordering;
            let failing = &self.writings_to_fail;
            if failing
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok()
            {
                return Err(fault("the test has this writing fail"));
            }
        }
        let writing = self.database.begin_write().map_err(fault)?;
        let done = work(&writing).map_err(fault)?;
        writing.commit().map_err(fault)?;
        Ok(done)
    }

    /// Records a share and returns its place in the record.
    /// `network_difficulty` is the network's now: every five hundredth
    /// share, the shares no block found from now on could reach are
    /// forgotten.
    ///
    /// A share without an address is refused. The Go program records it,
    /// and its record then fails its own check until the share is
    /// forgotten.
    ///
    /// Go: every share is a writing to the file of its own, made while the
    /// record is held, so that while the disk is slow no other share is
    /// taken and nothing else can read the record: not the division of a
    /// block, nor the pool's pages. Here a share is taken into memory, and
    /// the shares that came in the same second or so are written together,
    /// with the record let go meanwhile ([`PoolRecord::write_shares`]). A
    /// crash loses the shares of that second at most; a block, an account
    /// and a payment are written at once, as before (the third round of
    /// outside review, part R11, W-02).
    pub fn add_share(
        &self,
        address: &str,
        weight: i64,
        at: i64,
        network_difficulty: i64,
    ) -> Result<u64, RecordError> {
        if weight <= 0 {
            return Err(RecordError("a share must carry work".to_string()));
        }
        if address.is_empty() {
            return Err(RecordError("a share must name an address".to_string()));
        }
        let mut state = self.state();
        let waiting = state.next_seq.saturating_sub(state.written_to);
        if waiting >= SHARES_UNWRITTEN_AT_MOST {
            return Err(fault(format!(
                "{waiting} shares are waiting to be written into it"
            )));
        }
        let share = Share {
            seq: state.next_seq,
            at,
            address: state.same_name(address),
            weight,
        };
        let seq = share.seq;
        state.next_seq += 1;
        state.shares.push_back(share);
        state.unwritten_since.get_or_insert_with(Instant::now);
        state.added += 1;
        let forget = state.added.is_multiple_of(FORGET_EVERY);
        let due = forget
            || (waiting + 1 >= SHARES_WRITTEN_TOGETHER && !state.shares_unwritable)
            || state
                .unwritten_since
                .is_some_and(|since| since.elapsed() >= SHARES_WRITTEN_WITHIN);
        drop(state);
        if due {
            // Written by the answer that finds them due, unless another is
            // writing them already. What could not be written is tried
            // again with the next.
            if let Ok(one_at_a_time) = self.share_writing.try_lock() {
                let _ = self.write_shares_now();
                drop(one_at_a_time);
            }
        }
        if forget {
            let mut state = self.state();
            self.forget_old_shares(&mut state, network_difficulty, at);
        }
        Ok(seq)
    }

    /// Writes into the file every share that is in memory alone, in one
    /// writing: all of them are kept, or none. The record is not held
    /// while the file is written. It gives how many were written.
    ///
    /// A pool calls this every second, and a record calls it when it is
    /// closed and before a copy of it is made.
    pub fn write_shares(&self) -> Result<usize, RecordError> {
        let _one_at_a_time = self
            .share_writing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.write_shares_now()
    }

    /// [`PoolRecord::write_shares`], with `share_writing` held.
    fn write_shares_now(&self) -> Result<usize, RecordError> {
        let (up_to, entries) = {
            let state = self.state();
            let from = state
                .shares
                .partition_point(|share| share.seq < state.written_to);
            let entries: Vec<([u8; 8], Vec<u8>)> = state
                .shares
                .range(from..)
                .map(|share| (share_key(share.seq), share_bytes(share)))
                .collect();
            (state.next_seq, entries)
        };
        if !entries.is_empty() {
            let written = self.write(|writing| {
                let mut shares = writing.open_table(SHARES)?;
                for (key, bytes) in &entries {
                    shares.insert(key.as_slice(), bytes.as_slice())?;
                }
                Ok(())
            });
            if let Err(error) = written {
                let mut state = self.state();
                (state.unwritten_since, state.shares_unwritable) = (Some(Instant::now()), true);
                return Err(error);
            }
        }
        let mut state = self.state();
        state.shares_unwritable = false;
        state.written_to = state.written_to.max(up_to);
        // Those that came while these were written wait from now.
        state.unwritten_since = (state.next_seq > state.written_to).then(Instant::now);
        Ok(entries.len())
    }

    /// Drops the shares that no block found from now on could reach: those
    /// older than several windows of work at today's difficulty, and older
    /// than the ten minutes the pool's speed is read from.
    fn forget_old_shares(&self, state: &mut State, network_difficulty: i64, now: i64) {
        // The Go program multiplies, and at a difficulty no network will
        // see the work to keep wraps round to less than nothing.
        let keep_work = window_work(network_difficulty).saturating_mul(KEEP_WINDOWS);
        let old = now.saturating_sub(SPEED_OVER_SECONDS);
        let mut cut = 0;
        let mut newer = 0i64;
        for (place, share) in state.shares.iter().enumerate().rev() {
            if newer >= keep_work && share.at < old {
                cut = place + 1;
                break;
            }
            newer = newer.saturating_add(share.weight);
        }
        cut = cut.max(state.shares.len().saturating_sub(SHARES_KEPT_AT_MOST));
        // A share not yet in the file is not forgotten until it is: the
        // writing of it may be under way.
        let written = state
            .shares
            .partition_point(|share| share.seq < state.written_to);
        cut = cut.min(written);
        if cut == 0 {
            return;
        }
        let gone = state.shares.iter().take(cut);
        let written = self.write(|writing| {
            let mut shares = writing.open_table(SHARES)?;
            for share in gone {
                shares.remove(share_key(share.seq).as_slice())?;
            }
            Ok(())
        });
        if written.is_err() {
            return; // kept for now; tried again later
        }
        state.shares.drain(..cut);
        state.names = state
            .shares
            .iter()
            .map(|share| share.address.clone())
            .collect();
    }

    /// How many shares the record holds.
    pub fn shares_held(&self) -> usize {
        self.state().shares.len()
    }

    /// Whether the record holds a share of any address but one.
    pub fn has_shares_other_than(&self, address: &str) -> bool {
        self.state()
            .shares
            .iter()
            .any(|share| &*share.address != address)
    }

    /// Records a block the pool found, as waiting, with the division of
    /// its reward.
    ///
    /// A block the record already holds is refused. The Go program writes
    /// it over the one it holds, as waiting: a block that had been counted
    /// would be counted a second time.
    pub fn add_block(&self, found: Found) -> Result<FoundBlock, RecordError> {
        if found.height < 1 || found.hash.is_empty() {
            return Err(RecordError(
                "a block the pool found has a height and a hash".to_string(),
            ));
        }
        let block = FoundBlock {
            height: found.height,
            hash: found.hash,
            at: found.at,
            finder: found.finder,
            difficulty: found.difficulty,
            reward_units: found.reward_units,
            window_work: found.window_work,
            state: BlockState::Waiting,
            parts: found.parts,
            pool_output: found.pool_output,
            pool_units: found.pool_units,
            decided_at_height: 0,
        };
        let (key, bytes) = (block_key(block.height, &block.hash), block_bytes(&block));
        let mut state = self.state();
        let is_new = self.write(|writing| {
            let mut blocks = writing.open_table(BLOCKS)?;
            if blocks.get(key.as_slice())?.is_some() {
                return Ok(false);
            }
            blocks.insert(key.as_slice(), bytes.as_slice())?;
            Ok(true)
        })?;
        if !is_new {
            return Err(RecordError(format!(
                "block #{} is in the pool's record already",
                block.height
            )));
        }
        if state.first_block == 0 || block.height < state.first_block {
            state.first_block = block.height;
        }
        state.blocks.push(block.clone());
        state.found += 1;
        Ok(block)
    }

    /// Takes out of the record a block that was written into it and then
    /// could not be placed on the chain: it was never a block.
    pub fn drop_block(&self, height: i64, hash: &str) {
        let mut state = self.state();
        let Some(place) = state.blocks.iter().rposition(|block| {
            block.height == height && block.hash == hash && block.state == BlockState::Waiting
        }) else {
            return;
        };
        let key = block_key(height, hash);
        let removed = self.write(|writing| {
            writing.open_table(BLOCKS)?.remove(key.as_slice())?;
            Ok(())
        });
        if removed.is_err() {
            return; // left as waiting: it is counted as lost when its time comes
        }
        state.blocks.remove(place);
        state.found -= 1;
    }

    /// The blocks whose fate is not decided yet, oldest first.
    pub fn waiting_blocks(&self) -> Vec<FoundBlock> {
        self.state()
            .blocks
            .iter()
            .filter(|block| block.state == BlockState::Waiting)
            .cloned()
            .collect()
    }

    /// Settles a waiting block. If it is on the chain it is confirmed and
    /// each address in its division is credited its part; if not it is lost
    /// and nothing is owed. The block's new state and what it adds to every
    /// account are written together or not at all, so that a program
    /// stopped half-way can neither credit a block twice nor confirm one
    /// without crediting it. A block that is not waiting is left as it is,
    /// and `None` is returned for it.
    ///
    /// `reward_tx` is the identifier of the block's reward transaction, as
    /// the chain holds it. The coin it made for the pool's address is from
    /// now on one the pool may spend: it is too deep to be replaced.
    pub fn decide(
        &self,
        height: i64,
        hash: &str,
        on_chain: bool,
        chain_height: i64,
        reward_tx: &str,
    ) -> Result<Option<FoundBlock>, RecordError> {
        let mut state = self.state();
        let Some(place) = state
            .blocks
            .iter()
            .position(|block| block.height == height && block.hash == hash)
        else {
            return Ok(None);
        };
        if state.blocks[place].state != BlockState::Waiting {
            return Ok(None);
        }
        let mut decided = state.blocks[place].clone();
        decided.decided_at_height = chain_height;
        decided.state = BlockState::Lost;
        let mut credited: BTreeMap<String, Account> = BTreeMap::new();
        if on_chain {
            decided.state = BlockState::Confirmed;
            for part in decided.parts.iter().filter(|part| part.units > 0) {
                let account = credited.entry(part.address.clone()).or_insert_with(|| {
                    state
                        .accounts
                        .get(&part.address)
                        .copied()
                        .unwrap_or_default()
                });
                // The block paid it, and nothing is owed; or it is owed.
                let to = if part.in_block {
                    account.in_block
                } else {
                    account.owed
                };
                let sums = (
                    account.earned.checked_add(part.units),
                    to.checked_add(part.units),
                );
                let (Some(earned), Some(sum)) = sums else {
                    return Err(RecordError(format!(
                        "the account of {} cannot hold what block #{height} gives it",
                        part.address
                    )));
                };
                account.earned = earned;
                if part.in_block {
                    account.in_block = sum;
                } else {
                    account.owed = sum;
                }
            }
        }
        // What the block paid to the pool's own address is the pool's to
        // spend on the parts it owes.
        let reward = (on_chain && !reward_tx.is_empty() && decided.pool_units > 0).then(|| Coin {
            txid: reward_tx.to_string(),
            index: decided.pool_output,
            units: decided.pool_units,
            held_by: 0,
        });
        let key = block_key(decided.height, &decided.hash);
        self.write(|writing| {
            writing
                .open_table(BLOCKS)?
                .insert(key.as_slice(), block_bytes(&decided).as_slice())?;
            if let Some(coin) = &reward {
                writing.open_table(COINS)?.insert(
                    coin_key(&coin.txid, coin.index).as_bytes(),
                    coin_bytes(coin).as_slice(),
                )?;
            }
            let mut accounts = writing.open_table(ACCOUNTS)?;
            for (address, account) in &credited {
                accounts.insert(address.as_bytes(), account_bytes(account).as_slice())?;
            }
            Ok(())
        })?;
        state.blocks[place] = decided.clone();
        if decided.state == BlockState::Confirmed {
            state.confirmed += 1;
        } else {
            state.lost += 1;
        }
        state.accounts.extend(credited);
        if let Some(coin) = reward {
            state.coins.insert(coin_key(&coin.txid, coin.index), coin);
        }
        state.forget_old_blocks();
        Ok(Some(decided))
    }

    /// What the record says of one address, and its work in the window a
    /// block found now would be shared over.
    pub fn account(&self, address: &str, network_difficulty: i64) -> (Account, i64) {
        let standing = self.standing(address, network_difficulty);
        (standing.account, standing.work)
    }

    /// One address as the pool's page shows it: its work in the window a
    /// block found now would be shared over, when its newest share in
    /// that window came, its account, and what blocks still waiting have
    /// paid it.
    ///
    /// Go: the page asked for one address always says its last share came
    /// at nought, though the list of all addresses gives the time (number
    /// 158 in `PARITY.md`).
    pub fn standing(&self, address: &str, network_difficulty: i64) -> AddressWork {
        let mut state = self.state();
        let window_work = window_work(network_difficulty);
        let fresh = state.worked.as_ref().is_some_and(|worked| {
            worked.next_seq == state.next_seq
                && worked.shares == state.shares.len()
                && worked.window_work == window_work
        });
        if !fresh {
            let (parts, _) = split(state.shares.iter().rev(), state.newest(), window_work, 0);
            let mut last: BTreeMap<&str, i64> = BTreeMap::new();
            for share in state.shares.iter().rev() {
                if last.len() >= parts.len() {
                    break;
                }
                last.entry(&share.address).or_insert(share.at);
            }
            let by_address = parts
                .into_iter()
                .map(|part| {
                    let at = last.get(part.address.as_str()).copied().unwrap_or(0);
                    (part.address, (part.work, at))
                })
                .collect();
            state.worked = Some(Worked {
                by_address,
                next_seq: state.next_seq,
                shares: state.shares.len(),
                window_work,
            });
        }
        let (work, last_share) = state
            .worked
            .as_ref()
            .and_then(|worked| worked.by_address.get(address))
            .copied()
            .unwrap_or((0, 0));
        AddressWork {
            address: address.to_string(),
            work,
            last_share,
            account: state.accounts.get(address).copied().unwrap_or_default(),
            waiting_in_block: state.waiting_in_blocks().get(address).copied().unwrap_or(0),
        }
    }

    /// What the blocks still waiting have paid one address themselves.
    pub fn waiting_in_blocks(&self, address: &str) -> i64 {
        self.state()
            .waiting_in_blocks()
            .get(address)
            .copied()
            .unwrap_or(0)
    }

    /// The coins the pool may spend, in the order of their names.
    pub fn coins(&self) -> Vec<Coin> {
        self.state().coins.values().cloned().collect()
    }

    /// The pool's mining speed in hashes a second.
    pub fn speed(&self, now: i64) -> f64 {
        speed_from(self.state().shares.iter().rev(), self.opened, now)
    }

    /// Reads the record for the pool's page: at most `blocks` of the
    /// blocks found, and the window a block found now would be shared
    /// over.
    pub fn view(&self, network_difficulty: i64, now: i64, blocks: usize) -> View {
        let state = self.state();
        let (parts, window) = split(
            state.shares.iter().rev(),
            state.newest(),
            window_work(network_difficulty),
            0,
        );
        let mut last: BTreeMap<&str, i64> = BTreeMap::new();
        for share in state.shares.iter().rev() {
            if last.len() >= parts.len() {
                break;
            }
            last.entry(&share.address).or_insert(share.at);
        }
        let waiting = state.waiting_in_blocks();
        let line = |address: &str, work: i64| AddressWork {
            address: address.to_string(),
            work,
            last_share: last.get(address).copied().unwrap_or(0),
            account: state.accounts.get(address).copied().unwrap_or_default(),
            waiting_in_block: waiting.get(address).copied().unwrap_or(0),
        };
        let mut addresses: Vec<AddressWork> = parts
            .iter()
            .map(|part| line(&part.address, part.work))
            .collect();
        let mining: BTreeSet<&str> = parts.iter().map(|part| part.address.as_str()).collect();
        // Then the addresses that are owed something and are not mining
        // now, the most owed first.
        let mut others: Vec<AddressWork> = state
            .accounts
            .iter()
            .filter(|(address, account)| {
                !mining.contains(address.as_str()) && (account.owed > 0 || account.pending > 0)
            })
            .map(|(address, _)| line(address, 0))
            .collect();
        let due = |line: &AddressWork| line.account.owed.saturating_add(line.account.pending);
        others.sort_by(|one, other| {
            due(other)
                .cmp(&due(one))
                .then_with(|| one.address.cmp(&other.address))
        });
        addresses.extend(others);
        let listed: BTreeSet<&str> = addresses.iter().map(|line| line.address.as_str()).collect();
        let known: BTreeSet<&str> = state
            .accounts
            .keys()
            .map(String::as_str)
            .chain(waiting.keys().copied())
            .filter(|address| !listed.contains(address))
            .collect();
        let others: Vec<AddressWork> = known.into_iter().map(|address| line(address, 0)).collect();
        let sum = |of: fn(&Account) -> i64| {
            state
                .accounts
                .values()
                .fold(0i64, |sum, account| sum.saturating_add(of(account)))
        };
        View {
            blocks: state.blocks.iter().rev().take(blocks).cloned().collect(),
            blocks_found: state.found,
            addresses,
            others,
            window_work: window,
            speed: speed_from(state.shares.iter().rev(), self.opened, now),
            shares: state.shares.len(),
            waiting: state.found.saturating_sub(state.confirmed + state.lost),
            confirmed: state.confirmed,
            lost: state.lost,
            earned: sum(|account| account.earned),
            owed: sum(|account| account.owed),
            pending: sum(|account| account.pending),
            paid: sum(|account| account.paid),
            in_block: sum(|account| account.in_block),
            waiting_in_block: waiting
                .values()
                .fold(0i64, |sum, units| sum.saturating_add(*units)),
            payments_settled: state.payments_settled,
        }
    }
}

impl Drop for PoolRecord {
    /// The shares in memory alone are written before the file is closed.
    fn drop(&mut self) {
        let _ = self.write_shares();
    }
}

/// Gives a file the record's tables, where it lacks any, and has it say
/// what it is.
fn begin(database: &Database) -> Result<(), redb::Error> {
    let writing = database.begin_write()?;
    for table in TABLES {
        writing.open_table(table)?;
    }
    writing.open_table(META)?.insert(KIND, KIND_IS)?;
    writing.commit()?;
    Ok(())
}

/// Why what a file holds is not a record a pool can run on.
enum Refusal {
    AnotherKind(String),
    Damaged(String),
}

/// One entry of a table, taken into what is being read.
type Take<'a> = &'a mut dyn FnMut(&mut State, &[u8], &[u8]) -> Result<(), String>;

fn unreadable(error: impl std::fmt::Display) -> Refusal {
    Refusal::Damaged(format!("the file could not be read through: {error}"))
}

/// Whether a file says of itself that it is a pool's record.
fn says_it_is_a_record(database: &Database) -> Result<(), Refusal> {
    let reading = database.begin_read().map_err(unreadable)?;
    let says = reading.open_table(META).ok().and_then(|meta| {
        meta.get(KIND)
            .ok()
            .flatten()
            .map(|kind| kind.value().to_vec())
    });
    if says.as_deref() != Some(KIND_IS) {
        return Err(Refusal::AnotherKind(
            "the file does not say that it is a pool's record".to_string(),
        ));
    }
    Ok(())
}

/// How far a record's file says the chain was read, or nought where it
/// does not say or what it says is no height.
pub(crate) fn read_to_in(meta: &impl ReadableTable<&'static [u8], &'static [u8]>) -> i64 {
    meta.get(READ_TO)
        .ok()
        .flatten()
        .and_then(|height| <[u8; 8]>::try_from(height.value()).ok())
        .map(i64::from_be_bytes)
        .filter(|height| *height >= 0)
        .unwrap_or(0)
}

/// Reads all a record holds.
fn read(database: &Database) -> Result<State, Refusal> {
    says_it_is_a_record(database)?;
    let reading = database.begin_read().map_err(unreadable)?;
    let mut state = State {
        shares: VecDeque::new(),
        next_seq: 0,
        names: BTreeSet::new(),
        blocks: Vec::new(),
        found: 0,
        confirmed: 0,
        lost: 0,
        accounts: BTreeMap::new(),
        coins: BTreeMap::new(),
        added: 0,
        written_to: 0,
        unwritten_since: None,
        shares_unwritable: false,
        worked: None,
        divided: None,
        payments: Vec::new(),
        next_payment: 1,
        payments_settled: 0,
        payment_tx: BTreeMap::new(),
        first_block: 0,
        read_to: 0,
        read_begun: false,
        read_memory: 0,
        read_blocks: BTreeMap::new(),
        unknown: BTreeMap::new(),
    };
    if let Ok(meta) = reading.open_table(META) {
        state.read_to = read_to_in(&meta);
    }
    let mut each = |table: Definition, take: Take<'_>| -> Result<(), Refusal> {
        let table = reading.open_table(table).map_err(|_| {
            Refusal::Damaged(
                "parts of the record are missing from the file (shares, blocks, accounts, payments or coins)"
                    .to_string(),
            )
        })?;
        for entry in table.iter().map_err(unreadable)? {
            let (key, value) = entry.map_err(unreadable)?;
            take(&mut state, key.value(), value.value()).map_err(Refusal::Damaged)?;
        }
        Ok(())
    };
    each(SHARES, &mut |state, key, value| {
        let mut share = share_from(key, value).ok_or("a share cannot be read")?;
        share.address = state.same_name(&share.address);
        state.next_seq = state.next_seq.max(share.seq.saturating_add(1));
        state.shares.push_back(share);
        Ok(())
    })?;
    each(BLOCKS, &mut |state, key, value| {
        let block = block_from(key, value).ok_or("a block the pool found cannot be read")?;
        state.found += 1;
        if state.first_block == 0 || block.height < state.first_block {
            state.first_block = block.height;
        }
        match block.state {
            BlockState::Confirmed => state.confirmed += 1,
            BlockState::Lost => state.lost += 1,
            BlockState::Waiting => {}
        }
        state.blocks.push(block);
        Ok(())
    })?;
    each(ACCOUNTS, &mut |state, key, value| {
        let address = String::from_utf8_lossy(key).into_owned();
        let account = account_from(value)
            .filter(|_| std::str::from_utf8(key).is_ok())
            .ok_or_else(|| format!("the account of {address} cannot be read"))?;
        state.accounts.insert(address, account);
        Ok(())
    })?;
    each(COINS, &mut |state, key, value| {
        let coin = coin_from(key, value).ok_or("one of the pool's coins cannot be read")?;
        state.coins.insert(coin_key(&coin.txid, coin.index), coin);
        Ok(())
    })?;
    each(PAYMENTS, &mut |state, key, value| {
        let payment = coding::payment_from(key, value).ok_or("a payment cannot be read")?;
        if !payment.txid.is_empty() {
            state
                .payment_tx
                .insert(payment.txid.clone(), payment.serial);
        }
        state.next_payment = state.next_payment.max(payment.serial.saturating_add(1));
        if payment.state == payments::PaymentState::Settled {
            state.payments_settled += 1;
        }
        state.payments.push(payment);
        Ok(())
    })?;
    state.written_to = state.next_seq;
    state.forget_old_payments();
    state.forget_old_blocks();
    Ok(state)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    // The third round of outside review, part R11, W-02: every share was a
    // writing to the file, made while the record was held. While the disk
    // was slow, no other share could be taken, and nothing else could read
    // the record: not the division of a block, not the pool's pages.
    #[test]
    fn shares_are_taken_and_the_record_read_while_the_file_is_slow_to_write() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let record = Arc::new(
            PoolRecord::open(folder.path().join("pool_devnet.db"), 100).expect("a record"),
        );
        // A writing that does not end holds the file, as a slow disk would.
        let slow = record.database.begin_write().expect("a writing");
        let (taken, came) = mpsc::channel();
        let miner = {
            let record = Arc::clone(&record);
            std::thread::spawn(move || {
                for at in 0..50 {
                    record.add_share("ANN", 10, 101 + at, 50).expect("a share");
                }
                let _ = taken.send(record.shares_held());
            })
        };
        assert_eq!(
            came.recv_timeout(Duration::from_secs(5)),
            Ok(50),
            "the shares waited for the disk"
        );
        let (seen, looked) = mpsc::channel();
        let page = {
            let record = Arc::clone(&record);
            std::thread::spawn(move || {
                let _ = seen.send(record.view(50, 200, 10).shares);
            })
        };
        assert_eq!(
            looked.recv_timeout(Duration::from_secs(5)),
            Ok(50),
            "the record could not be read while the disk was slow"
        );
        drop(slow);
        miner.join().expect("the miner's thread");
        page.join().expect("the page's thread");
    }

    /// How many shares the file holds.
    fn in_the_file(record: &PoolRecord) -> u64 {
        use redb::ReadableTableMetadata;
        let reading = record.database.begin_read().expect("a reading");
        reading
            .open_table(SHARES)
            .expect("the shares")
            .len()
            .expect("counted")
    }

    // The same: what is written together is written within a second or so,
    // when a copy is made and when the record is closed, and never half.
    #[test]
    fn shares_are_in_the_file_within_a_second_and_when_the_record_is_closed() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let path = folder.path().join("pool_devnet.db");
        let record = PoolRecord::open(&path, 100).expect("a record");
        record.add_share("ANN", 10, 101, 50).expect("a share");
        record.add_share("BEN", 20, 102, 50).expect("a share");
        assert_eq!(in_the_file(&record), 0, "each share was a writing");
        std::thread::sleep(SHARES_WRITTEN_WITHIN + Duration::from_millis(100));
        // The next share finds the first two have waited long enough.
        record.add_share("ANN", 30, 103, 50).expect("a share");
        assert_eq!(in_the_file(&record), 3);

        // A writing that fails writes none of them, and they are written
        // with the next.
        record.add_share("CAT", 40, 104, 50).expect("a share");
        record
            .writings_to_fail
            .store(1, std::sync::atomic::Ordering::SeqCst);
        assert!(record.write_shares().is_err());
        assert_eq!(in_the_file(&record), 3);
        assert_eq!(record.write_shares(), Ok(1));
        assert_eq!(record.write_shares(), Ok(0));

        // Closed with a share in memory alone, it is written first.
        record.add_share("DAN", 50, 105, 50).expect("a share");
        drop(record);
        let again = PoolRecord::open(&path, 200).expect("opened again");
        assert_eq!(again.shares_held(), 5);
        assert_eq!(again.add_share("ANN", 5, 201, 50), Ok(5));
        let (parts, work) = again.division(100, 1_000);
        assert_eq!(work, 100);
        assert_eq!(parts.len(), 3);
    }

    // And where the file cannot be written at all, shares are not taken
    // into memory without end: past a point they are refused, as the Go
    // program refuses every share it cannot write.
    #[test]
    fn shares_that_cannot_be_written_are_refused_past_a_point() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let record = PoolRecord::open(folder.path().join("pool_devnet.db"), 100).expect("a record");
        record
            .writings_to_fail
            .store(usize::MAX, std::sync::atomic::Ordering::SeqCst);
        for at in 0..SHARES_UNWRITTEN_AT_MOST {
            let at = i64::try_from(at).expect("a time");
            record
                .add_share("ANN", 1, 101 + at, 1_000_000)
                .expect("a share");
        }
        let refused = record
            .add_share("ANN", 1, 1, 1_000_000)
            .expect_err("no room");
        assert!(refused.0.contains("waiting to be written"), "{refused}");
        record
            .writings_to_fail
            .store(0, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            record.write_shares(),
            Ok(usize::try_from(SHARES_UNWRITTEN_AT_MOST).expect("a count"))
        );
        assert!(record.add_share("ANN", 1, 1, 1_000_000).is_ok());
    }
}
