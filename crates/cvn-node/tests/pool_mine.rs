//! Mining at a pool: what is read from the fast miner's output, the line
//! printed now and then, and how the fast miner is kept running.
//!
//! The fast miner is stood in for by this test program itself, started
//! again to run one of the two tests at the end, which are otherwise
//! passed over.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_node::start::fast_miner::{OfTheMachine, Times};
use cvn_node::start::pool_mine::{
    AtThePool, FAILURES_BORNE, Figures, PoolMinerState, REPEAT_AFTER, SPEED_FRESHNESS, hashes_text,
    pool_miner_report, run_pool_miner_once, supervise_pool_miner,
};

const TAKEN: &str = "[2026-12-12 10:00:05.120]  cpu      accepted (1/0) diff 2500 (31 ms)";
const SPEED: &str =
    "[2026-12-12 10:00:10.000]  miner    speed 10s/60s/15m 1234.5 1200.0 n/a H/s max 1300.0 H/s";
const USE_POOL: &str =
    "[2026-12-12 10:00:00.500]  net      use pool pool.example.org:28083  203.0.113.20";

fn figures(state: &PoolMinerState, now: Instant) -> Figures {
    state.figures(now)
}

// Go: `poolMinerState.read`.
#[test]
fn the_first_share_the_pool_takes_is_told_and_the_rest_are_counted() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        state.read(USE_POOL, now),
        Some("Connected to the pool.".to_string())
    );
    assert_eq!(
        state.read(TAKEN, now),
        Some(
            "The pool took this machine's first share. From here on it has a part in the blocks the pool finds."
                .to_string()
        )
    );
    assert_eq!(
        state.read("[..]  cpu      accepted (2/0) diff 2500 (29 ms)", now),
        None
    );
    assert_eq!(state.read("CPU  ACCEPTED (3/0) diff 2500", now), None);
    // Work handed out is not worth a line.
    assert_eq!(
        state.read(
            "[..]  net      new job from pool.example.org:28083 diff 2500 algo rx/0 height 5",
            now
        ),
        None
    );
    let read = figures(&state, now);
    assert_eq!(
        (read.connected, read.taken, read.late, read.refused),
        (true, 3, 0, 0)
    );
    // What only looks like it is no share.
    for line in [
        "unaccepted (4/0)",
        "accepted (/0)",
        "accepted (4/)",
        "accepted 4/0",
        "accepted (4-0)",
    ] {
        state.read(line, now);
    }
    assert_eq!(figures(&state, now).taken, 3);
}

// Go: `poolMinerState.read`, the `poolMinerRejected` case.
#[test]
fn a_share_that_came_too_late_is_counted_without_a_word_and_a_refused_one_is_told() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        state.read(
            "[..]  cpu      rejected (0/1) diff 2500 \"Stale share\" (20 ms)",
            now
        ),
        None
    );
    assert_eq!(
        state.read(
            "[..]  cpu      rejected (0/2) diff 2500 \"job is STALE\"",
            now
        ),
        None
    );
    assert_eq!(
        state.read(
            "[..]  cpu      rejected (0/3) diff 2500 \"Low difficulty share\" (20 ms)",
            now
        ),
        Some("The pool refused a share: Low difficulty share".to_string())
    );
    // The same complaint is not printed twice within two minutes, and is
    // counted each time.
    assert_eq!(
        state.read(
            "[..]  cpu      rejected (0/4) diff 2500 \"Low difficulty share\" (20 ms)",
            now + Duration::from_secs(60)
        ),
        None
    );
    assert_eq!(
        state.read(
            "[..]  cpu      rejected (0/5) diff 2500 \"Low difficulty share\" (20 ms)",
            now + REPEAT_AFTER
        ),
        Some("The pool refused a share: Low difficulty share".to_string())
    );
    // No reason given, and one that would steer the terminal.
    assert_eq!(
        state.read("rejected (0/6)", now),
        Some("The pool refused a share.".to_string())
    );
    assert_eq!(
        state.read("rejected (0/7) \"gone\u{1b}[2J\u{202e}dab\"", now),
        Some("The pool refused a share: gone [2J dab".to_string())
    );
    let read = figures(&state, now);
    assert_eq!((read.taken, read.late, read.refused), (0, 2, 5));
}

// Go: `poolMinerState.read`, the last part, and `figures`.
#[test]
fn a_miner_that_lost_its_pool_is_not_connected_and_its_speed_is_shown_while_fresh() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    state.read(USE_POOL, now);
    assert_eq!(state.read(SPEED, now), None);
    assert_eq!(figures(&state, now).speed, Some(1234.5));
    assert_eq!(
        figures(&state, now + SPEED_FRESHNESS - Duration::from_millis(1)).speed,
        Some(1234.5)
    );
    assert_eq!(figures(&state, now + SPEED_FRESHNESS).speed, None);

    for trouble in [
        "[..]  net      pool.example.org:28083 connect error: \"connection refused\"",
        "[..]  net      pool.example.org:28083 read error: \"end of file\"",
        "[..]  net      no active pools, stop mining",
    ] {
        state.read(USE_POOL, now);
        assert!(figures(&state, now).connected);
        state.read(trouble, now);
        assert!(!figures(&state, now).connected, "{trouble}");
    }
}

// Go: `poolMinerReport` and `hashesText`.
#[test]
fn the_report_gives_the_speed_and_the_shares() {
    assert_eq!(hashes_text(0.0), "0 H/s");
    assert_eq!(hashes_text(9_999.4), "9999 H/s");
    assert_eq!(hashes_text(10_000.0), "10.00 kH/s");
    assert_eq!(hashes_text(12_345.0), "12.35 kH/s");

    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        pool_miner_report(&state, now),
        "Not connected to the pool at the moment; the fast miner keeps trying · shares taken 0"
    );
    state.read(USE_POOL, now);
    assert_eq!(pool_miner_report(&state, now), "Connected · shares taken 0");
    state.read(SPEED, now);
    state.read(TAKEN, now);
    assert_eq!(pool_miner_report(&state, now), "1234 H/s · shares taken 1");
    state.read("rejected (1/1) \"stale\"", now);
    assert_eq!(
        pool_miner_report(&state, now),
        "1234 H/s · shares taken 1, too late 1"
    );
    state.read("rejected (1/2) \"bad\"", now);
    assert_eq!(
        pool_miner_report(&state, now),
        "1234 H/s · shares taken 1, too late 1, refused 1"
    );
    // A speed no longer fresh is not shown as the speed.
    assert_eq!(
        pool_miner_report(&state, now + SPEED_FRESHNESS),
        "Connected · shares taken 1, too late 1, refused 1"
    );
}

// ---------------------------------------------------------------------------
// Keeping the fast miner running
// ---------------------------------------------------------------------------

type Said = Arc<Mutex<Vec<String>>>;

fn around(stop: &Arc<AtomicBool>) -> (Arc<AtThePool>, Said) {
    let said: Said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let mut machine = OfTheMachine::plain();
    machine.times = Times {
        restart_pause: Duration::from_millis(10),
        ..Times::default()
    };
    let around = Arc::new(AtThePool {
        state: Arc::new(PoolMinerState::default()),
        say: Box::new(move |line| heard.lock().unwrap().push(line.to_string())),
        machine,
        stop: Arc::clone(stop),
    });
    (around, said)
}

/// This test program, and what makes it run one test that is otherwise
/// passed over, printing what the test prints.
fn stand_in(test: &str) -> (PathBuf, Vec<String>) {
    let arguments = [
        "--ignored",
        "--exact",
        test,
        "--nocapture",
        "--test-threads",
        "1",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    (std::env::current_exe().expect("this program"), arguments)
}

// Go: `runPoolMinerOnce` and `supervisePoolMiner`: what the miner prints is
// read, a miner that ends is started again, and one that ends three times
// within seconds of starting is given up on.
#[test]
fn a_fast_miner_that_keeps_ending_is_started_again_and_then_given_up_on() {
    let stop = Arc::new(AtomicBool::new(false));
    let (around, said) = around(&stop);
    let (path, arguments) = stand_in("stands_in_for_a_fast_miner_that_ends");
    assert_eq!(run_pool_miner_once(&path, &arguments, &around), Ok(()));
    let read = around.state.figures(Instant::now());
    assert_eq!((read.connected, read.taken, read.refused), (true, 2, 1));
    {
        let said = said.lock().unwrap();
        let lines: Vec<&str> = said.iter().map(String::as_str).collect();
        // The test program's own last line follows these.
        assert!(lines.len() >= 3, "{lines:?}");
        assert!(
            lines[0].ends_with(" [POOL] Connected to the pool."),
            "{lines:?}"
        );
        assert!(
            lines[1].ends_with(" [POOL] The pool took this machine's first share. From here on it has a part in the blocks the pool finds."),
            "{lines:?}"
        );
        assert!(
            lines[2].ends_with(" [POOL] The pool refused a share: Low difficulty share"),
            "{lines:?}"
        );
    }
    said.lock().unwrap().clear();

    assert_eq!(
        supervise_pool_miner(&path, &arguments, &around),
        Some("it stopped".to_string())
    );
    // A miner that is not running is not connected.
    assert!(!around.state.figures(Instant::now()).connected);
    let again = said
        .lock()
        .unwrap()
        .iter()
        .filter(|line| {
            line.ends_with(" [POOL] The fast miner is not running (it stopped). Starting it again.")
        })
        .count();
    assert_eq!(again, usize::try_from(FAILURES_BORNE).unwrap() - 1);

    // A program that cannot be started at all.
    let nowhere = path.with_file_name("no such program here");
    let reason = supervise_pool_miner(&nowhere, &arguments, &around).expect("given up on");
    assert_ne!(reason, "it stopped");
}

// Not in the Go program, which mines until it is closed: mining that is
// ended stops the fast miner and does not start it again.
#[test]
fn mining_that_is_ended_stops_the_fast_miner() {
    let stop = Arc::new(AtomicBool::new(false));
    let (around, said) = around(&stop);
    let (path, arguments) = stand_in("stands_in_for_a_fast_miner_that_runs_on");
    let ending = {
        let (around, stop) = (Arc::clone(&around), Arc::clone(&stop));
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(20);
            while !around.state.figures(Instant::now()).connected && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            stop.store(true, Ordering::SeqCst);
        })
    };
    let started = Instant::now();
    assert_eq!(supervise_pool_miner(&path, &arguments, &around), None);
    ending.join().expect("the thread that ends it");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(
        !said
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("Starting it again")),
        "{:?}",
        said.lock().unwrap()
    );
}

#[test]
#[ignore = "run by the tests above, as a stand-in for the fast miner"]
fn stands_in_for_a_fast_miner_that_ends() {
    println!("{USE_POOL}");
    println!("{TAKEN}");
    println!("[..]  cpu      accepted (2/0) diff 2500 (30 ms)");
    println!("[..]  cpu      rejected (2/1) diff 2500 \"Low difficulty share\" (20 ms)");
}

#[test]
#[ignore = "run by the tests above, as a stand-in for the fast miner"]
fn stands_in_for_a_fast_miner_that_runs_on() {
    println!("{USE_POOL}");
    std::thread::sleep(Duration::from_secs(60));
}
