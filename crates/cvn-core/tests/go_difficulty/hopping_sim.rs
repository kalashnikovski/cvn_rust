//! hopping_sim_test.go

use cvn_core::difficulty::{
    HEARTBEAT_STALL_AFTER_SECONDS, HEARTBEAT_STALL_STEP_SECONDS, HEARTBEAT_TARGET_SECONDS,
    retarget_anchored,
};

use crate::common::network;
use crate::random::Random;

/// What one simulated run of stop-start mining gives.
struct HoppingResult {
    /// seconds per block over the run
    average_seconds: f64,
    /// the share of all blocks the stop-start miner won
    hopper_block_part: f64,
}

/// Runs the launch difficulty rule against two groups of miners: loyal ones
/// who always mine, and one "hopper" who mines only while the difficulty of
/// the block being worked on is at or below threshold x (the difficulty at
/// which everyone mining steadily would settle). The hopper sees the
/// difficulty ease during a long wait and joins the moment it crosses the
/// threshold. `hopper_share` is the hopper's part of all hashrate.
/// `relief_inherited` chooses the first form of the rule (true) or the one
/// the launch networks use, where late-block relief stays with the late
/// block.
///
/// (Go: simulateHopping. The numbers drawn differ from Go's; see random.rs.
/// Of what the Go function works out, only the two figures its test reads are
/// kept; the others are used by Go's table, which is not a test and is not
/// translated.)
fn simulate_hopping(
    steps: bool,
    blocks: i64,
    hopper_share: f64,
    threshold: f64,
    relief_inherited: bool,
    seed: i64,
) -> HoppingResult {
    const TOTAL_RATE: f64 = 20000.0; // hashes per second with everyone mining
    let mut random = Random::new(seed);
    let hopper_rate = TOTAL_RATE * hopper_share;
    let loyal_rate = TOTAL_RATE - hopper_rate;
    let fair_difficulty = TOTAL_RATE * HEARTBEAT_TARGET_SECONDS as f64;

    // base is what the block being mined is worked out from: its parent's
    // difficulty, with or without the parent's relief.
    let mut base = fair_difficulty as i64;
    let mut parent_solve = HEARTBEAT_TARGET_SECONDS;
    let mut elapsed = 0i64;
    let mut hopper_blocks = 0i64;

    for i in 1..=blocks {
        let drift = elapsed - (i - 1) * HEARTBEAT_TARGET_SECONDS;
        let mut remaining = random.exp_float64();
        let waited;
        let hopper_won;
        let (mut segment_start, mut segment_end) = (0i64, HEARTBEAT_STALL_AFTER_SECONDS);
        loop {
            let segment_difficulty =
                retarget_anchored(steps, base, parent_solve, segment_start, drift, 5000) as f64;
            let hopper_on = segment_difficulty <= threshold * fair_difficulty;
            let mut rate = loyal_rate;
            if hopper_on {
                rate += hopper_rate;
            }
            let length = (segment_end - segment_start) as f64;
            let mut needed = f64::INFINITY;
            if rate > 0.0 {
                needed = remaining * segment_difficulty / rate;
            }
            if needed < length {
                waited = segment_start as f64 + needed;
                hopper_won = hopper_on && random.float64() < hopper_rate / rate;
                break;
            }
            remaining -= length * rate / segment_difficulty;
            (segment_start, segment_end) =
                (segment_end, segment_end + HEARTBEAT_STALL_STEP_SECONDS);
        }
        let gap = (waited.ceil() as i64).max(1);
        if relief_inherited {
            base = retarget_anchored(steps, base, parent_solve, gap, drift, 5000);
        } else {
            base = retarget_anchored(steps, base, parent_solve, 0, drift, 5000);
        }
        parent_solve = gap;
        elapsed += gap;
        if hopper_won {
            hopper_blocks += 1;
        }
    }

    HoppingResult {
        average_seconds: elapsed as f64 / blocks as f64,
        hopper_block_part: hopper_blocks as f64 / blocks as f64,
    }
}

/// A miner with nearly all the hashrate must not earn more by mining in bursts
/// than by mining steadily, and must not be able to pull the chain off its
/// 45-second schedule. Under the first form of the rule both happened; this
/// keeps the comparison in view.
///
/// Go: TestBurstMiningDoesNotPayTheLargestMiner
#[test]
fn burst_mining_does_not_pay_the_largest_miner() {
    // Go does not choose a network here; it runs on the one it starts with,
    // the CVN Testnet.
    let steps = network("cvn_testnet").exponential_steps;
    const BLOCKS: i64 = 120_000;
    const SHARE: f64 = 0.94;
    let coins_against_steady = |r: &HoppingResult| {
        (r.hopper_block_part / r.average_seconds) / (SHARE / HEARTBEAT_TARGET_SECONDS as f64)
    };
    for threshold in [1.0, 0.9, 0.75, 0.5, 0.25, 0.1] {
        let r = simulate_hopping(steps, BLOCKS, SHARE, threshold, false, 21);
        let coins = coins_against_steady(&r);
        assert!(
            coins <= 1.03,
            "mining only at or below {threshold:.2} of the fair difficulty paid {:.0}% more coins than steady mining",
            (coins - 1.0) * 100.0
        );
        assert!(
            (r.average_seconds - 45.0).abs() <= 0.5,
            "at threshold {threshold:.2} the chain ran at {:.2} s per block, want 45",
            r.average_seconds
        );
    }
    let old = simulate_hopping(steps, BLOCKS, SHARE, 0.5, true, 21);
    println!(
        "first form of the rule, for comparison: {:.0}% more coins, {:.1} s per block",
        (coins_against_steady(&old) - 1.0) * 100.0,
        old.average_seconds
    );
    assert!(
        coins_against_steady(&old) >= 1.2,
        "the first form of the rule was expected to reward burst mining; the simulation no longer shows what it was written to show"
    );
}
