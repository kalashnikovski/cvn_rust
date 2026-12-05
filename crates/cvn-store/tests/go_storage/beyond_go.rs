//! Tests the Go program does not have.
//!
//! The first four were added because a deliberate fault put into the Rust
//! code went unseen by every translated test (see `PORTING.md`, "Storage,
//! broken on purpose"). The Go tests have the same gaps: two of their checks
//! hide each other, and three cases are never tried. What these tests demand
//! is what the Go code does, read from `sweep.go`, `vault.go` and
//! `database_core.go`.
//!
//! The next four pin what a review of the finished code found (see
//! `PORTING.md`, "Storage, read by a reviewer").
//!
//! The last three hold odd things the Go program does that are mended in
//! the Rust program alone, on Nikola's word, where the mend shows only on a
//! damaged file (numbers 24, 27 and 28 in `PARITY.md`). Each fails without
//! its mend.

use cvn_core::block::block_work;
use cvn_core::chain::{StoreError, Verdict};
use cvn_core::records::{swept_from_json, swept_json, vault_json, work_json};
use cvn_core::transfer::{BlockRuleError, TransferError, coin_key};
use cvn_core::wire::Block;
use cvn_store::Table;

use crate::common::NoRandomX;
use crate::common::{cvn, generate_key_pair, signed_test_transfer, test_address};
use crate::node::{TestNode, start_sweep_node, start_test_node};

/// A chain on the network that sweeps every five blocks, with a coin made at
/// block 1 and swept at block 6, and the newest block at `height`.
fn chain_with_a_sweep_at_6(height: i64) -> (TestNode, i64) {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_next(&mut timestamp, &test_address("idle"), &[]);
    node.mine_to(&mut timestamp, height, &test_address("other"));
    let swept = node
        .node()
        .sweep_records(6)
        .expect("block 6's sweep record");
    assert!(!swept.is_empty(), "set-up: block 6 swept nothing");
    (node, timestamp)
}

/// The three ways a record of a sweep can be damaged that the translated
/// tests do not tell apart. In the Go tests the only spoilt sweep record has
/// an amount that is not a number; that one record fails two checks at once
/// (the coin is not sound, and its mark does not agree with it), so neither
/// check is shown to work by itself.
fn damaged_sweep_records(raw: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let sound = swept_from_json(raw).expect("set-up: the record can be read");
    assert!(
        sound[0].kept && sound[0].before.amount.units() > 0,
        "set-up: the first coin of the record was kept and had an amount"
    );
    // The coin is sound and is marked as not kept, though it had an amount.
    let mut wrong_mark = sound.clone();
    wrong_mark[0].kept = false;
    // The mark agrees with the coin, and the coin has less than nought set
    // aside, which no coin can have.
    let mut unsound = sound.clone();
    unsound[0].before.held_units = -1;
    vec![
        ("a record that cannot be read at all", b"{".to_vec()),
        (
            "a coin with an amount marked as not kept",
            swept_json(&wrong_mark).into_bytes(),
        ),
        (
            "a coin with less than nought set aside",
            swept_json(&unsound).into_bytes(),
        ),
    ]
}

#[test]
fn a_rollback_is_refused_whichever_way_the_record_of_a_sweep_is_damaged() {
    let (node, _) = chain_with_a_sweep_at_6(6);
    let raw = node
        .raw_at(Table::Sweeps, 6)
        .expect("block 6's sweep record");
    drop(node);
    for (name, damaged) in damaged_sweep_records(&raw) {
        let (mut node, _) = chain_with_a_sweep_at_6(6);
        assert_eq!(
            node.raw_at(Table::Sweeps, 6),
            Some(raw.clone()),
            "{name}: set-up"
        );
        node.put_at(Table::Sweeps, 6, damaged);
        node.want_rollback_refused(5, name);
    }
}

#[test]
fn a_block_is_refused_as_this_nodes_own_damage_whichever_way_the_sweep_record_it_needs_is_damaged()
{
    let (node, _) = chain_with_a_sweep_at_6(10);
    let raw = node
        .raw_at(Table::Sweeps, 6)
        .expect("block 6's sweep record");
    drop(node);
    for (name, damaged) in damaged_sweep_records(&raw) {
        let (mut node, mut timestamp) = chain_with_a_sweep_at_6(10);
        assert_eq!(
            node.raw_at(Table::Sweeps, 6),
            Some(raw.clone()),
            "{name}: set-up"
        );
        // Block 11 sweeps again the coins that block 6 swept.
        timestamp += 45;
        let block11 = node.mine_test_block(timestamp, &test_address("other"), &[], 0);
        node.put_at(Table::Sweeps, 6, damaged);
        let before = node.state();
        let refusal = node
            .try_store(block11)
            .expect_err("block 11 was stored though the record of the sweep it follows is damaged");
        assert!(
            refusal.is_own_damage(),
            "{name}: the block was refused as if it were at fault: {refusal}"
        );
        node.want_nothing_changed(&before, name);
    }
}

/// The Go tests spoil the amount of a coin that is due at a sweep and has
/// nothing set aside. Such a coin is refused twice over: its amount is not
/// an amount, and it reads as a coin worth nothing. Here the coin has
/// something set aside, so only the first check stands between it and the
/// vault: without it the sweep would take the coin off the coins and give
/// the vault what was set aside.
#[test]
fn a_block_is_refused_when_a_coin_due_at_its_sweep_has_an_unreadable_amount_and_something_set_aside()
 {
    let (mut node, mut timestamp) = start_sweep_node();
    let alice = test_address("alice-sweep");
    let block1 = node.mine_next(&mut timestamp, &alice, &[]); // alice's coin is due at height 6
    node.mine_to(&mut timestamp, 5, &test_address("miner"));
    let key = coin_key(&block1.transactions[0].id, 0);
    timestamp += 45;
    let block6 = node.mine_test_block(timestamp, &test_address("miner"), &[], 0);
    assert!(
        node.validates(&block6),
        "set-up: block 6 is not judged sound"
    );

    let bad = format!(r#"{{"amount":"not-a-number","recipient":{alice:?},"age":1,"held":5}}"#);
    node.put(Table::Coins, &key, bad);
    let before = node.state();
    let refusal = node
        .try_store(block6)
        .expect_err("block 6 was stored though a coin due at it has an unreadable amount");
    assert!(
        refusal.is_own_damage(),
        "refused as if the block were at fault: {refusal}"
    );
    node.want_nothing_changed(&before, "after block 6 was refused");
}

/// A record of the vault is written with the identifier of the block it is
/// for. One that names another block is no record of this block's vault,
/// whatever figure it holds: it may be left over from a block that stood at
/// this height before. The node must take the vault after its newest block
/// for missing, which is its own damage, and hold no block to it.
#[test]
fn a_vault_record_that_names_another_block_is_no_record_of_the_vault() {
    let build = || -> (TestNode, i64) {
        let (mut node, mut timestamp) = start_sweep_node();
        timestamp += 45;
        // The miner claims 40 of 50 CVN, so the vault holds 10.
        let first = node.mine_test_block(timestamp, &test_address("m1"), &[], cvn("40"));
        assert!(
            node.validates(&first) && node.store(first),
            "set-up: block 1"
        );
        node.mine_to(&mut timestamp, 3, &test_address("m"));
        (node, timestamp)
    };

    let (mut node, timestamp) = build();
    let tip = node.tip();
    let vault = node.node().vault_units();
    assert!(vault > 0, "set-up: the vault is empty");
    let next = node.mine_test_block(timestamp + 45, &test_address("m"), &[], 0);
    assert_eq!(node.judge(&next), Verdict::Sound, "set-up: the next block");

    // The same figure, under the name of another block.
    node.put_at(
        Table::Vault,
        tip.height,
        vault_json(&"ab".repeat(32), vault),
    );
    assert_eq!(
        node.node().vault_units(),
        0,
        "a vault record for another block was read as this block's"
    );
    let before = node.state();
    assert_eq!(
        node.judge(&next),
        Verdict::OwnDamage,
        "the next block, judged without the vault after its parent"
    );
    let refusal = node
        .try_store(next)
        .expect_err("a block was stored on a parent whose vault record is another block's");
    assert!(
        refusal.is_own_damage(),
        "refused as if the block were at fault: {refusal}"
    );
    node.want_nothing_changed(&before, "after the refused block");
    node.must_refuse_to_start("a vault record at the newest block that names another block");

    // The record put right again is all that was wrong: the node starts.
    let (mut node, _) = build();
    let tip = node.tip();
    let vault = node.node().vault_units();
    node.put_at(
        Table::Vault,
        tip.height,
        vault_json(&"ab".repeat(32), vault),
    );
    node.put_at(Table::Vault, tip.height, vault_json(&tip.hash, vault));
    if let Err(error) = node.start_again() {
        panic!("the node refused a file whose vault record was put right: {error}");
    }
}

// ---------------------------------------------------------------------------
// Found by the review of the finished storage code
// ---------------------------------------------------------------------------

/// The records that undo a block are kept under the height the block says
/// it has. A block kept under one height that says it is the block of
/// another cannot be undone: the records under its own height are another
/// block's. The whole rollback is refused.
///
/// The Go program goes by the height the block says and removes records as
/// it goes, so on this file it meets a record it has just removed and
/// refuses too. The Rust program refuses at the block itself.
#[test]
fn a_block_kept_under_one_height_that_says_it_is_another_stops_the_rollback() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_to(&mut timestamp, 10, &test_address("miner"));
    let block9 = node.raw_at(Table::Blocks, 9).expect("block 9");
    node.put_at(Table::Blocks, 8, block9);
    node.want_rollback_refused(6, "with a copy of block 9 kept under height 8");
}

/// A total of work is a 128-bit number in the Rust program and a number of
/// any size in the Go program. A record at the top of what 128 bits hold was
/// not written by a node. The next block is refused as this node's own
/// damage; the sum must not run over, and must not stop the program.
#[test]
fn a_record_of_total_work_too_large_to_add_to_is_this_nodes_own_damage() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_to(&mut timestamp, 3, &test_address("miner"));
    let tip = node.tip();
    let next = node.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);
    node.put_at(Table::Work, tip.height, work_json(&tip.hash, u128::MAX));
    let before = node.state();
    let refusal = node
        .try_store(next)
        .expect_err("a block was stored on a total of work that cannot be added to");
    assert!(
        refusal.is_own_damage(),
        "refused as if the block were at fault: {refusal}"
    );
    node.want_nothing_changed(&before, "after the refused block");
}

/// A coin read from a damaged file can hold any figure. What it gives when
/// spent is a plain sum that wraps round, as in the Go program, and the
/// block that spends the coin is judged as this node's own damage. The sum
/// must not stop the program.
#[test]
fn a_coin_with_more_set_aside_than_a_number_holds_does_not_stop_the_node() {
    let mut node = crate::node::start_test_node("devnet");
    let owner = crate::common::generate_key_pair();
    let timestamp = node.network().genesis_timestamp + 100;
    let first = node.extend_test_chain(timestamp, &owner.address, &[]);
    let transfer = cvn_core::wallet::build_signed_transfer(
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
    let block = node.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);
    assert_eq!(node.judge(&block), Verdict::Sound, "set-up: the block");

    let key = coin_key(&first.transactions[0].id, 0);
    let spoilt = format!(
        r#"{{"amount":1,"recipient":{:?},"held":{}}}"#,
        owner.address,
        i64::MAX
    );
    node.put(Table::Coins, &key, spoilt);
    assert_eq!(
        node.judge(&block),
        Verdict::OwnDamage,
        "a block that spends a coin with an impossible figure set aside"
    );
    assert!(!node.store(block), "the block was stored");
    // The sums a node shows of its coins wrap round too, and do not stop it.
    assert!(node.node().balances().is_ok());
    assert!(node.node().set_aside_units().is_ok());
}

/// The difficulty rule adds one to the height a block says it has. A stored
/// block that says it has the greatest height a number holds must not stop
/// the program: the sum wraps round, as in the Go program. What the node
/// then says of a block that stands on it was not traced through the Go
/// code; only that it says something is asked here.
#[test]
fn a_stored_block_that_says_it_has_the_greatest_height_does_not_stop_the_node() {
    let (mut node, mut timestamp) = start_sweep_node();
    node.mine_to(&mut timestamp, 2, &test_address("miner"));
    // A rival for block 3 and the block after block 3, both sound.
    let rival = node.mine_test_block(timestamp + 46, &test_address("rival"), &[], 0);
    node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    let next = node.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);

    for height in [2, 3] {
        let raw = node.raw_at(Table::Blocks, height).expect("a block");
        let mut block: serde_json::Value = serde_json::from_slice(&raw).expect("a block");
        block["current_height"] = serde_json::json!(i64::MAX);
        node.put_at(
            Table::Blocks,
            height,
            serde_json::to_vec(&block).expect("a block"),
        );
    }
    let _ = node.judge(&rival);
    let _ = node.judge(&next);
    let _ = node.node().next_difficulty(timestamp + 45);
    assert!(
        !node.store(next),
        "a block was stored on a newest block that says it is another"
    );
}

/// The Go program checks a transfer that arrives, and every waiting
/// transfer when a miner asks, inside one view of its database
/// (`GlobalBoltEngine.View` in `AdmitTransactionToMempool` and
/// `SelectMempoolTransactionsForBlock`): a block stored meanwhile is seen
/// whole or not at all. `with_coins` is that view. Here a block is stored
/// in the middle of one look, and the look goes on showing the coins as
/// they stood when it began: the coin the block spends, and not the coin
/// it makes.
#[test]
fn one_look_at_the_coins_shows_them_as_they_stood_when_it_began() {
    let mut node = start_test_node("devnet");
    let key = generate_key_pair();
    let mut timestamp = node.network().genesis_timestamp + 100;
    let paid = node.mine_next(&mut timestamp, &key.address, &[]);
    let spent = coin_key(&paid.transactions[0].id, 0);
    let transfer = signed_test_transfer(node.network(), &key, &paid.transactions[0].id, cvn("49"));
    let made = coin_key(&transfer.id, 0);
    let block = node.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);

    let chain = node.node();
    chain
        .with_coins(|lookup| {
            assert!(lookup(&spent).is_some());
            assert!(lookup(&made).is_none());
            chain
                .store(block.clone(), &NoRandomX)
                .expect("the block is stored during the look");
            assert_eq!(chain.height(), 2);
            assert!(
                lookup(&spent).is_some(),
                "the look showed a coin gone that was there when it began"
            );
            assert!(
                lookup(&made).is_none(),
                "the look showed a coin that was made after it began"
            );
        })
        .expect("the file can be looked at");
    // A look begun now shows the block.
    chain
        .with_coins(|lookup| {
            assert!(lookup(&spent).is_none());
            assert!(lookup(&made).is_some());
        })
        .expect("the file can be looked at");
}

// ---------------------------------------------------------------------------
// Odd things of the Go program, mended in the Rust program
// ---------------------------------------------------------------------------

/// Number 27 in `PARITY.md`. The Go program leaves a block "not judged"
/// when the record of its parent is there and cannot be read, as if the
/// parent were not held. Every other record the check needs and cannot read
/// makes the block this node's own damage, and now this one does too. A
/// parent that is not held at all still leaves the block "not judged".
#[test]
fn a_parent_that_is_there_and_cannot_be_read_is_this_nodes_own_damage() {
    // The parent is the newest block.
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    node.mine_to(&mut timestamp, 3, &test_address("miner"));
    let block4 = node.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);
    assert_eq!(node.judge(&block4), Verdict::Sound, "set-up: block 4");
    // Block 5 stands on a block 4 that only the copy in memory holds.
    assert!(node.shadow.store(block4.clone()), "set-up");
    let block5 = node
        .shadow
        .mine_test_block(timestamp + 90, &test_address("miner"), &[], 0);
    assert_eq!(
        node.judge(&block5),
        Verdict::NotJudged,
        "a block whose parent is not held"
    );
    node.put_at(Table::Blocks, 3, b"{corrupt");
    assert_eq!(
        node.judge(&block4),
        Verdict::OwnDamage,
        "a block whose parent is there and cannot be read"
    );
    assert_eq!(
        node.judge(&block5),
        Verdict::NotJudged,
        "a block whose parent is not held, on a damaged file"
    );
    assert!(!node.store(block4), "block 4 was stored on such a parent");

    // The parent is the block below the newest: a rival of the newest.
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    node.mine_to(&mut timestamp, 2, &test_address("miner"));
    let rival = node.mine_test_block(timestamp + 46, &test_address("rival"), &[], 0);
    node.mine_next(&mut timestamp, &test_address("miner"), &[]);
    assert_eq!(node.judge(&rival), Verdict::Sound, "set-up: the rival");
    node.put_at(Table::Blocks, 2, b"{corrupt");
    assert_eq!(
        node.judge(&rival),
        Verdict::OwnDamage,
        "a rival of the newest block whose parent cannot be read"
    );
}

/// Number 28 in `PARITY.md`. The Go program's store refuses a block that
/// spends a coin it cannot read with "coin does not exist", as if the block
/// were at fault. The store now says that the coin cannot be read, with an
/// error of its own that counts as this node's own damage. A coin that is
/// truly not there is refused as before.
#[test]
fn the_store_says_that_a_coin_cannot_be_read_and_not_that_it_does_not_exist() {
    let build = || -> (TestNode, String, Block) {
        let mut node = start_test_node("devnet");
        let owner = generate_key_pair();
        let timestamp = node.network().genesis_timestamp + 100;
        let first = node.extend_test_chain(timestamp, &owner.address, &[]);
        let paid = &first.transactions[0].id;
        let transfer = signed_test_transfer(node.network(), &owner, paid, cvn("49"));
        let block = node.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);
        assert_eq!(node.judge(&block), Verdict::Sound, "set-up: the block");
        (node, coin_key(paid, 0), block)
    };

    // The coin is there and cannot be read.
    let (mut node, key, block) = build();
    node.put(Table::Coins, &key, b"{corrupt");
    assert_eq!(node.judge(&block), Verdict::OwnDamage);
    let before = node.state();
    let refusal = node
        .try_store(block)
        .expect_err("a block was stored that spends a coin that cannot be read");
    assert_eq!(refusal, StoreError::CoinCannotBeRead(key.clone()));
    assert!(refusal.is_own_damage());
    assert!(
        refusal.to_string().contains("cannot be read") && refusal.to_string().contains(&key),
        "what the store says: {refusal}"
    );
    node.want_nothing_changed(&before, "after the refused block");

    // The coin is not there.
    let (mut node, key, block) = build();
    node.delete(Table::Coins, &key);
    assert_eq!(node.judge(&block), Verdict::BreaksARule);
    let refusal = node
        .try_store(block)
        .expect_err("a block was stored that spends a coin that is not there");
    assert!(
        matches!(
            &refusal,
            StoreError::Rules(BlockRuleError::Transfer {
                source: TransferError::NoSuchCoin(missing),
                ..
            }) if *missing == key
        ),
        "what the store says: {refusal:?}"
    );
    assert!(!refusal.is_own_damage());
}

/// Number 24 in `PARITY.md`. The Go program measures another node's branch
/// from the block its caller says both hold, and never looks whether the
/// node holds it. Now the block must be the one this node holds at that
/// height. Here it is the right block, and its record cannot be read: the
/// branch is measured as proving nothing. (A caller that names a block the
/// node does not hold is tried in `cvn-core`, in `mended.rs`.)
#[test]
fn a_branch_measured_from_a_shared_block_that_cannot_be_read_proves_nothing() {
    let mut node = start_test_node("devnet");
    let mut timestamp = node.network().genesis_timestamp + 100;
    node.mine_to(&mut timestamp, 3, &test_address("miner"));
    let shared = node.tip();
    // Another node's blocks 4 and 5, which only the copy in memory holds.
    let mut theirs = Vec::new();
    for _ in 0..2 {
        timestamp += 45;
        let block = node
            .shadow
            .mine_test_block(timestamp, &test_address("theirs"), &[], 0);
        assert!(node.shadow.store(block.clone()), "set-up");
        theirs.push(block);
    }
    let measure = |node: &TestNode| {
        let mut serve = |start: i64| -> Vec<Block> {
            theirs
                .iter()
                .filter(|block| block.height >= start)
                .cloned()
                .collect()
        };
        node.node()
            .measure_candidate_branch(&mut serve, 3, &shared.hash, 5, 0, &NoRandomX)
    };
    assert_eq!(
        measure(&node),
        (block_work(&theirs[0]), true),
        "set-up: with the file whole the branch proves its work"
    );
    node.put_at(Table::Blocks, 3, b"{corrupt");
    assert_eq!(
        measure(&node),
        (0, false),
        "a branch measured from a block that cannot be read"
    );
}
