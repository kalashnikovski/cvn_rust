//! What a node tells its owner while it catches up.
//!
//! The sentences are the Go program's, from `sync_pass.go`, `chain_work.go`,
//! `own_damage.go` and `blockchain_core.go`. A node shows them; nothing
//! reads them back.

use std::fmt;
use std::time::Duration;

const SIREN: char = char::from_u32(0x1f6a8).unwrap();
const LOOKING: char = char::from_u32(0x1f50e).unwrap();
const PLUG: char = char::from_u32(0x1f50c).unwrap();
const STOP: char = char::from_u32(0x1f6d1).unwrap();
const AGAIN: char = char::from_u32(0x1f501).unwrap();
const SCALES: char = char::from_u32(0x2696).unwrap();
const GREEN: char = char::from_u32(0x1f7e9).unwrap();
const HOURGLASS: char = char::from_u32(0x23f3).unwrap();
const CLOCK: char = char::from_u32(0x1f552).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const BACK: char = char::from_u32(0x21a9).unwrap();
const HANDS: char = char::from_u32(0x1f91d).unwrap();
const ROCKET: char = char::from_u32(0x1f680).unwrap();
const TICK: char = char::from_u32(0x2705).unwrap();
const STETHOSCOPE: char = char::from_u32(0x1fa7a).unwrap();
const ROUND_AGAIN: char = char::from_u32(0x1f504).unwrap();
const PARCEL: char = char::from_u32(0x1f4e6).unwrap();

/// The first sixteen letters of an identifier (Go: `%.16s`).
fn short(identifier: &str) -> String {
    identifier.chars().take(16).collect()
}
/// What makes the sign before it a picture.
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// One thing a node says about catching up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The node cannot say how much work its own chain holds.
    CannotCountOwnWork {
        why: String,
    },
    Comparing {
        source: String,
        height: i64,
    },
    WireUnanswered {
        source: String,
    },
    ExcusedOnce {
        source: String,
        claimed: i64,
        from: i64,
    },
    /// A source was set aside; the sentence is the table's own.
    SetAside(String),
    StoppedAnswering {
        source: String,
    },
    PartsTooFarBack {
        source: String,
        limit: i64,
        database_file: String,
    },
    SharesNoBlock {
        source: String,
    },
    KeptChanging {
        source: String,
    },
    PartsBeyondLimit {
        source: String,
        depth: i64,
        limit: i64,
    },
    KeepingUncounted {
        source: String,
        why: String,
    },
    KeepingOurs {
        source: String,
        theirs: u128,
        ancestor: i64,
        ours: i128,
    },
    ChangedWhileMeasured {
        source: String,
    },
    Switching {
        source: String,
        ancestor: i64,
        count: i64,
    },
    Pausing,
    NothingChanged {
        height: i64,
    },
    Downloading {
        next: i64,
        claimed: i64,
    },
    ChangedOnTheWay {
        source: String,
    },
    OwnFileInTheWay {
        height: i64,
        source: String,
    },
    DatedAhead {
        height: i64,
        source: String,
    },
    NotValid {
        height: i64,
        source: String,
    },
    Restoring {
        count: usize,
        ancestor: i64,
    },
    Finished {
        height: i64,
    },
    CouldNotRollBack {
        target: i64,
        why: String,
    },
    CouldNotPutBack {
        height: i64,
    },
    /// The node's own file is in the way; the sentence is made in
    /// `own_damage`.
    OwnDamage(String),
    StorageRefusal {
        height: i64,
        why: String,
    },
    CatchingUp,
    Progress {
        height: i64,
        target: i64,
    },
    Settled {
        vouched_by: String,
        tip: i64,
    },
    StartingAt {
        height: i64,
    },
    FarBehind {
        gateway: String,
        theirs: i64,
        ours: i64,
    },
    MoreWorkElsewhere {
        gateway: String,
        theirs: i64,
        ours: i64,
    },
    /// Two blocks stood at one height; the sentence is made in `races`.
    Race(String),
    /// A rival of the newest block took its place.
    TipSwitch {
        height: i64,
        adopted: String,
        local: String,
    },
    /// A block this node asked for after an announcement came.
    AskedBlock {
        height: i64,
        /// How long after it was first asked for.
        after: Duration,
        outcome: AskedBlockOutcome,
    },
}

/// What became of a block that was asked for after an announcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskedBlockOutcome {
    /// The chain was being changed: the pass fetches it.
    LeftToThePass,
    /// It is kept until its parent is in place.
    KeptForItsParent,
    /// It is now the newest block. `took` is how long checking and storing
    /// it took.
    Placed {
        bytes: usize,
        took: Duration,
    },
    NotPlaced {
        bytes: usize,
    },
}

/// Draws `done` out of `total` as a bar of the given width.
pub fn progress_bar(done: i64, total: i64, width: usize) -> String {
    let mut filled = 0usize;
    if total > 0 && done > 0 {
        let share = done.wrapping_mul(width as i64) / total;
        filled = usize::try_from(share).unwrap_or(0);
    }
    let filled = filled.min(width);
    format!("[{}{}]", "#".repeat(filled), ".".repeat(width - filled))
}

/// So many hundredths of `total`, as the Go program counts them. Nought
/// where there is nothing to divide by.
fn percent(done: i64, total: i64) -> i64 {
    done.wrapping_mul(100).checked_div(total).unwrap_or(0)
}

impl fmt::Display for Said {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Said::CannotCountOwnWork { why } => write!(
                f,
                "{SIREN} [CHAIN WORK] Not comparing our chain with any other: {why}. Stop this node and put back a backup."
            ),
            Said::Comparing { source, height } => write!(
                f,
                "{LOOKING} [SYNC] Comparing our chain with {source}, which reports block #{height}."
            ),
            Said::WireUnanswered { source } => write!(
                f,
                "{PLUG} [SYNC] {source} did not answer every question put down its connection. It is asked again when its turn comes."
            ),
            Said::ExcusedOnce {
                source,
                claimed,
                from,
            } => write!(
                f,
                "{PLUG} [SYNC] {source} reported block #{claimed} and sent no blocks from #{from} on. It may be changing its own chain. Asking again shortly; if it does this again it is set aside."
            ),
            Said::SetAside(sentence) | Said::OwnDamage(sentence) => f.write_str(sentence),
            Said::StoppedAnswering { source } => write!(
                f,
                "{PLUG} [SYNC] {source} stopped answering while our chains were being compared. Trying again later."
            ),
            Said::PartsTooFarBack {
                source,
                limit,
                database_file,
            } => write!(
                f,
                "{STOP} [REORG LIMIT] {source} offers a chain that parts from ours more than {limit} blocks back. This node does not replace more than that many of its own blocks, so it keeps its chain. If this node was left behind on a dead branch, stop it, delete {database_file} and start again."
            ),
            Said::SharesNoBlock { source } => write!(
                f,
                "{SIREN} [SYNC] {source} shares no block with our chain, not even the first. It is on another network or another chain."
            ),
            Said::KeptChanging { source } => write!(
                f,
                "{AGAIN} [SYNC] Our newest block kept changing while our chain was compared with {source}. Comparing again shortly."
            ),
            Said::PartsBeyondLimit {
                source,
                depth,
                limit,
            } => write!(
                f,
                "{STOP} [REORG LIMIT] {source} offers a chain that parts from ours {depth} blocks back. This node does not replace more than {limit} of its own blocks, so it keeps its chain."
            ),
            Said::KeepingUncounted { source, why } => write!(
                f,
                "{SIREN} [CHAIN WORK] Keeping our chain and not comparing it with the branch from {source}: {why}. Stop this node and put back a backup."
            ),
            Said::KeepingOurs {
                source,
                theirs,
                ancestor,
                ours,
            } => write!(
                f,
                "{SCALES}{AS_PICTURE} [CHAIN WORK] Keeping our chain: {source} offers work {theirs} above block #{ancestor}, ours holds {ours}."
            ),
            Said::ChangedWhileMeasured { source } => write!(
                f,
                "{AGAIN} [SYNC] Our newest block changed while the branch from {source} was being measured. Comparing again shortly."
            ),
            Said::Switching {
                source,
                ancestor,
                count,
            } => write!(
                f,
                "{SCALES}{AS_PICTURE} [CHAIN WORK] Switching to the branch from {source} above block #{ancestor}: it proves more work than our {count} block(s) there."
            ),
            Said::Pausing => write!(
                f,
                "{HOURGLASS} [SYNC] Changing our chain. Mining is paused until it is done."
            ),
            Said::NothingChanged { height } => write!(
                f,
                "{GREEN} [SYNC] Pass finished at block #{height}. Nothing was changed."
            ),
            Said::Downloading { next, claimed } => write!(
                f,
                "{HOURGLASS} [SYNC] Downloading: block #{next} of #{claimed} {} {}%",
                progress_bar(next.wrapping_sub(1), *claimed, 30),
                percent(next.wrapping_sub(1), *claimed)
            ),
            Said::ChangedOnTheWay { source } => write!(
                f,
                "{AGAIN} [SYNC] Our newest block changed while blocks from {source} were on their way. Comparing again."
            ),
            Said::OwnFileInTheWay { height, source } => write!(
                f,
                "{SIREN} [SYNC] Block #{height} from {source} could not be checked or stored because of this node's own file. Ending this pass. {source} is not at fault."
            ),
            Said::DatedAhead { height, source } => write!(
                f,
                "{CLOCK} [SYNC] Block #{height} from {source} is dated ahead of this node's clock and cannot be taken yet. Ending this pass. {source} is not at fault."
            ),
            Said::NotValid { height, source } => write!(
                f,
                "{WARNING}{AS_PICTURE} [SYNC] Block #{height} from {source} is not valid. Ending this pass."
            ),
            Said::Restoring { count, ancestor } => write!(
                f,
                "{BACK}{AS_PICTURE} [CHAIN WORK] The new branch ended with less work than our previous chain. Restoring our {count} block(s) above #{ancestor}."
            ),
            Said::Finished { height } => {
                write!(f, "{GREEN} [SYNC] Pass finished at block #{height}.")
            }
            Said::CouldNotRollBack { target, why } => write!(
                f,
                "{SIREN} [CHAIN WORK] Could not roll the chain back to block #{target}: {why}"
            ),
            Said::CouldNotPutBack { height } => write!(
                f,
                "{SIREN} [CHAIN WORK] Could not put back block #{height}; the next sync pass will recover."
            ),
            Said::StorageRefusal { height, why } => {
                write!(f, "{SIREN} STORAGE REFUSAL: Block #{height}: {why}")
            }
            Said::CatchingUp => write!(f, "{ROCKET} Catching up with the network..."),
            Said::Progress { height, target } if target > height => write!(
                f,
                "{HOURGLASS} [SYNC] Block #{height} of #{target} {} {}%",
                progress_bar(*height, *target, 30),
                percent(*height, *target)
            ),
            Said::Progress { height, .. } => {
                write!(f, "{HOURGLASS} [SYNC] Now at block #{height}.")
            }
            Said::Settled { vouched_by, tip } => write!(
                f,
                "{HANDS} [SYNC] {vouched_by} the same chain as this one, up to block #{tip}."
            ),
            Said::StartingAt { height } => {
                write!(f, "{TICK} [SYNC] Starting at block #{height}.")
            }
            Said::FarBehind {
                gateway,
                theirs,
                ours,
            } => write!(
                f,
                "{STETHOSCOPE} [LAG WATCHDOG] {gateway} is at height #{theirs}, we are at #{ours}. Starting catch-up."
            ),
            Said::MoreWorkElsewhere {
                gateway,
                theirs,
                ours,
            } => write!(
                f,
                "{STETHOSCOPE} [LAG WATCHDOG] {gateway} holds more total work at height #{theirs} than our chain at #{ours}. Comparing chains."
            ),
            Said::Race(sentence) => f.write_str(sentence),
            Said::TipSwitch {
                height,
                adopted,
                local,
            } => write!(
                f,
                "{ROUND_AGAIN} [TIP SWITCH] Height {height}: adopted competing block {} (more work or lower hash) over local {}",
                short(adopted),
                short(local)
            ),
            Said::AskedBlock {
                height,
                after,
                outcome,
            } => {
                let after = after.as_secs_f64();
                match outcome {
                    AskedBlockOutcome::LeftToThePass => write!(
                        f,
                        "{PARCEL} [RELAY] Block #{height} arrived {after:.1} seconds after it was asked for. The chain is being changed, so the pass will fetch it."
                    ),
                    AskedBlockOutcome::KeptForItsParent => write!(
                        f,
                        "{PARCEL} [RELAY] Block #{height} arrived {after:.1} seconds after it was asked for. It is kept until its parent is in place."
                    ),
                    AskedBlockOutcome::Placed { bytes, took } => write!(
                        f,
                        "{PARCEL} [RELAY] Block #{height} ({bytes} bytes) arrived {after:.1} seconds after it was asked for. Checking and storing it took {:.1} seconds.",
                        took.as_secs_f64()
                    ),
                    AskedBlockOutcome::NotPlaced { bytes } => write!(
                        f,
                        "{PARCEL} [RELAY] Block #{height} ({bytes} bytes) arrived {after:.1} seconds after it was asked for. It was not placed on top of the chain."
                    ),
                }
            }
        }
    }
}
