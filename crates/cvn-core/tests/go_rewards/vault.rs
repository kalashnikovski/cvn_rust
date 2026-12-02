//! Go: vault_test.go (TestBlockAccounting, TestMinimumOutput,
//! TestReorganisationLimit).

use std::collections::HashSet;

use cvn_core::amount::format_units;
use cvn_core::network::Economics;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wallet::build_signed_transfer;

use crate::common::{
    TestChain, cvn, generate_key_pair, network, signed_test_transfer, start_test_chain_with,
    test_address,
};

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what these tests check.
const DATED: i64 = 1_794_614_500;

/// A small economy with a fast vault, so its behaviour shows within a few
/// blocks (Go: startVaultChain).
pub fn start_vault_chain() -> TestChain {
    start_test_chain_with("devnet", |network| {
        network.economics = Economics {
            block_seconds: 45,
            epoch_blocks: 1000,
            emission_epochs: 7,
            initial_reward_units: cvn("50"),
            sweep_interval_blocks: 0,
            sweep_divisor: 0,
            vault_payout_blocks: 10,
            min_output_units: 10000,
            reorg_limit_blocks: 100,
        };
    })
}

/// Go: TestBlockAccounting
#[test]
fn block_accounting() {
    let network = network("devnet");
    let e = &network.economics;

    // Early in the chain: 50 CVN reward, and every fee is the miner's.
    let a = network.account_for_block(1000, cvn("10"), 0);
    assert!(
        a.reward_units == cvn("50")
            && a.miner_fee_units == cvn("10")
            && a.vault_payout_units == 0
            && a.vault_after_units == 0,
        "block with 10 CVN of fees and an empty vault: {a:?}"
    );
    assert_eq!(
        a.miner_allowance_units(),
        cvn("60"),
        "miner may claim {}, want 60",
        format_units(a.miner_allowance_units())
    );

    // The vault pays out 1/N of its balance per block. Fees do not enter it.
    let vault = e.vault_payout_blocks * 7; // pays exactly 7 units
    let a = network.account_for_block(1000, cvn("10"), vault);
    assert!(
        a.vault_payout_units == 7
            && a.vault_after_units == vault - 7
            && a.subsidy_units() == cvn("50") + 7
            && a.miner_allowance_units() == cvn("60") + 7,
        "payout from a vault of {vault} units: {a:?}"
    );
    // Fractions of a unit stay in the vault.
    let a = network.account_for_block(1000, 0, e.vault_payout_blocks - 1);
    assert!(
        a.vault_payout_units == 0 && a.vault_after_units == e.vault_payout_blocks - 1,
        "a vault too small to pay a whole unit must pay nothing: {a:?}"
    );
    // No fee is divided, however small: 9 units of fees are 9 for the miner.
    let a = network.account_for_block(1000, 9, 0);
    assert!(
        a.miner_fee_units == 9 && a.vault_after_units == 0,
        "9 units of fees: the miner may take {} and the vault holds {}, want 9 and 0",
        a.miner_fee_units,
        a.vault_after_units
    );

    // The same at the last block with a reward and at the one after it.
    let last = e.emission_end_height();
    let a = network.account_for_block(last, cvn("10"), 0);
    assert!(
        a.miner_fee_units == cvn("10")
            && a.vault_after_units == 0
            && a.reward_units == cvn("0.78125"),
        "last rewarded block: {a:?}"
    );
    let a = network.account_for_block(last + 1, cvn("10"), 0);
    assert!(
        a.miner_fee_units == cvn("10") && a.vault_after_units == 0 && a.reward_units == 0,
        "after emission the miner keeps every fee: {a:?}"
    );
    // ...but the vault keeps paying out for as long as it holds anything.
    let a = network.account_for_block(last + 1, 0, vault);
    assert!(
        a.vault_payout_units == 7 && a.miner_allowance_units() == 7,
        "after emission the vault must still pay out: {a:?}"
    );
}

/// Go: TestMinimumOutput
#[test]
fn minimum_output() {
    let mut chain = start_vault_chain();
    let network = chain.network().clone();
    let key = generate_key_pair();
    chain.extend_test_chain(network.genesis_timestamp + 200, &key.address, &[]);
    let coins = chain.chain.spendable_coins(&key.address, &HashSet::new());
    let minimum = network.minimum_output_units();
    assert_eq!(
        minimum, 10000,
        "minimum output is {minimum} units, want 10,000"
    );
    let build = |amount: i64, fee: i64| {
        build_signed_transfer(
            &network,
            &key.private_key,
            &key.public_key,
            &test_address("recipient"),
            amount,
            fee,
            &coins,
            DATED,
        )
    };

    // The wallet refuses to send less than the minimum.
    assert!(
        build(minimum - 1, 0).is_err(),
        "the wallet built a transfer below the minimum output"
    );
    // A hand-made transfer with an output below the minimum is refused by the rules.
    let small = signed_test_transfer(&network, &key, &coins[0].tx_id, minimum - 1);
    let refusal = check_transfer_standalone(&network, &small);
    assert!(
        refusal
            .as_ref()
            .is_err_and(|error| error.to_string().contains("at least")),
        "an output below the minimum was accepted (err: {refusal:?})"
    );
    let at_minimum = signed_test_transfer(&network, &key, &coins[0].tx_id, minimum);
    let checked = check_transfer_standalone(&network, &at_minimum);
    assert!(
        checked.is_ok(),
        "an output of exactly the minimum was refused: {:?}",
        checked.err()
    );

    // Change that would be below the minimum is given to the miner instead.
    let amount = cvn("50") - cvn("1") - (minimum - 1); // leaves minimum-1 units over after a 1 CVN fee
    let tx = build(amount, cvn("1")).expect("the wallet builds the transfer");
    assert!(
        tx.outputs.len() == 1 && tx.fee.units() == cvn("1") + minimum - 1,
        "tiny change: {} outputs, fee {}; want one output and the change added to the fee",
        tx.outputs.len(),
        tx.fee
    );
    let checked = check_transfer_standalone(&network, &tx);
    assert!(
        checked.is_ok(),
        "the wallet's own transfer was refused: {:?}",
        checked.err()
    );
    // Change of exactly the minimum is returned to the sender.
    let tx = build(cvn("50") - cvn("1") - minimum, cvn("1"));
    assert!(
        tx.as_ref()
            .is_ok_and(|tx| tx.outputs.len() == 2 && tx.outputs[1].amount.units() == minimum),
        "change of exactly the minimum should be its own output (err {:?})",
        tx.err()
    );
}

/// Go: TestReorganisationLimit
#[test]
fn reorganisation_limit() {
    let network = network("devnet");
    let limit = network.economics.reorg_limit_blocks;
    assert_eq!(
        limit, 100,
        "devnet reorganisation limit is {limit} blocks, want 100"
    );
    assert!(
        network.reorg_depth_allowed(1) && network.reorg_depth_allowed(limit),
        "a replacement within the limit must be allowed"
    );
    assert!(
        !network.reorg_depth_allowed(limit + 1) && !network.reorg_depth_allowed(100000),
        "a replacement deeper than the limit must be refused"
    );
}
