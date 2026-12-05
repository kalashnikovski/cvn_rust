//! What the translated tests of giving, combining and renewing share: the
//! chains they mine on and the sums they check, named after the Go helpers
//! they stand for (`giving_test.go`, `sweep_test.go`, `coins_conserved_test.go`
//! and `held_fifth_test.go`).

use cvn_core::genesis::GENESIS_TRANSACTION_ID;
use cvn_core::network::Economics;
use cvn_core::transfer::{Coin, coin_key};
use cvn_core::wire::Transaction;

use crate::common::{
    TestChain, TestKey, cvn, generate_key_pair, start_test_chain, start_test_chain_with,
};

/// A test chain on which an owner, who has a key, holds one coin of 50 CVN
/// for each of the first `coins` blocks. Gives the chain, the key and the
/// date of the last block mined (Go: `givingChain`, without its `mine`, which
/// is `mine` here).
pub fn giving_chain(coins: usize) -> (TestChain, TestKey, i64) {
    let mut chain = start_test_chain("devnet");
    let key = generate_key_pair();
    let mut timestamp = chain.network().genesis_timestamp + 100;
    for _ in 0..coins {
        timestamp += 45;
        chain.extend_test_chain(timestamp, &key.address, &[]);
    }
    (chain, key, timestamp)
}

/// Adds a block holding the transfers given, mined by "miner" (Go: the
/// `mine` that `givingChain` returns).
pub fn mine(chain: &mut TestChain, timestamp: &mut i64, transfers: &[Transaction]) {
    *timestamp += 45;
    chain.extend_test_chain(*timestamp, &crate::common::test_address("miner"), transfers);
}

/// Adds up every coin in the chain: each coin's amount and the fifth set
/// aside on it, which is still its owner's. It checks that no coin is worth
/// nothing or less (Go: `coinCount`).
pub fn coin_count(chain: &TestChain) -> i64 {
    let mut total = 0i64;
    for (key, coin) in chain.chain.coins() {
        let worth = coin.spend_units();
        assert!(
            coin.amount.units() >= 0 && (worth != 0 || *key == coin_key(GENESIS_TRANSACTION_ID, 0)),
            "coin {key} holds {} units with {} set aside",
            coin.amount.units(),
            coin.held_units
        );
        assert!(
            coin.held_units >= 0,
            "coin {key} has {} units set aside",
            coin.held_units
        );
        total += worth;
    }
    total
}

/// Every new coin the schedule has issued from block 1 to `height` (Go:
/// `issuedUpTo`).
pub fn issued_up_to(chain: &TestChain, height: i64) -> i64 {
    (1..=height)
        .map(|h| chain.network().block_reward_units(h))
        .sum()
}

/// Fails the test unless every coin and the vault together are exactly what
/// has been issued (Go: `everyUnitIsThere`).
pub fn every_unit_is_there(chain: &TestChain, when: &str) {
    let height = chain.tip().height;
    let (coins, vault, issued) = (
        coin_count(chain),
        chain.vault_units(),
        issued_up_to(chain, height),
    );
    assert!(
        coins + vault == issued,
        "{when}: coins {} and vault {} make {}, but {} has been issued",
        cvn_core::amount::format_units(coins),
        cvn_core::amount::format_units(vault),
        cvn_core::amount::format_units(coins + vault),
        cvn_core::amount::format_units(issued)
    );
}

/// A small economy where a coin is swept after only five blocks. The vault
/// pays out so slowly here that its payouts round to nothing. Returns the
/// chain and the date of the last block mined (Go: `startSweepChain`, which
/// sets the figures after the chain is started; here they are given when it
/// is made).
pub fn start_sweep_chain() -> (TestChain, i64) {
    let chain = start_test_chain_with("devnet", |network| {
        network.economics = Economics {
            block_seconds: 45,
            epoch_blocks: 1_000_000,
            emission_epochs: 7,
            initial_reward_units: cvn("50"),
            sweep_interval_blocks: 5,
            sweep_divisor: 5,
            vault_payout_blocks: 1_000_000_000_000_000,
            min_output_units: 10_000,
            reorg_limit_blocks: 100,
        };
    });
    let timestamp = chain.network().genesis_timestamp + 100;
    (chain, timestamp)
}

/// Mines the next block, 45 seconds after the last (Go: `mineNext`).
pub fn mine_next(
    chain: &mut TestChain,
    timestamp: &mut i64,
    miner: &str,
    transfers: &[Transaction],
) {
    *timestamp += 45;
    chain.extend_test_chain(*timestamp, miner, transfers);
}

/// Checks that the balances of the given addresses plus the vault equal
/// exactly what the schedule has issued (Go: `everythingIssuedIsAccountedFor`).
pub fn everything_issued_is_accounted_for(chain: &TestChain, when: &str, addresses: &[&str]) {
    let mut total = chain.vault_units();
    for address in addresses {
        total += chain.balance_of(address);
    }
    let issued = chain.tip().height * cvn("50");
    assert!(
        total == issued,
        "{when}: balances plus vault are {}, but {} has been issued",
        cvn_core::amount::format_units(total),
        cvn_core::amount::format_units(issued)
    );
}

/// The one coin an address holds, with its key. Fails the test if the
/// address holds none or several (Go: `theCoinOf`).
pub fn the_coin_of(chain: &TestChain, address: &str) -> (String, Coin) {
    let found: Vec<(&String, &Coin)> = chain
        .chain
        .coins()
        .filter(|(_, coin)| coin.recipient == address)
        .collect();
    assert!(
        found.len() == 1,
        "{address} holds {} coins, want one",
        found.len()
    );
    (found[0].0.clone(), found[0].1.clone())
}
