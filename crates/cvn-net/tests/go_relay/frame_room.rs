//! Translated from `frame_room_test.go`, the two tests that serve real
//! connections with a room of their own size. (The others are in `go_wire`.)
//! Each is through `Mesh::serve_inbound`, with the room that strangers'
//! large messages share put in the `Mesh` in place of the node's own.
//!
//! The Go program counts each large message that found no room
//! (`framesWithoutRoom`). The Rust node does not count them, so the checks
//! on that count are not made, as each test says.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use cvn_net::room::FrameRoom;
use cvn_net::wire::FRAMES_WITHOUT_ROOM_AT_MOST;

use crate::common::{
    TestNode, connect_to, mesh_with_strangers_room, read_relay_frame, read_until_it_ends,
    write_frame,
};

/// A message is taken in pieces, and the room is shared by the connections
/// that read at the same time. At no moment may more be held than the room
/// allows, every message is either kept or refused, and the room is empty
/// again when the connections are gone.
///
/// Go: `TestConnectionsSendingLargeMessagesTogetherHoldNoMoreThanTheRoom`.
/// In part. Go sends a block, and a kept message stays held because every
/// place to decode a large block is taken (`largeBlockDecodes`), which is
/// not ported. Here the message is a hello padded to the same size, and a
/// kept message stays held because the node is busy with it:
/// `TestNode::peers_to_pass_on` does not return until the test lets it. How
/// many were kept is counted at the node (the times it was entered), and
/// the refused are the rest. Left out: the count the Go node keeps itself
/// (`framesWithoutRoom`), which the Rust node has no counterpart of; the
/// number refused is worked out from the number kept, which is what the Go
/// check says it must equal.
#[test]
fn connections_sending_large_messages_together_hold_no_more_than_the_room() {
    const CONNECTIONS: i64 = 12;
    let message_bytes: i64 = (1 << 20) + 100;
    let room_bytes: i64 = 3 << 20; // two messages fit, a third does not
    let node = TestNode::with_chain(1);
    node.busy.store(true, Ordering::SeqCst);
    let mesh = mesh_with_strangers_room(node, &[], FrameRoom::new(room_bytes));
    let room = mesh.strangers_room.clone();

    let message = format!(
        "PEER_PING:{}",
        "a".repeat(message_bytes as usize - "PEER_PING:".len())
    );
    assert_eq!(
        message.len() as i64,
        message_bytes,
        "set-up: the message is {} bytes, want {message_bytes}",
        message.len()
    );
    assert!(
        3 * message_bytes > room_bytes,
        "set-up: three messages fit in the room"
    );
    let mut served = Vec::new();
    let mut sends = Vec::new();
    for _ in 0..CONNECTIONS {
        let one = connect_to(&mesh);
        let sending = one.far.try_clone().expect("a second handle");
        let sent = message.clone();
        sends.push(std::thread::spawn(move || write_frame(&sending, &sent)));
        served.push(one);
    }

    // A message is taken in pieces, so several of them can each take part of
    // the room and then all be refused: how many are kept is not fixed. What
    // is fixed is that every message is kept or refused, that at most two
    // fit, and that what is held is what the kept ones hold. So look at the
    // room again and again, and once every send has finished and the count
    // of kept has stayed the same over a few looks, work out how many were
    // kept.
    let look = || -> (i64, i64) { (room.held(), mesh.node.entered.load(Ordering::SeqCst) as i64) };
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut most_seen = 0i64;
    let (mut steady, mut last_kept) = (0, -1i64);
    let mut sends_finished = false;
    while Instant::now() < deadline {
        let (held, kept) = look();
        most_seen = most_seen.max(held);
        if sends.iter().all(|send| send.is_finished()) {
            sends_finished = true;
        }
        if sends_finished && kept == last_kept && held == kept * message_bytes {
            steady += 1;
        } else {
            steady = 0;
        }
        last_kept = kept;
        if steady >= 10 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        most_seen <= room_bytes,
        "the room held {most_seen} bytes at one moment, and it has {room_bytes}"
    );
    let (held_now, kept) = look();
    let refused = CONNECTIONS - kept;
    assert!(
        sends_finished,
        "the {CONNECTIONS} messages were not all sent within the time allowed"
    );
    assert!(
        (CONNECTIONS - 2..=CONNECTIONS).contains(&refused),
        "{refused} of {CONNECTIONS} messages were refused room, want at least {} (room for two)",
        CONNECTIONS - 2
    );
    assert_eq!(
        held_now,
        kept * message_bytes,
        "{kept} messages were kept ({refused} of {CONNECTIONS} refused) so the room should hold {}, and while they wait to be decoded it holds {held_now}",
        kept * message_bytes
    );

    // The node is done with them and the connections end: nothing stays held.
    mesh.node.busy.store(false, Ordering::SeqCst);
    for send in sends {
        send.join().expect("a sender ends");
    }
    for one in served {
        one.end();
    }
    let mut held_now = room.held();
    while held_now != 0 && Instant::now() < deadline + Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
        held_now = room.held();
    }
    assert_eq!(
        held_now, 0,
        "after every connection ended the room still holds {held_now} bytes"
    );
}

/// A connection whose large messages keep finding no room is closed at the
/// eighth, and not before.
///
/// Go: `TestAConnectionWhoseLargeMessagesKeepFindingNoRoomIsClosed`. In part.
/// Left out: the two checks that count how many messages were refused room
/// (`framesWithoutRoom`), for want of that count in the Rust node. What is
/// checked is what the count is for: with one message fewer than the limit
/// the connection is open and answers, and with the limit it is closed.
#[test]
fn a_connection_whose_large_messages_keep_finding_no_room_is_closed() {
    let mesh = mesh_with_strangers_room(
        TestNode::with_chain(1),
        &[],
        FrameRoom::new(20 << 10), // less than one piece of a message
    );
    // About 100 KiB, which is a large message and more than the room has.
    let message = format!("BLOCK_BROADCAST:{{\"x\":\"{}\"}}", "a".repeat(100 << 10));

    // One message fewer than the limit: refused room each time, and the
    // connection is still open and answers.
    let client = connect_to(&mesh);
    for _ in 0..FRAMES_WITHOUT_ROOM_AT_MOST - 1 {
        write_frame(&client.far, &message);
    }
    write_frame(&client.far, "PEER_PING:DISCOVERY_REQUEST");
    let answer = read_relay_frame(&client.far, Duration::from_secs(5));
    assert!(
        answer
            .as_deref()
            .is_some_and(|answer| answer.starts_with("PEER_LIST:")),
        "after {} messages without room the connection gave {answer:?}; want it open, answering with a peer list",
        FRAMES_WITHOUT_ROOM_AT_MOST - 1
    );

    // The last one that is allowed: the server closes the connection.
    let client = connect_to(&mesh);
    for _ in 0..FRAMES_WITHOUT_ROOM_AT_MOST {
        write_frame(&client.far, &message);
    }
    assert!(
        read_until_it_ends(&client.far, Duration::from_secs(5)),
        "after {FRAMES_WITHOUT_ROOM_AT_MOST} messages without room the connection was not closed within 5 seconds"
    );
}
