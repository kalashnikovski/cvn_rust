//! audit_launch_test.go

use cvn_core::difficulty::{HEARTBEAT_LAUNCH_BLOCKS, HEARTBEAT_MIN_DIFFICULTY};

use crate::common::{NOW, start_test_chain_with, test_address};

/// Audit finding: the difficulty of the first blocks followed the dates
/// written on them. The genesis block is dated by a Bitcoin miner's clock,
/// and the first miner chooses the dates of the first blocks, so either could
/// make the next block look hours late and drop its difficulty to the
/// minimum. During the launch window dates give no relief and difficulty
/// does not go below the starting value.
///
/// Go: TestLaunchDifficultyCannotBeTalkedDown
#[test]
fn launch_difficulty_cannot_be_talked_down() {
    const START: i64 = 2 * HEARTBEAT_MIN_DIFFICULTY;
    let mut chain = start_test_chain_with("devnet", |network| {
        network.initial_difficulty = START;
        // Dated three days back, so that the late blocks below are still in
        // the past by the chain's clock. (Go reads the machine's clock here;
        // the chain's own clock is used, as the rules for the tests say.)
        network.genesis_timestamp = NOW - 3 * 24 * 3600;
    });
    let genesis = chain.tip();

    // The Bitcoin block was dated an hour before anyone could start mining.
    for late in [60, 20 * 60, 60 * 60, 2 * 24 * 3600] {
        let got = chain.chain.next_difficulty(genesis.timestamp + late);
        assert_eq!(
            got, START,
            "a first block dated {late} seconds after the anchor needs difficulty {got}, want the starting {START}"
        );
    }

    // The first miner dates block 1 a second after the anchor, long before
    // the real time, so that block 2 looks most of a day late.
    chain.extend_test_chain(genesis.timestamp + 1, &test_address("first"), &[]);
    let week_later = genesis.timestamp + 20 * 3600;
    let got = chain.chain.next_difficulty(week_later);
    assert!(
        got >= START,
        "after a backdated first block, the second needs difficulty {got}: below the starting {START}"
    );
    // Nor does it help on the block after that, where the long gap shows up
    // as a slow block.
    chain.extend_test_chain(week_later, &test_address("first"), &[]);
    let got = chain.chain.next_difficulty(week_later + 45);
    assert!(
        got >= START,
        "the third block needs difficulty {got}: below the starting {START}"
    );

    // Difficulty can still rise during the window when blocks come fast.
    let mut timestamp = week_later;
    for _height in 3..=HEARTBEAT_LAUNCH_BLOCKS {
        timestamp += 5;
        chain.extend_test_chain(timestamp, &test_address("first"), &[]);
    }
    let tip = chain.tip();
    assert!(
        tip.height == HEARTBEAT_LAUNCH_BLOCKS && tip.difficulty > START,
        "block {} has difficulty {}; fast blocks should have raised it above {START}",
        tip.height,
        tip.difficulty
    );

    // After the window relief for a late block comes back, one halving more
    // per block (see TestReliefReturnsGraduallyAfterTheLaunchWindow): the
    // first block after it, however late, earns one.
    let after_window = chain.chain.next_difficulty(tip.timestamp + 3 * 3600);
    assert!(
        after_window < tip.difficulty && after_window >= tip.difficulty / 5,
        "the first block after the launch window, hours late, needs difficulty {after_window}; the parent had {}, and it should have fallen by about half and no more",
        tip.difficulty
    );
}
