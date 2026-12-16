//! A pool that checks its miner's shares with the engine the program runs
//! with, code and all. The tests of the pool in `cvn-node` hand it an
//! engine that stands in for RandomX; this one is here because the memory
//! the code runs in is asked of the system by this program alone.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::address::address_with_body;
use cvn_core::difficulty::target_hex;
use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::{RandomX, work_value};
use cvn_node::built_in_miner::MinerSwitches;
use cvn_node::work_server::{PoolSide, WorkServer, WorkSettings};
use cvn_pool::PoolRecord;
use cvn_pool::work::ShareSettings;
use cvn_randomx::{Settings, Verifier};
use serde_json::Value;

use crate::support::{start_node_with, test_network};
use crate::{Engine, checking_engine, machine, miner_with_little_memory};

/// What the network asks of a block, and the pool of its miner: so little
/// that a few hashes find each.
const NETWORK_DIFFICULTY: i64 = 6;
const ASKED: i64 = 2;

/// The program's engine, with a count of what it is asked.
struct Counted {
    engine: Engine,
    plain: Arc<AtomicUsize>,
    quick: Arc<AtomicUsize>,
}

impl RandomX for Counted {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.plain.fetch_add(1, Ordering::SeqCst);
        self.engine.hash(key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.plain.fetch_add(1, Ordering::SeqCst);
        self.engine.hash_published(key, input)
    }

    fn hash_quick(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let hash = self.engine.hash_quick(published, key, input)?;
        self.quick.fetch_add(1, Ordering::SeqCst);
        Some(hash)
    }
}

struct Caller {
    reading: BufReader<TcpStream>,
    writing: TcpStream,
}

impl Caller {
    fn call(&mut self, method: &str, params: &str) -> Value {
        let line = format!("{{\"id\":1,\"method\":\"{method}\",\"params\":{params}}}\n");
        self.writing.write_all(line.as_bytes()).expect("sent");
        loop {
            let mut line = String::new();
            assert!(self.reading.read_line(&mut line).expect("an answer") > 0);
            let value: Value = serde_json::from_str(&line).expect("JSON");
            // Work pushed in between is passed over.
            if value["method"] != "job" {
                return value;
            }
        }
    }
}

// The fifth round of outside review, part R17, F-6: the pool's share check
// was tested with an engine that stands in for RandomX and never with the
// real one. A miner here works its hashes out for itself, from what the
// pool sent it, and the pool agrees about every one of them.
#[test]
fn a_pool_with_the_programs_own_engine_agrees_with_its_miner_about_every_nonce() {
    let network = test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 1,
            start_difficulty: 0,
        }];
        network.initial_difficulty = NETWORK_DIFFICULTY;
        network.published_randomx_from = Some(1);
    });
    let (plain, quick) = (Arc::default(), Arc::default());
    let engine = Counted {
        engine: Engine(
            Arc::new(checking_engine(&|_| String::new())),
            miner_with_little_memory(),
        ),
        plain: Arc::clone(&plain),
        quick: Arc::clone(&quick),
    };
    let node = start_node_with(network, "cvn_devnet.db", Box::new(engine), 1);
    let folder = tempfile::tempdir().expect("a folder");
    let record = Arc::new(
        PoolRecord::open(folder.path().join("pool.db"), node.keeper.clock.unix())
            .expect("a pool's record"),
    );
    let said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let server = WorkServer::new_pool(
        Arc::clone(&node.keeper),
        Arc::new(MinerSwitches::default()),
        PoolSide {
            record: Arc::clone(&record),
            address: address_with_body(&"a".repeat(40)),
            settings: ShareSettings {
                start_difficulty: ASKED,
                min_share_difficulty: ASKED,
                retarget_shares: 1_000,
                ..ShareSettings::default()
            },
            listen_host: "127.0.0.1".to_string(),
        },
        WorkSettings::default(),
        Box::new(move |what| heard.lock().unwrap().push(what)),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let at = listener.local_addr().expect("its address");
    std::thread::spawn(move || server.serve(listener));

    let writing = TcpStream::connect(at).expect("the pool accepts");
    let reading = BufReader::new(writing.try_clone().expect("the same connection"));
    let mut caller = Caller { reading, writing };
    let miners_address = address_with_body(&"b".repeat(40));
    let reply = caller.call("login", &format!(r#"{{"login":"{miners_address}"}}"#));
    let job = &reply["result"]["job"];
    let text = |name: &str| job[name].as_str().unwrap_or_else(|| panic!("{reply}"));
    let key = decode_hex(text("seed_hash")).expect("a key");
    let mut blob = decode_hex(text("blob")).expect("a blob");
    let tail = blob.len() - 4;

    let miner = Verifier::new(Settings::cvn());
    let (mut shares, mut short) = (0, 0);
    for nonce in 0u32..200 {
        blob[tail..].copy_from_slice(&nonce.to_le_bytes());
        let hash = miner.hash_published(&key, &blob).expect("a hash");
        let work = work_value(&hash);
        let (is_share, is_block) = (
            work <= target_hex(ASKED),
            work <= target_hex(NETWORK_DIFFICULTY),
        );
        let before = (plain.load(Ordering::SeqCst), quick.load(Ordering::SeqCst));
        let answer = caller.call(
            "submit",
            &format!(
                r#"{{"job_id":"{}","nonce":"{}","result":"{}"}}"#,
                text("job_id"),
                hex_lower(&nonce.to_le_bytes()),
                hex_lower(&hash)
            ),
        );
        if !is_share {
            assert_eq!(answer["error"]["message"], "low difficulty share");
            short += 1;
            continue;
        }
        assert_eq!(answer["result"]["status"], "OK", "{answer}");
        shares += 1;
        if is_block {
            break;
        }
        if machine::runnable_memory(4096).is_some() {
            let after = (plain.load(Ordering::SeqCst), quick.load(Ordering::SeqCst));
            assert_eq!(after, (before.0, before.1 + 1), "by the code alone");
        }
    }
    assert_eq!(record.shares_held(), shares, "{short} fell short");
    let end = Instant::now() + Duration::from_secs(60);
    while node.keeper.height() < 1 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(node.keeper.height(), 1, "{:?}", said.lock().unwrap());
    assert_eq!(record.waiting_blocks().len(), 1);
}
