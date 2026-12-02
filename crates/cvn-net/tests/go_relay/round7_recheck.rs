//! Translated from `round7_recheck_test.go`, the one test that goes through
//! the relay's table of announced blocks.

use std::sync::Arc;
use std::time::Instant;

use cvn_net::line::Line;
use cvn_net::mesh::Mesh;
use cvn_net::relay::BLOCK_FETCHES_KEPT;

use crate::common::{
    TestNode, announcement_text, handle_block_announcement, mesh_of, number_hash, open_line,
    read_and_never_answer,
};

fn announce(mesh: &Arc<Mesh<TestNode>>, near: &Arc<Line>, from: &str, number: i64) {
    let body = announcement_text(5, &number_hash(number));
    handle_block_announcement(mesh, near, from, &body);
}

/// FINDING 2. With the table of announced blocks full of addresses holding
/// one place each, a new address holding none pushed one of them out: the one
/// whose address sorts first, which here is the honest neighbour whose block
/// is being fetched. Now an address gives way only to one that would still
/// hold no more places than it does afterwards. The reviewer's test, turned
/// round.
///
/// Go: `TestRecheckAFullTableKeepsABlockBeingFetched`. The Go test gives the
/// handler a connection whose every write fails. Here the connection is a
/// real one whose far end reads and never answers; what is asked down it
/// does not change what the table holds. The second table, which Go makes
/// by clearing the first (`freshBlockRelay`), is another node's.
#[test]
fn recheck_a_full_table_keeps_a_block_being_fetched() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    read_and_never_answer(far);
    for i in 0..BLOCK_FETCHES_KEPT as i64 - 1 {
        announce(&mesh, &near, &format!("10.0.0.{}", i + 1), i + 1);
    }
    // Sorts before every other address.
    const HONEST_FROM: &str = "0.0.0.1";
    const HONEST_NUMBER: i64 = 900;
    announce(&mesh, &near, HONEST_FROM, HONEST_NUMBER);
    let honest_hash = number_hash(HONEST_NUMBER);

    announce(&mesh, &near, "10.0.1.1", 901); // one more address, with no place yet

    let kept = mesh.relay.followed(&honest_hash).is_some();
    let taken = mesh.relay.followed(&number_hash(901)).is_some();
    let held = mesh.relay.fetches();
    assert!(
        kept,
        "an address with no place pushed out a block that was being fetched from an address with one"
    );
    assert!(
        !taken,
        "the new address was given a place in a table full of addresses holding one each"
    );
    assert_eq!(
        held, BLOCK_FETCHES_KEPT,
        "the table holds {held} blocks, want {BLOCK_FETCHES_KEPT}"
    );
    assert!(
        mesh.relay
            .note_announced_block_arrived(&honest_hash, Instant::now())
            .is_some(),
        "the honest neighbour's block arrived and was no longer known as one that was asked for"
    );

    // An address holding two still gives way to one holding none.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    read_and_never_answer(far);
    for i in 0..BLOCK_FETCHES_KEPT as i64 / 2 {
        announce(&mesh, &near, &format!("10.0.0.{}", i + 1), 2 * i + 1);
        announce(&mesh, &near, &format!("10.0.0.{}", i + 1), 2 * i + 2);
    }
    announce(&mesh, &near, "10.0.1.1", 901);
    let taken = mesh.relay.followed(&number_hash(901)).is_some();
    let held = mesh.relay.fetches();
    assert!(
        taken && held == BLOCK_FETCHES_KEPT,
        "an address with no place was given one: {taken}; the table holds {held}, want {BLOCK_FETCHES_KEPT}"
    );
}
