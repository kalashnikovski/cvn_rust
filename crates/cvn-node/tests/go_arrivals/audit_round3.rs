//! From `audit_round3_test.go`: the one test that asks `blockCarriesBadWork`
//! while a pass is changing the chain.
//!
//! The Go test sets the flag `IsSyncingActive` by hand, asks, and sets it
//! back. The Rust node gives a test no way to set that flag
//! (`Keeper::set_changing` is private to the crate). So the same state is
//! reached the way the node reaches it: a pass downloads blocks from another
//! node, and from the second request for blocks on the chain is being
//! changed (see `networking_is_told_that_the_chain_is_changing_while_a_pass_changes_it`
//! in `by_hand.rs`). The question is asked then, from the other node's
//! answer.

use std::sync::{Arc, Mutex};

use cvn_core::block::block_hash;

use crate::common::test_address;
use crate::neighbours::arriving;
use crate::node::start_test_node;
use crate::support::StandIn;

/// While the chain is being changed nothing is held against a peer.
///
/// Go: TestNoPeerIsJudgedWhileTheChainIsChanging
#[test]
fn no_peer_is_judged_while_the_chain_is_changing() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    // Set-up for the way the chain is made to change (see the top of this
    // file): the node is three blocks behind another, which holds three more.
    let full = mined.build_test_chain(6);
    mined.roll_back_to(3);
    let mut unworked = mined.mine_test_block(full[4].timestamp, &test_address("miner"), &[], 0);
    unworked.nonce += 1;
    loop {
        unworked.hash = block_hash(mined.network(), &unworked);
        if !mined.shadow.proof_valid(&unworked) {
            break;
        }
        unworked.nonce += 1;
    }
    assert!(
        arriving.arrivals.block_carries_bad_work(&unworked),
        "the test needs a block that is normally held against its sender"
    );

    let peer = StandIn::honest("seed", &full);
    // One block in each answer, so that there are many requests.
    *peer.batch_size.lock().unwrap() = 1;
    let judged: Arc<Mutex<Vec<(i64, bool, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let (judged, arrivals, keeper, unworked) = (
            Arc::clone(&judged),
            Arc::clone(&arriving.arrivals),
            keeper.clone(),
            unworked.clone(),
        );
        peer.on_request(move |path, nth| {
            if path == "/blocks/batch" {
                // Go: `atomic.StoreInt32(&IsSyncingActive, 1)`,
                // `judged := blockCarriesBadWork(unworked)`, and back to 0.
                let changing = keeper.is_changing();
                let bad = arrivals.block_carries_bad_work(&unworked);
                judged.lock().unwrap().push((nth, changing, bad));
            }
        });
    }
    mined.as_only_seed(&peer);

    assert!(keeper.run_one_pass(), "the pass did not run");

    let judged = judged.lock().unwrap().clone();
    assert!(
        judged.iter().any(|(_, changing, _)| *changing),
        "set-up: the chain was never being changed when a block was asked for: {judged:?}"
    );
    for (nth, changing, bad) in judged {
        // The first request is before any block is in hand: nothing is
        // changing yet, and the block is held against its sender as usual.
        assert!(
            !(changing && bad),
            "a peer was judged while the chain was being changed (request {nth})"
        );
    }
}
