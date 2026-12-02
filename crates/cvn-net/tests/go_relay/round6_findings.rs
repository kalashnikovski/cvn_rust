//! Translated from `round6_findings_test.go`, the tests that go through the
//! relay. ROUND 6 FINDINGS: these tests were written by a reviewer in the
//! sixth review. Each failed on commit ed1c62f because of the fault it
//! names, and passes now.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use cvn_core::json::GoList;
use cvn_core::wire::{Block, Transaction};
use cvn_net::relay::ANNOUNCE_BLOCKS_OVER_BYTES;

use crate::common::{
    TestNode, announcement_text, handle_block_announcement, mesh_of, open_line,
    read_and_never_answer, read_relay_frame, test_hash,
};

/// FINDING 3. A node that announced a block and never sends it can keep the
/// receiver from ever asking the honest node that announced the same block.
///
/// `handleBlockAnnouncement` asks the first announcer. Every later announcer
/// waits out the two seconds and then tries to claim the fetch; exactly one
/// wins and the others give up for good. The honest node announces once. A
/// node that announces the same block many times (inside its allowance) holds
/// nearly all the places in that draw, wins it, is asked again and again, and
/// the honest node is never asked.
///
/// Go: `TestRound6TheHonestAnnouncerIsNeverAsked`. The chain is the first
/// block and two made-up ones. The wait is the node's own, in real time.
#[test]
fn round6_the_honest_announcer_is_never_asked() {
    let mesh = mesh_of(TestNode::with_chain(3), &[]);

    let (silent_near, silent_far) = open_line(&mesh);
    let (honest_near, honest_far) = open_line(&mesh);
    // The silent node reads and never answers.
    read_and_never_answer(silent_far);

    let body = announcement_text(3, &test_hash("c"));

    // The silent node is first, and is asked.
    handle_block_announcement(&mesh, &silent_near, "10.0.0.66", &body);
    // The honest node announces the same block a moment later.
    std::thread::sleep(Duration::from_millis(100));
    handle_block_announcement(&mesh, &honest_near, "10.0.0.7", &body);
    // The silent node goes on announcing it: 40 at once, then 5 a second, all
    // within the 50 at once and 20 a second its address is allowed.
    for _ in 0..40 {
        handle_block_announcement(&mesh, &silent_near, "10.0.0.66", &body);
    }
    let stop = Arc::new(AtomicBool::new(false));
    {
        let (mesh, silent_near, body, stop) = (
            mesh.clone(),
            silent_near.clone(),
            body.clone(),
            stop.clone(),
        );
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
                handle_block_announcement(&mesh, &silent_near, "10.0.0.66", &body);
            }
        });
    }

    // The block never comes. The honest node should be asked after two
    // seconds; it is given ten.
    let message = read_relay_frame(&honest_far, Duration::from_secs(10));
    stop.store(true, Ordering::SeqCst);
    assert!(
        message
            .as_deref()
            .is_some_and(|message| message.starts_with("BLOCK_REQUEST:")),
        "ten seconds after the honest node announced a block this node does not hold, it has not been asked for it (received {:?})",
        message.unwrap_or_default()
    );
}

/// FINDING 4. Two nodes behind one public address (one household, one office,
/// one carrier's shared address) each keep a connection open to a seed, and
/// the seed sends each block and transfer to only one of them.
///
/// `sendOverOpenConnections` sends "once to each address". The earlier
/// release sent down every subscribed connection.
///
/// Go: `TestRound6TwoNodesBehindOneAddressAreBothSentABlock`.
#[test]
fn round6_two_nodes_behind_one_address_are_both_sent_a_block() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (first_near, first_far) = open_line(&mesh);
    let (second_near, second_far) = open_line(&mesh);
    // Two different nodes, seen by this node at the same address.
    mesh.relay.register_subscriber(&first_near, "203.0.113.7");
    mesh.relay.register_subscriber(&second_near, "203.0.113.7");

    mesh.broadcast_block(&Block {
        version: 1,
        height: 9,
        hash: test_hash("d"),
        prev_hash: test_hash("e"),
        transactions: GoList::from(vec![Transaction {
            id: "reward".to_string(),
            ..Transaction::default()
        }]),
        ..Block::default()
    });

    let mut got = 0;
    for (name, far) in [("first", &first_far), ("second", &second_far)] {
        match read_relay_frame(far, Duration::from_secs(3)) {
            Some(message) if message.starts_with("BLOCK_BROADCAST:") => got += 1,
            _ => eprintln!("the {name} node behind the shared address was sent nothing"),
        }
    }
    assert_eq!(
        got, 2,
        "two nodes behind one address subscribed for blocks; the block was sent to {got} of them"
    );
}

/// FINDING 6. A block over the announcement size is sent whole, unasked, to
/// every node that is called up afresh (up to eight for each block): the
/// nodes this one knows of and has no open connection with. Section 2 of the
/// changes file claims that among nodes of this version no block over 16,384
/// bytes is sent without being asked for. That holds only while every node is
/// connected to every other, as in the tests (six nodes, eight uplinks each).
///
/// Go: `TestRound6ALargeBlockIsSentWholeToANodeWithNoOpenConnection`.
#[test]
fn round6_a_large_block_is_sent_whole_to_a_node_with_no_open_connection() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on this machine");

    // A node this one has heard from, with no connection open either way.
    mesh.note_heard_from(
        &listener.local_addr().expect("its address").to_string(),
        Instant::now(),
    );

    let large = Block {
        version: 1,
        height: 9,
        hash: test_hash("f"),
        prev_hash: test_hash("e"),
        transactions: GoList::from(vec![Transaction {
            id: "reward".to_string(),
            witness: "x".repeat(3 * ANNOUNCE_BLOCKS_OVER_BYTES),
            ..Transaction::default()
        }]),
        ..Block::default()
    };
    mesh.broadcast_block(&large);

    let (accepted, comes_to) = channel();
    std::thread::spawn(move || {
        if let Ok((conn, _)) = listener.accept() {
            let _ = accepted.send(conn);
        }
    });
    let conn = comes_to
        .recv_timeout(Duration::from_secs(5))
        .expect("the node was not called");
    let message = read_relay_frame(&conn, Duration::from_secs(5))
        .expect("the node was called and sent nothing");
    assert!(
        !message.starts_with("BLOCK_BROADCAST:"),
        "a block of {} bytes (announced above {ANNOUNCE_BLOCKS_OVER_BYTES}) was sent whole to a node that had not asked for it",
        message.len()
    );
}
