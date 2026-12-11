//! The pool's record of shares, of the blocks it found and of what each
//! address is owed: what is written is found again, a reward is divided
//! exactly, and a block is counted once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cvn_pool::{
    Account, BlockState, Found, OpenError, Part, PoolRecord, Share, speed_from, split, window_work,
};

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("a folder for the test")
}

fn record_in(folder: &Path) -> PathBuf {
    folder.join("pool_devnet.db")
}

fn share(seq: u64, at: i64, address: &str, weight: i64) -> Share {
    Share {
        seq,
        at,
        address: Arc::from(address),
        weight,
    }
}

fn part(address: &str, units: i64, work: i64, in_block: bool) -> Part {
    Part {
        address: address.to_string(),
        units,
        work,
        in_block,
    }
}

/// A block found at `height`, whose reward of 100 is divided 60 to ANN,
/// paid by the block itself, and 40 to BEN, which went to the pool's output.
fn found(height: i64, hash: &str) -> Found {
    Found {
        height,
        hash: hash.to_string(),
        at: 1_000,
        finder: "ANN".to_string(),
        difficulty: 50,
        reward_units: 100,
        window_work: 100,
        parts: vec![part("ANN", 60, 60, true), part("BEN", 40, 40, false)],
        pool_output: 1,
        pool_units: 40,
    }
}

#[test]
fn a_share_is_found_again_when_the_record_is_opened_again() {
    let folder = folder();
    let path = record_in(folder.path());
    {
        let record = PoolRecord::open(&path, 100).expect("a new record");
        assert_eq!(record.add_share("ANN", 30, 101, 50), Ok(0));
        assert_eq!(record.add_share("BEN", 20, 102, 50), Ok(1));
        assert_eq!(record.shares_held(), 2);
    }
    let record = PoolRecord::open(&path, 200).expect("the record again");
    assert_eq!(record.shares_held(), 2);
    assert_eq!(record.account("ANN", 50).1, 30);
    assert_eq!(record.account("BEN", 50).1, 20);
    // The next share takes the next place, not one already taken.
    assert_eq!(record.add_share("ANN", 5, 201, 50), Ok(2));
}

#[test]
fn a_share_must_carry_work_and_an_address() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    assert!(record.add_share("ANN", 0, 101, 50).is_err());
    assert!(record.add_share("ANN", -4, 101, 50).is_err());
    assert!(record.add_share("", 4, 101, 50).is_err());
    assert_eq!(record.shares_held(), 0);
}

#[test]
fn a_reward_is_divided_over_exactly_the_window_and_the_parts_add_up_to_it() {
    let shares = [
        share(0, 1, "CAT", 50), // only 10 of this one is inside the window
        share(1, 2, "ANN", 30),
        share(2, 3, "BEN", 30),
        share(3, 4, "ANN", 30),
        share(4, 5, "DAN", 99), // after the winning share: not counted
    ];
    let (parts, total) = split(shares.iter().rev(), 3, 100, 1_000);
    assert_eq!(total, 100);
    assert_eq!(
        parts,
        vec![
            part("ANN", 600, 60, false),
            part("BEN", 300, 30, false),
            part("CAT", 100, 10, false),
        ]
    );

    // Units left over by the rounding go to the address with the most work,
    // and between equals to the address that sorts first.
    let equal = [
        share(0, 1, "BEN", 1),
        share(1, 2, "ANN", 1),
        share(2, 3, "CAT", 1),
    ];
    let (parts, total) = split(equal.iter().rev(), 2, 100, 100);
    assert_eq!(total, 3);
    assert_eq!(
        parts,
        vec![
            part("ANN", 34, 1, false),
            part("BEN", 33, 1, false),
            part("CAT", 33, 1, false),
        ]
    );
    assert_eq!(parts.iter().map(|part| part.units).sum::<i64>(), 100);

    // The largest reward there can be is divided without wrapping round.
    let (parts, _) = split(equal.iter().rev(), 2, i64::MAX, i64::MAX);
    assert_eq!(parts.iter().map(|part| part.units).sum::<i64>(), i64::MAX);

    // No shares, nothing divided.
    let none: [Share; 0] = [];
    let (parts, total) = split(none.iter().rev(), 0, 100, 100);
    assert!(parts.is_empty());
    assert_eq!(total, 0);
}

#[test]
fn the_window_is_the_work_of_two_blocks_and_never_less_than_nothing() {
    assert_eq!(window_work(50), 100);
    assert_eq!(window_work(0), 2);
    assert_eq!(window_work(-7), 2);
    assert_eq!(window_work(i64::MAX), i64::MAX);
}

#[test]
fn the_speed_is_the_work_of_the_last_ten_minutes_over_them() {
    let shares = [
        share(0, 1_000, "ANN", 6_000), // older than ten minutes
        share(1, 1_500, "ANN", 3_000),
        share(2, 2_000, "BEN", 3_000),
    ];
    // Ten minutes back from 2,000 is 1,400.
    assert_eq!(speed_from(shares.iter().rev(), 0, 2_000), 10.0);
    // A pool that has run for a minute is measured over the minute.
    assert_eq!(speed_from(shares.iter().rev(), 1_940, 2_000), 50.0);
    // And never over less than thirty seconds.
    assert_eq!(speed_from(shares.iter().rev(), 1_999, 2_000), 100.0);
}

#[test]
fn a_block_that_counts_is_credited_once_and_a_lost_block_credits_nobody() {
    let folder = folder();
    let path = record_in(folder.path());
    {
        let record = PoolRecord::open(&path, 100).expect("a new record");
        let first = record
            .add_block(found(7, "aa"))
            .expect("the block is recorded");
        assert_eq!(first.state, BlockState::Waiting);
        record
            .add_block(found(8, "bb"))
            .expect("the block is recorded");
        assert_eq!(record.waiting_blocks().len(), 2);
        // What a block still waiting paid an address itself is told apart.
        assert_eq!(record.waiting_in_blocks("ANN"), 120);
        assert_eq!(record.account("BEN", 50).0, Account::default());

        let decided = record
            .decide(7, "aa", true, 20, "reward-of-7")
            .expect("the record is written")
            .expect("the block was waiting");
        assert_eq!(decided.state, BlockState::Confirmed);
        assert_eq!(decided.decided_at_height, 20);
        // A block already decided is left as it is.
        assert_eq!(record.decide(7, "aa", true, 21, "reward-of-7"), Ok(None));
        assert_eq!(record.decide(7, "aa", false, 21, ""), Ok(None));

        let lost = record
            .decide(8, "bb", false, 22, "")
            .expect("the record is written")
            .expect("the block was waiting");
        assert_eq!(lost.state, BlockState::Lost);
        assert!(record.waiting_blocks().is_empty());
    }
    // All of it is in the file.
    let record = PoolRecord::open(&path, 200).expect("the record again");
    assert_eq!(
        record.account("ANN", 50).0,
        Account {
            earned: 60,
            in_block: 60,
            ..Account::default()
        }
    );
    assert_eq!(
        record.account("BEN", 50).0,
        Account {
            earned: 40,
            owed: 40,
            ..Account::default()
        }
    );
    let view = record.view(50, 200, 10);
    assert_eq!(
        (view.blocks_found, view.confirmed, view.lost, view.waiting),
        (2, 1, 1, 0)
    );
    assert_eq!((view.earned, view.in_block, view.owed), (100, 60, 40));
    // The newest block first.
    assert_eq!(view.blocks[0].height, 8);
    // BEN is owed and is not mining: he is listed all the same.
    assert_eq!(view.addresses.len(), 1);
    assert_eq!(view.addresses[0].address, "BEN");
    // What the block paid the pool's address is a coin the pool may spend.
    let coins = record.coins();
    assert_eq!(coins.len(), 1);
    assert_eq!(
        (coins[0].txid.as_str(), coins[0].index, coins[0].units),
        ("reward-of-7", 1, 40)
    );
}

#[test]
fn a_block_that_was_never_placed_is_taken_out_of_the_record() {
    let folder = folder();
    let path = record_in(folder.path());
    {
        let record = PoolRecord::open(&path, 100).expect("a new record");
        record
            .add_block(found(7, "aa"))
            .expect("the block is recorded");
        record.drop_block(7, "zz"); // another block: nothing happens
        assert_eq!(record.waiting_blocks().len(), 1);
        record.drop_block(7, "aa");
        assert!(record.waiting_blocks().is_empty());
        assert_eq!(record.view(50, 100, 10).blocks_found, 0);
    }
    let record = PoolRecord::open(&path, 200).expect("the record again");
    assert_eq!(record.view(50, 200, 10).blocks_found, 0);
}

#[test]
fn the_page_lists_those_mining_by_their_work_and_then_those_owed() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 0).expect("a new record");
    record
        .add_block(found(7, "aa"))
        .expect("the block is recorded");
    record
        .decide(7, "aa", true, 20, "reward-of-7")
        .expect("written");
    record.add_share("CAT", 10, 1_000, 50).expect("a share");
    assert!(!record.has_shares_other_than("CAT"));
    record.add_share("DAN", 30, 1_100, 50).expect("a share");
    record.add_share("CAT", 10, 1_200, 50).expect("a share");
    assert!(record.has_shares_other_than("CAT"));

    let view = record.view(50, 1_200, 10);
    let listed: Vec<(&str, i64, i64)> = view
        .addresses
        .iter()
        .map(|line| (line.address.as_str(), line.work, line.last_share))
        .collect();
    assert_eq!(
        listed,
        vec![("DAN", 30, 1_100), ("CAT", 20, 1_200), ("BEN", 0, 0)]
    );
    assert_eq!(view.window_work, 50);
    assert_eq!(view.shares, 3);
    // 50 of work in the last ten minutes.
    assert_eq!(view.speed, 50.0 / 600.0);
}

#[test]
fn shares_no_block_could_reach_are_forgotten_and_the_window_is_kept() {
    let folder = folder();
    let path = record_in(folder.path());
    {
        let record = PoolRecord::open(&path, 0).expect("a new record");
        // At a difficulty of 1 the window is 2 of work and 8 is kept. A
        // share is added every ten seconds; the record is looked over at
        // the five hundredth, which is added at 4,990.
        for place in 0..500 {
            record.add_share("ANN", 1, place * 10, 1).expect("a share");
        }
        // Those of the last ten minutes are all kept: from 4,390 on.
        assert_eq!(record.shares_held(), 61);
        assert_eq!(record.account("ANN", 1).1, 2);
    }
    let record = PoolRecord::open(&path, 5_000).expect("the record again");
    assert_eq!(record.shares_held(), 61);
    assert_eq!(record.add_share("ANN", 1, 5_000, 1), Ok(500));
}

#[test]
fn a_record_with_something_in_it_that_cannot_be_read_is_not_opened() {
    let folder = folder();
    let path = record_in(folder.path());
    {
        let record = PoolRecord::open(&path, 100).expect("a new record");
        record
            .add_block(found(7, "aa"))
            .expect("the block is recorded");
        record
            .decide(7, "aa", true, 20, "reward-of-7")
            .expect("written");
    }
    // BEN's account is overwritten with something that is no account. The
    // Go program opens such a record and takes BEN to be owed nothing.
    {
        let accounts: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new("accounts");
        let database = redb::Database::create(&path).expect("the file");
        let writing = database.begin_write().expect("a writing");
        writing
            .open_table(accounts)
            .expect("the table")
            .insert(b"BEN".as_slice(), b"{}".as_slice())
            .expect("written");
        writing.commit().expect("kept");
    }
    match PoolRecord::open(&path, 200) {
        Err(OpenError::Damaged { reason, .. }) => {
            assert_eq!(reason, "the account of BEN cannot be read")
        }
        other => panic!(
            "the record was opened, or refused for another reason: {:?}",
            other.err()
        ),
    }
}

#[test]
fn a_file_of_another_kind_is_not_taken_for_a_record_and_is_left_as_it_is() {
    let folder = folder();
    let path = record_in(folder.path());
    let other = b"a file some other program wrote, a good deal longer than nothing".repeat(200);
    std::fs::write(&path, &other).expect("the file");
    assert!(matches!(
        PoolRecord::open(&path, 100),
        Err(OpenError::CannotOpen { .. })
    ));
    assert_eq!(std::fs::read(&path).expect("the file"), other);
}

#[test]
fn a_record_one_pool_holds_is_not_opened_by_another() {
    let folder = folder();
    let path = record_in(folder.path());
    let _held = PoolRecord::open(&path, 100).expect("a new record");
    assert!(matches!(
        PoolRecord::open(&path, 100),
        Err(OpenError::InUse(_))
    ));
}

#[test]
fn a_block_in_the_record_is_not_recorded_again_and_so_not_counted_twice() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    record
        .add_block(found(7, "aa"))
        .expect("the block is recorded");
    record
        .decide(7, "aa", true, 20, "reward-of-7")
        .expect("written");
    // The Go program writes the block over the one it holds, as waiting,
    // and it would be counted again when its time came.
    assert!(record.add_block(found(7, "aa")).is_err());
    assert!(record.waiting_blocks().is_empty());
    assert_eq!(record.decide(7, "aa", true, 30, "reward-of-7"), Ok(None));
    assert_eq!(record.account("BEN", 50).0.owed, 40);
    assert_eq!(record.view(50, 100, 10).blocks_found, 1);
    // A block without a height or a hash could not be read back.
    assert!(record.add_block(found(0, "aa")).is_err());
    assert!(record.add_block(found(8, "")).is_err());
}

#[test]
fn a_file_of_this_programs_that_is_no_pools_record_is_not_written_into() {
    let folder = folder();
    let path = record_in(folder.path());
    // A chain file has tables called `blocks` and `meta` too.
    let meta: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new("meta");
    {
        let database = redb::Database::create(&path).expect("the file");
        let writing = database.begin_write().expect("a writing");
        writing
            .open_table(meta)
            .expect("the table")
            .insert(b"height".as_slice(), b"0000000000000007".as_slice())
            .expect("written");
        writing.commit().expect("kept");
    }
    assert!(matches!(
        PoolRecord::open(&path, 100),
        Err(OpenError::CannotOpen { .. })
    ));
    let database = redb::Database::create(&path).expect("the file");
    let reading = redb::ReadableDatabase::begin_read(&database).expect("a reading");
    let shares: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new("shares");
    assert!(reading.open_table(shares).is_err());
    let meta = reading.open_table(meta).expect("the table");
    assert!(
        redb::ReadableTable::get(&meta, b"kind".as_slice())
            .expect("read")
            .is_none()
    );
}
