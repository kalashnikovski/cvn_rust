//! Translated from damaged_file_test.go: what a node does when its own file
//! is damaged or altered in ways that used to be taken for "nothing there": a
//! stored height that is gone or wrong, a first block that bears the right
//! identifier and nothing else right, an amount that is not written as an
//! amount. These tests make each of them and check that the node stops, or
//! refuses, and changes nothing.

use cvn_core::amount::Amount;
use cvn_core::block::{block_hash, sibling_wins};
use cvn_core::records::{coin_from_json, coin_json, height_key, spent_from_json, vault_json};
use cvn_core::transfer::{Coin, coin_key};
use cvn_core::wallet::{build_signed_renewal, build_signed_transfer, sign_transfer, wallet_input};
use cvn_core::wire::{Output, decode_stored_block};
use cvn_store::backup::restore_backup;
use cvn_store::check::check_chain_file;
use cvn_store::{StoredChain, Table};
use serde_json::json;

use crate::backups::{backup_of, file_digest};
use crate::common::{
    NoRandomX, cvn, generate_key_pair, start_test_chain, sum_block_work, test_address,
};
use crate::file_check::{BLOCKS, META, altered_copy_of, get, put};
use crate::full_check::full_check;
use crate::node::{TABLES, TestNode, start_sweep_node, start_test_node, start_test_node_with};

// ---------------------------------------------------------------------------
// What these tests share
// ---------------------------------------------------------------------------

type Change = fn(&mut TestNode);

/// The four ways the stored height can be wrong on a chain whose blocks go to
/// 3 (Go: `heightEntryCases`).
fn height_entry_cases() -> [(&'static str, Change); 4] {
    [
        ("the entry is deleted", |node| {
            node.delete(Table::Meta, b"height")
        }),
        ("the entry is not a number", |node| {
            node.put(Table::Meta, b"height", "damaged")
        }),
        ("the entry is lowered to block 1", |node| {
            node.put(Table::Meta, b"height", height_key(1))
        }),
        ("the entry is raised to block 9", |node| {
            node.put(Table::Meta, b"height", height_key(9))
        }),
    ]
}

/// Removes every record of one table, behind the node's back.
fn delete_every(node: &mut TestNode, table: Table) {
    let keys = node.node().raw_keys(table).expect("the file can be read");
    for key in keys {
        node.delete(table, key);
    }
}

/// The keys of the coins that hold an amount, in the order the file keeps
/// them (Go: `coinsWorthSomething`).
fn coins_worth_something(node: &TestNode) -> Vec<String> {
    node.node()
        .raw_keys(Table::Coins)
        .expect("the file can be read")
        .into_iter()
        .filter(|key| {
            node.raw(Table::Coins, key)
                .and_then(|raw| coin_from_json(&raw).ok())
                .is_some_and(|coin| coin.amount.units() > 1)
        })
        .map(|key| String::from_utf8_lossy(&key).into_owned())
        .collect()
}

/// Go: `readCoinRecord`.
fn read_coin_record(node: &TestNode, key: &str) -> Coin {
    let raw = node
        .raw(Table::Coins, key)
        .unwrap_or_else(|| panic!("coin {key} is not there"));
    coin_from_json(&raw).unwrap_or_else(|_| panic!("coin {key} cannot be read"))
}

/// Go: `writeCoinRecord`.
fn write_coin_record(node: &mut TestNode, key: &str, coin: &Coin) {
    node.put(Table::Coins, key, coin_json(coin));
}

/// Starts a chain and mines blocks 1 to 3 (Go: `aChainOfThree`).
pub(crate) fn a_chain_of_three() -> TestNode {
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    for i in 0..3 {
        node.mine_next(&mut timestamp, &test_address(&format!("miner{i}")), &[]);
    }
    node
}

/// A chain closed and what it was (Go: `fullCheckChain`). The node is left
/// running.
pub(crate) struct FullCheckChain {
    pub(crate) node: TestNode,
    pub(crate) genesis: String,
}

/// Mines a chain on a network that sweeps every five blocks. Block 1 claims
/// 40 of its 50 CVN, so the vault is not empty. Block 2 holds a signed
/// transfer, so it has a record of the coin it spent. The chain goes on to
/// block 14, so that coins are swept, and swept a second time (Go:
/// `buildChainForFullCheck`).
pub(crate) fn build_chain_for_full_check() -> FullCheckChain {
    let (mut node, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    timestamp += 45;
    let first = node.mine_test_block(timestamp, &owner.address, &[], cvn("40"));
    assert!(
        node.validates(&first) && node.store(first),
        "set-up: the block that claims less than it may was refused"
    );
    let pay = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("10"),
        0,
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    node.mine_next(&mut timestamp, &test_address("other"), &[pay]);
    node.mine_to(&mut timestamp, 14, &test_address("other"));

    let transfer_height = 2;
    let spent = node
        .raw_at(Table::Spent, transfer_height)
        .and_then(|raw| spent_from_json(&raw).ok())
        .unwrap_or_default();
    assert!(
        !spent.is_empty(),
        "set-up: block {transfer_height} has no record of the coins it spent"
    );
    let tip = node.tip();
    assert!(
        (1..=tip.height).any(|at| {
            node.node()
                .sweep_records(at)
                .is_ok_and(|records| !records.is_empty())
        }),
        "set-up: no block swept anything"
    );
    assert!(node.node().vault_units() > 0, "set-up: the vault is empty");
    let genesis = node.network().genesis_block().hash;
    FullCheckChain { node, genesis }
}

/// Fails the test unless the chain file passes the check of a file. It is the
/// guard that makes a failure after an alteration mean something. The node is
/// stopped for the check and started again after it (Go:
/// `theFileAsTheNodeWroteItPasses`, which makes both checks of a closed
/// file; only the quick check is ported).
pub(crate) fn the_file_as_the_node_wrote_it_passes(chain: &mut FullCheckChain) {
    chain.node.stop();
    if let Err(error) =
        check_chain_file(&chain.node.path, chain.node.network(), Some(&chain.genesis))
    {
        panic!("set-up: the chain file as the node wrote it fails its check: {error}");
    }
    chain
        .node
        .start_again()
        .expect("set-up: the node starts on the file it wrote");
}

/// Rewrites the "amount" of the coin that sits under `field` in the first
/// element of a JSON list (a record of spent or swept coins) as text that is
/// not a number (Go: `spoilAmountIn`).
fn spoil_amount_in(raw: &[u8], field: &str) -> Vec<u8> {
    let mut list: serde_json::Value = serde_json::from_slice(raw)
        .unwrap_or_else(|error| panic!("set-up: the record cannot be changed ({error})"));
    let entries = list
        .as_array_mut()
        .filter(|entries| !entries.is_empty())
        .expect("set-up: the record has no entries");
    assert!(
        entries[0].get(field).is_some_and(|coin| coin.is_object()),
        "set-up: the first entry of the record has no coin under {field:?}"
    );
    entries[0][field]["amount"] = json!("not-a-number");
    serde_json::to_vec(&list).expect("the record can be written")
}

/// Block 1 pays the owner, block 2 spends that coin, and the chain goes on
/// to `height` (Go: `chainWithOneTransfer`).
fn chain_with_one_transfer(height: i64) -> (TestNode, i64) {
    let (mut node, mut timestamp) = start_sweep_node();
    let owner = generate_key_pair();
    node.mine_next(&mut timestamp, &owner.address, &[]);
    let pay = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("10"),
        0,
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    node.mine_next(&mut timestamp, &test_address("other"), &[pay]);
    node.mine_to(&mut timestamp, height, &test_address("other"));
    (node, timestamp)
}

/// A chain on the network that sweeps every 5 blocks, with a coin made at
/// block 1 and swept at block 6. The tip is block `height` (6 or more) (Go:
/// `sweepChainWithASweepAt6`).
fn sweep_chain_with_a_sweep_at_6(height: i64) -> (TestNode, i64) {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_next(&mut timestamp, &test_address("idle"), &[]);
    node.mine_to(&mut timestamp, height, &test_address("other"));
    match node.node().sweep_records(6) {
        Ok(records) if !records.is_empty() => {}
        other => panic!("set-up: block 6 swept nothing ({other:?})"),
    }
    (node, timestamp)
}

// ---------------------------------------------------------------------------
// The stored height
// ---------------------------------------------------------------------------

// A. At start, a height that is missing or wrong stops the node and the file
// is let go.
/// Go: `TestANodeThatStartsOnAFileWithAMissingOrWrongHeightStopsAndLetsTheFileGo`.
#[test]
fn a_node_that_starts_on_a_file_with_a_missing_or_wrong_height_stops_and_lets_the_file_go() {
    for (name, change) in height_entry_cases() {
        let mut node = start_test_node("devnet");
        let mut timestamp = node.network().genesis_timestamp + 100;
        for _ in 0..3 {
            node.mine_next(&mut timestamp, &test_address("miner"), &[]);
        }
        change(&mut node);

        // The node stops and starts again on the same file. It must stop with
        // "database damaged" and let the file go.
        node.must_refuse_to_start(name);
    }
}

// B. While the node runs, a height changed underneath it is refused, not
// followed.
/// Go: `TestARunningNodeWhoseStoredHeightIsChangedRefusesBlocksAndRollbacksAndChangesNothing`.
#[test]
fn a_running_node_whose_stored_height_is_changed_refuses_blocks_and_rollbacks_and_changes_nothing()
{
    // The entry raised to block 9 is tried at start only (test A).
    for (name, change) in &height_entry_cases()[..3] {
        let mut node = start_test_node("devnet");
        let genesis_timestamp = node.network().genesis_timestamp;
        let mut timestamp = genesis_timestamp + 100;

        // Block 1 is mined first and a rival for it that has a lower
        // identifier, both while the first block is the tip.
        timestamp += 45;
        let block1 = node.mine_test_block(timestamp, &test_address("m1"), &[], 0);
        let mut attempt = 0;
        let rival = loop {
            let candidate = node.mine_test_block(
                genesis_timestamp + 10 + attempt,
                &test_address("rival"),
                &[],
                0,
            );
            if candidate.hash < block1.hash {
                break candidate;
            }
            attempt += 1;
        };
        assert!(node.store(block1), "{name}: set-up: block 1 was not stored");
        node.mine_next(&mut timestamp, &test_address("m2"), &[]);
        node.mine_next(&mut timestamp, &test_address("m3"), &[]);
        timestamp += 45;
        let next = node.mine_test_block(timestamp, &test_address("m4"), &[], 0);
        assert!(
            node.validates(&next),
            "{name}: set-up: the next block does not pass validation on the sound chain"
        );

        change(&mut node);
        let before = node.state();

        assert!(
            !node.store(next),
            "{name}: the next block on the tip was stored though the stored height cannot be trusted"
        );
        node.want_nothing_changed(
            &before,
            &format!("{name}: after the next block was offered"),
        );

        assert!(
            !node.store(rival),
            "{name}: a rival for block 1 was stored though the stored height cannot be trusted"
        );
        node.want_nothing_changed(
            &before,
            &format!("{name}: after the rival for block 1 was offered"),
        );

        node.want_rollback_refused(1, &format!("{name}: the rollback to block 1"));
    }
}

// ---------------------------------------------------------------------------
// The stored first block
// ---------------------------------------------------------------------------

/// Go: `TestTheStoredFirstBlockIsHeldToThisNetworksInEveryPart`. The Go test
/// asks `checkStoredGenesis` on a chain that is open. Here the node stops and
/// is started again, which makes that check and the others of the start.
#[test]
fn the_stored_first_block_is_held_to_this_networks_in_every_part() {
    let cases: [(&str, Change, bool); 4] = [
        ("a sound chain passes", |_| {}, false),
        (
            "a first block that cannot be decoded",
            |node| node.put_at(Table::Blocks, 0, "{"),
            true,
        ),
        (
            "a first block that is gone",
            |node| node.delete_at(Table::Blocks, 0),
            true,
        ),
        (
            "a first block with the right identifier and an altered date",
            |node| {
                let raw = node.raw_at(Table::Blocks, 0).expect("the first block");
                let mut first: serde_json::Value =
                    serde_json::from_slice(&raw).expect("the first block can be read");
                let date = first["timestamp"]
                    .as_i64()
                    .expect("the first block has a date");
                first["timestamp"] = json!(date + 1000);
                node.put_at(
                    Table::Blocks,
                    0,
                    serde_json::to_vec(&first).expect("the block can be written"),
                );
            },
            true,
        ),
    ];
    for (name, change, refused) in cases {
        let mut node = start_test_node("devnet");
        let timestamp = node.network().genesis_timestamp + 145;
        node.extend_test_chain(timestamp, &test_address("miner"), &[]);
        if let Err(error) = node.start_again() {
            panic!("{name}: set-up: a sound chain fails the check: {error}");
        }
        change(&mut node);
        let started = node.start_again();
        if refused {
            assert!(
                started.is_err(),
                "{name}: the check passed a first block that is not this network's"
            );
        } else if let Err(error) = started {
            panic!("{name}: the check refused a sound chain: {error}");
        }
    }
}

// ---------------------------------------------------------------------------
// A coin whose amount is not written as an amount
// ---------------------------------------------------------------------------

// E. A coin whose amount is not written as an amount.
/// Go: `TestABlockThatReachesACoinWithAnUnreadableAmountIsNotStoredAndChangesNothing`.
#[test]
fn a_block_that_reaches_a_coin_with_an_unreadable_amount_is_not_stored_and_changes_nothing() {
    let (mut node, mut timestamp) = start_sweep_node();
    let alice = test_address("alice-sweep");
    let block1 = node.mine_next(&mut timestamp, &alice, &[]); // alice's coin is due at height 6
    node.mine_to(&mut timestamp, 5, &test_address("miner"));
    let key = coin_key(&block1.transactions[0].id, 0);

    // Only the amount is spoilt, so that the record still decodes.
    let bad = format!(r#"{{"amount":"not-a-number","recipient":{alice:?},"age":1}}"#);
    node.put(Table::Coins, &key, bad);

    // Block 6 reaches alice's sweep date.
    timestamp += 45;
    let block6 = node.mine_test_block(timestamp, &test_address("miner"), &[], 0);
    assert!(node.validates(&block6), "set-up: block 6 failed validation");
    let before = node.state();
    assert!(
        !node.store(block6),
        "block 6 was stored though a coin due at it has an unreadable amount"
    );
    node.want_nothing_changed(&before, "after block 6 was refused");
}

/// Go: `TestAChainFileWithACoinWhoseAmountIsNotANumberIsRefused`. The Go test
/// damages a copy of the closed file. Here the file is damaged while the node
/// runs and then closed, and only the quick check is made.
#[test]
fn a_chain_file_with_a_coin_whose_amount_is_not_a_number_is_refused() {
    let mut chain = build_chain_for_full_check();
    the_file_as_the_node_wrote_it_passes(&mut chain);

    let node = &mut chain.node;
    let key = coins_worth_something(node)[0].clone();
    let coin = read_coin_record(node, &key);
    let raw = node.raw(Table::Coins, &key).expect("the coin is there");
    let mut fields: serde_json::Value =
        serde_json::from_slice(&raw).expect("the coin can be read as JSON");
    // An amount that is not a number is read as nought. What the coin held is
    // put under "held", so that the coins still add up and only the amount
    // itself is wrong.
    fields["amount"] = json!("not-a-number");
    fields["held"] = json!(coin.spend_units());
    node.put(
        Table::Coins,
        &key,
        serde_json::to_vec(&fields).expect("the coin can be written"),
    );
    node.stop();
    assert!(
        check_chain_file(&node.path, node.network(), Some(&chain.genesis)).is_err(),
        "the quick check let in a file with a coin whose amount is not a number"
    );
}

// ---------------------------------------------------------------------------
// The newest block
// ---------------------------------------------------------------------------

/// Go: `TestANewestBlockThatCannotBeReadStopsEveryBlockAndASyncPass`. Only the
/// part about blocks is translated. The sync pass that follows in the Go test
/// is left out: the sync pass is not ported yet.
#[test]
fn a_newest_block_that_cannot_be_read_stops_every_block_and_a_sync_pass() {
    let mut node = start_test_node("devnet");
    let genesis_timestamp = node.network().genesis_timestamp;
    let genesis = node.node().block_at(0).expect("the first block");
    let mut timestamp = genesis_timestamp + 100;
    node.extend_test_chain(timestamp, &test_address("m1"), &[]);
    timestamp += 45;
    node.extend_test_chain(timestamp, &test_address("m2"), &[]);

    let next_on_block2 = node.mine_test_block(timestamp + 45, &test_address("m3"), &[], 0);

    // A longer branch is built in another chain.
    let mut peer = start_test_chain("devnet");
    let mut peer_chain = vec![genesis];
    let mut peer_time = genesis_timestamp + 120;
    for h in 1..=4 {
        peer_time += 45;
        peer_chain.push(peer.extend_test_chain(peer_time, &test_address(&format!("p{h}")), &[]));
    }

    // Block 2 cannot be read, and the stored height still says 2.
    node.put_at(Table::Blocks, 2, "{corrupt");

    let tip = node.tip();
    assert!(
        tip.height == 0 && tip.hash.is_empty(),
        "with the newest block unreadable the tip is #{} {:?}; want an empty block",
        tip.height,
        tip.hash
    );
    assert!(
        !node.validates(&next_on_block2),
        "block 3 passed validation though block 2 cannot be read"
    );
    assert!(
        !node.validates(&peer_chain[1]),
        "a sound block 1 passed validation though block 2 cannot be read"
    );
}

// H. A file that has lost its blocks is not given a new first block.
/// Go: `TestANodeThatStartsOnAFileWithNoBlocksButCoinsOrAHeightStopsAndLetsTheFileGo`.
#[test]
fn a_node_that_starts_on_a_file_with_no_blocks_but_coins_or_a_height_stops_and_lets_the_file_go() {
    // A chain of 3 whose blocks are all gone and whose coins are left.
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..3 {
        node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    }
    delete_every(&mut node, Table::Blocks);
    node.must_refuse_to_start("a chain of 3 whose blocks are all gone and whose coins are left");

    // A file with no blocks and no coins and only a height. The Go test makes
    // a new file with only these tables. Here a file is emptied of every
    // record but the height, which is then set to block 3.
    let mut node = start_test_node("devnet");
    for (_, table) in TABLES {
        delete_every(&mut node, table);
    }
    node.put(Table::Meta, b"height", height_key(3));
    node.must_refuse_to_start("a file with no blocks and no coins and only a height");

    // A new empty file starts and holds the first block at height 0.
    let network = start_test_node("devnet").network().clone();
    let folder = tempfile::tempdir().expect("a folder for the test");
    let path = folder.path().join("new.chain");
    std::fs::File::create(&path).expect("an empty file");
    let started = StoredChain::open(&path, network.clone())
        .unwrap_or_else(|error| panic!("a new empty file did not start: {error}"));
    assert_eq!(started.height(), 0, "the height");
    let first = started.block_at(0).unwrap_or_default();
    assert_eq!(
        first.hash,
        network.genesis_block().hash,
        "block 0 is {:.12}, want this network's first block",
        first.hash
    );
}

// I. The newest block cannot be read.
/// Go: `TestANodeThatStartsOnAFileWhoseNewestBlockCannotBeReadStopsAndLetsTheFileGo`.
#[test]
fn a_node_that_starts_on_a_file_whose_newest_block_cannot_be_read_stops_and_lets_the_file_go() {
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..3 {
        node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    }
    node.put_at(Table::Blocks, 3, "{");
    node.must_refuse_to_start("the newest block cannot be read");
}

// While the node runs, an unreadable newest block stops the next block and a
// rival for the newest height alike.
/// Go: `TestARunningNodeWhoseNewestBlockCannotBeReadStoresNeitherTheNextBlockNorARival`.
#[test]
fn a_running_node_whose_newest_block_cannot_be_read_stores_neither_the_next_block_nor_a_rival() {
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..2 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    // Block 3, and a rival for it with a lower identifier, both built while
    // block 2 is the tip.
    timestamp += 45;
    let block3 = node.mine_test_block(timestamp, &test_address("m3"), &[], 0);
    let mut attempt = 1;
    let rival = loop {
        let candidate = node.mine_test_block(timestamp + attempt, &test_address("rival"), &[], 0);
        if candidate.hash < block3.hash {
            break candidate;
        }
        attempt += 1;
    };
    assert!(node.store(block3), "set-up: block 3 was not stored");
    let next = node.mine_test_block(timestamp + 45, &test_address("m4"), &[], 0);

    node.put_at(Table::Blocks, 3, "{");
    let before = node.state();
    assert!(
        !node.store(next),
        "the next block was stored on a newest block that cannot be read"
    );
    node.want_nothing_changed(&before, "after the next block was offered");
    assert!(
        !node.store(rival),
        "a rival was stored in place of a newest block that cannot be read"
    );
    node.want_nothing_changed(&before, "after the rival was offered");
}

// ---------------------------------------------------------------------------
// A record of coins with an amount that is not an amount
// ---------------------------------------------------------------------------

// J. A record of coins with an amount that is not an amount.
/// Go: `TestARollbackIsRefusedWhenARecordOfSpentCoinsHoldsAnUnreadableAmount`.
#[test]
fn a_rollback_is_refused_when_a_record_of_spent_coins_holds_an_unreadable_amount() {
    let (mut node, _) = chain_with_one_transfer(2);
    let raw = node
        .raw_at(Table::Spent, 2)
        .expect("set-up: block 2 has no record of the coins it spent");
    node.put_at(Table::Spent, 2, spoil_amount_in(&raw, "record"));
    node.want_rollback_refused(
        1,
        "with a spent coin's amount unreadable in block 2's record",
    );
}

/// Go: `TestARollbackIsRefusedWhenASweepRecordHoldsAnUnreadableAmount`.
#[test]
fn a_rollback_is_refused_when_a_sweep_record_holds_an_unreadable_amount() {
    let (mut node, _) = sweep_chain_with_a_sweep_at_6(6);
    let raw = node
        .raw_at(Table::Sweeps, 6)
        .expect("block 6's sweep record");
    node.put_at(Table::Sweeps, 6, spoil_amount_in(&raw, "before"));
    node.want_rollback_refused(
        5,
        "with a swept coin's amount unreadable in block 6's record",
    );
}

/// Go: `TestABlockThatNeedsASweepRecordWithAnUnreadableAmountIsNotStored`.
#[test]
fn a_block_that_needs_a_sweep_record_with_an_unreadable_amount_is_not_stored() {
    let (mut node, mut timestamp) = sweep_chain_with_a_sweep_at_6(10);
    let raw = node
        .raw_at(Table::Sweeps, 6)
        .expect("block 6's sweep record");
    node.put_at(Table::Sweeps, 6, spoil_amount_in(&raw, "before"));
    // Block 11 sweeps again the coins that block 6 swept.
    timestamp += 45;
    let block11 = node.mine_test_block(timestamp, &test_address("other"), &[], 0);
    assert!(
        node.validates(&block11),
        "set-up: block 11 fails validation on its own, so this test would prove nothing about the save"
    );
    let before = node.state();
    assert!(
        !node.store(block11),
        "block 11 was stored though the record of the sweep it follows holds an unreadable amount"
    );
    node.want_nothing_changed(&before, "after the refused block");
}

// K. A first block whose payment has an amount that is not an amount. Its
// identifier does not change, since an unreadable amount is hashed as nought.
/// Rewrites the amount of the first block's payment as text that is not an
/// amount (Go: `spoilFirstBlocksAmount`).
fn spoil_first_blocks_amount(raw: &[u8]) -> Vec<u8> {
    let mut block: serde_json::Value =
        serde_json::from_slice(raw).expect("the first block can be read");
    assert!(
        block["transactions"][0]["outputs"]
            .as_array()
            .is_some_and(|outputs| !outputs.is_empty()),
        "set-up: the first block's transaction has no output to change"
    );
    block["transactions"][0]["outputs"][0]["amount"] = json!("x");
    serde_json::to_vec(&block).expect("the block can be written")
}

/// Go: `TestAFirstBlockWithAnUnreadableAmountIsNotThisNetworksFirstBlock`.
#[test]
fn a_first_block_with_an_unreadable_amount_is_not_this_networks_first_block() {
    // The stored first block of an open chain. Here the node is started
    // again, which makes the check of the stored first block.
    let mut node = start_test_node("devnet");
    let timestamp = node.network().genesis_timestamp + 145;
    node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    let raw = node.raw_at(Table::Blocks, 0).expect("the first block");
    node.put_at(Table::Blocks, 0, spoil_first_blocks_amount(&raw));
    let first = decode_stored_block(&node.raw_at(Table::Blocks, 0).expect("the first block"))
        .expect("the spoilt first block can be read");
    assert_eq!(
        block_hash(node.network(), &first),
        first.hash,
        "set-up: the identifier changed; this test needs it to stay"
    );
    assert!(
        node.start_again().is_err(),
        "the check passed a first block with an amount that is not an amount"
    );

    // A chain file: the full check refuses it.
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    the_file_as_the_node_wrote_it_passes(&mut chain);
    chain.node.stop();
    let altered = altered_copy_of(&chain.node.path, "altered-first-amount.db", |txn| {
        let raw = get(txn, BLOCKS, height_key(0).as_bytes()).expect("the first block");
        put(
            txn,
            BLOCKS,
            height_key(0).as_bytes(),
            &spoil_first_blocks_amount(&raw),
        );
    });
    assert!(
        full_check(&chain.node, &altered).is_err(),
        "the full check let in a file whose first block has an amount that is not an amount"
    );
}

// L. The node's memory says the newest block is 2 and the file says 3.
/// Go: `TestARollbackIsRefusedWhenTheNodesMemoryAndTheFileDisagreeAboutTheNewestBlock`.
/// The Go test sets the node's height in memory to 2 while the file says 3.
/// The height of a `StoredChain` cannot be set, so the same disagreement is
/// made from the file side: the node holds block 2, and the file is given
/// block 3 and says 3.
#[test]
fn a_rollback_is_refused_when_the_nodes_memory_and_the_file_disagree_about_the_newest_block() {
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..2 {
        node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    }
    timestamp += 45;
    let block3 = node.mine_test_block(timestamp, &test_address("miner"), &[], 0);
    node.put_at(Table::Blocks, 3, block3.to_json());
    node.put(Table::Meta, b"height", height_key(3));
    assert_eq!(node.node().height(), 2, "set-up: the node's memory");

    // The rollback to block 1 is refused, and nothing changes.
    let before = node.state();
    let removed = node.roll_back_to(1);
    assert!(
        removed.is_empty(),
        "{} block(s) were removed; want the rollback refused",
        removed.len()
    );
    node.want_nothing_changed(&before, "after the refused rollback");
    assert!(
        node.raw_at(Table::Blocks, 3).is_some(),
        "block 3 was taken off though the rollback was refused"
    );
}

// ---------------------------------------------------------------------------
// The coins must belong to the blocks, a total of work must have every block
// behind it, and a backup's height must be written the way a node writes it
// ---------------------------------------------------------------------------

// M. Coins that do not belong to the blocks of the file.
/// Go: `TestANodeThatStartsOnAFileWhoseCoinsDoNotAddUpToTheBlocksStopsAndLetsTheFileGo`.
#[test]
fn a_node_that_starts_on_a_file_whose_coins_do_not_add_up_to_the_blocks_stops_and_lets_the_file_go()
{
    // A coin of an old block 3 is left after a rollback to block 1.
    let mut node = a_chain_of_three();
    let tip = node.tip();
    let key = coin_key(&tip.transactions[0].id, 0);
    let coin_raw = node
        .raw(Table::Coins, &key)
        .filter(|raw| !raw.is_empty())
        .expect("set-up: block 3's coin is not there");
    let removed = node.roll_back_to(1);
    assert_eq!(
        removed.len(),
        2,
        "set-up: {} blocks were removed, want 2",
        removed.len()
    );
    // The coin of the block that is gone comes back.
    node.put(Table::Coins, &key, coin_raw);
    node.must_refuse_to_start("a coin of an old block 3 is left after a rollback to block 1");

    // A coin is deleted from a sound chain.
    let mut node = a_chain_of_three();
    let key = coins_worth_something(&node)[0].clone();
    node.delete(Table::Coins, &key);
    node.must_refuse_to_start("a coin is deleted from a sound chain");

    // A coin's amount is raised by one unit.
    let mut node = a_chain_of_three();
    let key = coins_worth_something(&node)[0].clone();
    let mut coin = read_coin_record(&node, &key);
    coin.amount = Amount::from_units(coin.amount.units() + 1);
    write_coin_record(&mut node, &key, &coin);
    node.must_refuse_to_start("a coin's amount is raised by one unit");

    // A KNOWN LIMIT, kept here so that it is not forgotten. The start only
    // holds the coins to the sum of what has been issued. A coin given to
    // another address leaves that sum as it was, so the node starts. Only the
    // full check of a chain file (replayChainFile) finds it.
    let mut node = a_chain_of_three();
    let key = coins_worth_something(&node)[0].clone();
    let mut coin = read_coin_record(&node, &key);
    coin.recipient = test_address("a thief");
    write_coin_record(&mut node, &key, &coin);
    if let Err(error) = node.start_again() {
        panic!(
            "a coin given to another address with the totals unchanged: the node refused a file whose totals are right: {error}"
        );
    }
}

// N. A total of work that has a block it cannot read behind it.
/// Go: `TestATotalOfWorkIsWorkedOutFromEveryBlockOrNotAtAll`. The Go test asks
/// `sumChainWorkFromBlocks`, which has no door of its own here. The records of
/// total work are deleted first, so that `work_through` has only the blocks
/// to go by.
#[test]
fn a_total_of_work_is_worked_out_from_every_block_or_not_at_all() {
    let mut node = a_chain_of_three();
    delete_every(&mut node, Table::Work);

    // A sound chain gives the work of every block added.
    let blocks: Vec<_> = (0..=3)
        .map(|height| node.node().block_at(height).expect("a block of the chain"))
        .collect();
    let got = node
        .node()
        .work_through(3)
        .unwrap_or_else(|error| panic!("a sound chain gives no total: {}", error.0));
    assert_eq!(
        got,
        sum_block_work(&blocks),
        "the total is {got}, want {}",
        sum_block_work(&blocks)
    );

    // A block in the middle that is gone is an error.
    node.delete_at(Table::Blocks, 2);
    assert!(
        node.node().work_through(3).is_err(),
        "a total was given with block 2 missing"
    );

    // A block in the middle that cannot be decoded is an error.
    node.put_at(Table::Blocks, 2, "{");
    assert!(
        node.node().work_through(3).is_err(),
        "a total was given with block 2 unreadable"
    );
}

/// Go: `TestANodeWithNoRecordOfTotalWorkForItsTipAndAnUnreadableBlockStoresNothingAndDoesNotStart`.
#[test]
fn a_node_with_no_record_of_total_work_for_its_tip_and_an_unreadable_block_stores_nothing_and_does_not_start()
 {
    let mut node = a_chain_of_three();
    let timestamp = node.tip().timestamp + 45;
    let next = node.mine_test_block(timestamp, &test_address("m4"), &[], 0);
    node.put_at(Table::Blocks, 2, "{");
    node.delete_at(Table::Work, 3);
    let before = node.state();
    assert!(
        !node.store(next),
        "a block was stored though the total of work behind it cannot be worked out"
    );
    node.want_nothing_changed(&before, "after the refused block");

    node.must_refuse_to_start("no record of total work for the tip and an unreadable block");
}

/// Go: `TestANodeWithOnlyTheRecordOfTotalWorkForItsTipGoneStartsAndHasTheSameTotal`.
#[test]
fn a_node_with_only_the_record_of_total_work_for_its_tip_gone_starts_and_has_the_same_total() {
    let mut node = a_chain_of_three();
    let before = node
        .node()
        .total_work()
        .unwrap_or_else(|error| panic!("set-up: {}", error.0));
    assert!(before > 0, "set-up: the total of work is nought");
    node.delete_at(Table::Work, 3);
    if let Err(error) = node.start_again() {
        panic!("the node refused a sound file whose record of total work was gone: {error}");
    }
    let after = node
        .node()
        .total_work()
        .unwrap_or_else(|error| panic!("the total of work cannot be worked out: {}", error.0));
    assert_eq!(after, before, "the total of work is {after}, was {before}");
}

// O. A backup whose height is written as 3 and not as the 16 digits a node
// writes is refused by every check, and a restore leaves the chain file alone.
/// Go: `TestABackupWhoseHeightIsNotWrittenAsANodeWritesItIsRefusedAndNeverRestored`.
#[test]
fn a_backup_whose_height_is_not_written_as_a_node_writes_it_is_refused_and_never_restored() {
    let mut node = start_test_node("devnet");
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..3 {
        node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    }
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 0).expect("a backup");
    node.stop();

    let altered = altered_copy_of(&backup, "unpadded-height.db", |txn| {
        put(txn, META, b"height", b"3");
    });
    assert!(
        check_chain_file(&altered, &network, Some(&genesis)).is_err(),
        "the quick check let in a backup whose height is written as 3"
    );
    assert!(
        full_check(&node, &altered).is_err(),
        "the full check let in a backup whose height is written as 3"
    );
    let before = file_digest(&node.path);
    match restore_backup(
        &altered,
        &node.path,
        "chain.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| node.shadow.now,
        &mut |_| {},
    ) {
        Ok(_) => panic!("a backup whose height is written as 3 was restored"),
        Err(error) => assert!(error.contains("nothing was changed"), "{error}"),
    }
    assert_eq!(
        file_digest(&node.path),
        before,
        "a refused restore changed the chain file"
    );
    // The node's own file, with its height changed so, is refused at start
    // as well (this is not in the Go test).
    node.start_again()
        .expect("the node starts on the file it wrote");
    node.put(Table::Meta, b"height", "3");
    node.must_refuse_to_start("a height written as 3");
}

// P. A coin that cannot be read is taken for no coin when a transfer is
// checked, so a sound block that spends it is refused, and the chain stays
// where it is.
/// Go: `TestASoundBlockThatSpendsACoinThatCannotBeReadIsRefusedAndTheTipDoesNotMove`.
#[test]
fn a_sound_block_that_spends_a_coin_that_cannot_be_read_is_refused_and_the_tip_does_not_move() {
    let mut node = start_test_node("devnet");
    let owner = generate_key_pair();
    let timestamp = node.network().genesis_timestamp + 100;
    let block1 = node.extend_test_chain(timestamp, &owner.address, &[]);
    let transfer = build_signed_transfer(
        node.network(),
        &owner.private_key,
        &owner.public_key,
        &test_address("dest"),
        cvn("49"),
        cvn("1"),
        &node.spendable_coins(&owner.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    let valid_block = node.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);

    // The coin is spoilt in the file; the block is left as it was.
    let key = coin_key(&block1.transactions[0].id, 0);
    node.put(Table::Coins, &key, "{corrupt");

    assert!(
        !node.validates(&valid_block),
        "validation accepted a block whose input coin cannot be read"
    );
    assert!(
        !node.store(valid_block),
        "the store stored a block whose input coin cannot be read"
    );
    assert_eq!(node.tip().height, 1, "the tip moved; want #1");
    // The lookup says there is no such coin, and does not make one up.
    assert!(
        !matches!(node.node().coin(&key), Ok(Some(_))),
        "the lookup found a coin whose record cannot be read"
    );
}

// ---------------------------------------------------------------------------
// A chain built only by valid sequences
// ---------------------------------------------------------------------------

/// Stops the node, starts it again on the same file and checks that the tip,
/// the total of work and the vault are as they were. With `delete_work_index`
/// the records of total work are deleted first.
fn reopen_and_check(node: &mut TestNode, label: &str, delete_work_index: bool) {
    let before_tip = node.tip();
    let before_work = node
        .node()
        .total_work()
        .unwrap_or_else(|error| panic!("{label}: set-up: {}", error.0));
    let before_vault = node.node().vault_units();
    if delete_work_index {
        delete_every(node, Table::Work);
    }
    if let Err(error) = node.start_again() {
        panic!(
            "{label} (deleteWork={delete_work_index}): the node falsely refused a valid chain: {error}"
        );
    }
    let after_tip = node.tip();
    let after_work = node
        .node()
        .total_work()
        .unwrap_or_else(|error| panic!("{label}: {}", error.0));
    assert!(
        after_tip.hash == before_tip.hash && after_tip.height == before_tip.height,
        "{label}: tip mismatch after reopen: got #{} {:.12}, want #{} {:.12}",
        after_tip.height,
        after_tip.hash,
        before_tip.height,
        before_tip.hash
    );
    assert_eq!(
        after_work, before_work,
        "{label}: work mismatch after reopen: got {after_work}, want {before_work}"
    );
    assert_eq!(
        node.node().vault_units(),
        before_vault,
        "{label}: vault mismatch after reopen"
    );
}

// A node writes its file only by storing valid blocks, taking them off again,
// sweeping and the like. A file written so is never refused at start, with
// the records of total work there or wiped.
/// Go: `TestAChainBuiltOnlyByValidSequencesIsNeverRefusedAtStartOrWhenItsTotalsOfWorkAreRebuilt`.
#[test]
fn a_chain_built_only_by_valid_sequences_is_never_refused_at_start_or_when_its_totals_of_work_are_rebuilt()
 {
    let mut node = start_test_node_with("devnet", |network| {
        network.economics.epoch_blocks = 5;
        network.economics.emission_epochs = 2; // emission stops after block #10
        network.economics.sweep_interval_blocks = 4;
        network.economics.vault_payout_blocks = 5;
    });

    let alice = generate_key_pair();
    let bob = generate_key_pair();
    let mut ts = node.network().genesis_timestamp + 100;

    // Block #1: alice gets 50 CVN.
    node.extend_test_chain(ts, &alice.address, &[]);

    // Block #2: miner claims only 10 CVN (leaving 40 CVN in the vault) and alice creates
    // both a minimum-dust coin (10000) and a boundary coin (12500 -> 10000+2500 at sweep 1,
    // then 10000+0 at sweep 2) sent to bob while keeping her remaining coin.
    ts += 45;
    // Built and not used, as in the Go test.
    let _tx_split = build_signed_transfer(
        node.network(),
        &alice.private_key,
        &alice.public_key,
        &bob.address,
        12500,
        10000,
        &node.spendable_coins(&alice.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the transfer could not be built: {error}"));
    let ts2 = ts;
    // Replace outputs to hold 10000 dust, 12500 boundary, and change to alice with 10000 fee.
    let coins_a = node.spendable_coins(&alice.address);
    let signed_split = sign_transfer(
        node.network(),
        &alice.private_key,
        &alice.public_key,
        &alice.address,
        vec![wallet_input(&coins_a[0])],
        vec![
            Output {
                recipient: bob.address.clone(),
                amount: Amount::from_units(10000),
            },
            Output {
                recipient: bob.address.clone(),
                amount: Amount::from_units(12500),
            },
            Output {
                recipient: alice.address.clone(),
                amount: Amount::from_units(coins_a[0].amount.units() - 32500),
            },
        ],
        10000,
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the split could not be signed: {error}"));
    let b2 = node.mine_test_block(ts2, &test_address("underclaim"), &[signed_split], cvn("10"));
    assert!(
        node.validates(&b2) && node.store(b2),
        "failed storing underclaimed block #2"
    );

    // Blocks #3..#6: triggers sweep 1 at #5 (for #1) and #6 (for #2, touching 12500 + alice change, leaving 10000 dust alone).
    for h in 3..=6 {
        ts += 45;
        node.extend_test_chain(ts, &test_address(&format!("m{h}")), &[]);
    }
    reopen_and_check(&mut node, "after sweep 1 at #6", false);
    reopen_and_check(
        &mut node,
        "after sweep 1 at #6 with chainwork deleted",
        true,
    );

    // Spend alice's swept coin (with held units > 0) in block #7 to reclaim her held fifth.
    let alice_held: i64 = node
        .spendable_coins(&alice.address)
        .iter()
        .map(|coin| coin.held_units)
        .sum();
    assert!(
        alice_held > 0,
        "set-up: expected alice to hold swept fifth after block #6"
    );
    ts += 45;
    let reclaim = build_signed_renewal(
        node.network(),
        &alice.private_key,
        &alice.public_key,
        cvn("0.01"),
        &node.spendable_coins(&alice.address),
        node.shadow.now,
    )
    .unwrap_or_else(|error| panic!("the renewal could not be built: {error}"));
    node.extend_test_chain(ts, &test_address("m7"), &[reclaim]);

    // Blocks #8..#12: crosses sweep 2 for block #2 (#10) and emission end (#10 -> #11/#12 have 0 new emission).
    for h in 8..=12 {
        ts += 45;
        node.extend_test_chain(ts, &test_address(&format!("m{h}")), &[]);
    }
    // Sibling tip replacement at #12: build two blocks at height 12 on parent #11,
    // ensure the second beats the first (lower hash at same work), store loser then winner.
    node.roll_back_to(11);
    reopen_and_check(
        &mut node,
        "immediately after rollback to #11 across post-emission",
        false,
    );

    let cand1 = node.mine_test_block(ts, &test_address("sib1"), &[], 0);
    let mut nonce_try = 0;
    let cand2 = loop {
        let c = node.mine_test_block(ts, &test_address(&format!("sib2-{nonce_try}")), &[], 0);
        if sibling_wins(&c, &cand1) {
            break c;
        }
        nonce_try += 1;
    };
    assert!(
        node.validates(&cand1) && node.store(cand1),
        "failed storing sibling candidate 1"
    );
    assert!(
        node.validates(&cand2) && node.store(cand2),
        "failed storing winning sibling candidate 2"
    );
    reopen_and_check(&mut node, "after sibling tip replacement at #12", true);

    // Advance until vault shrinks below VaultPayoutBlocks so allowance == 0 (empty coinbase outputs).
    for h in 13..=25 {
        ts += 45;
        let b = node.mine_test_block(ts, &test_address("late"), &[], 0);
        let empty = b.transactions[0].outputs.is_empty();
        assert!(
            node.validates(&b) && node.store(b),
            "failed post-emission block #{h}"
        );
        if empty {
            break;
        }
    }
    reopen_and_check(&mut node, "post-emission", false);
    reopen_and_check(&mut node, "post-emission with chainwork wiped", true);

    // Full backup check + quick check must also pass on this chain.
    let folder = tempfile::tempdir().expect("a folder");
    let (backup_path, _) = backup_of(&node, folder.path(), 0)
        .unwrap_or_else(|error| panic!("writeBackup failed on healthy complex chain: {error}"));
    let genesis = node.network().genesis_block().hash;
    node.stop();
    if let Err(error) = check_chain_file(&backup_path, node.network(), Some(&genesis)) {
        panic!("checkChainFile failed on healthy complex chain: {error}");
    }
    if let Err(error) = full_check(&node, &backup_path) {
        panic!("replayChainFile failed on healthy complex chain: {error}");
    }
    // The file itself, too, after the node has stopped.
    if let Err(error) = check_chain_file(&node.path, node.network(), Some(&genesis)) {
        panic!("check_chain_file failed on healthy complex chain: {error}");
    }
}

// At start the coins and the vault must add up to what has been issued, and a
// coin must be readable.
/// Go: `TestANodeThatStartsOnAFileWhoseVaultOrSetAsideFigureOrCoinIsWrongStopsAndLetsTheFileGo`.
#[test]
fn a_node_that_starts_on_a_file_whose_vault_or_set_aside_figure_or_coin_is_wrong_stops_and_lets_the_file_go()
 {
    let setup_chain_with_sweep_and_vault = || -> TestNode {
        let (mut node, mut ts) = start_sweep_node();
        ts += 45;
        let b1 = node.mine_test_block(ts, &test_address("m1"), &[], cvn("40")); // 10 CVN to vault
        assert!(node.validates(&b1) && node.store(b1), "failed storing b1");
        for _ in 2..=6 {
            node.mine_next(&mut ts, &test_address("m"), &[]);
        }
        node
    };

    // deleted vault entry at tip
    let mut node = setup_chain_with_sweep_and_vault();
    let tip = node.tip();
    node.delete_at(Table::Vault, tip.height);
    node.must_refuse_to_start("deleted vault entry at tip");

    // altered vault balance at tip
    let mut node = setup_chain_with_sweep_and_vault();
    let tip = node.tip();
    let vault = node.node().vault_units();
    node.put_at(Table::Vault, tip.height, vault_json(&tip.hash, vault + 1));
    node.must_refuse_to_start("altered vault balance at tip");

    // held_units raised by one unit
    let mut node = setup_chain_with_sweep_and_vault();
    let key = coins_worth_something(&node)[0].clone();
    let mut coin = read_coin_record(&node, &key);
    coin.held_units += 1;
    write_coin_record(&mut node, &key, &coin);
    node.must_refuse_to_start("held_units raised by one unit");

    // corrupt utxo JSON record
    let mut node = setup_chain_with_sweep_and_vault();
    let key = coins_worth_something(&node)[0].clone();
    node.put(Table::Coins, &key, "{corrupt");
    node.must_refuse_to_start("corrupt utxo JSON record");
}
