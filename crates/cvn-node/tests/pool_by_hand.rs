//! The work server of a node that runs a pool.
//!
//! Each expected figure and sentence is worked out from the Go source (the
//! parts of `stratum.go` and `pool.go` that ask `poolRunning`, and
//! `pool_inblock.go`), and the comment above each test names the Go
//! function.
//!
//! None of these tests is about the proof of work itself, so the node is
//! handed an engine that stands in for RandomX: the hash it gives a nonce
//! meets every difficulty up to that nonce and none above it, and nonce
//! nought meets every difficulty. A miner in a test so chooses what its
//! answer is worth: with a network difficulty of 1,000 and a miner asked
//! for 100, nonce 99 is an answer without the work, nonce 100 a share, and
//! nonce 1,000 a block.
//!
//! Nothing here leaves this machine.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
mod support;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_node::built_in_miner::MinerSwitches;
use cvn_node::keeper::Clock;
use cvn_node::pool_node::PoolNode;
use cvn_node::start::pool_pay::{PayCommand, PayPages, pay_key_beside, pay_out};
use cvn_node::start::voice::{Kept, Voice};
use cvn_node::start::wallet::{HideTyping, OverHttp};
use cvn_node::start::window::{Shown, Speeds, activity_line, drawn};
use cvn_node::web::{BodyInMemory, Limits, Serving, Site, request_from_bytes, serve};
use cvn_node::work_server::{PoolSide, WorkSaid, WorkServer, WorkSettings};
use cvn_pool::pay::{Paying, Settings, Told};
use cvn_pool::payments::PaymentState;
use cvn_pool::work::ShareSettings;
use cvn_pool::{BlockState, PoolRecord};
use cvn_wallet::nodes::{Answer, Web};
use serde_json::Value;
use support::{TestNode, start_node_with, test_network};

/// The network's difficulty in these tests, and what a miner is asked for.
const NETWORK_DIFFICULTY: i64 = 1_000;
const ASKED: i64 = 100;

fn character(code_point: u32) -> char {
    char::from_u32(code_point).expect("a character")
}

/// The pick the pool's lines begin with, as a picture.
fn pick() -> String {
    format!("{}{}", character(0x26cf), character(0xfe0f))
}

// ---------------------------------------------------------------------------
// The engine and the node
// ---------------------------------------------------------------------------

/// An engine that is no RandomX: what it gives a nonce meets every
/// difficulty up to the nonce. While `failing` is set it gives nothing at
/// all, as an engine that could not be made.
///
/// It counts the hashes asked for the plain way (`hash`) and the quick way
/// (`hash_quick`, which a real engine works out with the programs made into
/// the processor's own code). While `quick_says` holds a number, the quick
/// way gives every nonce the hash of that one, as code with a fault might.
/// While `no_quick_way` is set it has only the plain one, as with
/// `CVN_NO_JIT` or on a processor no code is made for.
/// The plain way waits for as long as a test holds `plain_waits`, and the
/// quick way for as long as it holds `quick_waits`.
#[derive(Default)]
struct ByNonce {
    failing: Arc<AtomicBool>,
    plain: Arc<AtomicUsize>,
    /// Hashes begun the plain way, those that wait among them.
    plain_begun: Arc<AtomicUsize>,
    quick: Arc<AtomicUsize>,
    quick_says: Arc<Mutex<Option<u32>>>,
    no_quick_way: Arc<AtomicBool>,
    /// Whether the quick way was last asked for the published hash.
    quick_published: Arc<Mutex<Option<bool>>>,
    plain_waits: Arc<Mutex<()>>,
    quick_waits: Arc<Mutex<()>>,
}

impl ByNonce {
    fn worked_out(&self, input: &[u8]) -> Option<[u8; 32]> {
        let tail = input.len().checked_sub(4)?;
        self.hash_of(u32::from_le_bytes(input[tail..].try_into().ok()?))
    }

    fn hash_of(&self, nonce: u32) -> Option<[u8; 32]> {
        if self.failing.load(Ordering::SeqCst) {
            return None;
        }
        let mut hash = [0u8; 32];
        if nonce > 0 {
            // The hash is a number with its lowest byte first: the largest
            // a difficulty of `nonce` lets through, to its upper half.
            hash[16..].copy_from_slice(&(u128::MAX / u128::from(nonce)).to_le_bytes());
        }
        Some(hash)
    }
}

impl RandomX for ByNonce {
    fn hash(&self, _key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.plain_begun.fetch_add(1, Ordering::SeqCst);
        drop(self.plain_waits.lock().unwrap());
        self.plain.fetch_add(1, Ordering::SeqCst);
        self.worked_out(input)
    }

    fn hash_quick(&self, published: bool, _key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if self.no_quick_way.load(Ordering::SeqCst) {
            return None;
        }
        self.quick.fetch_add(1, Ordering::SeqCst);
        drop(self.quick_waits.lock().unwrap());
        *self.quick_published.lock().unwrap() = Some(published);
        match *self.quick_says.lock().unwrap() {
            Some(nonce) => self.hash_of(nonce),
            None => self.worked_out(input),
        }
    }
}

fn pool_network() -> Network {
    test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = NETWORK_DIFFICULTY;
    })
}

fn address_of(name: &str) -> String {
    common::test_address(name)
}

fn pools_address() -> String {
    address_of("the pool")
}

/// What a pool asks of its miners in these tests: a hundred to begin with,
/// and no second look at a miner unless a test asks for one.
fn share_settings() -> ShareSettings {
    ShareSettings {
        start_difficulty: ASKED,
        min_share_difficulty: 10,
        retarget_shares: 1_000,
        ..ShareSettings::default()
    }
}

/// Work is built afresh whenever it is asked for, and pushed only when
/// the pool has a reason to.
fn work_settings() -> WorkSettings {
    WorkSettings {
        job_at_most_every: Duration::ZERO,
        ..WorkSettings::default()
    }
}

type Said = Arc<Mutex<Vec<WorkSaid>>>;

/// A pool, serving its miners on a listener of its own.
struct Pool {
    node: TestNode,
    server: Arc<WorkServer>,
    record: Arc<PoolRecord>,
    switches: Arc<MinerSwitches>,
    said: Said,
    address: SocketAddr,
    failing: Arc<AtomicBool>,
    /// Hashes the engine was asked for the plain way, and the quick way.
    plain: Arc<AtomicUsize>,
    plain_begun: Arc<AtomicUsize>,
    quick: Arc<AtomicUsize>,
    quick_says: Arc<Mutex<Option<u32>>>,
    no_quick_way: Arc<AtomicBool>,
    quick_published: Arc<Mutex<Option<bool>>>,
    plain_waits: Arc<Mutex<()>>,
    quick_waits: Arc<Mutex<()>>,
    _folder: tempfile::TempDir,
}

impl Pool {
    fn serving() -> Pool {
        Pool::serving_with(share_settings(), work_settings())
    }

    fn serving_with(shares: ShareSettings, work: WorkSettings) -> Pool {
        Pool::serving_as(shares, work, &pools_address(), pool_network())
    }

    /// A pool whose blocks pay `address`, on a network of the test's own.
    fn serving_as(
        shares: ShareSettings,
        work: WorkSettings,
        address: &str,
        network: Network,
    ) -> Pool {
        let engine = ByNonce::default();
        let failing = Arc::clone(&engine.failing);
        let (plain, plain_begun, quick) = (
            Arc::clone(&engine.plain),
            Arc::clone(&engine.plain_begun),
            Arc::clone(&engine.quick),
        );
        let (quick_says, quick_published, no_quick_way, plain_waits) = (
            Arc::clone(&engine.quick_says),
            Arc::clone(&engine.quick_published),
            Arc::clone(&engine.no_quick_way),
            Arc::clone(&engine.plain_waits),
        );
        let quick_waits = Arc::clone(&engine.quick_waits);
        let node = start_node_with(network, "cvn_devnet.db", Box::new(engine), 1);
        let folder = tempfile::tempdir().expect("a folder for the pool's record");
        let record = Arc::new(
            PoolRecord::open(
                folder.path().join("pool_devnet.db"),
                node.keeper.clock.unix(),
            )
            .expect("a pool's record"),
        );
        let switches = Arc::new(MinerSwitches::default());
        let said: Said = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&said);
        let server = WorkServer::new_pool(
            Arc::clone(&node.keeper),
            Arc::clone(&switches),
            PoolSide {
                record: Arc::clone(&record),
                address: address.to_string(),
                settings: shares,
                listen_host: "127.0.0.1".to_string(),
            },
            work,
            Box::new(move |what| heard.lock().unwrap().push(what)),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let address = listener.local_addr().expect("its address");
        let serving = Arc::clone(&server);
        std::thread::spawn(move || serving.serve(listener));
        Pool {
            node,
            server,
            record,
            switches,
            said,
            address,
            failing,
            plain,
            plain_begun,
            quick,
            quick_says,
            no_quick_way,
            quick_published,
            plain_waits,
            quick_waits,
            _folder: folder,
        }
    }

    fn lines(&self) -> Vec<String> {
        self.said
            .lock()
            .unwrap()
            .iter()
            .map(|what| what.printed("15:04:05"))
            .collect()
    }

    fn has_said(&self, part: &str) -> bool {
        self.lines().iter().any(|line| line.contains(part))
    }

    fn has_noted(&self, line: &str) -> bool {
        self.said
            .lock()
            .unwrap()
            .contains(&WorkSaid::Noted(line.to_string()))
    }

    fn height(&self) -> i64 {
        self.node.keeper.height()
    }
}

fn until(what: impl Fn() -> bool, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    what()
}

// ---------------------------------------------------------------------------
// A miner
// ---------------------------------------------------------------------------

struct Miner {
    stream: TcpStream,
    held: Vec<u8>,
    pushed: Vec<Value>,
    next_id: i64,
    session: String,
    /// The work it was given last.
    job: Value,
}

impl Miner {
    /// Connects and logs in as an address.
    fn logged_in(pool: &Pool, address: &str) -> Miner {
        let stream = TcpStream::connect_timeout(&pool.address, Duration::from_secs(3))
            .expect("the pool accepts");
        Miner::logged_in_over(stream, address)
    }

    /// Logs in as an address over a connection that is open already.
    fn logged_in_over(stream: TcpStream, address: &str) -> Miner {
        let _ = stream.set_nodelay(true);
        let mut miner = Miner {
            stream,
            held: Vec::new(),
            pushed: Vec::new(),
            next_id: 0,
            session: String::new(),
            job: Value::Null,
        };
        let reply = miner.call(
            "login",
            &format!(r#"{{"login":"{address}","pass":"x","agent":"test"}}"#),
        );
        let result = reply
            .as_ref()
            .and_then(|reply| reply.get("result"))
            .cloned()
            .unwrap_or(Value::Null);
        miner.session = result["id"]
            .as_str()
            .unwrap_or_else(|| panic!("no session in the answer to a login: {reply:?}"))
            .to_string();
        miner.job = result["job"].clone();
        miner
    }

    /// The next line, or nothing if none comes in time or the pool hung
    /// up.
    fn hear(&mut self, within: Duration) -> Option<Value> {
        let end = Instant::now() + within;
        loop {
            if let Some(at) = self.held.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.held.drain(..=at).collect();
                return serde_json::from_slice(&line[..line.len() - 1]).ok();
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || self.stream.set_read_timeout(Some(left)).is_err() {
                return None;
            }
            let mut piece = [0u8; 4096];
            match self.stream.read(&mut piece) {
                Ok(0) | Err(_) => return None,
                Ok(count) => self.held.extend_from_slice(&piece[..count]),
            }
        }
    }

    /// The answer to a request, setting aside any work pushed in between.
    fn call(&mut self, method: &str, params: &str) -> Option<Value> {
        self.next_id += 1;
        let line = format!(
            "{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":\"{method}\",\"params\":{params}}}\n",
            self.next_id
        );
        let _ = self.stream.write_all(line.as_bytes());
        // A share is checked with RandomX before it is answered. On a
        // slow machine, in a build for testing, that has taken more than
        // six seconds (GitHub's Windows runner, 16 December 2026). A pool
        // that has closed the connection is heard at once all the same.
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let value = self.hear(end.saturating_duration_since(Instant::now()))?;
            if value.get("method").and_then(Value::as_str) == Some("job") {
                self.pushed.push(value["params"].clone());
                continue;
            }
            return Some(value);
        }
    }

    /// The next work the pool pushes, or nothing if none comes in time.
    fn next_push(&mut self, within: Duration) -> Option<Value> {
        if !self.pushed.is_empty() {
            return Some(self.pushed.remove(0));
        }
        let end = Instant::now() + within;
        loop {
            let value = self.hear(end.saturating_duration_since(Instant::now()))?;
            if value.get("method").and_then(Value::as_str) == Some("job") {
                return Some(value["params"].clone());
            }
        }
    }

    /// Asks for fresh work and keeps it.
    fn fresh_work(&mut self) {
        let reply = self
            .call("getjob", "{}")
            .expect("an answer to a request for work");
        self.job = reply["result"].clone();
        assert!(self.job["job_id"].is_string(), "no work in {reply}");
    }

    /// Hands in a nonce for the work it holds. Nothing is an answer that
    /// was counted; otherwise what the pool said against it.
    fn submit(&mut self, nonce: u32) -> Option<String> {
        self.submit_saying(nonce, "")
    }

    /// The same, with more said in the request: mining software sends the
    /// hash it found as `result`.
    fn submit_saying(&mut self, nonce: u32, more: &str) -> Option<String> {
        let job_id = self.job["job_id"]
            .as_str()
            .expect("work to answer")
            .to_string();
        let nonce_hex: String = nonce
            .to_le_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let reply = self
            .call(
                "submit",
                &format!(
                    r#"{{"id":"{}","job_id":"{job_id}","nonce":"{nonce_hex}"{more}}}"#,
                    self.session
                ),
            )
            .unwrap_or(Value::Null);
        match reply["error"]["message"].as_str() {
            Some(refused) => Some(refused.to_string()),
            None => {
                assert_eq!(reply["result"]["status"], "OK", "{reply}");
                None
            }
        }
    }
}

/// The difficulty a job asks for, read from its target as mining software
/// reads it: the largest value of the top eight bytes, lowest byte first.
fn asked_by(job: &Value) -> i64 {
    let target = job["target"].as_str().expect("a target in the work");
    let bytes: Vec<u8> = (0..target.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&target[at..at + 2], 16).expect("hex"))
        .collect();
    let largest = u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
    i64::try_from(u64::MAX / largest).expect("a difficulty")
}

/// What the reward of the block at a height pays: each address and its
/// units, in the order of the outputs.
fn reward_of(pool: &Pool, height: i64) -> Vec<(String, i64)> {
    let block = pool.node.keeper.block_at(height).expect("the block");
    block.transactions[0]
        .outputs
        .iter()
        .map(|output| (output.recipient.clone(), output.amount.units()))
        .collect()
}

// ---------------------------------------------------------------------------
// Shares
// ---------------------------------------------------------------------------

// Go: `newJob` (`job.shareDifficulty = c.shareDifficultyFor(...)`),
// `describe` (`stratumTargetHex(j.askedDifficulty())`) and `submitShare`: an
// answer that meets the miner's own difficulty is recorded as a share, with
// that difficulty as its weight, and is no block.
#[test]
fn a_miner_is_asked_for_its_own_difficulty_and_what_meets_it_is_a_share() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(asked_by(&miner.job), ASKED);

    assert_eq!(miner.submit(100), None);
    assert_eq!(pool.record.shares_held(), 1);
    let (account, work) = pool.record.account(&address_of("anna"), NETWORK_DIFFICULTY);
    assert_eq!(work, ASKED, "the share weighs what the miner was asked for");
    assert_eq!(account.earned, 0);
    assert_eq!(pool.height(), 0, "a share is no block");
    assert!(pool.record.waiting_blocks().is_empty());
}

// Go: `submitShare`, `if work > HeartbeatTargetHex(asked) { return
// stratumBadWork }`.
#[test]
fn an_answer_below_the_miners_difficulty_is_no_share() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(99).as_deref(), Some("low difficulty share"));
    assert_eq!(pool.record.shares_held(), 0);
}

// Go: `submitShare`, `if job.seen[nonce] { return poolDuplicateShare }`.
#[test]
fn a_share_handed_in_twice_is_counted_once() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(150), None);
    assert_eq!(miner.submit(150).as_deref(), Some("duplicate share"));
    assert_eq!(pool.record.shares_held(), 1);
}

// Go: `submitShare` leaves the nonce in `job.seen` when `randomXVerify`
// gives no answer, so the miner that sends it again is told "duplicate
// share", and that is counted against its address. Mended here (number 153
// in `PARITY.md`): what the pool could not check was not handed in.
#[test]
fn what_the_pool_could_not_check_may_be_handed_in_again() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    pool.failing.store(true, Ordering::SeqCst);
    assert_eq!(
        miner.submit(200).as_deref(),
        Some("the pool could not check this share")
    );
    assert_eq!(pool.record.shares_held(), 0);
    pool.failing.store(false, Ordering::SeqCst);
    assert_eq!(miner.submit(200), None, "the same answer, now checked");
    assert_eq!(pool.record.shares_held(), 1);
}

// Not in the Go program, which checks every share the plain way: a share
// is checked the quick way, with the key's programs made into the
// processor's own code, and taken on that answer when it carries the work.
// On the project's pool a share took 1.4 seconds of its one core to check
// the plain way (17 December 2026).
#[test]
fn a_share_with_the_work_is_taken_on_the_quick_answer_alone() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    let (plain, quick) = (
        pool.plain.load(Ordering::SeqCst),
        pool.quick.load(Ordering::SeqCst),
    );
    assert_eq!(miner.submit(150), None);
    assert_eq!(pool.record.shares_held(), 1);
    assert_eq!(
        pool.quick.load(Ordering::SeqCst),
        quick + 1,
        "checked the quick way"
    );
    assert_eq!(
        pool.plain.load(Ordering::SeqCst),
        plain,
        "and not the plain way"
    );
}

// A block is placed on the plain way's word alone, and the miner is
// answered before that is asked, and so are the shares it sends next.
// Release candidate 20 worked the block's
// proof out first and answered 1.4 seconds later on the project's pool, of
// one core; release candidate 21 placed the block on the quick answer.
#[test]
fn a_share_that_finds_a_block_is_answered_before_the_block_is_checked_the_plain_way() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    let plain = pool.plain.load(Ordering::SeqCst);
    let waits = pool.plain_waits.lock().unwrap();
    assert_eq!(miner.submit(1_000), None, "answered while the check waits");
    assert_eq!(pool.height(), 0, "nothing is placed unchecked");
    assert_eq!(miner.submit(150), None, "nor does the next share wait");
    assert_eq!(pool.record.shares_held(), 2);
    drop(waits);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
    assert_eq!(
        pool.plain.load(Ordering::SeqCst),
        plain + 1,
        "worked out the plain way once, and kept for the placing"
    );
}

// Two blocks found on the same work are not checked side by side: on one
// core each then takes twice as long, and only one can be placed. On the
// project's pool the first was placed three seconds after it was found and
// not 1.4 (release candidate 22, 17 December 2026). The second waits, and
// is let go unchecked once the first has its place.
#[test]
fn of_two_blocks_found_on_the_same_work_one_is_checked_and_placed() {
    let pool = Pool::serving();
    let mut first = Miner::logged_in(&pool, &address_of("anna"));
    let mut second = Miner::logged_in(&pool, &address_of("anna"));
    let plain = pool.plain.load(Ordering::SeqCst);
    let begun = pool.plain_begun.load(Ordering::SeqCst);
    let waits = pool.plain_waits.lock().unwrap();
    assert_eq!(first.submit(1_000), None);
    assert!(until(
        || pool.plain_begun.load(Ordering::SeqCst) == begun + 1,
        Duration::from_secs(5)
    ));
    assert_eq!(second.submit(1_001), None, "its share counts all the same");
    std::thread::sleep(Duration::from_millis(300));
    let side_by_side = pool.plain_begun.load(Ordering::SeqCst) - begun;
    drop(waits);
    assert_eq!(side_by_side, 1, "one is checked at a time");
    assert!(until(
        || pool.has_said("the chain had moved on before it could be placed"),
        Duration::from_secs(5)
    ));
    assert_eq!(pool.height(), 1);
    assert_eq!(pool.record.waiting_blocks().len(), 1);
    assert_eq!(pool.record.shares_held(), 2);
    assert_eq!(
        pool.plain.load(Ordering::SeqCst),
        plain + 1,
        "the second cost no check"
    );
}

// The fifth round of outside review, part R17, F-2: a quick answer that
// wrongly carried a block's work was kept as the block's proof, so a block
// without the work was placed, sent to other nodes and paid out of. The
// plain way says what a block is.
#[test]
fn a_block_the_quick_way_alone_believes_in_is_not_placed() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    *pool.quick_says.lock().unwrap() = Some(1_000);
    let plain = pool.plain.load(Ordering::SeqCst);
    assert_eq!(miner.submit(150), None);
    assert!(
        until(
            || pool.has_said("Block #1 was not placed"),
            Duration::from_secs(5)
        ),
        "{:?}",
        pool.lines()
    );
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 1);
    assert_eq!(pool.height(), 0);
    assert!(pool.record.waiting_blocks().is_empty());
    assert_eq!(pool.record.shares_held(), 1, "the share stays a share");
}

// Only the plain way refuses work, as for a block (`made_items.rs` in
// `cvn-randomx`): a share the quick way finds short is checked again the
// plain way before it is refused, and taken if that finds the work.
#[test]
fn a_share_the_quick_way_finds_short_is_checked_the_plain_way_before_it_is_refused() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    *pool.quick_says.lock().unwrap() = Some(1);
    let plain = pool.plain.load(Ordering::SeqCst);
    assert_eq!(miner.submit(150), None, "the plain way finds the work");
    assert_eq!(pool.record.shares_held(), 1);
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 1);
    // An answer without the work is still refused, by the plain way.
    assert_eq!(miner.submit(99).as_deref(), Some("low difficulty share"));
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 2);
    assert_eq!(pool.record.shares_held(), 1);
}

// The quick way is asked for the hash the block's height calls for: the
// published one from the height the network names, and the Go program's
// before it.
#[test]
fn the_quick_way_is_asked_for_the_hash_of_the_blocks_height() {
    for (from, published) in [(Some(1), true), (Some(2), false), (None, false)] {
        let mut network = pool_network();
        network.published_randomx_from = from;
        let pool = Pool::serving_as(share_settings(), work_settings(), &pools_address(), network);
        let mut miner = Miner::logged_in(&pool, &address_of("anna"));
        assert_eq!(miner.submit(150), None);
        assert_eq!(
            *pool.quick_published.lock().unwrap(),
            Some(published),
            "{from:?}"
        );
    }
}

// The fifth round of outside review, part R17, F-4: where the engine has
// no quick way, the plain way stood in for it, and an answer without the
// work was worked out twice.
#[test]
fn without_a_quick_way_every_share_is_worked_out_once() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    pool.no_quick_way.store(true, Ordering::SeqCst);
    let plain = pool.plain.load(Ordering::SeqCst);
    assert_eq!(miner.submit(99).as_deref(), Some("low difficulty share"));
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 1);
    assert_eq!(miner.submit(150), None);
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 2);
    // A block is placed on the hash its share was taken on.
    assert_eq!(miner.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 3);
}

// The fifth round of outside review, part R17, F-3: the quick answer was
// held against what the work asked, and a share then refused on it for
// falling short of what the miner is asked for now. That refusal too is
// the plain way's to make, or a block found on such work is lost.
#[test]
fn a_quick_answer_short_of_what_the_miner_is_asked_for_now_refuses_nothing() {
    let shares = ShareSettings {
        retarget_shares: 2,
        ..share_settings()
    };
    let pool = Pool::serving_with(shares, work_settings());
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    assert_eq!(miner.submit(101), None);
    let pushed = miner
        .next_push(Duration::from_secs(3))
        .expect("work at the new difficulty is pushed");
    assert_eq!(asked_by(&pushed), 400);
    *pool.quick_says.lock().unwrap() = Some(150);
    assert_eq!(miner.submit(1_000), None, "the plain way finds the work");
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
}

/// What mining software sends beside a nonce: the hash it found, here one
/// that meets a difficulty.
fn claiming(difficulty: u32) -> String {
    let hash: String = ByNonce::default()
        .hash_of(difficulty)
        .expect("a hash")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(r#","result":"{hash}""#)
}

// The fifth round of outside review, part R17, F-1: a quick answer good
// enough for a share, and wrongly short of the block's difficulty, let the
// block go without a word. The miner sends the hash it found; where that
// carries a block's work and the quick answer does not, the plain way
// says which is right.
#[test]
fn a_block_the_miner_claims_and_the_quick_way_misses_is_checked_the_plain_way() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    *pool.quick_says.lock().unwrap() = Some(150);
    assert_eq!(miner.submit_saying(1_000, &claiming(1_000)), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
    assert_eq!(pool.record.waiting_blocks().len(), 1);
}

// A claim is only a reason to look: it makes no block and no share, and
// one that claims no block, or is no hash, costs no plain check.
#[test]
fn what_a_miner_claims_is_not_believed() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    let plain = pool.plain.load(Ordering::SeqCst);
    assert_eq!(miner.submit_saying(150, &claiming(150)), None);
    for (nonce, odd) in [(151, r#","result":"00""#), (152, r#","result":7"#)] {
        assert_eq!(miner.submit_saying(nonce, odd), None);
    }
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain);
    assert_eq!(miner.submit_saying(160, &claiming(1_000)), None);
    assert_eq!(pool.plain.load(Ordering::SeqCst), plain + 1);
    assert_eq!(
        miner.submit_saying(50, &claiming(1_000)).as_deref(),
        Some("low difficulty share")
    );
    assert_eq!(pool.record.shares_held(), 4);
    assert_eq!(pool.height(), 0);
    assert!(pool.record.waiting_blocks().is_empty());
}

// Go: `submitShare`, the hold: "A pool that has fallen behind the network
// hands out no new work, and takes none in."
#[test]
fn a_pool_that_waits_for_the_network_takes_no_shares() {
    let pool = Pool::serving();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    pool.switches.hold.store(true, Ordering::SeqCst);
    assert_eq!(
        miner.submit(100).as_deref(),
        Some("stale job: the pool is waiting for the network")
    );
    assert_eq!(pool.record.shares_held(), 0);
}

// ---------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------

// Go: `poolRewardOutputs` with an empty division ("pays everything to
// `madeFor`"), `poolBlockFound`, and the line it lists.
#[test]
fn before_any_share_the_block_pays_the_miner_that_found_it() {
    let pool = Pool::serving();
    let anna = address_of("anna");
    let mut miner = Miner::logged_in(&pool, &anna);
    assert_eq!(miner.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));

    let reward = reward_of(&pool, 1);
    assert_eq!(reward.len(), 1);
    assert_eq!(reward[0].0, anna);
    let units = reward[0].1;

    // The answer that found the block is a share too.
    assert_eq!(pool.record.shares_held(), 1);
    let waiting = pool.record.waiting_blocks();
    assert_eq!(waiting.len(), 1);
    let found = &waiting[0];
    assert_eq!((found.height, found.state), (1, BlockState::Waiting));
    assert_eq!(found.hash, pool.node.keeper.hash_at(1));
    assert_eq!(found.finder, anna);
    assert_eq!(found.difficulty, NETWORK_DIFFICULTY);
    assert_eq!(found.reward_units, units);
    assert_eq!(found.pool_units, 0);
    assert_eq!(found.parts.len(), 1);
    assert!(found.parts[0].in_block);
    assert_eq!(
        (found.parts[0].address.clone(), found.parts[0].units),
        (anna, units)
    );

    let listed = pool
        .lines()
        .into_iter()
        .find(|line| line.contains("The pool found block"))
        .expect("the block is listed");
    assert_eq!(
        listed,
        format!(
            "[15:04:05] {} [SUCCESS] The pool found block #1   | {} CVN shared among 1 address(es) | Hash: {}",
            character(0x1f389),
            cvn_core::amount::format_units(units),
            &found.hash[..16]
        )
    );
}

// Go: `newJob` on a pool (`poolLedger.division`, `poolRewardOutputs`) and
// `poolSplit`: the reward is divided by the work of the shares held when
// the work was made, most work first, and the block pays each part itself.
#[test]
fn a_block_divides_its_reward_among_the_miners_by_their_work() {
    let pool = Pool::serving();
    let (anna, bert) = (address_of("anna"), address_of("bert"));
    let mut first = Miner::logged_in(&pool, &anna);
    assert_eq!(first.submit(100), None);
    let mut second = Miner::logged_in(&pool, &bert);
    for nonce in [100, 101, 102] {
        assert_eq!(second.submit(nonce), None);
    }
    // Work made now carries the division as it stands: a quarter to anna,
    // three quarters to bert.
    first.fresh_work();
    assert_eq!(first.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));

    let reward = reward_of(&pool, 1);
    let total: i64 = reward.iter().map(|(_, units)| units).sum();
    assert_eq!(reward.len(), 2);
    assert_eq!(reward[0].0, bert, "most work first");
    assert_eq!(reward[1], (anna.clone(), total / 4));
    assert_eq!(reward[0].1, total - total / 4);

    let found = &pool.record.waiting_blocks()[0];
    assert_eq!(found.finder, anna);
    assert_eq!(found.reward_units, total);
    assert_eq!(found.window_work, 4 * ASKED);
    assert_eq!(found.pool_units, 0);
    assert!(found.parts.iter().all(|part| part.in_block));
    assert_eq!(
        found.parts.iter().map(|part| part.units).sum::<i64>(),
        total
    );
    assert!(pool.has_said("shared among 2 address(es)"));
}

// Go: `poolRewardOutputs`, "A part smaller than poolInBlockFloorUnits is
// not paid in the block": it goes to the pool's address in one output and
// is owed in the record.
#[test]
fn a_part_below_the_floor_is_paid_to_the_pools_address_and_recorded_as_owed() {
    // A floor no part reaches.
    let shares = ShareSettings {
        in_block_floor_units: i64::MAX / 4,
        ..share_settings()
    };
    let pool = Pool::serving_with(shares, work_settings());
    let anna = address_of("anna");
    let mut miner = Miner::logged_in(&pool, &anna);
    assert_eq!(miner.submit(100), None);
    miner.fresh_work();
    assert_eq!(miner.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));

    let reward = reward_of(&pool, 1);
    assert_eq!(reward.len(), 1);
    assert_eq!(reward[0].0, pools_address());
    let found = &pool.record.waiting_blocks()[0];
    assert_eq!((found.pool_output, found.pool_units), (0, reward[0].1));
    assert_eq!(found.parts.len(), 1);
    assert!(!found.parts[0].in_block);
    assert_eq!(found.parts[0].address, anna);
}

// Go: `submitShare`, `if job.noShares && poolLedger.hasSharesOtherThan(
// c.address)`, and `pushJobs`, which replaces such work as soon as another
// miner has a share.
#[test]
fn work_that_paid_one_miner_everything_is_out_of_date_once_another_has_a_share() {
    let pool = Pool::serving();
    let mut first = Miner::logged_in(&pool, &address_of("anna"));
    let mut second = Miner::logged_in(&pool, &address_of("bert"));
    assert_eq!(second.submit(100), None);

    assert_eq!(
        first.submit(1_000).as_deref(),
        Some("stale job: the pool's division has changed")
    );
    assert_eq!(pool.height(), 0);
    // It is sent work with the division in it without asking.
    let pushed = first
        .next_push(Duration::from_secs(3))
        .expect("new work is pushed");
    first.job = pushed;
    assert_eq!(first.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
    assert_eq!(reward_of(&pool, 1)[0].0, address_of("bert"));
}

// Go: `submitShare`, `if tip.Hash != job.tipHash`.
#[test]
fn an_answer_to_work_on_an_older_block_is_no_share() {
    let pool = Pool::serving();
    let mut first = Miner::logged_in(&pool, &address_of("anna"));
    let mut second = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(second.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
    assert_eq!(
        first.submit(500).as_deref(),
        Some("stale job: the chain has moved on")
    );
    assert_eq!(pool.record.shares_held(), 1);
}

// ---------------------------------------------------------------------------
// A miner's own difficulty, as it changes
// ---------------------------------------------------------------------------

// Go: `poolMiner.noteShare` and `pushJobs` ("a miner whose difficulty has
// just been changed is sent work at the new one straight away"). Two
// shares of 100 in under a second are 200 a second, which is 6,000 in
// thirty seconds; a step is four times at most, so the miner is asked for
// 400.
#[test]
fn a_miner_that_answers_fast_is_asked_for_more_and_sent_new_work_at_once() {
    let shares = ShareSettings {
        retarget_shares: 2,
        ..share_settings()
    };
    let pool = Pool::serving_with(shares, work_settings());
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    assert_eq!(miner.submit(101), None);
    let pushed = miner
        .next_push(Duration::from_secs(3))
        .expect("work at the new difficulty is pushed");
    assert_eq!(asked_by(&pushed), 400);
    // Go: work it was given before is still answered at what that work
    // asked. A miner could then wait until it was asked for the least,
    // and hand in shares against that work as fast as it liked, each one
    // a writing to the pool's record. Not here (the third round of outside
    // review, part R11, W-02): once it is asked for more, an answer to
    // work that asked for less is a share only if it meets what the miner
    // is asked for now.
    let held = pool.record.shares_held();
    assert_eq!(
        miner.submit(102).as_deref(),
        Some("stale job: this miner is asked for more now")
    );
    assert_eq!(pool.record.shares_held(), held);
    // What does not meet even what the old work asked is an answer
    // without the work, as before.
    assert_eq!(miner.submit(50).as_deref(), Some("low difficulty share"));
    // What meets the new difficulty counts, and weighs that: a block found
    // on such work is not lost.
    assert_eq!(miner.submit(401), None);
    let (_, work) = pool.record.account(&address_of("anna"), NETWORK_DIFFICULTY);
    assert_eq!(work, 100 + 100 + 400);
    // The work at the new difficulty is answered as ever.
    miner.job = pushed;
    assert_eq!(miner.submit(399).as_deref(), Some("low difficulty share"));
    assert_eq!(miner.submit(400), None);
}

// A miner that is asked for less, having sent little, may still answer the
// work that asked for more: that share weighs what its work asked.
#[test]
fn work_that_asked_for_more_than_the_miner_is_asked_now_is_still_answered() {
    let shares = ShareSettings {
        retarget_after: Duration::from_secs(120),
        ..share_settings()
    };
    let pool = Pool::serving_with(shares, work_settings());
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    let first = miner.job.clone();
    assert_eq!(asked_by(&first), ASKED);
    pool.node.clock.move_on(Duration::from_secs(121));
    let pushed = miner
        .next_push(Duration::from_secs(3))
        .expect("work at the new difficulty is pushed");
    assert!(asked_by(&pushed) < ASKED, "{pushed}");
    assert_eq!(miner.submit(100), None);
    let (_, work) = pool.record.account(&address_of("anna"), NETWORK_DIFFICULTY);
    assert_eq!(work, ASKED);
}

// The third round of outside review, part R11, W-01 (the Go program has the
// same shape): the system may refuse to hand over a connection for a
// moment, as when the program has as many files open as it may. The work
// server ended for good at the first such refusal, and no miner could
// connect until the pool was started again.
#[test]
fn the_work_server_goes_on_after_a_connection_could_not_be_taken() {
    let pool = Pool::serving();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let calling = TcpStream::connect_timeout(
        &listener.local_addr().expect("its address"),
        Duration::from_secs(3),
    )
    .expect("the port is open");
    let (taken, _) = listener.accept().expect("the connection");
    let server = Arc::clone(&pool.server);
    std::thread::spawn(move || {
        server.serve_callers(
            vec![Err(std::io::Error::other("too many open files")), Ok(taken)].into_iter(),
        )
    });
    let mut miner = Miner::logged_in_over(calling, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
}

// Go: `shareDifficultyFor`, "or the network's if that is lower".
#[test]
fn a_miner_is_never_asked_for_more_than_the_network_asks() {
    let shares = ShareSettings {
        start_difficulty: 50_000,
        ..share_settings()
    };
    let pool = Pool::serving_with(shares, work_settings());
    let miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(asked_by(&miner.job), NETWORK_DIFFICULTY);
}

// ---------------------------------------------------------------------------
// Who may connect, and what is said
// ---------------------------------------------------------------------------

// Go: `handleStratumClient`, `limited := onPool || !isThisMachine(from)`,
// and the lines of a pool: a miner on this machine is held to the limits
// too, a share handed in twice counts with the answers without the work,
// and the refusal is the pool's to tell.
#[test]
fn a_pool_holds_a_miner_on_this_machine_to_the_limits_too() {
    let work = WorkSettings {
        strikes_allowed: 3,
        ..work_settings()
    };
    let pool = Pool::serving_with(share_settings(), work);
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(1).as_deref(), Some("low difficulty share"));
    assert_eq!(miner.submit(150), None);
    assert_eq!(miner.submit(150).as_deref(), Some("duplicate share"));
    assert_eq!(miner.submit(2).as_deref(), Some("low difficulty share"));
    let refusing = format!(
        "{} [POOL] Refusing 127.0.0.1 for a while: too many answers without the work.",
        pick()
    );
    assert!(
        until(|| pool.has_noted(&refusing), Duration::from_secs(3)),
        "{:?}",
        pool.lines()
    );
    // It is hung up on, and not let in again for now.
    assert_eq!(miner.call("keepalived", "{}"), None);
    let mut again = TcpStream::connect_timeout(&pool.address, Duration::from_secs(3))
        .expect("the port is open");
    let _ = again.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = again.write_all(b"{\"id\":1,\"method\":\"keepalived\",\"params\":{}}\n");
    let mut piece = [0u8; 64];
    assert!(matches!(again.read(&mut piece), Ok(0) | Err(_)));
}

// The fifth round of outside review, part R17, F-4 (the Go program has the
// same shape): an address refused for a while was refused only new
// connections. The 31 others it might hold open went on being served, each
// answer on them costing a proof check.
#[test]
fn an_address_refused_for_a_while_is_refused_on_the_connections_it_holds() {
    let work = WorkSettings {
        strikes_allowed: 3,
        ..work_settings()
    };
    let pool = Pool::serving_with(share_settings(), work);
    let mut first = Miner::logged_in(&pool, &address_of("anna"));
    let mut second = Miner::logged_in(&pool, &address_of("anna"));
    for nonce in [1, 2, 3] {
        assert_eq!(first.submit(nonce).as_deref(), Some("low difficulty share"));
    }
    assert!(until(
        || pool.has_said("Refusing 127.0.0.1 for a while"),
        Duration::from_secs(3)
    ));
    let checked = pool.quick.load(Ordering::SeqCst);
    assert_eq!(
        second.submit(150).as_deref(),
        Some("refused for a while: too many answers without the work")
    );
    assert_eq!(second.call("keepalived", "{}"), None, "it is hung up on");
    assert_eq!(pool.quick.load(Ordering::SeqCst), checked);
    assert_eq!(pool.record.shares_held(), 0);
}

// The same review: nothing held how many answers were checked at once, so
// a few addresses with 32 connections each could have a machine of one
// core work on a hundred proofs together. No more are checked at once than
// the node may use cores (one, in these tests), and one that waited until
// its work was out of date is not checked at all.
#[test]
fn no_more_shares_are_checked_at_once_than_the_node_may_use_cores() {
    let pool = Pool::serving();
    let mut miners: Vec<Miner> = (0..4)
        .map(|_| Miner::logged_in(&pool, &address_of("anna")))
        .collect();
    let mut finder = Miner::logged_in(&pool, &address_of("anna"));
    let waits = pool.plain_waits.lock().unwrap();
    // The block is checked beside the shares, and waits for no turn.
    assert_eq!(finder.submit(1_000), None);
    assert!(until(
        || pool.plain_begun.load(Ordering::SeqCst) == 1,
        Duration::from_secs(5)
    ));
    let answers: Vec<_> = miners
        .drain(..)
        .map(|mut miner| std::thread::spawn(move || miner.submit(99)))
        .collect();
    assert!(until(
        || pool.plain_begun.load(Ordering::SeqCst) == 2,
        Duration::from_secs(5)
    ));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(pool.plain_begun.load(Ordering::SeqCst), 2);
    drop(waits);
    for answer in answers {
        let said = answer.join().expect("an answer").expect("a refusal");
        assert!(
            said == "low difficulty share" || said == "stale job: the chain has moved on",
            "{said}"
        );
    }
}

// While a share waits for its turn the chain may move on, or its address be
// refused. Either is seen when the turn comes, and the share not checked.
#[test]
fn a_share_is_looked_at_again_when_its_turn_comes() {
    // A block another node found, on the same first block.
    let elsewhere = Pool::serving();
    let mut finder = Miner::logged_in(&elsewhere, &address_of("bert"));
    assert_eq!(finder.submit(1_000), None);
    assert!(until(|| elsewhere.height() == 1, Duration::from_secs(5)));
    let next = elsewhere.node.keeper.block_at(1).expect("the block");
    for refused in [false, true] {
        let pool = Pool::serving();
        let mut first = Miner::logged_in(&pool, &address_of("anna"));
        let mut second = Miner::logged_in(&pool, &address_of("anna"));
        // The first has the one turn there is, and the second waits.
        let waits = pool.quick_waits.lock().unwrap();
        let begun = pool.quick.load(Ordering::SeqCst);
        let first = std::thread::spawn(move || first.submit(99));
        assert!(until(
            || pool.quick.load(Ordering::SeqCst) == begun + 1,
            Duration::from_secs(5)
        ));
        let second = std::thread::spawn(move || second.submit(150));
        assert!(until(
            || pool.server.checks_waiting() == 1,
            Duration::from_secs(5)
        ));
        let said = if refused {
            let now = pool.node.keeper.clock.instant();
            let at_once = WorkSettings {
                strikes_allowed: 1,
                ..work_settings()
            };
            assert!(pool.server.limits.note_bad_work("127.0.0.1", now, &at_once));
            "refused for a while: too many answers without the work"
        } else {
            pool.node.hold(&next);
            "stale job: the chain has moved on"
        };
        drop(waits);
        assert_eq!(
            first.join().expect("an answer").as_deref(),
            Some("low difficulty share")
        );
        assert_eq!(second.join().expect("an answer").as_deref(), Some(said));
        assert_eq!(pool.quick.load(Ordering::SeqCst), begun + 1, "not checked");
        assert_eq!(pool.record.shares_held(), 0);
    }
}

// The third round of outside review, part R11, W-04: a caller for whom
// there is no place was given a thread of its own before it was told so,
// and a machine can be made to start threads far faster than it can be made
// to keep connections. A place is asked for first, where the connection is
// taken, and a caller without one costs no thread.
#[test]
fn a_caller_without_a_place_is_given_no_thread() {
    use cvn_node::work_server::CONNECTIONS_PER_HOST;
    let pool = Pool::serving();
    let callers: Vec<TcpStream> = (0..CONNECTIONS_PER_HOST)
        .map(|_| {
            TcpStream::connect_timeout(&pool.address, Duration::from_secs(3))
                .expect("the port is open")
        })
        .collect();
    assert!(until(
        || pool.server.limits.held("127.0.0.1").1 == CONNECTIONS_PER_HOST,
        Duration::from_secs(5)
    ));
    // A place is taken before its thread is started and counted, so the
    // count may come a moment after the last place (seen on GitHub's
    // Windows runner, 31 of 32).
    assert!(
        until(
            || pool.server.threads_begun() == CONNECTIONS_PER_HOST,
            Duration::from_secs(5)
        ),
        "{} threads begun",
        pool.server.threads_begun()
    );
    for _ in 0..5 {
        let mut one_more = TcpStream::connect_timeout(&pool.address, Duration::from_secs(3))
            .expect("the port is open");
        let _ = one_more.set_read_timeout(Some(Duration::from_secs(3)));
        let mut piece = [0u8; 64];
        assert!(matches!(one_more.read(&mut piece), Ok(0) | Err(_)));
    }
    assert_eq!(pool.server.threads_begun(), CONNECTIONS_PER_HOST);
    // A place given back is a place again.
    drop(callers);
    assert!(until(
        || pool.server.limits.held("127.0.0.1").1 == 0,
        Duration::from_secs(5)
    ));
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    assert_eq!(pool.server.threads_begun(), CONNECTIONS_PER_HOST + 1);
}

// Go: `handleStratumClient`: "[POOL] A miner joined: ADDRESS (REMOTE)." and
// "[POOL] A miner left: ADDRESS (REMOTE).", both written to the log only,
// and none of the lines of a node that mines for itself.
#[test]
fn a_pool_says_who_joined_and_who_left() {
    let pool = Pool::serving();
    let anna = address_of("anna");
    let miner = Miner::logged_in(&pool, &anna);
    let local = miner.stream.local_addr().expect("the miner's own address");
    let joined = format!("{} [POOL] A miner joined: {anna} ({local}).", pick());
    assert!(
        until(|| pool.has_noted(&joined), Duration::from_secs(3)),
        "{:?}",
        pool.lines()
    );
    assert_eq!(pool.switches.external_miners.load(Ordering::SeqCst), 1);
    drop(miner);
    let left = format!("{} [POOL] A miner left: {anna} ({local}).", pick());
    assert!(
        until(|| pool.has_noted(&left), Duration::from_secs(3)),
        "{:?}",
        pool.lines()
    );
    assert_eq!(pool.switches.external_miners.load(Ordering::SeqCst), 0);
    assert!(!pool.has_said("[WORK SERVER]"), "{:?}", pool.lines());
}

// Go: `logMutex ... "[%s] 🎉 [SUCCESS] The pool found block #%-3d | %s CVN
// shared among %d address(es) | Hash: %s"`.
#[test]
fn a_block_the_pool_found_is_printed_as_the_go_program_prints_it() {
    let printed = WorkSaid::PoolFound {
        height: 42,
        hash: "0123456789abcdef".repeat(4),
        reward_units: 4_950_000_000,
        addresses: 3,
    }
    .printed("15:04:05");
    assert_eq!(
        printed,
        format!(
            "[15:04:05] {} [SUCCESS] The pool found block #42  | 49.5 CVN shared among 3 address(es) | Hash: 0123456789abcdef",
            character(0x1f389)
        )
    );
}

// ---------------------------------------------------------------------------
// The window of a pool
// ---------------------------------------------------------------------------

// Go: `noteMiningActivity`, `fmt.Sprintf("[%s] ⛏️  [POOL] %d miner(s) at %s
// // height #%d", ...)`.
#[test]
fn the_window_of_a_pool_says_how_many_miners_it_has_and_how_fast_they_are() {
    let status = ("Mining".to_string(), true);
    assert_eq!(
        activity_line("15:04:05", false, Some(3), &status, "12.50 kH/s", 77),
        format!(
            "[15:04:05] {}  [POOL] 3 miner(s) at 12.50 kH/s // height #77",
            pick()
        )
    );
    // A node that does not mine is a seed first, as in the Go program.
    assert!(activity_line("15:04:05", true, Some(3), &status, "0 H/s", 77).contains("[SEED]"));
}

// Go: `drawDashboard`, `fmt.Sprintf("⛏️  POOL: %-4d MINER(S) CONNECTED     |
// 📊 60m AVG HASHRATE: %s", ...)`.
#[test]
fn the_window_of_a_pool_shows_its_miners_where_a_miner_shows_its_address() {
    let shown = Shown {
        seed_only: false,
        pool_miners: Some(12),
        height: 77,
        balance_units: 0,
        speeds: Speeds {
            now: 0.0,
            last_minute: 0.0,
            last_15_minutes: 0.0,
            last_hour: 0.002,
            last_day: 0.0,
        },
        miner_address: pools_address(),
        status: ("Mining".to_string(), true),
        status_short: "MINING".to_string(),
        next_block_is_randomx: true,
        colours: false,
        terminal_rows: 0,
        at: "15:04:05".to_string(),
    };
    let lines = drawn(&shown, &mut Vec::new());
    let line = format!(
        "{}  POOL: 12   MINER(S) CONNECTED     | 📊 60m AVG HASHRATE: 2000 H/s",
        pick()
    );
    assert!(lines.contains(&line), "{lines:#?}");
    assert!(!lines.iter().any(|line| line.contains("MINING ADDRESS")));
}

// The Go program lets a miner log in with the pool's own address. Its part
// of every reward is then paid to the pool's address with the parts too
// small for the block, and owed by the pool to itself: a payment of it
// would spend a fee on moving the pool's coin to the pool (number 150 in
// `PARITY.md`), and with that mended it is owed for ever.
#[test]
fn nobody_mines_at_a_pool_for_the_pools_own_address() {
    let pool = Pool::serving();
    for login in [pools_address(), format!("{}.rig1", pools_address())] {
        let mut stream = TcpStream::connect_timeout(&pool.address, Duration::from_secs(3))
            .expect("the pool accepts");
        let line = format!(
            "{{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"login\",\"params\":{{\"login\":\"{login}\",\"pass\":\"x\"}}}}\n"
        );
        stream.write_all(line.as_bytes()).expect("a login sent");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut answer = [0u8; 2048];
        let read = stream.read(&mut answer).expect("an answer to the login");
        let answer: Value = serde_json::from_slice(&answer[..read]).expect("an answer in JSON");
        assert_eq!(
            answer["error"]["message"],
            "that is the pool's own address: log in with a CVN wallet address of your own",
            "{answer}"
        );
        assert!(answer["result"].is_null(), "{answer}");
    }
    // Another address is given work.
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    assert_eq!(pool.record.shares_held(), 1);
}

// ---------------------------------------------------------------------------
// Paying out
// ---------------------------------------------------------------------------

/// How many blocks must stand on a block before it counts, in these tests.
const DEPTH: i64 = 2;

/// A key pair of the test's own: the private key, and its address.
fn key_of(seed: u8) -> (String, String) {
    let (private_key, _, address) =
        cvn_wallet::keys::new_key_pair(&|| Some([seed; 32])).expect("a key pair");
    (private_key, address)
}

/// The key the pool's node keeps for its paying command, in these tests.
const POOL_PAY_KEY: [u8; 32] = [3; 32];

/// Numbers used once, each other than every one drawn before in these
/// tests, as random numbers are: the pool's node takes a number once (the
/// fourth round of outside review, part R14-1).
fn fresh_numbers() -> impl Fn() -> Option<[u8; 32]> {
    static DRAWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    move || {
        let mut bytes = [0x6e; 32];
        bytes[..8].copy_from_slice(&DRAWN.fetch_add(1, Ordering::SeqCst).to_le_bytes());
        Some(bytes)
    }
}

/// A number used once, as the paying command writes it, other than every
/// one drawn before in these tests.
fn fresh_nonce() -> String {
    cvn_core::hash::hex_lower(&fresh_numbers()().expect("a number"))
}

/// The headers that prove a request to the pool's port, made with `key`
/// for `network`, the page, the time it is sent and what it holds.
fn proof_headers(
    key: &[u8],
    network: &str,
    path: &str,
    nonce: &str,
    sent: i64,
    body: &str,
) -> String {
    format!(
        "X-CVN-Pay-Nonce: {nonce}\r\nX-CVN-Pay-Time: {sent}\r\nX-CVN-Pay-Proof: {}\r\n",
        cvn_pool::local::request_proof(key, network, path, nonce, sent, body.as_bytes())
    )
}

/// A number used once, as the paying command writes it.
const NONCE: &str = "6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e6e";

/// A pool whose blocks pay a key of the test's, with the port its paying
/// command talks to. No part of a reward is large enough to be paid in the
/// block, so all of it is owed.
struct PayingPool {
    pool: Pool,
    paying: Arc<Paying>,
    node: PoolNode,
    pages: Arc<PayPages>,
    serving: Serving,
    /// What the pool told its operator.
    told: Arc<Mutex<Vec<String>>>,
    private_key: String,
    folder: tempfile::TempDir,
}

impl PayingPool {
    fn serving() -> PayingPool {
        let (private_key, address) = key_of(7);
        let pool = Pool::serving_as(
            ShareSettings {
                in_block_floor_units: i64::MAX / 4,
                ..share_settings()
            },
            work_settings(),
            &address,
            test_network("devnet", |network| {
                *network = pool_network();
                network.economics.reorg_limit_blocks = DEPTH;
            }),
        );
        let paying = Arc::new(Paying::new(Settings::default(), &address, DEPTH));
        let node = PoolNode {
            keeper: Arc::clone(&pool.node.keeper),
            switches: Arc::clone(&pool.switches),
            pools_address: address,
        };
        let told = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&told);
        // The key the node keeps for the paying command, made in the
        // folder the command is run in, where the command looks for it.
        let folder = tempfile::tempdir().expect("a folder for the command");
        let (key, made) = pay_key_beside(folder.path(), &|| Some(POOL_PAY_KEY)).expect("a key");
        assert!(made);
        let pages = Arc::new(PayPages {
            record: Arc::clone(&pool.record),
            paying: Arc::clone(&paying),
            node: node.clone(),
            clock: Arc::clone(&pool.node.clock) as Arc<dyn Clock>,
            tell: Box::new(move |told: &Told| heard.lock().unwrap().extend(told.said.clone())),
            names: std::sync::OnceLock::new(),
            key,
            taken: Mutex::new(cvn_pool::local::NoncesTaken::default()),
        });
        let serving = serve(
            "127.0.0.1:0",
            Arc::clone(&pages) as Arc<dyn Site>,
            Limits::default(),
        )
        .expect("a port for the paying command");
        pages
            .names
            .set(cvn_pool::local::pay_port_names(
                "127.0.0.1",
                serving.address().port(),
            ))
            .expect("named once");
        PayingPool {
            pool,
            paying,
            node,
            pages,
            serving,
            told,
            private_key,
            folder,
        }
    }

    /// The miner finds blocks until the chain is `height` high.
    fn mine_to(&self, miner: &mut Miner, height: i64) {
        while self.pool.height() < height {
            let next = self.pool.height() + 1;
            self.pool.node.clock.move_on(Duration::from_secs(60));
            miner.fresh_work();
            let nonce = 1_000_000 + u32::try_from(next).expect("a small height");
            assert_eq!(miner.submit(nonce), None, "block {next}");
            assert!(
                until(|| self.pool.height() == next, Duration::from_secs(5)),
                "block {next} was not taken: {:?}",
                self.pool.lines()
            );
        }
    }

    /// Runs `--pool-pay --password-file` with a file that holds `key`, and
    /// gives the program's answer and what it printed.
    fn pay_with(&self, key: &str) -> (i32, String) {
        self.pay_with_file_holding(&format!("{key}\n"))
    }

    /// The same with a file that holds this, to the byte.
    fn pay_with_file_holding(&self, held: &str) -> (i32, String) {
        self.pay_with_these(held, &[])
    }

    /// The same, with these arguments too.
    fn pay_with_these(&self, held: &str, args: &[&str]) -> (i32, String) {
        let file = self.folder.path().join("the pool's key");
        std::fs::write(&file, held).expect("a password file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                .expect("a file of the owner's alone");
        }
        let mut all = vec!["--password-file", file.to_str().expect("a path")];
        all.extend_from_slice(args);
        self.command(&all, "")
    }

    /// Runs the paying command with these arguments and this typed.
    fn command(&self, args: &[&str], typed: &str) -> (i32, String) {
        let network = self.pool.node.keeper.network().clone();
        self.command_through(args, typed, &OverHttp, &network)
    }

    /// The same, started for a network and with a way to the pool of the
    /// test's choosing.
    fn command_through(
        &self,
        args: &[&str],
        typed: &str,
        web: &dyn Web,
        network: &Network,
    ) -> (i32, String) {
        let at = self.serving.address().to_string();
        self.command_at(args, typed, web, network, &at)
    }

    /// The same, calling whatever answers at `at`.
    fn command_at(
        &self,
        args: &[&str],
        typed: &str,
        web: &dyn Web,
        network: &Network,
        at: &str,
    ) -> (i32, String) {
        self.command_with_numbers(args, typed, web, network, at, &fresh_numbers())
    }

    /// The same, with random numbers drawn as the test says.
    fn command_with_numbers(
        &self,
        args: &[&str],
        typed: &str,
        web: &dyn Web,
        network: &Network,
        at: &str,
        numbers: &dyn Fn() -> Option<[u8; 32]>,
    ) -> (i32, String) {
        self.command_in(args, typed, web, network, at, numbers, &|_| String::new())
    }

    /// Runs the paying command with these arguments and this typed, with
    /// `CREDENTIALS_DIRECTORY` set to `handed`, as systemd sets it for a
    /// service it hands files to.
    fn command_handed(
        &self,
        args: &[&str],
        typed: &str,
        handed: &std::path::Path,
    ) -> (i32, String) {
        let network = self.pool.node.keeper.network().clone();
        let at = self.serving.address().to_string();
        let handed = handed.to_str().expect("a path").to_string();
        let getenv = move |name: &str| match name {
            "CREDENTIALS_DIRECTORY" => handed.clone(),
            _ => String::new(),
        };
        self.command_in(
            args,
            typed,
            &OverHttp,
            &network,
            &at,
            &fresh_numbers(),
            &getenv,
        )
    }

    /// The same, with the environment as the test says.
    #[allow(clippy::too_many_arguments)]
    fn command_in(
        &self,
        args: &[&str],
        typed: &str,
        web: &dyn Web,
        network: &Network,
        at: &str,
        numbers: &dyn Fn() -> Option<[u8; 32]>,
        getenv: &dyn Fn(&str) -> String,
    ) -> (i32, String) {
        let screen = Kept::new();
        let answer = self.command_speaking_to(
            args,
            typed,
            web,
            network,
            at,
            numbers,
            getenv,
            Box::new(screen.clone()),
        );
        (answer, screen.text())
    }

    /// The same, saying what it says on `screen`.
    #[allow(clippy::too_many_arguments)]
    fn command_speaking_to(
        &self,
        args: &[&str],
        typed: &str,
        web: &dyn Web,
        network: &Network,
        at: &str,
        numbers: &dyn Fn() -> Option<[u8; 32]>,
        getenv: &dyn Fn(&str) -> String,
        screen: Box<dyn std::io::Write + Send>,
    ) -> i32 {
        let clock = Arc::clone(&self.pool.node.clock) as Arc<dyn Clock>;
        let voice = Voice::new(Arc::clone(&clock), 0, screen, Box::new(Kept::new()));
        let mut command_line = vec!["cvn_miner".to_string(), "--pool-pay".to_string()];
        command_line.extend(args.iter().map(|arg| arg.to_string()));
        let typed: Mutex<Box<dyn std::io::BufRead + Send>> =
            Mutex::new(Box::new(std::io::Cursor::new(typed.as_bytes().to_vec())));
        let hide_typing: HideTyping = Arc::new(|| (Box::new(|| {}), false));
        pay_out(&PayCommand {
            voice: &voice,
            args: &command_line,
            folder: self.folder.path(),
            clock: clock.as_ref(),
            network,
            web,
            typed: &typed,
            hide_typing: &hide_typing,
            at: at.to_string(),
            random_bytes: numbers,
            getenv,
        })
    }

    /// The headers that prove a request to the pool's port as the paying
    /// command proves it now, with the pool's key, for this pool's network.
    fn proved_headers(&self, path: &str, nonce: &str, body: &str) -> String {
        let network = &self.pool.node.keeper.network().name;
        let now = self.pool.node.clock.unix();
        proof_headers(&POOL_PAY_KEY, network, path, nonce, now, body)
    }

    /// Asks the pool's port by hand, and gives the status and the answer.
    fn ask(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        let host = self.serving.address().to_string();
        self.ask_as(&host, method, path, headers, body)
    }

    /// The same, with the proof the paying command gives, made with the
    /// pool's key, for a number used once never used before.
    fn ask_proved(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        let host = self.serving.address().to_string();
        self.ask_as_proved(&host, method, path, headers, body)
    }

    /// The same, calling the port by a name of the test's choosing.
    fn ask_as_proved(
        &self,
        host: &str,
        method: &str,
        path: &str,
        headers: &str,
        body: &str,
    ) -> (u16, String) {
        let proof = self.proved_headers(path, &fresh_nonce(), body);
        self.ask_as(host, method, path, &format!("{headers}{proof}"), body)
    }

    /// The same, calling the port by a name of the test's choosing.
    fn ask_as(
        &self,
        host: &str,
        method: &str,
        path: &str,
        headers: &str,
        body: &str,
    ) -> (u16, String) {
        let mut stream =
            TcpStream::connect_timeout(&self.serving.address(), Duration::from_secs(3))
                .expect("the pool's port is open");
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .expect("a request sent");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let status = answer
            .split(' ')
            .nth(1)
            .and_then(|status| status.parse().ok())
            .unwrap_or_else(|| panic!("no status in {answer:?}"));
        let body = answer
            .split_once("\r\n\r\n")
            .map_or("", |(_, body)| body)
            .to_string();
        (status, body)
    }
}

const AS_JSON: &str = "Content-Type: application/json\r\n";

// Go: `RunPoolPay`, `poolPayAPI`, `poolPrepare`, `poolAcceptSigned` and
// `poolSettlePayments`, with a real node under them: the command signs what
// the pool's node prepared, the node takes the transfer among those that
// wait, a block carries it, and the payment is settled once it is deep.
#[test]
fn what_a_pool_owes_is_signed_by_the_command_mined_and_settled() {
    let world = PayingPool::serving();
    let (pool, record) = (&world.pool, &world.pool.record);
    let anna = address_of("anna");
    let mut miner = Miner::logged_in(pool, &anna);
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1);
    let reward = reward_of(pool, 1);
    assert_eq!(reward.len(), 1);
    assert_eq!(reward[0].0, world.node.pools_address);
    let owed = reward[0].1;

    // The block does not count yet, so nothing is owed.
    let (answer, screen) = world.pay_with(&world.private_key);
    assert_eq!(answer, 0, "{screen}");
    assert!(
        screen.contains(" PAYING OUT FROM THE POOL ON DEVNET\n"),
        "{screen}"
    );
    assert!(screen.contains(" Nothing to pay: "), "{screen}");
    assert_eq!(record.payment(1), None);

    // Deep enough to count: block 1 is paid, and only block 1.
    world.mine_to(&mut miner, 1 + DEPTH);
    let (answer, screen) = world.pay_with(&world.private_key);
    assert_eq!(answer, 0, "{screen}");
    let fee = Settings::default().payment_fee_units;
    assert!(
        screen.contains(&format!(
            " {} CVN is to be paid to 1 address(es) in 1 transfer(s).\n",
            cvn_core::amount::format_units(owed)
        )),
        "{screen}"
    );
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    assert!(screen.contains(" All sent. "), "{screen}");
    let payment = record.payment(1).expect("the payment");
    assert_eq!(payment.state, PaymentState::Sent);
    assert_eq!(payment.lines.len(), 1);
    assert_eq!(
        (
            payment.lines[0].address.as_str(),
            payment.lines[0].debit,
            payment.lines[0].receives
        ),
        (anna.as_str(), owed, owed - fee)
    );
    // The node took it among the transfers that wait for a block, and the
    // operator was told.
    let waiting = &pool.node.keeper.waiting;
    assert!(
        waiting.holds(&payment.txid),
        "{:?}",
        world.told.lock().unwrap()
    );
    assert!(
        world
            .told
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("[POOL] Payment 1 sent: ")),
        "{:?}",
        world.told.lock().unwrap()
    );

    // The third round of outside review, part R11, W-03: work made for two
    // miners carries the waiting transfer in one list that both hold, and
    // the block of each is still its own reward and then that transfer.
    // (The transfers chosen for a block are chosen afresh every five
    // seconds, and work may have been made just before this one came.)
    pool.node.clock.move_on(Duration::from_secs(6));
    let jobs = [
        pool.server.build_job(&anna).expect("work to hand out"),
        pool.server
            .build_job(&address_of("ben"))
            .expect("work to hand out"),
    ];
    assert_eq!(jobs[0].transfers.len(), 1);
    assert!(Arc::ptr_eq(&jobs[0].transfers, &jobs[1].transfers));
    for (job, paid) in jobs.iter().zip([&anna, &address_of("ben")]) {
        let block = job.block();
        assert_eq!(block.transactions.len(), 2);
        assert_eq!(&block.transactions[0].outputs[0].recipient, paid);
        assert_eq!(block.transactions[1].id, payment.txid);
        assert_eq!(
            job.tx_digest,
            cvn_core::block::transactions_digest(
                pool.node.keeper.network(),
                block.height,
                &block.transactions
            )
        );
        assert_eq!(
            job.commitment,
            cvn_core::block::block_hash_with_digest(&block, &job.tx_digest)
        );
    }

    // The next block carries it.
    let mined_at = pool.height() + 1;
    world.mine_to(&mut miner, mined_at);
    assert!(!waiting.holds(&payment.txid));
    let block = pool.node.keeper.block_at(mined_at).expect("the block");
    let carried = block
        .transactions
        .iter()
        .find(|transfer| transfer.id == payment.txid)
        .expect("the block carries the payment");
    assert_eq!(carried.outputs[0].recipient, anna);
    assert_eq!(carried.outputs[0].amount.units(), owed - fee);

    // Once it is too deep to be replaced it is settled.
    let now = || pool.node.clock.unix();
    let mut told = Told::default();
    world
        .paying
        .settle_payments(record, &world.node, now(), &mut told);
    assert_eq!(
        record.payment(1).expect("the payment").state,
        PaymentState::Sent
    );
    world.mine_to(&mut miner, mined_at + DEPTH);
    world
        .paying
        .settle_payments(record, &world.node, now(), &mut told);
    assert_eq!(
        record.payment(1).expect("the payment").state,
        PaymentState::Settled,
        "{:?}",
        told.said
    );
}

// Go: `RunPoolPay`, `if prepared.PoolAddress != ownAddress`, and the
// `release()` before it.
#[test]
fn a_key_that_is_not_the_pools_signs_nothing_and_gives_the_payments_back() {
    let world = PayingPool::serving();
    let record = &world.pool.record;
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let (other_key, other_address) = key_of(9);
    let (answer, screen) = world.pay_with(&other_key);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(&format!("❌ This key belongs to {other_address}.\n")),
        "{screen}"
    );
    assert!(
        screen.contains(&format!(
            "   The pool on this machine pays from {}. Nothing was signed.\n",
            world.node.pools_address
        )),
        "{screen}"
    );
    // What was prepared for it was given back at once.
    assert_eq!(
        record.payment(1).expect("the payment").state,
        PaymentState::Returned
    );
    assert!(world.pool.node.keeper.waiting.is_empty());

    // Something that is no key at all asks the pool nothing.
    let (answer, screen) = world.pay_with("not a key");
    assert_eq!(answer, 1, "{screen}");
    assert!(screen.contains("❌ "), "{screen}");
    assert_eq!(record.payment(2), None);
}

// Go: `RunPoolPay`, `if byHand { fmt.Print(" Type YES to sign and send
// them: ")`.
#[test]
fn by_hand_nothing_is_signed_without_a_yes() {
    let world = PayingPool::serving();
    let record = &world.pool.record;
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let (answer, screen) = world.command(&[], &format!("{}\nyes\n", world.private_key));
    assert_eq!(answer, 0, "{screen}");
    assert!(
        screen.contains(" Type YES to sign and send them: "),
        "{screen}"
    );
    // The third round of outside review, part R11, P-01: before the
    // question, every transfer is shown with the coins it spends and every
    // address it pays, so that the person who types YES has seen who is
    // paid. The Go program shows the total and how many.
    let prepared = record.payment(1).expect("the payment");
    let units = cvn_core::amount::format_units;
    let shown = format!(
        " Payment 1 spends {} CVN:\n   coin {} #{} of {} CVN\n   pays {} {} CVN, which is the {} CVN it is owed less its part of the fee\n Type YES",
        units(prepared.inputs[0].units),
        prepared.inputs[0].txid,
        prepared.inputs[0].index,
        units(prepared.inputs[0].units),
        address_of("anna"),
        units(prepared.lines[0].receives),
        units(prepared.lines[0].debit),
    );
    assert_eq!((prepared.inputs.len(), prepared.change_units), (1, 0));
    assert!(screen.contains(&shown), "{screen}\n\nwanted:\n{shown}");
    assert!(
        screen.contains(" Nothing was signed. The amounts are still owed.\n"),
        "{screen}"
    );
    assert_eq!(
        record.payment(1).expect("the payment").state,
        PaymentState::Returned
    );

    let (answer, screen) = world.command(&[], &format!("{}\nYES\n", world.private_key));
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 2 sent: "), "{screen}");
    assert_eq!(
        record.payment(2).expect("the payment").state,
        PaymentState::Sent
    );
}

// The third round of outside review, part R11, P-04: the password file was
// read whole into memory whatever its size. No key, no recovery words and
// no password a person keeps is longer than 4,096 bytes; a file that is, is
// not the file that was meant, and is not read.
#[test]
fn a_password_file_longer_than_any_key_or_password_is_not_used() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let long = format!("{}\n{}", world.private_key, " ".repeat(5_000));
    let (answer, screen) = world.pay_with_file_holding(&long);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(" holds more than 4096 bytes, which is more than a key, recovery words or a password come to. Nothing was read from it.\n"),
        "{screen}"
    );
    assert_eq!(world.pool.record.payment(1), None);

    // As much as it may hold, to the byte, is read.
    let full = format!("{}\n", world.private_key);
    let full = format!("{full}{}", " ".repeat(4_096 - full.len()));
    let (answer, screen) = world.pay_with_file_holding(&full);
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    // Where a file's readers are not written as Linux writes them, the
    // command says that it could not look, and does not pretend it did.
    assert_eq!(
        screen.contains("could not check who else on this machine may read "),
        cfg!(not(unix)),
        "{screen}"
    );
}

// Go: `RunPoolPay`, `if !byHand { ... "The pool on this machine is not
// running yet" ... return 0 }`.
#[test]
fn a_pool_that_is_not_running_is_no_fault_to_a_timer_and_one_to_a_person() {
    let world = PayingPool::serving();
    world.serving.stop();
    assert!(until(
        || TcpStream::connect_timeout(&world.serving.address(), Duration::from_millis(200))
            .is_err(),
        Duration::from_secs(5)
    ));
    let (answer, screen) = world.pay_with(&world.private_key);
    assert_eq!(answer, 0, "{screen}");
    assert!(
        screen.contains(" The pool on this machine is not running yet, so there is nothing to pay from. Nothing was signed.\n The next run will try again.\n"),
        "{screen}"
    );
    let (answer, screen) = world.command(&[], &format!("{}\n", world.private_key));
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains("❌ The pool's node on this machine did not answer ("),
        "{screen}"
    );
    assert!(
        screen.contains("   It must be running, started with --pool, on the same network.\n"),
        "{screen}"
    );
}

// The Go program is told the pool's network and does not look at it.
#[test]
fn a_command_started_for_another_network_signs_nothing() {
    let world = PayingPool::serving();
    let record = &world.pool.record;
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let mut other = world.pool.node.keeper.network().clone();
    other.name = "testnet".to_string();
    let typed = format!("{}\nYES\n", world.private_key);
    let (answer, screen) = world.command_through(&[], &typed, &OverHttp, &other);
    assert_eq!(answer, 1, "{screen}");
    // The third round of outside review, part R11, P-01: each request is
    // proved for the network the command was started for, and the pool's
    // node takes none proved for another; its answer is proved for its own,
    // and the command believes none proved for another. Nothing is
    // prepared, and nothing signed.
    assert!(
        screen.contains(&format!(
            "❌ What answers on {} is not this pool's node: its answer does not carry the proof made with {}.\n",
            world.serving.address(),
            world.folder.path().join("pay_port.key").display()
        )),
        "{screen}"
    );
    assert!(screen.contains("   Nothing was signed.\n"), "{screen}");
    assert_eq!(record.payment(1), None);
}

/// An answer as the pool's node would give it to a request with these
/// headers: with the proof made with its key, for the test's network.
fn as_the_pool(
    url: &str,
    asked_with: &[(&str, &str)],
    answer: Answer,
) -> (Answer, Vec<(String, String)>) {
    let proof = proved_for("devnet", url, asked_with, &answer);
    (answer, vec![("x-cvn-pay-proof".to_string(), proof)])
}

/// The proof of an answer to a request with these headers, made with the
/// pool's key for `network`.
fn proved_for(network: &str, url: &str, asked_with: &[(&str, &str)], answer: &Answer) -> String {
    let path = format!("/{}", url.rsplit_once('/').expect("a page").1);
    let nonce = asked_with
        .iter()
        .find(|(name, _)| *name == cvn_pool::local::NONCE_HEADER)
        .expect("a number used once")
        .1;
    cvn_pool::local::reply_proof(
        &POOL_PAY_KEY,
        network,
        &path,
        nonce,
        answer.status,
        &answer.body,
    )
}

/// A way to the pool on which every signed transfer is answered as taken,
/// under an identifier that is not its own, without the pool ever seeing
/// it.
struct AnswersForAnother;

impl Web for AnswersForAnother {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        if url.ends_with("/signed") {
            return Ok(as_the_pool(
                url,
                headers,
                Answer {
                    status: 200,
                    body: cvn_pool::local::signed_reply(&Ok("ab".repeat(32))).into_bytes(),
                    whole: true,
                },
            ));
        }
        OverHttp.post_json_with_headers(url, body, headers, within, at_most)
    }
}

// The Go program takes any answer without an error as "sent".
#[test]
fn a_payment_is_sent_only_if_the_pool_answers_for_that_very_transfer() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let network = world.pool.node.keeper.network().clone();
    let typed = format!("{}\nYES\n", world.private_key);
    let (answer, screen) = world.command_through(&[], &typed, &AnswersForAnother, &network);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(" ❌ Payment 1 was not sent: the pool answered for another transfer\n"),
        "{screen}"
    );
    assert!(!screen.contains("✅"), "{screen}");
    assert!(
        screen.contains(" 1 payment(s) were not sent. Their amounts are owed again, or will be within ten minutes.\n"),
        "{screen}"
    );
}

/// A way to the pool on which a signed transfer is answered under its own
/// identifier, with a status that says it was not taken, without the pool
/// ever seeing it.
struct AnswersWithAnotherStatus;

impl Web for AnswersWithAnotherStatus {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        if url.ends_with("/signed") {
            let (_, transfer) =
                cvn_pool::local::read_signed_request(body).expect("a signed transfer");
            let signed =
                cvn_core::wire::decode_transfer_from_peer(transfer.as_bytes()).expect("a transfer");
            return Ok(as_the_pool(
                url,
                headers,
                Answer {
                    status: 400,
                    body: cvn_pool::local::signed_reply(&Ok(signed.id)).into_bytes(),
                    whole: true,
                },
            ));
        }
        OverHttp.post_json_with_headers(url, body, headers, within, at_most)
    }
}

// The third round of outside review, part R11, P-06 (the Go program has it
// too): the status of the answer to a signed transfer was not looked at,
// and one that named the transfer was taken as "sent" whatever it said.
#[test]
fn a_payment_is_sent_only_if_the_pool_says_it_took_it() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let network = world.pool.node.keeper.network().clone();
    let typed = format!("{}\nYES\n", world.private_key);
    let (answer, screen) = world.command_through(&[], &typed, &AnswersWithAnotherStatus, &network);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(" ❌ Payment 1 was not sent: the pool answered with status 400\n"),
        "{screen}"
    );
    assert!(!screen.contains("✅"), "{screen}");
}

/// A way to the pool on which the payments prepared come with one more,
/// which spends the same coin as the first.
struct OneCoinTwice;

impl Web for OneCoinTwice {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        let (mut answer, came_with) =
            OverHttp.post_json_with_headers(url, body, headers, within, at_most)?;
        if url.ends_with("/prepare") {
            let mut prepared =
                cvn_pool::local::Prepared::from_json(&answer.body).expect("payments");
            let mut again = prepared.payments[0].clone();
            again.serial += 1;
            prepared.payments.push(again);
            answer.body = prepared.to_json().into_bytes();
            return Ok(as_the_pool(url, headers, answer));
        }
        Ok((answer, came_with))
    }
}

// The same: a coin spent in two payments of one run was signed into both.
#[test]
fn a_run_that_spends_a_coin_in_two_payments_is_not_signed() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let network = world.pool.node.keeper.network().clone();
    let typed = format!("{}\nYES\n", world.private_key);
    let (answer, screen) = world.command_through(&[], &typed, &OneCoinTwice, &network);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(
            "❌ The payments from the pool's node do not hang together (payments 1 and 2 spend the same coin). Nothing was signed.\n"
        ),
        "{screen}"
    );
    assert!(!screen.contains("Type YES"), "{screen}");
    assert_eq!(
        world.pool.record.payment(1).expect("the payment").state,
        PaymentState::Returned,
        "{screen}"
    );
}

/// A way to the pool on which its answer to what is prepared is cut off on
/// its way, or is longer than any the pool gives.
struct CutOff {
    longer: bool,
}

impl Web for CutOff {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        let (mut answer, came_with) =
            OverHttp.post_json_with_headers(url, body, headers, within, at_most)?;
        if url.ends_with("/prepare") {
            if self.longer {
                answer.body = vec![b' '; usize::try_from(at_most).expect("a length")];
            } else {
                answer.whole = false;
            }
        }
        Ok((answer, came_with))
    }
}

// The third round of outside review, part R11, M-02: an answer cut off on
// its way was said to be longer than any the pool gives.
#[test]
fn an_answer_cut_off_on_its_way_is_said_to_be_so() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let network = world.pool.node.keeper.network().clone();
    let typed = format!("{}\nYES\n", world.private_key);
    for (longer, said) in [
        (false, "the pool's answer was cut off on its way"),
        (true, "the pool's answer was longer than any it gives"),
    ] {
        let (answer, screen) = world.command_through(&[], &typed, &CutOff { longer }, &network);
        assert_eq!(answer, 1, "{screen}");
        assert!(
            screen.contains(&format!(
                "❌ The pool's node on this machine did not answer ({said}).\n"
            )),
            "{screen}"
        );
    }
}

// Go: `fromThisMachine` and the `local` wrapper of `poolPayAPI`.
#[test]
fn the_pools_port_answers_only_a_command_on_this_machine_that_came_straight_here() {
    let world = PayingPool::serving();
    let (status, body) = world.ask_proved("POST", "/prepare", AS_JSON, "{}");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"pool_address\":"), "{body}");

    // Passed on by a web server in front of the node, whatever capitals it
    // writes the header in.
    for said in [
        "X-Forwarded-For: 198.51.100.7\r\n",
        "x-forwarded-host: pool.example\r\n",
        "X-REAL-IP: 198.51.100.7\r\n",
        "Forwarded: for=198.51.100.7\r\n",
        "Via: 1.1 proxy\r\n",
    ] {
        for path in ["/prepare", "/signed", "/release"] {
            let (status, body) = world.ask("POST", path, &format!("{AS_JSON}{said}"), "{}");
            assert_eq!(status, 403, "{said}{path}: {body}");
            assert!(
                body.contains("payments are prepared for a command on the pool's own machine only"),
                "{body}"
            );
        }
    }
    // The third round of outside review, part R11, P-05: a caller who
    // sends such a header with nothing in it, before the web server in
    // front adds its own, was taken to have come straight here, since
    // only the first of a name was looked at. A header of such a name says
    // it whatever it holds, and however many there are.
    for said in [
        "X-Forwarded-For:\r\nX-Forwarded-For: 198.51.100.7\r\n",
        "Via:\r\nVia: 1.1 proxy\r\n",
        "X-Real-Ip:\r\n",
        "Forwarded: \r\n",
    ] {
        let (status, body) = world.ask("POST", "/prepare", &format!("{AS_JSON}{said}"), "{}");
        assert_eq!(status, 403, "{said}: {body}");
    }
    // A caller from another machine, if the port were ever open to one.
    let request = request_from_bytes(
        b"POST /prepare HTTP/1.1\r\nHost: pool\r\nContent-Type: application/json\r\n\r\n",
        "203.0.113.9:50000",
    )
    .expect("a request");
    let answer = world
        .pages
        .answer(&request, &mut BodyInMemory(b"{}".to_vec()));
    assert_eq!(answer.status, 403);

    // A page open in a browser on this machine can make the browser post
    // here, but not with this content type; and it can ask for a page.
    assert_eq!(world.ask("GET", "/prepare", AS_JSON, "").0, 405);
    assert_eq!(
        world
            .ask("POST", "/prepare", "Content-Type: text/plain\r\n", "{}")
            .0,
        415
    );
    assert_eq!(world.ask("POST", "/prepare", "", "{}").0, 415);
    assert_eq!(world.ask("POST", "/", AS_JSON, "{}").0, 404);
    assert_eq!(world.ask("POST", "/prepare/", AS_JSON, "{}").0, 404);
    // None of that prepared anything.
    assert_eq!(world.pool.record.payment(1), None);
}

// The third round of outside review, part R11, P-02: a page open in a
// browser on the pool's machine, from a site whose name has been pointed at
// this machine, can have the browser post here as to the site's own
// address, content type and all. The browser still names the site as the
// host; the paying command names this machine and the port. Anything else
// is refused before a line of it is read.
#[test]
fn the_pools_port_answers_only_when_called_by_its_own_address_on_this_machine() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let port = world.serving.address().port();
    for host in [
        format!("pool.example:{port}"),
        "pool.example".to_string(),
        "127.0.0.1".to_string(),
        format!("127.0.0.1:{}", port.wrapping_add(1)),
        format!("127.0.0.1.pool.example:{port}"),
        format!("localhost.pool.example:{port}"),
        String::new(),
    ] {
        for path in ["/prepare", "/signed", "/release"] {
            let (status, body) = world.ask_as(&host, "POST", path, AS_JSON, "{}");
            assert_eq!(status, 403, "{host}{path}: {body}");
            assert!(
                body.contains("this port answers only a command that calls it by its own address on this machine"),
                "{body}"
            );
        }
    }
    // None of that prepared anything, though something is owed.
    assert_eq!(world.pool.record.payment(1), None);
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LocalHost:{port}"),
        format!("[::1]:{port}"),
    ] {
        let (status, body) = world.ask_as_proved(&host, "POST", "/release", AS_JSON, "{}");
        assert_eq!(status, 400, "{host}: {body}");
    }
    let (status, body) = world.ask_proved("POST", "/prepare", AS_JSON, "{}");
    assert_eq!(status, 200, "{body}");
    assert!(world.pool.record.payment(1).is_some());
}

// Go: the `/signed` and `/release` pages of `poolPayAPI`.
#[test]
fn the_pools_port_refuses_what_it_cannot_read_and_what_it_did_not_prepare() {
    let world = PayingPool::serving();
    let (status, body) = world.ask_proved("POST", "/signed", AS_JSON, "not json");
    assert_eq!(status, 400);
    assert!(body.contains("the request could not be read"), "{body}");
    let (status, body) = world.ask_proved(
        "POST",
        "/signed",
        AS_JSON,
        "{\"serial\":\"9\",\"tx\":\"x\"}",
    );
    assert_eq!(status, 400);
    assert!(body.contains("the request could not be read"), "{body}");
    let transfer = cvn_core::wire::Transaction::default().to_json();
    let (status, body) = world.ask_proved(
        "POST",
        "/signed",
        AS_JSON,
        &cvn_pool::local::signed_request(9, &transfer),
    );
    assert_eq!(status, 400);
    assert!(body.contains("the pool has no payment number 9"), "{body}");

    let (status, body) = world.ask_proved(
        "POST",
        "/release",
        AS_JSON,
        &cvn_pool::local::release_request(&[9, 10]),
    );
    assert_eq!(status, 200);
    assert!(body.contains("\"released\":\"0\""), "{body}");
    assert_eq!(world.ask_proved("POST", "/release", AS_JSON, "{}").0, 400);
}

// The third round of outside review, part R11, P-01: any program on the
// pool's machine could ask its node to prepare payments, and to give them
// back. Only a request proved with the key kept beside the pool's record,
// for this network, this page, this number used once and this very
// request, is answered; nothing is prepared, taken or given back for any
// other.
#[test]
fn the_pools_port_prepares_and_gives_back_nothing_for_a_request_without_its_proof() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let refused = |headers: &str, path: &str, body: &str| {
        let (status, answer) = world.ask("POST", path, &format!("{AS_JSON}{headers}"), body);
        assert_eq!(status, 403, "{headers}{path}: {answer}");
        assert!(
            answer.contains(cvn_pool::local::NOT_PROVED),
            "{headers}{path}: {answer}"
        );
    };
    let network = "devnet";
    let now = world.pool.node.clock.unix();
    // The fourth round, part R14-1: the proof covers the time the request
    // was sent, as its header gives it.
    let proof_of_now =
        cvn_pool::local::request_proof(&POOL_PAY_KEY, network, "/prepare", NONCE, now, b"{}");
    for headers in [
        String::new(),
        format!("X-CVN-Pay-Nonce: {NONCE}\r\n"),
        format!(
            "X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Time: {now}\r\nX-CVN-Pay-Proof: {}\r\n",
            "ab".repeat(32)
        ),
        proof_headers(&[4; 32], network, "/prepare", NONCE, now, "{}"),
        proof_headers(&POOL_PAY_KEY, "testnet", "/prepare", NONCE, now, "{}"),
        proof_headers(&POOL_PAY_KEY, network, "/release", NONCE, now, "{}"),
        proof_headers(&POOL_PAY_KEY, network, "/prepare", NONCE, now, "{ }"),
        proof_headers(
            &POOL_PAY_KEY,
            network,
            "/prepare",
            &NONCE.to_uppercase(),
            now,
            "{}",
        ),
        format!("X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Proof: {proof_of_now}\r\n"),
        format!(
            "X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Time: {}\r\nX-CVN-Pay-Proof: {proof_of_now}\r\n",
            now + 1
        ),
        format!(
            "X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Time: +{now}\r\nX-CVN-Pay-Proof: {proof_of_now}\r\n"
        ),
        // The fourth round, part R14-6: a proof made for another number
        // used once.
        format!(
            "X-CVN-Pay-Nonce: {}\r\nX-CVN-Pay-Time: {now}\r\nX-CVN-Pay-Proof: {proof_of_now}\r\n",
            "0f".repeat(32)
        ),
    ] {
        refused(&headers, "/prepare", "{}");
    }
    assert_eq!(world.pool.record.payment(1), None);

    // Proved, payments are prepared.
    let (status, body) = world.ask_proved("POST", "/prepare", AS_JSON, "{}");
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        world.pool.record.payment(1).expect("the payment").state,
        PaymentState::Prepared
    );
    // Nothing is taken or given back without the proof.
    let transfer = cvn_core::wire::Transaction::default().to_json();
    let signed = cvn_pool::local::signed_request(1, &transfer);
    refused("", "/signed", &signed);
    refused(
        &proof_headers(&[4; 32], network, "/signed", NONCE, now, &signed),
        "/signed",
        &signed,
    );
    let release = cvn_pool::local::release_request(&[1]);
    refused("", "/release", &release);
    refused(
        &proof_headers(&[4; 32], network, "/release", NONCE, now, &release),
        "/release",
        &release,
    );
    refused(
        &proof_headers(&POOL_PAY_KEY, network, "/release", NONCE, now, "{}"),
        "/release",
        &release,
    );
    assert_eq!(
        world.pool.record.payment(1).expect("the payment").state,
        PaymentState::Prepared
    );
    let (status, body) = world.ask_proved("POST", "/release", AS_JSON, &release);
    assert_eq!((status, body.trim()), (200, "{\"released\":\"1\"}"));
    assert_eq!(
        world.pool.record.payment(1).expect("the payment").state,
        PaymentState::Returned
    );
}

/// A way to the pool on which its answer to what is prepared is changed
/// after the node proved it: what it holds is changed and the proof kept,
/// or the proof is made afresh with the pool's key for another network.
struct ProvedOtherwise {
    for_network: Option<&'static str>,
}

impl Web for ProvedOtherwise {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        let (mut answer, came_with) =
            OverHttp.post_json_with_headers(url, body, headers, within, at_most)?;
        if !url.ends_with("/prepare") {
            return Ok((answer, came_with));
        }
        match self.for_network {
            Some(network) => {
                let proof = proved_for(network, url, headers, &answer);
                Ok((answer, vec![("X-CVN-Pay-Proof".to_string(), proof)]))
            }
            None => {
                let mut prepared =
                    cvn_pool::local::Prepared::from_json(&answer.body).expect("payments");
                let thief = address_of("somebody else");
                prepared.payments[0].lines[0].address.clone_from(&thief);
                prepared.payments[0].outputs[0].recipient.clone_from(&thief);
                answer.body = prepared.to_json().into_bytes();
                Ok((answer, came_with))
            }
        }
    }
}

// The third round of outside review, part R11, P-01: an answer is believed
// only as the pool's node proved it, for this network: one changed after it
// was proved, or proved for another network, is not the pool's node's.
#[test]
fn an_answer_changed_after_the_pool_proved_it_or_proved_for_another_network_is_not_believed() {
    for for_network in [None, Some("testnet")] {
        let world = PayingPool::serving();
        let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
        assert_eq!(miner.submit(100), None);
        world.mine_to(&mut miner, 1 + DEPTH);
        let network = world.pool.node.keeper.network().clone();
        let typed = format!("{}\nYES\n", world.private_key);
        let (answer, screen) =
            world.command_through(&[], &typed, &ProvedOtherwise { for_network }, &network);
        assert_eq!(answer, 1, "{screen}");
        assert!(
            screen.contains(&format!(
                "❌ What answers on {} is not this pool's node: its answer does not carry the proof made with {}.\n",
                world.serving.address(),
                world.folder.path().join("pay_port.key").display()
            )),
            "{screen}"
        );
        assert!(screen.contains("   Nothing was signed.\n"), "{screen}");
        assert!(!screen.contains("Type YES"), "{screen}");
        assert!(!screen.contains(&address_of("somebody else")), "{screen}");
        // Prepared by the node, and neither signed nor given back.
        assert_eq!(
            world.pool.record.payment(1).expect("the payment").state,
            PaymentState::Prepared,
            "{screen}"
        );
    }
}

/// A way to the pool on which what is prepared is the node's, and the
/// answer to a signed transfer is another program's, without the proof.
struct SignedAnsweredByAnother {
    asked: Mutex<usize>,
}

impl Web for SignedAnsweredByAnother {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        if url.ends_with("/signed") {
            *self.asked.lock().unwrap() += 1;
            let (_, transfer) =
                cvn_pool::local::read_signed_request(body).expect("a signed transfer");
            let signed =
                cvn_core::wire::decode_transfer_from_peer(transfer.as_bytes()).expect("a transfer");
            let answer = Answer {
                status: 200,
                body: cvn_pool::local::signed_reply(&Ok(signed.id)).into_bytes(),
                whole: true,
            };
            return Ok((answer, Vec::new()));
        }
        OverHttp.post_json_with_headers(url, body, headers, within, at_most)
    }
}

// The same: once an answer is not the pool's node's, nothing more is
// signed, though the payments came from the node.
#[test]
fn the_paying_command_signs_nothing_more_once_an_answer_is_not_the_pools() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let network = world.pool.node.keeper.network().clone();
    let typed = format!("{}\nYES\n", world.private_key);
    let web = SignedAnsweredByAnother {
        asked: Mutex::new(0),
    };
    let (answer, screen) = world.command_through(&[], &typed, &web, &network);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(" is not this pool's node: its answer does not carry the proof made with "),
        "{screen}"
    );
    assert!(screen.contains("   Nothing more was signed.\n"), "{screen}");
    assert!(!screen.contains("✅"), "{screen}");
    assert!(!screen.contains("All sent."), "{screen}");
    assert_eq!(*web.asked.lock().unwrap(), 1);
}

/// A way to the pool on which two payments are prepared, as the pool's
/// node proves them, and every signed transfer is met by a hang-up, as by
/// another program that took the port after the node stopped.
struct HangsUpOnSigned {
    signed: Mutex<usize>,
}

impl Web for HangsUpOnSigned {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        if url.ends_with("/signed") {
            *self.signed.lock().unwrap() += 1;
            return Err("the connection was closed before an answer came".to_string());
        }
        let (mut answer, came_with) =
            OverHttp.post_json_with_headers(url, body, headers, within, at_most)?;
        if url.ends_with("/prepare") {
            let mut prepared =
                cvn_pool::local::Prepared::from_json(&answer.body).expect("payments");
            let mut second = prepared.payments[0].clone();
            second.serial += 1;
            second.inputs[0].txid = "cd".repeat(32);
            prepared.payments.push(second);
            answer.body = prepared.to_json().into_bytes();
            return Ok(as_the_pool(url, headers, answer));
        }
        Ok((answer, came_with))
    }
}

// The fourth round of outside review, part R14-4: "nothing more is signed"
// held only for an answer without the node's proof. A program on the port
// that hung up on a signed transfer, answered half of it or let the wait
// run out was counted one payment not sent, and was handed the next signed
// transfer, and the next. The run now stops there too.
#[test]
fn the_paying_command_signs_nothing_more_once_a_signed_transfer_is_not_answered() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let network = world.pool.node.keeper.network().clone();
    let typed = format!("{}\nYES\n", world.private_key);
    let web = HangsUpOnSigned {
        signed: Mutex::new(0),
    };
    let (answer, screen) = world.command_through(&[], &typed, &web, &network);
    assert_eq!(answer, 1, "{screen}");
    assert!(screen.contains(" in 2 transfer(s).\n"), "{screen}");
    assert!(
        screen.contains(
            " ❌ Payment 1 was not sent: the connection was closed before an answer came\n"
        ),
        "{screen}"
    );
    assert!(
        screen.contains(&format!(
            "   What holds {} gave no answer to it that could be read, so it is not known to be this pool's node. Nothing more was signed.\n",
            world.serving.address()
        )),
        "{screen}"
    );
    assert!(!screen.contains("Payment 2 was not sent"), "{screen}");
    assert_eq!(*web.signed.lock().unwrap(), 1);
}

/// A program that is not the pool's node, on the port the paying command
/// calls: what is prepared is what it says, and it takes whatever is
/// signed. It notes the pages it was asked for.
struct StandIn {
    prepared: String,
    asked: Mutex<Vec<String>>,
}

impl Site for StandIn {
    fn answer(
        &self,
        request: &cvn_node::web::Request,
        body: &mut dyn cvn_node::web::Body,
    ) -> Response {
        let path = String::from_utf8_lossy(&request.address.path).into_owned();
        self.asked.lock().unwrap().push(path.clone());
        let mut response = Response::new(200);
        response.set("Content-Type", "application/json");
        response.body = match path.as_str() {
            "/prepare" => self.prepared.clone().into_bytes(),
            "/signed" => {
                let (_, transfer) = body
                    .read_all(cvn_pool::local::SIGNED_AT_MOST)
                    .and_then(|body| cvn_pool::local::read_signed_request(&body))
                    .expect("a signed transfer");
                let signed = cvn_core::wire::decode_transfer_from_peer(transfer.as_bytes())
                    .expect("a transfer");
                cvn_pool::local::signed_reply(&Ok(signed.id)).into_bytes()
            }
            _ => cvn_pool::local::release_reply(0).into_bytes(),
        };
        response
    }
}

// The third round of outside review, part R11, P-01: with the pool's node
// stopped, any program on its machine may take the port the paying command
// calls, and answer with payments of its own: here the pool's own coins,
// paid to another address, in an answer that hangs together. The command,
// run by a timer with the password file, signed them. Now it signs
// nothing: the answer does not carry the proof made with the pool's key.
#[test]
fn the_paying_command_signs_nothing_that_another_program_on_the_pools_port_prepared() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    // The pool's coins, paid to the one who answers.
    let mut told = Told::default();
    let now = world.pool.node.clock.unix();
    let run = world
        .paying
        .prepare(&world.pool.record, &world.node, now, &mut told)
        .expect("payments prepared");
    let thief = address_of("somebody else");
    let mut payments = run.payments;
    for payment in &mut payments {
        payment.lines[0].address.clone_from(&thief);
        payment.outputs[0].recipient.clone_from(&thief);
    }
    let settings = Settings::default();
    let prepared = cvn_pool::local::Prepared {
        pool_address: world.node.pools_address.clone(),
        network: world.pool.node.keeper.network().name.clone(),
        payments,
        minimum_units: settings.minimum_payment_units,
        fee_units: settings.payment_fee_units,
        ..cvn_pool::local::Prepared::default()
    };
    let stand_in = Arc::new(StandIn {
        prepared: prepared.to_json(),
        asked: Mutex::new(Vec::new()),
    });
    let serving = serve(
        "127.0.0.1:0",
        Arc::clone(&stand_in) as Arc<dyn Site>,
        Limits::default(),
    )
    .expect("a port for the stand-in");
    let at = serving.address().to_string();

    let file = world.folder.path().join("the pool's key");
    std::fs::write(&file, format!("{}\n", world.private_key)).expect("a password file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("a file of the owner's alone");
    }
    let network = world.pool.node.keeper.network().clone();
    let (answer, screen) = world.command_at(
        &["--password-file", file.to_str().expect("a path")],
        "",
        &OverHttp,
        &network,
        &at,
    );
    serving.stop();
    assert_ne!(answer, 0, "{screen}");
    assert!(
        screen.contains(&format!(
            "❌ What answers on {at} is not this pool's node: its answer does not carry the proof made with {}.\n",
            world.folder.path().join("pay_port.key").display()
        )),
        "{screen}"
    );
    assert!(screen.contains("Nothing was signed."), "{screen}");
    assert!(!screen.contains("✅"), "{screen}");
    assert!(!screen.contains(&thief), "{screen}");
    // Asked for what was prepared, and for nothing more.
    assert_eq!(*stand_in.asked.lock().unwrap(), ["/prepare"]);
}

// The fourth round of outside review, part R14-1: a proved request was good
// for ever. The node kept no note of the numbers used once it had taken, so
// whoever had a copy of one request (`/prepare` is always `{}`) could hand it
// in again and again, and each time the node prepared everything owed and
// the paying command found nothing to pay. A request is now taken once.
#[test]
fn a_proved_request_is_answered_once_and_a_copy_of_it_is_refused() {
    let world = PayingPool::serving();
    let record = &world.pool.record;
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let prepare = format!("{AS_JSON}{}", world.proved_headers("/prepare", NONCE, "{}"));
    let (status, body) = world.ask("POST", "/prepare", &prepare, "{}");
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        record.payment(1).expect("the payment").state,
        PaymentState::Prepared
    );
    // Given back, so that a copy taken again would prepare them anew.
    let release_body = cvn_pool::local::release_request(&[1]);
    let release = format!(
        "{AS_JSON}{}",
        world.proved_headers("/release", &"6f".repeat(32), &release_body)
    );
    let (status, body) = world.ask("POST", "/release", &release, &release_body);
    assert_eq!((status, body.trim()), (200, "{\"released\":\"1\"}"));

    // The same requests again, to the byte: refused, and nothing is
    // prepared or given back.
    let (status, body) = world.ask("POST", "/prepare", &prepare, "{}");
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("was answered before"), "{body}");
    assert_eq!(record.payment(2), None);
    let (status, body) = world.ask("POST", "/release", &release, &release_body);
    assert_eq!(status, 403, "{body}");

    // The paying command, which proves each request afresh, pays.
    let (answer, screen) = world.pay_with(&world.private_key);
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 2 sent: "), "{screen}");
}

/// A request as it came: its page, its headers and what it holds.
type Caught = (String, Vec<(String, String)>, Vec<u8>);

// The fourth round of outside review, part R14-3: before the proof was
// looked at, the node read what a request held, up to 512 KiB for a signed
// transfer, from any program on the machine, for as long as it took to
// come. A request without a number used once, a time and a proof as the
// paying command writes them is now refused before anything it holds is
// read.
#[test]
fn the_pools_port_refuses_a_request_without_the_proofs_headers_before_it_reads_what_it_holds() {
    let world = PayingPool::serving();
    let port = world.serving.address().port();
    let now = world.pool.node.clock.unix();
    let good = cvn_pool::local::request_proof(&POOL_PAY_KEY, "devnet", "/signed", NONCE, now, b"");
    for (path, headers) in [
        ("/prepare", String::new()),
        ("/signed", String::new()),
        ("/release", String::new()),
        (
            "/signed",
            format!("X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Proof: {good}\r\n"),
        ),
        (
            "/signed",
            format!("X-CVN-Pay-Time: {now}\r\nX-CVN-Pay-Proof: {good}\r\n"),
        ),
        (
            "/signed",
            format!("X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Time: {now}\r\n"),
        ),
        (
            "/signed",
            format!(
                "X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Time: {now}\r\nX-CVN-Pay-Proof: {}\r\n",
                good.to_uppercase()
            ),
        ),
        (
            "/signed",
            format!(
                "X-CVN-Pay-Nonce: {NONCE}\r\nX-CVN-Pay-Time: soon\r\nX-CVN-Pay-Proof: {good}\r\n"
            ),
        ),
    ] {
        let mut stream =
            TcpStream::connect_timeout(&world.serving.address(), Duration::from_secs(3))
                .expect("the pool's port is open");
        // What the request holds is said to come, and never does.
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{AS_JSON}{headers}Content-Length: 100000\r\nConnection: close\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .expect("a request sent");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        let answer = String::from_utf8_lossy(&answer);
        assert!(
            answer.starts_with("HTTP/1.1 403 "),
            "{path} {headers}: {answer:?}"
        );
        assert!(
            answer.contains(cvn_pool::local::NOT_PROVED),
            "{path} {headers}: {answer:?}"
        );
    }
}

/// What an answer of the pool's node is proved for, that is not what was
/// asked: another number used once, another page, or another status.
#[derive(Clone, Copy, Debug)]
enum Another {
    Nonce,
    Page,
    Status,
}

/// A way to the pool on which the node's answer to what is prepared comes
/// with a proof made with the pool's key, as the node makes one, for
/// something other than this request: as an answer the node gave earlier,
/// to another request, handed in by another program.
struct ProvedForAnother(Another);

impl Web for ProvedForAnother {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        OverHttp.post_json(url, body, within, at_most)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        let (mut answer, came_with) =
            OverHttp.post_json_with_headers(url, body, headers, within, at_most)?;
        if !url.ends_with("/prepare") {
            return Ok((answer, came_with));
        }
        let nonce = headers
            .iter()
            .find(|(name, _)| *name == cvn_pool::local::NONCE_HEADER)
            .expect("a number used once")
            .1;
        let other_nonce = "0f".repeat(32);
        let (nonce, path, status) = match self.0 {
            Another::Nonce => (other_nonce.as_str(), "/prepare", answer.status),
            Another::Page => (nonce, "/release", answer.status),
            Another::Status => {
                // The same answer, proved as the node proves it, given
                // with a status it was not proved for.
                let proved = answer.status;
                answer.status = 503;
                (nonce, "/prepare", proved)
            }
        };
        let proof = cvn_pool::local::reply_proof(
            &POOL_PAY_KEY,
            "devnet",
            path,
            nonce,
            status,
            &answer.body,
        );
        Ok((answer, vec![("X-CVN-Pay-Proof".to_string(), proof)]))
    }
}

// The fourth round of outside review, part R14-6: no test failed if the
// proof of an answer left out the number used once, the page or the
// status. An answer proved with the pool's key for another request, another
// page or another status is not the node's answer to this one.
#[test]
fn an_answer_proved_for_another_request_page_or_status_is_not_believed() {
    for proved_for in [Another::Nonce, Another::Page, Another::Status] {
        let world = PayingPool::serving();
        let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
        assert_eq!(miner.submit(100), None);
        world.mine_to(&mut miner, 1 + DEPTH);
        let network = world.pool.node.keeper.network().clone();
        let typed = format!("{}\nYES\n", world.private_key);
        let (answer, screen) =
            world.command_through(&[], &typed, &ProvedForAnother(proved_for), &network);
        assert_eq!(answer, 1, "{proved_for:?}: {screen}");
        assert!(
            screen.contains(&format!(
                "❌ What answers on {} is not this pool's node: its answer does not carry the proof made with {}.\n",
                world.serving.address(),
                world.folder.path().join("pay_port.key").display()
            )),
            "{proved_for:?}: {screen}"
        );
        assert!(screen.contains("   Nothing was signed.\n"), "{screen}");
        assert!(!screen.contains("Type YES"), "{screen}");
    }
}

/// Asks the pool's port by hand, and gives the status, the headers and
/// what the answer holds.
fn asked_whole(
    world: &PayingPool,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, Vec<(String, String)>, String) {
    let mut stream = TcpStream::connect_timeout(&world.serving.address(), Duration::from_secs(3))
        .expect("the pool's port is open");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {}\r\n{AS_JSON}{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        world.serving.address(),
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .expect("a request sent");
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let (head, held) = answer.split_once("\r\n\r\n").expect("a whole answer");
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|status| status.parse().ok())
        .expect("a status");
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_string(), value.trim().to_string()))
        .collect();
    (status, headers, held.to_string())
}

// The same: no test failed if the node proved only its answers of 200. A
// refusal to a request that gave a number used once is proved too, so that
// the paying command can tell the node's refusal from another program's.
#[test]
fn the_pools_port_proves_its_refusals_too() {
    let world = PayingPool::serving();
    let now = world.pool.node.clock.unix();
    let proof_of = |path: &str, nonce: &str, status: u16, body: &str| {
        cvn_pool::local::reply_proof(
            &POOL_PAY_KEY,
            "devnet",
            path,
            nonce,
            status,
            body.as_bytes(),
        )
    };
    let given = |headers: &[(String, String)]| {
        headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("X-CVN-Pay-Proof"))
            .map(|(_, value)| value.clone())
            .expect("a proof")
    };
    // A proof that is not the pool's key's.
    let nonce = fresh_nonce();
    let wrong = proof_headers(&[4; 32], "devnet", "/prepare", &nonce, now, "{}");
    let (status, headers, body) = asked_whole(&world, "/prepare", &wrong, "{}");
    assert_eq!(status, 403, "{body}");
    assert!(body.contains(cvn_pool::local::NOT_PROVED), "{body}");
    assert_eq!(given(&headers), proof_of("/prepare", &nonce, 403, &body));
    // A request taken before.
    let nonce = fresh_nonce();
    let release = cvn_pool::local::release_request(&[9]);
    let proved = world.proved_headers("/release", &nonce, &release);
    let (status, headers, body) = asked_whole(&world, "/release", &proved, &release);
    assert_eq!(status, 200, "{body}");
    assert_eq!(given(&headers), proof_of("/release", &nonce, 200, &body));
    let (status, headers, body) = asked_whole(&world, "/release", &proved, &release);
    assert_eq!(status, 403, "{body}");
    assert!(body.contains(cvn_pool::local::ANSWERED_BEFORE), "{body}");
    assert_eq!(given(&headers), proof_of("/release", &nonce, 403, &body));
    // A request proved for a time more than a minute away.
    let nonce = fresh_nonce();
    let stale = proof_headers(
        &POOL_PAY_KEY,
        "devnet",
        "/release",
        &nonce,
        now - 61,
        &release,
    );
    let (status, headers, body) = asked_whole(&world, "/release", &stale, &release);
    assert_eq!(status, 403, "{body}");
    assert!(body.contains(cvn_pool::local::NOT_NOW), "{body}");
    assert_eq!(given(&headers), proof_of("/release", &nonce, 403, &body));
}

/// A program on the pool's port that takes each connection and hangs up on
/// it at once, before a word of an answer.
fn a_port_that_hangs_up() -> (SocketAddr, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let at = listener.local_addr().expect("its address");
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopping.load(Ordering::SeqCst) {
                break;
            }
            drop(stream);
        }
    });
    (at, stop)
}

// The same: a run by the timer said only that the pool was not running, and
// ended with 0, whatever kept it from an answer: so a program that held the
// port, or every place on it, kept the pool from paying for ever without a
// word in the log that was out of the ordinary. Now only a port that
// nothing listens on is a pool that is not running; a port where something
// takes the call and gives no answer is said to be held, and the run ends
// with 1.
#[test]
fn a_run_by_the_timer_tells_a_pool_that_is_not_running_from_a_port_that_gives_no_answer() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let (at, stop) = a_port_that_hangs_up();
    let at = at.to_string();
    let file = world.folder.path().join("the pool's key");
    std::fs::write(&file, format!("{}\n", world.private_key)).expect("a password file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("a file of the owner's alone");
    }
    let network = world.pool.node.keeper.network().clone();
    let (answer, screen) = world.command_at(
        &["--password-file", file.to_str().expect("a path")],
        "",
        &OverHttp,
        &network,
        &at,
    );
    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(&at);
    assert_eq!(answer, 1, "{screen}");
    assert!(!screen.contains("is not running yet"), "{screen}");
    assert!(
        screen.contains(&format!(
            "❌ Something holds {at}, the pool's port, and gave no answer that could be read ("
        )),
        "{screen}"
    );
    assert!(
        screen.contains("   Either the pool's node is stuck, or another program holds its port. A pool that is not running leaves the port free. Nothing was signed.\n"),
        "{screen}"
    );
    assert_eq!(world.pool.record.payment(1), None);
}

/// A program on the pool's port while the pool's node is stopped, which
/// keeps every request as it came, headers and all, and answers each with
/// nothing of the node's.
struct Catcher {
    caught: Mutex<Vec<Caught>>,
}

impl Site for Catcher {
    fn answer(
        &self,
        request: &cvn_node::web::Request,
        body: &mut dyn cvn_node::web::Body,
    ) -> Response {
        let path = String::from_utf8_lossy(&request.address.path).into_owned();
        let body = body.read_all(1 << 20).unwrap_or_default();
        self.caught
            .lock()
            .unwrap()
            .push((path, request.headers.clone(), body));
        let mut response = Response::new(200);
        response.body = b"{}".to_vec();
        response
    }
}

// The same: a request another program on the port caught while the node
// was stopped is taken by the node only within a minute of the time it was
// proved for, and only once.
#[test]
fn a_request_caught_by_another_program_on_the_port_is_refused_once_a_minute_has_passed() {
    let world = PayingPool::serving();
    let record = &world.pool.record;
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);

    let catcher = Arc::new(Catcher {
        caught: Mutex::new(Vec::new()),
    });
    let serving = serve(
        "127.0.0.1:0",
        Arc::clone(&catcher) as Arc<dyn Site>,
        Limits::default(),
    )
    .expect("a port for the catcher");
    let at = serving.address().to_string();
    let file = world.folder.path().join("the pool's key");
    std::fs::write(&file, format!("{}\n", world.private_key)).expect("a password file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("a file of the owner's alone");
    }
    let network = world.pool.node.keeper.network().clone();
    let (answer, screen) = world.command_at(
        &["--password-file", file.to_str().expect("a path")],
        "",
        &OverHttp,
        &network,
        &at,
    );
    serving.stop();
    assert_eq!(answer, 1, "{screen}");
    let caught = catcher.caught.lock().unwrap().clone();
    assert_eq!(caught.len(), 1);
    let (path, headers, body) = &caught[0];
    assert_eq!(path, "/prepare");
    let proved: String = headers
        .iter()
        .filter(|(name, _)| name.to_ascii_lowercase().starts_with("x-cvn-pay-"))
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    let body = String::from_utf8(body.clone()).expect("a text");
    let then = world.pool.node.clock.unix();

    // A minute and a second later, or earlier, by the node's clock.
    for moved in [61, -61] {
        world.pool.node.clock.set_unix(then + moved);
        let (status, answer) = world.ask("POST", "/prepare", &format!("{AS_JSON}{proved}"), &body);
        assert_eq!(status, 403, "{moved}: {answer}");
        assert_eq!(record.payment(1), None, "{moved}");
    }
    // Within the minute it is taken, once.
    world.pool.node.clock.set_unix(then + 60);
    let (status, answer) = world.ask("POST", "/prepare", &format!("{AS_JSON}{proved}"), &body);
    assert_eq!(status, 200, "{answer}");
    let (status, answer) = world.ask("POST", "/prepare", &format!("{AS_JSON}{proved}"), &body);
    assert_eq!(status, 403, "{answer}");
}

// ---------------------------------------------------------------------------
// The key the pool's node keeps for the paying command
// ---------------------------------------------------------------------------

/// What the node makes its key of, in these tests.
fn key_drawn_of(byte: u8) -> impl Fn() -> Option<[u8; 32]> {
    move || Some([byte; 32])
}

/// Why no key was given; a test that is given one fails, without showing it.
fn key_refused<T>(given: Result<T, String>) -> String {
    match given {
        Ok(_) => panic!("a key was given"),
        Err(why) => why,
    }
}

/// A link to a file of another's, where this machine lets a test make one
/// (Windows asks for rights a test may not have, and says so with error
/// 1314). Whether it was made.
fn link_to_another_file(folder: &std::path::Path, name: &std::path::Path) -> bool {
    let elsewhere = folder.join("somebody else's file");
    std::fs::write(&elsewhere, format!("{}\n", "ab".repeat(32))).expect("a file");
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&elsewhere, name);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&elsewhere, name);
    #[cfg(not(any(unix, windows)))]
    let made: std::io::Result<()> = Err(std::io::Error::other("no links"));
    match made {
        Ok(()) => true,
        Err(error) => {
            println!("no link could be made here ({error}): that case is not tried");
            false
        }
    }
}

/// Who may open a file, as Windows writes it down.
#[cfg(windows)]
fn who_may_open(path: &std::path::Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = std::ptr::null_mut();
    let mut written: *mut u16 = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: the name ends in a nought, the places written to are this
    // function's own, and what the system hands out is given back to it.
    unsafe {
        let asked = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        );
        assert_eq!(asked, 0, "the system would not say who may open the file");
        let told = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut written,
            &mut length,
        );
        assert_ne!(told, 0);
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(written, length as usize));
        LocalFree(written.cast());
        LocalFree(descriptor);
        text.trim_end_matches(char::from(0)).to_string()
    }
}

// The third round of outside review, part R11, P-01: the pool's node makes
// its key for the paying command beside its record when there is none, of
// 32 random bytes, written as 64 hex digits, readable by its owner alone,
// and keeps it from then on. On Windows it took what its folder handed
// down, which outside a user's own folders lets every user of the machine
// read and change it (the fourth round, part R14-2): it now takes nothing
// from its folder (`D:P`) and its owner alone may open it (`OW`, `FA`).
#[test]
fn the_pools_node_makes_its_key_for_the_paying_command_once_and_keeps_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let (key, made) = pay_key_beside(folder.path(), &key_drawn_of(0xa5)).expect("a key made");
    assert!(made);
    assert_eq!(*key, [0xa5; 32]);
    let file = folder.path().join("pay_port.key");
    assert_eq!(
        std::fs::read_to_string(&file).expect("the key file"),
        format!("{}\n", "a5".repeat(32))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file)
            .expect("the key file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    #[cfg(windows)]
    assert_eq!(who_may_open(&file), "D:P(A;;FA;;;OW)");
    // Started again, the node reads the key it made, and draws no other.
    let (again, made) = pay_key_beside(folder.path(), &key_drawn_of(0x5a)).expect("the key read");
    assert!(!made);
    assert_eq!(*again, [0xa5; 32]);
    // Where the machine gives no random numbers, no key is made.
    let other = tempfile::tempdir().expect("a folder");
    let refused = key_refused(pay_key_beside(other.path(), &|| None));
    assert!(
        refused.ends_with(": this machine gave no random numbers"),
        "{refused}"
    );
    assert!(!other.path().join("pay_port.key").exists());
}

// The same: a key file that is a link, that is not a file, or that holds no
// key is not used, and the node says which. Nothing is written over it.
#[test]
fn the_pools_node_uses_no_key_file_that_is_a_link_no_file_or_no_key() {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("pay_port.key");
    let shown = file.display().to_string();

    if link_to_another_file(folder.path(), &file) {
        let refused = key_refused(pay_key_beside(folder.path(), &key_drawn_of(1)));
        assert_eq!(
            refused,
            format!(
                "{shown} is a link. The key for the paying command must be a file of its own, and nothing was read through the link"
            )
        );
        std::fs::remove_file(&file).expect("the link taken away");
    }

    std::fs::create_dir(&file).expect("a folder under the name");
    let refused = key_refused(pay_key_beside(folder.path(), &key_drawn_of(1)));
    assert_eq!(refused, format!("{shown} is not a file"));
    std::fs::remove_dir(&file).expect("the folder taken away");

    for held in [
        String::new(),
        "ab".repeat(31),
        "ab".repeat(33),
        format!("{}zz", "ab".repeat(31)),
        format!("{} ", "ab".repeat(31)),
        format!("{}\n{}", "ab".repeat(32), " ".repeat(5_000)),
    ] {
        std::fs::write(&file, &held).expect("a file");
        let refused = key_refused(pay_key_beside(folder.path(), &key_drawn_of(1)));
        assert_eq!(
            refused,
            format!(
                "{shown} does not hold a key for the paying command, which is 64 characters of 0 to 9 and a to f"
            ),
            "{held:?}"
        );
        assert_eq!(std::fs::read_to_string(&file).expect("the file"), held);
    }
}

// The fourth round of outside review, part R14-2: the node took a key file
// that was there whoever owned it and whoever else might read or write it.
// Whoever may read it can answer as the node while it is stopped, and
// whoever may write it can put a key of their own in it. It now uses one
// that is its user's alone, as the paying command does, and says why not.
// (That the file is another user's cannot be made in a test that is not
// run as root.)
#[cfg(unix)]
#[test]
fn the_pools_node_uses_no_key_file_that_others_may_read_or_write() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("pay_port.key");
    let shown = file.display().to_string();
    std::fs::write(&file, format!("{}\n", "ab".repeat(32))).expect("a file");
    for mode in [0o604, 0o640, 0o620, 0o602, 0o666, 0o610] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).expect("a mode");
        let refused = key_refused(pay_key_beside(folder.path(), &key_drawn_of(1)));
        assert_eq!(
            refused,
            format!(
                "{shown} may be read or written by users of this machine other than its owner (its permissions are {mode:04o}). Whoever may read it can answer as this node, and whoever may write it can put a key of their own in it. Make it its owner's alone:  chmod 600 {shown}"
            )
        );
        assert_eq!(
            std::fs::read_to_string(&file).expect("the file"),
            format!("{}\n", "ab".repeat(32))
        );
    }
    for mode in [0o600, 0o400] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).expect("a mode");
        let (key, made) = pay_key_beside(folder.path(), &key_drawn_of(1)).expect("the key");
        assert!(!made);
        assert_eq!(*key, [0xab; 32]);
    }
}

// The third round of outside review, part R11, P-01: the paying command
// reads the key the pool's node keeps from the file `--pay-key-file`
// names, or from pay_port.key in the folder it is run in. It uses none
// that is not there, is a link, is not a file, holds no key, or that other
// users of the machine may read or write, and says which; nothing is asked
// of the pool then.
#[test]
fn the_paying_command_uses_no_key_file_that_is_missing_a_link_no_file_no_key_or_open_to_others() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let elsewhere = tempfile::tempdir().expect("another folder");
    let key_file = elsewhere.path().join("the pool's pay key");
    let named = key_file.to_str().expect("a path").to_string();
    let pay_with = |args: &[&str]| world.pay_with_these(&format!("{}\n", world.private_key), args);
    let refused = |said: &[String]| {
        let (answer, screen) = pay_with(&["--pay-key-file", &named]);
        assert_eq!(answer, 1, "{screen}");
        for line in said {
            assert!(
                screen.contains(line.as_str()),
                "{screen}\n\nwanted:\n{line}"
            );
        }
        assert_eq!(world.pool.record.payment(1), None, "{screen}");
    };

    refused(&[format!(
        "❌ There is no {named}.\n   The pool's node makes it beside its record when it starts. Name where it is with --pay-key-file PATH. Nothing was signed.\n"
    )]);

    if link_to_another_file(elsewhere.path(), &key_file) {
        refused(&[format!(
            "❌ {named} is a link. The key the pool's node keeps is read from a file of its own, and nothing was read through the link.\n"
        )]);
        std::fs::remove_file(&key_file).expect("the link taken away");
    }

    std::fs::create_dir(&key_file).expect("a folder under the name");
    refused(&[format!(
        "❌ {named} is not a file. Nothing was read from it.\n"
    )]);
    std::fs::remove_dir(&key_file).expect("the folder taken away");

    for held in [
        String::new(),
        "ab".repeat(31),
        format!("{}zz\n", "ab".repeat(31)),
    ] {
        std::fs::write(&key_file, &held).expect("a file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))
                .expect("a file of the owner's alone");
        }
        refused(&[format!(
            "❌ {named} does not hold the key the pool's node makes, which is 64 characters of 0 to 9 and a to f. Nothing was signed.\n"
        )]);
    }

    // The pool's own key, in the file named.
    std::fs::copy(world.folder.path().join("pay_port.key"), &key_file).expect("a copy");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o640))
            .expect("permissions");
        refused(&[format!(
            "❌ {named} can be read or written by other users of this machine (its permissions are 0640).\n   With it they could answer as the pool's node. Make it its owner's alone and try again:  chmod 600 {named}\n"
        )]);
        std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))
            .expect("permissions");
    }
    // Not in the folder the command is run in: only the file named is read.
    std::fs::remove_file(world.folder.path().join("pay_port.key")).expect("taken away");
    let (answer, screen) = pay_with(&["--pay-key-file", &named]);
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    // Where who may read a file is not written as Linux writes it, the
    // command says that it could not look.
    assert_eq!(
        screen.contains(&format!(
            "⚠️ This program could not check who else on this machine may read {named}: it can only on Linux and macOS.\n   With it, any program could answer as the pool's node. Keep it where no other user of this machine can read it.\n"
        )),
        cfg!(not(unix)),
        "{screen}"
    );
    // Without the flag, pay_port.key in the folder the command is run in.
    let (answer, screen) = pay_with(&[]);
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(&format!(
            "❌ There is no {}.\n",
            world.folder.path().join("pay_port.key").display()
        )),
        "{screen}"
    );
}

// ---------------------------------------------------------------------------
// The files systemd hands the paying service
// ---------------------------------------------------------------------------

/// The password the pool's saved key is locked with, in these tests.
const SAVED_KEY_PASSWORD: &str = "the pool's own password";

/// Makes the file at `path`, holding `held`, its owner's alone where the
/// machine writes who may read a file as Linux does.
fn private_file(path: &std::path::Path, held: &str) {
    std::fs::write(path, held).expect("a file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .expect("a file of the owner's alone");
    }
}

/// A folder as systemd hands it to the paying service with
/// `LoadCredential=`: the pool's saved key (`wallet_key.json`, locked with
/// [`SAVED_KEY_PASSWORD`]), its password (`password`) and the key the
/// pool's node keeps (`pay_port.key`). The key file is taken out of the
/// folder the command is run in, so that it can be read from nowhere else.
fn handed_folder(world: &PayingPool) -> tempfile::TempDir {
    let handed = tempfile::tempdir().expect("a folder of credentials");
    let keys = cvn_wallet::keys::KeyFile {
        rounds: 2,
        ..cvn_wallet::keys::KeyFile::in_folder(handed.path(), &cvn_core::recovery::PasswordLock)
    };
    keys.save(&world.private_key, SAVED_KEY_PASSWORD.as_bytes(), &|| {
        Some([9; 32])
    })
    .expect("the pool's key saved");
    private_file(
        &handed.path().join("password"),
        &format!("{SAVED_KEY_PASSWORD}\n"),
    );
    let pay_key = world.folder.path().join("pay_port.key");
    std::fs::copy(&pay_key, handed.path().join("pay_port.key")).expect("a copy of the key");
    std::fs::remove_file(&pay_key).expect("the key taken out of the command's folder");
    assert!(!world.folder.path().join("wallet_key.json").exists());
    handed
}

// The third round of outside review, part R11, decided by Nikola on
// 15 December 2026: the paying service runs as a passing user systemd makes
// for it (DynamicUser=yes), and systemd hands it the pool's saved key, its
// password and the pool's key for the port in a folder of their own
// (LoadCredential=), named in CREDENTIALS_DIRECTORY. With no flag, the
// command reads all three from there, and a password read from a file
// there is a run by a timer: nothing is typed, and no YES is asked for.
// The Go program reads none of them from there.
#[test]
fn the_paying_command_reads_its_files_from_the_folder_systemd_hands_it() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let handed = handed_folder(&world);

    let (answer, screen) = world.command_handed(&[], "", handed.path());
    assert_eq!(answer, 0, "{screen}");
    assert!(
        screen.contains(&format!(
            " Files not named on the command line are read from {}, the folder systemd hands this command (CREDENTIALS_DIRECTORY).\n",
            handed.path().display()
        )),
        "{screen}"
    );
    assert!(!screen.contains("Type YES"), "{screen}");
    assert!(!screen.contains("not shown while typing"), "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    assert!(screen.contains(" All sent. "), "{screen}");
    assert_eq!(
        world.pool.record.payment(1).expect("the payment").state,
        PaymentState::Sent
    );
}

// The same: a flag names a file all the same, and the file it names is read
// in place of the one in the folder systemd hands the command.
#[test]
fn a_flag_names_a_file_in_place_of_the_one_systemd_hands_the_paying_command() {
    let owing = || {
        let world = PayingPool::serving();
        let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
        assert_eq!(miner.submit(100), None);
        world.mine_to(&mut miner, 1 + DEPTH);
        let handed = handed_folder(&world);
        (world, handed, tempfile::tempdir().expect("another folder"))
    };

    // The pool's key for the port, named by --pay-key-file: the one in the
    // folder handed is not the pool's, and is not read.
    let (world, handed, elsewhere) = owing();
    let named_key = elsewhere.path().join("the pool's pay key");
    std::fs::copy(handed.path().join("pay_port.key"), &named_key).expect("a copy");
    private_file(
        &handed.path().join("pay_port.key"),
        &format!("{}\n", "ab".repeat(32)),
    );
    let (answer, screen) = world.command_handed(
        &["--pay-key-file", named_key.to_str().expect("a path")],
        "",
        handed.path(),
    );
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    assert!(!screen.contains("Type YES"), "{screen}");

    // The password, named by --password-file: the one in the folder handed
    // does not open the saved key, and is not read.
    let (world, handed, elsewhere) = owing();
    let named_password = elsewhere.path().join("the pool's password");
    private_file(&named_password, &format!("{SAVED_KEY_PASSWORD}\n"));
    private_file(&handed.path().join("password"), "not the password\n");
    let (answer, screen) = world.command_handed(
        &["--password-file", named_password.to_str().expect("a path")],
        "",
        handed.path(),
    );
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    assert!(!screen.contains("Type YES"), "{screen}");

    // Without the flag, the password in the folder handed is read: it does
    // not open the key, and nothing is signed.
    let (world, handed, _) = owing();
    private_file(&handed.path().join("password"), "not the password\n");
    let (answer, screen) = world.command_handed(&[], "", handed.path());
    assert_eq!(answer, 1, "{screen}");
    assert!(!screen.contains("✅"), "{screen}");
    assert_eq!(world.pool.record.payment(1), None, "{screen}");
}

// The same: what CREDENTIALS_DIRECTORY names is used only if it is a folder.
// Anything else is said and passed over, and the command does as it does
// without it.
#[test]
fn a_credentials_directory_that_is_no_folder_is_passed_over_and_said() {
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let nothing = world.folder.path().join("no such folder");

    let (answer, screen) =
        world.command_handed(&[], &format!("{}\nYES\n", world.private_key), &nothing);
    assert_eq!(answer, 0, "{screen}");
    assert!(
        screen.contains(&format!(
            "⚠️ CREDENTIALS_DIRECTORY names {}, which is not a folder. It is passed over.\n",
            nothing.display()
        )),
        "{screen}"
    );
    assert!(
        screen.contains(" Type YES to sign and send them: "),
        "{screen}"
    );
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
}

// The third round of outside review, part R11, P-04, for the files systemd
// hands the command, as Nikola decided on 15 December 2026. systemd gives
// the passing user its copies through an ACL where it can, and such a file
// reads 0440 though nobody else may read it. In a folder systemd made for
// the command, under /run/credentials/ and giving nothing to others, the
// group may read a file it takes from there by default; nothing more. In
// any other folder such a file is its owner's alone, as a file named by a
// flag is.
#[test]
fn a_file_systemd_hands_the_paying_command_may_be_read_by_its_group_in_a_folder_systemd_made() {
    use cvn_node::start::pool_pay::{HandedFileOpen, handed_file_open_to};
    let systemds = std::path::Path::new("/run/credentials/cvn-pool-pay-devnet-rust.service");
    for folder_mode in [0o500, 0o550, 0o700, 0o750] {
        for file_mode in [0o400, 0o440, 0o600, 0o640, 0o410, 0o450] {
            assert_eq!(
                handed_file_open_to(systemds, folder_mode, file_mode),
                None,
                "{folder_mode:o} {file_mode:o}"
            );
        }
        for (file_mode, why) in [
            (0o444, HandedFileOpen::ToOthers),
            (0o404, HandedFileOpen::ToOthers),
            (0o402, HandedFileOpen::ToOthers),
            (0o401, HandedFileOpen::ToOthers),
            (0o666, HandedFileOpen::ToOthers),
            (0o460, HandedFileOpen::ToGroupWriting),
            (0o420, HandedFileOpen::ToGroupWriting),
            (0o660, HandedFileOpen::ToGroupWriting),
        ] {
            assert_eq!(
                handed_file_open_to(systemds, folder_mode, file_mode),
                Some(why),
                "{folder_mode:o} {file_mode:o}"
            );
        }
    }
    // A folder that gives anything to others, one elsewhere, /run/credentials
    // itself, and one whose name only begins the same, are not systemd's:
    // the group may not read a file there. Anything to others includes the
    // right to read or write in the folder without the right to enter it
    // (the fourth round of outside review, part R16, F-9).
    for (folder, folder_mode) in [
        ("/run/credentials/cvn-pool-pay-devnet-rust.service", 0o501),
        ("/run/credentials/cvn-pool-pay-devnet-rust.service", 0o502),
        ("/run/credentials/cvn-pool-pay-devnet-rust.service", 0o504),
        ("/run/credentials/cvn-pool-pay-devnet-rust.service", 0o506),
        ("/run/credentials/cvn-pool-pay-devnet-rust.service", 0o555),
        ("/run/credentials/cvn-pool-pay-devnet-rust.service", 0o707),
        ("/tmp/cvn-pool-pay-devnet-rust.service", 0o500),
        ("/run/credentials", 0o500),
        ("/run/credentials-not/x", 0o500),
        ("/run/x", 0o500),
        ("run/credentials/x", 0o500),
    ] {
        let folder = std::path::Path::new(folder);
        for file_mode in [0o440, 0o640, 0o410] {
            assert_eq!(
                handed_file_open_to(folder, folder_mode, file_mode),
                Some(HandedFileOpen::NotSystemdsFolder),
                "{} {folder_mode:o} {file_mode:o}",
                folder.display()
            );
        }
        assert_eq!(handed_file_open_to(folder, folder_mode, 0o400), None);
        assert_eq!(handed_file_open_to(folder, folder_mode, 0o600), None);
        assert_eq!(
            handed_file_open_to(folder, folder_mode, 0o444),
            Some(HandedFileOpen::ToOthers)
        );
        assert_eq!(
            handed_file_open_to(folder, folder_mode, 0o460),
            Some(HandedFileOpen::ToGroupWriting)
        );
    }
}

// The same, through the command, on a machine that writes permissions as
// Linux does. The folder of a test is not systemd's, so a file its group may
// read is not used there, and the command says which rule it broke. A file
// named by a flag is held as before.
#[cfg(unix)]
#[test]
fn a_file_handed_by_systemd_that_others_may_read_is_not_used_and_the_rule_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let handed = handed_folder(&world);
    let folder = handed.path().display();
    let set = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("permissions")
    };
    let password = handed.path().join("password");
    let shown = password.display();
    for (mode, said) in [
        (
            0o440,
            format!(
                "❌ {shown} may be read by its group (its permissions are 0440), and {folder} is not a folder systemd made for this command: one under /run/credentials/ that gives nothing to other users. There it must be its owner's alone. Nothing was read from it.\n"
            ),
        ),
        (
            0o640,
            format!(
                "❌ {shown} may be read by its group (its permissions are 0640), and {folder} is not a folder systemd made for this command: one under /run/credentials/ that gives nothing to other users. There it must be its owner's alone. Nothing was read from it.\n"
            ),
        ),
        (
            0o604,
            format!(
                "❌ {shown} may be read or written by users of this machine other than its owner and its group (its permissions are 0604). Nothing was read from it.\n"
            ),
        ),
        (
            0o620,
            format!(
                "❌ {shown} may be written by its group (its permissions are 0620). Nothing was read from it.\n"
            ),
        ),
    ] {
        set(&password, mode);
        let (answer, screen) = world.command_handed(&[], "", handed.path());
        assert_eq!(answer, 1, "{screen}");
        assert!(screen.contains(&said), "{screen}\n\nwanted:\n{said}");
        assert_eq!(world.pool.record.payment(1), None, "{screen}");
    }
    set(&password, 0o600);

    let key = handed.path().join("pay_port.key");
    set(&key, 0o440);
    let (answer, screen) = world.command_handed(&[], "", handed.path());
    assert_eq!(answer, 1, "{screen}");
    let said = format!(
        "❌ {} may be read by its group (its permissions are 0440), and {folder} is not a folder systemd made for this command: one under /run/credentials/ that gives nothing to other users. There it must be its owner's alone. Nothing was read from it.\n",
        key.display()
    );
    assert!(screen.contains(&said), "{screen}\n\nwanted:\n{said}");
    assert_eq!(world.pool.record.payment(1), None, "{screen}");
    set(&key, 0o600);

    // Named by a flag, a file is its owner's alone wherever it is, and is
    // refused as before.
    let elsewhere = tempfile::tempdir().expect("another folder");
    let named = elsewhere.path().join("the pool's password");
    std::fs::write(&named, format!("{SAVED_KEY_PASSWORD}\n")).expect("a file");
    set(&named, 0o440);
    let named = named.to_str().expect("a path");
    let (answer, screen) = world.command_handed(&["--password-file", named], "", handed.path());
    assert_eq!(answer, 1, "{screen}");
    assert!(
        screen.contains(&format!(
            "❌ {named} can be read by other users of this machine (its permissions are 0440).\n   It opens the pool's key. Make it readable by its owner alone and try again:  chmod 600 {named}\n"
        )),
        "{screen}"
    );

    // Its owner's alone, it pays.
    let (answer, screen) = world.command_handed(&[], "", handed.path());
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
}

// The fourth round of outside review, part R16, F-5. The folder systemd
// hands the command is judged by its path with every link in it followed,
// and the files are read through that same path, not through the name
// CREDENTIALS_DIRECTORY gives: a name that comes to stand for another
// folder after the judging does not have the command read from a folder
// nobody judged. Here the name is a link, turned to another folder the
// moment the command has said which folder it reads from, after it has
// looked at it. That other folder holds a password that does not open the
// saved key, and neither the saved key nor the pool's key for the port.
#[cfg(unix)]
#[test]
fn the_files_systemd_hands_the_paying_command_are_read_from_the_folder_it_judged() {
    /// What the command says, kept; and once it has said which folder it
    /// reads from, the name is turned to stand for the other folder.
    struct Turning {
        kept: Kept,
        name: std::path::PathBuf,
        to: std::path::PathBuf,
        turned: bool,
    }
    impl std::io::Write for Turning {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let written = std::io::Write::write(&mut self.kept, bytes)?;
            if !self.turned
                && self
                    .kept
                    .text()
                    .contains(" Files not named on the command line are read from ")
            {
                std::fs::remove_file(&self.name).expect("the link taken away");
                std::os::unix::fs::symlink(&self.to, &self.name).expect("the link turned");
                self.turned = true;
            }
            Ok(written)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let world = PayingPool::serving();
    let mut miner = Miner::logged_in(&world.pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let judged = handed_folder(&world);
    let other = tempfile::tempdir().expect("another folder");
    private_file(&other.path().join("password"), "not the password\n");
    let links = tempfile::tempdir().expect("a folder for the name");
    let name = links.path().join("credentials");
    std::os::unix::fs::symlink(judged.path(), &name).expect("a link to the folder handed");

    let screen = Kept::new();
    let named = name.to_str().expect("a path").to_string();
    let getenv = move |setting: &str| match setting {
        "CREDENTIALS_DIRECTORY" => named.clone(),
        _ => String::new(),
    };
    let network = world.pool.node.keeper.network().clone();
    let answer = world.command_speaking_to(
        &[],
        "",
        &OverHttp,
        &network,
        &world.serving.address().to_string(),
        &fresh_numbers(),
        &getenv,
        Box::new(Turning {
            kept: screen.clone(),
            name: name.clone(),
            to: other.path().to_path_buf(),
            turned: false,
        }),
    );
    let screen = screen.text();
    assert_eq!(
        std::fs::read_link(&name).expect("the link"),
        other.path(),
        "{screen}"
    );
    assert_eq!(answer, 0, "{screen}");
    assert!(screen.contains(" ✅ Payment 1 sent: "), "{screen}");
    assert_eq!(
        world.pool.record.payment(1).expect("the payment").state,
        PaymentState::Sent
    );
}

// ---------------------------------------------------------------------------
// The pool's pages
// ---------------------------------------------------------------------------

use cvn_node::pages::Pages;
use cvn_node::pool_page::{LOGO, PoolPages, PoolShown, pool_name_for};
use cvn_node::races::Races;
use cvn_node::start::pool_mine::{
    PoolAccount, pool_account_at, pool_facts_problem, pool_miner_report, read_pool_facts,
};
use cvn_node::web::Response;

/// The port the pool's pages say miners connect to, in these tests.
const WORK_PORT: i64 = 28083;

/// The node's pages, with the pool's among them.
fn pages_of(pool: &Pool, pools_address: &str, depth: i64, shares: ShareSettings) -> Pages {
    let pages = Pages::new(
        Arc::clone(&pool.node.keeper),
        Arc::new(Races::new()),
        Vec::new(),
        Box::new(|| None),
    );
    pages.set_pool(Arc::new(pool_pages_of(pool, pools_address, depth, shares)));
    pages
}

fn pool_pages_of(pool: &Pool, pools_address: &str, depth: i64, shares: ShareSettings) -> PoolPages {
    PoolPages::new(PoolShown {
        record: Arc::clone(&pool.record),
        keeper: Arc::clone(&pool.node.keeper),
        switches: Arc::clone(&pool.switches),
        working: pool.server.miners_working(),
        pools_address: pools_address.to_string(),
        work_port: WORK_PORT,
        depth,
        paying: Settings::default(),
        shares,
    })
}

fn page_asked_as(pages: &Pages, method: &str, target: &str, host: &str) -> Response {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let request = request_from_bytes(raw.as_bytes(), "203.0.113.9:40000").expect("a request");
    pages.answer(&request, &mut BodyInMemory(Vec::new()))
}

fn page(pages: &Pages, target: &str) -> Response {
    page_asked_as(pages, "GET", target, "pool.example.org:28081")
}

fn text_of(response: &Response) -> String {
    String::from_utf8_lossy(&response.body).into_owned()
}

fn header_of(response: &Response, name: &str) -> String {
    String::from_utf8_lossy(response.header(name).unwrap_or_default()).into_owned()
}

fn json_of(response: &Response) -> Value {
    serde_json::from_slice(&response.body)
        .unwrap_or_else(|error| panic!("{error}: {}", text_of(response)))
}

/// Anna does a quarter of the work and Bert the rest, and Anna finds
/// block 1, which pays both of them itself. The answer that was the block
/// is a share of Anna's too, so of the work since she has two parts in
/// five. Both miners stay connected for as long as they are held.
fn a_pool_with_one_block() -> (Pool, String, String, [Miner; 2]) {
    let pool = Pool::serving();
    let (anna, bert) = (address_of("anna"), address_of("bert"));
    let mut first = Miner::logged_in(&pool, &anna);
    assert_eq!(first.submit(100), None);
    let mut second = Miner::logged_in(&pool, &bert);
    for nonce in [100, 101, 102] {
        assert_eq!(second.submit(nonce), None);
    }
    first.fresh_work();
    assert_eq!(first.submit(1_000), None);
    assert!(until(|| pool.height() == 1, Duration::from_secs(5)));
    (pool, anna, bert, [first, second])
}

// Go: `readPoolPage` and the `/pool.json` of `addPoolPages`. The names and
// their order are the Go program's, so that what reads a Go pool's page
// reads this one.
#[test]
fn the_pools_page_for_programs_gives_the_record_in_figures() {
    let (pool, anna, bert, _miners) = a_pool_with_one_block();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let total: i64 = reward_of(&pool, 1).iter().map(|(_, units)| units).sum();

    let answer = page(&pages, "/pool.json");
    assert_eq!(answer.status, 200);
    assert_eq!(header_of(&answer, "Content-Type"), "application/json");
    assert_eq!(header_of(&answer, "Access-Control-Allow-Origin"), "*");
    let body = text_of(&answer);
    assert!(
        body.starts_with(&format!(
            "{{\"network\":\"devnet\",\"pool_address\":\"{}\",\"fee_percent\":0,\"work_port\":{WORK_PORT},\"window_blocks\":2,\"share_seconds\":30,\"height\":1,\"network_difficulty\":",
            pools_address()
        )),
        "{body}"
    );
    assert!(body.ends_with("}\n"), "{body}");
    let said = json_of(&answer);
    for (name, figure) in [
        ("miners_connected", 2),
        ("blocks_found", 1),
        ("blocks_waiting", 1),
        ("blocks_confirmed", 0),
        ("blocks_lost", 0),
        ("confirm_blocks", 7),
        ("owed_units", 0),
        ("in_block_units", 0),
        ("in_block_waiting_units", total),
        ("pay_any_amount_after_hours", 12),
        ("payments_settled", 0),
        ("transfers_not_in_record", 0),
        ("window_work", 5 * ASKED),
        ("addresses_not_shown", 0),
        ("time", support::NOW),
    ] {
        assert_eq!(said[name], figure, "{name} in {body}");
    }
    for (name, text) in [
        ("minimum_payment", "1"),
        ("payment_fee", "0.001"),
        ("smallest_payment", "0.002"),
        ("in_block_floor", "0.01"),
        ("owed", "0"),
    ] {
        assert_eq!(said[name], text, "{name} in {body}");
    }
    assert_eq!(
        said["in_block_waiting"],
        cvn_core::amount::format_units(total)
    );

    // The block, still waiting, and who it paid.
    let block = &said["blocks"][0];
    assert_eq!(block["height"], 1);
    assert_eq!(block["finder"], anna.as_str());
    assert_eq!(block["state"], "waiting");
    assert_eq!(block["counts_at_height"], 8);
    assert_eq!(block["reward_units"], total);
    assert_eq!(block["parts"][0]["address"], bert.as_str());
    assert_eq!(block["parts"][0]["units"], total - total / 4);
    assert_eq!(block["parts"][0]["in_block"], true);
    assert_eq!(block["parts"][1]["address"], anna.as_str());

    // The miners, most work first.
    let first = &said["addresses"][0];
    assert_eq!(first["address"], bert.as_str());
    assert_eq!(first["window_work"], 3 * ASKED);
    assert_eq!(first["window_percent"], 60);
    assert_eq!(first["last_share"], support::NOW);
    assert_eq!(first["in_block_waiting_units"], total - total / 4);
    assert_eq!(said["addresses"][1]["window_percent"], 40);

    // A list with nothing in it is a list (the Go program writes `null`,
    // number 157 in `PARITY.md`).
    assert!(body.contains("\"payments\":[]"), "{body}");
}

// Go: the `?address=` of `/pool.json`, which answers for one address
// whether or not the page has room to list it.
#[test]
fn the_pools_page_answers_for_one_address() {
    let (pool, anna, _, _miners) = a_pool_with_one_block();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let total: i64 = reward_of(&pool, 1).iter().map(|(_, units)| units).sum();

    let answer = page(&pages, &format!("/pool.json?address={anna}"));
    assert_eq!(answer.status, 200);
    let body = text_of(&answer);
    assert!(
        body.starts_with(&format!(
            "{{\"address\":\"{anna}\",\"window_work\":200,\"window_percent\":40,\"last_share\":"
        )),
        "{body}"
    );
    let said = json_of(&answer);
    assert_eq!(said["in_block_waiting_units"], total / 4);
    assert_eq!(said["in_block_units"], 0);
    assert_eq!(said["owed_units"], 0);
    // The Go program always answers nought here (number 158).
    assert_eq!(said["last_share"], support::NOW, "{body}");

    // An address the pool has never heard of has nothing, and is no fault.
    let nobody = page(
        &pages,
        &format!("/pool.json?address={}", address_of("nobody")),
    );
    assert_eq!(nobody.status, 200);
    assert_eq!(json_of(&nobody)["window_work"], 0);
    assert_eq!(json_of(&nobody)["last_share"], 0);

    let refused = page(&pages, "/pool.json?address=CVN_nonsense");
    assert_eq!(refused.status, 400);
    assert_eq!(
        text_of(&refused),
        "{\"error\":\"that is not a CVN wallet address\"}\n"
    );
}

// Go: the `/pool` of `addPoolPages` and `poolPageTemplate`. The emblem is
// this program's own.
#[test]
fn the_pools_page_for_people_shows_the_emblem_the_figures_and_how_to_mine_here() {
    let (pool, anna, bert, _miners) = a_pool_with_one_block();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());

    let answer = page(&pages, "/pool");
    assert_eq!(answer.status, 200);
    assert_eq!(
        header_of(&answer, "Content-Type"),
        "text/html; charset=utf-8"
    );
    assert_eq!(header_of(&answer, "X-Content-Type-Options"), "nosniff");
    // No script, and nothing from anywhere else: the emblem is the pool's
    // own.
    assert_eq!(
        header_of(&answer, "Content-Security-Policy"),
        "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    let body = text_of(&answer);
    assert!(body.starts_with("<!doctype html>\n"), "{body}");
    assert!(body.ends_with("</html>\n"), "{body}");
    assert!(!body.contains("<script"), "{body}");
    for part in [
        "<title>CVN pool (devnet)</title>",
        "<link rel=\"icon\" type=\"image/png\" href=\"pool/logo.png\">",
        "<img src=\"pool/logo.png\" width=\"56\" height=\"56\" alt=\"Covenant Standard emblem\">",
        "<h1>CVN pool</h1>",
        "Network: <b>devnet</b>. This pool takes no fee.",
        "counted back over the work of 2 blocks.",
        "each part of 0.01 CVN or more is paid in the block",
        "A block has room for 50 addresses.",
        "owed 1 CVN or more",
        "not been paid in the last 12 hours",
        "0.002 CVN or more",
        "a fee of 0.001 CVN",
        "once 7 more blocks stand on it",
        "<tr><th>Miners connected</th><td>2</td></tr>",
        "<tr><th>Blocks found</th><td>1 (0 count, 1 waiting, 0 lost)</td></tr>",
        "<tr><th>Chain height</th><td>1</td></tr>",
        "--pool-mine pool.example.org</code>",
        "xmrig -o pool.example.org:28083 -u CVN_YOUR_ADDRESS -a rx/0 --keepalive</code>",
        // The Go program writes "100 deep" whatever the pool's own figure
        // is (number 159).
        "blocks not yet 7 deep",
        "<td>waiting until #8</td>",
        "<summary>2 address(es)</summary>",
        ", paid in the block</div>",
        "<p class=\"quiet\">None yet.</p>",
        "<a href=\"pool.json\">pool.json</a>",
    ] {
        assert!(body.contains(part), "the page lacks {part:?}:\n{body}");
    }
    assert!(
        body.contains(&format!(
            "<td><code>{bert}</code></td><td class=\"n\">300</td><td class=\"n\">60.00%</td>"
        )),
        "{body}"
    );
    assert!(body.contains(&format!("<code>{anna}</code>")), "{body}");

    // Reached by number, the commands give the number.
    let by_number = text_of(&page_asked_as(&pages, "GET", "/pool", "203.0.113.5:28081"));
    assert!(by_number.contains("--pool-mine 203.0.113.5</code>"));
    // A number of the long kind goes in brackets where a port follows it.
    // The Go program writes `xmrig -o 2001:db8::5:28083` (number 160).
    let long = text_of(&page_asked_as(
        &pages,
        "GET",
        "/pool",
        "[2001:db8::5]:28081",
    ));
    assert!(long.contains("--pool-mine 2001:db8::5</code>"), "{long}");
    assert!(long.contains("xmrig -o [2001:db8::5]:28083 "), "{long}");
    // A name that is not one is not repeated on the page.
    for host in [
        "pool_example:28081",
        "-pool.example.org",
        "256.1.1.1",
        "a'b",
    ] {
        let body = text_of(&page_asked_as(&pages, "GET", "/pool", host));
        assert!(body.contains("--pool-mine THIS-POOL</code>"), "{host}");
        assert!(body.contains("xmrig -o THIS-POOL:28083 "), "{host}");
    }
    // And one that could do harm on a page never reaches it: the node
    // refuses the request at the door.
    for host in ["<script>alert(1)</script>", "pool example", "a b:28081"] {
        let raw = format!("GET /pool HTTP/1.1\r\nHost: {host}\r\n\r\n");
        assert!(
            request_from_bytes(raw.as_bytes(), "203.0.113.9:40000").is_err(),
            "{host}"
        );
    }
}

// Go: `poolNameFor`.
#[test]
fn the_name_on_the_page_is_the_one_the_visitor_came_by_if_it_is_plainly_a_name() {
    for (host, bare, with_port) in [
        (
            "pool.example.org:28081",
            "pool.example.org",
            "pool.example.org:28083",
        ),
        (
            "pool.example.org",
            "pool.example.org",
            "pool.example.org:28083",
        ),
        ("203.0.113.5:28081", "203.0.113.5", "203.0.113.5:28083"),
        ("[::1]:28081", "::1", "[::1]:28083"),
        ("[::1]", "::1", "[::1]:28083"),
        ("", "THIS-POOL", "THIS-POOL:28083"),
        ("-pool.example.org", "THIS-POOL", "THIS-POOL:28083"),
        ("pool_example", "THIS-POOL", "THIS-POOL:28083"),
    ] {
        let name = pool_name_for(host);
        assert_eq!(name.bare, bare, "{host:?}");
        assert_eq!(name.with_port(28083), with_port, "{host:?}");
    }
}

// The emblem is a page of the pool's own: a small picture that a browser
// may keep for a day. The Go program's page has none.
#[test]
fn the_pool_serves_its_emblem_and_a_node_that_is_no_pool_does_not() {
    let pool = Pool::serving();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let answer = page(&pages, "/pool/logo.png");
    assert_eq!(answer.status, 200);
    assert_eq!(header_of(&answer, "Content-Type"), "image/png");
    assert_eq!(header_of(&answer, "Cache-Control"), "public, max-age=86400");
    assert_eq!(header_of(&answer, "X-Content-Type-Options"), "nosniff");
    assert_eq!(answer.body, LOGO);
    assert!(LOGO.starts_with(b"\x89PNG\r\n\x1a\n"));
    // 128 dots each way, and small enough to send with every first visit.
    assert_eq!(&LOGO[16..24], &[0, 0, 0, 128, 0, 0, 0, 128]);
    assert!(LOGO.len() < 40_000);

    // A node that is no pool answers as for any page it does not have.
    let plain = Pages::new(
        Arc::clone(&pool.node.keeper),
        Arc::new(Races::new()),
        Vec::new(),
        Box::new(|| None),
    );
    let (emblem, nothing) = (page(&plain, "/pool/logo.png"), page(&plain, "/nothing.png"));
    assert_eq!(emblem.status, nothing.status);
    assert_eq!(emblem.body, nothing.body);
    assert_eq!(page(&plain, "/pool").status, 404);
    assert_eq!(
        text_of(&page(&plain, "/pool.json")),
        "{\"error\":\"this node is not a pool\"}\n"
    );
}

// A pool begins to take miners only once it has caught up with the
// network, and until then its node answered as one that is no pool at all
// (seen on Chicago, 11 December 2026). It says that it is starting (number
// 163 in `PARITY.md`).
#[test]
fn a_pool_that_is_still_catching_up_says_so_and_not_that_it_is_no_pool() {
    let (pool, pools_address, _, _) = a_pool_with_one_block();
    let pages = Pages::new(
        Arc::clone(&pool.node.keeper),
        Arc::new(Races::new()),
        Vec::new(),
        Box::new(|| None),
    );
    pages.expect_pool();

    let figures = page(&pages, "/pool.json");
    assert_eq!(figures.status, 503);
    assert_eq!(
        text_of(&figures),
        "{\"error\":\"this pool is starting: it is catching up with the network\"}\n"
    );
    let for_a_person = page(&pages, "/pool");
    assert_eq!(for_a_person.status, 503);
    assert_eq!(
        text_of(&for_a_person),
        "This pool is starting: it is catching up with the network.\n"
    );
    // Asked for one address it says the same, and not that the address
    // is owed nothing.
    let one = page(&pages, &format!("/pool.json?address={pools_address}"));
    assert_eq!(one.status, 503);
    // The emblem is as on a node with no pool until the pool is there.
    let (emblem, nothing) = (page(&pages, "/pool/logo.png"), page(&pages, "/nothing.png"));
    assert_eq!(emblem.status, nothing.status);

    // Once the pool has started its pages are a pool's.
    let started = pages_of(&pool, &pools_address, 100, ShareSettings::default());
    started.expect_pool();
    assert_eq!(page(&started, "/pool.json").status, 200);
    assert_eq!(page(&started, "/pool").status, 200);
}

// `endpoint_spec.md` of 2 December 2026, part C (`PORTING.md`, wanted
// number 13): sites that list pools read a pool by a handful of common
// names, and a pool whose names are its own needs a reader written for it.
// The Go program has no such page.
#[test]
fn the_pools_figures_are_given_under_the_names_trackers_read() {
    let (pool, _anna, _bert, _miners) = a_pool_with_one_block();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let answer = page(&pages, "/pool/stats.json");
    assert_eq!(answer.status, 200);
    assert_eq!(header_of(&answer, "Content-Type"), "application/json");
    assert_eq!(header_of(&answer, "Access-Control-Allow-Origin"), "*");
    let body = text_of(&answer);
    assert!(
        body.starts_with(&format!(
            "{{\"coin\":\"CVN\",\"algo\":\"RandomX (CVN settings)\",\"network\":\"devnet\",\"pool_name\":\"pool.example.org\",\"stratum_host\":\"pool.example.org\",\"stratum_port\":{WORK_PORT},\"hashrate\":"
        )),
        "{body}"
    );
    assert!(body.ends_with("}\n"), "{body}");
    let said = json_of(&answer);
    // The same figures as the pool's own page for programs gives.
    let whole = json_of(&page(&pages, "/pool.json"));
    assert_eq!(said["hashrate"], whole["speed_hashes_per_second"]);
    assert_eq!(said["workers"], 2);
    assert_eq!(said["fee"], 0);
    // An amount twice: as a number of CVN, and in whole units.
    assert_eq!(said["min_pay"], 1);
    assert_eq!(said["min_pay_units"], 100_000_000);
    assert_eq!(said["network_difficulty"], whole["network_difficulty"]);
    assert_eq!(said["height"], 1);
    assert_eq!(said["last_block"], 1);
    assert_eq!(said["last_block_time"], whole["blocks"][0]["time"]);
    assert_eq!(said["time"], support::NOW);
    // One block is too few to tell the network's speed by.
    assert_eq!(said["network_hashrate"], 0);
    // Nothing of the machine that answers, and no address: only what is
    // named here.
    let mut names: Vec<&str> = said
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    let mut wanted = vec![
        "coin",
        "algo",
        "network",
        "pool_name",
        "stratum_host",
        "stratum_port",
        "hashrate",
        "workers",
        "fee",
        "min_pay",
        "min_pay_units",
        "network_difficulty",
        "network_hashrate",
        "height",
        "last_block",
        "last_block_time",
        "time",
    ];
    wanted.sort_unstable();
    names.sort_unstable();
    assert_eq!(names, wanted);

    // A pool that has found no block names none, and one reached by
    // nothing that is plainly a name gives no name.
    let fresh = Pool::serving();
    let pages = pages_of(&fresh, &pools_address(), 7, share_settings());
    let said = json_of(&page_asked_as(&pages, "GET", "/pool/stats.json", ""));
    assert_eq!(said["last_block"], 0);
    assert_eq!(said["last_block_time"], 0);
    assert_eq!(said["height"], 0);
    assert_eq!(said["workers"], 0);
    assert_eq!(said["pool_name"], "");
    assert_eq!(said["stratum_host"], "");

    // A node that is no pool, and a pool that is still starting, answer
    // as they do for the pool's own figures.
    let plain = Pages::new(
        Arc::clone(&fresh.node.keeper),
        Arc::new(Races::new()),
        Vec::new(),
        Box::new(|| None),
    );
    let (stats, figures) = (page(&plain, "/pool/stats.json"), page(&plain, "/pool.json"));
    assert_eq!(stats.status, 404);
    assert_eq!(text_of(&stats), text_of(&figures));
    plain.expect_pool();
    let (stats, figures) = (page(&plain, "/pool/stats.json"), page(&plain, "/pool.json"));
    assert_eq!(stats.status, 503);
    assert_eq!(text_of(&stats), text_of(&figures));
}

// The network's speed is worked out as the explorer works it out
// (`endpoint_spec.md`, A2), so that the two never give two figures: the
// difficulties of the last 120 blocks added up, but the oldest's, over the
// seconds between the first and the last of them. The oldest block's work
// was done before its date, which is where the time begins: counting it
// gave a figure too high by half for three blocks (the third round of
// outside review, part R13, N-06).
#[test]
fn the_networks_speed_is_the_work_of_the_last_blocks_over_the_time_they_took() {
    use cvn_node::pool_page::{SPEED_BLOCKS, network_speed};
    assert_eq!(SPEED_BLOCKS, 120);
    // Newest first: a difficulty and a date. Two blocks of 900 hashes
    // were found in the 90 seconds after the oldest.
    assert_eq!(
        network_speed(&[(900, 1_090), (900, 1_045), (900, 1_000)]),
        20
    );
    assert_eq!(network_speed(&[(1_000, 2_007), (500, 2_000)]), 142);
    // Blocks found steadily, one of 4,500 hashes every 45 seconds, are a
    // hundred hashes a second however many of them are looked at.
    for blocks in [2, 3, 120] {
        let steady: Vec<(i64, i64)> = (0..blocks)
            .rev()
            .map(|block| (4_500, 1_000 + 45 * block))
            .collect();
        assert_eq!(network_speed(&steady), 100, "{blocks}");
    }
    // Too few blocks, and blocks that took no time or less.
    assert_eq!(network_speed(&[]), 0);
    assert_eq!(network_speed(&[(900, 1_000)]), 0);
    assert_eq!(network_speed(&[(900, 1_000), (900, 1_000)]), 0);
    assert_eq!(network_speed(&[(900, 1_000), (900, 1_045)]), 0);
    // Figures too large for one number's room are added up all the same.
    assert_eq!(
        network_speed(&[(i64::MAX, 1_002), (i64::MAX, 1_001), (i64::MAX, 1_000)]),
        i64::MAX
    );
}

// The pool's pages only read. The Go program answers `POST /pool.json` like
// `GET /pool.json` (number 74 in `PARITY.md`).
#[test]
fn the_pools_pages_are_only_read() {
    let pool = Pool::serving();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    for target in ["/pool.json", "/pool", "/pool/logo.png", "/pool/stats.json"] {
        for method in ["POST", "PUT", "DELETE"] {
            let refused = page_asked_as(&pages, method, target, "pool.example.org");
            assert_eq!(refused.status, 405, "{method} {target}");
            assert_eq!(
                header_of(&refused, "Allow"),
                "GET, HEAD",
                "{method} {target}"
            );
            assert!(refused.body.is_empty(), "{method} {target}");
        }
        assert_eq!(
            page_asked_as(&pages, "HEAD", target, "pool.example.org").status,
            200
        );
    }
}

// Go: `currentPoolPage`, "taken at most every few seconds, however often
// they are asked for".
#[test]
fn the_record_is_read_for_the_page_at_most_every_few_seconds() {
    let pool = Pool::serving();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let work = |pages: &Pages| json_of(&page(pages, "/pool.json"))["window_work"].clone();
    assert_eq!(work(&pages), 0);
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    assert_eq!(miner.submit(100), None);
    assert_eq!(work(&pages), 0, "the reading of a moment ago is given");
    pool.node.clock.move_on(Duration::from_secs(4));
    assert_eq!(work(&pages), 0);
    pool.node.clock.move_on(Duration::from_secs(2));
    assert_eq!(work(&pages), ASKED);
}

// The third round of outside review, part R11, G-01: the page for one
// address read the record afresh at every request, holding it while it
// did, however often it was asked; and it set the address's work as it was
// then against the window of the reading of a moment ago, so that an
// address could be said to have more than all of the window.
#[test]
fn the_page_for_one_address_is_answered_from_the_reading_of_a_moment_ago() {
    let pool = Pool::serving();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let anna = address_of("anna");
    let of_anna = |pages: &Pages| {
        let said = json_of(&page(pages, &format!("/pool.json?address={anna}")));
        (said["window_work"].clone(), said["window_percent"].clone())
    };
    let mut miner = Miner::logged_in(&pool, &anna);
    assert_eq!(miner.submit(100), None);
    assert_eq!(of_anna(&pages), (ASKED.into(), 100.into()));
    assert_eq!(miner.submit(101), None);
    assert_eq!(
        of_anna(&pages),
        (ASKED.into(), 100.into()),
        "the reading of a moment ago is given"
    );
    pool.node.clock.move_on(Duration::from_secs(6));
    assert_eq!(of_anna(&pages), ((2 * ASKED).into(), 100.into()));
}

// The third round of outside review, part R11, G-02: the page for a person
// was written afresh at every request.
#[test]
fn the_page_for_a_person_is_written_once_for_each_reading_of_the_record() {
    let pool = Pool::serving();
    let pages = pool_pages_of(&pool, &pools_address(), 7, share_settings());
    let first = pages.html("pool.example.org");
    let other = pages.html("203.0.113.9:8080");
    assert_eq!(pages.html("pool.example.org"), first);
    assert_eq!(pages.pages_written(), 1);
    let text = String::from_utf8(other).expect("a page");
    assert!(
        text.contains("--pool-mine 203.0.113.9</code>") && text.contains("-o 203.0.113.9:28083 "),
        "the name it was reached by is the visitor's own"
    );
    assert!(!text.contains('\u{0}'));
    pool.node.clock.move_on(Duration::from_secs(6));
    pages.html("pool.example.org");
    assert_eq!(pages.pages_written(), 2);
}

// The same: the page said the addresses it had no room for were in
// pool.json, which has no room for them either.
#[test]
fn the_page_for_a_person_says_truly_where_the_addresses_it_cannot_list_are() {
    let pool = Pool::serving();
    let pages = pool_pages_of(&pool, &pools_address(), 7, share_settings());
    for number in 0..=cvn_node::pool_page::PAGE_ADDRESSES {
        pool.record
            .add_share(
                &address_of(&format!("miner {number}")),
                1,
                support::NOW,
                1_000_000,
            )
            .expect("a share");
    }
    let text = String::from_utf8(pages.html("pool.example.org")).expect("a page");
    assert!(!text.contains("more addresses are in"), "{text}");
    assert!(
        text.contains("<p class=\"quiet\">1 more address(es) are not listed here. <code>pool.json?address=</code> and an address gives any one of them.</p>"),
        "{text}"
    );
    let whole: Value = serde_json::from_slice(&pages.json()).expect("figures");
    assert_eq!(whole["addresses_not_shown"], 1);
}

// The same: a miner was counted as connected from the moment it logged in,
// whether it ever did any work or not.
#[test]
fn the_page_counts_the_miners_that_are_at_work() {
    let pool = Pool::serving();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let connected = |pages: &Pages| json_of(&page(pages, "/pool.json"))["miners_connected"].clone();
    let mut miner = Miner::logged_in(&pool, &address_of("anna"));
    let idle = Miner::logged_in(&pool, &address_of("bert"));
    assert_eq!(connected(&pages), 0);
    assert_eq!(miner.submit(100), None);
    pool.node.clock.move_on(Duration::from_secs(6));
    assert_eq!(connected(&pages), 1);
    drop((miner, idle));
    assert!(until(
        || pool.switches.external_miners.load(Ordering::SeqCst) == 0,
        Duration::from_secs(3)
    ));
    pool.node.clock.move_on(Duration::from_secs(6));
    assert_eq!(connected(&pages), 0);
}

// Go: `readPoolPage`, the payments, and what the pool's address holds.
#[test]
fn the_pools_page_shows_what_is_owed_and_the_payments() {
    let world = PayingPool::serving();
    let pool = &world.pool;
    let anna = address_of("anna");
    let pages = pages_of(
        pool,
        &world.node.pools_address,
        DEPTH,
        ShareSettings {
            in_block_floor_units: i64::MAX / 4,
            ..share_settings()
        },
    );
    let mut miner = Miner::logged_in(pool, &anna);
    assert_eq!(miner.submit(100), None);
    world.mine_to(&mut miner, 1 + DEPTH);
    let owed = reward_of(pool, 1)[0].1;
    cvn_pool::chain::settle(&pool.record, &world.node, DEPTH);

    let said = json_of(&page(&pages, "/pool.json"));
    assert_eq!(said["blocks_confirmed"], 1);
    assert_eq!(said["owed_units"], owed);
    assert_eq!(said["earned_units"], owed);
    assert_eq!(said["held_units"], owed * (1 + DEPTH));
    assert_eq!(said["addresses"][0]["owed_units"], owed);
    assert_eq!(
        said["blocks"][DEPTH as usize]["parts"][0]["in_block"],
        false
    );

    let (answer, screen) = world.pay_with(&world.private_key);
    assert_eq!(answer, 0, "{screen}");
    pool.node.clock.move_on(Duration::from_secs(6));
    let answer = page(&pages, "/pool.json");
    let said = json_of(&answer);
    let fee = Settings::default().payment_fee_units;
    assert_eq!(said["owed_units"], 0);
    assert_eq!(said["pending_units"], owed);
    let payment = &said["payments"][0];
    assert_eq!(payment["serial"], 1);
    assert_eq!(payment["state"], "sent");
    assert_eq!(payment["addresses"], 1);
    assert_eq!(payment["units"], owed);
    assert_eq!(payment["fee_units"], fee);
    assert_eq!(
        payment["tx_id"],
        pool.record.payment(1).expect("the payment").txid.as_str()
    );
    assert_eq!(
        payment["lines"].to_string(),
        format!(
            "[{{\"address\":\"{anna}\",\"debit\":{owed},\"receives\":{}}}]",
            owed - fee
        )
    );
    let body = text_of(&page(&pages, "/pool"));
    assert!(
        body.contains("<td class=\"n\">1</td><td>") && body.contains("</td><td>sent</td>"),
        "{body}"
    );
    assert!(body.contains(", owed</div>"), "{body}");
}

// ---------------------------------------------------------------------------
// A miner reads the pool's page
// ---------------------------------------------------------------------------

/// The way to a pool's pages without a wire between.
struct ToThePages<'a>(&'a Pages);

impl Web for ToThePages<'_> {
    fn get(&self, url: &str, _within: Duration, _at_most: u64) -> Option<Answer> {
        let target = url.strip_prefix("http://pool.example.org:28081")?;
        let answer = page(self.0, target);
        Some(Answer {
            status: answer.status,
            body: answer.body,
            whole: true,
        })
    }

    fn post_json(
        &self,
        _url: &str,
        _body: &[u8],
        _within: Duration,
        _at_most: u64,
    ) -> Result<Answer, String> {
        Err("nothing is handed to a pool's page".to_string())
    }
}

// Go: `TestAMinerReadsThePoolsPage`: what this program's miner reads is
// what this program's pool writes.
#[test]
fn a_miner_reads_the_pools_page() {
    let (pool, anna, _, _miners) = a_pool_with_one_block();
    let pages = pages_of(&pool, &pools_address(), 7, share_settings());
    let total: i64 = reward_of(&pool, 1).iter().map(|(_, units)| units).sum();
    let web = ToThePages(&pages);
    let at = "http://pool.example.org:28081";

    let facts = read_pool_facts(&web, at).expect("the pool's facts");
    assert_eq!(facts.network, "devnet");
    assert_eq!(facts.pool_address, pools_address());
    assert_eq!(
        (
            facts.fee_percent,
            facts.miners,
            facts.blocks_found,
            facts.confirm_blocks
        ),
        (0, 2, 1, 7)
    );
    assert_eq!(facts.minimum_payment, "1");
    assert_eq!(facts.smallest_payment, "0.002");
    assert_eq!(facts.pay_any_amount_after_hours, 12);
    assert_eq!(pool_facts_problem(&facts, "devnet"), None);
    assert!(
        pool_facts_problem(&facts, "mainnet").is_some_and(|problem| problem.contains("\"devnet\""))
    );

    let account = pool_account_at(&web, at, &anna).expect("anna's account at the pool");
    assert_eq!(
        account,
        PoolAccount {
            in_block_units: 0,
            in_block_waiting_units: total / 4,
            owed_units: 0,
            pending_units: 0,
            paid_units: 0,
        }
    );
    let line = pool_miner_report(
        &cvn_node::start::pool_mine::PoolMinerState::default(),
        Some(&account),
        Instant::now(),
    );
    assert!(line.contains("still waiting to be sure"), "{line}");
    assert_eq!(pool_account_at(&web, at, "not an address"), None);
}

// A run by the timer on a machine that gives no random numbers proves no
// request, and says so as the fault it is: it is not told as a pool that
// has not started yet, which a timer's run passes over (the third round of
// outside review, part R11, P-01).
#[test]
fn a_run_by_the_timer_on_a_machine_that_gives_no_random_numbers_says_so_and_fails() {
    let world = PayingPool::serving();
    let file = world.folder.path().join("the pool's key");
    std::fs::write(&file, format!("{}\n", world.private_key)).expect("a password file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("a file of the owner's alone");
    }
    let network = world.pool.node.keeper.network().clone();
    let at = world.serving.address().to_string();
    let none = || None;
    let (answer, screen) = world.command_with_numbers(
        &["--password-file", file.to_str().expect("a path")],
        "",
        &OverHttp,
        &network,
        &at,
        &none,
    );
    assert_ne!(answer, 0, "{screen}");
    assert!(
        screen.contains("❌ This machine gave no random numbers, and every request to the pool's node needs some. Nothing was signed."),
        "{screen}"
    );
    assert!(!screen.contains("not running yet"), "{screen}");
}
