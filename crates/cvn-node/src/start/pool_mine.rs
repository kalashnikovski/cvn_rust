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
//! What the pool says of itself, and of this machine's address, is read
//! from its page (`/pool.json`, see `pool_page.rs`) and shown as the
//! pool's own words: nothing is done with those figures.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::amount::{format_units, quoted};
use cvn_core::hash::lowercase_as_go;
use cvn_core::json::{Plain, read_plain_fields};
use cvn_net::hosts::{join_host_port, split_host_port};
use cvn_pool::local::shown_plainly;
use cvn_wallet::nodes::Web;

use super::chosen::{Miner, SettingsFile, resolve_miner_address};
use super::fast_miner::{
    LINE_LIMIT, OfTheMachine, exit_text, fast_miner_arguments, fast_miner_message,
    locate_fast_miner, parse_fast_miner_speed,
};
use super::newer_release::{self, Told};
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

/// How many of the things said are remembered, so as not to be said again
/// soon: those said longest ago are let go of first.
pub const SAID_KEPT_AT_MOST: usize = 1_000;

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

/// What one of the fast miner's lines says, as it writes them: its time
/// stamp, "[2026-12-12 10:00:05.120]", blank space, the word for the part
/// of the miner that speaks ("cpu", "net", "miner"), blank space, and then
/// what that part says. Nothing for a line of another form.
///
/// Go: each kind of line is a pattern looked for anywhere in it. What a
/// pool says is printed in the line, in quotes, so a pool could have a line
/// read as a share it took, a speed, or a connection, and a share it
/// refused read as none. Here a line is read from its beginning, and the
/// words must be the whole of what the part says, as the fast miner writes
/// them (the third round of outside review, part R11, M-01).
fn spoken(line: &str) -> Option<(&str, &str)> {
    const STAMP: &[u8] = b"0000-00-00 00:00:00.000";
    let (stamp, rest) = line.strip_prefix('[')?.split_once(']')?;
    let stamp_as_written = stamp.len() == STAMP.len()
        && stamp
            .bytes()
            .zip(STAMP.iter())
            .all(|(byte, shape)| match shape {
                b'0' => byte.is_ascii_digit(),
                _ => byte == *shape,
            });
    if !stamp_as_written {
        return None;
    }
    let rest = rest.strip_prefix(' ')?.trim_start_matches(' ');
    let (part, said) = rest.split_once(' ')?;
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    Some((part, said.trim_start_matches(' ')))
}

/// What follows `word` at the head of a text, in capitals or small letters
/// (the Go program's patterns ask in either).
fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    text.get(..word.len())
        .filter(|head| head.eq_ignore_ascii_case(word))
        .map(|_| &text[word.len()..])
}

/// What follows a run of digits, one at least, at the head of a text.
fn after_digits(text: &str) -> Option<&str> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &text[digits..])
}

/// What follows "(N/M)" at the head of a text, if that stands there.
fn after_count(rest: &str) -> Option<&str> {
    let rest = after_digits(rest.strip_prefix('(')?)?;
    after_digits(rest.strip_prefix('/')?)?.strip_prefix(')')
}

/// What is left of what a share's line says once the difficulty it met,
/// " diff N", is taken from its head, where it stands there.
fn without_difficulty(rest: &str) -> &str {
    after_word(rest, " diff ")
        .and_then(after_digits)
        .unwrap_or(rest)
}

/// What is left of what a share's line says once the time the pool took to
/// answer, " (N ms)", is taken from its end, where it stands there.
fn without_time_taken(rest: &str) -> &str {
    rest.strip_suffix(" ms)")
        .and_then(|head| head.rsplit_once(" ("))
        .filter(|(_, millis)| !millis.is_empty() && millis.bytes().all(|b| b.is_ascii_digit()))
        .map_or(rest, |(head, _)| head)
}

/// Whether the part of the fast miner that hands in shares says the pool
/// took one: "accepted (N/M) diff D (T ms)", the difficulty and the time
/// being left out by some editions (Go: `poolMinerAccepted`,
/// `\baccepted \(\d+/\d+\)`).
fn says_accepted(said: &str) -> bool {
    after_word(said, "accepted ")
        .and_then(after_count)
        .is_some_and(|rest| without_time_taken(without_difficulty(rest)).is_empty())
}

/// Whether it says the pool refused one, and the reason the pool gave in
/// quotes, if it gave one: "rejected (N/M) diff D \"reason\" (T ms)" (Go:
/// `poolMinerRejected`, `\brejected \(\d+/\d+\)(?: diff \d+)?(?:
/// "([^"]*)")?`). A reason may itself hold quotes: it is all that stands
/// between the first and the last.
fn says_rejected(said: &str) -> Option<&str> {
    let rest = after_word(said, "rejected ").and_then(after_count)?;
    let rest = without_time_taken(without_difficulty(rest));
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(" \"")?.strip_suffix('"')
}

/// Whether the part that speaks to the pool says which pool it uses (Go:
/// `poolMinerUsePool`, `\buse pool \S+`).
fn says_use_pool(said: &str) -> bool {
    after_word(said, "use pool ").is_some_and(|rest| {
        rest.chars()
            .next()
            .is_some_and(|first| !first.is_whitespace())
    })
}

/// The speed the part that counts the work says, from a line of its own
/// that holds no words of a pool's (Go: `parseFastMinerSpeed`, looked for
/// in every line).
fn says_speed(part: &str, said: &str) -> Option<f64> {
    (part.eq_ignore_ascii_case("miner")
        && after_word(said, "speed 10s/60s/15m ").is_some()
        && !said.contains('"'))
    .then(|| parse_fast_miner_speed(said))
    .flatten()
}

impl PoolMinerState {
    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes one line the fast miner printed, and gives what to show for
    /// it, if anything (Go: `poolMinerState.read`).
    pub fn read(&self, line: &str, now: Instant) -> Option<String> {
        let mut known = self.known();
        let Some((part, said)) = spoken(line) else {
            // Not a line of the miner's own form: shown, and taken for
            // nothing.
            let message = fast_miner_message(line)?;
            return known.once_in_a_while(shown_plainly(&message, 300), now);
        };
        if let Some(speed) = says_speed(part, said) {
            (known.speed, known.speed_at) = (speed, Some(now));
            return None;
        }
        if says_accepted(said) {
            known.taken += 1;
            known.connected = true;
            return (known.taken == 1).then(|| {
                "The pool accepted this machine's first share. From here on it has a part in the blocks the pool finds.".to_string()
            });
        }
        if let Some(reason) = says_rejected(said) {
            // An answer to work the chain has already moved past is not a
            // fault. It happens to every miner each time a block is found
            // somewhere, and it is counted without a word.
            // Work the pool no longer keeps is answered "unknown or
            // expired job": the chain moved past it as much (the third
            // round of outside review, part R11, M-02; the Go program
            // counts it as refused).
            let reason_lower = lowercase_as_go(reason);
            if reason_lower.contains("stale") || reason_lower.contains("unknown or expired job") {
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
        if says_use_pool(said) {
            known.connected = true;
            return Some("Connected to the pool.".to_string());
        }
        if after_word(said, "new job from ").is_some() {
            return None;
        }
        // What the miner says of its connection, in its own words: those
        // before anything it quotes.
        let own_words = lowercase_as_go(said.split('"').next().unwrap_or(""));
        if part.eq_ignore_ascii_case("net")
            && [
                "connect error",
                "read error",
                "no active pools",
                "end of file",
            ]
            .iter()
            .any(|trouble| own_words.contains(trouble))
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
        // Go: all that was said in two minutes is remembered, however
        // much. A pool that has the miner say something new in every line
        // is remembered no further than this; what was said longest ago
        // is let go of first (the third round of outside review, part R11,
        // M-02).
        while self.said.len() >= SAID_KEPT_AT_MOST {
            let Some(oldest) = self
                .said
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(said, _)| said.clone())
            else {
                break;
            };
            self.said.remove(&oldest);
        }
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

// ---------------------------------------------------------------------------
// Reading the pool's page
// ---------------------------------------------------------------------------

/// How long a pool's page is waited for, and how much of an answer is read
/// (Go: `poolMinerPages` and the limit in `poolPageRead`).
pub const PAGE_WITHIN: Duration = Duration::from_secs(8);
pub const PAGE_AT_MOST: u64 = 16 << 20;

/// The fastest a pool is believed to be, in hashes a second: far more
/// than all the machines there are could do.
const SPEED_AT_MOST: f64 = 1e15;

/// What a pool says of itself on its page (Go: `poolFacts`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PoolFacts {
    pub network: String,
    pub pool_address: String,
    pub fee_percent: i64,
    pub miners: i64,
    pub speed: f64,
    pub blocks_found: i64,
    pub minimum_payment: String,
    pub confirm_blocks: i64,
    /// A pool of an earlier version does not say these two.
    pub smallest_payment: String,
    pub pay_any_amount_after_hours: i64,
}

/// What a pool says of one address, in units (Go: the fields of
/// `poolPageAddress` the miner's line uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PoolAccount {
    pub in_block_units: i64,
    pub in_block_waiting_units: i64,
    pub owed_units: i64,
    pub pending_units: i64,
    pub paid_units: i64,
}

/// Where a pool's page is: on the same machine as its work port, on the
/// port every node of the network answers questions on (Go:
/// `poolPageAddressOf`).
pub fn pool_page_address_of(target: &str, sync_port: u16) -> String {
    let host = split_host_port(target).map_or(target, |(host, _)| host);
    format!("http://{}", join_host_port(host, &sync_port.to_string()))
}

/// Asks a pool's page for one answer (Go: `poolPageRead`). The page is
/// asked for where the pool is and nowhere it points to.
///
/// Go: an answer cut off on its way is taken for one longer than a pool's,
/// and one longer than that, read to the limit, for a whole page. Here one
/// byte more than the limit is asked for, so that a longer answer shows,
/// and one not read to its end is said to be so (the third round of
/// outside review, part R11, M-02).
fn pool_page_read(web: &dyn Web, url: &str) -> Result<Vec<u8>, String> {
    let answer = web
        .get_where_asked(url, PAGE_WITHIN, PAGE_AT_MOST + 1)
        .ok_or("it did not answer")?;
    if answer.status != 200 {
        return Err(format!("it answered {}", answer.status));
    }
    if !answer.whole {
        return Err("its answer was cut off on its way".to_string());
    }
    if answer.body.len() as u64 > PAGE_AT_MOST {
        return Err("its answer was longer than any pool's".to_string());
    }
    Ok(answer.body)
}

/// A text a record may hold: nothing said gives an empty one, and a value
/// of another kind refuses the whole answer, as the Go program's reader
/// does.
fn text_of(value: &Option<Plain>) -> Option<String> {
    match value {
        None => Some(String::new()),
        Some(Plain::Text(text)) => Some(text.clone()),
        Some(_) => None,
    }
}

/// A whole number likewise: nothing said gives nought, and a number with
/// a fraction or an exponent is none.
fn whole_of(value: &Option<Plain>) -> Option<i64> {
    match value {
        None => Some(0),
        Some(Plain::Number(written)) => written.parse().ok(),
        Some(_) => None,
    }
}

fn fraction_of(value: &Option<Plain>) -> Option<f64> {
    match value {
        None => Some(0.0),
        Some(Plain::Number(written)) => written.parse().ok().filter(|read: &f64| read.is_finite()),
        Some(_) => None,
    }
}

/// Reads what a pool says of itself from its page, or says why nothing
/// was read.
///
/// Go: whatever figures the page gives are printed as they are, so a page
/// that is not a pool's can have this program print a speed three hundred
/// digits long, or "-5 miner(s) connected". Here a page whose figures no
/// pool could have is not believed (number 161 in `PARITY.md`).
pub fn read_pool_facts(web: &dyn Web, page_address: &str) -> Result<PoolFacts, String> {
    let body = pool_page_read(web, &format!("{page_address}/pool.json"))?;
    let unreadable = || "its answer is not a pool's page".to_string();
    let found = read_plain_fields(
        &body,
        &[
            "network",
            "pool_address",
            "fee_percent",
            "miners_connected",
            "speed_hashes_per_second",
            "blocks_found",
            "minimum_payment",
            "confirm_blocks",
            "smallest_payment",
            "pay_any_amount_after_hours",
        ],
    )
    .map_err(|_| unreadable())?;
    let read = || {
        Some(PoolFacts {
            network: text_of(&found[0])?,
            pool_address: text_of(&found[1])?,
            fee_percent: whole_of(&found[2])?,
            miners: whole_of(&found[3])?,
            speed: fraction_of(&found[4])?,
            blocks_found: whole_of(&found[5])?,
            minimum_payment: text_of(&found[6])?,
            confirm_blocks: whole_of(&found[7])?,
            smallest_payment: text_of(&found[8])?,
            pay_any_amount_after_hours: whole_of(&found[9])?,
        })
    };
    let facts = read().ok_or_else(unreadable)?;
    let believable = (0..=100).contains(&facts.fee_percent)
        && facts.miners >= 0
        && facts.blocks_found >= 0
        && facts.confirm_blocks >= 0
        && facts.pay_any_amount_after_hours >= 0
        && (0.0..=SPEED_AT_MOST).contains(&facts.speed);
    if !believable {
        return Err("its figures are none a pool could have".to_string());
    }
    Ok(facts)
}

/// Why this program cannot mine at a pool that describes itself so, if it
/// cannot (Go: `poolFactsProblem`).
pub fn pool_facts_problem(facts: &PoolFacts, network: &str) -> Option<String> {
    (facts.network != network).then(|| {
        format!(
            "That pool is on the network {} and this program was started for {}.\n   Start again with --network and the pool's network, and a mining address of that network.",
            quoted(&shown_plainly(&facts.network, 40)),
            quoted(network)
        )
    })
}

/// What is printed of a pool before mining begins: what it says of
/// itself, in its own words made safe to show (Go: the lines of
/// `RunPoolMiner` that begin "The pool says").
pub fn pool_says(facts: &PoolFacts, miner_address: &str) -> Vec<String> {
    let fee = if facts.fee_percent > 0 {
        format!("keeps {}% of each block", facts.fee_percent)
    } else {
        "takes no fee".to_string()
    };
    let mut lines = vec![
        format!(
            " The pool says: {} miner(s) connected, {}, {} block(s) found so far. It {fee}",
            facts.miners,
            hashes_text(facts.speed),
            facts.blocks_found
        ),
        format!(
            "                and pays every address it owes {} CVN or more.",
            shown_plainly(&facts.minimum_payment, 24)
        ),
    ];
    if !facts.smallest_payment.is_empty() && (1..=24).contains(&facts.pay_any_amount_after_hours) {
        lines.push(format!(
            "                An address it has not paid for {} hours is paid whatever it is owed, from {} CVN up.",
            facts.pay_any_amount_after_hours,
            shown_plainly(&facts.smallest_payment, 24)
        ));
    }
    // A pool run by this program takes no work for its own address
    // (number 154 in `PARITY.md`); one run by the Go program does.
    if !miner_address.is_empty() && facts.pool_address == miner_address {
        lines.push(format!(
            " {WARNING}{AS_PICTURE} Your address is the pool's own address. A pool run by the Rust program takes no work"
        ));
        lines.push(
            "                for its own address: give this machine an address of its own if the pool refuses it."
                .to_string(),
        );
    }
    lines
}

/// An address as it stands in a question to a page.
fn in_a_question(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Asks the pool what it has recorded for one address. The figures are
/// the pool's own, shown as such; nothing is done with them. Nothing if
/// the pool did not answer, or answered for another address, or with a
/// figure below nought (Go: `poolAccountAt`).
pub fn pool_account_at(
    web: &dyn Web,
    page_address: &str,
    miner_address: &str,
) -> Option<PoolAccount> {
    let url = format!(
        "{page_address}/pool.json?address={}",
        in_a_question(miner_address)
    );
    let body = pool_page_read(web, &url).ok()?;
    let found = read_plain_fields(
        &body,
        &[
            "address",
            "in_block_units",
            "in_block_waiting_units",
            "owed_units",
            "pending_units",
            "paid_units",
        ],
    )
    .ok()?;
    let units = |place: usize| whole_of(&found[place]).filter(|units| *units >= 0);
    if text_of(&found[0])? != miner_address {
        return None;
    }
    Some(PoolAccount {
        in_block_units: units(1)?,
        in_block_waiting_units: units(2)?,
        owed_units: units(3)?,
        pending_units: units(4)?,
        paid_units: units(5)?,
    })
}

/// The line printed now and then while mining at a pool: this machine's
/// speed and its shares, and what the pool says of its address (Go:
/// `poolMinerReport`).
pub fn pool_miner_report(
    state: &PoolMinerState,
    account: Option<&PoolAccount>,
    now: Instant,
) -> String {
    let figures = state.figures(now);
    let first = match figures.speed {
        _ if !figures.connected => {
            "Not connected to the pool at the moment; the fast miner keeps trying".to_string()
        }
        Some(speed) => hashes_text(speed),
        None => "Connected".to_string(),
    };
    let mut shares = format!("Accepted Shares {}", figures.taken);
    if figures.late > 0 {
        shares.push_str(&format!(", Stale Shares {}", figures.late));
    }
    if figures.refused > 0 {
        shares.push_str(&format!(", Refused Shares {}", figures.refused));
    }
    let mut line = format!("{first} · {shares}");
    if let Some(account) = account {
        // What blocks have paid is on the chain as soon as each block is.
        // The pool counts a block as sure only once it is deep enough, so
        // for the first hour or so all of it is still waiting.
        let by_blocks = account
            .in_block_units
            .saturating_add(account.in_block_waiting_units);
        line.push_str(&format!(
            " · blocks have paid this address {} CVN",
            format_units(by_blocks)
        ));
        if account.in_block_waiting_units > 0 {
            line.push_str(&format!(
                " ({} of it in blocks still waiting to be sure)",
                format_units(account.in_block_waiting_units)
            ));
        }
        line.push_str(&format!(
            "; the pool owes it {} CVN, has {} CVN on its way and has paid {} CVN",
            format_units(account.owed_units),
            format_units(account.pending_units),
            format_units(account.paid_units)
        ));
    }
    line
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
            // On Windows the fast miner ends a line it writes into a pipe
            // with "\r\r\n": every carriage return at the end is taken
            // off, or the last word of a share's line is not "ms)".
            while line.last() == Some(&b'\r') {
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

    let web = Arc::clone(&program.wallet_world.web);
    let page_address = pool_page_address_of(target, chosen.net.sync_port);
    match read_pool_facts(web.as_ref(), &page_address) {
        Err(why) if why == "it did not answer" => voice.print(&format!(
            " The pool's page at {page_address}/pool did not answer, so nothing is known of the pool yet."
        )),
        Err(why) => voice.print(&format!(
            " The pool's page at {page_address}/pool gave nothing to go by ({why}), so nothing is known of the pool yet."
        )),
        Ok(facts) => {
            if let Some(problem) = pool_facts_problem(&facts, &chosen.network.name) {
                voice.print(&format!("🚨 {problem}"));
                return 1;
            }
            for line in pool_says(&facts, &miner_address) {
                voice.print(&line);
            }
            voice.print(&format!(" Its page:      {page_address}/pool"));
        }
    }
    voice.print(&rule);
    newer_release::watch_for_newer_releases(program, Told::InTheLog);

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
        let (page_address, miner_address) = (page_address.clone(), miner_address.clone());
        let _ = std::thread::Builder::new()
            .name("pool miner's report".to_string())
            .spawn(move || {
                let mut waited = Duration::ZERO;
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(LOOK_EVERY);
                    waited += LOOK_EVERY;
                    if waited >= REPORT_EVERY {
                        waited = Duration::ZERO;
                        let account = pool_account_at(web.as_ref(), &page_address, &miner_address);
                        voice.log(&format!(
                            "{PICK}{AS_PICTURE} [POOL] {}",
                            pool_miner_report(&state, account.as_ref(), Instant::now())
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
