//! From `round7_recheck_test.go`: two of its four tests.
//! `TestRecheckSourcesThatWentAwayAreForgotten` is of the list of sources
//! remembered for delivering and is not of this piece (it is with the
//! sources), and `TestRecheckAFullTableKeepsABlockBeingFetched` is left out:
//! it needs `handleBlockAnnouncement`, the table of announced blocks being
//! fetched (`blockRelay.fetching`) and a connection that fails, none of which
//! is in the Rust node yet.
//!
//! Tests for what the review of the round 7 fixes found (the fixes are in
//! commit 3f3db0a; the review is audit/ROUND_7_RESULTS.md, "The fixes,
//! reviewed").

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash};
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::wire::Block;
use cvn_net::asks::SYNC_BATCH_MAX_BLOCKS;

use crate::common::{NoRandomX, test_address};
use crate::helpers::{own_node, wait_for_passes_to_end};
use crate::node::start_test_node;
use crate::support::StandIn;

/// FINDING 3. The test named for "blocks are checked a group at a time" called
/// prepareProofs itself and passed with the groups taken out. This one goes
/// through a pass. The first block is properly mined; the 511 after it are
/// made up, join on, and claim difficulty 1, which every hash meets. Handed
/// over all at once, all 512 had their proofs worked out before the rules,
/// which refuse the second block, saw any of them. Handed over a group at a
/// time, one group is.
///
/// Go: TestRecheckADownloadWorksProofsOutAGroupAtATime
#[test]
fn recheck_a_download_works_proofs_out_a_group_at_a_time() {
    let mut node = own_node(
        |network| {
            network.pow_schedule = vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 1,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 64;
            network.key_epoch_blocks = 1920; // as on devnet and the CVN Testnet
            network.key_lag_blocks = 100;
        },
        2,
        true,
    );
    let keeper = node.keeper.clone();
    let mut timestamp = node.network().genesis_timestamp + 100;

    let genesis = node.tip();
    timestamp += 45;
    let mined = node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    // `madeUpBatch(t, syncBatchMaxBlocks-1)`: blocks that follow the newest
    // block and each other, carry their own identifiers and claim difficulty 1.
    let mut previous = mined.clone();
    let mut made_up = Vec::new();
    for _ in 0..SYNC_BATCH_MAX_BLOCKS - 1 {
        let mut block = Block {
            version: 1,
            height: previous.height + 1,
            timestamp: previous.timestamp + 1,
            prev_hash: previous.hash.clone(),
            difficulty: 1,
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        };
        block.hash = block_hash(node.network(), &block);
        made_up.push(block.clone());
        previous = block;
    }
    let demanded = keeper
        .with_chain(|chain| chain.next_difficulty(made_up[0].timestamp))
        .expect("the newest block can be read");
    assert!(
        demanded > made_up[0].difficulty,
        "the rules demand difficulty {demanded} of block 2; the test needs them to demand more than {}",
        made_up[0].difficulty
    );
    node.roll_back_to(0);
    keeper.wait_for_background();

    let mut whole = vec![genesis, mined.clone()];
    whole.extend(made_up);
    let peer = StandIn::honest("peer", &whole);
    peer.claim(whole.len() as i64 - 1, "1000000000000000000");
    node.as_only_seed(&peer);

    let before = keeper.proofs.worked_out_ahead();
    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);
    let worked = keeper.proofs.worked_out_ahead() - before;

    let tip = node.tip();
    assert!(
        tip.hash == mined.hash,
        "the node ended at block #{}; it should hold the mined block #1 and none of the made-up ones",
        tip.height
    );
    let group = keeper.proofs.at_once(node.network()) as i64;
    assert!(
        worked <= group,
        "{worked} proofs were worked out for a batch the rules refuse at its second block; one group is {group}"
    );
    assert!(
        worked != 0,
        "no proof was worked out ahead; the test did not reach what it is testing"
    );
}

/// ROUND 7, NEW FINDING 8 had no test: a pass that finds the newest block
/// changed while it measured the source's branch asks for another pass. The
/// reviewer of the fixes wrote this one, and it fails with that line taken
/// out.
///
/// The pass that would follow at once is not started: `run_one_pass` runs one
/// pass and starts nothing after it (Go: the moment of the last such pass is
/// put an hour ahead).
///
/// Go: TestRecheckATipChangedWhileABranchIsMeasuredIsFollowedUp
#[test]
fn recheck_a_tip_changed_while_a_branch_is_measured_is_followed_up() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let original = mined.build_test_chain(7);
    mined.roll_back_to(5);
    keeper.wait_for_background();
    let mut source_chain = mined.local_chain();
    let mut timestamp = source_chain[5].timestamp;
    for _ in 0..5 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("review-source"), &[]);
    }
    source_chain = mined.local_chain();
    // Make a rival of the original tip, then put the original chain back.
    mined.roll_back_to(5);
    // "could not put back the original block 6": `hold` stops the test if
    // the block is not stored.
    mined.node.hold(&original[6]);
    let rival_tip = mined.extend_test_chain(
        original[7].timestamp + 1,
        &test_address("review-rival"),
        &[],
    );
    mined.roll_back_to(5);
    for block in &original[6..] {
        // "could not restore original block #N"
        mined.node.hold(block);
    }
    keeper.wait_for_background();
    let peer = StandIn::honest("peer", &source_chain);
    let changed = Arc::new(AtomicBool::new(false));
    let not_installed = Arc::new(AtomicBool::new(false));
    {
        let (changed, not_installed, keeper, rival) = (
            changed.clone(),
            not_installed.clone(),
            keeper.clone(),
            rival_tip.clone(),
        );
        peer.on_request(move |path, _nth| {
            if path == "/blocks/batch" && !changed.swap(true, Ordering::SeqCst) {
                let _still = keeper.hold_still();
                let installed = keeper.with_file(|chain| {
                    let _ = chain.roll_back_to(6);
                    chain.store(rival.clone(), &NoRandomX).is_ok()
                });
                if !installed {
                    not_installed.store(true, Ordering::SeqCst);
                }
            }
        });
    }
    mined.as_only_seed(&peer);

    keeper.run_one_pass();
    assert!(
        changed.load(Ordering::SeqCst),
        "the branch measurement did not replace the tip"
    );
    assert!(
        !not_installed.load(Ordering::SeqCst),
        "could not install the rival tip during branch measurement"
    );
    let tip = mined.tip();
    assert!(
        tip.hash == rival_tip.hash,
        "tip ended at #{} with hash {}, want rival tip {}",
        tip.height,
        tip.hash,
        rival_tip.hash
    );
    assert!(
        keeper.requests.has_missed(),
        "the pass did not schedule a follow-up after the tip changed during branch measurement"
    );
}
