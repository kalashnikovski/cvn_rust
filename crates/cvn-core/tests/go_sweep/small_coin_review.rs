//! The Go program's tests of the smallest coin that were added after the
//! reviewers' look, translated (small_coin_review_test.go).
//!
//! THE SMALLEST COIN: TESTS ADDED AFTER THE REVIEWERS' LOOK
//!
//! The first tests of the rule are in small_coin_sweep_test.go. Four reviewers
//! then read the change and named what those tests would not notice: a block
//! that spent a coin set aside whole being removed, a real rival block at the
//! coin's second date, several small coins of one transfer meeting different
//! ends in one block, a record whose mark of "kept" is wrong, and a transfer
//! left waiting for a coin the sweep then takes.
//!
//! Translated here: the test of a coin whose fifth rounds down to nothing, the
//! rival blocks at the second date of a small coin, and the small coins of one
//! transfer. The rest of that file's tests need what the Rust chain does not
//! have: waiting transfers, backups and the full check of a copy, a damaged
//! record of a sweep, or the wallet's printed words. Two of them are
//! translated elsewhere: `TestASweepRecordThatSaysKeptCoinsWereTakenIsDamage`
//! is in `cvn-store\tests\go_storage\sweeps_in_a_backup.rs`, and
//! `TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack` is in
//! `cvn-node\tests\go_pages\small_coin_review.rs` and
//! `cvn-node\tests\go_waiting\small_coin_review.rs`, with its backup.

use std::collections::HashSet;

use cvn_core::amount::Amount;
use cvn_core::block::sibling_wins;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::{build_signed_renewal, sign_transfer, wallet_input};
use cvn_core::wire::Output;

use crate::coins_conserved::{coin_set_fingerprint, every_stored_coin, shown};
use crate::common::{TestChain, cvn, generate_key_pair, test_address};
use crate::held_fifth::{
    forty_rival_blocks, held_on_coins, mine_to, nothing_created_or_lost, taken_by_the_node,
    the_coin_of, vault_record, want_coin,
};
use crate::small_coin_sweep::a_small_coin;
use crate::sweep::{mine_next, start_sweep_chain, start_sweep_chain_with};

/// What the sweep of the block at `height` recorded of the coin: whether it
/// recorded it at all, and whether it kept it (Go: `sweepRecordOf`).
fn sweep_record_of(chain: &TestChain, height: i64, key: &str) -> (bool, bool) {
    let records = chain
        .chain
        .sweep_records(height)
        .unwrap_or_else(|| panic!("the sweep records of block {height} could not be read"));
    let mut found = (false, false);
    for record in records {
        if record.key == key {
            found = (true, record.kept);
        }
    }
    found
}

/// Two blocks compete for the place of a small coin's second date. One lets
/// the coin be taken. The other holds its owner's renewal, and is the better
/// of the two. The node has the first and is then given the second: the
/// renewal must be judged against the coin as it was before the first block
/// took it off the coin set, and the vault must not keep what the owner took
/// back. Forty blocks are made so that, almost surely, some block with the
/// renewal beats some block without it.
///
/// Go: TestRivalBlocksAtTheSecondDateOfASmallCoin
#[test]
fn rival_blocks_at_the_second_date_of_a_small_coin() {
    let (mut chain, mut timestamp, owner) = a_small_coin(10000);
    let network = chain.network().clone();
    let (key, _) = the_coin_of(&chain, &owner.address);
    mine_to(&mut chain, &mut timestamp, 11, &test_address("other"));
    let renewal = build_signed_renewal(
        &network,
        &owner.private_key,
        &owner.public_key,
        0,
        &chain.chain.spendable_coins(&owner.address, &HashSet::new()),
        chain.now,
    )
    .unwrap_or_else(|error| panic!("the renewal could not be built: {error}"));
    timestamp += 45;
    let candidates = forty_rival_blocks(&mut chain, timestamp, &renewal);
    let mut picked: Option<(usize, usize)> = None; // plain, better
    let mut i = 1;
    while i < candidates.len() && picked.is_none() {
        if !candidates[i].renewing
            && let Some(j) = (0..i).find(|&j| candidates[j].renewing)
        {
            picked = Some((i, j));
        }
        i += 1;
    }
    let (plain, better) = match picked {
        Some((plain, better))
            if sibling_wins(&candidates[better].block, &candidates[plain].block) =>
        {
            (&candidates[plain].block, &candidates[better].block)
        }
        _ => panic!("the forty blocks did not fall in an order this test can use; run it again"),
    };

    let vault_before = vault_record(&chain);
    assert!(
        taken_by_the_node(&mut chain, plain),
        "the block that lets the small coin be taken was refused"
    );
    assert!(
        chain.chain.coin(&key).is_none(),
        "set-up: the plain block should have taken the small coin"
    );
    let with_the_coin = vault_record(&chain) - vault_before; // the 10000 and whatever else was due at block 12
    nothing_created_or_lost(&chain, "with the plain block in place");

    assert!(
        taken_by_the_node(&mut chain, better),
        "the rival with the owner's renewal was refused: it must be judged against the small coin as it was before the date"
    );
    want_coin(
        &chain,
        "after the renewing rival took the place",
        &owner.address,
        10000,
        0,
        12,
    );
    let got = vault_record(&chain) - vault_before;
    assert!(
        got == with_the_coin - 10000,
        "the vault gained {got} units with the renewing rival in place; want {}, the same without the 10000 the owner took back",
        with_the_coin - 10000
    );
    let got = chain.balance_of(&owner.address);
    assert!(
        got == 10000,
        "the owner shows {} CVN; want 0.0001",
        shown(got)
    );
    assert!(
        chain.chain.set_aside_units() == held_on_coins(&chain),
        "the program counts {} set aside and the coins hold {}",
        shown(chain.chain.set_aside_units()),
        shown(held_on_coins(&chain))
    );
    nothing_created_or_lost(&chain, "with the renewing rival in place");

    let at_rest = coin_set_fingerprint(&chain);
    assert!(!chain.store(plain.clone()), "the losing rival was stored");
    assert!(
        coin_set_fingerprint(&chain) == at_rest,
        "offering the losing rival changed the coins"
    );
}

/// One transfer pays four coins to one address: two too small to lose a
/// fifth, one that can lose one fifth and no more, and an ordinary one. They
/// share their dates. At the second, in one block, the owner spends two of
/// them with a fee, one is taken, and one has a new fifth set aside. Each has
/// its own end, the vault receives exactly what was left unclaimed, and the
/// coins recorded beside the one that was taken are still looked at one date
/// later. Then all of it is removed and put back.
///
/// Go: TestSmallCoinsOfOneTransferEachHaveTheirOwnFate
#[test]
fn small_coins_of_one_transfer_each_have_their_own_fate() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let network = chain.network().clone();
    let payer = generate_key_pair();
    let owner = generate_key_pair();
    let other = test_address("other");
    mine_next(&mut chain, &mut timestamp, &payer.address, &[]); // block 1
    let source = chain.chain.spendable_coins(&payer.address, &HashSet::new());
    assert!(
        source.len() == 1,
        "the payer holds {} coins, want one",
        source.len()
    );
    // Set aside whole; set aside whole, by one unit; a fifth and then
    // whole; an ordinary coin.
    let amounts = [10000, 12498, 15000, cvn("1")];
    let mut outputs: Vec<Output> = Vec::new();
    let mut paid = 0i64;
    for units in amounts {
        outputs.push(Output {
            recipient: owner.address.clone(),
            amount: Amount::from_units(units),
        });
        paid += units;
    }
    outputs.push(Output {
        recipient: payer.address.clone(),
        amount: Amount::from_units(source[0].amount.units() - paid),
    });
    let pay = sign_transfer(
        &network,
        &payer.private_key,
        &payer.public_key,
        &payer.address,
        vec![wallet_input(&source[0])],
        outputs,
        0,
        chain.now,
    )
    .expect("the transfer is signed");
    mine_next(
        &mut chain,
        &mut timestamp,
        &other,
        std::slice::from_ref(&pay),
    ); // block 2
    let keys: Vec<String> = (0..4).map(|i| coin_key(&pay.id, i)).collect();
    let at = |chain: &TestChain, when: &str, key: &str, amount: i64, held: i64, age: i64| {
        let coin = chain.chain.coin(key);
        assert!(
            coin.is_some_and(|coin| coin.amount.units() == amount
                && coin.held_units == held
                && coin.age == age),
            "{when}: coin {key} is {coin:?} (there: {}); want {amount} with {held} set aside, age {age}",
            coin.is_some()
        );
    };
    let gone = |chain: &TestChain, when: &str, key: &str| {
        assert!(
            chain.chain.coin(key).is_none(),
            "{when}: coin {key} is still in the coin set"
        );
    };

    mine_to(&mut chain, &mut timestamp, 7, &other);
    at(&chain, "first date", &keys[0], 0, 10000, 7);
    at(&chain, "first date", &keys[1], 0, 12498, 7);
    at(&chain, "first date", &keys[2], 12000, 3000, 7);
    at(&chain, "first date", &keys[3], cvn("0.8"), cvn("0.2"), 7);
    let got = chain.balance_of(&owner.address);
    assert!(
        got == paid,
        "after the first date the owner shows {}; want {}",
        shown(got),
        shown(paid)
    );
    nothing_created_or_lost(&chain, "after the first date");

    // Block 12, the second date of all four. The owner spends the first
    // and the third together, with a fee. The second is taken. The fourth
    // has a new fifth set aside, in the same record as the one taken.
    mine_to(&mut chain, &mut timestamp, 11, &other);
    let spend: Vec<_> = chain
        .chain
        .spendable_coins(&owner.address, &HashSet::new())
        .into_iter()
        .filter(|coin| coin.tx_id == pay.id && (coin.index == 0 || coin.index == 2))
        .collect();
    assert!(
        spend.len() == 2,
        "the wallet offers {} of the two coins to spend",
        spend.len()
    );
    let renewal = build_signed_renewal(
        &network,
        &owner.private_key,
        &owner.public_key,
        5000,
        &spend,
        chain.now,
    )
    .unwrap_or_else(|error| panic!("the renewal could not be built: {error}"));
    let at_eleven = coin_set_fingerprint(&chain);
    // Set aside at block 7 on every coin the owner does not spend at block 12.
    let leaving: i64 = every_stored_coin(&chain)
        .iter()
        .filter(|(key, coin)| coin.age == 7 && **key != keys[0] && **key != keys[2])
        .map(|(_, coin)| coin.held_units)
        .sum();
    let vault_before = vault_record(&chain);
    mine_next(
        &mut chain,
        &mut timestamp,
        &other,
        std::slice::from_ref(&renewal),
    ); // block 12
    let got = vault_record(&chain) - vault_before;
    assert!(
        got == leaving,
        "the vault received {got} units at block 12; want {leaving}: the second coin whole, the fourth's fifth, and nothing of the coins spent"
    );
    gone(&chain, "block 12", &keys[0]);
    gone(&chain, "block 12", &keys[1]);
    gone(&chain, "block 12", &keys[2]);
    at(&chain, "block 12", &keys[3], cvn("0.64"), cvn("0.16"), 12);
    let mut renewed = String::new();
    for (key, coin) in chain.chain.coins() {
        if coin.recipient == owner.address && *key != keys[3] {
            assert!(
                renewed.is_empty(),
                "the owner holds more than two coins after block 12"
            );
            renewed = key.clone();
        }
    }
    at(&chain, "block 12", &renewed, 20000, 0, 12); // 10000 and 15000, less the fee of 5000
    for (i, want) in [(false, false), (true, false), (false, false), (true, true)]
        .into_iter()
        .enumerate()
    {
        let (recorded, kept) = sweep_record_of(&chain, 12, &keys[i]);
        assert!(
            (recorded, kept) == want,
            "block 12's sweep recorded coin {i}: {recorded}, as kept: {kept}; want {} and {}",
            want.0,
            want.1
        );
    }
    let got = chain.balance_of(&owner.address);
    assert!(
        got == cvn("0.8") + 20000,
        "after block 12 the owner shows {}",
        shown(got)
    );
    nothing_created_or_lost(&chain, "after block 12");

    // Block 17: the coins recorded beside the one that was taken are
    // looked at again.
    mine_to(&mut chain, &mut timestamp, 17, &other);
    at(&chain, "block 17", &keys[3], cvn("0.512"), cvn("0.128"), 17);
    at(&chain, "block 17", &renewed, 16000, 4000, 17);
    nothing_created_or_lost(&chain, "after block 17");

    let (at_seventeen, tip) = (coin_set_fingerprint(&chain), chain.tip());
    let removed = chain.roll_back_to(11);
    assert!(
        coin_set_fingerprint(&chain) == at_eleven,
        "removing the blocks above block 11 did not give back the coins of block 11"
    );
    at(&chain, "block 11", &keys[0], 0, 10000, 7);
    at(&chain, "block 11", &keys[1], 0, 12498, 7);
    at(&chain, "block 11", &keys[2], 12000, 3000, 7);
    at(&chain, "block 11", &keys[3], cvn("0.8"), cvn("0.2"), 7);
    nothing_created_or_lost(&chain, "with the blocks removed");
    chain.restore(11, &removed);
    assert!(
        chain.tip().hash == tip.hash && coin_set_fingerprint(&chain) == at_seventeen,
        "putting the blocks back did not give back the same chain and coins"
    );
}

/// On figures where the smallest coin allowed is under the sweep's divisor, a
/// coin's fifth can round down to nothing. No network has such figures. If
/// one ever did, such a coin must still be one the sweep can do something
/// with: it is set aside whole, like any other coin that cannot lose a fifth,
/// and is never a valid coin that stops every node at its date.
///
/// Go: TestACoinWhoseFifthRoundsDownToNothingIsSetAsideWhole
#[test]
fn a_coin_whose_fifth_rounds_down_to_nothing_is_set_aside_whole() {
    // The Go test starts the sweep chain and then lowers the smallest coin
    // to 1 unit. The figures are given here when the chain is made.
    let (chain, _) = start_sweep_chain_with(|economics| economics.min_output_units = 1);
    let network = chain.network();
    for units in [1, 2, 3, 4] {
        let (swept, kept) = network.sweep_amounts(units);
        assert!(
            swept == units && kept == 0,
            "a coin of {units} units: {swept} set aside and {kept} left; want all of it set aside"
        );
    }
    for (units, want) in [(5, (1, 4)), (9, (1, 8)), (10, (2, 8))] {
        let (swept, kept) = network.sweep_amounts(units);
        assert!(
            swept == want.0 && kept == want.1,
            "a coin of {units} units: {swept} set aside and {kept} left; want {} and {}",
            want.0,
            want.1
        );
    }
}
