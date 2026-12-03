//! Go: audit_launch_test.go (TestMinerDoesNotIdleForFutureDatedBlocks).

use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
use cvn_node::miner::{MINER_CLOCK_MARGIN, must_wait_for_clock};

/// Audit finding: a miner sat idle for a minute whenever the newest block was
/// dated more than a minute ahead. Dating a block two minutes ahead, which is
/// allowed, therefore idled every honest miner and left the field to whoever
/// did it. A miner now waits only when its own block would be refused.
///
/// Go: TestMinerDoesNotIdleForFutureDatedBlocks
#[test]
fn miner_does_not_idle_for_future_dated_blocks() {
    const NOW: i64 = 1_800_000_000;
    // (seconds ahead, whether to wait)
    let cases = [
        (0, false),
        (61, false),  // used to wait
        (100, false), // used to wait
        (
            HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS - MINER_CLOCK_MARGIN,
            false,
        ),
        (
            HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS - MINER_CLOCK_MARGIN + 1,
            true,
        ),
        (HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS + 1, true),
    ];
    for (ahead, wait) in cases {
        let got = must_wait_for_clock(NOW + ahead, NOW);
        assert_eq!(
            got, wait,
            "a block dated {ahead} seconds ahead: wait {got}, want {wait}"
        );
    }
    // The longest an honest miner is held up by a block dated at the limit
    // is the margin plus the one second its own block must add.
    let delay = MINER_CLOCK_MARGIN + 1;
    assert!(
        delay <= 15,
        "a block dated at the limit holds honest miners for {delay} seconds"
    );
}
