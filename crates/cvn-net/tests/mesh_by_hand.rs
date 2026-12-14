//! The connections of a node, tried by hand.
//!
//! `mesh.rs` holds the connection code to conversations the Go program
//! recorded. Some of what that code does is not in those conversations: who
//! is let in, the allowance of messages, whom a block is sent to, how many
//! blocks are handed over on one call, and how other nodes are found. The
//! Go program could not be made to record these without a network of its
//! own, or reads the clock. Each test here was worked out by hand from the
//! Go code named beside it, in `gossip_mesh.go` unless another file is
//! named, and not from the Rust.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash};
use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::in_hand::BLOCKS_IN_HAND_PER_ADDRESS;
use cvn_net::line::Line;
use cvn_net::mesh::{
    HEARD_FROM_LASTS, MAX_PEER_MAP_CAPACITY, Mesh, PEER_LIST_DIALS_AT_MOST,
    wire_block_passes_the_first_look,
};
use cvn_net::moment::Moment;
use cvn_net::params::NetParams;
use cvn_net::relay::{
    ANNOUNCE_BLOCKS_OVER_BYTES, FRESH_CALLS_PER_MESSAGE, MAX_SUBSCRIBERS, MISSING_PARENT_WALK,
};
use cvn_net::standing::Standing;
use cvn_net::talk::Announcement;
use cvn_net::wire::{MessageKey, read_frame, send_frame, write_frame};

/// The rest of the node: a chain of made-up blocks, and a note of what
/// networking handed over.
#[derive(Default)]
struct TestNode {
    chain: Vec<Block>,
    private: bool,
    may_not_call: HashSet<String>,
    transfers: Mutex<usize>,
    blocks: Arc<Handed>,
}

/// The blocks handed to the node, each with the address it came from; and
/// an address whose blocks are held, each by the thread placing it, until
/// the test lets them go.
#[derive(Default)]
struct Handed {
    blocks: Mutex<Vec<(String, String)>>,
    placing: Mutex<HashMap<String, (usize, usize)>>,
    held_from: Mutex<Option<String>>,
    let_go: Condvar,
}

impl Handed {
    fn from(&self, address: &str) -> Vec<String> {
        let blocks = self.blocks.lock().expect("the list");
        blocks
            .iter()
            .filter(|(from, _)| from == address)
            .map(|(_, hash)| hash.clone())
            .collect()
    }

    /// The most blocks from one address that were being placed at once.
    fn most_at_once(&self, address: &str) -> usize {
        let placing = self.placing.lock().expect("the counts");
        placing.get(address).map_or(0, |(_, most)| *most)
    }

    fn let_go(&self) {
        *self.held_from.lock().expect("the address") = None;
        self.let_go.notify_all();
    }
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        match self.chain.last() {
            Some(newest) => (newest.height, newest.hash.clone()),
            None => (0, String::new()),
        }
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.chain.get(at))
            .cloned()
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
    fn block_arrived(&self, block: Block, from: &str) {
        let handed = &self.blocks;
        {
            let mut placing = handed.placing.lock().expect("the counts");
            let (now, most) = placing.entry(from.to_string()).or_default();
            *now += 1;
            *most = (*most).max(*now);
        }
        handed
            .blocks
            .lock()
            .expect("the list")
            .push((from.to_string(), block.hash));
        let mut held = handed.held_from.lock().expect("the address");
        while held.as_deref() == Some(from) {
            held = handed.let_go.wait(held).expect("the address");
        }
        drop(held);
        let mut placing = handed.placing.lock().expect("the counts");
        if let Some((now, _)) = placing.get_mut(from) {
            *now -= 1;
        }
    }
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {
        *self.transfers.lock().expect("the count") += 1;
    }
    fn is_private(&self) -> bool {
        self.private
    }
    fn may_call(&self, address: &str) -> bool {
        !self.may_not_call.contains(address)
    }
    fn hello(&self) -> String {
        "PEER_PING:DISCOVERY_REQUEST".to_string()
    }
    fn consider_calling_back(&self, _address: &str) {}
    fn peers_to_pass_on(&self, _heard_from: Vec<String>) -> Vec<String> {
        Vec::new()
    }
    fn note_answer_from(&self, _address: &str) {}
    fn note_peer_answered(&self, _address: &str, _listed: &[String]) {}
    fn is_trusted_address(&self, _address: &str) -> bool {
        false
    }
    fn remember_reachable_peer(&self, _address: &str) {}
    fn forget_cached_peer(&self, _address: &str) {}
}

fn hash(number: u64) -> String {
    format!("{number:064x}")
}

/// A chain of `count` made-up blocks, the first at height 0.
fn chain_of(count: usize) -> Vec<Block> {
    (0..count)
        .map(|height| Block {
            height: height as i64,
            hash: hash(height as u64 + 1),
            ..Block::default()
        })
        .collect()
}

fn mesh_of(node: TestNode, seeds: &[&str]) -> Arc<Mesh<TestNode>> {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    let network = Network::named_as_go("devnet").expect("the development network");
    Arc::new(Mesh::new(
        net,
        network,
        Arc::new(node),
        Standing::new(|_| false),
    ))
}

/// A node that listens on this machine, and the address it listens at.
fn listening(mesh: &Arc<Mesh<TestNode>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh.clone();
    std::thread::spawn(move || mesh.listen(listener));
    address
}

fn call(address: &str) -> TcpStream {
    TcpStream::connect(address).expect("a connection to this machine")
}

/// What comes down a connection in the next so many milliseconds: the
/// messages, and whether the other end hung up.
fn heard_within(conn: &mut TcpStream, millis: u64) -> (Vec<String>, bool) {
    let until = Instant::now() + Duration::from_millis(millis);
    let mut messages = Vec::new();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return (messages, false);
        }
        conn.set_read_timeout(Some(left)).expect("a time limit");
        match read_frame(conn) {
            Ok(frame) => messages.push(String::from_utf8_lossy(&frame.payload).into_owned()),
            Err(cvn_net::wire::FrameError::Io(
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock,
                _,
            )) => return (messages, false),
            Err(_) => return (messages, true),
        }
    }
}

/// Whether a hello sent down a connection is answered with a list.
fn answers_a_hello(conn: &mut TcpStream, key: &MessageKey) -> bool {
    send_frame(conn, key, b"PEER_PING:DISCOVERY_REQUEST");
    let (messages, _) = heard_within(conn, 400);
    messages
        .iter()
        .any(|message| message.starts_with("PEER_LIST:"))
}

// Go: `StartMeshNetwork` closes a connection when
// `currentActiveSlots >= maxConnectionsPerAddress` (2), and
// `decrementIPConnection` gives the count back when a connection ends.
#[test]
fn two_connections_from_one_address_are_served_and_the_third_is_turned_away() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let key = mesh.key.clone();
    let address = listening(&mesh);

    let mut first = call(&address);
    let mut second = call(&address);
    assert!(answers_a_hello(&mut first, &key), "the first connection");
    assert!(answers_a_hello(&mut second, &key), "the second connection");
    assert_eq!(mesh.connections_of("127.0.0.1"), 2);

    let mut third = call(&address);
    assert!(
        !answers_a_hello(&mut third, &key),
        "a third connection from one address was served"
    );
    assert_eq!(mesh.connections_of("127.0.0.1"), 2);

    // One of the two ends, and a newcomer is let in.
    first.shutdown(Shutdown::Both).expect("hung up");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(mesh.connections_of("127.0.0.1"), 1);
    let mut fourth = call(&address);
    assert!(
        answers_a_hello(&mut fourth, &key),
        "with one connection ended a newcomer was not let in"
    );
}

// Go: `StartMeshNetwork` closes a connection from an address in
// `MaliciousIPBlacklist` whose time has not run out, and
// `serveInboundConnection` leaves its loop when `peerIsBanned(remoteIP)`,
// so an address shut out while it is connected is heard no further.
#[test]
fn an_address_that_is_shut_out_is_not_let_in_and_one_shut_out_meanwhile_is_heard_no_further() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let key = mesh.key.clone();
    let address = listening(&mesh);

    let mut open = call(&address);
    assert!(answers_a_hello(&mut open, &key), "before it is shut out");
    mesh.ban("127.0.0.1", "for the test");
    send_frame(&open, &key, b"PEER_PING:DISCOVERY_REQUEST");
    let (messages, hung_up) = heard_within(&mut open, 500);
    assert!(
        messages.is_empty() && hung_up,
        "an address shut out while connected was still heard: {messages:?}, hung up {hung_up}"
    );

    let mut newcomer = call(&address);
    send_frame(&newcomer, &key, b"PEER_PING:DISCOVERY_REQUEST");
    let (messages, hung_up) = heard_within(&mut newcomer, 500);
    assert!(
        messages.is_empty() && hung_up,
        "an address that is shut out was let in: {messages:?}, hung up {hung_up}"
    );
}

// Go: `StartMeshNetwork` serves a seed without a place
// (`serveInboundConnection(conn, false)`), and gives anyone else one of the
// shared places (`takePooledPlace`), which is given back when it ends.
#[test]
fn a_seed_is_let_in_without_one_of_the_shared_places() {
    let seed = mesh_of(TestNode::default(), &["127.0.0.1"]);
    let key = seed.key.clone();
    let address = listening(&seed);
    let free = seed.places_free();
    let mut conn = call(&address);
    assert!(answers_a_hello(&mut conn, &key));
    assert_eq!(
        seed.places_free(),
        free,
        "a seed took one of the shared places"
    );

    let stranger = mesh_of(TestNode::default(), &[]);
    let address = listening(&stranger);
    let free = stranger.places_free();
    let mut conn = call(&address);
    assert!(answers_a_hello(&mut conn, &key));
    assert_eq!(
        stranger.places_free(),
        free - 1,
        "a node that is no seed holds a place"
    );
    conn.shutdown(Shutdown::Both).expect("hung up");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(stranger.places_free(), free, "the place was not given back");
}

// Go: `GetIPRateLimiter` gives an address 50 messages at once and 20 more a
// second, and `serveInboundConnection` passes over a message beyond that.
#[test]
fn fifty_messages_at_once_are_answered_and_the_rest_are_passed_over() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let key = mesh.key.clone();
    let address = listening(&mesh);
    let mut conn = call(&address);
    let began = Instant::now();
    for _ in 0..90 {
        send_frame(&conn, &key, b"PEER_PING:DISCOVERY_REQUEST");
    }
    let sent_in = began.elapsed();
    let (messages, hung_up) = heard_within(&mut conn, 400);
    // Fifty at once, and twenty for each second the sending and the
    // listening took.
    let most = 50 + ((sent_in.as_secs_f64() + 0.5) * 20.0).ceil() as usize;
    assert!(!hung_up, "the connection was closed");
    assert!(
        messages.len() >= 50 && messages.len() <= most && messages.len() < 90,
        "{} of 90 hellos were answered; 50 to {most} should be",
        messages.len()
    );
}

// Go: `transferLimiter := GetIPRateLimiter("transfers|" + who)`. Transfers
// have an allowance of their own, so that a burst of them does not have the
// next block, or any other message, passed over.
#[test]
fn transfers_have_an_allowance_of_their_own() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let key = mesh.key.clone();
    let address = listening(&mesh);
    let mut conn = call(&address);
    for _ in 0..90 {
        send_frame(&conn, &key, b"TX_BROADCAST:{}");
    }
    assert!(
        answers_a_hello(&mut conn, &key),
        "a hello after a burst of transfers was passed over"
    );
    std::thread::sleep(Duration::from_millis(300));
    let handed = *mesh.node.transfers.lock().expect("the count");
    assert!(
        (50..90).contains(&handed),
        "{handed} of 90 transfers were handed to the node; the allowance is 50 at once"
    );
}

// Go: `sendToNetwork` calls up at most `freshCallsPerMessage` (8) nodes, and
// passes over, before the count, a node that got the message down an open
// connection, one this node may not call, and one that is shut out.
#[test]
fn eight_nodes_are_called_up_and_none_that_was_reached_may_not_be_called_or_is_shut_out() {
    let reached_host = "10.0.0.10";
    let forbidden = "10.0.0.12:28080".to_string();
    let node = TestNode {
        may_not_call: HashSet::from([forbidden.clone()]),
        ..TestNode::default()
    };
    let mesh = mesh_of(node, &[]);
    let now = Instant::now();
    for number in 1..=14 {
        mesh.note_heard_from(&format!("10.0.0.{number}:28080"), now);
    }
    mesh.ban("10.0.0.11", "for the test");
    let reached = HashSet::from([reached_host.to_string()]);

    // In the order of the list, so that the count can be told. As text,
    // 10 to 14 come before 1 to 9. The three that are passed over are all
    // among the first eight, so each would be called were it not passed
    // over, and each is passed over before the count: eight are called
    // all the same.
    let called = mesh.whom_to_call(&reached, |list| list.sort());
    let numbered = |numbers: [u8; FRESH_CALLS_PER_MESSAGE]| {
        numbers.map(|number| format!("10.0.0.{number}:28080"))
    };
    assert_eq!(called, numbered([13, 14, 1, 2, 3, 4, 5, 6]));
    // The one that was reached is called when it was not reached.
    let all = mesh.whom_to_call(&HashSet::new(), |list| list.sort());
    assert_eq!(all, numbered([10, 13, 14, 1, 2, 3, 4, 5]));
}

// Go: a private node's seeds are always among those it may call up afresh,
// heard from or not (`sendToNetwork`, the block under `nodeIsPrivate()`).
#[test]
fn a_private_node_calls_its_seeds_though_it_has_not_heard_from_them() {
    let private = TestNode {
        private: true,
        ..TestNode::default()
    };
    let mesh = mesh_of(private, &["198.51.100.7", "198.51.100.8"]);
    mesh.note_heard_from("198.51.100.8:28080", Instant::now());
    let called = mesh.whom_to_call(&HashSet::new(), |list| list.sort());
    assert_eq!(
        called,
        ["198.51.100.7:28080", "198.51.100.8:28080"],
        "each seed once"
    );

    let public = mesh_of(TestNode::default(), &["198.51.100.7"]);
    assert!(
        public.whom_to_call(&HashSet::new(), |_| {}).is_empty(),
        "a public node calls only the nodes it has heard from"
    );
}

/// A node that was called with a block, and asks for blocks down the call.
struct Called {
    conn: TcpStream,
    key: MessageKey,
}

impl Called {
    /// Asks for the block at a height and says whether it was handed over.
    fn asks_for(&mut self, height: i64, within: u64) -> bool {
        let wanted = Announcement {
            height,
            hash: hash(height as u64 + 1),
        };
        send_frame(
            &self.conn,
            &self.key,
            format!("BLOCK_REQUEST:{}", wanted.to_json()).as_bytes(),
        );
        let (messages, _) = heard_within(&mut self.conn, within);
        messages
            .iter()
            .any(|message| message.starts_with("BLOCK_BROADCAST:"))
    }
}

/// Has a node with a chain of 40 blocks call another with its newest block,
/// and gives the node that was called.
fn called_with_a_block() -> Called {
    let node = TestNode {
        chain: chain_of(40),
        ..TestNode::default()
    };
    let mesh = mesh_of(node, &[]);
    let key = mesh.key.clone();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let newest = mesh.node.chain[39].clone();
    std::thread::spawn(move || {
        mesh.call_and_send(
            &address,
            &format!("BLOCK_BROADCAST:{}", newest.to_json()),
            "",
        );
    });
    let (mut conn, _) = listener.accept().expect("the call");
    let (messages, _) = heard_within(&mut conn, 500);
    assert_eq!(messages.len(), 1, "the block the call was made with");
    Called { conn, key }
}

// Go: `answerBlockRequestsOn` loops `for answered := 0; answered <=
// missingParentWalk;` (16), so seventeen blocks are handed over on one call
// and the eighteenth request is not answered.
#[test]
fn seventeen_blocks_are_handed_over_on_one_call_and_no_more() {
    let mut called = called_with_a_block();
    let most = MISSING_PARENT_WALK + 1;
    for nth in 1..=most {
        assert!(
            called.asks_for(39 - nth, 400),
            "block {nth} of {most} asked for was not handed over"
        );
    }
    assert!(
        !called.asks_for(39 - most - 1, 400),
        "an eighteenth block was handed over on one call"
    );
}

// Go: `until = time.Now().Add(blockFetchPatience)` after each request that
// was answered: the call is kept four seconds from then, not four seconds
// from its start.
#[test]
fn a_request_that_was_answered_earns_four_seconds_more() {
    let mut called = called_with_a_block();
    std::thread::sleep(Duration::from_millis(3000));
    assert!(called.asks_for(38, 400), "a request at three seconds");
    // Six seconds into the call, and three since the last request.
    std::thread::sleep(Duration::from_millis(2600));
    assert!(
        called.asks_for(37, 400),
        "a request three seconds after one that was answered was not answered"
    );
}

// Go: `askForPeers` greets at most `peerListDialsAtMost` (16) nodes of one
// list, only addresses at the network's own port, none it has heard from
// already, and none that begins "127.0.0.1".
#[test]
fn sixteen_nodes_of_a_list_are_greeted_and_none_already_heard_from() {
    // Twenty nodes on this machine, each at an address of its own and all
    // at one port, which is the network's port for this test.
    let first = TcpListener::bind("127.0.1.1:0").expect("a port on this machine");
    let port = first.local_addr().expect("its address").port();
    let mut listeners = vec![first];
    for number in 2..=20 {
        listeners
            .push(TcpListener::bind(format!("127.0.1.{number}:{port}")).expect("the same port"));
    }
    let greeted: Arc<Mutex<Vec<String>>> = Arc::default();
    for listener in listeners {
        let greeted = greeted.clone();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let mut heard = Vec::new();
                let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = conn.read_to_end(&mut heard);
                if !heard.is_empty() {
                    let at = listener.local_addr().expect("its address").to_string();
                    greeted.lock().expect("the list").push(at);
                }
            }
        });
    }

    let mut net = NetParams::devnet();
    net.gossip_port = port;
    let network = Network::named_as_go("devnet").expect("the development network");
    let mut mesh = Mesh::new(
        net,
        network,
        Arc::new(TestNode::default()),
        Standing::new(|_| false),
    );
    // The node is given a loopback address to live at, as one of several
    // nodes on one machine is. Any other node passes over an entry that
    // names a loopback address (number 40 in `PARITY.md`; see
    // `a_node_that_does_not_live_at_loopback_greets_no_loopback_address_of_a_list`).
    mesh.listen_host = "127.0.0.1".to_string();
    let mesh = Arc::new(mesh);
    let key = mesh.key.clone();
    // The first on the list is heard from already, the second is at
    // another port, the third is written twice.
    mesh.note_heard_from(&format!("127.0.1.1:{port}"), Instant::now());
    let mut list = vec![
        format!("\"127.0.1.1:{port}\""),
        format!("\"127.0.1.2:{}\"", port.wrapping_add(1)),
        format!("\"127.0.1.3:{port}\""),
        format!("\"127.0.1.3:{port}\""),
        "\"127.0.0.1:1\"".to_string(),
    ];
    for number in 4..=20 {
        list.push(format!("\"127.0.1.{number}:{port}\""));
    }
    let answer = format!("PEER_LIST:[{}]", list.join(","));

    let asked = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = asked.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        let (mut conn, _) = asked.accept().expect("the call");
        let _ = read_frame(&mut conn);
        send_frame(&conn, &key, answer.as_bytes());
        std::thread::sleep(Duration::from_millis(200));
    });
    mesh.ask_for_peers(&address);
    std::thread::sleep(Duration::from_millis(2500));

    let mut greeted = greeted.lock().expect("the list").clone();
    greeted.sort();
    assert_eq!(
        greeted.len(),
        PEER_LIST_DIALS_AT_MOST,
        "the nodes greeted: {greeted:?}"
    );
    assert!(
        !greeted.contains(&format!("127.0.1.1:{port}")),
        "a node already heard from was greeted"
    );
    assert!(
        !greeted.contains(&format!("127.0.1.2:{port}")),
        "a node listed at another port was greeted at this one"
    );
    // The third, and the fourth to the eighteenth: sixteen in the order of
    // the list.
    assert!(greeted.contains(&format!("127.0.1.18:{port}")));
    assert!(!greeted.contains(&format!("127.0.1.19:{port}")));
}

// Go: `askForPeers` leaves out only an entry that begins "127.0.0.1", so an
// entry that names any other loopback address is greeted, though the same
// address is never remembered as a known node (number 40 in `PARITY.md`).
// That is mended in the Rust program: only a node that was given a loopback
// address to live at, one of several on one machine, greets a loopback
// address of a list.
//
// By hand: the list names two nodes on this machine, 127.77.40.1 and
// 127.77.40.2, and both listen. A node with no address to live at greets
// neither. A node that lives at 127.0.0.1 greets both.
#[test]
fn a_node_that_does_not_live_at_loopback_greets_no_loopback_address_of_a_list() {
    for (listen_host, want) in [("", 0), ("127.0.0.1", 2)] {
        let first = TcpListener::bind("127.77.40.1:0").expect("a port on this machine");
        let port = first.local_addr().expect("its address").port();
        let second = TcpListener::bind(format!("127.77.40.2:{port}")).expect("the same port");
        let greeted: Arc<Mutex<Vec<String>>> = Arc::default();
        for listener in [first, second] {
            let greeted = greeted.clone();
            std::thread::spawn(move || {
                if let Ok((mut conn, _)) = listener.accept() {
                    let mut heard = Vec::new();
                    let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = conn.read_to_end(&mut heard);
                    if !heard.is_empty() {
                        let at = listener.local_addr().expect("its address").to_string();
                        greeted.lock().expect("the list").push(at);
                    }
                }
            });
        }

        let mut net = NetParams::devnet();
        net.gossip_port = port;
        let network = Network::named_as_go("devnet").expect("the development network");
        let mut mesh = Mesh::new(
            net,
            network,
            Arc::new(TestNode::default()),
            Standing::new(|_| false),
        );
        mesh.listen_host = listen_host.to_string();
        let mesh = Arc::new(mesh);
        assert_eq!(mesh.lives_at_loopback(), !listen_host.is_empty());
        let key = mesh.key.clone();
        let answer = format!("PEER_LIST:[\"127.77.40.1:{port}\",\"[::ffff:127.77.40.2]:{port}\"]");
        let asked = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let address = asked.local_addr().expect("its address").to_string();
        std::thread::spawn(move || {
            let (mut conn, _) = asked.accept().expect("the call");
            let _ = read_frame(&mut conn);
            send_frame(&conn, &key, answer.as_bytes());
            std::thread::sleep(Duration::from_millis(200));
        });
        mesh.ask_for_peers(&address);

        // Whoever is greeted is greeted at once, on a thread of its own.
        let waited_from = Instant::now();
        while greeted.lock().expect("the list").len() < 2
            && waited_from.elapsed() < Duration::from_millis(if want == 0 { 700 } else { 5000 })
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut greeted = greeted.lock().expect("the list").clone();
        greeted.sort();
        let all = [format!("127.77.40.1:{port}"), format!("127.77.40.2:{port}")];
        assert_eq!(
            greeted,
            all[..want],
            "a node that lives at {listen_host:?} greeted these of the list"
        );
    }
}

// Go: `noteHeardFrom` keeps `MaxPeerMapCapacity` (200) nodes. When the list
// is full the one heard from longest ago gives way, but never a seed; and
// when every node on a full list is a seed the newcomer is not listed.
#[test]
fn two_hundred_nodes_heard_from_are_kept_and_a_seed_never_gives_way() {
    let mesh = mesh_of(TestNode::default(), &["10.9.0.1"]);
    let base = Instant::now();
    let at = |number: u64| base + Duration::from_millis(number);
    // The seed is heard from first, so it is the oldest on the list.
    mesh.note_heard_from("10.9.0.1:28080", at(0));
    for number in 1..MAX_PEER_MAP_CAPACITY as u64 {
        mesh.note_heard_from(
            &format!("10.1.{}.{}:28080", number / 250, number % 250),
            at(number),
        );
    }
    assert_eq!(mesh.heard_from().len(), 200, "200 are kept");

    mesh.note_heard_from("10.2.0.1:28080", at(500));
    let heard = mesh.heard_from();
    assert_eq!(heard.len(), 200, "the list does not grow");
    assert!(
        heard.contains(&"10.2.0.1:28080".to_string()),
        "the newcomer"
    );
    assert!(
        heard.contains(&"10.9.0.1:28080".to_string()),
        "the seed stays"
    );
    assert!(
        !heard.contains(&"10.1.0.1:28080".to_string()),
        "the oldest that is no seed gave way"
    );
    // One heard from again keeps its place and nobody gives way.
    mesh.note_heard_from("10.1.0.2:28080", at(600));
    assert_eq!(mesh.heard_from().len(), 200);
    assert!(mesh.heard_from().contains(&"10.1.0.2:28080".to_string()));

    // A list full of seeds takes nobody else.
    let seeds: Vec<String> = (0..200)
        .map(|n| format!("10.8.{}.{}", n / 250, n % 250))
        .collect();
    let names: Vec<&str> = seeds.iter().map(String::as_str).collect();
    let all_seeds = mesh_of(TestNode::default(), &names);
    for seed in &seeds {
        all_seeds.note_heard_from(&format!("{seed}:28080"), base);
    }
    all_seeds.note_heard_from("10.2.0.1:28080", at(1));
    assert_eq!(all_seeds.heard_from().len(), 200);
    assert!(
        !all_seeds
            .heard_from()
            .contains(&"10.2.0.1:28080".to_string())
    );
}

// Go: `runPeerDiscovery` forgets a node when
// `time.Since(lastSeen) > (90 * time.Second)`. Exactly 90 seconds is not
// more.
#[test]
fn a_node_is_forgotten_a_nanosecond_after_ninety_seconds_and_not_before() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let base = Instant::now();
    mesh.note_heard_from("10.0.0.1:28080", base);
    mesh.note_heard_from("10.0.0.2:28080", base + Duration::from_nanos(1));
    assert!(
        mesh.forget_the_silent(base + HEARD_FROM_LASTS).is_empty(),
        "at exactly 90 seconds nobody is forgotten"
    );
    assert_eq!(
        mesh.forget_the_silent(base + HEARD_FROM_LASTS + Duration::from_nanos(1)),
        ["10.0.0.1:28080"],
        "a nanosecond later the one heard from first is"
    );
    assert_eq!(mesh.heard_from(), ["10.0.0.2:28080"]);
}

/// A connection this node opened, noted as one a block goes down, and its
/// far end.
fn uplink(mesh: &Arc<Mesh<TestNode>>, host: &str, announces: bool) -> TcpStream {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let near = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (far, _) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    mesh.relay.register_uplink(&line, host);
    if announces {
        mesh.relay.note_connection_announces(line.id());
    }
    far
}

/// A made-up block whose message, as it is sent, is exactly so many bytes.
fn block_sent_in(bytes: usize) -> Block {
    let mut block = Block {
        height: 7,
        hash: hash(7),
        ..Block::default()
    };
    let bare = format!("BLOCK_BROADCAST:{}", block.to_json()).len();
    block.guard_matrix = "a".repeat(bytes - bare);
    assert_eq!(format!("BLOCK_BROADCAST:{}", block.to_json()).len(), bytes);
    block
}

// Go: `BroadcastNewBlock` passes a block on once (`rememberBlockPassedOn`),
// and announces it when `len(payload) > announceBlocksOverBytes` (16,384)
// to the connections that understand announcements.
#[test]
fn a_block_is_passed_on_once_and_announced_only_when_it_is_over_the_size() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let mut understands = uplink(&mesh, "10.0.0.1", true);
    let mut plain = uplink(&mesh, "10.0.0.2", false);

    // Exactly at the size: sent whole to both.
    let at_the_size = block_sent_in(ANNOUNCE_BLOCKS_OVER_BYTES);
    mesh.broadcast_block(&at_the_size);
    for (what, conn) in [("understands", &mut understands), ("plain", &mut plain)] {
        let (messages, _) = heard_within(conn, 400);
        assert_eq!(messages.len(), 1, "{what}: one message");
        assert!(
            messages[0].starts_with("BLOCK_BROADCAST:"),
            "{what}: a block of exactly the size was not sent whole"
        );
    }
    // The same block again goes to nobody.
    mesh.broadcast_block(&at_the_size);
    let (messages, _) = heard_within(&mut plain, 300);
    assert!(messages.is_empty(), "a block was passed on a second time");

    // One byte over: announced to the one that understands, whole to the
    // other.
    let mut over = block_sent_in(ANNOUNCE_BLOCKS_OVER_BYTES + 1);
    over.hash = hash(8);
    mesh.broadcast_block(&over);
    let (messages, _) = heard_within(&mut understands, 400);
    assert_eq!(
        messages,
        [format!(
            "BLOCK_ANNOUNCE:{}",
            Announcement {
                height: 7,
                hash: hash(8)
            }
            .to_json()
        )],
        "a block over the size was not announced"
    );
    let (messages, _) = heard_within(&mut plain, 400);
    assert!(
        messages.len() == 1 && messages[0].starts_with("BLOCK_BROADCAST:"),
        "a node that does not understand announcements was not sent the block whole"
    );
}

// ---------------------------------------------------------------------------
// What faults put in on purpose showed no test tried
// ---------------------------------------------------------------------------

/// A block that has all the first look asks: a sound shape, an identifier
/// that is its own, and the least difficulty there is.
fn block_for_the_first_look(network: &Network, height: i64) -> Block {
    let mut block = Block {
        version: 1,
        height,
        timestamp: 1_800_000_000,
        prev_hash: hash(77),
        difficulty: network.min_difficulty_at(height),
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    };
    block.hash = block_hash(network, &block);
    block
}

/// The same block with something changed, and its identifier worked out
/// again so that it is still its own.
fn changed(network: &Network, block: &Block, change: impl FnOnce(&mut Block)) -> Block {
    let mut other = block.clone();
    change(&mut other);
    other.hash = block_hash(network, &other);
    other
}

// Go: `VerifyIncomingWireBlock` (`security_harness.go`) begins with
// `if b.Index <= 0 { return false }`, and then refuses a block that
// `checkBlockFormat` refuses.
#[test]
fn the_first_look_turns_away_the_first_block_and_a_block_of_the_wrong_shape() {
    let network = Network::named_as_go("devnet").expect("the development network");
    let sound = block_for_the_first_look(&network, 5);
    assert!(
        wire_block_passes_the_first_look(&network, &sound),
        "set-up: a sound block does not pass"
    );
    // The network's own first block has its own identifier and the work it
    // claims, and its shape is not looked at. Only its height turns it away.
    assert!(
        !wire_block_passes_the_first_look(&network, &network.genesis_block()),
        "the first block was taken from the network"
    );
    // On the two networks there are, the check of the work turns a block at
    // height nought away as well, since the first block is not mined. That
    // check is not made where blocks are mined with RandomX. So the height
    // alone is tried on a made-up network that names RandomX from the first
    // block on: there a block at height nought has everything else.
    let mut from_the_first = network.clone();
    for era in &mut from_the_first.pow_schedule {
        era.from_height = 0;
    }
    assert!(
        wire_block_passes_the_first_look(
            &from_the_first,
            &block_for_the_first_look(&from_the_first, 1)
        ),
        "set-up: a sound block does not pass on the made-up network"
    );
    assert!(
        !wire_block_passes_the_first_look(
            &from_the_first,
            &block_for_the_first_look(&from_the_first, 0)
        ),
        "a block at the height of the first block passed the first look"
    );
    for (what, odd) in [
        (
            "a version that is not known",
            changed(&network, &sound, |block| block.version = 2),
        ),
        (
            "a nonce below nought",
            changed(&network, &sound, |block| block.nonce = -1),
        ),
        (
            "a text in the header",
            changed(&network, &sound, |block| block.guard_matrix = "x".into()),
        ),
        (
            "an uncle",
            changed(&network, &sound, |block| {
                block.uncle_miner = "SOMEONE".into()
            }),
        ),
        (
            "a parent that is no identifier",
            changed(&network, &sound, |block| block.prev_hash = "short".into()),
        ),
    ] {
        assert!(
            !wire_block_passes_the_first_look(&network, &odd),
            "a block with {what} passed the first look"
        );
    }
}

// Go: `StartMeshNetwork` closes a connection from an address that is shut
// out as soon as it is accepted, before a place is taken for it.
#[test]
fn a_connection_from_an_address_that_is_shut_out_is_turned_away_at_the_door() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    // Whether a connection is let in, and its far end, kept so that the
    // connection stays open.
    let knock = || -> (bool, TcpStream) {
        let far = call(&address);
        let (near, _) = listener.accept().expect("the other end");
        (mesh.let_in(near), far)
    };

    let (taken, _first) = knock();
    assert!(taken, "set-up: a connection is let in");
    let free = mesh.places_free();
    mesh.ban("127.0.0.1", "for the test");
    let (taken, _second) = knock();
    assert!(!taken, "an address that is shut out was let in");
    assert_eq!(mesh.places_free(), free, "and it was given a place");
    assert_eq!(mesh.connections_of("127.0.0.1"), 1);
}

/// A connection the node serves as one that another node opened, with the
/// node's own end of it, so that a test can ask what is noted of it.
fn served(mesh: &Arc<Mesh<TestNode>>) -> (Arc<Line>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let far = call(&listener.local_addr().expect("its address").to_string());
    let (near, remote) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    let (mesh, serving) = (mesh.clone(), line.clone());
    std::thread::spawn(move || mesh.serve_inbound(serving, remote, false));
    (line, far)
}

// Go: `serveInboundConnection` notes that a connection answers questions
// `if saysFeature(message, featureAsk)`: the word alone between commas.
#[test]
fn a_connection_answers_questions_only_when_ask_is_said_as_a_whole_word() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let key = mesh.key.clone();
    let (line, mut far) = served(&mesh);

    send_frame(&far, &key, b"RELAY_FEATURES:announce,task");
    // The answer shows that the message has been dealt with.
    let (messages, _) = heard_within(&mut far, 400);
    assert_eq!(messages, ["RELAY_FEATURES:announce"]);
    assert!(
        !mesh.asks.answers_questions(line.id()),
        "\"task\" was taken for \"ask\""
    );

    send_frame(&far, &key, b"RELAY_FEATURES:announce, ask");
    assert!(answers_a_hello(&mut far, &key), "the connection is open");
    assert!(
        mesh.asks.answers_questions(line.id()),
        "a connection that said \"ask\" is not noted as answering questions"
    );
}

// Go: `serveInboundConnection` calls `noteBlockSender(conn, remoteIP, block)`
// for a block that passed the first look, and `noteBlockSender`
// (`chain_ask.go`) makes a source of a sender that said it answers
// questions and sent a block this node does not hold.
#[test]
fn a_node_that_answers_questions_and_sends_a_new_block_may_be_asked_down_its_connection() {
    let node = || TestNode {
        chain: chain_of(1),
        ..TestNode::default()
    };
    let network = Network::named_as_go("devnet").expect("the development network");
    let block = block_for_the_first_look(&network, 1);
    let message = format!("BLOCK_BROADCAST:{}", block.to_json());

    // One that did not say it answers questions is no source.
    let silent = mesh_of(node(), &[]);
    let key = silent.key.clone();
    let (_line, mut far) = served(&silent);
    send_frame(&far, &key, message.as_bytes());
    assert!(answers_a_hello(&mut far, &key), "the connection is open");
    assert_eq!(silent.asks.sources_in_order(), Vec::<String>::new());

    let mesh = mesh_of(node(), &[]);
    let (_line, mut far) = served(&mesh);
    send_frame(&far, &key, b"RELAY_FEATURES:ask");
    send_frame(&far, &key, message.as_bytes());
    assert!(answers_a_hello(&mut far, &key), "the connection is open");
    assert_eq!(
        mesh.asks.sources_in_order(),
        ["wire://127.0.0.1"],
        "the sender of a block this node did not hold is not one to ask"
    );
}

// Go: `followAnnouncedBlock` (`block_relay.go`) has
// `preferred := hasGoodRecord(from) || isSeedKey(from)`, and one that is
// preferred goes to the front of those waiting to be asked.
#[test]
fn a_seed_that_announces_a_block_is_asked_before_the_others() {
    let mesh = mesh_of(TestNode::default(), &["203.0.113.5"]);
    let line = || {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let far = call(&listener.local_addr().expect("its address").to_string());
        let (near, _) = listener.accept().expect("the other end");
        (Line::open(near, &mesh.key), far)
    };
    let (first, _first_far) = line();
    let (stranger, _stranger_far) = line();
    let (seed, _seed_far) = line();
    let wanted = Announcement {
        height: 5,
        hash: hash(500),
    };
    let now = Instant::now();
    mesh.follow_at(&first, "10.0.0.1", &wanted, now); // asked at once
    mesh.follow_at(&stranger, "10.0.0.2", &wanted, now);
    mesh.follow_at(&seed, "203.0.113.5", &wanted, now);

    let waiting: Vec<String> = mesh
        .relay
        .followed(&wanted.hash)
        .expect("a block that is followed")
        .waiting
        .into_iter()
        .map(|(from, _)| from)
        .collect();
    assert_eq!(
        waiting,
        ["203.0.113.5", "10.0.0.2"],
        "the seed is not the next to be asked"
    );
}

// ---------------------------------------------------------------------------
// A message that comes a byte at a time
// ---------------------------------------------------------------------------

/// One signed message, as the bytes that go down a connection.
fn frame_of(key: &MessageKey, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_frame(&mut bytes, key, payload).expect("a frame");
    bytes
}

/// Sends bytes down a connection one at a time, with a pause before each,
/// for as long as the connection takes them.
fn trickle(conn: &TcpStream, bytes: Vec<u8>, pause: Duration) {
    let mut conn = conn.try_clone().expect("a second handle");
    std::thread::spawn(move || {
        for byte in bytes {
            std::thread::sleep(pause);
            if conn.write_all(&[byte]).is_err() {
                return;
            }
        }
    });
}

/// How long it takes until the other end hangs up, or nothing if it has not
/// by the end of `limit`. Whatever it sends meanwhile is read and dropped.
fn hangs_up_within(conn: &mut TcpStream, limit: Duration) -> Option<Duration> {
    let began = Instant::now();
    let mut dropped = [0u8; 4096];
    loop {
        let left = limit.saturating_sub(began.elapsed());
        if left.is_zero() {
            return None;
        }
        conn.set_read_timeout(Some(left)).expect("a time limit");
        match conn.read(&mut dropped) {
            Ok(0) => return Some(began.elapsed()),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                return None;
            }
            Err(_) => return Some(began.elapsed()),
        }
    }
}

// Go: `answerBlockRequestsOn` sets `conn.SetReadDeadline(until)` and reads.
// That is one moment for the whole of a message, so a far end that sends a
// message a byte at a time does not keep the call: it ends four seconds
// after the block went, with the message 63 bytes long and three of them
// sent each second.
#[test]
fn a_call_with_a_block_is_not_kept_by_a_message_sent_a_byte_at_a_time() {
    let mut called = called_with_a_block();
    let hello = frame_of(&called.key, b"PEER_PING:DISCOVERY_REQUEST");
    assert_eq!(hello.len(), 4 + 32 + 27);
    trickle(&called.conn, hello, Duration::from_millis(300));
    let ended = hangs_up_within(&mut called.conn, Duration::from_secs(12));
    assert!(
        ended.is_some_and(|after| after <= Duration::from_millis(5500)),
        "the call was kept for {ended:?} by a message that came a byte at a time; four seconds is its time"
    );
}

// Go: `askPeer` sets `conn.SetReadDeadline(time.Now().Add(4 * time.Second))`
// and reads the list. A list that has not come whole by then is no answer.
#[test]
fn a_list_that_comes_a_byte_at_a_time_is_waited_for_four_seconds_and_no_longer() {
    let asker = mesh_of(TestNode::default(), &[]);
    let key = asker.key.clone();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().expect("the call");
        let (hellos, _) = heard_within(&mut conn, 2000);
        assert_eq!(hellos.len(), 1, "the hello");
        // 48 bytes, three each second: sixteen seconds.
        trickle(
            &conn,
            frame_of(&key, b"PEER_LIST:[]"),
            Duration::from_millis(300),
        );
        std::thread::sleep(Duration::from_secs(20));
    });

    let began = Instant::now();
    let answer = asker.ask_peer(&address);
    let took = began.elapsed();
    assert_eq!(answer, None, "a list that had not come whole was read");
    assert!(
        took >= Duration::from_millis(3500) && took <= Duration::from_millis(7000),
        "the list was waited for {took:?}; four seconds is its time"
    );
    assert!(asker.heard_from().is_empty());
}

// Go: `serveInboundConnection` sets
// `conn.SetReadDeadline(time.Now().Add(DefaultReadTimeout))` (30 seconds)
// before each message and reads it. A message that has not come whole by
// then ends the connection, however steadily its bytes arrive. This test
// takes those thirty seconds.
#[test]
fn a_connection_whose_message_takes_more_than_thirty_seconds_to_come_is_closed() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let key = mesh.key.clone();
    let (_line, mut far) = served(&mesh);
    assert!(answers_a_hello(&mut far, &key), "set-up: it is served");

    // 63 bytes, one each second.
    trickle(
        &far,
        frame_of(&key, b"PEER_PING:DISCOVERY_REQUEST"),
        Duration::from_secs(1),
    );
    let ended = hangs_up_within(&mut far, Duration::from_secs(45));
    assert!(
        ended.is_some_and(
            |after| after >= Duration::from_secs(28) && after <= Duration::from_secs(34)
        ),
        "a connection whose message came a byte each second ended after {ended:?}; thirty seconds is its time"
    );
}

// Go: `dialPeer` (`listen_host.go`) calls through Go's own dialler, which
// tries each address a name stands for until one answers. The name
// "localhost" stands for this machine twice over, once in each kind of
// address, so a node that listens at only one of the two is reached only
// if both are tried. Which comes first is the machine's to say, so both
// are tried here, each by itself.
#[test]
fn a_call_to_a_name_tries_every_address_the_name_stands_for() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let mut tried = 0;
    for only_at in ["127.0.0.1:0", "[::1]:0"] {
        // A machine without the newer kind of address has nothing to try.
        let Ok(listener) = TcpListener::bind(only_at) else {
            continue;
        };
        tried += 1;
        let port = listener.local_addr().expect("its address").port();
        assert!(
            mesh.dial(&format!("localhost:{port}"), Duration::from_secs(3))
                .is_some(),
            "a node that listens at {only_at} only was not reached by name"
        );
    }
    assert!(tried >= 1, "nothing could be listened at");
}

// Go: `askPeer` begins by returning for an address that is shut out
// (`peerIsBanned(hostOfAddress(peer))`), before it calls.
#[test]
fn a_node_that_is_shut_out_is_not_asked_whom_it_knows() {
    let asker = mesh_of(TestNode::default(), &[]);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    asker.ban("127.0.0.1", "for the test");

    assert_eq!(asker.ask_peer(&address), None);
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    assert!(
        listener.accept().is_err(),
        "a node that is shut out was called all the same"
    );
}

// Not the Go program's (see `relay_at_the_limits.rs`, "A place among those
// blocks are pushed to"). Over real connections: a node whose places are
// all taken says so to one that asked and said it understands, says
// nothing new to one that did not, and says when a place is its own.
#[test]
fn a_node_with_no_place_left_says_so_to_one_that_understands_and_to_no_other() {
    let mesh = mesh_of(TestNode::default(), &[]);
    let address = listening(&mesh);
    let key = mesh.key.clone();
    let mut holding = Vec::new();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let at = listener.local_addr().expect("its address");
    for _ in 0..MAX_SUBSCRIBERS {
        let far = TcpStream::connect(at).expect("a connection to this machine");
        let (near, _) = listener.accept().expect("the other end");
        let line = Line::open(near, &key);
        assert!(mesh.relay.register_subscriber(&line, "203.0.113.9"));
        holding.push((line, far));
    }

    let mut understands = TcpStream::connect(&address).expect("a connection to the node");
    send_frame(&understands, &key, b"RELAY_SUBSCRIBE:a-late-node");
    send_frame(&understands, &key, b"RELAY_FEATURES:announce,ask,place");
    let (heard, _) = heard_within(&mut understands, 600);
    assert!(
        heard
            .iter()
            .any(|message| message.starts_with("RELAY_ACK:")),
        "it is still answered as before: {heard:?}"
    );
    assert_eq!(
        heard
            .iter()
            .filter(|message| *message == "RELAY_PLACE:none")
            .count(),
        1,
        "it was not told that it has no place: {heard:?}"
    );
    // It is told before anything else that follows the answer, so that it
    // need not take the connection for a feed even for a moment.
    let answer = heard
        .iter()
        .position(|message| message.starts_with("RELAY_ACK:"))
        .expect("the answer");
    assert_eq!(
        heard.get(answer + 1).map(String::as_str),
        Some("RELAY_PLACE:none"),
        "something came between the answer and the word: {heard:?}"
    );

    // A program that does not say it understands is told nothing new.
    let mut older = TcpStream::connect(&address).expect("a second connection");
    send_frame(&older, &key, b"RELAY_SUBSCRIBE:an-older-node");
    send_frame(&older, &key, b"RELAY_FEATURES:announce,ask");
    let (heard, _) = heard_within(&mut older, 600);
    assert!(
        !heard
            .iter()
            .any(|message| message.starts_with("RELAY_PLACE:")),
        "{heard:?}"
    );

    // A place comes free. It asks again, and is told the place is its own.
    mesh.relay.unregister_subscriber(holding[0].0.id());
    send_frame(&understands, &key, b"RELAY_SUBSCRIBE:a-late-node");
    let (heard, _) = heard_within(&mut understands, 600);
    assert!(
        heard.iter().any(|message| message == "RELAY_PLACE:held"),
        "{heard:?}"
    );
}

/// A connection to a node, made from one of this machine's own addresses
/// that the test names, so that the node sees callers at many addresses.
fn call_from(from: &str, to: &str) -> TcpStream {
    let to: std::net::SocketAddr = to.parse().expect("the node's address");
    let from: std::net::SocketAddr = format!("{from}:0")
        .parse()
        .expect("an address to call from");
    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .expect("a socket");
    socket
        .bind(&from.into())
        .expect("one of this machine's addresses");
    // Without a time limit of the test's own: a node that hangs up at
    // once has been seen to make the wait for the connection fail.
    socket
        .connect(&to.into())
        .expect("a connection to the node");
    socket.into()
}

// Not the Go program's. Found by the third round of outside review, part
// R11, C-02 (see `relay_at_the_limits.rs`). Over real connections: with
// all 256 places taken, a node with a good record that asks to be pushed
// blocks is given the place of one without, and that one is told
// `RELAY_PLACE:none`, so that it looks for newer blocks itself. A seed
// does not make way, good record or none, and a caller without a good
// record is given nobody's place.
#[test]
fn a_node_with_a_good_record_takes_the_subscriber_place_of_one_without_which_is_told_so() {
    let mesh = mesh_of(TestNode::default(), &["198.51.100.7"]);
    let address = listening(&mesh);
    let key = mesh.key.clone();
    for host in ["203.0.113.9", "127.9.9.9"] {
        mesh.standing
            .lock()
            .expect("the table of addresses")
            .note_good_block_from(host, Moment::now());
    }
    let asks = |conn: &mut TcpStream, name: &str| {
        send_frame(conn, &key, format!("RELAY_SUBSCRIBE:{name}").as_bytes());
        send_frame(conn, &key, b"RELAY_FEATURES:announce,ask,place");
        heard_within(conn, 600).0
    };
    let pushed_to = || mesh.relay.over_open_connections("a block", "", |_| false).0;

    // The first place: a caller without a good record.
    let mut without = call_from("127.9.0.1", &address);
    let heard = asks(&mut without, "one-without-a-record");
    assert!(
        heard
            .iter()
            .any(|message| message.starts_with("RELAY_ACK:"))
            && !heard
                .iter()
                .any(|message| message.starts_with("RELAY_PLACE:")),
        "set-up: {heard:?}"
    );
    // The second: a seed, which has no good record either. The other 254:
    // an address that has one.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let at = listener.local_addr().expect("its address");
    let mut holding = Vec::new();
    for place in 1..MAX_SUBSCRIBERS {
        let far = TcpStream::connect(at).expect("a connection to this machine");
        let (near, _) = listener.accept().expect("the other end");
        let line = Line::open(near, &key);
        let host = if place == 1 {
            "198.51.100.7"
        } else {
            "203.0.113.9"
        };
        assert!(mesh.relay.register_subscriber(&line, host));
        holding.push((line, far));
    }

    // A caller without a good record is given nobody's place, as before.
    let mut stranger = call_from("127.9.0.2", &address);
    let heard = asks(&mut stranger, "a-stranger");
    assert!(
        heard.iter().any(|message| message == "RELAY_PLACE:none"),
        "{heard:?}"
    );
    assert!(pushed_to().contains("127.9.0.1"));

    // One with a good record is given the place of the only one that has
    // none and is no seed.
    let mut pool = call_from("127.9.9.9", &address);
    let heard = asks(&mut pool, "a-pool");
    assert!(
        heard
            .iter()
            .any(|message| message.starts_with("RELAY_ACK:")),
        "{heard:?}"
    );
    assert!(
        !heard.iter().any(|message| message == "RELAY_PLACE:none"),
        "a node with a good record was told there is no place for it: {heard:?}"
    );
    let now = pushed_to();
    assert!(now.contains("127.9.9.9"), "it is pushed no blocks");
    assert!(
        !now.contains("127.9.0.1"),
        "the one that made way is still pushed blocks"
    );
    assert!(now.contains("198.51.100.7"), "a seed made way");
    let (heard, hung_up) = heard_within(&mut without, 600);
    assert_eq!(
        heard,
        ["RELAY_PLACE:none"],
        "the one that made way was not told so"
    );
    assert!(!hung_up, "its connection was closed");

    // It asks again with its next hello: answered, no place, and not told
    // a second time.
    send_frame(&without, &key, b"RELAY_SUBSCRIBE:one-without-a-record");
    let (heard, _) = heard_within(&mut without, 600);
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert!(heard[0].starts_with("RELAY_ACK:"), "{heard:?}");
    assert!(pushed_to().contains("127.9.9.9"));

    // A second node with a good record: only the seed has none now, and
    // it does not make way.
    mesh.standing
        .lock()
        .expect("the table of addresses")
        .note_good_block_from("127.9.9.8", Moment::now());
    let mut another = call_from("127.9.9.8", &address);
    let heard = asks(&mut another, "another-pool");
    assert!(
        heard.iter().any(|message| message == "RELAY_PLACE:none"),
        "{heard:?}"
    );
    assert!(pushed_to().contains("198.51.100.7"), "a seed made way");
}

// Not the Go program's. Found by the third round of outside review, part R13,
// N-12: every block that came whole had a thread started for it, however many
// came, and its bytes were held for as long as that thread took. Here one
// address sends forty blocks far above the newest, which nothing can be
// checked of, and the node is slow to place them. One thread places them, one
// after another; four are in hand at most; the rest are let go. A block from
// another address that comes meanwhile is placed at once, on a thread of its
// own.
#[test]
fn a_flood_of_blocks_from_one_address_is_placed_by_one_thread_four_at_most_and_another_s_block_meanwhile()
 {
    const FLOOD: &str = "127.9.1.1";
    const HONEST: &str = "127.9.1.2";
    let handed = Arc::new(Handed::default());
    *handed.held_from.lock().expect("the address") = Some(FLOOD.to_string());
    let mesh = mesh_of(
        TestNode {
            chain: chain_of(1),
            blocks: Arc::clone(&handed),
            ..TestNode::default()
        },
        &[],
    );
    let key = mesh.key.clone();
    let network = Network::named_as_go("devnet").expect("the development network");
    let address = listening(&mesh);

    let mut flood = call_from(FLOOD, &address);
    let mut largest = 0;
    for at in 0..40 {
        let block = block_for_the_first_look(&network, 1000 + at);
        let message = format!("BLOCK_BROADCAST:{}", block.to_json());
        largest = largest.max(message.len());
        send_frame(&flood, &key, message.as_bytes());
    }
    // Once the hello is answered, all forty have been read.
    assert!(answers_a_hello(&mut flood, &key), "the connection is open");
    let begun = Instant::now();
    while handed.from(FLOOD).is_empty() && begun.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        handed.most_at_once(FLOOD),
        1,
        "blocks from one address were placed by more than one thread at once"
    );
    assert_eq!(handed.from(FLOOD).len(), 1);
    assert_eq!(mesh.blocks_in_hand.of(FLOOD), BLOCKS_IN_HAND_PER_ADDRESS);
    let (blocks, bytes) = mesh.blocks_in_hand.in_all();
    assert_eq!(blocks, BLOCKS_IN_HAND_PER_ADDRESS);
    assert!(
        bytes <= BLOCKS_IN_HAND_PER_ADDRESS * largest,
        "{bytes} bytes are held for {blocks} blocks"
    );

    // Another address's block is placed while the flood's wait.
    let honest_block = block_for_the_first_look(&network, 2000);
    let mut honest = call_from(HONEST, &address);
    send_frame(
        &honest,
        &key,
        format!("BLOCK_BROADCAST:{}", honest_block.to_json()).as_bytes(),
    );
    assert!(answers_a_hello(&mut honest, &key), "the connection is open");
    let begun = Instant::now();
    while handed.from(HONEST).is_empty() && begun.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        handed.from(HONEST),
        std::slice::from_ref(&honest_block.hash),
        "a block from another address was not placed while one address's blocks waited"
    );

    // Let go, the four are placed in the order they came, and no more.
    handed.let_go();
    let begun = Instant::now();
    while mesh.blocks_in_hand.in_all().0 > 0 && begun.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(mesh.blocks_in_hand.in_all(), (0, 0), "nothing is held");
    let first_four: Vec<String> = (0..4)
        .map(|at| block_for_the_first_look(&network, 1000 + at).hash)
        .collect();
    assert_eq!(handed.from(FLOOD), first_four);
    assert_eq!(handed.most_at_once(FLOOD), 1);
}
