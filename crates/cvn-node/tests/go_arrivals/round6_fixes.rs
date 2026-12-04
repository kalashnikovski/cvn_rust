//! From `round6_fixes_test.go`: the one test that asks `placeAfterItsParent`.
//! The cvn-net translation (`go_relay\round6_fixes.rs`) writes the rule that
//! the parent is held out by hand; here the rule is `Arrivals`'.

use std::time::Instant;

use cvn_core::wire::Block;
use cvn_net::talk::Announcement;

use crate::neighbours::{a_line, arriving};
use crate::node::start_test_node;

/// A rival of the newest block is dealt with at once. It used to be kept
/// waiting, for up to four seconds, when its parent had been fetched after an
/// announcement a moment before.
///
/// Go: TestARivalOfTheNewestBlockIsNotKeptWaiting
#[test]
fn a_rival_of_the_newest_block_is_not_kept_waiting() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(3);
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let tip = mined.tip();

    // Go: `blockRelay.fetching[tip.PrevHash] = &blockFetch{lastAsked: now,
    // first: "10.0.0.1", ...}`. The table is asked, as an announcement from
    // that address would.
    let (line, _far) = a_line();
    arriving.near.relay.follow_announced_block(
        &line,
        "10.0.0.1",
        &Announcement {
            height: tip.height - 1,
            hash: tip.prev_hash.clone(),
        },
        false,
        Instant::now(),
    );
    assert!(
        arriving.near.relay.followed(&tip.prev_hash).is_some(),
        "set-up: the parent is not noted as asked for"
    );

    let rival = Block {
        version: 1,
        height: tip.height,
        prev_hash: tip.prev_hash.clone(),
        hash: "d".repeat(64),
        ..Block::default()
    };
    assert!(
        !arriving.arrivals.place_after_its_parent(&rival, ""),
        "a rival of the newest block was kept waiting for a parent this node already holds"
    );
}
