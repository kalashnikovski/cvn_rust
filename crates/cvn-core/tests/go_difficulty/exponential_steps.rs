//! exponential_steps_test.go

use cvn_core::difficulty::{
    HEARTBEAT_DRIFT_DAMPING, HEARTBEAT_TARGET_SECONDS, HEARTBEAT_WINDOW, exp_step_factor,
    retarget_anchored,
};

use crate::common::network;

/// exp_step_factor is whole-number arithmetic that every node must agree on to
/// the last digit. These values pin it: if a change of compiler, machine or
/// code ever moved one of them, nodes would disagree about difficulty. They
/// were checked against a separate implementation of the same series. Over
/// the whole range the rule can ask for, the series lies within eight parts
/// in 2^64 of the true e^x (rounding toward zero at each term).
///
/// Go: TestExpStepFactorIsPinned
#[test]
fn exp_step_factor_is_pinned() {
    let scale = HEARTBEAT_TARGET_SECONDS * HEARTBEAT_WINDOW * HEARTBEAT_DRIFT_DAMPING; // 180,000
    let pinned = [
        (0, "18446744073709551616"), // 2^64 exactly
        (1, "18446846555905744727"),
        (-1, "18446641592082702457"),
        (8800, "19370993578904439454"), // the fastest parent, on schedule
        (10600, "19565675300958775648"), // the largest step up
        (-90000, "11188515852577165300"), // the slowest parent, on schedule
        (-91800, "11077188259743953767"), // the largest step down
    ];
    for (numerator, want) in pinned {
        let got = exp_step_factor(numerator, scale).to_string();
        assert_eq!(
            got, want,
            "exp_step_factor({numerator}, {scale}) = {got}, want {want}"
        );
    }
}

/// It really is e^x: against floating point over the whole range the rule
/// can ask for, and a little beyond.
///
/// Go: TestExpStepFactorIsTheExponential
#[test]
fn exp_step_factor_is_the_exponential() {
    let scale = 180_000;
    let two64 = 2f64.powi(64);
    for numerator in (-200_000..=200_000).step_by(137) {
        let factor: f64 = exp_step_factor(numerator, scale)
            .to_string()
            .parse()
            .expect("a whole number reads as a float");
        let got = factor / two64;
        let want = (numerator as f64 / scale as f64).exp();
        assert!(
            (got - want).abs() <= want * 1e-13,
            "exp_step_factor({numerator}, {scale}) is {got:.16} of 2^64, e^x is {want:.16}"
        );
    }
}

/// The point of the change: a run of steps comes to what their sum says, so
/// that sharing the same span of time out differently between blocks leaves
/// difficulty where it would have been.
///
/// Go: TestStepsComeToTheirSum
#[test]
fn steps_come_to_their_sum() {
    let network = network("devnet");
    const START: i64 = 900_000_000;
    let minimum = 5000;
    let walk = |exponential_steps: bool, solve_times: &[i64]| {
        let mut difficulty = START;
        for &solve in solve_times {
            difficulty = retarget_anchored(exponential_steps, difficulty, solve, 10, 0, minimum);
        }
        difficulty
    };
    // Thirteen blocks whose dates span 13 x 45 seconds, shared out three ways.
    let even = walk(
        network.exponential_steps,
        &[45, 45, 45, 45, 45, 45, 45, 45, 45, 45, 45, 45, 45],
    );
    let lumpy_run = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 573]; // 12 x 1 + 573 = 585; the last is capped at 495
    let lumpy = walk(network.exponential_steps, &lumpy_run);
    let two_step = walk(
        network.exponential_steps,
        &[20, 70, 20, 70, 20, 70, 20, 70, 20, 70, 20, 70, 45],
    );
    assert_eq!(
        even, START,
        "thirteen on-time blocks moved difficulty from {START} to {even}"
    );
    let diff = (two_step - START).abs() as f64 / START as f64;
    assert!(
        diff <= 1e-6,
        "blocks alternately 20 and 70 seconds apart left difficulty at {two_step}, want {START}"
    );
    // The lumpy run is capped at 495 seconds for its slow block, so its steps
    // sum to (12 x 44 - 450)/900, above zero: difficulty must end HIGHER
    // than it began. Under the first form of the rule it ended lower, which
    // is what a miner choosing dates lived on.
    assert!(
        lumpy > START,
        "twelve fast blocks and one slow one left difficulty at {lumpy}, at or below the {START} it began at"
    );
    let want = START as f64 * ((12 * 44 - 450) as f64 / 900.0).exp();
    assert!(
        (lumpy as f64 - want).abs() <= want * 1e-6,
        "twelve fast blocks and one slow one left difficulty at {lumpy}, want about {want:.0}"
    );

    // Go: Params.ExponentialSteps = false
    let old = walk(false, &lumpy_run);
    assert!(
        old < START,
        "under the first form of the rule the same run was expected to end below {START}, got {old}; this test no longer shows the difference"
    );
}
