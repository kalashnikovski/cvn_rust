//! Whom a node catches up from, and how it asks.
//!
//! A node compares its chain with another node's and, if the other chain
//! proves more work, follows it. What another node says about itself is a
//! claim, not a fact. So a source that claimed a better chain and did not
//! deliver one is set aside for a while; the sources are asked in the order
//! of how far they are trusted; and the point where two chains part is
//! found with a handful of small requests.
//!
//! This is the part of the Go program's `sync_pass.go` that decides whom to
//! ask and puts the questions. The pass itself, which changes the chain, is
//! not here: it needs the chain a node holds. None of this is a rule of
//! the chain. The tables are handed the moment; the requests go over the
//! network in real time.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::chain::peer_chain_is_better;
use cvn_core::hash::lowercase_as_go;
use cvn_core::json::{read_number_and_text, read_text_field};
use cvn_core::wire::{Block, decode_block_batch_from_peer};
use num_bigint::BigUint;

use crate::asks::{
    Asks, SYNC_BATCH_MAX_BLOCKS, SYNC_BATCH_TIMEOUT, is_wire_source, wire_source_host, work_figure,
};
use crate::hosts::{host_of_address, split_host_port};
use crate::known::sync_url;
use crate::room::address_key;
use crate::talk::trimmed;

/// How long one pass may take.
pub const SYNC_PASS_LIMIT: Duration = Duration::from_secs(5 * 60);
/// How long a source is set aside after a pass in which it did not deliver
/// the better chain it claimed.
pub const SYNC_SOURCE_COOLDOWN: Duration = Duration::from_secs(10 * 60);
/// How long a small request may take.
pub const SYNC_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// How long the question "how high is your chain" may take.
pub const CHAIN_STATUS_TIMEOUT: Duration = Duration::from_secs(2);
/// The most a node reads of one answer full of blocks.
pub const SYNC_REPLY_LIMIT_BYTES: u64 = 24 << 20;
/// The size, by the rules' measure, at which an answer full of blocks stops
/// growing.
pub const SYNC_BATCH_MAX_BYTES: usize = 4 << 20;
/// The most that is read of an answer about a chain's height and work.
pub const CHAIN_STATUS_LIMIT_BYTES: u64 = 2 << 20;
/// The most that is read of an answer about one block's identifier.
pub const BLOCK_HASH_LIMIT_BYTES: u64 = 4096;
/// How often one pass compares chains with its source before it gives up
/// for now.
pub const CHAIN_COMPARISONS_PER_PASS: usize = 3;
/// How many sources are remembered for having delivered, and for how long.
pub const SYNC_DELIVERED_KEPT: usize = 8;
pub const SYNC_DELIVERED_FOR: Duration = Duration::from_secs(24 * 3600);
/// How many nodes that have merely connected are asked in one pass.
pub const STRANGERS_ASKED_PER_PASS: usize = 16;
/// How lately a node must have been heard from to be asked.
pub const HEARD_LATELY: Duration = Duration::from_secs(30);
/// How many passes the download at the start gives to nodes other than the
/// seeds, and how many it makes in all.
pub const INITIAL_DOWNLOAD_OTHER_PASSES: usize = 3;
pub const INITIAL_DOWNLOAD_MAX_PASSES: usize = 500;
/// The least time, in seconds, between passes started by a block that came
/// and could not be placed.
pub const SYNC_PASS_FROM_BLOCK_EVERY: i64 = 30;
/// The least time between passes started for a block that was dropped
/// while a pass ran.
pub const MISSED_BLOCK_PASS_EVERY: Duration = Duration::from_secs(3);
/// How often a node tries to settle its first download.
pub const DOWNLOAD_SETTLE_EVERY: Duration = Duration::from_secs(120);

/// What a block's identifier is said to be when a node has no block at the
/// height.
pub const NO_BLOCK_THERE: &str = "none";

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// Sources set aside, excused, and remembered for delivering
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Tables {
    /// A source -> the moment until which it is not asked.
    set_aside: HashMap<String, Instant>,
    /// A source -> when it was let off for sending no blocks.
    excused: HashMap<String, Instant>,
    /// A source -> when it last delivered a better chain.
    delivered: HashMap<String, Instant>,
}

/// What a node remembers of the nodes it has caught up from.
#[derive(Default)]
pub struct Sources {
    tables: Mutex<Tables>,
}

/// What a probe of one node found: its height, its work if it says, and
/// how long it took to answer. A height of nought and no work mean that it
/// did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    pub height: i64,
    pub work: Option<BigUint>,
    pub answered_in: Duration,
}

/// What the choosing of a source's tiers is made from. The functions say
/// what the rest of the node knows.
pub struct Around<'a> {
    /// The nodes the owner named with `--connect`.
    pub operator: &'a [String],
    /// The seeds' download addresses, and then the network's further ones.
    pub seed_urls: &'a [String],
    /// The network's port for downloads.
    pub sync_port: u16,
    /// The nodes heard from, each with when.
    pub heard: &'a [(String, Instant)],
    /// The nodes that can be asked down an open connection, in the order of
    /// whose turn it is.
    pub wire_sources: &'a [String],
    /// Whether a download address is left out on this machine: it is this
    /// node itself.
    pub skip_on_this_machine: &'a dyn Fn(&str) -> bool,
    /// The download addresses of the nodes remembered from earlier runs,
    /// without the hosts already listed.
    pub known_gateways: &'a dyn Fn(&[String]) -> Vec<String>,
    /// Whether a node answered a call from this one lately.
    pub has_answered: &'a dyn Fn(&str) -> bool,
    /// Whether this node may call an address.
    pub may_call: &'a dyn Fn(&str) -> bool,
    /// Whether a host is shut out for what it sent.
    pub is_refused: &'a dyn Fn(&str) -> bool,
}

impl Sources {
    pub fn new() -> Self {
        Sources::default()
    }

    /// Stops a source being chosen for [`SYNC_SOURCE_COOLDOWN`], and gives
    /// what the owner is told.
    pub fn set_aside(&self, source: &str, reason: &str, now: Instant) -> String {
        locked(&self.tables)
            .set_aside
            .insert(source.to_string(), now + SYNC_SOURCE_COOLDOWN);
        let pause: String = [0x23f8, 0xfe0f]
            .into_iter()
            .filter_map(char::from_u32)
            .collect();
        format!(
            "{pause} [SYNC] {source} {reason}. Not asking it again for {} minutes.",
            SYNC_SOURCE_COOLDOWN.as_secs() / 60
        )
    }

    /// Forgets the sources whose time set aside is over. A node does this
    /// every ten minutes, so that the table does not grow for as long as
    /// it runs (Go: the last part of `pruneNetworkTables`).
    pub fn forget_what_ran_out(&self, now: Instant) {
        locked(&self.tables)
            .set_aside
            .retain(|_, until| now <= *until);
    }

    /// How many sources are set aside, those whose time is over and that
    /// nobody has asked about since included.
    pub fn set_aside_kept(&self) -> usize {
        locked(&self.tables).set_aside.len()
    }

    /// Whether a source is set aside at this moment.
    pub fn is_set_aside(&self, source: &str, now: Instant) -> bool {
        let mut tables = locked(&self.tables);
        match tables.set_aside.get(source) {
            None => false,
            Some(until) if now > *until => {
                tables.set_aside.remove(source);
                false
            }
            Some(_) => true,
        }
    }

    /// Whether a source that sent no blocks may be let off this time. It
    /// may once; if it does the same again within the cooldown without
    /// having delivered in between, it may not.
    pub fn excuse_once(&self, source: &str, now: Instant) -> bool {
        let mut tables = locked(&self.tables);
        tables
            .excused
            .retain(|_, at| now.saturating_duration_since(*at) <= SYNC_SOURCE_COOLDOWN);
        if tables.excused.contains_key(source) {
            return false;
        }
        tables.excused.insert(source.to_string(), now);
        true
    }

    /// A source delivered the better chain it claimed.
    pub fn note_delivered(&self, source: &str, now: Instant) {
        let mut tables = locked(&self.tables);
        tables.delivered.insert(source.to_string(), now);
        tables.excused.remove(source);
    }

    /// Drops a source from those remembered for delivering.
    pub fn forget_delivery(&self, source: &str) {
        locked(&self.tables).delivered.remove(source);
    }

    /// Every source remembered for delivering, as the table stands, in the
    /// order of their names.
    pub fn remembered_for_delivering(&self) -> Vec<String> {
        let mut sources: Vec<String> = locked(&self.tables).delivered.keys().cloned().collect();
        sources.sort();
        sources
    }

    /// Every source that was let off for sending no blocks, as the table
    /// stands, in the order of their names.
    pub fn excused(&self) -> Vec<String> {
        let mut sources: Vec<String> = locked(&self.tables).excused.keys().cloned().collect();
        sources.sort();
        sources
    }

    /// The sources remembered for having delivered, after dropping those
    /// remembered too long and those there is no room for. The seeds are
    /// left out: they are asked first in any case.
    ///
    /// (The Go program gives them in whatever order its table does, and
    /// between two of the same moment drops whichever its table gives
    /// first. Here they come in the order of their names, and the one whose
    /// name comes first is dropped.)
    pub fn proven(&self, seeds: &[String], now: Instant) -> Vec<String> {
        let mut tables = locked(&self.tables);
        for seed in seeds {
            tables.delivered.remove(seed);
        }
        tables
            .delivered
            .retain(|_, at| now.saturating_duration_since(*at) <= SYNC_DELIVERED_FOR);
        while tables.delivered.len() > SYNC_DELIVERED_KEPT {
            let oldest = tables
                .delivered
                .iter()
                .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
                .map(|(source, _)| source.clone());
            match oldest {
                Some(source) => tables.delivered.remove(&source),
                None => break,
            };
        }
        let mut proven: Vec<String> = tables.delivered.keys().cloned().collect();
        proven.sort();
        proven
    }

    /// The nodes a pass may catch up from, most trusted first: the seeds
    /// and the nodes the owner named; then the nodes that have delivered
    /// before and the nodes remembered from earlier runs; then the nodes
    /// that have merely connected, those that answered a call first and
    /// sixteen at most; and then each node that can be asked down an open
    /// connection, by itself.
    ///
    /// A node from a later tier is asked only when no node of an earlier
    /// one claims a better chain.
    pub fn tiers(&self, around: &Around<'_>, now: Instant) -> Vec<Vec<String>> {
        let mut seeds: Vec<String> = around.operator.to_vec();
        let at_sync_port = format!(":{}", around.sync_port);
        for endpoint in around.seed_urls {
            if (around.skip_on_this_machine)(endpoint) && endpoint.ends_with(&at_sync_port) {
                continue;
            }
            seeds.push(endpoint.clone());
        }
        let mut proven = self.proven(&seeds, now);
        proven.extend((around.known_gateways)(&seeds));

        let (mut strangers, mut unproven) = (Vec::new(), Vec::new());
        for (address, last_seen) in around.heard {
            if now.saturating_duration_since(*last_seen) > HEARD_LATELY {
                continue;
            }
            let Some((host, _)) = split_host_port(address) else {
                continue;
            };
            if (around.has_answered)(address) {
                strangers.push(sync_url(host, around.sync_port));
            } else {
                unproven.push(sync_url(host, around.sync_port));
            }
        }
        strangers.extend(unproven);
        strangers.truncate(STRANGERS_ASKED_PER_PASS);

        // A private node downloads from the seeds and the nodes its owner
        // named. Nor does any node download from one that is shut out.
        let kept = |sources: Vec<String>| -> Vec<String> {
            sources
                .into_iter()
                .filter(|source| {
                    let host = host_of_address(source);
                    host.is_empty() || !(around.is_refused)(&host)
                })
                .filter(|source| (around.may_call)(source))
                .collect()
        };
        let mut tiers = vec![seeds, kept(proven), kept(strangers)];
        // The nodes of the fourth kind are not called at all: each is asked
        // down a connection that is open already, and stands by itself.
        for source in around.wire_sources {
            if (around.is_refused)(wire_source_host(source)) {
                continue;
            }
            tiers.push(vec![source.clone()]);
        }
        tiers
    }

    /// Picks the node to catch up from: in the first tier where any node
    /// claims a chain better than this one, the one claiming the most work.
    /// Among those that claim the very same work, the one that answered
    /// soonest. Sources that are set aside are passed over, and one that
    /// does not answer is forgotten as one that delivered.
    ///
    /// It gives the source and the height it claims, or an empty name and
    /// this node's own height.
    pub fn choose(
        &self,
        tiers: &[Vec<String>],
        our_height: i64,
        our_work: u128,
        now: Instant,
        probe: impl FnMut(&str) -> Probed,
    ) -> (String, i64) {
        self.choose_as_time_passes(tiers, our_height, our_work, || now, probe)
    }

    /// [`Sources::choose`] with the moment asked for afresh at each node,
    /// as the Go program looks at its clock at each. Asking nodes that are
    /// not there takes seconds apiece, and a source whose ten minutes run
    /// out meanwhile is asked in this very pass.
    pub fn choose_as_time_passes(
        &self,
        tiers: &[Vec<String>],
        our_height: i64,
        our_work: u128,
        mut now: impl FnMut() -> Instant,
        mut probe: impl FnMut(&str) -> Probed,
    ) -> (String, i64) {
        let mut asked: HashSet<&str> = HashSet::new();
        for tier in tiers {
            let mut source = String::new();
            let mut best: Option<Probed> = None;
            let mut claimed = our_height;
            for gateway in tier {
                if asked.contains(gateway.as_str()) || self.is_set_aside(gateway, now()) {
                    continue;
                }
                asked.insert(gateway);
                let found = probe(gateway);
                if found.height <= 0 && found.work.is_none() {
                    self.forget_delivery(gateway);
                }
                if !peer_chain_is_better(found.height, found.work.as_ref(), our_height, our_work) {
                    continue;
                }
                let best_work = best.as_ref().and_then(|best| best.work.as_ref());
                let mut better = source.is_empty();
                match &found.work {
                    Some(work) => {
                        better = better || best_work.is_none_or(|most| work > most);
                        if !better
                            && best_work == Some(work)
                            && best
                                .as_ref()
                                .is_some_and(|best| found.answered_in < best.answered_in)
                        {
                            better = true;
                        }
                    }
                    None => better = better || (best_work.is_none() && found.height > claimed),
                }
                if better {
                    source = gateway.clone();
                    claimed = found.height;
                    best = Some(found);
                }
            }
            if !source.is_empty() {
                return (source, claimed);
            }
        }
        (String::new(), our_height)
    }
}

// ---------------------------------------------------------------------------
// Where two chains part
// ---------------------------------------------------------------------------

/// The highest height from `lowest` to `highest` at which the source's
/// block is this node's own. The chains agree up to the point where they
/// part and differ after it, so the point is found by halving the range.
///
/// It gives -1 if they differ already at `lowest`, and nothing if the
/// source failed to answer along the way: then nothing has been learned.
/// A height the source does not answer for is asked a second time.
pub fn find_common_ancestor(
    lowest: i64,
    highest: i64,
    local_hash: impl Fn(i64) -> String,
    mut remote_hash: impl FnMut(i64) -> Option<String>,
) -> Option<i64> {
    // Whether the two agree at a height, or nothing if the source is
    // silent.
    let mut agree = |height: i64| -> Option<bool> {
        let local = local_hash(height);
        let remote = match remote_hash(height) {
            Some(remote) => remote,
            // A second try before giving up: one lost request should not
            // end a pass.
            None => remote_hash(height)?,
        };
        Some(!local.is_empty() && local == remote)
    };
    if !agree(lowest)? {
        return Some(-1);
    }
    if agree(highest)? {
        return Some(highest);
    }
    // Agrees at `low`, differs at `high`.
    let (mut low, mut high) = (lowest, highest);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if agree(middle)? {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(low)
}

// ---------------------------------------------------------------------------
// Blocks taken on one node's word
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct DownloadState {
    /// Heights above this are not counted against the limit on replacing
    /// blocks...
    from: i64,
    /// ...up to and including this one, once settled.
    to: i64,
    /// Not yet settled: every height above `from` is uncounted.
    open: bool,
    /// With the download still open, a pass took blocks of this node's own
    /// off to follow another chain.
    replaced: bool,
}

/// The blocks a node downloaded when it started, which are not counted
/// against the limit on replacing blocks until a node that is not a seed
/// has shown that it holds the same chain.
#[derive(Default)]
pub struct Download {
    state: Mutex<DownloadState>,
}

impl Download {
    pub fn new() -> Self {
        Download::default()
    }

    /// Puts the bookkeeping in a given state.
    pub fn set(&self, from: i64, to: i64, open: bool) {
        *locked(&self.state) = DownloadState {
            from,
            to,
            open,
            replaced: false,
        };
    }

    /// Whether the download is still unsettled, the height it began from,
    /// and whether blocks were replaced meanwhile.
    pub fn standing(&self) -> (bool, i64, bool) {
        let state = locked(&self.state);
        (state.open, state.from, state.replaced)
    }

    /// The heights between which blocks are not counted: above the first,
    /// and up to and including the second once the download is settled.
    pub fn bounds(&self) -> (i64, i64) {
        let state = locked(&self.state);
        (state.from, state.to)
    }

    /// Called when the program starts catching up, with the height it has.
    /// `stored` is what an earlier run left in the chain file, if that run
    /// ended before its download was settled: the height that run started
    /// from still stands, when it is lower. It gives the height to keep in
    /// the file.
    pub fn begin(&self, height: i64, stored: Option<i64>) -> i64 {
        let from = match stored {
            Some(stored) if stored >= 0 && stored < height => stored,
            _ => height,
        };
        self.set(from, from, true);
        from
    }

    /// Ends the exemption for blocks received from now on, the node's
    /// newest block being at `tip`. It says whether the download was open.
    pub fn settle(&self, tip: i64) -> bool {
        let mut state = locked(&self.state);
        let was_open = state.open;
        state.to = tip;
        state.open = false;
        was_open
    }

    /// Records that a pass took blocks of this node's own off while its
    /// download was not settled.
    pub fn note_replaced_blocks(&self) {
        let mut state = locked(&self.state);
        if state.open {
            state.replaced = true;
        }
    }

    /// How many of this node's blocks above `ancestor` count against the
    /// limit on replacing blocks when its newest block is at `tip`.
    pub fn counted_reorg_depth(&self, tip: i64, ancestor: i64) -> i64 {
        let state = *locked(&self.state);
        let to = if state.open { tip } else { state.to };
        let mut depth = tip - ancestor;
        let low = ancestor.max(state.from);
        let high = tip.min(to);
        if high > low {
            depth -= high - low;
        }
        depth
    }

    /// The lowest height at which this node's chain may part from another's
    /// and still be replaced: the furthest back a pass needs to look.
    /// `reorg_limit` is the network's limit; nought or less means none.
    pub fn lowest_replaceable_ancestor(&self, tip: i64, reorg_limit: i64) -> i64 {
        if reorg_limit <= 0 {
            return 0;
        }
        // The counted depth only grows as the ancestor moves down, so the
        // lowest allowed height is found by halving the range.
        let (mut low, mut high) = (0i64, tip);
        while low < high {
            let middle = low + (high - low) / 2;
            if self.counted_reorg_depth(tip, middle) <= reorg_limit {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }
}

/// The height an unsettled download is asked about: a little below the
/// newest block, so that a block still on its way round the network does
/// not look like a disagreement.
pub fn height_to_settle_on(tip: i64, from: i64) -> i64 {
    let height = tip - 2;
    if height <= from { tip } else { height }
}

/// What an earlier run left in the chain file as the height its download
/// began from.
pub fn stored_download_height(text: &[u8]) -> Option<i64> {
    std::str::from_utf8(text).ok()?.parse::<i64>().ok()
}

/// Counts the seeds, each machine once, that hold a given block at a given
/// height. It stops at two, which is all that is asked of it.
pub fn seeds_that_hold(
    seed_urls: &[String],
    height: i64,
    hash: &str,
    skip_on_this_machine: impl Fn(&str) -> bool,
    mut fetch_hash: impl FnMut(&str, i64) -> Option<String>,
) -> usize {
    let mut agreed: HashSet<String> = HashSet::new();
    for seed in seed_urls {
        // One machine, one count, however its address is written: the name
        // a limit is kept under, in small letters.
        let host = lowercase_as_go(&address_key(&host_of_address(seed)));
        if host.is_empty() || agreed.contains(&host) || skip_on_this_machine(seed) {
            continue;
        }
        if fetch_hash(seed, height).is_some_and(|theirs| theirs == hash) {
            agreed.insert(host);
            if agreed.len() >= 2 {
                break;
            }
        }
    }
    agreed.len()
}

// ---------------------------------------------------------------------------
// When a pass is started
// ---------------------------------------------------------------------------

/// What follows a block that was dropped while a pass ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterMiss {
    /// Nothing was missed, a pass is running, or one is already waiting.
    Nothing,
    /// The last such pass was a moment ago: wait so long, then ask again.
    Wait(Duration),
    /// Start a pass now.
    Start,
}

/// When a pass may be started, so that neither a block that fits nowhere
/// nor a stream of blocks can start passes without limit.
#[derive(Default)]
pub struct PassRequests {
    /// When a pass was last started for a block, in seconds.
    last_from_block: AtomicI64,
    /// A block was dropped since the last pass began.
    missed: AtomicBool,
    /// When a pass was last started for a dropped block, in nanoseconds.
    last_after_miss: AtomicI64,
    /// A pass for a dropped block is waiting out the spacing.
    waiting: AtomicBool,
    /// A pass is in progress.
    running: AtomicBool,
}

impl PassRequests {
    pub fn new() -> Self {
        PassRequests::default()
    }

    /// A pass begins, unless one is running. It says whether it began.
    pub fn begin_pass(&self) -> bool {
        self.running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// The pass that began has ended.
    pub fn end_pass(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// A block was dropped, or a pass ended in a way that another should
    /// follow.
    pub fn note_missed(&self) {
        self.missed.store(true, Ordering::SeqCst);
    }

    pub fn has_missed(&self) -> bool {
        self.missed.load(Ordering::SeqCst)
    }

    /// A block arrived that does not fit on this node's chain, at this
    /// second. It says whether to start a pass. Not if one was started
    /// this way within thirty seconds; and if one is running, the block is
    /// noted as missed and the pass that follows fetches it.
    pub fn request_for_block(&self, now_unix: i64) -> bool {
        let last = self.last_from_block.load(Ordering::SeqCst);
        if now_unix - last < SYNC_PASS_FROM_BLOCK_EVERY
            || self
                .last_from_block
                .compare_exchange(last, now_unix, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return false;
        }
        if self.is_running() {
            self.note_missed();
            return false;
        }
        true
    }

    /// Called when a pass ends, and when a wait it asked for is over. The
    /// moment is in nanoseconds since 1970. The note that a block was
    /// dropped is cleared only when the pass for it starts.
    pub fn after_missed_block(&self, now_nanos: i64) -> AfterMiss {
        if !self.has_missed() || self.is_running() {
            return AfterMiss::Nothing;
        }
        let last = self.last_after_miss.load(Ordering::SeqCst);
        let every = MISSED_BLOCK_PASS_EVERY.as_nanos() as i64;
        let wait = last.wrapping_add(every).wrapping_sub(now_nanos);
        if wait > 0 {
            return match self.waiting.compare_exchange(
                false,
                true,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => AfterMiss::Wait(Duration::from_nanos(wait as u64)),
                Err(_) => AfterMiss::Nothing,
            };
        }
        if self
            .last_after_miss
            .compare_exchange(last, now_nanos, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
            || self
                .missed
                .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return AfterMiss::Nothing;
        }
        AfterMiss::Start
    }

    /// The wait [`AfterMiss::Wait`] asked for is over.
    pub fn waited(&self) {
        self.waiting.store(false, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------
// The nodes an owner names, and the blocks a node sends
// ---------------------------------------------------------------------------

/// Turns what was given with `--connect` into the nodes to ask: one host or
/// several, separated by commas. A host given without a port is asked on
/// the network's download port.
pub fn operator_sources_from(list: &str, sync_port: u16) -> Vec<String> {
    let mut sources = Vec::new();
    for host in list.split(',') {
        let host = std::str::from_utf8(trimmed(host.as_bytes())).unwrap_or(host);
        let host = host.strip_prefix("http://").unwrap_or(host);
        let host = host.strip_suffix('/').unwrap_or(host);
        if host.is_empty() || host.contains([' ', '/', '@']) {
            continue;
        }
        if split_host_port(host).is_none() {
            sources.push(sync_url(host, sync_port));
        } else {
            sources.push(format!("http://{host}"));
        }
    }
    sources
}

/// The blocks a node sends in answer to a request for those from `start`:
/// up to 512, stopping early once they add up to `max_bytes` by the rules'
/// measure. It always holds at least one if there is one.
pub fn blocks_for_batch(
    start: i64,
    tip_height: i64,
    max_bytes: usize,
    block_at: impl Fn(i64) -> Option<Block>,
    size_of: impl Fn(&Block) -> usize,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut size = 0usize;
    let mut height = start;
    while height <= tip_height && blocks.len() < SYNC_BATCH_MAX_BLOCKS {
        let Some(block) = block_at(height).filter(|block| !block.hash.is_empty()) else {
            break;
        };
        size = size.saturating_add(size_of(&block));
        blocks.push(block);
        if size >= max_bytes {
            break;
        }
        let Some(next) = height.checked_add(1) else {
            break;
        };
        height = next;
    }
    blocks
}

// ---------------------------------------------------------------------------
// Asking another node
// ---------------------------------------------------------------------------

/// The first record of an answer, as the Go program's reader of a stream
/// takes one: blank space is passed over, and what follows the record is
/// not looked at. An answer that is the word `null` is a record with
/// nothing in it. Anything else that is not a record, and a record that is
/// not finished, give nothing.
fn first_record(data: &[u8]) -> Option<&[u8]> {
    let start = data
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))?;
    let data = &data[start..];
    if data.starts_with(b"null") {
        return Some(&data[..4]);
    }
    if data.first() != Some(&b'{') {
        return None;
    }
    let (mut depth, mut in_text, mut escaped) = (0usize, false, false);
    for (at, byte) in data.iter().enumerate() {
        if in_text {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_text = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_text = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(&data[..=at]);
                }
            }
            _ => {}
        }
    }
    None
}

/// How much of an answer is wanted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// All of it, to the end.
    Whole,
    /// Its first record, and no more once that has come.
    FirstRecord,
}

/// What came back from one request: the status, as much of the body as is
/// read, and whether the body was read without a fault. Nothing if the node
/// could not be reached or did not answer in time.
///
/// Nothing is read of an answer that is not "done", as in the Go program.
/// An answer that sends the node elsewhere is not followed: it comes back
/// as the answer it is. And the machine's settings for a web proxy are not
/// used.
fn get(url: &str, within: Duration, at_most: u64, wanted: Wanted) -> Option<(u16, Vec<u8>, bool)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(within))
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .proxy(None)
        .build()
        .into();
    let mut response = agent.get(url).call().ok()?;
    let status = response.status().as_u16();
    if status != 200 {
        return Some((status, Vec::new(), true));
    }
    let mut reader = response.body_mut().as_reader().take(at_most);
    let mut body = Vec::new();
    if wanted == Wanted::Whole {
        let whole = reader.read_to_end(&mut body).is_ok();
        return Some((status, body, whole));
    }
    // The Go program's reader stops at the brace that closes the first
    // record, and waits for nothing after it.
    let mut piece = [0u8; 4096];
    loop {
        match reader.read(&mut piece) {
            Ok(0) => return Some((status, body, true)),
            Ok(count) => {
                body.extend_from_slice(&piece[..count]);
                if first_record(&body).is_some_and(|record| record.starts_with(b"{")) {
                    return Some((status, body, true));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Some((status, body, false)),
        }
    }
}

/// A source's address without one stroke at its end.
fn base_of(source: &str) -> &str {
    source.strip_suffix('/').unwrap_or(source)
}

/// Puts the questions of a pass to another node: over HTTP to one that can
/// be called, and down its own connection to one that cannot.
pub struct Asker<'a> {
    pub asks: &'a Asks,
}

impl Asker<'_> {
    /// Downloads blocks from `start` on. It says too whether the source
    /// answered at all, so that "no blocks from there on" can be told from
    /// "no answer".
    pub fn block_batch(&self, source: &str, start: i64) -> (Vec<Block>, bool) {
        if is_wire_source(source) {
            return match self.asks.wire_block_batch(source, start) {
                Some(batch) => (batch, true),
                None => (Vec::new(), false),
            };
        }
        let url = format!("{}/blocks/batch?start={start}", base_of(source));
        let Some((200, body, true)) = get(
            &url,
            SYNC_BATCH_TIMEOUT,
            SYNC_REPLY_LIMIT_BYTES + 1,
            Wanted::Whole,
        ) else {
            return (Vec::new(), false);
        };
        if body.len() as u64 > SYNC_REPLY_LIMIT_BYTES {
            return (Vec::new(), false);
        }
        let Ok(mut batch) = decode_block_batch_from_peer(&body) else {
            return (Vec::new(), false);
        };
        // A node sends at most 512 blocks in one answer. One that sends
        // more is not taken at its word: the rest is asked for in its turn.
        batch.truncate(SYNC_BATCH_MAX_BLOCKS);
        (batch, true)
    }

    /// Asks a source for the identifier of its block at a height. A node
    /// that predates the small request for this is asked for the block
    /// itself. `"none"` is a real answer: it has no block there.
    pub fn block_hash(&self, source: &str, height: i64) -> Option<String> {
        if is_wire_source(source) {
            return self.asks.wire_block_hash(source, height);
        }
        let url = format!("{}/blockhash?height={height}", base_of(source));
        // Go: `fetchBlockHash` asks the older way whenever the small
        // request was not answered "done" or with another status than "not
        // found": so also when no answer came at all, which costs four
        // seconds and then thirty at every height asked. Its own comment
        // says the older way is for a node that answers "not found". Here
        // a source that gave no answer at all is not asked the older way
        // (number 62 in `PARITY.md`).
        let (status, body, _) = get(
            &url,
            SYNC_PROBE_TIMEOUT,
            BLOCK_HASH_LIMIT_BYTES,
            Wanted::FirstRecord,
        )?;
        if status == 200 {
            return first_record(&body)
                .and_then(|record| read_text_field(record, "hash").ok())
                .filter(|hash| !hash.is_empty());
        }
        if status != 404 {
            return None;
        }
        // 404: either it has no block there, or it is an older node
        // without this request. It is asked the older way.
        let (batch, delivered) = self.block_batch(source, height);
        if !delivered {
            return None;
        }
        match batch.into_iter().find(|block| block.height == height) {
            Some(block) => Some(block.hash),
            // It answered, and has no block at that height.
            None => Some(NO_BLOCK_THERE.to_string()),
        }
    }

    /// Asks a node for its height and its total work. The work is nothing
    /// when the node runs older software that does not say; the height is
    /// nought when the node did not answer. `answered` is told of a node
    /// that gave an answer that could be read.
    pub fn chain_status(
        &self,
        gateway: &str,
        answered: impl FnOnce(&str),
    ) -> (i64, Option<BigUint>) {
        if is_wire_source(gateway) {
            return self.asks.wire_chain_status(gateway);
        }
        // The small answer first; nodes that predate it are asked the old
        // way, which sends their whole newest block.
        for path in ["/tip", "/block"] {
            let url = format!("{}{path}", base_of(gateway));
            let Some((status, body, _)) = get(
                &url,
                CHAIN_STATUS_TIMEOUT,
                CHAIN_STATUS_LIMIT_BYTES,
                Wanted::FirstRecord,
            ) else {
                return (0, None);
            };
            if status == 404 && path == "/tip" {
                continue;
            }
            if status != 200 {
                return (0, None);
            }
            let Some((height, work)) = first_record(&body).and_then(|record| {
                read_number_and_text(record, "current_height", "total_work").ok()
            }) else {
                return (0, None);
            };
            answered(gateway);
            return (height, work_figure(&work));
        }
        (0, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_record_of_an_answer_is_taken_and_the_rest_is_not_looked_at() {
        for (answer, record) in [
            ("{}", Some("{}")),
            ("  \r\n\t{\"a\":1} and more", Some("{\"a\":1}")),
            (
                "{\"a\":{\"b\":[1,{\"c\":\"}\"}]}}{\"d\":2}",
                Some("{\"a\":{\"b\":[1,{\"c\":\"}\"}]}}"),
            ),
            (
                "{\"a\":\"a quote \\\" and a brace }\"}x",
                Some("{\"a\":\"a quote \\\" and a brace }\"}"),
            ),
            (
                "{\"a\":\"a stroke at the end \\\\\"}x",
                Some("{\"a\":\"a stroke at the end \\\\\"}"),
            ),
            ("null", Some("null")),
            (" nullx", Some("null")),
            ("nul", None),
            ("", None),
            ("   ", None),
            ("{\"a\":1", None),
            ("{\"a\":\"not closed}", None),
            ("[]", None),
            ("7", None),
            ("\"text\"", None),
            ("true", None),
            ("}", None),
        ] {
            assert_eq!(
                first_record(answer.as_bytes()),
                record.map(str::as_bytes),
                "{answer:?}"
            );
        }
    }
}
