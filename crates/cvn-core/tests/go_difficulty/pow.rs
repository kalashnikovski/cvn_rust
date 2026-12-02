//! pow_test.go

use cvn_core::amount::format_units;
use cvn_core::block::{block_hash, block_hash_with_digest, pow_commitment, transactions_digest};
use cvn_core::difficulty::{HEARTBEAT_MIN_DIFFICULTY, hash_meets_difficulty, target_hex};
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::{POW_BLOB_SIZE, POW_NONCE_LIMIT, pow_blob};

use crate::common::{TestChain, cvn, network, start_test_chain_with, test_address};

/// Opens a chain that works RandomX hashes out for real, on a network whose
/// key changes every four blocks and is two blocks behind, and gives the
/// date to count from (Go: startRandomXChain). The Go helper sets a starting
/// difficulty of 4 and each test then sets its own; here the test gives its
/// own when the chain is made.
fn start_random_x_chain(schedule: Vec<PowEra>, initial_difficulty: i64) -> (TestChain, i64) {
    let mut chain = start_test_chain_with("devnet", |network| {
        network.pow_schedule = schedule;
        network.initial_difficulty = initial_difficulty;
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
    });
    chain.use_own_random_x();
    let timestamp = chain.network().genesis_timestamp + 100;
    (chain, timestamp)
}

/// Go: TestKeyHeightRule
#[test]
fn key_height_rule() {
    let network = network("devnet");
    let cases = [
        (1, 0),
        (50, 0),
        (101, 0), // the earliest blocks use the genesis block
        (102, 0),
        (2020, 0),
        (2021, 1920), // first change: block 1920 becomes the key once it is 100 deep
        (2022, 1920),
        (3940, 1920),
        (3941, 3840),
        (10000, 9600),
    ];
    for (height, want) in cases {
        let got = network.pow_key_height(height);
        assert_eq!(
            got, want,
            "key for block {height} is block {got}, want {want}"
        );
    }
    // The key block is always further back than the reorganisation limit, so
    // it can never be replaced once it is in use.
    for height in 102..6000 {
        assert!(
            height - network.pow_key_height(height) > network.economics.reorg_limit_blocks,
            "key for block {height} is only {} blocks back",
            height - network.pow_key_height(height)
        );
    }
}

/// Go: TestMinimumDifficultyByEra
#[test]
fn minimum_difficulty_by_era() {
    let mut network = network("devnet");
    network.pow_schedule = vec![
        PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::Sha256,
            min_difficulty: 0,
            start_difficulty: 0,
        },
        PowEra {
            from_height: 100,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 5000,
            start_difficulty: 20000,
        },
    ];
    assert!(
        network.pow_algorithm_at(99) == PowAlgorithm::Sha256
            && network.pow_algorithm_at(100) == PowAlgorithm::RandomX,
        "the algorithm must change exactly at the scheduled height"
    );
    assert!(
        network.min_difficulty_at(99) == HEARTBEAT_MIN_DIFFICULTY
            && network.min_difficulty_at(100) == 5000,
        "minimum difficulty: {} before the change, {} after",
        network.min_difficulty_at(99),
        network.min_difficulty_at(100)
    );
    assert!(
        network.pow_era_starting_at(100).is_some()
            && network.pow_era_starting_at(99).is_none()
            && network.pow_era_starting_at(101).is_none(),
        "only block 100 starts a new era"
    );
}

/// Go: TestBlockWithoutRandomXProofIsRefused
#[test]
fn block_without_random_x_proof_is_refused() {
    let (mut chain, mut timestamp) = start_random_x_chain(
        vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 64,
            start_difficulty: 0,
        }],
        64,
    );
    timestamp += 45;
    let good = chain.mine_test_block(timestamp, &test_address("miner"), &[], 0);

    // Find a nonce whose identifier is valid but whose RandomX hash misses
    // the target: a block someone did not do the work for.
    let mut lazy = good.clone();
    let digest = transactions_digest(chain.network(), lazy.height, &lazy.transactions);
    for nonce in 0.. {
        lazy.nonce = nonce;
        lazy.hash = block_hash_with_digest(&lazy, &digest);
        if !chain.proof_valid(&lazy) {
            break;
        }
    }
    assert!(
        !chain.validates(&lazy),
        "a block without a valid RandomX proof passed validation"
    );
    assert!(
        !chain.store(lazy.clone()),
        "a block without a valid RandomX proof was stored"
    );
    assert!(
        chain.candidate_block_proof_valid(&good) && !chain.candidate_block_proof_valid(&lazy),
        "the branch-measuring check disagrees with validation about RandomX proofs"
    );
    // Under SHA-256 that same identifier might well have been enough: the
    // two algorithms must not be confused.
    assert!(
        chain.validates(&good) && chain.store(good),
        "the properly mined block was refused"
    );
}

/// The mining blob holds a nonce of four bytes. A nonce higher by one whole
/// turn of those four bytes gives the very same blob, and so the very same
/// RandomX hash: the work of one block would serve for a second block with
/// another identifier. Such a block is refused for its nonce and for nothing
/// else, since everything else about it is in order.
///
/// Go: TestTheSameWorkUnderAWiderNonceIsRefused
#[test]
fn the_same_work_under_a_wider_nonce_is_refused() {
    let (mut chain, mut timestamp) = start_random_x_chain(
        vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 64,
            start_difficulty: 0,
        }],
        64,
    );
    timestamp += 45;
    let good = chain.mine_test_block(timestamp, &test_address("miner"), &[], 0);

    let mut wide = good.clone();
    wide.nonce = good.nonce + POW_NONCE_LIMIT;
    wide.hash = block_hash(chain.network(), &wide);
    assert!(
        wide.hash != good.hash,
        "set-up: a block with another nonce should have another identifier"
    );
    // The nonce is cut down to four bytes when the blob is made, as in Go.
    let good_blob = pow_blob(&pow_commitment(chain.network(), &good), good.nonce as u32);
    let wide_blob = pow_blob(&pow_commitment(chain.network(), &wide), wide.nonce as u32);
    assert!(
        good_blob.is_some_and(|blob| blob.len() == POW_BLOB_SIZE) && good_blob == wide_blob,
        "set-up: the two blocks should give the same mining blob; they give {good_blob:?} and {wide_blob:?}"
    );
    assert!(
        chain.proof_valid(&good),
        "set-up: the properly mined block should prove its work"
    );

    let proof = chain.proof_judged(&wide);
    assert!(
        !proof.valid && proof.checked,
        "a block that reuses another block's work under a nonce too wide for four bytes should be refused outright; valid={} checked={}",
        proof.valid,
        proof.checked
    );
    assert!(
        !chain.candidate_block_proof_valid(&wide),
        "the branch-measuring check took work reused under a nonce too wide for four bytes"
    );
    assert!(
        !chain.validates(&wide),
        "a block with a nonce too wide for four bytes passed validation"
    );
    assert!(
        !chain.store(wide.clone()),
        "a block with a nonce too wide for four bytes was stored"
    );
    assert!(
        chain.validates(&good) && chain.store(good),
        "the properly mined block was refused"
    );
}

/// The mining algorithm can change at a chosen block, on a chain that is
/// already running, without starting again.
///
/// Go: TestAlgorithmChangesAtAHeight
#[test]
fn algorithm_changes_at_a_height() {
    let (mut chain, mut timestamp) = start_random_x_chain(
        vec![
            PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::Sha256,
                min_difficulty: 0,
                start_difficulty: 0,
            },
            PowEra {
                from_height: 6,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 4,
                start_difficulty: 8,
            },
        ],
        HEARTBEAT_MIN_DIFFICULTY,
    );
    let miner = test_address("miner");

    for height in 1..=9i64 {
        timestamp += 45;
        let last = chain.extend_test_chain(timestamp, &miner, &[]);
        match height {
            1..=5 => assert!(
                last.difficulty >= HEARTBEAT_MIN_DIFFICULTY
                    && hash_meets_difficulty(
                        chain.network(),
                        &last.hash,
                        last.height,
                        last.difficulty
                    ),
                "block #{height} should be a SHA-256 block at SHA-256 difficulty (difficulty {})",
                last.difficulty
            ),
            6 => assert!(
                last.difficulty == 8,
                "the first RandomX block should start from the era's own difficulty of 8, got {}",
                last.difficulty
            ),
            _ => assert!(
                (4..=100).contains(&last.difficulty),
                "block #{height}: difficulty {} did not carry on from the RandomX era's level",
                last.difficulty
            ),
        }
    }
    assert!(
        chain.tip().height == 9 && chain.balance_of(&miner) == cvn("450"),
        "the chain did not carry on across the change: height {}, balance {}",
        chain.tip().height,
        format_units(chain.balance_of(&miner))
    );

    // After the change, SHA-256 work alone is no longer accepted: a block
    // whose identifier meets the target but whose RandomX hash does not.
    timestamp += 45;
    let mut candidate = chain.mine_test_block(timestamp, &miner, &[], 0);
    let digest = transactions_digest(chain.network(), candidate.height, &candidate.transactions);
    for nonce in 0.. {
        candidate.nonce = nonce;
        candidate.hash = block_hash_with_digest(&candidate, &digest);
        let sha_would_pass = candidate.hash <= target_hex(candidate.difficulty);
        if sha_would_pass && !chain.proof_valid(&candidate) {
            break;
        }
    }
    assert!(
        !(chain.validates(&candidate) || chain.store(candidate.clone())),
        "after the change to RandomX, a block with only SHA-256 work was accepted"
    );
}
