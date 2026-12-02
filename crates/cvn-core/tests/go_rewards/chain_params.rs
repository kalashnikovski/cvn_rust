//! Go: chain_params_test.go (TestDevnetIsSeparateFromTheCVNTestnet,
//! TestDevnetChainRuns, TestNewGenesisEconomics).

use std::collections::HashSet;

use cvn_core::amount::{UNITS_PER_CVN, format_units};
use cvn_core::block::is_tx_fork_height;
use cvn_core::difficulty::{HEARTBEAT_MIN_DIFFICULTY, is_heartbeat_height};
use cvn_core::network::Economics;
use cvn_core::wallet::build_signed_transfer;

use crate::common::{cvn, generate_key_pair, start_test_chain, test_address};
use crate::fees::vault_now;

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what this test checks.
const DATED: i64 = 1_794_614_500;

/// The Go test also checks that devnet has its own message key, its own
/// ports, its own database and peer files, and no public seeds. The Rust
/// rules hold none of those settings (they belong to the node, which is not
/// written yet), so those four checks are not made here. They are to be
/// made where those settings come to live.
///
/// Go: TestDevnetIsSeparateFromTheCVNTestnet
#[test]
fn devnet_is_separate_from_the_cvn_testnet() {
    let chain = start_test_chain("devnet");
    let genesis = chain.chain.block_at(0);
    assert!(
        genesis.is_some_and(|block| !block.hash.is_empty()),
        "devnet has no genesis block"
    );
    assert!(
        is_tx_fork_height(1)
            && is_heartbeat_height(1)
            && !is_tx_fork_height(0)
            && !is_heartbeat_height(0),
        "the rules apply from block 1, and the genesis block is not a mined block"
    );
}

/// A devnet chain runs end to end: blocks, a transfer with a fee, exact amounts.
///
/// Go: TestDevnetChainRuns
#[test]
fn devnet_chain_runs() {
    let mut chain = start_test_chain("devnet");
    let key = generate_key_pair();
    let address = key.address.clone();
    let (_, timestamp) = chain.build_shared_history(&address, &address);
    let got = chain.balance_of(&address);
    assert_eq!(
        got,
        cvn("600"),
        "after 12 blocks the miner has {} CVN, want 600",
        format_units(got)
    );
    let spendable = chain.chain.spendable_coins(&address, &HashSet::new());
    let transfer = build_signed_transfer(
        chain.network(),
        &key.private_key,
        &key.public_key,
        &test_address("someone_else"),
        cvn("75.5"),
        cvn("0.25"),
        &spendable,
        DATED,
    )
    .unwrap_or_else(|error| panic!("build transfer: {error}"));
    let block = chain.extend_test_chain(timestamp + 45, &test_address("other_miner"), &[transfer]);
    assert!(
        is_heartbeat_height(block.height) && block.difficulty >= HEARTBEAT_MIN_DIFFICULTY,
        "block #{} is not a heartbeat block (difficulty {})",
        block.height,
        block.difficulty
    );
    let got = chain.balance_of(&test_address("someone_else"));
    assert_eq!(
        got,
        cvn("75.5"),
        "recipient has {}, want 75.5",
        format_units(got)
    );
    // The whole 0.25 fee is the miner's; no part of a fee goes to the vault.
    let got = chain.balance_of(&test_address("other_miner"));
    assert_eq!(
        got,
        cvn("50.25"),
        "miner of the block has {}, want 50.25 (the reward and the fee)",
        format_units(got)
    );
    let got = vault_now(&chain);
    assert_eq!(got, 0, "vault holds {}, want nothing", format_units(got));
    let got = chain.balance_of(&address);
    assert_eq!(
        got,
        cvn("524.25"),
        "sender has {}, want 524.25",
        format_units(got)
    );
}

/// The numbers agreed for the new genesis. (Go: NewGenesisEconomics; the
/// launch figures are what Rust calls `Economics::launch`.)
///
/// Go: TestNewGenesisEconomics
#[test]
fn new_genesis_economics() {
    let e = Economics::launch();
    assert_eq!(
        e.epoch_blocks,
        7 * 365 * 24 * 3600 / e.block_seconds,
        "an epoch is {} blocks, want 7 years of {}-second blocks",
        e.epoch_blocks,
        e.block_seconds
    );
    assert_eq!(
        e.emission_end_height(),
        34339200,
        "emission ends at {}, want 34,339,200",
        e.emission_end_height()
    );
    assert_eq!(
        e.total_supply_units(),
        486727500 * UNITS_PER_CVN,
        "total supply is {} CVN, want 486,727,500",
        format_units(e.total_supply_units())
    );
    let want_rewards: [i64; 7] = [
        5000000000, 2500000000, 1250000000, 625000000, 312500000, 156250000, 78125000,
    ];
    for (epoch, want) in want_rewards.into_iter().enumerate() {
        let epoch = epoch as i64;
        let first = epoch * e.epoch_blocks + 1;
        let last = (epoch + 1) * e.epoch_blocks;
        assert!(
            e.reward_units_at(first) == want && e.reward_units_at(last) == want,
            "epoch {} pays {} / {} units, want {want}",
            epoch + 1,
            e.reward_units_at(first),
            e.reward_units_at(last)
        );
    }
    assert_eq!(
        e.reward_units_at(0),
        0,
        "the genesis block must pay nothing"
    );
    assert_eq!(
        e.reward_units_at(e.emission_end_height() + 1),
        0,
        "a reward is paid after emission ends"
    );
    // Adding up every block's reward one epoch at a time must hit the cap exactly.
    let mut issued = 0;
    for epoch in 0..e.emission_epochs {
        issued += e.reward_units_at(epoch * e.epoch_blocks + 1) * e.epoch_blocks;
    }
    assert_eq!(
        issued,
        e.total_supply_units(),
        "per-block rewards add up to {issued}, cap is {}",
        e.total_supply_units()
    );
    assert_eq!(
        e.vault_payout_blocks,
        2 * e.epoch_blocks,
        "vault constant is {} blocks, want 14 years",
        e.vault_payout_blocks
    );
    assert!(
        e.sweep_divisor == 5 && e.min_output_units == 10000 && e.reorg_limit_blocks == 100,
        "sweep, minimum output or reorganisation limit differ from the specification"
    );
}
