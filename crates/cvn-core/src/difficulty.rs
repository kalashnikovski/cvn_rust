//! The difficulty rule.
//!
//! - Difficulty is the average count of hashes a block needs. A hash is
//!   valid when it is at or below (2^256 - 1) / difficulty.
//! - Difficulty is re-tuned on every block from how long the parent took:
//!   faster than 45 seconds nudges it up (by 5% at most), slower nudges it
//!   down (by about 39% at most). It also leans against how far the whole
//!   chain is from its schedule, so over any long run the chain's own dates
//!   average 45 seconds a block.
//! - If no block arrives for 6 minutes, the difficulty of the block being
//!   mined halves, and halves again every further 3 minutes, so the chain
//!   cannot stop for good.
//!
//! All of it is worked out in whole numbers, so that every machine gets the
//! same answer to the last digit.

use num_bigint::{BigInt, BigUint};

use crate::economics::shifted_right;
use crate::network::Network;
use crate::wire::Block;

pub const HEARTBEAT_TARGET_SECONDS: i64 = 45;
/// Each block's step is (target - solve) / (target * window).
pub const HEARTBEAT_WINDOW: i64 = 20;
/// A parent slower than this is treated as this slow.
pub const HEARTBEAT_MAX_SOLVE_SECONDS: i64 = 11 * HEARTBEAT_TARGET_SECONDS;
/// Starting difficulty for a network that names none.
pub const HEARTBEAT_INITIAL_DIFFICULTY: i64 = 40_000_000;
/// The lowest difficulty where a network's mining schedule names none.
pub const HEARTBEAT_MIN_DIFFICULTY: i64 = 65_536;
pub const HEARTBEAT_MAX_DIFFICULTY: i64 = 1 << 55;
/// Relief for a late block starts when it is dated this long after its
/// parent, and repeats every `HEARTBEAT_STALL_STEP_SECONDS`.
pub const HEARTBEAT_STALL_AFTER_SECONDS: i64 = 8 * HEARTBEAT_TARGET_SECONDS;
pub const HEARTBEAT_STALL_STEP_SECONDS: i64 = 4 * HEARTBEAT_TARGET_SECONDS;
/// A block may not be dated further ahead of a node's clock than this.
pub const HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS: i64 = 120;
/// The length of the launch window, in blocks: about fifteen minutes.
pub const HEARTBEAT_LAUNCH_BLOCKS: i64 = 20;
/// How many blocks after the launch window relief for a late block takes to
/// return in full.
pub const HEARTBEAT_RAMP_BLOCKS: i64 = 40;
/// How gently the schedule correction acts.
pub const HEARTBEAT_DRIFT_DAMPING: i64 = 200;
/// The correction is capped at this share of difficulty per block.
pub const HEARTBEAT_DRIFT_LIMIT_PERCENT: i64 = 1;
/// The precision of `exp_step_factor`: its result is e to a power, times
/// two to this power.
pub const EXP_FRACTION_BITS: u32 = 64;
/// How far ahead of the true time Bitcoin lets a block's date be, in seconds.
pub const BITCOIN_CLOCK_ALLOWANCE: i64 = 2 * 60 * 60;

/// What the difficulty rule reads of a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSummary {
    pub height: i64,
    pub timestamp: i64,
    pub difficulty: i64,
    pub hash: String,
    pub prev_hash: String,
}

impl From<&Block> for BlockSummary {
    fn from(block: &Block) -> Self {
        BlockSummary {
            height: block.height,
            timestamp: block.timestamp,
            difficulty: block.difficulty,
            hash: block.hash.clone(),
            prev_hash: block.prev_hash.clone(),
        }
    }
}

/// The blocks of a node's own chain, by height.
pub trait ChainHistory {
    /// The block this node holds at a height, if it holds one.
    fn summary_at(&self, height: i64) -> Option<BlockSummary>;
}

/// Whether the block at this height is mined under the difficulty rule:
/// every block except the first, which the program builds itself.
pub fn is_heartbeat_height(height: i64) -> bool {
    height >= 1
}

/// The largest valid hash for a difficulty, as 64 lower-case hex digits, so
/// that it can be compared with a block's identifier directly.
pub fn target_hex(difficulty: i64) -> String {
    let max_hash = (BigUint::from(1u8) << 256u32) - BigUint::from(1u8);
    let target = max_hash / BigUint::from(difficulty.max(1).unsigned_abs());
    format!("{target:064x}")
}

/// The proof-of-work check: the hash, read as a number, must be at or below
/// the target for the difficulty.
///
/// The two are compared as text. No hash the program makes holds anything
/// but lower-case hex, and for those the text and the number agree.
pub fn hash_meets_difficulty(
    network: &Network,
    hash_hex: &str,
    height: i64,
    difficulty: i64,
) -> bool {
    if !is_heartbeat_height(height) {
        return false; // the genesis block is not mined
    }
    if hash_hex.len() != 64 || difficulty < network.min_difficulty_at(height) {
        return false;
    }
    hash_hex <= target_hex(difficulty).as_str()
}

/// Whether a block at this height is one of the first blocks of a network.
pub fn in_launch_window(height: i64) -> bool {
    (1..=HEARTBEAT_LAUNCH_BLOCKS).contains(&height)
}

/// Limits how late a block just after the launch window may be counted as
/// being. The halvings allowed grow by one per block, until after
/// `HEARTBEAT_RAMP_BLOCKS` blocks the rule is the ordinary one.
pub fn launch_ramp_gap(height: i64, gap_seconds: i64) -> i64 {
    let allowed = height.wrapping_sub(HEARTBEAT_LAUNCH_BLOCKS);
    if !(1..HEARTBEAT_RAMP_BLOCKS).contains(&allowed) {
        return gap_seconds;
    }
    gap_seconds.min(HEARTBEAT_STALL_AFTER_SECONDS + allowed * HEARTBEAT_STALL_STEP_SECONDS - 1)
}

/// e to the power of numerator/denominator, times 2^64, rounded toward
/// nought at each step of the working. It adds up the series
/// 1 + x + x^2/2 + x^3/6 + ... until a term rounds to nothing.
pub fn exp_step_factor(numerator: i64, denominator: i64) -> BigInt {
    let one = BigInt::from(1) << EXP_FRACTION_BITS;
    let mut sum = one.clone();
    let mut term = one;
    let numerator = BigInt::from(numerator);
    for k in 1..=200i64 {
        // term = term * x / k, with x = numerator/denominator
        term = term * &numerator / BigInt::from(denominator.wrapping_mul(k));
        if term == BigInt::ZERO {
            break;
        }
        sum += &term;
    }
    sum
}

/// The arithmetic of the rule.
///
/// ```text
/// x = (target - solve)/(target*window) - drift/(target*window*damping)
///                                        (drift term capped)
/// difficulty * e^x      (difficulty * (1 + x) without exponential steps)
/// ```
pub fn retarget_anchored(
    exponential_steps: bool,
    parent_difficulty: i64,
    parent_solve_seconds: i64,
    gap_seconds: i64,
    drift_seconds: i64,
    minimum_difficulty: i64,
) -> i64 {
    let minimum_difficulty = minimum_difficulty.max(1);
    let parent_solve_seconds = parent_solve_seconds.clamp(1, HEARTBEAT_MAX_SOLVE_SECONDS);
    let scale = HEARTBEAT_TARGET_SECONDS * HEARTBEAT_WINDOW * HEARTBEAT_DRIFT_DAMPING;
    let drift_limit = scale * HEARTBEAT_DRIFT_LIMIT_PERCENT / 100;
    let correction = drift_seconds
        .wrapping_neg()
        .clamp(-drift_limit, drift_limit);
    let adjustment =
        (HEARTBEAT_TARGET_SECONDS - parent_solve_seconds) * HEARTBEAT_DRIFT_DAMPING + correction;

    let result: BigInt = if exponential_steps {
        // Rounded to the nearest whole number (a half rounds up), not cut down.
        let product = BigInt::from(parent_difficulty) * exp_step_factor(adjustment, scale);
        (product + (BigInt::from(1) << (EXP_FRACTION_BITS - 1))) >> EXP_FRACTION_BITS
    } else {
        let change =
            BigInt::from(parent_difficulty) * BigInt::from(adjustment) / BigInt::from(scale);
        BigInt::from(parent_difficulty) + change
    };
    let mut difficulty = match i64::try_from(&result) {
        Ok(difficulty) if difficulty <= HEARTBEAT_MAX_DIFFICULTY => difficulty,
        _ => HEARTBEAT_MAX_DIFFICULTY,
    };

    if gap_seconds >= HEARTBEAT_STALL_AFTER_SECONDS {
        let halvings =
            ((gap_seconds - HEARTBEAT_STALL_AFTER_SECONDS) / HEARTBEAT_STALL_STEP_SECONDS + 1)
                .min(40);
        difficulty = shifted_right(difficulty, halvings as u64);
    }
    difficulty
        .clamp(
            minimum_difficulty,
            HEARTBEAT_MAX_DIFFICULTY.max(minimum_difficulty),
        )
        .min(HEARTBEAT_MAX_DIFFICULTY)
}

impl Network {
    /// The Bitcoin anchor block's own time on a network that starts from
    /// one, and nought on any other.
    pub fn difficulty_clock_start(&self) -> i64 {
        if !self.anchor.is_required() || self.anchor.bitcoin_header.is_empty() {
            return 0;
        }
        self.genesis_timestamp + BITCOIN_CLOCK_ALLOWANCE
    }

    /// The date the difficulty rule reads off a block. A date earlier than
    /// the Bitcoin anchor block's own time counts as that time.
    pub fn difficulty_clock(&self, timestamp: i64) -> i64 {
        timestamp.max(self.difficulty_clock_start())
    }

    /// How many seconds lie between two dates, as the difficulty rule reads
    /// them. Dates come from blocks, and a difference too large to hold
    /// wraps round as it does in the Go program, where Rust would otherwise
    /// stop.
    fn seconds_between(&self, earlier: i64, later: i64) -> i64 {
        self.difficulty_clock(later)
            .wrapping_sub(self.difficulty_clock(earlier))
    }

    /// The network's starting difficulty.
    pub fn launch_difficulty(&self) -> i64 {
        if self.initial_difficulty >= 1 {
            self.initial_difficulty
        } else {
            HEARTBEAT_INITIAL_DIFFICULTY
        }
    }

    /// The lowest difficulty allowed at a height inside the launch window.
    fn launch_floor_at(&self, height: i64) -> i64 {
        match self.pow_era_at(height) {
            Some(era) if era.from_height > 1 => era.start_difficulty,
            _ => self.launch_difficulty(),
        }
    }

    /// How late block `block` counted as being when it was mined.
    fn relief_gap_seconds(&self, block: &BlockSummary, parent: &BlockSummary) -> i64 {
        if in_launch_window(block.height) {
            return 0; // no relief is given inside the launch window
        }
        launch_ramp_gap(
            block.height,
            self.seconds_between(parent.timestamp, block.timestamp),
        )
    }

    /// How far the chain is from its schedule at `last`: the time taken
    /// since the schedule's first block, less the time the blocks since then
    /// should have taken. The schedule is counted from the last block of the
    /// launch window.
    pub fn schedule_drift_seconds(&self, history: &dyn ChainHistory, last: &BlockSummary) -> i64 {
        if last.height <= HEARTBEAT_LAUNCH_BLOCKS {
            return 0;
        }
        let Some(first) = history
            .summary_at(HEARTBEAT_LAUNCH_BLOCKS)
            .filter(|first| !first.hash.is_empty())
        else {
            return 0;
        };
        let elapsed = self.seconds_between(first.timestamp, last.timestamp);
        let scheduled = last
            .height
            .wrapping_sub(HEARTBEAT_LAUNCH_BLOCKS)
            .wrapping_mul(HEARTBEAT_TARGET_SECONDS);
        elapsed.wrapping_sub(scheduled)
    }

    /// The rule with the parent's difficulty given apart. `base` is what the
    /// next block's difficulty is worked out from.
    fn difficulty_from_base(
        &self,
        history: &dyn ChainHistory,
        last: &BlockSummary,
        base: i64,
        gap_seconds: i64,
    ) -> i64 {
        let next = last.height.wrapping_add(1);
        let minimum = self.min_difficulty_at(next);
        if !is_heartbeat_height(last.height) {
            // `last` is the genesis block: start from the starting difficulty.
            return retarget_anchored(
                self.exponential_steps,
                self.launch_difficulty(),
                HEARTBEAT_TARGET_SECONDS,
                gap_seconds,
                0,
                minimum,
            );
        }
        if let Some(era) = self
            .pow_era_starting_at(next)
            .filter(|era| era.start_difficulty > 0)
        {
            // The mining algorithm changes at this block, so the parent's
            // difficulty does not carry over.
            return retarget_anchored(
                self.exponential_steps,
                era.start_difficulty,
                HEARTBEAT_TARGET_SECONDS,
                gap_seconds,
                0,
                minimum,
            );
        }
        let mut solve_seconds = HEARTBEAT_TARGET_SECONDS;
        if let Some(grandparent) = history
            .summary_at(last.height.wrapping_sub(1))
            .filter(|block| !block.hash.is_empty())
        {
            solve_seconds = self.seconds_between(grandparent.timestamp, last.timestamp);
        }
        if last.height <= 1 {
            // Block 1 follows the genesis block, whose date says nothing
            // about how long block 1 took to find.
            solve_seconds = HEARTBEAT_TARGET_SECONDS;
        }
        retarget_anchored(
            self.exponential_steps,
            base,
            solve_seconds,
            gap_seconds,
            self.schedule_drift_seconds(history, last),
            minimum,
        )
    }

    /// The difficulty `block` would have carried had it been given no relief
    /// for being late. For a block that was not late that is its difficulty.
    /// For a late one it is the rule applied to its parent with no gap,
    /// which needs the parent's own figure; so the walk goes back through
    /// late blocks to the first one that was on time, and then forward again.
    fn unrelieved_difficulty(&self, history: &dyn ChainHistory, block: &BlockSummary) -> i64 {
        let mut late: Vec<BlockSummary> = Vec::new(); // the parents of the late blocks, newest first
        let mut current = block.clone();
        let mut base;
        loop {
            if current.height <= 1 || in_launch_window(current.height) {
                base = current.difficulty;
                break;
            }
            let Some(parent) = history
                .summary_at(current.height.wrapping_sub(1))
                .filter(|parent| !parent.hash.is_empty() && parent.hash == current.prev_hash)
            else {
                // The parent is not the block held at that height. Nothing
                // sound can be said from here; use what the block carries.
                base = current.difficulty;
                break;
            };
            if self.relief_gap_seconds(&current, &parent) < HEARTBEAT_STALL_AFTER_SECONDS {
                base = current.difficulty;
                break;
            }
            let restarts = self
                .pow_era_starting_at(current.height)
                .is_some_and(|era| era.start_difficulty > 0);
            late.push(parent.clone());
            if restarts {
                // This late block is the first of a new mining algorithm.
                // Its difficulty restarted and owes nothing to the blocks
                // before it, so the walk ends here.
                base = 0;
                break;
            }
            current = parent;
        }
        for parent in late.iter().rev() {
            base = self.difficulty_from_base(history, parent, base, 0);
        }
        base
    }

    /// Whether the earlier blocks the rule reads, to say what the block after
    /// `last` must carry, are in this node's own records and are the blocks
    /// `last` stands on.
    ///
    /// The rule reads the block below `last`, the last block of the launch
    /// window and, where a late block's relief is not passed on, the run of
    /// late blocks below `last`. Where one of them is not to be had it does
    /// not stop: it goes on with a figure of its own. That is right for the
    /// rule, which must always give an answer, and wrong as a reason to call
    /// somebody else's block bad. So when a block's difficulty does not
    /// match, this is asked before the block is held against anyone.
    ///
    /// It reads what the rule reads and decides nothing about any block. It
    /// must be kept in step with `difficulty_from_base`,
    /// `schedule_drift_seconds` and `unrelieved_difficulty`.
    pub fn difficulty_records_readable(
        &self,
        history: &dyn ChainHistory,
        last: &BlockSummary,
    ) -> bool {
        let restarts_at = |height: i64| {
            self.pow_era_starting_at(height)
                .is_some_and(|era| era.start_difficulty > 0)
        };
        let held_below = |block: &BlockSummary| {
            history
                .summary_at(block.height.wrapping_sub(1))
                .filter(|below| !below.hash.is_empty() && below.hash == block.prev_hash)
        };
        if !is_heartbeat_height(last.height) {
            return true; // the first block: nothing below it is read
        }
        if restarts_at(last.height.wrapping_add(1)) {
            return true; // difficulty starts afresh: nothing is read
        }
        if last.height > 1 && held_below(last).is_none() {
            return false;
        }
        if last.height > HEARTBEAT_LAUNCH_BLOCKS
            && history
                .summary_at(HEARTBEAT_LAUNCH_BLOCKS)
                .is_none_or(|first| first.hash.is_empty())
        {
            return false;
        }
        if !self.relief_not_inherited {
            return true;
        }
        let mut current = last.clone();
        for _ in 0..1 << 16 {
            if current.height <= 1
                || !is_heartbeat_height(current.height)
                || in_launch_window(current.height)
            {
                return true;
            }
            let Some(parent) = held_below(&current) else {
                return false;
            };
            if self.relief_gap_seconds(&current, &parent) < HEARTBEAT_STALL_AFTER_SECONDS {
                return true;
            }
            if restarts_at(current.height) {
                return true;
            }
            current = parent;
        }
        true
    }

    /// The difficulty rule proper. `gap_seconds` is how long after `last`
    /// the next block is dated, as counted for late-block relief.
    fn difficulty_with_gap(
        &self,
        history: &dyn ChainHistory,
        last: &BlockSummary,
        gap_seconds: i64,
    ) -> i64 {
        // Where the mining algorithm changes at the next block, difficulty
        // restarts and the parent's is not used.
        let restarts = self
            .pow_era_starting_at(last.height.wrapping_add(1))
            .is_some_and(|era| era.start_difficulty > 0);
        let base = if self.relief_not_inherited && !restarts {
            self.unrelieved_difficulty(history, last)
        } else {
            last.difficulty
        };
        self.difficulty_from_base(history, last, base, gap_seconds)
    }

    /// The difficulty required of the block that follows `last` and is dated
    /// `next_timestamp`.
    pub fn next_difficulty(
        &self,
        history: &dyn ChainHistory,
        last: &BlockSummary,
        next_timestamp: i64,
    ) -> i64 {
        let next = last.height.wrapping_add(1);
        let gap_seconds = self.seconds_between(last.timestamp, next_timestamp);
        if !in_launch_window(next) {
            return self.difficulty_with_gap(history, last, launch_ramp_gap(next, gap_seconds));
        }
        // The launch window. The dates of the first blocks cannot be trusted
        // to say how hard they were to find. So during these blocks no
        // relief is given for a late block, and difficulty does not go below
        // the starting value. It can still rise.
        self.difficulty_with_gap(history, last, 0)
            .max(self.launch_floor_at(next))
    }
}
