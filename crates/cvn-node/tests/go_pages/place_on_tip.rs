//! From `place_on_tip_test.go`: `TestOnlyOneOfManyBlocksOfferedAtOnceIsPlaced`,
//! in full (the other test of the file does not ask the balances).

use std::sync::{Arc, Barrier};

use crate::common::{cvn, generate_key_pair};
use crate::helpers::recount;
use crate::node::start_test_node;

/// Many blocks offered for the same place at the same moment: exactly one is
/// stored, and what the chain holds afterwards adds up.
///
/// Go: TestOnlyOneOfManyBlocksOfferedAtOnceIsPlaced
#[test]
fn only_one_of_many_blocks_offered_at_once_is_placed() {
    let mut mined = start_test_node("devnet");
    let miner = generate_key_pair().address.trim().to_string();
    let date = mined.network().genesis_timestamp + 45;

    const OFFERED: usize = 16;
    let blocks: Vec<_> = (0..OFFERED)
        .map(|i| mined.mine_test_block(date + i as i64, &miner, &[], 0))
        .collect();
    let begin = Arc::new(Barrier::new(OFFERED));
    let keeper = mined.node.keeper.clone();
    let placed: usize = std::thread::scope(|together| {
        let workers: Vec<_> = blocks
            .iter()
            .map(|block| {
                let (begin, keeper) = (Arc::clone(&begin), keeper.clone());
                together.spawn(move || {
                    begin.wait();
                    usize::from(keeper.place_on_tip(block))
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .sum()
    });
    assert!(
        placed == 1,
        "{placed} of {OFFERED} blocks offered for one place were stored; exactly one should be"
    );
    let height = mined.tip().height;
    assert!(
        height == 1,
        "the chain is at block #{height} after one block was placed"
    );
    recount(&mined);
    let held = keeper.balances.of(&miner).unwrap_or(0);
    assert!(
        held == cvn("50"),
        "the miner is counted {} CVN after one block; it should be 50",
        cvn_core::amount::format_units(held)
    );
}
