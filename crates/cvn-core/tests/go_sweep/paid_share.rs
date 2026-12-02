//! The Go program's tests of the paying share of a block, translated
//! (paid_share_test.go).
//!
//! TRANSFERS THAT PAY A FEE MAY FILL AT MOST FOUR FIFTHS OF A BLOCK
//!
//! A rule of the chain since the restart of November 2026. In any block at
//! most 400 transfers may pay a fee (four fifths of the 500 transaction
//! slots), and the transfers that pay may together measure at most four
//! fifths of the block size limit (240,000 of 300,000 bytes). The last fifth
//! can hold only transfers that pay nothing, or stay empty, so a miner gains
//! nothing in fees by leaving free transfers out.
//!
//! The figures in these tests are written out. They are not asked of the
//! code, which would agree with whatever it said.
//!
//! Not translated from this file: the tests of what this program's own miner
//! chooses (they need the waiting transfers and the filling of a block), and
//! the fuzz test.

use std::collections::HashSet;

use cvn_core::amount::Amount;
use cvn_core::block::{block_size_bytes, sibling_wins, transaction_size_bytes};
use cvn_core::economics::{REWARD_MAX_OUTPUTS, TX_MAX_OUTPUTS, TX_MAX_PER_BLOCK};
use cvn_core::network::Network;
use cvn_core::transfer::{BlockRuleError, validate_block_transactions};
use cvn_core::wallet::{SpendableCoin, sign_transfer, wallet_input};
use cvn_core::wire::{Block, Output, Transaction};

use crate::coins_conserved::coin_set_fingerprint;
use crate::common::{
    TestChain, TestKey, cvn, generate_key_pair, start_test_chain_with, test_address,
};
use crate::reward_outputs::{equal_parts, mine_test_block_paying};

const TEST_PAYING_TRANSFERS_LIMIT: usize = 400;
const TEST_PAYING_BYTES_LIMIT: usize = 240_000;

/// Builds a transfer of one whole coin back to the wallet as `pieces` equal
/// coins, paying exactly `fee_units`. What does not divide goes into the last
/// piece (Go: the `spend` of `shareWallet`).
fn spend(
    chain: &TestChain,
    wallet: &TestKey,
    coin: &SpendableCoin,
    pieces: usize,
    fee_units: i64,
) -> Transaction {
    let count = i64::try_from(pieces).expect("a small count");
    let each = (coin.amount.units() - fee_units) / count;
    let mut outputs: Vec<Output> = (0..pieces)
        .map(|_| Output {
            recipient: wallet.address.clone(),
            amount: Amount::from_units(each),
        })
        .collect();
    outputs[pieces - 1].amount =
        Amount::from_units(coin.amount.units() - fee_units - each * (count - 1));
    let tx = sign_transfer(
        chain.network(),
        &wallet.private_key,
        &wallet.public_key,
        &wallet.address,
        vec![wallet_input(coin)],
        outputs,
        fee_units,
        chain.now,
    )
    .expect("the transfer is signed");
    assert!(
        tx.fee.units() == fee_units,
        "a transfer built to pay {fee_units} units states a fee of {}",
        tx.fee.units()
    );
    tx
}

/// The coins of the wallet's address, largest first.
fn coins_of(chain: &TestChain, wallet: &TestKey) -> Vec<SpendableCoin> {
    chain
        .chain
        .spendable_coins(&wallet.address, &HashSet::new())
}

/// Starts a devnet test chain and mines `rewards` blocks to the wallet, which
/// then holds that many coins of 50 CVN. `max_block_bytes`, when given,
/// replaces the network's size limit for a block. Returns the chain and the
/// date of its last block.
fn chain_with_coins_for(
    wallet: &TestKey,
    rewards: usize,
    max_block_bytes: Option<i64>,
) -> (TestChain, i64) {
    let mut chain = start_test_chain_with("devnet", |network| {
        if let Some(limit) = max_block_bytes {
            network.max_block_bytes = limit;
        }
    });
    let mut timestamp = chain.network().genesis_timestamp + 100;
    for _ in 0..rewards {
        timestamp += 45;
        chain.extend_test_chain(timestamp, &wallet.address, &[]);
    }
    (chain, timestamp)
}

/// Go: `chainWithCoins`
fn chain_with_coins(rewards: usize) -> (TestKey, TestChain, i64) {
    let wallet = generate_key_pair();
    let (chain, timestamp) = chain_with_coins_for(&wallet, rewards, None);
    (wallet, chain, timestamp)
}

/// Gives a wallet ten coins of 50 CVN and cuts each into fifty, in one block,
/// so that it holds 500 coins of 1 CVN: enough for a block with every
/// transfer slot used (Go: `chainWithSmallCoins`).
fn chain_with_small_coins() -> (TestKey, TestChain, i64, Vec<SpendableCoin>) {
    let (wallet, mut chain, mut timestamp) = chain_with_coins(10);
    let cuts: Vec<Transaction> = coins_of(&chain, &wallet)
        .iter()
        .map(|coin| spend(&chain, &wallet, coin, TX_MAX_OUTPUTS, 0))
        .collect();
    timestamp += 45;
    chain.extend_test_chain(timestamp, &test_address("a miner"), &cuts);
    let pieces = coins_of(&chain, &wallet);
    assert!(
        pieces.len() == 500,
        "the wallet holds {} small coins, want 500",
        pieces.len()
    );
    (wallet, chain, timestamp, pieces)
}

/// What the rules say of a block that would follow the newest block: Ok if
/// its transactions are valid, and the reason if they are not (Go:
/// `rulesVerdict`).
fn rules_verdict(chain: &TestChain, block: &Block) -> Result<(), BlockRuleError> {
    let vault_before = chain
        .chain
        .vault_units_after(block.height - 1)
        .expect("the vault's record could be read");
    let lookup = |key: &str| chain.chain.coin(key).cloned();
    validate_block_transactions(chain.network(), block, &lookup, vault_before).map(|_| ())
}

/// Fails the test unless the block is refused, for the reason that too much
/// of it pays a fee, by the check a neighbour's block gets and separately by
/// storing. (Storing checks again by itself: it is how blocks are put back
/// after a change of chain that failed.) (Go: `refusedForPayingTooMuch`)
fn refused_for_paying_too_much(chain: &mut TestChain, block: &Block, what: &str) {
    match rules_verdict(chain, block) {
        Ok(()) => panic!("{what}: the rules found nothing wrong with it"),
        Err(verdict) => assert!(
            verdict.to_string().contains("pay a fee"),
            "{what}: refused, but for another reason: {verdict}"
        ),
    }
    assert!(!chain.validates(block), "{what}: it passed the check");
    assert!(!chain.store(block.clone()), "{what}: it was stored");
}

/// Counts the transfers in a block's contents that pay a fee, and measures
/// them (Go: `payingPart`).
fn paying_part(network: &Network, transfers: &[Transaction]) -> (usize, usize) {
    transfers
        .iter()
        .filter(|tx| tx.fee.units() > 0)
        .fold((0, 0), |(count, size), tx| {
            (count + 1, size + transaction_size_bytes(network, tx))
        })
}

/// Go: TestABlockMayHoldAtMost400PayingTransfers
#[test]
fn a_block_may_hold_at_most_400_paying_transfers() {
    let (wallet, mut chain, mut timestamp, pieces) = chain_with_small_coins();
    let network = chain.network().clone();
    let paying: Vec<Transaction> = pieces[..401]
        .iter()
        .map(|piece| spend(&chain, &wallet, piece, 1, 1)) // a fee of one unit
        .collect();
    let free: Vec<Transaction> = pieces[401..]
        .iter()
        .map(|piece| spend(&chain, &wallet, piece, 1, 0))
        .collect();
    assert!(
        paying.len() == 401 && free.len() == 99,
        "set-up: {} paying and {} free transfers",
        paying.len(),
        free.len()
    );
    timestamp += 45;
    let miner = test_address("miner");

    // 401 transfers that each pay one unit. In bytes they are far under the
    // limit, so it is the count that refuses them.
    let over = chain.mine_test_block(timestamp, &miner, &paying, 0);
    let (_, size) = paying_part(&network, &over.transactions);
    assert!(
        size < TEST_PAYING_BYTES_LIMIT
            && i64::try_from(block_size_bytes(&network, &over)).unwrap() <= network.max_block_bytes,
        "set-up: the block is too large to test the count alone ({size} paying bytes)"
    );
    refused_for_paying_too_much(
        &mut chain,
        &over,
        "a block with 401 transfers that pay a fee",
    );

    // The very same block with its last transfer paying nothing: a fee of
    // one unit pays, and a fee of none does not.
    let mut one_free = paying[..400].to_vec();
    one_free.push(spend(&chain, &wallet, &pieces[400], 1, 0));
    let block = chain.mine_test_block(timestamp, &miner, &one_free, 0);
    if let Err(verdict) = rules_verdict(&chain, &block) {
        panic!("a block with 400 paying transfers and one free was refused: {verdict}");
    }

    // 400 that pay and 99 that do not: every slot a block has, and taken.
    let contents = [&paying[..400], &free[..]].concat();
    let at_limit = chain.mine_test_block(timestamp, &miner, &contents, 0);
    assert!(
        at_limit.transactions.len() == TX_MAX_PER_BLOCK,
        "set-up: the block holds {} transactions, want all {TX_MAX_PER_BLOCK} slots used",
        at_limit.transactions.len()
    );
    assert!(
        chain.validates(&at_limit) && chain.store(at_limit.clone()),
        "a block with 400 paying transfers and 99 free ones was refused: {:?}",
        rules_verdict(&chain, &at_limit)
    );
}

/// Go: TestPayingTransfersMayFillAtMostFourFifthsOfTheBytes
#[test]
fn paying_transfers_may_fill_at_most_four_fifths_of_the_bytes() {
    let (wallet, mut chain, mut timestamp) = chain_with_coins(100);
    let network = chain.network().clone();
    assert!(
        network.max_block_bytes == 300_000,
        "the block size limit is {} bytes, and this test was written for 300,000",
        network.max_block_bytes
    );
    let max_block_bytes = usize::try_from(network.max_block_bytes).unwrap();
    let coins = coins_of(&chain, &wallet);
    let miner = test_address("miner");

    // Large transfers, one coin cut into fifty, each paying one unit, until
    // they measure more than 240,000 bytes together.
    let mut paying: Vec<Transaction> = Vec::new();
    let (mut paying_bytes, mut used) = (0usize, 0usize);
    while paying_bytes <= TEST_PAYING_BYTES_LIMIT {
        let tx = spend(&chain, &wallet, &coins[used], TX_MAX_OUTPUTS, 1);
        paying_bytes += transaction_size_bytes(&network, &tx);
        paying.push(tx);
        used += 1;
    }
    timestamp += 45;
    let over = chain.mine_test_block(timestamp, &miner, &paying, 0);
    let size = block_size_bytes(&network, &over);
    assert!(
        size <= max_block_bytes && paying.len() < TEST_PAYING_TRANSFERS_LIMIT,
        "set-up: the block is {size} bytes with {} paying transfers; it must be within the size limit and the count for the bytes alone to refuse it",
        paying.len()
    );
    refused_for_paying_too_much(
        &mut chain,
        &over,
        &format!("a block whose paying transfers measure {paying_bytes} bytes"),
    );

    // One large transfer fewer, topped up with small paying transfers to
    // within one small transfer of the limit...
    let mut within = paying[..paying.len() - 1].to_vec();
    let (_, mut within_bytes) = paying_part(&network, &within);
    let small = &coins[used + 20..]; // coins kept for small transfers
    for coin in small {
        let tx = spend(&chain, &wallet, coin, 1, 1);
        if within_bytes + transaction_size_bytes(&network, &tx) > TEST_PAYING_BYTES_LIMIT {
            break;
        }
        within_bytes += transaction_size_bytes(&network, &tx);
        within.push(tx);
    }
    let short = TEST_PAYING_BYTES_LIMIT - within_bytes;
    assert!(
        short <= 1000,
        "set-up: the paying transfers are {short} bytes short of the limit; they should be within one small transfer of it"
    );
    // ...a reward that pays fifty addresses, the largest a reward can be.
    // It is not a transfer: were it counted with the paying ones, this block
    // would be over the limit.
    let reward = equal_parts(cvn("50"), REWARD_MAX_OUTPUTS);
    let reward_bytes = block_size_bytes(
        &network,
        &mine_test_block_paying(&chain, timestamp, &miner, reward.clone(), &[]),
    );
    assert!(
        within_bytes + reward_bytes > TEST_PAYING_BYTES_LIMIT,
        "set-up: the paying transfers ({within_bytes} bytes) and the reward ({reward_bytes}) do not pass the limit together"
    );
    // ...and free large transfers on top, into the last fifth, up to the
    // size limit of the block.
    let mut contents = within;
    let mut total = reward_bytes + within_bytes;
    for i in 0..20 {
        let tx = spend(&chain, &wallet, &coins[used + i], TX_MAX_OUTPUTS, 0);
        if total + transaction_size_bytes(&network, &tx) > max_block_bytes {
            break;
        }
        total += transaction_size_bytes(&network, &tx);
        contents.push(tx);
    }
    let full = mine_test_block_paying(&chain, timestamp, &miner, reward, &contents);
    let size = block_size_bytes(&network, &full);
    assert!(
        size > 290_000 && size <= max_block_bytes,
        "set-up: the full block is {size} bytes; it should be just under the limit of {max_block_bytes}"
    );
    assert!(
        chain.validates(&full) && chain.store(full.clone()),
        "a full block with {within_bytes} bytes of paying transfers (limit {TEST_PAYING_BYTES_LIMIT}) and free ones in the rest was refused: {:?}",
        rules_verdict(&chain, &full)
    );
}

/// The limit in bytes is exact: paying transfers of exactly four fifths of
/// the size limit are taken, and one byte more is not.
///
/// The Go test changes the size limit of the one chain, twice. A Rust chain
/// owns its network, so the same history is made three times: once to build
/// the block, once with the size limit that fits the paying transfers
/// exactly, and once with the size limit that is a byte short. The block is
/// the same block in all three.
///
/// Go: TestThePayingBytesLimitIsExactToTheByte
#[test]
fn the_paying_bytes_limit_is_exact_to_the_byte() {
    let wallet = generate_key_pair();
    let (mut builder, timestamp) = chain_with_coins_for(&wallet, 13, None);
    let network = builder.network().clone();
    let coins = coins_of(&builder, &wallet);
    // A free transfer stands first in the block and the paying ones after
    // it. It is in neither figure: a program that counted it with the
    // paying ones would refuse the exact fit below.
    let mut contents = vec![spend(&builder, &wallet, &coins[0], 1, 0)];
    for coin in &coins[1..] {
        contents.push(spend(&builder, &wallet, coin, 1, 1));
    }
    let (paid, paying_bytes) = paying_part(&network, &contents);
    assert!(paid == 12, "set-up: {paid} paying transfers, want 12");
    let timestamp = timestamp + 45;
    let block = builder.mine_test_block(timestamp, &test_address("miner"), &contents, 0);

    // The block size limit whose four fifths (the limit less a fifth of it,
    // rounded down) is exactly the figure wanted.
    let size_limit_giving = |four_fifths: usize| -> i64 {
        (four_fifths..=2 * four_fifths)
            .find(|limit| limit - limit / 5 == four_fifths)
            .map(|limit| i64::try_from(limit).unwrap())
            .unwrap_or_else(|| panic!("no size limit has four fifths of {four_fifths}"))
    };

    let exact = size_limit_giving(paying_bytes);
    let (exact_chain, _) = chain_with_coins_for(&wallet, 13, Some(exact));
    let size = block_size_bytes(exact_chain.network(), &block);
    assert!(
        i64::try_from(size).unwrap() <= exact,
        "set-up: the block is {size} bytes, over the size limit of {exact}; it must be the paying part that is at its limit"
    );
    if let Err(verdict) = rules_verdict(&exact_chain, &block) {
        panic!(
            "paying transfers of exactly four fifths of the size limit ({paying_bytes} of {exact} bytes) were refused: {verdict}"
        );
    }

    let one_short = size_limit_giving(paying_bytes - 1);
    let (mut short_chain, _) = chain_with_coins_for(&wallet, 13, Some(one_short));
    let size = block_size_bytes(short_chain.network(), &block);
    assert!(
        i64::try_from(size).unwrap() <= one_short,
        "set-up: the block is {size} bytes, over the size limit of {one_short}"
    );
    refused_for_paying_too_much(
        &mut short_chain,
        &block,
        &format!(
            "paying transfers of {paying_bytes} bytes where four fifths of the size limit is {}",
            paying_bytes - 1
        ),
    );
}

/// Where a transfer stands in a block makes no difference: free transfers
/// ahead of the paying ones are not counted with them.
///
/// Go: TestFreeTransfersAheadOfPayingOnesAreNotCounted
#[test]
fn free_transfers_ahead_of_paying_ones_are_not_counted() {
    let (wallet, mut chain, mut timestamp, pieces) = chain_with_small_coins();
    let free: Vec<Transaction> = pieces[..99]
        .iter()
        .map(|piece| spend(&chain, &wallet, piece, 1, 0))
        .collect();
    let paying: Vec<Transaction> = pieces[99..]
        .iter()
        .map(|piece| spend(&chain, &wallet, piece, 1, 1))
        .collect();
    assert!(
        free.len() == 99 && paying.len() == 401,
        "set-up: {} free and {} paying transfers",
        free.len(),
        paying.len()
    );
    timestamp += 45;
    let miner = test_address("miner");
    // 98 free, then 401 that pay: within a block's slots, and refused for
    // the paying ones.
    let contents = [&free[..98], &paying[..]].concat();
    let over = chain.mine_test_block(timestamp, &miner, &contents, 0);
    assert!(
        over.transactions.len() == TX_MAX_PER_BLOCK,
        "set-up: the block holds {} transactions, want {TX_MAX_PER_BLOCK}",
        over.transactions.len()
    );
    refused_for_paying_too_much(
        &mut chain,
        &over,
        "a block with 98 free transfers and then 401 that pay",
    );
    // 99 free, then 400 that pay: taken.
    let contents = [&free[..], &paying[..400]].concat();
    let at_limit = chain.mine_test_block(timestamp, &miner, &contents, 0);
    assert!(
        chain.validates(&at_limit) && chain.store(at_limit.clone()),
        "a block with 99 free transfers and then 400 that pay was refused: {:?}",
        rules_verdict(&chain, &at_limit)
    );
}

/// A rival for the newest block's place that breaks the rule, and would
/// otherwise win, is refused, and nothing at all is changed by the attempt:
/// the newest block, every coin and the vault are as they were, and the
/// chain goes on.
///
/// Go: TestARivalBlockThatBreaksTheRuleChangesNothing
#[test]
fn a_rival_block_that_breaks_the_rule_changes_nothing() {
    let (wallet, mut chain, mut timestamp, pieces) = chain_with_small_coins();
    let paying: Vec<Transaction> = pieces[..401]
        .iter()
        .map(|piece| spend(&chain, &wallet, piece, 1, 1))
        .collect();
    timestamp += 45;
    // An honest block and a rival on the same parent holding 401 paying
    // transfers. Which of two blocks wins is settled by their identifiers,
    // so fresh pairs are mined until the rival is the one that would win.
    // Each pair is an even chance; sixty in a row do not fail.
    let mut tries = 0;
    let (honest, rival) = loop {
        assert!(tries != 60, "could not mine a rival that would win");
        tries += 1;
        let honest =
            chain.mine_test_block(timestamp, &test_address("honest miner"), &paying[..5], 0);
        let rival = chain.mine_test_block(timestamp, &test_address("greedy miner"), &paying, 0);
        if !sibling_wins(&honest, &rival) {
            break (honest, rival);
        }
    };
    assert!(
        chain.validates(&honest) && chain.store(honest.clone()),
        "the honest block was refused"
    );
    let before = coin_set_fingerprint(&chain);
    // The rules judge a rival against the coins as they were before the
    // block it would replace. Judged so, it is refused for the paying
    // transfers and for nothing else.
    let verdict = chain.chain.check_transactions_in_place_of_newest(&rival);
    assert!(
        verdict
            .as_ref()
            .is_err_and(|error| error.to_string().contains("pay a fee")),
        "the rival should be refused for its paying transfers; the rules said: {:?}",
        verdict.map(|_| ())
    );
    assert!(
        !chain.validates(&rival),
        "a rival block with 401 paying transfers passed the check"
    );
    assert!(
        !chain.store(rival.clone()),
        "a rival block with 401 paying transfers was stored"
    );
    let tip = chain.tip();
    assert!(
        tip.hash == honest.hash,
        "the newest block is now {:.16}, not the honest block",
        tip.hash
    );
    assert!(
        coin_set_fingerprint(&chain) == before,
        "the coins or the vault changed when a rule-breaking rival was offered"
    );
    assert!(
        chain.balance_of(&test_address("greedy miner")) == 0,
        "the miner of the refused rival holds coins"
    );
    // The chain goes on from the honest block, and the transfers the rival
    // wanted to carry are still good for a block that keeps the rule.
    timestamp += 45;
    let next = chain.mine_test_block(timestamp, &test_address("honest miner"), &paying[5..400], 0);
    assert!(
        chain.validates(&next) && chain.store(next.clone()),
        "the block after was refused: {:?}",
        rules_verdict(&chain, &next)
    );
}
