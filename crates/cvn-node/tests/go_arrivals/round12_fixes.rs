//! From `round12_fixes_test.go`: the one test that asks `placeAfterItsParent`.
//! The cvn-net translation (`go_relay\round12_fixes.rs`) checks the table of
//! places only; here the block is placed by `Arrivals`, which starts the wait
//! that ends by itself and gives the place back.

use std::time::{Duration, Instant};

use cvn_core::wire::Block;
use cvn_net::relay::{CHILDREN_KEPT_IN_ALL, CHILDREN_KEPT_PER_PARENT};
use cvn_net::talk::Announcement;

use crate::neighbours::{a_line, arriving};
use crate::node::start_test_node;

/// The identifier that is a number in sixty-four hex digits (Go:
/// `fmt.Sprintf("%064x", n)`).
fn number_hash(number: i64) -> String {
    format!("{number:064x}")
}

/// Only so many blocks are kept waiting for a parent that has not come: two
/// for one parent, and sixty-four in all. A stranger could send any number
/// of them, each naming a parent that never came, and a node held every one
/// in memory until the wait ran out (outside review, round 12, finding 2).
/// One that finds no place is dealt with at once, and the places are given
/// back when the wait is over.
///
/// Go: TestOnlySoManyBlocksAreKeptWaitingForAParent
#[test]
fn only_so_many_blocks_are_kept_waiting_for_a_parent() {
    // The chain is at block 0, so a block 2 is two ahead of it. The node has
    // no seeds and names no other node (Go: `Params.SeedHosts,
    // Params.ExtraSyncURLs = nil, nil`), and the table of the blocks asked
    // for is new (`freshBlockRelay`): both are so in a new node.
    let mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    // No pass to catch up is started for the blocks that are let go (Go:
    // `lastPassFromBlock` is set to now).
    assert!(
        keeper.requests.request_for_block(keeper.clock.unix()),
        "set-up: a pass for a block was not asked for the first time"
    );
    let relay = &arriving.near.relay;
    // Go: `allGiven`. The Go test also asks that the table of parents be
    // empty (`len(blockRelay.kept) == 0`); the table of places is private to
    // the relay, and its count in all is what is read.
    let all_given = || relay.kept_in_all() == 0;
    let (line, _far) = a_line();
    let five_seconds_ago = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .expect("the machine has been on for five seconds");

    // A parent that was asked for five seconds ago: the wait, which is twice
    // four seconds, ends about three seconds from now. Go puts the entry
    // into its table by hand, under one address. Here the table is asked, and
    // it holds each address to eight blocks begun, so each parent is
    // announced by an address of its own.
    let asked = |parent: &str, number: i64| {
        relay.follow_announced_block(
            &line,
            &format!("198.51.100.{number}"),
            &Announcement {
                height: 1,
                hash: parent.to_string(),
            },
            false,
            five_seconds_ago,
        );
    };
    let child = |parent: &str, which: i64| Block {
        height: 2,
        prev_hash: parent.to_string(),
        hash: number_hash(1_000_000 + which),
        ..Block::default()
    };

    let parent = number_hash(1);
    asked(&parent, 1);
    for i in 0..3 {
        let got = arriving
            .arrivals
            .place_after_its_parent(&child(&parent, i), "");
        let want = (i as usize) < CHILDREN_KEPT_PER_PARENT;
        assert_eq!(
            got,
            want,
            "child {} of one parent: kept {got}, want {want} (two are kept for one parent)",
            i + 1
        );
    }

    // Many parents, two children each.
    let mut taken = CHILDREN_KEPT_PER_PARENT; // the first parent's
    for p in 2..=2 + CHILDREN_KEPT_IN_ALL as i64 {
        let parent = number_hash(p);
        asked(&parent, p);
        for i in 0..CHILDREN_KEPT_PER_PARENT as i64 {
            if arriving
                .arrivals
                .place_after_its_parent(&child(&parent, p * 10 + i), "")
            {
                taken += 1;
            }
        }
    }
    let in_all = relay.kept_in_all();
    assert!(
        taken == CHILDREN_KEPT_IN_ALL && in_all == CHILDREN_KEPT_IN_ALL,
        "of the blocks offered, {taken} were kept and {in_all} are counted as waiting; the most that may wait is {CHILDREN_KEPT_IN_ALL}"
    );

    // The wait runs out, and every place is given back.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !all_given() {
        std::thread::sleep(Duration::from_millis(25));
    }
    let left = relay.kept_in_all();
    assert_eq!(
        left, 0,
        "when the wait was over, {left} block(s) were still counted as waiting; want none"
    );

    // Go: the cleanup waits for the waiting blocks to finish before the
    // chain is put away, for the background work, and for the passes.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !all_given() {
        std::thread::sleep(Duration::from_millis(25));
    }
    keeper.wait_for_background();
    crate::helpers::wait_for_passes_to_end(&keeper);
}
