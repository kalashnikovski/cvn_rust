//! From `proof_ahead_test.go`: four of its five tests (the fifth, which seed
//! answers soonest, is of choosing a source and is with those). Every one
//! works RandomX hashes out for real, on a node of its own (`OwnNode`).
//!
//! What a test of the Go file looks at that the Rust node keeps private is
//! named where it stood: the answers kept (`rxVerifier.prepared`), the
//! machines kept spare (`engine.spare`) and the engines built
//! (`rxVerifier.engines`). `forgetProofs` has no counterpart either: the
//! node's checking engine remembers every answer it worked out, and a test
//! cannot empty it. The tests below never ask the engine for a proof before
//! the proof is wanted, so nothing is remembered that would spoil them.

use std::sync::Arc;
use std::time::Instant;

use cvn_core::block::{block_hash, block_hash_with_digest, pow_commitment, transactions_digest};
use cvn_core::chain::Verdict;
use cvn_core::hash::decode_hex;
use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::{RandomX, pow_blob};
use cvn_core::wire::Block;
use cvn_node::proofs::{PROOFS_AT_ONCE_PER_THREAD, Proofs, Wanted};

use crate::common::{NoRandomX, test_address};
use crate::helpers::{OwnNode, own_node};
use crate::support::StandIn;

/// A network mined with RandomX from the first block, whose key changes every
/// `key_epoch` blocks and is two blocks behind (Go: `startRandomXChain`, and
/// the settings a test sets after it).
fn random_x_settings(
    min_difficulty: i64,
    initial_difficulty: i64,
    key_epoch: i64,
) -> impl FnOnce(&mut Network) {
    move |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty,
            start_difficulty: 0,
        }];
        network.initial_difficulty = initial_difficulty;
        network.key_epoch_blocks = key_epoch;
        network.key_lag_blocks = 2;
    }
}

/// The key and the blob of a block's proof, with the key block taken from
/// the chain the block stands on (Go: `powKeyFor` and `powBlob`).
fn key_and_blob(network: &Network, chain: &[Block], block: &Block) -> (Vec<u8>, Vec<u8>) {
    let key_height = network.pow_key_height(block.height);
    let key = decode_hex(&chain[key_height as usize].hash)
        .unwrap_or_else(|| panic!("block #{}: no key", block.height));
    let blob = pow_blob(&pow_commitment(network, block), block.nonce as u32)
        .expect("a block has a commitment");
    (key, blob.to_vec())
}

/// Works out ahead the proofs of a batch (Go: `prepareProofs`), and says how
/// many were worked out.
fn prepare_proofs(node: &OwnNode, batch: &[Block]) -> usize {
    let keeper = &node.keeper;
    let wanted = keeper.with_chain(|chain| keeper.proofs.wanted(chain, batch, keeper.clock.unix()));
    wanted.map_or(0, |wanted| keeper.proofs.work_out(&wanted))
}

/// Takes a block as the node does, after the check: judged sound, and stored
/// (Go: `ValidateBlockSignatures(block) && SaveBlockToStorageInternal(block)`).
fn validates_and_stores(node: &OwnNode, block: &Block) -> bool {
    node.keeper.judge(block) == Verdict::Sound
        && node
            .keeper
            .with_file(|chain| chain.store(block.clone(), &node.keeper.proofs))
            .is_ok()
}

/// The proofs worked out ahead for a batch are the same ones the ordinary
/// checking arrives at, block for block, across two changes of key, including
/// the blocks whose key is another block of the same batch. The batch is then
/// accepted as it was before.
///
/// In part. The Go test reads the answers kept (`rxVerifier.prepared`), which
/// the Rust node keeps private. What it asks of them is asked here through
/// the one door the checking itself uses, `Proofs::hash`: every proof of the
/// batch is asked for, and must come back as the ordinary checking works it
/// out, and be found ready (so the number found ready is the number kept).
/// Left out: that the number kept is no more than the batch (an answer kept
/// for a proof that is not asked for cannot be seen), and that the spare
/// machines were let go (`engine.spare`).
///
/// Go: TestProofsWorkedOutAheadAreTheTrueOnes
#[test]
fn proofs_worked_out_ahead_are_the_true_ones() {
    let mut node = own_node(random_x_settings(4, 4, 4), 4, true);
    let keeper = node.keeper.clone();

    let mut timestamp = node.network().genesis_timestamp + 100;
    let mut batch = Vec::new();
    for _ in 1..=12 {
        timestamp += 45;
        batch.push(node.extend_test_chain(timestamp, &test_address("miner"), &[]));
    }
    let whole = node.local_chain();
    let mut want = Vec::new();
    let mut keys_used: Vec<Vec<u8>> = Vec::new();
    for block in &batch {
        let (key, blob) = key_and_blob(node.network(), &whole, block);
        let work = node.engine.hash(&key, &blob).unwrap_or_else(|| {
            panic!("block #{}: its proof could not be worked out", block.height)
        });
        if !keys_used.contains(&key) {
            keys_used.push(key.clone());
        }
        want.push((key, blob, work));
    }
    assert!(
        keys_used.len() >= 3,
        "the batch should cross two changes of key; keys used: {}",
        keys_used.len()
    );

    // The node goes back to its first block, as a node that has yet to
    // download these would be: the keys can only come from the batch.
    node.roll_back_to(0);

    let prepared = prepare_proofs(&node, &batch);
    assert_eq!(
        prepared,
        batch.len(),
        "{prepared} of {} proofs were worked out ahead",
        batch.len()
    );
    let ready = keeper.proofs.found_ready();
    for (key, blob, work) in &want {
        let got = keeper.proofs.hash(key, blob);
        assert_eq!(
            got,
            Some(*work),
            "an answer worked out ahead is {got:?}, and the ordinary checking gives {work:?}"
        );
    }
    let kept = keeper.proofs.found_ready() - ready;
    assert_eq!(
        kept as usize,
        want.len(),
        "{kept} answers were found kept, want {}",
        want.len()
    );

    for block in &batch {
        assert!(
            validates_and_stores(&node, block),
            "block #{} was refused after its proof was worked out ahead",
            block.height
        );
    }
    let tip = node.tip();
    assert!(
        tip.hash == batch[batch.len() - 1].hash,
        "the chain ends at block #{}, want #{}",
        tip.height,
        batch[batch.len() - 1].height
    );

    keeper.proofs.release();
    let ready = keeper.proofs.found_ready();
    let (key, blob, work) = &want[want.len() - 1];
    assert_eq!(
        keeper.proofs.hash(key, blob),
        Some(*work),
        "a proof asked for after the download was over gave another answer"
    );
    assert_eq!(
        keeper.proofs.found_ready(),
        ready,
        "the answers were kept after the download was over"
    );
}

/// A node downloading a chain from another node, the whole way a node does
/// it, ends on that chain, and the proofs it checked on the way were the ones
/// worked out ahead.
///
/// Go: TestADownloadUsesTheProofsWorkedOutAhead
#[test]
fn a_download_uses_the_proofs_worked_out_ahead() {
    let mut node = own_node(random_x_settings(4, 4, 4), 4, true);
    let keeper = node.keeper.clone();
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 1..=12 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let source_chain = node.local_chain();
    let source_tip = node.tip();
    node.roll_back_to(0);

    node.as_only_seed(&StandIn::honest("peer", &source_chain));
    let before = keeper.proofs.found_ready();
    keeper.trigger_pass();
    keeper.wait_for_background();

    let tip = node.tip();
    assert!(
        tip.hash == source_tip.hash,
        "the download ended at block #{}, and the source is at #{}",
        tip.height,
        source_tip.height
    );
    let found = keeper.proofs.found_ready() - before;
    assert!(
        found >= 12,
        "the checking found {found} proofs ready; every one of the 12 blocks should have had one"
    );
    // The answers kept are let go when the pass ends (Go: `rxVerifier.prepared`
    // is nil): an answer that was kept would be found ready again.
    let (key, blob) = key_and_blob(node.network(), &source_chain, &source_tip);
    let ready = keeper.proofs.found_ready();
    keeper.proofs.hash(&key, &blob);
    assert_eq!(
        keeper.proofs.found_ready(),
        ready,
        "the answers were kept after the download was over"
    );
}

/// A block that was not worked for is refused exactly as before, and the work
/// done ahead on a batch stops there: whoever sends a batch of such blocks
/// costs this node a handful of hashes, not one for every block they made up.
///
/// Go: TestWorkingAheadStopsAtABlockWithoutTheWork
#[test]
fn working_ahead_stops_at_a_block_without_the_work() {
    // Difficulty 64 throughout, and one key throughout (an epoch of 1000
    // blocks), so the batch is one run of work; two cores.
    let mut node = own_node(random_x_settings(64, 64, 1000), 2, true);
    let keeper = node.keeper.clone();
    let mut timestamp = node.network().genesis_timestamp + 100;

    let mut batch = Vec::new();
    for _ in 1..=2 {
        timestamp += 45;
        batch.push(node.extend_test_chain(timestamp, &test_address("miner"), &[]));
    }
    timestamp += 45;
    let good = node.mine_test_block(timestamp, &test_address("miner"), &[], 0);
    let mut lazy = good.clone();
    let digest = transactions_digest(node.network(), lazy.height, &lazy.transactions);
    for nonce in 0.. {
        lazy.nonce = nonce;
        lazy.hash = block_hash_with_digest(&lazy, &digest);
        if !node.shadow.proof_valid(&lazy) {
            break;
        }
    }
    batch.push(lazy.clone());
    // Forty more that join on to it properly and carry their own
    // identifiers, which costs their maker nothing.
    for i in 0..40 {
        let previous = batch[batch.len() - 1].clone();
        let mut next = previous.clone();
        next.height = previous.height + 1;
        next.prev_hash = previous.hash.clone();
        next.timestamp = previous.timestamp + 45;
        next.nonce = i;
        next.hash = block_hash(node.network(), &next);
        batch.push(next);
    }
    // Proofs are worked out only for blocks that follow the newest block, so
    // the node is put back to where it was before these blocks existed.
    node.roll_back_to(0);

    let prepared = prepare_proofs(&node, &batch);
    let most = 2 * PROOFS_AT_ONCE_PER_THREAD;
    assert!(
        prepared <= most,
        "{prepared} proofs were worked out for a batch whose third block has no work behind it; at most {most} should be"
    );
    assert!(
        prepared >= 3,
        "only {prepared} proofs were worked out; the blocks before the bad one should have been"
    );
    for block in &batch[..2] {
        assert!(
            validates_and_stores(&node, block),
            "block #{} was refused when put back",
            block.height
        );
    }
    assert!(
        keeper.judge(&lazy) != Verdict::Sound,
        "a block without the work passed, after its proof was worked out ahead"
    );
    assert!(
        validates_and_stores(&node, &good),
        "the properly mined block was refused"
    );

    // A batch that does not join up is not worked on past the break.
    node.roll_back_to(0);
    let mut broken: Vec<Block> = batch[..2].to_vec();
    let mut stray = batch[1].clone();
    stray.height = 3;
    stray.prev_hash = "not the block before".to_string();
    stray.hash = block_hash(node.network(), &stray);
    broken.push(stray);
    let prepared = prepare_proofs(&node, &broken);
    assert_eq!(
        prepared, 2,
        "{prepared} proofs were worked out for a batch that breaks after two blocks"
    );

    // Go: with one core there is nothing to gain, and nothing is done.
    // Here one core has the engine work eight proofs out side by side, so
    // the same proofs are asked for as on several cores (`PORTING.md`,
    // "One core"). This engine can work none out, so none is prepared.
    let one_core = Proofs::new(Box::new(NoRandomX), 1);
    let wanted = keeper.with_chain(|chain| one_core.wanted(chain, &batch, keeper.clock.unix()));
    let several =
        keeper.with_chain(|chain| keeper.proofs.wanted(chain, &batch, keeper.clock.unix()));
    assert!(wanted.is_some() && wanted == several);
    let prepared = wanted.map_or(0, |wanted| one_core.work_out(&wanted));
    assert_eq!(
        prepared, 0,
        "{prepared} proofs were worked out by an engine that works none out"
    );
}

/// The same engine, held by the test and handed to the proofs.
struct Engine(Arc<cvn_randomx::Verifier>);

impl RandomX for Engine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }

    // Handed on as the program's own engine hands it on, so that the
    // proofs here are worked out side by side by the real engine.
    fn hash_each(&self, published: bool, key: &[u8], inputs: &[&[u8]]) -> Option<Vec<[u8; 32]>> {
        let maker = if published {
            cvn_randomx::Maker::Published
        } else {
            cvn_randomx::Maker::AsGo
        };
        self.0.hash_each_as(maker, key, inputs)
    }
}

/// Working proofs out on several cores gives the same answers as one at a
/// time, and is faster. The speeds are printed for whoever wants them.
///
/// Go: TestProofsOnSeveralCoresAreFaster
#[test]
fn proofs_on_several_cores_are_faster() {
    let verifier = Arc::new(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()));
    let key = b"a key for timing proofs";
    const COUNT: usize = 96;
    let blobs: Vec<Vec<u8>> = (0..COUNT)
        .map(|i| {
            pow_blob(&format!("{:064x}", i + 1), i as u32)
                .expect("a blob")
                .to_vec()
        })
        .collect();
    // To prepare the engine before timing.
    verifier.hash(key, b"to prepare the engine before timing");

    let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let proofs = Proofs::new(Box::new(Engine(Arc::clone(&verifier))), threads);
    let wanted: Vec<Wanted> = blobs
        .iter()
        .map(|blob| Wanted {
            key: key.to_vec(),
            blob: blob.clone(),
            // Every hash meets it: only the answers matter here.
            target: "f".repeat(64),
            published: false,
        })
        .collect();
    let started = Instant::now();
    let worked = proofs.work_out(&wanted);
    let took_together = started.elapsed();
    assert_eq!(
        worked, COUNT,
        "the proofs could not be worked out together: {worked} of {COUNT}"
    );
    let together: Vec<Option<[u8; 32]>> = blobs.iter().map(|blob| proofs.hash(key, blob)).collect();

    let started = Instant::now();
    for (i, blob) in blobs.iter().enumerate() {
        let alone = verifier.hash(key, blob);
        assert!(
            alone.is_some() && alone == together[i],
            "proof {i}: together gave {:?}, alone gave {alone:?}",
            together[i]
        );
    }
    let took_alone = started.elapsed();

    eprintln!(
        "{COUNT} proofs: one at a time {took_alone:?} ({:.0} a second); on {threads} cores {took_together:?} ({:.0} a second); {:.1} times faster",
        COUNT as f64 / took_alone.as_secs_f64(),
        COUNT as f64 / took_together.as_secs_f64(),
        took_alone.as_secs_f64() / took_together.as_secs_f64()
    );
    assert!(
        !(threads >= 4 && took_together * 3 / 2 > took_alone),
        "on {threads} cores the proofs took {took_together:?}, and one at a time {took_alone:?}"
    );
}
