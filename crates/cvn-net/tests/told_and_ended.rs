//! What the owner is told of a connection, and what is given back when the
//! serving of one comes to a sudden end.
//!
//! These hold what a reviewer of how a block and a transfer travel asked
//! for (`PORTING.md`, follow-up 11): the three sentences of the Go program
//! that were not said (a block announced and asked for, a large message
//! not kept, nothing heard from a node for 90 seconds), a limit on the
//! list of things to tell the owner, and that a connection whose thread
//! ends by a fault in this program still gives back what it held.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::line::Line;
use cvn_net::mesh::{Mesh, NOT_KEPT_SAID_EVERY, SAID_KEPT, Said};
use cvn_net::params::NetParams;
use cvn_net::room::STRANGERS_ROOM_BYTES;
use cvn_net::standing::Standing;
use cvn_net::talk::Announcement;
use cvn_net::uplink::Uplinks;
use cvn_net::wire::{FRAME_COUNTED_OVER_BYTES, read_frame, send_frame, write_frame};

/// A node with an empty chain. Told to, it fails where a faulty program
/// would: in the middle of dealing with a message.
#[derive(Default)]
struct TestNode {
    fails_on_a_hello: AtomicBool,
    fails_on_an_answer: AtomicBool,
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        (0, String::new())
    }
    fn block_at(&self, _height: i64) -> Option<Block> {
        None
    }
    fn is_changing(&self) -> bool {
        false
    }
    fn work_through(&self, _height: i64) -> String {
        "1".to_string()
    }
    fn held_still(&self, read: &mut dyn FnMut()) {
        read()
    }
}

impl Node for TestNode {
    fn block_carries_bad_work(&self, _block: &Block) -> bool {
        false
    }
    fn block_arrived(&self, _block: Block, _from: &str) {}
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {}
    fn is_private(&self) -> bool {
        false
    }
    fn may_call(&self, _address: &str) -> bool {
        true
    }
    fn hello(&self) -> String {
        "PEER_PING:DISCOVERY_REQUEST".to_string()
    }
    fn consider_calling_back(&self, _address: &str) {}
    fn peers_to_pass_on(&self, _heard_from: Vec<String>) -> Vec<String> {
        if self.fails_on_a_hello.load(Ordering::SeqCst) {
            panic!("a fault made on purpose, while a hello is answered");
        }
        Vec::new()
    }
    fn note_answer_from(&self, _address: &str) {
        if self.fails_on_an_answer.load(Ordering::SeqCst) {
            panic!("a fault made on purpose, while an answer is noted");
        }
    }
    fn note_peer_answered(&self, _address: &str, _listed: &[String]) {}
    fn is_trusted_address(&self, _address: &str) -> bool {
        false
    }
    fn remember_reachable_peer(&self, _address: &str) {}
    fn forget_cached_peer(&self, _address: &str) {}
}

fn a_mesh() -> Arc<Mesh<TestNode>> {
    Arc::new(Mesh::new(
        NetParams::devnet(),
        Network::named_as_go("devnet").expect("the development network"),
        Arc::new(TestNode::default()),
        Standing::new(|_| false),
    ))
}

fn until(what: impl Fn() -> bool, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    what()
}

/// A connection the mesh serves as one another node opened, and the far
/// end of it.
fn served(mesh: &Arc<Mesh<TestNode>>) -> TcpStream {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let far = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (near, remote) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    let mesh = mesh.clone();
    std::thread::spawn(move || mesh.serve_inbound(line, remote, false));
    far
}

fn warning() -> String {
    [0x26a0, 0xfe0f]
        .into_iter()
        .filter_map(char::from_u32)
        .collect()
}

fn not_kept(host: &str, dropped: i64) -> Said {
    Said::NotKept {
        host: host.to_string(),
        dropped,
    }
}

// ---------------------------------------------------------------------------
// The three sentences
// ---------------------------------------------------------------------------

// Go: `noteFrameWithoutRoom` counts every such message and writes its line
// when the last one was written a minute ago or more.
#[test]
fn a_large_message_not_kept_is_counted_each_time_and_told_once_a_minute() {
    let mesh = a_mesh();
    mesh.note_frame_without_room_at("203.0.113.5", 1_000);
    mesh.note_frame_without_room_at("203.0.113.6", 1_030);
    mesh.note_frame_without_room_at("203.0.113.7", 1_000 + NOT_KEPT_SAID_EVERY - 1);
    mesh.note_frame_without_room_at("203.0.113.8", 1_000 + NOT_KEPT_SAID_EVERY);
    assert_eq!(mesh.frames_without_room(), 4);
    let said = mesh.take_said();
    assert_eq!(
        said,
        vec![not_kept("203.0.113.5", 1), not_kept("203.0.113.8", 4)]
    );
    assert_eq!(
        said[1].to_string(),
        format!(
            "{} [NETWORK] A large message from 203.0.113.8 was not kept: too many large messages are being held at once, or that address already holds its share (4 not kept since this node started). The block it carried will come another way.",
            warning()
        )
    );
}

// Go: `serveInboundConnection` calls `noteFrameWithoutRoom(remoteIP)` when
// `readFrameWithin` gives `errNoRoomForFrame`.
#[test]
fn a_large_message_that_finds_no_room_on_a_connection_is_told() {
    let mesh = a_mesh();
    // Every byte of the strangers' room is held by others.
    assert!(mesh.strangers_room.take(STRANGERS_ROOM_BYTES));
    let mut far = served(&mesh);
    let mut frame = Vec::new();
    write_frame(&mut frame, &mesh.key, &vec![b'x'; 40_000]).expect("a frame");
    far.write_all(&frame).expect("the message is sent");
    assert!(
        until(|| mesh.frames_without_room() == 1, Duration::from_secs(10)),
        "the message was not counted"
    );
    assert_eq!(mesh.take_said(), vec![not_kept("127.0.0.1", 1)]);
    // The connection is kept: a hello on it is still answered.
    assert!(send_frame(&far, &mesh.key, b"PEER_PING:DISCOVERY_REQUEST"));
    far.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a limit on the wait");
    let answer = read_frame(&mut far).expect("the hello is answered");
    assert!(answer.payload.starts_with(b"PEER_LIST:"));
}

// Go: `askForAnnouncedBlock` writes "Block #N was announced by X; asking
// for it." each time it asks: the first node, and each one after it.
#[test]
fn a_block_that_is_announced_and_asked_for_is_told_each_time_it_is_asked_for() {
    let mesh = a_mesh();
    let announced = Announcement {
        height: 7,
        hash: format!("{:064x}", 7),
    };
    let message = format!("BLOCK_ANNOUNCE:{}", announced.to_json());
    let asked_for = Said::AskedFor {
        height: 7,
        from: "127.0.0.1".to_string(),
    };
    let mut first = served(&mesh);
    let mut second = served(&mesh);
    assert!(send_frame(&first, &mesh.key, message.as_bytes()));
    first
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a limit on the wait");
    let asked = read_frame(&mut first).expect("the block is asked for");
    assert_eq!(
        asked.payload,
        format!("BLOCK_REQUEST:{}", announced.to_json()).into_bytes()
    );
    let said = mesh.take_said();
    assert_eq!(said, vec![asked_for.clone()]);
    assert_eq!(
        said[0].to_string(),
        "📦 [RELAY] Block #7 was announced by 127.0.0.1; asking for it."
    );

    // A second node announces the same block. It is asked once the first
    // has had its four seconds and the block has not come, and that is
    // told too.
    assert!(send_frame(&second, &mesh.key, message.as_bytes()));
    second
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("a limit on the wait");
    let began = Instant::now();
    let asked = read_frame(&mut second).expect("the second node is asked");
    assert!(asked.payload.starts_with(b"BLOCK_REQUEST:"));
    assert!(
        began.elapsed() >= Duration::from_secs(3),
        "the second node was asked after {:?}, before the first had its turn",
        began.elapsed()
    );
    assert_eq!(mesh.take_said(), vec![asked_for]);
}

// Go: `runPeerDiscovery` forgets a node not heard from for 90 seconds and
// writes "Nothing heard from X for 90 seconds; ...".
#[test]
fn a_node_not_heard_from_for_ninety_seconds_is_told_when_it_is_forgotten() {
    let mesh = a_mesh();
    // A machine started less than a minute and a half ago has no such
    // moment yet: the test waits for it, so that it always asserts.
    let long_ago = loop {
        if let Some(moment) = Instant::now().checked_sub(Duration::from_secs(91)) {
            break moment;
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    mesh.note_heard_from("203.0.113.5:28080", long_ago);
    mesh.note_heard_from("203.0.113.6:28080", Instant::now());
    {
        // Nobody is asked: the round only waits its fifteen seconds and
        // then forgets.
        let mesh = mesh.clone();
        std::thread::spawn(move || mesh.keep_finding_nodes(Vec::new));
    }
    assert!(
        until(
            || mesh.heard_from() == vec!["203.0.113.6:28080".to_string()],
            Duration::from_secs(25)
        ),
        "the node was not forgotten: {:?}",
        mesh.heard_from()
    );
    let said = mesh.take_said();
    assert_eq!(
        said,
        vec![Said::NothingHeard {
            address: "203.0.113.5:28080".to_string()
        }]
    );
    assert_eq!(
        said[0].to_string(),
        "🔌 [NETWORK] Nothing heard from 203.0.113.5:28080 for 90 seconds; no longer sending to it until it is heard from again."
    );
}

// ---------------------------------------------------------------------------
// The limit on what is kept to be told
// ---------------------------------------------------------------------------

#[test]
fn what_the_owner_is_to_be_told_is_kept_to_a_thousand_things_the_newest() {
    let mesh = a_mesh();
    let told = SAID_KEPT as i64 + 76;
    for minute in 1..=told {
        mesh.note_frame_without_room_at("203.0.113.5", minute * NOT_KEPT_SAID_EVERY);
    }
    let said = mesh.take_said();
    assert_eq!(said.len(), SAID_KEPT);
    assert_eq!(said.first(), Some(&not_kept("203.0.113.5", 77)));
    assert_eq!(said.last(), Some(&not_kept("203.0.113.5", told)));
    // Once taken, nothing is kept.
    assert!(mesh.take_said().is_empty());
}

// ---------------------------------------------------------------------------
// A sudden end
// ---------------------------------------------------------------------------

#[test]
fn a_connection_whose_serving_ends_by_a_fault_gives_back_its_place_and_its_count() {
    let mesh = a_mesh();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    {
        let mesh = mesh.clone();
        std::thread::spawn(move || mesh.listen(listener));
    }
    let free_before = mesh.places_free();
    let far = TcpStream::connect(&address).expect("a connection to this machine");
    assert!(
        until(
            || mesh.connections_of("127.0.0.1") == 1,
            Duration::from_secs(5)
        ),
        "the connection was not let in"
    );
    assert_eq!(mesh.places_free(), free_before - 1);

    // The node fails while it answers this connection's hello. The hello is
    // padded past the size from which a message holds room, so that the
    // connection holds some of the strangers' room when it fails.
    mesh.node.fails_on_a_hello.store(true, Ordering::SeqCst);
    let mut padded = b"PEER_PING:DISCOVERY_REQUEST".to_vec();
    padded.resize(FRAME_COUNTED_OVER_BYTES + 4_000, b'x');
    assert!(send_frame(&far, &mesh.key, &padded));
    assert!(
        until(
            || mesh.connections_of("127.0.0.1") == 0,
            Duration::from_secs(10)
        ),
        "the address still counts {} connection(s) after its serving ended",
        mesh.connections_of("127.0.0.1")
    );
    assert_eq!(
        mesh.places_free(),
        free_before,
        "the place was not given back"
    );
    assert_eq!(
        mesh.strangers_room.held(),
        0,
        "the room the large message held was not given back"
    );
    assert!(mesh.strangers_room.by_address().is_empty());
    // The far end finds the connection closed.
    let mut far = far;
    far.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a limit on the wait");
    assert!(read_frame(&mut far).is_err());

    // The node goes on: the next connection is let in and served.
    mesh.node.fails_on_a_hello.store(false, Ordering::SeqCst);
    let mut next = TcpStream::connect(&address).expect("a connection to this machine");
    assert!(send_frame(&next, &mesh.key, b"PEER_PING:DISCOVERY_REQUEST"));
    next.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a limit on the wait");
    let answer = read_frame(&mut next).expect("the hello is answered");
    assert!(answer.payload.starts_with(b"PEER_LIST:"));
}

// Go: `runRelayUplink` calls `noteFrameWithoutRoom(farHost)` when
// `readFrameWithin` gives `errNoRoomForFrame`, and keeps the connection.
#[test]
fn a_large_message_that_finds_no_room_on_a_connection_this_node_opened_is_told() {
    let mesh = a_mesh();
    assert!(mesh.strangers_room.take(STRANGERS_ROOM_BYTES));
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let key = mesh.key.clone();
    std::thread::spawn(move || {
        let Ok((mut conn, _)) = listener.accept() else {
            return;
        };
        let _ = conn.set_read_timeout(Some(Duration::from_secs(10)));
        for _ in 0..3 {
            if read_frame(&mut conn).is_err() {
                return;
            }
        }
        // A message too large for the room that is left, then a small one.
        let mut frame = Vec::new();
        write_frame(&mut frame, &key, &vec![b'x'; 40_000]).expect("a frame");
        let _ = conn.write_all(&frame);
        send_frame(&conn, &key, b"RELAY_ACK:the far end");
        let _ = read_frame(&mut conn);
    });
    mesh.open_uplinks(std::slice::from_ref(&address));
    assert!(
        until(|| mesh.frames_without_room() == 1, Duration::from_secs(10)),
        "the message was not counted"
    );
    // The connection is kept: the message after it is read, and the far
    // end counts as pushing blocks.
    assert!(
        until(|| mesh.uplinks.live_count() == 1, Duration::from_secs(10)),
        "the connection was not kept"
    );
    assert_eq!(mesh.take_said()[0], not_kept("127.0.0.1", 1));
}

#[test]
fn a_connection_this_node_opened_is_noted_as_ended_when_its_serving_ends_by_a_fault() {
    let mesh = a_mesh();
    // The far end: it takes the call, reads what is sent, and answers the
    // hello with a list, signed for this network.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let key = mesh.key.clone();
    std::thread::spawn(move || {
        let Ok((mut conn, _)) = listener.accept() else {
            return;
        };
        let _ = conn.set_read_timeout(Some(Duration::from_secs(10)));
        for _ in 0..3 {
            if read_frame(&mut conn).is_err() {
                return;
            }
        }
        send_frame(&conn, &key, b"PEER_LIST:[]");
        // Held open until the near end lets go.
        let _ = read_frame(&mut conn);
    });

    mesh.node.fails_on_an_answer.store(true, Ordering::SeqCst);
    let opened = mesh.open_uplinks(std::slice::from_ref(&address));
    assert_eq!(opened, vec![address.clone()]);
    assert!(mesh.uplinks.open().contains(&address));
    // The serving fails on the far end's answer. The address is noted as
    // ended all the same, and is left alone for a while, like any node
    // whose connection broke.
    assert!(
        until(
            || !mesh.uplinks.open().contains(&address),
            Duration::from_secs(15)
        ),
        "the address still counts as open: it would never be called again"
    );
    // The far end had shown itself a node of this network (it answered
    // with a signed list), so the connection counts as one that connected
    // and ended early: the address is left alone for the wait of a node
    // that is not trusted, counted from about now. Were it treated as one
    // that never connected, or as one that lasted, the moment would be
    // elsewhere or not noted at all.
    let until = mesh
        .uplinks
        .retry_not_until(&address)
        .expect("the address is left alone for a while");
    let wait = Uplinks::retry_wait(false);
    let now = Instant::now();
    assert!(until > now, "the address is not left alone any more");
    assert!(
        until <= now + wait,
        "the address is left alone for longer than {wait:?}"
    );
    assert!(
        until + Duration::from_secs(30) > now + wait,
        "the address is left alone for far less than {wait:?}"
    );
    // The feed was never live, so it is not told as closed.
    assert!(
        !mesh
            .take_said()
            .iter()
            .any(|said| matches!(said, Said::FeedClosed { .. }))
    );
}

// Go: `runRelayUplink` says the feed is closed when the feed had been live,
// and counts a far end that answered as one that connected. Here a fault
// ends the serving, and both are still so.
#[test]
fn what_a_connection_this_node_opened_had_learned_is_kept_when_its_serving_ends_by_a_fault() {
    let mesh = a_mesh();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let key = mesh.key.clone();
    let (second_answer, to_send) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        // Two calls, one after the other.
        for _ in 0..2 {
            let Ok((mut conn, _)) = listener.accept() else {
                return;
            };
            let _ = conn.set_read_timeout(Some(Duration::from_secs(10)));
            for _ in 0..3 {
                if read_frame(&mut conn).is_err() {
                    return;
                }
            }
            send_frame(&conn, &key, b"RELAY_ACK:the far end");
            // The second answer comes when the test says so; by then the
            // node fails on an answer.
            if to_send.recv_timeout(Duration::from_secs(30)).is_err() {
                return;
            }
            send_frame(&conn, &key, b"RELAY_ACK:the far end");
            let _ = read_frame(&mut conn);
        }
    });

    let opened = mesh.open_uplinks(std::slice::from_ref(&address));
    assert_eq!(opened, vec![address.clone()]);
    assert!(
        until(|| mesh.uplinks.live_count() == 1, Duration::from_secs(10)),
        "the feed did not go live"
    );
    mesh.node.fails_on_an_answer.store(true, Ordering::SeqCst);
    second_answer.send(()).expect("the far end is waiting");
    assert!(
        until(
            || !mesh.uplinks.open().contains(&address),
            Duration::from_secs(15)
        ),
        "the address still counts as open"
    );
    let said = mesh.take_said();
    assert!(
        said.contains(&Said::FeedClosed {
            address: address.clone()
        }),
        "the feed was not told as closed: {said:?}"
    );
    let wait = Uplinks::retry_wait(false);
    let first_until = mesh
        .uplinks
        .retry_not_until(&address)
        .expect("the address is left alone for a while");
    assert!(first_until <= Instant::now() + wait);

    // The far end showed itself a node of this network, so this was an
    // early end and not a failure to connect: the next one, for a node that
    // is not trusted, is left alone for twice as long. (A failure to
    // connect is left alone for the same wait each time.)
    mesh.node.fails_on_an_answer.store(true, Ordering::SeqCst);
    let before = Instant::now();
    let second = {
        let (mesh, address) = (mesh.clone(), address.clone());
        std::thread::spawn(move || mesh.run_uplink(&address, "this node"))
    };
    second_answer.send(()).expect("the far end is waiting");
    // The serving ends by the fault, which comes out of `run_uplink`.
    assert!(second.join().is_err(), "the fault was not passed on");
    let second_until = mesh
        .uplinks
        .retry_not_until(&address)
        .expect("the address is left alone for a while");
    assert!(
        second_until >= before + wait * 2,
        "the second early end left the address alone for only {:?}",
        second_until.saturating_duration_since(before)
    );
}

// ---------------------------------------------------------------------------
// A port on every address of the machine
// ---------------------------------------------------------------------------

// Go: a node of a published network listens at `:PORT`, one socket for
// IPv4 and IPv6, and Go's library gives the address of a caller over IPv4
// as IPv4. Every count and every refusal is kept by that address. (In
// Rust such a caller arrives written inside an IPv6 address; taken as it
// comes, every IPv4 caller would share one count with all the others.)
#[test]
fn a_caller_over_ipv4_on_a_port_of_every_address_is_counted_by_its_ipv4_address() {
    let mesh = a_mesh();
    let listener = cvn_net::listen::listen_on("", 0).expect("a port on every address");
    let port = listener.local_addr().expect("its address").port();
    {
        let mesh = mesh.clone();
        std::thread::spawn(move || mesh.listen(listener));
    }
    let _far = TcpStream::connect(("127.0.0.1", port)).expect("a connection to this machine");
    assert!(
        until(
            || mesh.connections_of("127.0.0.1") == 1,
            Duration::from_secs(5)
        ),
        "the caller is not counted under 127.0.0.1"
    );
    assert_eq!(mesh.connections_of("::ffff:127.0.0.1"), 0);

    // What the owner is told of the caller names the same address. Here
    // the caller sends a message whose signature does not hold.
    let mut frame = Vec::new();
    write_frame(&mut frame, &mesh.key, b"PEER_PING:DISCOVERY_REQUEST").expect("a frame");
    *frame.last_mut().expect("a frame of some length") ^= 1;
    (&_far).write_all(&frame).expect("the message is sent");
    let told = std::cell::RefCell::new(Vec::new());
    let not_signed = Said::NotSigned {
        ip: "127.0.0.1".to_string(),
    };
    assert!(
        until(
            || {
                told.borrow_mut().extend(mesh.take_said());
                told.borrow().contains(&not_signed)
            },
            Duration::from_secs(10)
        ),
        "the owner was told {:?}",
        told.borrow()
    );
}
