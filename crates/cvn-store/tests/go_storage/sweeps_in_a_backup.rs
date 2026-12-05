//! Translated from the tests of held_fifth_test.go, small_coin_sweep_test.go,
//! small_coin_outside_review_test.go, small_coin_review_test.go and
//! reward_outputs_test.go that end by making a backup of the chain and giving
//! it the quick check (`check_chain_file`) and the full check
//! (`full_check`). They were left out of the translations in `cvn-core`,
//! which cannot make a backup.
//!
//! As in the Go tests, damage is done to a copy of the good file. Where the Go
//! test spoils the node's own file too, it is done through the node, behind
//! its back (`put_at`).
//!
//! Three things differ from the Go tests, and none changes what is tested:
//!
//! - Where a Go test alters the backup in place, the alteration is made to a
//!   copy of it (`altered_copy_of`), so one backup can serve several
//!   alterations.
//! - Where the Go test reads the coin records through the open database
//!   (`everyStoredCoin`, `theCoinOf`, `wantCoin`, `nothingCreatedOrLost`,
//!   `sweepRecordOf`), the helpers here read them from the node's own file.
//! - A node that has been given a coin by hand cannot be mined on from the
//!   copy of the chain held in memory (it does not hold that coin), so the
//!   blocks after such a change are built from what the node itself holds
//!   (`mine_on_the_node`).

use std::collections::HashSet;

use cvn_core::amount::{Amount, MAX_AMOUNT_UNITS, format_units};
use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER};
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER, TX_MAX_OUTPUTS};
use cvn_core::json::GoList;
use cvn_core::records::{
    coin_from_json, coin_json, height_key, swept_from_json, swept_json, vault_json,
};
use cvn_core::transfer::{Coin, coin_key};
use cvn_core::wallet::{
    SpendableCoin, build_signed_renewal, build_signed_transfer, sign_transfer, wallet_input,
};
use cvn_core::wire::{Block, Output, Transaction};
use cvn_store::Table;
use cvn_store::check::{CheckError, FileReport, check_chain_file};
use redb::ReadableTable;

use crate::backups::backup_of;
use crate::common::{NoRandomX, TestKey, cvn, generate_key_pair, mined, test_address};
use crate::file_check::{COINS, SWEEPS, VAULT, altered_copy_of, get, put};
use crate::full_check::full_check;
use crate::node::{TestNode, start_sweep_node, start_test_node};

// ---------------------------------------------------------------------------
// What the Go tests' helpers do, read from the node's own file
// ---------------------------------------------------------------------------

/// What is done to the coins of a copy: given how many coins have been
/// changed so far and a coin, it says whether it changed that coin.
type Change<'a> = Box<dyn FnMut(usize, &mut Coin) -> bool + 'a>;

/// Every coin the node holds, by name (Go: `everyStoredCoin`).
fn every_stored_coin(node: &TestNode) -> std::collections::BTreeMap<String, Coin> {
    node.node().coins().expect("the coins can be read")
}

/// The one coin an address holds, with its name. Fails the test if the
/// address holds none or several (Go: `theCoinOf`).
fn the_coin_of(node: &TestNode, address: &str) -> (String, Coin) {
    let found: Vec<(String, Coin)> = every_stored_coin(node)
        .into_iter()
        .filter(|(_, coin)| coin.recipient.trim() == address.trim())
        .collect();
    assert!(
        found.len() == 1,
        "{address} holds {} coins, want one",
        found.len()
    );
    found.into_iter().next().expect("one coin")
}

/// Fails the test unless the address's one coin has this amount, this much
/// set aside and this age (Go: `wantCoin`).
fn want_coin(node: &TestNode, when: &str, address: &str, amount: i64, held: i64, age: i64) {
    let (_, coin) = the_coin_of(node, address);
    assert!(
        coin.amount.units() == amount && coin.held_units == held && coin.age == age,
        "{when}: the coin holds {} with {} set aside, age {}; want {} with {} set aside, age {}",
        format_units(coin.amount.units()),
        format_units(coin.held_units),
        coin.age,
        format_units(amount),
        format_units(held),
        age
    );
}

/// Every coin, with what is set aside on it, and the vault together are
/// exactly what has been issued (Go: `nothingCreatedOrLost`).
fn nothing_created_or_lost(node: &TestNode, when: &str) {
    let height = node.tip().height;
    let coins: i64 = every_stored_coin(node)
        .values()
        .map(Coin::spend_units)
        .sum();
    let vault = node.node().vault_units();
    let issued: i64 = (1..=height)
        .map(|at| node.network().block_reward_units(at))
        .sum();
    assert!(
        coins + vault == issued,
        "{when} (block {height}): coins {} and vault {} make {}, but {} has been issued",
        format_units(coins),
        format_units(vault),
        format_units(coins + vault),
        format_units(issued)
    );
}

/// Whether the sweep of the block at `height` recorded the coin, and whether
/// as kept (Go: `sweepRecordOf`).
fn sweep_record_of(node: &TestNode, height: i64, key: &str) -> (bool, bool) {
    let records = node
        .node()
        .sweep_records(height)
        .expect("the sweep's record can be read");
    match records.iter().find(|record| record.key == key) {
        Some(record) => (true, record.kept),
        None => (false, false),
    }
}

/// The coins an address can spend, read from the node's own file (Go:
/// `ListSpendableCoins`).
fn spendable_on_the_node(node: &TestNode, address: &str) -> Vec<SpendableCoin> {
    let coins = every_stored_coin(node);
    node.network().spendable_coins_among(
        coins.iter().map(|(key, coin)| (key.as_str(), coin)),
        address,
        &HashSet::new(),
    )
}

/// A block on the node's newest block, built from what the node holds, with
/// a reward that pays `outputs` if the test chooses them and otherwise the
/// whole allowance to `miner` (Go: `mineTestBlock`, and `mineTestBlockPaying`
/// of reward_outputs_test.go). `fee_units` is what its transfers pay.
fn mine_on_the_node(
    node: &TestNode,
    timestamp: i64,
    miner: &str,
    outputs: Option<Vec<Output>>,
    transfers: &[Transaction],
    fee_units: i64,
) -> Block {
    let tip = node.tip();
    let height = tip.height + 1;
    let network = node.network();
    let outputs = outputs.unwrap_or_else(|| {
        let allowed = network
            .account_for_block(height, fee_units, node.node().vault_units())
            .miner_allowance_units();
        if allowed > 0 {
            vec![Output {
                recipient: miner.to_string(),
                amount: Amount::from_units(allowed),
            }]
        } else {
            Vec::new()
        }
    });
    let reward = Transaction {
        version: 1,
        id: format!("TX_COINBASE_H{height}_{}", 1_000_000 + height),
        witness: miner.to_string(),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        timestamp,
        inputs: GoList::from(Vec::new()),
        outputs: GoList::from(outputs),
        ..Transaction::default()
    };
    let mut transactions = vec![reward];
    transactions.extend_from_slice(transfers);
    mined(
        network,
        Block {
            version: 1,
            height,
            timestamp,
            prev_hash: tip.hash,
            difficulty: node
                .node()
                .next_difficulty(timestamp)
                .expect("the next difficulty is known"),
            transactions: GoList::from(transactions),
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        },
    )
}

/// Gives the node a block it has judged sound.
fn store_on_the_node(node: &mut TestNode, block: Block) {
    assert!(
        node.validates(&block),
        "block #{} failed validation: it is judged {:?}",
        block.height,
        node.judge(&block)
    );
    let height = block.height;
    if let Err(error) = node.node_mut().store(block, &NoRandomX) {
        panic!("block #{height} was not stored: {error}");
    }
}

/// Mines empty blocks on the node, from what the node itself holds, until
/// its newest block is at `height`.
fn mine_to_on_the_node(node: &mut TestNode, timestamp: &mut i64, height: i64, miner: &str) {
    while node.tip().height < height {
        *timestamp += 45;
        let block = mine_on_the_node(node, *timestamp, miner, None, &[], 0);
        store_on_the_node(node, block);
    }
}

/// A node on the network that sweeps, with `units` paid to a new address in
/// block 2, so the coin's first date is the end of block 7 and its second the
/// end of block 12. Returns the node, the date of its last block and the keys
/// of the coin's owner (Go: `aSmallCoin`).
fn a_small_coin(units: i64) -> (TestNode, i64, TestKey) {
    let (mut node, mut timestamp) = start_sweep_node();
    let payer = generate_key_pair();
    let owner = generate_key_pair();
    node.mine_next(&mut timestamp, &payer.address, &[]); // block 1
    let pay = build_signed_transfer(
        node.network(),
        &payer.private_key,
        &payer.public_key,
        &owner.address,
        units,
        0,
        &node.spendable_coins(&payer.address),
        node.shadow.now,
    )
    .expect("the wallet builds the payment");
    node.mine_next(&mut timestamp, &test_address("other"), &[pay]); // block 2
    want_coin(&node, "when made", &owner.address, units, 0, 2);
    (node, timestamp, owner)
}

/// Every coin of a copy of the file, in the order the file keeps them, with
/// the name each is kept under.
fn coins_of_a_copy(txn: &redb::WriteTransaction) -> Vec<(Vec<u8>, Coin)> {
    let table = txn.open_table(COINS).expect("the coins");
    table
        .iter()
        .expect("the coins can be read")
        .map(|entry| entry.expect("a coin"))
        .map(|(key, raw)| {
            (
                key.value().to_vec(),
                coin_from_json(raw.value()).expect("a coin that can be read"),
            )
        })
        .collect()
}

fn write_coin(txn: &redb::WriteTransaction, key: &[u8], coin: &Coin) {
    put(txn, COINS, key, coin_json(coin).as_bytes());
}

// ---------------------------------------------------------------------------
// held_fifth_test.go
// ---------------------------------------------------------------------------

/// A backup of a chain is checked by adding up its coins and its vault
/// against what was issued. What is set aside on coins is part of that sum:
/// a backup of a chain that has passed a date must pass its check, and one
/// from which a fifth has gone missing must fail it.
///
/// Go: `TestABackupCountsWhatIsSetAside`
#[test]
fn a_backup_counts_what_is_set_aside() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_next(&mut timestamp, &test_address("idle"), &[]);
    node.mine_to(&mut timestamp, 12, &test_address("idle too"));
    let set_aside: i64 = every_stored_coin(&node)
        .values()
        .map(|coin| coin.held_units)
        .sum();
    let vault = node.node().vault_units();
    assert!(
        set_aside != 0 && vault != 0,
        "set-up: the chain should have fifths set aside ({}) and coins in the vault ({})",
        format_units(set_aside),
        format_units(vault)
    );
    let folder = tempfile::tempdir().expect("a folder");
    let (path, report) = backup_of(&node, folder.path(), 7).unwrap_or_else(|error| {
        panic!("a backup of a chain with fifths set aside did not pass its own check: {error}")
    });
    assert!(
        report.coins_units + report.vault_units == 12 * cvn("50"),
        "the backup adds up to {}; want the 600 CVN issued",
        format_units(report.coins_units + report.vault_units)
    );

    // The same file with the fifth taken off one coin: coins have vanished,
    // and the check must say so.
    let network = node.network().clone();
    let altered = altered_copy_of(&path, "no-fifth.db", |txn| {
        let found = coins_of_a_copy(txn)
            .into_iter()
            .find(|(_, coin)| coin.held_units != 0);
        let (key, mut coin) = found.expect("set-up: no coin in the backup has anything set aside");
        coin.held_units = 0;
        write_coin(txn, &key, &coin);
    });
    match check_chain_file(&altered, &network, Some(&network.genesis_block().hash)) {
        Err(error) if error.to_string().contains("do not add up") => {}
        other => panic!(
            "a chain file from which a fifth set aside had been removed passed its check (err: {other:?})"
        ),
    }
}

/// A doctored backup. The check adds up the coins, so it must not be possible
/// to hide a change behind arithmetic: less than nothing set aside on a coin,
/// or figures so large that the sum goes round the clock and comes back to
/// the right total.
///
/// Go: `TestABackupWithImpossibleFiguresSetAsideFailsItsCheck`
#[test]
fn a_backup_with_impossible_figures_set_aside_fails_its_check() {
    let (mut node, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    node.mine_to(&mut timestamp, 3, &owner.address);
    node.mine_to(&mut timestamp, 12, &test_address("idle too"));
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;

    // A backup of the chain as it stands, with some of its coins changed by
    // `change`, which is given how many coins have been changed so far and
    // says whether it changed this one. The check of the result is returned.
    let doctored =
        |node: &TestNode, name: &str, mut change: Change| -> Result<FileReport, CheckError> {
            let folder = tempfile::tempdir().expect("a folder");
            let (path, _) = backup_of(node, folder.path(), 7)
                .unwrap_or_else(|error| panic!("set-up: the backup failed: {error}"));
            let mut changed = 0usize;
            let copy = altered_copy_of(&path, &format!("{name}.db"), |txn| {
                for (key, mut coin) in coins_of_a_copy(txn) {
                    if change(changed, &mut coin) {
                        changed += 1;
                        write_coin(txn, &key, &coin);
                    }
                }
            });
            assert!(changed != 0, "set-up: no coin in the backup was changed");
            check_chain_file(&copy, &network, Some(&genesis))
        };

    // Written back as it was, it passes.
    if let Err(error) = doctored(
        &node,
        "untouched",
        Box::new(|n, coin| n == 0 && coin.held_units != 0),
    ) {
        panic!("set-up: a backup written back as it was fails its check: {error}");
    }
    // One coin with less than nothing set aside, and its amount raised by as
    // much: the sum is still right.
    let result = doctored(
        &node,
        "negative",
        Box::new(|n, coin| {
            if n > 0 || coin.held_units == 0 {
                return false;
            }
            let (held, amount) = (coin.held_units, coin.amount.units());
            coin.held_units = -held;
            coin.amount = Amount::from_units(amount + 2 * held);
            true
        }),
    );
    assert!(
        result.is_err(),
        "a backup with less than nothing set aside on a coin passed its check"
    );
    // Four coins with 2^62 units more set aside on each: 2^64 in all, which
    // a plain sum in 64 bits counts as nothing.
    let result = doctored(
        &node,
        "round the clock",
        Box::new(|n, coin| {
            if n >= 4 || coin.held_units == 0 {
                return false;
            }
            coin.held_units += 1 << 62;
            true
        }),
    );
    assert!(
        result.is_err(),
        "a backup with impossible amounts set aside, which add up to the right total only by overflowing, passed its check"
    );
    // And with figures that each could be real: 128 coins with 2^57 units
    // more set aside on each (about 1,441 million CVN, less than the whole
    // supply) are 2^64 in all again. Only a sum checked at every step
    // refuses that. The owner's three coins are first split into fifty
    // each, so that there are coins enough.
    let mut split = Vec::new();
    for coin in node.spendable_coins(&owner.address) {
        let parts = TX_MAX_OUTPUTS as i64;
        let outputs: Vec<Output> = (0..TX_MAX_OUTPUTS)
            .map(|i| Output {
                recipient: test_address(&format!("part {i} of {}", coin.tx_id)),
                amount: Amount::from_units(coin.amount.units() / parts),
            })
            .collect();
        split.push(
            sign_transfer(
                &network,
                &owner.private_key,
                &owner.public_key,
                &owner.address,
                vec![wallet_input(&coin)],
                outputs,
                coin.amount.units() % parts,
                node.shadow.now,
            )
            .unwrap_or_else(|error| panic!("{error}")),
        );
    }
    assert!(
        split.len() == 3,
        "set-up: the owner holds {} coins, want 3",
        split.len()
    );
    node.mine_next(&mut timestamp, &test_address("idle too"), &split);
    let altered = std::cell::Cell::new(0usize);
    let result = doctored(
        &node,
        "each figure possible",
        Box::new(|n, coin| {
            if n >= 128 {
                return false;
            }
            coin.held_units += 1 << 57;
            altered.set(altered.get() + 1);
            true
        }),
    );
    assert!(
        altered.get() == 128,
        "set-up: {} coins were altered, want 128",
        altered.get()
    );
    assert!(
        result.is_err(),
        "a backup in which 128 coins each have a possible but false amount set aside, adding up to the right total only by overflowing, passed its check"
    );
}

/// A chain file's check works out the vault after every block and holds the
/// file to it. (Round 10, finding 1: only the newest block's vault was looked
/// at, so a file with an earlier vault figure altered passed; a node started
/// from it and then given a rival for a later block would have taken that
/// block's allowance from the altered figure, and paid out coins that were
/// never issued.)
///
/// Go: `TestAChainFileWhoseVaultWasAlteredAtAnEarlierBlockFailsItsCheck`.
/// Where Go alters the node's own file and closes and reopens the engine for
/// each check, the file is closed once and each alteration is made to a copy
/// of it; the figures put into the vault are the same.
#[test]
fn a_chain_file_whose_vault_was_altered_at_an_earlier_block_fails_its_check() {
    let mut node = start_test_node("devnet");
    let miner = test_address("miner");
    let mut timestamp = node.network().genesis_timestamp + 100;
    // Block 1 claims 40 of its 50 CVN, leaving 10 in the vault.
    timestamp += 45;
    let first = node.mine_test_block(timestamp, &miner, &[], cvn("40"));
    assert!(
        node.validates(&first) && node.store(first),
        "set-up: the block that claims less than it may was refused"
    );
    for _ in 0..3 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &miner, &[]);
    }
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let hash_at = |height: i64| node.node().block_at(height).expect("a block").hash;
    let (hash_1, hash_2) = (hash_at(1), hash_at(2));
    node.stop();
    if let Err(error) = check_chain_file(&node.path, &network, Some(&genesis)) {
        panic!("set-up: the chain file as the node wrote it fails its check: {error}");
    }

    let alter = |name: &str, height: i64, hash: &str, units: i64| {
        let copy = altered_copy_of(&node.path, name, |txn| {
            put(
                txn,
                VAULT,
                height_key(height).as_bytes(),
                vault_json(hash, units).as_bytes(),
            );
        });
        check_chain_file(&copy, &network, Some(&genesis))
    };
    // Block 1's vault raised to everything there can be. The newest block's
    // vault and all the coins are untouched, so the totals still add up.
    match alter("vault-1-high.db", 1, &hash_1, MAX_AMOUNT_UNITS) {
        Err(error) if error.to_string().contains("after block #1") => {}
        other => panic!(
            "a chain file whose vault after block 1 was raised to 2,100,000,000 CVN: {other:?}; want it refused, naming block 1"
        ),
    }
    // Put right, and one unit off at block 2 instead.
    if let Err(error) = alter("vault-1-right.db", 1, &hash_1, cvn("10")) {
        panic!("set-up: the file put right fails its check: {error}");
    }
    let one_too_high = cvn("10") - cvn("10") / network.economics.vault_payout_blocks + 1;
    match alter("vault-2-high.db", 2, &hash_2, one_too_high) {
        Err(error) if error.to_string().contains("after block #2") => {}
        other => panic!(
            "a chain file whose vault after block 2 is one unit too high: {other:?}; want it refused, naming block 2"
        ),
    }
}

// ---------------------------------------------------------------------------
// small_coin_sweep_test.go
// ---------------------------------------------------------------------------

/// A copy of the chain passes its checks with a small coin set aside whole in
/// it, and after that coin has been taken: the quick check that adds the
/// coins up, and the full one that works every block out again.
///
/// Go: `TestABackupWithASmallCoinSetAsideWholePassesItsChecks`
#[test]
fn a_backup_with_a_small_coin_set_aside_whole_passes_its_checks() {
    let (mut node, mut timestamp, owner) = a_small_coin(10000);
    let (key, _) = the_coin_of(&node, &owner.address);
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let mut folders = Vec::new();
    let mut backups: Vec<(&str, std::path::PathBuf)> = Vec::new();
    let mut check = |node: &TestNode, when: &'static str| {
        let folder = tempfile::tempdir().expect("a folder");
        let (path, _) = backup_of(node, folder.path(), 7)
            .unwrap_or_else(|error| panic!("{when}: a backup did not pass its own check: {error}"));
        if let Err(error) = check_chain_file(&path, &network, Some(&genesis)) {
            panic!("{when}: the backup failed the quick check: {error}");
        }
        backups.push((when, path));
        folders.push(folder);
    };

    node.mine_to(&mut timestamp, 8, &test_address("other"));
    want_coin(&node, "set-up", &owner.address, 0, 10000, 7);
    check(&node, "with the small coin set aside whole");

    node.mine_to(&mut timestamp, 13, &test_address("other"));
    assert!(
        !every_stored_coin(&node).contains_key(&key),
        "set-up: the small coin should have been taken at block 12"
    );
    check(&node, "after the small coin was taken");

    // The full check works every block out again, the sweeps with them.
    node.stop();
    for (when, path) in &backups {
        if let Err(error) = full_check(&node, path) {
            panic!("{when}: the backup failed the full check: {error}");
        }
    }
}

// ---------------------------------------------------------------------------
// small_coin_outside_review_test.go
// ---------------------------------------------------------------------------

/// The sweep marks a coin as kept when it still has an amount, and as taken
/// when it has none. A record that marks a coin with nothing but what is set
/// aside as kept is damage, as is a record of a coin worth nothing. A node that
/// passed over either would stop looking at that coin, or would carry a record
/// no other node has. The record is refused wherever it is read: on its own,
/// when a block is removed, when the next sweep looks for the coin, and in the
/// quick and the full check of a copy of the chain.
///
/// Go: `TestASweepRecordThatSaysATakenCoinWasKeptIsDamage`. The Go test runs
/// its three cases as subtests; here they run in a loop and each failure
/// names its case.
#[test]
fn a_sweep_record_that_says_a_taken_coin_was_kept_is_damage() {
    type Spoil = fn(&mut cvn_core::records::SweptCoin);
    let cases: [(&str, Spoil); 3] = [
        (
            "marked kept, with an amount of nought and all of it set aside",
            |record| record.kept = true,
        ),
        ("worth nothing, marked kept", |record| {
            record.before.amount = Amount::from_units(0);
            record.before.held_units = 0;
            record.kept = true;
        }),
        ("worth nothing, marked not kept", |record| {
            record.before.amount = Amount::from_units(0);
            record.before.held_units = 0;
            record.kept = false;
        }),
    ];
    for (name, spoil) in cases {
        let (mut node, mut timestamp, owner) = a_small_coin(10000);
        let (key, _) = the_coin_of(&node, &owner.address);
        node.mine_to(&mut timestamp, 12, &test_address("other")); // block 12 takes the coin
        let (recorded, kept) = sweep_record_of(&node, 12, &key);
        assert!(
            recorded && !kept,
            "{name}: set-up: block 12's sweep recorded the coin: {recorded}, as kept: {kept}; want recorded and not kept"
        );
        let network = node.network().clone();
        let genesis = network.genesis_block().hash;
        let folder = tempfile::tempdir().expect("a folder");
        let (path, _) = backup_of(&node, folder.path(), 7)
            .unwrap_or_else(|error| panic!("{name}: the backup failed: {error}"));

        // Spoil the coin's record in the chain and in its copy.
        let spoiled = |raw: &[u8]| -> Vec<u8> {
            let mut records = swept_from_json(raw).expect("set-up: the record can be read");
            let mut changed = false;
            for record in records.iter_mut().filter(|record| record.key == key) {
                spoil(record);
                changed = true;
            }
            assert!(
                changed,
                "{name}: set-up: block 12's sweep has no record of coin {key}"
            );
            swept_json(&records).into_bytes()
        };
        let raw = node.raw_at(Table::Sweeps, 12).expect("block 12's record");
        node.put_at(Table::Sweeps, 12, spoiled(&raw));
        let copy = altered_copy_of(&path, "spoiled.db", |txn| {
            let raw = get(txn, SWEEPS, height_key(12).as_bytes()).expect("block 12's record");
            put(txn, SWEEPS, height_key(12).as_bytes(), &spoiled(&raw));
        });

        assert!(
            node.node().sweep_records(12).is_err(),
            "{name}: the spoiled record was read as a sound one"
        );
        assert!(
            node.node().coin_before_newest(&key).is_err(),
            "{name}: block 12 was looked at as if removed, on a record that is damaged"
        );

        // Removing block 12 needs its record. It must refuse, and leave
        // the chain as it was.
        node.want_rollback_refused(11, &format!("{name}: removing block 12"));

        // One interval later the sweep looks at the coins recorded at
        // block 12. It must refuse the block that would do so.
        node.mine_to(&mut timestamp, 16, &test_address("other"));
        timestamp += 45;
        let block17 = node.mine_test_block(timestamp, &test_address("other"), &[], 0);
        assert!(
            !node.store(block17),
            "{name}: block 17 was stored although the record of block 12's sweep is damaged"
        );

        assert!(
            check_chain_file(&copy, &network, Some(&genesis)).is_err(),
            "{name}: a copy with the spoiled record passed the quick check"
        );
        node.stop();
        assert!(
            full_check(&node, &copy).is_err(),
            "{name}: a copy with the spoiled record passed the full check"
        );
    }
}

/// The program before the rule of the smallest coin left a coin of a few
/// units as it was made, with no record of it at any date. This is what is
/// said of such a node, held here so that it stays true or is seen to change:
/// the checks at start and the quick check of a copy pass; the coin is told
/// to its owner with a date already past; no later date finds it; its owner
/// can still spend it, and the new coin is then found at its own date; and the
/// full check of a copy, which works every block out again, refuses the chain.
///
/// The older program's state is made without that program. One block before
/// its date the coin's age is written as a block that did not make it, which
/// the sweep passes over, and after the block one interval later the age is
/// put right.
///
/// Go: `TestACoinTheOlderProgramPassedOverIsNotFoundAfterALateChangeOfProgram`.
/// The check a node makes of its coins at start (`storedCoinsAddUp`) is the
/// one `StoredChain::open` makes, so it is asked by starting the node again.
/// The copy of the chain in memory does not hold the coin as it was written
/// by hand, so the blocks from block 7 on are built from the node itself.
#[test]
fn a_coin_the_older_program_passed_over_is_not_found_after_a_late_change_of_program() {
    let (mut node, mut timestamp, owner) = a_small_coin(10000); // first date block 7
    let (key, _) = the_coin_of(&node, &owner.address);
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let other = test_address("other");
    let write_age = |node: &mut TestNode, age: i64| {
        let coin = Coin {
            amount: Amount::from_units(10000),
            recipient: owner.address.clone(),
            age,
            held_units: 0,
        };
        node.put(Table::Coins, key.as_bytes(), coin_json(&coin));
    };
    let not_recorded_at = |node: &TestNode, heights: &[i64]| {
        for height in heights {
            let (recorded, _) = sweep_record_of(node, *height, &key);
            assert!(
                !recorded,
                "block {height}'s sweep recorded the coin; the older program's state has no record of it"
            );
        }
    };

    node.mine_to(&mut timestamp, 6, &other);
    write_age(&mut node, 3);
    mine_to_on_the_node(&mut node, &mut timestamp, 12, &other); // past both of its dates
    write_age(&mut node, 2);
    want_coin(
        &node,
        "as the older program left it",
        &owner.address,
        10000,
        0,
        2,
    );
    not_recorded_at(&node, &[7, 12]);
    nothing_created_or_lost(&node, "as the older program left it");

    // The check a node makes of its coins at start, and a backup with its
    // quick check, pass.
    if let Err(error) = node.start_again() {
        panic!("the check at start refuses the coins as the older program left them: {error}");
    }
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).unwrap_or_else(|error| {
        panic!(
            "a backup of the chain as the older program left it did not pass its own check: {error}"
        )
    });
    if let Err(error) = check_chain_file(&backup, &network, Some(&genesis)) {
        panic!("the quick check refuses the chain as the older program left it: {error}");
    }

    // The owner is told of the coin, with a date already past.
    let coins = spendable_on_the_node(&node, &owner.address);
    assert!(
        coins.len() == 1
            && coins[0].amount.units() == 10000
            && coins[0].held_units == 0
            && coins[0].sweep_at == 7,
        "the owner is told of {coins:?}; want the one coin of 10000 units with the date of block 7"
    );

    // No later date finds it.
    mine_to_on_the_node(&mut node, &mut timestamp, 22, &other);
    want_coin(&node, "three dates on", &owner.address, 10000, 0, 2);
    not_recorded_at(&node, &[17, 22]);
    nothing_created_or_lost(&node, "three dates on");

    // It is still its owner's to spend, and the new coin has a date of its
    // own at which this program finds it.
    let renewal = build_signed_renewal(
        &network,
        &owner.private_key,
        &owner.public_key,
        0,
        &spendable_on_the_node(&node, &owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| {
        panic!("the owner could not renew the coin the older program passed over: {error}")
    });
    timestamp += 45;
    let block23 = mine_on_the_node(&node, timestamp, &other, None, &[renewal], 0);
    store_on_the_node(&mut node, block23); // block 23
    want_coin(
        &node,
        "after its owner renewed it",
        &owner.address,
        10000,
        0,
        23,
    );
    mine_to_on_the_node(&mut node, &mut timestamp, 28, &other);
    want_coin(
        &node,
        "at the new coin's date",
        &owner.address,
        0,
        10000,
        28,
    );
    nothing_created_or_lost(&node, "at the new coin's date");

    // The full check works every block out again under this program's rule,
    // which takes the coin at block 12, and so finds a coin in the file that
    // its blocks do not account for.
    node.stop();
    match full_check(&node, &backup) {
        Ok(_) => panic!(
            "the full check passed a chain file that holds a coin this program's rule took at block 12"
        ),
        Err(error) => assert!(
            error.contains("the file holds a coin") && error.contains(&key),
            "the full check refused the chain file, but not for the coin: {error}"
        ),
    }
}

// ---------------------------------------------------------------------------
// small_coin_review_test.go
// ---------------------------------------------------------------------------

/// A sweep's record marks each coin as kept or not. A coin wrongly marked as
/// not kept would never be looked at again on that node, while every sum
/// stayed right: no count of coins would show it. So the mark is held to the
/// coin beside it, and a file whose record disagrees is damaged. The quick
/// check and the full check both refuse it.
///
/// Go: `TestASweepRecordThatSaysKeptCoinsWereTakenIsDamage`. Go also asks
/// the open database to read the altered record (`loadSweepRecords`) and
/// expects a refusal; here the altered copy is opened as a node's own file
/// and asked for the record of block 7.
#[test]
fn a_sweep_record_that_says_kept_coins_were_taken_is_damage() {
    let (mut node, mut timestamp, _) = a_small_coin(10000);
    node.mine_to(&mut timestamp, 8, &test_address("other")); // block 7 swept coins and kept every one
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (path, _) = backup_of(&node, folder.path(), 7)
        .unwrap_or_else(|error| panic!("the backup failed: {error}"));
    let copy = altered_copy_of(&path, "unkept.db", |txn| {
        let raw = get(txn, SWEEPS, height_key(7).as_bytes()).expect("block 7's record");
        let mut records = swept_from_json(&raw).expect("set-up: the record can be read");
        assert!(
            !records.is_empty(),
            "set-up: block 7's sweep recorded nothing"
        );
        for record in &mut records {
            assert!(
                record.kept,
                "set-up: block 7's sweep took coin {}",
                record.key
            );
            record.kept = false;
        }
        put(
            txn,
            SWEEPS,
            height_key(7).as_bytes(),
            swept_json(&records).as_bytes(),
        );
    });
    // The altered record is not read as a sound one.
    let opened = cvn_store::StoredChain::open(&copy, network.clone())
        .unwrap_or_else(|error| panic!("set-up: the altered copy would not open: {error}"));
    assert!(
        opened.sweep_records(7).is_err(),
        "the altered record was read as a sound one"
    );
    drop(opened);
    assert!(
        check_chain_file(&copy, &network, Some(&genesis)).is_err(),
        "a file whose sweep record says its kept coins were taken passed the quick check"
    );
    node.stop();
    assert!(
        full_check(&node, &copy).is_err(),
        "a file whose sweep record says its kept coins were taken passed the full check"
    );
}

// ---------------------------------------------------------------------------
// reward_outputs_test.go
// ---------------------------------------------------------------------------

/// A block's reward in parts gives coins that are named by their place in the
/// reward, that their owners can spend like any other; what the reward left
/// unpaid went to the vault; and the chain's coins add up to exactly what has
/// been issued.
///
/// Go: `TestCoinsFromARewardInPartsAreOrdinaryCoins`. The blocks are built
/// from what the node holds (`mine_on_the_node`), as the Go helper
/// `mineTestBlockPaying` builds them.
#[test]
fn coins_from_a_reward_in_parts_are_ordinary_coins() {
    let mut node = start_test_node("devnet");
    let network = node.network().clone();
    let timestamp = network.genesis_timestamp + 100;
    let alice_key = generate_key_pair();
    let alice = alice_key.address.trim().to_string();
    let (bob, carol, dave) = (
        test_address("bob"),
        test_address("carol"),
        test_address("dave"),
    );
    let balance_of = |node: &TestNode, address: &str| -> i64 {
        node.node()
            .balances()
            .expect("the balances can be read")
            .get(address)
            .copied()
            .unwrap_or(0)
    };

    // Half a coin less than the block may pay is left unpaid.
    let allowed = network
        .account_for_block(node.tip().height + 1, 0, node.node().vault_units())
        .miner_allowance_units();
    let vault_before = node.node().vault_units();
    let outputs = vec![
        Output {
            recipient: alice.clone(),
            amount: Amount::from_units(cvn("30")),
        },
        Output {
            recipient: bob.clone(),
            amount: Amount::from_units(cvn("15")),
        },
        Output {
            recipient: carol.clone(),
            amount: Amount::from_units(allowed - cvn("45.5")),
        },
    ];
    let pool = test_address("the pool");
    let block = mine_on_the_node(&node, timestamp, &pool, Some(outputs.clone()), &[], 0);
    assert!(
        node.validates(&block),
        "a block whose reward pays three addresses was refused: {:?}",
        node.judge(&block)
    );
    let reward_id = block.transactions[0].id.clone();
    store_on_the_node(&mut node, block);
    assert!(
        balance_of(&node, &alice) == cvn("30")
            && balance_of(&node, &bob) == cvn("15")
            && balance_of(&node, &carol) == allowed - cvn("45.5")
            && balance_of(&node, &pool) == 0,
        "after the block: Alice {}, Bob {}, Carol {}, the pool {}",
        format_units(balance_of(&node, &alice)),
        format_units(balance_of(&node, &bob)),
        format_units(balance_of(&node, &carol)),
        format_units(balance_of(&node, &pool))
    );
    let gained = node.node().vault_units() - vault_before;
    assert!(
        gained >= cvn("0.5"),
        "half a coin was left unpaid and the vault gained {}",
        format_units(gained)
    );
    // Each part is a coin named by its place in the reward.
    for (index, output) in outputs.iter().enumerate() {
        let coin = node
            .node()
            .coin(&coin_key(&reward_id, index as i64))
            .expect("the coin can be read");
        assert!(
            coin.as_ref()
                .is_some_and(|coin| coin.recipient.trim() == output.recipient
                    && coin.amount.units() == output.amount.units()),
            "part {index} of the reward is not a coin of {} for {}",
            output.amount,
            output.recipient
        );
    }

    // Alice spends hers in the next block.
    let coins = spendable_on_the_node(&node, &alice);
    assert!(
        coins.len() == 1 && coins[0].tx_id == reward_id && coins[0].index == 0,
        "Alice's coins: {coins:?}"
    );
    let transfer = build_signed_transfer(
        &network,
        &alice_key.private_key,
        &alice_key.public_key,
        &dave,
        cvn("10"),
        cvn("0.01"),
        &coins,
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let next = mine_on_the_node(
        &node,
        timestamp + 45,
        &test_address("another miner"),
        None,
        &[transfer],
        cvn("0.01"),
    );
    store_on_the_node(&mut node, next);
    assert!(
        balance_of(&node, &dave) == cvn("10")
            && balance_of(&node, &alice) == cvn("19.99")
            && balance_of(&node, &bob) == cvn("15"),
        "after Alice's transfer: Dave {}, Alice {}, Bob {}",
        format_units(balance_of(&node, &dave)),
        format_units(balance_of(&node, &alice)),
        format_units(balance_of(&node, &bob))
    );
    // A copy of the chain is checked to hold exactly what has been issued.
    let folder = tempfile::tempdir().expect("a folder");
    match backup_of(&node, folder.path(), 0) {
        Err(error) => panic!("the chain does not add up after a reward in parts: {error}"),
        Ok((_, report)) => assert!(
            report.height == 2,
            "the copy checked ends at block {}",
            report.height
        ),
    }
}
