//! From `damaged_file_test.go`: four tests, the four that run a sync pass on
//! a damaged file. `TestABackupThatCarriesTheNoteOfAnUnfinishedDownloadPassesAndKeepsItWhenRestored`
//! is not here: it writes a backup, runs the full check of a backup file and
//! restores a backup, and no pass runs in it. It is with the backups, in
//! `cvn-store` (`tests\go_storage\full_check.rs`). The other tests of the
//! file are of the file and the rules, and are with those.
//!
//! These tests make the damage a disk can do to a node's own file and check
//! that a pass changes nothing, and blames no one.

use cvn_core::records::height_key;
use cvn_core::wire::Block;
use cvn_store::Table;

use crate::common::{start_test_chain, sum_block_work, test_address};
use crate::helpers::{
    build_competing_branches, chain_up_to, mock_sync_peer, state_of_chain, want_nothing_changed,
};
use crate::node::start_test_node;

/// A chain of its own: the first block and four blocks on it by four miners,
/// made apart from the node (the Go tests make it "in a database of its
/// own").
fn a_peer_chain(first_block_date: i64, miner_name: impl Fn(i64) -> String) -> Vec<Block> {
    let mut peer = start_test_chain("devnet");
    let mut chain = vec![peer.chain.block_at(0).expect("the first block").clone()];
    let mut peer_time = first_block_date;
    for height in 1..=4 {
        peer_time += 45;
        chain.push(peer.extend_test_chain(peer_time, &test_address(&miner_name(height)), &[]));
    }
    chain
}

/// A peer proves more work on another branch, the rollback to the shared block
/// is refused because a sweep record is missing, and the node stands still.
///
/// Go: TestASyncPassWhoseRollbackIsRefusedLeavesTheChainAsItWas
#[test]
fn a_sync_pass_whose_rollback_is_refused_leaves_the_chain_as_it_was() {
    // The longer branch is built first, in a database of its own.
    let mut mined = start_test_node("devnet");
    let peer_chain = a_peer_chain(mined.network().genesis_timestamp + 100, |h| {
        format!("peer{h}")
    });

    // This node's own shorter chain, blocks 1 and 2.
    let mut timestamp = mined.network().genesis_timestamp + 110;
    mined.extend_test_chain(timestamp, &test_address("ours1"), &[]);
    timestamp += 45;
    mined.extend_test_chain(timestamp, &test_address("ours2"), &[]);

    // The sweep record of block 2 goes, so a rollback to block 0 is refused.
    let keeper = mined.node.keeper.clone();
    keeper
        .with_file(|chain| chain.raw_set(Table::Sweeps, height_key(2).as_bytes(), None))
        .expect("the file can be written");

    mined.as_only_seed(&mock_sync_peer(&peer_chain));

    let before = state_of_chain(&keeper);
    keeper.trigger_pass();
    want_nothing_changed(&keeper, &before, "the sync pass whose rollback is refused");
}

/// When the newest block cannot be read, no block is taken, and a sync pass
/// changes nothing.
///
/// Go: TestANewestBlockThatCannotBeReadStopsEveryBlockAndASyncPass
#[test]
fn a_newest_block_that_cannot_be_read_stops_every_block_and_a_sync_pass() {
    let mut mined = start_test_node("devnet");
    let timestamp = mined.network().genesis_timestamp + 100;
    mined.extend_test_chain(timestamp, &test_address("m1"), &[]);
    let timestamp = timestamp + 45;
    mined.extend_test_chain(timestamp, &test_address("m2"), &[]);

    let next_on_block_2 = mined.mine_test_block(timestamp + 45, &test_address("m3"), &[], 0);

    // A longer branch is built in another database for the sync pass.
    let peer_chain = a_peer_chain(mined.network().genesis_timestamp + 120, |h| format!("p{h}"));

    // Block 2 cannot be read, and the stored height still says 2.
    let keeper = mined.node.keeper.clone();
    keeper
        .with_file(|chain| {
            chain.raw_set(Table::Blocks, height_key(2).as_bytes(), Some(b"{corrupt"))
        })
        .expect("the file can be written");

    let tip = mined.tip();
    assert!(
        tip.height == 0 && tip.hash.is_empty(),
        "with the newest block unreadable the tip is #{} {:?}; want an empty block",
        tip.height,
        tip.hash
    );
    assert!(
        keeper.judge(&next_on_block_2) != cvn_core::chain::Verdict::Sound,
        "block 3 passed validation though block 2 cannot be read"
    );
    assert!(
        keeper.judge(&peer_chain[1]) != cvn_core::chain::Verdict::Sound,
        "a sound block 1 passed validation though block 2 cannot be read"
    );

    mined.as_only_seed(&mock_sync_peer(&peer_chain));
    let before = state_of_chain(&keeper);
    keeper.trigger_pass();
    want_nothing_changed(
        &keeper,
        &before,
        "the sync pass with the newest block unreadable",
    );
}

/// The set-up of the outside reviewer's second proof. The heavy branch is in
/// place, a block below the shared ancestor cannot be read, and the record of
/// total work for the newest block is gone. It returns the node, the lighter
/// chain, which a peer serves, and the heavy tip (Go: `workStopAtMiddleBlock`).
fn work_stop_at_middle_block() -> (crate::node::Mined, Vec<Block>, Block) {
    let mut mined = start_test_node("devnet");
    let b = build_competing_branches(&mut mined);
    mined.put_branch_in_place(b.ancestor.height, &b.heavy);
    let keeper = mined.node.keeper.clone();
    let mut light_chain = chain_up_to(&keeper, b.ancestor.height);
    light_chain.extend(b.light.iter().cloned());
    let heavy_tip = mined.tip();
    assert!(
        sum_block_work(&b.light) < sum_block_work(&b.heavy),
        "set-up: the light branch must have less work than the heavy one"
    );
    keeper.with_file(|chain| {
        chain
            .raw_set(Table::Blocks, height_key(1).as_bytes(), Some(b"{corrupt"))
            .expect("the file can be written");
        chain
            .raw_set(Table::Work, height_key(heavy_tip.height).as_bytes(), None)
            .expect("the file can be written");
    });
    (mined, light_chain, heavy_tip)
}

/// N. A total of work that has a block it cannot read behind it.
///
/// Go: TestASyncPassThatCannotWorkOutItsOwnTotalOfWorkKeepsTheNodeOnItsChain
#[test]
fn a_sync_pass_that_cannot_work_out_its_own_total_of_work_keeps_the_node_on_its_chain() {
    let (mined, light_chain, heavy_tip) = work_stop_at_middle_block();
    let keeper = mined.node.keeper.clone();

    mined.as_only_seed(&mock_sync_peer(&light_chain));

    let before = state_of_chain(&keeper);
    keeper.trigger_pass();
    want_nothing_changed(
        &keeper,
        &before,
        "the sync pass with a block below the shared one unreadable",
    );
    let tip = mined.tip();
    assert!(
        tip.hash == heavy_tip.hash,
        "the node is at #{} {:.12}; want it to stay on its own chain at #{} {:.12}",
        tip.height,
        tip.hash,
        heavy_tip.height,
        heavy_tip.hash
    );
}

/// The node's own record of total work is there for its tip but not for the
/// block it shares with the peer, and a block below that one cannot be read.
/// So the sync pass gets past its first look at its own work and stops where
/// it works out the work of its own branch. It keeps its chain, and it does
/// not blame the peer, which has done nothing wrong.
///
/// Go: TestASyncPassThatCannotWorkOutTheWorkAtTheSharedBlockKeepsTheNodeOnItsChainAndBlamesNoOne
#[test]
fn a_sync_pass_that_cannot_work_out_the_work_at_the_shared_block_keeps_the_node_on_its_chain_and_blames_no_one()
 {
    let mut mined = start_test_node("devnet");
    let b = build_competing_branches(&mut mined);
    mined.put_branch_in_place(b.ancestor.height, &b.light);
    let keeper = mined.node.keeper.clone();

    let mut heavy_chain = chain_up_to(&keeper, b.ancestor.height);
    heavy_chain.extend(b.heavy.iter().cloned());
    let light_tip = mined.tip();

    // Keep the record of work for the light tip intact so that the start of
    // the pass succeeds and the source is chosen, then delete the record for
    // the ancestor and corrupt block #1 so that the work through the
    // ancestor cannot be worked out.
    keeper.with_file(|chain| {
        chain
            .raw_set(Table::Blocks, height_key(1).as_bytes(), Some(b"{corrupt"))
            .expect("the file can be written");
        chain
            .raw_set(Table::Work, height_key(b.ancestor.height).as_bytes(), None)
            .expect("the file can be written");
    });

    let source = mined.as_only_seed(&mock_sync_peer(&heavy_chain));

    keeper.trigger_pass();
    let got = mined.tip();
    assert!(
        got.hash == light_tip.hash,
        "switched away from light tip #{} {:.12} to #{} {:.12}",
        light_tip.height,
        light_tip.hash,
        got.height,
        got.hash
    );
    assert!(
        !mined.is_set_aside(&source),
        "sync source was set aside despite local chain-work failure being blameless"
    );
}
