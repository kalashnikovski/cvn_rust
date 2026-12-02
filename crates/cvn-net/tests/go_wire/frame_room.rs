//! Translated from frame_room_test.go.
//!
//! Large messages from other nodes share a fixed amount of room while they are
//! held (`FrameRoom`, in `room.rs`). These tests are of the room itself, of
//! reading a message into it, and of a node serving many connections that all
//! send large messages at once.
//!
//! One Go test is left out:
//! `TestAConnectionWhoseLargeMessagesKeepFindingNoRoomIsClosed` (a connection
//! closed by the server after eight large messages find no room, and one that
//! still answers `PEER_PING:DISCOVERY_REQUEST` with a peer list after seven).
//! It needs `serveInboundConnection`, which is not ported yet, with the
//! server's own count `framesWithoutRoom` and its use of
//! `framesWithoutRoomAtMost`.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cvn_net::room::FrameRoom;
use cvn_net::wire::{
    FRAME_COUNTED_OVER_BYTES, Frame, FrameError, read_frame, read_frame_within, read_small_frame,
    send_frame, write_frame,
};

use crate::common::{describe, key, pipe, read_within, send_frames_on};

/// Go: `TestARoomGivesWhatItHasAndNoMore`.
#[test]
fn a_room_gives_what_it_has_and_no_more() {
    let room = FrameRoom::new(100);
    assert!(
        room.take(60) && room.held() == 60,
        "taking 60 of 100 gave held {}, want 60",
        room.held()
    );
    assert!(
        room.take(40) && room.held() == 100,
        "taking the other 40 gave held {}, want 100",
        room.held()
    );
    // Beyond the room: refused, and nothing changes.
    assert!(
        !room.take(1) && room.held() == 100,
        "taking 1 more than the room held gave held {}, want it refused and 100",
        room.held()
    );
    room.give(30);
    assert_eq!(room.held(), 70, "giving back 30 left a wrong amount held");
    assert!(
        !room.take(31) && room.held() == 70,
        "taking 31 with 30 free gave held {}, want it refused and 70",
        room.held()
    );
    assert!(
        room.take(30) && room.held() == 100,
        "taking the 30 that were free gave held {}, want 100",
        room.held()
    );
    // Giving back more than is held leaves nought, not less.
    room.give(1000);
    assert_eq!(
        room.held(),
        0,
        "giving back more than was held left a wrong amount"
    );
    // Nothing is given back for nothing, or for a negative amount.
    room.take(10);
    room.give(0);
    room.give(-5);
    assert_eq!(room.held(), 10, "giving 0 and -5 left a wrong amount held");
    // A negative size is refused and changes nothing.
    assert!(
        !room.take(-1) && room.held() == 10,
        "taking -1 gave held {}, want it refused and 10",
        room.held()
    );
}

/// Go: `TestALargeMessageIsReadWholeWhenThereIsRoomAndTheRoomIsGivenBack`.
#[test]
fn a_large_message_is_read_whole_when_there_is_room_and_the_room_is_given_back() {
    let (mut server, client) = pipe();
    let large = "a".repeat(FRAME_COUNTED_OVER_BYTES + 1);
    let sender = send_frames_on(&client, false, &[&large]);

    let room = FrameRoom::new(1 << 20);
    read_within(&server, 5);
    let Frame {
        payload,
        signature,
        held,
    } = read_frame_within(&mut server, Some(&mut &room))
        .unwrap_or_else(|error| panic!("a large message with room for it gave: {error}"));
    assert!(
        payload == large.as_bytes() && key().verifies(&payload, &signature),
        "the large message was not returned whole and signed"
    );
    assert!(
        held == large.len() as i64 && room.held() == large.len() as i64,
        "the message took {held}, the room holds {}; want both {}",
        room.held(),
        large.len()
    );
    room.give(held);
    assert_eq!(
        room.held(),
        0,
        "after giving back, the room holds a wrong amount, want 0"
    );
    sender.join().expect("the sender ends");
}

/// Go: `TestAMessageNotOverTheCountedSizeNeedsNoRoom`.
#[test]
fn a_message_not_over_the_counted_size_needs_no_room() {
    let (mut server, client) = pipe();
    let small = "b".repeat(FRAME_COUNTED_OVER_BYTES); // exactly the size that is not counted
    let sender = send_frames_on(&client, false, &[&small]);

    let room = FrameRoom::new(0);
    read_within(&server, 5);
    let frame = read_frame_within(&mut server, Some(&mut &room)).unwrap_or_else(|error| {
        panic!(
            "a message of {} bytes into a room of nought gave {error}",
            small.len()
        )
    });
    assert_eq!(
        frame.payload,
        small.as_bytes(),
        "a message of {} bytes into a room of nought gave {} bytes",
        small.len(),
        frame.payload.len()
    );
    assert!(
        frame.held == 0 && room.held() == 0,
        "an uncounted message took {} (the room holds {}), want 0",
        frame.held,
        room.held()
    );
    sender.join().expect("the sender ends");
}

/// Go: `TestALargeMessageWithNoRoomIsTakenOffTheWireAndTheNextOneIsRead`.
#[test]
fn a_large_message_with_no_room_is_taken_off_the_wire_and_the_next_one_is_read() {
    let (mut server, client) = pipe();
    let large = "c".repeat(3 * FRAME_COUNTED_OVER_BYTES);
    let sender = send_frames_on(&client, false, &[&large, "PEER_PING:next"]);

    let room = FrameRoom::new(large.len() as i64 - 1);
    // Go sets `room.held = 7` by hand: here 7 are taken.
    assert!(room.take(7), "set-up: 7 could not be taken");
    // something else is held already
    read_within(&server, 5);
    match read_frame_within(&mut server, Some(&mut &room)) {
        Err(FrameError::NoRoom) => {}
        other => panic!(
            "a large message with too little room gave {}; want errNoRoomForFrame (NoRoom)",
            describe(&other)
        ),
    }
    assert_eq!(
        room.held(),
        7,
        "the room holds a wrong amount after a message was refused, want the 7 it held before"
    );
    // The large one was taken off the wire, so the next is read from its start.
    let next = read_frame_within(&mut server, Some(&mut &room))
        .unwrap_or_else(|error| panic!("the message after the refused one gave {error}"));
    assert!(
        next.payload == b"PEER_PING:next" && key().verifies(&next.payload, &next.signature),
        "the message after the refused one gave {:?}",
        String::from_utf8_lossy(&next.payload)
    );
    sender.join().expect("the sender ends");
}

/// Go: `TestALargeMessageCutShortGivesBackItsRoom`.
#[test]
fn a_large_message_cut_short_gives_back_its_room() {
    let (mut server, client) = pipe();
    let length = 4 * FRAME_COUNTED_OVER_BYTES;
    let payload = vec![b'd'; length];
    let sender = thread::spawn(move || {
        let mut client = client;
        let mut frame = Vec::new();
        frame.extend_from_slice(&(length as u32).to_be_bytes());
        frame.extend_from_slice(&key().sign(&payload));
        frame.extend_from_slice(&payload[..length / 2]);
        let _ = client.write_all(&frame);
        drop(client); // gone after half of it
    });

    let room = FrameRoom::new(1 << 20);
    assert!(room.take(5), "set-up: 5 could not be taken");
    read_within(&server, 5);
    let result = read_frame_within(&mut server, Some(&mut &room));
    // Go also checks that `held` is 0; an error carries no `held` here.
    if let Ok(got) = &result {
        panic!(
            "a message cut short was returned: {} bytes",
            got.payload.len()
        );
    }
    assert_eq!(
        room.held(),
        5,
        "after a message cut short the room holds a wrong amount; want the 5 it held before"
    );
    sender.join().expect("the sender ends");
}

/// Go: `TestAMessageReadWithNoRoomGivenIsReadWhateverItsSize`.
#[test]
fn a_message_read_with_no_room_given_is_read_whatever_its_size() {
    let (mut server, client) = pipe();
    let large = "e".repeat(5 * FRAME_COUNTED_OVER_BYTES);
    let sender = send_frames_on(&client, false, &[&large]);
    read_within(&server, 5);
    let frame = read_frame(&mut server)
        .unwrap_or_else(|error| panic!("read_frame of a large message gave {error}"));
    assert!(
        frame.payload == large.as_bytes() && key().verifies(&frame.payload, &frame.signature),
        "read_frame of a large message gave {} bytes",
        frame.payload.len()
    );
    sender.join().expect("the sender ends");
}

/// Makes the kept messages wait no longer, when the test ends, however it ends.
struct ReleaseOnDrop(Arc<AtomicBool>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

// Many connections, each sending a message just over a megabyte, at a node
// that has room for two of them. A message takes room as its bytes arrive. A
// message that gets all it needs is held while the node waits its turn to
// decode it (largeBlockDecodes); the rest are taken off their connections and
// not kept. At no moment may more be held than the room allows, every message
// is either kept or refused, and the room is empty again when the connections
// are gone.
//
// In part: `serveInboundConnection` and `largeBlockDecodes` are not ported.
// Each connection here has a handler of the test's own, which does what the
// server does with a large message: it reads one with `read_frame_within`
// against the room, holds a kept message until the test lets it go (what a
// full set of places to decode does in Go), gives its room back, and counts a
// message that found no room (Go: `framesWithoutRoom`). Go's strangers' room
// is a global that the server picks by the sender's address; here the handlers
// are given the room. What the server does around the reading is not tested.
/// Go: `TestConnectionsSendingLargeMessagesTogetherHoldNoMoreThanTheRoom`.
#[test]
fn connections_sending_large_messages_together_hold_no_more_than_the_room() {
    const CONNECTIONS: i64 = 12;
    let message_bytes: i64 = (1 << 20) + 100;
    let room_bytes: i64 = 3 << 20; // two messages fit, a third does not
    let room = Arc::new(FrameRoom::new(room_bytes));
    let refused_count = Arc::new(AtomicI64::new(0));
    // Stand-in for every place to decode a large block being taken: each
    // message that is kept stays held until this is set.
    let release = Arc::new(AtomicBool::new(false));
    let _release_when_done = ReleaseOnDrop(Arc::clone(&release));

    let message = format!(
        r#"BLOCK_BROADCAST:{{"x":"{}"}}"#,
        "a".repeat(message_bytes as usize - r#"BLOCK_BROADCAST:{"x":""}"#.len())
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

    let mut handlers = Vec::new();
    let mut clients = Vec::new();
    let mut sends = Vec::new();
    for _ in 0..CONNECTIONS {
        let (mut server, client) = pipe();
        read_within(&server, 30);
        let handler_room = Arc::clone(&room);
        let handler_release = Arc::clone(&release);
        let handler_refused = Arc::clone(&refused_count);
        handlers.push(thread::spawn(move || {
            let mut taker = &*handler_room;
            match read_frame_within(&mut server, Some(&mut taker)) {
                Ok(frame) => {
                    while !handler_release.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    handler_room.give(frame.held);
                }
                Err(FrameError::NoRoom) => {
                    handler_refused.fetch_add(1, Ordering::SeqCst);
                }
                Err(_) => {}
            }
        }));
        let sending = client.try_clone().expect("a second handle on the stream");
        clients.push(client);
        let sent = message.clone();
        sends.push(thread::spawn(move || {
            send_frame(&sending, &key(), sent.as_bytes());
        }));
    }

    // A message is taken in pieces, so several of them can each take part of
    // the room and then all be refused: how many are kept is not fixed. What
    // is fixed is that every message is kept or refused, that at most two
    // fit, and that what is held is what the kept ones hold. So look at the
    // room again and again, and once every send has finished and the count
    // of refusals has stayed the same over a few looks, work out how many
    // were kept.
    let look = || -> (i64, i64) { (room.held(), refused_count.load(Ordering::SeqCst)) };
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut most_seen = 0i64;
    let mut steady = 0;
    let mut last_refused = -1i64;
    let mut sends_finished = false;
    while Instant::now() < deadline {
        let (held, refused) = look();
        most_seen = most_seen.max(held);
        if sends.iter().all(|send| send.is_finished()) {
            sends_finished = true;
        }
        if sends_finished
            && refused == last_refused
            && held == (CONNECTIONS - refused) * message_bytes
        {
            steady += 1;
        } else {
            steady = 0;
        }
        last_refused = refused;
        if steady >= 10 {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        most_seen <= room_bytes,
        "the room held {most_seen} bytes at one moment, and it has {room_bytes}"
    );
    let (held_now, refused) = look();
    assert!(
        sends_finished,
        "the {CONNECTIONS} messages were not all sent within the time allowed"
    );
    let kept = CONNECTIONS - refused;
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

    // The decodes go ahead and the connections end: nothing stays held.
    release.store(true, Ordering::SeqCst);
    for send in sends {
        send.join().expect("a sender ends");
    }
    drop(clients);
    let mut held_now = held_now;
    while Instant::now() < deadline + Duration::from_secs(5) {
        held_now = look().0;
        if held_now == 0 {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        held_now, 0,
        "after every connection ended the room still holds {held_now} bytes"
    );
    for handler in handlers {
        handler.join().expect("a handler ends");
    }
}

// A stranger can state a large size in the first four bytes and then send
// little. The room is taken for what has arrived, not for what was stated.
/// Go: `TestAStrangerWhoStatesALargeSizeAndSendsLittleHoldsOnlyWhatItSent`.
#[test]
fn a_stranger_who_states_a_large_size_and_sends_little_holds_only_what_it_sent() {
    let (mut server, mut client) = pipe();
    let room = Arc::new(FrameRoom::new(4 << 20));
    let (done_sender, done) = mpsc::channel();
    let reader_room = Arc::clone(&room);
    read_within(&server, 20);
    let reader = thread::spawn(move || {
        let mut taker = &*reader_room;
        let result = read_frame_within(&mut server, Some(&mut taker));
        let _ = done_sender.send(result);
    });

    // The header says 1 MiB and the signature is there. Nothing is held yet.
    let mut header = (1u32 << 20).to_be_bytes().to_vec();
    header.extend_from_slice(&[0u8; 32]);
    client.write_all(&header).expect("the header is sent");
    for _ in 0..20 {
        let held = room.held();
        assert_eq!(
            held, 0,
            "with a size stated and nothing sent the room holds {held}, want 0"
        );
        thread::sleep(Duration::from_millis(10));
    }

    // Then 40,000 bytes of the payload, and no more.
    client
        .write_all(&vec![0u8; 40000])
        .expect("the payload is sent");
    let deadline = Instant::now() + Duration::from_secs(5);
    while room.held() != 40000 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    // It stays at what was sent, and the reader is still waiting for the rest.
    for _ in 0..20 {
        let held = room.held();
        assert_eq!(
            held, 40000,
            "after 40000 bytes were sent the room holds {held}, want 40000"
        );
        thread::sleep(Duration::from_millis(10));
    }
    if let Ok(got) = done.try_recv() {
        panic!(
            "the reader returned ({}) before the rest was sent",
            describe(&got)
        );
    }

    // The sender goes: the reader fails and gives everything back.
    drop(client);
    match done.recv_timeout(Duration::from_secs(5)) {
        Ok(got) => assert!(
            got.is_err(),
            "a message that was never finished gave {}; want an error and nothing held",
            describe(&got)
        ),
        Err(_) => panic!("the reader did not return after the sender closed"),
    }
    let held = room.held();
    assert_eq!(
        held, 0,
        "after the sender closed the room holds {held}, want 0"
    );
    reader.join().expect("the reader ends");
}

/// Go: `TestAnAnswerThatMustBeShortIsNotReadWhenItIsLong`.
#[test]
fn an_answer_that_must_be_short_is_not_read_when_it_is_long() {
    let (mut server, client) = pipe();
    let ten = format!("PEER_LIST:{}", "a".repeat(10 << 10));
    let sixty = format!("PEER_LIST:{}", "b".repeat(60 << 10));
    let long = format!("PEER_LIST:{}", "c".repeat(200 << 10));
    let sender = send_frames_on(&client, false, &[&ten, &sixty, &long, "PEER_PING:next"]);
    read_within(&server, 10);

    for want in [&ten, &sixty] {
        let frame = read_small_frame(&mut server).unwrap_or_else(|error| {
            panic!(
                "a short answer of {} bytes gave {error}; want it whole",
                want.len()
            )
        });
        assert!(
            frame.payload == want.as_bytes() && key().verifies(&frame.payload, &frame.signature),
            "a short answer of {} bytes gave {} bytes; want it whole",
            want.len(),
            frame.payload.len()
        );
    }
    if let Ok(got) = read_small_frame(&mut server) {
        panic!(
            "an answer of {} bytes gave {} bytes; want an error and nothing kept",
            long.len(),
            got.payload.len()
        );
    }
    let next = read_small_frame(&mut server).unwrap_or_else(|error| {
        panic!("the message after the long answer gave {error}; want it read from its start")
    });
    assert!(
        next.payload == b"PEER_PING:next" && key().verifies(&next.payload, &next.signature),
        "the message after the long answer gave {:?}; want it read from its start",
        String::from_utf8_lossy(&next.payload)
    );
    sender.join().expect("the sender ends");
}

/// A frame as a connection that is then closed would give it.
fn frame_connection(payload: &str) -> (std::net::TcpStream, thread::JoinHandle<()>) {
    let mut buffer = Vec::new();
    write_frame(&mut buffer, &key(), payload.as_bytes()).expect("the frame is written");
    let (server, client) = pipe();
    let writer = thread::spawn(move || {
        let mut client = client;
        let _ = client.write_all(&buffer);
        drop(client);
    });
    (server, writer)
}

// A seed's large message has room of its own, so it is read even while the
// room for strangers is full, and a stranger's is turned away.
//
// In part: `frameRoomFor` (which looks the address up among `Params.SeedHosts`
// with `isSeedHost`) is not ported. The choice it makes is made by hand here:
// the address 198.51.100.10 is the seed, and its room is the seeds' room;
// every other address draws on the strangers' room.
/// Go: `TestASeedsLargeMessageHasRoomOfItsOwnWhileTheRoomForStrangersIsFull`.
#[test]
fn a_seeds_large_message_has_room_of_its_own_while_the_room_for_strangers_is_full() {
    let strangers_room = FrameRoom::new(64 << 10);
    let seeds_room = FrameRoom::new(64 << 10);
    let seed_hosts = ["198.51.100.10"];
    let room_for = |host: &str| -> &FrameRoom {
        if seed_hosts.contains(&host) {
            &seeds_room
        } else {
            &strangers_room
        }
    };

    // Fill the strangers' room completely.
    assert!(
        room_for("203.0.113.5").take(64 << 10),
        "failed filling strangers room"
    );

    let large_payload = "x".repeat(FRAME_COUNTED_OVER_BYTES + 1024);

    // A stranger's large frame finds no room and is discarded.
    let (mut stranger_conn, stranger_writer) = frame_connection(&large_payload);
    read_within(&stranger_conn, 5);
    let mut stranger_room = room_for("203.0.113.5");
    match read_frame_within(&mut stranger_conn, Some(&mut stranger_room)) {
        Err(FrameError::NoRoom) => {}
        other => panic!(
            "stranger large frame when strangers room full: got {}, want errNoRoomForFrame (NoRoom)",
            describe(&other)
        ),
    }

    // A seed's large frame draws on the seeds' room and succeeds even while the strangers' room is full.
    let (mut seed_conn, seed_writer) = frame_connection(&large_payload);
    read_within(&seed_conn, 5);
    let seed_room = room_for("198.51.100.10");
    let mut seed_taker = seed_room;
    let got = read_frame_within(&mut seed_conn, Some(&mut seed_taker));
    match &got {
        Ok(frame)
            if frame.payload.len() == large_payload.len()
                && frame.held == large_payload.len() as i64 => {}
        other => panic!(
            "seed large frame failed while strangers room was full: {}",
            describe(other)
        ),
    }
    seed_room.give(got.expect("the seed's frame was read").held);
    stranger_writer.join().expect("the writer ends");
    seed_writer.join().expect("the writer ends");
}
