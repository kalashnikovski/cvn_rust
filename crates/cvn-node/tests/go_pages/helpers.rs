//! What only these tests need: the node's pages put a request without a
//! connection, the running balances read as the Go helpers read them, and
//! blocks put on the node the way the Go helper `mineNext` puts them
//! (through `SaveBlockToStorageInternal`, which keeps the running balances).

#![allow(dead_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_core::wire::Block;
use cvn_node::Keeper;
use cvn_node::pages::Pages;
use cvn_node::races::Races;
use cvn_node::web::{BodyInMemory, Response, request_from_bytes};

use crate::node::Mined;
use crate::waiting_helpers::{place_next, spendable};

/// The pages of a node, with no seed named and no explorer page.
pub fn pages_of(keeper: &Arc<Keeper>) -> Arc<Pages> {
    pages_with_seeds(keeper, Vec::new())
}

/// The pages of a node, with these node-to-node addresses as its seeds.
pub fn pages_with_seeds(keeper: &Arc<Keeper>, seeds: Vec<String>) -> Arc<Pages> {
    Arc::new(Pages::new(
        Arc::clone(keeper),
        Arc::new(Races::new()),
        seeds,
        Box::new(|| None),
    ))
}

/// Puts a request to the first set of pages as the Go tests do with
/// `httptest.NewRequest` and a recorder: no connection, a body of its own.
pub fn ask_with(pages: &Pages, method: &str, path: &str, remote: &str, body: &[u8]) -> Response {
    let raw = format!("{method} {path} HTTP/1.1\r\nHost: example.test\r\n\r\n");
    let request = request_from_bytes(raw.as_bytes(), remote)
        .unwrap_or_else(|refusal| panic!("the request {method} {path} was refused: {refusal:?}"));
    pages.answer(&request, &mut BodyInMemory(body.to_vec()))
}

/// A GET to the first set of pages, from an address that is not this
/// machine's (Go: `httptest.NewRequest("GET", path, nil)`, which comes from
/// 192.0.2.1).
pub fn get(pages: &Pages, path: &str) -> Response {
    ask_with(pages, "GET", path, "192.0.2.1:1234", b"")
}

/// What an answer says, as text.
pub fn text_of(answer: &Response) -> String {
    String::from_utf8_lossy(&answer.body).into_owned()
}

/// Counts every balance afresh from the coins, as the Go program does when it
/// starts and whenever a block moves coins (Go:
/// `RebuildStateBalanceCacheInternal`).
pub fn recount(mined: &Mined) {
    let keeper = &mined.node.keeper;
    keeper.with_chain(|chain| keeper.balances.recount(chain));
}

/// An address's balance in units after a full recount from the coins, read
/// from the running balances the recount leaves (Go: `balanceOf`).
pub fn balance_of(mined: &Mined, address: &str) -> i64 {
    recount(mined);
    mined.node.keeper.balances.of(address).unwrap_or(0)
}

/// The total the running balances count as set aside on coins (Go:
/// `SetAsideTotalUnits`).
pub fn set_aside_total(mined: &Mined) -> i64 {
    mined.node.keeper.balances.set_aside()
}

/// The vault's balance at the newest block (Go: `VaultBalanceUnits`).
pub fn vault_balance(mined: &Mined) -> i64 {
    mined.node.keeper.with_chain(|chain| chain.vault_units())
}

/// Mines the next block, 45 seconds after the last, and places it on the node
/// the way a block is placed, so that the running balances follow it (Go:
/// `mineNext`).
pub fn mine_next(
    mined: &mut Mined,
    timestamp: &mut i64,
    miner: &str,
    transfers: &[cvn_core::wire::Transaction],
) -> Block {
    place_next(mined, timestamp, miner, transfers)
}

/// Mines empty blocks, paid to `miner`, until the node is at `height` (Go:
/// `mineTo`).
pub fn mine_to(mined: &mut Mined, timestamp: &mut i64, height: i64, miner: &str) {
    while mined.tip().height < height {
        mine_next(mined, timestamp, miner, &[]);
    }
}

/// Mines a block at a date and places it on the node, which must take it
/// (Go: `extendTestChain`).
pub fn extend_through_the_node(
    mined: &mut Mined,
    timestamp: i64,
    miner: &str,
    transfers: &[cvn_core::wire::Transaction],
) -> Block {
    let block = mined.mine_test_block(timestamp, miner, transfers, 0);
    assert!(
        mined.node.keeper.place_on_tip(&block),
        "block #{} failed validation",
        block.height
    );
    block
}

/// Takes every block above a height off the node and gives them, oldest
/// first (Go: `StateMutex.Lock()`, `rollbackChainToHeightLocked`,
/// `StateMutex.Unlock()`). The running balances follow, as they do in the
/// program.
pub fn take_off(mined: &Mined, height: i64) -> Vec<Block> {
    let keeper = &mined.node.keeper;
    let _still = keeper.hold_still();
    keeper.roll_back_to(height)
}

/// Puts blocks that were taken off back, one by one, each as a block is
/// placed, which is what `restoreChainLocked` does for them when the chain
/// stands at their parent already (Go: `restoreChainLocked`).
pub fn put_back(mined: &Mined, blocks: &[Block]) {
    let keeper = &mined.node.keeper;
    for block in blocks {
        assert!(
            keeper.place_on_tip(block),
            "block #{} was not put back",
            block.height
        );
    }
}

/// Checks that the balances of the given addresses plus the vault equal
/// exactly what the schedule has issued (Go: `everythingIssuedIsAccountedFor`).
pub fn everything_issued_is_accounted_for(mined: &Mined, when: &str, addresses: &[&str]) {
    let mut total = vault_balance(mined);
    for address in addresses {
        total += balance_of(mined, address);
    }
    let issued = mined.tip().height * cvn_core::amount::parse_cvn("50").expect("50 CVN");
    assert!(
        total == issued,
        "{when}: balances plus vault are {}, but {} has been issued",
        cvn_core::amount::format_units(total),
        cvn_core::amount::format_units(issued)
    );
}

/// The coins an address can spend, as the Go helper lists them (Go:
/// `ListSpendableCoins`).
pub fn list_spendable(mined: &mut Mined, address: &str) -> Vec<cvn_core::wallet::SpendableCoin> {
    spendable(mined, address)
}

/// Waits until no pass is running and none is about to follow for a block
/// that was missed (Go: `waitForPassesToEnd`).
pub fn wait_for_passes_to_end(keeper: &Keeper) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut quiet = 0;
    while quiet < 5 {
        assert!(
            Instant::now() < deadline,
            "passes were still running after 20 seconds"
        );
        keeper.wait_for_background();
        if !keeper.requests.is_running() && !keeper.requests.has_missed() {
            quiet += 1;
        } else {
            quiet = 0;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
