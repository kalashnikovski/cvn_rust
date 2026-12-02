//! audit_round3_test.go

use cvn_core::difficulty::{
    HEARTBEAT_LAUNCH_BLOCKS, HEARTBEAT_RAMP_BLOCKS, HEARTBEAT_STALL_AFTER_SECONDS,
    HEARTBEAT_STALL_STEP_SECONDS, launch_ramp_gap,
};

/// Round 2.5 finding: relief for a late block came back in full on the first
/// block after the launch window. Whoever mined the window could date its
/// blocks close together, let the real clock run on, and have block 21 read
/// as hours late: the burst the window prevents, one block later.
///
/// Go: TestReliefReturnsGraduallyAfterTheLaunchWindow
#[test]
fn relief_returns_gradually_after_the_launch_window() {
    // Go chooses the devnet here; the ramp takes no network, so there is
    // nothing to choose.
    let hours_late = 6 * 3600;
    for (height, halvings) in [
        (HEARTBEAT_LAUNCH_BLOCKS + 1, 1),
        (HEARTBEAT_LAUNCH_BLOCKS + 2, 2),
        (HEARTBEAT_LAUNCH_BLOCKS + 10, 10),
    ] {
        let capped = launch_ramp_gap(height, hours_late);
        // The gap that earns exactly that many halvings, and no more.
        let got = (capped - HEARTBEAT_STALL_AFTER_SECONDS) / HEARTBEAT_STALL_STEP_SECONDS + 1;
        assert_eq!(
            got, halvings,
            "block {height}, hours late: counted as {capped} s late, which earns {got} halvings; want {halvings}"
        );
    }
    // A block that is only a little late is not affected.
    let got = launch_ramp_gap(HEARTBEAT_LAUNCH_BLOCKS + 1, 100);
    assert_eq!(
        got, 100,
        "a block 100 s after its parent is counted as {got} s late"
    );
    // After the ramp the ordinary rule is back in full.
    let got = launch_ramp_gap(HEARTBEAT_LAUNCH_BLOCKS + HEARTBEAT_RAMP_BLOCKS, hours_late);
    assert_eq!(
        got, hours_late,
        "after the ramp a block {hours_late} s late is counted as {got} s late"
    );
}
