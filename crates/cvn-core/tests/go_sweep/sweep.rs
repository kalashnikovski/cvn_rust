//! The Go program's tests of the sweep, translated (sweep_test.go).
//!
//! Not translated from this file, though it holds it: the test that reads the
//! devnet shortcuts from the environment.

use std::collections::HashSet;

use cvn_core::network::Economics;
use cvn_core::wallet::{build_signed_transfer, spendable_coins_to_json};
use cvn_core::wire::{Block, Transaction};

use crate::coins_conserved::shown;
use crate::common::{
    TestChain, cvn, generate_key_pair, network, start_test_chain_with, test_address,
};
use crate::held_fifth::want_coin;

/// A small economy where a coin is swept after only five blocks. The vault
/// pays out so slowly here that its payouts round to nothing, which keeps the
/// sums in these tests easy to follow. Returns the chain and the date of the
/// last block mined (Go: `startSweepChain`, which sets the figures after the
/// chain is started; here they are given when it is made).
pub fn start_sweep_chain() -> (TestChain, i64) {
    start_sweep_chain_with(|_| {})
}

/// The same chain, with `change` allowed to alter the figures of the economy
/// before the chain is made (for a test that changes them after starting it).
pub fn start_sweep_chain_with(change: impl FnOnce(&mut Economics)) -> (TestChain, i64) {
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
        change(&mut network.economics);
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
) -> Block {
    *timestamp += 45;
    chain.extend_test_chain(*timestamp, miner, transfers)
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
        shown(total),
        shown(issued)
    );
}

/// Go: TestSweepAmounts
#[test]
fn sweep_amounts() {
    let network = network("devnet");
    // (coin, swept, kept)
    let cases = [
        ("100", "20", "80"),
        ("50", "10", "40"),
        ("0.001", "0.0002", "0.0008"),
        ("0.00012501", "0.000025", "0.00010001"), // a fifth rounds down, in the owner's favour
        ("0.000125", "0.000025", "0.0001"),       // keeps exactly the minimum: stays
        ("0.00012499", "0.00002499", "0.0001"),   // rounding down leaves exactly the minimum: stays
        ("0.00012498", "0.00012498", "0"), // would keep less than the minimum: set aside whole
        ("0.0001", "0.0001", "0"),         // the smallest coin there is: set aside whole
        ("0", "0", "0"),
    ];
    for (coin, swept_want, kept_want) in cases {
        let (swept, kept) = network.sweep_amounts(cvn(coin));
        assert!(
            swept == cvn(swept_want) && kept == cvn(kept_want),
            "coin of {coin}: swept {}, kept {}; want {swept_want} and {kept_want}",
            shown(swept),
            shown(kept)
        );
    }
}

/// Go: TestUnmovedCoinsAreSwept
#[test]
fn unmoved_coins_are_swept() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let idle = test_address("idle");
    let other = test_address("other");
    let third = test_address("third");
    mine_next(&mut chain, &mut timestamp, &idle, &[]); // block 1: the coin we watch
    for _height in 2..=5 {
        mine_next(&mut chain, &mut timestamp, &other, &[]);
    }
    assert!(
        chain.balance_of(&idle) == cvn("50") && chain.vault_units() == 0,
        "one block before the sweep: balance {}, vault {}; want 50 and 0",
        shown(chain.balance_of(&idle)),
        shown(chain.vault_units())
    );

    // Block 6 is five blocks after block 1: a fifth of the coin is set aside
    // on the coin. It is still its owner's, so the address still shows 50,
    // and nothing reaches the vault yet.
    mine_next(&mut chain, &mut timestamp, &other, &[]);
    want_coin(
        &chain,
        "after the first sweep",
        &idle,
        cvn("40"),
        cvn("10"),
        6,
    );
    assert!(
        chain.balance_of(&idle) == cvn("50") && chain.vault_units() == 0,
        "after the first sweep: balance {}, vault {}; want 50 (40 and 10 set aside) and nothing in the vault",
        shown(chain.balance_of(&idle)),
        shown(chain.vault_units())
    );
    let coins = chain.chain.spendable_coins(&idle, &HashSet::new());
    assert!(
        coins.len() == 1
            && coins[0].sweep_at == 11
            && coins[0].amount.units() == cvn("50")
            && coins[0].held_units == cvn("10"),
        "the swept coin should be offered at 50 CVN, 10 of it set aside, and next be due at block 11: {coins:?}"
    );
    everything_issued_is_accounted_for(&chain, "after the first sweep", &[&idle, &other]);

    // Blocks 7-10 sweep the four coins CVN_other mined in blocks 2-5: a
    // fifth of each is set aside, and the vault still holds nothing.
    for _height in 7..=10 {
        mine_next(&mut chain, &mut timestamp, &third, &[]);
    }
    assert!(
        chain.vault_units() == 0 && chain.chain.set_aside_units() == cvn("50"),
        "after five coins were swept once the vault holds {} and {} is set aside on coins; want nothing and 50",
        shown(chain.vault_units()),
        shown(chain.chain.set_aside_units())
    );

    // Block 11: the first coin, untouched for another five blocks, is swept
    // again. The 10 set aside at block 6 goes to the vault, and a fifth of
    // the 40 it had left is set aside in its turn.
    mine_next(&mut chain, &mut timestamp, &third, &[]);
    want_coin(
        &chain,
        "after the second sweep",
        &idle,
        cvn("32"),
        cvn("8"),
        11,
    );
    assert!(
        chain.balance_of(&idle) == cvn("40") && chain.vault_units() == cvn("10"),
        "after the second sweep the idle address shows {} and the vault holds {}; want 40 (32 and 8 set aside) and 10",
        shown(chain.balance_of(&idle)),
        shown(chain.vault_units())
    );
    everything_issued_is_accounted_for(&chain, "after the second sweep", &[&idle, &other, &third]);
}

/// Go: TestMovingACoinResetsItsAge
#[test]
fn moving_a_coin_resets_its_age() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let network = chain.network().clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    let other = test_address("other");
    mine_next(&mut chain, &mut timestamp, &owner, &[]); // block 1
    mine_next(&mut chain, &mut timestamp, &other, &[]);
    mine_next(&mut chain, &mut timestamp, &other, &[]);

    // The Go wallet dates a transfer by the clock. The date is not what is
    // tested here; the chain's own clock is used.
    let move_whole_coin = |chain: &TestChain| {
        build_signed_transfer(
            &network,
            &key.private_key,
            &key.public_key,
            &owner,
            cvn("50"),
            0,
            &chain.chain.spendable_coins(&owner, &HashSet::new()),
            chain.now,
        )
        .expect("the wallet builds the transfer")
    };

    // Block 4: the owner sends the whole coin to themselves, with no fee.
    let moved = move_whole_coin(&chain);
    mine_next(&mut chain, &mut timestamp, &other, &[moved]);
    mine_next(&mut chain, &mut timestamp, &other, &[]);
    mine_next(&mut chain, &mut timestamp, &other, &[]); // block 6: the original coin would have been swept here
    assert!(
        chain.balance_of(&owner) == cvn("50"),
        "a coin moved at block 4 was swept at block 6: owner has {}",
        shown(chain.balance_of(&owner))
    );
    let coins = chain.chain.spendable_coins(&owner, &HashSet::new());
    assert!(
        coins.len() == 1 && coins[0].sweep_at == 9,
        "the moved coin should be due at block 9: {coins:?}"
    );

    // Moving it in the very block where it falls due still saves it in full.
    mine_next(&mut chain, &mut timestamp, &other, &[]);
    mine_next(&mut chain, &mut timestamp, &other, &[]); // block 8
    let moved = move_whole_coin(&chain);
    mine_next(&mut chain, &mut timestamp, &other, &[moved]); // block 9
    assert!(
        chain.balance_of(&owner) == cvn("50"),
        "a coin moved in the block where it fell due lost value: owner has {}",
        shown(chain.balance_of(&owner))
    );
    everything_issued_is_accounted_for(&chain, "at the end", &[&owner, &other]);
}

/// Go: TestSweepIsUndoneWithItsBlock
#[test]
fn sweep_is_undone_with_its_block() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let idle = test_address("idle");
    let other = test_address("other");
    mine_next(&mut chain, &mut timestamp, &idle, &[]);
    for _height in 2..=5 {
        mine_next(&mut chain, &mut timestamp, &other, &[]);
    }
    let sweep_block = mine_next(&mut chain, &mut timestamp, &other, &[]); // block 6 sweeps the idle coin
    mine_next(&mut chain, &mut timestamp, &other, &[]); // block 7 sweeps the coin from block 2
    let (tip, vault_at_tip) = (chain.tip(), chain.vault_units());
    want_coin(&chain, "set-up", &idle, cvn("40"), cvn("10"), 6);
    assert!(
        vault_at_tip == 0 && chain.chain.set_aside_units() == cvn("20"),
        "set-up: vault {}, set aside on coins {}; want nothing and 20",
        shown(vault_at_tip),
        shown(chain.chain.set_aside_units())
    );

    // A competing block at the same height must see coins as they were
    // before the tip's sweep.
    let swept = chain
        .chain
        .sweep_records(tip.height)
        .expect("block 7's sweep records");
    assert!(
        swept.len() == 1,
        "block 7 swept {} coins, want 1",
        swept.len()
    );
    let record = chain.chain.coin_before_newest(&swept[0].key);
    assert!(
        record.as_ref().is_some_and(|record| {
            record.amount.units() == cvn("50") && record.held_units == 0 && record.age == 2
        }),
        "with block 7 undone its swept coin should read 50 with nothing set aside, age 2; got {}",
        record.as_ref().map_or_else(
            || "no coin".to_string(),
            |record| format!(
                "{} with {} units set aside, age {}",
                shown(record.amount.units()),
                record.held_units,
                record.age
            )
        )
    );

    // Take both sweep blocks off: coins and vault return to before any sweep.
    let removed = chain.roll_back_to(sweep_block.height - 1);
    want_coin(
        &chain,
        "after removing the sweep blocks",
        &idle,
        cvn("50"),
        0,
        1,
    );
    assert!(
        chain.balance_of(&idle) == cvn("50")
            && chain.vault_units() == 0
            && chain.chain.set_aside_units() == 0,
        "after removing the sweep blocks: idle {}, vault {}, set aside {}; want 50, 0 and 0",
        shown(chain.balance_of(&idle)),
        shown(chain.vault_units()),
        shown(chain.chain.set_aside_units())
    );
    let coins = chain.chain.spendable_coins(&idle, &HashSet::new());
    assert!(
        coins.len() == 1 && coins[0].sweep_at == 6 && coins[0].held_units == 0,
        "the restored coin should be due at block 6 again, with nothing set aside: {coins:?}"
    );
    everything_issued_is_accounted_for(&chain, "after the rollback", &[&idle, &other]);

    // Put them back: the sweeps happen again, identically.
    chain.restore(sweep_block.height - 1, &removed);
    want_coin(&chain, "after restoring", &idle, cvn("40"), cvn("10"), 6);
    assert!(
        chain.tip().hash == tip.hash
            && chain.vault_units() == vault_at_tip
            && chain.chain.set_aside_units() == cvn("20"),
        "after restoring: vault {}, set aside {}; want {} and 20",
        shown(chain.vault_units()),
        shown(chain.chain.set_aside_units()),
        shown(vault_at_tip)
    );
    everything_issued_is_accounted_for(&chain, "after restoring", &[&idle, &other]);
}

/// A block that pays its miner less than it could puts the rest in the vault.
///
/// Go: TestUnclaimedRewardGoesToTheVault
#[test]
fn unclaimed_reward_goes_to_the_vault() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let miner = test_address("miner");
    mine_next(&mut chain, &mut timestamp, &miner, &[]);
    timestamp += 45;
    let modest = chain.mine_test_block(timestamp, &miner, &[], cvn("49"));
    assert!(
        chain.validates(&modest) && chain.store(modest),
        "a block claiming less than its reward was refused"
    );
    assert!(
        chain.balance_of(&miner) == cvn("99") && chain.vault_units() == cvn("1"),
        "miner {}, vault {}; want 99 and 1",
        shown(chain.balance_of(&miner)),
        shown(chain.vault_units())
    );
    everything_issued_is_accounted_for(&chain, "after an under-claimed block", &[&miner]);
}

/// Go: TestWalletWarnsAboutTheSweep
#[test]
fn wallet_warns_about_the_sweep() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let idle = test_address("idle");
    mine_next(&mut chain, &mut timestamp, &idle, &[]);
    let raw = spendable_coins_to_json(&chain.chain.spendable_coins(&idle, &HashSet::new()));
    assert!(
        raw.contains("\"sweep_at\":6"),
        "a wallet asking for coins is not told when they fall due: {raw}"
    );
}
