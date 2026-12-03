//! From `audit_sync_test.go`: all four tests.

use cvn_core::block::block_size_bytes;
use cvn_net::sync::{SYNC_BATCH_MAX_BYTES, blocks_for_batch, find_common_ancestor};
use cvn_node::Others;

use crate::common::{cvn, test_address};
use crate::node::start_test_node;
use crate::support::StandIn;

/// The point where two chains part is found with a few small requests, not
/// by walking back one block at a time and downloading 512 blocks at each
/// step.
///
/// Go: TestCommonAncestorIsFoundQuickly
#[test]
fn common_ancestor_is_found_quickly() {
    let mut mined = start_test_node("devnet");
    let ours = mined.build_test_chain(40);
    let keeper = &mined.node.keeper;
    let world = &mined.node.world;
    let ancestor = |url: &str, lowest: i64, highest: i64| {
        find_common_ancestor(
            lowest,
            highest,
            |height| keeper.hash_at(height),
            |height| world.block_hash(url, height),
        )
    };

    // Another chain that agrees with ours up to block 23.
    let mut theirs = ours.clone();
    for (h, block) in theirs.iter_mut().enumerate().skip(24) {
        block.hash = format!("{h:064x}");
    }
    let peer = StandIn::honest("peer", &theirs);
    let url = peer.serve();
    let got = ancestor(&url, 0, 40);
    assert_eq!(
        got,
        Some(23),
        "the chains part after block 23; found {got:?}"
    );
    let used: i64 = peer.asked.lock().unwrap().values().sum();
    assert!(
        used <= 12,
        "finding the point took {used} requests on a 40-block chain"
    );
    let same = StandIn::honest("same", &ours).serve();
    let got = ancestor(&same, 0, 40);
    assert_eq!(got, Some(40), "identical chains: found {got:?}, want 40");
    let got = ancestor(&url, 30, 40);
    assert_eq!(
        got,
        Some(-1),
        "chains that already differ at the lowest height looked at: found {got:?}, want -1"
    );
    // An older node, without the small request, is asked the older way.
    let older = StandIn::honest("older", &theirs);
    older
        .no_block_hash
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let got = ancestor(&older.serve(), 0, 40);
    assert_eq!(
        got,
        Some(23),
        "against an older node: found {got:?}, want 23"
    );
}

/// Audit finding: a node believed whatever a peer said about its own chain.
/// One that claimed enormous work was chosen as the only source every time,
/// delivered nothing, and was chosen again, so the node never asked anyone
/// else.
///
/// Go: TestALyingSourceIsSetAside
#[test]
fn a_lying_source_is_set_aside() {
    let mut mined = start_test_node("devnet");
    let ours = mined.build_test_chain(6);
    let tip = mined.tip();
    let keeper = &mined.node.keeper;

    let liar = StandIn::honest("liar", &ours);
    liar.claim(500000, "99999999999999999999999999999999");
    let source = mined.as_only_seed(&liar);

    let chosen = mined.chosen();
    assert_eq!(
        chosen, source,
        "the test expects the liar to be chosen first; chosen {chosen:?}"
    );
    keeper.trigger_pass();
    assert!(
        !keeper.is_changing(),
        "the pass ended and left mining paused"
    );
    let now = mined.tip();
    assert_eq!(
        now.hash, tip.hash,
        "the liar moved our chain from #{} to #{}",
        tip.height, now.height
    );
    assert!(
        mined.is_set_aside(&source),
        "a source that claimed a better chain and delivered nothing was not set aside"
    );
    let chosen = mined.chosen();
    assert_eq!(chosen, "", "the liar was chosen again straight away");
}

/// An honest source with a longer chain is followed, and is not set aside.
///
/// Go: TestAnHonestSourceIsFollowed
#[test]
fn an_honest_source_is_followed() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(12);
    mined.roll_back_to(5);
    assert_eq!(
        mined.tip().height,
        5,
        "could not set the node five blocks back"
    );
    let peer = StandIn::honest("peer", &full);
    let source = mined.as_only_seed(&peer);

    mined.node.keeper.trigger_pass();
    let now = mined.tip();
    assert!(
        now.height == 12 && now.hash == full[12].hash,
        "after the pass the node is at #{}, want #12",
        now.height
    );
    assert!(
        !mined.is_set_aside(&source),
        "a source that delivered the chain it claimed was set aside"
    );
    let balance = mined.balance_of(&test_address("miner"));
    assert_eq!(
        balance,
        cvn("600"),
        "after catching up the miner has {balance} units, want 600 CVN"
    );
}

/// Audit finding: a node answered a request for blocks with 512 of them
/// whatever their size. With full blocks that is over 100 MB, more than can
/// be sent or checked in the time allowed, so a node could never catch up.
///
/// Go: TestBlockBatchesAreLimitedBySize
#[test]
fn block_batches_are_limited_by_size() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(30);
    let keeper = &mined.node.keeper;
    let network = mined.network().clone();
    // The Go test changes the limit in a variable; here it is handed in.
    let batch = |start: i64, max_bytes: usize| {
        blocks_for_batch(
            start,
            30,
            max_bytes,
            |height| keeper.block_at(height),
            |block| block_size_bytes(&network, block),
        )
    };
    let all = batch(1, SYNC_BATCH_MAX_BYTES);
    assert_eq!(
        all.len(),
        30,
        "thirty small blocks should travel together; got {}",
        all.len()
    );
    let limit = 5 * block_size_bytes(&network, &all[0]);
    let limited = batch(1, limit);
    assert!(
        (1..=6).contains(&limited.len()),
        "with room for about five blocks the batch holds {}",
        limited.len()
    );
    let last = limited[limited.len() - 1].height;
    let next = batch(last + 1, limit);
    assert!(
        !next.is_empty() && next[0].height == last + 1,
        "the next request does not carry on where the first batch stopped"
    );
    // However small the limit, a request is never answered with nothing.
    let one = batch(7, 1);
    assert!(
        one.len() == 1 && one[0].height == 7,
        "a batch under a tiny limit should hold exactly the block asked for: {} blocks",
        one.len()
    );
}
