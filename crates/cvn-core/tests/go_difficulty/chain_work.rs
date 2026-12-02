//! chain_work_test.go

use std::collections::HashSet;

use cvn_core::block::sibling_wins;
use cvn_core::chain::peer_chain_is_better;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;
use num_bigint::BigUint;

use crate::common::{
    TestChain, cvn, generate_key_pair, start_test_chain, sum_block_work, test_address,
};
use cvn_core::amount::format_units;

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what these tests check.
const DATED: i64 = 1_794_614_500;

/// Reads the vault's balance after the newest block straight from its
/// record, and fails the test if the record cannot be read (Go: vaultNow, in
/// fees_test.go).
fn vault_now(chain: &TestChain) -> i64 {
    let tip = chain.tip();
    assert!(!tip.hash.is_empty(), "the newest block could not be read");
    chain
        .chain
        .vault_units_after(tip.height)
        .unwrap_or_else(|| {
            panic!(
                "the vault's record for block #{} could not be read",
                tip.height
            )
        })
}

/// Builds a shared history to block 12 and two branches on top of it, leaving
/// the chain at block 12:
///
/// - heavy: 8 blocks one second apart, so difficulty climbs; its third block
///   carries a transfer with a fee
/// - light: 9 blocks 45 seconds apart, so difficulty stays at the minimum
///
/// light is longer; heavy holds more work.
///
/// Go: competingBranches
struct CompetingBranches {
    ancestor: Block,
    heavy: Vec<Block>,
    light: Vec<Block>,
}

/// Go: buildCompetingBranches
fn build_competing_branches(chain: &mut TestChain) -> CompetingBranches {
    let key = generate_key_pair();
    let early_miner = key.address.clone();
    let (ancestor, timestamp) = chain.build_shared_history(&early_miner, &test_address("minerA"));

    let mut heavy_time = timestamp;
    for i in 0..8 {
        heavy_time += 1;
        let mut transfers = Vec::new();
        if i == 2 {
            let spendable = chain.chain.spendable_coins(&early_miner, &HashSet::new());
            let transfer = build_signed_transfer(
                chain.network(),
                &key.private_key,
                &key.public_key,
                &test_address("recipient"),
                cvn("120.25"),
                cvn("0.5"),
                &spendable,
                DATED,
            )
            .unwrap_or_else(|error| panic!("build transfer: {error}"));
            transfers = vec![transfer];
        }
        chain.extend_test_chain(heavy_time, &test_address("minerA"), &transfers);
    }
    let heavy = chain.roll_back_to(ancestor.height);

    let mut light_time = timestamp;
    for _ in 0..9 {
        light_time += 45;
        chain.extend_test_chain(light_time, &test_address("minerB"), &[]);
    }
    let light = chain.roll_back_to(ancestor.height);

    assert!(
        heavy.len() == 8 && light.len() == 9 && heavy[0].height == 13 && light[0].height == 13,
        "branches not built as expected: {} and {} blocks",
        heavy.len(),
        light.len()
    );
    assert!(
        sum_block_work(&light) < sum_block_work(&heavy),
        "set-up: the longer branch ({}) must hold less work than the shorter ({})",
        sum_block_work(&light),
        sum_block_work(&heavy)
    );
    assert!(
        chain.tip().hash == ancestor.hash,
        "chain is not back at the shared block"
    );
    CompetingBranches {
        ancestor,
        heavy,
        light,
    }
}

/// Go: putBranchInPlace
fn put_branch_in_place(chain: &mut TestChain, branch: &[Block], ancestor: &Block) {
    chain.restore(ancestor.height, branch);
}

/// Go: workAboveAncestor
fn work_above_ancestor(chain: &TestChain, ancestor: &Block) -> u128 {
    let tip = chain.tip();
    let through_tip = chain
        .chain
        .work_through(tip.height)
        .expect("the work through the newest block is known");
    let through_ancestor = chain
        .chain
        .work_through(ancestor.height)
        .expect("the work through the shared block is known");
    through_tip - through_ancestor
}

/// Go: TestBlockWork
#[test]
fn block_work() {
    let got = cvn_core::block::block_work(&Block {
        height: 100,
        difficulty: 90_000_000,
        ..Block::default()
    });
    assert_eq!(got, 90_000_000, "block work = {got}, want its difficulty");
    let got = cvn_core::block::block_work(&Block {
        height: 1,
        difficulty: 5000,
        ..Block::default()
    });
    assert_eq!(
        got, 5000,
        "the first block's work = {got}, want its difficulty"
    );
    let got = cvn_core::block::block_work(&Block {
        height: 0,
        difficulty: 2,
        ..Block::default()
    });
    assert_eq!(
        got, 256,
        "the genesis block counts for a fixed 256, got {got}"
    );
}

/// Go: TestSameHeightRace
#[test]
fn same_height_race() {
    let low = Block {
        height: 50,
        difficulty: 70000,
        hash: "0000aaaa".to_string(),
        ..Block::default()
    };
    let mut high = Block {
        height: 50,
        difficulty: 70000,
        hash: "0000bbbb".to_string(),
        ..Block::default()
    };
    assert!(
        sibling_wins(&low, &high) && !sibling_wins(&high, &low),
        "with equal work the lower hash must win"
    );
    high.difficulty = 140_000;
    assert!(
        sibling_wins(&high, &low) && !sibling_wins(&low, &high),
        "more work must win even with the higher hash"
    );
}

/// Storing the same block twice is harmless and changes nothing.
///
/// Go: TestStoringTheSameBlockTwice
#[test]
fn storing_the_same_block_twice() {
    let mut chain = start_test_chain("devnet");
    let timestamp = chain.network().genesis_timestamp + 200;
    let block = chain.extend_test_chain(timestamp, &test_address("minerA"), &[]);
    assert!(
        !chain.store(block.clone()),
        "a block already stored was reported as newly stored"
    );
    assert!(
        chain.balance_of(&test_address("minerA")) == cvn("50") && chain.tip().hash == block.hash,
        "state changed after a repeated save: balance {}",
        format_units(chain.balance_of(&test_address("minerA")))
    );
}

/// Go: TestLongerButLighterChainIsRefused
#[test]
fn longer_but_lighter_chain_is_refused() {
    let mut chain = start_test_chain("devnet");
    let b = build_competing_branches(&mut chain);
    put_branch_in_place(&mut chain, &b.heavy, &b.ancestor);

    let peer_tip = b.light[b.light.len() - 1].height;
    assert!(
        peer_tip > chain.tip().height,
        "set-up: the offered chain must be longer than ours"
    );
    let (_, wins) = chain.measure_candidate_branch(
        &b.light,
        b.ancestor.height,
        &b.ancestor.hash,
        peer_tip,
        work_above_ancestor(&chain, &b.ancestor),
    );
    assert!(!wins, "a longer chain with less work was preferred to ours");
}

/// Go: TestShorterButHeavierChainIsAccepted
#[test]
fn shorter_but_heavier_chain_is_accepted() {
    let mut chain = start_test_chain("devnet");
    let b = build_competing_branches(&mut chain);
    put_branch_in_place(&mut chain, &b.light, &b.ancestor);

    let peer_tip = b.heavy[b.heavy.len() - 1].height;
    let (_, wins) = chain.measure_candidate_branch(
        &b.heavy,
        b.ancestor.height,
        &b.ancestor.hash,
        peer_tip,
        work_above_ancestor(&chain, &b.ancestor),
    );
    assert!(wins, "a shorter chain with more work was not preferred");
}

/// Go: TestTamperedBranchesEarnNoWork
#[test]
fn tampered_branches_earn_no_work() {
    let mut chain = start_test_chain("devnet");
    let b = build_competing_branches(&mut chain);
    put_branch_in_place(&mut chain, &b.light, &b.ancestor);
    let peer_tip = b.heavy[b.heavy.len() - 1].height;
    let to_beat = work_above_ancestor(&chain, &b.ancestor);

    let mut inflated = b.heavy.clone();
    inflated[0].difficulty *= 1000; // claims far more work than its hash shows
    let (work, wins) = chain.measure_candidate_branch(
        &inflated,
        b.ancestor.height,
        &b.ancestor.hash,
        peer_tip,
        to_beat,
    );
    assert!(
        !wins && work == 0,
        "a block claiming a difficulty its hash does not meet was counted (work {work})"
    );

    let detached = b.heavy[1..].to_vec(); // first block missing: does not attach
    let (work, wins) = chain.measure_candidate_branch(
        &detached,
        b.ancestor.height,
        &b.ancestor.hash,
        peer_tip,
        to_beat,
    );
    assert!(
        !wins && work == 0,
        "a branch that does not attach to the shared block was counted (work {work})"
    );

    let mut edited = b.heavy.clone();
    edited[0].timestamp += 1; // contents no longer match the hash
    let (work, wins) = chain.measure_candidate_branch(
        &edited,
        b.ancestor.height,
        &b.ancestor.hash,
        peer_tip,
        to_beat,
    );
    assert!(
        !wins && work == 0,
        "a block whose contents do not match its hash was counted (work {work})"
    );
}

/// Go: TestSwitchingChainsMovesCoinsCorrectly
#[test]
fn switching_chains_moves_coins_correctly() {
    let mut chain = start_test_chain("devnet");
    let b = build_competing_branches(&mut chain);

    put_branch_in_place(&mut chain, &b.light, &b.ancestor);
    assert!(
        chain.balance_of(&test_address("minerB")) == cvn("450")
            && chain.balance_of(&test_address("recipient")) == 0
            && chain.balance_of(&test_address("minerA")) == cvn("100"),
        "on the light branch: B={} recipient={} A={} units",
        chain.balance_of(&test_address("minerB")),
        chain.balance_of(&test_address("recipient")),
        chain.balance_of(&test_address("minerA"))
    );
    let light_work = chain.chain.total_work();

    // Switch the way a re-sync does: take our blocks off, apply the peer's.
    let removed = chain.roll_back_to(b.ancestor.height);
    for block in &b.heavy {
        assert!(
            chain.validates(block) && chain.store(block.clone()),
            "block #{} of the heavier branch was refused",
            block.height
        );
    }

    assert_eq!(
        removed.len(),
        b.light.len(),
        "{} blocks were taken off, want {}",
        removed.len(),
        b.light.len()
    );
    assert!(
        chain.tip().hash == b.heavy[b.heavy.len() - 1].hash,
        "tip is not the heavier branch's tip"
    );
    assert!(
        chain.chain.total_work() > light_work,
        "total work did not rise after switching to the heavier branch"
    );
    // Miner A: blocks 11 and 12 plus eight more, plus the 0.5 fee. (The vault
    // is in the sum for anything a block left unclaimed; here it is empty.)
    // Every fee is its miner's, so the whole 500.5 is miner A's and the
    // vault holds nothing.
    assert!(
        chain.balance_of(&test_address("minerA")) == cvn("500.5") && vault_now(&chain) == 0,
        "after the switch miner A has {} CVN and the vault {}; want 500.5 and nothing",
        format_units(chain.balance_of(&test_address("minerA"))),
        format_units(vault_now(&chain))
    );
    assert!(
        chain.balance_of(&test_address("minerA")) + chain.vault_units() == cvn("500.5")
            && chain.balance_of(&test_address("minerB")) == 0
            && chain.balance_of(&test_address("recipient")) == cvn("120.25"),
        "after the switch: A+vault={} B={} recipient={}; want 500.5, 0, 120.25",
        format_units(chain.balance_of(&test_address("minerA")) + chain.vault_units()),
        format_units(chain.balance_of(&test_address("minerB"))),
        format_units(chain.balance_of(&test_address("recipient")))
    );
}

/// Go: TestFailedSwitchPutsOurBlocksBack
#[test]
fn failed_switch_puts_our_blocks_back() {
    let mut chain = start_test_chain("devnet");
    let b = build_competing_branches(&mut chain);
    put_branch_in_place(&mut chain, &b.light, &b.ancestor);
    let (tip_before, work_before) = (chain.tip(), chain.chain.total_work());

    let removed = chain.roll_back_to(b.ancestor.height);
    chain.store(b.heavy[0].clone());
    chain.store(b.heavy[1].clone());
    // The third block of the new branch pays its miner 60 CVN: invalid.
    let bad = chain.mine_test_block(
        b.heavy[1].timestamp + 1,
        &test_address("minerA"),
        &[],
        cvn("60"),
    );
    let stored = chain.store(bad);
    let worse = chain.chain.total_work() < work_before;
    chain.restore(b.ancestor.height, &removed);

    assert!(!stored, "a block paying itself 60 CVN was stored");
    assert!(
        worse,
        "set-up: the half-applied branch should hold less work than what we gave up"
    );
    assert!(
        chain.tip().hash == tip_before.hash && chain.chain.total_work() == work_before,
        "our previous chain was not put back exactly"
    );
    assert!(
        chain.balance_of(&test_address("minerB")) == cvn("450")
            && chain.balance_of(&test_address("minerA")) == cvn("100")
            && chain.balance_of(&test_address("recipient")) == 0,
        "balances after putting our chain back: B={} A={} recipient={} units",
        chain.balance_of(&test_address("minerB")),
        chain.balance_of(&test_address("minerA")),
        chain.balance_of(&test_address("recipient"))
    );
}

/// Go: TestPeerComparison
#[test]
fn peer_comparison() {
    let (more, less) = (BigUint::from(900u32), BigUint::from(700u32));
    // Our own work is a plain number in Rust, so each figure is given twice:
    // once as the other node's work and once as ours.
    let (our_more, our_less) = (900u128, 700u128);
    assert!(
        peer_chain_is_better(8, Some(&more), 9, our_less),
        "a peer with more work but fewer blocks should be preferred"
    );
    assert!(
        !peer_chain_is_better(9, Some(&less), 8, our_more),
        "a peer with more blocks but less work should not be preferred"
    );
    assert!(
        peer_chain_is_better(9, None, 8, our_more) && !peer_chain_is_better(8, None, 9, our_less),
        "a peer that reports no work (older software) must be judged by height"
    );
    assert!(
        !peer_chain_is_better(0, Some(&more), 8, our_less),
        "a peer that did not answer was preferred"
    );
}
