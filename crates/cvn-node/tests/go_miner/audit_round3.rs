//! Go: audit_round3_test.go (TestANodeAtTheStartCountsAsAnAnswer, in part).

use cvn_node::miner::{decide_mining_hold, probe_peer_heights};

/// Round 2.5 finding: a node at height 0 was read as a node that had not
/// answered. At a launch every node is at height 0, so every miner would
/// have waited five minutes for an answer it already had.
///
/// In part. Go sets `Params.SeedHosts` and stands in for `probeChain`; here
/// the gateways and what asking each gives are handed to `probe_peer_heights`.
/// The last check of the Go test, that `miningReadinessGateways` lists the
/// seeds alone and no node reached before, asks which nodes the node knows
/// (`reachableSeedSyncURLs`, `cachedPeerHTTPGateways`), which `miner.rs` does
/// not hold, so it is left out.
///
/// Go: TestANodeAtTheStartCountsAsAnAnswer
#[test]
fn a_node_at_the_start_counts_as_an_answer() {
    let seeds: Vec<String> = ["http://10.0.0.1:28081", "http://10.0.0.2:28081"]
        .iter()
        .map(ToString::to_string)
        .collect();
    // At the genesis block: height 0, and it states its work (Go: 256).
    let (best, answered) = probe_peer_heights(&seeds, &|_| false, &|_| (0, true));
    assert!(
        answered && best == 0,
        "seeds at height 0: answered {answered}, best height {best}"
    );
    let decision = decide_mining_hold(0, 400, best, answered, 0);
    assert!(
        !decision.hold,
        "with every seed at height 0 the miner was held back: {}",
        decision.reason
    );
    // Nobody there: height 0 and no work.
    let (_, answered) = probe_peer_heights(&seeds, &|_| false, &|_| (0, false));
    assert!(!answered, "silence was read as an answer");
}
