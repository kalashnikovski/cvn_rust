//! From `renew_test.go`: how far off a date is said to be, which coins are
//! renewed, and what a renewal refuses. (Nothing of `renew_record_test.go`.)

use std::collections::HashSet;

use cvn_core::amount::{Amount, format_units};
use cvn_core::choosing::{
    COMBINE_MAX_TRANSFERS, RENEW_HORIZON_BLOCKS, describe_blocks_away, plan_renewal,
};
use cvn_core::economics::TX_MAX_INPUTS;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::{SpendableCoin, build_signed_combine, build_signed_renewal};

use crate::common::{NOW, cvn, generate_key_pair, network, test_address};
use crate::helpers::{
    everything_issued_is_accounted_for, mine_next, start_sweep_chain, the_coin_of,
};

/// Go: TestDescribeBlocksAway
#[test]
fn describe_blocks_away_says_how_far_off_a_date_is() {
    let cases: [(i64, &str); 9] = [
        (0, "now"),
        (-5, "now"),
        (40, "about 30 minutes"),
        (800, "about 10 hours"),
        (1920, "about 24 hours"),
        (19200, "about 10 days"),
        (172800, "about 3 months"),
        (700800, "about 12 months"),
        (4905600, "about 7 years"),
    ];
    for (blocks, want) in cases {
        let got = describe_blocks_away(blocks);
        assert!(got == want, "{blocks} blocks: {got:?}, want {want:?}");
    }
}

// Renewing picks the coins whose seven-year date is within the horizon,
// soonest first; a single coin is enough; coins with no date are left out.
/// Go: TestPlanRenewal
#[test]
fn plan_renewal_picks_the_coins_near_their_date() {
    let coin = |id: &str, sweep_at: i64| SpendableCoin {
        tx_id: id.to_string(),
        index: 0,
        amount: Amount::from_units(cvn("50")),
        sweep_at,
        ..SpendableCoin::default()
    };
    const TIP: i64 = 1_000_000;
    let coins = vec![
        coin("far", TIP + RENEW_HORIZON_BLOCKS + 1),
        coin("soon", TIP + 500),
        coin("edge", TIP + RENEW_HORIZON_BLOCKS),
        coin("overdue-this-block", TIP),
        coin("no-date", 0),
        SpendableCoin {
            tx_id: "unusable".to_string(),
            index: 0,
            sweep_at: TIP + 10, // an amount of nothing
            ..SpendableCoin::default()
        },
    ];
    let groups = plan_renewal(&coins, TIP, RENEW_HORIZON_BLOCKS);
    assert!(groups.len() == 1, "got {} groups, want 1", groups.len());
    let order: Vec<&str> = groups[0].iter().map(|c| c.tx_id.as_str()).collect();
    assert!(
        order.join(" ") == "overdue-this-block soon edge",
        "coins chosen, soonest first: {:?}",
        order.join(" ")
    );

    // Asked for everything, the far coin is included; the dateless one never is.
    let all = plan_renewal(&coins, TIP, 0);
    assert!(
        all.len() == 1 && all[0].len() == 4 && all[0][3].tx_id == "far",
        "renewing everything chose {all:?}"
    );

    // One coin alone is renewed (combining would refuse it).
    let single = plan_renewal(&[coin("only", TIP + 1)], TIP, RENEW_HORIZON_BLOCKS);
    assert!(
        single.len() == 1 && single[0].len() == 1,
        "a single coin near its date was not chosen: {single:?}"
    );
    // Nothing near its date: nothing to do.
    let none = plan_renewal(
        &[coin("far", TIP + RENEW_HORIZON_BLOCKS * 3)],
        TIP,
        RENEW_HORIZON_BLOCKS,
    );
    assert!(
        none.is_empty(),
        "a coin years from its date was chosen: {none:?}"
    );

    // Many coins: groups of the most one transfer can spend, and no more
    // transfers than one action sends.
    let many: Vec<SpendableCoin> = (0..TX_MAX_INPUTS * COMBINE_MAX_TRANSFERS + 50)
        .map(|i| coin(&format!("c{i:05}"), TIP + i as i64))
        .collect();
    let groups = plan_renewal(&many, TIP, RENEW_HORIZON_BLOCKS);
    assert!(
        groups.len() == COMBINE_MAX_TRANSFERS
            && groups[0].len() == TX_MAX_INPUTS
            && groups[0][0].tx_id == "c00000",
        "{} groups, first of {} coins starting with {}",
        groups.len(),
        groups[0].len(),
        groups[0][0].tx_id
    );
}

// On a chain: a coin renewed before its date is not swept at that date, the
// balance is unchanged, and the new coin has a new count.
/// Go: TestRenewingACoinSavesItFromTheSweep
#[test]
fn renewing_a_coin_saves_it_from_the_sweep() {
    let (mut chain, mut timestamp) = start_sweep_chain(); // a coin is swept five blocks after it is made
    let network = chain.network().clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    let other = test_address("other");
    mine_next(&mut chain, &mut timestamp, &owner, &[]); // block 1: the coin, due at the end of block 6
    mine_next(&mut chain, &mut timestamp, &other, &[]);
    mine_next(&mut chain, &mut timestamp, &other, &[]);

    let coins = chain.chain.spendable_coins(&owner, &HashSet::new());
    assert!(
        coins.len() == 1 && coins[0].sweep_at == 6,
        "set-up: {coins:?}"
    );
    let groups = plan_renewal(&coins, chain.tip().height, RENEW_HORIZON_BLOCKS);
    assert!(
        groups.len() == 1 && groups[0].len() == 1,
        "the coin near its date was not chosen for renewal: {groups:?}"
    );
    let renewal = build_signed_renewal(
        &network,
        &key.private_key,
        &key.public_key,
        0,
        &groups[0],
        chain.now,
    )
    .unwrap_or_else(|error| panic!("building the renewal: {error}"));
    assert!(
        renewal.inputs.len() == 1
            && renewal.outputs.len() == 1
            && renewal.outputs[0].recipient == owner
            && renewal.outputs[0].amount.units() == cvn("50"),
        "a renewal must send the whole coin back to its owner: {renewal:?}"
    );
    mine_next(
        &mut chain,
        &mut timestamp,
        &other,
        std::slice::from_ref(&renewal),
    ); // block 4
    mine_next(&mut chain, &mut timestamp, &other, &[]);
    mine_next(&mut chain, &mut timestamp, &other, &[]); // block 6: the first coin's date
    mine_next(&mut chain, &mut timestamp, &other, &[]);

    assert!(
        chain.balance_of(&owner) == cvn("50"),
        "after renewing, the owner has {}, want the whole 50",
        format_units(chain.balance_of(&owner))
    );
    let after = chain.chain.spendable_coins(&owner, &HashSet::new());
    assert!(
        after.len() == 1 && after[0].sweep_at == 9,
        "the renewed coin should be due at the end of block 9: {after:?}"
    );
    everything_issued_is_accounted_for(&chain, "after renewing", &[&owner, &other]);

    // The renewed coin has nothing set aside. A coin of the same age that
    // was not renewed (the one "other" mined in block 2, swept at block 7)
    // has had a fifth set aside.
    let (_, renewed) = the_coin_of(&chain, &owner);
    assert!(
        renewed.held_units == 0 && renewed.amount.units() == cvn("50"),
        "the renewed coin holds {} with {} set aside; want 50 and nothing",
        format_units(renewed.amount.units()),
        format_units(renewed.held_units)
    );
    let block_two = chain.chain.block_at(2).expect("block 2");
    let not_renewed = chain
        .chain
        .coin(&coin_key(&block_two.transactions[0].id, 0))
        .expect("the coin of block 2");
    assert!(
        not_renewed.amount.units() == cvn("40") && not_renewed.held_units == cvn("10"),
        "the coin that was not renewed holds {} with {} set aside; want 40 with 10 set aside, or this test no longer shows the difference",
        format_units(not_renewed.amount.units()),
        format_units(not_renewed.held_units)
    );
}

// Renewing refuses what cannot work, and says why.
/// Go: TestRenewalRefusals
#[test]
fn renewal_refusals() {
    let network = network("devnet");
    let key = generate_key_pair();
    let coin = SpendableCoin {
        tx_id: "TX_A".to_string(),
        index: 0,
        amount: Amount::from_units(cvn("1")),
        sweep_at: 100,
        ..SpendableCoin::default()
    };
    let renew = |fee: i64, coins: &[SpendableCoin]| {
        build_signed_renewal(&network, &key.private_key, &key.public_key, fee, coins, NOW)
    };
    assert!(renew(0, &[]).is_err(), "a renewal of no coins was built");
    assert!(
        renew(-1, std::slice::from_ref(&coin)).is_err(),
        "a negative fee was accepted"
    );
    assert!(
        renew(cvn("1"), std::slice::from_ref(&coin)).is_err(),
        "a fee that swallows the whole coin was accepted"
    );
    // Combining still needs two coins; renewing does not.
    assert!(
        build_signed_combine(
            &network,
            &key.private_key,
            &key.public_key,
            0,
            std::slice::from_ref(&coin),
            NOW
        )
        .is_err(),
        "combining accepted a single coin"
    );
    if let Err(error) = renew(0, std::slice::from_ref(&coin)) {
        panic!("a single coin could not be renewed: {error}");
    }
}
