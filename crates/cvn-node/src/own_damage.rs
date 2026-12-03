//! What a node does when its own file is damaged.
//!
//! A node checks every block against what it has stored. If something it
//! needs is in the file and cannot be read, it cannot say whether the block
//! is good, and does not accept it. The rules tell that apart from a block
//! that breaks a rule (`cvn_core::chain::Verdict::OwnDamage`). What is here
//! is the rest: the node says so to its owner, holds nobody else to it, and
//! tries the same thing again only after [`OWN_DAMAGE_RETRY`].
//!
//! None of this is a rule of the chain. It is the Go program's
//! `own_damage.go` without the two functions that read the chain, which are
//! with the rules. The table is handed the moment.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;

/// How long a node that found its own file damaged waits before it tries
/// the same thing again. A damaged file does not mend itself, but a disk
/// that was full for a moment does.
pub const OWN_DAMAGE_RETRY: Duration = Duration::from_secs(10 * 60);

const SIREN: char = char::from_u32(0x1f6a8).unwrap();

#[derive(Default)]
struct Noted {
    /// A block could not be checked or stored: when, and which block this
    /// node had on top at the time.
    block_at: Option<Instant>,
    block_tip: String,
    /// This node's own blocks could not be taken off: when, and the highest
    /// block it could not get back to.
    rollback_at: Option<Instant>,
    rollback_to: i64,
    /// When each kind of trouble was last said aloud.
    said_at: HashMap<String, Instant>,
}

/// What a node remembers of the trouble its own file gave it.
#[derive(Default)]
pub struct OwnDamage {
    noted: Mutex<Noted>,
}

/// Whether a moment is less than [`OWN_DAMAGE_RETRY`] before `now`. A
/// moment that was never set is not.
fn lately(at: Option<Instant>, now: Instant) -> bool {
    at.is_some_and(|at| now.saturating_duration_since(at) < OWN_DAMAGE_RETRY)
}

impl OwnDamage {
    pub fn new() -> Self {
        OwnDamage::default()
    }

    fn noted(&self) -> MutexGuard<'_, Noted> {
        self.noted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a kind of trouble is to be said to the owner now: at most
    /// once in [`OWN_DAMAGE_RETRY`] for each kind. Saying "yes" counts as
    /// having said it.
    pub fn may_say(&self, kind: &str, now: Instant) -> bool {
        let mut noted = self.noted();
        if lately(noted.said_at.get(kind).copied(), now) {
            return false;
        }
        noted.said_at.insert(kind.to_string(), now);
        true
    }

    /// Records that a block could not be checked or stored because of this
    /// node's own file, while `tip_hash` was its newest block. The time is
    /// not moved on by a second block that meets the same trouble, or the
    /// next try would never come.
    pub fn note_block_not_checkable(&self, tip_hash: &str, now: Instant) {
        let mut noted = self.noted();
        if noted.block_tip == tip_hash && lately(noted.block_at, now) {
            return;
        }
        noted.block_at = Some(now);
        noted.block_tip = tip_hash.to_string();
    }

    /// Whether this node lately failed to check or store a block on top of
    /// the block it still has on top.
    pub fn block_check_held_off(&self, tip_hash: &str, now: Instant) -> bool {
        let noted = self.noted();
        !noted.block_tip.is_empty() && noted.block_tip == tip_hash && lately(noted.block_at, now)
    }

    /// Records that this node could not take its own blocks off down to
    /// block `to`.
    pub fn note_rollback_refused(&self, to: i64, now: Instant) {
        let mut noted = self.noted();
        if lately(noted.rollback_at, now) && to <= noted.rollback_to {
            return;
        }
        noted.rollback_at = Some(now);
        noted.rollback_to = to;
    }

    /// Whether this node lately failed to take its own blocks off down to
    /// block `to` or to one above it. A switch that needs fewer blocks
    /// taken off is still tried.
    pub fn rollback_held_off(&self, to: i64, now: Instant) -> bool {
        let noted = self.noted();
        lately(noted.rollback_at, now) && to <= noted.rollback_to
    }

    /// Clears what is remembered. The program never does: a restart is what
    /// clears it. Tests do.
    pub fn forget(&self) {
        *self.noted() = Noted::default();
    }
}

/// What the owner is told when the node's own file is in the way. `what`
/// says what could not be done; `database_file` is the name of the chain
/// file.
pub fn own_damage_sentence(what: &str, database_file: &str) -> String {
    format!(
        "{SIREN} [DATABASE] {what}. No other node is at fault, and this node keeps its chain. It tries again in {} minutes and will fall behind until this is put right. If its disk is full, make room and it carries on by itself. If not, its file is damaged: stop the node, then put back a backup (--restore-backup), or move {database_file} away and start it again to download the chain.",
        OWN_DAMAGE_RETRY.as_secs() / 60
    )
}

/// What is said of a block that could not be checked or stored.
pub fn block_trouble(height: i64) -> String {
    format!(
        "This node could not check or store block #{height}: something in its own file is missing or cannot be read, or its disk is full (the line above says what)"
    )
}

/// What is said of blocks that could not be taken off.
pub fn rollback_trouble(ancestor: i64) -> String {
    format!(
        "This node could not take its own blocks above #{ancestor} off to follow a chain with more work: a record it needs for that is missing or cannot be read (the line above says which)"
    )
}

/// Whether a block is dated further ahead of this node's clock than a block
/// may be, and by no more than as much again. Such a block is good a little
/// later, or on a node whose clock runs a little ahead of this one, so
/// whoever passed it on did nothing wrong. `now` is in seconds since 1970.
pub fn block_dated_just_ahead(timestamp: i64, now: i64) -> bool {
    let ahead = timestamp.wrapping_sub(now);
    ahead > HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS && ahead <= 2 * HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS
}
