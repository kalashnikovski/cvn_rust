//! From `address_test.go`: `TestCoinsCanOnlyBeMadeOutToAnAddress`. The other
//! tests of the file are of the check an address carries, and are in
//! `cvn-core\tests\go_format\address.rs`.

use cvn_core::wallet::build_signed_transfer;

use crate::common::{cvn, generate_key_pair, mined as mined_block, signed, test_address};
use crate::helpers::{DATED, spendable};
use crate::node::start_test_node;

/// The rules themselves refuse a coin made out to anything but an address, so
/// that no wallet, however careless, can lose coins that way.
///
/// Go: `TestCoinsCanOnlyBeMadeOutToAnAddress`.
#[test]
fn coins_can_only_be_made_out_to_an_address() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    let genesis_timestamp = mined.network().genesis_timestamp;
    mined.extend_test_chain(genesis_timestamp + 60, &owner, &[]);
    let coins = spendable(&mut mined, &owner);
    let good = test_address("someone");
    let mistyped = format!(
        "{}{}{}",
        &good[..20],
        if good.as_bytes()[20] != b'0' {
            "0"
        } else {
            "1"
        },
        &good[21..]
    );

    let build = |recipient: &str| {
        build_signed_transfer(
            mined.network(),
            &key.private_key,
            &key.public_key,
            recipient,
            cvn("10"),
            0,
            &coins,
            DATED,
        )
    };
    assert!(
        build(&mistyped).is_err(),
        "the wallet built a transfer to a mistyped address"
    );
    // A transfer made by hand, by software that does not check, is refused by
    // the rules: in the pool, and in a block.
    let mut hand_made = build(&good).unwrap_or_else(|error| panic!("{error}"));
    hand_made.outputs.as_mut_slice()[0].recipient = mistyped.clone();
    let hand_made = signed(mined.network(), hand_made, &key.private_key);
    assert!(
        keeper.admit_transfer(hand_made.clone()).is_err(),
        "a transfer to a mistyped address was taken into the pool"
    );
    let mut block = mined.mine_test_block(genesis_timestamp + 120, &test_address("miner"), &[], 0);
    let mut transactions = block.transactions.to_vec();
    transactions.push(hand_made);
    block.transactions = cvn_core::json::GoList::from(transactions);
    let block = mined_block(mined.network(), block);
    assert!(
        keeper.judge(&block) != cvn_core::chain::Verdict::Sound,
        "a block holding a transfer to a mistyped address was accepted"
    );
    // Nor may a block pay its reward to something that is not an address.
    let reward = mined.mine_test_block(genesis_timestamp + 120, "CVN_not_an_address", &[], 0);
    assert!(
        keeper.judge(&reward) != cvn_core::chain::Verdict::Sound,
        "a block paying its reward to text that is not an address was accepted"
    );
}
