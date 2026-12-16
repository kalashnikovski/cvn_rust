//! The fast miner: the CVN edition of XMRig, a separate program that this
//! one starts, feeds with work through the work server, and stops when it
//! ends (Go: `fast_miner.go`, from `fastMinerPlaces` on).
//!
//! Nobody has to choose it. When it has been unpacked into a folder named
//! `xmrig-cvn` beside this program it is used; `--miner builtin` or
//! `--miner xmrig`, `CVN_MINER`, or `"miner"` in the settings file says
//! otherwise (`chosen.rs`). `--xmrig-path FILE`, or `"xmrig_path"` in the
//! settings file, points to one kept somewhere else. Only the CVN edition
//! works: the standard XMRig computes a different RandomX and every result
//! it sends would be refused, so it is not accepted here.
//!
//! What it prints never reaches the screen directly. Its speed is read
//! from it and shown in this program's own window, and the few lines worth
//! a place there are put in the window's list. If it cannot be found or
//! keeps failing, the built-in miner takes over, so a machine never sits
//! idle because of this choice.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::hash::lowercase_as_go;

use super::chosen::{SettingsFile, fast_miner_file_name, fast_miner_places};
use crate::anchor_wait::argument_value;
use crate::built_in_miner::MinerSwitches;

const PICK: char = char::from_u32(0x26cf).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// How many runs in a row, each too short to count as a start, are allowed
/// before the fast miner is given up on (Go: `fastMinerFailuresAllowed`).
pub const FAILURES_ALLOWED: u32 = 3;
/// How long a speed the fast miner reported is shown (Go:
/// `fastMinerSpeedFreshness`).
pub const SPEED_FRESHNESS: Duration = Duration::from_secs(45);
/// A fast miner that stops this many times within `Times::stops_window` is
/// given up on, however long each run lasted (Go: `fastMinerStopsAllowed`).
pub const STOPS_ALLOWED: usize = 5;
/// How long the fast miner is given to say which edition it is.
pub const VERSION_ASKED_FOR: Duration = Duration::from_secs(15);
/// The longest line of the fast miner's output that is read. After a
/// longer one nothing more is read, as in the Go program.
pub const LINE_LIMIT: usize = 1024 * 1024;
/// How much of what a program prints for `--version` is kept. The CVN
/// edition prints a few hundred bytes. Not in the Go program, which keeps
/// all of it.
pub const VERSION_KEPT: usize = 64 * 1024;
/// How many bytes of one of the fast miner's lines are shown. Not in the
/// Go program, which shows a line whole.
pub const LINE_SHOWN: usize = 512;
/// How often a started fast miner is looked at until it has connected. (Go
/// looks every 250 milliseconds; a miner that has ended is noticed at once
/// there, and within this time here.)
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// How long to wait before starting a stopped fast miner again, how long a
/// started one has to connect to this node, how short a run counts as a
/// failure to start, and the time over which stops are counted. A test
/// shortens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub restart_pause: Duration,
    pub connect_deadline: Duration,
    pub quick_failure: Duration,
    pub stops_window: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Times {
            restart_pause: Duration::from_secs(5),
            connect_deadline: Duration::from_secs(40),
            quick_failure: Duration::from_secs(60),
            stops_window: Duration::from_secs(10 * 60),
        }
    }
}

/// Asks a program which edition it is: what it prints for `--version`, or
/// why it could not be asked.
pub type VersionOf = Arc<dyn Fn(&Path) -> Result<String, String> + Send + Sync>;

/// What starting another program needs of the machine. A test stands in
/// for any of it.
#[derive(Clone)]
pub struct OfTheMachine {
    /// Called with the fast miner's command before it is started (Go:
    /// `prepareChildProcess`).
    pub before_start: Arc<dyn Fn(&mut Command) + Send + Sync>,
    /// Called with the fast miner once it runs (Go: `bindChildProcess`).
    /// Between them these two see to it that the fast miner never outlives
    /// this program. It says whether the fast miner is now tied to this
    /// program, or needs no tying on this system; the Go program does not
    /// look (number 128 in `PARITY.md`).
    pub after_start: Arc<dyn Fn(&Child) -> bool + Send + Sync>,
    pub version_of: VersionOf,
    pub times: Times,
}

impl OfTheMachine {
    /// Nothing done before or after a start, the program itself asked for
    /// its version, and the Go program's times.
    pub fn plain() -> Self {
        OfTheMachine {
            before_start: Arc::new(|_| {}),
            after_start: Arc::new(|_| true),
            version_of: Arc::new(asked_for_its_version),
            times: Times::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// Finding it
// ---------------------------------------------------------------------------

/// Whether what a program prints for `--version` is the CVN edition's (Go:
/// `isCVNEditionBanner`).
pub fn is_cvn_edition_banner(version_output: &str) -> bool {
    let first_line = version_output.trim().split('\n').next().unwrap_or("");
    first_line.trim().starts_with("XMRig-CVN")
}

/// What a program that has ended says of how it ended, as the Go program
/// writes it.
pub(super) fn exit_text(status: ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            let name = match signal {
                1 => "hangup",
                2 => "interrupt",
                6 => "aborted",
                9 => "killed",
                11 => "segmentation fault",
                15 => "terminated",
                _ => return format!("signal: signal {signal}"),
            };
            return format!("signal: {name}");
        }
    }
    match status.code() {
        // Windows gives numbers above two thousand million, which are
        // written as they are and not below nought.
        Some(code) => format!("exit status {}", code.cast_unsigned()),
        None => "exit status unknown".to_string(),
    }
}

/// What is kept of what a program printed for `--version`: its first
/// [`VERSION_KEPT`] bytes. The rest is read and dropped, so that the
/// program is not left waiting to be read (Go: `Output()` keeps it all).
pub fn kept_of_what_it_printed(mut printed: impl Read) -> Vec<u8> {
    let mut kept = Vec::new();
    let _ = (&mut printed)
        .take(VERSION_KEPT as u64)
        .read_to_end(&mut kept);
    let _ = std::io::copy(&mut printed, &mut std::io::sink());
    kept
}

/// Runs a program with `--version` and gives what it prints, or why that
/// could not be had. A program that says nothing for fifteen seconds is
/// stopped (Go: the `exec.CommandContext` in `usableFastMiner`).
pub fn asked_for_its_version(program: &Path) -> Result<String, String> {
    let mut child = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|fault| fault.to_string())?;
    let printed = child
        .stdout
        .take()
        .map(|printed| std::thread::spawn(move || kept_of_what_it_printed(printed)));
    let asked = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if asked.elapsed() < VERSION_ASKED_FOR => std::thread::sleep(LOOK_EVERY),
            Ok(None) => {
                let _ = child.kill();
                break child.wait().map_err(|fault| fault.to_string())?;
            }
            Err(fault) => return Err(fault.to_string()),
        }
    };
    if !status.success() {
        return Err(exit_text(status));
    }
    let all = printed
        .and_then(|reading| reading.join().ok())
        .unwrap_or_default();
    Ok(String::from_utf8_lossy(&all).into_owned())
}

/// Checks that a path leads to a program and that the program is the CVN
/// edition, and gives its whole path (Go: `usableFastMiner`). A path that
/// is not whole is read from `started_in`, the folder the program was
/// started in.
pub fn usable_fast_miner(
    path: &Path,
    started_in: &Path,
    version_of: &VersionOf,
) -> Result<PathBuf, String> {
    let mut path = started_in.join(path);
    if path.is_dir() {
        path.push(fast_miner_file_name());
    }
    let whole = std::path::absolute(&path).map_err(|fault| fault.to_string())?;
    if !whole.metadata().is_ok_and(|found| !found.is_dir()) {
        return Err(format!("there is no miner program at {}", whole.display()));
    }
    let printed = version_of(&whole)
        .map_err(|why| format!("{} could not be started: {why}", whole.display()))?;
    if !is_cvn_edition_banner(&printed) {
        return Err(format!(
            "{} is not the CVN edition of XMRig. The standard XMRig cannot mine CVN; get the CVN edition from https://github.com/kalashnikovski/cvn-xmrig/releases",
            whole.display()
        ));
    }
    Ok(whole)
}

/// A whole path to the miner, as the message that refuses another gives
/// it.
#[cfg(windows)]
const WHOLE_PATH_FOR_EXAMPLE: &str = r"C:\cvn\xmrig-cvn\xmrig.exe";
#[cfg(not(windows))]
const WHOLE_PATH_FOR_EXAMPLE: &str = "/opt/cvn/xmrig-cvn/xmrig";

/// Whether a path the settings file gives for the miner may be run: a
/// whole path, from a drive's root on Windows, and not one that begins
/// with two slashes of either kind, which names a shared folder of another
/// machine (`\\host\share`, `//host/share`) or a device (`\\?\`,
/// `\\.\`). The program runs what it names to ask which edition it is,
/// before anything else is known of it. A path from the folder the
/// program was started in is refused too: that folder may be anybody's
/// (the third round of outside review, part R13, N-03).
fn is_a_whole_local_path(given: &str) -> bool {
    let two_slashes = given
        .as_bytes()
        .get(..2)
        .is_some_and(|start| start.iter().all(|byte| matches!(byte, b'\\' | b'/')));
    Path::new(given).is_absolute() && !two_slashes
}

/// Finds the CVN edition of XMRig on this machine (Go: `locateFastMiner`):
/// where `--xmrig-path` says, then where `"xmrig_path"` in the settings
/// file says, then beside the program itself. Only beside the program:
/// looking in the folder the program was started from as well would run
/// whatever file of that name happened to be there. The settings file may
/// name the miner by its whole path on this machine only. The Go program
/// takes any path there, and reads one that is not whole from the folder
/// it was started in.
pub fn locate_fast_miner(
    args: &[String],
    settings: &SettingsFile,
    program_folder: Option<&Path>,
    started_in: &Path,
    version_of: &VersionOf,
) -> Result<PathBuf, String> {
    let given = argument_value(args, "--xmrig-path");
    if !given.is_empty() {
        return usable_fast_miner(Path::new(&given), started_in, version_of);
    }
    let given = settings.text("xmrig_path");
    if !given.is_empty() {
        if !is_a_whole_local_path(given) {
            return Err(format!(
                "\"xmrig_path\" in miner_config.json must be the whole path of the miner on this machine, such as {WHOLE_PATH_FOR_EXAMPLE}, and {given} is not; a path from the folder the program was started in, a shared folder of another machine and a device are not taken from that file"
            ));
        }
        return usable_fast_miner(Path::new(given), started_in, version_of);
    }
    let found = program_folder.and_then(|folder| {
        fast_miner_places(folder)
            .into_iter()
            .find(|candidate| candidate.metadata().is_ok_and(|found| !found.is_dir()))
    });
    if let Some(candidate) = found {
        return usable_fast_miner(&candidate, started_in, version_of);
    }
    Err(format!(
        "the CVN edition of XMRig was not found. Download it from https://github.com/kalashnikovski/cvn-xmrig/releases and unpack it so that {} is in a folder named xmrig-cvn inside the folder this program is in ({}), or point to it with --xmrig-path",
        fast_miner_file_name(),
        program_folder.map_or_else(String::new, |folder| folder.display().to_string())
    ))
}

/// The command line the fast miner is started with (Go:
/// `fastMinerArguments`). `cores` is how many processor threads the
/// machine has.
pub fn fast_miner_arguments(
    work_server_address: &str,
    miner_address: &str,
    threads: usize,
    cores: usize,
) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "-o",
        work_server_address,
        "-u",
        miner_address,
        "-a",
        "rx/0",
        "--donate-level",
        "0",
        "--no-color",
        "--no-title",
        "--print-time",
        "10",
        "--retry-pause",
        "3",
        // The work server closes a connection it has heard nothing on for
        // ten minutes, and a miner only speaks when it has found a block.
        // A slow machine can go far longer than that between blocks, so
        // the miner is told to say it is still there.
        "--keepalive",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if threads > 0 && threads < cores {
        arguments.push("-t".to_string());
        arguments.push(threads.to_string());
    }
    arguments
}

// ---------------------------------------------------------------------------
// Reading what it prints
// ---------------------------------------------------------------------------

/// A figure as Go's `strconv.ParseFloat` reads it, as far as the fast
/// miner writes figures: Go refuses one too large to hold, which Rust
/// reads as endless. (Go also reads a figure written in sixteens, such as
/// `0x1p4`; that is not read here, and the fast miner writes none.)
fn go_float(text: &str) -> Option<f64> {
    let figure: f64 = text.parse().ok()?;
    let named_endless = text
        .trim_start_matches(['+', '-'])
        .get(..3)
        .is_some_and(|start| start.eq_ignore_ascii_case("inf"));
    (figure.is_finite() || figure.is_nan() || named_endless).then_some(figure)
}

/// The three figures that follow `speed 10s/60s/15m` and stand before
/// `H/s`, each set off by blank space, or nothing if the line is not
/// written so.
fn three_figures(rest: &str) -> Option<[&str; 3]> {
    let bytes = rest.as_bytes();
    let blank = |byte: u8| matches!(byte, b'\t' | b'\n' | 0x0c | b'\r' | b' ');
    let mut at = 0;
    let mut skip = |wanted_blank: bool| {
        let from = at;
        while at < bytes.len() && blank(bytes[at]) == wanted_blank {
            at += 1;
        }
        (at > from).then_some((from, at))
    };
    let mut figures = [""; 3];
    for figure in &mut figures {
        skip(true)?;
        let (from, to) = skip(false)?;
        *figure = rest.get(from..to)?;
    }
    let (_, after) = skip(true)?;
    rest.get(after..)?.starts_with("H/s").then_some(figures)
}

/// The mining speed, in hashes a second, from a line of the fast miner's
/// output. It prefers the most recent figure (Go: `parseFastMinerSpeed`).
pub fn parse_fast_miner_speed(line: &str) -> Option<f64> {
    const LEAD: &str = "speed 10s/60s/15m";
    let mut from = 0;
    while let Some(found) = line.get(from..).and_then(|rest| rest.find(LEAD)) {
        let lead_at = from + found;
        if let Some(figures) = line.get(lead_at + LEAD.len()..).and_then(three_figures) {
            return figures
                .iter()
                // Go: `speed >= 0` alone, which takes a speed written
                // `inf`. A speed without end is no speed.
                .find_map(|text| {
                    go_float(text).filter(|speed| speed.is_finite() && *speed >= 0.0)
                });
        }
        from = lead_at + 1;
    }
    None
}

/// Picks out the lines of the fast miner's output that are worth a place
/// in the window, and tidies them. Everything else it prints stays out of
/// the way (Go: `fastMinerMessage`).
pub fn fast_miner_message(line: &str) -> Option<String> {
    // Not in the Go program, which shows a line as it came: the line is
    // read without its control characters, and only its beginning is
    // shown. The CVN edition is started with `--no-color` and writes
    // neither; a program that is not the CVN edition might.
    let mut shown = message_of(&without_control_characters(line))?;
    if shown.len() > LINE_SHOWN {
        let mut end = LINE_SHOWN;
        while !shown.is_char_boundary(end) {
            end -= 1;
        }
        shown.truncate(end);
    }
    Some(shown)
}

/// A line without the sequences that steer a terminal (colours, the
/// cursor, the window's title) and without any other control character
/// but blank space.
fn without_control_characters(line: &str) -> String {
    const ESCAPE: char = '\u{1b}';
    let mut out = String::with_capacity(line.len());
    let mut rest = line.chars();
    while let Some(character) = rest.next() {
        if character != ESCAPE {
            if !character.is_control() || character.is_whitespace() {
                out.push(character);
            }
            continue;
        }
        match rest.next() {
            // To the letter that ends it.
            Some('[') => {
                for inside in rest.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&inside) {
                        break;
                    }
                }
            }
            // To the bell, or to an escape and the stroke after it.
            Some(']') => {
                while let Some(inside) = rest.next() {
                    if inside == '\u{7}' {
                        break;
                    }
                    if inside == ESCAPE {
                        rest.next();
                        break;
                    }
                }
            }
            // An escape and one character, or an escape at the very end.
            _ => {}
        }
    }
    out
}

/// The line as it is shown, if it is worth showing (Go: the whole of
/// `fastMinerMessage`).
fn message_of(line: &str) -> Option<String> {
    let mut text = line.trim();
    if text.starts_with('[')
        && let Some(end) = text.find(']')
    {
        text = text.get(end + 1..).unwrap_or("").trim();
    }
    let text = text
        .strip_prefix("* ")
        .unwrap_or(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = lowercase_as_go(&text);
    if lower.contains("speed 10s/60s/15m") || lower.starts_with("commands") {
        return None;
    }
    // Everything the miner says about its processor tuning (lines tagged
    // "msr") is shown, success included, so the owner can see whether the
    // tuning was applied without having to infer it from silence.
    if lower.starts_with("msr ") {
        return Some(text);
    }
    // A "stale job" is not a fault. The miner found an answer to work that
    // the chain had already moved past, which happens constantly while
    // blocks arrive seconds apart and now and then at any time.
    if lower.contains("stale job") {
        return None;
    }
    [
        "huge pages",
        "dataset ready",
        "error",
        "fail",
        "rejected",
        "no active pools",
        "permission",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    .then_some(text)
}

/// Keeps the fast miner's retries off the screen while the node is not
/// handing out work (catching up, or waiting before mining). The fast
/// miner asks again every few seconds and reports each refusal as two
/// errors; the miner's window already says what the node is waiting for
/// (Go: `fastMinerWaiting`).
#[derive(Debug, Default)]
pub struct Waiting {
    refused_at: Option<Instant>,
}

impl Waiting {
    /// Whether a line is one of those retries: the node's "not ready"
    /// answer, or the closed connection that follows it within seconds.
    pub fn hides(&mut self, line: &str, now: Instant) -> bool {
        let lower = lowercase_as_go(line);
        if lower.contains("not ready to hand out work") {
            self.refused_at = Some(now);
            return true;
        }
        lower.contains("end of file")
            && self
                .refused_at
                .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(10))
    }
}

/// The speed the fast miner last reported, and when (Go: `fastMinerSpeed`).
#[derive(Debug, Default)]
pub struct ReportedSpeed(Mutex<Option<(f64, Instant)>>);

impl ReportedSpeed {
    pub fn set(&self, hashes_per_second: f64, at: Instant) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((hashes_per_second, at));
    }

    /// The speed the fast miner last reported, while it is connected and
    /// the figure is recent (Go: `fastMinerHashrate`).
    pub fn hashrate(&self, switches: &MinerSwitches, now: Instant) -> Option<f64> {
        if !switches.fast_miner.load(Ordering::SeqCst)
            || switches.external_miners.load(Ordering::SeqCst) == 0
        {
            return None;
        }
        let (speed, at) = (*self.0.lock().unwrap_or_else(PoisonError::into_inner))?;
        (now.saturating_duration_since(at) <= SPEED_FRESHNESS).then_some(speed)
    }
}

// ---------------------------------------------------------------------------
// Running it
// ---------------------------------------------------------------------------

/// What a running fast miner is told of, and what it tells.
pub struct Around {
    pub switches: Arc<MinerSwitches>,
    pub speed: Arc<ReportedSpeed>,
    /// A line for the log and the window's list.
    pub announce: Box<dyn Fn(&str) + Send + Sync>,
    /// Whether the node would let a miner in now: it is not catching up
    /// with the network, the miner is not held back, and the newest block
    /// is not dated ahead of the clock.
    pub lets_miners_in: Box<dyn Fn() -> bool + Send + Sync>,
    pub machine: OfTheMachine,
}

impl Around {
    /// One line the fast miner printed: its speed is kept, a line worth
    /// showing is announced, and the rest is dropped.
    pub fn heard(&self, line: &str, waiting: &mut Waiting, now: Instant) {
        if waiting.hides(line, now) {
            return;
        }
        if let Some(speed) = parse_fast_miner_speed(line) {
            self.speed.set(speed, now);
        } else if let Some(message) = fast_miner_message(line) {
            (self.announce)(&format!("{PICK}{AS_PICTURE} [FAST MINER] {message}"));
        }
    }

    /// Reads what the fast miner prints, line by line, until there is no
    /// more.
    fn listen(&self, printed: impl Read) {
        let mut printed = BufReader::with_capacity(64 * 1024, printed);
        let mut waiting = Waiting::default();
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
            // On Windows the fast miner ends a line it writes into a pipe
            // with "\r\r\n": every carriage return at the end is taken
            // off, or the last word of a share's line is not "ms)".
            while line.last() == Some(&b'\r') {
                line.pop();
            }
            self.heard(
                &String::from_utf8_lossy(&line),
                &mut waiting,
                Instant::now(),
            );
        }
        let _ = std::io::copy(&mut printed, &mut std::io::sink());
    }
}

/// Runs the fast miner until it exits, reading what it prints, and says
/// what went wrong if anything did (Go: `runFastMinerOnce`). Its output
/// never reaches the screen directly.
///
/// A miner that runs but never connects would mine nothing for ever, so it
/// is stopped and counted as a failure. Time in which the node would not
/// let any miner in does not count against it.
pub fn run_fast_miner_once(
    path: &Path,
    arguments: &[String],
    around: &Arc<Around>,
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
        // Go: nothing is said. The fast miner is run all the same, as
        // there; what its owner needs to know is that ending this program
        // by force may now leave it running.
        (around.announce)(
            "🚨 The fast miner could not be tied to this program. If this program is ended by force, the fast miner may go on running: end it by hand then.",
        );
    }
    {
        let around = Arc::clone(around);
        let _ = std::thread::Builder::new()
            .name("fast miner's output".to_string())
            .spawn(move || around.listen(printed));
    }

    let switches = &around.switches;
    // Go: any miner connected to the work server counts, so a miner on
    // another machine stood for a fast miner that never connected. Here
    // only a miner on this machine does.
    let any_connected = || switches.own_machine_miners.load(Ordering::SeqCst) > 0;
    let deadline = around.machine.times.connect_deadline;
    let mut connected = false;
    let mut waited = Duration::ZERO;
    let status = loop {
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => break Ok(status),
            Err(fault) => break Err(fault),
        }
        // Not in the Go program: a node that is being ended (in a test, or
        // inside a program that goes on running) ends its fast miner too,
        // whether or not it has connected. The Go program waits on a
        // connected miner until it ends by itself.
        if (!connected && waited >= deadline) || switches.stop.load(Ordering::SeqCst) {
            let _ = child.kill();
            break child.wait();
        }
        std::thread::sleep(LOOK_EVERY);
        if connected {
            continue;
        }
        if any_connected() {
            connected = true;
        } else if (around.lets_miners_in)() {
            waited += LOOK_EVERY;
        }
    };
    let status = status.map_err(told)?;
    if !status.success() {
        return Err(exit_text(status));
    }
    // Whether it is connected now says nothing: a miner that has just
    // ended has always just disconnected. What counts is whether it ever
    // was.
    if !connected && !any_connected() {
        return Err("it never connected to this node".to_string());
    }
    Ok(())
}

/// Keeps the fast miner running, and hands the mining back to the built-in
/// miner if it fails again and again (Go: `superviseFastMiner`).
pub fn supervise_fast_miner(path: &Path, arguments: &[String], around: &Arc<Around>) {
    let times = around.machine.times;
    let give_up = |line: String| {
        around.switches.fast_miner.store(false, Ordering::SeqCst);
        (around.announce)(&line);
    };
    let mut quick_failures: u32 = 0;
    let mut stops: Vec<Instant> = Vec::new();
    loop {
        let started = Instant::now();
        let ended = run_fast_miner_once(path, arguments, around);
        // Not in the Go program: see `run_fast_miner_once`.
        if around.switches.stop.load(Ordering::SeqCst) {
            around.switches.fast_miner.store(false, Ordering::SeqCst);
            return;
        }
        if started.elapsed() < times.quick_failure {
            quick_failures += 1;
        } else {
            quick_failures = 0;
        }
        stops.retain(|at| at.elapsed() < times.stops_window);
        stops.push(Instant::now());
        let reason = ended.err().unwrap_or_else(|| "it stopped".to_string());
        if quick_failures >= FAILURES_ALLOWED {
            return give_up(format!(
                "{WARNING}{AS_PICTURE} [MINER] The fast miner failed {quick_failures} times in a row ({reason}). The built-in miner is taking over."
            ));
        }
        if stops.len() >= STOPS_ALLOWED {
            return give_up(format!(
                "{WARNING}{AS_PICTURE} [MINER] The fast miner stopped {} times in {} minutes ({reason}). The built-in miner is taking over.",
                stops.len(),
                times.stops_window.as_secs() / 60
            ));
        }
        (around.announce)(&format!(
            "{WARNING}{AS_PICTURE} [MINER] The fast miner is not running ({reason}). Starting it again."
        ));
        std::thread::sleep(times.restart_pause);
    }
}
