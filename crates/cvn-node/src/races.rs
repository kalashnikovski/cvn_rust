//! Blocks that lose a race.
//!
//! Now and then two miners find a block at the same height within a moment
//! of each other. Every node keeps one of the two by the same rule and the
//! other is dropped. How often that happens says how well blocks travel. A
//! node counts the heights at which it has seen it happen, so that the
//! figure can be read off a running network (Go: `block_races.go`).
//!
//! The count is of what this node heard, it starts from nought each time
//! the node starts, and it changes nothing about which block is kept.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

/// How many heights are remembered, to tell a new race from one already
/// counted (Go: `raceHeightsRemembered`).
pub const RACE_HEIGHTS_REMEMBERED: usize = 4096;

/// What the Go program gives as the moment the count began before it has
/// begun: its clock's nought, in seconds since 1970.
pub const NOT_BEGUN_SINCE: i64 = -62_135_596_800;

const SWORDS: char = char::from_u32(0x2694).unwrap();
const AS_A_PICTURE: char = char::from_u32(0xfe0f).unwrap();

#[derive(Default)]
struct Counted {
    heights: HashSet<i64>,
    count: i64,
    /// When the count began, in seconds since 1970.
    since: i64,
    start_height: i64,
    started: bool,
}

/// The count of races (Go: `blockRaces`).
#[derive(Default)]
pub struct Races {
    counted: Mutex<Counted>,
}

/// How many of so many blocks, as the node says it (Go: `racePercent`).
pub fn race_percent(races: i64, blocks: i64) -> String {
    if blocks <= 0 {
        return "0%".to_string();
    }
    format!("{:.1}%", races as f64 * 100.0 / blocks as f64)
}

/// The first sixteen letters of an identifier.
fn short(identifier: &str) -> String {
    identifier.chars().take(16).collect()
}

impl Races {
    pub fn new() -> Self {
        Races::default()
    }

    /// Marks where the count starts: the node's height once it has caught
    /// up with the network (Go: `beginCountingRaces`).
    pub fn begin(&self, height: i64, now_unix: i64) {
        let mut counted = self.counted.lock().unwrap_or_else(PoisonError::into_inner);
        *counted = Counted {
            started: true,
            start_height: height,
            since: now_unix,
            ..Counted::default()
        };
    }

    /// Notes that two valid blocks stood at `height` on the same parent,
    /// and gives the sentence the owner is told, once for a height (Go:
    /// `noteBlockRace`). `tip_height` is this node's height now.
    pub fn note(
        &self,
        height: i64,
        tip_height: i64,
        kept: &str,
        lost: &str,
        now_unix: i64,
    ) -> Option<String> {
        let (races, blocks) = {
            let mut counted = self.counted.lock().unwrap_or_else(PoisonError::into_inner);
            if !counted.started {
                counted.started = true;
                counted.start_height = tip_height;
                counted.since = now_unix;
            }
            if counted.heights.contains(&height) {
                return None;
            }
            if counted.heights.len() >= RACE_HEIGHTS_REMEMBERED {
                counted.heights.clear();
            }
            counted.heights.insert(height);
            counted.count = counted.count.wrapping_add(1);
            (counted.count, tip_height.wrapping_sub(counted.start_height))
        };
        let blocks = blocks.max(races);
        Some(format!(
            "{SWORDS}{AS_A_PICTURE} [RACE] Height {height}: two blocks competed. {} was kept and {} dropped. That is {races} of the {blocks} blocks since this node started ({}).",
            short(kept),
            short(lost),
            race_percent(races, blocks)
        ))
    }

    /// How many heights saw a race, out of how many blocks, and since when
    /// in seconds since 1970 (Go: `blockRaceCount`).
    pub fn count(&self, tip_height: i64) -> (i64, i64, i64) {
        let counted = self.counted.lock().unwrap_or_else(PoisonError::into_inner);
        if !counted.started {
            return (0, 0, NOT_BEGUN_SINCE);
        }
        let blocks = tip_height
            .wrapping_sub(counted.start_height)
            .max(counted.count);
        (counted.count, blocks, counted.since)
    }
}
