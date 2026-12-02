//! Translated from `round7_fixes_test.go`, the two tests that go through the
//! relay's table of announced blocks.

use std::time::{Duration, Instant};

use cvn_net::relay::{
    BLOCK_ANNOUNCERS_KEPT, BLOCK_FETCH_KEPT, BLOCK_FETCHES_KEPT, BLOCK_FETCHES_PER_ADDRESS,
};
use cvn_net::talk::Announcement;

use crate::common::{
    TestNode, announcement_text, follow_announced_block_at, handle_block_announcement, mesh_of,
    number_hash, open_line, read_and_never_answer, read_relay_frame, test_hash,
};

/// NEW FINDING 3. Thirty-two addresses, each announcing eight blocks that do
/// not exist, filled the table of blocks being fetched. An honest neighbour
/// that then announced a real block was not asked for it, and a large block
/// is sent only to nodes that ask.
///
/// Go: `TestRound7AFullTableOfAnnouncedBlocksMakesRoom`.
#[test]
fn round7_a_full_table_of_announced_blocks_makes_room() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    read_and_never_answer(far);
    for address in 0..(BLOCK_FETCHES_KEPT / BLOCK_FETCHES_PER_ADDRESS) as i64 {
        for i in 0..BLOCK_FETCHES_PER_ADDRESS as i64 {
            let body = announcement_text(5, &number_hash(address * 100 + i + 1));
            handle_block_announcement(&mesh, &near, &format!("10.0.1.{}", address + 1), &body);
        }
    }
    let held = mesh.relay.fetches();
    assert_eq!(
        held, BLOCK_FETCHES_KEPT,
        "{held} places are taken, want all {BLOCK_FETCHES_KEPT}"
    );

    let (honest_near, honest_far) = open_line(&mesh);
    let body = announcement_text(5, &test_hash("b"));
    handle_block_announcement(&mesh, &honest_near, "10.0.0.7", &body);
    let got = read_relay_frame(&honest_far, Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some(format!("BLOCK_REQUEST:{body}").as_str()),
        "an honest neighbour announced a block and was not asked for it ({got:?}): the table was full of blocks that do not exist"
    );
    let (held, kept) = (
        mesh.relay.fetches(),
        mesh.relay.followed(&test_hash("b")).is_some(),
    );
    assert!(
        held <= BLOCK_FETCHES_KEPT && kept,
        "the table holds {held} blocks (limit {BLOCK_FETCHES_KEPT}); the honest neighbour's block is in it: {kept}"
    );

    // An address that holds its full share gains nothing from a full table.
    let one = announcement_text(5, &test_hash("c"));
    handle_block_announcement(&mesh, &near, "10.0.1.9", &one);
    assert!(
        mesh.relay.followed(&test_hash("c")).is_none(),
        "an address that had begun its eight blocks was given a ninth place"
    );
}

/// A claim that had no test: a block is remembered as offered by sixteen
/// nodes at most, and is followed for thirty seconds.
///
/// Go: `TestRound7AnnouncersAndTimeAreLimited`. The Go test puts the clock
/// of the block back by hand, and tries a few times because the routine that
/// follows the block may be asking its next node at that moment. Here the
/// moment of the next announcement is handed in, thirty seconds and a second
/// on, which is the same thing and needs no second try.
#[test]
fn round7_announcers_and_time_are_limited() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    read_and_never_answer(far);
    let body = announcement_text(5, &test_hash("e"));
    for address in 0..3 * BLOCK_ANNOUNCERS_KEPT {
        handle_block_announcement(&mesh, &near, &format!("10.0.2.{}", address + 1), &body);
    }
    let waiting = mesh
        .relay
        .followed(&test_hash("e"))
        .map(|fetch| fetch.waiting.len());
    assert!(
        waiting.is_some_and(|waiting| waiting <= BLOCK_ANNOUNCERS_KEPT),
        "{waiting:?} nodes are remembered as offering one block; the limit is {BLOCK_ANNOUNCERS_KEPT}"
    );

    // Thirty seconds on, the next new announcement clears the old block away.
    let later = Instant::now() + BLOCK_FETCH_KEPT + Duration::from_secs(1);
    follow_announced_block_at(
        &mesh,
        &near,
        "10.0.3.1",
        &Announcement {
            height: 6,
            hash: test_hash("f"),
        },
        later,
    );
    assert!(
        mesh.relay.followed(&test_hash("e")).is_none(),
        "a block announced more than {BLOCK_FETCH_KEPT:?} ago is still being followed"
    );
}
