//! The check of a chain file.
//!
//! A copy of the chain is only worth keeping if it is whole. This opens a
//! chain file without changing it and checks that it is a whole chain of
//! this network:
//!
//! - it has blocks, and the height it records is its newest block;
//! - its first block is this network's (when asked);
//! - every block from the first to the newest is present, is what its
//!   identifier says, and names the block before it as its parent;
//! - the vault recorded after every block is what that block and the vault
//!   before it make it;
//! - every block has the record of its sweep, and its record of the coins it
//!   spent names the coins the block names. Whether a coin in those records
//!   is written as it was is not checked here;
//! - the coins it holds (with what sweeps have set aside on them for their
//!   owners), with the vault, are exactly what has been issued.
//!
//! It does not repeat the proof of work of every block: that takes hours on
//! a long chain, and this is a check that a copy is whole, not that a
//! stranger's chain is honest.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cvn_core::amount::{add_units, format_units};
use cvn_core::block::block_hash;
use cvn_core::network::Network;
use cvn_core::records::{
    Damage, Records, coins_held_against_issued, height_from_key, height_key, spent_coins_of,
    swept_coins,
};
use cvn_core::wire::{Block, decode_stored_block};
use redb::{ReadOnlyDatabase, ReadableDatabase, ReadableTable};

use crate::{HEIGHT, ReadTable, Tables, kept};

/// What the check found in a file that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReport {
    pub height: i64,
    pub tip_hash: String,
    pub tip_time: i64,
    /// What every coin gives when spent: its amount and whatever a sweep has
    /// set aside on it.
    pub coins_units: i64,
    /// The part of that which is set aside.
    pub set_aside_units: i64,
    pub vault_units: i64,
}

/// Why a file is not a whole chain of this network.
///
/// It is written as the Go program writes it. What is said of the file
/// itself comes straight after its name ("FILE is empty", "FILE cannot be
/// read: ...", "FILE is in use by a running node. ...", "FILE is not a chain
/// file, or is damaged: ..."); what is said of what the file holds comes
/// after a colon ("FILE: block #3 cannot be read").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckError {
    pub path: String,
    pub reason: String,
    /// Whether the reason is about the file itself and not about what it
    /// holds.
    pub of_the_file_itself: bool,
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let joined = if self.of_the_file_itself { " " } else { ": " };
        write!(out, "{}{joined}{}", self.path, self.reason)
    }
}

impl std::error::Error for CheckError {}

/// Works out what the vault holds after `block`, given what it held before,
/// by the same sum that stores a block: less its payout, plus what the
/// block's sweep found unclaimed, plus whatever the block could have paid
/// its miner and did not. It is an error unless the file records exactly
/// that for the block.
///
/// The fees and the reward's outputs are the block's own, which its
/// identifier covers. What the sweep found is read from the file's record of
/// the sweep, which no identifier covers: this holds the file's records to
/// each other and to its blocks, and is not a replay of every transfer.
fn vault_after_block_in_file(
    network: &Network,
    tables: &Tables<ReadTable>,
    block: &Block,
    vault_before: i64,
) -> Result<i64, String> {
    let height = block.height;
    let Some(reward) = block.transactions.first() else {
        return Err(format!("block #{height} has no reward"));
    };
    let mut claimed = 0i64;
    for output in reward.outputs.iter() {
        claimed = add_units(claimed, output.amount.units())
            .map_err(|_| format!("the reward of block #{height} cannot be added up"))?;
    }
    let mut fees = 0i64;
    for transfer in block.transactions.iter().skip(1) {
        fees = add_units(fees, transfer.fee.units())
            .map_err(|_| format!("the fees of block #{height} cannot be added up"))?;
    }
    let mut expired = 0i64;
    for record in swept_coins(network, tables, height)
        .map_err(|Damage(reason)| reason)?
        .iter()
    {
        expired = add_units(expired, record.before.held_units).map_err(|_| {
            format!("the record of the sweep of block #{height} cannot be added up")
        })?;
    }
    let account = network.account_for_block(height, fees, vault_before);
    // The difference wraps round, as the allowance itself does and as the
    // Go program's does. Only a damaged record of the vault on made-up
    // settings gets there; the sum below then refuses the block.
    let unclaimed = account.miner_allowance_units().wrapping_sub(claimed);
    if unclaimed < 0 {
        return Err(format!("block #{height} pays more than it is allowed"));
    }
    let want = add_units(account.vault_after_units, expired)
        .and_then(|sum| add_units(sum, unclaimed))
        .map_err(|_| format!("the vault after block #{height} cannot be added up"))?;
    let Some(recorded) = tables.vault_after(height, &block.hash) else {
        return Err(format!(
            "the vault's balance is missing for block #{height}"
        ));
    };
    if recorded != want {
        return Err(format!(
            "the vault's balance recorded after block #{height} is {} CVN, and the blocks make it {} CVN: the file has been altered or damaged",
            format_units(recorded),
            format_units(want)
        ));
    }
    Ok(want)
}

fn check_tables(
    network: &Network,
    tables: &Tables<ReadTable>,
    want_first_block: Option<&str>,
) -> Result<FileReport, String> {
    let raw_height = kept(&tables.meta, HEIGHT).ok().flatten();
    // It must be written exactly as a node writes it. A node does not start
    // on a height written any other way, and a file that passes here must be
    // one a node starts on.
    let Some(height) = raw_height.as_deref().and_then(height_from_key) else {
        return Err("the file does not say what its newest block is".to_string());
    };
    match tables.blocks.last() {
        Ok(Some((last, _))) => {
            if Some(last.value()) != raw_height.as_deref() {
                return Err(format!(
                    "the file says its newest block is #{height} but its last stored block is #{}",
                    String::from_utf8_lossy(last.value()).trim_start_matches('0')
                ));
            }
        }
        _ => return Err("the file holds no blocks".to_string()),
    }

    let mut previous: Option<Block> = None;
    let (mut issued, mut vault_before) = (0i64, 0i64);
    for at in 0..=height {
        let Some(raw) = kept(&tables.blocks, height_key(at).as_bytes())
            .ok()
            .flatten()
        else {
            return Err(format!("block #{at} is missing"));
        };
        let Some(block) = decode_stored_block(&raw)
            .ok()
            .filter(|block| block.height == at)
        else {
            return Err(format!("block #{at} cannot be read"));
        };
        match &previous {
            None => {
                if let Some(want) = want_first_block
                    && block.hash != want
                {
                    return Err(format!(
                        "the file's first block is {:.16}..., and this network's is {:.16}...: it belongs to another network or another start",
                        block.hash, want
                    ));
                }
                // The first block is held to its identifier like every
                // other. Whether it is this network's first block in every
                // part is for the full check, and for the node when it
                // starts.
                if block_hash(network, &block) != block.hash {
                    return Err("the file's first block is not what its identifier says: its contents have been altered or damaged".to_string());
                }
            }
            Some(previous) => {
                if block.prev_hash != previous.hash {
                    return Err(format!("block #{at} does not follow block #{}", at - 1));
                }
                if block_hash(network, &block) != block.hash {
                    return Err(format!(
                        "block #{at} is not what its identifier says: its contents have been altered or damaged"
                    ));
                }
                issued = issued.wrapping_add(network.block_reward_units(at));
                // The vault after this block is worked out from the block
                // and the vault before it, and must be what the file
                // records. A later block's allowance is taken from the vault
                // recorded here, so a figure that was altered would let a
                // node pay out coins that were never issued.
                vault_before = vault_after_block_in_file(network, tables, &block, vault_before)?;
                // The record of the coins the block spent must be there and
                // must name the coins the block names. A node with a copy
                // that lacks it could never take the block off again.
                spent_coins_of(tables, &block).map_err(|Damage(reason)| reason)?;
            }
        }
        previous = Some(block);
    }
    let Some(tip) = previous else {
        return Err("the file holds no blocks".to_string());
    };
    let coins = tables
        .every_coin()
        .map_err(|fault| fault.to_string())?
        .into_iter()
        .map(|(_, coin)| coin);
    let vault_after_newest = if height <= 0 {
        Some(0)
    } else {
        tables.vault_after(height, &tip.hash)
    };
    let held = coins_held_against_issued(coins, vault_after_newest, issued, height)
        .map_err(|Damage(reason)| reason)?;
    Ok(FileReport {
        height,
        tip_hash: tip.hash,
        tip_time: tip.timestamp,
        coins_units: held.coins_units,
        set_aside_units: held.set_aside_units,
        vault_units: held.vault_units,
    })
}

/// What is said of a chain file its node never closed, when the copy it is
/// read from cannot be made. The reason follows a colon.
pub const NOT_CLOSED_AND_NO_COPY: &str = "was not closed by the node that wrote it, so it is read from a copy, and the copy could not be made";

/// What comes after a chain file's name in the name of the copy it is read
/// from, before the number of the program that made the copy (and, where
/// the program reads the file more than once at a time, `-2`, `-3` and so
/// on after that).
pub const MENDED_COPY: &str = ".checking-";

/// A chain file opened to be read, which is not changed by it.
///
/// A file its node closed is read as it is. A file its node never closed is
/// read from a copy. A node is not stopped, it is ended (Ctrl+C, its window
/// closed, the power), and a redb file that was not closed cannot be read
/// until it has been walked from end to end and mended, which changes it. A
/// node does that when it starts. A check must change nothing, so it copies
/// the file beside it, mends the copy as a node would, reads the copy, and
/// removes it. What it finds is what a node started on the file would find.
/// The Go program's kind of file has no such state.
pub struct OpenedToRead {
    database: Opened,
    // After `database`: the copy is let go before it is removed.
    _copy: Option<MendedCopy>,
}

enum Opened {
    AsItIs(ReadOnlyDatabase),
    Mended(redb::Database),
}

/// The copy a file that was never closed is read from. It goes when this
/// does.
struct MendedCopy {
    path: PathBuf,
    /// What it is called in [`COPIES_IN_USE`].
    in_use_as: PathBuf,
}

impl Drop for MendedCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        // After the file is gone: the name is not free while it lies there.
        copies_in_use().remove(&self.in_use_as);
    }
}

/// The copies this program reads from now, each by the whole path of its
/// file. Two readings at once of one file must not take one name, and a
/// reading that clears away the copies left by a check that was ended must
/// not take one that is being read (part 3, F-03).
static COPIES_IN_USE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn copies_in_use() -> MutexGuard<'static, BTreeSet<PathBuf>> {
    COPIES_IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folder a chain file lies in and the name it has there, with the path
/// made whole so that one file is one path however it was written.
fn folder_and_name(path: &Path) -> (PathBuf, String) {
    let whole = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = whole
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = match whole.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
        _ => PathBuf::from("."),
    };
    (folder, name)
}

/// Clears away the copies of `path` left by a check that was ended before
/// it could remove its own (Ctrl+C, the power). A copy this program reads
/// from now is left.
fn clear_copies_left(path: &Path, in_use: &BTreeSet<PathBuf>) {
    let (folder, name) = folder_and_name(path);
    let stale_start = format!("{name}{MENDED_COPY}");
    for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        if old.file_name().to_string_lossy().starts_with(&stale_start)
            && !in_use.contains(&folder.join(old.file_name()))
        {
            let _ = std::fs::remove_file(old.path());
        }
    }
}

/// Clears away the copies of a chain file left by a check that was ended
/// before it could remove its own, for a node that is about to run on the
/// file. A copy this program reads from now is left.
///
/// A check does this for itself when it begins. A node did not, so a copy
/// as large as the chain lay beside the file until the file was next
/// checked (the second outside review, part 3, F-03, the part left then).
pub fn clear_copies_left_by_checks(path: &Path) {
    clear_copies_left(path, &copies_in_use());
}

/// Clears away the copies left of `path`, and gives the copy this reading
/// is to make: `<path>.checking-<process id>`, or with `-2`, `-3` and so on
/// after it while this program reads from the one before.
fn new_mended_copy(path: &Path) -> MendedCopy {
    let mut in_use = copies_in_use();
    clear_copies_left(path, &in_use);
    let (folder, name) = folder_and_name(path);
    let mut number = 1u64;
    loop {
        let mut suffix = format!("{MENDED_COPY}{}", std::process::id());
        if number > 1 {
            suffix.push_str(&format!("-{number}"));
        }
        let in_use_as = folder.join(format!("{name}{suffix}"));
        if in_use.insert(in_use_as.clone()) {
            return MendedCopy {
                path: crate::backup::beside(path, &suffix),
                in_use_as,
            };
        }
        number += 1;
    }
}

impl OpenedToRead {
    /// Begins a reading of the file as it was opened.
    pub fn begin_read(&self) -> Result<redb::ReadTransaction, redb::TransactionError> {
        match &self.database {
            Opened::AsItIs(database) => database.begin_read(),
            Opened::Mended(database) => database.begin_read(),
        }
    }

    /// Checks that the file is a whole chain of this network (see the top
    /// of this file).
    pub(crate) fn check(
        &self,
        path: &Path,
        network: &Network,
        want_first_block: Option<&str>,
    ) -> Result<FileReport, CheckError> {
        let path_text = path.display().to_string();
        let refused = |reason: String| CheckError {
            path: path_text.clone(),
            reason,
            of_the_file_itself: false,
        };
        let txn = self.begin_read().map_err(|error| CheckError {
            path: path_text.clone(),
            reason: format!("is not a chain file, or is damaged: {error}"),
            of_the_file_itself: true,
        })?;
        // All seven tables must be there. The Go program asks for three (the
        // blocks, the node's notes and the coins) and reads a missing one of
        // the others as an empty one, because a chain file from before a
        // table was added has to pass. There are no such files of this
        // kind: a node makes all seven when it opens a file, and a backup
        // holds all seven even where they are empty. So a file that lacks
        // one was altered by hand, and is refused here where the Go program
        // would go on.
        let Ok(tables) = Tables::for_reading(&txn) else {
            return Err(refused(
                "parts of the chain are missing from the file (blocks, records or coins). It is not a usable copy".to_string(),
            ));
        };
        check_tables(network, &tables, want_first_block).map_err(refused)
    }
}

/// How a kind of file, and the program that runs on it, are named in what
/// is said of a file that cannot be opened to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Called {
    /// "chain file", or "pool's record".
    pub file: &'static str,
    /// "node", or "pool".
    pub runner: &'static str,
}

/// A chain file, which a node runs on.
pub const CHAIN_FILE: Called = Called {
    file: "chain file",
    runner: "node",
};

/// Opens a chain file to be read (see [`OpenedToRead`]). What is wrong with
/// a file that cannot be opened is said of the file itself.
pub fn open_chain_file(path: impl AsRef<Path>) -> Result<OpenedToRead, CheckError> {
    open_file_to_read(path, CHAIN_FILE)
}

/// Opens a file of this program's kind to be read (see [`OpenedToRead`]):
/// a chain file, or a file kept the same way, such as a pool's record.
pub fn open_file_to_read(
    path: impl AsRef<Path>,
    called: Called,
) -> Result<OpenedToRead, CheckError> {
    let path = path.as_ref();
    let Called { file, runner } = called;
    let unusable = |reason: String| CheckError {
        path: path.display().to_string(),
        reason,
        of_the_file_itself: true,
    };
    match std::fs::metadata(path) {
        Err(error) => return Err(unusable(format!("cannot be read: {error}"))),
        Ok(found) if found.len() == 0 => return Err(unusable("is empty".to_string())),
        Ok(_) => {}
    }
    let damaged =
        |error: redb::DatabaseError| unusable(format!("is not a {file}, or is damaged: {error}"));
    match ReadOnlyDatabase::open(path) {
        Ok(database) => {
            // A copy left by a check that was ended while the file was not
            // closed is cleared away here too. A node has closed the file
            // since, and no check of it would come by the other way again.
            clear_copies_left(path, &copies_in_use());
            Ok(OpenedToRead {
                database: Opened::AsItIs(database),
                _copy: None,
            })
        }
        Err(redb::DatabaseError::DatabaseAlreadyOpen) => Err(unusable(format!(
            "is in use by a running {runner}. Stop the {runner} first"
        ))),
        // Nobody holds the file, and its node never closed it.
        Err(redb::DatabaseError::RepairAborted) => {
            // Copies left by a check that was cut off are cleared away.
            let copy = new_mended_copy(path);
            crate::backup::copy_file(path, &copy.path).map_err(|error| {
                let said = NOT_CLOSED_AND_NO_COPY.replace("the node", &format!("the {runner}"));
                unusable(format!("{said}: {error}"))
            })?;
            let database = redb::Database::open(&copy.path).map_err(damaged)?;
            Ok(OpenedToRead {
                database: Opened::Mended(database),
                _copy: Some(copy),
            })
        }
        Err(other) => Err(damaged(other)),
    }
}

/// Checks that a chain file is a whole chain of this network (see the top of
/// this file). `want_first_block`, when given, is the identifier its first
/// block must bear. The file is not changed.
pub fn check_chain_file(
    path: impl AsRef<Path>,
    network: &Network,
    want_first_block: Option<&str>,
) -> Result<FileReport, CheckError> {
    open_chain_file(path.as_ref())?.check(path.as_ref(), network, want_first_block)
}
