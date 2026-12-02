//! The Go program's tests of the block format (block_format_test.go),
//! translated.

use std::collections::HashSet;

use crate::common::{cvn, generate_key_pair, mined, network, start_test_chain, test_address};
use cvn_core::amount::Amount;
use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash_with_digest};
use cvn_core::economics::REWARD_MAX_OUTPUTS;
use cvn_core::json::GoList;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::{Block, Input, Output, Transaction};

/// The Go wallet dates a transfer by the clock. The date is not what is
/// tested here; any date will do.
const DATED: i64 = 1_794_614_500;

/// A named change to a message.
type Change<T> = (&'static str, fn(&mut T));
/// A named change to a message, which may hold what it needs.
type BoxedChange<T> = (&'static str, Box<dyn Fn(&mut T)>);

/// An earlier header format was a line of text with its fields joined by
/// dashes, so text could be moved from one field to the next without changing
/// the line: these two headers had the same identifier. Each field is now
/// written with its length, and each header has its own identifier.
///
/// Go: TestHeaderFieldsCannotBleedIntoEachOther
#[test]
fn header_fields_cannot_bleed_into_each_other() {
    let first = Block {
        version: 1,
        height: 5,
        timestamp: 100,
        prev_hash: "p".to_string(),
        difficulty: 7,
        guard_matrix: "a".to_string(),
        nonce: 1,
        uncle_hash: "h".to_string(),
        uncle_miner: "m-2-x-y".to_string(),
        ..Block::default()
    };
    let second = Block {
        version: 1,
        height: 5,
        timestamp: 100,
        prev_hash: "p".to_string(),
        difficulty: 7,
        guard_matrix: "a-1-h-m".to_string(),
        nonce: 2,
        uncle_hash: "x".to_string(),
        uncle_miner: "y".to_string(),
        ..Block::default()
    };

    assert_ne!(
        block_hash_with_digest(&first, "d"),
        block_hash_with_digest(&second, "d"),
        "two different headers have the same identifier under the launch format"
    );
    // Every field counts.
    let base = Block {
        version: 1,
        height: 5,
        timestamp: 100,
        prev_hash: "p".to_string(),
        difficulty: 7,
        nonce: 1,
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    };
    let identifier = block_hash_with_digest(&base, "d");
    let changes: [Change<Block>; 10] = [
        ("version", |b| b.version = 2),
        ("height", |b| b.height = 6),
        ("date", |b| b.timestamp = 101),
        ("parent", |b| b.prev_hash = "q".to_string()),
        ("difficulty", |b| b.difficulty = 8),
        ("header text", |b| b.guard_matrix = "x".to_string()),
        ("nonce", |b| b.nonce = 2),
        ("uncle hash", |b| b.uncle_hash = "x".to_string()),
        ("uncle miner", |b| b.uncle_miner = "x".to_string()),
        ("trailing space", |b| b.prev_hash = "p ".to_string()),
    ];
    for (name, change) in changes {
        let mut altered = base.clone();
        change(&mut altered);
        assert_ne!(
            block_hash_with_digest(&altered, "d"),
            identifier,
            "changing the {name} does not change the identifier"
        );
    }
    assert_ne!(
        block_hash_with_digest(&base, "e"),
        identifier,
        "changing the transactions does not change the identifier"
    );
}

/// Go: TestBlocksOutsideTheLaunchFormatAreRefused
#[test]
fn blocks_outside_the_launch_format_are_refused() {
    let mut chain = start_test_chain("devnet");
    let network = chain.network().clone();
    let timestamp = network.genesis_timestamp + 60;
    let good = chain.mine_test_block(timestamp, &test_address("miner"), &[], 0);
    assert!(chain.validates(&good), "a well-formed block was refused");
    let remine = |change: &dyn Fn(&mut Block)| -> Block {
        let mut block = good.clone();
        change(&mut block);
        mined(&network, block)
    };
    let bad: [Change<Block>; 5] = [
        ("text in the header", |b| {
            b.guard_matrix = "hello".to_string()
        }),
        ("an uncle named", |b| {
            b.uncle_hash = "ab".repeat(32);
            b.uncle_miner = test_address("friend");
        }),
        ("an empty uncle hash", |b| b.uncle_hash = String::new()),
        ("an unknown block version", |b| b.version = 2),
        ("a parent with a space", |b| {
            b.prev_hash = format!("{} ", b.prev_hash)
        }),
    ];
    for (name, change) in bad {
        let block = remine(&change);
        assert!(!chain.validates(&block), "a block with {name} was accepted");
    }
    let mut upper = good.clone();
    upper.hash = good.hash.to_uppercase();
    assert!(
        !chain.validates(&upper),
        "a block whose identifier is written in capitals was accepted"
    );

    // The reward transaction is bare too.
    let minimum = network.minimum_output_units();
    let bad_reward: Vec<BoxedChange<Transaction>> = vec![
        (
            "extra data",
            Box::new(|tx| tx.extra = GoList::from(b"hello".to_vec())),
        ),
        ("a size field", Box::new(|tx| tx.data_size_kb = 1.0)),
        ("a fee", Box::new(|tx| tx.fee = Amount::from_units(1))),
        ("another date", Box::new(|tx| tx.timestamp += 1)),
        (
            "a long identifier",
            Box::new(|tx| tx.id.push_str(&"a".repeat(70))),
        ),
        ("an identifier not hex", Box::new(|tx| tx.id.push_str("zz"))),
        (
            "another public key",
            Box::new(|tx| tx.public_key = "x".to_string()),
        ),
        (
            "fifty-one outputs",
            Box::new(|tx| {
                tx.outputs.as_mut_slice()[0].amount = Amount::from_units(cvn("1"));
                for i in 0..REWARD_MAX_OUTPUTS {
                    tx.outputs.push(Output {
                        recipient: test_address(&format!("friend {i}")),
                        amount: Amount::from_units(1_000_000),
                    });
                }
            }),
        ),
        (
            "one address paid twice",
            Box::new(|tx| {
                let first = tx.outputs[0].recipient.clone();
                tx.outputs.push(Output {
                    recipient: first,
                    amount: Amount::from_units(1_000_000),
                });
                tx.outputs.as_mut_slice()[0].amount = Amount::from_units(cvn("49"));
            }),
        ),
        (
            "an output below minimum",
            Box::new(move |tx| {
                tx.outputs.as_mut_slice()[0].amount = Amount::from_units(minimum - 1)
            }),
        ),
    ];
    for (name, change) in &bad_reward {
        let block = remine(&|b: &mut Block| {
            let mut reward = b.transactions[0].clone();
            change(&mut reward);
            b.transactions = GoList::from(vec![reward]);
        });
        assert!(
            !chain.validates(&block),
            "a reward transaction with {name} was accepted"
        );
    }
    // A block may still pay its miner nothing at all.
    let empty = remine(&|b: &mut Block| {
        let mut reward = b.transactions[0].clone();
        reward.outputs = GoList::null();
        b.transactions = GoList::from(vec![reward]);
    });
    assert!(
        chain.validates(&empty),
        "a block that claims no reward was refused: it is judged {:?}",
        chain.judge(&empty)
    );
}

/// Go: TestTransfersCarryNothingUnsigned
#[test]
fn transfers_carry_nothing_unsigned() {
    let mut chain = start_test_chain("devnet");
    let network = chain.network().clone();
    let key = generate_key_pair();
    chain.extend_test_chain(network.genesis_timestamp + 60, &key.address, &[]);
    let transfer = build_signed_transfer(
        &network,
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("10"),
        0,
        &chain.chain.spendable_coins(&key.address, &HashSet::new()),
        DATED,
    )
    .expect("the wallet builds the transfer");
    if let Err(error) = check_transfer_standalone(&network, &transfer) {
        panic!("the wallet's own transfer was refused: {error}");
    }
    // None of these touch what the sender signed, which is exactly why they
    // must not be allowed to ride along.
    let attach: [Change<Transaction>; 4] = [
        ("extra data", |tx| tx.extra = GoList::from(b"junk".to_vec())),
        ("a size field", |tx| tx.data_size_kb = 1.0),
        ("a per-input field", |tx| {
            tx.inputs = GoList::from(vec![Input {
                source_tx_id: tx.inputs[0].source_tx_id.clone(),
                index: tx.inputs[0].index,
                signature: "junk".to_string(),
                amount_units: 0,
            }]);
        }),
        ("an unknown version", |tx| tx.version = 2),
    ];
    for (name, change) in attach {
        let mut altered = transfer.clone();
        change(&mut altered);
        assert!(
            check_transfer_standalone(&network, &altered).is_err(),
            "a transfer with {name} attached was accepted"
        );
    }
}

/// A transfer signed for one network is not valid on another, even when the
/// same coins exist on both.
///
/// Go: TestTransferIsBoundToItsNetwork
#[test]
fn transfer_is_bound_to_its_network() {
    let network = network("devnet");
    let key = generate_key_pair();
    let coins = [cvn_core::wallet::SpendableCoin {
        tx_id: "TX_A".to_string(),
        index: 0,
        amount: Amount::from_units(cvn("50")),
        ..Default::default()
    }];
    let transfer = build_signed_transfer(
        &network,
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("10"),
        0,
        &coins,
        DATED,
    )
    .expect("the wallet builds the transfer");
    match check_transfer_standalone(&network, &transfer) {
        Ok(signer) => assert_eq!(signer, key.address, "refused on its own network"),
        Err(error) => panic!("refused on its own network: {error}"),
    }
    // Go changes the name of the chosen network (Params.Name); here the same
    // settings are taken with another name.
    let mut other = network.clone();
    other.name = "another-network".to_string();
    assert!(
        check_transfer_standalone(&other, &transfer).is_err(),
        "a transfer signed for one network was accepted on another"
    );
}
