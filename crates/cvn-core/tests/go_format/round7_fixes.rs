//! The Go program's tests of the seventh outside review's fixes
//! (round7_fixes_test.go), translated.

use crate::common::{network, test_address};
use crate::decode_limits::MAX_PAYLOAD_FRAME_SIZE;
use cvn_core::amount::Amount;
use cvn_core::block::{
    EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_size_bytes, transaction_size_bytes,
};
use cvn_core::economics::{TX_MAX_INPUTS, TX_MAX_OUTPUTS};
use cvn_core::json::GoList;
use cvn_core::wire::{Block, Input, Output, Transaction};

/// PART TWO, 6. The largest block the rules allow, written the way it is
/// sent, against the largest message a node will send or read.
///
/// Go: TestRound7TheLargestBlockAsSent
#[test]
fn round7_the_largest_block_as_sent() {
    let network = network("devnet");
    let id = |n: usize| format!("TX_{n:064x}");
    let bare = |n: usize| Transaction {
        version: 1,
        id: id(n),
        public_key: "a".repeat(128),
        signature: "b".repeat(128),
        timestamp: 1_800_000_000,
        ..Transaction::default()
    };
    let input = |source: String| Input {
        source_tx_id: source,
        index: 0,
        signature: String::new(),
        amount_units: 1,
    };
    let output = || Output {
        recipient: test_address("a"),
        amount: Amount::from_units(1),
    };
    type Shape<'a> = (&'a str, Box<dyn Fn(usize) -> Transaction + 'a>);
    let shapes: [Shape; 3] = [
        (
            "transfers of 200 coins into one",
            Box::new(|n| {
                let mut tx = bare(n);
                tx.inputs = GoList::from(
                    (0..TX_MAX_INPUTS)
                        .map(|i| input(id(n * 1000 + i)))
                        .collect::<Vec<_>>(),
                );
                tx.outputs = GoList::from(vec![output()]);
                tx
            }),
        ),
        (
            "transfers of one coin into 50",
            Box::new(|n| {
                let mut tx = bare(n);
                tx.inputs = GoList::from(vec![input(id(n * 1000))]);
                tx.outputs =
                    GoList::from((0..TX_MAX_OUTPUTS).map(|_| output()).collect::<Vec<_>>());
                tx
            }),
        ),
        (
            "transfers of one coin into one",
            Box::new(|n| {
                let mut tx = bare(n);
                tx.inputs = GoList::from(vec![input(id(n * 1000))]);
                tx.outputs = GoList::from(vec![output()]);
                tx
            }),
        ),
    ];
    for (name, shape) in &shapes {
        let mut block = Block {
            version: 1,
            height: 5,
            timestamp: 1_800_000_000,
            prev_hash: EMPTY_UNCLE_HASH.to_string(),
            hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            difficulty: 5000,
            ..Block::default()
        };
        for n in 1.. {
            let tx = shape(n);
            let size = block_size_bytes(&network, &block) + transaction_size_bytes(&network, &tx);
            if i64::try_from(size).expect("a size fits") > network.max_block_bytes {
                break;
            }
            block.transactions.push(tx);
        }
        let sent = block.to_json();
        let frame = "BLOCK_BROADCAST:".len() + sent.len();
        assert!(
            frame <= MAX_PAYLOAD_FRAME_SIZE,
            "a block of {name} within the size rule is {frame} bytes as sent, and would not be sent (limit {MAX_PAYLOAD_FRAME_SIZE})"
        );
    }
}
