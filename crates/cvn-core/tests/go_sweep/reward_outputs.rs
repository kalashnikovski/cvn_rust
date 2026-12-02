//! The helpers of reward_outputs_test.go that these tests use.

use std::sync::atomic::{AtomicU64, Ordering};

use cvn_core::amount::Amount;
use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER};
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER};
use cvn_core::json::GoList;
use cvn_core::wire::{Block, Output, Transaction};

use crate::common::{TestChain, mined, test_address};

/// Builds a block on the current tip whose reward has the outputs given,
/// without saving it. It is `mine_test_block` with the reward's outputs
/// chosen by the test (Go: `mineTestBlockPaying`). The transfers are not
/// looked at, so a transfer that breaks a rule can be put in.
pub fn mine_test_block_paying(
    chain: &TestChain,
    timestamp: i64,
    miner: &str,
    outputs: Vec<Output>,
    transfers: &[Transaction],
) -> Block {
    // Keeps every reward's name unique. A reward's name ends in hex digits.
    static MADE: AtomicU64 = AtomicU64::new(0);
    let tip = chain.tip();
    let height = tip.height + 1;
    let reward = Transaction {
        version: 1,
        id: format!(
            "TX_COINBASE_H{height}_b{}",
            MADE.fetch_add(1, Ordering::Relaxed)
        ),
        witness: miner.to_string(),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        timestamp,
        inputs: GoList::from(Vec::new()),
        outputs: GoList::from(outputs),
        ..Transaction::default()
    };
    let mut transactions = vec![reward];
    transactions.extend_from_slice(transfers);
    let block = Block {
        version: 1,
        height,
        timestamp,
        prev_hash: tip.hash,
        difficulty: chain.chain.next_difficulty(timestamp),
        transactions: GoList::from(transactions),
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    };
    mined(chain.network(), block)
}

/// Pays `count` addresses the same amount, and the first of them whatever
/// does not divide, so that the parts are exactly `units` (Go: `equalParts`).
pub fn equal_parts(units: i64, count: usize) -> Vec<Output> {
    let count = i64::try_from(count).expect("a small count");
    let mut outputs: Vec<Output> = (0..count)
        .map(|i| Output {
            recipient: test_address(&format!("paid by the block {i}")),
            amount: Amount::from_units(units / count),
        })
        .collect();
    outputs[0].amount = Amount::from_units(units / count + units % count);
    outputs
}
