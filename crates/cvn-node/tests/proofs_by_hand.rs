//! Proofs worked out ahead, at their limits, worked out by hand from the Go
//! code (`proof_ahead.go`, and `randomXVerify` in `pow.go`).
//!
//! Real RandomX takes a third of a second for one hash here, so these tests
//! hand the node an engine that answers at once: the SHA-256 of the key and
//! the input. The rules ask for a hash and compare it with a target; which
//! function made the hash is nothing to them, nor to what is tested here,
//! which is when a hash is worked out, on whose behalf, and what is kept.
//! The Go program's own tests of this, with the real engine, are in
//! `go_pass`.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cvn_core::block::{block_hash, pow_commitment};
use cvn_core::chain::Verdict;
use cvn_core::difficulty::target_hex;
use cvn_core::hash::{decode_hex, sha256};
use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::{POW_NONCE_LIMIT, RandomX, judge_proof, pow_blob};
use cvn_core::wire::Block;
use cvn_node::Said;
use cvn_node::proofs::{
    PROOFS_AT_ONCE_ON_ONE_CORE, PROOFS_AT_ONCE_PER_THREAD, PROOFS_SIDE_BY_SIDE_ON_ONE_CORE, Proofs,
    Wanted,
};

use common::{start_test_chain_with, test_address};
use node::Mined;
use support::{NOW, StandIn, start_node_with};

/// An engine that answers at once, counts how often it is asked, and can
/// be told that it has no memory for one key.
#[derive(Clone, Default)]
struct QuickEngine {
    asked: Arc<AtomicUsize>,
    no_memory_for: Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    /// Something a test has done at the n-th time the engine is asked.
    at_call: AtCall,
}

type AtCall = Arc<std::sync::Mutex<Option<(usize, Arc<dyn Fn() + Send + Sync>)>>>;

impl RandomX for QuickEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let nth = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let stir = self
            .at_call
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(when, _)| *when == nth)
            .map(|(_, stir)| Arc::clone(stir));
        if let Some(stir) = stir {
            stir();
        }
        if self.no_memory_for.lock().unwrap().as_deref() == Some(key) {
            return None;
        }
        Some(sha256(&[key, input].concat()))
    }
}

/// A network mined with RandomX from its first block, at a difficulty a
/// test can meet in a few tries, whose key changes every four blocks.
fn all_random_x(network: &mut Network) {
    network.pow_schedule = vec![PowEra {
        from_height: 0,
        algorithm: PowAlgorithm::RandomX,
        min_difficulty: 1,
        start_difficulty: 0,
    }];
    network.initial_difficulty = 4;
    network.key_epoch_blocks = 4;
    network.key_lag_blocks = 2;
}

/// A node with so many cores to check proofs on, the engine it asks, and a
/// chain of `length` blocks that the node holds the first two of.
fn node_two_blocks_in(
    threads: usize,
    length: usize,
    prepare: impl FnOnce(&mut Network),
) -> (Mined, QuickEngine, Vec<Block>) {
    let mut shadow = start_test_chain_with("devnet", prepare);
    shadow.use_engine(Box::new(QuickEngine::default()));
    let mut timestamp = shadow.network().genesis_timestamp + 100;
    let mut chain = vec![shadow.tip()];
    for _ in 0..length {
        timestamp += 45;
        chain.push(shadow.extend_test_chain(timestamp, &test_address("miner"), &[]));
    }
    let engine = QuickEngine::default();
    let node = start_node_with(
        shadow.network().clone(),
        "cvn_devnet.db",
        Box::new(engine.clone()),
        threads,
    );
    node.hold(&chain[1]);
    node.hold(&chain[2]);
    (Mined { node, shadow }, engine, chain)
}

/// What the node would work out for these blocks, by its chain as it
/// stands.
fn wanted(mined: &Mined, batch: &[Block], now: i64) -> Option<Vec<Wanted>> {
    let keeper = &mined.node.keeper;
    keeper.with_chain(|chain| keeper.proofs.wanted(chain, batch, now))
}

/// The block with a part of it changed, carrying its own identifier again.
fn changed(network: &Network, block: &Block, change: impl FnOnce(&mut Block)) -> Block {
    let mut block = block.clone();
    change(&mut block);
    block.hash = block_hash(network, &block);
    block
}

/// `proofsAtOnce`: "one go for every core", four proofs to a core, and
/// nought "where proofs are not worked out ahead at all": on a network that
/// is not mined with RandomX.
///
/// Not as in Go, which works nothing out ahead on one core: here one core
/// takes seventeen, the first alone and then eight side by side twice (see
/// `on_one_core_the_engine_is_given_eight_proofs_side_by_side`).
#[test]
fn so_many_proofs_are_worked_out_together() {
    assert_eq!(PROOFS_AT_ONCE_PER_THREAD, 4);
    assert_eq!(PROOFS_SIDE_BY_SIDE_ON_ONE_CORE, 8);
    assert_eq!(PROOFS_AT_ONCE_ON_ONE_CORE, 17);
    for (threads, at_once) in [(0, 17), (1, 17), (2, 8), (4, 16), (16, 64)] {
        let (mined, _, _) = node_two_blocks_in(threads, 2, all_random_x);
        let keeper = &mined.node.keeper;
        assert_eq!(
            keeper.proofs.at_once(keeper.network()),
            at_once,
            "{threads} cores"
        );
    }
    // A network mined with SHA-256 throughout.
    let (mined, _, _) = node_two_blocks_in(4, 2, |_| {});
    assert_eq!(
        mined
            .node
            .keeper
            .proofs
            .at_once(mined.node.keeper.network()),
        0
    );
}

/// `prepareProofs` and `randomXVerify`: the proofs of a download are worked
/// out once each, ahead; the check and the store that follow each find the
/// answer ready, and the engine is not asked again.
#[test]
fn a_downloads_proofs_are_worked_out_ahead_and_found_ready() {
    let (mined, engine, chain) = node_two_blocks_in(4, 12, all_random_x);
    let keeper = &mined.node.keeper;
    let peer = StandIn::honest("seed", &chain);
    mined.as_only_seed(&peer);
    let asked_before = engine.asked.load(Ordering::SeqCst);

    assert!(keeper.run_one_pass());
    assert_eq!(mined.tip().hash, chain[12].hash);
    assert_eq!(
        keeper.proofs.worked_out_ahead(),
        10,
        "one for each block that came"
    );
    assert_eq!(
        keeper.proofs.found_ready(),
        20,
        "the check of a block and the store of it each find its proof ready"
    );
    assert_eq!(
        engine.asked.load(Ordering::SeqCst) - asked_before,
        10,
        "the engine is asked once for each block"
    );
    assert_eq!(peer.asked("/blocks/batch"), 1);

    // `releaseProofHelp`: when the pass is over, what it worked out ahead
    // is given back. A proof of the last block asked for now is worked out
    // by the engine, and is not found ready.
    let network = mined.network().clone();
    let key = decode_hex(&chain[8].hash).unwrap();
    let blob = pow_blob(
        &pow_commitment(&network, &chain[12]),
        chain[12].nonce as u32,
    )
    .unwrap();
    let asked_before = engine.asked.load(Ordering::SeqCst);
    assert!(keeper.proofs.hash(&key, &blob).is_some());
    assert_eq!(keeper.proofs.found_ready(), 20);
    assert_eq!(engine.asked.load(Ordering::SeqCst) - asked_before, 1);
}

/// On one core the proofs of a download are worked out ahead as on several,
/// with the chain free, and the check and the store that follow find them
/// ready. Not as in Go, where one core works each proof out when its block
/// is checked, with the chain held still for the whole answer: a seed of
/// one core answered no page for as long as 512 proofs take (found on
/// Atlanta, 11 December 2026).
#[test]
fn on_one_core_a_downloads_proofs_are_worked_out_ahead_too() {
    let (mined, engine, chain) = node_two_blocks_in(1, 12, all_random_x);
    let keeper = &mined.node.keeper;
    mined.as_only_seed(&StandIn::honest("seed", &chain));
    let asked_before = engine.asked.load(Ordering::SeqCst);

    assert!(keeper.run_one_pass());
    assert_eq!(mined.tip().hash, chain[12].hash);
    assert_eq!(
        keeper.proofs.worked_out_ahead(),
        10,
        "one for each block that came"
    );
    assert_eq!(
        keeper.proofs.found_ready(),
        20,
        "the check of a block and the store of it each find its proof ready"
    );
    assert_eq!(engine.asked.load(Ordering::SeqCst) - asked_before, 10);
}

/// One core is given eight proofs at a time, which the engine works out
/// side by side in about a third of the time of eight alone (`speed` of
/// `cvn-randomx`). Seventeen are a whole group for one core: the first
/// alone, which makes the memory for the key, and then eight twice.
#[test]
fn on_one_core_the_engine_is_given_eight_proofs_side_by_side() {
    for threads in [0, 1] {
        let engine = ByEach::new(Answers::All);
        let proofs = Proofs::new(Box::new(engine.clone()), threads);
        let key = b"a key for one core";
        // Twenty: a whole group of seventeen, and three of the next.
        let list = proofs_under(key, &[false; 20]);
        assert_eq!(proofs.work_out(&list), 20);
        assert_eq!(proofs.worked_out_ahead(), 20);
        let sizes: Vec<usize> = engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|(_, blobs)| blobs.len())
            .collect();
        assert_eq!(sizes, [8, 8, 2], "{threads} cores");
        assert_eq!(
            engine.asked.load(Ordering::SeqCst),
            2,
            "the first of each group is worked out alone"
        );
        for wanted in &list {
            assert_eq!(
                proofs.hash(key, &wanted.blob),
                Some(hash_by_hand(false, key, &wanted.blob))
            );
        }
        assert_eq!(proofs.found_ready(), 20);
    }
}

/// The pass takes the blocks of one answer "a few at a time": on two cores,
/// eight. Twenty blocks are three groups, and every block is taken from
/// the one answer.
#[test]
fn the_blocks_of_one_answer_are_taken_a_group_at_a_time() {
    let (mined, engine, chain) = node_two_blocks_in(2, 22, all_random_x);
    let keeper = &mined.node.keeper;
    let peer = StandIn::honest("seed", &chain);
    mined.as_only_seed(&peer);
    let asked_before = engine.asked.load(Ordering::SeqCst);

    assert!(keeper.run_one_pass());
    assert_eq!(mined.tip().hash, chain[22].hash);
    assert_eq!(keeper.proofs.worked_out_ahead(), 20);
    assert_eq!(keeper.proofs.found_ready(), 40);
    assert_eq!(engine.asked.load(Ordering::SeqCst) - asked_before, 20);
    assert_eq!(
        peer.asked("/blocks/batch"),
        1,
        "no block of the answer was passed over and asked for again"
    );
    assert_eq!(keeper.pauses(), 1);
}

/// `prepareProofs`: nothing for fewer than two blocks, nothing on a network
/// without RandomX. On one core the list is made as on several (not as in
/// Go).
#[test]
fn nothing_is_worked_out_for_one_block_or_without_random_x() {
    let (mined, _, chain) = node_two_blocks_in(4, 6, all_random_x);
    assert_eq!(wanted(&mined, &chain[3..4], NOW), None, "one block");
    assert_eq!(
        wanted(&mined, &chain[3..5], NOW).map(|list| list.len()),
        Some(2)
    );
    let (mined, _, chain) = node_two_blocks_in(1, 6, all_random_x);
    assert_eq!(
        wanted(&mined, &chain[3..6], NOW).map(|list| list.len()),
        Some(3),
        "one core"
    );
    let (mined, _, chain) = node_two_blocks_in(4, 6, |_| {});
    assert_eq!(wanted(&mined, &chain[3..6], NOW), None, "no RandomX");
}

/// `followsOurNewestBlock`: the first block "stands on this node's newest
/// block, is dated as a block there may be, and claims exactly the
/// difficulty required of it".
#[test]
fn nothing_is_worked_out_unless_the_first_block_follows_the_newest() {
    let (mined, _, chain) = node_two_blocks_in(4, 8, all_random_x);
    let network = mined.network().clone();
    let tip = mined.tip();
    let none = |what: &str, batch: Vec<Block>, now: i64| {
        assert_eq!(wanted(&mined, &batch, now), None, "{what}");
    };
    none("blocks from one above", chain[4..7].to_vec(), NOW);
    none("blocks from the newest itself", chain[2..5].to_vec(), NOW);
    let mut batch = chain[3..6].to_vec();
    batch[0] = changed(&network, &chain[3], |block| {
        block.prev_hash = chain[1].hash.clone()
    });
    none("a first block on another block", batch, NOW);
    let mut batch = chain[3..6].to_vec();
    batch[0] = changed(&network, &chain[3], |block| block.difficulty += 1);
    none("a first block of another difficulty", batch, NOW);

    // Dated as a block there may be: after the newest block, and no more
    // than 120 seconds ahead of the clock.
    let required = |timestamp: i64| -> i64 {
        mined
            .node
            .keeper
            .with_chain(|chain| chain.next_difficulty(timestamp))
            .expect("the newest block can be read")
    };
    let dated = |timestamp: i64| -> Vec<Block> {
        let mut batch = chain[3..6].to_vec();
        batch[0] = changed(&network, &chain[3], |block| {
            block.timestamp = timestamp;
            block.difficulty = required(timestamp);
        });
        batch
    };
    none(
        "a first block dated as the newest",
        dated(tip.timestamp),
        NOW,
    );
    assert!(
        wanted(&mined, &dated(tip.timestamp + 1), NOW).is_some(),
        "a first block dated a second after the newest"
    );
    let date = chain[3].timestamp;
    assert!(
        wanted(&mined, &chain[3..6], date - 120).is_some(),
        "a first block dated 120 seconds ahead of the clock"
    );
    none(
        "a first block dated 121 seconds ahead of the clock",
        chain[3..6].to_vec(),
        date - 121,
    );
}

/// `prepareProofs`: the key of a block is "the identifier of an earlier
/// block of the same chain: one of the blocks in this batch, or one this
/// node already holds"; the blob is the block's mining blob, and the target
/// the one its own difficulty sets.
#[test]
fn each_proof_is_worked_out_under_the_key_of_its_own_chain() {
    let (mined, _, chain) = node_two_blocks_in(4, 12, all_random_x);
    let network = mined.network().clone();
    let batch = &chain[3..13];
    let list = wanted(&mined, batch, NOW).expect("the blocks follow the newest");
    assert_eq!(list.len(), 10);
    for (wanted, block) in list.iter().zip(batch) {
        // Blocks 3 to 6 are under the first block, which the node holds;
        // 7 to 10 under block 4 and 11 and 12 under block 8, which came in
        // the same answer.
        let key_block = match block.height {
            3..=6 => 0,
            7..=10 => 4,
            _ => 8,
        };
        assert_eq!(network.pow_key_height(block.height), key_block);
        assert_eq!(
            wanted.key,
            decode_hex(&chain[key_block as usize].hash).unwrap(),
            "the key of block #{}",
            block.height
        );
        assert_eq!(
            wanted.blob,
            pow_blob(&pow_commitment(&network, block), block.nonce as u32)
                .unwrap()
                .to_vec()
        );
        assert_eq!(wanted.target, target_hex(block.difficulty));
    }
}

/// `prepareProofs`: "Work stops at the first block that does not join on to
/// the one before, does not carry its own identifier", or that could not
/// be a block of this chain at all.
#[test]
fn the_list_ends_at_the_first_block_that_could_not_be_one_of_the_chain() {
    let (mined, _, chain) = node_two_blocks_in(4, 8, all_random_x);
    let network = mined.network().clone();
    let batch = chain[3..9].to_vec();
    let ends_after_two = |what: &str, fifth: Block| {
        let mut batch = batch.clone();
        batch[2] = fifth;
        assert_eq!(
            wanted(&mined, &batch, NOW).map(|list| list.len()),
            Some(2),
            "{what}"
        );
    };
    assert_eq!(wanted(&mined, &batch, NOW).map(|list| list.len()), Some(6));
    ends_after_two(
        "a block on another block",
        changed(&network, &chain[5], |block| {
            block.prev_hash = chain[3].hash.clone()
        }),
    );
    ends_after_two(
        "a block of another height",
        changed(&network, &chain[5], |block| block.height = 6),
    );
    let mut not_its_own = chain[5].clone();
    not_its_own.hash = chain[4].hash.clone();
    ends_after_two(
        "a block that does not carry its own identifier",
        not_its_own,
    );
    ends_after_two(
        "a nonce below nought",
        changed(&network, &chain[5], |block| block.nonce = -1),
    );
    ends_after_two(
        "a nonce too large for the blob",
        changed(&network, &chain[5], |block| block.nonce = POW_NONCE_LIMIT),
    );
    ends_after_two(
        "a difficulty below the lowest",
        changed(&network, &chain[5], |block| block.difficulty = 0),
    );
    // The largest nonce there can be is taken. (The block after it no
    // longer joins on, so the list ends one further on.)
    let mut batch_with = batch.clone();
    batch_with[2] = changed(&network, &chain[5], |block| {
        block.nonce = POW_NONCE_LIMIT - 1
    });
    assert_eq!(
        wanted(&mined, &batch_with, NOW).map(|list| list.len()),
        Some(3)
    );
    // A first block that does not carry its own identifier: the blocks
    // follow the newest, and there is nothing to work out.
    let mut batch_with = batch.clone();
    batch_with[0].hash = chain[4].hash.clone();
    assert_eq!(wanted(&mined, &batch_with, NOW), Some(vec![]));
}

/// `prepareProofs`: a block of a stretch that is not mined with RandomX
/// has no proof to work out, and is passed over; its identifier may still
/// be the key of a later block.
#[test]
fn blocks_before_random_x_are_passed_over() {
    let (mined, _, chain) = node_two_blocks_in(4, 8, |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 5,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 1,
            start_difficulty: 4,
        }];
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
    });
    let list = wanted(&mined, &chain[3..9], NOW).expect("the blocks follow the newest");
    assert_eq!(list.len(), 4, "blocks 5 to 8");
    assert_eq!(list[0].key, decode_hex(&chain[0].hash).unwrap());
    assert_eq!(
        list[2].key,
        decode_hex(&chain[4].hash).unwrap(),
        "block 7 is under block 4, which is not itself mined with RandomX"
    );
}

/// `workOut`: the proofs under one key are worked out together, and
/// nothing more is worked out after a group in which one "falls short of
/// the difficulty the block itself claims".
#[test]
fn working_ahead_stops_after_a_group_with_a_block_without_the_work() {
    let (mined, engine, chain) = node_two_blocks_in(4, 8, all_random_x);
    let network = mined.network().clone();
    let keeper = &mined.node.keeper;
    // Block 4 with a nonce that gives it no proof, and the blocks after it
    // joined on to it again.
    let mut batch = chain[3..9].to_vec();
    let key = chain[0].hash.clone();
    let mut nonce = 0;
    batch[1] = loop {
        let tried = changed(&network, &chain[4], |block| block.nonce = nonce);
        if !judge_proof(&network, &tried, tried.difficulty, &key, &engine).valid {
            break tried;
        }
        nonce += 1;
    };
    for at in 2..batch.len() {
        let before = batch[at - 1].hash.clone();
        batch[at] = changed(&network, &batch[at], |block| block.prev_hash = before);
    }
    let list = wanted(&mined, &batch, NOW).expect("the blocks follow the newest");
    assert_eq!(list.len(), 6, "nothing here needs a proof");
    let asked_before = engine.asked.load(Ordering::SeqCst);
    assert_eq!(
        keeper.proofs.work_out(&list),
        4,
        "the four blocks under the first key, the block without the work among them"
    );
    assert_eq!(keeper.proofs.worked_out_ahead(), 4);
    assert_eq!(engine.asked.load(Ordering::SeqCst) - asked_before, 4);

    // With every proof good, the next key's group follows.
    let good = wanted(&mined, &chain[3..9], NOW).unwrap();
    assert_eq!(keeper.proofs.work_out(&good), 6);
    assert_eq!(keeper.proofs.worked_out_ahead(), 10);
}

/// `randomXVerifyTogether`: where no engine can be made for the key,
/// nothing is prepared and nothing is counted.
#[test]
fn nothing_is_prepared_when_there_is_no_memory_for_the_key() {
    let (mined, engine, chain) = node_two_blocks_in(4, 8, all_random_x);
    let keeper = &mined.node.keeper;
    let list = wanted(&mined, &chain[3..9], NOW).unwrap();
    *engine.no_memory_for.lock().unwrap() = Some(decode_hex(&chain[4].hash).unwrap());
    assert_eq!(
        keeper.proofs.work_out(&list),
        4,
        "the first key's four; the second key's group is not prepared"
    );
    assert_eq!(keeper.proofs.worked_out_ahead(), 4);
    *engine.no_memory_for.lock().unwrap() = Some(decode_hex(&chain[0].hash).unwrap());
    let asked_before = engine.asked.load(Ordering::SeqCst);
    assert_eq!(keeper.proofs.work_out(&list), 0);
    assert_eq!(keeper.proofs.worked_out_ahead(), 4);
    assert_eq!(
        engine.asked.load(Ordering::SeqCst) - asked_before,
        1,
        "the engine is tried once for a key it has no memory for, not once for every core"
    );
}

/// `randomXVerify`: an answer worked out ahead is counted as found ready
/// each time it is used, and is not asked of the engine. `releaseProofHelp`
/// lets the answers go; and what was prepared for the blocks before is let
/// go when the next are prepared, even when there is nothing to work out
/// for them.
#[test]
fn what_was_worked_out_ahead_is_kept_until_it_is_let_go() {
    let (mined, engine, chain) = node_two_blocks_in(4, 8, all_random_x);
    let keeper = &mined.node.keeper;
    let list = wanted(&mined, &chain[3..5], NOW).unwrap();
    let asked = || engine.asked.load(Ordering::SeqCst);
    let hash = |wanted: &Wanted| keeper.proofs.hash(&wanted.key, &wanted.blob);
    let true_hash = |wanted: &Wanted| Some(sha256(&[&wanted.key[..], &wanted.blob[..]].concat()));

    assert_eq!(keeper.proofs.work_out(&list), 2);
    let before = asked();
    assert_eq!(hash(&list[0]), true_hash(&list[0]));
    assert_eq!(hash(&list[0]), true_hash(&list[0]));
    assert_eq!(keeper.proofs.found_ready(), 2);
    assert_eq!(asked(), before, "the engine is not asked for what is ready");

    keeper.proofs.release();
    assert_eq!(hash(&list[0]), true_hash(&list[0]));
    assert_eq!(asked(), before + 1, "let go: the engine is asked");
    assert_eq!(keeper.proofs.found_ready(), 2);
    assert_eq!(hash(&list[0]), true_hash(&list[0]));
    assert_eq!(
        asked(),
        before + 1,
        "an answer the engine gave is kept for a repeat check"
    );

    // Preparing the next blocks lets the last ones go.
    assert_eq!(keeper.proofs.work_out(&list), 2);
    assert_eq!(hash(&list[1]), true_hash(&list[1]));
    assert_eq!(keeper.proofs.found_ready(), 3);
    assert_eq!(keeper.proofs.work_out(&[]), 0);
    let before = asked();
    assert_eq!(hash(&list[1]), true_hash(&list[1]));
    assert_eq!(asked(), before + 1);
    assert_eq!(keeper.proofs.found_ready(), 3);
}

/// `randomXVerify`: once more than 4,096 answers are kept for repeat
/// checks ("len(rxVerifier.results) > 4096"), they are all let go before
/// the next is kept.
#[test]
fn the_answers_kept_for_repeat_checks_are_let_go_past_4096() {
    let (mined, engine, _) = node_two_blocks_in(1, 2, all_random_x);
    let proofs = &mined.node.keeper.proofs;
    let asked = || engine.asked.load(Ordering::SeqCst);
    let key = b"a key";
    let input = |number: u32| number.to_le_bytes();
    // The node's own two blocks are kept already; the table is filled to
    // 4,097 answers in all.
    let held = asked();
    for number in 0..(4097 - held as u32) {
        proofs.hash(key, &input(number));
    }
    let before = asked();
    proofs.hash(key, &input(0));
    assert_eq!(asked(), before, "4,097 answers are all still kept");
    // One more: the table is emptied first.
    proofs.hash(key, &input(1_000_000));
    proofs.hash(key, &input(1_000_000));
    assert_eq!(asked(), before + 1);
    proofs.hash(key, &input(0));
    assert_eq!(asked(), before + 2, "the first answer was let go");
}

/// `TriggerActiveReSyncPass`: "standsOn = GetLatestBlockInternal().Hash" at
/// the end of each group of blocks. The newest block is looked at again
/// before each group is checked, against the newest block as the last group
/// left it. Here the chain goes back to the block the pass began on while the
/// proofs of the second group are worked out; the pass ends there, without
/// blaming the source, and another is to follow.
#[test]
fn a_newest_block_that_changed_between_two_groups_ends_the_pass_without_blame() {
    let (mined, engine, chain) = node_two_blocks_in(2, 22, all_random_x);
    let keeper = Arc::clone(&mined.node.keeper);
    let peer = StandIn::honest("seed", &chain);
    let source = mined.as_only_seed(&peer);
    // The first group is blocks 3 to 10, eight proofs. The ninth is the
    // first of the second group.
    let at = engine.asked.load(Ordering::SeqCst) + 9;
    let node = Arc::downgrade(&keeper);
    *engine.at_call.lock().unwrap() = Some((
        at,
        Arc::new(move || {
            let keeper = node.upgrade().expect("the node");
            let _still = keeper.hold_still();
            assert_eq!(keeper.roll_back_to(2).len(), 8);
        }),
    ));
    keeper.take_said();

    assert!(keeper.run_one_pass());
    let said = keeper.take_said();
    assert_eq!(mined.tip().height, 2, "{said:?}");
    assert!(
        said.contains(&Said::ChangedOnTheWay {
            source: source.clone()
        }),
        "{said:?}"
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source was held to a change it did not make: {said:?}"
    );
    assert!(keeper.requests.has_missed(), "another pass is asked for");
}

/// `placeOnTipJudged`: "if block.Index != tip.Index+1 || block.PrevHash !=
/// tip.Hash { return false, blockNotJudged }". The check comes before the
/// judging, which under RandomX costs a proof. A block that is dated, built
/// and named as a good block is, but stands at the newest block's height, or
/// on another block than the newest, is not judged: the engine is not asked.
#[test]
fn a_block_that_does_not_stand_on_the_newest_block_costs_no_proof() {
    let (mined, engine, chain) = node_two_blocks_in(1, 4, all_random_x);
    let network = mined.network().clone();
    let keeper = &mined.node.keeper;
    let asked_before = engine.asked.load(Ordering::SeqCst);

    // At the newest block's height, naming the newest block as its parent.
    let at_the_newest_height = changed(&network, &chain[2], |block| {
        block.prev_hash = chain[2].hash.clone()
    });
    assert_eq!(
        keeper.place_on_tip_judged(&at_the_newest_height),
        (false, Verdict::NotJudged)
    );
    assert_eq!(
        engine.asked.load(Ordering::SeqCst),
        asked_before,
        "a proof was worked out for a block at the newest block's height"
    );

    // One above the newest block, naming another block as its parent.
    let on_another_block = changed(&network, &chain[3], |block| {
        block.prev_hash = chain[1].hash.clone()
    });
    assert_eq!(
        keeper.place_on_tip_judged(&on_another_block),
        (false, Verdict::NotJudged)
    );
    assert_eq!(
        engine.asked.load(Ordering::SeqCst),
        asked_before,
        "a proof was worked out for a block on another block than the newest"
    );

    // And the block that does stand on the newest is judged, and costs one.
    assert_eq!(
        keeper.place_on_tip_judged(&chain[3]),
        (true, Verdict::Sound)
    );
    assert_eq!(engine.asked.load(Ordering::SeqCst), asked_before + 1);
}

/// `followsOurNewestBlock`: "block.Index != tip.Index+1 || block.PrevHash !=
/// tip.Hash". A first block that names the newest block as its parent but is
/// not the block after it (it is at its height, or two above it, or at a
/// height far away) is not one the rules could take, and nothing is worked
/// out for the blocks that follow it.
#[test]
fn nothing_is_worked_out_for_a_first_block_that_is_not_one_above_the_newest() {
    let (mined, _, chain) = node_two_blocks_in(4, 8, all_random_x);
    let network = mined.network().clone();
    assert_eq!(chain[2].hash, mined.tip().hash, "set-up");
    for height in [2, 4, 5, 1_000] {
        let mut batch = chain[3..6].to_vec();
        batch[0] = changed(&network, &chain[3], |block| block.height = height);
        assert_eq!(
            wanted(&mined, &batch, NOW),
            None,
            "a first block naming the newest block as its parent, at height {height}"
        );
    }
}

/// An engine whose answer depends on where the key ends and the blob begins.
struct SplitEngine {
    asked: Arc<AtomicUsize>,
}

impl RandomX for SplitEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Some(sha256(&[&[key.len() as u8][..], key, input].concat()))
    }
}

/// `randomXVerify`: "rxVerifier.results[string(key)+string(blob)]". The Go
/// program keeps an answer under the key and then the blob, run together,
/// so a key and a blob that run together as another pair does find that
/// pair's answer. The keys and blobs of real blocks are always of the same
/// lengths and never do. Here an answer is kept under its own key and its
/// own blob, whatever their lengths (the second outside review, part 1,
/// F-03; number 127 in `PARITY.md`).
#[test]
fn an_answer_is_kept_under_its_own_key_and_its_own_blob() {
    let asked = Arc::new(AtomicUsize::new(0));
    let engine = SplitEngine {
        asked: Arc::clone(&asked),
    };
    let proofs = Proofs::new(
        Box::new(SplitEngine {
            asked: Arc::clone(&asked),
        }),
        1,
    );
    let first = proofs.hash(b"ab", b"c").expect("an answer");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // Key "a" and blob "bc" run together as "abc", as "ab" and "c" do.
    // They are another proof, and have another answer.
    let second = proofs.hash(b"a", b"bc").expect("an answer");
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "found under another's name"
    );
    assert_ne!(second, first);
    assert_eq!(Some(second), engine.hash(b"a", b"bc"));
    // Each is found again under its own.
    assert_eq!(proofs.hash(b"ab", b"c"), Some(first));
    assert_eq!(proofs.hash(b"a", b"bc"), Some(second));
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

/// An engine whose answer depends on where the key ends, and on which way
/// the key's programs are made.
struct MarkedEngine;

impl MarkedEngine {
    fn answer(published: bool, key: &[u8], input: &[u8]) -> [u8; 32] {
        sha256(&[&[u8::from(published), key.len() as u8][..], key, input].concat())
    }
}

impl RandomX for MarkedEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        Some(MarkedEngine::answer(false, key, input))
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        Some(MarkedEngine::answer(true, key, input))
    }
}

fn wanted_of(published: bool, key: &[u8], blob: &[u8]) -> Wanted {
    Wanted {
        key: key.to_vec(),
        blob: blob.to_vec(),
        target: "f".repeat(64),
        published,
    }
}

// Part 1, F-03 (and part 2, F-03): the mark for the published way was
// written after the blob, so a blob that ends with the mark's own letters
// was taken for the other way's proof.
#[test]
fn a_blob_that_ends_as_the_mark_does_is_not_taken_for_the_published_way() {
    let longer = [&b"blob"[..], b"|published"].concat();
    // Asked one after the other.
    let proofs = Proofs::new(Box::new(MarkedEngine), 1);
    assert_eq!(
        proofs.hash_published(b"key", b"blob"),
        Some(MarkedEngine::answer(true, b"key", b"blob"))
    );
    assert_eq!(
        proofs.hash(b"key", &longer),
        Some(MarkedEngine::answer(false, b"key", &longer))
    );
    // Worked out ahead, both in one go.
    let proofs = Proofs::new(Box::new(MarkedEngine), 2);
    let both = [
        wanted_of(true, b"key", b"blob"),
        wanted_of(false, b"key", &longer),
    ];
    assert_eq!(proofs.work_out(&both), 2);
    assert_eq!(
        proofs.hash_published(b"key", b"blob"),
        Some(MarkedEngine::answer(true, b"key", b"blob"))
    );
    assert_eq!(
        proofs.hash(b"key", &longer),
        Some(MarkedEngine::answer(false, b"key", &longer))
    );
    assert_eq!(proofs.found_ready(), 2);
}

/// An engine that gives the right hash when asked for one alone, and
/// hashes that are all ones when asked for several together: the worst a
/// fault in the quicker way could do.
struct WrongTogether {
    alone: Arc<AtomicUsize>,
}

impl RandomX for WrongTogether {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.alone.fetch_add(1, Ordering::SeqCst);
        Some(MarkedEngine::answer(false, key, input))
    }

    fn hash_each(&self, _: bool, _: &[u8], inputs: &[&[u8]]) -> Option<Vec<[u8; 32]>> {
        Some(vec![[0xff; 32]; inputs.len()])
    }
}

// Several proofs are worked out together by a quicker way than one alone
// (`made_items` in `cvn-randomx`). An answer of that way that falls short
// of what its block asks for is not kept: the judging then finds none,
// works the proof out alone, the plain way, and only that refuses a block.
// An answer that does not fall short is kept as before.
#[test]
fn an_answer_worked_out_ahead_that_falls_short_is_not_kept() {
    for threads in [1, 3] {
        let alone = Arc::new(AtomicUsize::new(0));
        let proofs = Proofs::new(
            Box::new(WrongTogether {
                alone: Arc::clone(&alone),
            }),
            threads,
        );
        // Each asks for more work than all ones is, and no more than the
        // right hash is: its own right hash is its target.
        let blobs: [&[u8]; 4] = [b"first", b"second", b"third", b"fourth"];
        let list: Vec<Wanted> = blobs
            .iter()
            .map(|blob| Wanted {
                target: cvn_core::pow::work_value(&MarkedEngine::answer(false, b"key", blob)),
                ..wanted_of(false, b"key", blob)
            })
            .collect();
        // The work stops after a group with an answer that falls short,
        // as it did.
        proofs.work_out(&list);
        let asked_alone = alone.load(Ordering::SeqCst);
        // The judging asks for each. No answer of all ones is given it.
        for blob in blobs {
            assert_eq!(
                proofs.hash(b"key", blob),
                Some(MarkedEngine::answer(false, b"key", blob)),
                "{threads} threads"
            );
        }
        // Those that fell short were worked out again, alone.
        assert!(
            alone.load(Ordering::SeqCst) > asked_alone,
            "{threads} threads"
        );
    }
}

// Part 1, F-03: two groups under two keys were kept in one table under the
// key and the blob run together.
#[test]
fn proofs_worked_out_ahead_under_two_keys_are_each_kept_under_their_own() {
    let proofs = Proofs::new(Box::new(MarkedEngine), 2);
    let two = [
        wanted_of(false, b"key_prefix", b"_and_blob"),
        wanted_of(false, b"key_prefix_and", b"_blob"),
    ];
    assert_eq!(proofs.work_out(&two), 2);
    assert_eq!(
        proofs.hash(b"key_prefix", b"_and_blob"),
        Some(MarkedEngine::answer(false, b"key_prefix", b"_and_blob"))
    );
    assert_eq!(
        proofs.hash(b"key_prefix_and", b"_blob"),
        Some(MarkedEngine::answer(false, b"key_prefix_and", b"_blob"))
    );
}

// The second outside review (part 1, section 8) had a proof whose work is
// exactly what its block asks for count as falling short, and no test
// noticed: no test asked for exactly the work a hash has.
#[test]
fn a_proof_with_exactly_the_work_asked_for_does_not_end_the_working_ahead() {
    let exactly = cvn_core::pow::work_value(&MarkedEngine::answer(false, b"first key", b"a blob"));
    let asking = |target: String| {
        [
            Wanted {
                target,
                ..wanted_of(false, b"first key", b"a blob")
            },
            wanted_of(false, b"second key", b"a blob"),
        ]
    };
    let proofs = Proofs::new(Box::new(MarkedEngine), 2);
    assert_eq!(
        proofs.work_out(&asking(exactly.clone())),
        2,
        "the group under the second key was not worked out"
    );

    // One less than the hash has, and the working ahead ends with the
    // first group.
    let low = u128::from_str_radix(&exactly[32..], 16).expect("hex digits");
    assert!(low > 0, "set-up: the hash's low half is not nought");
    let one_less = format!("{}{:032x}", &exactly[..32], low - 1);
    assert!(one_less < exactly);
    let proofs = Proofs::new(Box::new(MarkedEngine), 2);
    assert_eq!(proofs.work_out(&asking(one_less)), 1);
}

// Part 1, F-08: a number of cores no machine has, and a name no thread can
// bear, end nothing.
#[test]
fn any_number_of_cores_and_any_name_for_the_workers_are_taken() {
    let mut network = Network::named_as_go("devnet").expect("the network");
    all_random_x(&mut network);
    let proofs = Proofs::new(Box::new(MarkedEngine), usize::MAX);
    assert_eq!(proofs.at_once(&network), usize::MAX);
    assert_eq!(proofs.work_out(&[wanted_of(false, b"key", b"blob")]), 1);

    let named = Proofs::new(Box::new(MarkedEngine), 2).with_workers_named("a\0name");
    let three = [
        wanted_of(false, b"key", b"one"),
        wanted_of(false, b"key", b"two"),
        wanted_of(false, b"key", b"three"),
    ];
    assert_eq!(named.work_out(&three), 3);
    assert_eq!(
        named.hash(b"key", b"three"),
        Some(MarkedEngine::answer(false, b"key", b"three"))
    );
    assert_eq!(named.found_ready(), 1);
}

// ---------------------------------------------------------------------------
// The full check of a chain file, with its proofs worked out ahead (the Go
// program's full check works every proof out on one core; see `PORTING.md`,
// "Backups of the chain").
// ---------------------------------------------------------------------------

/// An engine that answers at once, as `QuickEngine` does, and notes the
/// name of every thread that asks it. It falls over when a thread of one
/// name asks, if it was told to.
#[derive(Clone, Default)]
struct NotingEngine {
    asked: Arc<AtomicUsize>,
    by: Arc<std::sync::Mutex<Vec<Option<String>>>>,
    falls_over_for: Option<String>,
}

impl RandomX for NotingEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let name = std::thread::current().name().map(str::to_string);
        if name.is_some() && name == self.falls_over_for {
            panic!("the engine fell over");
        }
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.by.lock().unwrap().push(name);
        Some(sha256(&[key, input].concat()))
    }
}

/// A backup of a chain of twelve blocks, every one mined with RandomX, with
/// the folder it is in, the network, and what the quick check says of it.
fn a_backup_of_twelve_blocks() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    Network,
    cvn_store::check::FileReport,
) {
    let (mined, _, chain) = node_two_blocks_in(1, 12, all_random_x);
    for block in &chain[3..] {
        mined.node.hold(block);
    }
    let folder = tempfile::tempdir().expect("a folder");
    let chain_file = folder.path().join("cvn_devnet.db");
    let (backup, report) = mined
        .node
        .keeper
        .with_chain(|chain| {
            cvn_store::backup::write_backup(
                chain,
                &chain_file,
                &folder.path().join("backups"),
                7,
                NOW,
            )
        })
        .unwrap_or_else(|error| panic!("set-up: no backup was made: {error}"));
    assert_eq!(report.height, 12);
    (folder, backup, mined.network().clone(), report)
}

/// The full check of the backup, with this engine and with this to work
/// proofs out ahead.
fn full_check_with(
    folder: &std::path::Path,
    backup: &std::path::Path,
    network: &Network,
    engine: &dyn RandomX,
    ahead: Option<&dyn cvn_store::replay::ProofsAhead>,
) -> Result<cvn_store::check::FileReport, String> {
    cvn_store::replay::replay_chain_file(
        backup,
        &folder.join("cvn_devnet.db"),
        network,
        Some(&network.genesis_block().hash),
        engine,
        ahead,
        &|| NOW,
        &mut |_| {},
    )
}

/// With the node's keeper of proofs handed to it, the full check has the
/// proofs of the next blocks worked out together, on threads that bear the
/// name they were given, and each proof is worked out once: the judging of
/// a block and the storing of it both find the answer ready. What the check
/// says of the file is what it says without.
#[test]
fn a_full_check_has_its_proofs_worked_out_ahead_and_once_each() {
    let (folder, backup, network, report) = a_backup_of_twelve_blocks();

    // Without the keeper, every proof is worked out twice, on the thread
    // that checks: once to judge the block and once to store it.
    let alone = NotingEngine::default();
    assert_eq!(
        full_check_with(folder.path(), &backup, &network, &alone, None),
        Ok(report.clone())
    );
    assert_eq!(alone.asked.load(Ordering::SeqCst), 24);
    let here = std::thread::current().name().map(str::to_string);
    assert!(alone.by.lock().unwrap().iter().all(|name| *name == here));

    // With it, on four cores.
    let engine = NotingEngine::default();
    let proofs = Proofs::new(Box::new(engine.clone()), 4).with_workers_named("named by the test");
    assert_eq!(
        full_check_with(folder.path(), &backup, &network, &proofs, Some(&proofs)),
        Ok(report.clone())
    );
    assert_eq!(
        engine.asked.load(Ordering::SeqCst),
        12,
        "the engine is asked once for each block"
    );
    assert_eq!(proofs.worked_out_ahead(), 12, "one for each block");
    assert_eq!(
        proofs.found_ready(),
        24,
        "the judging of a block and the storing of it each find its proof ready"
    );
    let by = engine.by.lock().unwrap().clone();
    assert!(
        by.iter()
            .any(|name| name.as_deref() == Some("named by the test")),
        "no proof was worked out on another thread: {by:?}"
    );
    assert!(
        by.iter()
            .all(|name| *name == here || name.as_deref() == Some("named by the test")),
        "a thread that worked a proof out bears another name: {by:?}"
    );

    // With the keeper on one core the proofs are worked out ahead too, and
    // each is still worked out once.
    let engine = NotingEngine::default();
    let proofs = Proofs::new(Box::new(engine.clone()), 1);
    assert_eq!(
        full_check_with(folder.path(), &backup, &network, &proofs, Some(&proofs)),
        Ok(report)
    );
    assert_eq!(engine.asked.load(Ordering::SeqCst), 12);
    assert_eq!(proofs.worked_out_ahead(), 12);
    let names = std::fs::read_dir(folder.path())
        .expect("the folder can be read")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.contains(".fullcheck-"))
        .count();
    assert_eq!(names, 0, "a scratch file was left behind");
}

/// A fault on a thread that works proofs out ahead is reported by the full
/// check as its answer, as a fault on its own thread is: the file did not
/// pass, and nothing is thrown at the caller.
#[test]
fn a_fault_while_proofs_are_worked_out_ahead_is_the_full_checks_answer() {
    let (folder, backup, network, _) = a_backup_of_twelve_blocks();
    let engine = NotingEngine {
        falls_over_for: Some("named by the test".to_string()),
        ..NotingEngine::default()
    };
    let proofs = Proofs::new(Box::new(engine), 4).with_workers_named("named by the test");
    let refused = full_check_with(folder.path(), &backup, &network, &proofs, Some(&proofs))
        .expect_err("a check that fell over passed the file");
    assert!(
        refused.starts_with(&format!(
            "{}: the full check could not be run: ",
            backup.display()
        )),
        "{refused}"
    );
}

// ---------------------------------------------------------------------------
// Proofs worked out several at a time (`RandomX::hash_each`), a few for each
// core, with the proofs of the two ways of making a key's programs mixed.
// ---------------------------------------------------------------------------

/// What the engine below answers: its two ways give different hashes, and
/// the hash depends on the key and the blob.
fn hash_by_hand(published: bool, key: &[u8], blob: &[u8]) -> [u8; 32] {
    let way: &[u8] = if published { b"published|" } else { b"plain|" };
    sha256(&[way, key, b"|", blob].concat())
}

/// What a test makes `ByEach` do when it is asked for several hashes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answers {
    /// Every hash.
    All,
    /// None at all.
    Nothing,
    /// One hash fewer than there are inputs.
    OneFewer,
    /// One hash more than there are inputs.
    OneMore,
}

/// One call of `hash_each`: whether it was for the published way, and the
/// inputs.
type Call = (bool, Vec<Vec<u8>>);

/// An engine that works several hashes out as `hash_each` and notes each
/// call: whether it was for the published way, and the blobs.
#[derive(Clone)]
struct ByEach {
    answers: Answers,
    /// The answers are those of `answers` only under this key; under any
    /// other every hash is given. Under every key if nothing is named.
    only_under: Option<Vec<u8>>,
    calls: Arc<std::sync::Mutex<Vec<Call>>>,
    asked: Arc<AtomicUsize>,
}

impl ByEach {
    fn new(answers: Answers) -> Self {
        ByEach {
            answers,
            only_under: None,
            calls: Arc::default(),
            asked: Arc::default(),
        }
    }
}

impl RandomX for ByEach {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Some(hash_by_hand(false, key, input))
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Some(hash_by_hand(true, key, input))
    }

    fn hash_each(&self, published: bool, key: &[u8], inputs: &[&[u8]]) -> Option<Vec<[u8; 32]>> {
        self.calls.lock().unwrap().push((
            published,
            inputs.iter().map(|input| input.to_vec()).collect(),
        ));
        let mut hashes: Vec<[u8; 32]> = inputs
            .iter()
            .map(|input| hash_by_hand(published, key, input))
            .collect();
        let answers = match &self.only_under {
            Some(only) if only != key => Answers::All,
            _ => self.answers,
        };
        match answers {
            Answers::All => Some(hashes),
            Answers::Nothing => None,
            Answers::OneFewer => {
                hashes.pop();
                Some(hashes)
            }
            Answers::OneMore => {
                hashes.push([7; 32]);
                Some(hashes)
            }
        }
    }
}

/// Proofs under one key, one for each flag, for the way their hashes are to
/// be made. A blob begins with `P` for the published way and `A` for the
/// other, so that an engine can tell the two kinds apart, and each is its
/// own. A target nothing falls short of.
fn proofs_under(key: &[u8], ways: &[bool]) -> Vec<Wanted> {
    ways.iter()
        .enumerate()
        .map(|(i, published)| Wanted {
            key: key.to_vec(),
            blob: vec![if *published { b'P' } else { b'A' }, i as u8, 9, 9],
            target: "f".repeat(64),
            published: *published,
        })
        .collect()
}

/// Both ways in one group, in an order that puts both in every run of four a
/// core takes (the first of the group is worked out apart from them).
#[test]
fn proofs_of_both_ways_are_each_given_the_hash_made_their_own_way_and_kept_in_their_own_place() {
    let engine = ByEach::new(Answers::All);
    let proofs = Proofs::new(Box::new(engine.clone()), 4);
    let key = b"a key for both ways";
    // Thirteen: the first, and three runs of four after it.
    let ways: Vec<bool> = (0..13).map(|i| i % 3 == 1).collect();
    let list = proofs_under(key, &ways);
    assert_eq!(proofs.work_out(&list), 13);
    assert_eq!(proofs.worked_out_ahead(), 13);
    let asked = engine.asked.load(Ordering::SeqCst);

    for (i, wanted) in list.iter().enumerate() {
        let found = if wanted.published {
            proofs.hash_published(key, &wanted.blob)
        } else {
            proofs.hash(key, &wanted.blob)
        };
        assert_eq!(
            found,
            Some(hash_by_hand(wanted.published, key, &wanted.blob)),
            "proof {i}"
        );
    }
    assert_eq!(proofs.found_ready(), 13, "every one was found ready");
    assert_eq!(
        engine.asked.load(Ordering::SeqCst),
        asked,
        "and none was worked out again"
    );
    // A blob is not found ready the other way: that way's hash is not kept.
    let (plain, published) = (&list[0], &list[1]);
    assert!(!plain.published && published.published);
    assert_eq!(
        proofs.hash_published(key, &plain.blob),
        Some(hash_by_hand(true, key, &plain.blob))
    );
    assert_eq!(
        proofs.hash(key, &published.blob),
        Some(hash_by_hand(false, key, &published.blob))
    );
    assert_eq!(proofs.found_ready(), 13);
    assert_eq!(engine.asked.load(Ordering::SeqCst), asked + 2);
}

#[test]
fn the_engine_is_given_several_inputs_at_once_and_never_inputs_of_two_ways_together() {
    let engine = ByEach::new(Answers::All);
    // Two cores, eight proofs (a whole group for two cores): more proofs
    // than cores, and the runs of four are cut from the seven after the
    // first.
    let proofs = Proofs::new(Box::new(engine.clone()), 2);
    let key = b"a key for the calls";
    let ways = [false, false, false, true, true, false, false, true];
    let list = proofs_under(key, &ways);
    assert_eq!(proofs.work_out(&list), 8);

    let calls = engine.calls.lock().unwrap();
    assert!(
        calls.iter().any(|(_, blobs)| blobs.len() > 1),
        "no call had more than one input"
    );
    for (published, blobs) in calls.iter() {
        assert!(!blobs.is_empty(), "a call with nothing to work out");
        assert!(blobs.len() <= PROOFS_AT_ONCE_PER_THREAD);
        for blob in blobs {
            assert_eq!(
                blob[0] == b'P',
                *published,
                "an input of the other way in a call for published={published}"
            );
        }
    }
    // The first proof was worked out alone, the other seven through
    // `hash_each`, each once.
    let mut given: Vec<Vec<u8>> = calls
        .iter()
        .flat_map(|(_, blobs)| blobs.iter().cloned())
        .collect();
    given.sort();
    let mut expected: Vec<Vec<u8>> = list[1..].iter().map(|wanted| wanted.blob.clone()).collect();
    expected.sort();
    assert_eq!(given, expected);
    assert_eq!(engine.asked.load(Ordering::SeqCst), 1);
}

/// `randomXVerifyTogether`, when the engine could work nothing out for the
/// key: nothing is prepared, as when it has no memory for it.
#[test]
fn nothing_is_prepared_for_a_group_when_the_engine_gives_no_hashes_together() {
    let engine = ByEach::new(Answers::Nothing);
    let proofs = Proofs::new(Box::new(engine.clone()), 4);
    let key = b"a key without hashes";
    let list = proofs_under(key, &[false, true, false, true, false, false]);
    assert_eq!(proofs.work_out(&list), 0);
    assert_eq!(proofs.worked_out_ahead(), 0);
    // Nothing was prepared: each is worked out by the engine when asked.
    let asked = engine.asked.load(Ordering::SeqCst);
    for wanted in &list {
        let found = if wanted.published {
            proofs.hash_published(key, &wanted.blob)
        } else {
            proofs.hash(key, &wanted.blob)
        };
        assert_eq!(
            found,
            Some(hash_by_hand(wanted.published, key, &wanted.blob))
        );
    }
    assert_eq!(proofs.found_ready(), 0);
    assert_eq!(engine.asked.load(Ordering::SeqCst), asked + list.len());
}

/// The proofs of the keys before it stay prepared, and no key after it is
/// tried.
#[test]
fn a_key_whose_group_the_engine_gives_no_hashes_for_ends_the_work_after_the_keys_before_it() {
    let mut engine = ByEach::new(Answers::Nothing);
    engine.only_under = Some(b"second".to_vec());
    let proofs = Proofs::new(Box::new(engine.clone()), 4);
    let mut list = proofs_under(b"first", &[false, true, false, false]);
    list.extend(proofs_under(b"second", &[false, true, true, false]));
    list.extend(proofs_under(b"third", &[false, false]));
    assert_eq!(proofs.work_out(&list), 4, "only the first key's group");
    assert_eq!(proofs.worked_out_ahead(), 4);
    assert_eq!(
        proofs.hash_published(b"first", &list[1].blob),
        Some(hash_by_hand(true, b"first", &list[1].blob))
    );
    assert_eq!(proofs.found_ready(), 1);
    assert!(proofs.hash(b"third", &list[8].blob).is_some());
    assert_eq!(proofs.found_ready(), 1, "the third key was not prepared");
}

/// An engine that gives back fewer hashes than it was given inputs: the
/// group is not prepared, and no hash is kept for any proof in it. There
/// are five proofs: the first is worked out alone, and the other four are
/// one core's full share, so the engine is asked once for four and gives
/// three. (With six, the last would be asked for alone and get nothing,
/// which hides a keeper that spreads three hashes over four proofs.)
#[test]
fn nothing_is_prepared_for_a_group_when_the_engine_gives_fewer_hashes_than_inputs() {
    let engine = ByEach::new(Answers::OneFewer);
    let proofs = Proofs::new(Box::new(engine.clone()), 4);
    let key = b"a key with too few hashes";
    let list = proofs_under(key, &[false, false, false, false, false]);
    assert_eq!(proofs.work_out(&list), 0);
    assert_eq!(proofs.worked_out_ahead(), 0);
    let asked = engine.asked.load(Ordering::SeqCst);
    for wanted in &list {
        assert_eq!(
            proofs.hash(key, &wanted.blob),
            Some(hash_by_hand(false, key, &wanted.blob))
        );
    }
    assert_eq!(proofs.found_ready(), 0, "none was kept ahead");
    assert_eq!(
        engine.asked.load(Ordering::SeqCst),
        asked + list.len(),
        "each was worked out by the engine when asked"
    );
}

/// An engine that gives back more hashes than it was given inputs is not
/// believed either: nothing says which hash is whose.
#[test]
fn nothing_is_prepared_for_a_group_when_the_engine_gives_more_hashes_than_inputs() {
    let engine = ByEach::new(Answers::OneMore);
    let proofs = Proofs::new(Box::new(engine.clone()), 4);
    let key = b"a key with too many hashes";
    let list = proofs_under(key, &[false, false, false, false, false]);
    assert_eq!(proofs.work_out(&list), 0);
    assert_eq!(proofs.worked_out_ahead(), 0);
}

/// A group too short to give every core its four is spread over the cores:
/// five proofs on four cores are the first alone and then one for each
/// core, not four for one core while three stand idle. Nine are the first
/// and two for each core.
#[test]
fn a_short_group_is_spread_over_the_cores_before_a_core_is_given_several() {
    for (count, at_a_time, calls_wanted) in [(5, 1, 4), (9, 2, 4), (4, 1, 3), (13, 3, 4)] {
        let engine = ByEach::new(Answers::All);
        let proofs = Proofs::new(Box::new(engine.clone()), 4);
        let key = b"a key for a short group";
        let list = proofs_under(key, &vec![false; count]);
        assert_eq!(proofs.work_out(&list), count);
        let calls = engine.calls.lock().unwrap();
        assert_eq!(calls.len(), calls_wanted, "{count} proofs");
        for (_, inputs) in calls.iter() {
            assert_eq!(inputs.len(), at_a_time, "{count} proofs");
        }
    }
}

/// A run of one is short by its only hash: it must not leave a place of the
/// group filled either.
#[test]
fn a_group_with_runs_of_one_and_too_few_hashes_for_each_is_not_prepared() {
    let engine = ByEach::new(Answers::OneFewer);
    let proofs = Proofs::new(Box::new(engine.clone()), 2);
    let key = b"a key with runs of one";
    let list = proofs_under(key, &[false, true, false, true, false]);
    assert_eq!(proofs.work_out(&list), 0);
    assert_eq!(proofs.worked_out_ahead(), 0);
    for wanted in &list {
        let _ = if wanted.published {
            proofs.hash_published(key, &wanted.blob)
        } else {
            proofs.hash(key, &wanted.blob)
        };
    }
    assert_eq!(proofs.found_ready(), 0);
}
