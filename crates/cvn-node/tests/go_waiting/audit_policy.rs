//! From `audit_policy_test.go`: `TestAFeeGetsIntoAFullMempool`. The other
//! tests of the file are of the wallets and of balances.

use std::time::Duration;

use cvn_core::wire::Transaction;

use crate::common::{cvn, generate_key_pair};
use crate::helpers::{spendable, transfer};
use crate::node::start_test_node;

/// Audit finding: a full mempool refused every new transfer, whatever it
/// paid. Anyone could keep it full of fee-less transfers of dust and shut
/// everyone else out at no cost.
///
/// The last step of the Go test writes a fee of 1 CVN into the table for
/// every waiting transfer (`mempoolEntries[id] = {fee: cvn("1")}`). The Rust
/// table has no way to do that, so the state is reached the other way: the
/// three transfers are emptied out and three that pay 1 CVN each are put in,
/// and then the transfer paying 0.5 is offered, as in Go.
///
/// Go: `TestAFeeGetsIntoAFullMempool`.
#[test]
fn a_fee_gets_into_a_full_mempool() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    keeper.waiting.set_max(3);
    let key = generate_key_pair();
    let owner = key.address.clone();
    let mut timestamp = mined.network().genesis_timestamp;
    for _ in 0..6 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &owner, &[]);
    }
    let coins = spendable(&mut mined, &owner);
    let make = |mined: &crate::node::Mined, coin: usize, fee: &str| -> Transaction {
        transfer(
            mined,
            &key,
            cvn("1"),
            cvn(fee),
            std::slice::from_ref(&coins[coin]),
        )
    };
    // Three fee-less transfers fill the pool.
    let mut free = Vec::new();
    for i in 0..3 {
        let tx = make(&mined, i, "0");
        if let Err(error) = keeper.admit_transfer(tx.clone()) {
            panic!("free transfer {i} refused: {error}");
        }
        free.push(tx);
        mined.node.clock.move_on(Duration::from_millis(5)); // so that their arrival times differ
    }
    // A fourth fee-less one has no claim to a place.
    let refused = keeper.admit_transfer(make(&mined, 3, "0"));
    assert!(
        refused
            .as_ref()
            .err()
            .is_some_and(|error| error.to_string().contains("full")),
        "a fee-less transfer got into a pool full of fee-less transfers: {refused:?}"
    );
    // One that pays does, and it takes the place of the last to arrive.
    let paying = make(&mined, 4, "0.01");
    if let Err(error) = keeper.admit_transfer(paying.clone()) {
        panic!("a transfer paying a fee was shut out of a pool full of fee-less ones: {error}");
    }
    let paying_in = keeper.waiting.holds(&paying.id);
    let first_in = keeper.waiting.holds(&free[0].id);
    let last_in = keeper.waiting.holds(&free[2].id);
    let size = keeper.waiting.len();
    assert!(
        paying_in && first_in && !last_in && size == 3,
        "pool of {size}: paying transfer in {paying_in}, longest-waiting free one kept {first_in}, last-arrived free one kept {last_in}"
    );
    // A transfer paying less than everything waiting does not push one out.
    keeper.waiting.clear();
    for i in 0..3 {
        let tx = make(&mined, i, "1");
        if let Err(error) = keeper.admit_transfer(tx) {
            panic!("set-up: a transfer paying 1 CVN was refused: {error}");
        }
    }
    assert!(
        keeper.admit_transfer(make(&mined, 5, "0.5")).is_err(),
        "a transfer paying less than every one waiting pushed one of them out"
    );
}
