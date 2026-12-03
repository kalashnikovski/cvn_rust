//! From `round7_fixes_test.go`: eight of its tests. The others are of the
//! mining side, the table of announced blocks, connections and the size of
//! the largest block, and are not of this piece.
//!
//! Tests for what review round 7 found. Most were written by the reviewer to
//! fail on the code as it was; they are kept here, turned round where needed,
//! to pass on the code as it is.
//!
//! The first three ask this node's own web answers (`syncAPI`) for what a
//! node says a moment apart while it changes branch, and play them back from
//! another node. The Rust node has no web answers of its own, so what it
//! would say is made here: the same two readings of its height and work (the
//! one before the block comes off, the one after), and the answer "no blocks"
//! to a request for the block that came off (`aNodeChangingBranch`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash};
use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::wire::Block;
use cvn_net::asks::SYNC_BATCH_MAX_BLOCKS;
use cvn_net::sync::CHAIN_COMPARISONS_PER_PASS;
use cvn_node::Others;

use crate::common::test_address;
use crate::helpers::{own_node, wait_for_passes_to_end};
use crate::node::{Mined, start_test_node};
use crate::support::{Batch, Claim, StandIn};

/// What a node's own handlers say a moment apart: its newest block and work
/// before it takes one off, and after. The node is left at block 5 and the
/// chain it held, with block 6, is returned (Go: `aNodeChangingBranch`).
fn a_node_changing_branch(mined: &mut Mined) -> (Vec<Block>, Claim, Claim) {
    mined.build_test_chain(6);
    let before = Claim {
        height: mined.tip().height,
        work: mined.node.keeper.total_work().to_string(),
    };
    let chain = mined.local_chain();
    let removed = mined.roll_back_to(5); // the first step of a change of branch
    assert_eq!(
        removed.len(),
        1,
        "{} block(s) were taken off, want 1",
        removed.len()
    );
    let during = Claim {
        height: mined.tip().height,
        work: mined.node.keeper.total_work().to_string(),
    };
    // The source was expected to answer with no blocks: `Batch::None` below
    // is that answer.
    (chain, before, during)
}

/// REPORT 1. An honest node that is part-way through changing branch has taken
/// its own blocks off and not yet put the others on. Asked for its newest
/// block a moment before, it said #6; asked for blocks from #6 now, it answers
/// with none. It used to be set aside for ten minutes. Now it is asked again,
/// and by then it has the block.
///
/// Go: TestRound7ASourceThatIsChangingBranchIsAskedAgain
#[test]
fn round7_a_source_that_is_changing_branch_is_asked_again() {
    let mut mined = start_test_node("devnet");
    let (chain, before, during) = a_node_changing_branch(&mut mined);
    let keeper = mined.node.keeper.clone();

    let peer = StandIn::honest("peer", &chain);
    // The second time it is asked for its newest block it says what it said
    // in the middle of its change; every other time, what it said before.
    *peer.claims.lock().unwrap() = vec![before.clone(), during, before];
    // The first time it is asked for blocks it answers with none; after
    // that its change is done: it holds block 6 again.
    *peer.batches.lock().unwrap() = vec![Batch::None, Batch::Blocks];
    let address = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        !mined.is_set_aside(&address),
        "an honest source that was changing branch when it was asked for blocks was set aside for ten minutes"
    );
    let tip = mined.tip();
    assert!(
        tip.hash == chain[6].hash,
        "the node ended at block #{}; the pass that follows should have fetched #6",
        tip.height
    );
}

/// The other side of report 1. A source that goes on reporting a block and
/// never sends it is excused once and no more.
///
/// Go: TestRound7ASourceThatNeverSendsItsBlocksIsExcusedOnlyOnce
#[test]
fn round7_a_source_that_never_sends_its_blocks_is_excused_only_once() {
    let mut mined = start_test_node("devnet");
    let (chain, before, during) = a_node_changing_branch(&mut mined);
    let keeper = mined.node.keeper.clone();

    let peer = StandIn::honest("peer", &chain);
    // Every second time it is asked for its newest block it says what it said
    // in the middle of its change.
    *peer.claims.lock().unwrap() = vec![before, during];
    peer.claims_go_round.store(true, Ordering::SeqCst);
    // Every time it is asked for blocks it answers with none.
    *peer.batches.lock().unwrap() = vec![Batch::None];
    let address = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        mined.is_set_aside(&address),
        "a source that reported a block twice and sent it neither time was not set aside"
    );
    let asked = peer.asked("/blocks/batch");
    assert_eq!(
        asked, 2,
        "the source was asked for its blocks {asked} times, want 2: once, and once more after being excused"
    );
}

/// A source that still reports the block and still sends nothing, when asked
/// a second time in the same pass, is not excused at all.
///
/// Go: TestRound7ASourceThatStillClaimsABlockItDoesNotSendIsSetAside
#[test]
fn round7_a_source_that_still_claims_a_block_it_does_not_send_is_set_aside() {
    let mut mined = start_test_node("devnet");
    let (chain, before, _) = a_node_changing_branch(&mut mined);
    let keeper = mined.node.keeper.clone();

    let peer = StandIn::honest("peer", &chain);
    // It always says what it said before its change.
    *peer.claims.lock().unwrap() = vec![before];
    // Every time it is asked for blocks it answers with none.
    *peer.batches.lock().unwrap() = vec![Batch::None];
    let address = mined.as_only_seed(&peer);

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(
        mined.is_set_aside(&address),
        "a source that goes on reporting a block and sends none was not set aside"
    );
    let asked = peer.asked("/blocks/batch");
    assert_eq!(
        asked, 2,
        "the source was asked for its blocks {asked} times, want 2 in the one pass"
    );
}

/// Blocks that follow the newest block and each other, carry their own
/// identifiers and claim difficulty 1, on a chain whose minimum is 1. Nothing
/// was mined: at difficulty 1 every hash is a proof (Go: `madeUpBatch`).
fn made_up_batch(network: &Network, newest: &Block, length: usize) -> Vec<Block> {
    let mut previous = newest.clone();
    let mut batch = Vec::with_capacity(length);
    for _ in 0..length {
        let mut block = Block {
            version: 1,
            height: previous.height + 1,
            timestamp: previous.timestamp + 1,
            prev_hash: previous.hash.clone(),
            difficulty: 1,
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        };
        block.hash = block_hash(network, &block);
        batch.push(block.clone());
        previous = block;
    }
    batch
}

/// A network mined with RandomX from the first block, with what the Go tests
/// that call `startRandomXChain` and then change its settings set.
fn random_x_settings(min_difficulty: i64, initial_difficulty: i64) -> impl FnOnce(&mut Network) {
    move |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty,
            start_difficulty: 0,
        }];
        network.initial_difficulty = initial_difficulty;
        network.key_epoch_blocks = 1920; // as on devnet and the CVN Testnet
        network.key_lag_blocks = 100;
    }
}

/// REPORT 2. A reply used to hold any number of blocks, and every one of them
/// had its proof worked out, with the node standing still, before the first
/// was looked at by the rules, which refuse it at once: it claims difficulty 1
/// where they demand far more. Now a reply is cut to what a node sends, and
/// no proof is worked out for blocks whose first does not carry the
/// difficulty the rules require.
///
/// Go: TestRound7ABatchTheRulesRefuseIsNotHashed
#[test]
fn round7_a_batch_the_rules_refuse_is_not_hashed() {
    // two cores: a small server
    let node = own_node(random_x_settings(1, 100000), 2, true);
    let keeper = node.keeper.clone();

    const LENGTH: usize = 4 * SYNC_BATCH_MAX_BLOCKS;
    let genesis = node.tip();
    let batch = made_up_batch(node.network(), &genesis, LENGTH);
    let demanded = keeper
        .with_chain(|chain| chain.next_difficulty(batch[0].timestamp))
        .expect("the newest block can be read");
    assert!(
        demanded > batch[0].difficulty,
        "the rules demand difficulty {demanded} of block 1; the test needs them to demand more than {}",
        batch[0].difficulty
    );

    let mut whole = vec![genesis];
    whole.extend(batch.iter().cloned());
    let peer = StandIn::honest("peer", &whole);
    peer.claim(LENGTH as i64, "1000000000000000000");
    // It serves every block it holds in one answer, as the Go stand-in does.
    *peer.batch_size.lock().unwrap() = LENGTH + 1;
    let address = node.as_only_seed(&peer);

    let got = node.world.block_batch(&address, 1).0.len();
    assert_eq!(
        got, SYNC_BATCH_MAX_BLOCKS,
        "a reply of {LENGTH} blocks was taken as {got} blocks; a node sends at most {SYNC_BATCH_MAX_BLOCKS} and no more are taken"
    );

    let ready = keeper.proofs.found_ready();
    let began = Instant::now();
    keeper.trigger_pass();
    let took = began.elapsed();
    wait_for_passes_to_end(&keeper);

    let tip = node.tip();
    assert_eq!(
        tip.height, 0,
        "the node took block #{} from a batch the rules refuse",
        tip.height
    );
    assert!(
        node.is_set_aside(&address),
        "the source of the batch was not set aside"
    );
    assert!(
        took <= Duration::from_secs(5),
        "the pass took {took:?}; it used to take over half a minute, hashing blocks the rules refuse"
    );
    let used = keeper.proofs.found_ready() - ready;
    assert_eq!(
        used, 0,
        "{used} proof(s) were worked out ahead for a batch the rules refuse"
    );
    let wanted =
        keeper.with_chain(|chain| keeper.proofs.wanted(chain, &batch, keeper.clock.unix()));
    let prepared = wanted.map_or(0, |wanted| keeper.proofs.work_out(&wanted));
    assert_eq!(
        prepared, 0,
        "{prepared} proofs were worked out for a batch whose first block claims too little difficulty"
    );
}

/// The most a sender can have worked out for nothing: one small group. Its
/// first block stands on the newest block and claims the right difficulty,
/// and has no proof behind it.
///
/// Go: TestRound7ABlockWithoutItsProofCostsOneSmallGroup
#[test]
fn round7_a_block_without_its_proof_costs_one_small_group() {
    let node = own_node(random_x_settings(1, 1 << 40), 2, true);
    let keeper = node.keeper.clone();

    let genesis = node.tip();
    let mut previous = genesis.clone();
    let mut batch = Vec::new();
    for i in 0..SYNC_BATCH_MAX_BLOCKS {
        let mut block = Block {
            version: 1,
            height: previous.height + 1,
            timestamp: previous.timestamp + 1,
            prev_hash: previous.hash.clone(),
            difficulty: 1,
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        };
        if i == 0 {
            block.difficulty = keeper
                .with_chain(|chain| chain.next_difficulty(block.timestamp))
                .expect("the newest block can be read");
        }
        block.hash = block_hash(node.network(), &block);
        batch.push(block.clone());
        previous = block;
    }
    assert!(
        batch[0].difficulty >= 1 << 30,
        "the rules demand difficulty {} of block 1; the test needs a difficulty no made-up block meets",
        batch[0].difficulty
    );
    let wanted =
        keeper.with_chain(|chain| keeper.proofs.wanted(chain, &batch, keeper.clock.unix()));
    let prepared = wanted.map_or(0, |wanted| keeper.proofs.work_out(&wanted));
    let group = keeper.proofs.at_once(node.network());
    assert!(
        prepared <= group,
        "{prepared} proofs were worked out for a batch whose first block has no proof; one group is {group}"
    );
}

/// NEW FINDING 2. A batch could begin with a "block 0" of the sender's making.
/// Block 0 is before RandomX begins, so nothing about it was checked, and its
/// identifier was then taken as the RandomX key for the blocks after it: the
/// node built a 256 MB RandomX cache for a key the sender chose.
///
/// The Go test looks at the engines the checking built. Here the node's
/// checking engine is one that notes every key it was asked for, and an
/// engine is built for a key exactly when it is asked for a hash under it.
///
/// Go: TestRound7ABatchDoesNotNameItsOwnKey
#[test]
fn round7_a_batch_does_not_name_its_own_key() {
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
        4,
        true,
    );
    let keeper = node.keeper.clone();
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..2 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }

    let sender_key = "5a".repeat(32);
    let mut batch = vec![Block {
        height: 0,
        hash: sender_key.clone(),
        ..Block::default()
    }];
    let mut previous = batch[0].clone();
    for i in 1..=3 {
        let mut block = Block {
            version: 1,
            height: i,
            timestamp: node.network().genesis_timestamp + i,
            prev_hash: previous.hash.clone(),
            difficulty: 4,
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        };
        block.hash = block_hash(node.network(), &block);
        batch.push(block.clone());
        previous = block;
    }

    let wanted =
        keeper.with_chain(|chain| keeper.proofs.wanted(chain, &batch, keeper.clock.unix()));
    if let Some(wanted) = wanted {
        keeper.proofs.work_out(&wanted);
    }

    let chosen: Vec<u8> = (0..sender_key.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&sender_key[at..at + 2], 16).unwrap())
        .collect();
    assert!(
        !node.checking.was_asked_for(&chosen),
        "a RandomX engine was built for a key the sender of the batch chose ({sender_key})"
    );
}

/// NEW FINDING 1, and the cause of report 1. A pass reads this node's newest
/// block, then compares chains with the source over the network, and only
/// then looks at the newest block again. If the next block of the very same
/// chain arrived from a neighbour in between, the point where the chains
/// "part" (found for the older newest block) was below the newest block, and
/// the pass took that for a rival branch: it took its own good block off,
/// stopped the miner, and downloaded the same block again.
///
/// Go: TestRound7ABlockThatArrivesWhileChainsAreComparedIsKept
#[test]
fn round7_a_block_that_arrives_while_chains_are_compared_is_kept() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let source_chain = mined.build_test_chain(7);
    mined.roll_back_to(5);
    keeper.wait_for_background();

    let peer = StandIn::honest("peer", &source_chain);
    let arrived = Arc::new(AtomicBool::new(false));
    let not_placed = Arc::new(AtomicBool::new(false));
    let lowest_tip_seen = Arc::new(AtomicI64::new(1 << 30));
    {
        let (arrived, not_placed, lowest, keeper, chain) = (
            arrived.clone(),
            not_placed.clone(),
            lowest_tip_seen.clone(),
            keeper.clone(),
            source_chain.clone(),
        );
        peer.on_request(move |path, _nth| {
            if path == "/blockhash" && !arrived.swap(true, Ordering::SeqCst) {
                // Block 6 of the same chain comes in from a neighbour while the
                // chains are being compared.
                if !keeper.place_on_tip(&chain[6]) {
                    not_placed.store(true, Ordering::SeqCst);
                }
            }
            if path == "/blocks/batch" && arrived.load(Ordering::SeqCst) {
                lowest.fetch_min(keeper.tip().height, Ordering::SeqCst);
            }
        });
    }
    let address = mined.as_only_seed(&peer);
    let rewrites = mined.node.world.removed.lock().unwrap().len();

    keeper.trigger_pass();
    wait_for_passes_to_end(&keeper);

    assert!(!not_placed.load(Ordering::SeqCst), "block 6 was not placed");
    let tip = mined.tip();
    assert!(
        tip.hash == source_chain[7].hash,
        "the node ended at block #{}, want #7",
        tip.height
    );
    assert!(!mined.is_set_aside(&address), "the source was set aside");
    let lowest = lowest_tip_seen.load(Ordering::SeqCst);
    assert!(
        lowest >= 6,
        "during the pass this node's newest block went back to #{lowest}"
    );
    let taken = mined.node.world.removed.lock().unwrap().len() - rewrites;
    assert_eq!(
        taken, 0,
        "the source holds the same chain as this node, two blocks longer, and the pass took blocks off this node's chain {taken} time(s)"
    );
}

/// Blocks that keep arriving while chains are compared end the pass without a
/// verdict after a few comparisons, and the source is not blamed.
///
/// The Go stand-in is told the height asked about and puts the next block in
/// when it is asked about this node's newest block. The Rust stand-in is told
/// only the path and how often it was asked, so this relies on how a
/// comparison asks: the lowest height first and then the newest, so that the
/// second request of every comparison (the 2nd, the 4th, the 6th) is the one
/// about the newest block. The pass that would follow at once is not started:
/// `run_one_pass` runs one pass and starts nothing after it (Go: the moment of
/// the last such pass is put an hour ahead).
///
/// Go: TestRound7APassGivesUpComparingWhenBlocksKeepArriving
#[test]
fn round7_a_pass_gives_up_comparing_when_blocks_keep_arriving() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let source_chain = mined.build_test_chain(12);
    mined.roll_back_to(5);
    keeper.wait_for_background();

    let peer = StandIn::honest("peer", &source_chain);
    {
        let (keeper, chain) = (keeper.clone(), source_chain.clone());
        peer.on_request(move |path, nth| {
            // A block arrives from a neighbour during every comparison: each time
            // this node asks about its own newest block, the next one comes in.
            if path == "/blockhash" && nth % 2 == 0 {
                let tip = keeper.tip().height;
                if tip + 1 < chain.len() as i64 {
                    keeper.place_on_tip(&chain[(tip + 1) as usize]);
                }
            }
        });
    }
    let address = mined.as_only_seed(&peer);
    let rewrites = mined.node.world.removed.lock().unwrap().len();

    keeper.run_one_pass();

    let want = 5 + CHAIN_COMPARISONS_PER_PASS as i64;
    let tip = mined.tip();
    assert_eq!(
        tip.height, want,
        "the node is at block #{}, want #{want}: the three blocks that arrived and nothing else",
        tip.height
    );
    let got = peer.asked("/blocks/batch");
    assert_eq!(
        got, 0,
        "the pass asked for blocks {got} time(s) although it never finished comparing"
    );
    assert!(
        !mined.is_set_aside(&address),
        "the source was set aside for blocks that arrived from elsewhere"
    );
    assert!(keeper.requests.has_missed(), "no pass was asked to follow");
    // Blocks taken off are handed over on a thread of their own.
    keeper.wait_for_background();
    let taken = mined.node.world.removed.lock().unwrap().len() - rewrites;
    assert_eq!(taken, 0, "the pass took blocks off this node's chain");
}
