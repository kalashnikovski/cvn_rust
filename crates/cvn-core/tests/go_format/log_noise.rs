//! The Go program's test of what is reported as a bad block
//! (log_noise_test.go), translated.

use cvn_core::transfer::validate_block_transactions;
use cvn_core::wire::Block;

use crate::common::{TestChain, start_test_chain, test_address};

/// Mines `length` blocks on the chain and returns every block of it, the
/// first one included, oldest first (Go: buildTestChain, in
/// audit_sync_test.go, with localChain).
fn build_test_chain(chain: &mut TestChain, length: usize) -> Vec<Block> {
    let mut timestamp = chain.network().genesis_timestamp + 100;
    for _ in 0..length {
        timestamp += 45;
        chain.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    (0..=chain.tip().height)
        .map(|height| {
            chain
                .chain
                .block_at(height)
                .cloned()
                .expect("the chain holds every block up to its newest")
        })
        .collect()
}

/// Seen in the seeds' logs on devnet (16 November 2026): "reward transaction
/// ID already used" for blocks that were perfectly good. The same block
/// arrives from several peers; one copy is stored, and another, checked a
/// moment later, is judged against a coin set that already holds its own
/// coins. This shows that mechanism, and that such a copy is recognised as a
/// duplicate so that it is not reported as a bad block.
///
/// Go: TestACopyOfAStoredBlockIsNotReportedAsBad
#[test]
fn a_copy_of_a_stored_block_is_not_reported_as_bad() {
    // The Go test moves into a fresh folder first, for the files of its
    // database. A Rust test chain is held in memory and needs none.
    let mut chain = start_test_chain("devnet");
    let blocks = build_test_chain(&mut chain, 3);
    let stored = blocks[blocks.len() - 1].clone();

    // The second copy, judged as if it still extended the tip.
    let vault_before = chain
        .chain
        .vault_units_after(stored.height - 1)
        .unwrap_or_else(|| panic!("vault before the block: no record"));
    let lookup = |key: &str| chain.chain.coin(key).cloned();
    let verdict = validate_block_transactions(chain.network(), &stored, &lookup, vault_before);
    let said = match &verdict {
        Ok(_) => "<nil>".to_string(),
        Err(error) => error.to_string(),
    };
    assert!(
        verdict.is_err() && said.contains("reward transaction ID already used"),
        "a second copy of a stored block gave {said}, want the already-used refusal"
    );
    assert!(
        chain.chain.holds(&stored),
        "the stored block was not recognised as already stored"
    );

    // A different block at that height is not a duplicate and is still reported.
    let mut other = stored.clone();
    other.hash = "ab".repeat(32);
    assert!(
        !chain.chain.holds(&other),
        "a different block at the same height was taken for the stored one"
    );
    let mut ahead = stored.clone();
    ahead.height += 5;
    assert!(
        !chain.chain.holds(&ahead),
        "a block at a height with nothing stored was taken for a stored one"
    );
}
