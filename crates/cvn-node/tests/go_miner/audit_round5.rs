//! Go: audit_round5_test.go (TestMinersClaimALateBlockHalvingAsEarlyAsAllowed).

use cvn_core::difficulty::{
    BlockSummary, ChainHistory, HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS, HEARTBEAT_STALL_AFTER_SECONDS,
    HEARTBEAT_STALL_STEP_SECONDS, HEARTBEAT_TARGET_SECONDS,
};
use cvn_node::miner::{MINER_CLOCK_MARGIN, miner_block_date, must_wait_for_clock};

use crate::common::start_test_chain;

/// Blocks that are only a height, a date, a difficulty and the names that
/// link them, which is all the difficulty rule reads.
struct PlainChain(Vec<BlockSummary>);

impl ChainHistory for PlainChain {
    fn summary_at(&self, height: i64) -> Option<BlockSummary> {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.0.get(at))
            .cloned()
    }
}

/// Writes blocks 1..count after the first block, one every 45 seconds at the
/// given difficulty, with no proof of work (Go: `storePlainBlocks`, which
/// writes them into the database; the difficulty rule only reads heights,
/// dates and difficulties).
fn store_plain_blocks(first: BlockSummary, count: i64, difficulty: i64) -> PlainChain {
    let mut blocks = vec![first];
    for height in 1..=count {
        let parent = blocks.last().expect("a parent").clone();
        let timestamp = parent.timestamp + HEARTBEAT_TARGET_SECONDS;
        blocks.push(BlockSummary {
            height: parent.height + 1,
            timestamp,
            difficulty,
            hash: format!(
                "{:064x}",
                parent.height + 1 + difficulty * 1_000_003 + timestamp * 7919
            ),
            prev_hash: parent.hash,
        });
        assert_eq!(blocks.len() as i64, height + 1);
    }
    PlainChain(blocks)
}

/// Round 5, finding 1: a block may be dated two minutes ahead of the clock,
/// and a block dated six minutes after its parent is mined at half
/// difficulty, so a miner who dates ahead reaches the halving two minutes
/// before one who does not. Every miner now dates ahead for that purpose
/// alone, and only as far as a miner will go.
///
/// Go: TestMinersClaimALateBlockHalvingAsEarlyAsAllowed
#[test]
fn miners_claim_a_late_block_halving_as_early_as_allowed() {
    let chain = start_test_chain("devnet");
    let network = chain.network();
    let history = store_plain_blocks(BlockSummary::from(&chain.tip()), 70, 10_000_000);
    let tip = history.0.last().expect("the last block").clone();
    let difficulty_at = |tip: &BlockSummary| {
        let (history, tip) = (&history, tip.clone());
        move |date: i64| network.next_difficulty(history, &tip, date)
    };
    // How far ahead a miner will date.
    let reach = HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS - MINER_CLOCK_MARGIN;

    // (name, seconds by the clock since the tip's date, the date chosen as
    // seconds after the tip's date)
    let cases = [
        ("a minute after the tip", 60, 60),
        (
            "just too early to reach six minutes",
            HEARTBEAT_STALL_AFTER_SECONDS - reach - 1,
            HEARTBEAT_STALL_AFTER_SECONDS - reach - 1,
        ),
        (
            "the first moment six minutes can be reached",
            HEARTBEAT_STALL_AFTER_SECONDS - reach,
            HEARTBEAT_STALL_AFTER_SECONDS,
        ),
        (
            "between the first halving and the second",
            HEARTBEAT_STALL_AFTER_SECONDS + 20,
            HEARTBEAT_STALL_AFTER_SECONDS + 20,
        ),
        (
            "the first moment the second halving can be reached",
            HEARTBEAT_STALL_AFTER_SECONDS + HEARTBEAT_STALL_STEP_SECONDS - reach,
            HEARTBEAT_STALL_AFTER_SECONDS + HEARTBEAT_STALL_STEP_SECONDS,
        ),
        ("the tip is dated ahead of the clock", -30, 1),
    ];
    for (name, since_tip, want_after_tip) in cases {
        let now = tip.timestamp + since_tip;
        let got = miner_block_date(tip.timestamp, now, difficulty_at(&tip));
        assert_eq!(
            got,
            tip.timestamp + want_after_tip,
            "{name}: block dated {} s after the tip, want {want_after_tip}",
            got - tip.timestamp
        );
        assert!(
            got <= now + reach,
            "{name}: block dated {} s ahead of the clock, further than a miner goes ({reach})",
            got - now
        );
        assert!(
            !(must_wait_for_clock(got, now) && since_tip >= 0),
            "{name}: the miner would have to wait to use the date it chose"
        );
    }

    // In the first blocks of a chain no relief is given, so no date is
    // moved ahead: it would gain nothing.
    let early = history.summary_at(5).expect("block 5");
    let got = miner_block_date(
        early.timestamp,
        early.timestamp + 300,
        difficulty_at(&early),
    );
    assert_eq!(
        got,
        early.timestamp + 300,
        "in the launch window a block was dated {} s after its parent, want the true 300",
        got - early.timestamp
    );
}
