//! What a miner decides before it tries a single nonce.
//!
//! A miner builds a block on the newest one and looks for a nonce that
//! gives it the work. Before that it has choices to make, and they are
//! here: what the block holds, what date it gives the block, whether it has
//! to wait for its clock, and whether it should be mining at all while the
//! rest of the network may have moved on.
//!
//! None of this is a rule of the chain. A block built another way is as
//! good, if it keeps the rules. But two miners that choose differently do
//! not earn the same, so the Rust miner chooses as the Go miner does.
//!
//! This is `buildBlockContents` of the Go program's `builtin_miner.go`, and
//! `mining_readiness.go` but for asking the other nodes how far they are,
//! which is handed in.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use cvn_core::amount::Amount;
use cvn_core::block::reward_transaction_id;
use cvn_core::difficulty::{
    HEARTBEAT_LAUNCH_BLOCKS, HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS, HEARTBEAT_STALL_AFTER_SECONDS,
    HEARTBEAT_STALL_STEP_SECONDS,
};
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER};
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::wire::{Output, Transaction};

use crate::said::progress_bar;

const PAUSE: char = char::from_u32(0x23f8).unwrap();
const PLAY: char = char::from_u32(0x25b6).unwrap();
/// What makes the sign before it a picture.
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// How long passes between two looks at whether the miner should hold back.
pub const MINING_READINESS_INTERVAL: Duration = Duration::from_secs(5);
/// A newest block at least this old counts as stale. It is the point at
/// which the difficulty rule starts easing.
pub const MINING_STALE_TIP_SECONDS: i64 = HEARTBEAT_STALL_AFTER_SECONDS;
/// How long a miner holds back with no node answering before it mines
/// anyway.
pub const MINING_HOLD_UNREACHABLE_LIMIT: i64 = 120;
/// How long a miner holds back behind a node that claims to be ahead while
/// its own height does not move.
pub const MINING_HOLD_BEHIND_LIMIT: i64 = 120;
/// How close to the limit on blocks dated ahead a miner will go.
pub const MINER_CLOCK_MARGIN: i64 = 10;
/// How long the built-in miner works on one block before it builds a fresh
/// one with the current date and transfers.
pub const MINER_TEMPLATE_LIFE: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// The date a miner gives its block
// ---------------------------------------------------------------------------

/// Whether a block with this date would be refused by other nodes as too
/// far ahead, so that a miner has to wait before working on it. A block has
/// to be dated after the one before it, so this happens when that block was
/// itself dated ahead.
pub fn must_wait_for_clock(block_timestamp: i64, now: i64) -> bool {
    block_timestamp
        > now
            .wrapping_add(HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS)
            .wrapping_sub(MINER_CLOCK_MARGIN)
}

/// `plain`, or the latest moment at which a further halving for a late
/// block begins, if that lies after `plain` and no later than `latest`.
pub fn date_claiming_relief(parent_date: i64, plain: i64, latest: i64) -> i64 {
    let since_parent = latest.wrapping_sub(parent_date);
    if since_parent < HEARTBEAT_STALL_AFTER_SECONDS {
        return plain;
    }
    let steps =
        since_parent.wrapping_sub(HEARTBEAT_STALL_AFTER_SECONDS) / HEARTBEAT_STALL_STEP_SECONDS;
    let claim = parent_date
        .wrapping_add(HEARTBEAT_STALL_AFTER_SECONDS)
        .wrapping_add(steps.wrapping_mul(HEARTBEAT_STALL_STEP_SECONDS));
    if claim > plain { claim } else { plain }
}

/// The date a miner gives the block it is working on, on top of a block
/// dated `tip_timestamp`, when its clock reads `now`. `difficulty_at` says
/// what difficulty the block would need if it were given a date.
///
/// Ordinarily that is the time by its clock, or one second after the block
/// before if that one is dated ahead. There is one exception. A block dated
/// six minutes or more after the one before it is mined at a halved
/// difficulty, and a block may be dated up to two minutes ahead of the
/// clock. So anyone may claim that halving two minutes before six minutes
/// have really passed. The answer is for every miner to claim it at the
/// same moment: when dating the block ahead, by no more than a miner will
/// go, reaches a halving that the true time does not, the block is dated at
/// exactly the moment that halving begins.
pub fn miner_block_date(tip_timestamp: i64, now: i64, difficulty_at: impl Fn(i64) -> i64) -> i64 {
    let mut plain = now;
    if plain <= tip_timestamp {
        plain = tip_timestamp.wrapping_add(1);
    }
    let latest = now
        .wrapping_add(HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS)
        .wrapping_sub(MINER_CLOCK_MARGIN);
    let claim = date_claiming_relief(tip_timestamp, plain, latest);
    // Only where it really lowers the difficulty: in the first blocks of a
    // chain no relief is given, and a later date would gain nothing.
    if claim > plain && difficulty_at(claim) < difficulty_at(plain) {
        return claim;
    }
    plain
}

// ---------------------------------------------------------------------------
// What a block holds
// ---------------------------------------------------------------------------

/// What goes into a new block of `height`: the reward transaction, followed
/// by the waiting transfers a miner was given for it.
///
/// `fee_units` is what those transfers pay in all, and `vault_units` is what
/// the vault held after the block this one is built on. `uniqueness` only
/// has to differ between attempts; it keeps the names of reward transactions
/// apart. With no `divide` the whole reward pays `miner_address`; a pool
/// gives one, which is told what the block may pay and says who is paid how
/// much (Go: `buildBlockContentsDivided`).
#[allow(clippy::too_many_arguments)]
pub fn build_block_contents(
    network: &Network,
    height: i64,
    miner_address: &str,
    timestamp: i64,
    uniqueness: &str,
    transfers: Vec<Transaction>,
    fee_units: i64,
    vault_units: i64,
    divide: Option<&dyn Fn(i64) -> GoList<Output>>,
) -> Vec<Transaction> {
    // Everything is whole units, so the amounts written into the block are
    // exact. The fees are all the miner's.
    let accounting = network.account_for_block(height, fee_units, vault_units);
    let pays = accounting
        .subsidy_units()
        .wrapping_add(accounting.miner_fee_units);
    // An amount too small to be a coin is not paid; it stays in the vault.
    let outputs = if pays >= network.minimum_output_units() {
        match divide {
            Some(divide) => divide(pays),
            None => GoList::from(vec![Output {
                recipient: miner_address.to_string(),
                amount: Amount::from_units(pays),
            }]),
        }
    } else {
        GoList::null()
    };
    let mut contents = Vec::with_capacity(1 + transfers.len());
    contents.push(Transaction {
        version: 1,
        id: reward_transaction_id(height, uniqueness),
        witness: miner_address.to_string(),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        inputs: GoList::from(Vec::new()),
        outputs,
        timestamp,
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        ..Transaction::default()
    });
    contents.extend(transfers);
    contents
}

// ---------------------------------------------------------------------------
// Whether to mine at all
// ---------------------------------------------------------------------------

/// What a look at the newest block and the other nodes comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldDecision {
    /// Whether the miner holds back.
    pub hold: bool,
    /// Whether the node should compare its chain with the others' now.
    pub resync: bool,
    /// Why the miner holds back, for the owner. Empty when it does not.
    pub reason: String,
}

impl HoldDecision {
    fn mine(resync: bool) -> Self {
        HoldDecision {
            hold: false,
            resync,
            reason: String::new(),
        }
    }
}

/// The rule itself, free of clocks and of the network. `held_seconds` is
/// how long the newest block has been stale at its present height.
///
/// The miner must not work on top of an old block while the rest of the
/// network has moved on. Once the newest block is stale the node asks the
/// others how far they are. One is ahead: hold the miner and catch up. They
/// answer and none is ahead: the whole network has stalled, so mine. Nobody
/// answers: hold for a while, then mine anyway. A hold that makes no
/// progress is let go after a limit, so that a node which claims a height
/// it cannot serve cannot stop this one for good.
pub fn decide_mining_hold(
    tip_height: i64,
    tip_age_seconds: i64,
    best_peer_height: i64,
    any_peer_answered: bool,
    held_seconds: i64,
) -> HoldDecision {
    if tip_age_seconds < MINING_STALE_TIP_SECONDS {
        return HoldDecision::mine(false);
    }
    // In the first blocks of a chain the difficulty does not fall when
    // blocks are slow, so there is no flood of cheap blocks to guard
    // against, and a slow start is exactly when holding miners back on
    // anyone's word would matter most.
    if tip_height < HEARTBEAT_LAUNCH_BLOCKS {
        return HoldDecision::mine(any_peer_answered && best_peer_height > tip_height);
    }
    if any_peer_answered {
        if best_peer_height <= tip_height {
            return HoldDecision::mine(false);
        }
        if held_seconds >= MINING_HOLD_BEHIND_LIMIT {
            return HoldDecision::mine(true);
        }
        return HoldDecision {
            hold: true,
            resync: true,
            reason: format!(
                "the network is at block #{best_peer_height} and this node is at #{tip_height}"
            ),
        };
    }
    if held_seconds >= MINING_HOLD_UNREACHABLE_LIMIT {
        return HoldDecision::mine(false);
    }
    HoldDecision {
        hold: true,
        resync: false,
        reason: "no other node could be reached to confirm this node is up to date".to_string(),
    }
}

/// What the readiness check keeps between its looks.
#[derive(Debug, Clone)]
pub struct MiningHold {
    active: bool,
    /// The height the newest block had when it was first seen stale, or -1.
    tracked_height: i64,
    since_unix: i64,
    last_reason: String,
    /// The reason for the present hold, for the miner's window. It is left
    /// as it was when a hold ends.
    reason_shown: String,
    /// The block the other nodes were last heard to be at. It is only
    /// shown to the owner; no decision rests on it. The Go program keeps
    /// one such figure, which a pass that compares chains writes too: a
    /// node hands its own in (`MiningHold::sharing`).
    network_height_heard: Arc<AtomicI64>,
}

impl Default for MiningHold {
    fn default() -> Self {
        MiningHold {
            active: false,
            tracked_height: -1,
            since_unix: 0,
            last_reason: String::new(),
            reason_shown: String::new(),
            network_height_heard: Arc::new(AtomicI64::new(0)),
        }
    }
}

/// What one look of the readiness check leaves to be done.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Looked {
    /// What the owner is to be told.
    pub said: Vec<String>,
    /// Whether the node should compare its chain with the others' now.
    pub resync: bool,
}

impl MiningHold {
    /// A hold that reads and writes the height the network was heard at
    /// where the node keeps it (`Keeper::height_heard_shared`).
    pub fn sharing(network_height_heard: Arc<AtomicI64>) -> Self {
        MiningHold {
            network_height_heard,
            ..MiningHold::default()
        }
    }

    /// Whether the miner is being held back.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// The reason for the present hold, or for the last one.
    pub fn reason_shown(&self) -> &str {
        &self.reason_shown
    }

    /// The block the other nodes were last heard to be at.
    pub fn network_height_heard(&self) -> i64 {
        self.network_height_heard.load(Ordering::SeqCst)
    }

    /// Notes the block the other nodes were heard to be at.
    pub fn set_network_height_heard(&mut self, height: i64) {
        self.network_height_heard.store(height, Ordering::SeqCst);
    }

    /// Sets or lifts the hold, and gives what the owner is to be told: of a
    /// hold when it begins or its reason changes, and of its end (Go:
    /// `setMiningHold`).
    pub fn set(&mut self, hold: bool, reason: &str) -> Option<String> {
        if hold {
            self.reason_shown = reason.to_string();
            let was_active = std::mem::replace(&mut self.active, true);
            let said = (!was_active || reason != self.last_reason)
                .then(|| format!("{PAUSE}{AS_PICTURE} [MINER] Waiting before mining: {reason}."));
            self.last_reason = reason.to_string();
            return said;
        }
        let was_active = std::mem::replace(&mut self.active, false);
        self.last_reason.clear();
        was_active
            .then(|| format!("{PLAY}{AS_PICTURE} [MINER] This node is up to date. Mining resumed."))
    }

    /// One look: sets or lifts the hold (Go: `evaluateMiningReadiness`).
    ///
    /// `tip_height` and `tip_timestamp` are the newest block's, `now` the
    /// clock's. `anyone_to_ask` is whether there is any node to ask at all,
    /// and `ask` asks them: the highest height reported, and whether anyone
    /// answered. Nothing is done while the node is catching up.
    pub fn look(
        &mut self,
        catching_up: bool,
        tip_height: i64,
        tip_timestamp: i64,
        now: i64,
        anyone_to_ask: bool,
        ask: impl FnOnce() -> (i64, bool),
    ) -> Looked {
        let mut looked = Looked::default();
        if catching_up {
            return looked;
        }
        let tip_age = now.wrapping_sub(tip_timestamp);
        if tip_age < MINING_STALE_TIP_SECONDS {
            self.tracked_height = -1;
            looked.said.extend(self.set(false, ""));
            return looked;
        }
        if self.tracked_height != tip_height {
            self.tracked_height = tip_height;
            self.since_unix = now;
        }
        if !anyone_to_ask {
            // A network with no seeds and no remembered nodes: there is
            // nobody to ask, so there is nothing to wait for.
            looked.said.extend(self.set(false, ""));
            return looked;
        }
        let (best, answered) = ask();
        if answered {
            self.network_height_heard.store(best, Ordering::SeqCst);
        }
        let decision = decide_mining_hold(
            tip_height,
            tip_age,
            best,
            answered,
            now.wrapping_sub(self.since_unix),
        );
        looked
            .said
            .extend(self.set(decision.hold, &decision.reason));
        looked.resync = decision.resync;
        looked
    }

    /// In a few words what the node is doing, for the miner's window:
    /// mining, catching up (with how far it has got), or waiting and why.
    /// The second answer is whether mining is being done (Go:
    /// `minerStatus`).
    pub fn status(&self, catching_up: bool, local_height: i64) -> (String, bool) {
        if !catching_up && !self.active {
            return ("UP TO DATE".to_string(), true);
        }
        let target = self.network_height_heard.load(Ordering::SeqCst);
        if target > local_height {
            // The Go program stops dead here if the others were heard at
            // block nought and this node is below it, which cannot be.
            let percent = local_height
                .wrapping_mul(100)
                .checked_div(target)
                .unwrap_or(0);
            return (
                format!(
                    "CATCHING UP: block #{local_height} of #{target} {} {percent}%",
                    progress_bar(local_height, target, 20)
                ),
                false,
            );
        }
        if catching_up {
            return ("CATCHING UP with the network".to_string(), false);
        }
        if self.reason_shown.is_empty() {
            return ("WAITING before mining".to_string(), false);
        }
        (format!("WAITING: {}", self.reason_shown), false)
    }

    /// The same in a word or two, for the narrow place in the heading of
    /// the miner's window (Go: `minerStatusShort`).
    pub fn status_short(&self, catching_up: bool, local_height: i64) -> String {
        let (text, working) = self.status(catching_up, local_height);
        if working {
            return text;
        }
        if text.starts_with("CATCHING UP: ") {
            let last_word = text.rsplit(' ').next().unwrap_or("");
            return format!("CATCHING UP {last_word}");
        }
        if text.starts_with("CATCHING UP") {
            return "CATCHING UP".to_string();
        }
        "WAITING".to_string()
    }
}

/// The highest height any of the nodes asked reported, and whether any
/// answered (Go: `probePeerHeights`). `set_aside` says which nodes are not
/// asked, and `ask` asks one for its height and whether it stated its work.
/// A node at height nought that states its work has answered: at a launch
/// every node is there.
///
/// The Go program asks all of them at once. Here they are asked on threads
/// of their own as well, and all are waited for.
pub fn probe_peer_heights(
    gateways: &[String],
    set_aside: &(dyn Fn(&str) -> bool + Sync),
    ask: &(dyn Fn(&str) -> (i64, bool) + Sync),
) -> (i64, bool) {
    let answers: Vec<(i64, bool)> = std::thread::scope(|scope| {
        let asked: Vec<_> = gateways
            .iter()
            .filter(|gateway| !set_aside(gateway))
            .map(|gateway| scope.spawn(move || ask(gateway)))
            .collect();
        asked
            .into_iter()
            .map(|answer| answer.join().unwrap_or((0, false)))
            .collect()
    });
    let mut best = 0;
    let mut answered = false;
    for (height, stated_work) in answers {
        if height <= 0 && !stated_work {
            continue;
        }
        answered = true;
        if height > best {
            best = height;
        }
    }
    (best, answered)
}

/// The average of the newest `count` readings, or of all of them if there
/// are fewer. Nothing read yet gives nought.
pub fn average_of_last(readings: &[f64], count: usize) -> f64 {
    let readings = &readings[readings.len().saturating_sub(count)..];
    if readings.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0;
    for reading in readings {
        sum += reading;
    }
    sum / readings.len() as f64
}
