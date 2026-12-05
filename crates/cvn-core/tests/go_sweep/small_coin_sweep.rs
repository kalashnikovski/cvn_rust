//! The Go program's tests of the smallest coins, translated
//! (small_coin_sweep_test.go).
//!
//! THE SMALLEST COIN IS SET ASIDE WHOLE, AND THEN TAKEN
//!
//! A coin too small to lose a fifth and still be a coin is not left to lie in
//! the coin set for ever. At its date all of it is set aside for its owner:
//! its amount becomes nought and it is still the owner's to spend. One date
//! later, if nobody came for it, all of it goes to the vault and the record
//! of the coin is gone. So the smallest coin has the same two dates as any
//! other, and no coin of a lost key stays in every node for good.
//!
//! These tests run on the chain of sweep_test.go, where a coin's date is five
//! blocks after it was made or last swept.
//!
//! Not translated from this file: the tests that read what a sweep recorded
//! (`sweepRecordOf`), take blocks off, make backups or sweep by hand.
//! `TestABackupWithASmallCoinSetAsideWholePassesItsChecks`, the one that
//! makes backups, is in `cvn-store\tests\go_storage\sweeps_in_a_backup.rs`.

use std::collections::HashSet;

use cvn_core::wallet::build_signed_transfer;

use crate::common::{TestChain, TestKey, generate_key_pair, test_address};
use crate::held_fifth::{mine_to, nothing_created_or_lost, the_coin_of, vault_record, want_coin};
use crate::sweep::{mine_next, start_sweep_chain};

/// Starts that chain and pays `units` to a new address in block 2, so the
/// coin's first date is the end of block 7 and its second the end of block
/// 12. Returns the chain, the date of its last block and the keys of the
/// coin's owner (Go: `aSmallCoin`).
pub fn a_small_coin(units: i64) -> (TestChain, i64, TestKey) {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let network = chain.network().clone();
    let payer = generate_key_pair();
    let owner = generate_key_pair();
    mine_next(&mut chain, &mut timestamp, &payer.address, &[]); // block 1
    let pay = build_signed_transfer(
        &network,
        &payer.private_key,
        &payer.public_key,
        &owner.address,
        units,
        0,
        &chain.chain.spendable_coins(&payer.address, &HashSet::new()),
        chain.now,
    )
    .expect("the wallet builds the payment");
    mine_next(&mut chain, &mut timestamp, &test_address("other"), &[pay]); // block 2
    want_coin(&chain, "when made", &owner.address, units, 0, 2);
    (chain, timestamp, owner)
}

/// Adds up what is set aside on every other coin last swept at `age`: what
/// the vault will receive from them at their next date, which is the same
/// block as this coin's (Go: `setAsideOnOtherCoinsOfAge`).
pub fn set_aside_on_other_coins_of_age(chain: &TestChain, key: &str, age: i64) -> i64 {
    chain
        .chain
        .coins()
        .filter(|(other, coin)| other.as_str() != key && coin.age == age)
        .map(|(_, coin)| coin.held_units)
        .sum()
}

/// A coin that can lose one fifth and not a second. At its first date a fifth
/// is set aside, like any other coin. At its second that fifth goes to the
/// vault and the rest is set aside whole. At its third the rest goes too.
///
/// Go: TestASmallCoinLosesAFifthAndThenIsSetAsideWhole
#[test]
fn a_small_coin_loses_a_fifth_and_then_is_set_aside_whole() {
    // 0.00015 CVN. A fifth is 0.00003, leaving 0.00012, which is still a
    // coin; a fifth of that would leave 0.000096, which is not.
    let (mut chain, mut timestamp, owner) = a_small_coin(15000);
    let other = test_address("other");
    let (key, _) = the_coin_of(&chain, &owner.address);

    mine_to(&mut chain, &mut timestamp, 7, &other);
    want_coin(
        &chain,
        "after its first date",
        &owner.address,
        12000,
        3000,
        7,
    );

    mine_to(&mut chain, &mut timestamp, 11, &other);
    let (vault_before, from_others) = (
        vault_record(&chain),
        set_aside_on_other_coins_of_age(&chain, &key, 7),
    );
    mine_next(&mut chain, &mut timestamp, &other, &[]); // block 12
    want_coin(
        &chain,
        "after its second date",
        &owner.address,
        0,
        12000,
        12,
    );
    let got = vault_record(&chain) - vault_before - from_others;
    assert!(
        got == 3000,
        "the vault received {got} units from the small coin at its second date; want the 3000 set aside at its first, and nothing of what is set aside now"
    );
    let coins = chain.chain.spendable_coins(&owner.address, &HashSet::new());
    assert!(
        coins.len() == 1
            && coins[0].amount.units() == 12000
            && coins[0].held_units == 12000
            && coins[0].sweep_at == 17,
        "after its second date the wallet is offered {coins:?}; want the coin at 0.00012 CVN, all of it set aside, and block 17 as its date"
    );
    nothing_created_or_lost(&chain, "after the small coin's second date");

    mine_to(&mut chain, &mut timestamp, 16, &other);
    let (vault_before, from_others) = (
        vault_record(&chain),
        set_aside_on_other_coins_of_age(&chain, &key, 12),
    );
    mine_next(&mut chain, &mut timestamp, &other, &[]); // block 17
    assert!(
        chain.chain.coin(&key).is_none(),
        "after its third date the small coin is still in the coin set"
    );
    let got = vault_record(&chain) - vault_before - from_others;
    assert!(
        got == 12000,
        "the vault received {got} units from the small coin at its third date; want the 12000 that were left"
    );
    nothing_created_or_lost(&chain, "after the small coin's third date");
}
