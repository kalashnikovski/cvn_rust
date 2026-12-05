//! Go: reward_outputs_test.go
//!
//! A BLOCK'S REWARD MAY PAY SEVERAL ADDRESSES
//!
//! Up to REWARD_MAX_OUTPUTS of them, each once, and together no more than the
//! block may pay. A pool uses this to pay its miners in the block itself.
//!
//! Not here: `TestCoinsFromARewardInPartsAreOrdinaryCoins`. It ends by making
//! a backup of the chain and checking it, which this crate cannot do. It is in
//! `cvn-store\tests\go_storage\sweeps_in_a_backup.rs`.

use std::sync::atomic::{AtomicU64, Ordering};

use cvn_core::amount::{Amount, format_units};
use cvn_core::block::{
    EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_size_bytes, header_encoding, transaction_size_bytes,
};
use cvn_core::economics::{
    BLOCK_REWARD_RESERVE_BYTES, REWARD_MAX_OUTPUTS, REWARD_PUBLIC_KEY_MARKER,
    REWARD_SIGNATURE_MARKER,
};
use cvn_core::json::GoList;
use cvn_core::wire::{Block, Output, Transaction};

use crate::common::{TestChain, cvn, mined, start_test_chain, test_address};

/// Keeps the names of the rewards built here apart (Go: testCoinbaseCounter).
static REWARDS_NAMED: AtomicU64 = AtomicU64::new(0);

/// Builds a block on the current tip whose reward has the outputs given,
/// without saving it. It is `mine_test_block` with the reward's outputs
/// chosen by the test (Go: mineTestBlockPaying).
pub fn mine_test_block_paying(
    chain: &TestChain,
    timestamp: i64,
    miner: &str,
    outputs: Vec<Output>,
    transfers: &[Transaction],
) -> Block {
    let tip = chain.tip();
    let height = tip.height + 1;
    let named = REWARDS_NAMED.fetch_add(1, Ordering::Relaxed) + 1;
    let reward = Transaction {
        version: 1,
        id: format!("TX_COINBASE_H{height}_{named}"),
        witness: miner.to_string(),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        timestamp,
        inputs: GoList::from(Vec::new()),
        // A reward that pays nobody was written by the Go test as a list that
        // was never given.
        outputs: if outputs.is_empty() {
            GoList::null()
        } else {
            GoList::from(outputs)
        },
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

/// What the next block may pay when it carries no transfers (Go:
/// allowanceNow).
pub fn allowance_now(chain: &TestChain) -> i64 {
    chain
        .network()
        .account_for_block(chain.tip().height + 1, 0, chain.vault_units())
        .miner_allowance_units()
}

/// Pays `count` addresses the same amount, and the first of them whatever
/// does not divide, so that the parts are exactly `units` (Go: equalParts).
pub fn equal_parts(units: i64, count: usize) -> Vec<Output> {
    let count = count as i64;
    let mut outputs: Vec<Output> = (0..count)
        .map(|i| Output {
            recipient: test_address(&format!("paid by the block {i}")),
            amount: Amount::from_units(units / count),
        })
        .collect();
    outputs[0].amount = Amount::from_units(units / count + units % count);
    outputs
}

/// Fifty addresses and no more; each once; together the reward and not a
/// unit over; each part a coin in its own right.
///
/// Go: TestABlocksRewardMayPayFiftyAddresses
#[test]
fn a_blocks_reward_may_pay_fifty_addresses() {
    let mut chain = start_test_chain("devnet");
    let network = chain.network().clone();
    let timestamp = network.genesis_timestamp + 100;
    let miner = test_address("the pool");
    let allowed = allowance_now(&chain);
    assert!(
        REWARD_MAX_OUTPUTS == 50 && allowed == cvn("50"),
        "a reward may pay {REWARD_MAX_OUTPUTS} addresses and the first block {} CVN",
        format_units(allowed)
    );
    let minimum = network.minimum_output_units();
    let output = |name: &str, units: i64| Output {
        recipient: test_address(name),
        amount: Amount::from_units(units),
    };

    let refused = |what: &str, outputs: Vec<Output>| {
        let block = mine_test_block_paying(&chain, timestamp, &miner, outputs, &[]);
        assert!(
            !chain.validates(&block),
            "a block whose reward {what} was accepted"
        );
    };
    refused("pays fifty-one addresses", equal_parts(allowed, 51));
    let mut over = equal_parts(allowed, 49);
    over.push(output("one more", minimum));
    refused("pays a unit more than the block may, in fifty parts", over);
    let mut twice = equal_parts(allowed, 3);
    twice[2].recipient = twice[0].recipient.clone();
    refused("pays one address twice", twice);
    let mut too_small = equal_parts(allowed - minimum + 1, 2);
    too_small.push(output("a crumb", minimum - 1));
    refused("has a part too small to be a coin", too_small);
    let mut nothing = equal_parts(allowed, 2);
    nothing.push(output("nothing", 0));
    refused("has a part of nothing", nothing);
    let mut not_an_address = equal_parts(allowed - cvn("1"), 2);
    not_an_address.push(Output {
        recipient: "CVN_not_an_address".to_string(),
        amount: Amount::from_units(cvn("1")),
    });
    refused("pays something that is not an address", not_an_address);

    // Fifty is accepted, stored, and every one of the fifty holds its part.
    let fifty = equal_parts(allowed, REWARD_MAX_OUTPUTS);
    let block = mine_test_block_paying(&chain, timestamp, &miner, fifty.clone(), &[]);
    assert!(
        chain.validates(&block) && chain.store(block.clone()),
        "a block whose reward pays fifty addresses was refused"
    );
    let mut held = 0;
    for (i, output) in fifty.iter().enumerate() {
        let balance = chain.balance_of(&output.recipient);
        assert_eq!(
            balance,
            output.amount.units(),
            "address {i} of the fifty holds {} CVN, want {}",
            format_units(balance),
            output.amount
        );
        held += balance;
    }
    assert_eq!(
        held,
        allowed,
        "the fifty hold {} CVN together; the block paid {}",
        format_units(held),
        format_units(allowed)
    );
    // The room a miner leaves for its header and reward holds such a reward.
    let size = header_encoding(&block, EMPTY_UNCLE_HASH).len()
        + transaction_size_bytes(&network, &block.transactions[0]);
    assert!(
        size as i64 <= BLOCK_REWARD_RESERVE_BYTES,
        "a header and a reward paying fifty addresses take {size} bytes; a miner leaves {BLOCK_REWARD_RESERVE_BYTES}"
    );
    assert!(
        block_size_bytes(&network, &block) as i64 + network.block_transfer_budget_bytes()
            <= network.max_block_bytes,
        "a block with this reward and as many transfers as a miner puts in would be over the limit"
    );
}
