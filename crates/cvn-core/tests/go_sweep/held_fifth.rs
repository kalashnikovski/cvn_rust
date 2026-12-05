//! The Go program's tests of a swept fifth that stays on the coin,
//! translated (held_fifth_test.go).
//!
//! A SWEPT FIFTH IS KEPT ON THE COIN FOR ITS OWNER
//!
//! At a coin's seven-year date a fifth of its amount is set aside on the coin
//! itself. It is still the owner's: spending the coin, to anyone or to their
//! own address, spends the amount and the fifth together. Only at the coin's
//! next date, seven years on, does a fifth that nobody took back go to the
//! vault, and a new fifth is then set aside.
//!
//! These tests run on a chain where a coin's date is five blocks after it was
//! made or last swept, and read coins as the chain holds them.
//!
//! Not here, because they make a backup of the chain and check it, which this
//! crate cannot do: `TestABackupCountsWhatIsSetAside`,
//! `TestABackupWithImpossibleFiguresSetAsideFailsItsCheck` and
//! `TestAChainFileWhoseVaultWasAlteredAtAnEarlierBlockFailsItsCheck`. They are
//! in `cvn-store\tests\go_storage\sweeps_in_a_backup.rs`.

use std::collections::HashSet;

use cvn_core::amount::Amount;
use cvn_core::block::sibling_wins;
use cvn_core::transfer::{Coin, TransferError, check_transfer_against_coins, coin_key};
use cvn_core::wallet::{
    build_signed_renewal, build_signed_transfer, sign_transfer, spendable_coins_to_json,
};
use cvn_core::wire::{Block, Input, Output, Transaction};

use crate::coins_conserved::{coin_count, coin_set_fingerprint, issued_up_to, shown};
use crate::common::{TestChain, TestKey, cvn, generate_key_pair, test_address};
use crate::reward_outputs::mine_test_block_paying;
use crate::sweep::{mine_next, start_sweep_chain};

/// The one coin an address holds, with its key. Fails the test if the address
/// holds none or several (Go: `theCoinOf`).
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

/// Fails the test unless the address's one coin has this amount, this much
/// set aside and this age (Go: `wantCoin`).
pub fn want_coin(chain: &TestChain, when: &str, address: &str, amount: i64, held: i64, age: i64) {
    let (_, coin) = the_coin_of(chain, address);
    assert!(
        coin.amount.units() == amount && coin.held_units == held && coin.age == age,
        "{when}: the coin holds {} with {} set aside, age {}; want {} with {} set aside, age {}",
        shown(coin.amount.units()),
        shown(coin.held_units),
        coin.age,
        shown(amount),
        shown(held),
        age
    );
}

/// The vault's balance after the newest block, read from the chain's record
/// of it (Go: `vaultRecord`).
pub fn vault_record(chain: &TestChain) -> i64 {
    let tip = chain.chain.height();
    chain
        .chain
        .vault_units_after(tip)
        .unwrap_or_else(|| panic!("the vault's record for block #{tip} could not be read"))
}

/// Checks that every coin, with what is set aside on it, and the vault
/// together are exactly what has been issued (Go: `nothingCreatedOrLost`).
pub fn nothing_created_or_lost(chain: &TestChain, when: &str) {
    let height = chain.chain.height();
    let (coins, vault, issued) = (
        coin_count(chain),
        vault_record(chain),
        issued_up_to(chain, height),
    );
    assert!(
        coins + vault == issued,
        "{when} (block {height}): coins {} and vault {} make {}, but {} has been issued",
        shown(coins),
        shown(vault),
        shown(coins + vault),
        shown(issued)
    );
}

/// Mines empty blocks, paid to `miner`, until the chain is at `height` (Go:
/// `mineTo`).
pub fn mine_to(chain: &mut TestChain, timestamp: &mut i64, height: i64, miner: &str) {
    while chain.chain.height() < height {
        mine_next(chain, timestamp, miner, &[]);
    }
}

/// What the rules say of a transfer against the coins as they are now: Ok if
/// it may be mined, and the reason if not (Go: `verdictOnTransfer`).
pub fn verdict_on_transfer(chain: &TestChain, tx: &Transaction) -> Result<(), TransferError> {
    let lookup = |key: &str| chain.chain.coin(key).cloned();
    check_transfer_against_coins(chain.network(), tx, &lookup, &HashSet::new()).map(|_| ())
}

/// Builds a transfer that spends the owner's one coin, stating it to hold
/// `stated` units, and pays all of that back to the owner (Go: `spendStating`).
pub fn spend_stating(chain: &TestChain, owner: &TestKey, stated: i64) -> Transaction {
    let (key, _) = the_coin_of(chain, &owner.address);
    let (source, _) = key
        .rsplit_once('_')
        .expect("a coin's name ends in its place");
    sign_transfer(
        chain.network(),
        &owner.private_key,
        &owner.public_key,
        &owner.address,
        vec![Input {
            source_tx_id: source.to_string(),
            index: 0,
            signature: String::new(),
            amount_units: stated,
        }],
        vec![Output {
            recipient: owner.address.clone(),
            amount: Amount::from_units(stated),
        }],
        0,
        chain.now,
    )
    .expect("the transfer is signed")
}

/// The sum of every fifth set aside, read from the coins (Go: `heldOnCoins`).
pub fn held_on_coins(chain: &TestChain) -> i64 {
    chain.chain.coins().map(|(_, coin)| coin.held_units).sum()
}

/// Offers a block the way one from a neighbour is offered: checked first, then
/// stored (Go: `takenByTheNode`).
pub fn taken_by_the_node(chain: &mut TestChain, block: &Block) -> bool {
    chain.validates(block) && chain.store(block.clone())
}

/// A block mined for a contested place, and whether it holds the owner's
/// renewal.
pub struct Candidate {
    pub block: Block,
    pub renewing: bool,
}

/// Twenty blocks without the renewal and twenty with it, all for the same
/// place and mined before any is stored, put in the order the rule for rivals
/// gives. The Go tests write this out in each of the two tests that need it.
pub fn forty_rival_blocks(
    chain: &mut TestChain,
    timestamp: i64,
    renewal: &Transaction,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for i in 0..20 {
        let plain = chain.mine_test_block(
            timestamp,
            &test_address(&format!("plain miner {i}")),
            &[],
            0,
        );
        candidates.push(Candidate {
            block: plain,
            renewing: false,
        });
        let renewing = chain.mine_test_block(
            timestamp,
            &test_address(&format!("renewing miner {i}")),
            std::slice::from_ref(renewal),
            0,
        );
        candidates.push(Candidate {
            block: renewing,
            renewing: true,
        });
    }
    candidates.sort_by(|a, b| {
        if sibling_wins(&a.block, &b.block) {
            std::cmp::Ordering::Less
        } else if sibling_wins(&b.block, &a.block) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    candidates
}

/// Go: TestASweptFifthStaysOnTheCoin
#[test]
fn a_swept_fifth_stays_on_the_coin() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let idle = test_address("idle");
    mine_next(&mut chain, &mut timestamp, &idle, &[]); // block 1: the coin, whose date is the end of block 6
    mine_to(&mut chain, &mut timestamp, 5, &test_address("other"));
    want_coin(&chain, "one block before its date", &idle, cvn("50"), 0, 1);

    mine_next(&mut chain, &mut timestamp, &test_address("third"), &[]); // block 6
    want_coin(&chain, "after its date", &idle, cvn("40"), cvn("10"), 6);
    let got = vault_record(&chain);
    assert!(
        got == 0,
        "the vault holds {} after the coin's first date; the fifth is set aside on the coin, and the vault gets nothing yet",
        shown(got)
    );
    // It is still its owner's: the address shows 50, and the wallet is
    // offered the coin at 50, with its next date.
    let got = chain.balance_of(&idle);
    assert!(
        got == cvn("50"),
        "the address shows {} CVN, want 50: what is set aside is still its owner's",
        shown(got)
    );
    let coins = chain.chain.spendable_coins(&idle, &HashSet::new());
    assert!(
        coins.len() == 1 && coins[0].amount.units() == cvn("50") && coins[0].sweep_at == 11,
        "the wallet is offered {coins:?}; want one coin of 50 CVN whose next date is block 11"
    );
    nothing_created_or_lost(&chain, "after the first date");
}

/// Go: TestAnInputMustStateAmountAndFifthTogether
#[test]
fn an_input_must_state_amount_and_fifth_together() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let owner = generate_key_pair();
    mine_next(&mut chain, &mut timestamp, &owner.address, &[]);
    mine_to(&mut chain, &mut timestamp, 6, &test_address("other")); // the coin is now 40 with 10 set aside

    assert!(
        verdict_on_transfer(&chain, &spend_stating(&chain, &owner, cvn("40"))).is_err(),
        "a transfer that stated the coin's amount without the fifth set aside was accepted; its owner would have signed the fifth away"
    );
    assert!(
        verdict_on_transfer(&chain, &spend_stating(&chain, &owner, cvn("50") + 1)).is_err(),
        "a transfer that stated one unit more than the amount and the fifth was accepted"
    );
    assert!(
        verdict_on_transfer(&chain, &spend_stating(&chain, &owner, cvn("50") - 1)).is_err(),
        "a transfer that stated one unit less than the amount and the fifth was accepted"
    );
    let whole = spend_stating(&chain, &owner, cvn("50"));
    if let Err(verdict) = verdict_on_transfer(&chain, &whole) {
        panic!("a transfer that stated the amount and the fifth together was refused: {verdict}");
    }
    // And in a block: the understated one is refused there too, the whole
    // one is mined.
    timestamp += 45;
    let tip = chain.tip();
    let miner = test_address("miner");
    let understated = spend_stating(&chain, &owner, cvn("40"));
    let bad = mine_test_block_paying(
        &chain,
        timestamp,
        &miner,
        vec![Output {
            recipient: miner.clone(),
            amount: Amount::from_units(cvn("50")),
        }],
        &[understated],
    );
    assert!(
        !chain.validates(&bad),
        "a block holding the understated transfer passed the check"
    );
    assert!(
        !chain.store(bad) && chain.tip().hash == tip.hash,
        "a block holding the understated transfer was stored"
    );
    chain.extend_test_chain(timestamp, &miner, &[whole]);
    want_coin(
        &chain,
        "after spending it whole",
        &owner.address,
        cvn("50"),
        0,
        7,
    );
}

/// Go: TestTheFifthGoesToTheVaultAtTheNextDate
#[test]
fn the_fifth_goes_to_the_vault_at_the_next_date() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let idle = test_address("idle");
    mine_next(&mut chain, &mut timestamp, &idle, &[]); // block 1
    // Every other block is mined to an address whose coins have their own
    // second dates from block 12 on, so until then the vault can hold only
    // what came from the idle coin.
    let idle_too = test_address("idle too");
    mine_to(&mut chain, &mut timestamp, 10, &idle_too);
    want_coin(&chain, "between its dates", &idle, cvn("40"), cvn("10"), 6);
    let got = vault_record(&chain);
    assert!(
        got == 0,
        "the vault holds {} before the coin's second date; want nothing",
        shown(got)
    );
    nothing_created_or_lost(&chain, "before the second date");

    mine_next(&mut chain, &mut timestamp, &idle_too, &[]); // block 11: the second date
    want_coin(
        &chain,
        "after its second date",
        &idle,
        cvn("32"),
        cvn("8"),
        11,
    );
    // The 10 set aside at block 6 is now the vault's. The fifths of the
    // coins of blocks 2 to 5 were set aside at blocks 7 to 10 and are still
    // on their coins.
    let got = vault_record(&chain);
    assert!(
        got == cvn("10"),
        "after the second date the vault holds {}; want exactly the 10 that had been set aside at the first",
        shown(got)
    );
    nothing_created_or_lost(&chain, "after the second date");

    mine_to(&mut chain, &mut timestamp, 16, &idle_too); // block 16: the third date
    want_coin(
        &chain,
        "after its third date",
        &idle,
        cvn("25.6"),
        cvn("6.4"),
        16,
    );
    nothing_created_or_lost(&chain, "after the third date");
}

/// The wallet is told how much of a coin is set aside, and until when.
///
/// Go: TestTheWalletIsToldWhatIsSetAside
#[test]
fn the_wallet_is_told_what_is_set_aside() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let idle = test_address("idle");
    mine_next(&mut chain, &mut timestamp, &idle, &[]);
    mine_to(&mut chain, &mut timestamp, 6, &test_address("other"));
    let raw = spendable_coins_to_json(&chain.chain.spendable_coins(&idle, &HashSet::new()));
    for part in [
        "\"amount\":5000000000",
        "\"held_units\":1000000000",
        "\"sweep_at\":11",
    ] {
        assert!(
            raw.contains(part),
            "a wallet asking for the coin is not told {part}: {raw}"
        );
    }
    // A coin nothing has been set aside on is written as it always was.
    let raw = spendable_coins_to_json(
        &chain
            .chain
            .spendable_coins(&test_address("other"), &HashSet::new()),
    );
    assert!(
        !raw.contains("held_units"),
        "coins with nothing set aside are listed with the field all the same: {raw}"
    );
}

/// Removing a block that spent a coin with a fifth set aside puts the coin
/// back as it was, fifth and all, and the transfer that spent it goes back to
/// waiting and is still good. The transfer here pays a fee and spends an
/// ordinary coin beside the swept one.
///
/// Rust has no waiting transfers yet, so two checks of the Go test are left
/// out, each with a comment where it stood: that the payment of the removed
/// block goes back to waiting, and that it is no longer waiting once the block
/// is put back. The check that the payment is still good against the coins
/// stays. The Go test also waits for the payment to come back (a loop with a
/// deadline); a Rust chain does nothing in the background, so there is nothing
/// to wait for.
///
/// Go: TestRemovingABlockThatSpentTheCoinPutsItsFifthBack
#[test]
fn removing_a_block_that_spent_the_coin_puts_its_fifth_back() {
    let (mut chain, mut timestamp) = start_sweep_chain();
    let network = chain.network().clone();
    let owner = generate_key_pair();
    let first = mine_next(&mut chain, &mut timestamp, &owner.address, &[]); // block 1: the coin that will be swept
    mine_to(&mut chain, &mut timestamp, 6, &test_address("idle too")); // its first date
    let second = mine_next(&mut chain, &mut timestamp, &owner.address, &[]); // block 7: a second coin, with nothing set aside
    let swept_key = coin_key(&first.transactions[0].id, 0);
    let plain_key = coin_key(&second.transactions[0].id, 0);
    let swept = chain.chain.coin(&swept_key).cloned();
    let plain = chain.chain.coin(&plain_key).cloned();
    assert!(
        swept
            .as_ref()
            .is_some_and(|coin| coin.amount.units() == cvn("40") && coin.held_units == cvn("10"))
            && plain
                .as_ref()
                .is_some_and(|coin| coin.amount.units() == cvn("50") && coin.held_units == 0),
        "set-up: the owner's coins are {swept:?} and {plain:?}; want 40 with 10 set aside, and 50"
    );
    let got = chain.balance_of(&owner.address);
    assert!(
        got == cvn("100"),
        "set-up: the owner's address shows {} CVN, want 100",
        shown(got)
    );

    // 80 CVN to a shop with a fee of 1: it takes both coins, each stated at
    // what it is worth to spend.
    let pay = build_signed_transfer(
        &network,
        &owner.private_key,
        &owner.public_key,
        &test_address("shop"),
        cvn("80"),
        cvn("1"),
        &chain.chain.spendable_coins(&owner.address, &HashSet::new()),
        chain.now,
    )
    .unwrap_or_else(|error| panic!("the payment could not be built: {error}"));
    assert!(
        pay.inputs.len() == 2
            && pay.inputs[0].amount_units == cvn("50")
            && pay.inputs[1].amount_units == cvn("50"),
        "the payment spends {:?}; want both coins, each stated at 50",
        pay.inputs
    );
    let (at_seven, held_at_seven) = (coin_set_fingerprint(&chain), held_on_coins(&chain));
    mine_next(
        &mut chain,
        &mut timestamp,
        &test_address("idle too"),
        std::slice::from_ref(&pay),
    ); // block 8
    let tip = chain.tip();
    assert!(
        tip.transactions.len() == 2,
        "block 8 does not hold the payment"
    );
    assert!(
        chain.chain.coin(&swept_key).is_none(),
        "the swept coin is still there after it was spent"
    );
    want_coin(
        &chain,
        "after the payment",
        &test_address("shop"),
        cvn("80"),
        0,
        8,
    );
    want_coin(&chain, "after the payment", &owner.address, cvn("19"), 0, 8);
    nothing_created_or_lost(&chain, "after the payment");
    assert!(
        chain.chain.set_aside_units() == held_on_coins(&chain),
        "after the payment the program counts {} set aside and the coins hold {}",
        shown(chain.chain.set_aside_units()),
        shown(held_on_coins(&chain))
    );
    let at_eight = coin_set_fingerprint(&chain);

    // Block 8 is removed.
    let removed = chain.roll_back_to(7);
    assert!(
        coin_set_fingerprint(&chain) == at_seven,
        "removing block 8 did not give back the coins of block 7"
    );
    let back = chain.chain.coin(&swept_key).cloned();
    assert!(
        back.as_ref()
            .is_some_and(|coin| coin.amount.units() == cvn("40")
                && coin.held_units == cvn("10")
                && coin.age == 6
                && coin.recipient == owner.address),
        "with block 8 removed the swept coin reads {back:?}; want 40 with 10 set aside, age 6, its owner's"
    );
    let got = chain.balance_of(&owner.address);
    assert!(
        got == cvn("100"),
        "with block 8 removed the owner's address shows {} CVN, want 100 again",
        shown(got)
    );
    assert!(
        chain.chain.set_aside_units() == held_at_seven && held_on_coins(&chain) == held_at_seven,
        "with block 8 removed {} is counted as set aside; want {} again",
        shown(chain.chain.set_aside_units()),
        shown(held_at_seven)
    );
    nothing_created_or_lost(&chain, "with block 8 removed");
    // Left out: the payment goes back to waiting (Go: `isWaiting(pay.ID)` in a
    // loop until a deadline, failing with "the payment of the removed block
    // did not go back to waiting"). Rust has no waiting transfers.
    //
    // The payment is good against the coin with its fifth back on it.
    if let Err(verdict) = verdict_on_transfer(&chain, &pay) {
        panic!("with block 8 removed its payment is no longer good: {verdict}");
    }

    // And put back.
    chain.restore(7, &removed);
    assert!(
        chain.tip().hash == tip.hash && coin_set_fingerprint(&chain) == at_eight,
        "putting block 8 back did not give back the same chain and the same coins"
    );
    // Left out: the payment is no longer waiting once the block that holds it
    // is put back (Go: `isWaiting(pay.ID)`, failing with "the payment is still
    // waiting after the block that holds it was put back"). Rust has no
    // waiting transfers.
}

/// Where the three blocks of a contested place stand, and what the chain
/// must then hold.
struct Date {
    name: &'static str,
    height: i64,
    amount_left: i64,
    set_aside: i64,
    to_vault: i64,
}

/// The block whose reward goes to the miner it names.
fn miner_of(block: &Block) -> &str {
    &block.transactions[0].outputs[0].recipient
}

/// Checks that the chain is exactly what the block that holds the place would
/// alone have left (Go: the `check` of `TestRivalBlocksAtACoinsDate`).
fn check_place(
    chain: &TestChain,
    date: &Date,
    owner: &TestKey,
    when: &str,
    holder: &Block,
    renewed: bool,
    three: [&Block; 3],
) {
    let name = date.name;
    assert!(
        chain.tip().hash == holder.hash,
        "{name}: {when}: the newest block is not the one that should hold the place"
    );
    let (mut want_vault, mut want_balance) = (date.to_vault, date.amount_left + date.set_aside);
    if renewed {
        (want_vault, want_balance) = (0, cvn("50"));
        want_coin(chain, when, &owner.address, cvn("50"), 0, date.height);
    } else {
        want_coin(
            chain,
            when,
            &owner.address,
            date.amount_left,
            date.set_aside,
            date.height,
        );
    }
    let got = vault_record(chain);
    assert!(
        got == want_vault,
        "{name}: {when}: the vault holds {}, want {}",
        shown(got),
        shown(want_vault)
    );
    let got = chain.balance_of(&owner.address);
    assert!(
        got == want_balance,
        "{name}: {when}: the owner's address shows {} CVN, want {}",
        shown(got),
        shown(want_balance)
    );
    for other in three {
        let want = if other.hash == holder.hash {
            cvn("50")
        } else {
            0
        };
        let got = chain.balance_of(miner_of(other));
        assert!(
            got == want,
            "{name}: {when}: the miner of one of the three blocks has {} CVN, want {}",
            shown(got),
            shown(want)
        );
    }
    assert!(
        chain.chain.set_aside_units() == held_on_coins(chain),
        "{name}: {when}: the program counts {} set aside and the coins hold {}",
        shown(chain.chain.set_aside_units()),
        shown(held_on_coins(chain))
    );
    nothing_created_or_lost(chain, when);
}

/// Two blocks compete for the place at a coin's date. One holds the owner's
/// renewal and the other does not. Whichever holds the place, the coins and
/// the vault must be exactly what that block alone would have left, with no
/// trace of the block it replaced: at the first date a fifth set aside or
/// not, at the second the fifth gone to the vault or taken back.
///
/// Go: TestRivalBlocksAtACoinsDate
#[test]
fn rival_blocks_at_a_coins_date() {
    for date in [
        Date {
            name: "the first date",
            height: 6,
            amount_left: cvn("40"),
            set_aside: cvn("10"),
            to_vault: 0,
        },
        Date {
            name: "the second date",
            height: 11,
            amount_left: cvn("32"),
            set_aside: cvn("8"),
            to_vault: cvn("10"),
        },
    ] {
        let name = date.name;
        let (mut chain, mut timestamp) = start_sweep_chain();
        let network = chain.network().clone();
        let owner = generate_key_pair();
        mine_next(&mut chain, &mut timestamp, &owner.address, &[]);
        mine_to(
            &mut chain,
            &mut timestamp,
            date.height - 1,
            &test_address("idle too"),
        );
        let renewal = build_signed_renewal(
            &network,
            &owner.private_key,
            &owner.public_key,
            0,
            &chain.chain.spendable_coins(&owner.address, &HashSet::new()),
            chain.now,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(
            renewal.inputs[0].amount_units == cvn("50"),
            "{name}: set-up: the renewal states the coin at {}, want 50",
            shown(renewal.inputs[0].amount_units)
        );

        // Twenty blocks without the renewal and twenty with it, all for
        // the same place and mined before any is stored. Which of two
        // wins is settled by the rule for rivals, so they are put in
        // that order and three are picked: a block with the renewal, a
        // block without it that beats it, and a block with the renewal
        // that beats that. (Only if every block with the renewal came
        // together in the order would there be no such three: one
        // chance in thousands of millions.)
        timestamp += 45;
        let candidates = forty_rival_blocks(&mut chain, timestamp, &renewal);
        let mut picked: Option<(usize, usize, usize)> = None; // worse, plain, better
        let mut i = 1;
        while i + 1 < candidates.len() && picked.is_none() {
            if !candidates[i].renewing {
                let before = (0..candidates.len()).find(|&j| candidates[j].renewing && j < i);
                let after = (0..candidates.len())
                    .rev()
                    .find(|&j| candidates[j].renewing && j > i);
                if let (Some(before), Some(after)) = (before, after) {
                    picked = Some((after, i, before));
                }
            }
            i += 1;
        }
        let Some((worse, plain, better)) = picked else {
            panic!(
                "{name}: the forty blocks did not fall in an order this test can use; run it again"
            );
        };
        let (worse, plain, better) = (
            &candidates[worse].block,
            &candidates[plain].block,
            &candidates[better].block,
        );
        assert!(
            sibling_wins(plain, worse) && sibling_wins(better, plain),
            "{name}: the three blocks are not rivals in the order this test needs"
        );
        let three = [worse, plain, better];

        assert!(
            taken_by_the_node(&mut chain, worse),
            "{name}: the first block, with the renewal, was refused"
        );
        check_place(
            &chain,
            &date,
            &owner,
            "with the renewing block in place",
            worse,
            true,
            three,
        );
        assert!(
            taken_by_the_node(&mut chain, plain),
            "{name}: the block without the renewal, which beats the first, was refused"
        );
        check_place(
            &chain,
            &date,
            &owner,
            "after the block without the renewal took the place",
            plain,
            false,
            three,
        );
        assert!(
            taken_by_the_node(&mut chain, better),
            "{name}: the second block with the renewal, which beats the one in place, was refused: it must be judged against the coin as it was before the date"
        );
        check_place(
            &chain,
            &date,
            &owner,
            "after a block with the renewal took the place back",
            better,
            true,
            three,
        );

        // Blocks that lose change nothing.
        let at_rest = coin_set_fingerprint(&chain);
        assert!(
            !(chain.store(plain.clone()) || chain.store(worse.clone())),
            "{name}: a rival block that loses was stored"
        );
        assert!(
            coin_set_fingerprint(&chain) == at_rest,
            "{name}: offering blocks that lose changed the coins"
        );
        check_place(
            &chain,
            &date,
            &owner,
            "after the losing blocks were offered again",
            better,
            true,
            three,
        );
    }
}
