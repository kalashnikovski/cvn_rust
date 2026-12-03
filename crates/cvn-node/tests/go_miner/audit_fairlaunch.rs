//! Go: audit_fairlaunch_test.go (TestNobodyCanHoldMinersBackForLong,
//! TestAnAnchorDatedAheadIdlesNobody).

use cvn_core::bitcoin::BITCOIN_ANCHOR_EASIEST_BITS;
use cvn_core::difficulty::{BITCOIN_CLOCK_ALLOWANCE, HEARTBEAT_LAUNCH_BLOCKS};
use cvn_core::network::{Anchor, Network};
use cvn_node::anchor_wait::resolve_genesis_anchor;
use cvn_node::miner::{MINING_STALE_TIP_SECONDS, decide_mining_hold, must_wait_for_clock};

use crate::common::network;

/// Finding: seeds could keep miners waiting for ten minutes by claiming to be
/// ahead, and for five by staying silent, and in a slow start that favoured
/// whoever the seeds answered.
///
/// Go: TestNobodyCanHoldMinersBackForLong
#[test]
fn nobody_can_hold_miners_back_for_long() {
    // Go chooses the devnet here; `decide_mining_hold` takes no network, so
    // there is nothing to choose.
    let stale = MINING_STALE_TIP_SECONDS + 1;

    // In the first blocks of a chain there is no hold at all: difficulty
    // does not fall there, so there is nothing to guard against.
    for height in [0, 1, HEARTBEAT_LAUNCH_BLOCKS - 1] {
        let decision = decide_mining_hold(height, stale, height + 50, true, 0);
        assert!(
            !decision.hold,
            "at block #{height} a node claiming to be ahead held the miner back"
        );
        let decision = decide_mining_hold(height, stale, 0, false, 0);
        assert!(
            !decision.hold,
            "at block #{height} silence held the miner back"
        );
    }
    // A claim to be ahead still starts a catch-up, which is what proves it.
    let decision = decide_mining_hold(3, stale, 9, true, 0);
    assert!(
        decision.resync,
        "a node claiming to be ahead in the first blocks did not start a catch-up"
    );

    // Later, a hold lasts two minutes at the most without progress.
    let later = HEARTBEAT_LAUNCH_BLOCKS + 100;
    let decision = decide_mining_hold(later, stale, later + 50, true, 119);
    assert!(
        decision.hold,
        "a node behind the network should hold while it catches up"
    );
    let decision = decide_mining_hold(later, stale, later + 50, true, 120);
    assert!(
        !decision.hold,
        "a claim that was never made good still held the miner after two minutes"
    );
    let decision = decide_mining_hold(later, stale, 0, false, 120);
    assert!(
        !decision.hold,
        "silence still held the miner after two minutes"
    );
}

/// Bitcoin block 800,000, mined 24 July 2023 (Go: `testHeaderA`).
const TEST_HEADER_A: &str = "00601d3455bb9fbd966b3ea2dc42d0c22722e4c0c1729fad17210100000000000000000055087fab0c8f3f89f8bcfd4df26c504d81b0a88e04907161838c0c53001af09135edbd64943805175e955e06";
/// Its date (Go: `testHeaderTime`).
const TEST_HEADER_TIME: i64 = 1_690_168_629;

/// Turns the settings into a network that, like a real launch, names a
/// Bitcoin block whose header is not known yet (Go: `asLaunchNetwork`).
fn as_launch_network(network: &mut Network) {
    network.name = "launch-test".to_string();
    network.anchor = Anchor {
        bitcoin_height: 800_000,
        ..Anchor::default()
    };
    network.genesis_timestamp = 0;
}

/// Second review: Bitcoin lets a block carry a time up to two hours ahead of
/// the true time. Dated by such a block, the genesis block was in the future,
/// every honest miner waited for the clock, and an altered miner mined alone.
///
/// Go: TestAnAnchorDatedAheadIdlesNobody
#[test]
fn an_anchor_dated_ahead_idles_nobody() {
    let mut network = network("devnet");
    as_launch_network(&mut network);
    // Go: t.Chdir(t.TempDir()), so that no anchor file is found.
    let folder = tempfile::tempdir().expect("a folder for the test");
    let args: Vec<String> = ["cvn_node", "--genesis-anchor", TEST_HEADER_A]
        .iter()
        .map(ToString::to_string)
        .collect();
    resolve_genesis_anchor(
        &mut network,
        &args,
        folder.path(),
        BITCOIN_ANCHOR_EASIEST_BITS,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    // The worst case Bitcoin allows: the anchor's own time is two hours
    // ahead, so the true time is two hours before it.
    let true_time = TEST_HEADER_TIME - BITCOIN_CLOCK_ALLOWANCE;
    let mut first_block_date = network.genesis_timestamp + 1;
    if first_block_date < true_time {
        first_block_date = true_time;
    }
    assert!(
        !must_wait_for_clock(first_block_date, true_time),
        "with the anchor dated two hours ahead, a miner still has to wait {} seconds before block 1",
        first_block_date - true_time
    );
    assert!(
        network.genesis_timestamp <= true_time,
        "the genesis block is dated ahead of the true time"
    );
}
