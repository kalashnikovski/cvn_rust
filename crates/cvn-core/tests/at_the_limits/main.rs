//! Four limits of the rules, each tested exactly at its edge.
//!
//! An outside review (review R1, finding 5) found that these four limits
//! had no test at the very figure, so that a rule that was off by one would
//! have passed every test. Each test here holds one limit, one step inside
//! it and one step outside it.

#[path = "../common/mod.rs"]
mod common;

use std::collections::HashMap;

use common::{
    TestKey, cvn, generate_key_pair, network, signed_test_transfer, start_test_chain, test_address,
};
use cvn_core::amount::Amount;
use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER};
use cvn_core::chain::Verdict;
use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER, TX_MAX_PER_BLOCK};
use cvn_core::json::GoList;
use cvn_core::transfer::{
    BlockRuleError, Coin, check_transfer_standalone, coin_key, validate_block_transactions,
};
use cvn_core::wire::{Block, Transaction};

/// THE LIMIT ON A BLOCK'S DATE, TO THE SECOND
///
/// The rule: a block dated more than HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS (120)
/// ahead of the node's clock is not judged. The same block is good a little
/// later, so the node holds nothing against it. A block dated exactly 120
/// seconds ahead is not refused for its date.
///
/// Asked for by an outside review (review R1, finding 5). The figure comes
/// from `HeartbeatMaxFutureDriftSeconds = int64(120)` in
/// `node/heartbeat_difficulty.go`, line 55, and the check is
/// `b.Timestamp > time.Now().Unix()+HeartbeatMaxFutureDriftSeconds` in
/// `node/blockchain_core.go`, line 462.
#[test]
fn a_block_dated_exactly_the_limit_ahead_of_the_clock_is_judged_and_one_second_more_is_not() {
    assert_eq!(HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS, 120);
    let mut chain = start_test_chain("devnet");
    let date = chain.network().genesis_timestamp + 100;
    let block = chain.mine_test_block(date, &test_address("miner"), &[], 0);

    chain.now = date - HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
    assert_eq!(
        chain.judge(&block),
        Verdict::Sound,
        "a block dated {HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS} seconds ahead of the clock was refused for its date"
    );

    chain.now = date - HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS - 1;
    assert_eq!(
        chain.judge(&block),
        Verdict::NotJudged,
        "a block dated {} seconds ahead of the clock was judged",
        HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS + 1
    );
}

/// A block of the given transfers on the first block's place, with a reward
/// that pays nobody.
fn block_of(chain_height_one_date: i64, transfers: Vec<Transaction>) -> Block {
    let reward = Transaction {
        version: 1,
        id: "TX_COINBASE_H1_1".to_string(),
        witness: test_address("miner"),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        timestamp: chain_height_one_date,
        inputs: GoList::from(Vec::new()),
        ..Transaction::default()
    };
    let mut transactions = vec![reward];
    transactions.extend(transfers);
    Block {
        version: 1,
        height: 1,
        timestamp: chain_height_one_date,
        transactions: GoList::from(transactions),
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    }
}

/// THE LIMIT ON HOW MANY TRANSACTIONS A BLOCK HOLDS
///
/// The rule: a block holds TX_MAX_PER_BLOCK (500) transactions, the reward
/// among them, and not 501. The catch the review points out is that a block
/// may also hold only so many transfers that pay a fee (400), so the extra
/// transfers here pay nothing; otherwise that other rule would refuse the
/// block first and the count would never be what is tested. One in five of
/// the transfers here does pay a fee (100 of them), so that both kinds are
/// in the block.
///
/// This builds real signed transfers, 499 for the block that is accepted and
/// 500 for the one that is refused, and checks them with
/// `validate_block_transactions`, where the count is checked. It does not go
/// through `judge_block`, which would need the blocks mined.
///
/// Asked for by an outside review (review R1, finding 5). The figure comes
/// from `TxMaxPerBlock = 500` in `node/tx_rules.go`, line 34, and the check
/// is the one at lines 328 and 329 of the same file.
#[test]
fn a_block_of_500_transactions_is_accepted_and_one_of_501_is_refused_for_its_count() {
    assert_eq!(TX_MAX_PER_BLOCK, 500);
    let network = network("devnet");
    let key: TestKey = generate_key_pair();
    let date = network.genesis_timestamp + 100;
    let mut coins: HashMap<String, Coin> = HashMap::new();
    let mut transfers = Vec::new();
    for number in 0..TX_MAX_PER_BLOCK {
        let source = format!("source{number}");
        coins.insert(
            coin_key(&source, 0),
            Coin {
                amount: Amount::from_units(cvn("50")),
                recipient: key.address.clone(),
                age: 0,
                held_units: 0,
            },
        );
        // Every fifth transfer pays a fee of 1 CVN, the others pay none.
        let units = if number % 5 == 0 {
            cvn("49")
        } else {
            cvn("50")
        };
        transfers.push(signed_test_transfer(&network, &key, &source, units));
    }
    let lookup = |key: &str| coins.get(key).cloned();

    // The reward and 499 transfers: 500 transactions.
    let block_of_500 = block_of(date, transfers[..TX_MAX_PER_BLOCK - 1].to_vec());
    assert_eq!(block_of_500.transactions.len(), 500);
    if let Err(error) = validate_block_transactions(&network, &block_of_500, &lookup, 0) {
        panic!("a block of 500 transactions was refused: {error}");
    }

    // The reward and 500 transfers: 501 transactions.
    let block_of_501 = block_of(date, transfers);
    assert_eq!(block_of_501.transactions.len(), 501);
    match validate_block_transactions(&network, &block_of_501, &lookup, 0) {
        Ok(_) => panic!("a block of 501 transactions was accepted"),
        Err(error) => {
            assert_eq!(
                error,
                BlockRuleError::TooManyTransactions(501),
                "the block of 501 transactions was refused for another reason: {error}"
            );
            assert_eq!(
                error.to_string(),
                "block has 501 transactions (limit 500)",
                "the words of the refusal"
            );
        }
    }
}

/// THE SMALLEST COIN A REWARD OUTPUT MAY BE
///
/// The rule: a reward output obeys the same minimum as every other coin, the
/// smallest coin the network allows (10,000 units on the launch figures). An
/// output of exactly that is accepted, and one of a unit less is refused with
/// `RewardOutputTooSmall`.
///
/// Asked for by an outside review (review R1, finding 5). The check is
/// `output.Amount.Units() < minimumOutputUnits()` in `node/tx_rules.go`,
/// line 368.
#[test]
fn a_reward_output_of_exactly_the_smallest_coin_is_accepted_and_one_unit_less_is_refused() {
    let mut chain = start_test_chain("devnet");
    let network = chain.network().clone();
    let minimum = network.minimum_output_units();
    assert_eq!(
        minimum, 10_000,
        "the smallest coin of the development network is not the launch figure"
    );
    let date = network.genesis_timestamp + 100;
    let miner = test_address("miner");

    let exact = chain.mine_test_block(date, &miner, &[], minimum);
    assert_eq!(exact.transactions[0].outputs[0].amount.units(), minimum);
    if let Err(error) = validate_block_transactions(&network, &exact, &|_| None, 0) {
        panic!(
            "a reward output of exactly {minimum} units, the smallest coin, was refused: {error}"
        );
    }
    assert_eq!(
        chain.judge(&exact),
        Verdict::Sound,
        "a block whose reward output is exactly {minimum} units was not judged sound"
    );

    let below = chain.mine_test_block(date, &miner, &[], minimum - 1);
    assert_eq!(below.transactions[0].outputs[0].amount.units(), minimum - 1);
    match validate_block_transactions(&network, &below, &|_| None, 0) {
        Ok(_) => panic!(
            "a reward output of {} units, one less than the smallest coin ({minimum}), was accepted",
            minimum - 1
        ),
        Err(error) => assert_eq!(
            error,
            BlockRuleError::RewardOutputTooSmall(minimum),
            "a reward output of {} units was refused for another reason: {error}",
            minimum - 1
        ),
    }
    assert_eq!(
        chain.judge(&below),
        Verdict::BreaksARule,
        "a block whose reward output is {} units, one less than the smallest coin, was not judged to break a rule",
        minimum - 1
    );
}

/// A TRANSFER'S SIZE FIELD
///
/// The rule: a transfer carries no size field (`data_size_kb` is nought).
/// One whose size is below nought is refused the same as one whose size is
/// above it: "transfer carries fields that are not part of the format". A
/// size of nought, and of minus nought, is accepted, because they are the
/// same number. The field is not part of what is signed, so the transfer
/// stays otherwise sound and only this field is changed.
///
/// Asked for by an outside review (review R1, finding 5). The check is
/// `tx.DataSizeKB != 0` in `node/block_format.go`, line 112.
#[test]
fn a_transfer_whose_size_field_is_below_nought_carries_fields_that_are_not_part_of_the_format() {
    let network = network("devnet");
    let key = generate_key_pair();
    let sound = signed_test_transfer(&network, &key, "source", cvn("40"));
    assert!(
        check_transfer_standalone(&network, &sound).is_ok(),
        "the sound transfer the test starts from was refused"
    );
    let words = "transfer carries fields that are not part of the format";

    for size in [0.0, -0.0] {
        let mut tx = sound.clone();
        tx.data_size_kb = size;
        if let Err(error) = check_transfer_standalone(&network, &tx) {
            panic!("a transfer whose size field is {size:?} was refused: {error}");
        }
    }
    // Also the smallest sizes there are either side of nought.
    for size in [-1.0, 0.5, 5e-324, -5e-324] {
        let mut tx = sound.clone();
        tx.data_size_kb = size;
        match check_transfer_standalone(&network, &tx) {
            Ok(_) => panic!("a transfer whose size field is {size} was accepted"),
            Err(error) => assert_eq!(
                error.to_string(),
                words,
                "a transfer whose size field is {size} was refused with other words"
            ),
        }
    }
    // The three sizes that are not numbers at all. No message can carry
    // one; the rule refuses them all the same, with words of their own
    // (`node/tx_rules.go`, lines 204 and 205).
    for size in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut tx = sound.clone();
        tx.data_size_kb = size;
        match check_transfer_standalone(&network, &tx) {
            Ok(_) => panic!("a transfer whose size field is {size} was accepted"),
            Err(error) => assert_eq!(
                error.to_string(),
                "invalid size field",
                "a transfer whose size field is {size} was refused with other words"
            ),
        }
    }
}
