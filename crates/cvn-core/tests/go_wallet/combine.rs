//! From `combine_test.go`: which coins are combined, and what is refused.
//! (`TestCombineOnAChain` is in `cvn-node\tests\go_waiting\combine.rs`.)

use std::collections::HashSet;

use cvn_core::amount::Amount;
use cvn_core::choosing::{COMBINE_MAX_TRANSFERS, plan_combine};
use cvn_core::economics::TX_MAX_INPUTS;
use cvn_core::wallet::{SpendableCoin, build_signed_combine};

use crate::common::{NOW, generate_key_pair, network};

fn test_coins(count: usize) -> Vec<SpendableCoin> {
    (0..count)
        .map(|i| {
            // Amounts fall as i rises, the order a node lists them in.
            SpendableCoin {
                tx_id: format!("TX_{i:05}"),
                index: 0,
                amount: Amount::from_units((count - i) as i64 * 1_000_000),
                ..SpendableCoin::default()
            }
        })
        .collect()
}

/// Go: TestPlanCombine
#[test]
fn plan_combine_sorts_coins_into_groups() {
    let _network = network("devnet");
    for count in [0, 1] {
        let groups = plan_combine(&test_coins(count));
        assert!(
            groups.is_empty(),
            "{count} coin(s) gave {} groups; there is nothing to combine",
            groups.len()
        );
    }
    let sizes =
        |groups: &[Vec<SpendableCoin>]| -> Vec<usize> { groups.iter().map(Vec::len).collect() };
    let cases: [(usize, Vec<usize>); 5] = [
        (2, vec![2]),
        (TX_MAX_INPUTS, vec![TX_MAX_INPUTS]),
        (TX_MAX_INPUTS + 1, vec![TX_MAX_INPUTS]), // the coin left over is not sent to itself for nothing
        (
            2 * TX_MAX_INPUTS + 50,
            vec![TX_MAX_INPUTS, TX_MAX_INPUTS, 50],
        ),
        (
            COMBINE_MAX_TRANSFERS * TX_MAX_INPUTS + 500,
            vec![TX_MAX_INPUTS; COMBINE_MAX_TRANSFERS],
        ),
    ];
    for (count, want) in cases {
        let got = sizes(&plan_combine(&test_coins(count)));
        assert!(
            got == want,
            "{count} coins were grouped as {got:?}, want {want:?}"
        );
    }

    // The smallest coins are combined first, and no coin is used twice.
    let groups = plan_combine(&test_coins(2 * TX_MAX_INPUTS + 50));
    let mut seen = HashSet::new();
    let mut previous = 0i64;
    for group in &groups {
        for coin in group {
            assert!(
                seen.insert(coin.tx_id.clone()),
                "coin {} is in two groups",
                coin.tx_id
            );
            assert!(
                coin.amount.units() >= previous,
                "coins are not taken smallest first"
            );
            previous = coin.amount.units();
        }
    }
}

/// Go: TestCombineRefusals
#[test]
fn combine_refusals() {
    let network = network("devnet");
    let key = generate_key_pair();
    let combine = |fee: i64, coins: &[SpendableCoin]| {
        build_signed_combine(&network, &key.private_key, &key.public_key, fee, coins, NOW)
    };
    assert!(
        combine(0, &test_coins(1)).is_err(),
        "a single coin was combined"
    );
    assert!(
        combine(0, &test_coins(TX_MAX_INPUTS + 1)).is_err(),
        "more coins than one transfer allows were combined"
    );
    assert!(
        combine(-1, &test_coins(2)).is_err(),
        "a negative fee was accepted"
    );
    // Two coins of 1 and 2 units cannot pay a fee and still leave a coin.
    let tiny = [
        SpendableCoin {
            tx_id: "A".to_string(),
            amount: Amount::from_units(1),
            ..SpendableCoin::default()
        },
        SpendableCoin {
            tx_id: "B".to_string(),
            amount: Amount::from_units(2),
            ..SpendableCoin::default()
        },
    ];
    assert!(
        combine(3, &tiny).is_err(),
        "a fee that swallows every coin was accepted"
    );
}
