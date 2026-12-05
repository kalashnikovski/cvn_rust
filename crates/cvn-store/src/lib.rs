//! A chain kept in a file.
//!
//! The rules are in `cvn-core`; this crate keeps what they read and write in
//! one file, and nothing here decides whether a block is good. A block is
//! stored whole or not at all, and so is the taking off of blocks: each is
//! one write to the file, and a write that fails leaves the file as it was.
//!
//! The file is a redb database of seven tables. What each holds is written
//! as the Go program writes it (see `cvn_core::records`); the file itself is
//! not one the Go program can open.
//!
//! When something in the file is missing or cannot be read, nothing here
//! mends it and nothing is guessed. The node does not accept the block it
//! could not check, holds nobody else to it, and keeps its chain as it was.
//! Its owner has to put back a backup or let it download the chain again.

pub mod backup;
pub mod check;
pub mod replay;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use cvn_core::chain::{
    StoreError, Verdict, balances_of, candidate_proof_valid, coin_before_newest_on,
    coin_set_digest_of, difficulty_asked_of, holds_block, judge_block, measure_branch,
    next_difficulty_from, next_difficulty_on, plan_roll_back, plan_store, set_aside_of,
    work_is_false, work_is_false_under,
};
use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_core::records::{
    Change, Damage, Records, SweptCoin, Unreadable, coin_from_json, coin_json,
    coins_held_against_issued, first_coin, height_from_key, height_key, issued_through,
    spent_from_json, spent_json, swept_coins, swept_from_json, swept_json, vault_from_json,
    vault_json, vault_units_after, work_from_blocks, work_from_json, work_hash_from_json,
    work_json, work_through_checked,
};
use cvn_core::transfer::{Coin, SpentCoin};
use cvn_core::wire::{Block, decode_stored_block};
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

type Definition = TableDefinition<'static, &'static [u8], &'static [u8]>;
type WriteTable<'txn> = redb::Table<'txn, &'static [u8], &'static [u8]>;
type ReadTable = redb::ReadOnlyTable<&'static [u8], &'static [u8]>;

const BLOCKS: Definition = TableDefinition::new("blocks");
const META: Definition = TableDefinition::new("meta");
const COINS: Definition = TableDefinition::new("utxo");
const SPENT: Definition = TableDefinition::new("undo");
const SWEEPS: Definition = TableDefinition::new("sweeps");
const VAULT: Definition = TableDefinition::new("vault");
const WORK: Definition = TableDefinition::new("chainwork");

/// The name a coin is kept under, and the coin if it can be read.
type CoinAsKept = (String, Result<Coin, Unreadable>);

/// The longest name the Go program's database takes for a record.
const MAX_COIN_NAME_BYTES: usize = 32_768;

/// The name the height of the newest block is kept under.
const HEIGHT: &[u8] = b"height";
/// The name the height an unsettled download began from is kept under.
const UNSETTLED_DOWNLOAD_FROM: &[u8] = b"unsettled_download_from";

/// One of the tables of a chain file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// Every block, under its height.
    Blocks,
    /// The height of the newest block, under `height`.
    Meta,
    /// Every unspent coin, under the transaction that made it and its place.
    Coins,
    /// The coins each block spent, as they were, under the block's height.
    Spent,
    /// What each block's sweep touched, under the block's height.
    Sweeps,
    /// The vault after each block, under the block's height.
    Vault,
    /// The total work through each block, under the block's height.
    Work,
}

impl Table {
    fn definition(self) -> Definition {
        match self {
            Table::Blocks => BLOCKS,
            Table::Meta => META,
            Table::Coins => COINS,
            Table::Spent => SPENT,
            Table::Sweeps => SWEEPS,
            Table::Vault => VAULT,
            Table::Work => WORK,
        }
    }
}

/// Why a chain file could not be opened as this network's chain.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("{0} is in use by a running node")]
    InUse(String),
    #[error("{path} cannot be opened: {reason}")]
    CannotOpen { path: String, reason: String },
    /// The file is damaged. The node must not start on it: its owner moves
    /// it away, and puts back a backup or lets the node download the chain
    /// again.
    #[error("database damaged: {path}: {reason}")]
    Damaged { path: String, reason: String },
    #[error(
        "the database {path} was started from a different first block than this network and anchor give (in the database: {stored}, expected here: {expected})"
    )]
    AnotherNetwork {
        path: String,
        stored: String,
        expected: String,
    },
}

/// The file could not be read or written at all: the disk, not a record.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("this node's file could not be read or written: {0}")]
pub struct FileFault(pub String);

fn fault(error: impl std::fmt::Display) -> FileFault {
    FileFault(error.to_string())
}

impl From<FileFault> for StoreError {
    fn from(fault: FileFault) -> Self {
        StoreError::OwnDamage(fault.into())
    }
}

impl From<FileFault> for Damage {
    fn from(fault: FileFault) -> Self {
        Damage(fault.to_string())
    }
}

/// The tables of a chain file, open for reading or for one write.
struct Tables<T> {
    blocks: T,
    meta: T,
    coins: T,
    spent: T,
    sweeps: T,
    vault: T,
    work: T,
}

/// What is kept under a name, if anything is. A table that cannot be read
/// at all is told apart from a name with nothing under it.
fn kept<T: ReadableTable<&'static [u8], &'static [u8]>>(
    table: &T,
    key: &[u8],
) -> Result<Option<Vec<u8>>, Unreadable> {
    match table.get(key) {
        Ok(found) => Ok(found.map(|guard| guard.value().to_vec())),
        Err(_) => Err(Unreadable),
    }
}

impl<T: ReadableTable<&'static [u8], &'static [u8]>> Records for Tables<T> {
    fn newest_height(&self) -> Result<i64, Damage> {
        let raw = kept(&self.meta, HEIGHT).ok().flatten();
        // It must be written exactly as a node writes it.
        let Some(height) = raw.as_deref().and_then(height_from_key) else {
            return Err(Damage(
                "the height of the newest block is missing from the database or cannot be read: this node's database is damaged".to_string(),
            ));
        };
        let last = self
            .blocks
            .last()
            .ok()
            .flatten()
            .map(|(key, _)| key.value().to_vec());
        if last.as_deref() != raw.as_deref() {
            return Err(Damage(format!(
                "the database says its newest block is #{height}, and the last block it holds is stored under {:?}: this node's database is damaged",
                String::from_utf8_lossy(last.as_deref().unwrap_or_default())
            )));
        }
        match self.block(height) {
            Ok(Some(tip)) if tip.height == height => Ok(height),
            _ => Err(Damage(format!(
                "the newest block, #{height}, cannot be read: this node's database is damaged"
            ))),
        }
    }

    fn block(&self, height: i64) -> Result<Option<Cow<'_, Block>>, Unreadable> {
        if height < 0 {
            return Ok(None);
        }
        let Some(raw) = kept(&self.blocks, height_key(height).as_bytes())? else {
            return Ok(None);
        };
        let block = decode_stored_block(&raw).map_err(|_| Unreadable)?;
        Ok(Some(Cow::Owned(block)))
    }

    fn coin(&self, key: &str) -> Result<Option<Coin>, Unreadable> {
        kept(&self.coins, key.as_bytes())?
            .map(|raw| coin_from_json(&raw))
            .transpose()
    }

    fn spent(&self, height: i64) -> Result<Cow<'_, [SpentCoin]>, Unreadable> {
        let spent = match kept(&self.spent, height_key(height).as_bytes())? {
            Some(raw) => spent_from_json(&raw)?,
            None => Vec::new(),
        };
        Ok(Cow::Owned(spent))
    }

    fn swept(&self, height: i64) -> Result<Option<Cow<'_, [SweptCoin]>>, Unreadable> {
        let Some(raw) = kept(&self.sweeps, height_key(height).as_bytes())? else {
            return Ok(None);
        };
        Ok(Some(Cow::Owned(swept_from_json(&raw)?)))
    }

    fn vault_after(&self, height: i64, block_hash: &str) -> Option<i64> {
        let raw = kept(&self.vault, height_key(height).as_bytes()).ok()??;
        vault_from_json(&raw, block_hash)
    }

    fn work_through(&self, height: i64, block_hash: &str) -> Option<u128> {
        let raw = kept(&self.work, height_key(height).as_bytes()).ok()??;
        work_from_json(&raw)
            .filter(|(hash, _)| hash == block_hash)
            .map(|(_, work)| work)
    }
}

impl<T: ReadableTable<&'static [u8], &'static [u8]>> Tables<T> {
    /// Every unspent coin with the name it is kept under, in the order of
    /// the names as bytes. A coin that cannot be read comes as an error in
    /// its place.
    fn every_coin(&self) -> Result<Vec<CoinAsKept>, FileFault> {
        let mut coins = Vec::new();
        for entry in self.coins.iter().map_err(fault)? {
            let (key, raw) = entry.map_err(fault)?;
            coins.push((
                String::from_utf8_lossy(key.value()).into_owned(),
                coin_from_json(raw.value()),
            ));
        }
        Ok(coins)
    }

    /// Holds the coins and the vault after the newest block to what has
    /// been issued through it: nothing created and nothing lost.
    fn coins_add_up(&self, network: &Network, height: i64) -> Result<(), Damage> {
        let Ok(Some(tip)) = self.block(height) else {
            return Err(Damage(format!(
                "the newest block, #{height}, cannot be read: this node's database is damaged"
            )));
        };
        let coins = self.every_coin()?;
        coins_held_against_issued(
            coins.into_iter().map(|(_, coin)| coin),
            vault_units_after(self, height, &tip.hash).ok(),
            issued_through(network, height),
            height,
        )
        .map(|_| ())
        .map_err(|Damage(reason)| Damage(format!("{reason}: this node's database is damaged")))
    }
}

impl Tables<ReadTable> {
    /// Opens every table for reading, as the file stood when `txn` began.
    fn for_reading(txn: &redb::ReadTransaction) -> Result<Self, redb::TableError> {
        Ok(Tables {
            blocks: txn.open_table(BLOCKS)?,
            meta: txn.open_table(META)?,
            coins: txn.open_table(COINS)?,
            spent: txn.open_table(SPENT)?,
            sweeps: txn.open_table(SWEEPS)?,
            vault: txn.open_table(VAULT)?,
            work: txn.open_table(WORK)?,
        })
    }
}

impl<'txn> Tables<WriteTable<'txn>> {
    /// Opens every table for one write, making those that are not there.
    fn writing(txn: &'txn redb::WriteTransaction) -> Result<Self, FileFault> {
        let open = |definition: Definition| txn.open_table(definition).map_err(fault);
        Ok(Tables {
            blocks: open(BLOCKS)?,
            meta: open(META)?,
            coins: open(COINS)?,
            spent: open(SPENT)?,
            sweeps: open(SWEEPS)?,
            vault: open(VAULT)?,
            work: open(WORK)?,
        })
    }

    /// Makes a change that has been worked out. It is kept only if the
    /// write it is part of is finished.
    fn make(&mut self, network: &Network, change: &Change) -> Result<(), FileFault> {
        for height in &change.taken_off {
            let key = height_key(*height);
            for table in [
                &mut self.blocks,
                &mut self.spent,
                &mut self.sweeps,
                &mut self.vault,
                &mut self.work,
            ] {
                table.remove(key.as_bytes()).map_err(fault)?;
            }
        }
        for (key, coin) in &change.coins {
            // A coin is kept under the name of a transaction and a place. A
            // name that is empty or absurdly long comes from a damaged
            // record; the Go program's database refuses such a name too.
            if key.is_empty() || key.len() > MAX_COIN_NAME_BYTES {
                return Err(fault("a coin with no name, or a name too long to be one"));
            }
            match coin {
                Some(coin) => self
                    .coins
                    .insert(key.as_bytes(), coin_json(coin).as_bytes())
                    .map(|_| ()),
                None => self.coins.remove(key.as_bytes()).map(|_| ()),
            }
            .map_err(fault)?;
        }
        if let Some(put_on) = &change.put_on {
            let block = &put_on.block;
            let key = height_key(block.height);
            let key = key.as_bytes();
            self.blocks
                .insert(key, block.to_json().as_bytes())
                .map_err(fault)?;
            // A block that spent nothing has no record of spending.
            if put_on.spent.is_empty() {
                self.spent.remove(key).map_err(fault)?;
            } else {
                self.spent
                    .insert(key, spent_json(&put_on.spent).as_bytes())
                    .map_err(fault)?;
            }
            // On a network that sweeps every block has a record of its
            // sweep, and an empty one is an empty list.
            if network.sweeps() {
                self.sweeps
                    .insert(key, swept_json(&put_on.swept).as_bytes())
                    .map_err(fault)?;
            }
            self.vault
                .insert(key, vault_json(&block.hash, put_on.vault_after).as_bytes())
                .map_err(fault)?;
            self.work
                .insert(key, work_json(&block.hash, put_on.work_through).as_bytes())
                .map_err(fault)?;
        }
        self.meta
            .insert(HEIGHT, height_key(change.height).as_bytes())
            .map_err(fault)?;
        Ok(())
    }
}

/// A chain kept in a file, and the height of the block this node takes for
/// its newest.
///
/// It can be shared between threads as it is. A reading never waits for a
/// write: it sees the file as the last finished write left it. Writes are
/// made one at a time (the Go program's `chainWriteMutex`). Whoever must
/// have the chain stand still between two readings, or between a reading
/// and a write, sees to that itself, as the Go program does with its
/// `StateMutex`.
#[derive(Debug)]
pub struct StoredChain {
    network: Network,
    database: Database,
    /// Read from the file when it is opened, and moved only by a write that
    /// was finished. Taking blocks off holds it against the file's own
    /// height first, and takes nothing off if they differ. Storing a block
    /// goes by the file's height alone, which must itself be sound.
    height: AtomicI64,
    /// Held by whoever is writing, from before the height is read until
    /// after it is moved.
    writing: Mutex<()>,
}

impl StoredChain {
    /// Opens a chain file, or makes one that holds only the network's first
    /// block. The node does not start on a file it cannot trust: one whose
    /// height is missing or wrong, whose newest block cannot be read, whose
    /// coins do not add up to what was issued, whose total of work cannot
    /// be worked out, or whose first block is not this network's.
    pub fn open(path: impl AsRef<Path>, network: Network) -> Result<Self, OpenError> {
        let path_text = path.as_ref().display().to_string();
        let database = Database::create(path.as_ref()).map_err(|error| match error {
            redb::DatabaseError::DatabaseAlreadyOpen => OpenError::InUse(path_text.clone()),
            other => OpenError::CannotOpen {
                path: path_text.clone(),
                reason: other.to_string(),
            },
        })?;
        let chain = StoredChain {
            network,
            database,
            height: AtomicI64::new(0),
            writing: Mutex::new(()),
        };
        // On an error the file is let go as this value is dropped.
        chain
            .check_at_start()
            .map_err(|Damage(reason)| OpenError::Damaged {
                path: path_text.clone(),
                reason,
            })?;
        chain.check_first_block(&path_text)?;
        Ok(chain)
    }

    fn check_at_start(&self) -> Result<(), Damage> {
        // A new file is given the first block and its coin of nought.
        self.write(|network, tables| {
            if !tables.blocks.is_empty().map_err(fault)? {
                return Ok(());
            }
            if !tables.coins.is_empty().map_err(fault)?
                || kept(&tables.meta, HEIGHT).ok().flatten().is_some()
            {
                return Err(Damage(
                    "the database holds coins or a height and no blocks: this node's database is damaged".to_string(),
                ));
            }
            let key = height_key(0);
            let (coin_name, coin) = first_coin();
            tables
                .blocks
                .insert(key.as_bytes(), network.genesis_block().to_json().as_bytes())
                .map_err(fault)?;
            tables.meta.insert(HEIGHT, key.as_bytes()).map_err(fault)?;
            tables
                .coins
                .insert(coin_name.as_bytes(), coin_json(&coin).as_bytes())
                .map_err(fault)?;
            Ok(())
        })?;
        let tables = self.reading()?;
        let height = tables.newest_height()?;
        tables.coins_add_up(&self.network, height)?;
        self.height.store(height, Ordering::SeqCst);
        self.ensure_work_records()
    }

    /// Writes the records of total work afresh from the stored blocks when
    /// the record for the newest block is missing or belongs to another
    /// block. It writes nothing if a block it needs is missing or cannot be
    /// read: a total with a block left out is never recorded.
    fn ensure_work_records(&self) -> Result<(), Damage> {
        let height = self.height();
        self.write(|_, tables| {
            let Ok(Some(tip)) = tables.block(height) else {
                return Ok(());
            };
            if tables.work_through(height, &tip.hash).is_some() {
                return Ok(());
            }
            // Checked whole before any of it is written.
            work_from_blocks(&*tables, height)?;
            let mut total = 0u128;
            for at in 0..=height {
                let Ok(Some(block)) = tables.block(at) else {
                    continue; // cannot be: the sum above read every block
                };
                total += cvn_core::block::block_work(&block);
                tables
                    .work
                    .insert(
                        height_key(at).as_bytes(),
                        work_json(&block.hash, total).as_bytes(),
                    )
                    .map_err(fault)?;
            }
            Ok(())
        })
    }

    /// Confirms that the file belongs to the network this program was
    /// started with. The identifier alone is not enough: it is only a field
    /// of the stored block, and the rest of the block is what the second
    /// block is judged against.
    fn check_first_block(&self, path: &str) -> Result<(), OpenError> {
        let damaged = |reason: &str| OpenError::Damaged {
            path: path.to_string(),
            reason: reason.to_string(),
        };
        let Some(stored) = self.block_at(0).filter(|stored| !stored.hash.is_empty()) else {
            return Err(damaged(
                "the first block in the database is missing or cannot be read",
            ));
        };
        let expected = self.network.genesis_block();
        if stored.hash != expected.hash {
            return Err(OpenError::AnotherNetwork {
                path: path.to_string(),
                stored: stored.hash,
                expected: expected.hash,
            });
        }
        if !same_stored_block(&stored, &expected) {
            return Err(damaged(
                "the first block in the database bears this network's identifier but is not this network's first block in every part: the database has been altered or is damaged",
            ));
        }
        Ok(())
    }

    /// Opens every table for reading, as the file stands now.
    fn reading(&self) -> Result<Tables<ReadTable>, FileFault> {
        let txn = self.database.begin_read().map_err(fault)?;
        Tables::for_reading(&txn).map_err(fault)
    }

    /// Does one write to the file. Everything `work` writes is kept if it
    /// ends well and the write can be finished, and none of it otherwise.
    fn write<A, E: From<FileFault>>(
        &self,
        work: impl FnOnce(&Network, &mut Tables<WriteTable<'_>>) -> Result<A, E>,
    ) -> Result<A, E> {
        let txn = self.begin_write()?;
        let done = {
            let mut tables = Tables::writing(&txn)?;
            work(&self.network, &mut tables)
        };
        match done {
            Ok(answer) => {
                txn.commit().map_err(fault)?;
                Ok(answer)
            }
            Err(error) => {
                // Nothing of it is kept. If even letting go fails, the file
                // still holds only what was finished before.
                let _ = txn.abort();
                Err(error)
            }
        }
    }

    /// Begins a write to the chain file, in the library's quick-repair way.
    ///
    /// A node is never stopped, only ended, so its chain file is never
    /// closed. A file that was not closed is walked from end to end the
    /// next time it is opened, which takes longer the longer the chain is
    /// (measured on 6 December 2026: about two and a half seconds for a
    /// year of blocks). Written this way, every write also records which
    /// pages of the file are in use, and the file opens at once however
    /// the node was ended. A write takes about two and a half thousandths
    /// of a second longer. Nothing about what the file holds changes. A
    /// check still reads a file that was not closed from a copy
    /// (`check.rs`): the library reads no such file without writing to it. Every write to the chain file goes
    /// through here; one write made the other way would leave the file to
    /// be walked again.
    fn begin_write(&self) -> Result<redb::WriteTransaction, FileFault> {
        let mut txn = self.database.begin_write().map_err(fault)?;
        txn.set_quick_repair(true);
        Ok(txn)
    }

    pub fn network(&self) -> &Network {
        &self.network
    }

    /// The height of the block this node takes for its newest.
    pub fn height(&self) -> i64 {
        self.height.load(Ordering::SeqCst)
    }

    /// Keeps every other write out until what this gives is let go.
    fn one_writer(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The newest block, if it can be read.
    pub fn tip(&self) -> Option<Block> {
        self.block_at(self.height())
    }

    /// The block at a height, if the chain holds one there that can be read.
    pub fn block_at(&self, height: i64) -> Option<Block> {
        let tables = self.reading().ok()?;
        tables.block(height).ok().flatten().map(Cow::into_owned)
    }

    /// Whether the chain holds this very block at the block's own height.
    pub fn holds(&self, block: &Block) -> bool {
        self.reading()
            .is_ok_and(|tables| holds_block(&tables, block))
    }

    /// An unspent coin, by the name it is kept under.
    pub fn coin(&self, key: &str) -> Result<Option<Coin>, Unreadable> {
        self.reading().map_err(|_| Unreadable)?.coin(key)
    }

    /// One look at the coins. Every coin asked for through what `read` is
    /// handed comes from the file as it stood at one moment, whatever is
    /// written meanwhile (Go: one `View` of the database). A coin that
    /// cannot be read is no coin. It fails only if the file cannot be
    /// looked at at all.
    pub fn with_coins<A>(
        &self,
        read: impl FnOnce(&dyn Fn(&str) -> Option<Coin>) -> A,
    ) -> Result<A, FileFault> {
        let tables = self.reading()?;
        Ok(read(&|key| tables.coin(key).ok().flatten()))
    }

    /// Shows every coin that can be read to `visit`, in the order of their
    /// names as bytes, and gives the height the last block in the file is
    /// kept under, all from one look at the file (Go: the view that
    /// `RebuildStateBalanceCacheInternal` and `ListSpendableCoins` read
    /// in). A coin that cannot be read is passed over, as the Go program
    /// passes it over there. The coins are shown one at a time and never
    /// all held at once.
    pub fn visit_readable_coins(
        &self,
        visit: &mut dyn FnMut(&str, &Coin),
    ) -> Result<Option<i64>, FileFault> {
        let tables = self.reading()?;
        let newest = tables
            .blocks
            .last()
            .ok()
            .flatten()
            .and_then(|(key, _)| std::str::from_utf8(key.value()).ok()?.parse::<i64>().ok());
        for entry in tables.coins.iter().map_err(fault)? {
            let (key, raw) = entry.map_err(fault)?;
            if let Ok(coin) = coin_from_json(raw.value()) {
                visit(&String::from_utf8_lossy(key.value()), &coin);
            }
        }
        Ok(newest)
    }

    /// Every unspent coin, in the order of their names as bytes.
    pub fn coins(&self) -> Result<BTreeMap<String, Coin>, Damage> {
        let mut coins = BTreeMap::new();
        for (key, coin) in self.reading()?.every_coin()? {
            let coin = coin.map_err(|Unreadable| {
                Damage(format!(
                    "coin {key} is in this node's own file and cannot be read: this node's database is damaged"
                ))
            })?;
            coins.insert(key, coin);
        }
        Ok(coins)
    }

    /// A coin as it stood before the newest block was stored, if there was
    /// such a coin then. It cannot be said without the records kept beside
    /// the newest block.
    pub fn coin_before_newest(&self, key: &str) -> Result<Option<Coin>, Damage> {
        coin_before_newest_on(&self.network, &self.reading()?, self.height(), key)
    }

    /// The vault's balance at the newest block. Nought where it cannot be
    /// read, which claims nothing.
    pub fn vault_units(&self) -> i64 {
        self.tip().map_or(0, |tip| self.vault_units_after(&tip))
    }

    /// What the vault held after a given block. A miner building on that
    /// block uses this, and not the vault of whatever the newest block has
    /// become since. Nought where it cannot be read.
    pub fn vault_units_after(&self, block: &Block) -> i64 {
        self.reading()
            .ok()
            .and_then(|tables| vault_units_after(&tables, block.height, &block.hash).ok())
            .unwrap_or(0)
    }

    /// The total work of the chain up to and including the block at a
    /// height: what is recorded for it, or else the sum over every block.
    /// The place that decides whether to leave this node's chain for
    /// another asks here, and keeps its chain on an error.
    pub fn work_through(&self, height: i64) -> Result<u128, Damage> {
        work_through_checked(&self.reading()?, height)
    }

    /// The total work of the chain.
    pub fn total_work(&self) -> Result<u128, Damage> {
        self.work_through(self.height())
    }

    /// What the sweep of the block at a height touched, in the order it
    /// came to the coins.
    pub fn sweep_records(&self, height: i64) -> Result<Vec<SweptCoin>, Damage> {
        let tables = self.reading()?;
        Ok(swept_coins(&self.network, &tables, height)?.into_owned())
    }

    /// What each address's coins give when spent.
    pub fn balances(&self) -> Result<BTreeMap<String, i64>, Damage> {
        Ok(balances_of(self.coins()?.values()))
    }

    /// The total that sweeps have set aside on coins for their owners.
    pub fn set_aside_units(&self) -> Result<i64, Damage> {
        Ok(set_aside_of(self.coins()?.values()))
    }

    /// A digest of every unspent coin (see `cvn_core::chain`).
    pub fn coin_set_digest(&self) -> Result<String, Damage> {
        let coins = self.coins()?;
        Ok(coin_set_digest_of(
            coins.iter().map(|(key, coin)| (key.as_str(), coin)),
        ))
    }

    /// The difficulty the next block would need if it were dated
    /// `timestamp`, or nothing if the newest block cannot be read.
    pub fn next_difficulty(&self, timestamp: i64) -> Option<i64> {
        let tables = self.reading().ok()?;
        next_difficulty_on(&self.network, &tables, self.height(), timestamp)
    }

    /// The difficulty a block built on `tip` would need if it were dated
    /// `timestamp`, or nothing if the file cannot be read. A miner asks this
    /// for the block it took as the newest when it began.
    pub fn next_difficulty_after(&self, tip: &Block, timestamp: i64) -> Option<i64> {
        let tables = self.reading().ok()?;
        Some(next_difficulty_from(&self.network, &tables, tip, timestamp))
    }

    /// The difficulty asked of a block that claims to stand on the newest
    /// block, or beside it on the same parent, where the file can say it
    /// for certain (see `cvn_core::chain::difficulty_asked_of`). Whoever
    /// asks holds the chain still.
    pub fn difficulty_asked_of(&self, block: &Block) -> Option<i64> {
        let tables = self.reading().ok()?;
        difficulty_asked_of(&self.network, &tables, self.height(), block)
    }

    /// Whether a block of which the difficulty `expected` is asked is
    /// certainly one no honest node could pass on (see
    /// `cvn_core::chain::work_is_false`). A file that cannot be read has
    /// no key block to check a RandomX proof with, and a proof that could
    /// not be checked is not a false one; what needs no key block is
    /// judged all the same.
    pub fn work_is_false(&self, block: &Block, expected: i64, engine: &dyn RandomX) -> bool {
        match self.reading() {
            Ok(tables) => work_is_false(&self.network, &tables, block, expected, engine),
            Err(_) => work_is_false_under(&self.network, block, expected, "", engine),
        }
    }

    /// The height and identifier of the newest block, read from the small
    /// record of total work that is written with every block, and from the
    /// block itself only where that record is not there or names nothing
    /// (Go: `latestTipID`). Reading and decoding a whole block takes
    /// milliseconds for a full one, and this is asked many times a second.
    pub fn tip_id(&self) -> (i64, String) {
        let height = self.height();
        let named = self
            .reading()
            .ok()
            .and_then(|tables| {
                kept(&tables.work, height_key(height).as_bytes())
                    .ok()
                    .flatten()
            })
            .and_then(|raw| work_hash_from_json(&raw))
            .unwrap_or_default();
        if named.is_empty() {
            let tip = self.tip().unwrap_or_default();
            return (tip.height, tip.hash);
        }
        (height, named)
    }

    /// Checks a block against every rule and says why it failed, if it did.
    /// `now` is this node's clock, in seconds since 1970.
    pub fn judge(&self, block: &Block, now: i64, engine: &dyn RandomX) -> Verdict {
        match self.reading() {
            Ok(tables) => judge_block(&self.network, &tables, self.height(), block, now, engine),
            Err(_) => Verdict::OwnDamage,
        }
    }

    /// Stores a block on top of the newest block, or in its place (see
    /// `cvn_core::chain::plan_store`). It is one write: nothing of a block
    /// is kept unless all of it is, and a block that was to be replaced
    /// stays unless the new one is kept.
    pub fn store(&self, block: Block, engine: &dyn RandomX) -> Result<(), StoreError> {
        let _one_writer = self.one_writer();
        self.store_as_the_one_writer(block, engine)
    }

    fn store_as_the_one_writer(
        &self,
        block: Block,
        engine: &dyn RandomX,
    ) -> Result<(), StoreError> {
        let height = self.write(|network, tables| {
            let change = plan_store(network, &*tables, block, engine)?;
            tables.make(network, &change).map_err(Damage::from)?;
            Ok::<i64, StoreError>(change.height)
        })?;
        self.height.store(height, Ordering::SeqCst);
        Ok(())
    }

    /// Takes every block above `target` off the chain, newest first, and
    /// returns them oldest first (see `cvn_core::chain::plan_roll_back`).
    /// It is one write: all of them come off or none.
    pub fn roll_back_to(&self, target: i64) -> Result<Vec<Block>, Damage> {
        let _one_writer = self.one_writer();
        self.roll_back_as_the_one_writer(target)
    }

    fn roll_back_as_the_one_writer(&self, target: i64) -> Result<Vec<Block>, Damage> {
        let held_height = self.height();
        let removed = self.write(|network, tables| {
            let Some((change, removed)) = plan_roll_back(network, &*tables, held_height, target)?
            else {
                return Ok(None);
            };
            tables.make(network, &change)?;
            Ok::<_, Damage>(Some(removed))
        })?;
        let Some(removed) = removed else {
            return Ok(Vec::new());
        };
        self.height.store(target, Ordering::SeqCst);
        Ok(removed)
    }

    /// Takes off whatever stands above `ancestor_height` and stores these
    /// blocks in its place, one after another. It stops at the first block
    /// that is refused and says why; the blocks before it stay stored.
    pub fn restore(
        &self,
        ancestor_height: i64,
        blocks: Vec<Block>,
        engine: &dyn RandomX,
    ) -> Result<(), StoreError> {
        let _one_writer = self.one_writer();
        // A rollback that was refused does not end it: the blocks are
        // offered all the same, as the Go program does, and a block already
        // in its place is found to be so. If one is then refused, the
        // refused rollback is the reason given.
        let refused = self.roll_back_as_the_one_writer(ancestor_height).err();
        for block in blocks {
            if let Err(error) = self.store_as_the_one_writer(block, engine) {
                return Err(refused.map_or(error, StoreError::OwnDamage));
            }
        }
        Ok(())
    }

    /// Checks what can be checked about a block without its parent's state,
    /// taking the RandomX key from this chain.
    pub fn candidate_block_proof_valid(&self, block: &Block, engine: &dyn RandomX) -> bool {
        self.reading()
            .is_ok_and(|tables| candidate_proof_valid(&self.network, &tables, block, engine))
    }

    /// Goes through another node's branch above the shared block and adds up
    /// its proven work (see `cvn_core::chain::measure_branch`).
    pub fn measure_candidate_branch(
        &self,
        fetch_batch: &mut dyn FnMut(i64) -> Vec<Block>,
        ancestor_height: i64,
        ancestor_hash: &str,
        peer_tip_height: i64,
        work_to_beat: u128,
        engine: &dyn RandomX,
    ) -> (u128, bool) {
        match self.reading() {
            Ok(tables) => measure_branch(
                &self.network,
                &tables,
                fetch_batch,
                ancestor_height,
                ancestor_hash,
                peer_tip_height,
                work_to_beat,
                engine,
            ),
            Err(_) => (0, false),
        }
    }

    /// The height an earlier run's download began from, as that run left it
    /// in the file, if it ended before its download was settled.
    pub fn unsettled_download_from(&self) -> Option<Vec<u8>> {
        self.raw(Table::Meta, UNSETTLED_DOWNLOAD_FROM)
            .ok()
            .flatten()
    }

    /// Keeps the height a download began from, or with nothing forgets it.
    pub fn set_unsettled_download_from(&self, height: Option<i64>) -> Result<(), FileFault> {
        let text = height.map(|height| height.to_string());
        self.raw_set(
            Table::Meta,
            UNSETTLED_DOWNLOAD_FROM,
            text.as_ref().map(|text| text.as_bytes()),
        )
    }

    /// Writes the chain as it stands at one moment to a new file at `to`,
    /// whatever is being written meanwhile (Go: `tx.WriteTo(file)` inside
    /// one read transaction). A file already there is emptied first. Every
    /// key and value of the seven tables is copied, and the seven tables
    /// are in the copy even where they are empty. The copy is let go when
    /// this returns. Nothing of this chain is touched, and nothing of it
    /// is held longer than the one reading.
    pub fn snapshot_to(&self, to: &Path) -> Result<(), FileFault> {
        let reading = self.database.begin_read().map_err(fault)?;
        let from = Tables::for_reading(&reading).map_err(fault)?;
        // Go: `os.OpenFile(..., O_CREATE|O_TRUNC|O_WRONLY)`. A file of no
        // length is a new database to redb.
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(to)
            .map_err(fault)?;
        let copy = Database::create(to).map_err(fault)?;
        let writing = copy.begin_write().map_err(fault)?;
        {
            let mut into = Tables::writing(&writing)?;
            let pairs: [(&ReadTable, &mut WriteTable<'_>); 7] = [
                (&from.blocks, &mut into.blocks),
                (&from.meta, &mut into.meta),
                (&from.coins, &mut into.coins),
                (&from.spent, &mut into.spent),
                (&from.sweeps, &mut into.sweeps),
                (&from.vault, &mut into.vault),
                (&from.work, &mut into.work),
            ];
            for (source, target) in pairs {
                for entry in source.iter().map_err(fault)? {
                    let (key, value) = entry.map_err(fault)?;
                    target.insert(key.value(), value.value()).map_err(fault)?;
                }
            }
        }
        writing.commit().map_err(fault)?;
        drop(copy);
        Ok(())
    }

    /// What is kept under a name in one of the file's tables, exactly as it
    /// is written. For tools that look into a file, and for tests.
    pub fn raw(&self, table: Table, key: &[u8]) -> Result<Option<Vec<u8>>, FileFault> {
        let txn = self.database.begin_read().map_err(fault)?;
        let table = txn.open_table(table.definition()).map_err(fault)?;
        kept(&table, key).map_err(|Unreadable| fault("the table cannot be read"))
    }

    /// Every name in one of the file's tables, in order.
    pub fn raw_keys(&self, table: Table) -> Result<Vec<Vec<u8>>, FileFault> {
        let txn = self.database.begin_read().map_err(fault)?;
        let table = txn.open_table(table.definition()).map_err(fault)?;
        let mut keys = Vec::new();
        for entry in table.iter().map_err(fault)? {
            keys.push(entry.map_err(fault)?.0.value().to_vec());
        }
        Ok(keys)
    }

    /// Writes bytes under a name in one of the file's tables, or with
    /// nothing removes what is there, behind the rules' back. Nothing in a
    /// node calls this. It is how a test makes the damage a disk can do, and
    /// how a tool could mend a file by hand.
    pub fn raw_set(&self, table: Table, key: &[u8], value: Option<&[u8]>) -> Result<(), FileFault> {
        let _one_writer = self.one_writer();
        let txn = self.begin_write()?;
        {
            let mut table = txn.open_table(table.definition()).map_err(fault)?;
            match value {
                Some(value) => table.insert(key, value).map(|_| ()),
                None => table.remove(key).map(|_| ()),
            }
            .map_err(fault)?;
        }
        txn.commit().map_err(fault)
    }
}

/// Whether two blocks are the same in every part the program keeps, by
/// writing both as the file would hold them. An amount that is not written
/// as an amount is read as nought and written as nought, so it would not
/// show in that; every amount is asked for by itself first.
pub(crate) fn same_stored_block(a: &Block, b: &Block) -> bool {
    let amounts_sound = |block: &Block| {
        block.transactions.iter().all(|tx| {
            tx.fee.is_valid_fee() && tx.outputs.iter().all(|output| output.amount.is_valid_fee())
        })
    };
    amounts_sound(a) && amounts_sound(b) && a.to_json() == b.to_json()
}
