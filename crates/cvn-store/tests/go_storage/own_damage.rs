//! Translated from own_damage_test.go: what a node does when something in its
//! OWN file is damaged. The block is sound and nobody sent it wrongly. The node
//! must say so, blame nobody and keep its chain.

use cvn_core::chain::Verdict;
use cvn_core::difficulty::BlockSummary;
use cvn_core::records::{coin_from_json, coin_json};
use cvn_core::transfer::coin_key;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;
use cvn_store::Table;

use crate::common::{cvn, generate_key_pair, test_address};
use crate::node::{TestNode, start_test_node};

/// Starts a test chain, gives a key the test holds one coin, and returns a
/// sound block (not stored) that spends that coin, together with the key of
/// the coin in the file (Go: `aBlockSpendingACoinOfMine`).
fn a_block_spending_a_coin_of_mine() -> (TestNode, Block, String) {
    let mut node = start_test_node("devnet");
    let owner = generate_key_pair();
    let timestamp = node.network().genesis_timestamp + 100;
    let first = node.extend_test_chain(timestamp, &owner.address, &[]);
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
    let block = node.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);
    assert_eq!(
        node.judge(&block),
        Verdict::Sound,
        "set-up: the block that spends the coin is not sound before anything is damaged"
    );
    let key = coin_key(&first.transactions[0].id, 0);
    (node, block, key)
}

// A coin that is in the file and cannot be read is the node's own trouble,
// not the block's. Before, it was taken for "no coin" and the block was
// called invalid. A coin that really is not there is still the block's fault.
/// Go: `TestACoinThisNodeCannotReadIsNotHeldAgainstTheBlockThatSpendsIt`.
#[test]
fn a_coin_this_node_cannot_read_is_not_held_against_the_block_that_spends_it() {
    // A record that is not JSON is the node's own damage.
    let (mut node, block, coin_key) = a_block_spending_a_coin_of_mine();
    node.put(Table::Coins, &coin_key, "{corrupt");
    let got = node.judge(&block);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "a block that spends a coin the node cannot read was judged {got:?}; want OwnDamage"
    );
    assert!(
        !node.validates(&block),
        "a block that spends a coin the node cannot read was accepted; want it not accepted"
    );

    // A coin that is not there is the block's fault.
    let (mut node, block, coin_key) = a_block_spending_a_coin_of_mine();
    node.delete(Table::Coins, &coin_key);
    let got = node.judge(&block);
    assert_eq!(
        got,
        Verdict::BreaksARule,
        "a block that spends a coin that is not there was judged {got:?}; want BreaksARule"
    );
    assert!(
        !node.validates(&block),
        "a block that spends a coin that is not there was accepted; want it not accepted"
    );

    // A record with an amount no coin can have is the node's own damage.
    let (mut node, block, coin_key) = a_block_spending_a_coin_of_mine();
    let raw = node
        .raw(Table::Coins, &coin_key)
        .expect("set-up: the coin is there");
    let mut record =
        coin_from_json(&raw).expect("set-up: the coin cannot be read before it is damaged");
    record.held_units = -1;
    node.put(Table::Coins, &coin_key, coin_json(&record));
    let got = node.judge(&block);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "a block that spends a coin holding -1 units was judged {got:?}; want OwnDamage"
    );
    assert!(
        !node.validates(&block),
        "a block that spends a coin holding -1 units was accepted; want it not accepted"
    );
}

// The difficulty rule reads blocks below the one a new block stands on.
// Where one of them is not in this node's file it goes on with a figure of
// its own, and a sound block then looks as if it claimed the wrong
// difficulty. That is this node's damage. It was read as a block that
// breaks a rule, and its sender was shut out.
/// Go: `TestABlockMeasuredWithoutABlockTheDifficultyRuleReadsIsHeldAgainstNobody`,
/// in round13_fixes_test.go. Only the verdict is translated. What the Go test
/// goes on to check (the sender is not shut out, the node waits before it
/// tries again) is the node's, which is not ported yet.
#[test]
fn a_block_measured_without_a_block_the_difficulty_rule_reads_is_held_against_nobody() {
    let mut node = start_test_node("devnet");
    let mut ts = node.network().genesis_timestamp + 100;
    for _ in 1..=11 {
        ts += 45;
        node.extend_test_chain(ts, &test_address("miner"), &[]);
    }
    // Block #12 comes fast, so that what #13 must carry depends on the date
    // of #11.
    ts += 5;
    let parent = node.extend_test_chain(ts, &test_address("miner"), &[]);
    let sound = node.mine_test_block(ts + 45, &test_address("miner"), &[], 0);
    let got = node.judge(&sound);
    assert_eq!(
        got,
        Verdict::Sound,
        "set-up: block #{} is judged {got:?} before anything is damaged; want sound",
        sound.height
    );
    // With the chain whole, the blocks the rule reads are there. (Asked of
    // the copy in memory: a node on a file answers this only inside its
    // verdict.)
    assert!(
        node.network()
            .difficulty_records_readable(&node.shadow.chain, &BlockSummary::from(&parent)),
        "set-up: with the chain whole, the blocks the rule reads are said not to be readable"
    );
    node.put_at(Table::Blocks, parent.height - 1, "{cannot be read");
    assert_ne!(
        node.node().next_difficulty(sound.timestamp),
        Some(sound.difficulty),
        "set-up: the rule gives the same figure without block #11; the test shows nothing"
    );

    let got = node.judge(&sound);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "the block is judged {got:?}; want this node's own damage"
    );
}
