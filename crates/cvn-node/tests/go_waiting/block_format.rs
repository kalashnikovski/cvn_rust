//! From `block_format_test.go`: `TestBlockSizeLimit`. The other tests of the
//! file are of the format of a block and are in
//! `cvn-core\tests\go_format\block_format.rs`.

use cvn_core::block::{block_size_bytes, transaction_size_bytes};
use cvn_core::economics::{BLOCK_REWARD_RESERVE_BYTES, TX_MAX_PER_BLOCK};
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;

use crate::common::{cvn, generate_key_pair, test_address};
use crate::helpers::{DATED, spendable};
use crate::node::{Mined, start_test_node_with};

/// A node on a network whose blocks may be so many bytes, holding the blocks
/// given after the first (Go sets `Params.MaxBlockBytes` in the middle of the
/// test; the network of a node is fixed when it starts, so each limit gets a
/// node, given the same chain).
fn node_with_limit(limit: i64, chain: &[Block]) -> Mined {
    let mined = start_test_node_with("devnet", |network| network.max_block_bytes = limit);
    for block in &chain[1..] {
        mined.node.hold(block);
    }
    mined
}

/// Go: `TestBlockSizeLimit`.
#[test]
fn block_size_limit() {
    let mut mined = start_test_node_with("devnet", |_| {});
    let key = generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp;
    for _ in 0..6 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &owner, &[]);
    }
    let first_six = mined.local_chain();
    let coins = spendable(&mut mined, &owner);
    let mut transfers = Vec::new();
    for coin in &coins {
        // Sent free: this test is about a block's size. Transfers that pay
        // may fill only four fifths of the size limit, and the limit is set
        // below to exactly this block's size.
        let transfer = build_signed_transfer(
            mined.network(),
            &key.private_key,
            &key.public_key,
            &test_address("someone"),
            cvn("1"),
            0,
            std::slice::from_ref(coin),
            DATED,
        )
        .unwrap_or_else(|error| panic!("{error}"));
        transfers.push(transfer);
    }
    let net = mined.network().clone();
    let one = transaction_size_bytes(&net, &transfers[0]) as i64;
    assert!(
        (300..=1500).contains(&one),
        "a simple transfer is counted as {one} bytes; expected a few hundred"
    );
    let full = mined.mine_test_block(timestamp + 45, &test_address("miner"), &transfers, 0);
    let size = block_size_bytes(&net, &full) as i64;

    // One byte under the block's size, the block is refused; at its size, accepted.
    let under = node_with_limit(size - 1, &first_six);
    assert!(
        under.node.keeper.judge(&full) != cvn_core::chain::Verdict::Sound,
        "a block over the size limit was accepted"
    );
    let at = node_with_limit(size, &first_six);
    assert!(
        at.node.keeper.judge(&full) == cvn_core::chain::Verdict::Sound,
        "a block exactly at the size limit was refused"
    );

    // A miner fills a block only as far as the limit allows, and what does
    // not fit waits for the next block.
    let mut tight = node_with_limit(BLOCK_REWARD_RESERVE_BYTES + 3 * one + one / 2, &first_six);
    let keeper = tight.node.keeper.clone();
    for transfer in &transfers {
        if let Err(error) = keeper.admit_transfer(transfer.clone()) {
            panic!("mempool refused a transfer: {error}");
        }
    }
    let (chosen, _) = keeper.transfers_for_block(TX_MAX_PER_BLOCK - 1);
    assert_eq!(
        chosen.len(),
        3,
        "a miner chose {} transfers for a block with room for 3",
        chosen.len()
    );
    let block = tight.extend_test_chain(timestamp + 45, &test_address("miner"), &chosen);
    assert!(
        block_size_bytes(&net, &block) as i64 <= tight.network().max_block_bytes,
        "the miner's own block is over the limit"
    );
    // A transfer too large for any block is turned away at the door.
    let too_small = node_with_limit(
        BLOCK_REWARD_RESERVE_BYTES + transaction_size_bytes(&net, &transfers[5]) as i64 - 1,
        &first_six,
    );
    let refused = too_small.node.keeper.admit_transfer(transfers[5].clone());
    assert!(
        refused
            .as_ref()
            .err()
            .is_some_and(|error| error.to_string().contains("more than a block can hold")),
        "a transfer too large for any block was not refused for that reason: {refused:?}"
    );
}
