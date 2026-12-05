//! A full check of a chain file (Go: `backup_replay.go`).
//!
//! [`crate::check::check_chain_file`] holds a chain file's records to each other: the
//! blocks follow one another, the vault after every block is what that block
//! makes it, and the coins add up. It does not work the coins out again, so a
//! file in which one address's coins were moved to another, with the totals
//! left alone, passes it.
//!
//! [`replay_chain_file`] does the whole job. It starts an empty chain beside
//! the node's own, gives it the file's blocks one by one through the same
//! two steps that take a block from another node (judging it in full, then
//! storing it: every rule, every signature, every proof of work), and then
//! compares what those blocks made with what the file holds: every coin, the
//! vault after every block, the records that put a block's spending and its
//! sweep back when the block is removed, and the total work recorded for
//! every block.
//!
//! There is no second copy of the rules here. The price is time: the proof of
//! work of every block is repeated, which is minutes on a short chain and
//! hours on a long one. So it is done when a backup is put back, and by hand
//! with `--check-backup-fully`; the copy a node makes each day gets the quick
//! check only.
//!
//! The first block is not replayed, since the scratch chain starts from this
//! network's own: the file's first block must be that block in every part.
//!
//! What it does not compare: a vault figure or a total of work recorded for a
//! block that is not on the chain, the note of which one-time repairs a node
//! has done, and the exact bytes of a record where the record means the same.
//! A node reads a vault figure and a total of work only for the block they
//! name. One reader goes by less: the newest block's identifier is taken from
//! the record of total work at that height, and the record is not asked which
//! block it names. In a file a node wrote, the record at a height on the chain
//! always names the block there. In an altered file it can name another, and
//! after a rollback to exactly that height the miner and the relay would be
//! given a wrong identifier until the next block is stored. Nothing is stored
//! or refused on the strength of it.
//!
//! One thing it does not compare although a node does rely on it: the note
//! that the node's download has not yet been vouched for by a node that is not
//! a seed. While that note stands, the limit on deep changes of chain does not
//! hold for the blocks above it. A backup made while a node was catching up
//! rightly carries it, and a file can be made to carry it when it should not.
//! It is left as it is on purpose: with the note a node is as open as one that
//! has just joined, which is the safe side.
//!
//! Where the Go program differs, in what this does:
//!
//! - Go refuses to run while a chain is open in the same program, because
//!   its chain is one set of global settings. There is no such thing here:
//!   the scratch chain is a value of its own, so that refusal has no
//!   meaning and is not made.
//! - Go sets "catching up" so that blocks stored by the check are not passed
//!   on to the network. A [`StoredChain`] passes nothing on by itself, so
//!   nothing is needed.
//! - A fault inside the check comes back as an answer, as in Go, but Go's
//!   carries the stack of where it happened and this does not.
//! - The file being checked must not be one of the scratch files the check
//!   clears away. Go asks the file system whether two names are one file
//!   (`os.SameFile`); here the two names are made whole and compared, so a
//!   second hard link to the same file is not told apart.

use std::borrow::Cow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use cvn_core::chain::Verdict;
use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_core::records::{Records, height_key, spent_coins, swept_coins, work_text_from_json};
use cvn_core::wire::{Block, decode_stored_block};
use redb::ReadableTable;

use crate::check::{FileReport, OpenedToRead, open_chain_file};
use crate::{ReadTable, StoredChain, Tables, kept, same_stored_block};

/// How often a long replay says how far it has got, in seconds.
pub const REPLAY_PROGRESS_EVERY: i64 = 30;

/// A number as Go's `big.Int.SetString(text, 10)` reads it, in a form two of
/// them can be compared in: whether it is below nought, and its digits
/// without the noughts in front.
type BigNumber = (bool, String);

fn go_big_number(text: &str) -> Option<BigNumber> {
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'+') => (false, &text[1..]),
        Some(b'-') => (true, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some((false, "0".to_string()));
    }
    Some((negative, digits.to_string()))
}

/// The total work recorded through a block, if there is a record, it was
/// written for the block with this identifier, and its total is a number
/// (Go: `readChainWork`).
fn recorded_work(tables: &Tables<ReadTable>, height: i64, block_hash: &str) -> Option<BigNumber> {
    let raw = kept(&tables.work, height_key(height).as_bytes())
        .ok()
        .flatten()?;
    go_big_number(&work_text_from_json(&raw, block_hash)?)
}

/// A name in a table as Go's `%q` writes a byte string.
fn go_quoted(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    let mut rest = bytes;
    while !rest.is_empty() {
        let (text, bad) = match std::str::from_utf8(rest) {
            Ok(text) => (text, 0),
            Err(error) => (
                std::str::from_utf8(&rest[..error.valid_up_to()]).unwrap_or(""),
                error
                    .error_len()
                    .unwrap_or(rest.len() - error.valid_up_to()),
            ),
        };
        for letter in text.chars() {
            match letter {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\u{7}' => out.push_str("\\a"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                '\u{b}' => out.push_str("\\v"),
                letter if (letter as u32) < 0x80 && letter.is_control() => {
                    out.push_str(&format!("\\x{:02x}", letter as u32));
                }
                letter if letter.is_control() => {
                    out.push_str(&format!("\\u{:04x}", letter as u32));
                }
                letter => out.push(letter),
            }
        }
        let used = text.len();
        for byte in &rest[used..used + bad] {
            out.push_str(&format!("\\x{byte:02x}"));
        }
        rest = &rest[used + bad..];
    }
    out.push('"');
    out
}

/// The proofs of work of blocks that are about to be judged, worked out on
/// several cores and kept for the judging.
///
/// Every block's proof of work is one RandomX hash, and the hashes do not
/// depend on each other. A node catching up works out the proofs of a few
/// blocks together before it judges them one after another (`proofs.rs` of
/// `cvn-node`), and the full check may do the same. Nothing about how a
/// block is judged changes: what is handed over here is only asked to have
/// answers ready, and a block is judged in full, by the same rules, whether
/// its answer was ready or not. The Go program's full check works every
/// proof out on one core, which its RandomX makes quick enough.
pub trait ProofsAhead {
    /// How many blocks have their proofs worked out together. Fewer than
    /// two means none are worked out ahead.
    fn at_once(&self, network: &Network) -> usize;

    /// Works out and keeps the proofs of `blocks`, which are the next
    /// blocks of the file, by `chain` as it stands. `now` is the clock, in
    /// seconds since 1970.
    fn work_out_ahead(&self, chain: &StoredChain, blocks: &[Block], now: i64);
}

/// Works the chain in a file out again from its blocks and holds the file to
/// the result. The report is the one [`crate::check::check_chain_file`] gives.
///
/// `chain_file` is this network's own chain file: the scratch chain is made
/// beside it, as `<chain file>.fullcheck-<process id>`, and scratch chains
/// left by a check that was cut off (`<chain file>.fullcheck-*`) are cleared
/// away first. `now` gives the time in seconds since 1970: every block is
/// judged by it, and a line saying how far the check has got is given to
/// `say` every [`REPLAY_PROGRESS_EVERY`] seconds of it.
#[allow(clippy::too_many_arguments)]
pub fn replay_chain_file(
    path: &Path,
    chain_file: &Path,
    network: &Network,
    want_first_block: Option<&str>,
    engine: &dyn RandomX,
    ahead: Option<&dyn ProofsAhead>,
    now: &dyn Fn() -> i64,
    say: &mut dyn FnMut(&str),
) -> Result<FileReport, String> {
    let shown = path.display().to_string();
    // Opened once, for the quick check and for the reading of every block
    // after it. A file its node never closed is read from a mended copy,
    // which is made once and goes when this ends (`OpenedToRead`).
    let source = open_chain_file(path).map_err(|error| error.to_string())?;
    let report = source
        .check(path, network, want_first_block)
        .map_err(|error| error.to_string())?;
    if want_first_block.is_none() {
        return Err(format!(
            "{shown}: this network's first block is not known on this machine yet, so the file cannot be worked out again from its blocks. Start the node once so that it learns the first block, stop it, and try again"
        ));
    }

    // Scratch chains left by a check that was cut off are cleared away. One
    // that cannot be removed must not be built upon: its old blocks would
    // make a good file look bad.
    let name = chain_file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let scratch = {
        let mut scratch = chain_file.as_os_str().to_owned();
        scratch.push(format!(".fullcheck-{}", std::process::id()));
        PathBuf::from(scratch)
    };
    let folder = match chain_file.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let stale_start = format!("{name}.fullcheck-");
    let mut stale: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(&stale_start)
                })
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    stale.sort();
    // The file to be checked must not be one of them: it would be cleared
    // away before it was read. Told by the file itself and not by how its
    // name is written.
    let given = std::fs::metadata(path)
        .and_then(|_| std::fs::canonicalize(path))
        .map_err(|error| format!("{shown} cannot be read: {error}"))?;
    for old in &stale {
        if std::fs::metadata(old).is_ok()
            && std::fs::canonicalize(old).is_ok_and(|old| old == given)
        {
            return Err(format!(
                "{shown} has the kind of name the full check gives its own working file and clears away when it starts. Nothing was done to it. Give it another name and try again"
            ));
        }
    }
    for old in &stale {
        let _ = std::fs::remove_file(old);
    }
    if std::fs::metadata(&scratch).is_ok() {
        return Err(format!(
            "{shown}: the full check could not be run: {} is in the way and cannot be removed",
            scratch.display()
        ));
    }

    // A fault while the check runs is reported, and never thrown: the caller
    // must be told the file did not pass.
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        replay_on(
            path, &source, &scratch, network, engine, ahead, now, say, &report,
        )
    }));
    let result = match outcome {
        Ok(result) => result,
        Err(fault) => {
            let what = fault
                .downcast_ref::<&str>()
                .map(|text| text.to_string())
                .or_else(|| fault.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a fault".to_string());
            Err(format!("{shown}: the full check could not be run: {what}"))
        }
    };
    // The chain and the file are let go by now, so the scratch file can go.
    if let Err(error) = std::fs::remove_file(&scratch)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        say(&format!(
            "   The check's scratch file {} could not be removed ({error}). It is safe to delete.",
            scratch.display()
        ));
    }
    result.map(|()| report)
}

/// The work of the check, with the scratch chain made here and let go when
/// this ends, however it ends.
#[allow(clippy::too_many_arguments)]
fn replay_on(
    path: &Path,
    source: &OpenedToRead,
    scratch: &Path,
    network: &Network,
    engine: &dyn RandomX,
    ahead: Option<&dyn ProofsAhead>,
    now: &dyn Fn() -> i64,
    say: &mut dyn FnMut(&str),
    report: &FileReport,
) -> Result<(), String> {
    let shown = path.display().to_string();
    let scratch_chain = StoredChain::open(scratch, network.clone())
        .map_err(|error| format!("{shown}: the full check could not be run: {error}"))?;
    let reading = source
        .begin_read()
        .map_err(|error| format!("{shown} cannot be opened: {error}"))?;
    let theirs = Tables::for_reading(&reading)
        .map_err(|error| format!("{shown} cannot be opened: {error}"))?;

    let mut hashes = vec![String::new(); report.height as usize + 1];
    hashes[0] = scratch_chain.tip().unwrap_or_default().hash;
    let mut last_said = now();
    let read = |height: i64| {
        kept(&theirs.blocks, height_key(height).as_bytes())
            .ok()
            .flatten()
            .and_then(|raw| decode_stored_block(&raw).ok())
    };
    // The proofs of the next few blocks are worked out together, on several
    // cores, before those blocks are judged one after another (see
    // [`ProofsAhead`]). `ahead_through` is the last block that was handed
    // over.
    let at_once = ahead.map_or(0, |ahead| ahead.at_once(network));
    let mut ahead_through = 0;
    for height in 1..=report.height {
        if let Some(ahead) = ahead
            && at_once >= 2
            && height > ahead_through
        {
            ahead_through = height.saturating_add(at_once as i64 - 1).min(report.height);
            let next: Vec<Block> = (height..=ahead_through).map_while(read).collect();
            ahead.work_out_ahead(&scratch_chain, &next, now());
        }
        let block =
            read(height).ok_or_else(|| format!("{shown}: block #{height} cannot be read"))?;
        if block.height != height || !place_replayed_block(&scratch_chain, &block, now(), engine) {
            return Err(format!(
                "{shown}: block #{height} is not a block this network's rules allow on top of the blocks before it. The file is not a chain a node could have built"
            ));
        }
        hashes[height as usize] = block.hash.clone();
        if now().saturating_sub(last_said) >= REPLAY_PROGRESS_EVERY {
            last_said = now();
            say(&format!(
                "   ...block #{height} of #{} checked.",
                report.height
            ));
        }
    }
    let ours = scratch_chain
        .reading()
        .map_err(|error| format!("{shown}: {error}"))?;
    compare_file_with_its_blocks(network, &theirs, &ours, &hashes)
        .map_err(|error| format!("{shown}: {error}"))
}

/// Places one block of the file on the scratch chain as a block from another
/// node is placed: on top of the newest block and nowhere else, judged in
/// full, then stored. Nothing is passed on by the store, so Go's setting of
/// "catching up" has no work here.
fn place_replayed_block(
    chain: &StoredChain,
    block: &Block,
    now: i64,
    engine: &dyn RandomX,
) -> bool {
    let tip = chain.tip().unwrap_or_default();
    block.height == tip.height + 1
        && block.prev_hash == tip.hash
        && chain.judge(block, now, engine) == Verdict::Sound
        && chain.store(block.clone(), engine).is_ok()
        && chain.tip().unwrap_or_default().hash == block.hash
}

/// Holds what a chain file records to what its blocks made in the scratch
/// chain: the coins, and for every block the vault after it, the total work
/// through it, the coins it spent and the coins its sweep touched.
/// `hashes[h]` is the identifier of block `h`.
fn compare_file_with_its_blocks(
    network: &Network,
    theirs: &Tables<ReadTable>,
    ours: &Tables<ReadTable>,
    hashes: &[String],
) -> Result<(), String> {
    const ALTERED: &str = "The file has been altered or damaged";
    // The first block is not replayed. The file's must be this network's
    // first block in every part, not in its identifier alone: the second
    // block is judged against it.
    let first_of = |tables: &Tables<ReadTable>| tables.block(0).ok().flatten().map(Cow::into_owned);
    match (first_of(theirs), first_of(ours)) {
        (Some(theirs), Some(ours)) if same_stored_block(&theirs, &ours) => {}
        _ => {
            return Err(format!(
                "the file's first block is not this network's first block in every part. {ALTERED}"
            ));
        }
    }
    let mut in_file = 0usize;
    for entry in theirs.coins.iter().map_err(|error| error.to_string())? {
        let (key, raw) = entry.map_err(|error| error.to_string())?;
        in_file += 1;
        let name = String::from_utf8_lossy(key.value()).into_owned();
        let Some(our_raw) = ours
            .coins
            .get(key.value())
            .map_err(|error| error.to_string())?
        else {
            return Err(format!(
                "the file holds a coin, {name}, that its blocks never made or have already spent. It has been altered or damaged"
            ));
        };
        let recorded = cvn_core::records::coin_from_json(raw.value());
        let made = cvn_core::records::coin_from_json(our_raw.value());
        if !matches!((&recorded, &made), (Ok(recorded), Ok(made)) if recorded == made) {
            return Err(format!(
                "the coin {name} is not recorded as its blocks make it (its owner, its amount, its date or what is set aside on it). The file has been altered or damaged"
            ));
        }
    }
    let made = ours
        .coins
        .iter()
        .map_err(|error| error.to_string())?
        .count();
    if made != in_file {
        return Err(format!(
            "the file holds {in_file} coins and its blocks make {made}: coins are missing from it. It has been altered or damaged"
        ));
    }

    for (height, hash) in (0i64..).zip(hashes) {
        // The total work a node records for a block is what it goes by when
        // it chooses between two chains. A figure that is missing is worked
        // out again from the blocks; one that is there must be the right
        // one.
        if let Some(recorded) = recorded_work(theirs, height, hash)
            && recorded_work(ours, height, hash) != Some(recorded)
        {
            return Err(format!(
                "the total work recorded through block #{height} is not what the blocks make it. {ALTERED}"
            ));
        }
        if height == 0 {
            continue;
        }
        let (their_vault, our_vault) = (
            theirs.vault_after(height, hash),
            ours.vault_after(height, hash),
        );
        if their_vault.is_none() || our_vault.is_none() || their_vault != our_vault {
            return Err(format!(
                "the vault's balance recorded after block #{height} is not what the blocks make it. {ALTERED}"
            ));
        }
        // No records and an empty list are the same thing.
        let (their_spent, our_spent) = (spent_coins(theirs, height), spent_coins(ours, height));
        match (&their_spent, &our_spent) {
            (Ok(theirs), Ok(ours)) if theirs == ours => {}
            _ => {
                return Err(format!(
                    "the record of the coins block #{height} spent is not what the block makes it. {ALTERED}"
                ));
            }
        }
        let (their_swept, our_swept) = (
            swept_coins(network, theirs, height),
            swept_coins(network, ours, height),
        );
        match (&their_swept, &our_swept) {
            (Ok(theirs), Ok(ours)) if theirs == ours => {}
            _ => {
                return Err(format!(
                    "the record of the sweep of block #{height} is not what the block makes it. {ALTERED}"
                ));
            }
        }
    }

    // A record of spending or of a sweep is read by its height alone, so one
    // that belongs to no block of the chain (above the newest block, or
    // under a name that is no height) is not let through. A node removes
    // these records with the block they belong to.
    for (their_table, our_table, called) in [
        (&theirs.spent, &ours.spent, "a record of spent coins"),
        (&theirs.sweeps, &ours.sweeps, "a record of a sweep"),
    ] {
        for entry in their_table.iter().map_err(|error| error.to_string())? {
            let (key, _) = entry.map_err(|error| error.to_string())?;
            let ours_has_it = our_table
                .get(key.value())
                .map_err(|error| error.to_string())?
                .is_some();
            if !ours_has_it {
                return Err(format!(
                    "the file holds {called}, under {}, that none of its blocks makes. It has been altered or damaged",
                    go_quoted(key.value())
                ));
            }
        }
    }
    Ok(())
}
