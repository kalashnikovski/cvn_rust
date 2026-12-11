//! The Go program's own tests of the work server for miners of other makes
//! (`E:\cvn_node\node\stratum_test.go`), translated.
//!
//! | Go test | Rust test | Notes |
//! |---|---|---|
//! | `TestExternalMinerFindsABlock` | `an_external_miner_finds_a_block` | Every assertion kept, with the real RandomX engine, as `tests/work_server.rs` uses it. It takes about 5 seconds on this machine (one 256 MiB engine is made, and a good nonce is looked for twice at a difficulty of 32; the Rust search tries sixteen nonces at a time on sixteen threads and takes the first that fits in order, as the Go search tries them one by one). |
//! | `TestWorkServerRefusesAMinerWithoutAnAddress` | `the_work_server_refuses_a_miner_without_an_address` | The node here has an engine that stands in for RandomX (the test is not about proofs). `CustomMinerAddress = ""` is a `WorkServer` made with an empty own address. |
//! | `TestWorkServerOnlyRunsOnRandomXNetworks` | `the_work_server_only_runs_on_randomx_networks` | In part. Kept: a network with no RandomX in its schedule is not `network_uses_randomx` and `WorkServer::start` starts nothing on it; the development network, as it is released, does use RandomX, and the work server starts on it. NOT carried over: `Params.StratumPort != 28083`. The Rust `Network` has no field for the port of the work server (it is an argument of `WorkServer::start`, given by the caller), so "devnet must offer mining work on port 28083" cannot be said of it here. The test does not start a server on 28083, which a real node on this machine may hold. |
//! | `TestMiningBlobLayout` | already translated: `crates/cvn-core/tests/go_format/stratum.rs`, `mining_blob_layout` | Left out here. |
//! | `TestWorkValueIsReadLastByteFirst` | `the_work_value_is_read_last_byte_first` | Not translated by name elsewhere (the vectors of `cvn-core/tests/answer_key.rs` and the page test of `mining_software_page.rs` hold the same facts, but not this test's own figures), so it is translated here: `work_value`, and the targets of difficulty 1 and 256 (`job_target_hex`, Go: `stratumTargetHex`). |
//!
//! Other differences from the Go tests:
//!
//! - Go reads `Params` and the chain through global state; here each test
//!   makes a node of its own (`start_node_with`), a work server on it, and a
//!   listener on 127.0.0.1.
//! - `startRandomXChain` gives a first difficulty of 4, which the test then
//!   sets to 32 (`Params.HeartbeatInitialDifficulty = 32`), and a key that
//!   changes every 4 blocks with a lag of 2. The node here is made with those
//!   settings and a first difficulty of 32.
//! - `atomic.StoreInt32(&externalMinersConnected, 0)` is a fresh
//!   `MinerSwitches`.
//! - The Go test closes every connection when it ends
//!   (`listenerThatRemembers`, `miningWork.Wait()`). Here the test ends its
//!   connections by dropping them.
//! - A Go test that fails stops with `t.Fatal`; here that is a `panic!`
//!   through `assert!`.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "../support/mod.rs"]
mod support;

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::{POW_BLOB_NONCE_OFFSET, POW_BLOB_SIZE, RandomX, job_target_hex, work_value};
use cvn_node::built_in_miner::MinerSwitches;
use cvn_node::work_server::{WorkSaid, WorkServer, WorkSettings, network_uses_randomx};
use serde_json::{Value, json};
use support::{NoRandomX, TestNode, start_node_with, test_network};

/// A well-formed address for a made-up owner (Go: `testAddress`).
fn test_address(name: &str) -> String {
    common::test_address(name)
}

// ---------------------------------------------------------------------------
// The engine and the node
// ---------------------------------------------------------------------------

/// One engine, held by the test and handed to the node it makes.
struct Engine(Arc<cvn_randomx::Verifier>);

impl RandomX for Engine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }
}

/// Go: `startRandomXChain(t, []PowEra{{FromHeight: 1, Algorithm: PowRandomX,
/// MinDifficulty: 32}})` and `Params.HeartbeatInitialDifficulty = 32`.
fn random_x_network() -> Network {
    test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 32;
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
    })
}

/// Go: `startWorkServerForTest`: a listener on 127.0.0.1 with a port of the
/// system's choosing, served by `serveMiningWork`.
struct WorkServerForTest {
    node: TestNode,
    switches: Arc<MinerSwitches>,
    address: SocketAddr,
}

fn start_work_server_for_test(node: TestNode, own_address: &str) -> WorkServerForTest {
    let switches = Arc::new(MinerSwitches::default());
    let said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::clone(&switches),
        own_address,
        WorkSettings::default(),
        Box::new(move |what| heard.lock().unwrap().push(what)),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address");
    std::thread::spawn(move || server.serve(listener));
    WorkServerForTest {
        node,
        switches,
        address,
    }
}

// ---------------------------------------------------------------------------
// A stand-in for external mining software
// ---------------------------------------------------------------------------

/// What a job in a message holds (Go: `minerJob`).
#[derive(Debug, Clone, Default)]
struct MinerJob {
    blob: String,
    job_id: String,
    target: String,
    algo: String,
    height: i64,
    seed_hash: String,
}

fn job_in(value: &Value) -> MinerJob {
    let text = |name: &str| value[name].as_str().unwrap_or("").to_string();
    MinerJob {
        blob: text("blob"),
        job_id: text("job_id"),
        target: text("target"),
        algo: text("algo"),
        height: value["height"].as_i64().unwrap_or(0),
        seed_hash: text("seed_hash"),
    }
}

/// Go: `fakeMiner`. It speaks the same protocol as XMRig and applies XMRig's
/// own rule for deciding whether a nonce is good: the top eight bytes of the
/// RandomX result, read lowest byte first, must be below the target the server
/// sent.
struct FakeMiner {
    reader: BufReader<TcpStream>,
    stream: TcpStream,
    next_id: i64,
}

impl FakeMiner {
    /// Go: `connectFakeMiner`.
    fn connect(address: SocketAddr) -> FakeMiner {
        let stream = TcpStream::connect(address).expect("the work server accepts");
        let _ = stream.set_nodelay(true);
        FakeMiner {
            reader: BufReader::new(stream.try_clone().expect("a second handle")),
            stream,
            next_id: 0,
        }
    }

    /// Go: `readMessage`, with its 20 seconds.
    fn read_message(&mut self) -> Value {
        self.stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("a read time");
        let mut line = Vec::new();
        if let Err(fault) = self.reader.read_until(b'\n', &mut line) {
            panic!("no message from the work server: {fault}");
        }
        assert!(!line.is_empty(), "no message from the work server: EOF");
        serde_json::from_slice(&line)
            .unwrap_or_else(|_| panic!("unreadable message {:?}", String::from_utf8_lossy(&line)))
    }

    /// Go: `call`. It sends a request and gives the answer to it (the
    /// result, and the error text), setting aside any work the server pushes
    /// in between.
    fn call(&mut self, method: &str, params: Value) -> (Value, String, Vec<MinerJob>) {
        self.next_id += 1;
        let request =
            json!({"id": self.next_id, "jsonrpc": "2.0", "method": method, "params": params});
        let mut bytes = request.to_string().into_bytes();
        bytes.push(b'\n');
        self.stream.write_all(&bytes).expect("the request goes out");
        let mut pushed = Vec::new();
        loop {
            let message = self.read_message();
            if message.get("method").and_then(Value::as_str) == Some("job") {
                pushed.push(job_in(&message["params"]));
                continue;
            }
            if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
                let text = error["message"].as_str().unwrap_or("").to_string();
                return (Value::Null, text, pushed);
            }
            return (
                message.get("result").cloned().unwrap_or(Value::Null),
                String::new(),
                pushed,
            );
        }
    }

    /// Go: `waitForPushedJob`.
    fn wait_for_pushed_job(&mut self) -> MinerJob {
        loop {
            let message = self.read_message();
            if message.get("method").and_then(Value::as_str) == Some("job") {
                return job_in(&message["params"]);
            }
        }
    }
}

/// Go: `fakeMiner.search`. It tries nonces the way mining software does and
/// gives the first that is good (`want_good`) or the first that is not. Sixteen
/// are worked out at once to save time; the first in order that fits is taken,
/// as the Go loop takes it.
fn search(engine: &cvn_randomx::Verifier, job: &MinerJob, want_good: bool) -> String {
    let blob = decode_hex(&job.blob).filter(|blob| blob.len() == POW_BLOB_SIZE);
    let blob = blob.unwrap_or_else(|| {
        panic!(
            "the blob should be {POW_BLOB_SIZE} bytes, got {:?}",
            job.blob
        )
    });
    let key = decode_hex(&job.seed_hash).unwrap_or_default();
    let target_bytes = decode_hex(&job.target).unwrap_or_default();
    assert_eq!(
        target_bytes.len(),
        8,
        "the target should be 8 bytes, got {:?}",
        job.target
    );
    let target = u64::from_le_bytes(target_bytes.try_into().expect("8 bytes"));
    let mut start = 0u32;
    while start < 100_000 {
        let nonces: Vec<u32> = (start..start + 16).collect();
        let works: Vec<(u32, u64)> = std::thread::scope(|scope| {
            let workers: Vec<_> = nonces
                .iter()
                .map(|nonce| {
                    let (blob, key) = (&blob, &key);
                    scope.spawn(move || {
                        let mut one = blob.clone();
                        one[POW_BLOB_NONCE_OFFSET..].copy_from_slice(&nonce.to_le_bytes());
                        let hash = engine.hash(key, &one).expect("RandomX failed");
                        let work = work_value(&hash);
                        (*nonce, u64::from_str_radix(&work[..16], 16).expect("hex"))
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("a worker"))
                .collect()
        });
        for (nonce, top) in works {
            if (top < target) == want_good {
                return hex_lower(&nonce.to_le_bytes());
            }
        }
        start += 16;
    }
    panic!("no suitable nonce found");
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

// Go: TestExternalMinerFindsABlock
#[test]
fn an_external_miner_finds_a_block() {
    let began = Instant::now();
    let engine = Arc::new(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()));
    let node = start_node_with(
        random_x_network(),
        "cvn_devnet.db",
        Box::new(Engine(Arc::clone(&engine))),
        1,
    );
    let served = start_work_server_for_test(node, &test_address("the node"));
    let keeper = Arc::clone(&served.node.keeper);
    let external = test_address("external");
    let balance_of = || -> i64 {
        keeper
            .with_chain(|chain| chain.balances())
            .expect("the coins can be read")
            .get(&external)
            .copied()
            .unwrap_or(0)
    };

    let mut miner = FakeMiner::connect(served.address);
    // Mining software commonly appends a rig name to the address.
    let (result, error_text, _) = miner.call(
        "login",
        json!({"login": format!("{external}.rig1"), "pass": "x", "agent": "test"}),
    );
    assert!(error_text.is_empty(), "login refused: {error_text}");
    let id = result["id"].as_str().unwrap_or("").to_string();
    assert!(
        result["status"] == "OK" && !id.is_empty(),
        "unexpected login reply: {result}"
    );
    let job = job_in(&result["job"]);
    assert!(
        job.height == 1
            && job.algo == "rx/0"
            && job.seed_hash.len() == 64
            && job.seed_hash == keeper.hash_at(0),
        "first job should be for block 1, keyed by the genesis block: {job:?}"
    );
    // The server answers the login and only then counts the miner, as the
    // Go server does, so the count may follow the answer by a moment.
    let counted_by = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while served.switches.external_miners.load(Ordering::SeqCst) != 1
        && std::time::Instant::now() < counted_by
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        served.switches.external_miners.load(Ordering::SeqCst),
        1,
        "the built-in miner should pause while an external miner is connected"
    );

    // A nonce that misses the target is refused and changes nothing.
    let zeros = "0".repeat(64);
    let bad = search(&engine, &job, false);
    let (_, error_text, _) = miner.call(
        "submit",
        json!({"id": id, "job_id": job.job_id, "nonce": bad, "result": zeros}),
    );
    assert!(
        error_text.contains("low difficulty"),
        "a nonce without enough work got {error_text:?}, want a low-difficulty refusal"
    );
    assert_eq!(keeper.height(), 0, "a refused nonce changed the chain");
    let (_, error_text, _) = miner.call(
        "submit",
        json!({"id": id, "job_id": "no-such-job", "nonce": "00000000"}),
    );
    assert!(
        !error_text.is_empty(),
        "a nonce for an unknown job was accepted"
    );

    // A good nonce becomes a block that pays the address given at login.
    let good_nonce = search(&engine, &job, true);
    let (result, error_text, mut pushed) = miner.call(
        "submit",
        json!({"id": id, "job_id": job.job_id, "nonce": good_nonce, "result": zeros}),
    );
    assert!(
        error_text.is_empty() && result.to_string().contains("OK"),
        "a good nonce was refused: {error_text} {result}"
    );
    let tip = keeper.tip();
    assert!(
        tip.height == 1 && tip.transactions[0].outputs[0].recipient == external,
        "block 1 should exist and pay the external miner: height {}",
        tip.height
    );
    assert_eq!(
        balance_of(),
        common::cvn("50"),
        "the external miner has {}, want 50",
        balance_of()
    );

    // The same nonce again is stale: the chain has moved on.
    let (_, error_text, more) = miner.call(
        "submit",
        json!({"id": id, "job_id": job.job_id, "nonce": good_nonce}),
    );
    assert!(
        !error_text.is_empty(),
        "a nonce for a block already found was accepted again"
    );
    pushed.extend(more);

    // New work for the next block arrives without being asked for.
    let mut next = match pushed.last() {
        Some(last) => last.clone(),
        None => miner.wait_for_pushed_job(),
    };
    while next.height < 2 {
        next = miner.wait_for_pushed_job();
    }
    assert!(
        next.height == 2 && next.job_id != job.job_id && next.blob != job.blob,
        "expected fresh work for block 2, got {next:?}"
    );
    let second_nonce = search(&engine, &next, true);
    let (_, error_text, _) = miner.call(
        "submit",
        json!({"id": id, "job_id": next.job_id, "nonce": second_nonce}),
    );
    assert!(
        error_text.is_empty(),
        "the second block was refused: {error_text}"
    );
    assert!(
        keeper.height() == 2 && balance_of() == common::cvn("100"),
        "after two blocks: height {}, balance {}",
        keeper.height(),
        balance_of()
    );

    drop(miner);
    let resumed = (0..100).any(|_| {
        if served.switches.external_miners.load(Ordering::SeqCst) == 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
        false
    });
    assert!(
        resumed,
        "the built-in miner should resume once the external miner disconnects"
    );
    eprintln!("an_external_miner_finds_a_block took {:?}", began.elapsed());
}

// Go: TestWorkServerRefusesAMinerWithoutAnAddress
#[test]
fn the_work_server_refuses_a_miner_without_an_address() {
    // The node's own address is nothing (Go: `CustomMinerAddress = ""`).
    let node = start_node_with(random_x_network(), "cvn_devnet.db", Box::new(NoRandomX), 1);
    let served = start_work_server_for_test(node, "");
    let mut miner = FakeMiner::connect(served.address);
    let (_, error_text, _) = miner.call("login", json!({"login": "not-an-address"}));
    assert!(
        !error_text.is_empty(),
        "a miner with no CVN address to pay was given work"
    );
}

// Go: TestWorkServerOnlyRunsOnRandomXNetworks. The last assertion of the Go
// test, `Params.StratumPort != 28083`, is not carried over: see the table at
// the top of this file.
#[test]
fn the_work_server_only_runs_on_randomx_networks() {
    // `Params.PowSchedule = nil`.
    let mut sha_only = Network::named_as_go("devnet").expect("the development network");
    sha_only.pow_schedule = Vec::new();
    assert!(
        !network_uses_randomx(&sha_only),
        "a network with no RandomX era uses RandomX"
    );
    let node = start_node_with(sha_only, "cvn_devnet.db", Box::new(NoRandomX), 1);
    let said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::new(MinerSwitches::default()),
        &test_address("the node"),
        WorkSettings::default(),
        Box::new(move |what: WorkSaid| heard.lock().unwrap().push(what)),
    );
    // A port that is free, not the development network's own (28083), which
    // a node on this machine may hold.
    let port = i64::from(
        TcpListener::bind("127.0.0.1:0")
            .expect("a port")
            .local_addr()
            .expect("its address")
            .port(),
    );
    assert_eq!(
        server.start(port, &[]),
        None,
        "a network that mines with SHA-256 must not start a work server"
    );
    assert!(said.lock().unwrap().is_empty());

    // `Params.PowSchedule = devnetParams.PowSchedule`: the development
    // network as it is released.
    let devnet = Network::named_as_go("devnet").expect("the development network");
    assert!(
        network_uses_randomx(&devnet),
        "devnet must offer mining work"
    );
    let node = start_node_with(devnet, "cvn_devnet.db", Box::new(NoRandomX), 1);
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::new(MinerSwitches::default()),
        &test_address("the node"),
        WorkSettings::default(),
        Box::new(|_| {}),
    );
    assert!(
        server.start(port, &[]).is_some(),
        "devnet must offer mining work"
    );
}

// Go: TestWorkValueIsReadLastByteFirst
#[test]
fn the_work_value_is_read_last_byte_first() {
    let mut hash = [0u8; 32];
    hash[31] = 0x01; // most significant
    hash[0] = 0xff; // least significant
    assert_eq!(
        work_value(&hash),
        format!("01{}ff", "00".repeat(30)),
        "work value is wrong"
    );
    assert!(
        job_target_hex(1) == "ffffffffffffffff" && job_target_hex(256) == "ffffffffffffff00",
        "targets: {} {}",
        job_target_hex(1),
        job_target_hex(256)
    );
}
