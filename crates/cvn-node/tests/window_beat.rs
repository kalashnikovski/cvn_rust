//! The beat the miner window is redrawn on.
//!
//! The Go program redraws on a ticker of four seconds (`runDashboard`,
//! `dashboard.go`). A ticker ticks by the clock however long a round takes;
//! when a round overruns one tick or more, one tick waits to be taken, so
//! the next round follows at once, and the ticks missed beyond that are let
//! go. `next_round_due` keeps that beat.

use std::time::{Duration, Instant};

use cvn_node::start::run::next_round_due;
use cvn_node::start::window::DASHBOARD_INTERVAL;

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn millis(count: u64) -> Duration {
    Duration::from_millis(count)
}

#[test]
fn the_window_is_redrawn_every_four_seconds() {
    assert_eq!(DASHBOARD_INTERVAL, seconds(4));
}

#[test]
fn a_round_that_ends_in_time_is_followed_by_one_on_the_beat() {
    let beat = Instant::now();
    // However long the round took, the next is four seconds after the
    // moment this one was due, not four seconds after it ended.
    for took in [millis(0), millis(1), millis(900), millis(3999), seconds(4)] {
        let (due, on_beat) = next_round_due(beat, beat + took);
        assert_eq!(due, beat + seconds(4), "after a round of {took:?}");
        assert_eq!(on_beat, beat + seconds(4), "after a round of {took:?}");
    }
}

#[test]
fn a_round_that_overruns_is_followed_at_once_and_the_beat_is_kept() {
    let beat = Instant::now();
    // One tick was missed: it waits to be taken, so the next round is at
    // once, and it stands for the tick at four seconds.
    let now = beat + seconds(5);
    let (due, on_beat) = next_round_due(beat, now);
    assert_eq!(due, now);
    assert_eq!(on_beat, beat + seconds(4));
    // The round after that is on the beat again, at eight seconds.
    let (due, on_beat) = next_round_due(on_beat, now + millis(300));
    assert_eq!(due, beat + seconds(8));
    assert_eq!(on_beat, beat + seconds(8));
}

#[test]
fn rounds_missed_beyond_the_one_that_waits_are_let_go() {
    let beat = Instant::now();
    // A round that took thirteen seconds missed the ticks at four, eight
    // and twelve. One round follows at once; the next is at sixteen.
    let now = beat + seconds(13);
    let (due, on_beat) = next_round_due(beat, now);
    assert_eq!(due, now);
    assert_eq!(on_beat, beat + seconds(12));
    let (due, on_beat) = next_round_due(on_beat, now + millis(300));
    assert_eq!(due, beat + seconds(16));
    assert_eq!(on_beat, beat + seconds(16));

    // A round that ends just before a tick is followed at once, and the
    // one after falls on that tick.
    let now = beat + millis(7999);
    let (due, on_beat) = next_round_due(beat, now);
    assert_eq!(due, now);
    assert_eq!(on_beat, beat + seconds(4));
    let (due, _) = next_round_due(on_beat, now + millis(1));
    assert_eq!(due, beat + seconds(8));
}
