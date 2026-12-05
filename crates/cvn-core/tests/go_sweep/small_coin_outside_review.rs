//! The Go program's test of a coin of a few units, translated
//! (small_coin_outside_review_test.go).
//!
//! THE SMALLEST COIN: TESTS ADDED AFTER AN OUTSIDE REVIEW
//!
//! An outside reviewer named four things the tests of the rule did not cover:
//! a record marked as kept beside a coin with nothing left but what is set
//! aside, a coin of a few units whose fifth is nothing, the record the program
//! before this rule left behind, and what an owner sees and does through the
//! node with a coin set aside whole.
//!
//! Translated here: the test of a coin of a few units. The others of that file
//! need what the Rust chain does not have: a damaged or hand-written record of
//! a sweep, backups and the full check of a copy, the node's web interface,
//! waiting transfers, or the wallet's printed words. Two of them, of a sweep
//! record said to be damaged and of a coin the older program passed over, are
//! translated in `cvn-store\tests\go_storage\sweeps_in_a_backup.rs`
//! (`TestASweepRecordThatSaysATakenCoinWasKeptIsDamage` and
//! `TestACoinTheOlderProgramPassedOverIsNotFoundAfterALateChangeOfProgram`).
//! `TestAnOwnerSeesAndRenewsACoinSetAsideWholeThroughTheNode` is in
//! `cvn-node\tests\go_pages\small_coin_outside_review.rs`.

use std::collections::HashSet;

use cvn_core::wallet::{build_signed_renewal, build_signed_transfer};

use crate::coins_conserved::coin_set_fingerprint;
use crate::common::{generate_key_pair, test_address};
use crate::held_fifth::{
    mine_to, nothing_created_or_lost, the_coin_of, vault_record, verdict_on_transfer, want_coin,
};
use crate::small_coin_sweep::set_aside_on_other_coins_of_age;
use crate::sweep::{mine_next, start_sweep_chain_with};

/// On figures where the smallest coin allowed is one unit, a coin of one to
/// four units has a fifth that rounds down to nothing. No network has such
/// figures. If one did, the coin goes through the real sweep like any other
/// that cannot lose a fifth: set aside whole at its first date, still its
/// owner's, and taken at its second, with the vault receiving exactly it.
///
/// Go: TestACoinOfAFewUnitsIsSetAsideWholeAndThenTaken
#[test]
fn a_coin_of_a_few_units_is_set_aside_whole_and_then_taken() {
    for units in 1..=4i64 {
        // The Go test lowers the smallest coin to 1 unit after the chain is
        // started. The figure is given here when the chain is made.
        let (mut chain, mut timestamp) =
            start_sweep_chain_with(|economics| economics.min_output_units = 1);
        let network = chain.network().clone();
        let other = test_address("other");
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
        .unwrap_or_else(|error| panic!("{units} units: {error}"));
        mine_next(&mut chain, &mut timestamp, &other, &[pay]); // block 2
        let (key, _) = the_coin_of(&chain, &owner.address);
        want_coin(&chain, "when made", &owner.address, units, 0, 2);

        // Its first date. After every block the coins, what is set aside
        // and the vault are what was issued.
        while chain.chain.height() < 7 {
            mine_next(&mut chain, &mut timestamp, &other, &[]);
            nothing_created_or_lost(&chain, &format!("at block {}", chain.chain.height()));
        }
        want_coin(&chain, "at its first date", &owner.address, 0, units, 7);
        let got = chain.balance_of(&owner.address);
        assert!(
            got == units,
            "{units} units: at its first date the owner shows {got} units; want {units}"
        );
        let coins = chain.chain.spendable_coins(&owner.address, &HashSet::new());
        assert!(
            coins.len() == 1
                && coins[0].amount.units() == units
                && coins[0].held_units == units
                && coins[0].sweep_at == 12,
            "{units} units: at its first date the wallet is offered {coins:?}; want the coin of {units} units, all set aside, with block 12 as its date"
        );
        // Its owner can still take it back: the wallet builds a renewal
        // with no fee, and the rules accept it. (It is not mined here,
        // so that the coin goes on to its second date.)
        let renewal = build_signed_renewal(
            &network,
            &owner.private_key,
            &owner.public_key,
            0,
            &coins,
            chain.now,
        )
        .unwrap_or_else(|error| {
            panic!("the wallet could not renew a coin of {units} units set aside whole: {error}")
        });
        if let Err(verdict) = verdict_on_transfer(&chain, &renewal) {
            panic!(
                "the rules refuse the renewal of a coin of {units} units set aside whole: {verdict}"
            );
        }

        // Its second date.
        mine_to(&mut chain, &mut timestamp, 11, &other);
        nothing_created_or_lost(&chain, "at block 11");
        let (at_eleven, vault_before, from_others) = (
            coin_set_fingerprint(&chain),
            vault_record(&chain),
            set_aside_on_other_coins_of_age(&chain, &key, 7),
        );
        mine_next(&mut chain, &mut timestamp, &other, &[]); // block 12
        let (tip, at_twelve) = (chain.tip(), coin_set_fingerprint(&chain));
        assert!(
            chain.chain.coin(&key).is_none(),
            "{units} units: at its second date the coin is still in the coin set"
        );
        let got = vault_record(&chain) - vault_before - from_others;
        assert!(
            got == units,
            "{units} units: the vault received {got} units from the coin at its second date; want {units}"
        );
        let got = chain.balance_of(&owner.address);
        assert!(
            got == 0,
            "{units} units: after its second date the owner shows {got} units; want nothing"
        );
        nothing_created_or_lost(&chain, "at block 12");

        // Removing block 12 gives the coin back, all of it set aside.
        let removed = chain.roll_back_to(11);
        assert!(
            removed.len() == 1 && coin_set_fingerprint(&chain) == at_eleven,
            "{units} units: removing block 12 took off {} blocks and did not give back the coins of block 11",
            removed.len()
        );
        want_coin(&chain, "with block 12 removed", &owner.address, 0, units, 7);
        nothing_created_or_lost(&chain, "with block 12 removed");

        // Putting block 12 back takes the coin again, and the coins are
        // what they were after it the first time.
        chain.restore(11, &removed);
        assert!(
            chain.tip().hash == tip.hash && coin_set_fingerprint(&chain) == at_twelve,
            "{units} units: putting block 12 back did not give back the same chain and coins"
        );
        assert!(
            chain.chain.coin(&key).is_none(),
            "{units} units: with block 12 put back the coin is in the coin set again"
        );
        nothing_created_or_lost(&chain, "with block 12 put back");
    }
}
