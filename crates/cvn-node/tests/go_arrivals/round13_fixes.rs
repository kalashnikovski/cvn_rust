//! From `round13_fixes_test.go`: the three tests that ask `blockCarriesBadWork`
//! or hand a block to `placeWireBlock`. `go_pass\round13_fixes.rs` has two of
//! them with those steps left out; here they are in full.
//!
//! One step has no counterpart: `forgetProofs()`, which empties the memory of
//! the proofs worked out. The node's checking engine remembers the answers it
//! worked out, and a test cannot empty it. The key of a proof is read from the
//! file, so with the key block unreadable no remembered answer is looked for.

use std::sync::mpsc;
use std::time::Duration;

use cvn_core::chain::Verdict;
use cvn_core::difficulty::BlockSummary;
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::judge_proof;
use cvn_core::records::height_key;
use cvn_node::Clock;
use cvn_store::Table;

use crate::common::test_address;
use crate::helpers::own_node;
use crate::neighbours::arriving;
use crate::node::start_test_node;

/// A proof of work that cannot be worked out on this node is not a false
/// proof. The block whose identifier is the key for a height is in this
/// node's own file; when it cannot be read, no proof at that height can be
/// checked. That used to count as bad work, and whoever sent the next block
/// was shut out for ten minutes, a seed like anyone else (finding 1).
///
/// Go: TestAProofThatCannotBeCheckedIsHeldAgainstNobody
#[test]
fn a_proof_that_cannot_be_checked_is_held_against_nobody() {
    let mut node = own_node(
        |network| {
            network.pow_schedule = vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 4,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 4;
            network.key_epoch_blocks = 4;
            network.key_lag_blocks = 2;
        },
        1,
        true,
    );
    let keeper = node.keeper.clone();
    let arriving = arriving(&keeper);
    const SENDER: &str = "203.0.113.61";
    let mut ts = node.network().genesis_timestamp + 100;
    for _ in 1..=6 {
        ts += 45;
        node.extend_test_chain(ts, &test_address("miner"), &[]);
    }
    let sound = node.mine_test_block(ts + 45, &test_address("miner"), &[], 0);
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::Sound,
        "set-up: the block is judged {got:?} before anything is damaged; want sound"
    );
    assert!(
        !arriving.arrivals.block_carries_bad_work(&sound),
        "set-up: a sound block is said to carry bad work"
    );
    let key_height = node.network().pow_key_height(sound.height);
    assert!(
        key_height > 0,
        "set-up: the key for block #{} is the first block; this test needs a later one",
        sound.height
    );
    // Go: `forgetProofs()` (see the top of this file).
    keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Blocks,
                height_key(key_height).as_bytes(),
                Some(b"{cannot be read"),
            )
        })
        .expect("the file can be written");

    // What the node can say of the proof, with the key block read from its
    // own file as it now stands (Go: `blockProofJudged(sound, difficulty, "")`).
    let key_block = keeper
        .block_at(key_height)
        .map_or(String::new(), |b| b.hash);
    let verdict = judge_proof(
        node.network(),
        &sound,
        sound.difficulty,
        &key_block,
        &keeper.proofs,
    );
    assert!(
        !verdict.valid && !verdict.checked,
        "with the key block unreadable the proof is said to be valid={}, checked={}; want neither",
        verdict.valid,
        verdict.checked
    );
    assert!(
        !verdict.valid,
        "a proof that cannot be checked is said to be valid; a block must still not be accepted on it"
    );
    assert!(
        !arriving.arrivals.block_carries_bad_work(&sound),
        "a block whose proof could not be checked here is said to carry bad work; want nobody blamed"
    );
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "the block is judged {got:?}; want this node's own damage ({:?})",
        Verdict::OwnDamage
    );
    let tip = node.tip();
    arriving.arrivals.place_wire_block(&sound, SENDER);
    assert!(
        !arriving.near.is_banned(SENDER),
        "the sender of a block this node could not check was shut out"
    );
    let got = node.tip();
    assert!(
        got.hash == tip.hash,
        "a block that could not be checked was placed: the newest block is #{}, want #{} still",
        got.height,
        tip.height
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip.hash, node.clock.instant()),
        "the node did not note its own trouble; want it to hold off comparing chains"
    );
}

/// The check for bad work reads the newest block, and the difficulty asked of
/// the block after it, with the chain held still. It read them with nothing
/// held, and a chain that changed between the two readings gave a figure
/// worked out from two chains (finding 1).
///
/// Go: TestTheBadWorkCheckWaitsWhileTheChainIsHeld
#[test]
fn the_bad_work_check_waits_while_the_chain_is_held() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let ts = mined.network().genesis_timestamp + 100;
    mined.extend_test_chain(ts, &test_address("miner"), &[]);
    let block = mined.mine_test_block(ts + 45, &test_address("miner"), &[], 0);

    // Go: `StateMutex.Lock()`.
    let still = keeper.hold_still();
    let (answered, answers) = mpsc::channel();
    let asking = {
        let arrivals = arriving.arrivals.clone();
        std::thread::spawn(move || {
            let _ = answered.send(arrivals.block_carries_bad_work(&block));
        })
    };
    assert!(
        answers.recv_timeout(Duration::from_millis(200)).is_err(),
        "the check answered while the chain was held by another; want it to wait"
    );
    // Go: `StateMutex.Unlock()`.
    drop(still);
    match answers.recv_timeout(Duration::from_secs(10)) {
        Ok(bad) => assert!(
            !bad,
            "a sound block on the newest block is said to carry bad work"
        ),
        Err(_) => panic!("the check never answered once the chain was free"),
    }
    asking.join().expect("the asking thread ended");
}

/// The difficulty rule reads blocks below the one a new block stands on.
/// Where one of them is not in this node's file it goes on with a figure of
/// its own, and a sound block then looks as if it claimed the wrong
/// difficulty. That is this node's damage. It was read as a block that
/// breaks a rule, and its sender was shut out (finding 2).
///
/// Go: TestABlockMeasuredWithoutABlockTheDifficultyRuleReadsIsHeldAgainstNobody
#[test]
fn a_block_measured_without_a_block_the_difficulty_rule_reads_is_held_against_nobody() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    const SENDER: &str = "203.0.113.55";
    let mut ts = mined.network().genesis_timestamp + 100;
    for _ in 1..=11 {
        ts += 45;
        mined.extend_test_chain(ts, &test_address("miner"), &[]);
    }
    // Block #12 comes fast, so that what #13 must carry depends on the date
    // of #11.
    ts += 5;
    let parent = mined.extend_test_chain(ts, &test_address("miner"), &[]);
    let sound = mined.mine_test_block(ts + 45, &test_address("miner"), &[], 0);
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::Sound,
        "set-up: block #{} is judged {got:?} before anything is damaged; want sound",
        sound.height
    );
    // Asked of the copy in memory: a node on a file answers this only inside
    // its verdict (`StoredChain` is not a `ChainHistory`).
    assert!(
        mined
            .network()
            .difficulty_records_readable(&mined.shadow.chain, &BlockSummary::from(&parent)),
        "set-up: with the file whole, the blocks the rule reads are said not to be readable"
    );
    keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Blocks,
                height_key(parent.height - 1).as_bytes(),
                Some(b"{cannot be read"),
            )
        })
        .expect("the file can be written");
    // Left out: `difficultyRecordsReadable(parent)` must now be false ("with
    // block #11 unreadable, the blocks the rule reads are said to be
    // readable"). The file cannot be asked it, and the copy in memory is
    // whole. What the damage does to the rule is checked by the next steps.
    let now_demanded = keeper.with_chain(|chain| chain.next_difficulty(sound.timestamp));
    assert!(
        now_demanded != Some(sound.difficulty),
        "set-up: the rule gives the same figure without block #11; the test shows nothing"
    );

    let tip = mined.tip();
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "the block is judged {got:?}; want this node's own damage ({:?})",
        Verdict::OwnDamage
    );
    assert!(
        !arriving.arrivals.block_carries_bad_work(&sound),
        "the block is said to carry bad work, on a figure worked out without a block the rule reads"
    );
    arriving.arrivals.place_wire_block(&sound, SENDER);
    assert!(
        !arriving.near.is_banned(SENDER),
        "the sender of a sound block was shut out because this node could not read one of its own blocks"
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip.hash, mined.node.clock.instant()),
        "the node did not note its own trouble"
    );
}
