//! Go: miner_status_test.go (TestTheMinerWindowSaysWhatTheNodeIsDoing,
//! TestTheShortStatusFitsTheHeading, TestAverageOfLast, TestProgressBar,
//! TestTheFastMinersRetriesAreNotShown).
//!
//! The Go program keeps what the status reads in three variables
//! (`IsSyncingActive`, `MiningHoldActive`, `networkHeightHeard`) and the
//! reason in a fourth. Here a `MiningHold` holds the last three, and
//! whether the node is catching up is handed to `status`.

use cvn_node::miner::{MiningHold, average_of_last};
use cvn_node::said::progress_bar;

/// The miner window says what the node is doing. Seen on the development
/// network (18 November 2026): a miner started after half an hour's stop
/// showed "Mining at 0 H/s" and a stream of the fast miner's errors for two
/// minutes, with nothing to say it was only waiting.
///
/// Go: TestTheMinerWindowSaysWhatTheNodeIsDoing
#[test]
fn the_miner_window_says_what_the_node_is_doing() {
    let mut hold = MiningHold::default();

    hold.set_network_height_heard(0);
    let (text, working) = hold.status(false, 100);
    assert!(
        working && text == "UP TO DATE",
        "a node that is mining says {text:?} (working: {working})"
    );

    // Catching up, with the network's height known: progress, with a bar.
    hold.set_network_height_heard(400);
    let (text, working) = hold.status(true, 100);
    assert!(
        !working
            && text.contains("block #100 of #400")
            && text.contains("25%")
            && text.contains("[#####...............]"),
        "a node a quarter of the way there says {text:?} (working: {working})"
    );

    // Catching up, height not known.
    hold.set_network_height_heard(0);
    let (text, working) = hold.status(true, 100);
    assert!(
        !working && text.contains("CATCHING UP"),
        "a node catching up says {text:?} (working: {working})"
    );

    // Held back with nobody ahead: the reason is shown.
    hold.set_network_height_heard(100);
    hold.set(
        true,
        "no other node could be reached to confirm this node is up to date",
    );
    let (text, working) = hold.status(false, 100);
    assert!(
        !working && text.contains("WAITING: no other node could be reached"),
        "a node waiting for its peers says {text:?} (working: {working})"
    );
    // Held back behind the network: progress again.
    hold.set_network_height_heard(200);
    let (text, _) = hold.status(false, 100);
    assert!(
        text.contains("block #100 of #200") && text.contains("50%"),
        "a node held back behind the network says {text:?}"
    );
    hold.set(false, "");
    let (text, working) = hold.status(false, 200);
    assert!(
        working && text == "UP TO DATE",
        "after the hold the node says {text:?} (working: {working})"
    );
}

/// The heading has room for a word or two; the full text goes on its own line.
///
/// Go: TestTheShortStatusFitsTheHeading
#[test]
fn the_short_status_fits_the_heading() {
    // (catching up, held, heard, want)
    let cases = [
        (false, false, 0, "UP TO DATE"),
        (true, false, 400, "CATCHING UP 25%"),
        (true, false, 0, "CATCHING UP"),
        (false, true, 0, "WAITING"),
    ];
    for (catching_up, held, heard, want) in cases {
        let mut hold = MiningHold::default();
        if held {
            hold.set(true, "");
        }
        hold.set_network_height_heard(heard);
        let got = hold.status_short(catching_up, 100);
        assert!(
            got == want && got.len() <= 24,
            "short status {got:?}, want {want:?}, and no longer than 24 characters"
        );
    }
}

/// Go: TestAverageOfLast
#[test]
fn average_of_last_gives_the_average_of_the_newest_readings() {
    let got = average_of_last(&[], 15);
    assert!(got == 0.0, "no readings average {got}, want 0");
    let got = average_of_last(&[2.0, 4.0], 15);
    assert!(got == 3.0, "two readings average {got}, want 3");
    let got = average_of_last(&[100.0, 100.0, 1.0, 2.0, 3.0], 3);
    assert!(got == 2.0, "the newest three average {got}, want 2");
}

/// Go: TestProgressBar
#[test]
fn progress_bar_draws_done_out_of_total() {
    // (done, total, want)
    let cases = [
        (0, 10, "[..........]"),
        (5, 10, "[#####.....]"),
        (10, 10, "[##########]"),
        (15, 10, "[##########]"), // never longer than its width
        (3, 0, "[..........]"),   // nothing known
        (-1, 10, "[..........]"),
    ];
    for (done, total, want) in cases {
        let got = progress_bar(done, total, 10);
        assert_eq!(got, want, "{done} of {total} draws {got}, want {want}");
    }
}

/// While the node is not handing out work the fast miner asks again every
/// few seconds, and each refusal used to put two errors on screen.
///
/// Go: TestTheFastMinersRetriesAreNotShown
#[test]
fn the_fast_miners_retries_are_not_shown() {
    use std::time::{Duration, Instant};

    let mut waiting = cvn_node::start::fast_miner::Waiting::default();
    let start = Instant::now();
    let refusal = r#"[2026-11-18 19:53:57.101]  net      127.0.0.1:28083 error: "the node is not ready to hand out work yet", code: -1"#;
    let closed = r#"[2026-11-18 19:53:57.102]  net      127.0.0.1:28083 read error: "end of file""#;

    // A closed connection with no refusal before it is a real fault and is
    // shown.
    assert!(
        !waiting.hides(closed, start),
        "a lost connection was hidden although the node had refused nothing"
    );
    assert!(
        waiting.hides(refusal, start + Duration::from_secs(1)),
        "the node's own \"not ready\" answer was shown"
    );
    assert!(
        waiting.hides(closed, start + Duration::from_secs(2)),
        "the closed connection that follows a refusal was shown"
    );
    // Long after the last refusal, a lost connection is shown again.
    assert!(
        !waiting.hides(closed, start + Duration::from_secs(60)),
        "a lost connection a minute after the last refusal was hidden"
    );
    assert!(
        !waiting.hides(
            "[2026-11-18 19:56:01.000]  cpu      READY threads 32/32 (32) huge pages 100% 32/32",
            start
        ),
        "an ordinary line was hidden"
    );
}
