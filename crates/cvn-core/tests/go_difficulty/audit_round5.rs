//! audit_round5_test.go

use cvn_core::difficulty::{HEARTBEAT_MAX_DIFFICULTY, HEARTBEAT_TARGET_SECONDS, retarget_anchored};

use crate::common::network;

/// Round 5: the whole rule, not only the series inside it, is pinned at its
/// limits: the smallest difficulty with the largest step up, a mid value and
/// the largest difficulty with the largest step down. The multiplication, the
/// shift by 64 bits, the floor and the ceiling are all in these figures.
///
/// Go: TestTheWholeStepIsPinned
#[test]
fn the_whole_step_is_pinned() {
    let network = network("devnet");
    // drift far beyond its cap, either way
    const FAR_AHEAD: i64 = -1_000_000;
    const FAR_BEHIND: i64 = 1_000_000;
    // (difficulty, solve, drift, want)
    let mut cases = vec![
        (5000, 1, FAR_AHEAD, 5303),            // step +10600/180000
        (1_000_000, 495, FAR_BEHIND, 600_496), // step -91800/180000
        (
            HEARTBEAT_MAX_DIFFICULTY,
            495,
            FAR_BEHIND,
            21_635_133_319_812_410,
        ), // the same, from the ceiling
        (
            HEARTBEAT_MAX_DIFFICULTY,
            1,
            FAR_AHEAD,
            HEARTBEAT_MAX_DIFFICULTY,
        ), // a rise from the ceiling stays there
        (5000, 495, FAR_BEHIND, 5000),         // a fall from the floor stays there
        (1_000_000, HEARTBEAT_TARGET_SECONDS, 0, 1_000_000), // no step at all
        (1_000_000, HEARTBEAT_TARGET_SECONDS - 1, 0, 1_001_112), // one second fast
        (1_000_000, HEARTBEAT_TARGET_SECONDS + 1, 0, 998_890), // one second slow
    ];
    // The result is rounded to the nearest whole number. At the lowest
    // difficulty a small step up is kept (it used to be cut away) and a
    // small step down is not enough to move it.
    cases.extend([
        (5000, HEARTBEAT_TARGET_SECONDS, -30, 5001), // step +30/180000: 5000.83
        (5000, HEARTBEAT_TARGET_SECONDS, 1, 5000),   // step -1/180000: 4999.97
    ]);
    for (difficulty, solve, drift, want) in cases {
        let got = retarget_anchored(
            network.exponential_steps,
            difficulty,
            solve,
            10,
            drift,
            5000,
        );
        assert_eq!(
            got, want,
            "difficulty {difficulty}, parent took {solve} s, drift {drift}: got {got}, want {want}"
        );
    }
}
