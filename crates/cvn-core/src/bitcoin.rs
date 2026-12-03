//! Bitcoin block headers, which a network's first block is tied to.
//!
//! A network that starts from a Bitcoin block takes its date from that
//! block's header. A header is 80 bytes. It states its own target in a
//! compact form, and its hash, read as a number, must not exceed it.

use num_bigint::BigUint;

use crate::hash::{decode_hex, double_sha256, hex_lower, lowercase_as_go, reversed};

/// A target: the largest number a block's hash may be.
pub type Target = BigUint;

/// How many blocks pass between changes of Bitcoin's target.
pub const BITCOIN_PERIOD_BLOCKS: i64 = 2016;
/// How long that many blocks are meant to take, in seconds.
pub const BITCOIN_PERIOD_SECONDS: i64 = 14 * 24 * 60 * 60;
/// The easiest target Bitcoin ever allows, in its compact form.
pub const BITCOIN_EASIEST_BITS: u32 = 0x1d00_ffff;
/// The easiest target a header may state and still be accepted as an
/// anchor: four times the target Bitcoin had in November 2026.
pub const BITCOIN_ANCHOR_EASIEST_BITS: u32 = 0x1708_59cc;
/// The Bitcoin block the Go program follows Bitcoin's headers from.
pub const BITCOIN_START_HEIGHT: i64 = 975_744;
/// That block's header (Go: `bitcoinStart`). It was mined on 12 November
/// 2026 and is the first block of one of Bitcoin's 2,016-block periods.
/// Its hash is
/// 0000000000000000000123e2681e2f82acdcb9430a15eec24cc85b400691d479.
pub const BITCOIN_START_HEADER: &str = "00800820d8d0cab226457cc80a9c4fdc0aa45c33090948b566d001000000000000000000bf9072bf5d103441e0e44e084403b61cebd2303fbfa75b681273e699076b00a47aebf76a7316021700d87f1c";

/// Turns Bitcoin's compact form of a target into the number, or nothing if
/// the compact form is not a usable one.
pub fn compact_target(bits: u32) -> Option<BigUint> {
    let exponent = bits >> 24;
    let mantissa = bits & 0x007f_ffff;
    if bits & 0x0080_0000 != 0 || mantissa == 0 || !(3..=32).contains(&exponent) {
        return None;
    }
    Some(BigUint::from(mantissa) << (8 * (exponent - 3)))
}

/// Writes a target in Bitcoin's compact form, rounding exactly as Bitcoin does.
pub fn compact_from_target(target: &BigUint) -> u32 {
    let low_64 = |number: &BigUint| number.iter_u64_digits().next().unwrap_or(0);
    let mut size = target.bits().div_ceil(8);
    let mut mantissa = if size <= 3 {
        (low_64(target) << (8 * (3 - size))) as u32
    } else {
        low_64(&(target >> (8 * (size - 3)))) as u32
    };
    // The top bit of the three bytes would mark a number below nought, so a
    // value that has it set is written with one byte less precision.
    if mantissa & 0x0080_0000 != 0 {
        mantissa >>= 8;
        size += 1;
    }
    mantissa | (size as u32) << 24
}

/// The target for the first block of a new period, from the target of the
/// period that just ended and the dates of that period's first and last
/// blocks. The target moves in proportion to how long the period took
/// against two weeks, by no more than a factor of four either way, and
/// never past the easiest target. Nought for a target that is not usable.
pub fn next_bitcoin_bits(last_bits: u32, first_time: i64, last_time: i64) -> u32 {
    let took = last_time
        .wrapping_sub(first_time)
        .clamp(BITCOIN_PERIOD_SECONDS / 4, BITCOIN_PERIOD_SECONDS * 4);
    let Some(target) = compact_target(last_bits) else {
        return 0;
    };
    let mut target = target * BigUint::from(took.unsigned_abs())
        / BigUint::from(BITCOIN_PERIOD_SECONDS.unsigned_abs());
    if let Some(easiest) = compact_target(BITCOIN_EASIEST_BITS).filter(|easiest| target > *easiest)
    {
        target = easiest;
    }
    compact_from_target(&target)
}

/// Why a text is not accepted as the header of the Bitcoin block a network
/// starts from.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BitcoinHeaderError {
    #[error("a Bitcoin block header is 160 hex digits; this has {0}")]
    WrongLength(usize),
    #[error("a Bitcoin block header is 160 hex digits; this contains other characters")]
    NotHex,
    #[error("this is not a valid Bitcoin block header")]
    NotAHeader,
    #[error(
        "this header does not carry the proof of work it claims, so it is not a Bitcoin block header (check for a copying error)"
    )]
    NoProofOfWork,
    #[error(
        "this header carries far less work than a current Bitcoin block, so it is not one (its hash is {0})"
    )]
    TooLittleWork(String),
}

/// One 80-byte Bitcoin block header and what was read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitcoinHeader {
    pub raw: [u8; 80],
    /// The hash as it is worked out. Explorers show these bytes reversed.
    pub hash: [u8; 32],
    /// The hash of the block before, in the same order.
    pub prev: [u8; 32],
    pub time: i64,
    pub bits: u32,
}

impl BitcoinHeader {
    /// Reads an 80-byte header. It checks nothing but length.
    pub fn decode(raw: &[u8]) -> Option<Self> {
        let raw: [u8; 80] = raw.try_into().ok()?;
        let le_u32 =
            |at: usize| u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
        let mut prev = [0u8; 32];
        prev.copy_from_slice(&raw[4..36]);
        Some(BitcoinHeader {
            raw,
            hash: double_sha256(&raw),
            prev,
            time: i64::from(le_u32(68)),
            bits: le_u32(72),
        })
    }

    /// The hash the way Bitcoin explorers show it.
    pub fn hash_hex(&self) -> String {
        hex_lower(&reversed(&self.hash))
    }

    /// The hash of the block before, the way Bitcoin explorers show it.
    pub fn prev_hex(&self) -> String {
        hex_lower(&reversed(&self.prev))
    }

    /// Whether the header's hash, read as a number, is no larger than the
    /// target the header states.
    pub fn meets_its_target(&self) -> bool {
        compact_target(self.bits).is_some_and(|target| BigUint::from_bytes_le(&self.hash) <= target)
    }

    /// How many hashes a header with this target stands for on average:
    /// 2^256 / (target + 1), as Bitcoin counts it.
    pub fn work(&self) -> BigUint {
        match compact_target(self.bits) {
            Some(target) => (BigUint::from(1u8) << 256u32) / (target + BigUint::from(1u8)),
            None => BigUint::ZERO,
        }
    }
}

/// Checks an 80-byte Bitcoin block header given as hex and returns the
/// block's hash, as Bitcoin explorers show it, and its date.
pub fn parse_bitcoin_header(header_hex: &str) -> Result<(String, i64), BitcoinHeaderError> {
    parse_bitcoin_header_with_limit(header_hex, BITCOIN_ANCHOR_EASIEST_BITS)
}

/// The same check with the easiest target a header may state given by the
/// caller, in Bitcoin's compact form. Every network uses
/// `BITCOIN_ANCHOR_EASIEST_BITS`; another figure is for tests of the limit.
pub fn parse_bitcoin_header_with_limit(
    header_hex: &str,
    easiest_bits: u32,
) -> Result<(String, i64), BitcoinHeaderError> {
    let header_hex = lowercase_as_go(header_hex.trim());
    if header_hex.len() != 160 {
        return Err(BitcoinHeaderError::WrongLength(header_hex.len()));
    }
    let header = decode_hex(&header_hex)
        .and_then(|raw| BitcoinHeader::decode(&raw))
        .ok_or(BitcoinHeaderError::NotHex)?;
    // The header states its own target; the hash must not exceed it.
    let target = compact_target(header.bits).ok_or(BitcoinHeaderError::NotAHeader)?;
    if !header.meets_its_target() {
        return Err(BitcoinHeaderError::NoProofOfWork);
    }
    if compact_target(easiest_bits).is_some_and(|easiest| target > easiest) {
        return Err(BitcoinHeaderError::TooLittleWork(header.hash_hex()));
    }
    Ok((header.hash_hex(), header.time))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Found by an outside review (R1, finding 3). A header is counted after
    // it has been put in small letters. Go turns a capital I with a dot
    // into a plain i, one byte. Rust's own way turns it into an i and a
    // separate dot, three bytes, and the sentence the owner reads then gave
    // 161 where the Go program gives 159. The figures are the Go program's,
    // as the reviewer ran it.
    #[test]
    fn a_header_is_counted_as_the_go_program_counts_it() {
        let header = format!("{}\u{130}", "0".repeat(158));
        assert_eq!(header.len(), 160);
        let refused =
            parse_bitcoin_header_with_limit(&header, 0x1d00ffff).expect_err("not a header");
        assert_eq!(
            refused.to_string(),
            "a Bitcoin block header is 160 hex digits; this has 159"
        );
        assert_eq!(lowercase_as_go("AbC\u{130}\u{3a3}\u{212a}"), "abci\u{3c3}k");
        // A capital sigma at the end of a word: Go gives the plain small
        // sigma, where Rust's own way gives the final form.
        assert_eq!(lowercase_as_go("A\u{3a3}"), "a\u{3c3}");
        assert_eq!("A\u{3a3}".to_lowercase(), "a\u{3c2}");
    }
}
