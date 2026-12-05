//! From `combine_test.go`: `TestCombineOnAChain`, in full. The other tests of
//! the file are of planning a combine and are in `cvn-core\tests\go_wallet`.

use cvn_core::choosing::plan_combine;
use cvn_core::wallet::{build_signed_combine, build_signed_transfer};

use crate::common::{cvn, generate_key_pair, test_address};
use crate::helpers::{DATED, build_shared_history, place_next, spendable};
use crate::node::start_test_node;

/// Twelve mining rewards become one coin.
///
/// In full. The coins the node lists are those no waiting transfer spends
/// (Go: `ListSpendableCoins`), which is the chain's list with the node's
/// `pending_spends` left out. The blocks are placed the way a block is, so that
/// the combine stops waiting once a block holds it.
///
/// Go: `TestCombineOnAChain`.
#[test]
fn combine_on_a_chain() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let key = generate_key_pair();
    let owner = key.address.clone();
    let (_, mut timestamp) = build_shared_history(&mut mined, &owner, &owner);
    let coins = spendable(&mut mined, &owner);
    let balance = mined.balance_of(&owner);
    assert!(
        coins.len() == 12 && balance == cvn("600"),
        "the miner should hold 12 coins and 600 CVN, has {} coins and {} units",
        coins.len(),
        balance
    );
    let groups = plan_combine(&coins);
    assert!(
        groups.len() == 1,
        "12 coins were split into {} groups",
        groups.len()
    );
    let combine = build_signed_combine(
        mined.network(),
        &key.private_key,
        &key.public_key,
        cvn("0.5"),
        &groups[0],
        DATED,
    )
    .unwrap_or_else(|error| panic!("build: {error}"));
    assert!(
        combine.inputs.len() == 12
            && combine.outputs.len() == 1
            && combine.outputs[0].recipient == owner
            && combine.outputs[0].amount.units() == cvn("599.5"),
        "the combine transfer is not 12 coins into one of 599.5 CVN: {} in, {:?}",
        combine.inputs.len(),
        combine.outputs
    );

    // While it waits for a block its coins are spoken for, so a second
    // press of the button finds nothing to do.
    if let Err(error) = keeper.admit_transfer(combine.clone()) {
        panic!("a node refused the combine transfer: {error}");
    }
    let left = mined
        .shadow
        .chain
        .spendable_coins(&owner, &keeper.waiting.pending_spends());
    assert!(
        left.is_empty() && plan_combine(&left).is_empty(),
        "{} coins are offered again while the combine is waiting",
        left.len()
    );

    timestamp += 45;
    let block = mined.mine_test_block(
        timestamp,
        &test_address("other_miner"),
        std::slice::from_ref(&combine),
        0,
    );
    assert!(
        keeper.place_on_tip(&block),
        "the block with the combine was refused"
    );
    mined.follow();
    let after = mined
        .shadow
        .chain
        .spendable_coins(&owner, &keeper.waiting.pending_spends());
    assert!(
        after.len() == 1 && after[0].amount.units() == cvn("599.5"),
        "after the block the wallet should hold one coin of 599.5 CVN: {after:?}"
    );
    let got = mined.balance_of(&owner);
    assert_eq!(got, cvn("599.5"), "the balance is {got} units, want 599.5");
    // The combined coin spends like any other.
    let spend = build_signed_transfer(
        mined.network(),
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("599.5"),
        0,
        &after,
        DATED,
    )
    .unwrap_or_else(|error| panic!("spend the combined coin: {error}"));
    place_next(
        &mut mined,
        &mut timestamp,
        &test_address("other_miner"),
        &[spend],
    );
    assert!(
        mined.balance_of(&owner) == 0 && mined.balance_of(&test_address("someone")) == cvn("599.5"),
        "the combined coin did not move in full"
    );
}
