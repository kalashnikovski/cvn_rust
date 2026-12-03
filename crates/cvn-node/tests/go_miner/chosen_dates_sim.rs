//! Go: chosen_dates_sim_test.go (TestChoosingDatesDoesNotPayTheLargestMiner).
//!
//! The Go test draws its random numbers with `math/rand`, and Rust cannot
//! repeat Go's run of numbers: `random.rs` has a generator of its own. So the
//! figures of a run differ a little from Go's. The limits the test checks are
//! the Go test's own.
//!
//! `TestChosenDatesTable` and `TestRound5DatePatterns` are not translated:
//! each skips itself unless `CVN_CHOSEN_DATES_TABLE` is set, and only prints
//! tables.

use std::collections::HashMap;

use cvn_core::difficulty::{
    HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS, HEARTBEAT_STALL_AFTER_SECONDS, HEARTBEAT_TARGET_SECONDS,
    retarget_anchored,
};
use cvn_node::miner::{MINER_CLOCK_MARGIN, date_claiming_relief};

use crate::common::network;
use crate::random::Random;

/// What one run gives.
struct ChosenDatesResult {
    seconds_per_block: f64,
    /// Coins per day against mining steadily with honest dates.
    attacker_coins: f64,
    /// Stalled: the pattern drove difficulty up without end, which costs the
    /// miner who tries it everything. The other figures are then not filled
    /// in.
    stalled: bool,
}

/// Round 4, finding 1: a miner with nearly all the hashrate can gain by
/// choosing the dates of its blocks. It dates a run of blocks one second
/// after their parents, which raises difficulty by about 5% a block while the
/// chain's dates fall behind the clock; then it dates one block far after its
/// parent (still within what the clock allows), which halves the difficulty
/// in one step. This runs that strategy second by second against the real
/// arithmetic (`retarget_anchored`, with late-block relief not inherited),
/// with honest miners who date their blocks truthfully.
///
/// `run` blocks are dated one second after their parents, then one block
/// `jump` seconds after its parent (as far as the clock allows). run = 0 means
/// the attacker dates honestly. run = -1 is another pattern (round 5): every
/// block one second after its parent, except that the moment the clock allows
/// a date `jump` seconds after the parent, the block is dated exactly that. A
/// jump of zero or less means "as far ahead as the clock allows, once that is
/// at least -jump seconds after the parent". `honest_claim_ahead` is how far
/// ahead of the clock the honest miners will date a block in order to reach a
/// late-block halving (Go: `simHonestClaimAhead`); zero dates with the true
/// time.
fn simulate_chosen_dates(
    exponential_steps: bool,
    blocks: i64,
    attacker_share: f64,
    run: i64,
    jump: i64,
    seed: i64,
    honest_claim_ahead: i64,
) -> ChosenDatesResult {
    const TOTAL_RATE: f64 = 20000.0;
    let mut random = Random::new(seed);
    let attacker_rate = TOTAL_RATE * attacker_share;
    let honest_rate = TOTAL_RATE - attacker_rate;
    let fair = (TOTAL_RATE * HEARTBEAT_TARGET_SECONDS as f64) as i64;

    let mut base = fair; // what the block being mined is worked out from (rule B)
    let mut parent_solve = HEARTBEAT_TARGET_SECONDS;
    // The real clock, and the dates on the chain.
    let mut now: i64 = 1000;
    let mut parent_date = now;
    let first_date = parent_date;
    let mut since_jump: i64 = 0;
    let mut attacker_won: i64 = 0;

    // The difficulty of the block being mined depends on its date only
    // through the number of late-block halvings, so the real rule is asked
    // once for each number of halvings that comes up, not once a second.
    let mut known: HashMap<i64, i64> = HashMap::new();
    for i in 1..=blocks {
        known.clear();
        let date: i64;
        let mut by_attacker = false;
        let block_started = now;
        loop {
            now += 1;
            if now - block_started > 200_000 {
                return ChosenDatesResult {
                    seconds_per_block: 0.0,
                    attacker_coins: 0.0,
                    stalled: true,
                };
            }
            // Honest miners date a block with the true time (or just after
            // its parent).
            let mut honest_date = now;
            if honest_date <= parent_date {
                honest_date = parent_date + 1;
            }
            if honest_claim_ahead > 0 {
                honest_date =
                    date_claiming_relief(parent_date, honest_date, now + honest_claim_ahead);
            }
            // The attacker's date for this second.
            let mut attacker_date = honest_date;
            if run == -1 {
                attacker_date = parent_date + 1;
                if parent_date + jump <= now + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS {
                    attacker_date = parent_date + jump;
                }
            }
            if run > 0 {
                attacker_date = parent_date + 1;
                if since_jump >= run {
                    let limit = now + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
                    let want = parent_date + jump;
                    if jump > 0 && want <= limit {
                        attacker_date = want;
                    } else if jump <= 0 && limit - parent_date >= -jump {
                        // jump <= 0: as far ahead as the clock allows, once
                        // that is at least -jump seconds after the parent.
                        attacker_date = limit;
                    }
                }
            }
            // A block dated ahead of the clock by more than the limit is
            // refused.
            if attacker_date > now + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS {
                attacker_date = now + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
            }
            let mut difficulty_at = |date: i64| -> i64 {
                let gap = date - parent_date;
                let mut halvings = 0;
                if gap >= HEARTBEAT_STALL_AFTER_SECONDS {
                    halvings = (gap - HEARTBEAT_STALL_AFTER_SECONDS)
                        / cvn_core::difficulty::HEARTBEAT_STALL_STEP_SECONDS
                        + 1;
                }
                if let Some(value) = known.get(&halvings) {
                    return *value;
                }
                let drift = (parent_date - first_date) - (i - 1) * HEARTBEAT_TARGET_SECONDS;
                let value =
                    retarget_anchored(exponential_steps, base, parent_solve, gap, drift, 5000);
                known.insert(halvings, value);
                value
            };
            let p_attacker = 1.0 - (-attacker_rate / difficulty_at(attacker_date) as f64).exp();
            let mut p_honest = 0.0;
            if honest_rate > 0.0 {
                p_honest = 1.0 - (-honest_rate / difficulty_at(honest_date) as f64).exp();
            }
            let roll = random.float64();
            if roll < p_attacker {
                date = attacker_date;
                by_attacker = true;
                break;
            }
            if roll < p_attacker + p_honest {
                date = honest_date;
                break;
            }
        }
        let drift = (parent_date - first_date) - (i - 1) * HEARTBEAT_TARGET_SECONDS;
        let gap = date - parent_date;
        // Unrelieved.
        base = retarget_anchored(exponential_steps, base, parent_solve, 0, drift, 5000);
        parent_solve = gap;
        parent_date = date;
        if by_attacker {
            attacker_won += 1;
            if run > 0 && gap >= HEARTBEAT_STALL_AFTER_SECONDS {
                since_jump = 0;
            } else {
                since_jump += 1;
            }
        }
    }
    let elapsed = (now - 1000) as f64;
    ChosenDatesResult {
        seconds_per_block: elapsed / blocks as f64,
        attacker_coins: (attacker_won as f64 / elapsed)
            / (attacker_share / HEARTBEAT_TARGET_SECONDS as f64),
        stalled: false,
    }
}

/// Choosing block dates must not pay, whatever share of the hashrate a miner
/// has, and must not move the chain off its 45 seconds. Under the first form
/// of the rule it paid a 94% miner about 9%; that comparison is kept in view.
///
/// Go: TestChoosingDatesDoesNotPayTheLargestMiner
#[test]
fn choosing_dates_does_not_pay_the_largest_miner() {
    // Go does not choose a network here; it runs on the settings the program
    // was left with, which are those of a network with exponential steps.
    let steps = network("devnet").exponential_steps;
    assert!(steps, "the devnet takes exponential steps");
    const BLOCKS: i64 = 20000;
    for share in [1.0, 0.94, 0.85] {
        for (run, jump) in [(4, 495), (8, 495), (12, 495), (6, 360), (16, 720)] {
            let r = simulate_chosen_dates(steps, BLOCKS, share, run, jump, 5, 0);
            if r.stalled {
                continue; // the pattern ruins the miner who tries it
            }
            assert!(
                r.attacker_coins <= 1.02,
                "share {:.0}%, {run} fast then +{jump} s: {:.1}% more coins than steady mining",
                share * 100.0,
                (r.attacker_coins - 1.0) * 100.0
            );
            assert!(
                (r.seconds_per_block - 45.0).abs() <= 0.5,
                "share {:.0}%, {run} fast then +{jump} s: the chain ran at {:.2} s per block, want 45",
                share * 100.0,
                r.seconds_per_block
            );
        }
    }
    // Round 5: a miner with part of the hashrate, dating every block one
    // second after its parent and claiming the late-block halving the moment
    // the clock allows. Honest miners here do what the program's miner now
    // does (`miner_block_date`): they claim that halving as early as they
    // will. Compared with honest dating by the same miner, on the same random
    // numbers.
    const LONG_RUN: i64 = 60000;
    let honest_claim = HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS - MINER_CLOCK_MARGIN;
    for share in [0.94, 0.75, 0.60, 0.35] {
        let honest = simulate_chosen_dates(steps, LONG_RUN, share, 0, 0, 5, honest_claim);
        for jump in [360, 540] {
            let r = simulate_chosen_dates(steps, LONG_RUN, share, -1, jump, 5, honest_claim);
            if r.stalled {
                continue;
            }
            let gain = r.attacker_coins - honest.attacker_coins;
            assert!(
                gain <= 0.01,
                "share {:.0}%, blocks one second apart and +{jump} s claimed early: {:.2}% more coins than the same miner dating honestly",
                share * 100.0,
                gain * 100.0
            );
        }
    }
    // Before honest miners did so, that pattern paid about 1%.
    let before = simulate_chosen_dates(steps, LONG_RUN, 0.60, -1, 360, 5, 0).attacker_coins
        - simulate_chosen_dates(steps, LONG_RUN, 0.60, 0, 0, 5, 0).attacker_coins;
    println!(
        "with honest miners dating by the clock alone, for comparison: {:.2}% more coins at 60% of the hashrate",
        before * 100.0
    );
    assert!(
        before >= 0.006,
        "the early claim was expected to pay when honest miners do not make it; the simulation no longer shows what it was written to show"
    );

    let old = simulate_chosen_dates(false, BLOCKS, 0.94, 8, 495, 5, 0);
    println!(
        "first form of the rule, for comparison: {:.1}% more coins, {:.1} s per block",
        (old.attacker_coins - 1.0) * 100.0,
        old.seconds_per_block
    );
    assert!(
        old.attacker_coins >= 1.05,
        "the first form of the rule was expected to reward chosen dates; the simulation no longer shows what it was written to show"
    );
}
