//! The Go program's test of the mining blob (stratum_test.go), translated.

use crate::common::{NoRandomX, network};
use cvn_core::block::{block_hash, pow_commitment};
use cvn_core::hash::hex_lower;
use cvn_core::json::GoList;
use cvn_core::network::PowAlgorithm;
use cvn_core::pow::{POW_NONCE_LIMIT, judge_proof, pow_blob};
use cvn_core::wire::{Block, Transaction};

/// Go: TestMiningBlobLayout
#[test]
fn mining_blob_layout() {
    let network = network("devnet");
    let mut block = Block {
        version: 1,
        height: 7,
        timestamp: 1_700_000_000,
        prev_hash: "ab".repeat(32),
        difficulty: 5000,
        nonce: 0x0403_0201,
        transactions: GoList::from(vec![Transaction {
            id: "TX_COINBASE_H7_x".to_string(),
            ..Transaction::default()
        }]),
        ..Block::default()
    };
    let commitment = pow_commitment(&network, &block);
    let mut with_other_nonce = block.clone();
    with_other_nonce.nonce = 99;
    assert_eq!(
        pow_commitment(&network, &with_other_nonce),
        commitment,
        "the commitment must not depend on the nonce"
    );
    let mut changed = block.clone();
    changed.timestamp += 1;
    assert_ne!(
        pow_commitment(&network, &changed),
        commitment,
        "the commitment must change when anything else in the block changes"
    );
    let nonce = u32::try_from(block.nonce).expect("the nonce fits four bytes");
    let blob = pow_blob(&commitment, nonce).expect("the commitment is 32 bytes of hex");
    assert!(
        blob.len() == 43 && blob[0] == 1,
        "blob is {}",
        hex_lower(&blob)
    );
    for b in &blob[1..7] {
        assert_eq!(*b, 0, "bytes 1-6 must be zero: {}", hex_lower(&blob));
    }
    assert_eq!(
        hex_lower(&blob[7..39]),
        commitment,
        "bytes 7-38 must be the commitment"
    );
    assert!(
        blob[39] == 1 && blob[40] == 2 && blob[41] == 3 && blob[42] == 4,
        "the nonce must sit at byte 39, lowest byte first: {}",
        hex_lower(&blob[39..])
    );
    // A nonce that does not fit in four bytes can never be valid. The check
    // is asked at the lowest difficulty this height allows. Asked below it,
    // the block is refused for its difficulty and its nonce is never looked
    // at, which is what this test used to do (it asked at a difficulty of 1).
    //
    // The key block is given as a text that is not an identifier. A block
    // that gets past the checks of difficulty and nonce stops there, with no
    // RandomX engine made, and comes back as not checked. A block refused
    // for its nonce comes back as checked, and not valid.
    let lowest = network.min_difficulty_at(block.height);
    assert!(
        network.pow_algorithm_at(block.height) == PowAlgorithm::RandomX && lowest > 1,
        "set-up: block {} should be mined with RandomX at a lowest difficulty above 1; it has {:?} and {lowest}",
        block.height,
        network.pow_algorithm_at(block.height)
    );
    const NO_KEY_BLOCK: &str = "not an identifier";
    block.nonce = POW_NONCE_LIMIT - 1;
    block.hash = block_hash(&network, &block);
    let proof = judge_proof(&network, &block, lowest, NO_KEY_BLOCK, &NoRandomX);
    assert!(
        !proof.valid && !proof.checked,
        "set-up: the widest nonce that fits should pass the checks of difficulty and nonce and stop at the key block, not checked; valid={} checked={}",
        proof.valid,
        proof.checked
    );
    block.nonce = POW_NONCE_LIMIT;
    block.hash = block_hash(&network, &block);
    let proof = judge_proof(&network, &block, lowest, NO_KEY_BLOCK, &NoRandomX);
    assert!(
        !proof.valid && proof.checked,
        "a nonce one too wide for four bytes should be refused outright, before any key block is looked for; valid={} checked={}",
        proof.valid,
        proof.checked
    );
    // Go asks its own chain for the key block here (BlockProofValid). No
    // chain is open in this test, on either side.
    assert!(
        !judge_proof(&network, &block, lowest, "", &NoRandomX).valid,
        "a nonce wider than four bytes was accepted"
    );
}
