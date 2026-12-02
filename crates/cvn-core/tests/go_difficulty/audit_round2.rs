//! The Go program's audit test of the launch blocks' dates
//! (audit_round2_test.go), translated.

use cvn_core::difficulty::{BlockSummary, HEARTBEAT_LAUNCH_BLOCKS};

use crate::common::{NOW, start_test_chain_with, test_address};

/// Round 2 finding: the schedule was counted from block 1, whose date the
/// first miner chooses. Dates written on the launch blocks then leaned on
/// every later difficulty.
///
/// Go: TestLaunchBlockDatesDoNotLeanOnLaterDifficulty
#[test]
fn launch_block_dates_do_not_lean_on_later_difficulty() {
    let schedule_after = |first_block_seconds_after_genesis: i64| -> i64 {
        // The Go test dates the first block three days before the machine's
        // clock; here it is three days before the test chain's own clock.
        let mut chain = start_test_chain_with("devnet", |network| {
            network.genesis_timestamp = NOW - 3 * 24 * 3600;
        });
        let genesis = chain.network().genesis_timestamp;
        // Block 1 is dated wherever its miner likes; the rest of the launch
        // window follows at a steady pace up to a fixed moment.
        chain.extend_test_chain(
            genesis + first_block_seconds_after_genesis,
            &test_address("first"),
            &[],
        );
        let end = genesis + 24 * 3600;
        for height in 2..=HEARTBEAT_LAUNCH_BLOCKS {
            chain.extend_test_chain(
                end - (HEARTBEAT_LAUNCH_BLOCKS - height) * 45,
                &test_address("first"),
                &[],
            );
        }
        let mut timestamp = end;
        for _ in 0..5 {
            timestamp += 45;
            chain.extend_test_chain(timestamp, &test_address("first"), &[]);
        }
        chain
            .network()
            .schedule_drift_seconds(&chain.chain, &BlockSummary::from(&chain.tip()))
    };
    let honest = schedule_after(23 * 3600 + 600);
    let backdated = schedule_after(1);
    assert!(
        honest == 0 && backdated == 0,
        "five on-time blocks after the launch window: the chain is counted {honest} seconds off schedule, or {backdated} if block 1 was backdated; both should be 0"
    );
}
