//! From `place_on_tip_test.go`: both tests.
//!
//! One check is left out of the first, because the Rust node gives a test no
//! way to say that a pass is changing the chain: `Keeper::set_changing` (the
//! Go `IsSyncingActive`) and `Keeper::pause_for_chain_change` are private to
//! the crate. It is the part under "While chains are being compared" below.

use std::sync::{Arc, Barrier};

use crate::common::{cvn, generate_key_pair};
use crate::node::start_test_node;

fn address_for_placing_tests() -> String {
    generate_key_pair().address.trim().to_string()
}

/// Every block added one at a time is checked and stored with the chain held
/// still. These are the cases that matter: the block that fits, the block
/// whose parent is no longer the newest, and the block that arrives while
/// chains are being compared.
///
/// Go: TestABlockIsPlacedOnlyOnTheNewestBlock
#[test]
fn a_block_is_placed_only_on_the_newest_block() {
    let mut mined = start_test_node("devnet");
    let miner = address_for_placing_tests();
    let date = mined.network().genesis_timestamp + 45;
    let keeper = mined.node.keeper.clone();

    let first = mined.mine_test_block(date, &miner, &[], 0);
    assert!(
        keeper.place_on_tip(&first),
        "a valid block on the newest block was refused"
    );
    assert!(
        mined.tip().hash == first.hash,
        "the block was accepted and is not the newest block"
    );
    // The same block again has nowhere to go: its parent is one back.
    assert!(
        !keeper.place_on_tip(&first),
        "a block was placed a second time"
    );

    // Two blocks made on the same parent, as two miners (or a miner and a
    // neighbour) make them: the first to arrive is placed, and the second,
    // which was checked against a newest block that has since changed, is
    // not stored on top of it.
    let second = mined.mine_test_block(date + 45, &miner, &[], 0);
    let rival = mined.mine_test_block(date + 46, &miner, &[], 0);
    assert!(
        keeper.place_on_tip(&second),
        "the first of two blocks on one parent was refused"
    );
    assert!(
        !keeper.place_on_tip(&rival),
        "a block was stored on a parent that is no longer the newest block"
    );
    let tip = mined.tip();
    assert!(
        tip.height == 2 && tip.hash == second.hash,
        "the newest block is #{} {:.16}; it should be #2 {:.16}",
        tip.height,
        tip.hash,
        second.hash
    );

    // While chains are being compared nothing is placed, and the node
    // remembers that a block came, so that it looks again afterwards.
    let third = mined.mine_test_block(date + 90, &miner, &[], 0);
    // Left out: with a pass changing the chain (Go: `IsSyncingActive` set to
    // 1, and `blockMissedDuringPass` set to 0 before), the block is not
    // placed, and `blockMissedDuringPass` is 1 afterwards; the test then
    // sets both back to 0. The Rust node has no way to make a test say that
    // a pass is changing the chain.
    assert!(
        keeper.place_on_tip(&third),
        "the block was refused once the comparison had ended"
    );
}

/// Many blocks offered for the same place at the same moment: exactly one is
/// stored, and what the chain holds afterwards adds up.
///
/// Go: TestOnlyOneOfManyBlocksOfferedAtOnceIsPlaced
#[test]
fn only_one_of_many_blocks_offered_at_once_is_placed() {
    let mut mined = start_test_node("devnet");
    let miner = address_for_placing_tests();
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
    assert_eq!(
        placed, 1,
        "{placed} of {OFFERED} blocks offered for one place were stored; exactly one should be"
    );
    let height = mined.tip().height;
    assert_eq!(
        height, 1,
        "the chain is at block #{height} after one block was placed"
    );
    let held = mined.balance_of(&miner);
    assert_eq!(
        held,
        cvn("50"),
        "the miner is counted {held} units after one block; it should be 50 CVN"
    );
}
