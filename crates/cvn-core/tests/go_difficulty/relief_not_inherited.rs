//! relief_not_inherited_test.go

use cvn_core::difficulty::BlockSummary;
use cvn_core::network::{PowAlgorithm, PowEra};

use crate::common::{start_test_chain_with, test_address};

/// A real chain, mined and validated block by block, with a late block in it:
/// every block is accepted, and each block's difficulty is what the rule
/// gives when asked afresh.
///
/// Go: TestAChainWithALateBlockValidates
#[test]
fn a_chain_with_a_late_block_validates() {
    // The chain starts well above the lowest difficulty it may have. On the
    // usual test settings a chain is mined at the lowest difficulty there
    // is, and a late block cannot be made easier than that: every block then
    // carries the same figure whatever the rule makes of the gap, and this
    // test could not tell a right rule from a wrong one. (It was written
    // that way at first.)
    const LOWEST: i64 = 16;
    const START: i64 = 4096;
    let mut chain = start_test_chain_with("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::Sha256,
            min_difficulty: LOWEST,
            start_difficulty: 0,
        }];
        network.initial_difficulty = START;
    });
    let mut timestamp = chain.network().genesis_timestamp + 100;
    for _ in 0..64 {
        timestamp += 45;
        chain.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let on_time = chain.tip();
    timestamp += 1200; // twenty minutes without a block
    let late = chain.extend_test_chain(timestamp, &test_address("miner"), &[]);
    let mut after = Vec::new();
    for gap in [45, 400, 45, 45] {
        timestamp += gap;
        after.push(chain.extend_test_chain(timestamp, &test_address("miner"), &[]));
    }

    // The chain must show what the test is about: a late block is made
    // easier, and the block after it is not.
    assert!(
        late.difficulty * 2 <= on_time.difficulty,
        "set-up: the block twenty minutes late carries difficulty {} after one at {}; it should have been made easier by half at least",
        late.difficulty,
        on_time.difficulty
    );
    assert!(
        after[0].difficulty * 2 > on_time.difficulty,
        "the block after the late one carries difficulty {}, where the chain stood at {} before the late block: the late block's relief was passed on",
        after[0].difficulty,
        on_time.difficulty
    );
    // A block 400 seconds late is compared with what the very same block
    // would have needed on time. Comparing it with the block before is not
    // enough: a block on time comes out a little lower than its parent here
    // too, the chain being behind its schedule.
    let had_it_been_on_time = chain.chain.network().next_difficulty(
        &chain.chain,
        &BlockSummary::from(&after[0]),
        after[0].timestamp + 45,
    );
    assert!(
        after[1].difficulty * 2 <= had_it_been_on_time,
        "set-up: the block 400 seconds late carries difficulty {}, and on time it would have carried {had_it_been_on_time}; it should have been made easier by half at least",
        after[1].difficulty
    );
    assert!(
        after[2].difficulty > after[1].difficulty,
        "the block after the one 400 seconds late carries difficulty {} after one at {}: the relief was passed on",
        after[2].difficulty,
        after[1].difficulty
    );

    // Go empties the table of what it remembered (resetUnrelievedCache). The
    // Rust rule remembers nothing, so there is nothing to empty.
    let tip = chain.tip();
    for height in (61..=tip.height).rev() {
        let block = chain.chain.block_at(height).expect("block is held").clone();
        let parent = chain
            .chain
            .block_at(height - 1)
            .expect("parent is held")
            .clone();
        // Go's CalculateNextDifficulty(parent, date) for a block that is not
        // the newest is the rule asked of the network with the parent given.
        let want = chain.chain.network().next_difficulty(
            &chain.chain,
            &BlockSummary::from(&parent),
            block.timestamp,
        );
        assert_eq!(
            block.difficulty, want,
            "block {height} carries difficulty {}; asked afresh the rule gives {want}",
            block.difficulty
        );
        assert!(
            block.difficulty > LOWEST,
            "block {height} sits at the lowest difficulty there is ({}), where a late block shows nothing",
            block.difficulty
        );
    }
}
