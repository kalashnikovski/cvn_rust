//! From `giving_test.go`: the tests of a gift that need a node that keeps
//! waiting transfers, and, for the text wallet, a wallet that asks that node.
//!
//! GIVING IN THE WALLET
//!
//! A sender may give something to a second address in the same transfer. It
//! is the sender's choice each time, one more output of an ordinary transfer,
//! and no rule of the chain (`giving.rs` of `cvn-core`). These tests check
//! that the transfer built pays exactly what was asked and loses no unit,
//! that a gift is never made or missed by accident, and that with no gift
//! named a transfer is exactly what it was.
//!
//! How the text wallet reaches the node here is in `helpers.rs` (`WalletRig`):
//! the node's own pages are served on a port of this machine, as the Go tests
//! serve `syncAPI()` with `httptest.NewServer`, and the wallet asks them over a
//! real connection. The three tests of a gift that ask the window wallet
//! (`App`: `SendWithGiftSubmit`, `GiftPreview`),
//! `TestTheWindowWalletGivesOnlyWhenBothFieldsAreFilled`,
//! `TestTheWindowWalletShowsTheGiftInFiguresBeforeSending` and
//! `TestWhatIsTypedAsAGiftsAddressIsNeverShownBack`, are in `wallet_window.rs`
//! (`WindowWallet`, built over the same rig).

use cvn_core::amount::format_units;
use cvn_core::giving::build_signed_transfer_with_gift;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::{Output, Transaction};
use cvn_node::waiting::NotAdmitted;

use crate::common::{TestKey, cvn, generate_key_pair, test_address};
use crate::helpers::{
    DATED, WalletRig, block_holding, every_unit_is_there, place_next, spendable_not_waiting,
    transfers_waiting,
};
use crate::node::{Mined, start_test_node};

/// A test chain on which `owner`, who has a key, holds one coin of 50 CVN for
/// each of the first `coins` blocks. Gives the node, the key and the date of
/// the last block (Go: `givingChain`, without its `mine`, which is `mine`
/// here).
pub fn giving_chain(coins: usize) -> (Mined, TestKey, i64) {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..coins {
        timestamp += 45;
        mined.extend_test_chain(timestamp, key.address.trim(), &[]);
    }
    (mined, key, timestamp)
}

/// Adds a block holding the transfers given, mined by "miner", placed the way
/// a block is so that the transfers it holds stop waiting (Go: the `mine` that
/// `givingChain` returns, whose block is stored through
/// `SaveBlockToStorageInternal`).
pub fn mine(mined: &mut Mined, timestamp: &mut i64, transfers: &[Transaction]) {
    place_next(mined, timestamp, &test_address("miner"), transfers);
}

/// Go: `TestAGiftIsOneMoreOutputOfAnOrdinaryTransfer`.
#[test]
fn a_gift_is_one_more_output_of_an_ordinary_transfer() {
    let (mut mined, key, mut timestamp) = giving_chain(1);
    let owner = key.address.trim().to_string();
    let (shop, church) = (test_address("shop"), test_address("church"));
    let coins = spendable_not_waiting(&mut mined, &owner);
    let tx = build_signed_transfer_with_gift(
        mined.network(),
        &key.private_key,
        &key.public_key,
        &shop,
        cvn("10"),
        &church,
        cvn("1"),
        cvn("0.01"),
        &coins,
        DATED,
    )
    .unwrap_or_else(|error| panic!("the transfer with a gift could not be built: {error}"));
    assert!(
        tx.inputs.len() == 1
            && tx.inputs[0].amount_units == cvn("50")
            && tx.fee.units() == cvn("0.01"),
        "the transfer spends {:?} with a fee of {}; want the one coin of 50 and a fee of 0.01",
        tx.inputs,
        format_units(tx.fee.units())
    );
    let want = [
        (shop.clone(), cvn("10")),
        (church.clone(), cvn("1")),
        (owner.clone(), cvn("38.99")),
    ];
    assert!(
        tx.outputs.len() == want.len(),
        "the transfer has {} outputs, want {}: {:?}",
        tx.outputs.len(),
        want.len(),
        tx.outputs
    );
    for (i, output) in tx.outputs.iter().enumerate() {
        assert!(
            output.recipient.trim() == want[i].0 && output.amount.units() == want[i].1,
            "output {} pays {} CVN to {}; want {} to {}",
            i + 1,
            format_units(output.amount.units()),
            output.recipient,
            format_units(want[i].1),
            want[i].0
        );
    }
    // The rules take it like any other transfer: a node keeps it for the
    // next block, and a block holding it is valid.
    if let Err(error) = mined.node.keeper.admit_transfer(tx.clone()) {
        panic!("a node refused the transfer with a gift: {error}");
    }
    mine(&mut mined, &mut timestamp, std::slice::from_ref(&tx));
    let got = mined.balance_of(&shop);
    assert!(
        got == cvn("10"),
        "the recipient has {} CVN, want all 10: the gift is in addition to the amount",
        format_units(got)
    );
    let got = mined.balance_of(&church);
    assert!(
        got == cvn("1"),
        "the address given to has {} CVN, want 1",
        format_units(got)
    );
    let got = mined.balance_of(&owner);
    assert!(
        got == cvn("38.99"),
        "the sender has {} CVN left, want 38.99",
        format_units(got)
    );
    every_unit_is_there(&mined, "after the transfer with a gift");
}

/// What a node says of a transfer when it is handed in: nothing if it would
/// be kept for a block. The transfer is taken out again, so that the next one
/// can be judged against the same coins (Go: `verdictOnGift`).
fn verdict_on_gift(mined: &Mined, tx: &Transaction) -> Result<(), NotAdmitted> {
    let verdict = mined.node.keeper.admit_transfer(tx.clone());
    mined
        .node
        .keeper
        .waiting
        .remove_confirmed(&block_holding(std::slice::from_ref(tx)));
    verdict
}

/// The gift changes what is paid and nothing else: the same coins are spent,
/// in the same order, as for a transfer of the amount and the gift together
/// with no gift named.
///
/// Go: `TestAGiftSpendsTheSameCoinsAsTheSameSumWithoutOne`.
#[test]
fn a_gift_spends_the_same_coins_as_the_same_sum_without_one() {
    let (mut mined, key, _) = giving_chain(4);
    let owner = key.address.trim().to_string();
    let coins = spendable_not_waiting(&mut mined, &owner);
    assert!(
        coins.len() == 4,
        "set-up: the owner holds {} coins, want 4",
        coins.len()
    );
    // (the amount, the gift and the fee, in CVN)
    let cases = [
        ("10", "1", "0"),
        ("49", "1", "0"),      // exactly one coin
        ("49", "1", "0.001"),  // one coin and a little: a second coin
        ("120", "25", "0.5"),  // three coins
        ("150", "49.99", "0"), // all four, change of 0.01
        ("150", "50", "0"),    // all four, no change
    ];
    for (amount, gift, fee) in cases {
        let with = build_signed_transfer_with_gift(
            mined.network(),
            &key.private_key,
            &key.public_key,
            &test_address("shop"),
            cvn(amount),
            &test_address("church"),
            cvn(gift),
            cvn(fee),
            &coins,
            DATED,
        )
        .unwrap_or_else(|error| panic!("{amount} and a gift of {gift}: {error}"));
        let without = build_signed_transfer(
            mined.network(),
            &key.private_key,
            &key.public_key,
            &test_address("shop"),
            cvn(amount) + cvn(gift),
            cvn(fee),
            &coins,
            DATED,
        )
        .unwrap_or_else(|error| panic!("{amount} with no gift: {error}"));
        assert!(
            format!("{:?}", with.inputs) == format!("{:?}", without.inputs)
                && with.fee.units() == without.fee.units(),
            "{amount} and a gift of {gift} spends {:?} at a fee of {}; the same sum with no gift spends {:?} at {}",
            with.inputs,
            with.fee.units(),
            without.inputs,
            without.fee.units()
        );
        let in_units: i64 = with.inputs.iter().map(|input| input.amount_units).sum();
        let out_units: i64 = with
            .outputs
            .iter()
            .map(|output: &Output| output.amount.units())
            .sum();
        assert!(
            in_units == out_units + with.fee.units()
                && with.outputs[0].amount.units() == cvn(amount)
                && with.outputs[1].amount.units() == cvn(gift),
            "{amount} and a gift of {gift}: {in_units} units in, {out_units} out and a fee of {}; outputs {:?}",
            with.fee.units(),
            with.outputs
        );
        if let Err(error) = verdict_on_gift(&mined, &with) {
            panic!("{amount} and a gift of {gift}: the rules refuse the transfer: {error}");
        }
    }
}

/// The text wallet, against a node. The questions come in the order they
/// always did (recipient, amount, fee, and then the key, typed unseen), and
/// only after the key is the gift asked about: somebody answering from habit
/// must never type their key at a question whose answer is shown. With an
/// address and a share named, one transfer goes out that pays the recipient
/// in full and the gift besides.
///
/// Go calls `textWalletSend(ask, keyReader)` by itself, with the key read from
/// a reader of its own whose reading it notices. The Rust menu has no such
/// entry, so each script is played through the whole menu (`TextWallet::run`):
/// 2 to send, then the same answers, then 7 to leave. The key is the line typed
/// at the question that begins "Private key, 24 recovery words"; the questions
/// Go counts are the others, with the menu's own "Choose 1-7" left out. That
/// the key was read before the gift was asked is that its question stands
/// before the gift's in the order of the questions asked.
///
/// Go: `TestTheTextWalletAsksAboutAGiftOnlyAfterTheKey`.
#[test]
fn the_text_wallet_asks_about_a_gift_only_after_the_key() {
    // No saved key of this machine is looked at: the wallet's folder is new.
    let (mut mined, key, mut timestamp) = giving_chain(1);
    let owner = key.address.trim().to_string();
    let rig = WalletRig::new(&mined);
    let (shop, church) = (test_address("shop"), test_address("church"));

    let played = rig.play(&[
        "2",
        &shop,
        "10",
        "0.01",
        &key.private_key,
        &church,
        "10%",
        "y",
        "7",
    ]);
    let asked: Vec<&str> = played
        .questions()
        .iter()
        .map(|asked| asked.question.as_str())
        .collect();
    assert!(
        asked.len() == 6
            && asked[2].contains("fee")
            && asked[3].contains("Give something")
            && asked[4].contains("How much to give")
            && asked[5].contains("Send this transfer"),
        "the wallet asked, in order: {asked:?}"
    );
    let key_was_read_before_the_gift_was_asked = matches!(
        (
            played.place_of(crate::helpers::KEY_QUESTION),
            played.place_of("Give something")
        ),
        (Some(key_at), Some(gift_at)) if key_at < gift_at
    );
    assert!(
        key_was_read_before_the_gift_was_asked,
        "the wallet asked about a gift before it had read the key: the fourth thing typed has always been the key, and this question shows what is typed"
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.len() == 1 && waiting[0].outputs.len() == 3,
        "the wallet sent {waiting:?}; want one transfer with three outputs"
    );
    let sent = waiting[0].clone();
    assert!(
        sent.outputs[0].recipient.trim() == shop
            && sent.outputs[0].amount.units() == cvn("10")
            && sent.outputs[1].recipient.trim() == church
            && sent.outputs[1].amount.units() == cvn("1")
            && sent.outputs[2].recipient.trim() == owner
            && sent.fee.units() == cvn("0.01"),
        "the transfer sent is {sent:?}; want 10 to the recipient, 1 given, the change back and a fee of 0.01"
    );
    mine(&mut mined, &mut timestamp, std::slice::from_ref(&sent));
    every_unit_is_there(&mined, "after the transfer");

    // With Enter at the question about a gift, the transfer is the ordinary
    // one, and no further question about giving is asked.
    let played = rig.play(&["2", &shop, "5", "", &key.private_key, "", "y", "7"]);
    let asked: Vec<&str> = played
        .questions()
        .iter()
        .map(|asked| asked.question.as_str())
        .collect();
    assert!(asked.len() == 5, "with no gift the wallet asked: {asked:?}");
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.len() == 1
            && waiting[0].outputs.len() == 2
            && waiting[0].outputs[0].amount.units() == cvn("5"),
        "with no gift the wallet sent {waiting:?}; want the ordinary transfer of 5"
    );

    // The sender's own address as the one to give to: refused at once,
    // before "how much" is asked, and nothing is sent.
    let played = rig.play(&["2", &shop, "5", "", &key.private_key, &owner, "7"]);
    let asked: Vec<&str> = played
        .questions()
        .iter()
        .map(|asked| asked.question.as_str())
        .collect();
    assert!(
        asked.len() == 4,
        "with the sender's own address to give to, the wallet asked: {asked:?}"
    );

    // An address and then Enter at "how much": nothing is sent.
    crate::helpers::forget_waiting_transfers(&mined);
    let played = rig.play(&["2", &shop, "5", "", &key.private_key, &church, "", "7"]);
    assert!(
        played.questions().len() == 5,
        "with an address to give to and no amount, the wallet asked {} questions; want 5",
        played.questions().len()
    );
    let waiting = transfers_waiting(&mined);
    assert!(
        waiting.is_empty(),
        "with an address to give to and no amount, the wallet sent {} transfer(s)",
        waiting.len()
    );
}
