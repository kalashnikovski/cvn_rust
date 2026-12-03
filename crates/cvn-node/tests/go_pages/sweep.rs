//! From `sweep_test.go`: `TestUnmovedCoinsAreSwept` and
//! `TestSweepIsUndoneWithItsBlock`, in full, on a node. They ask the program's
//! running figure of what is set aside on coins (`SetAsideTotalUnits`), which
//! a node keeps beside its chain (`keeper.balances`) and the Go helper
//! `balanceOf` counts afresh. Both are also in
//! `cvn-core\tests\go_sweep\sweep.rs`, on a chain alone, with the chain's own
//! count in place of the running figure. The other tests of the file (the
//! amounts, moving a coin, an unclaimed reward, the wallet's warning, the
//! devnet shortcuts) do not ask the running balances.
//!
//! Every block is placed on the node as a block is (`Keeper::place_on_tip`),
//! which is what `SaveBlockToStorageInternal` does in the Go helper, so that
//! the running figure is the one the program keeps after each block and not
//! one counted for the test.

use crate::common::{cvn, test_address};
use crate::helpers::{
    balance_of, everything_issued_is_accounted_for, list_spendable, mine_next, put_back,
    set_aside_total, take_off, vault_balance,
};
use crate::waiting_helpers::{start_sweep_node, want_coin};
use cvn_core::amount::format_units;

/// Go: TestUnmovedCoinsAreSwept
#[test]
fn unmoved_coins_are_swept() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let idle = test_address("idle");
    let other = test_address("other");
    let third = test_address("third");
    mine_next(&mut mined, &mut timestamp, &idle, &[]); // block 1: the coin we watch
    for _height in 2..=5 {
        mine_next(&mut mined, &mut timestamp, &other, &[]);
    }
    assert!(
        balance_of(&mined, &idle) == cvn("50") && vault_balance(&mined) == 0,
        "one block before the sweep: balance {}, vault {}; want 50 and 0",
        format_units(balance_of(&mined, &idle)),
        format_units(vault_balance(&mined))
    );

    // Block 6 is five blocks after block 1: a fifth of the coin is set aside
    // on the coin. It is still its owner's, so the address still shows 50,
    // and nothing reaches the vault yet.
    mine_next(&mut mined, &mut timestamp, &other, &[]);
    want_coin(
        &mined,
        "after the first sweep",
        &idle,
        cvn("40"),
        cvn("10"),
        6,
    );
    assert!(
        balance_of(&mined, &idle) == cvn("50") && vault_balance(&mined) == 0,
        "after the first sweep: balance {}, vault {}; want 50 (40 and 10 set aside) and nothing in the vault",
        format_units(balance_of(&mined, &idle)),
        format_units(vault_balance(&mined))
    );
    let coins = list_spendable(&mut mined, &idle);
    assert!(
        coins.len() == 1
            && coins[0].sweep_at == 11
            && coins[0].amount.units() == cvn("50")
            && coins[0].held_units == cvn("10"),
        "the swept coin should be offered at 50 CVN, 10 of it set aside, and next be due at block 11: {coins:?}"
    );
    everything_issued_is_accounted_for(&mined, "after the first sweep", &[&idle, &other]);

    // Blocks 7-10 sweep the four coins CVN_other mined in blocks 2-5: a
    // fifth of each is set aside, and the vault still holds nothing.
    for _height in 7..=10 {
        mine_next(&mut mined, &mut timestamp, &third, &[]);
    }
    assert!(
        vault_balance(&mined) == 0 && set_aside_total(&mined) == cvn("50"),
        "after five coins were swept once the vault holds {} and {} is set aside on coins; want nothing and 50",
        format_units(vault_balance(&mined)),
        format_units(set_aside_total(&mined))
    );

    // Block 11: the first coin, untouched for another five blocks, is swept
    // again. The 10 set aside at block 6 goes to the vault, and a fifth of
    // the 40 it had left is set aside in its turn.
    mine_next(&mut mined, &mut timestamp, &third, &[]);
    want_coin(
        &mined,
        "after the second sweep",
        &idle,
        cvn("32"),
        cvn("8"),
        11,
    );
    assert!(
        balance_of(&mined, &idle) == cvn("40") && vault_balance(&mined) == cvn("10"),
        "after the second sweep the idle address shows {} and the vault holds {}; want 40 (32 and 8 set aside) and 10",
        format_units(balance_of(&mined, &idle)),
        format_units(vault_balance(&mined))
    );
    everything_issued_is_accounted_for(&mined, "after the second sweep", &[&idle, &other, &third]);
}

/// Go: TestSweepIsUndoneWithItsBlock
#[test]
fn sweep_is_undone_with_its_block() {
    let (mut mined, mut timestamp) = start_sweep_node();
    let keeper = mined.node.keeper.clone();
    let idle = test_address("idle");
    let other = test_address("other");
    mine_next(&mut mined, &mut timestamp, &idle, &[]);
    for _height in 2..=5 {
        mine_next(&mut mined, &mut timestamp, &other, &[]);
    }
    let sweep_block = mine_next(&mut mined, &mut timestamp, &other, &[]); // block 6 sweeps the idle coin
    mine_next(&mut mined, &mut timestamp, &other, &[]); // block 7 sweeps the coin from block 2
    let (tip, vault_at_tip) = (mined.tip(), vault_balance(&mined));
    want_coin(&mined, "set-up", &idle, cvn("40"), cvn("10"), 6);
    assert!(
        vault_at_tip == 0 && set_aside_total(&mined) == cvn("20"),
        "set-up: vault {}, set aside on coins {}; want nothing and 20",
        format_units(vault_at_tip),
        format_units(set_aside_total(&mined))
    );

    // A competing block at the same height must see coins as they were
    // before the tip's sweep.
    let swept = keeper
        .with_chain(|chain| chain.sweep_records(tip.height))
        .expect("block 7's sweep records");
    assert!(
        swept.len() == 1,
        "block 7 swept {} coins, want 1",
        swept.len()
    );
    let record = keeper
        .with_chain(|chain| chain.coin_before_newest(&swept[0].key))
        .expect("the coins as they stood before block 7");
    assert!(
        record.as_ref().is_some_and(|record| {
            record.amount.units() == cvn("50") && record.held_units == 0 && record.age == 2
        }),
        "with block 7 undone its swept coin should read 50 with nothing set aside, age 2; got {}",
        record.as_ref().map_or_else(
            || "no coin".to_string(),
            |record| format!(
                "{} with {} units set aside, age {}",
                format_units(record.amount.units()),
                record.held_units,
                record.age
            )
        )
    );

    // Take both sweep blocks off: coins and vault return to before any sweep.
    let removed = take_off(&mined, sweep_block.height - 1);
    want_coin(
        &mined,
        "after removing the sweep blocks",
        &idle,
        cvn("50"),
        0,
        1,
    );
    assert!(
        balance_of(&mined, &idle) == cvn("50")
            && vault_balance(&mined) == 0
            && set_aside_total(&mined) == 0,
        "after removing the sweep blocks: idle {}, vault {}, set aside {}; want 50, 0 and 0",
        format_units(balance_of(&mined, &idle)),
        format_units(vault_balance(&mined)),
        format_units(set_aside_total(&mined))
    );
    let coins = list_spendable(&mut mined, &idle);
    assert!(
        coins.len() == 1 && coins[0].sweep_at == 6 && coins[0].held_units == 0,
        "the restored coin should be due at block 6 again, with nothing set aside: {coins:?}"
    );
    everything_issued_is_accounted_for(&mined, "after the rollback", &[&idle, &other]);

    // Put them back: the sweeps happen again, identically.
    put_back(&mined, &removed);
    want_coin(&mined, "after restoring", &idle, cvn("40"), cvn("10"), 6);
    assert!(
        mined.tip().hash == tip.hash
            && vault_balance(&mined) == vault_at_tip
            && set_aside_total(&mined) == cvn("20"),
        "after restoring: vault {}, set aside {}; want {} and 20",
        format_units(vault_balance(&mined)),
        format_units(set_aside_total(&mined)),
        format_units(vault_at_tip)
    );
    everything_issued_is_accounted_for(&mined, "after restoring", &[&idle, &other]);
}
