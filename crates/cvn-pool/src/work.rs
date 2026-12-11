//! What a pool asks of a miner, and how a block's reward is divided.
//!
//! A pool asks each miner for a difficulty of its own, far below the
//! network's, so that a slow machine too sends an answer about every half
//! minute ([`MinerPace`], [`next_share_difficulty`]). Each answer that
//! meets it is a share.
//!
//! The reward of a block a pool finds is paid by the block itself, to the
//! miners who did the recent work ([`reward_outputs`]). A reward has room
//! for fifty addresses. The largest parts are paid in the block; if there
//! are more than fifty addresses, forty-nine are paid and the fiftieth
//! output is the pool's own, carrying the rest. A part smaller than the
//! floor is not paid in the block either: a miner paid a hundredth of a
//! coin in every block would hold hundreds of coins too small to be worth
//! spending. Those parts go to the pool's address in one output, and each
//! is owed to its address in the pool's record, to be paid by an ordinary
//! transfer once it has grown to the smallest payment ([`crate::pay`]).
//! That is the only part of anybody's coins the pool holds.
//!
//! Before any share has been handed in there is nothing to divide by, and
//! the work pays the miner it was made for.
//!
//! The rules are the Go program's (`node/pool.go`, `node/pool_inblock.go`).
//! Where the Go program keeps a figure in a variable for its tests, it is
//! in [`ShareSettings`].

use std::time::{Duration, Instant};

use crate::{Part, PoolRecord, split};

/// The figures a pool asks its miners by. Every pool uses
/// `ShareSettings::default()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShareSettings {
    /// How often each miner should send a share, in seconds.
    pub share_seconds: f64,
    /// What a miner is asked for before the pool has seen how fast it is:
    /// one share in 30 seconds at about 1,700 hashes a second.
    pub start_difficulty: i64,
    /// The least a miner is ever asked for.
    pub min_share_difficulty: i64,
    /// A miner's difficulty is looked at again after this many shares...
    pub retarget_shares: usize,
    /// ...or after this long, whichever comes first.
    pub retarget_after: Duration,
    /// The smallest part of a reward that is paid in the block itself:
    /// 0.01 CVN. Smaller parts are kept by the pool and owed.
    pub in_block_floor_units: i64,
}

impl Default for ShareSettings {
    fn default() -> Self {
        ShareSettings {
            share_seconds: 30.0,
            start_difficulty: 50_000,
            min_share_difficulty: 2_500,
            retarget_shares: 6,
            retarget_after: Duration::from_secs(120),
            in_block_floor_units: 1_000_000,
        }
    }
}

/// The difficulty to ask of a miner next, given what it did at the current
/// one: `work` is the weight of the `shares` it sent in `seconds`. The aim
/// is one share every `share_seconds`. A step is never more than four times
/// up or down, never below the pool's least or above `ceiling` (the
/// network's own difficulty), and a change of less than a fifth is not made
/// at all, so that a steady miner is left alone (Go:
/// `poolNextShareDifficulty`).
pub fn next_share_difficulty(
    settings: &ShareSettings,
    current: i64,
    work: i64,
    shares: usize,
    seconds: f64,
    ceiling: i64,
) -> i64 {
    let asked = current.max(1);
    let current = asked as f64;
    let seconds = seconds.max(1.0);
    let speed = if shares == 0 {
        // Nothing in all that time: it is slower than one share's worth.
        current / 2.0 / seconds
    } else {
        work as f64 / seconds
    };
    let mut next = speed * settings.share_seconds;
    next = next.min(current * 4.0);
    next = next.max(current / 4.0);
    if ceiling > 0 {
        next = next.min(ceiling as f64);
    }
    next = next.max(settings.min_share_difficulty as f64);
    if (next - current).abs() < current / 5.0 {
        return asked;
    }
    next as i64
}

/// What the pool keeps for one connected miner: the difficulty it is asked
/// for, and what it has sent since that was last looked at (Go:
/// `poolMiner`).
#[derive(Debug, Clone, Default)]
pub struct MinerPace {
    difficulty: i64,
    period_start: Option<Instant>,
    period_work: i64,
    period_shares: usize,
    /// New work at the new difficulty has not been sent yet.
    changed: bool,
}

impl MinerPace {
    /// A miner has logged in: it is asked for the starting difficulty.
    pub fn begin(&mut self, settings: &ShareSettings, now: Instant) {
        self.difficulty = settings.start_difficulty.max(settings.min_share_difficulty);
        self.period_start = Some(now);
    }

    /// The difficulty the miner is asked for now.
    pub fn asked(&self) -> i64 {
        self.difficulty
    }

    /// What a job asks of this miner: its own difficulty, or the
    /// network's if that is lower (Go: `shareDifficultyFor`).
    pub fn share_difficulty_for(&self, settings: &ShareSettings, network_difficulty: i64) -> i64 {
        self.difficulty
            .max(settings.min_share_difficulty)
            .min(network_difficulty)
    }

    /// Looks at the period just ended and starts the next.
    fn retarget(&mut self, settings: &ShareSettings, now: Instant, ceiling: i64) {
        let seconds = self.period_start.map_or(0.0, |start| {
            now.saturating_duration_since(start).as_secs_f64()
        });
        let next = next_share_difficulty(
            settings,
            self.difficulty,
            self.period_work,
            self.period_shares,
            seconds,
            ceiling,
        );
        if next != self.difficulty {
            self.difficulty = next;
            self.changed = true;
        }
        self.period_start = Some(now);
        self.period_work = 0;
        self.period_shares = 0;
    }

    fn period_is_over(&self, settings: &ShareSettings, now: Instant) -> bool {
        self.period_start
            .is_some_and(|start| now.saturating_duration_since(start) >= settings.retarget_after)
    }

    /// Counts a share towards the miner's speed.
    pub fn note_share(
        &mut self,
        settings: &ShareSettings,
        weight: i64,
        now: Instant,
        ceiling: i64,
    ) {
        self.period_work = self.period_work.saturating_add(weight);
        self.period_shares += 1;
        if self.period_shares >= settings.retarget_shares || self.period_is_over(settings, now) {
            self.retarget(settings, now, ceiling);
        }
    }

    /// Lowers the difficulty of a miner that has sent too little for too
    /// long, so that a slow machine is not left without shares.
    pub fn ease_if_quiet(&mut self, settings: &ShareSettings, now: Instant, ceiling: i64) {
        if self.period_is_over(settings, now) {
            self.retarget(settings, now, ceiling);
        }
    }

    /// Says, once, that the miner's difficulty has changed.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
}

/// A reward as a block pays it: who is paid how much by the block, the
/// division with each part marked as paid in the block or not, and the
/// place and size of the pool's own output (`pool_units` is nought when
/// there is none).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RewardDivided {
    /// The outputs of the reward, in order: an address and its units.
    pub outputs: Vec<(String, i64)>,
    pub division: Vec<Part>,
    pub pool_output: i64,
    pub pool_units: i64,
}

/// The network's limits on a reward: the smallest coin there may be, and
/// how many addresses one reward may pay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RewardLimits {
    pub min_output_units: i64,
    pub max_outputs: usize,
}

/// Turns a division of `total` units into the outputs of a block's reward
/// (Go: `poolRewardOutputs`).
///
/// `parts` must add up to `total` and come most work first, as [`split`]
/// gives them. An empty division pays everything to `made_for`, the miner
/// the work is for. A total too small to be a coin pays nobody.
pub fn reward_outputs(
    parts: &[Part],
    pools_address: &str,
    made_for: &str,
    total: i64,
    floor_units: i64,
    limits: RewardLimits,
) -> RewardDivided {
    if total < limits.min_output_units {
        return RewardDivided::default();
    }
    let mut division: Vec<Part> = if parts.is_empty() {
        vec![Part {
            address: made_for.to_string(),
            units: total,
            work: 0,
            in_block: false,
        }]
    } else {
        parts.to_vec()
    };
    // Which parts could be paid in the block: large enough, and not the
    // pool's own address, which has an output of its own.
    let fits = |part: &Part| {
        part.units >= floor_units
            && part.units >= limits.min_output_units
            && part.address != pools_address
    };
    let eligible = division.iter().filter(|part| fits(part)).count();
    // One output is kept for the pool, unless every part fits: the pool
    // then needs none.
    let mut room = if eligible == division.len() && eligible <= limits.max_outputs {
        limits.max_outputs
    } else {
        limits.max_outputs.saturating_sub(1)
    };
    let mut in_block = 0i64;
    for part in &mut division {
        part.in_block = room > 0 && fits(part);
        if part.in_block {
            in_block += part.units;
            room -= 1;
        }
    }
    let mut pool_units = total - in_block;

    // What is left for the pool must itself be a coin. If it is too small
    // to be one, it cannot be paid to anybody: the parts it was made of are
    // dropped, and the units go to the largest part in the block. This is a
    // few thousandths of a coin at the very most.
    if pool_units > 0 && pool_units < limits.min_output_units && in_block > 0 {
        division.retain(|part| part.in_block);
        division[0].units += pool_units;
        pool_units = 0;
    }

    let mut outputs: Vec<(String, i64)> = division
        .iter()
        .filter(|part| part.in_block)
        .map(|part| (part.address.clone(), part.units))
        .collect();
    let mut pool_output = 0;
    if pool_units > 0 {
        pool_output = i64::try_from(outputs.len()).unwrap_or(0);
        outputs.push((pools_address.to_string(), pool_units));
    }
    RewardDivided {
        outputs,
        division,
        pool_output,
        pool_units,
    }
}

/// A division kept until the next share: every miner's work is made from
/// it.
pub(crate) struct Divided {
    parts: Vec<Part>,
    total: i64,
    next_seq: u64,
    shares: usize,
    window_work: i64,
    reward_units: i64,
}

impl PoolRecord {
    /// The reward of a block found now, divided among the shares held: the
    /// most recent, counted back until their work is `window_work`. It
    /// returns the parts, most work first, and the work they share. It is
    /// worked out once for each new share and kept (Go: `division`).
    pub fn division(&self, window_work: i64, reward_units: i64) -> (Vec<Part>, i64) {
        let mut state = self.state();
        if let Some(kept) = state.divided.as_ref()
            && kept.next_seq == state.next_seq
            && kept.shares == state.shares.len()
            && kept.window_work == window_work
            && kept.reward_units == reward_units
        {
            return (kept.parts.clone(), kept.total);
        }
        let newest = state.newest();
        let (parts, total) = split(state.shares.iter().rev(), newest, window_work, reward_units);
        state.divided = Some(Divided {
            parts: parts.clone(),
            total,
            next_seq: state.next_seq,
            shares: state.shares.len(),
            window_work,
            reward_units,
        });
        (parts, total)
    }
}
