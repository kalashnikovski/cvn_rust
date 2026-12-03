//! From `round13_fixes_test.go`: `TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing`,
//! in part. The other tests of the file that are of the pass are in
//! `go_pass`; the rest are of the bad-work check, the tables kept for
//! addresses, connections and the seed script.

use cvn_node::Others;

use crate::helpers::{ask_with, pages_of};
use crate::node::start_test_node;

/// An address that is shut out earns no good record, is not chosen to
/// download from, and has nothing taken from it at the page that takes
/// transfers (finding 11).
///
/// In part. Left out: what the Go test asks of the tables of nodes
/// (`standingOf`, `noteGoodBlockFrom`, `peerHasGoodRecord`, `notShutOut`, the
/// good record and the choice of nodes to download from), which are the
/// node's gossip and are not in the Rust program. What is asked of the page
/// that takes transfers is here: a transfer posted from a shut-out address is
/// answered 403, and one from an address that is not shut out is not.
///
/// `banPeer` is the node's table of shut-out addresses; the Rust node asks
/// `Others::refuses`, which a test node answers from the list `World.refused`.
///
/// Go: TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing
#[test]
fn an_address_that_is_shut_out_earns_nothing_and_is_asked_nothing() {
    let mined = start_test_node("devnet");
    const SHUT_OUT: &str = "203.0.113.181";
    const OTHER: &str = "203.0.113.182";
    mined
        .node
        .world
        .refused
        .lock()
        .unwrap()
        .push(cvn_net::room::address_key(SHUT_OUT));
    assert!(
        mined.node.world.refuses(SHUT_OUT),
        "set-up: the address is not shut out"
    );
    let pages = pages_of(&mined.node.keeper);

    let post = |from: &str| -> u16 {
        ask_with(
            &pages,
            "POST",
            "/transaction",
            &format!("{from}:54321"),
            b"{",
        )
        .status
    };
    let code = post(SHUT_OUT);
    assert!(
        code == 403,
        "a transfer posted from a shut-out address was answered {code}; want 403"
    );
    let code = post(OTHER);
    assert!(
        code != 403,
        "a transfer posted from an address that is not shut out was turned away as if it were"
    );
}
