//! From `own_damage_pass_test.go`: both tests.
//!
//! These tests are of a pass that compares chains when the trouble is in this
//! node's OWN file. They use only what the program had before the change that
//! made a node tell its own damage from a bad block, so that the same file can
//! be run against the earlier program, which blamed the source.

use cvn_core::records::height_key;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;
use cvn_store::Table;

use crate::common::{cvn, generate_key_pair, sum_block_work, test_address};
use crate::helpers::{
    DATED, build_competing_branches, chain_up_to, mock_sync_peer, roll_back_checked,
    want_rollback_refused,
};
use crate::node::{Mined, start_test_node};

/// Makes the node ask one source, which serves `chain`, and gives the
/// source's name (Go: `aSourceForPassesToAsk`). No other node is asked.
fn a_source_for_passes_to_ask(mined: &Mined, chain: &[Block]) -> String {
    mined.as_only_seed(&mock_sync_peer(chain))
}

/// The source offers a longer chain whose first new block spends a coin that
/// this node cannot read. The block is sound, and the source did nothing
/// wrong. Before, the block was called invalid and the source was set aside
/// for ten minutes. The node's own file is what is at fault.
///
/// Go: TestAPassThatMeetsACoinItCannotReadDoesNotSetItsSourceAside
#[test]
fn a_pass_that_meets_a_coin_it_cannot_read_does_not_set_its_source_aside() {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    let first = mined.extend_test_chain(timestamp, &owner, &[]);
    mined.follow();
    let spendable = mined
        .shadow
        .chain
        .spendable_coins(&owner, &std::collections::HashSet::new());
    let transfer = build_signed_transfer(
        mined.network(),
        &key.private_key,
        &key.public_key,
        &test_address("dest"),
        cvn("49"),
        cvn("1"),
        &spendable,
        DATED,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    timestamp += 45;
    mined.extend_test_chain(timestamp, &test_address("miner"), &[transfer]);
    for _ in 0..2 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let source_chain = mined.local_chain();
    assert_eq!(
        source_chain.len(),
        5,
        "set-up: the source's chain has {} blocks, want 5",
        source_chain.len()
    );

    // This node goes back to block 1, so that the coin is there to be spent
    // again, and then the coin's record is spoilt in its file.
    roll_back_checked(&mut mined, 1);
    let key_of_coin = coin_key(&first.transactions[0].id, 0);
    mined
        .node
        .keeper
        .with_file(|chain| chain.raw_set(Table::Coins, key_of_coin.as_bytes(), Some(b"{corrupt")))
        .expect("the file can be written");
    let source = a_source_for_passes_to_ask(&mined, &source_chain);
    let tip_before = mined.tip();

    mined.node.keeper.trigger_pass();

    let tip = mined.tip();
    assert!(
        tip.hash == tip_before.hash,
        "the newest block changed from #{} to #{}; want it unchanged, since a coin cannot be read",
        tip_before.height,
        tip.height
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source was set aside for a block this node could not check because of its own file; want nobody blamed"
    );
}

/// The source holds more work on another branch. To switch, this node must
/// take its own newest block off, and the record it needs for that is gone.
/// Before, it went on to fetch the other branch anyway, called the blocks
/// invalid because they did not fit, set the source aside, and did it all
/// again at the next pass. Now it keeps its chain and blames nobody.
///
/// Go: TestARollbackThisNodeCannotMakeDoesNotGetItsSourceSetAside
#[test]
fn a_rollback_this_node_cannot_make_does_not_get_its_source_set_aside() {
    let mut mined = start_test_node("devnet");
    let b = build_competing_branches(&mut mined);
    let keeper = mined.node.keeper.clone();
    let mut source_chain = chain_up_to(&keeper, b.ancestor.height);
    source_chain.extend(b.heavy.iter().cloned());
    assert!(
        sum_block_work(&b.heavy) > sum_block_work(&b.light),
        "set-up: the source's branch must hold more work than this node's own"
    );
    mined.put_branch_in_place(b.ancestor.height, &b.light);
    let own_tip = mined.tip();
    // What is needed to take the newest block off is gone.
    keeper
        .with_file(|chain| {
            chain.raw_set(Table::Sweeps, height_key(own_tip.height).as_bytes(), None)
        })
        .expect("the file can be written");
    want_rollback_refused(
        &keeper,
        b.ancestor.height,
        "set-up: with the newest block's record gone",
    );
    let source = a_source_for_passes_to_ask(&mined, &source_chain);

    for pass in 1..=2 {
        keeper.trigger_pass();
        let tip = mined.tip();
        assert!(
            tip.hash == own_tip.hash,
            "after pass {pass} the newest block is #{} {:.12}; want it unchanged at #{} {:.12}",
            tip.height,
            tip.hash,
            own_tip.height,
            own_tip.hash
        );
        assert!(
            !mined.is_set_aside(&source),
            "after pass {pass} the source was set aside for a rollback this node could not make; want nobody blamed"
        );
    }
}
