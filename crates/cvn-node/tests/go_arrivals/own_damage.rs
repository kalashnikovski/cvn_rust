//! From `own_damage_test.go`: the test that has the node place a block from
//! another node when its own file is damaged. It was translated before in
//! `go_pass\own_damage.rs` with `placeWireBlock` and `peerIsBanned` left out;
//! here it is in full.

use cvn_core::chain::Verdict;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;
use cvn_node::Clock;
use cvn_store::Table;

use crate::common::{cvn, generate_key_pair, test_address};
use crate::helpers::DATED;
use crate::neighbours::arriving;
use crate::node::{Mined, start_test_node};

/// Starts a test chain, gives a key the test holds one coin, and returns a
/// sound block (not stored) that spends that coin, together with the key of
/// the coin in the database (Go: `aBlockSpendingACoinOfMine`).
fn a_block_spending_a_coin_of_mine() -> (Mined, Block, String) {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let owner = key.address.clone();
    let timestamp = mined.network().genesis_timestamp + 100;
    let first = mined.extend_test_chain(timestamp, &owner, &[]);
    mined.follow();
    let spendable = mined
        .shadow
        .chain
        .spendable_coins(&owner, &std::collections::HashSet::new());
    let transfer = build_signed_transfer(
        mined.network(),
        &key.private_key,
        &key.public_key,
        &test_address("dest"),
        cvn("49"),
        cvn("1"),
        &spendable,
        DATED,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let block = mined.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);
    assert!(
        mined.node.keeper.judge(&block) == Verdict::Sound,
        "set-up: the block that spends the coin is not sound before anything is damaged"
    );
    let coin = coin_key(&first.transactions[0].id, 0);
    (mined, block, coin)
}

/// Whoever sent a block that this node could not check did nothing wrong, so
/// the address is not refused. The chain stays as it was, and the node
/// remembers that it cannot check blocks on top of its newest block.
///
/// Go: TestTheSenderOfABlockThisNodeCouldNotCheckIsNotRefused
#[test]
fn the_sender_of_a_block_this_node_could_not_check_is_not_refused() {
    let (mined, block, coin) = a_block_spending_a_coin_of_mine();
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    // Go: `keepTheTerminalLines(t)` puts the miner window's lines back when
    // the test ends. The node here is the test's own.
    keeper
        .with_file(|chain| chain.raw_set(Table::Coins, coin.as_bytes(), Some(b"{corrupt")))
        .expect("the file can be written");
    const SENDER: &str = "203.0.113.9";
    // Go: `t.Cleanup(func() { forgetSenderStanding(sender) })`: the table of
    // standing is the test's own.
    let tip_before = mined.tip();

    arriving.arrivals.place_wire_block(&block, SENDER);

    assert!(
        !arriving.near.is_banned(SENDER),
        "the sender of a block this node could not check was refused; want nobody blamed"
    );
    let tip_after = mined.tip();
    assert!(
        tip_after.hash == tip_before.hash,
        "the newest block changed from #{} to #{}; want it unchanged",
        tip_before.height,
        tip_after.height
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip_before.hash, mined.node.clock.instant()),
        "the node did not note that it cannot check blocks on its newest block; want the next pass held off"
    );
}
