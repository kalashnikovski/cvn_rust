//! Translated from backup_test.go and backup_replay_test.go: the check that a
//! copy of a chain file is whole.
//!
//! Making, keeping and putting back backups is not ported yet, and neither is
//! the full check that works a file out again from its blocks. What is here
//! is the quick check (Go: `checkChainFile`). Where a Go test checks a backup
//! the node wrote, the node's own file is checked here after the node has
//! stopped; a backup is a copy of exactly that file.
//!
//! As in the Go tests, damage is done to a copy of the good file, with the
//! database library itself and not through a node.

use std::path::{Path, PathBuf};

use cvn_core::records::{coin_from_json, height_key};
use cvn_core::wallet::build_signed_transfer;
use cvn_store::Table;
use cvn_store::check::check_chain_file;
use redb::{ReadableTable, TableDefinition};

use crate::common::{cvn, generate_key_pair, test_address};
use crate::damaged_file::{build_chain_for_full_check, the_file_as_the_node_wrote_it_passes};
use crate::node::{TestNode, start_test_node};

type Definition = TableDefinition<'static, &'static [u8], &'static [u8]>;
/// The tables of a chain file, by the names they have in the file.
const BLOCKS: Definition = TableDefinition::new("blocks");
const COINS: Definition = TableDefinition::new("utxo");
const SPENT: Definition = TableDefinition::new("undo");
const SWEEPS: Definition = TableDefinition::new("sweeps");

/// Copies a good chain file and changes the copy (Go: `alteredCopyOf`, and
/// the `damage` function of `TestADamagedBackupIsFoundOut`).
fn altered_copy_of(
    good: &Path,
    name: &str,
    change: impl FnOnce(&redb::WriteTransaction),
) -> PathBuf {
    let path = good.with_file_name(name);
    std::fs::copy(good, &path).expect("the file can be copied");
    let database = redb::Database::open(&path).expect("the copy can be opened");
    let txn = database.begin_write().expect("the copy can be written");
    change(&txn);
    txn.commit().expect("the change can be kept");
    path
}

fn put(txn: &redb::WriteTransaction, table: Definition, key: &[u8], value: &[u8]) {
    let mut table = txn.open_table(table).expect("the table can be opened");
    table.insert(key, value).expect("the record can be written");
}

fn delete(txn: &redb::WriteTransaction, table: Definition, key: &[u8]) {
    let mut table = txn.open_table(table).expect("the table can be opened");
    table.remove(key).expect("the record can be removed");
}

fn get(txn: &redb::WriteTransaction, table: Definition, key: &[u8]) -> Option<Vec<u8>> {
    let table = txn.open_table(table).expect("the table can be opened");
    table
        .get(key)
        .expect("the table can be read")
        .map(|found| found.value().to_vec())
}

/// Five blocks to one owner, a transfer of 10 CVN with a fee of 5 in a block
/// whose miner claims 1 CVN less than it may, and one block more. The newest
/// block is 7 (Go: `buildChainForBackup`).
fn build_chain_for_backup() -> TestNode {
    let mut node = start_test_node("devnet");
    let owner = generate_key_pair();
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..5 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &owner.address, &[]);
    }
    let transfer = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("someone"),
        cvn("10"),
        cvn("5"),
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    // The miner of this block claims 1 CVN less than it may, so that the
    // vault holds something for a backup to add up.
    let modest = node.mine_test_block(
        timestamp + 45,
        &test_address("other"),
        &[transfer],
        cvn("54"),
    );
    assert!(
        node.validates(&modest) && node.store(modest),
        "a block that claimed less than it may was refused"
    );
    node.extend_test_chain(timestamp + 90, &owner.address, &[]);
    node
}

/// Go: `TestABackupIsAWholeCheckedChain`. The Go test checks the backup the
/// node writes of itself. Writing backups is not ported: the node's own file
/// is checked here, after the node has stopped.
#[test]
fn a_backup_is_a_whole_checked_chain() {
    let mut node = build_chain_for_backup();
    let tip = node.tip();
    let first = node.network().genesis_block().hash;
    node.stop();

    let report = check_chain_file(&node.path, node.network(), Some(&first))
        .unwrap_or_else(|error| panic!("the file does not pass its own check: {error}"));
    assert!(
        report.height == tip.height && report.tip_hash == tip.hash,
        "the report is of block #{}, and the chain is at #{}",
        report.height,
        tip.height
    );
    // The 1 CVN a miner left unclaimed went in; the block after paid a sliver out.
    assert!(
        report.vault_units > cvn("0.99") && report.vault_units < cvn("1"),
        "the vault holds {} units, want a little under 1 CVN",
        report.vault_units
    );
    assert_eq!(
        report.coins_units + report.vault_units,
        7 * cvn("50"),
        "what the file holds in all"
    );
    // A chain of another network, or another start, is refused.
    let other = check_chain_file(&node.path, node.network(), Some(&"ab".repeat(32)))
        .expect_err("a chain with a different first block passed");
    assert!(
        other.reason.contains("another network"),
        "a chain with a different first block gave: {other}"
    );
}

/// Go: `TestADamagedBackupIsFoundOut`.
#[test]
fn a_damaged_backup_is_found_out() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let first = network.genesis_block().hash;
    node.stop();
    let good = node.path.clone();
    let key = |height: i64| height_key(height).into_bytes();

    type Change = Box<dyn FnOnce(&redb::WriteTransaction)>;
    let cases: Vec<(&str, &str, Change)> = vec![
        // What happened in October: the part holding the coins was not there.
        (
            "no-coins.db",
            "parts of the chain are missing",
            Box::new(|txn| {
                txn.delete_table(COINS).expect("the table can be removed");
            }),
        ),
        (
            "no-blocks.db",
            "parts of the chain are missing",
            Box::new(|txn| {
                txn.delete_table(BLOCKS).expect("the table can be removed");
            }),
        ),
        (
            "hole.db",
            "block #3 is missing",
            Box::new(move |txn| delete(txn, BLOCKS, &key(3))),
        ),
        (
            "cut-short.db",
            "newest block is #7 but its last stored block is #6",
            Box::new(move |txn| delete(txn, BLOCKS, &key(7))),
        ),
        (
            "altered.db",
            "block #4 is not what its identifier says",
            Box::new(move |txn| {
                let raw = get(txn, BLOCKS, &key(4)).expect("block 4");
                let text = String::from_utf8(raw).expect("a block is text");
                assert!(
                    text.contains(r#""amount":5000000000"#),
                    "set-up: block 4 pays 50 CVN"
                );
                let altered = text.replacen(r#""amount":5000000000"#, r#""amount":5000000001"#, 1);
                put(txn, BLOCKS, &key(4), altered.as_bytes());
            }),
        ),
        (
            "coin-gone.db",
            "the coins do not add up",
            Box::new(|txn| {
                // Any coin worth something: the first block's coin is worth nothing.
                let worth_something = {
                    let table = txn.open_table(COINS).expect("the coins");
                    table
                        .iter()
                        .expect("the coins can be read")
                        .map(|entry| entry.expect("a coin"))
                        .find(|(_, raw)| {
                            coin_from_json(raw.value()).is_ok_and(|coin| coin.amount.units() > 0)
                        })
                        .map(|(name, _)| name.value().to_vec())
                        .expect("no coin found to remove")
                };
                delete(txn, COINS, &worth_something);
            }),
        ),
    ];
    for (name, want, change) in cases {
        let path = altered_copy_of(&good, name, change);
        match check_chain_file(&path, &network, Some(&first)) {
            Err(error) if error.reason.contains(want) => {}
            other => panic!("{name}: the check said {other:?}, want it to say {want:?}"),
        }
    }
    // Not a chain file at all, an empty file, and no file.
    let rubbish = good.with_file_name("rubbish.db");
    std::fs::write(&rubbish, "not a database ".repeat(500)).expect("a file of rubbish");
    let empty = good.with_file_name("empty.db");
    std::fs::write(&empty, "").expect("an empty file");
    for path in [rubbish, empty, good.with_file_name("absent.db")] {
        assert!(
            check_chain_file(&path, &network, Some(&first)).is_err(),
            "{} passed the check",
            path.display()
        );
    }
    // And the good one still passes: the check changes nothing.
    if let Err(error) = check_chain_file(&good, &network, Some(&first)) {
        panic!("the good file stopped passing: {error}");
    }
}

/// Go: `TestAChainFileWithASweepRecordMissingFailsItsChecks`. Only the quick
/// check is made; the full one is not ported.
#[test]
fn a_chain_file_with_a_sweep_record_missing_fails_its_checks() {
    let mut chain = build_chain_for_full_check();
    the_file_as_the_node_wrote_it_passes(&mut chain);
    let tip = chain.node.tip().height;
    let sweep_height = (1..=tip)
        .find(|at| {
            chain
                .node
                .node()
                .sweep_records(*at)
                .is_ok_and(|records| !records.is_empty())
        })
        .expect("set-up: no block swept anything");
    let network = chain.node.network().clone();
    chain.node.stop();
    for (name, height) in [
        ("the record of a sweep that touched coins", sweep_height),
        ("the record of a sweep that touched nothing", 1),
    ] {
        let path = altered_copy_of(&chain.node.path, "missing.db", |txn| {
            let key = height_key(height).into_bytes();
            assert!(
                get(txn, SWEEPS, &key).is_some(),
                "set-up: no sweep record at block {height}"
            );
            delete(txn, SWEEPS, &key);
        });
        assert!(
            check_chain_file(&path, &network, Some(&chain.genesis)).is_err(),
            "{name}: the quick check passed a file with a sweep record missing"
        );
    }
}

// A block names the coins it spends, so a record of spent coins that is
// missing, or is there for a block that spent nothing, is seen without
// working the chain out again: the quick check refuses it.
/// Go: `TestAChainFileWhoseRecordOfSpentCoinsDoesNotFitItsBlockFailsItsChecks`.
/// Only the quick check is made; the full one is not ported.
#[test]
fn a_chain_file_whose_record_of_spent_coins_does_not_fit_its_block_fails_its_checks() {
    let mut chain = build_chain_for_full_check();
    the_file_as_the_node_wrote_it_passes(&mut chain);
    let transfer_height = 2i64;
    let tip = chain.node.tip().height;
    // A block that spent nothing.
    let spent_on_nothing = (1..=tip)
        .find(|at| chain.node.raw_at(Table::Spent, *at).is_none())
        .expect("set-up: every block spent something");
    let network = chain.node.network().clone();
    chain.node.stop();

    type Change = Box<dyn FnOnce(&redb::WriteTransaction)>;
    let cases: Vec<(&str, Change)> = vec![
        (
            "the record of the coins a block spent deleted",
            Box::new(move |txn| delete(txn, SPENT, height_key(transfer_height).as_bytes())),
        ),
        (
            "a record of spent coins put under a block that spent nothing",
            Box::new(move |txn| {
                let raw = get(txn, SPENT, height_key(transfer_height).as_bytes())
                    .expect("set-up: no record of the coins the transfer's block spent");
                put(txn, SPENT, height_key(spent_on_nothing).as_bytes(), &raw);
            }),
        ),
    ];
    for (name, change) in cases {
        let path = altered_copy_of(&chain.node.path, "spent.db", change);
        assert!(
            check_chain_file(&path, &network, Some(&chain.genesis)).is_err(),
            "{name}: the quick check passed the file"
        );
    }
}

/// The vault recorded after a block is held to what that block and the vault
/// before it make it. This has no Go test of its own among those translated
/// (the Go one, `TestAChainFileWithRecordsAlteredButTheTotalsKeptFailsTheFullCheck`,
/// is a test of the full check). The figure is raised at a block in the
/// middle, where the sum of coins and the newest vault stays right.
#[test]
fn a_chain_file_whose_vault_was_altered_in_the_middle_fails_the_quick_check() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let first = network.genesis_block().hash;
    let block6 = node.node().block_at(6).expect("block 6");
    let vault = node.node().vault_units_after(&block6);
    assert!(vault > 0, "set-up: the vault is empty after block 6");
    node.stop();
    let path = altered_copy_of(&node.path, "vault.db", |txn| {
        let record = cvn_core::records::vault_json(&block6.hash, vault + 1);
        put(
            txn,
            TableDefinition::new("vault"),
            height_key(6).as_bytes(),
            record.as_bytes(),
        );
    });
    let refusal = check_chain_file(&path, &network, Some(&first))
        .expect_err("the quick check passed a file whose vault was altered at block 6");
    assert!(
        refusal
            .reason
            .contains("the vault's balance recorded after block #6"),
        "the check said: {refusal}"
    );
}

/// A block that names another block as its parent, with its identifier put
/// right again so that only the link is wrong. No Go test among those
/// translated tries the link by itself.
#[test]
fn a_chain_file_with_a_block_that_does_not_follow_fails_the_quick_check() {
    let mut node = build_chain_for_backup();
    let network = node.network().clone();
    let first = network.genesis_block().hash;
    let mut block5 = node.node().block_at(5).expect("block 5");
    let block3 = node.node().block_at(3).expect("block 3");
    node.stop();
    block5.prev_hash = block3.hash;
    block5.hash = cvn_core::block::block_hash(&network, &block5);
    let path = altered_copy_of(&node.path, "link.db", |txn| {
        put(
            txn,
            BLOCKS,
            height_key(5).as_bytes(),
            block5.to_json().as_bytes(),
        );
    });
    let refusal = check_chain_file(&path, &network, Some(&first))
        .expect_err("the quick check passed a file with a block that does not follow");
    assert!(
        refusal.reason.contains("block #5 does not follow block #4"),
        "the check said: {refusal}"
    );
}
