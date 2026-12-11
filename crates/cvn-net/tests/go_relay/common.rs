//! Helpers the translated tests share.
//!
//! The Go tests reach for the node's tables as shared variables, work on a
//! real chain in a real database, and call the handlers of a message
//! directly. Here each test makes its own `Mesh` (the networking of one
//! node) with a `TestNode` standing in for the rest of the node: a chain
//! that is a list of made-up blocks, and a note of everything networking
//! handed over.

use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cvn_core::address::address_with_body;
use cvn_core::amount::parse_cvn;
use cvn_core::hash::{hex_lower, sha256};
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::signature::public_key_of;
use cvn_core::wire::{Block, Transaction, decode_block_from_peer};
use cvn_net::chain::{Chain, Node};
use cvn_net::line::Line;
use cvn_net::mesh::Mesh;
use cvn_net::params::NetParams;
use cvn_net::relay::{BLOCK_FETCH_PATIENCE, parent_to_ask_for};
use cvn_net::standing::{Standing, never_refused_keys};
use cvn_net::talk::{Announcement, BLOCK_BROADCAST, BLOCK_REQUEST, PING_PRIVATE_MARK, PING_TEXT};
use cvn_net::wire::{MessageKey, read_frame, send_frame};

/// The key every message of these tests is signed with: the development
/// network's.
pub fn key() -> MessageKey {
    MessageKey::of(&NetParams::devnet())
}

/// Opens a connection to a listener on this machine. Under the load of many
/// tests at once the machine now and then refuses one, so it is tried again.
fn connect_here(listener: &TcpListener) -> TcpStream {
    let address = listener.local_addr().expect("its address");
    let mut tried = 0;
    loop {
        match TcpStream::connect(address) {
            Ok(stream) => return stream,
            Err(error) if tried < 5 => {
                tried += 1;
                eprintln!("a connection to this machine failed ({error}); trying again");
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => panic!("a connection to this machine: {error}"),
        }
    }
}

/// Two ends of a real connection on this machine. Go: `connectedPair`.
pub fn connected_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let near = connect_here(&listener);
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
}

/// An identifier that is one letter, sixty-four times. Go: `testHash`.
pub fn test_hash(letter: &str) -> String {
    letter.repeat(64)
}

/// An identifier that is a number, in sixty-four hex digits. Go:
/// `fmt.Sprintf("%064x", n)`.
pub fn number_hash(number: i64) -> String {
    format!("{number:064x}")
}

/// Turns a figure written in CVN, such as "0.5", into units. Go: `cvn`.
pub fn cvn(text: &str) -> i64 {
    parse_cvn(text).unwrap_or_else(|error| panic!("{text:?} is not an amount of CVN: {error}"))
}

/// A well-formed address for a made-up owner, the same one every time for
/// the same name. Go: `testAddress`.
pub fn test_address(name: &str) -> String {
    address_with_body(&hex_lower(
        &sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

/// A key pair.
pub struct TestKey {
    pub private_key: String,
    pub public_key: String,
}

/// A key pair, made from a count and not at random, so that a test that
/// fails fails the same way again. Go: `GenerateKeyPair`.
pub fn generate_key_pair() -> TestKey {
    use std::sync::atomic::AtomicU64;
    static MADE: AtomicU64 = AtomicU64::new(0);
    loop {
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let private_key = hex_lower(&sha256(
            format!("CVN relay test key number {count}").as_bytes(),
        ));
        if let Ok(public_key) = public_key_of(&private_key) {
            return TestKey {
                private_key,
                public_key,
            };
        }
    }
}

// ---------------------------------------------------------------------------
// A chain of made-up blocks
// ---------------------------------------------------------------------------

/// The identifier of the made-up block at a height.
pub fn made_up_hash(height: i64) -> String {
    number_hash(0x5000_0000_0000 + height)
}

/// A block of a made-up chain: it has what a block that is handed over and
/// read again needs, and nothing the networking does not read. The reward
/// is named for the height, so that no two blocks are alike.
pub fn made_up_block(height: i64) -> Block {
    Block {
        version: 1,
        height,
        timestamp: 1_700_000_000 + 45 * height,
        transactions: GoList::from(vec![Transaction {
            version: 1,
            id: format!("reward{height}"),
            witness: test_address("miner"),
            ..Transaction::default()
        }]),
        prev_hash: if height == 0 {
            String::new()
        } else {
            made_up_hash(height - 1)
        },
        hash: made_up_hash(height),
        difficulty: 1,
        nonce: height,
        ..Block::default()
    }
}

/// A chain of `count` made-up blocks, the first at height 0.
pub fn made_up_chain(count: i64) -> Vec<Block> {
    (0..count).map(made_up_block).collect()
}

// ---------------------------------------------------------------------------
// The rest of the node
// ---------------------------------------------------------------------------

/// The rest of the node, as far as these tests go: a chain that is a list
/// of blocks, and a note of everything networking handed over. Go: the
/// chain, the mempool, the proofs of which nodes answered a call.
pub struct TestNode {
    pub chain: Mutex<Vec<Block>>,
    /// Whether the node is changing its own chain (Go: `IsSyncingActive`).
    pub changing: AtomicBool,
    /// Whether the node is private. A private node may call its seeds only
    /// (a stand-in for the Go `mayCall` while the seeds answer).
    pub private: bool,
    /// The seeds, for that stand-in.
    pub seeds: Vec<String>,
    /// What `peers_to_pass_on` gives.
    pub list: Vec<String>,
    /// Who sent each transfer that was handed over.
    pub transfers: Mutex<Vec<String>>,
    /// Each block handed over, and who sent it.
    pub arrived: Mutex<Vec<(Block, String)>>,
    /// The addresses `consider_calling_back` was given.
    pub called_back: Mutex<Vec<String>>,
    /// The addresses that answered a call with a list signed for this
    /// network.
    pub answers_from: Mutex<Vec<String>>,
    /// Each address that answered, and the list it answered with.
    pub answered: Mutex<Vec<(String, Vec<String>)>>,
    /// While set, `peers_to_pass_on` does not return: the node is busy with
    /// the message it was handed, so the room the message took stays held.
    pub busy: AtomicBool,
    /// How many times `peers_to_pass_on` was entered.
    pub entered: std::sync::atomic::AtomicUsize,
}

impl TestNode {
    pub fn new(blocks: Vec<Block>) -> TestNode {
        TestNode {
            chain: Mutex::new(blocks),
            changing: AtomicBool::new(false),
            private: false,
            seeds: Vec::new(),
            list: Vec::new(),
            transfers: Mutex::default(),
            arrived: Mutex::default(),
            called_back: Mutex::default(),
            answers_from: Mutex::default(),
            answered: Mutex::default(),
            busy: AtomicBool::new(false),
            entered: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A node that holds a chain of `count` made-up blocks.
    pub fn with_chain(count: i64) -> TestNode {
        TestNode::new(made_up_chain(count))
    }

    pub fn is_changing_its_chain(&self, changing: bool) {
        self.changing.store(changing, Ordering::SeqCst);
    }
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        let chain = self.chain.lock().expect("the chain");
        let newest = chain.last().expect("a chain has a first block");
        (newest.height, newest.hash.clone())
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        let chain = self.chain.lock().expect("the chain");
        usize::try_from(height)
            .ok()
            .and_then(|at| chain.get(at))
            .cloned()
    }
    fn is_changing(&self) -> bool {
        self.changing.load(Ordering::SeqCst)
    }
    fn work_through(&self, height: i64) -> String {
        ((height + 1) * 1000).to_string()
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
        self.arrived
            .lock()
            .expect("the list")
            .push((block, from.to_string()));
    }
    fn transfer_arrived(&self, _transfer: Transaction, from: &str) {
        self.transfers
            .lock()
            .expect("the list")
            .push(from.to_string());
    }
    fn is_private(&self) -> bool {
        self.private
    }
    fn may_call(&self, address: &str) -> bool {
        if !self.private {
            return true;
        }
        let host = address.rsplit_once(':').map_or(address, |(host, _)| host);
        self.seeds.iter().any(|seed| seed == host)
    }
    fn hello(&self) -> String {
        if self.private {
            format!("{PING_TEXT}{PING_PRIVATE_MARK}")
        } else {
            PING_TEXT.to_string()
        }
    }
    fn consider_calling_back(&self, address: &str) {
        self.called_back
            .lock()
            .expect("the list")
            .push(address.to_string());
    }
    fn peers_to_pass_on(&self, _heard_from: Vec<String>) -> Vec<String> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        while self.busy.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.list.clone()
    }
    fn note_answer_from(&self, address: &str) {
        self.answers_from
            .lock()
            .expect("the list")
            .push(address.to_string());
    }
    fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.answered
            .lock()
            .expect("the list")
            .push((address.to_string(), listed.to_vec()));
    }
    fn is_trusted_address(&self, _address: &str) -> bool {
        false
    }
    fn remember_reachable_peer(&self, _address: &str) {}
    fn forget_cached_peer(&self, _address: &str) {}
}

/// The networking of a node on the development network, with the seeds
/// named and nothing heard yet.
pub fn mesh_of(node: TestNode, seeds: &[&str]) -> Arc<Mesh<TestNode>> {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    mesh_on(node, net)
}

/// The same, on settings the test has made.
pub fn mesh_on(node: TestNode, net: NetParams) -> Arc<Mesh<TestNode>> {
    let never_refused = never_refused_keys(&net.seed_hosts, &[]);
    let standing = Standing::new(move |key| never_refused.contains(key));
    Arc::new(Mesh::new(
        net,
        Network::devnet_as_go(),
        Arc::new(node),
        standing,
    ))
}

/// The same, with the room strangers' large messages share replaced by one
/// of the test's own size.
pub fn mesh_with_strangers_room(
    node: TestNode,
    seeds: &[&str],
    room: cvn_net::room::FrameRoom,
) -> Arc<Mesh<TestNode>> {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    let never_refused = never_refused_keys(&net.seed_hosts, &[]);
    let standing = Standing::new(move |key| never_refused.contains(key));
    let mut mesh = Mesh::new(net, Network::devnet_as_go(), Arc::new(node), standing);
    mesh.strangers_room = Arc::new(room);
    Arc::new(mesh)
}

/// A connection this node has open, and its far end, which the test reads
/// and writes. Go: `connectedPair`, the near end given to the handler.
pub fn open_line(mesh: &Mesh<TestNode>) -> (Arc<Line>, TcpStream) {
    let (near, far) = connected_pair();
    (Line::open(near, &mesh.key), far)
}

// ---------------------------------------------------------------------------
// Messages down a connection
// ---------------------------------------------------------------------------

/// Takes one message off a connection, as a node would. Nothing if none
/// came in time. Go: `readRelayFrame`.
pub fn read_relay_frame(far: &TcpStream, within: Duration) -> Option<String> {
    far.set_read_timeout(Some(within)).expect("a time limit");
    let mut reader = far;
    let frame = read_frame(&mut reader).ok()?;
    assert!(
        key().verifies(&frame.payload, &frame.signature),
        "a message arrived that was not signed for this network"
    );
    Some(String::from_utf8_lossy(&frame.payload).into_owned())
}

/// Sends one message down a connection. Go: `writeFrame`.
pub fn write_frame(far: &TcpStream, payload: &str) {
    send_frame(far, &key(), payload.as_bytes());
}

/// Reads the far end of a connection and hands over each block that is
/// asked for there. Go: `requestsOn`.
pub fn requests_on(far: TcpStream) -> Receiver<Announcement> {
    let (asked, comes_to) = channel();
    std::thread::spawn(move || {
        let mut reader = &far;
        loop {
            let _ = far.set_read_timeout(Some(Duration::from_secs(10)));
            let Ok(frame) = read_frame(&mut reader) else {
                return;
            };
            if let Some(body) = frame.payload.strip_prefix(BLOCK_REQUEST.as_bytes())
                && let Some(wanted) = Announcement::read(body)
            {
                let _ = asked.send(wanted);
            }
        }
    });
    comes_to
}

/// Counts the requests that come within a moment, and gives the last. Go:
/// `howManyAsked`.
pub fn how_many_asked(
    asked: &Receiver<Announcement>,
    wait: Duration,
) -> (usize, Option<Announcement>) {
    let deadline = Instant::now() + wait;
    let mut count = 0;
    let mut last = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match asked.recv_timeout(left) {
            Ok(wanted) => {
                count += 1;
                last = Some(wanted);
            }
            Err(_) => return (count, last),
        }
    }
}

/// Reads the far end of a connection and never answers.
pub fn read_and_never_answer(far: TcpStream) {
    std::thread::spawn(move || {
        let mut reader = &far;
        loop {
            let _ = far.set_read_timeout(Some(Duration::from_secs(30)));
            if read_frame(&mut reader).is_err() {
                return;
            }
        }
    });
}

/// Accepts calls on this machine and hands each connection to the test.
/// Go: `listenAsANode`.
pub fn listen_as_a_node() -> (String, Receiver<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("set-up: a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let (calls, comes_to) = channel();
    std::thread::spawn(move || {
        while let Ok((conn, _)) = listener.accept() {
            if calls.send(conn).is_err() {
                return;
            }
        }
    });
    (address, comes_to)
}

/// Reads messages until a whole block comes, and gives it. Go:
/// `readBlockFrom`.
pub fn read_block_from(conn: &TcpStream, within: Duration) -> Option<Block> {
    let deadline = Instant::now() + within;
    let network = Network::devnet_as_go();
    let mut reader = conn;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        conn.set_read_timeout(Some(left)).expect("a time limit");
        let frame = read_frame(&mut reader).ok()?;
        if let Some(body) = frame.payload.strip_prefix(BLOCK_BROADCAST.as_bytes())
            && let Ok(block) = decode_block_from_peer(body, &network)
        {
            return Some(block);
        }
    }
}

/// A connection that a node serves as it serves one that another node
/// opened, and the far end of it, which the test reads and writes. Go:
/// `aConnectionToThisNode`, `serveHellos`.
pub struct Served {
    pub far: TcpStream,
    pub handle: Option<JoinHandle<()>>,
}

impl Served {
    /// Hangs up, and waits for the node to stop serving the connection.
    pub fn end(mut self) {
        let _ = self.far.shutdown(std::net::Shutdown::Both);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.far.shutdown(std::net::Shutdown::Both);
    }
}

/// Opens a connection to the node and has the node serve it. The address
/// it comes from is this machine's, 127.0.0.1.
pub fn connect_to(mesh: &Arc<Mesh<TestNode>>) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let far = connect_here(&listener);
    let (near, remote) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    let handle = {
        let mesh = mesh.clone();
        std::thread::spawn(move || mesh.serve_inbound(line, remote, false))
    };
    Served {
        far,
        handle: Some(handle),
    }
}

// ---------------------------------------------------------------------------
// What a node does with a message that came down a connection
// ---------------------------------------------------------------------------

// The Go tests call the handlers of a message directly, with the name of
// the address a message is said to come from, while a connection opened on
// this machine always comes from 127.0.0.1. So the helpers below stand where
// the Go handlers `handleBlockAnnouncement`, `askForMissingParent` and
// `handleBlockRequest` stand. What they do not do is the following of an
// announced block: that is `Mesh::follow` / `Mesh::follow_at`, the program's
// own, and the helpers end in it. `handle_block_announcement` and
// `ask_for_missing_parent` only read the message, or work out the parent
// with `parent_to_ask_for`, in front of it. Tests that are of the whole of
// `serve_inbound` go through `serve_inbound` itself.

/// What this node does about a block that was announced, at a moment the
/// test gives: the program's own `Mesh::follow_at`. Go: `followAnnouncedBlock`.
pub fn follow_announced_block_at(
    mesh: &Arc<Mesh<TestNode>>,
    line: &Arc<Line>,
    from: &str,
    announced: &Announcement,
    now: Instant,
) {
    mesh.follow_at(line, from, announced, now);
}

/// Go: `followAnnouncedBlock`.
pub fn follow_announced_block(
    mesh: &Arc<Mesh<TestNode>>,
    line: &Arc<Line>,
    from: &str,
    announced: &Announcement,
) {
    mesh.follow(line, from, announced);
}

/// Go: `handleBlockAnnouncement`. Nothing that cannot be read as the
/// announcement of a block is acted on; what is read is handed to the real
/// `Mesh::follow`.
pub fn handle_block_announcement(
    mesh: &Arc<Mesh<TestNode>>,
    line: &Arc<Line>,
    from: &str,
    body: &str,
) {
    let Some(announced) =
        Announcement::read(body.as_bytes()).filter(|a| a.height > 0 && a.names_a_block())
    else {
        return;
    };
    follow_announced_block(mesh, line, from, &announced);
}

/// Go: `askForMissingParent`: the parent to ask for is worked out by
/// `parent_to_ask_for`, and handed to the real `Mesh::follow`.
pub fn ask_for_missing_parent(
    mesh: &Arc<Mesh<TestNode>>,
    line: &Arc<Line>,
    from: &str,
    block: &Block,
) {
    if let Some(parent) = parent_to_ask_for(block.height, &block.prev_hash, mesh.node.tip().0) {
        follow_announced_block(mesh, line, from, &parent);
    }
}

/// Go: `handleBlockRequest`. Whether a block was handed over.
pub fn handle_block_request(mesh: &Arc<Mesh<TestNode>>, line: &Line, body: &str) -> bool {
    match mesh
        .relay
        .block_to_hand_over(body.as_bytes(), mesh.node.as_ref())
    {
        Some(payload) => {
            line.send(&payload);
            true
        }
        None => false,
    }
}

/// The announcement of a block, written as the Go program writes it. Go:
/// `json.Marshal(blockAnnouncement{...})`.
pub fn announcement_text(height: i64, hash: &str) -> String {
    Announcement {
        height,
        hash: hash.to_string(),
    }
    .to_json()
}

/// Waits until no announced block has a node still waiting to be asked for
/// it. Go: `waitForNobodyLeftToAsk`.
pub fn wait_for_nobody_left_to_ask(mesh: &Mesh<TestNode>) {
    let limit = 4 * BLOCK_FETCH_PATIENCE;
    let deadline = Instant::now() + limit;
    loop {
        let busy = mesh
            .relay
            .followed_blocks()
            .iter()
            .any(|hash| mesh.relay.followed(hash).is_some_and(|f| f.following));
        if !busy {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "a node was still waiting to be asked for a block {limit:?} after the test"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Reads the far end of a connection until it ends, or the time is up.
/// Whether it ended. Go: `readUntilItEnds`.
pub fn read_until_it_ends(far: &TcpStream, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    let mut reader = far;
    while Instant::now() < deadline {
        far.set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
            .expect("a time limit");
        match read_frame(&mut reader) {
            Ok(_) => {}
            Err(cvn_net::wire::FrameError::Io(
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock,
                _,
            )) => return false,
            Err(_) => return true,
        }
    }
    false
}
