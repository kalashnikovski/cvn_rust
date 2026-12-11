//! Copies of the pool's record: each is a checked snapshot named after the
//! moment it was made, a record that does not add up is never kept as a
//! copy, and a copy is put back without the record ever being nowhere.

use std::path::{Path, PathBuf};

use cvn_pool::backup::{
    backup_is_due, backup_made, backup_name_prefix, list_backups, restore_backup,
};
use cvn_pool::check::check_record_file;
use cvn_pool::{Account, Found, OpenError, Part, PoolRecord, coding};

/// 24 November 2026, 10:15:00 UTC.
const MORNING: i64 = 1_795_515_300;

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("a folder for the test")
}

fn record_in(folder: &Path) -> PathBuf {
    folder.join("pool_devnet.db")
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("the folder")
        .flatten()
        .map(|file| file.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned()
}

/// A record with two shares and one block that counts: 60 to ANN, paid by
/// the block itself, and 40 owed to BEN.
fn record_with_a_block(path: &Path) -> PoolRecord {
    let record = PoolRecord::open(path, 100).expect("a new record");
    record.add_share("ANN", 60, 101, 50).expect("a share");
    record.add_share("BEN", 40, 102, 50).expect("a share");
    let part = |address: &str, units: i64, in_block: bool| Part {
        address: address.to_string(),
        units,
        work: units,
        in_block,
    };
    record
        .add_block(Found {
            height: 7,
            hash: "aa".to_string(),
            at: 103,
            finder: "ANN".to_string(),
            difficulty: 50,
            reward_units: 100,
            window_work: 100,
            parts: vec![part("ANN", 60, true), part("BEN", 40, false)],
            pool_output: 1,
            pool_units: 40,
        })
        .expect("the block is recorded");
    record
        .decide(7, "aa", true, 20, "reward-of-7")
        .expect("written");
    record
}

/// Writes over BEN's account in a record nobody holds.
fn overwrite_account(path: &Path, address: &str, account: &Account) {
    let accounts: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new("accounts");
    let database = redb::Database::create(path).expect("the file");
    let writing = database.begin_write().expect("a writing");
    writing
        .open_table(accounts)
        .expect("the table")
        .insert(
            address.as_bytes(),
            coding::account_bytes(account).as_slice(),
        )
        .expect("written");
    writing.commit().expect("kept");
}

#[test]
fn a_copy_is_checked_named_after_its_moment_and_the_newest_are_kept() {
    let folder = folder();
    let path = record_in(folder.path());
    let copies = folder.path().join("backups");
    let record = record_with_a_block(&path);
    assert_eq!(backup_name_prefix(&path), "pool_devnet_");
    assert!(backup_is_due(&copies, &path, 3_600, MORNING));

    let (first, report) = record
        .write_backup(&copies, 2, MORNING)
        .expect("a copy is made");
    assert_eq!(name_of(&first), "pool_devnet_20261124-101500-00.db");
    assert_eq!(
        report.sentence(),
        "2 address(es), paid 0.0000006 CVN by the blocks themselves, owed 0.0000004 CVN, with 0 CVN on its way and 0 CVN paid by the pool; 1 block(s) found, of which 1 count, 0 are waiting and 0 were lost; 0 payment(s); 2 recent share(s)"
    );
    assert_eq!(backup_made(&first, &path), Some(MORNING));
    assert!(!backup_is_due(&copies, &path, 3_600, MORNING + 3_599));
    assert!(backup_is_due(&copies, &path, 3_600, MORNING + 3_600));

    // A second in the same second is told apart by its number.
    let (second, _) = record
        .write_backup(&copies, 2, MORNING)
        .expect("a copy is made");
    assert_eq!(name_of(&second), "pool_devnet_20261124-101500-01.db");
    // A third: the oldest goes, and nothing half-written is left.
    record.add_share("ANN", 5, 104, 50).expect("a share");
    let (third, report) = record
        .write_backup(&copies, 2, MORNING + 60)
        .expect("a copy is made");
    assert_eq!(report.shares, 3);
    assert_eq!(
        names_in(&copies),
        vec![
            "pool_devnet_20261124-101500-01.db",
            "pool_devnet_20261124-101600-00.db"
        ]
    );
    assert_eq!(list_backups(&copies, &path), vec![third.clone(), second]);
    // The copy is a whole record of its own, and the record goes on.
    assert_eq!(
        check_record_file(&third).expect("a good copy").owed_units,
        40
    );
    assert_eq!(record.add_share("ANN", 5, 105, 50), Ok(3));
}

#[test]
fn a_file_that_is_no_copy_of_this_record_is_not_listed() {
    let folder = folder();
    let path = record_in(folder.path());
    for name in [
        "pool_devnet_20261124-101500-00.db",
        "pool_devnet_writing",
        "pool_devnet_failed-check",
        "pool_testnet_20261124-101500-00.db",
        "cvn_devnet_20261124-101500.db",
    ] {
        std::fs::write(folder.path().join(name), b"x").expect("a file");
    }
    std::fs::create_dir(folder.path().join("pool_devnet_20261125-101500-00.db")).expect("a folder");
    let listed: Vec<String> = list_backups(folder.path(), &path)
        .iter()
        .map(|path| name_of(path))
        .collect();
    assert_eq!(listed, vec!["pool_devnet_20261124-101500-00.db"]);
    // A name that bears no moment says nothing of when it was made.
    assert_eq!(
        backup_made(Path::new("pool_devnet_20261324-101500-00.db"), &path),
        None
    );
    assert_eq!(backup_made(Path::new("pool_devnet_writing"), &path), None);
}

#[test]
fn a_record_that_does_not_add_up_fails_its_check_and_is_not_kept_as_a_copy() {
    let folder = folder();
    let path = record_in(folder.path());
    let copies = folder.path().join("backups");
    drop(record_with_a_block(&path));
    assert!(check_record_file(&path).is_ok());

    // BEN's account says he is owed more than the block gave him.
    overwrite_account(
        &path,
        "BEN",
        &Account {
            earned: 90,
            owed: 90,
            ..Account::default()
        },
    );
    let refusal = check_record_file(&path).expect_err("it does not add up");
    assert_eq!(
        refusal,
        format!(
            "{}: the record says BEN has earned 0.0000009 CVN, and the blocks that count give it 0.0000004",
            path.display()
        )
    );
    // The pool opens it: what is in it can all be read. Its copy is not kept
    // under a copy's name, and lies there to be looked at.
    let record = PoolRecord::open(&path, 200).expect("the record");
    let refusal = record
        .write_backup(&copies, 2, MORNING)
        .expect_err("no copy is kept");
    assert!(
        refusal.starts_with("the snapshot did not pass its check and was not kept as a copy: "),
        "{refusal}"
    );
    assert_eq!(names_in(&copies), vec!["pool_devnet_failed-check"]);
    assert!(list_backups(&copies, &path).is_empty());
}

#[test]
fn a_record_is_checked_as_a_pools_record_and_not_while_a_pool_holds_it() {
    let folder = folder();
    let path = record_in(folder.path());
    let missing = check_record_file(&path).expect_err("there is no file");
    assert!(missing.contains("cannot be read"), "{missing}");
    std::fs::write(&path, b"").expect("a file");
    assert_eq!(
        check_record_file(&path),
        Err(format!("{} is empty", path.display()))
    );
    std::fs::remove_file(&path).expect("removed");

    let record = record_with_a_block(&path);
    assert_eq!(
        check_record_file(&path),
        Err(format!(
            "{} is in use by a running pool. Check one of its copies in the backups folder, or stop the pool first",
            path.display()
        ))
    );
    drop(record);
    let report = check_record_file(&path).expect("a good record");
    assert_eq!(
        (
            report.shares,
            report.blocks,
            report.confirmed,
            report.addresses
        ),
        (2, 1, 1, 2)
    );
    assert_eq!(
        (
            report.earned_units,
            report.in_block_units,
            report.owed_units
        ),
        (100, 60, 40)
    );
    assert_eq!((report.coins, report.coin_units), (1, 40));
    assert_eq!(report.newest_block, 7);
}

#[test]
fn a_copy_is_put_back_and_the_record_it_replaces_is_kept() {
    let folder = folder();
    let path = record_in(folder.path());
    let copies = folder.path().join("backups");
    let record = record_with_a_block(&path);
    let (copy, _) = record
        .write_backup(&copies, 2, MORNING)
        .expect("a copy is made");
    // The record goes on after the copy.
    record.add_share("CAT", 9, 200, 50).expect("a share");

    // Not while the pool runs.
    assert_eq!(
        restore_backup(&copy, &path, MORNING + 60),
        Err(format!(
            "a pool is running on {}. Stop it first; nothing was changed",
            path.display()
        ))
    );
    drop(record);

    let (report, kept) = restore_backup(&copy, &path, MORNING + 60).expect("the copy is put back");
    assert_eq!(report.shares, 2);
    let kept = kept.expect("the record that was there is kept");
    assert_eq!(name_of(&kept), "pool_devnet.db.replaced-20261124-101600");
    // The record is the copy, and the file set aside is the record as it was.
    assert_eq!(check_record_file(&path).expect("the record").shares, 2);
    assert_eq!(check_record_file(&kept).expect("the old record").shares, 3);
    // A second restore in the same second does not write over the first
    // file set aside.
    let (_, again) = restore_backup(&copy, &path, MORNING + 60).expect("the copy is put back");
    assert_eq!(
        name_of(&again.expect("kept")),
        "pool_devnet.db.replaced-20261124-101600-2"
    );
    assert_eq!(check_record_file(&kept).expect("the old record").shares, 3);
    // Where there is no record, the copy becomes it and nothing is set aside.
    std::fs::remove_file(&path).expect("removed");
    let (_, none) = restore_backup(&copy, &path, MORNING + 60).expect("the copy is put back");
    assert_eq!(none, None);
    assert_eq!(
        PoolRecord::open(&path, 300).expect("opened").shares_held(),
        2
    );
}

#[test]
fn a_copy_that_fails_its_check_or_is_the_record_itself_changes_nothing() {
    let folder = folder();
    let path = record_in(folder.path());
    drop(record_with_a_block(&path));
    let before = std::fs::read(&path).expect("the record");

    let bad = folder.path().join("pool_devnet_20261124-101500-00.db");
    std::fs::copy(&path, &bad).expect("copied");
    overwrite_account(
        &bad,
        "BEN",
        &Account {
            earned: 90,
            owed: 90,
            ..Account::default()
        },
    );
    let refusal = restore_backup(&bad, &path, MORNING).expect_err("refused");
    assert!(
        refusal.starts_with("the copy did not pass its check, so nothing was changed. "),
        "{refusal}"
    );
    let refusal = restore_backup(&path, &path, MORNING).expect_err("refused");
    assert!(refusal.contains("is this pool's own record"), "{refusal}");

    assert_eq!(std::fs::read(&path).expect("the record"), before);
    assert_eq!(
        names_in(folder.path()),
        vec!["pool_devnet.db", "pool_devnet_20261124-101500-00.db"]
    );
}

#[test]
fn a_pool_does_not_begin_a_new_record_where_a_restore_was_cut_off() {
    let folder = folder();
    let path = record_in(folder.path());
    drop(record_with_a_block(&path));
    // A restore ended between its two moves: the record set aside, the copy
    // not yet under the record's name.
    let aside = folder
        .path()
        .join("pool_devnet.db.replaced-20261124-101600");
    std::fs::copy(&path, folder.path().join("pool_devnet.db.restoring")).expect("copied");
    std::fs::rename(&path, &aside).expect("set aside");

    match PoolRecord::open(&path, 300) {
        Err(OpenError::RestoreCutOff {
            working_copy,
            set_aside,
            ..
        }) => {
            assert_eq!(working_copy, "pool_devnet.db.restoring");
            assert_eq!(
                set_aside.as_deref(),
                Some("pool_devnet.db.replaced-20261124-101600")
            );
        }
        other => panic!(
            "a new record was begun, or refused for another reason: {:?}",
            other.err()
        ),
    }
    // Nothing was made under the record's name.
    assert!(!path.exists());
}
