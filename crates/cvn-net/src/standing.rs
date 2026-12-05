//! What a node remembers of the addresses it deals with.
//!
//! Everything here is kept by the name the limits on an address go by (see
//! `hosts::limit_key`). None of it is a rule of the chain: it decides whom a
//! node listens to, never which block is valid.
//!
//! FAULTS. An address is given points for sending what no honest node sends:
//! one for a malformed message, two for a transfer that fails the checks
//! every node makes before it passes a transfer on. At ten points nothing is
//! taken from it for five minutes. The points are forgotten every ten
//! minutes (see `Standing::prune`), so an accident of the network never
//! adds up.
//!
//! A block is another matter, because checking one costs real time. An
//! address that sends a block which stands on this node's newest block and
//! breaks a rule is refused for ten minutes at once.
//!
//! A seed, and a node this node's owner named, are not shut out for points
//! or for such a block. They pass on only what they have checked, so the
//! likelier reason is that this node and they read the rules differently,
//! and a miner that shut its seeds out would be left with nobody to talk
//! to. Its owner is told.
//!
//! REFUSALS are written to a file beside the list of known nodes, so that
//! stopping and starting a node does not let back in at once whoever it had
//! just shut out. They are never longer than ten minutes, read from the
//! file or not.
//!
//! A GOOD RECORD. An address that delivered a block this node placed on its
//! chain has a good record for a day. Two things turn on it, both for the
//! case where there is not room for everyone: who keeps a place when every
//! place for a node that connects is taken (see `places`), and who may use
//! the half of the room for large messages that is kept back (see `room`).
//!
//! This is a port of `peer_standing.go` as far as its file of good records,
//! and of `banPeer`, `peerIsBanned` and the part of `pruneNetworkTables`
//! about these tables in `security_harness.go`. The Go program keeps the
//! tables in shared variables and reads the clock itself. Here they are one
//! value, used by one caller at a time, and the moment is handed in.
//! Starting the work that writes the files every five seconds is the
//! node's, and is not here.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use cvn_core::chain::Verdict;
use cvn_core::json;

use crate::hosts::{host_of_address, limit_key, looks_like_limit_key};
use crate::moment::{HOUR, MINUTE, Moment, Span};

/// The points a malformed message costs.
pub const FAULT_MALFORMED_MESSAGE: i64 = 1;
/// The points a transfer that is not sound in itself costs.
pub const FAULT_BAD_TRANSFER: i64 = 2;
/// How many points it takes to be refused.
pub const FAULTS_BEFORE_REFUSAL: i64 = 10;
/// How long an address that reached that many is refused.
pub const FAULT_REFUSAL_LASTS: Span = 5 * MINUTE;
/// How long an address is refused for a block that breaks a rule, and the
/// longest any refusal read from the file may still run.
pub const REFUSAL_LASTS: Span = 10 * MINUTE;
/// How long delivering a block counts for an address.
pub const GOOD_RECORD_LASTS: Span = 24 * HOUR;
/// How many addresses are remembered as having a good record.
pub const GOOD_RECORDS_KEPT: usize = 4096;
/// How many addresses are remembered as refused.
pub const REFUSALS_KEPT: usize = 4096;
/// How many addresses have points counted against them at once.
pub const FAULT_COUNTS_KEPT: usize = 8192;
/// The most read of the file of refusals, or of good records.
pub const STANDING_FILE_LIMIT: u64 = 1 << 20;
/// How often the two files are written, if anything has changed.
pub const STANDING_FILES_SAVED_EVERY: Span = 5 * crate::moment::SECOND;
/// The names the limits keep that the file of refusals may never refuse:
/// "no address" in IPv4, this machine speaking to itself, and the first 64
/// bits that hold both of those in IPv6 (`::` and `::1`).
const NEVER_REFUSED_FROM_THE_FILE: [&str; 3] = ["0.0.0.0", "127.0.0.1", "::/64"];

/// What the person at the screen is told, or what goes into the log. The
/// sentences are the Go program's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// An address reached ten points and is refused.
    RefusedForFaults { key: String, last: String },
    /// A seed, or a node the owner named, reached ten points and is kept.
    TrustedNodeFaults { key: String, last: String },
    /// An address is refused for ten minutes.
    Refused { key: String, reason: String },
    /// A seed, or a node the owner named, did what any other address would
    /// have been shut out for.
    TrustedNodeKept { key: String, what: String },
    /// A seed, or a node the owner named, sent a block this node reads as
    /// breaking a rule.
    TrustedNodeDisagrees { key: String, height: i64 },
    /// Refusals read from the file at start are still running.
    StillShutOut { count: usize },
    /// The file of refusals is larger than the program ever writes it.
    RefusalsFileTooLarge { path: String },
    /// The file of refusals cannot be read.
    RefusalsFileUnreadable { path: String },
    /// The file of refusals could not be written.
    RefusalsFileNotWritten { path: String },
}

impl Said {
    /// Whether the sentence is for the person at the screen and stays
    /// there, or is one of the many that only go into the log.
    pub fn stays_on_the_screen(&self) -> bool {
        matches!(
            self,
            Said::TrustedNodeKept { .. }
                | Said::TrustedNodeDisagrees { .. }
                | Said::StillShutOut { .. }
        )
    }
}

impl fmt::Display for Said {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Said::RefusedForFaults { key, last } => write!(
                f,
                "🚫 [NETWORK] {key} has sent too much that no honest node sends (the last: {last}). Nothing is taken from it for {} minutes.",
                FAULT_REFUSAL_LASTS / MINUTE
            ),
            Said::TrustedNodeFaults { key, last } => write!(
                f,
                "⚠️ [NETWORK] {key}, a seed or a node this node's owner named, has sent too much that no honest node sends (the last: {last}). Such a node is not shut out."
            ),
            Said::Refused { key, reason } => write!(
                f,
                "🚫 [PEERS] {key} {reason}. Refusing it for {} minutes.",
                REFUSAL_LASTS / MINUTE
            ),
            Said::TrustedNodeKept { key, what } => write!(
                f,
                "⚠️ [PEERS] {key}, a seed or a node this node's owner named, {what}. Such a node is not shut out. If this goes on, check that this node runs the current release and that its own file is sound."
            ),
            Said::TrustedNodeDisagrees { key, height } => write!(
                f,
                "⚠️ [PEERS] {key}, a seed or a node this node's owner named, sent block #{height}, and this node reads it as breaking a rule of the chain. Such a node is not shut out. If this goes on, this node and the network read the rules differently: check that it runs the release the network runs."
            ),
            Said::StillShutOut { count } => write!(
                f,
                "🚫 [PEERS] {count} address(es) this node had shut out when it was stopped are still shut out, for ten minutes at most."
            ),
            Said::RefusalsFileTooLarge { path } => write!(
                f,
                "⚠️ [PEERS] {path} is larger than this program ever writes it; starting with nobody refused."
            ),
            Said::RefusalsFileUnreadable { path } => write!(
                f,
                "⚠️ [PEERS] {path} is unreadable; starting with nobody refused."
            ),
            Said::RefusalsFileNotWritten { path } => write!(
                f,
                "⚠️ [PEERS] {path} could not be written. The addresses this node has shut out are let back in if it is restarted. Trying again."
            ),
        }
    }
}

/// The seeds and the nodes this node's owner named, by the names the limits
/// on an address are kept under. `owner_named` holds them as the owner wrote
/// them: "host:port", a web address, or a bare host.
pub fn never_refused_keys(seed_hosts: &[String], owner_named: &[String]) -> HashSet<String> {
    let seeds = seed_hosts.iter().map(|seed| limit_key(seed));
    let named = owner_named
        .iter()
        .map(|named| host_of_address(named))
        .filter(|host| !host.is_empty())
        .map(|host| limit_key(&host));
    seeds.chain(named).filter(|key| !key.is_empty()).collect()
}

/// Where refusals are kept: beside the list of known nodes, and named after
/// it. Nothing for a node that keeps no such list.
pub fn refusals_file(known_nodes_file: &str) -> Option<String> {
    beside(known_nodes_file, "_refused.json")
}

/// Where good records are kept over a restart.
pub fn good_records_file(known_nodes_file: &str) -> Option<String> {
    beside(known_nodes_file, "_good.json")
}

fn beside(known_nodes_file: &str, ending: &str) -> Option<String> {
    if known_nodes_file.is_empty() {
        return None;
    }
    let stem = known_nodes_file
        .strip_suffix(".json")
        .unwrap_or(known_nodes_file);
    Some(format!("{stem}{ending}"))
}

/// What came of reading the file of refusals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalsRead {
    /// How many addresses of the file are shut out once it is read, each
    /// counted once. Nought if there was no file or it could not be used.
    pub taken: usize,
    /// What the owner is told, if the file could not be used.
    pub said: Option<Said>,
}

/// Whether ten minutes have passed since `last_said`, in seconds since
/// 1970. If so, this moment is written down in its place.
fn once_in_ten_minutes(last_said: &mut i64, now: Moment) -> bool {
    let now = now.unix();
    if now.wrapping_sub(*last_said) < REFUSAL_LASTS / crate::moment::SECOND {
        return false;
    }
    *last_said = now;
    true
}

/// What a node holds against the addresses it deals with, and for them.
pub struct Standing {
    /// The points against each address.
    faults: HashMap<String, i64>,
    /// Until when each refused address is refused.
    refused: HashMap<String, Moment>,
    /// When each address last delivered a block that was placed.
    good: HashMap<String, Moment>,
    /// Whether a name is a seed's or that of a node the owner named.
    never_refused: Box<dyn Fn(&str) -> bool + Send>,
    /// When the owner was last told that such a node did what would have
    /// got another shut out, in seconds since 1970.
    said_of_a_trusted_node_at: i64,
    /// When the owner was last told that such a node reached ten points,
    /// in seconds since 1970.
    said_of_a_trusted_nodes_points_at: i64,
    /// Whether each file no longer says what its table holds.
    refusals_to_write: bool,
    good_records_to_write: bool,
}

impl Standing {
    /// Nothing held against or for anyone. `never_refused` says whether a
    /// name is a seed's or that of a node the owner named; it is asked each
    /// time, since the owner's list may change while a node runs.
    pub fn new(never_refused: impl Fn(&str) -> bool + Send + 'static) -> Self {
        Standing {
            faults: HashMap::new(),
            refused: HashMap::new(),
            good: HashMap::new(),
            never_refused: Box::new(never_refused),
            said_of_a_trusted_node_at: 0,
            said_of_a_trusted_nodes_points_at: 0,
            refusals_to_write: false,
            good_records_to_write: false,
        }
    }

    /// Whether an address, by the name its limits are kept under, is never
    /// shut out.
    pub fn is_never_refused(&self, key: &str) -> bool {
        (self.never_refused)(key)
    }

    /// Whether the file of refusals no longer says what the table holds.
    pub fn refusals_to_write(&self) -> bool {
        self.refusals_to_write
    }

    /// Whether the file of good records no longer says what the table
    /// holds.
    pub fn good_records_to_write(&self) -> bool {
        self.good_records_to_write
    }

    /// Notes that the files are to be written, or have been.
    pub fn set_to_write(&mut self, refusals: bool, good_records: bool) {
        self.refusals_to_write = refusals;
        self.good_records_to_write = good_records;
    }

    /// The points against each address.
    pub fn faults(&self) -> &HashMap<String, i64> {
        &self.faults
    }

    /// Until when each refused address is refused. A refusal that has run
    /// out stays here until the tables are next gone through.
    pub fn refusals(&self) -> &HashMap<String, Moment> {
        &self.refused
    }

    /// When each address last delivered a block that was placed.
    pub fn good_records(&self) -> &HashMap<String, Moment> {
        &self.good
    }

    /// Puts a refusal straight into the table, as it is. For a test.
    pub fn set_refused_until(&mut self, key: &str, until: Moment) {
        self.refused.insert(key.to_string(), until);
    }

    /// Puts a good record straight into the table, as it is. For a test.
    pub fn set_good_record_at(&mut self, key: &str, at: Moment) {
        self.good.insert(key.to_string(), at);
    }

    /// Puts points straight into the table. For a test.
    pub fn set_faults(&mut self, key: &str, points: i64) {
        self.faults.insert(key.to_string(), points);
    }

    /// Sets when the owner was last told of a trusted node. For a test.
    pub fn set_said_of_a_trusted_node_at(&mut self, unix_seconds: i64) {
        self.said_of_a_trusted_node_at = unix_seconds;
    }

    /// Gives an address points for something no honest node sends, and
    /// refuses it for a while when it has too many.
    pub fn note_fault(&mut self, ip: &str, points: i64, what: &str, now: Moment) -> Option<Said> {
        let key = limit_key(ip);
        if key.is_empty() || points <= 0 {
            return None;
        }
        // Go: an address that is refused goes on being counted for what it
        // sends, and its points begin again while it is shut out. That is
        // mended here: nothing is counted against an address while it is
        // refused (number 94 in `PARITY.md`).
        if self.is_refused(&key, now) {
            return None;
        }
        if !self.faults.contains_key(&key) && self.faults.len() >= FAULT_COUNTS_KEPT {
            // The table is full. Every count starts afresh, as it does every
            // ten minutes in any case.
            self.faults.clear();
        }
        let count = self.faults.entry(key.clone()).or_insert(0);
        *count = count.wrapping_add(points);
        if *count < FAULTS_BEFORE_REFUSAL {
            return None;
        }
        // It starts from nothing again when it is let back in.
        self.faults.remove(&key);
        let last = what.to_string();
        if self.is_never_refused(&key) {
            // Go: the owner is told every time such a node reaches ten
            // points, with no ten minutes between. That is mended here:
            // the sentence is said at most once in ten minutes, as the
            // sentences of `ban` and `hold_sender_to_block` are (number 94
            // in `PARITY.md`). It keeps a moment of its own, so that it
            // never silences one of those two, which are said when they
            // were said before.
            return once_in_ten_minutes(&mut self.said_of_a_trusted_nodes_points_at, now)
                .then_some(Said::TrustedNodeFaults { key, last });
        }
        self.refuse(&key, FAULT_REFUSAL_LASTS, now);
        Some(Said::RefusedForFaults { key, last })
    }

    /// Gives an address the point a malformed message costs.
    pub fn note_malformed_message(&mut self, ip: &str, now: Moment) -> Option<Said> {
        self.note_fault(ip, FAULT_MALFORMED_MESSAGE, "a malformed message", now)
    }

    /// Shuts an address out until `lasts` from now, unless it is already
    /// shut out for longer. A seed, or a node this node's owner named, is
    /// never shut out, whoever asks: every path that refuses an address
    /// ends here.
    pub fn refuse(&mut self, key: &str, lasts: Span, now: Moment) {
        if self.is_never_refused(key) {
            return;
        }
        let until = now.plus(lasts);
        if !self.refused.contains_key(key) && self.refused.len() >= REFUSALS_KEPT {
            // The table is full: the refusal that ends soonest gives way.
            let soonest = self
                .refused
                .iter()
                .min_by(|a, b| order_of(*a.1, *b.1).then_with(|| a.0.cmp(b.0)))
                .map(|(key, _)| key.clone());
            if let Some(soonest) = soonest {
                self.refused.remove(&soonest);
            }
        }
        let already = self.refused.get(key).copied().unwrap_or(Moment::NEVER);
        if until.after(already) {
            self.refused.insert(key.to_string(), until);
        }
        self.refusals_to_write = true;
    }

    /// Refuses an address for ten minutes. Whatever good record it had is
    /// gone. A seed, or a node the owner named, is kept, and the owner is
    /// told, at most once in ten minutes.
    pub fn ban(&mut self, ip: &str, reason: &str, now: Moment) -> Option<Said> {
        if ip.is_empty() {
            return None;
        }
        let key = limit_key(ip);
        if self.is_never_refused(&key) {
            return self.once_in_a_while(now).then(|| Said::TrustedNodeKept {
                key,
                what: reason.to_string(),
            });
        }
        self.refuse(&key, REFUSAL_LASTS, now);
        self.forget_good_record(&key);
        Some(Said::Refused {
            key,
            reason: reason.to_string(),
        })
    }

    /// Whether the owner may be told of a trusted node now: at most once in
    /// ten minutes. If so, the moment is written down.
    fn once_in_a_while(&mut self, now: Moment) -> bool {
        once_in_ten_minutes(&mut self.said_of_a_trusted_node_at, now)
    }

    /// Whether an address is refused at this moment.
    pub fn is_refused(&self, ip: &str, now: Moment) -> bool {
        self.refused
            .get(&limit_key(ip))
            .is_some_and(|until| now.before(*until))
    }

    /// Records that an address delivered a block this node placed on its
    /// chain. An address that is shut out at this moment earns nothing.
    pub fn note_good_block_from(&mut self, ip: &str, now: Moment) {
        let key = limit_key(ip);
        if key.is_empty() || self.is_refused(&key, now) {
            return;
        }
        if !self.good.contains_key(&key) && self.good.len() >= GOOD_RECORDS_KEPT {
            let oldest = self
                .good
                .iter()
                .min_by(|a, b| order_of(*a.1, *b.1).then_with(|| a.0.cmp(b.0)))
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.good.remove(&oldest);
            }
        }
        self.good.insert(key, now);
        self.good_records_to_write = true;
    }

    /// Whether an address delivered a block this node placed within the
    /// last day.
    pub fn has_good_record(&self, ip: &str, now: Moment) -> bool {
        self.good
            .get(&limit_key(ip))
            .is_some_and(|at| now.since(*at) < GOOD_RECORD_LASTS)
    }

    /// Takes an address's good record away.
    pub fn forget_good_record(&mut self, ip: &str) {
        if self.good.remove(&limit_key(ip)).is_some() {
            self.good_records_to_write = true;
        }
    }

    /// Forgets what no longer matters: refusals that have run out, good
    /// records older than a day, and every count of points. A node does
    /// this every ten minutes.
    pub fn prune(&mut self, now: Moment) {
        let before = self.refused.len();
        self.refused.retain(|_, until| !now.after(*until));
        if self.refused.len() != before {
            // The file of refusals is written again without them.
            self.refusals_to_write = true;
        }
        let before = self.good.len();
        self.good.retain(|_, at| now.since(*at) < GOOD_RECORD_LASTS);
        if self.good.len() != before {
            self.good_records_to_write = true;
        }
        self.faults.clear();
    }

    /// Called with what came of a block that `from` sent. A block that was
    /// placed on the chain gives its sender a good record. A block that
    /// stands on this node's newest block and breaks a rule gets its sender
    /// refused: no honest node passes such a block on. Any other outcome
    /// says nothing of the sender.
    pub fn hold_sender_to_block(
        &mut self,
        from: &str,
        height: i64,
        placed: bool,
        verdict: Verdict,
        now: Moment,
    ) -> Option<Said> {
        if from.is_empty() {
            return None;
        }
        if placed {
            self.note_good_block_from(from, now);
            return None;
        }
        if verdict != Verdict::BreaksARule {
            return None;
        }
        let key = limit_key(from);
        if self.is_never_refused(&key) {
            return self
                .once_in_a_while(now)
                .then_some(Said::TrustedNodeDisagrees { key, height });
        }
        let reason = format!(
            "sent block #{height}, which stands on this node's newest block and breaks a rule of the chain"
        );
        self.ban(from, &reason, now)
    }

    /// Called for a transfer from `from` that was not taken, with why.
    /// Most of those are nobody's fault: the transfer is already held, or
    /// spends a coin this node does not have yet. It is held against the
    /// sender only if it fails the checks that need nothing but the
    /// transfer itself, which every node makes before it passes one on.
    /// `sound_in_itself` makes those checks, and is asked only when the
    /// answer matters.
    pub fn hold_sender_to_transfer(
        &mut self,
        from: &str,
        refusal: Option<&str>,
        sound_in_itself: impl FnOnce() -> bool,
        now: Moment,
    ) -> Option<Said> {
        match refusal {
            None | Some("already known") => return None,
            Some(_) if from.is_empty() => return None,
            Some(_) => {}
        }
        if sound_in_itself() {
            return None;
        }
        self.note_fault(
            from,
            FAULT_BAD_TRANSFER,
            "a transfer that is not sound in itself",
            now,
        )
    }

    // -----------------------------------------------------------------
    // Refusals and good records kept over a restart
    // -----------------------------------------------------------------

    /// Takes the refusals out of the text of the file, and reports how many
    /// addresses of the file are shut out once it is read, or nothing if
    /// the text is not a list of refusals. The file is this node's own, but
    /// it is read as carefully as anything else: only names that are
    /// addresses, and no refusal longer than the longest this program
    /// gives. A clock that was wrong when the file was written, or a file
    /// somebody altered, cannot shut an address out for good.
    pub fn take_refusals(&mut self, text: &[u8], now: Moment) -> Option<usize> {
        let stored = json::read_text_and_number_records(text, "address", "until").ok()?;
        let longest = now.plus(REFUSAL_LASTS);
        // How many entries were taken, and the addresses they shut out.
        let mut taken = 0;
        let mut shut_out: HashSet<String> = HashSet::new();
        // True when the table does not say what the file says: an entry
        // was passed over, or cut down to ten minutes. The file is then
        // written again.
        let mut altered = false;
        for (address, until) in stored {
            if taken >= REFUSALS_KEPT {
                altered = true;
                break;
            }
            // A seed, or a node the owner named, is not shut out from the
            // file either: the list of seeds may have changed since it was
            // written.
            if !looks_like_limit_key(&address) || self.is_never_refused(&address) {
                altered = true;
                continue;
            }
            // Go: `0.0.0.0`, `127.0.0.1` and `::/64` are names the limits
            // keep, so the file can refuse them. That is mended here: such
            // an entry is passed over, since a node must never shut out
            // itself or "no address" (number 41 in `PARITY.md`).
            if NEVER_REFUSED_FROM_THE_FILE.contains(&address.as_str()) {
                altered = true;
                continue;
            }
            let mut until = Moment::from_unix(until);
            if !until.after(now) {
                altered = true;
                continue;
            }
            if until.after(longest) {
                until = longest;
                altered = true;
            }
            let already = self.refused.get(&address).copied().unwrap_or(Moment::NEVER);
            if until.after(already) {
                self.refused.insert(address.clone(), until);
            }
            shut_out.insert(address);
            taken += 1;
        }
        if altered {
            self.refusals_to_write = true;
        }
        // Go: `loadRefusedPeers` reports how many entries it accepted, also
        // a second entry for the same address, so the owner can be told of
        // more addresses than are shut out. That is mended here: what is
        // reported is how many addresses of the file are shut out now that
        // it is read, each counted once (number 36 in `PARITY.md`).
        Some(shut_out.len())
    }

    /// Reads the file of refusals into the table.
    pub fn load_refusals(&mut self, path: &str, now: Moment) -> RefusalsRead {
        let nothing = |said| RefusalsRead { taken: 0, said };
        let Ok(size) = std::fs::metadata(path).map(|file| file.len()) else {
            return nothing(None);
        };
        if size > STANDING_FILE_LIMIT {
            return nothing(Some(Said::RefusalsFileTooLarge {
                path: path.to_string(),
            }));
        }
        let Ok(text) = std::fs::read(path) else {
            return nothing(None);
        };
        match self.take_refusals(&text, now) {
            Some(taken) => RefusalsRead { taken, said: None },
            None => nothing(Some(Said::RefusalsFileUnreadable {
                path: path.to_string(),
            })),
        }
    }

    /// The refusals still running, as the file holds them.
    pub fn refusals_text(&self, now: Moment) -> String {
        let mut stored: Vec<(&str, i64)> = self
            .refused
            .iter()
            .filter(|(_, until)| until.after(now))
            .map(|(key, until)| (key.as_str(), until.unix()))
            .collect();
        stored.sort();
        records_text(&stored, "until")
    }

    /// Writes the refusals still running to the file, and reports whether
    /// it could.
    pub fn save_refusals(&self, path: &str, now: Moment) -> bool {
        write_whole(path, &self.refusals_text(now))
    }

    /// Takes the good records out of the text of the file, and reports how
    /// many it took. Read as carefully as the file of refusals: only names
    /// that are addresses, none dated ahead of the clock, none older than a
    /// good record lasts, and none for an address that is shut out.
    pub fn take_good_records(&mut self, text: &[u8], now: Moment) -> usize {
        let Ok(stored) = json::read_text_and_number_records(text, "address", "at") else {
            return 0;
        };
        let mut taken = 0;
        for (address, at) in stored {
            if taken >= GOOD_RECORDS_KEPT {
                break;
            }
            if !looks_like_limit_key(&address) || self.is_refused(&address, now) {
                continue;
            }
            let mut at = Moment::from_unix(at);
            if at.after(now) {
                at = now;
            }
            if now.since(at) >= GOOD_RECORD_LASTS {
                continue;
            }
            let already = self.good.get(&address).copied().unwrap_or(Moment::NEVER);
            if at.after(already) {
                self.good.insert(address, at);
            }
            taken += 1;
        }
        taken
    }

    /// Reads the file of good records into the table and reports how many
    /// it took. A node reads it after the file of refusals, so that an
    /// address that is shut out is given none.
    pub fn load_good_records(&mut self, path: &str, now: Moment) -> usize {
        let small_enough =
            std::fs::metadata(path).is_ok_and(|file| file.len() <= STANDING_FILE_LIMIT);
        if !small_enough {
            return 0;
        }
        match std::fs::read(path) {
            Ok(text) => self.take_good_records(&text, now),
            Err(_) => 0,
        }
    }

    /// The good records still running, as the file holds them.
    pub fn good_records_text(&self, now: Moment) -> String {
        let mut stored: Vec<(&str, i64)> = self
            .good
            .iter()
            .filter(|(_, at)| now.since(**at) < GOOD_RECORD_LASTS)
            .map(|(key, at)| (key.as_str(), at.unix()))
            .collect();
        stored.sort();
        records_text(&stored, "at")
    }

    /// Writes the good records still running to the file, and reports
    /// whether it could.
    pub fn save_good_records(&self, path: &str, now: Moment) -> bool {
        write_whole(path, &self.good_records_text(now))
    }
}

/// Which of two moments comes first.
fn order_of(a: Moment, b: Moment) -> std::cmp::Ordering {
    if a.before(b) {
        std::cmp::Ordering::Less
    } else if a.after(b) {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Equal
    }
}

/// A list of records, each an address and a moment, written as the Go
/// program writes one: two spaces for each step in, and `[]` for none.
pub(crate) fn records_text(records: &[(&str, i64)], moment_name: &str) -> String {
    if records.is_empty() {
        return "[]".to_string();
    }
    let entries: Vec<String> = records
        .iter()
        .map(|(address, moment)| {
            format!(
                "  {{\n    \"address\": {},\n    \"{moment_name}\": {moment}\n  }}",
                json::quoted(address)
            )
        })
        .collect();
    format!("[\n{}\n]", entries.join(",\n"))
}

/// Writes a file beside itself first and then puts it in place, so that a
/// crash never leaves half a file. Reports whether it could.
pub fn write_whole(path: &str, text: &str) -> bool {
    let temporary = format!("{path}.tmp");
    if std::fs::write(&temporary, text).is_err() {
        return false;
    }
    if std::fs::rename(&temporary, Path::new(path)).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return false;
    }
    true
}
