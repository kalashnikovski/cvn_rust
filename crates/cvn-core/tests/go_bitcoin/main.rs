//! The Go program's tests of following Bitcoin's headers, translated one
//! for one (see `TRANSLATING.md` beside this folder for the rules).
//!
//! The Go file is `E:\cvn_node\node\bitcoin_headers_test.go`. Three of its
//! tests are of `bitcoinHeaderChain`, which is the Rust
//! `cvn_core::bitcoin_chain`:
//!
//! - `TestBitcoinHeadersAreFollowedAndCounted`: in full.
//! - `TestBitcoinHeadersThatBreakTheRulesAreRefused`: in full.
//! - `TestBitcoinBranchWithMoreWorkIsKept`: in full.
//!
//! Its other tests are not here:
//!
//! - `TestBitcoinTargetChangesAsBitcoinsDoes`,
//!   `TestBitcoinStartingBlockIsWhatItSays` and
//!   `TestScheduledNetworksStartAfterTheFixedBitcoinBlock` are of single
//!   headers and of the networks' settings, and were translated with the
//!   rules.
//! - `TestHeadersComeFromTheBitcoinNetwork`,
//!   `TestExplorersFillInWhenTheBitcoinNetworkDoesNot` and
//!   `TestNodeFollowsBitcoinToItsAnchorAndStarts` need the fetching of
//!   headers and the wait for a network's first block, which are not
//!   ported yet.
//!
//! Two things are reached another way than in Go. The Go helper gives each
//! made-up header a random number where a block's transactions are summed
//! up, and dates the first one twenty hours before the machine's clock;
//! here the number is counted up and the clock is one moment fixed in the
//! test, which is handed to the chain as the Go test hands it `time.Now()`.
//! And the Go tests change Bitcoin's figures in the program's variables,
//! where here the figures are handed to the chain.

use std::sync::atomic::{AtomicU64, Ordering};

use cvn_core::bitcoin::BitcoinHeader;
use cvn_core::bitcoin_chain::{BitcoinFigures, BitcoinHeaderChain, FollowingError};

/// Go: `testEasyBits`.
const TEST_EASY_BITS: u32 = 0x207f_ffff;

/// The moment the tests take for now.
const NOW: i64 = 1_800_000_000;

/// The small Bitcoin of the Go tests: a period of eight blocks, which are
/// meant to take ten minutes each.
fn figures() -> BitcoinFigures {
    BitcoinFigures {
        period_blocks: 8,
        period_seconds: 8 * 600,
        easiest_bits: TEST_EASY_BITS,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode(raw: &[u8]) -> BitcoinHeader {
    BitcoinHeader::decode(raw).expect("a header of 80 bytes")
}

/// Makes a header on `prev`, dated `when`, stating `bits`, that meets its
/// target or does not, as asked (Go: `mineTestHeader`).
fn mine_test_header(prev: [u8; 32], when: i64, bits: u32, meets: bool) -> Vec<u8> {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let mut raw = vec![0u8; 80];
    raw[0] = 1;
    raw[4..36].copy_from_slice(&prev);
    let made = MADE.fetch_add(1, Ordering::SeqCst) + 1;
    raw[36..44].copy_from_slice(&made.to_le_bytes());
    raw[68..72].copy_from_slice(&(when as u32).to_le_bytes());
    raw[72..76].copy_from_slice(&bits.to_le_bytes());
    for nonce in 0u32.. {
        raw[76..80].copy_from_slice(&nonce.to_le_bytes());
        if decode(&raw).meets_its_target() == meets {
            break;
        }
    }
    raw
}

/// A made-up Bitcoin whose starting block is at height 800 (Go:
/// `testBitcoin`).
#[derive(Clone)]
struct TestBitcoin {
    start: i64,
    headers: Vec<Vec<u8>>,
}

/// A small Bitcoin holding just its starting block (Go: `useSmallBitcoin`).
fn use_small_bitcoin() -> TestBitcoin {
    let first = mine_test_header([0u8; 32], NOW - 20 * 3600, TEST_EASY_BITS, true);
    TestBitcoin {
        start: 800,
        headers: vec![first],
    }
}

impl TestBitcoin {
    fn at(&self, height: i64) -> &[u8] {
        &self.headers[(height - self.start) as usize]
    }

    fn all(&self) -> Vec<Vec<u8>> {
        self.headers.clone()
    }

    /// The target Bitcoin's rules give the next block (Go: `nextBits`).
    fn next_bits(&self) -> u32 {
        let figures = figures();
        let last = decode(self.headers.last().unwrap());
        if (self.start + self.headers.len() as i64) % figures.period_blocks != 0 {
            return last.bits;
        }
        let first = decode(&self.headers[self.headers.len() - figures.period_blocks as usize]);
        figures.next_bits(last.bits, first.time, last.time)
    }

    /// Mines `count` more blocks, `spacing` seconds apart (Go: `grow`).
    fn grow(mut self, count: usize, spacing: i64) -> Self {
        for _ in 0..count {
            let last = decode(self.headers.last().unwrap());
            let bits = self.next_bits();
            self.headers
                .push(mine_test_header(last.hash, last.time + spacing, bits, true));
        }
        self
    }

    /// A second chain sharing this one's blocks up to `height` (Go:
    /// `branchAt`).
    fn branch_at(&self, height: i64) -> Self {
        TestBitcoin {
            start: self.start,
            headers: self.headers[..=(height - self.start) as usize].to_vec(),
        }
    }

    /// A chain that has followed nothing but the starting block (Go:
    /// `followed`).
    fn followed(&self) -> BitcoinHeaderChain {
        BitcoinHeaderChain::new(figures(), self.start, &hex(&self.headers[0]))
            .expect("the starting block")
    }
}

/// Go: TestBitcoinHeadersAreFollowedAndCounted
///
/// Thirty headers that follow the starting block are taken and counted, so
/// that the fifteenth is block 815, and shown again they change nothing.
#[test]
fn bitcoin_headers_are_followed_and_counted() {
    let bitcoin = use_small_bitcoin().grow(30, 60);
    let mut chain = bitcoin.followed();
    let (added, wrong) = chain.offer(&bitcoin.all()[1..], NOW);
    assert!(
        wrong.is_none() && added == 30 && chain.tip_height() == 830,
        "30 good headers: added {added}, tip {}, err {wrong:?}",
        chain.tip_height()
    );
    assert_eq!(
        chain.header_at(815),
        Some(hex(bitcoin.at(815))),
        "the header counted as block 815 is not the fifteenth after the starting block"
    );
    assert!(
        chain.header_at(831).is_none(),
        "a header was given for a height not reached"
    );
    // The blocks came a minute apart instead of ten, so the target must
    // have tightened at each change: this run really did exercise the rule.
    let (early, late) = (decode(bitcoin.at(801)), decode(bitcoin.at(829)));
    assert!(
        early.bits == TEST_EASY_BITS && late.bits != TEST_EASY_BITS,
        "the target should have changed across three periods: {:08x} then {:08x}",
        early.bits,
        late.bits
    );
    // Shown the same headers again, nothing changes.
    let (added, wrong) = chain.offer(&bitcoin.all()[1..], NOW);
    assert!(
        wrong.is_none() && added == 0,
        "headers already held: added {added}, err {wrong:?}"
    );
}

/// Go: TestBitcoinHeadersThatBreakTheRulesAreRefused
///
/// A header that states the wrong target, does not carry its work, is
/// dated before the blocks it follows or far ahead of the clock, or
/// follows nothing known, is refused, each with its own words. A real
/// block offered as standing at another height leads nowhere. And of a
/// good header followed by a bad one, the good one counts.
#[test]
fn bitcoin_headers_that_break_the_rules_are_refused() {
    let bitcoin = use_small_bitcoin().grow(15, 60); // tip 815; block 816 begins a period
    let last = decode(bitcoin.at(815));
    let start = || {
        let mut chain = bitcoin.followed();
        let (_, wrong) = chain.offer(&bitcoin.all()[1..], NOW);
        assert!(wrong.is_none(), "{wrong:?}");
        chain
    };
    let refused = |name: &str, header: Vec<u8>, want: &str| {
        let mut chain = start();
        let (added, wrong) = chain.offer(&[header], NOW);
        let Some(wrong) = wrong else {
            panic!("{name}: added {added}, and nothing was said to be wrong");
        };
        assert!(
            added == 0 && chain.tip_height() == 815,
            "{name}: added {added}, err {wrong}"
        );
        assert!(
            wrong.to_string().contains(want),
            "{name}: refused, but for another reason: {wrong}"
        );
    };
    let right = bitcoin.next_bits();
    assert_ne!(
        right, last.bits,
        "this test needs a change of target at block 816"
    );
    refused(
        "the old target kept where the rules change it",
        mine_test_header(last.hash, last.time + 60, last.bits, true),
        "states a target",
    );
    refused(
        "a hash that does not meet its target",
        mine_test_header(last.hash, last.time + 60, right, false),
        "does not carry the work",
    );
    refused(
        "a date before the blocks it follows",
        mine_test_header(last.hash, last.time - 600, right, true),
        "dated no later",
    );
    refused(
        "a date far in the future",
        mine_test_header(last.hash, NOW + 3 * 60 * 60, right, true),
        "ahead of this computer's clock",
    );
    let mut elsewhere = [0u8; 32];
    elsewhere[..3].copy_from_slice(&[1, 2, 3]);
    refused(
        "a header that follows nothing known",
        mine_test_header(elsewhere, last.time + 60, right, true),
        "do not connect",
    );

    // The case all this exists for: a real block offered as standing at
    // another height. Blocks 817 and on, without 816, lead nowhere.
    let longer = bitcoin.branch_at(815).grow(5, 60);
    let mut chain = start();
    let (added, wrong) = chain.offer(&longer.all()[17..], NOW);
    assert!(
        wrong == Some(FollowingError::DoNotConnect) && added == 0,
        "headers with one left out were taken: added {added}, err {wrong:?}"
    );
    // A good header followed by a bad one: the good one counts, the bad
    // one and everything after it does not.
    let good = longer.at(816).to_vec();
    let good_header = decode(&good);
    let bad = mine_test_header(
        good_header.hash,
        good_header.time + 60,
        good_header.bits,
        false,
    );
    let (added, wrong) = chain.offer(&[good, bad, longer.at(818).to_vec()], NOW);
    assert!(
        wrong.is_some() && added == 1 && chain.tip_height() == 816,
        "a good header then a bad one: added {added}, tip {}, err {wrong:?}",
        chain.tip_height()
    );
}

/// Go: TestBitcoinBranchWithMoreWorkIsKept
///
/// Where Bitcoin has two branches, the node keeps the one with more work,
/// and forgets the blocks of the one it dropped.
#[test]
fn bitcoin_branch_with_more_work_is_kept() {
    let bitcoin = use_small_bitcoin().grow(12, 600); // tip 812
    let mut chain = bitcoin.followed();
    let (_, wrong) = chain.offer(&bitcoin.all()[1..], NOW);
    assert!(wrong.is_none(), "{wrong:?}");
    // A branch from block 806 that is shorter than what is held: not taken.
    let branch = bitcoin.branch_at(806).grow(4, 600); // tip 810
    let (added, wrong) = chain.offer(&branch.all()[7..], NOW);
    assert!(
        wrong.is_none() && added == 0,
        "a shorter branch: added {added}, err {wrong:?}"
    );
    assert_eq!(
        chain.header_at(810),
        Some(hex(bitcoin.at(810))),
        "a shorter branch replaced the chain"
    );
    // Grown past it, the branch is the chain, and block 810 is now its own.
    let branch = branch.grow(5, 600); // tip 815
    let (added, wrong) = chain.offer(&branch.all()[7..], NOW);
    assert!(
        wrong.is_none() && added == 3 && chain.tip_height() == 815,
        "a longer branch: added {added}, tip {}, err {wrong:?}",
        chain.tip_height()
    );
    assert_eq!(
        chain.header_at(810),
        Some(hex(branch.at(810))),
        "the chain still holds the block Bitcoin dropped"
    );
    // The dropped blocks are forgotten: headers built on them lead nowhere.
    let dropped = decode(bitcoin.at(812));
    let orphan = mine_test_header(dropped.hash, dropped.time + 600, dropped.bits, true);
    let (_, wrong) = chain.offer(&[orphan], NOW);
    assert_eq!(
        wrong,
        Some(FollowingError::DoNotConnect),
        "a header on a dropped block"
    );
}
