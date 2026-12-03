//! From `round6_fixes_test.go`: `TestARewardIsNotCountedTwiceAfterAFreshCount`,
//! in full. `TestABlockFoundDuringADownloadDoesNotBlameTheSource` is in
//! `go_pass`; the file's other tests are of announced blocks and blocks kept
//! for a parent.

use crate::helpers::{extend_through_the_node, recount};
use crate::node::start_test_node;

/// A fresh count of every balance that runs just after a block is written,
/// and before that block's reward is added to the running balances, already
/// includes the block. The reward is not then added a second time.
///
/// Go: TestARewardIsNotCountedTwiceAfterAFreshCount
#[test]
fn a_reward_is_not_counted_twice_after_a_fresh_count() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(3);
    let keeper = mined.node.keeper.clone();
    let tip = mined.tip();
    let miner = tip.transactions[0].outputs[0].recipient.trim().to_string();

    recount(&mined); // anyone opening the address page
    let want = keeper.balances.of(&miner).unwrap_or(0);
    assert!(want != 0, "the miner of the newest block holds nothing");

    keeper.balances.add_reward_block(&tip); // the block being added, late

    let got = keeper.balances.of(&miner).unwrap_or(0);
    assert!(
        got == want,
        "the miner's balance is shown as {got} units; the coins come to {want}"
    );

    // The next block is still added in the ordinary way.
    extend_through_the_node(&mut mined, tip.timestamp + 45, &miner, &[]);
    let after = keeper.balances.of(&miner).unwrap_or(0);
    recount(&mined);
    let counted = keeper.balances.of(&miner).unwrap_or(0);
    assert!(
        after == counted && after > want,
        "after one more block the running balance is {after} and a fresh count gives {counted}"
    );
}
