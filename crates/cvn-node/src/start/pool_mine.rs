//! Mining at a pool (Go: `pool_mine.go`).
//!
//! A machine that mines alone finds a block rarely and is paid the whole
//! of it. At a pool many machines work on the same blocks, and each is
//! paid its part of every block the pool finds: the same in the long run,
//! in smaller amounts that come far more often.
//!
//! ```text
//! cvn_miner --pool-mine HOST
//! ```
//!
//! or a line in `miner_config.json`:
//!
//! ```text
//! { "miner_address": "CVN_...", "mine_at_pool": "HOST" }
//! ```
//!
//! starts the fast miner pointed at that pool, with this machine's mining
//! address as its name there. That address is where the pool sends what it
//! owes. Nothing else is started: no node, and no copy of the chain. The
//! pool builds the blocks; this machine does work for it, and all of its
//! work: a machine that mines at a pool does not mine for itself as well.
//!
//! Only the fast miner can mine at a pool. The built-in miner takes its
//! work from the node in the same program and does not speak to pools.
//!
//! Not here yet: what the pool says of itself and of this machine's
//! address on its page (`/pool.json`). That comes with the pool's pages.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::hash::lowercase_as_go;
use cvn_pool::local::shown_plainly;

use super::chosen::{Miner, SettingsFile, resolve_miner_address};
use super::fast_miner::{
    LINE_LIMIT, OfTheMachine, exit_text, fast_miner_arguments, fast_miner_message,
    locate_fast_miner, parse_fast_miner_speed,
};
use super::places::Chosen;
use super::run::Program;
use super::voice::Voice;
use crate::built_in_miner::mining_threads;

const PICK: char = char::from_u32(0x26cf).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// How short a run of the fast miner counts as a failure to start (Go:
/// `poolMinerQuickFailure`).
pub const QUICK_FAILURE: Duration = Duration::from_secs(30);
/// How many of those in a row are borne (Go: `poolMinerFailuresBorne`).
pub const FAILURES_BORNE: u32 = 3;
/// How often this machine's figures are printed (Go:
/// `poolMinerReportEvery`).
pub const REPORT_EVERY: Duration = Duration::from_secs(60);
/// How long the same complaint from the miner is not printed twice (Go:
/// `poolMinerRepeatAfter`).
pub const REPEAT_AFTER: Duration = Duration::from_secs(120);
/// How long a speed the miner reported is shown (Go:
/// `poolMinerSpeedFreshness`).
pub const SPEED_FRESHNESS: Duration = Duration::from_secs(45);

/// How often a running fast miner is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(50);

// ---------------------------------------------------------------------------
// Reading what the fast miner prints
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Known {
    speed: f64,
    speed_at: Option<Instant>,
    connected: bool,
    taken: u64,
    /// Answers to work the chain had already moved past.
    late: u64,
    refused: u64,
    said: BTreeMap<String, Instant>,
}

/// What this program knows of the fast miner's work at the pool, read
/// from what the miner prints (Go: `poolMinerState`).
#[derive(Default)]
pub struct PoolMinerState(Mutex<Known>);

/// The speed while it is fresh, whether the miner is connected, and the
/// shares so far: those the pool took, those that came too late to count,
/// and those it refused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figures {
    pub speed: Option<f64>,
    pub connected: bool,
    pub taken: u64,
    pub late: u64,
    pub refused: u64,
}

/// Where `word` stands in a text with nothing of a word before it, and
/// what follows it.
fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(found) = text[from..].find(word) {
        let at = from + found;
        let before = text[..at].chars().next_back();
        if !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(&text[at + word.len()..]);
        }
        from = at + word.len();
    }
    None
}

/// What follows "(N/M)" at the head of a text, if that stands there.
fn after_count(rest: &str) -> Option<&str> {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let rest = rest.strip_prefix('(')?;
    let first = digits(rest);
    let rest = rest[first..].strip_prefix('/').filter(|_| first > 0)?;
    let second = digits(rest);
    rest[second..].strip_prefix(')').filter(|_| second > 0)
}

/// Whether a line in small letters says the pool took a share (Go:
/// `poolMinerAccepted`, `\baccepted \(\d+/\d+\)`).
fn says_accepted(lower: &str) -> bool {
    after_word(lower, "accepted ")
        .and_then(after_count)
        .is_some()
}

/// Whether a line says the pool refused a share, and the reason it gives
/// in quotes, if it gives one (Go: `poolMinerRejected`, `\brejected
/// \(\d+/\d+\)(?: diff \d+)?(?: "([^"]*)")?`).
fn says_rejected(line: &str) -> Option<&str> {
    let mut rest = after_word(line, "rejected ").and_then(after_count)?;
    if let Some(figure) = rest.strip_prefix(" diff ") {
        let digits = figure.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            rest = &figure[digits..];
        }
    }
    let reason = rest
        .strip_prefix(" \"")
        .and_then(|quoted| quoted.split_once('"'))
        .map_or("", |(reason, _)| reason);
    Some(reason)
}

/// Whether a line in small letters says which pool is used (Go:
/// `poolMinerUsePool`, `\buse pool \S+`).
fn says_use_pool(lower: &str) -> bool {
    after_word(lower, "use pool ").is_some_and(|rest| {
        rest.chars()
            .next()
            .is_some_and(|first| !first.is_whitespace())
    })
}

impl PoolMinerState {
    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes one line the fast miner printed, and gives what to show for
    /// it, if anything (Go: `poolMinerState.read`).
    pub fn read(&self, line: &str, now: Instant) -> Option<String> {
        let mut known = self.known();
        if let Some(speed) = parse_fast_miner_speed(line) {
            (known.speed, known.speed_at) = (speed, Some(now));
            return None;
        }
        let lower = lowercase_as_go(line);
        if says_accepted(&lower) {
            known.taken += 1;
            known.connected = true;
            return (known.taken == 1).then(|| {
                "The pool took this machine's first share. From here on it has a part in the blocks the pool finds.".to_string()
            });
        }
        if let Some(in_small_letters) = says_rejected(&lower) {
            // The reason as the pool wrote it, where the line holds the
            // word in small letters, as the fast miner writes it.
            let reason = says_rejected(line).unwrap_or(in_small_letters);
            // An answer to work the chain has already moved past is not a
            // fault. It happens to every miner each time a block is found
            // somewhere, and it is counted without a word.
            if lowercase_as_go(reason).contains("stale") {
                known.late += 1;
                return None;
            }
            known.refused += 1;
            let message = if reason.is_empty() {
                "The pool refused a share.".to_string()
            } else {
                format!("The pool refused a share: {}", shown_plainly(reason, 200))
            };
            return known.once_in_a_while(message, now);
        }
        if says_use_pool(&lower) {
            known.connected = true;
            return Some("Connected to the pool.".to_string());
        }
        if lower.contains("new job from") {
            return None;
        }
        if [
            "connect error",
            "read error",
            "no active pools",
            "end of file",
        ]
        .iter()
        .any(|trouble| lower.contains(trouble))
        {
            known.connected = false;
        }
        let message = fast_miner_message(line)?;
        known.once_in_a_while(shown_plainly(&message, 300), now)
    }

    /// The figures to show (Go: `poolMinerState.figures`).
    pub fn figures(&self, now: Instant) -> Figures {
        let known = self.known();
        let fresh = known
            .speed_at
            .is_some_and(|at| now.saturating_duration_since(at) < SPEED_FRESHNESS);
        Figures {
            speed: fresh.then_some(known.speed),
            connected: known.connected,
            taken: known.taken,
            late: known.late,
            refused: known.refused,
        }
    }

    /// The fast miner is not running: it is not connected, and its last
    /// speed is no longer its speed.
    fn stopped(&self) {
        let mut known = self.known();
        (known.connected, known.speed_at) = (false, None);
    }
}

impl Known {
    /// Lets a message through unless the same one was shown a short while
    /// ago. A miner that cannot reach its pool says so every few seconds
    /// (Go: `onceInAWhile`).
    fn once_in_a_while(&mut self, message: String, now: Instant) -> Option<String> {
        let recent = |at: &Instant| now.saturating_duration_since(*at) < REPEAT_AFTER;
        if self.said.get(&message).is_some_and(recent) {
            return None;
        }
        self.said.retain(|_, at| recent(at));
        self.said.insert(message.clone(), now);
        Some(message)
    }
}

/// A mining speed in hashes per second (Go: `hashesText`).
pub fn hashes_text(speed: f64) -> String {
    if speed >= 10_000.0 {
        format!("{:.2} kH/s", speed / 1000.0)
    } else {
        format!("{speed:.0} H/s")
    }
}

/// The line printed now and then while mining at a pool: this machine's
/// speed and its shares (Go: `poolMinerReport`, without what the pool says
/// of the address, which comes with the pool's pages).
pub fn pool_miner_report(state: &PoolMinerState, now: Instant) -> String {
    let figures = state.figures(now);
    let first = match figures.speed {
        _ if !figures.connected => {
            "Not connected to the pool at the moment; the fast miner keeps trying".to_string()
        }
        Some(speed) => hashes_text(speed),
        None => "Connected".to_string(),
    };
    let mut shares = format!("shares taken {}", figures.taken);
    if figures.late > 0 {
        shares.push_str(&format!(", too late {}", figures.late));
    }
    if figures.refused > 0 {
        shares.push_str(&format!(", refused {}", figures.refused));
    }
    format!("{first} · {shares}")
}

// ---------------------------------------------------------------------------
// Running the fast miner
// ---------------------------------------------------------------------------

/// What mining at a pool tells, and what ends it.
pub struct AtThePool {
    pub state: Arc<PoolMinerState>,
    /// A line for the log.
    pub say: Box<dyn Fn(&str) + Send + Sync>,
    pub machine: OfTheMachine,
    /// Set to end the mining: the fast miner is stopped and not started
    /// again. The Go program has none; it mines until it is closed.
    pub stop: Arc<AtomicBool>,
}

impl AtThePool {
    /// Reads what the fast miner prints, line by line, until there is no
    /// more.
    fn listen(&self, printed: impl Read) {
        let mut printed = BufReader::with_capacity(64 * 1024, printed);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = (&mut printed)
                .take(LINE_LIMIT as u64 + 1)
                .read_until(b'\n', &mut line);
            if !matches!(read, Ok(count) if count > 0) {
                break;
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            } else if line.len() > LINE_LIMIT {
                break;
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(message) = self
                .state
                .read(&String::from_utf8_lossy(&line), Instant::now())
            {
                (self.say)(&format!("{PICK}{AS_PICTURE} [POOL] {message}"));
            }
        }
        let _ = std::io::copy(&mut printed, &mut std::io::sink());
    }
}

/// Runs the fast miner until it ends, reading what it prints, and says
/// what went wrong if anything did (Go: `runPoolMinerOnce`). Its output
/// never reaches the screen directly.
pub fn run_pool_miner_once(
    path: &Path,
    arguments: &[String],
    around: &Arc<AtThePool>,
) -> Result<(), String> {
    let told = |fault: std::io::Error| fault.to_string();
    // One pipe for all it prints, so that its lines are read in the order
    // it wrote them.
    let (printed, written) = std::io::pipe().map_err(told)?;
    let mut command = Command::new(path);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(written.try_clone().map_err(told)?)
        .stderr(written);
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        command.current_dir(folder);
    }
    (around.machine.before_start)(&mut command);
    let mut child = command.spawn().map_err(told)?;
    // This program's own hold on the pipe ends here, so that the reading
    // ends when the fast miner does.
    drop(command);
    if !(around.machine.after_start)(&child) {
        (around.say)(
            "🚨 The fast miner could not be tied to this program. If this program is ended by force, the fast miner may go on running: end it by hand then.",
        );
    }
    let listening = {
        let around = Arc::clone(around);
        std::thread::Builder::new()
            .name("fast miner's output".to_string())
            .spawn(move || around.listen(printed))
            .ok()
    };
    let status = loop {
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => break Ok(status),
            Err(fault) => break Err(fault),
        }
        if around.stop.load(Ordering::SeqCst) {
            let _ = child.kill();
            break child.wait();
        }
        std::thread::sleep(LOOK_EVERY);
    };
    // Everything it printed is read before its end is spoken of.
    if let Some(listening) = listening {
        let _ = listening.join();
    }
    let status = status.map_err(told)?;
    if status.success() {
        Ok(())
    } else {
        Err(exit_text(status))
    }
}

/// Keeps the fast miner running at the pool. A miner that cannot reach its
/// pool keeps trying by itself and is left to; one that ends is started
/// again. It gives the reason when the miner ends again and again within
/// seconds of starting, and nothing when the mining was ended (Go:
/// `supervisePoolMiner`).
pub fn supervise_pool_miner(
    path: &Path,
    arguments: &[String],
    around: &Arc<AtThePool>,
) -> Option<String> {
    let mut quick_failures = 0;
    loop {
        let started = Instant::now();
        let ended = run_pool_miner_once(path, arguments, around);
        around.state.stopped();
        if around.stop.load(Ordering::SeqCst) {
            return None;
        }
        let reason = ended.err().unwrap_or_else(|| "it stopped".to_string());
        if started.elapsed() < QUICK_FAILURE {
            quick_failures += 1;
        } else {
            quick_failures = 0;
        }
        if quick_failures >= FAILURES_BORNE {
            return Some(reason);
        }
        (around.say)(&format!(
            "{WARNING}{AS_PICTURE} [POOL] The fast miner is not running ({reason}). Starting it again."
        ));
        std::thread::sleep(around.machine.times.restart_pause);
    }
}

/// What mining at a pool was asked with.
pub struct PoolMine<'a> {
    /// The pool, as "host:port".
    pub target: &'a str,
    /// Where it was asked: `--pool-mine`, or the setting's name.
    pub asked_by: &'a str,
    pub settings: &'a SettingsFile,
    /// The miner the owner chose, or the one chosen for them.
    pub miner: Miner,
    /// Set to end the mining.
    pub stop: Arc<AtomicBool>,
}

/// Mines at a pool until the program is closed. It starts the fast miner,
/// keeps it running, and prints what it is doing. It gives the program's
/// answer, and only when mining could not go on or was ended (Go:
/// `RunPoolMiner`).
pub fn run_pool_miner(program: &Program, chosen: &Chosen, asked: &PoolMine) -> i32 {
    let voice: &Arc<Voice> = &program.voice;
    let rule = "=".repeat(68);
    voice.print(&rule);
    voice.print(&format!(
        " MINING AT A POOL ON {}",
        chosen.network.name.to_uppercase()
    ));
    voice.print(&rule);
    let getenv = |name: &str| program.env(name);
    let miner_address = match resolve_miner_address(&program.args, &getenv, asked.settings) {
        Ok(resolved) => {
            if let Some(said) = &resolved.said {
                voice.print(said);
            }
            resolved.address
        }
        Err(why) => {
            voice.print(&format!("🚨 {why}"));
            return 1;
        }
    };
    let path = match locate_fast_miner(
        &program.args,
        asked.settings,
        program.program_folder.as_deref(),
        &program.folder,
        &program.fast_miner.version_of,
    ) {
        Ok(path) => path,
        Err(why) => {
            voice.print("🚨 Mining at a pool needs the fast miner. The built-in miner takes its work from the node in");
            voice.print("   this program and cannot work for a pool.");
            voice.print(&format!("   {why}"));
            voice.print("   How to get it is in MINING_GUIDE.md, \"Using the fast miner\".");
            return 1;
        }
    };
    if asked.miner == Miner::BuiltIn {
        voice.print(" The built-in miner cannot work for a pool, so the fast miner is used.");
    }
    let target = asked.target;
    voice.print(&format!(
        " Pool:          {target}   (asked for with {})",
        asked.asked_by
    ));
    voice.print(&format!(" Your address:  {miner_address}"));
    voice.print(
        "                The pool counts this machine's work for that address and pays it there.",
    );
    voice.print(&format!(" Fast miner:    {}", path.display()));
    voice.print(" No node runs on this machine and no chain is kept. The pool builds the blocks.");
    voice.print(
        " All of this machine's mining is for the pool: it does not mine for itself as well.",
    );
    voice.print(&rule);

    let state = Arc::new(PoolMinerState::default());
    let around = Arc::new(AtThePool {
        state: Arc::clone(&state),
        say: {
            let voice = Arc::clone(voice);
            Box::new(move |line| voice.log(line))
        },
        machine: program.fast_miner.clone(),
        stop: Arc::clone(&asked.stop),
    });
    {
        let (voice, stop) = (Arc::clone(voice), Arc::clone(&asked.stop));
        let _ = std::thread::Builder::new()
            .name("pool miner's report".to_string())
            .spawn(move || {
                let mut waited = Duration::ZERO;
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(LOOK_EVERY);
                    waited += LOOK_EVERY;
                    if waited >= REPORT_EVERY {
                        waited = Duration::ZERO;
                        voice.log(&format!(
                            "{PICK}{AS_PICTURE} [POOL] {}",
                            pool_miner_report(&state, Instant::now())
                        ));
                    }
                }
            });
    }
    let arguments = fast_miner_arguments(
        target,
        &miner_address,
        mining_threads(&program.args, program.cores),
        program.cores,
    );
    let Some(reason) = supervise_pool_miner(&path, &arguments, &around) else {
        return 0;
    };
    // The report ends with the mining.
    asked.stop.store(true, Ordering::SeqCst);
    voice.print(&format!(
        "🚨 The fast miner stopped {FAILURES_BORNE} times in a row within seconds of starting ({reason})."
    ));
    voice.print(
        "   Mining at a pool cannot go on without it. Start it by hand to see what it says:",
    );
    voice.print(&format!(
        "   {} -o {target} -u {miner_address} -a rx/0",
        path.display()
    ));
    1
}
