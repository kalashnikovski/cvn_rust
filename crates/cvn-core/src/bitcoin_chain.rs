//! Following Bitcoin's headers.
//!
//! A launch network starts from one Bitcoin block, named by its height. A
//! Bitcoin header proves that real work went into it, but it does not say
//! which height it stands at: it names only the block before it. So a node
//! that is handed "the header of block 980,000" cannot tell, from the
//! header alone, that it is not the header of block 979,999.
//!
//! The node therefore works the height out for itself. It carries one
//! Bitcoin header that was already buried deep when the program was
//! written, the starting block. From there it collects every Bitcoin header
//! up to the height it is waiting for, and checks each one the way a
//! Bitcoin node does:
//!
//! - it names the header before it, by that header's hash;
//! - its own hash meets the target it states;
//! - the target it states is the one Bitcoin's rules give at that height:
//!   the same as the block before, except every 2,016 blocks, when it is
//!   worked out afresh from how long the last 2,016 took;
//! - its date is later than the middle one of the eleven before it, and
//!   not more than two hours ahead of this node's clock.
//!
//! A header that passes is the next block of Bitcoin's chain or of a branch
//! of it that cost as much to make. Counting from the starting block gives
//! its height. Where two branches are offered the node keeps the one with
//! more work in it, as Bitcoin does.
//!
//! It does not matter where the headers come from: none of the sources is
//! believed. A wrong header fails the checks, and leaving headers out only
//! makes the node wait.
//!
//! This is `bitcoinHeaderChain` of the Go program's `bitcoin_headers.go`.
//! The moment is handed in.

use std::collections::HashMap;

use num_bigint::BigUint;

use crate::bitcoin::{
    BITCOIN_EASIEST_BITS, BITCOIN_PERIOD_BLOCKS, BITCOIN_PERIOD_SECONDS, BitcoinHeader,
    compact_from_target, compact_target,
};
use crate::difficulty::BITCOIN_CLOCK_ALLOWANCE;
use crate::hash::{decode_hex, hex_lower};

/// How many earlier blocks a block's date is compared with: it must be
/// later than the middle one.
pub const BITCOIN_MEDIAN_SPAN: usize = 11;

/// Bitcoin's own figures. They are Bitcoin's unless a test follows a small
/// chain of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitcoinFigures {
    /// How many blocks pass between changes of target.
    pub period_blocks: i64,
    /// How long that many blocks are meant to take, in seconds.
    pub period_seconds: i64,
    /// The easiest target Bitcoin ever allows, in its compact form.
    pub easiest_bits: u32,
}

impl Default for BitcoinFigures {
    fn default() -> Self {
        BitcoinFigures {
            period_blocks: BITCOIN_PERIOD_BLOCKS,
            period_seconds: BITCOIN_PERIOD_SECONDS,
            easiest_bits: BITCOIN_EASIEST_BITS,
        }
    }
}

impl BitcoinFigures {
    /// The target for the first block of a new period, from the target of
    /// the period that just ended and the dates of that period's first and
    /// last blocks (Go: `nextBitcoinBits`). Nought for a target that is
    /// not usable.
    pub fn next_bits(&self, last_bits: u32, first_time: i64, last_time: i64) -> u32 {
        let mut took = last_time.wrapping_sub(first_time);
        if took < self.period_seconds / 4 {
            took = self.period_seconds / 4;
        }
        if took > self.period_seconds.wrapping_mul(4) {
            took = self.period_seconds.wrapping_mul(4);
        }
        let Some(target) = compact_target(last_bits) else {
            return 0;
        };
        // The figures of a period are above nought, in Bitcoin and in every
        // test.
        let divisor = BigUint::from(self.period_seconds.unsigned_abs().max(1));
        let mut target = target * BigUint::from(took.unsigned_abs()) / divisor;
        if let Some(easiest) = compact_target(self.easiest_bits).filter(|easiest| target > *easiest)
        {
            target = easiest;
        }
        compact_from_target(&target)
    }
}

/// Why a starting block or a header was not taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FollowingError {
    #[error("the Bitcoin starting block's header is not hex")]
    StartNotHex,
    #[error("a Bitcoin header is 80 bytes; this has {0}")]
    NotEightyBytes(usize),
    #[error("the Bitcoin starting block's header does not carry the work it states")]
    StartWithoutItsWork,
    #[error(
        "the Bitcoin starting block must be the first of a {period}-block period; {height} is not"
    )]
    StartNotFirstOfAPeriod { period: i64, height: i64 },
    /// None of the headers offered names a block this node has: they
    /// belong further along, or to another chain.
    #[error("these headers do not connect to any Bitcoin block this node has followed")]
    DoNotConnect,
    #[error(
        "the header offered for Bitcoin block {height} does not name block {before} as the one before it",
        before = .height.wrapping_sub(1)
    )]
    NamesAnotherBlock { height: i64 },
    #[error(
        "the header offered for Bitcoin block {height} states a target Bitcoin's rules do not give at that height"
    )]
    WrongTarget { height: i64 },
    #[error("the header offered for Bitcoin block {height} does not carry the work it states")]
    WithoutItsWork { height: i64 },
    #[error(
        "the header offered for Bitcoin block {height} is dated no later than the blocks before it"
    )]
    DatedTooEarly { height: i64 },
    #[error(
        "the header offered for Bitcoin block {height} is dated more than two hours ahead of this computer's clock"
    )]
    DatedAhead { height: i64 },
}

/// The run of checked Bitcoin headers from the starting block to the
/// newest one this node has been shown (Go: `bitcoinHeaderChain`).
#[derive(Debug, Clone)]
pub struct BitcoinHeaderChain {
    figures: BitcoinFigures,
    start: i64,
    /// The first is the starting block.
    headers: Vec<BitcoinHeader>,
    index: HashMap<[u8; 32], usize>,
}

fn decode(raw: &[u8]) -> Result<BitcoinHeader, FollowingError> {
    BitcoinHeader::decode(raw).ok_or(FollowingError::NotEightyBytes(raw.len()))
}

impl BitcoinHeaderChain {
    /// Begins a chain at a starting block: a height, and the header there
    /// as 160 hex digits (Go: `newBitcoinHeaderChain`).
    pub fn new(
        figures: BitcoinFigures,
        start_height: i64,
        start_header: &str,
    ) -> Result<Self, FollowingError> {
        let raw = decode_hex(start_header).ok_or(FollowingError::StartNotHex)?;
        let first = decode(&raw)?;
        if !first.meets_its_target() {
            return Err(FollowingError::StartWithoutItsWork);
        }
        if start_height <= 0 || start_height.wrapping_rem(figures.period_blocks) != 0 {
            return Err(FollowingError::StartNotFirstOfAPeriod {
                period: figures.period_blocks,
                height: start_height,
            });
        }
        Ok(BitcoinHeaderChain {
            figures,
            start: start_height,
            index: HashMap::from([(first.hash, 0)]),
            headers: vec![first],
        })
    }

    /// The height of the newest header followed.
    pub fn tip_height(&self) -> i64 {
        self.start + self.headers.len() as i64 - 1
    }

    /// The header at a height, as hex, once it has been followed.
    pub fn header_at(&self, height: i64) -> Option<String> {
        let position = usize::try_from(height.checked_sub(self.start)?).ok()?;
        self.headers
            .get(position)
            .map(|header| hex_lower(&header.raw))
    }

    /// Hashes of blocks this node has, newest first and thinning out
    /// towards the starting block. Whoever is asked for headers sends the
    /// ones after the first of these it recognises, so a node on a branch
    /// that Bitcoin has since dropped is led back to where the branch
    /// began.
    pub fn locator(&self) -> Vec<[u8; 32]> {
        let mut hashes = Vec::new();
        let mut step = 1usize;
        let mut position = self.headers.len() - 1;
        while position > 0 {
            hashes.push(self.headers[position].hash);
            if hashes.len() >= 10 {
                step *= 2;
            }
            position = position.saturating_sub(step);
        }
        hashes.push(self.headers[0].hash);
        hashes
    }

    /// Applies Bitcoin's rules to one header that is to follow `before`,
    /// the checked headers up to it, the first of which stands at the
    /// starting height (Go: `checkNext`).
    fn check_next(
        &self,
        before: &[BitcoinHeader],
        next: &BitcoinHeader,
        now_unix: i64,
    ) -> Result<(), FollowingError> {
        let previous = &before[before.len() - 1];
        let height = self.start + before.len() as i64;
        if next.prev != previous.hash {
            return Err(FollowingError::NamesAnotherBlock { height });
        }
        let mut expected = previous.bits;
        if height.wrapping_rem(self.figures.period_blocks) == 0 {
            // The starting block is the first of a period, so a period's
            // worth of headers is there whenever a new one begins.
            let first = &before[before.len() - self.figures.period_blocks as usize];
            expected = self
                .figures
                .next_bits(previous.bits, first.time, previous.time);
        }
        if next.bits != expected {
            return Err(FollowingError::WrongTarget { height });
        }
        if !next.meets_its_target() {
            return Err(FollowingError::WithoutItsWork { height });
        }
        let span = BITCOIN_MEDIAN_SPAN.min(before.len());
        let mut times: Vec<i64> = before[before.len() - span..]
            .iter()
            .map(|earlier| earlier.time)
            .collect();
        times.sort_unstable();
        if next.time <= times[times.len() / 2] {
            return Err(FollowingError::DatedTooEarly { height });
        }
        if next.time > now_unix.wrapping_add(BITCOIN_CLOCK_ALLOWANCE) {
            return Err(FollowingError::DatedAhead { height });
        }
        Ok(())
    }

    /// Shows the chain a run of headers, oldest first. Those that follow a
    /// block the chain has, and pass every check, are taken: added at the
    /// end, or, where they form a branch with more work in it than what
    /// the chain holds from that point, put in its place. The number given
    /// back is how far the newest block moved up; it is below nought when
    /// a branch of fewer blocks and more work was taken.
    ///
    /// Checking stops at the first header that fails; the ones before it
    /// are still used. What was wrong is given beside the number, and is
    /// nothing when nothing was (Go: `offer`).
    pub fn offer(&mut self, raws: &[Vec<u8>], now_unix: i64) -> (i64, Option<FollowingError>) {
        let mut offered = Vec::with_capacity(raws.len());
        for raw in raws {
            match decode(raw) {
                Ok(header) => offered.push(header),
                Err(error) => return (0, Some(error)),
            }
        }
        // Find where they join what is already held.
        let mut offered = offered.as_slice();
        let mut join = None;
        while let Some(first) = offered.first() {
            if let Some(position) = self.index.get(&first.prev) {
                join = Some(*position);
                break;
            }
            offered = &offered[1..];
        }
        let Some(mut join) = join else {
            return (0, Some(FollowingError::DoNotConnect));
        };
        // Headers already held at the same places need no second look.
        while let Some(first) = offered.first() {
            if join + 1 < self.headers.len() && self.headers[join + 1].raw == first.raw {
                join += 1;
                offered = &offered[1..];
            } else {
                break;
            }
        }
        if offered.is_empty() {
            return (0, None);
        }

        let mut branch: Vec<BitcoinHeader> = self.headers[..=join].to_vec();
        let mut wrong = None;
        for next in offered {
            if let Err(error) = self.check_next(&branch, next, now_unix) {
                wrong = Some(error);
                break;
            }
            branch.push(next.clone());
        }
        if branch.len() == join + 1 {
            return (0, wrong);
        }
        // Keep whichever has more work from the point where they part.
        let work = |headers: &[BitcoinHeader]| {
            headers
                .iter()
                .fold(BigUint::ZERO, |sum, header| sum + header.work())
        };
        if work(&branch[join + 1..]) <= work(&self.headers[join + 1..]) {
            return (0, wrong);
        }
        for dropped in &self.headers[join + 1..] {
            self.index.remove(&dropped.hash);
        }
        let added = branch.len() as i64 - self.headers.len() as i64;
        self.headers = branch;
        for position in join + 1..self.headers.len() {
            self.index.insert(self.headers[position].hash, position);
        }
        (added, wrong)
    }
}
