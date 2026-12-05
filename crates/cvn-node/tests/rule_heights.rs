//! Proofs worked out ahead, on a network that has named the height from
//! which a RandomX key's programs are made as published RandomX makes them
//! (`Network::published_randomx_from`; numbers 25, 26, 44 and 45 in
//! `PARITY.md`). No network names one yet.
//!
//! The same goes for the height from which the digest of a block's
//! transactions is made from the root of a tree of them
//! (`Network::transactions_root_from`). The rule is tested through cvn-core
//! in `tests/transactions_root.rs`; here the two places in the node that
//! make that digest are held to it: the built-in miner and the work server.
//!
//! What keeps proofs hands the work to an engine. It must hand on which
//! way was asked for, and must never give a hash kept for one way when
//! the other is asked for.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::block::{block_hash, block_hash_with_digest, transactions_digest};
use cvn_core::chain::Verdict;
use cvn_core::hash::sha256_hex;
use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_core::transactions_root;
use cvn_core::transfer::content_digest;
use cvn_core::wire::Block;
use cvn_node::built_in_miner::{MinerSwitches, mining_worker};
use cvn_node::proofs::{Proofs, Wanted};
use cvn_node::work_server::{WorkServer, WorkSettings};
use serde_json::Value;

use common::{start_test_chain_with, test_address};
use node::start_test_node_with;
use support::{NOW, NoRandomX, start_node_with};

const AS_GO: [u8; 32] = [0x00; 32];
const PUBLISHED: [u8; 32] = [0xee; 32];

/// An engine whose two hashes differ, and that counts how often each was
/// asked for.
#[derive(Default)]
struct TwoHashes {
    as_go: Arc<AtomicUsize>,
    published: Arc<AtomicUsize>,
}

impl RandomX for TwoHashes {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.as_go.fetch_add(1, Ordering::SeqCst);
        Some(AS_GO)
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.published.fetch_add(1, Ordering::SeqCst);
        Some(PUBLISHED)
    }
}

/// Proofs over such an engine, with its two counts.
fn proofs() -> (Proofs, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let engine = TwoHashes::default();
    let (as_go, published) = (Arc::clone(&engine.as_go), Arc::clone(&engine.published));
    (Proofs::new(Box::new(engine), 4), as_go, published)
}

#[test]
fn a_hash_kept_for_one_way_is_not_given_for_the_other() {
    let (proofs, as_go, published) = proofs();
    assert_eq!(proofs.hash(b"a key", b"a blob"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"a blob"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    // Asked again, each comes from what is kept, and is still its own.
    assert_eq!(proofs.hash(b"a key", b"a blob"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"a blob"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
}

#[test]
fn a_proof_worked_out_ahead_is_worked_out_the_way_its_height_asks() {
    let (proofs, as_go, published) = proofs();
    let wanted = |blob: &[u8], published: bool| Wanted {
        key: b"a key".to_vec(),
        blob: blob.to_vec(),
        // Every hash meets it: only the way matters here.
        target: "f".repeat(64),
        published,
    };
    // Three blocks under one key: the height the network named falls
    // between the first and the second.
    let ahead = [
        wanted(b"below", false),
        wanted(b"at", true),
        wanted(b"above", true),
    ];
    assert_eq!(proofs.work_out(&ahead), 3);
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 2)
    );
    // Each is found ready when its block is checked, the way it was asked.
    assert_eq!(proofs.hash(b"a key", b"below"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"at"), Some(PUBLISHED));
    assert_eq!(proofs.hash_published(b"a key", b"above"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 2)
    );
    // Asked the other way, nothing was worked out ahead: the engine is
    // asked, and gives that way's hash.
    assert_eq!(proofs.hash(b"a key", b"at"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"below"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (2, 3)
    );
}

// The real path: a node on a network that names a height for published
// RandomX works its proofs out ahead from the blocks it is given. The network
// is mined with RandomX from its first block and names height 5. Worked out
// by hand: a batch of blocks 3 to 12 follows the node's newest block (2).
// Block 4 is below 5 and block 5 is at it, so `Proofs::wanted` must mark the
// proof of block 4 "not published" and the proof of block 5 "published". Then
// the engine is handed the list: blocks 3 and 4 are asked the Go way (two
// questions) and blocks 5 to 12 the published way (eight questions).
#[test]
fn the_proofs_wanted_are_marked_published_from_the_height_the_network_names() {
    #[derive(Clone, Default)]
    struct Counting {
        as_go: Arc<AtomicUsize>,
        published: Arc<AtomicUsize>,
    }
    impl RandomX for Counting {
        fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            self.as_go.fetch_add(1, Ordering::SeqCst);
            Some([0x00; 32])
        }
        fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            self.published.fetch_add(1, Ordering::SeqCst);
            Some([0x00; 32])
        }
    }

    let mut shadow = start_test_chain_with("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 0,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 1,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 4;
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
        network.published_randomx_from = Some(5);
    });
    // The blocks are made by an engine that answers at once.
    shadow.use_engine(Box::new(Counting::default()));
    let mut timestamp = shadow.network().genesis_timestamp + 100;
    let mut chain = vec![shadow.tip()];
    for _ in 0..12 {
        timestamp += 45;
        chain.push(shadow.extend_test_chain(timestamp, &test_address("miner"), &[]));
    }
    let engine = Counting::default();
    let node = start_node_with(
        shadow.network().clone(),
        "cvn_devnet.db",
        Box::new(engine.clone()),
        4,
    );
    node.hold(&chain[1]);
    node.hold(&chain[2]);

    let batch = &chain[3..13];
    let keeper = &node.keeper;
    let list = keeper
        .with_chain(|held| keeper.proofs.wanted(held, batch, NOW))
        .expect("the blocks follow the newest");
    assert_eq!(list.len(), 10);
    let marks: Vec<bool> = list.iter().map(|wanted| wanted.published).collect();
    assert_eq!(
        marks,
        [false, false, true, true, true, true, true, true, true, true],
        "blocks 3 and 4 are below height 5, blocks 5 to 12 are at or above it"
    );

    // The engine is asked the way each block's height asks for.
    // (Holding the first two blocks asked it too, so what it was asked
    // before is taken away.)
    let (go_before, published_before) = (
        engine.as_go.load(Ordering::SeqCst),
        engine.published.load(Ordering::SeqCst),
    );
    assert_eq!(keeper.proofs.work_out(&list), 10);
    assert_eq!(engine.as_go.load(Ordering::SeqCst) - go_before, 2);
    assert_eq!(
        engine.published.load(Ordering::SeqCst) - published_before,
        8
    );
}

// ---------------------------------------------------------------------------
// The height from which a block's transactions have a root
// ---------------------------------------------------------------------------

/// The height the networks below name for the root. Blocks 1 and 2 are
/// below it, block 3 is at it.
const ROOT_FROM: i64 = 3;

/// The same network, with no height named for the root.
fn without_the_root(network: &Network) -> Network {
    Network {
        transactions_root_from: None,
        ..network.clone()
    }
}

/// The digest as the Go program makes it, worked out here from the content
/// digests and not by `transactions_digest`.
fn digest_as_go(network: &Network, block: &Block) -> String {
    let mut text = "CVN_BLOCK_TXS_V2|".to_string();
    for tx in block.transactions.iter() {
        text.push_str(&content_digest(network, tx));
        text.push('-');
    }
    sha256_hex(text.as_bytes())
}

/// The digest made from the root, worked out here the same way.
fn digest_from_the_root(network: &Network, block: &Block) -> String {
    let contents: Vec<String> = block
        .transactions
        .iter()
        .map(|tx| content_digest(network, tx))
        .collect();
    transactions_root::digest(&contents)
}

/// What a block's identifier must be made from at its height.
fn digest_wanted(network: &Network, block: &Block) -> String {
    if block.height >= ROOT_FROM {
        digest_from_the_root(network, block)
    } else {
        digest_as_go(network, block)
    }
}

/// Holds one stored block to the rule: its identifier is made from the
/// digest its height asks for, and from the other one it would not be.
fn assert_made_from_the_right_digest(network: &Network, block: &Block) {
    let as_go = digest_as_go(network, block);
    let from_the_root = digest_from_the_root(network, block);
    assert_ne!(as_go, from_the_root, "block {}", block.height);
    assert_eq!(
        transactions_digest(network, block.height, &block.transactions),
        digest_wanted(network, block),
        "block {}",
        block.height
    );
    assert_eq!(
        transactions_digest(
            &without_the_root(network),
            block.height,
            &block.transactions
        ),
        as_go,
        "block {}",
        block.height
    );
    let (made_from, not_made_from) = if block.height >= ROOT_FROM {
        (&from_the_root, &as_go)
    } else {
        (&as_go, &from_the_root)
    };
    assert_eq!(
        block.hash,
        block_hash_with_digest(block, made_from),
        "block {}",
        block.height
    );
    assert_ne!(
        block.hash,
        block_hash_with_digest(block, not_made_from),
        "block {}",
        block.height
    );
    assert_eq!(
        block.hash,
        block_hash(network, block),
        "block {}",
        block.height
    );
}

/// Takes the blocks one by one onto a chain that was never given them, as
/// another node would, and finds each sound.
fn assert_all_sound(shadow: &mut common::TestChain, blocks: &[Block]) {
    for block in blocks {
        assert_eq!(
            shadow.judge(block),
            Verdict::Sound,
            "block {}",
            block.height
        );
        assert!(shadow.store(block.clone()), "block {}", block.height);
    }
}

#[test]
fn the_built_in_miner_digests_the_transactions_as_the_height_asks() {
    let shadow = start_test_chain_with("devnet", |network| {
        network.transactions_root_from = Some(ROOT_FROM);
    });
    let node = start_node_with(
        shadow.network().clone(),
        "cvn_devnet.db",
        Box::new(NoRandomX),
        1,
    );
    let keeper = &node.keeper;
    node.clock.set_unix(keeper.tip().timestamp + 30);
    let address = test_address("a miner of the tests");
    let switches = MinerSwitches::default();
    let said = Mutex::new(Vec::new());
    let say = |item| said.lock().unwrap().push(item);
    std::thread::scope(|scope| {
        scope.spawn(|| mining_worker(keeper, &NoRandomX, &switches, &address, 0, &say));
        // Two blocks below the height, the block at it, and one above it.
        let deadline = Instant::now() + Duration::from_secs(60);
        while keeper.height() < ROOT_FROM + 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        switches.stop.store(true, Ordering::SeqCst);
    });
    let chain = node.chain();
    assert!(chain.len() as i64 > ROOT_FROM + 1, "{} blocks", chain.len());
    let network = keeper.network();
    assert_eq!(network.transactions_root_from, Some(ROOT_FROM));
    for block in &chain[1..] {
        assert_made_from_the_right_digest(network, block);
    }
    // The chain is sound for a node that was not there when it was mined.
    let mut other = start_test_chain_with("devnet", |network| {
        network.transactions_root_from = Some(ROOT_FROM);
    });
    assert_all_sound(&mut other, &chain[1..]);
}

/// A miner that talks to the work server over the loopback.
struct Rig {
    stream: TcpStream,
    lines: BufReader<TcpStream>,
}

impl Rig {
    fn connect(listener: &std::net::SocketAddr) -> Rig {
        let stream = TcpStream::connect_timeout(listener, Duration::from_secs(3))
            .expect("the work server accepts");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("a read time");
        let lines = BufReader::new(stream.try_clone().expect("a second handle"));
        Rig { stream, lines }
    }

    /// Sends a request and gives the answer to it, setting aside any work
    /// pushed in between.
    fn call(&mut self, request: &str) -> Value {
        writeln!(self.stream, "{request}").expect("the request is sent");
        loop {
            let mut line = String::new();
            let read = self.lines.read_line(&mut line).expect("an answer");
            assert!(read > 0, "the work server hung up");
            let value: Value = serde_json::from_str(&line).expect("an answer in JSON");
            if value.get("method").and_then(Value::as_str) != Some("job") {
                return value;
            }
        }
    }
}

/// A chain on which the work is as easy as it can be, that names the height
/// for the root, with a work server serving it on the loopback.
fn served_with_the_root() -> (
    common::TestChain,
    support::TestNode,
    Arc<WorkServer>,
    std::net::SocketAddr,
) {
    struct Always;
    impl RandomX for Always {
        fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            Some([0u8; 32])
        }
    }
    let prepare = |network: &mut Network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 32;
        network.transactions_root_from = Some(ROOT_FROM);
    };
    let mut shadow = start_test_chain_with("devnet", prepare);
    shadow.use_engine(Box::new(Always));
    let node = start_node_with(
        shadow.network().clone(),
        "cvn_devnet.db",
        Box::new(Always),
        1,
    );
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::new(MinerSwitches::default()),
        &test_address("the node"),
        WorkSettings::default(),
        Box::new(|_| {}),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address");
    let running = Arc::clone(&server);
    std::thread::spawn(move || running.serve(listener));
    (shadow, node, server, address)
}

#[test]
fn the_work_server_digests_the_transactions_as_the_height_asks() {
    let (mut shadow, node, server, address) = served_with_the_root();
    let keeper = &node.keeper;
    let network = keeper.network().clone();
    let miner = test_address("a rig");
    let mut mined = Vec::new();
    // Blocks 1 and 2 are below the height, block 3 is at it, 4 is above.
    for height in 1..=ROOT_FROM + 1 {
        let job = server.build_job(&miner).expect("work to hand out");
        assert_eq!(job.template.height, height);
        assert_eq!(
            job.tx_digest,
            digest_wanted(&network, &job.template),
            "the job for block {height}"
        );
        assert_eq!(
            job.tx_digest == digest_as_go(&network, &job.template),
            height < ROOT_FROM,
            "the job for block {height}"
        );
        assert_eq!(
            job.commitment,
            block_hash_with_digest(&job.template, &job.tx_digest)
        );

        // A miner is given work for the same height, finds a nonce, and
        // the block is accepted and stored.
        let mut rig = Rig::connect(&address);
        let login = rig.call(&format!(
            r#"{{"id":1,"jsonrpc":"2.0","method":"login","params":{{"login":"{miner}","pass":"x","agent":"test"}}}}"#
        ));
        assert_eq!(login["result"]["status"], "OK", "{login}");
        assert_eq!(login["result"]["job"]["height"], height);
        let session = login["result"]["id"].as_str().expect("a session");
        let job_id = login["result"]["job"]["job_id"].as_str().expect("a job");
        let reply = rig.call(&format!(
            r#"{{"id":2,"jsonrpc":"2.0","method":"submit","params":{{"id":"{session}","job_id":"{job_id}","nonce":"00000000"}}}}"#
        ));
        assert_eq!(reply["result"]["status"], "OK", "{reply}");
        assert_eq!(reply["error"], Value::Null);
        assert_eq!(keeper.height(), height);
        let stored = keeper.block_at(height).expect("the block is stored");
        assert_eq!(stored.nonce, 0);
        assert_made_from_the_right_digest(&network, &stored);
        mined.push(stored);
    }
    assert_all_sound(&mut shadow, &mined);
}

#[test]
fn at_the_height_a_block_whose_identifier_was_made_with_the_old_digest_is_refused() {
    let mut mined = start_test_node_with("devnet", |network| {
        network.transactions_root_from = Some(ROOT_FROM);
    });
    mined.build_test_chain(2);
    assert_eq!(mined.tip().height, ROOT_FROM - 1);
    let network = mined.network().clone();
    let date = network.genesis_timestamp + 100 + 45 * ROOT_FROM;
    let rooted = mined.mine_test_block(date, &test_address("miner"), &[], 0);
    assert_eq!(rooted.height, ROOT_FROM);
    // The block as it should be.
    assert_eq!(rooted.hash, block_hash(&network, &rooted));
    assert_eq!(mined.node.keeper.judge(&rooted), Verdict::Sound);

    // The same block, with the identifier the old digest gives.
    let old = Block {
        hash: block_hash(&without_the_root(&network), &rooted),
        ..rooted.clone()
    };
    assert_ne!(old.hash, rooted.hash);
    assert_eq!(old.transactions, rooted.transactions);
    assert_eq!(mined.node.keeper.judge(&old), Verdict::BreaksARule);
    let _still = mined.node.keeper.hold_still();
    assert!(!mined.node.keeper.store(&old));
    assert_eq!(mined.node.keeper.height(), ROOT_FROM - 1);
    assert!(mined.node.keeper.store(&rooted));
    assert_eq!(mined.node.keeper.height(), ROOT_FROM);
}
