//! Nodes joined to their networking, talking to each other on this machine.
//!
//! Each test starts whole nodes in this one program: a chain file, the
//! keeper of the chain, the mesh, what arrives, and the pages other nodes
//! download from (`crates\cvn-node\src\joined.rs`). Every node lives at a
//! loopback address of its own (127.77.x.y), on two ports no network uses,
//! as the nodes of the Go program's own tests of several nodes do
//! (`localnet_multinode.go`). Nothing outside this machine can reach them,
//! and they reach nothing outside it.
//!
//! What the Go program does in each case is in the tests of the parts
//! (`arrivals.rs`, `pass.rs`, `mesh.rs` and the rest). These tests hold
//! that the parts are joined: that a question one part asks is answered by
//! the part that knows.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/helpers.rs"]
mod helpers;
#[path = "go_pass/node.rs"]
mod node;
#[path = "support/mod.rs"]
mod support;

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::Block;
use cvn_net::chain::{Chain, Node};
use cvn_net::known::KnownNodes;
use cvn_net::moment::Moment;
use cvn_net::params::NetParams;
use cvn_node::joined::{Chosen, JoinedNode, join};
use cvn_node::pages::{Pages, SyncPages};
use cvn_node::web::{self, Limits, Serving, Site};
use cvn_node::{Clock, Others};
use cvn_store::StoredChain;

use common::{TestChain, cvn, generate_key_pair, start_test_chain, test_address};
use helpers::DATED;
use support::{NoRandomX, SetClock, test_network};

/// Two ports no network of the program uses.
const GOSSIP_PORT: u16 = 39480;
const SYNC_PORT: u16 = 39481;

// ---------------------------------------------------------------------------
// What the tests are built from
// ---------------------------------------------------------------------------

/// A node that is running: it listens for other nodes and serves its pages.
struct Running {
    node: JoinedNode,
    host: String,
    _web: Option<Serving>,
    _folder: tempfile::TempDir,
}

impl Running {
    fn tip(&self) -> Block {
        self.node.keeper.tip()
    }

    fn url(&self) -> String {
        format!("http://{}:{SYNC_PORT}", self.host)
    }

    fn address(&self) -> String {
        format!("{}:{GOSSIP_PORT}", self.host)
    }

    /// Opens a connection to each node this one keeps one to, and waits
    /// until so many are open.
    fn connect(&self, to: usize) {
        let wanted = self.node.joined.near.seeds_and_known();
        self.node.mesh.open_uplinks(&wanted);
        let mesh = Arc::clone(&self.node.mesh);
        assert!(
            until(|| mesh.uplinks.live_count() >= to, Duration::from_secs(10)),
            "{} has {} connections open after ten seconds, and was to have {to} (to {wanted:?})",
            self.host,
            self.node.mesh.uplinks.live_count()
        );
    }
}

fn net_with(seeds: &[&str]) -> NetParams {
    let mut net = NetParams::devnet();
    net.gossip_port = GOSSIP_PORT;
    net.sync_port = SYNC_PORT;
    net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    net
}

/// Starts a node at a loopback address, with these seeds and this chain
/// (the first block is the network's own and is not given).
fn start(host: &str, seeds: &[&str], chain: &[Block]) -> Running {
    start_as(host, seeds, chain, |_| {})
}

fn start_as(
    host: &str,
    seeds: &[&str],
    chain: &[Block],
    choose: impl FnOnce(&mut Chosen),
) -> Running {
    start_with(host, seeds, chain, true, choose)
}

/// A node that serves no pages: other nodes can call it and be called by
/// it, and cannot download from it over HTTP. A miner behind a router that
/// lets nobody in is such a node.
fn start_without_pages(host: &str, seeds: &[&str], chain: &[Block]) -> Running {
    start_with(host, seeds, chain, false, |_| {})
}

fn start_with(
    host: &str,
    seeds: &[&str],
    chain: &[Block],
    pages: bool,
    choose: impl FnOnce(&mut Chosen),
) -> Running {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let stored = StoredChain::open(
        folder.path().join("chain.redb"),
        test_network("devnet", |_| {}),
    )
    .expect("a new chain file");
    let mut chosen = Chosen {
        listen_host: host.to_string(),
        serves: true,
        ..Chosen::default()
    };
    choose(&mut chosen);
    let node = join(
        stored,
        Box::new(NoRandomX),
        1,
        Arc::new(SetClock::new()) as Arc<dyn Clock>,
        "cvn_devnet.db",
        net_with(seeds),
        &chosen,
        KnownNodes::new(),
    );
    for block in chain {
        let _still = node.keeper.hold_still();
        assert!(
            node.keeper.store(block),
            "set-up: block #{} was not stored",
            block.height
        );
    }
    node.keeper.wait_for_background();

    let listener = TcpListener::bind((host, GOSSIP_PORT))
        .unwrap_or_else(|error| panic!("{host} cannot listen for other nodes: {error}"));
    {
        let mesh = Arc::clone(&node.mesh);
        std::thread::spawn(move || mesh.listen(listener));
    }
    let web = pages.then(|| {
        let pages = Arc::new(Pages::new(
            Arc::clone(&node.keeper),
            Arc::clone(&node.races),
            node.mesh.seed_gossip_addresses(),
            Box::new(|| None),
        ));
        web::serve(
            &format!("{host}:{SYNC_PORT}"),
            Arc::new(SyncPages(pages)) as Arc<dyn Site>,
            Limits::default(),
        )
        .unwrap_or_else(|error| panic!("{host} cannot serve its pages: {error}"))
    });
    Running {
        node,
        host: host.to_string(),
        _web: web,
        _folder: folder,
    }
}

/// A miner's own copy of a chain, to build blocks with, and `count` blocks
/// on it.
fn a_chain_of_blocks(count: usize) -> (TestChain, Vec<Block>, i64) {
    let mut miner = start_test_chain("devnet");
    let mut timestamp = miner.network().genesis_timestamp + 100;
    let mut blocks = Vec::new();
    for _ in 0..count {
        timestamp += 45;
        blocks.push(miner.extend_test_chain(timestamp, &test_address("early"), &[]));
    }
    (miner, blocks, timestamp)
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

/// Hands a request to a node's pages and gives the status line of the
/// answer.
fn post(host: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect((host, SYNC_PORT)).expect("the pages answer");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{SYNC_PORT}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .expect("the request is sent");
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer.lines().next().unwrap_or_default().to_string()
}

// ---------------------------------------------------------------------------
// a. A block travels
// ---------------------------------------------------------------------------

// A block one node stores is passed on by the store (`Others::block_stored`,
// Go: the end of `SaveBlockToStorageInternal`), goes down the connection the
// other node keeps open to it, passes the first look there, and is placed
// (`Node::block_arrived`, Go: `processWireBlockFrom`). And the other way
// round, up the same connection.
#[test]
fn a_block_one_node_stores_reaches_the_other_and_is_placed_there() {
    let (mut miner, blocks, timestamp) = a_chain_of_blocks(3);
    let first = start("127.77.1.1", &[], &blocks);
    let second = start("127.77.1.2", &["127.77.1.1"], &blocks);
    second.connect(1);

    // Found by the first node, as its miner would place it.
    let found = miner.extend_test_chain(timestamp + 45, &test_address("first"), &[]);
    assert!(first.node.keeper.place_on_tip(&found), "set-up");
    assert!(
        until(|| second.tip().hash == found.hash, Duration::from_secs(10)),
        "the block did not reach the second node: it is at #{}",
        second.tip().height
    );
    // The first node is the second's seed, and brought it a block.
    assert!(
        until(
            || second.node.mesh.has_good_record(&first.host),
            Duration::from_secs(5)
        ),
        "the first node has no good record with the second"
    );

    // Found by the second node.
    let next = miner.extend_test_chain(timestamp + 90, &test_address("second"), &[]);
    assert!(second.node.keeper.place_on_tip(&next), "set-up");
    assert!(
        until(|| first.tip().hash == next.hash, Duration::from_secs(10)),
        "the block did not reach the first node: it is at #{}",
        first.tip().height
    );
    assert!(
        until(
            || first.node.mesh.has_good_record(&second.host),
            Duration::from_secs(5)
        ),
        "the second node has no good record with the first"
    );
    assert!(!first.node.mesh.is_refused(&second.host));
    // Each node's calls leave from its own address, and not from this
    // machine's first (Go: `dialPeer` with `ListenHost`).
    assert!(!first.node.mesh.has_good_record("127.0.0.1"));
}

// ---------------------------------------------------------------------------
// b. Catching up
// ---------------------------------------------------------------------------

// A node that is behind asks its seed over HTTP (`Others::tiers`,
// `chain_status`, `block_hash`, `block_batch`; Go: `syncSourceTiers`,
// `peerChainStatus` and the rest of a pass) and takes its blocks.
#[test]
fn a_node_that_is_behind_catches_up_from_its_seed_over_http() {
    let (_miner, blocks, _) = a_chain_of_blocks(7);
    let seed = start("127.77.2.1", &[], &blocks);
    let behind = start("127.77.2.2", &["127.77.2.1"], &blocks[..2]);
    assert_eq!(behind.tip().height, 2, "set-up");
    assert_eq!(
        behind.node.joined.tiers().first(),
        Some(&vec![seed.url()]),
        "whom a pass asks first"
    );

    assert!(behind.node.keeper.run_one_pass(), "the pass did not run");
    behind.node.keeper.wait_for_background();

    assert_eq!(
        behind.tip().hash,
        seed.tip().hash,
        "the node is at #{} and its seed at #{}",
        behind.tip().height,
        seed.tip().height
    );
}

// A node on a branch of its own follows the branch with more work. The two
// part at block 2. A block of the longer branch arrives; it fits nowhere on
// the node's chain, so a pass is asked for (`placeWireBlock`), and the pass
// compares chains with the seed and takes its branch.
#[test]
fn a_node_on_another_branch_follows_the_branch_with_more_work_when_a_block_of_it_arrives() {
    let (mut miner, shared, timestamp) = a_chain_of_blocks(2);
    // The branch of the node that will give way: one block.
    let own = miner.extend_test_chain(timestamp + 45, &test_address("alone"), &[]);
    miner.roll_back_to(2);
    // The branch of the seed: three blocks.
    let mut longer = Vec::new();
    for step in 1..=3 {
        longer.push(miner.extend_test_chain(timestamp + 45 * step, &test_address("others"), &[]));
    }
    let mut seeds_chain = shared.clone();
    seeds_chain.extend(longer.iter().take(2).cloned());
    let mut own_chain = shared.clone();
    own_chain.push(own.clone());

    let seed = start("127.77.3.1", &[], &seeds_chain);
    let alone = start("127.77.3.2", &["127.77.3.1"], &own_chain);
    alone.connect(1);
    assert_eq!(alone.tip().hash, own.hash, "set-up");

    // The seed finds the third block of its branch.
    assert!(seed.node.keeper.place_on_tip(&longer[2]), "set-up");
    assert!(
        until(
            || alone.tip().hash == longer[2].hash,
            Duration::from_secs(20)
        ),
        "the node did not follow the longer branch: it is at #{} ({})",
        alone.tip().height,
        alone.tip().hash
    );
    alone.node.keeper.wait_for_background();
    assert!(!alone.node.mesh.is_refused(&seed.host));
}

// ---------------------------------------------------------------------------
// c. A transfer travels
// ---------------------------------------------------------------------------

// A transfer handed to one node's pages is let in there and passed on
// (`Others::transfer_taken`, Go: `BroadcastNewTransaction`), and the other
// node checks it in full and keeps it (`Node::transfer_arrived`).
#[test]
fn a_transfer_handed_to_one_node_s_pages_reaches_the_other() {
    let mut miner = start_test_chain("devnet");
    let key = generate_key_pair();
    let timestamp = miner.network().genesis_timestamp + 100;
    let mut blocks = vec![miner.extend_test_chain(timestamp, &key.address, &[])];
    blocks.push(miner.extend_test_chain(timestamp + 45, &test_address("early"), &[]));
    let spendable = miner.chain.spendable_coins(&key.address, &HashSet::new());
    let transfer = build_signed_transfer(
        miner.network(),
        &key.private_key,
        &key.public_key,
        &test_address("dest"),
        cvn("49"),
        cvn("1"),
        &spendable,
        DATED,
    )
    .unwrap_or_else(|error| panic!("{error}"));

    let first = start("127.77.4.1", &[], &blocks);
    let second = start("127.77.4.2", &["127.77.4.1"], &blocks);
    second.connect(1);

    // Handed to the second node, which keeps a connection to the first.
    let status = post(&second.host, "/transaction", &transfer.to_json());
    assert!(status.contains(" 201 "), "the pages answered {status:?}");
    assert!(second.node.keeper.waiting.holds(&transfer.id));
    assert!(
        until(
            || first.node.keeper.waiting.holds(&transfer.id),
            Duration::from_secs(10)
        ),
        "the transfer did not reach the first node"
    );
    // Handed in a second time it is already known, and nobody is blamed.
    let again = post(&second.host, "/transaction", &transfer.to_json());
    assert!(again.contains(" 400 "), "the pages answered {again:?}");
    assert!(!first.node.mesh.is_refused(&second.host));
}

// ---------------------------------------------------------------------------
// d. Who is refused
// ---------------------------------------------------------------------------

// A stranger that sends a block which stands on the newest block and breaks
// a rule is refused (`holdSenderToBlock`), and the node's pages take nothing
// from it either (`Others::refuses`, Go: `peerIsBanned` in `/transaction`).
// A seed that sends the same block is not refused.
#[test]
fn a_stranger_that_sends_a_block_that_breaks_a_rule_is_refused_and_a_seed_is_not() {
    let (mut miner, blocks, timestamp) = a_chain_of_blocks(2);
    let too_rich = miner.mine_test_block(timestamp + 45, &test_address("greedy"), &[], cvn("1000"));

    let seed = start("127.77.5.1", &[], &blocks);
    let node = start("127.77.5.2", &["127.77.5.1"], &blocks);
    // A stranger to the node, which keeps a connection to it.
    let stranger = start("127.77.5.3", &["127.77.5.2"], &blocks);
    node.connect(1);
    stranger.connect(1);
    let tip = node.tip();

    stranger.node.mesh.broadcast_block(&too_rich);
    assert!(
        until(
            || node.node.mesh.is_refused(&stranger.host),
            Duration::from_secs(10)
        ),
        "the stranger was not refused: the node's mesh said {:?}, its keeper {:?}, the stranger's mesh {:?}",
        node.node.mesh.take_said(),
        node.node.keeper.take_said(),
        stranger.node.mesh.take_said()
    );
    assert!(node.node.joined.refuses(&stranger.host));
    assert!(!node.node.mesh.is_refused("127.0.0.1"));
    assert_eq!(node.tip().hash, tip.hash, "the newest block changed");

    // The same block from the seed, down the connection the node keeps to
    // it: nobody is refused, and the owner is told.
    let _ = node.node.mesh.take_said();
    seed.node.mesh.broadcast_block(&too_rich);
    assert!(
        until(
            || !node.node.mesh.take_said().is_empty(),
            Duration::from_secs(10)
        ),
        "the owner was told nothing of the seed's block"
    );
    assert!(
        !node.node.mesh.is_refused(&seed.host),
        "the seed was refused"
    );
    assert_eq!(node.tip().hash, tip.hash);
}

// ---------------------------------------------------------------------------
// e. What the node says of itself and of the others
// ---------------------------------------------------------------------------

// Go: `operatorSourcesFrom`, `seedSyncURLs`, `skipSeedOnThisMachine`,
// `nodeIsPrivate`, and the first tier of `syncSourceTiers`: the nodes the
// owner named with --connect and then the seeds, without this node's own
// address among them.
#[test]
fn a_node_names_whom_it_asks_and_leaves_itself_out() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start_as(
        "127.77.6.1",
        &["127.77.6.1", "127.77.6.9"],
        &blocks,
        |chosen| {
            chosen.connect = "127.77.6.7,127.77.6.8:4000".to_string();
            chosen.private = true;
            chosen.serves = false;
        },
    );
    let joined = &node.node.joined;
    assert_eq!(
        joined.operator_sources(),
        vec![
            format!("http://127.77.6.7:{SYNC_PORT}"),
            "http://127.77.6.8:4000".to_string()
        ]
    );
    assert_eq!(
        joined.seed_urls(),
        vec![
            format!("http://127.77.6.1:{SYNC_PORT}"),
            format!("http://127.77.6.9:{SYNC_PORT}")
        ]
    );
    assert!(Others::is_private(&**joined));
    assert!(joined.skip_seed_on_this_machine(&node.url()));
    assert!(!joined.skip_seed_on_this_machine(&format!("http://127.77.6.9:{SYNC_PORT}")));
    // The same host on another port is not this node.
    assert!(!joined.skip_seed_on_this_machine("http://127.77.6.1:4000"));
    assert_eq!(
        joined.tiers().first(),
        Some(&vec![
            format!("http://127.77.6.7:{SYNC_PORT}"),
            "http://127.77.6.8:4000".to_string(),
            format!("http://127.77.6.9:{SYNC_PORT}"),
        ]),
        "whom a pass asks first"
    );
    // Whom the owner named is trusted and never refused; a stranger is
    // neither.
    assert!(Node::is_trusted_address(
        &**joined,
        &format!("127.77.6.9:{GOSSIP_PORT}")
    ));
    assert!(!Node::is_trusted_address(
        &**joined,
        &format!("127.77.6.50:{GOSSIP_PORT}")
    ));
    node.node.mesh.ban("127.77.6.9", "a test");
    node.node.mesh.ban("127.77.6.7", "a test");
    node.node.mesh.ban("127.77.6.50", "a test");
    assert!(!joined.refuses("127.77.6.9"), "a seed was refused");
    assert!(
        !joined.refuses("127.77.6.7"),
        "a node the owner named was refused"
    );
    assert!(joined.refuses("127.77.6.50"));
    assert_eq!(node.address(), format!("127.77.6.1:{GOSSIP_PORT}"));
}

// A node that cannot be asked over HTTP is asked down the connection it
// opened (`Others::tiers` with the nodes that can be asked that way,
// `chain_status`, `block_hash` and `block_batch` down the connection; Go:
// `wireSources`, `wireChainStatus` and the rest of `chain_ask.go`). The node
// ahead serves no pages, as a miner behind a router that lets nobody in
// serves none, and keeps a connection to the node behind. A block it finds
// is far above the other's newest, so a pass is asked for. The pass asks
// the node heard from over HTTP first, gets no answer, and then asks the
// sender of the block down its connection.
#[test]
fn a_node_catches_up_down_a_connection_from_a_node_that_serves_no_pages() {
    let (mut miner, blocks, timestamp) = a_chain_of_blocks(25);
    let behind = start("127.77.11.1", &[], &blocks[..2]);
    let ahead = start_without_pages("127.77.11.2", &["127.77.11.1"], &blocks);
    ahead.connect(1);

    let found = miner.extend_test_chain(timestamp + 45, &test_address("ahead"), &[]);
    assert!(ahead.node.keeper.place_on_tip(&found), "set-up");
    assert!(
        until(|| behind.tip().hash == found.hash, Duration::from_secs(60)),
        "the node behind did not catch up: it is at #{}",
        behind.tip().height
    );
    behind.node.keeper.wait_for_background();
    let told: Vec<String> = behind
        .node
        .keeper
        .take_said()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        told.iter()
            .any(|line| line.contains("Comparing our chain with") && !line.contains("http://")),
        "the node did not catch up down a connection: it was told {told:?}"
    );
    // The node that delivered the blocks has a good record
    // (`Others::note_good_block_from`).
    assert!(
        until(
            || behind.node.mesh.has_good_record(&ahead.host),
            Duration::from_secs(5)
        ),
        "the node that delivered the blocks has no good record"
    );
}

// ---------------------------------------------------------------------------
// f. Each answer is the answer of the part that knows
// ---------------------------------------------------------------------------

// What networking asks about the chain (`cvn_net::chain::Chain`, and
// `Node::block_carries_bad_work`) is answered from the keeper of the chain.
#[test]
fn what_networking_asks_about_the_chain_is_answered_from_the_chain() {
    let (_miner, blocks, _) = a_chain_of_blocks(3);
    let node = start("127.77.7.1", &[], &blocks);
    let joined = &node.node.joined;
    let tip = &blocks[2];
    assert_eq!(Chain::tip(&**joined), (3, tip.hash.clone()));
    assert_eq!(
        Chain::block_at(&**joined, 2).map(|block| block.hash),
        Some(blocks[1].hash.clone())
    );
    assert!(Chain::block_at(&**joined, 9).is_none());
    assert!(!Chain::is_changing(&**joined));
    let work = Chain::work_through(&**joined, 3);
    assert_eq!(work, node.node.keeper.total_work().to_string());
    assert_ne!(work, "0");
    assert_ne!(work, Chain::work_through(&**joined, 2));
    let mut ran = 0;
    Chain::held_still(&**joined, &mut || ran += 1);
    assert_eq!(ran, 1, "what was to be read with the chain held still");

    let beside = Block {
        version: 1,
        height: tip.height,
        hash: "a".repeat(64),
        prev_hash: tip.prev_hash.clone(),
        difficulty: tip.difficulty + 7,
        timestamp: tip.timestamp,
        ..Block::default()
    };
    assert!(Node::block_carries_bad_work(&**joined, &beside));
    assert!(!Node::block_carries_bad_work(&**joined, tip));
}

// What networking asks about other nodes is answered by what is known of
// them and by the rules of a private node (`cvn_net::private::Neighbours`;
// Go: `private_node.go` and `peer_cache.go`).
#[test]
fn what_networking_asks_about_other_nodes_is_answered_by_the_rules_of_a_private_node() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start_as("127.77.8.1", &["127.77.8.9"], &blocks, |chosen| {
        chosen.private = true;
        chosen.serves = false;
    });
    let joined = &node.node.joined;
    let near = &joined.near;
    let seed = format!("127.77.8.9:{GOSSIP_PORT}");
    let stranger = format!("127.77.8.50:{GOSSIP_PORT}");
    let long_ago = || Moment::from_unix(Moment::now().unix() - 3600);

    assert!(Node::is_private(&**joined));
    assert!(!Node::hello(&**joined).is_empty());
    assert_eq!(Node::hello(&**joined), near.hello());

    // While the seeds answer, a private node calls them and nobody else.
    near.privacy.count_seed_silence_from(Moment::now());
    assert!(Node::may_call(&**joined, &seed));
    assert!(!Node::may_call(&**joined, &stranger));
    // With the seeds quiet for an hour it may call anyone.
    near.privacy.count_seed_silence_from(long_ago());
    assert!(
        Node::may_call(&**joined, &stranger),
        "set-up: the seeds are quiet"
    );
    // An answer from a stranger is no word of the seeds; one from a seed is.
    Node::note_answer_from(&**joined, &stranger);
    assert!(Node::may_call(&**joined, &stranger));
    Node::note_answer_from(&**joined, &seed);
    assert!(
        !Node::may_call(&**joined, &stranger),
        "an answer from a seed was not noted"
    );
    assert!(Node::is_trusted_address(&**joined, &seed));
    assert!(!Node::is_trusted_address(&**joined, &stranger));

    // A node that sent its list has answered.
    assert!(!near.privacy.peer_has_answered(&stranger, Moment::now()));
    Node::note_peer_answered(&**joined, &stranger, &[]);
    assert!(near.privacy.peer_has_answered(&stranger, Moment::now()));

    // A node is remembered for another day, and forgotten. (A node at a
    // loopback address is this machine and is never remembered, so the
    // address here is one of those set aside for examples. Nobody is
    // called.)
    let elsewhere = format!("203.0.113.9:{GOSSIP_PORT}");
    let remembered = || near.known.lock().unwrap().addresses();
    assert!(remembered().is_empty(), "set-up");
    Node::remember_reachable_peer(&**joined, &seed);
    assert!(
        remembered().is_empty(),
        "a node on this machine was remembered"
    );
    Node::remember_reachable_peer(&**joined, &elsewhere);
    assert_eq!(remembered(), vec![elsewhere.clone()]);
    Node::forget_cached_peer(&**joined, &elsewhere);
    assert!(remembered().is_empty());

    // The list a node gives one that asks.
    let given = Node::peers_to_pass_on(&**joined, vec![stranger.clone()]);
    assert_eq!(given, near.peers_to_pass_on(vec![stranger.clone()]));
    assert!(
        !given.is_empty(),
        "a private node says at least that it is one"
    );
}

// A node that said hello is called back, to see whether it accepts
// connections (`Node::consider_calling_back`; Go: `considerCallingBack`).
// The call asks the other node for its list, and a node that sent its list
// has answered.
#[test]
fn a_node_that_said_hello_is_called_back_and_is_then_known_to_answer() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let caller = start("127.77.10.1", &[], &blocks);
    let called = start("127.77.10.2", &[], &blocks);
    let near = &caller.node.joined.near;
    assert!(
        !near
            .privacy
            .peer_has_answered(&called.address(), Moment::now())
    );

    Node::consider_calling_back(&*caller.node.joined, &called.address());

    assert!(
        until(
            || near
                .privacy
                .peer_has_answered(&called.address(), Moment::now()),
            Duration::from_secs(10)
        ),
        "the node that was called back is not known to answer"
    );
}

// Go: `isNeverRefused` (`peer_standing.go:133`) works out whom the owner
// named each time it is asked (`ownerNamedNodes`), and the list in the
// settings file is read again when it changes. So a node named while the
// node runs is never refused from then on, and the seeds stay so whatever
// is named.
#[test]
fn a_node_the_owner_names_while_the_node_runs_is_never_refused_from_then_on() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start("127.77.12.1", &["127.77.12.9"], &blocks);
    let mesh = &node.node.mesh;
    mesh.ban("203.0.113.77", "a test");
    assert!(
        mesh.is_refused("203.0.113.77"),
        "set-up: a stranger is refused"
    );

    node.node
        .joined
        .near
        .set_owner_lists(vec![format!("203.0.113.78:{GOSSIP_PORT}")], &[], &[]);
    mesh.ban("203.0.113.78", "a test");
    assert!(
        !mesh.is_refused("203.0.113.78"),
        "a node the owner named after the start was refused"
    );
    mesh.ban("127.77.12.9", "a test");
    assert!(!mesh.is_refused("127.77.12.9"), "a seed was refused");
    assert!(mesh.is_refused("203.0.113.77"));
}

// Go: `isNeverRefused` holds a node the owner named as the owner wrote it.
// Refusals go by the number of an address, and no number matches a name, so
// a node named by name is refused like a stranger (number 37 in
// `PARITY.md`). That is mended in the Rust program: the name is looked up
// when the owner's lists are handed over, and the numbers it stands for are
// never refused either.
//
// By hand. The stand-in gives node.example two numbers, 203.0.113.88 and
// 2001:db8:7:8::1; no test asks the network. Neither number is refused,
// nor an address that shares the first 64 bits of the second. A neighbour's
// number is. Once the owner no longer names the node, its number is refused
// like any other.
#[test]
fn a_node_the_owner_named_by_name_is_never_refused_at_the_numbers_its_name_stands_for() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start("127.77.12.2", &["127.77.12.9"], &blocks);
    let mesh = &node.node.mesh;
    let near = &node.node.joined.near;
    near.look_names_up_with(Arc::new(|name: &str| match name {
        "node.example" => vec![
            "203.0.113.88".parse().expect("a number"),
            "2001:db8:7:8::1".parse().expect("a number"),
        ],
        _ => Vec::new(),
    }));
    near.set_owner_lists(vec![format!("node.example:{GOSSIP_PORT}")], &[], &[]);
    assert!(
        until(
            || near.privacy.is_number_of_a_named_node("203.0.113.88"),
            Duration::from_secs(10)
        ),
        "the name the owner wrote was not looked up"
    );

    for number in ["203.0.113.88", "2001:db8:7:8::1", "2001:db8:7:8:9:9:9:9"] {
        mesh.ban(number, "a test");
        assert!(
            !mesh.is_refused(number),
            "{number}, which the name the owner wrote stands for, was refused"
        );
    }
    for number in ["203.0.113.89", "2001:db8:7:9::1"] {
        mesh.ban(number, "a test");
        assert!(mesh.is_refused(number), "{number}, a stranger's, was kept");
    }

    near.set_owner_lists(Vec::new(), &[], &[]);
    mesh.ban("203.0.113.88", "a test");
    assert!(
        mesh.is_refused("203.0.113.88"),
        "a node the owner no longer names is still never refused"
    );
}

// ---------------------------------------------------------------------------
// g. What a pass is told of the nodes around
// ---------------------------------------------------------------------------

// Go: `syncSourceTiers` (`sync_pass.go:374` to `424`). After the seeds and
// the nodes that delivered before come the nodes that have merely been heard
// from in the last thirty seconds, as download addresses. One that is shut
// out for what it sent is left out (`notShutOut`).
#[test]
fn a_pass_is_told_of_the_nodes_heard_from_lately_and_not_of_one_that_is_refused() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start("127.77.13.1", &["127.77.13.9"], &blocks);
    let mesh = &node.node.mesh;
    let joined = &node.node.joined;
    let heard = format!("http://203.0.113.20:{SYNC_PORT}");
    let named = |tiers: &[Vec<String>]| tiers.iter().any(|tier| tier.contains(&heard));
    assert!(!named(&joined.tiers()), "set-up: nobody was heard from yet");

    mesh.note_heard_from(&format!("203.0.113.20:{GOSSIP_PORT}"), Instant::now());
    let tiers = joined.tiers();
    assert_eq!(tiers[0], vec![format!("http://127.77.13.9:{SYNC_PORT}")]);
    assert_eq!(
        tiers[2],
        vec![heard.clone()],
        "the nodes heard from: {tiers:?}"
    );

    mesh.ban("203.0.113.20", "a test");
    assert!(
        !named(&joined.tiers()),
        "a pass was told of a node that is refused"
    );
}

// Go: `onlyThoseThisNodeMayCall` in `syncSourceTiers`: a private node
// downloads from the seeds and the nodes its owner named, since a node it
// downloads from sees its address. While the seeds answer, a node that was
// merely heard from is not among those a pass asks.
#[test]
fn a_private_node_s_pass_is_not_told_of_a_node_that_was_merely_heard_from() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start_as("127.77.14.1", &["127.77.14.9"], &blocks, |chosen| {
        chosen.private = true;
        chosen.serves = false;
    });
    let joined = &node.node.joined;
    joined.near.privacy.count_seed_silence_from(Moment::now());
    node.node
        .mesh
        .note_heard_from(&format!("203.0.113.21:{GOSSIP_PORT}"), Instant::now());
    let heard = format!("http://203.0.113.21:{SYNC_PORT}");
    let tiers = joined.tiers();
    assert_eq!(tiers[0], vec![format!("http://127.77.14.9:{SYNC_PORT}")]);
    assert!(
        !tiers.iter().any(|tier| tier.contains(&heard)),
        "a private node's pass was told of a stranger: {tiers:?}"
    );
    // With the seeds quiet for an hour it may ask anyone.
    joined
        .near
        .privacy
        .count_seed_silence_from(Moment::from_unix(Moment::now().unix() - 3600));
    assert!(joined.tiers().iter().any(|tier| tier.contains(&heard)));
}

// Go: `peerChainStatus` (`chain_work.go:287`): an answer about its chain
// from a seed, or from a node the owner named, is word that the nodes a
// private node keeps to are there (`noteAnswerFrom`).
#[test]
fn an_answer_about_its_chain_from_a_seed_is_word_that_the_seeds_are_there() {
    let (_miner, blocks, _) = a_chain_of_blocks(4);
    let seed = start("127.77.15.1", &[], &blocks);
    let node = start_as("127.77.15.2", &["127.77.15.1"], &blocks[..1], |chosen| {
        chosen.private = true;
        chosen.serves = false;
    });
    let joined = &node.node.joined;
    let stranger = format!("203.0.113.22:{GOSSIP_PORT}");
    joined
        .near
        .privacy
        .count_seed_silence_from(Moment::from_unix(Moment::now().unix() - 3600));
    assert!(
        Node::may_call(&**joined, &stranger),
        "set-up: the seeds are quiet"
    );

    let (height, work) = joined.chain_status(&seed.url());
    assert_eq!(height, 4);
    assert_eq!(
        work.map(|work| work.to_string()),
        Some(seed.node.keeper.total_work().to_string())
    );
    assert!(
        !Node::may_call(&**joined, &stranger),
        "the seed's answer was not noted"
    );
    // A node that does not answer says nothing.
    assert_eq!(joined.chain_status("http://127.77.15.77:1"), (0, None));
}

// Go: `noteWireSourceChosen` and `wireSourceGaveNoAnswer` (`chain_ask.go`):
// a node asked down its own connection that gave no answer is said to have
// given none, until a pass chooses it again.
#[test]
fn a_node_asked_down_its_connection_that_gave_no_answer_is_said_so_until_it_is_chosen_again() {
    let (_miner, blocks, _) = a_chain_of_blocks(1);
    let node = start("127.77.16.1", &[], &blocks);
    let joined = &node.node.joined;
    let asks = &node.node.mesh.asks;
    let source = cvn_net::asks::wire_source_name("203.0.113.30");
    assert!(!joined.wire_source_gave_no_answer(&source));
    asks.note_wire_unanswered(&source);
    assert!(joined.wire_source_gave_no_answer(&source));
    joined.note_wire_source_chosen(&source);
    assert!(
        !asks.wire_source_gave_no_answer(&source),
        "a pass chose the source again, and it is still said to have given no answer"
    );
}
