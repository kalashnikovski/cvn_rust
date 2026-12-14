//! Translated from backup_test.go: making a backup of the chain while the
//! node runs, keeping the newest ones, and putting one back. The quick check
//! of a file is in `file_check.rs`, and the full check in `full_check.rs`.
//!
//! The Go tests open a chain in the one program and write the backup of it.
//! A test node here is a chain in a file, with a second copy in memory
//! beside it that does the mining (see `node.rs`).
//!
//! A backup is not a copy of a file: it is the file as the database library
//! gives it at one moment, and every test of this file holds that to the
//! check of a file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use cvn_store::backup::{
    BACKUP_FOLDER, backup_directory, backup_is_due, backup_name_prefix, chain_file_is_held,
    copy_file, file_sha256, list_backups, restore_backup, utc_stamp, write_backup,
};
use cvn_store::check::{
    FileReport, MENDED_COPY, NOT_CLOSED_AND_NO_COPY, check_chain_file, open_chain_file,
};
use cvn_store::{StoredChain, Table};

use crate::common::{NoRandomX, cvn, generate_key_pair, start_test_chain, test_address};
use crate::file_check::{BLOCKS, COINS, META, SPENT, SWEEPS, VAULT, WORK, build_chain_for_backup};
use crate::node::TestNode;
use redb::{ReadableDatabase, ReadableTable};

/// The time the tests write in a backup's name, and the clock they judge
/// blocks by: the time a test chain takes as "now", 24 January 2065, 05:20:00.
pub(crate) const MADE_AT: i64 = crate::common::NOW;

/// A backup of the node's chain, made while it runs (Go: `writeBackup`).
pub(crate) fn backup_of(
    node: &TestNode,
    directory: &Path,
    keep: usize,
) -> Result<(PathBuf, FileReport), String> {
    write_backup(node.node(), &node.path, directory, keep, MADE_AT)
}

/// A file's size and SHA-256 (Go: `fileDigest`).
pub(crate) fn file_digest(path: &Path) -> (u64, String) {
    let size = std::fs::metadata(path).expect("the file is there").len();
    (size, file_sha256(path).expect("the file can be read"))
}

/// Puts a file's time of last change at `at`.
pub(crate) fn change_time_of(path: &Path, at: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("the file can be opened")
        .set_modified(at)
        .expect("the time can be set");
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .expect("the folder can be read")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// Go: `TestABackupIsAWholeCheckedChain`. In October 2026 the servers lost
/// their chains and none of the backups could be used: they were copies of a
/// file taken while it was being written, and opened with parts missing. A
/// backup is now a snapshot taken through the database and checked before
/// it is kept.
#[test]
fn a_backup_is_a_whole_checked_chain() {
    let node = build_chain_for_backup();
    let tip = node.tip();
    let folder = tempfile::tempdir().expect("a folder");
    let directory = folder.path().join("backups");

    let (path, report) = backup_of(&node, &directory, 7)
        .unwrap_or_else(|error| panic!("the backup failed: {error}"));
    assert!(
        report.height == tip.height && report.tip_hash == tip.hash,
        "the backup is of block #{}, and the chain is at #{}",
        report.height,
        tip.height
    );
    // The 1 CVN a miner left unclaimed went in; the block after paid a sliver out.
    assert!(
        report.vault_units > cvn("0.99") && report.vault_units < cvn("1"),
        "the backup's vault holds {} units, want a little under 1 CVN",
        report.vault_units
    );
    assert_eq!(
        report.coins_units + report.vault_units,
        7 * cvn("50"),
        "what the backup holds in all"
    );
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.contains("chain_block00000007_"),
        "the backup is called {name}"
    );
    assert_eq!(name, "chain_block00000007_20650124-052000.db");
    // The file checks by hand too, and no half-written file is left behind.
    let network = node.network();
    check_chain_file(&path, network, Some(&network.genesis_block().hash))
        .unwrap_or_else(|error| panic!("the kept backup does not pass its own check: {error}"));
    assert_eq!(
        names_in(&directory),
        vec![name],
        "the backup folder holds more than the one backup"
    );
    // A backup of another network's chain, or another start, is refused.
    let other = check_chain_file(&path, network, Some(&"ab".repeat(32)))
        .expect_err("a chain with a different first block passed");
    assert!(
        other.reason.contains("another network"),
        "a chain with a different first block gave: {other}"
    );
    // The node went on as it was while the backup was made.
    assert_eq!(node.tip().hash, tip.hash);
}

/// Go: `TestRestoringABackup`.
#[test]
fn restoring_a_backup() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, saved) = backup_of(&node, folder.path(), 7).expect("a backup");
    // The chain goes on after the backup.
    let timestamp = node.tip().timestamp + 45;
    node.extend_test_chain(timestamp, &test_address("later"), &[]);
    let chain_file = node.path.clone();
    let now = || node.shadow.now;
    let called = chain_file.display().to_string();

    // With the node running, nothing is touched.
    let refused = restore_backup(
        &backup,
        &chain_file,
        &called,
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &now,
        &mut |_| {},
    )
    .expect_err("restoring over a running node");
    assert!(
        refused.contains("Stop it first"),
        "restoring over a running node gave: {refused}"
    );
    assert_eq!(
        node.tip().height,
        saved.height + 1,
        "the running chain was disturbed by a refused restore"
    );

    // Stopped: a damaged backup is refused and the chain file is left alone.
    node.stop();
    let before = std::fs::metadata(&chain_file)
        .expect("the chain file")
        .len();
    let rubbish = folder.path().join("rubbish.db");
    std::fs::write(&rubbish, "x".repeat(9000)).expect("a file of rubbish");
    assert!(
        restore_backup(
            &rubbish,
            &chain_file,
            &called,
            &network,
            Some(&genesis),
            &NoRandomX,
            None,
            &|| MADE_AT,
            &mut |_| {},
        )
        .is_err(),
        "a file that is not a chain was restored"
    );
    assert_eq!(
        std::fs::metadata(&chain_file)
            .expect("the chain file")
            .len(),
        before,
        "a refused restore changed the chain file"
    );

    // A good backup goes in, and the file it replaced is kept.
    let (report, kept) = restore_backup(
        &backup,
        &chain_file,
        &called,
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    )
    .unwrap_or_else(|error| panic!("restoring a good backup: {error}"));
    let kept = kept.unwrap_or_default();
    assert!(
        report.height == saved.height && !kept.is_empty(),
        "restored to block #{} (kept: {kept:?}), want #{} and the old file kept",
        report.height,
        saved.height
    );
    assert_eq!(kept, format!("{called}.replaced-{}", utc_stamp(MADE_AT)));
    match check_chain_file(&kept, &network, Some(&genesis)) {
        Ok(old) if old.height == saved.height + 1 => {}
        other => panic!("the file set aside is not the chain as it was: {other:?}"),
    }

    // The node opens the restored chain and carries on from it.
    node.start_again()
        .expect("the node starts on the restored chain");
    let tip = node.tip();
    assert!(
        tip.height == saved.height && tip.hash == saved.tip_hash,
        "after the restore the node is at block #{}, want #{}",
        tip.height,
        saved.height
    );
    assert_eq!(
        node.node().vault_units(),
        saved.vault_units,
        "the vault did not come back with the chain"
    );
    // The copy in memory goes back to where the file is, and mines on.
    node.shadow.roll_back_to(saved.height);
    node.extend_test_chain(tip.timestamp + 45, &test_address("after"), &[]);
    assert_eq!(
        node.tip().height,
        saved.height + 1,
        "the restored chain would not take a new block"
    );
}

/// Go: `TestOneBackupADayAndTheNewestKept`.
#[test]
fn one_backup_a_day_and_the_newest_kept() {
    let mut node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let directory = folder.path();
    let chain_file = node.path.clone();
    let day = Duration::from_secs(24 * 3600);
    let now = SystemTime::now();
    assert!(
        backup_is_due(directory, &chain_file, day, now),
        "with no backup yet, none was due"
    );
    let mut made = Vec::new();
    for i in 0..5u32 {
        let (path, _) = backup_of(&node, directory, 3).expect("a backup");
        // Each a day older than the next, oldest first.
        change_time_of(&path, now - day * (5 - i));
        made.push(path);
        let timestamp = node.tip().timestamp + 45;
        node.extend_test_chain(timestamp, &test_address("m"), &[]);
    }
    let kept = list_backups(directory, &chain_file);
    assert!(
        kept.len() == 3 && kept[0] == made[4] && kept[2] == made[2],
        "kept {} backups, newest {:?}; want the newest three",
        kept.len(),
        kept.first().map(|path| path.file_name())
    );
    // The newest is a day old: one is due. Just made: none is.
    assert!(
        backup_is_due(directory, &chain_file, day, now),
        "a day after the last backup, none was due"
    );
    let fresh = SystemTime::now();
    change_time_of(&kept[0], fresh);
    assert!(
        !backup_is_due(
            directory,
            &chain_file,
            day,
            fresh + Duration::from_secs(3600)
        ),
        "an hour after a backup, another was due: a node restarted often would fill the disk"
    );
    // Another network's backups in the same folder are not counted or removed.
    let other = directory.join("cvn_testnet_block00000009_20260101-000000.db");
    std::fs::write(&other, "x").expect("a file of another network");
    assert_eq!(
        list_backups(directory, &chain_file).len(),
        3,
        "another network's backup was counted as this one's"
    );
    assert!(other.exists(), "another network's backup was removed");
}

/// The names of the files and the folder (Go: `backupNamePrefix` and
/// `backupDirectory`, and what `listBackups` passes over).
#[test]
fn a_backup_is_named_after_the_chain_file_and_listed_newest_first() {
    let file = Path::new("somewhere").join("cvn_devnet.db");
    assert_eq!(backup_name_prefix(&file), "cvn_devnet_block");
    assert_eq!(
        backup_directory(&file),
        Path::new("somewhere").join("backups")
    );
    assert_eq!(BACKUP_FOLDER, "backups");
    // A file name that does not end in .db keeps what it ends with.
    assert_eq!(
        backup_name_prefix(Path::new("chain.redb")),
        "chain.redb_block"
    );
    // No folder at all: the backups folder is beside the program.
    assert_eq!(backup_directory(Path::new("cvn.db")), Path::new("backups"));

    let folder = tempfile::tempdir().expect("a folder");
    let directory = folder.path();
    let chain_file = Path::new("cvn_devnet.db");
    let new = directory.join("cvn_devnet_block00000009_20260102-000000.db");
    let old = directory.join("cvn_devnet_block00000003_20260101-000000.db");
    let middle = directory.join("cvn_devnet_block00000005_20260101-120000.db");
    for path in [&new, &old, &middle] {
        std::fs::write(path, "x").expect("a file");
    }
    let now = SystemTime::now();
    let hour = Duration::from_secs(3600);
    change_time_of(&old, now - hour * 30);
    change_time_of(&middle, now - hour * 20);
    change_time_of(&new, now - hour * 2);
    // What is passed over: a folder with a backup's name, a file without
    // the prefix, a file without the ending, and the file being written.
    std::fs::create_dir(directory.join("cvn_devnet_block00000011_20260103-000000.db"))
        .expect("a folder");
    std::fs::write(
        directory.join("cvn_testnet_block00000001_20260101-000000.db"),
        "x",
    )
    .expect("a file");
    std::fs::write(
        directory.join("cvn_devnet_block00000001_20260101-000000.bak"),
        "x",
    )
    .expect("a file");
    std::fs::write(directory.join("cvn_devnet_block.writing"), "x").expect("a file");
    assert_eq!(
        list_backups(directory, chain_file),
        vec![new.clone(), middle, old]
    );
    // A folder that cannot be read gives none.
    assert!(list_backups(&directory.join("not there"), chain_file).is_empty());
    // Due: the newest is two hours old.
    assert!(!backup_is_due(directory, chain_file, hour * 3, now));
    assert!(backup_is_due(directory, chain_file, hour * 2, now));
    assert!(backup_is_due(directory, chain_file, hour, now));
    // A file dated after now is not older than anything.
    assert!(!backup_is_due(
        directory,
        chain_file,
        Duration::ZERO,
        now - hour * 3
    ));
}

/// The name a backup is given for a height and a moment (Go:
/// `fmt.Sprintf("%s%08d_%s.db", ...)` and `Format("20060102-150405")`).
#[test]
fn a_backup_is_named_with_its_height_and_the_utc_time() {
    assert_eq!(utc_stamp(0), "19700101-000000");
    assert_eq!(utc_stamp(MADE_AT), "20650124-052000");
    assert_eq!(utc_stamp(1_700_000_000), "20231114-221320");
    // The last second of a leap year, and the first of the next.
    assert_eq!(utc_stamp(1_483_228_799), "20161231-235959");
    assert_eq!(utc_stamp(1_483_228_800), "20170101-000000");
    assert_eq!(utc_stamp(951_782_400), "20000229-000000");
    assert_eq!(utc_stamp(4_102_444_800), "21000101-000000");
}

/// A snapshot taken while blocks are being stored on another thread passes
/// its check, and every one holds a whole chain: the file as it stood at one
/// moment, never part of one state and part of another. Copying the file
/// would not do this.
#[test]
fn a_snapshot_taken_while_blocks_are_being_stored_is_a_whole_chain() {
    let mut miner = start_test_chain("devnet");
    let owner = generate_key_pair();
    let mut timestamp = miner.network().genesis_timestamp + 100;
    let mut blocks = Vec::new();
    for _ in 0..40 {
        timestamp += 45;
        blocks.push(miner.extend_test_chain(timestamp, &owner.address, &[]));
    }
    let network = miner.network().clone();
    let first = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let chain = Arc::new(
        StoredChain::open(folder.path().join("chain.db"), network.clone()).expect("a new file"),
    );
    let storing = {
        let chain = Arc::clone(&chain);
        std::thread::spawn(move || {
            for block in blocks {
                chain.store(block, &NoRandomX).expect("a block is stored");
            }
        })
    };
    let mut heights = Vec::new();
    let mut count = 0;
    while !storing.is_finished() || count < 3 {
        let copy = folder.path().join(format!("snapshot-{count}.db"));
        chain.snapshot_to(&copy).expect("a snapshot");
        let report = check_chain_file(&copy, &network, Some(&first))
            .unwrap_or_else(|error| panic!("snapshot {count} does not pass its check: {error}"));
        heights.push(report.height);
        count += 1;
        assert!(count < 5000, "the storing never ends");
    }
    storing.join().expect("the storing thread");
    // Heights only grow, and every snapshot is a chain up to its height.
    assert!(
        heights.windows(2).all(|pair| pair[0] <= pair[1]),
        "the snapshots went back: {heights:?}"
    );
    // One more, when everything is stored: it holds the whole chain.
    let last = folder.path().join("last.db");
    chain.snapshot_to(&last).expect("a last snapshot");
    let report = check_chain_file(&last, &network, Some(&first)).expect("the last one passes");
    assert_eq!(report.height, 40);
    assert_eq!(report.tip_hash, chain.tip().expect("a tip").hash);
    // The chain it was taken from is as it was.
    assert_eq!(chain.height(), 40);
}

/// A snapshot has the seven tables of a chain file, and every record of
/// them as it was written, and it truncates what is at the place it is
/// written to.
#[test]
fn a_snapshot_holds_every_table_and_every_record_of_the_chain() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let copy = folder.path().join("copy.db");
    // A file left there by an earlier snapshot is emptied first.
    std::fs::write(&copy, "left over".repeat(1000)).expect("a file left over");
    node.node().snapshot_to(&copy).expect("a snapshot");
    // Not in Go's tests. The copy is read as it was written, before anything
    // opens it as a chain: opening a chain writes the totals of work that are
    // missing, so a table filled from the wrong table would be mended before
    // it was looked at. Go's `writeBackup` writes the whole database with
    // `tx.WriteTo`, so every bucket is the same bucket in the copy; here each
    // table is copied into a table of the new file by `snapshot_to`.
    {
        let database = redb::ReadOnlyDatabase::open(&copy).expect("the copy can be read");
        let reading = database.begin_read().expect("the copy can be looked at");
        for (table, definition) in [
            (Table::Blocks, BLOCKS),
            (Table::Meta, META),
            (Table::Coins, COINS),
            (Table::Spent, SPENT),
            (Table::Sweeps, SWEEPS),
            (Table::Vault, VAULT),
            (Table::Work, WORK),
        ] {
            let held = reading
                .open_table(definition)
                .unwrap_or_else(|error| panic!("{table:?}: the copy lacks the table: {error}"));
            let mut in_copy: Vec<(Vec<u8>, Vec<u8>)> = held
                .iter()
                .expect("the table can be read")
                .map(|entry| {
                    let (key, value) = entry.expect("a record");
                    (key.value().to_vec(), value.value().to_vec())
                })
                .collect();
            let mut in_node: Vec<(Vec<u8>, Vec<u8>)> = node
                .node()
                .raw_keys(table)
                .expect("the keys")
                .into_iter()
                .map(|key| {
                    let value = node.node().raw(table, &key).expect("a record");
                    (key, value.expect("a record under a name the table gave"))
                })
                .collect();
            in_copy.sort();
            in_node.sort();
            assert!(
                in_copy == in_node,
                "{table:?}: the copy holds {} records as written, the node {}, or they differ",
                in_copy.len(),
                in_node.len()
            );
        }
    }
    let again =
        StoredChain::open(&copy, node.network().clone()).expect("the copy opens as a chain");
    assert_eq!(again.height(), node.node().height());
    for table in [
        Table::Blocks,
        Table::Meta,
        Table::Coins,
        Table::Spent,
        Table::Sweeps,
        Table::Vault,
        Table::Work,
    ] {
        let keys = node.node().raw_keys(table).expect("the keys");
        assert_eq!(
            again.raw_keys(table).expect("the copy's keys"),
            keys,
            "{table:?}: the names"
        );
        for key in keys {
            assert_eq!(
                again.raw(table, &key).expect("a record of the copy"),
                node.node().raw(table, &key).expect("a record"),
                "{table:?}: the record under {}",
                String::from_utf8_lossy(&key)
            );
        }
    }
    // A chain of no more than its first block has its seven tables too, the
    // empty ones included.
    let fresh = crate::node::start_test_node("devnet");
    let empty = folder.path().join("first-only.db");
    fresh
        .node()
        .snapshot_to(&empty)
        .expect("a snapshot of a new chain");
    let report = check_chain_file(&empty, fresh.network(), None);
    assert!(
        report.is_ok_and(|report| report.height == 0),
        "the snapshot of a new chain is not a chain"
    );
}

/// A restore over a chain file that is held changes nothing, and the answer
/// says so. A file that is not there is not held.
#[test]
fn a_restore_when_the_chain_file_is_held_changes_nothing() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    assert!(chain_file_is_held(&node.path), "the open file is not held");
    assert!(
        !chain_file_is_held(&folder.path().join("not-there.db")),
        "a file that is not there is held"
    );
    let tip = node.tip();
    let said: std::cell::RefCell<Vec<String>> = Default::default();
    let refused = restore_backup(
        &backup,
        &node.path,
        "cvn_devnet.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |line| said.borrow_mut().push(line.to_string()),
    )
    .expect_err("restoring over a file that is held");
    assert_eq!(
        refused,
        "a node is running on cvn_devnet.db. Stop it first; nothing was changed"
    );
    assert!(
        said.borrow().is_empty(),
        "the check was begun: {:?}",
        said.borrow()
    );
    // Nothing was made beside the chain file, and a file the open chain
    // holds is as it was.
    assert_eq!(
        names_in(node.path.parent().unwrap()),
        vec!["chain.db".to_string()]
    );
    // The chain file is as it was: it opens as the same chain.
    let (network, path) = (node.network().clone(), node.path.clone());
    node.stop();
    let chain = StoredChain::open(&path, network).expect("the chain file opens");
    assert_eq!(chain.tip().expect("a tip").hash, tip.hash);
}

/// Putting a backup back where no chain file is: nothing is set aside, and
/// the file is the backup.
#[test]
fn a_backup_is_put_back_where_there_is_no_chain_file() {
    let node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, saved) = backup_of(&node, folder.path(), 7).expect("a backup");
    drop(node);
    let target = folder.path().join("restored.db");
    let (report, kept) = restore_backup(
        &backup,
        &target,
        "restored.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    )
    .unwrap_or_else(|error| panic!("the restore: {error}"));
    assert_eq!(report, saved);
    assert_eq!(kept, None, "a file was set aside where there was none");
    assert_eq!(file_sha256(&target).unwrap(), file_sha256(&backup).unwrap());
    let names = names_in(folder.path());
    assert!(
        names
            .iter()
            .all(|name| !name.contains(".restoring") && !name.contains(".fullcheck-")),
        "a working file was left behind: {names:?}"
    );
    // The restored file opens as a chain, at the backup's block.
    let chain = StoredChain::open(&target, network).expect("the restored file opens");
    assert_eq!(chain.height(), saved.height);
}

/// A copy of a file is as it is, and a copy that does not match the
/// fingerprint taken first is refused (Go: "the backup file changed while it
/// was being checked").
#[test]
fn copying_a_file_leaves_the_same_bytes() {
    let folder = tempfile::tempdir().expect("a folder");
    let from = folder.path().join("from.bin");
    std::fs::write(
        &from,
        (0..200_000u32)
            .map(|n| (n % 251) as u8)
            .collect::<Vec<u8>>(),
    )
    .expect("a file");
    let to = folder.path().join("to.bin");
    std::fs::write(&to, "longer than what is put over it ".repeat(100_000)).expect("a file");
    copy_file(&from, &to).expect("a copy");
    assert_eq!(std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap());
    assert!(copy_file(&folder.path().join("absent"), &to).is_err());
}

/// What the check says of a copy made while the chain file was written
/// half-way is not tried here (the Go test does not either): the snapshot is
/// the way a backup is made.
#[test]
fn a_backup_is_never_left_half_written() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    // A file left by a snapshot that was cut off.
    let partial = folder.path().join("chain_block.writing");
    std::fs::write(&partial, "cut off").expect("a file left over");
    let (path, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    assert!(
        !partial.exists(),
        "the file written under another name is still there"
    );
    assert!(path.exists());
    assert!(
        list_backups(folder.path(), &node.path).contains(&path),
        "the backup is not listed"
    );
}

/// A chain file its node never closed is checked all the same, from a copy
/// that is mended as a node would mend it, and the file itself is not
/// changed. No node is ever stopped, in either program: it is ended (Ctrl+C,
/// its window closed, the power). The Go program's kind of file does not
/// mind. A redb file that was not closed cannot be read until it has been
/// mended, so without the copy the chain file of every node that had run
/// would fail its check. A node that was really ended on the development
/// network left its file with the mark that is set here by hand, in the
/// tenth byte, where the database library keeps it (see `PORTING.md`,
/// "Backups of the chain").
#[test]
fn a_chain_file_that_was_never_closed_is_checked_from_a_mended_copy() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, report) = backup_of(&node, folder.path(), 0).expect("a backup");
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;

    let mut bytes = std::fs::read(&backup).expect("the backup can be read");
    assert_eq!(
        bytes[9] & 2,
        0,
        "set-up: a backup is a file that was closed"
    );
    bytes[9] |= 2;
    let unclosed = folder.path().join("unclosed.db");
    std::fs::write(&unclosed, &bytes).expect("the file is written");
    assert!(
        matches!(
            redb::ReadOnlyDatabase::open(&unclosed),
            Err(redb::DatabaseError::RepairAborted)
        ),
        "set-up: the file reads as one that was closed"
    );
    // A copy left by a check that was cut off, which is cleared away.
    let stale = folder.path().join(format!("unclosed.db{MENDED_COPY}1"));
    std::fs::write(&stale, "cut off").expect("a copy left over");
    let before = {
        let mut names = names_in(folder.path());
        names.retain(|name| !name.contains(MENDED_COPY));
        names
    };

    // The quick check passes it, with what the backup holds.
    assert_eq!(
        check_chain_file(&unclosed, &network, Some(&genesis))
            .unwrap_or_else(|error| panic!("a file that was never closed fails: {error}")),
        report
    );
    // Nobody holds it, and the full check passes it as well.
    assert!(!chain_file_is_held(&unclosed));
    assert_eq!(
        crate::full_check::full_check(&node, &unclosed)
            .unwrap_or_else(|error| panic!("the full check of such a file: {error}")),
        report
    );
    // The file is as it was, and nothing is left beside it.
    assert_eq!(
        std::fs::read(&unclosed).expect("the file is still there"),
        bytes,
        "a check changed the file"
    );
    assert_eq!(
        names_in(folder.path()),
        before,
        "a check left a file behind, or took one away"
    );

    // It is put back like any backup, and a node starts on the file put in
    // place.
    let target = folder.path().join("restored.db");
    let (restored, _) = restore_backup(
        &unclosed,
        &target,
        "restored.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    )
    .unwrap_or_else(|error| panic!("the restore of such a file: {error}"));
    assert_eq!(restored, report);
    assert_eq!(
        std::fs::read(&target).expect("the file put in place"),
        bytes
    );
    let chain = StoredChain::open(&target, network.clone()).expect("a node starts on it");
    assert_eq!(chain.height(), report.height);
    drop(chain);

    // A file that is damaged as well as not closed is called damaged, and
    // its copy is not left behind.
    let broken = folder.path().join("broken.db");
    let mut cut = bytes.clone();
    cut.truncate(bytes.len() / 2);
    std::fs::write(&broken, &cut).expect("the file is written");
    let refusal = check_chain_file(&broken, &network, Some(&genesis))
        .expect_err("half a file that was never closed passed");
    assert!(
        refusal.to_string().starts_with(&format!(
            "{} is not a chain file, or is damaged: ",
            broken.display()
        )),
        "{refusal}"
    );
    assert!(
        names_in(folder.path())
            .iter()
            .all(|name| !name.contains(MENDED_COPY)),
        "the copy of a damaged file was left behind"
    );

    // When the copy cannot be made, that is what is said. Here a folder is
    // in the way, under the name the copy would have.
    let in_the_way = folder
        .path()
        .join(format!("unclosed.db{MENDED_COPY}{}", std::process::id()));
    std::fs::create_dir(&in_the_way).expect("a folder in the way");
    let refusal = check_chain_file(&unclosed, &network, Some(&genesis))
        .expect_err("a file was checked from a copy that could not be made");
    assert!(
        refusal.to_string().starts_with(&format!(
            "{} {NOT_CLOSED_AND_NO_COPY}: ",
            unclosed.display()
        )),
        "{refusal}"
    );
    assert!(in_the_way.is_dir(), "what was in the way was cleared away");
    assert_eq!(
        std::fs::read(&unclosed).expect("the file is still there"),
        bytes,
        "a check that could not be made changed the file"
    );
}

/// The chain file a node writes is written the database library's
/// quick-repair way, so the file of a node that was ended opens without
/// being walked from end to end, however long the chain. A node is really
/// ended here: this test starts itself a second time as a program of its
/// own, which opens the file, writes to it and ends without closing it.
///
/// The library does not say which way it mended a file. It does call back
/// while it walks one, and never when it need not walk. So the file is
/// opened by one who stops the walk as soon as it is called: that opening
/// fails for a file written the usual way, and goes through for this one.
///
/// A check still reads such a file from a copy, as in the test above: the
/// library reads no file that was not closed without writing to it.
#[test]
fn the_chain_file_of_a_node_that_was_ended_opens_without_being_walked() {
    const FILE_TO_END_ON: &str = "CVN_TEST_END_WITHOUT_CLOSING";
    if let Some(path) = std::env::var_os(FILE_TO_END_ON) {
        // The second program: a node on the file, one write, and the end.
        let network = start_test_chain("devnet").network().clone();
        let chain = StoredChain::open(PathBuf::from(path), network).expect("a node starts");
        chain
            .raw_set(Table::Meta, b"a note of the test", Some(b"written"))
            .expect("a write");
        std::process::exit(0);
    }

    let mut node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let (_, report) = backup_of(&node, folder.path(), 0).expect("a backup");
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    node.stop();
    let ended = folder.path().join("ended.db");
    std::fs::copy(&node.path, &ended).expect("the chain file is copied");

    let done = std::process::Command::new(std::env::current_exe().expect("this program"))
        .args([
            "backups::the_chain_file_of_a_node_that_was_ended_opens_without_being_walked",
            "--exact",
        ])
        .env(FILE_TO_END_ON, &ended)
        .output()
        .expect("the test starts itself again");
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stdout)
    );
    let bytes = std::fs::read(&ended).expect("the file can be read");
    assert_eq!(bytes[9] & 2, 2, "set-up: the file was closed");
    assert!(
        matches!(
            redb::ReadOnlyDatabase::open(&ended),
            Err(redb::DatabaseError::RepairAborted)
        ),
        "set-up: the file reads as one that was closed"
    );

    // A copy of it opens for one who will not have it walked.
    let tried = folder.path().join("tried.db");
    std::fs::write(&tried, &bytes).expect("the copy is written");
    let opened = redb::Database::builder()
        .set_repair_callback(|walk| walk.abort())
        .open(&tried);
    if let Err(error) = opened {
        panic!("the file of a node that was ended is walked when it is opened: {error:?}");
    }
    drop(opened);
    std::fs::remove_file(&tried).expect("the copy is cleared away");
    let before = names_in(folder.path());

    // The check passes it, leaves nothing beside it and does not change it.
    assert_eq!(
        check_chain_file(&ended, &network, Some(&genesis))
            .unwrap_or_else(|error| panic!("the file of a node that was ended fails: {error}")),
        report
    );
    assert_eq!(
        names_in(folder.path()),
        before,
        "a check left a file behind"
    );
    assert_eq!(
        std::fs::read(&ended).expect("the file is still there"),
        bytes,
        "a check changed the file"
    );
    // A node starts on it.
    let chain = StoredChain::open(&ended, network).expect("a node starts on it");
    assert_eq!(chain.height(), report.height);
}

/// Not in Go's tests. A backup that is not among the newest by the time its
/// file was last changed is still not cleared away by the very call that made
/// it: Go's `writeBackup` clears `i >= keep && old != final`. Here an older
/// backup has a time of last change in the future, so it comes first, and the
/// one just made comes second although `keep` is 1. The one dated ahead is
/// the newest, so the Go code leaves it too.
#[test]
fn the_backup_just_made_is_kept_even_when_an_older_one_is_dated_ahead() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let directory = folder.path();
    let (old, _) = write_backup(node.node(), &node.path, directory, 7, MADE_AT - 3600)
        .expect("an older backup");
    change_time_of(&old, SystemTime::now() + Duration::from_secs(24 * 3600));
    let (new, _) =
        write_backup(node.node(), &node.path, directory, 1, MADE_AT).expect("a newer backup");
    assert!(
        new.exists(),
        "the backup just made was cleared away by the call that made it"
    );
    assert!(
        old.exists(),
        "the backup dated ahead, which is the newest by its time, was cleared away"
    );
    assert_eq!(
        list_backups(directory, &node.path),
        vec![old, new],
        "the folder holds something else than the two"
    );
}

/// Not in Go's tests. Keeping nought means keeping all: Go's `writeBackup`
/// clears nothing when `keep` is not above nought (`if keep > 0`).
#[test]
fn keeping_nought_backups_clears_nothing_away() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let directory = folder.path();
    let (first, _) = write_backup(node.node(), &node.path, directory, 7, MADE_AT - 7200)
        .expect("a first backup");
    let (second, _) = write_backup(node.node(), &node.path, directory, 7, MADE_AT - 3600)
        .expect("a second backup");
    let (third, _) =
        write_backup(node.node(), &node.path, directory, 0, MADE_AT).expect("a third backup");
    for (which, path) in [("first", &first), ("second", &second), ("third", &third)] {
        assert!(
            path.exists(),
            "the {which} backup was cleared away by a call that was to keep nought of them"
        );
    }
    assert_eq!(list_backups(directory, &node.path).len(), 3);
}

/// Not in Go's tests. A node that is running is found before anything else
/// is looked at: Go's `restoreBackup` asks `chainFileIsHeld()` first. The
/// backup named is not there, so a restore that looked at the backup first
/// would say it could not be read.
#[test]
fn a_running_node_is_found_before_the_backup_is_looked_at() {
    let node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let said: std::cell::RefCell<Vec<String>> = Default::default();
    let refused = restore_backup(
        &folder.path().join("not-there.db"),
        &node.path,
        "cvn_devnet.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |line| said.borrow_mut().push(line.to_string()),
    )
    .expect_err("restoring over a file that is held");
    assert_eq!(
        refused,
        "a node is running on cvn_devnet.db. Stop it first; nothing was changed"
    );
    assert!(
        said.borrow().is_empty(),
        "something was said: {:?}",
        said.borrow()
    );
}

/// `chain_file` with `suffix` after its name.
fn beside(chain_file: &Path, suffix: &str) -> PathBuf {
    let mut name = chain_file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Every record of every table of a chain file, read by starting a node on it
/// and stopping the node again.
fn records_in(
    path: &Path,
    network: &cvn_core::network::Network,
) -> std::collections::BTreeMap<(String, Vec<u8>), Vec<u8>> {
    let chain = StoredChain::open(path, network.clone()).expect("a node starts on the file");
    let mut found = std::collections::BTreeMap::new();
    for (name, table) in crate::node::TABLES {
        for key in chain.raw_keys(table).expect("the keys") {
            let value = chain.raw(table, &key).expect("a record").expect("a record");
            found.insert((name.to_string(), key), value);
        }
    }
    found
}

/// Not in Go's tests. A node started while the long full check runs is found
/// afterwards, and nothing is changed: Go's `restoreBackup` asks
/// `chainFileIsHeld()` a second time, after `replayChainFile`. The clock
/// handed in is asked during the check, and from the first asking a node is
/// started on the chain file and kept running.
#[test]
fn a_node_started_while_the_full_check_ran_is_found_and_nothing_is_changed() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    node.stop();
    // Starting a node on a file and stopping it writes to the file, so its
    // bytes are not the same afterwards even when nothing was changed. What
    // the file holds is compared instead: every record of every table.
    let before = records_in(&node.path, &network);

    let started: std::cell::RefCell<Option<StoredChain>> = Default::default();
    let asked = std::cell::Cell::new(0u32);
    let now = || {
        asked.set(asked.get() + 1);
        if started.borrow().is_none() {
            *started.borrow_mut() = Some(
                StoredChain::open(&node.path, network.clone())
                    .expect("a node starts while the check runs"),
            );
        }
        MADE_AT
    };
    let refused = restore_backup(
        &backup,
        &node.path,
        "cvn_devnet.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &now,
        &mut |_| {},
    )
    .expect_err("restoring over a file a node started on during the check");
    assert!(
        asked.get() > 0,
        "the clock was never asked during the check"
    );
    assert_eq!(
        refused,
        "a node is running on cvn_devnet.db. Stop it first; nothing was changed"
    );
    drop(started.take());
    assert!(
        records_in(&node.path, &network) == before,
        "the chain file was changed"
    );
    assert_eq!(
        names_in(node.path.parent().expect("a folder")),
        vec!["chain.db".to_string()],
        "a file was left beside the chain file"
    );
}

/// Not in Go's tests. A backup that is changed between its check and its
/// copying is not put in place, and the chain file is back under its own name
/// as it was: Go's `restoreBackup` holds the copy to the fingerprint taken
/// first (`copied != checked`). The clock is asked once after the full check
/// has ended, for the name the old file is kept under, and before the backup
/// is copied; the full check is over when the scratch file it worked on
/// (`<chain file>.fullcheck-<process id>`), seen at an earlier asking, is
/// gone. A byte is added to the backup then.
#[test]
fn a_backup_changed_after_its_check_is_not_put_in_place() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    node.stop();
    let before = std::fs::read(&node.path).expect("the chain file");
    let scratch = beside(&node.path, &format!(".fullcheck-{}", std::process::id()));

    let seen = std::cell::Cell::new(false);
    let changed = std::cell::Cell::new(false);
    let now = || {
        if scratch.exists() {
            seen.set(true);
        } else if seen.get() && !changed.get() {
            changed.set(true);
            use std::io::Write;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&backup)
                .expect("the backup can be opened")
                .write_all(b"x")
                .expect("a byte can be added");
        }
        MADE_AT
    };
    let refused = restore_backup(
        &backup,
        &node.path,
        "cvn_devnet.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &now,
        &mut |_| {},
    )
    .expect_err("restoring a backup that changed after its check");
    assert!(
        seen.get() && changed.get(),
        "the end of the full check was never told (scratch file seen: {}, backup changed: {})",
        seen.get(),
        changed.get()
    );
    assert!(
        refused.contains("the backup could not be copied into place")
            && refused.contains("the chain file is as it was")
            && refused.contains("the backup file changed while it was being checked"),
        "the answer is not the one wanted: {refused}"
    );
    assert_eq!(
        std::fs::read(&node.path).expect("the chain file is there"),
        before,
        "the chain file is not as it was"
    );
    assert_eq!(
        names_in(node.path.parent().expect("a folder")),
        vec!["chain.db".to_string()],
        "a .replaced or .restoring file, or another, was left beside the chain file"
    );
}

// ---------------------------------------------------------------------------
// A backup that is named as a restore's own files are, and a restore that
// is cut short (the second outside review, part 3, F-01 and F-02). The Go
// program's `restoreBackup` does each of the things these tests refuse.
// ---------------------------------------------------------------------------

/// Restores `backup` over `chain_file` at `MADE_AT`.
fn restore_at_made_at(
    backup: &Path,
    chain_file: &Path,
    network: &cvn_core::network::Network,
) -> Result<(FileReport, Option<String>), String> {
    let genesis = network.genesis_block().hash;
    restore_backup(
        backup,
        chain_file,
        "chain.db",
        network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    )
}

/// A backup that lies where a restore writes its working copy
/// (`<chain file>.restoring`) is not emptied by the restore. In Go, and
/// here before the mend, the copy opens that very file to write and
/// empties it, and where there was no chain file neither the old chain nor
/// the backup is left.
#[test]
fn a_backup_named_as_the_working_copy_is_refused_and_left_whole() {
    let node = build_chain_for_backup();
    let network = node.network().clone();
    let folder = tempfile::tempdir().expect("a folder");
    let (made, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    drop(node);
    let target = folder.path().join("chain.db");
    let backup = beside(&target, ".restoring");
    std::fs::rename(&made, &backup).expect("the backup is renamed");
    let before = file_digest(&backup);

    let refused = restore_at_made_at(&backup, &target, &network)
        .expect_err("restoring from the working copy's own name");
    assert!(
        refused.contains("nothing was changed") && refused.contains(".restoring"),
        "the answer is not the one wanted: {refused}"
    );
    assert!(backup.exists(), "the backup is gone");
    assert_eq!(file_digest(&backup), before, "the backup is not as it was");
    assert!(!target.exists(), "a chain file was made");
}

/// The chain file given as its own backup is refused, and is as it was.
#[test]
fn the_chain_file_is_not_its_own_backup() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    node.stop();
    let before = file_digest(&node.path);
    let refused = restore_at_made_at(&node.path, &node.path, &network)
        .expect_err("restoring the chain file from itself");
    assert!(
        refused.contains("nothing was changed") && refused.contains("own chain file"),
        "the answer is not the one wanted: {refused}"
    );
    assert_eq!(file_digest(&node.path), before);
    assert_eq!(
        names_in(node.path.parent().expect("a folder")),
        vec!["chain.db".to_string()]
    );
}

/// A backup that bears the very name the old chain file would be kept
/// under is not written over by it: the old file is kept under a name that
/// is free. In Go, and here before the mend, the old file is moved onto
/// the backup, the copy then fails, and the backup is gone for good.
#[test]
fn a_backup_named_as_the_file_set_aside_is_not_written_over() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let folder = tempfile::tempdir().expect("a folder");
    let (made, saved) = backup_of(&node, folder.path(), 7).expect("a backup");
    let timestamp = node.tip().timestamp + 45;
    node.extend_test_chain(timestamp, &test_address("later"), &[]);
    node.stop();
    let backup = beside(&node.path, &format!(".replaced-{}", utc_stamp(MADE_AT)));
    std::fs::rename(&made, &backup).expect("the backup is renamed");
    let before = file_digest(&backup);
    let old = file_digest(&node.path);

    let (report, kept) = restore_at_made_at(&backup, &node.path, &network)
        .unwrap_or_else(|error| panic!("the restore: {error}"));
    assert_eq!(report, saved);
    assert_eq!(file_digest(&backup), before, "the backup is not as it was");
    assert_eq!(
        file_digest(&node.path),
        before,
        "the backup is not in place"
    );
    let kept = kept.expect("the old file is kept");
    assert_eq!(
        kept,
        format!("chain.db.replaced-{}-2", utc_stamp(MADE_AT)),
        "the old file is kept under the next free name"
    );
    let kept_file = beside(&node.path, &format!(".replaced-{}-2", utc_stamp(MADE_AT)));
    assert_eq!(
        file_digest(&kept_file),
        old,
        "the old file is not kept whole"
    );
}

/// Two restores in the same second each keep the file they replaced. In
/// Go, and here before the mend, the second moves its old file onto the
/// first's.
#[test]
fn two_restores_in_one_second_each_keep_the_file_they_replaced() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    let timestamp = node.tip().timestamp + 45;
    node.extend_test_chain(timestamp, &test_address("later"), &[]);
    node.stop();
    let first_old = file_digest(&node.path);
    let backup_is = file_digest(&backup);

    let (_, first) = restore_at_made_at(&backup, &node.path, &network).expect("the first");
    let (_, second) = restore_at_made_at(&backup, &node.path, &network).expect("the second");
    let stamp = utc_stamp(MADE_AT);
    assert_eq!(first, Some(format!("chain.db.replaced-{stamp}")));
    assert_eq!(second, Some(format!("chain.db.replaced-{stamp}-2")));
    assert_eq!(
        file_digest(&beside(&node.path, &format!(".replaced-{stamp}"))),
        first_old,
        "the file the first restore kept was written over"
    );
    assert_eq!(
        file_digest(&beside(&node.path, &format!(".replaced-{stamp}-2"))),
        backup_is
    );
}

/// The chain file keeps its own name until the backup's copy lies whole
/// beside it. In Go, and here before the mend, the chain file is moved
/// away first and the copy, which takes minutes on a long chain, is made
/// after: a restore ended in that time leaves no chain file, and a node
/// started then begins a new chain.
///
/// What is beside the chain file is looked at just before it is moved.
#[test]
fn the_chain_file_keeps_its_name_until_the_copy_is_whole() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    node.stop();
    let partial = beside(&node.path, ".restoring");
    let backup_is = file_sha256(&backup).expect("the backup");

    let mut found = None;
    cvn_store::backup::restore_backup_watched(
        &backup,
        &node.path,
        "chain.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
        &mut || found = Some((node.path.exists(), file_sha256(&partial).ok())),
    )
    .unwrap_or_else(|error| panic!("the restore: {error}"));
    assert_eq!(
        found,
        Some((true, Some(backup_is))),
        "just before the chain file was moved, it was there and the copy was whole"
    );
    assert!(!partial.exists(), "the working copy was left behind");
}

// ---------------------------------------------------------------------------
// The copies a check leaves behind, and files that are one file under two
// names (the second outside review, part 3, F-03 and F-04).
// ---------------------------------------------------------------------------

/// A backup of the node's chain marked by hand as a file its node never
/// closed (see `a_chain_file_that_was_never_closed_is_checked_from_a_mended_copy`).
fn unclosed_backup_of(node: &TestNode, folder: &Path) -> (PathBuf, PathBuf, FileReport) {
    let (backup, report) = backup_of(node, folder, 0).expect("a backup");
    let mut bytes = std::fs::read(&backup).expect("the backup can be read");
    bytes[9] |= 2;
    let unclosed = folder.join("unclosed.db");
    std::fs::write(&unclosed, &bytes).expect("the file is written");
    assert!(
        matches!(
            redb::ReadOnlyDatabase::open(&unclosed),
            Err(redb::DatabaseError::RepairAborted)
        ),
        "set-up: the file reads as one that was closed"
    );
    (backup, unclosed, report)
}

fn mended_copies_in(folder: &Path) -> usize {
    names_in(folder)
        .iter()
        .filter(|name| name.contains(MENDED_COPY))
        .count()
}

/// Two readings at once, in one program, of a file its node never closed
/// each have a copy of their own. Before the mend both took the one name,
/// `<file>.checking-<process id>`, and the second cleared away the copy the
/// first was reading.
#[test]
fn two_readings_at_once_of_a_file_never_closed_each_have_a_copy_of_their_own() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let (_, unclosed, report) = unclosed_backup_of(&node, folder.path());
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;

    let first =
        open_chain_file(&unclosed).unwrap_or_else(|error| panic!("the first reading: {error}"));
    assert_eq!(mended_copies_in(folder.path()), 1);
    let second = open_chain_file(&unclosed)
        .unwrap_or_else(|error| panic!("the second reading, while the first goes on: {error}"));
    assert_eq!(
        mended_copies_in(folder.path()),
        2,
        "the two readings do not each have a copy: {:?}",
        names_in(folder.path())
    );
    // A check made while both go on passes, and takes neither copy away.
    assert_eq!(
        check_chain_file(&unclosed, &network, Some(&genesis))
            .unwrap_or_else(|error| panic!("a check while two readings go on: {error}")),
        report
    );
    assert_eq!(mended_copies_in(folder.path()), 2);
    drop(first);
    assert_eq!(
        mended_copies_in(folder.path()),
        1,
        "the end of one reading took the other's copy, or left its own"
    );
    drop(second);
    assert_eq!(mended_copies_in(folder.path()), 0);
}

/// A copy left by a check that was ended (Ctrl+C, the power) is cleared
/// away by the next check of the file, also when a node has closed the file
/// since. Before the mend only a check of a file that was still not closed
/// cleared it away, so the copy, as large as the chain, lay there for good.
#[test]
fn a_copy_left_by_a_check_that_was_ended_is_cleared_away_once_the_file_is_closed() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, report) = backup_of(&node, folder.path(), 0).expect("a backup");
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let name = backup
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    let left = folder.path().join(format!("{name}{MENDED_COPY}4242"));
    std::fs::write(&left, "left by a check that was ended").expect("a copy left over");
    // A file whose name only begins alike is not one of them.
    let other = folder.path().join(format!("{name}.notes"));
    std::fs::write(&other, "the owner's own").expect("another file");

    assert_eq!(
        check_chain_file(&backup, &network, Some(&genesis))
            .unwrap_or_else(|error| panic!("the check of a closed file: {error}")),
        report
    );
    assert!(!left.exists(), "the copy left over is still there");
    assert!(
        other.exists(),
        "a file that was not a copy was cleared away"
    );
}

/// A backup that is the restore's working copy under a second name (a hard
/// link) is not emptied by the restore. Before the mend two names were
/// held to be one file only when they were written as one path.
#[test]
fn a_backup_that_is_the_working_copy_under_a_second_name_is_refused_and_left_whole() {
    let node = build_chain_for_backup();
    let network = node.network().clone();
    let folder = tempfile::tempdir().expect("a folder");
    let (made, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    drop(node);
    let target = folder.path().join("chain.db");
    let working = beside(&target, ".restoring");
    std::fs::hard_link(&made, &working).expect("a second name for the backup");
    let before = file_digest(&made);

    let refused = restore_at_made_at(&made, &target, &network)
        .expect_err("restoring from the working copy under a second name");
    assert!(
        refused.contains("nothing was changed") && refused.contains(".restoring"),
        "the answer is not the one wanted: {refused}"
    );
    assert_eq!(file_digest(&made), before, "the backup is not as it was");
    assert_eq!(file_digest(&working), before);
    assert!(!target.exists(), "a chain file was made");
}

/// Not in Go's tests (the third round of outside review, part R13, N-09). A
/// restore read the backup three times: for its fingerprint, for the full
/// check, and for the copy, which was then held to the fingerprint. What was
/// checked and what went in were two readings of one file. The backup is
/// copied first now, and the copy is what is checked and put in place: while
/// the check runs, the working copy lies beside the chain file with the
/// backup's very bytes.
#[test]
fn a_restore_checks_its_own_copy_of_the_backup_and_puts_in_place_what_it_checked() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    node.stop();
    let wanted = file_digest(&backup);
    let scratch = beside(&node.path, &format!(".fullcheck-{}", std::process::id()));
    let working = beside(&node.path, ".restoring");
    let while_checked = std::cell::RefCell::new(None);
    let now = || {
        if scratch.exists() && while_checked.borrow().is_none() {
            *while_checked.borrow_mut() = Some(working.exists().then(|| file_digest(&working)));
        }
        MADE_AT
    };
    let genesis = network.genesis_block().hash;
    let (report, kept) = restore_backup(
        &backup,
        &node.path,
        "chain.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &now,
        &mut |_| {},
    )
    .expect("the backup is put back");
    assert_eq!(
        while_checked.into_inner(),
        Some(Some(wanted.clone())),
        "the backup's copy was not what the check read"
    );
    assert!(report.height > 0 && kept.is_some());
    assert_eq!(file_digest(&node.path), wanted);
    assert!(!working.exists());
}

/// A backup that bears a name a restore gives its own working files beside
/// the chain file, and clears away, is refused and left whole: a full
/// check's scratch file, or a copy made of the working copy where it was not
/// closed (`<chain file>.restoring.checking-…`). The working copy is what is
/// checked now (N-09), and the check clears those names away beside it.
#[test]
fn a_backup_named_as_a_file_a_restore_clears_away_is_refused_and_left_whole() {
    for name in [
        "chain.db.fullcheck-old-backup",
        "chain.db.restoring.checking-5",
    ] {
        let node = build_chain_for_backup();
        let network = node.network().clone();
        let folder = tempfile::tempdir().expect("a folder");
        let (made, _) = backup_of(&node, folder.path(), 7).expect("a backup");
        drop(node);
        let target = folder.path().join("chain.db");
        let backup = folder.path().join(name);
        std::fs::rename(&made, &backup).expect("the backup is renamed");
        let before = file_digest(&backup);

        let refused = restore_at_made_at(&backup, &target, &network)
            .expect_err("restoring from a name a restore clears away");
        assert!(
            refused.contains("nothing was changed") && refused.contains(name),
            "the answer is not the one wanted for {name}: {refused}"
        );
        assert!(backup.exists(), "the backup {name} is gone");
        assert_eq!(file_digest(&backup), before, "the backup is not as it was");
        assert!(!target.exists(), "a chain file was made");
        assert!(!beside(&target, ".restoring").exists());
    }
}
