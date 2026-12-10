//! The second outside review, part 3, F-05: five changes made on purpose
//! to this crate that no test caught. Four have a test here; each was seen
//! to fail with the change made, and the change was then taken out again.
//!
//! The fifth has none. It left out the call that has the system write a
//! copied file through to the disk (`sync_all` in `copy_file`). Whether
//! that was done cannot be asked of the system afterwards: the file reads
//! the same either way, and only a machine that loses its power in that
//! moment shows the difference.

use cvn_core::records::height_key;
use cvn_store::Table;
use cvn_store::backup::backup_name_prefix;
use cvn_store::check::check_chain_file;

use crate::backups::backup_of;
use crate::common::cvn;
use crate::file_check::{BLOCKS, altered_copy_of, build_chain_for_backup, put};

/// "M05": a coin is never kept under a name longer than a record's name
/// may be. A coin's name is made of the transfer that made it and its
/// place there, so it is never empty, and one too long can only come out
/// of a file damaged twice over: a block that names such a coin as spent,
/// and a record of what the block spent that agrees with it. When that
/// block is taken off, the coin would be put back under that name.
#[test]
fn a_coin_is_not_put_back_under_a_name_too_long_to_be_one() {
    // A name as long as a name may be is taken, and one byte more is not.
    for (extra, taken) in [(0usize, true), (1, false)] {
        let mut node = build_chain_for_backup();
        // Block 6 holds the transfer, so it has a record of what it spent.
        let record =
            String::from_utf8(node.raw_at(Table::Spent, 6).expect("set-up: a record")).unwrap();
        let (_, rest) = record
            .split_once("{\"key\":\"")
            .expect("set-up: a coin's name");
        let (name, _) = rest.split_once('"').expect("set-up: the name's end");
        let (made_by, _) = name
            .rsplit_once('_')
            .expect("set-up: a transfer and a place");
        let block =
            String::from_utf8(node.raw_at(Table::Blocks, 6).expect("set-up: block 6")).unwrap();
        assert!(block.contains(made_by), "set-up: the block names the coin");

        let long = "a".repeat(32_768 - (name.len() - made_by.len()) + extra);
        node.put_at(Table::Spent, 6, record.replace(made_by, &long));
        node.put_at(Table::Blocks, 6, block.replace(made_by, &long));
        let said = node.node_mut().roll_back_to(5);
        if taken {
            assert_eq!(
                said.map(|removed| removed.len()),
                Ok(2),
                "set-up: a name of 32,768 bytes"
            );
            continue;
        }
        let refusal = said.expect_err("a coin was put back under a name of 32,769 bytes");
        assert!(
            refusal.0.contains("a name too long to be one"),
            "it was refused another way: {}",
            refusal.0
        );
    }
}

/// "M06": a block that spent nothing has no record of spending, whatever
/// lay under its height before it was stored.
#[test]
fn a_block_that_spends_nothing_leaves_no_record_of_spending_under_its_height() {
    let mut node = build_chain_for_backup();
    let tip = node.tip();
    let stale = node.raw_at(Table::Spent, 6).expect("set-up: a record");
    node.put_at(Table::Spent, tip.height + 1, &stale);
    let next = node.extend_test_chain(tip.timestamp + 45, &crate::common::test_address("m"), &[]);
    assert_eq!(
        next.transactions.len(),
        1,
        "set-up: a block of its reward alone"
    );
    assert_eq!(
        node.raw_at(Table::Spent, next.height),
        None,
        "the record that lay there is still there"
    );
}

/// "M13": a backup whose snapshot cannot be written leaves nothing behind
/// under the name it was being written under. The snapshot is made to fail
/// by holding that file open as a database, which no two may do at once.
#[test]
fn a_backup_whose_snapshot_fails_leaves_no_file_half_written() {
    let node = build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let partial = folder
        .path()
        .join(format!("{}.writing", backup_name_prefix(&node.path)));
    let held = redb::Database::create(&partial).expect("the file held open");
    let refusal = backup_of(&node, folder.path(), 7).expect_err("a backup was made");
    assert!(
        refusal.contains("the snapshot could not be written"),
        "it failed another way: {refusal}"
    );
    drop(held);
    assert!(!partial.exists(), "the file half written was left");
    assert_eq!(
        std::fs::read_dir(folder.path()).unwrap().count(),
        0,
        "something was left in the folder"
    );
}

/// "M25": a file whose block pays its miner more than the block may is
/// refused in those words. The block is a real one, mined to pay 1 CVN too
/// much, written over the block the node stored at that height.
#[test]
fn a_chain_file_whose_block_pays_more_than_it_may_fails_the_quick_check() {
    let mut node = build_chain_for_backup();
    let tip = node.tip();
    let miner = crate::common::test_address("greedy");
    let greedy = node.mine_test_block(tip.timestamp + 45, &miner, &[], cvn("51"));
    assert!(!node.validates(&greedy), "set-up: the block is taken");
    let honest = node.extend_test_chain(tip.timestamp + 45, &miner, &[]);
    assert_eq!(honest.height, greedy.height, "set-up");
    let network = node.network().clone();
    let first = network.genesis_block().hash;
    node.stop();
    let path = altered_copy_of(&node.path, "greedy.db", |txn| {
        put(
            txn,
            BLOCKS,
            height_key(greedy.height).as_bytes(),
            greedy.to_json().as_bytes(),
        );
    });
    let refusal = check_chain_file(&path, &network, Some(&first))
        .expect_err("the quick check passed a file whose newest block pays too much");
    assert!(
        refusal.reason.contains(&format!(
            "block #{} pays more than it is allowed",
            greedy.height
        )),
        "the check said: {refusal}"
    );
}
