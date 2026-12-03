//! From `round7_fixes_test.go`: the three tests that ask this node's own web
//! answers (`syncAPI`) what a node says a moment apart while it changes
//! branch. They are in `go_pass` with those answers made up; here the node's
//! pages give them. The file's other tests are of the pass alone, of the
//! mining side, the table of announced blocks, connections and the size of the
//! largest block.
//!
//! One thing is done another way. The Go tests have a stand-in node that plays
//! back the exact bytes the pages gave (`fmt.Fprint(w, tipDuring)`). The
//! stand-in of the Rust tests writes its own answers from a height and a work,
//! so the height and the total work are read out of what the pages said
//! (`current_height` and `total_work` of `/tip`) and given to it; and the
//! page's answer for the blocks, which the Go test checks is a list of no
//! blocks, is checked here the same and played back as "no blocks"
//! (`Batch::None`).

use std::sync::atomic::Ordering;

use cvn_core::wire::Block;

use crate::helpers::{get, pages_of, take_off, text_of, wait_for_passes_to_end};
use crate::node::{Mined, start_test_node};
use crate::support::{Batch, Claim, StandIn};

/// What a page of `/tip` says of the node's height and work.
fn claim_of(answer: &str) -> Claim {
    let said: serde_json::Value = serde_json::from_str(answer)
        .unwrap_or_else(|error| panic!("the node's answer for /tip cannot be read: {error}"));
    Claim {
        height: said["current_height"]
            .as_i64()
            .expect("the answer gives the height"),
        work: said["total_work"]
            .as_str()
            .expect("the answer gives the work")
            .to_string(),
    }
}

/// What a node's own handlers say a moment apart: its newest block before it
/// takes one off, its newest block after, and its answer to a request for the
/// block it took off. The node is left at block 5 and the chain it held, with
/// block 6, is returned (Go: `aNodeChangingBranch`).
fn a_node_changing_branch(mined: &mut Mined) -> (Vec<Block>, Claim, Claim) {
    mined.build_test_chain(6);
    let pages = pages_of(&mined.node.keeper);
    let ask = |path: &str| text_of(&get(&pages, path));
    let tip_before = ask("/tip");
    let chain = mined.local_chain();
    let removed = take_off(mined, 5); // the first step of a change of branch
    assert!(
        removed.len() == 1,
        "{} block(s) were taken off, want 1",
        removed.len()
    );
    let tip_during = ask("/tip");
    let batch_during = ask("/blocks/batch?start=6");
    // Go reads `null` into a list as a list of none, as it reads `[]`.
    let batch: Result<Option<Vec<serde_json::Value>>, _> = serde_json::from_str(&batch_during);
    match batch {
        Ok(batch) if batch.as_ref().is_none_or(|blocks| blocks.is_empty()) => {}
        Ok(batch) => panic!(
            "the source was expected to answer with no blocks: no error, {} block(s)",
            batch.map_or(0, |blocks| blocks.len())
        ),
        Err(error) => {
            panic!("the source was expected to answer with no blocks: {error}, 0 block(s)")
        }
    }
    (chain, claim_of(&tip_before), claim_of(&tip_during))
}

/// REPORT 1. An honest node that is part-way through changing branch has taken
/// its own blocks off and not yet put the others on. Asked for its newest
/// block a moment before, it said #6; asked for blocks from #6 now, it answers
/// with none. It used to be set aside for ten minutes. Now it is asked again,
/// and by then it has the block.
///
/// Go: TestRound7ASourceThatIsChangingBranchIsAskedAgain
#[test]
fn round7_a_source_that_is_changing_branch_is_asked_again() {
    let mut mined = start_test_node("devnet");
    let (chain, before, during) = a_node_changing_branch(&mut mined);
    let keeper = mined.node.keeper.clone();

    let peer = StandIn::honest("peer", &chain);
    // The second time it is asked for its newest block it says what it said
    // in the middle of its change; every other time, what it said before.
    *peer.claims.lock().unwrap() = vec![before.clone(), during, before];
    // The first time it is asked for blocks it answers with none; after
    // that its change is done: it holds block 6 again.
    *peer.batches.lock().unwrap() = vec![Batch::None, Batch::Blocks];
    let address = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        !mined.is_set_aside(&address),
        "an honest source that was changing branch when it was asked for blocks was set aside for ten minutes"
    );
    let tip = mined.tip();
    assert!(
        tip.hash == chain[6].hash,
        "the node ended at block #{}; the pass that follows should have fetched #6",
        tip.height
    );
}

/// The other side of report 1. A source that goes on reporting a block and
/// never sends it is excused once and no more.
///
/// Go: TestRound7ASourceThatNeverSendsItsBlocksIsExcusedOnlyOnce
#[test]
fn round7_a_source_that_never_sends_its_blocks_is_excused_only_once() {
    let mut mined = start_test_node("devnet");
    let (chain, before, during) = a_node_changing_branch(&mut mined);
    let keeper = mined.node.keeper.clone();

    let peer = StandIn::honest("peer", &chain);
    // Every second time it is asked for its newest block it says what it said
    // in the middle of its change.
    *peer.claims.lock().unwrap() = vec![before, during];
    peer.claims_go_round.store(true, Ordering::SeqCst);
    // Every time it is asked for blocks it answers with none.
    *peer.batches.lock().unwrap() = vec![Batch::None];
    let address = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        mined.is_set_aside(&address),
        "a source that reported a block twice and sent it neither time was not set aside"
    );
    let asked = peer.asked("/blocks/batch");
    assert!(
        asked == 2,
        "the source was asked for its blocks {asked} times, want 2: once, and once more after being excused"
    );
}

/// A source that still reports the block and still sends nothing, when asked
/// a second time in the same pass, is not excused at all.
///
/// Go: TestRound7ASourceThatStillClaimsABlockItDoesNotSendIsSetAside
#[test]
fn round7_a_source_that_still_claims_a_block_it_does_not_send_is_set_aside() {
    let mut mined = start_test_node("devnet");
    let (chain, before, _) = a_node_changing_branch(&mut mined);
    let keeper = mined.node.keeper.clone();

    let peer = StandIn::honest("peer", &chain);
    // It always says what it said before its change.
    *peer.claims.lock().unwrap() = vec![before];
    // Every time it is asked for blocks it answers with none.
    *peer.batches.lock().unwrap() = vec![Batch::None];
    let address = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        mined.is_set_aside(&address),
        "a source that goes on reporting a block and sends none was not set aside"
    );
    let asked = peer.asked("/blocks/batch");
    assert!(
        asked == 2,
        "the source was asked for its blocks {asked} times, want 2 in the one pass"
    );
}
