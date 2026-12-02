//! mining_readiness_test.go

use cvn_core::difficulty::{
    HEARTBEAT_MAX_DIFFICULTY, HEARTBEAT_MIN_DIFFICULTY, HEARTBEAT_STALL_AFTER_SECONDS,
    HEARTBEAT_STALL_STEP_SECONDS, HEARTBEAT_TARGET_SECONDS, retarget_anchored,
};

use crate::common::network;

/// Go: TestHeartbeatRetarget
#[test]
fn heartbeat_retarget() {
    // Go does not choose a network here; it runs on the one it starts with,
    // the CVN Testnet.
    let steps = network("cvn_testnet").exponential_steps;
    const DIFFICULTY: i64 = 90_000_000;
    // The rule with the chain exactly on schedule.
    let heartbeat_retarget = |parent_difficulty, parent_solve_seconds, gap_seconds| {
        retarget_anchored(
            steps,
            parent_difficulty,
            parent_solve_seconds,
            gap_seconds,
            0,
            HEARTBEAT_MIN_DIFFICULTY,
        )
    };
    let got = heartbeat_retarget(DIFFICULTY, HEARTBEAT_TARGET_SECONDS, 10);
    assert_eq!(
        got, DIFFICULTY,
        "a parent solved exactly on target changed difficulty to {got}"
    );
    // The fastest parent gives a step of 44/900: e^0.0489, a rise of 5.01%.
    let got = heartbeat_retarget(DIFFICULTY, 1, 10);
    assert!(
        got > DIFFICULTY && got <= DIFFICULTY + DIFFICULTY * 502 / 10000,
        "a fast parent should raise difficulty by about 5% at most, got {got}"
    );
    // The slowest gives a step of -0.5: e^-0.5 is 0.6065.
    let got = heartbeat_retarget(DIFFICULTY, 100_000, 10);
    assert!(
        (DIFFICULTY * 60 / 100..=DIFFICULTY * 61 / 100).contains(&got),
        "a very slow parent should lower difficulty by about 39%, got {got}"
    );
    // Stall relief: one halving at the threshold, another per further step.
    let on_target = heartbeat_retarget(DIFFICULTY, HEARTBEAT_TARGET_SECONDS, 10);
    let got = heartbeat_retarget(
        DIFFICULTY,
        HEARTBEAT_TARGET_SECONDS,
        HEARTBEAT_STALL_AFTER_SECONDS,
    );
    assert_eq!(
        got,
        on_target / 2,
        "at the stall threshold difficulty should halve, got {got}"
    );
    let got = heartbeat_retarget(
        DIFFICULTY,
        HEARTBEAT_TARGET_SECONDS,
        HEARTBEAT_STALL_AFTER_SECONDS + HEARTBEAT_STALL_STEP_SECONDS,
    );
    assert_eq!(
        got,
        on_target / 4,
        "one step past the stall threshold difficulty should quarter, got {got}"
    );
    let got = heartbeat_retarget(DIFFICULTY, HEARTBEAT_TARGET_SECONDS, 100_000_000);
    assert_eq!(
        got, HEARTBEAT_MIN_DIFFICULTY,
        "difficulty fell below the minimum: {got}"
    );
    let got = heartbeat_retarget(HEARTBEAT_MAX_DIFFICULTY, 1, 10);
    assert_eq!(
        got, HEARTBEAT_MAX_DIFFICULTY,
        "difficulty rose above the maximum: {got}"
    );
}
