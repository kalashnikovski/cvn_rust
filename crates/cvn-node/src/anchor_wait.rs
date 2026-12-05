//! Waiting for the anchor.
//!
//! A launch network starts when one particular Bitcoin block is mined. A
//! node started before then does not have to be restarted by hand at the
//! right second: it waits, and starts by itself the moment the anchor is
//! known. Everyone who is waiting starts within seconds of each other,
//! which is the point of the anchor.
//!
//! While waiting, a node looks in two places:
//!
//! - The anchor file, `genesis_anchor_NAME.txt`, in case the operator puts
//!   the header there.
//! - Bitcoin itself. The node follows Bitcoin's headers from a block fixed
//!   in this software up to the announced height, checking every one, and
//!   takes the header it arrives at. Nobody's word is taken for which block
//!   stands at that height: the node has counted. `--no-anchor-lookup`
//!   switches this off, for an operator who prefers to supply the header by
//!   hand.
//!
//! A header found this way is written to the anchor file, so the node
//! starts from the same anchor every time afterwards without asking anyone.
//!
//! One case is still settled the older way. A height at or below the block
//! fixed in this software cannot be counted up to, which only happens when
//! a development network rehearses a launch from an old Bitcoin block.
//! Public block explorers are then asked for the block at that height, and
//! their answer is used only when two of them give the same header and it
//! carries Bitcoin's proof of work.
//!
//! This is the Go program's `anchor_wait.go` from `anchorFromFile` on, and
//! `resolveGenesisAnchor` of `genesis.go` with `argumentValue`. The Go
//! program prints what it tells its owner; here each thing told is handed
//! to the caller, who prints it. The clock, the folder the anchor file is
//! in, and the Bitcoin network and explorers are handed in.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_core::bitcoin::parse_bitcoin_header_with_limit;
use cvn_core::genesis::AnchorError;
use cvn_core::network::Network;
use cvn_net::bitcoin_peers::{
    BitcoinFollower, BitcoinSetting, BitcoinSources, Reached, look_up_anchor, random_below,
    trim_space_as_go,
};

use crate::keeper::Clock;

const TICK: char = char::from_u32(0x2705).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const HOURGLASS: char = char::from_u32(0x23f3).unwrap();
/// What makes the sign before it a picture.
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// The line the banner begins and ends with.
const RULE: &str = "====================================================================";

/// How far a Bitcoin block's own date may be from this node's clock for a
/// node that watched Bitcoin reach the height to take it as the block it
/// was waiting for. Bitcoin allows a block's date to be up to two hours
/// ahead of true time and about an hour behind.
pub const ANCHOR_FRESHNESS: Duration = Duration::from_secs(3 * 60 * 60);

/// How long passes between two tellings of how the wait stands.
const BETWEEN_REPORTS: Duration = Duration::from_secs(60);

/// The name of the file a network's anchor is kept in.
pub fn genesis_anchor_file_name(network: &Network) -> String {
    format!("genesis_anchor_{}.txt", network.name)
}

/// Bytes as the Go program comes to see them once it reads them as text:
/// each byte that is part of no character becomes the replacement
/// character.
fn text_as_go(mut bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    loop {
        match std::str::from_utf8(bytes) {
            Ok(rest) => {
                text.push_str(rest);
                return text;
            }
            Err(fault) => {
                let (good, bad) = bytes.split_at(fault.valid_up_to());
                text.push_str(std::str::from_utf8(good).unwrap_or(""));
                text.push(char::REPLACEMENT_CHARACTER);
                bytes = &bad[1..];
            }
        }
    }
}

/// Reads the header an operator has placed in the anchor file. Nothing if
/// there is no file, or nothing in it but blank space.
pub fn anchor_from_file(path: &Path) -> Option<String> {
    let raw = std::fs::read(path).ok()?;
    let trimmed = trim_space_as_go(&raw);
    if trimmed.is_empty() {
        return None;
    }
    Some(text_as_go(trimmed))
}

/// Whether this node may ask about the anchor: it may unless started with
/// `--no-anchor-lookup`.
pub fn anchor_lookup_allowed(args: &[String]) -> bool {
    !args.iter().any(|arg| arg == "--no-anchor-lookup")
}

/// What follows `name` on the command line, or stands after `name=`. The
/// last one given counts (Go: `argumentValue`).
pub fn argument_value(args: &[String], name: &str) -> String {
    let with_equals = format!("{name}=");
    let mut value = "";
    for (place, arg) in args.iter().enumerate() {
        if arg == name && place + 1 < args.len() {
            value = &args[place + 1];
        } else if let Some(rest) = arg.strip_prefix(&with_equals) {
            value = rest;
        }
    }
    value.trim().to_string()
}

/// Why a network's anchor is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorTrouble {
    /// The network's start has not been announced. A node cannot wait for
    /// it.
    NotScheduled {
        name: String,
    },
    /// The network is scheduled but its Bitcoin block has not been supplied
    /// yet: the node can wait for it (Go: `errAnchorNotYetKnown`).
    NotYetKnown {
        name: String,
        height: i64,
        file: String,
    },
    NotAccepted {
        height: i64,
        why: AnchorError,
    },
}

impl fmt::Display for AnchorTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnchorTrouble::NotScheduled { name } => write!(
                f,
                "the {name} network has not been scheduled yet.\n   Its start will be announced as a Bitcoin block height, in a new version of this software"
            ),
            AnchorTrouble::NotYetKnown { name, height, file } => write!(
                f,
                "the anchor is not known yet: the {name} network starts from Bitcoin block {height}, and this software was released before that block was mined.\n   Once it exists, get its header (160 hex digits). Find the block on a Bitcoin block explorer,\n   copy its hash, and open  https://mempool.space/api/block/HASH/header  with that hash.\n   With your own Bitcoin node:  bitcoin-cli getblockheader $(bitcoin-cli getblockhash {height}) false\n   Then start with:\n       --network {name} --genesis-anchor HEADER\n   or put the header in a file named {file}"
            ),
            AnchorTrouble::NotAccepted { height, why } => write!(
                f,
                "the anchor for Bitcoin block {height} was not accepted: {why}"
            ),
        }
    }
}

impl std::error::Error for AnchorTrouble {}

/// Makes sure the anchor is known before a first block is built. It looks,
/// in order, at the header released with the software, at
/// `--genesis-anchor` on the command line, and at the anchor file in
/// `folder` (Go: `resolveGenesisAnchor`).
pub fn resolve_genesis_anchor(
    network: &mut Network,
    args: &[String],
    folder: &Path,
    easiest_bits: u32,
) -> Result<(), AnchorTrouble> {
    if !network.anchor.is_required() {
        return Ok(());
    }
    let height = network.anchor.bitcoin_height;
    if height <= 0 {
        return Err(AnchorTrouble::NotScheduled {
            name: network.name.clone(),
        });
    }
    let file = genesis_anchor_file_name(network);
    let mut supplied = network.anchor.bitcoin_header.clone();
    if supplied.is_empty() {
        supplied = argument_value(args, "--genesis-anchor");
    }
    if supplied.is_empty()
        && let Ok(raw) = std::fs::read(folder.join(&file))
    {
        supplied = text_as_go(&raw);
    }
    if supplied.trim().is_empty() {
        return Err(AnchorTrouble::NotYetKnown {
            name: network.name.clone(),
            height,
            file,
        });
    }
    network
        .use_anchor_header_with_limit(&supplied, easiest_bits)
        .map_err(|why| AnchorTrouble::NotAccepted { height, why })
}

/// How a waiting node looks for its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looking {
    /// It follows Bitcoin's own headers from the block fixed in this
    /// software.
    Following { start: i64 },
    /// It watches public block explorers.
    Watching,
    /// Look-ups are off: it waits for the operator's file.
    Off,
}

/// One thing a waiting node tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorSaid {
    /// What is shown when the wait begins.
    Banner {
        name: String,
        height: i64,
        looking: Looking,
        file: String,
    },
    ReadFromFile {
        file: String,
    },
    FileNotUsable {
        file: String,
        why: AnchorError,
    },
    /// The block was reached by following Bitcoin's headers.
    Followed {
        height: i64,
        hash: String,
        start: i64,
    },
    CannotBeUsed {
        height: i64,
        why: AnchorError,
    },
    NobodyAnswered {
        height: i64,
        tip: i64,
    },
    FollowedSoFar {
        height: i64,
        tip: i64,
        source: Reached,
    },
    /// The explorers gave a block too old or too new to be the one this
    /// node has been waiting for. The date is the block's own, in seconds
    /// since 1970.
    NotTheBlockWaitedFor {
        height: i64,
        dated: i64,
    },
    /// Two explorers agreed on the block.
    Mined {
        height: i64,
        hash: String,
    },
    ExplorersSilent {
        height: i64,
    },
    ReachedButNotAgreed {
        height: i64,
    },
    BitcoinAt {
        height: i64,
        tip: i64,
    },
}

/// A moment in seconds since 1970 as the Go program writes it for its
/// owner: "5 July 2023 14:03 UTC".
fn day_and_minute(unix: i64) -> String {
    let (days, of_day) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    // Days since 1 January 1970 to a year, a month and a day.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    format!(
        "{day} {} {year} {:02}:{:02} UTC",
        MONTHS[(month - 1) as usize],
        of_day / 3600,
        of_day % 3600 / 60
    )
}

impl AnchorSaid {
    /// Whether the Go program writes the time of day before this, in
    /// square brackets.
    pub fn is_stamped(&self) -> bool {
        matches!(
            self,
            AnchorSaid::NobodyAnswered { .. }
                | AnchorSaid::FollowedSoFar { .. }
                | AnchorSaid::ExplorersSilent { .. }
                | AnchorSaid::ReachedButNotAgreed { .. }
                | AnchorSaid::BitcoinAt { .. }
        )
    }

    /// The whole of what is printed, with the time of day the caller gives
    /// (as `15:04:05`) where the Go program writes one.
    pub fn printed(&self, time_of_day: &str) -> String {
        if self.is_stamped() {
            format!("[{time_of_day}] {self}")
        } else {
            self.to_string()
        }
    }
}

impl fmt::Display for AnchorSaid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnchorSaid::Banner {
                name,
                height,
                looking,
                file,
            } => {
                writeln!(f, "{RULE}")?;
                writeln!(f, " WAITING FOR THE START OF {}", name.to_uppercase())?;
                writeln!(f, "{RULE}")?;
                writeln!(
                    f,
                    " This network starts when Bitcoin block {height} is mined."
                )?;
                writeln!(
                    f,
                    " Leave this window open: the node will start by itself at that moment,"
                )?;
                writeln!(f, " at the same time as everyone else who is waiting.")?;
                match looking {
                    Looking::Following { start } => {
                        writeln!(
                            f,
                            " It follows Bitcoin's own headers to that block from block {start},"
                        )?;
                        writeln!(f, " and checks every one of them itself.")?;
                    }
                    Looking::Watching => writeln!(
                        f,
                        " It is watching public Bitcoin block explorers for that block."
                    )?,
                    Looking::Off => {
                        writeln!(f, " Look-ups are off. Put the block's header in {file}")?;
                        writeln!(f, " when it exists, and the node will start.")?;
                    }
                }
                write!(f, "{RULE}")
            }
            AnchorSaid::ReadFromFile { file } => {
                write!(f, "{TICK} Anchor read from {file}. Starting.")
            }
            AnchorSaid::FileNotUsable { file, why } => write!(
                f,
                "{WARNING}{AS_PICTURE}  {file} does not hold a usable header: {why}"
            ),
            AnchorSaid::Followed {
                height,
                hash,
                start,
            } => write!(
                f,
                "{TICK} Bitcoin block {height} has been mined: {hash}\n   This node followed Bitcoin's headers to it from block {start} and checked each one.\n   Starting."
            ),
            AnchorSaid::CannotBeUsed { height, why } => write!(
                f,
                "{WARNING}{AS_PICTURE}  Bitcoin block {height} cannot be used: {why}"
            ),
            AnchorSaid::NobodyAnswered { height, tip } => write!(
                f,
                "{HOURGLASS} Waiting for Bitcoin block {height}. Neither the Bitcoin network nor the block explorers answered just now; still trying. Followed so far: block {tip}."
            ),
            AnchorSaid::FollowedSoFar {
                height,
                tip,
                source,
            } => write!(
                f,
                "{HOURGLASS} Waiting for Bitcoin block {height}. Bitcoin's headers followed to block {tip} (from {}): {} to go, roughly {} minutes.",
                source.as_str(),
                height.wrapping_sub(*tip),
                height.wrapping_sub(*tip).wrapping_mul(10)
            ),
            AnchorSaid::NotTheBlockWaitedFor { height, dated } => write!(
                f,
                "{WARNING}{AS_PICTURE}  The explorers gave a block for height {height} dated {}, which cannot be the block this node has been waiting for. Not using it.",
                day_and_minute(*dated)
            ),
            AnchorSaid::Mined { height, hash } => write!(
                f,
                "{TICK} Bitcoin block {height} has been mined: {hash}\n   Starting."
            ),
            AnchorSaid::ExplorersSilent { height } => write!(
                f,
                "{HOURGLASS} Waiting for Bitcoin block {height}. The explorers did not answer just now; still trying."
            ),
            AnchorSaid::ReachedButNotAgreed { height } => write!(
                f,
                "{HOURGLASS} Bitcoin has reached block {height}. Waiting for two explorers to agree on its header."
            ),
            AnchorSaid::BitcoinAt { height, tip } => write!(
                f,
                "{HOURGLASS} Waiting for Bitcoin block {height}. Bitcoin is at block {tip}: {} to go, roughly {} minutes.",
                height.wrapping_sub(*tip),
                height.wrapping_sub(*tip).wrapping_mul(10)
            ),
        }
    }
}

/// What a waiting node is handed.
pub struct Outside<'a> {
    pub clock: &'a dyn Clock,
    /// The folder the anchor file is in.
    pub folder: &'a Path,
    pub sources: &'a Arc<dyn BitcoinSources>,
    /// The follower of Bitcoin's headers for this network's anchor, if its
    /// height can be counted up to (Go: `followerForAnchor`). One is kept
    /// for as long as the program runs, so that the watch for a replaced
    /// anchor carries on from the headers already checked.
    pub follower: Option<&'a BitcoinFollower>,
    pub setting: &'a BitcoinSetting,
    /// `ANCHOR_FRESHNESS`, unless a test stands in an old block.
    pub freshness: Duration,
}

/// The follower for a network's anchor. Nothing when the height cannot be
/// counted up to.
pub fn follower_for_anchor(network: &Network, setting: &BitcoinSetting) -> Option<BitcoinFollower> {
    BitcoinFollower::new(network.anchor.bitcoin_height, setting)
}

/// A node that waits for its anchor: what it has seen so far.
#[derive(Debug, Clone)]
pub struct AnchorWait {
    lookup: bool,
    near_interval: Duration,
    far_interval: Duration,
    last_report: Option<Instant>,
    /// Set once this node has itself seen Bitcoin short of the height. From
    /// then on the block it is waiting for must be new.
    saw_it_missing: bool,
    near: bool,
}

impl AnchorWait {
    /// A node looks every `near_interval` once Bitcoin is within a few
    /// blocks of the height, and every `far_interval` before that. The Go
    /// program's are ten seconds and a minute.
    pub fn new(args: &[String], near_interval: Duration, far_interval: Duration) -> Self {
        AnchorWait {
            lookup: anchor_lookup_allowed(args),
            near_interval,
            far_interval,
            last_report: None,
            saw_it_missing: false,
            near: false,
        }
    }

    /// What is shown when the wait begins.
    pub fn banner(&self, network: &Network, outside: &Outside) -> AnchorSaid {
        let looking = match (self.lookup, outside.follower) {
            (true, Some(_)) => Looking::Following {
                start: outside.setting.start_height,
            },
            (true, None) => Looking::Watching,
            (false, _) => Looking::Off,
        };
        AnchorSaid::Banner {
            name: network.name.clone(),
            height: network.anchor.bitcoin_height,
            looking,
            file: genesis_anchor_file_name(network),
        }
    }

    /// Whether, at the moment given, the last telling of how the wait
    /// stands is more than a minute past, or there was none.
    fn report_is_due(&self, now: Instant) -> bool {
        self.last_report
            .is_none_or(|last| now.saturating_duration_since(last) > BETWEEN_REPORTS)
    }

    /// One look for the anchor. Nothing comes back once the anchor is
    /// known and has been made the network's; otherwise how long to wait
    /// before the next look.
    pub fn look(
        &mut self,
        network: &mut Network,
        outside: &Outside,
        say: &mut dyn FnMut(AnchorSaid),
    ) -> Option<Duration> {
        let height = network.anchor.bitcoin_height;
        let easiest = outside.setting.anchor_easiest_bits;
        let file = genesis_anchor_file_name(network);
        let path = outside.folder.join(&file);
        // Go: `waitForGenesisAnchor` measures the minute between tellings
        // at three moments within one look: when the anchor file is read,
        // when a block is found unusable, and when the state of the wait is
        // told. The minute can run out between them, and a warning about
        // the file then misses its turn until the next minute. That is
        // mended here (number 79 in `PARITY.md`): the clock is read once
        // for a look, and all three go by that one reading.
        let now = outside.clock.instant();
        let due = self.report_is_due(now);
        if let Some(supplied) = anchor_from_file(&path) {
            match network.use_anchor_header_with_limit(&supplied, easiest) {
                Ok(()) => {
                    say(AnchorSaid::ReadFromFile { file });
                    return None;
                }
                Err(why) => {
                    if due {
                        say(AnchorSaid::FileNotUsable {
                            file: file.clone(),
                            why,
                        });
                    }
                }
            }
        }
        let mut interval = self.far_interval;
        if !self.lookup {
            return Some(interval);
        }
        if let Some(follower) = outside.follower {
            let tip = follower.advance(outside.sources.as_ref());
            if let Some(header) = follower.header_at(height) {
                match network.use_anchor_header_with_limit(&header, easiest) {
                    Ok(()) => {
                        follower.done();
                        let _ = std::fs::write(&path, format!("{header}\n"));
                        say(AnchorSaid::Followed {
                            height,
                            hash: network.anchor.bitcoin_hash.clone(),
                            start: outside.setting.start_height,
                        });
                        return None;
                    }
                    Err(why) => {
                        if due {
                            say(AnchorSaid::CannotBeUsed { height, why });
                        }
                    }
                }
            }
            if height.wrapping_sub(tip) <= 3 {
                interval = self.near_interval;
            }
            if due {
                self.last_report = Some(now);
                match follower.source() {
                    Reached::Nobody => say(AnchorSaid::NobodyAnswered { height, tip }),
                    source if tip < height => say(AnchorSaid::FollowedSoFar {
                        height,
                        tip,
                        source,
                    }),
                    _ => {}
                }
            }
            return Some(interval);
        }
        let (header, tip) = look_up_anchor(outside.sources, height, easiest);
        let mut agreed = header.is_some();
        if let Some(header) = &header
            && self.saw_it_missing
            && let Ok((_, dated)) = parse_bitcoin_header_with_limit(header, easiest)
        {
            let age = i128::from(outside.clock.unix_nanos()) - i128::from(dated) * 1_000_000_000;
            let fresh = outside.freshness.as_nanos() as i128;
            if age > fresh || age < -fresh {
                agreed = false;
                if due {
                    say(AnchorSaid::NotTheBlockWaitedFor { height, dated });
                }
            }
        }
        if tip > 0 && tip < height {
            self.saw_it_missing = true;
        }
        if agreed
            && let Some(header) = &header
            && network
                .use_anchor_header_with_limit(header, easiest)
                .is_ok()
        {
            // Kept, so that every later start uses the same anchor without
            // asking anyone.
            let _ = std::fs::write(&path, format!("{header}\n"));
            say(AnchorSaid::Mined {
                height,
                hash: network.anchor.bitcoin_hash.clone(),
            });
            return None;
        }
        // Once Bitcoin is close, look often, and keep looking often even if
        // the explorers stop saying how far Bitcoin has got.
        if tip > 0 && height.wrapping_sub(tip) <= 3 {
            self.near = true;
        }
        if self.near {
            interval = self.near_interval;
        }
        if due {
            self.last_report = Some(now);
            if tip <= 0 {
                say(AnchorSaid::ExplorersSilent { height });
            } else if tip >= height {
                say(AnchorSaid::ReachedButNotAgreed { height });
            } else {
                say(AnchorSaid::BitcoinAt { height, tip });
            }
        }
        Some(interval)
    }
}

/// Waits until this network's anchor is known, then makes it the anchor
/// (Go: `waitForGenesisAnchor`).
pub fn wait_for_genesis_anchor(
    network: &mut Network,
    wait: &mut AnchorWait,
    outside: &Outside,
    say: &mut dyn FnMut(AnchorSaid),
) {
    say(wait.banner(network, outside));
    while let Some(interval) = wait.look(network, outside, say) {
        // A little unevenness, so that thousands of waiting nodes do not
        // all ask at the same instant.
        let nanos = u64::try_from(interval.as_nanos()).unwrap_or(u64::MAX);
        std::thread::sleep(interval + Duration::from_nanos(random_below(nanos / 5 + 1)));
    }
}
