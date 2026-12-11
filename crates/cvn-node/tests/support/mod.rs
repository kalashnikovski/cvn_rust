//! What the tests of the node share: a node on a file of its own, a clock a
//! test sets, and web servers that play other nodes.
//!
//! The other nodes are asked over HTTP, as a node asks them, through
//! `cvn_net::sync::Asker`. A server here answers as the stand-in of the Go
//! program's tests does (`newStandInPeer` in `audit_sync_test.go`), and as
//! the Go answer tool's does (`answer_key_pass_test.go`).

#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cvn_core::block::block_work;
use cvn_core::difficulty::HEARTBEAT_MIN_DIFFICULTY;
use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_core::wire::{Block, Transaction};
use cvn_net::asks::Asks;
use cvn_net::sync::{Around, Asker};
use cvn_node::{Clock, Keeper, Others};
use cvn_store::StoredChain;
use num_bigint::BigUint;

/// The moment a test node takes as "now", in seconds since 1970, unless a
/// test sets another. It is later than any date a test gives a block.
pub const NOW: i64 = 3_000_000_000;

/// No RandomX at all. Test chains are mined with plain SHA-256.
pub struct NoRandomX;

impl RandomX for NoRandomX {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        None
    }
}

/// A clock that shows what a test sets. Waits are measured from the
/// machine's own clock, moved on by as much as the test says.
pub struct SetClock {
    unix: AtomicI64,
    started: Instant,
    moved_on: Mutex<Duration>,
}

impl SetClock {
    pub fn new() -> Self {
        SetClock {
            unix: AtomicI64::new(NOW),
            started: Instant::now(),
            moved_on: Mutex::new(Duration::ZERO),
        }
    }

    pub fn set_unix(&self, seconds: i64) {
        self.unix.store(seconds, Ordering::SeqCst);
    }

    /// Lets so much time pass at once.
    pub fn move_on(&self, by: Duration) {
        *self.moved_on.lock().unwrap() += by;
    }
}

impl Clock for SetClock {
    fn unix(&self) -> i64 {
        self.unix.load(Ordering::SeqCst)
    }

    fn unix_nanos(&self) -> i64 {
        let since = self.started.elapsed() + *self.moved_on.lock().unwrap();
        self.unix()
            .wrapping_mul(1_000_000_000)
            .wrapping_add(since.as_nanos() as i64)
    }

    fn instant(&self) -> Instant {
        Instant::now() + *self.moved_on.lock().unwrap()
    }
}

/// What a node says of its own chain when asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub height: i64,
    /// Empty: it does not say how much work its chain holds.
    pub work: String,
}

/// What a stand-in does when asked for blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Batch {
    Blocks,
    None,
    Refuse,
}

/// What a test has a stand-in do when it is asked something.
type Hook = Box<dyn Fn(&str, i64) + Send + Sync>;

/// Another node, played by a web server on this machine.
pub struct StandIn {
    pub name: String,
    /// Its chain from the first block on, each block as it is sent.
    pub blocks: Mutex<Vec<String>>,
    /// The identifier of each of those blocks.
    pub hashes: Mutex<Vec<String>>,
    pub no_block_hash: AtomicBool,
    pub no_tip: AtomicBool,
    pub silent: AtomicBool,
    pub claims: Mutex<Vec<Claim>>,
    pub claims_go_round: AtomicBool,
    pub batches: Mutex<Vec<Batch>>,
    pub batch_size: Mutex<usize>,
    /// How often it was asked, by path.
    pub asked: Mutex<HashMap<String, i64>>,
    claims_made: Mutex<usize>,
    /// Called with the path and how often that path has now been asked,
    /// before the answer is given.
    on_request: Mutex<Option<Hook>>,
    pub url: OnceLock<String>,
}

/// The total work of some blocks, as a node says its own.
pub fn work_of(blocks: &[Block]) -> String {
    blocks.iter().map(block_work).sum::<u128>().to_string()
}

impl StandIn {
    /// A node that holds these blocks, each as it is sent, with these
    /// identifiers, and claims what it is told.
    pub fn of_texts(
        name: &str,
        blocks: Vec<String>,
        hashes: Vec<String>,
        claims: Vec<Claim>,
    ) -> Arc<Self> {
        Arc::new(StandIn {
            name: name.to_string(),
            blocks: Mutex::new(blocks),
            hashes: Mutex::new(hashes),
            no_block_hash: AtomicBool::new(false),
            no_tip: AtomicBool::new(false),
            silent: AtomicBool::new(false),
            claims: Mutex::new(claims),
            claims_go_round: AtomicBool::new(false),
            batches: Mutex::new(Vec::new()),
            batch_size: Mutex::new(0),
            asked: Mutex::new(HashMap::new()),
            claims_made: Mutex::new(0),
            on_request: Mutex::new(None),
            url: OnceLock::new(),
        })
    }

    /// A node that holds a chain and says so truthfully (Go:
    /// `newStandInPeer`).
    pub fn honest(name: &str, chain: &[Block]) -> Arc<Self> {
        StandIn::of_texts(
            name,
            chain.iter().map(Block::to_json).collect(),
            chain.iter().map(|block| block.hash.clone()).collect(),
            vec![Claim {
                height: chain.len() as i64 - 1,
                work: work_of(chain),
            }],
        )
    }

    pub fn claim(&self, height: i64, work: &str) {
        *self.claims.lock().unwrap() = vec![Claim {
            height,
            work: work.to_string(),
        }];
    }

    pub fn on_request(&self, hook: impl Fn(&str, i64) + Send + Sync + 'static) {
        *self.on_request.lock().unwrap() = Some(Box::new(hook));
    }

    pub fn asked(&self, path: &str) -> i64 {
        self.asked.lock().unwrap().get(path).copied().unwrap_or(0)
    }

    pub fn url(&self) -> String {
        self.url.get().expect("the stand-in is serving").clone()
    }

    /// The status and the body of the answer to one request.
    fn answer(&self, path: &str, query: &str) -> (u16, String) {
        let nth = {
            let mut asked = self.asked.lock().unwrap();
            let count = asked.entry(path.to_string()).or_insert(0);
            *count += 1;
            *count
        };
        if let Some(hook) = self.on_request.lock().unwrap().as_ref() {
            hook(path, nth);
        }
        let not_found = || (404, "404 page not found\n".to_string());
        let unavailable = || (503, "unavailable\n".to_string());
        if self.silent.load(Ordering::SeqCst) && path != "/tip" && path != "/block" {
            return unavailable();
        }
        let number = |name: &str| -> Option<i64> {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
                .and_then(|text| text.parse::<i64>().ok())
        };
        match path {
            "/tip" | "/block" => {
                if path == "/tip" && self.no_tip.load(Ordering::SeqCst) {
                    return not_found();
                }
                let claims = self.claims.lock().unwrap();
                let mut at = {
                    let mut made = self.claims_made.lock().unwrap();
                    *made += 1;
                    *made - 1
                };
                if at >= claims.len() {
                    at = if self.claims_go_round.load(Ordering::SeqCst) {
                        at % claims.len()
                    } else {
                        claims.len() - 1
                    };
                }
                let claim = &claims[at];
                if claim.work.is_empty() {
                    (200, format!(r#"{{"current_height":{}}}"#, claim.height))
                } else {
                    (
                        200,
                        format!(
                            r#"{{"current_height":{},"total_work":"{}"}}"#,
                            claim.height, claim.work
                        ),
                    )
                }
            }
            "/blockhash" => {
                let hashes = self.hashes.lock().unwrap();
                match number("height") {
                    Some(height)
                        if !self.no_block_hash.load(Ordering::SeqCst)
                            && height >= 0
                            && (height as usize) < hashes.len() =>
                    {
                        (
                            200,
                            format!(
                                r#"{{"height":{height},"hash":"{}"}}"#,
                                hashes[height as usize]
                            ),
                        )
                    }
                    _ => not_found(),
                }
            }
            "/blocks/batch" => {
                let does = {
                    let batches = self.batches.lock().unwrap();
                    if batches.is_empty() {
                        Batch::Blocks
                    } else {
                        batches[((nth - 1) as usize).min(batches.len() - 1)]
                    }
                };
                if does == Batch::Refuse {
                    return unavailable();
                }
                let most = match *self.batch_size.lock().unwrap() {
                    0 => 512,
                    most => most,
                };
                let blocks = self.blocks.lock().unwrap();
                let mut batch: Vec<&str> = Vec::new();
                if let (Batch::Blocks, Some(start)) = (does, number("start")) {
                    let mut height = start;
                    while height >= 0 && (height as usize) < blocks.len() && batch.len() < most {
                        batch.push(&blocks[height as usize]);
                        height += 1;
                    }
                }
                (200, format!("[{}]", batch.join(",")))
            }
            _ => not_found(),
        }
    }

    /// Starts the web server, and gives its address.
    pub fn serve(self: &Arc<Self>) -> String {
        self.serve_at("127.0.0.1")
    }

    /// Starts the web server, with its address written under another name
    /// for this machine.
    pub fn serve_at(self: &Arc<Self>, host: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let port = listener.local_addr().expect("its address").port();
        let stand_in = Arc::clone(self);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let stand_in = Arc::clone(&stand_in);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
                    let mut first = String::new();
                    if reader.read_line(&mut first).is_err() {
                        return;
                    }
                    loop {
                        let mut line = String::new();
                        match reader.read_line(&mut line) {
                            Ok(count) if count > 2 => {}
                            _ => break,
                        }
                    }
                    let target = first.split(' ').nth(1).unwrap_or_default();
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));
                    let (status, body) = stand_in.answer(path, query);
                    let mut stream = stream;
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        let url = format!("http://{host}:{port}");
        let _ = self.url.set(url.clone());
        url
    }
}

/// The rest of the node, as far as catching up asks of it: the other nodes
/// are asked over HTTP, and which of them a pass may ask is worked out as a
/// node works it out.
pub struct World {
    asks: Asks,
    keeper: OnceLock<Weak<Keeper>>,
    /// The seeds' download addresses.
    pub seeds: Mutex<Vec<String>>,
    /// The nodes the owner named.
    pub operator: Mutex<Vec<String>>,
    pub private: AtomicBool,
    /// The blocks taken off, each time some were, and the blocks stored.
    pub removed: Mutex<Vec<Vec<Block>>>,
    pub stored: Mutex<Vec<Block>>,
    /// The addresses nothing is taken from, by the names the limits keep
    /// for them.
    pub refused: Mutex<Vec<String>>,
    /// The transfers handed in over HTTP that were to be passed on.
    pub taken: Mutex<Vec<Transaction>>,
}

impl World {
    pub fn new() -> Arc<Self> {
        Arc::new(World {
            asks: Asks::new(),
            keeper: OnceLock::new(),
            seeds: Mutex::new(Vec::new()),
            operator: Mutex::new(Vec::new()),
            private: AtomicBool::new(false),
            removed: Mutex::new(Vec::new()),
            stored: Mutex::new(Vec::new()),
            refused: Mutex::new(Vec::new()),
            taken: Mutex::new(Vec::new()),
        })
    }

    fn keeper(&self) -> Arc<Keeper> {
        self.keeper
            .get()
            .and_then(Weak::upgrade)
            .expect("the node is running")
    }

    fn asker(&self) -> Asker<'_> {
        Asker { asks: &self.asks }
    }
}

impl Others for World {
    fn tiers(&self) -> Vec<Vec<String>> {
        let keeper = self.keeper();
        let operator = self.operator.lock().unwrap().clone();
        let seeds = self.seeds.lock().unwrap().clone();
        let private = self.private.load(Ordering::SeqCst);
        keeper.sources.tiers(
            &Around {
                operator: &operator,
                seed_urls: &seeds,
                sync_port: 28081,
                heard: &[],
                wire_sources: &[],
                skip_on_this_machine: &|_| false,
                known_gateways: &|_| Vec::new(),
                has_answered: &|_| false,
                // A private node calls the seeds and the nodes its owner
                // named, which are not asked this.
                may_call: &|_| !private,
                is_refused: &|_| false,
            },
            keeper.clock.instant(),
        )
    }

    fn chain_status(&self, source: &str) -> (i64, Option<BigUint>) {
        self.asker().chain_status(source, |_| {})
    }

    fn block_hash(&self, source: &str, height: i64) -> Option<String> {
        self.asker().block_hash(source, height)
    }

    fn block_batch(&self, source: &str, start: i64) -> (Vec<Block>, bool) {
        self.asker().block_batch(source, start)
    }

    fn blocks_removed(&self, removed: &[Block]) {
        self.removed.lock().unwrap().push(removed.to_vec());
    }

    fn block_stored(&self, block: &Block) {
        self.stored.lock().unwrap().push(block.clone());
    }

    fn refuses(&self, host: &str) -> bool {
        self.refused
            .lock()
            .unwrap()
            .contains(&cvn_net::room::address_key(host))
    }

    fn transfer_taken(&self, transfer: &Transaction) {
        self.taken.lock().unwrap().push(transfer.clone());
    }

    fn operator_sources(&self) -> Vec<String> {
        self.operator.lock().unwrap().clone()
    }

    fn seed_urls(&self) -> Vec<String> {
        self.seeds.lock().unwrap().clone()
    }

    fn is_private(&self) -> bool {
        self.private.load(Ordering::SeqCst)
    }
}

/// A node on a file of its own.
pub struct TestNode {
    pub keeper: Arc<Keeper>,
    pub world: Arc<World>,
    pub clock: Arc<SetClock>,
    // Removed with the file when the test ends.
    _folder: tempfile::TempDir,
}

/// The settings of a test chain: the named network, mined with the fast
/// hash, so that a chain of dozens of blocks takes a moment (Go:
/// `startTestChain`).
pub fn test_network(name: &str, prepare: impl FnOnce(&mut Network)) -> Network {
    let mut network =
        Network::named_as_go(name).unwrap_or_else(|error| panic!("select network: {error}"));
    if !network.pow_schedule.is_empty() {
        network.pow_schedule.clear();
        network.initial_difficulty = HEARTBEAT_MIN_DIFFICULTY;
    }
    prepare(&mut network);
    network
}

/// Starts a node on a new file with these settings. It has no RandomX and
/// one core to check proofs on.
pub fn start_node(network: Network, database_file: &str) -> TestNode {
    start_node_with(network, database_file, Box::new(NoRandomX), 1)
}

/// Starts a node on a new file with these settings, with this engine for
/// its RandomX hashes and so many cores to check proofs on.
pub fn start_node_with(
    network: Network,
    database_file: &str,
    engine: Box<dyn RandomX + Send + Sync>,
    threads: usize,
) -> TestNode {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let chain =
        StoredChain::open(folder.path().join("chain.redb"), network).expect("a new chain file");
    let world = World::new();
    let clock = Arc::new(SetClock::new());
    let keeper = Arc::new(Keeper::new(
        chain,
        engine,
        threads,
        Arc::clone(&clock) as Arc<dyn Clock>,
        Arc::clone(&world) as Arc<dyn Others>,
        database_file,
    ));
    let _ = world.keeper.set(Arc::downgrade(&keeper));
    TestNode {
        keeper,
        world,
        clock,
        _folder: folder,
    }
}

impl TestNode {
    /// Stores a block as the Go program's `SaveBlockToStorageInternal`
    /// stores one in a set-up: unjudged, with the transfers it carries
    /// taken out of those that wait and the balances brought up to date.
    pub fn hold(&self, block: &Block) {
        let _still = self.keeper.hold_still();
        assert!(
            self.keeper.store(block),
            "set-up: block #{} was not stored: {:?}",
            block.height,
            self.keeper
                .take_said()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        );
    }

    /// The node's chain from the first block on (Go: `localChain`).
    pub fn chain(&self) -> Vec<Block> {
        (0..=self.keeper.height())
            .map(|height| self.keeper.block_at(height).expect("a block of the chain"))
            .collect()
    }
}
