//! Helpers the translated tests share.
//!
//! The Go tests of private and public nodes reach for the node's tables as
//! shared variables (`ActivePeerMap`, `peerProofs`, `lastSeedAnswer`) and put
//! their own call in place of `callPeerBack`. Here each test makes its own
//! node: a `TestNode`, which answers the questions about the chain from a
//! list of made-up blocks and hands every question about other nodes to the
//! program's own `Neighbours`. So `may_call`, `peers_to_pass_on`,
//! `consider_calling_back`, `note_peer_answered` and the rest are the
//! program's code, not a stand-in.

use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use cvn_core::address::address_with_body;
use cvn_core::hash::{hex_lower, sha256};
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::known::{KnownNodes, gossip_address};
use cvn_net::line::Line;
use cvn_net::mesh::Mesh;
use cvn_net::moment::Moment;
use cvn_net::params::NetParams;
use cvn_net::private::{Neighbours, Privacy};
use cvn_net::standing::{Standing, never_refused_keys};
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

// ---------------------------------------------------------------------------
// A chain of made-up blocks
// ---------------------------------------------------------------------------

/// An identifier that is a number, in sixty-four hex digits. Go:
/// `fmt.Sprintf("%064x", n)`.
pub fn number_hash(number: i64) -> String {
    format!("{number:064x}")
}

/// A well-formed address for a made-up owner. Go: `testAddress`.
fn test_address(name: &str) -> String {
    address_with_body(&hex_lower(
        &sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

/// The identifier of the made-up block at a height.
pub fn made_up_hash(height: i64) -> String {
    number_hash(0x5000_0000_0000 + height)
}

/// A block of a made-up chain: it has what a block that is handed over and
/// read again needs, and nothing the networking does not read.
fn made_up_block(height: i64) -> Block {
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
/// of made-up blocks, and the program's own knowledge of the nodes around it.
pub struct TestNode {
    chain: Vec<Block>,
    /// Whether the node is changing its own chain (Go: `IsSyncingActive`).
    changing: AtomicBool,
    pub neighbours: Neighbours,
}

impl TestNode {
    pub fn is_changing_its_chain(&self, changing: bool) {
        self.changing.store(changing, Ordering::SeqCst);
    }
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        let newest = self.chain.last().expect("a chain has a first block");
        (newest.height, newest.hash.clone())
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.chain.get(at))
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
    fn block_arrived(&self, _block: Block, _from: &str) {}
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {}
    fn is_private(&self) -> bool {
        self.neighbours.is_private()
    }
    fn may_call(&self, address: &str) -> bool {
        self.neighbours.may_call(address)
    }
    fn hello(&self) -> String {
        self.neighbours.hello()
    }
    fn consider_calling_back(&self, address: &str) {
        self.neighbours.consider_calling_back(address)
    }
    fn peers_to_pass_on(&self, heard_from: Vec<String>) -> Vec<String> {
        self.neighbours.peers_to_pass_on(heard_from)
    }
    fn note_answer_from(&self, address: &str) {
        self.neighbours.note_answer_from(address)
    }
    fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.neighbours.note_peer_answered(address, listed)
    }
    fn is_trusted_address(&self, address: &str) -> bool {
        self.neighbours.is_trusted_address(address)
    }
    fn remember_reachable_peer(&self, address: &str) {
        self.neighbours.remember_reachable_peer(address)
    }
    fn forget_cached_peer(&self, address: &str) {
        self.neighbours.forget_cached_peer(address)
    }
}

/// The settings of the development network with the seeds a test names. Go:
/// `Params.SeedHosts = ...`.
pub fn net_with(seeds: &[&str]) -> NetParams {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    net
}

/// The nodes a node's owner named, as the Go program lists them when there
/// is no settings file: the seeds themselves, and then what else was named
/// (`operatorSyncSources`, `Params.ExtraSyncURLs`). Go: `ownerNamedNodes`.
pub fn owner_named(net: &NetParams, named: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = net
        .seed_hosts
        .iter()
        .map(|host| gossip_address(host, net.gossip_port))
        .collect();
    all.extend(named.iter().map(|other| other.to_string()));
    all
}

/// The program's own privacy rules for a node on a network: private or
/// public as the test says, the seeds not yet quiet, nobody named but the
/// seeds and `named`.
pub fn a_privacy(net: &NetParams, named: &[&str], private: bool) -> Privacy {
    let privacy = Privacy::new(net.clone(), "", owner_named(net, named));
    privacy.set_private(private, Moment::now());
    privacy
}

/// What a node knows of the nodes around it: nobody remembered. Go:
/// `asAPrivateNode`.
pub fn a_neighbourhood(net: &NetParams, named: &[&str], private: bool) -> Neighbours {
    Neighbours::new(a_privacy(net, named, private), KnownNodes::new())
}

/// Makes the networking of a node with a chain of `blocks` made-up blocks.
/// The node is private or public as the test says. An address is the node's
/// own when the networking says so, and a call back asks the node called
/// for its list, as in a node.
pub fn a_mesh(seeds: &[&str], named: &[&str], private: bool, blocks: i64) -> Arc<Mesh<TestNode>> {
    let net = net_with(seeds);
    let node = TestNode {
        chain: made_up_chain(blocks),
        changing: AtomicBool::new(false),
        neighbours: a_neighbourhood(&net, named, private),
    };
    let never_refused = never_refused_keys(&net.seed_hosts, &owner_named(&net, named));
    let standing = Standing::new(move |key| never_refused.contains(key));
    let mesh = Arc::new(Mesh::new(
        net,
        Network::devnet_as_go(),
        Arc::new(node),
        standing,
    ));
    mesh.node.neighbours.join(&mesh);
    mesh
}

/// Puts the test's own call in place of the call a node makes to see whether
/// another accepts connections. Go: `callPeerBack = func(...) {...}`. What is
/// the node's own address is still the networking's to say.
pub fn call_instead(mesh: &Arc<Mesh<TestNode>>, call_back: impl Fn(&str) + Send + Sync + 'static) {
    let own = Arc::downgrade(mesh);
    mesh.node.neighbours.set_calls(
        Arc::new(move |address| {
            own.upgrade().is_some_and(|mesh| {
                mesh.own
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_own_gossip_address(address, mesh.net.gossip_port)
            })
        }),
        Arc::new(call_back),
    );
}

/// Waits until no call back is under way. Go: `backgroundWork.Wait()`.
pub fn wait_for_calls_back(neighbours: &Neighbours) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while neighbours.privacy.calls_back_under_way() != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "a call back was still under way ten seconds on"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------------------
// Connections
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

/// Reads a connection until it ends, and says nothing.
pub fn discard(stream: TcpStream) {
    use std::io::Read;
    let mut reader = &stream;
    let mut buffer = [0u8; 4096];
    while matches!(reader.read(&mut buffer), Ok(count) if count > 0) {}
}

/// A listener on this machine that gives each connection to the test. Go:
/// `net.Listen("tcp", "127.0.0.1:0")` and `Accept`.
pub fn listen_here() -> (String, Receiver<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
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

/// A listener whose connections are let in as a node lets them in. Go:
/// `serveHellos`.
pub fn serve_hellos(mesh: &Arc<Mesh<TestNode>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh.clone();
    std::thread::spawn(move || mesh.listen(listener));
    address
}

/// A connection that a node serves as it serves one that another node
/// opened, and the far end of it, which the test reads and writes.
pub struct Served {
    pub far: TcpStream,
    pub handle: Option<JoinHandle<()>>,
}

impl Served {
    /// Hangs up, and waits for the node to stop serving the connection.
    pub fn end(mut self) {
        let _ = self.far.shutdown(Shutdown::Both);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.far.shutdown(Shutdown::Both);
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

/// Whether a list holds an address. Go: `contains`.
pub fn contains(list: &[String], want: &str) -> bool {
    list.iter().any(|item| item == want)
}
