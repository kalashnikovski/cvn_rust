//! The miner's window (Go: `dashboard.go` and `terminal_colors.go`).
//!
//! Every four seconds the node works out how fast it is mining and, when a
//! person is watching, redraws the window: the height, the balance of the
//! mining address, the speed over the last minute, quarter hour, hour and
//! day, whether it is mining or why not, and the last few lines of what
//! has happened. Run as a service, with nobody watching, it writes one
//! line every few minutes instead.
//!
//! What is here works the figures out and writes the lines. Clearing the
//! screen and waiting four seconds are the loop's, in `run.rs`.

use std::time::Duration;

use crate::miner::average_of_last;

/// How often the window is redrawn.
pub const DASHBOARD_INTERVAL: Duration = Duration::from_secs(4);
/// How many readings, one each interval, make up each average.
pub const READINGS_IN_A_MINUTE: usize = 15;
pub const READINGS_IN_15_MINUTES: usize = 225;
pub const READINGS_IN_AN_HOUR: usize = 900;
pub const READINGS_IN_A_DAY: usize = 21_600;

/// How many lines the window's heading takes: three for the title, three
/// of figures, the status line, one rule, the "recent activity" line and
/// the rule under it.
pub const DASHBOARD_HEADING_LINES: i64 = 10;

/// What makes the sign before it a picture.
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();
const PICK: char = char::from_u32(0x26cf).unwrap();
const SATELLITE: char = char::from_u32(0x1f6f0).unwrap();

const GREEN: &str = "\x1b[92m";
const PURPLE: &str = "\x1b[38;5;141m";
const RESET: &str = "\x1b[0m";

/// The averages shown in the window, in millions of hashes a second, as
/// the rest of the program counts speed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Speeds {
    pub now: f64,
    pub last_minute: f64,
    pub last_15_minutes: f64,
    pub last_hour: f64,
    pub last_day: f64,
}

/// The mining speed at each reading, kept for as long as each average
/// covers.
#[derive(Debug, Clone, Default)]
pub struct Readings {
    last_15_minutes: Vec<f64>,
    last_hour: Vec<f64>,
    last_day: Vec<f64>,
}

/// Adds a reading and drops the oldest once more than `keep` are held
/// (Go: `appendKeeping`).
pub fn append_keeping(readings: &mut Vec<f64>, reading: f64, keep: usize) {
    readings.push(reading);
    if readings.len() > keep {
        readings.remove(0);
    }
}

impl Readings {
    /// Takes the speed over the interval just ended, adds it to the
    /// readings kept, and gives the averages (Go: `recordMiningSpeed`).
    /// `hashes` is how many the built-in miner tried in the interval;
    /// `reported` is the speed the fast miner last reported, in hashes a
    /// second, while it does the work.
    pub fn record(&mut self, hashes: u64, reported: Option<f64>) -> Speeds {
        let mut now = hashes as f64 / DASHBOARD_INTERVAL.as_secs_f64() / 1_000_000.0;
        if let Some(reported) = reported {
            now = reported / 1_000_000.0;
        }
        append_keeping(&mut self.last_15_minutes, now, READINGS_IN_15_MINUTES);
        append_keeping(&mut self.last_hour, now, READINGS_IN_AN_HOUR);
        append_keeping(&mut self.last_day, now, READINGS_IN_A_DAY);
        // The longer averages cover only the time since the miner started
        // until their window has filled.
        Speeds {
            now,
            last_minute: average_of_last(&self.last_15_minutes, READINGS_IN_A_MINUTE),
            last_15_minutes: average_of_last(&self.last_15_minutes, self.last_15_minutes.len()),
            last_hour: average_of_last(&self.last_hour, self.last_hour.len()),
            last_day: average_of_last(&self.last_day, self.last_day.len()),
        }
    }
}

/// A mining speed as the window writes it (Go: `formatHashrate`).
/// `mega_hashes` is in millions of hashes a second. RandomX is thousands
/// of times slower per hash than SHA-256 by design, so where the next
/// block is mined with it the speed is shown in hashes a second.
pub fn format_hashrate(mega_hashes: f64, next_block_is_randomx: bool) -> String {
    if !next_block_is_randomx {
        return format!("{mega_hashes:.2} MH/s");
    }
    let hashes = mega_hashes * 1_000_000.0;
    if hashes >= 10_000.0 {
        format!("{:.2} kH/s", hashes / 1000.0)
    } else {
        format!("{hashes:.0} H/s")
    }
}

/// The line the window's list is given every ten redrawings, saying what
/// the node is doing: mining and how fast, not mining and why, or
/// following as a seed (Go: `noteMiningActivity`). `status` is the
/// miner's, with whether mining is being done; `speed` is written already.
pub fn activity_line(
    at: &str,
    seed_only: bool,
    pool_miners: Option<i32>,
    status: &(String, bool),
    speed: &str,
    height: i64,
) -> String {
    if seed_only {
        format!("[{at}] 🌱 [SEED] Not mining. Following the network // Ledger Height: #{height}")
    } else if let Some(miners) = pool_miners {
        format!(
            "[{at}] {PICK}{AS_PICTURE}  [POOL] {miners} miner(s) at {speed} // height #{height}"
        )
    } else if !status.1 {
        // Not mining for now. Say why, and not "Mining at 0 H/s".
        format!(
            "[{at}] ⏳ [SYNC] Not mining yet. {} // height #{height}",
            status.0
        )
    } else {
        format!("[{at}] {PICK}{AS_PICTURE}  [MINING] Mining at {speed} // height #{height}")
    }
}

/// How many lines of the list the window shows under its heading in a
/// terminal of the given height: all that fit, leaving one line for the
/// cursor. When the height is not known it shows twelve, and it never
/// shows fewer than five (Go: `dashboardLogLines`).
pub fn dashboard_log_lines(terminal_height: i64) -> i64 {
    if terminal_height <= 0 {
        return 12;
    }
    (terminal_height - DASHBOARD_HEADING_LINES - 1).max(5)
}

fn in_green(text: &str, colours: bool) -> String {
    if colours {
        format!("{GREEN}{text}{RESET}")
    } else {
        text.to_string()
    }
}

fn in_purple(text: &str, colours: bool) -> String {
    if colours {
        format!("{PURPLE}{text}{RESET}")
    } else {
        text.to_string()
    }
}

/// Colours the tag of a line of the window's list, and only the tag:
/// `[MINING]` purple, `[SUCCESS]` green, the first of each (Go:
/// `colourLogTags`).
pub fn colour_log_tags(line: &str, colours: bool) -> String {
    if !colours {
        return line.to_string();
    }
    line.replacen("[MINING]", &in_purple("[MINING]", true), 1)
        .replacen("[SUCCESS]", &in_green("[SUCCESS]", true), 1)
}

/// What one drawing of the window shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub seed_only: bool,
    /// On a pool: how many miners are connected.
    pub pool_miners: Option<i32>,
    pub height: i64,
    /// The balance of the mining address, in units.
    pub balance_units: i64,
    pub speeds: Speeds,
    /// The address this node mines to.
    pub miner_address: String,
    /// What the node is doing, and whether mining is being done.
    pub status: (String, bool),
    /// The same in a word or two.
    pub status_short: String,
    /// Whether the next block is mined with RandomX.
    pub next_block_is_randomx: bool,
    /// Off when `NO_COLOR` is set to anything.
    pub colours: bool,
    /// How many lines the terminal shows, or nought if that is not known.
    pub terminal_rows: i64,
    /// The time of day, for the one line shown when the list is empty.
    pub at: String,
}

/// The window, a line to an entry (Go: `drawDashboard`). The list is cut
/// to what fits under the heading, newest last, so the heading never
/// scrolls out of view however fast lines arrive.
pub fn drawn(shown: &Shown, list: &mut Vec<String>) -> Vec<String> {
    const RULE: &str =
        "================================================================================";
    let colours = shown.colours;
    let speed = |mega_hashes: f64| format_hashrate(mega_hashes, shown.next_block_is_randomx);
    let green = |text: String| in_green(&text, colours);
    let mut lines = vec![
        green(RULE.to_string()),
        green(
            "💎 COVENANT STANDARD (CVN) MINER                                                "
                .to_string(),
        ),
        green(RULE.to_string()),
        green(format!(
            "{SATELLITE}{AS_PICTURE}  NETWORK HEIGHT: #{:<15} | 📊 60s AVG HASHRATE: {}",
            shown.height,
            speed(shown.speeds.last_minute)
        )),
        green(format!(
            "💰 WALLET BALANCE: {:<16.2} CVN | 📊 15m AVG HASHRATE: {}",
            shown.balance_units as f64 / 100_000_000.0,
            speed(shown.speeds.last_15_minutes)
        )),
    ];
    if shown.seed_only {
        lines.push(green(format!(
            "🌱 SEED NODE: NOT MINING            | 📊 60m AVG HASHRATE: {}",
            speed(shown.speeds.last_hour)
        )));
    } else if let Some(miners) = shown.pool_miners {
        lines.push(green(format!(
            "{PICK}{AS_PICTURE}  POOL: {miners:<4} MINER(S) CONNECTED     | 📊 60m AVG HASHRATE: {}",
            speed(shown.speeds.last_hour)
        )));
    } else {
        lines.push(green(format!(
            "🪪 MINING ADDRESS: {:<16.16}...  | 📊 60m AVG HASHRATE: {}",
            shown.miner_address,
            speed(shown.speeds.last_hour)
        )));
    }
    lines.push(green(format!(
        "📶 STATUS: {:<24} | 📊 24h AVG HASHRATE: {}",
        shown.status_short,
        speed(shown.speeds.last_day)
    )));
    lines.push(green(RULE.to_string()));
    lines.push(in_purple(
        "⚡ RECENT ACTIVITY:                                                             ",
        colours,
    ));
    lines.push(in_purple(
        "--------------------------------------------------------------------------------",
        colours,
    ));

    let mut keep = dashboard_log_lines(shown.terminal_rows);
    if !shown.status.1 {
        // Catching up or waiting: the whole of it, with its progress bar,
        // on a line of its own above the list.
        lines.push(green(format!("⏳ {}", shown.status.0)));
        keep -= 1;
    }
    let keep = usize::try_from(keep).unwrap_or(0);
    if list.len() > keep {
        list.drain(..list.len() - keep);
    }
    if list.is_empty() {
        lines.push(colour_log_tags(
            &format!(
                "[{}] {PICK}{AS_PICTURE}  [MINING] Mining at {} // height #{}",
                shown.at,
                speed(shown.speeds.now),
                shown.height
            ),
            colours,
        ));
    }
    for event in list.iter() {
        lines.push(colour_log_tags(event, colours));
    }
    lines
}

/// The one line a node that nobody watches writes every few minutes.
pub fn running_line(height: i64) -> String {
    format!("💓 Running. Height #{height}.")
}
