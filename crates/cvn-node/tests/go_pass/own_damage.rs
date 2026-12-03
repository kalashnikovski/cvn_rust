//! From `own_damage_test.go`: four of its five tests. The first, about
//! `judgeBlock` and a coin that cannot be read, is of the rules and the
//! file, and is with those.
//!
//! These tests are of what a node does when something in its OWN file is
//! damaged (`own_damage.go`). The block is sound and nobody sent it wrongly.
//! The node must say so, blame nobody and keep its chain.

use std::time::Instant;

use cvn_core::chain::Verdict;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;
use cvn_node::Clock;
use cvn_node::own_damage::OwnDamage;
use cvn_store::Table;

use crate::common::{cvn, generate_key_pair, sum_block_work, test_address};
use crate::helpers::{DATED, mock_sync_peer, roll_back_checked};
use crate::node::{Mined, start_test_node};

/// Starts a test chain, gives a key the test holds one coin, and returns a
/// sound block (not stored) that spends that coin, together with the key of
/// the coin in the database (Go: `aBlockSpendingACoinOfMine`).
fn a_block_spending_a_coin_of_mine() -> (Mined, Block, String) {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let owner = key.address.clone();
    let timestamp = mined.network().genesis_timestamp + 100;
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
    let block = mined.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);
    assert!(
        mined.node.keeper.judge(&block) == Verdict::Sound,
        "set-up: the block that spends the coin is not sound before anything is damaged"
    );
    let coin = coin_key(&first.transactions[0].id, 0);
    (mined, block, coin)
}

/// Whoever sent a block that this node could not check did nothing wrong, so
/// the address is not refused. The chain stays as it was, and the node
/// remembers that it cannot check blocks on top of its newest block.
///
/// The Go test hands the block to `placeWireBlock` with the sender's address
/// and asks `peerIsBanned`. What becomes of a block that arrives from another
/// node, and the table of refused addresses, are not in the Rust node yet, so
/// the block is handed to `Keeper::place_on_tip` and the check that the
/// sender was not refused is left out.
///
/// Go: TestTheSenderOfABlockThisNodeCouldNotCheckIsNotRefused
#[test]
fn the_sender_of_a_block_this_node_could_not_check_is_not_refused() {
    let (mined, block, coin) = a_block_spending_a_coin_of_mine();
    let keeper = &mined.node.keeper;
    keeper
        .with_file(|chain| chain.raw_set(Table::Coins, coin.as_bytes(), Some(b"{corrupt")))
        .expect("the file can be written");
    let tip_before = mined.tip();

    keeper.place_on_tip(&block);

    // Left out: `peerIsBanned(sender)` must be false (the sender "203.0.113.9"
    // was not refused). There is no table of refused addresses to ask.
    let tip_after = mined.tip();
    assert!(
        tip_after.hash == tip_before.hash,
        "the newest block changed from #{} to #{}; want it unchanged",
        tip_before.height,
        tip_after.height
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip_before.hash, mined.node.clock.instant()),
        "the node did not note that it cannot check blocks on its newest block; want the next pass held off"
    );
}

/// The owner is told once, not at every block. A line at every block would
/// fill the miner window and bury everything else.
///
/// The Go test counts the lines in the miner window's list of events. Here
/// what the owner was told is taken from the node (`Keeper::take_said`).
///
/// Go: TestTheOwnerIsToldOfADamagedFileOnceAndNotAtEveryBlock
#[test]
fn the_owner_is_told_of_a_damaged_file_once_and_not_at_every_block() {
    let mined = start_test_node("devnet");
    let keeper = &mined.node.keeper;
    keeper.own_damage.forget();
    keeper.take_said();

    for _ in 0..3 {
        keeper.say_own_damage("block", "x");
    }
    let added: Vec<String> = keeper
        .take_said()
        .iter()
        .map(|said| said.to_string())
        .collect();
    assert_eq!(
        added.len(),
        1,
        "three calls added {} lines to the miner window; want exactly 1",
        added.len()
    );
    assert!(
        added[0].contains(&keeper.database_file),
        "the line does not name the database file {:?}: {}",
        keeper.database_file,
        added[0]
    );
    assert!(
        added[0].contains("--restore-backup"),
        "the line does not say how to put back a backup (--restore-backup): {}",
        added[0]
    );
}

/// After a rollback is refused, the same switch is not tried again for a
/// while, and neither is a deeper one, since it would pass the same damage.
/// A shallower one is still tried.
///
/// Go: TestAfterARefusedRollbackTheSameSwitchWaitsAndAShallowerOneDoesNot
#[test]
fn after_a_refused_rollback_the_same_switch_waits_and_a_shallower_one_does_not() {
    let own_damage = OwnDamage::new();
    let now = Instant::now();
    own_damage.forget();

    own_damage.note_rollback_refused(10, now);
    assert!(
        own_damage.rollback_held_off(10, now),
        "a rollback to block 10 was refused, and trying it again is not held off; want it held off"
    );
    assert!(
        own_damage.rollback_held_off(5, now),
        "a rollback to block 10 was refused, and a deeper one to block 5 is not held off; want it held off"
    );
    assert!(
        !own_damage.rollback_held_off(11, now),
        "a rollback to block 11 is held off; want it tried, since it takes off fewer blocks"
    );

    own_damage.note_block_not_checkable("aa", now);
    assert!(
        own_damage.block_check_held_off("aa", now),
        "a block on top of tip aa could not be checked, and the next try is not held off; want it held off"
    );
    assert!(
        !own_damage.block_check_held_off("bb", now),
        "a block on top of tip bb is held off; want only tip aa held off"
    );

    own_damage.forget();
    assert!(
        !(own_damage.rollback_held_off(10, now)
            || own_damage.rollback_held_off(5, now)
            || own_damage.block_check_held_off("aa", now)),
        "after the node forgets its damage something is still held off; want nothing held off"
    );
}

/// A node that begins a switch to a branch with more work, meets a coin it
/// cannot read part of the way along that branch, and puts its own blocks
/// back, waits before it tries again. The wait is counted against the block it
/// has on top when the pass is over, which is its own newest block again. (It
/// was first counted against the block it had on top in the middle of the
/// switch. The wait then never applied, and the node took its own blocks off
/// and put them back at every pass. Two reviewers of this change found that.)
///
/// Go: TestAfterASwitchThatMetDamageTheNodeWaitsOnTheBlockItEndedOn
#[test]
fn after_a_switch_that_met_damage_the_node_waits_on_the_block_it_ended_on() {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    let first = mined.extend_test_chain(timestamp, &owner, &[]);
    for _ in 0..2 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("early"), &[]);
    }
    let shared = mined.tip();

    // The source's branch: three blocks, the first of which spends the coin.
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
    let mut branch_time = timestamp + 45;
    mined.extend_test_chain(branch_time, &test_address("heavy"), &[transfer]);
    for _ in 0..2 {
        branch_time += 45;
        mined.extend_test_chain(branch_time, &test_address("heavy"), &[]);
    }
    let source_chain = mined.local_chain();

    // This node's own branch: two blocks from the shared block.
    roll_back_checked(&mut mined, shared.height);
    let mut own_time = timestamp;
    let mut own = Vec::new();
    for _ in 0..2 {
        own_time += 45;
        own.push(mined.extend_test_chain(own_time, &test_address("own"), &[]));
    }
    let own_tip = mined.tip();
    assert!(
        sum_block_work(&source_chain[shared.height as usize + 1..]) > sum_block_work(&own),
        "set-up: the source's branch must hold more work than this node's own"
    );
    let key_of_coin = coin_key(&first.transactions[0].id, 0);
    let keeper = mined.node.keeper.clone();
    keeper
        .with_file(|chain| chain.raw_set(Table::Coins, key_of_coin.as_bytes(), Some(b"{corrupt")))
        .expect("the file can be written");
    let source = mined.as_only_seed(&mock_sync_peer(&source_chain));

    keeper.trigger_pass();

    let tip = mined.tip();
    assert!(
        tip.hash == own_tip.hash,
        "after the pass the newest block is #{} {:.12}; want this node's own blocks put back, #{} {:.12}",
        tip.height,
        tip.hash,
        own_tip.height,
        own_tip.hash
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source was set aside for a block this node could not check because of its own file; want nobody blamed"
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&own_tip.hash, mined.node.clock.instant()),
        "the next try is not held off on the block the node ended on; want the wait counted against its own newest block, or it takes its blocks off and puts them back at every pass"
    );
}
