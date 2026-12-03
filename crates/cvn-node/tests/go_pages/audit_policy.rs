//! From `audit_policy_test.go`: `TestBalanceRecountsAreSpacedOut`, in full.
//! `TestAFeeGetsIntoAFullMempool` is in `go_waiting` and does not ask the
//! balances; `TestWalletRefusesToSendToSomethingThatIsNotAnAddress` is of the
//! wallets.

use crate::node::start_test_node;
use cvn_node::balances::BALANCE_RECOUNT_INTERVAL_SECONDS;

/// Audit finding: every request for the list of balances recounted every coin.
///
/// The Go test writes the moment of the last recount into a package variable
/// (`lastBalanceRecount = 0`, and then a moment eleven seconds back). The Rust
/// count keeps that moment inside, and a new node has not recounted for a
/// request yet, which is the first state; the second is reached by letting the
/// node's clock show a moment eleven seconds later, which is the same
/// difference between the last recount and now.
///
/// Go: TestBalanceRecountsAreSpacedOut
#[test]
fn balance_recounts_are_spaced_out() {
    let mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let recount_if_stale =
        || keeper.with_chain(|chain| keeper.balances.recount_if_stale(keeper.clock.unix(), chain));
    assert!(recount_if_stale(), "the first request should recount");
    for _ in 0..5 {
        assert!(
            !recount_if_stale(),
            "a request moments later recounted every coin again"
        );
    }
    mined
        .node
        .clock
        .set_unix(keeper.clock.unix() + BALANCE_RECOUNT_INTERVAL_SECONDS + 1);
    assert!(
        recount_if_stale(),
        "after the interval a request should recount"
    );
}
