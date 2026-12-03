//! The Go program's own tests of fetching Bitcoin's headers, translated
//! (the module is `cvn_net::bitcoin_peers`; the Go files are
//! `node/bitcoin_headers_test.go` and `node/anchor_wait_test.go`).
//!
//! | Go test                                           | Rust test                                             |
//! |---------------------------------------------------|-------------------------------------------------------|
//! | `TestHeadersComeFromTheBitcoinNetwork`            | `headers_come_from_the_bitcoin_network`               |
//! | `TestExplorersFillInWhenTheBitcoinNetworkDoesNot` | `explorers_fill_in_when_the_bitcoin_network_does_not` |
//! | `TestAnchorIsTakenOnlyWhenTwoExplorersAgree`      | `anchor_is_taken_only_when_two_explorers_agree`       |
//! | `TestAnchorLookupSurvivesExplorersBeingDown`      | `anchor_lookup_survives_explorers_being_down`         |
//!
//! Every assertion of the four Go tests is carried over. What could not be
//! carried over as it stands, and what stands in its place:
//!
//! - The Go tests change the program's variables (`bitcoinPeriodBlocks`,
//!   `bitcoinStart`, `findBitcoinPeers`, `anchorSources` and the rest) and
//!   put them back afterwards. Here Bitcoin's figures and starting block go
//!   into a `BitcoinSetting`, and the look-up of computers and the list of
//!   explorers belong to the test's own `BitcoinSources`, whose lists the
//!   test changes at the same places the Go tests assign the variables.
//! - The Go explorers are HTTP servers (`httptest`). Here an explorer is a
//!   function from a path to a status and a body, and `BitcoinSources::get`
//!   answers as `anchorGetUpTo` does with it: a status of 200 gives the body
//!   cut to the size asked and trimmed of blank space, anything else gives
//!   nothing. So the HTTP part of `anchorGetUpTo` is not exercised here;
//!   `fetching_by_hand.rs` tests `get_from_explorer` over a real connection
//!   on this machine.
//! - The computer on the Bitcoin network is played over TCP on 127.0.0.1, as
//!   the Go test plays it.
//! - `mineTestHeader` puts a random number where a block's transactions are
//!   summed up. Here a number counted up is put there. The first block is
//!   dated twenty hours before the machine's clock in Go; here before a
//!   moment fixed in the test, which the test's `now_unix` also gives the
//!   follower.
//! - `follower.peers` is `follower.connected()`, and `follower.chain.headerAt`
//!   is `follower.header_at`. The Go tests compare the header with
//!   `hex.EncodeToString(...)` and ignore whether there is one; here the
//!   header must be there as well, which is no weaker.
//! - `defer follower.done()` is a small guard that calls `done` when the test
//!   ends, however it ends.

use std::collections::HashMap;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cvn_core::bitcoin::{BITCOIN_ANCHOR_EASIEST_BITS, BitcoinHeader};
use cvn_core::bitcoin_chain::BitcoinFigures;
use cvn_core::hash::hex_lower;
use cvn_net::bitcoin_peers::{
    BitcoinFollower, BitcoinSetting, BitcoinSources, bitcoin_message, look_up_anchor,
    read_bitcoin_message, read_count, trim_space_as_go, write_count,
};

// The real headers of Bitcoin's block 800,000 and of a block next to it, as
// the Go tests have them (`node/genesis_test.go`).
const TEST_HEADER_A: &str = "00601d3455bb9fbd966b3ea2dc42d0c22722e4c0c1729fad17210100000000000000000055087fab0c8f3f89f8bcfd4df26c504d81b0a88e04907161838c0c53001af09135edbd64943805175e955e06";
const TEST_HEADER_HASH: &str = "00000000000000000002a7c4c1e48d76c5a37902165a270156b7a8d72728a054";
const TEST_HEADER_B: &str = "00a0012054a02827d7a8b75601275a160279a3c5768de4c1c4a702000000000000000000394ddc6a5de035874cfa22167bfe923953187b5a19fbb84e186dea3c78fd871c9bedbd6494380517f5c93c8c";
const TEST_HEADER_B_HASH: &str = "00000000000000000000e26b239cf19ec7ace5edd9694d51a3f6933247720947";

// ---------------------------------------------------------------------------
// A small Bitcoin for tests (Go: `testBitcoin`, `useSmallBitcoin`)
// ---------------------------------------------------------------------------

/// Go: `testEasyBits`.
const TEST_EASY_BITS: u32 = 0x207f_ffff;

/// The moment the tests take for now.
const NOW: i64 = 1_800_000_000;

fn figures() -> BitcoinFigures {
    BitcoinFigures {
        period_blocks: 8,
        period_seconds: 8 * 600,
        easiest_bits: TEST_EASY_BITS,
    }
}

fn hex(bytes: &[u8]) -> String {
    hex_lower(bytes)
}

fn reversed_hex(bytes: &[u8]) -> String {
    let mut turned = bytes.to_vec();
    turned.reverse();
    hex_lower(&turned)
}

fn decode(raw: &[u8]) -> BitcoinHeader {
    BitcoinHeader::decode(raw).expect("a header of 80 bytes")
}

/// Go: `mineTestHeader`.
fn mine_test_header(prev: [u8; 32], when: i64, bits: u32, meets: bool) -> Vec<u8> {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let mut raw = vec![0u8; 80];
    raw[0] = 1;
    raw[4..36].copy_from_slice(&prev);
    let made = MADE.fetch_add(1, Ordering::SeqCst) + 1;
    raw[36..44].copy_from_slice(&made.to_le_bytes());
    raw[68..72].copy_from_slice(&(when as u32).to_le_bytes());
    raw[72..76].copy_from_slice(&bits.to_le_bytes());
    for nonce in 0u32.. {
        raw[76..80].copy_from_slice(&nonce.to_le_bytes());
        if decode(&raw).meets_its_target() == meets {
            break;
        }
    }
    raw
}

#[derive(Clone)]
struct TestBitcoin {
    start: i64,
    headers: Vec<Vec<u8>>,
}

/// A small Bitcoin holding just its starting block, at height 800.
fn use_small_bitcoin() -> TestBitcoin {
    let first = mine_test_header([0u8; 32], NOW - 20 * 3600, TEST_EASY_BITS, true);
    TestBitcoin {
        start: 800,
        headers: vec![first],
    }
}

/// Bitcoin as the Go test's `useSmallBitcoin` sets the program to take it.
fn setting_of(bitcoin: &TestBitcoin) -> BitcoinSetting {
    BitcoinSetting {
        figures: figures(),
        start_height: 800,
        start_header: hex(&bitcoin.headers[0]),
        anchor_easiest_bits: TEST_EASY_BITS,
    }
}

impl TestBitcoin {
    fn tip(&self) -> i64 {
        self.start + self.headers.len() as i64 - 1
    }

    fn at(&self, height: i64) -> &[u8] {
        &self.headers[(height - self.start) as usize]
    }

    fn next_bits(&self) -> u32 {
        let figures = figures();
        let last = decode(self.headers.last().unwrap());
        if (self.start + self.headers.len() as i64) % figures.period_blocks != 0 {
            return last.bits;
        }
        let first = decode(&self.headers[self.headers.len() - figures.period_blocks as usize]);
        figures.next_bits(last.bits, first.time, last.time)
    }

    /// Mines `count` more blocks, `spacing` seconds apart.
    fn grow(&mut self, count: usize, spacing: i64) -> &mut Self {
        for _ in 0..count {
            let last = decode(self.headers.last().unwrap());
            let bits = self.next_bits();
            self.headers
                .push(mine_test_header(last.hash, last.time + spacing, bits, true));
        }
        self
    }

    /// A second chain sharing this one's blocks up to `height`.
    fn branch_at(&self, height: i64) -> TestBitcoin {
        TestBitcoin {
            start: self.start,
            headers: self.headers[..=(height - self.start) as usize].to_vec(),
        }
    }
}

// ---------------------------------------------------------------------------
// Stand-ins for the Bitcoin network and for explorers
// ---------------------------------------------------------------------------

/// Plays one computer on the Bitcoin network on this machine, holding
/// whatever chain `holding` gives at the time (Go: `serveTestBitcoin`).
fn serve_test_bitcoin(holding: impl Fn() -> TestBitcoin + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    let holding = Arc::new(holding);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let holding = Arc::clone(&holding);
            std::thread::spawn(move || play_computer(stream, holding.as_ref()));
        }
    });
    address
}

fn play_computer(mut stream: TcpStream, holding: &dyn Fn() -> TestBitcoin) {
    loop {
        let Ok((command, payload)) = read_bitcoin_message(&mut stream) else {
            return;
        };
        let mut said = Vec::new();
        match command.as_slice() {
            b"version" => {
                said.extend(bitcoin_message("version", &[0u8; 86]));
                said.extend(bitcoin_message("verack", &[]));
                said.extend(bitcoin_message("ping", &[1, 2, 3, 4, 5, 6, 7, 8]));
            }
            b"getheaders" => {
                let headers = holding().headers;
                let known: HashMap<[u8; 32], usize> = headers
                    .iter()
                    .enumerate()
                    .map(|(position, raw)| (decode(raw).hash, position))
                    .collect();
                let (count, rest) = read_count(&payload[4..]).unwrap_or((0, &[]));
                let mut from = None;
                for i in 0..count as usize {
                    let mut hash = [0u8; 32];
                    hash.copy_from_slice(&rest[i * 32..i * 32 + 32]);
                    if let Some(position) = known.get(&hash) {
                        from = Some(*position);
                        break;
                    }
                }
                let mut reply = Vec::new();
                match from {
                    None => write_count(&mut reply, 0),
                    Some(from) => {
                        let following = &headers[from + 1..];
                        write_count(&mut reply, following.len());
                        for raw in following {
                            reply.extend_from_slice(raw);
                            reply.push(0);
                        }
                    }
                }
                said.extend(bitcoin_message("headers", &reply));
            }
            _ => {}
        }
        if stream.write_all(&said).is_err() {
            return;
        }
    }
}

/// What an explorer answers to a path: a status and a body.
type Handler = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

/// An explorer holding the same kind of chain (Go: `serveTestExplorer`).
fn serve_test_explorer(holding: impl Fn() -> TestBitcoin + Send + Sync + 'static) -> Handler {
    Arc::new(move |path| {
        let bitcoin = holding();
        if path == "/blocks/tip/height" {
            return (200, bitcoin.tip().to_string());
        }
        let top = path
            .strip_prefix("/blocks/")
            .and_then(|top| top.parse::<i64>().ok());
        let Some(top) = top.filter(|top| *top <= bitcoin.tip() && *top >= bitcoin.start) else {
            return (404, "not found\n".to_string());
        };
        let mut page = Vec::new();
        let mut height = top;
        while height > top - 10 && height >= bitcoin.start {
            let raw = bitcoin.at(height);
            let number =
                |at: usize| u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
            page.push(format!(
                "{{\"height\":{height},\"version\":{},\"previousblockhash\":\"{}\",\"merkle_root\":\"{}\",\"timestamp\":{},\"bits\":{},\"nonce\":{}}}",
                number(0),
                reversed_hex(&raw[4..36]),
                reversed_hex(&raw[36..68]),
                number(68),
                number(72),
                number(76)
            ));
            height -= 1;
        }
        (200, format!("[{}]\n", page.join(",")))
    })
}

/// Explorer that knows one block, at height 800,000, and only reports it once
/// `mined` is set (Go: `standInExplorer`).
struct StandIn {
    mined: AtomicBool,
    hash: String,
    header: String,
    /// How many Bitcoin blocks it reports after block 800,000.
    later_blocks: AtomicI64,
}

fn new_stand_in_explorer(hash: &str, header: &str) -> Arc<StandIn> {
    Arc::new(StandIn {
        mined: AtomicBool::new(false),
        hash: hash.to_string(),
        header: header.to_string(),
        later_blocks: AtomicI64::new(0),
    })
}

fn mined_stand_in_explorer(hash: &str, header: &str) -> Arc<StandIn> {
    let explorer = new_stand_in_explorer(hash, header);
    explorer.mined.store(true, Ordering::SeqCst);
    explorer
}

fn stand_in_handler(explorer: &Arc<StandIn>) -> Handler {
    let explorer = Arc::clone(explorer);
    Arc::new(move |path| {
        let mined = explorer.mined.load(Ordering::SeqCst);
        if path == "/blocks/tip/height" {
            if mined {
                let later = explorer.later_blocks.load(Ordering::SeqCst);
                return (200, (800_000 + later).to_string());
            }
            return (200, "799998".to_string());
        }
        if path == "/block-height/800000" && mined {
            return (200, explorer.hash.clone());
        }
        if mined && path == format!("/block/{}/header", explorer.hash) {
            return (200, explorer.header.clone());
        }
        (404, "Block height out of range\n".to_string())
    })
}

/// An explorer that is out of reach (Go: the server answering 503).
fn down_handler() -> Handler {
    Arc::new(|_| (503, "try later\n".to_string()))
}

/// The look-up of computers, the list of explorers and what they answer: the
/// things the Go tests reach by assigning `findBitcoinPeers` and
/// `anchorSources`.
#[derive(Default)]
struct Sources {
    peers: Mutex<Vec<String>>,
    explorers: Mutex<Vec<(String, Handler)>>,
}

impl Sources {
    fn set_peers(&self, peers: Vec<String>) {
        *self.peers.lock().unwrap() = peers;
    }

    fn set_explorers(&self, handlers: Vec<Handler>) {
        *self.explorers.lock().unwrap() = handlers
            .into_iter()
            .enumerate()
            .map(|(place, handler)| (format!("http://explorer{place}.test/api"), handler))
            .collect();
    }
}

impl BitcoinSources for Sources {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        self.peers.lock().unwrap().clone()
    }

    fn explorers(&self) -> Vec<String> {
        self.explorers
            .lock()
            .unwrap()
            .iter()
            .map(|(base, _)| base.clone())
            .collect()
    }

    /// As `anchorGetUpTo` answers: nothing unless the status is 200, and then
    /// the body cut to the size asked and trimmed of blank space.
    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        let explorers = self.explorers.lock().unwrap().clone();
        for (base, handler) in &explorers {
            if let Some(path) = url.strip_prefix(base.as_str()) {
                let (status, body) = handler(path);
                if status != 200 {
                    return None;
                }
                let body = body.as_bytes();
                let kept = &body[..body.len().min(at_most as usize)];
                return Some(trim_space_as_go(kept).to_vec());
            }
        }
        None
    }

    fn now_unix(&self) -> i64 {
        NOW
    }
}

/// Calls `done` on a follower when the test ends (Go: `defer follower.done()`).
struct Done<'a>(&'a BitcoinFollower);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.done();
    }
}

/// Go: `lookUpAnchor` as the tests use it: the header if explorers agreed,
/// and the height Bitcoin has reached.
fn look_up(sources: &Arc<Sources>, height: i64) -> (Option<String>, i64) {
    let asked: Arc<dyn BitcoinSources> = sources.clone();
    look_up_anchor(&asked, height, BITCOIN_ANCHOR_EASIEST_BITS)
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

/// Go: TestHeadersComeFromTheBitcoinNetwork
#[test]
fn headers_come_from_the_bitcoin_network() {
    let mut small = use_small_bitcoin();
    small.grow(20, 60);
    let setting = setting_of(&small);
    let bitcoin = Arc::new(Mutex::new(small));
    let held = Arc::clone(&bitcoin);
    let address = serve_test_bitcoin(move || held.lock().unwrap().clone());
    let sources = Arc::new(Sources::default());
    sources.set_peers(vec![address]);

    let follower = BitcoinFollower::new(900, &setting)
        .expect("no follower for a height after the starting block");
    let _done = Done(&follower);
    let tip = follower.advance(sources.as_ref());
    assert!(
        tip == 820 && follower.source().as_str() == "the Bitcoin network",
        "followed to {tip} from {:?}",
        follower.source().as_str()
    );
    // Over the same connection, later: the new blocks and nothing else.
    bitcoin.lock().unwrap().grow(3, 60);
    let tip = follower.advance(sources.as_ref());
    assert_eq!(tip, 823, "after three more blocks: followed to {tip}");
    // Bitcoin drops the last two blocks for a longer branch: so does the node.
    let mut branch = bitcoin.lock().unwrap().branch_at(821);
    branch.grow(4, 60);
    *bitcoin.lock().unwrap() = branch.clone();
    let tip = follower.advance(sources.as_ref());
    assert_eq!(tip, 825, "after Bitcoin changed branch: followed to {tip}");
    assert_eq!(
        follower.header_at(823),
        Some(hex(branch.at(823))),
        "the node kept a block Bitcoin dropped"
    );
}

/// Go: TestExplorersFillInWhenTheBitcoinNetworkDoesNot
///
/// A computer that sends headers which break the rules is not asked again,
/// and block explorers fill in what is missing.
#[test]
fn explorers_fill_in_when_the_bitcoin_network_does_not() {
    let mut bitcoin = use_small_bitcoin();
    bitcoin.grow(40, 60);
    let setting = setting_of(&bitcoin);

    // This one holds the real blocks up to 810 and then one that does not
    // carry its work.
    let mut lying = bitcoin.branch_at(810);
    let last = decode(lying.at(810));
    lying.headers.push(mine_test_header(
        last.hash,
        last.time + 60,
        last.bits,
        false,
    ));
    let address = serve_test_bitcoin(move || lying.clone());
    let sources = Arc::new(Sources::default());
    sources.set_peers(vec![address]);
    let real = bitcoin.clone();
    sources.set_explorers(vec![serve_test_explorer(move || real.clone())]);

    let follower = BitcoinFollower::new(900, &setting).expect("a follower");
    let _done = Done(&follower);
    let tip = follower.advance(sources.as_ref());
    assert_eq!(
        tip, 810,
        "from the lying computer: followed to {tip}, want 810 and no further"
    );
    assert_eq!(
        follower.connected(),
        0,
        "a computer that sent a bad header is still being asked"
    );
    let tip = follower.advance(sources.as_ref());
    assert!(
        tip == 840 && follower.source().as_str() == "block explorers",
        "with an explorer to ask: followed to {tip} from {:?}",
        follower.source().as_str()
    );
    // With nobody on the Bitcoin network in reach at all, the explorers do.
    sources.set_peers(Vec::new());
    let alone = BitcoinFollower::new(900, &setting).expect("a follower");
    let tip = alone.advance(sources.as_ref());
    assert_eq!(tip, 840, "explorers alone: followed to {tip}");
    // And with nobody in reach of either kind, the node says so and waits.
    sources.set_explorers(Vec::new());
    let nobody = BitcoinFollower::new(900, &setting).expect("a follower");
    let tip = nobody.advance(sources.as_ref());
    assert!(
        tip == 800 && nobody.source().as_str().is_empty(),
        "nobody in reach: followed to {tip} from {:?}",
        nobody.source().as_str()
    );
}

/// Go: TestAnchorIsTakenOnlyWhenTwoExplorersAgree
#[test]
fn anchor_is_taken_only_when_two_explorers_agree() {
    let first = new_stand_in_explorer(TEST_HEADER_HASH, TEST_HEADER_A);
    let second = new_stand_in_explorer(TEST_HEADER_HASH, TEST_HEADER_A);
    let sources = Arc::new(Sources::default());
    sources.set_explorers(vec![stand_in_handler(&first), stand_in_handler(&second)]);

    // Before the block exists there is nothing to agree on, but the
    // explorers do say how far Bitcoin has got.
    let (header, tip) = look_up(&sources, 800_000);
    assert!(
        header.is_none() && tip == 799_998,
        "before the block is mined: agreed {}, Bitcoin height {tip}",
        header.is_some()
    );
    // One explorer alone is not enough.
    first.mined.store(true, Ordering::SeqCst);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.is_none(),
        "a header was taken on one explorer's word"
    );
    second.mined.store(true, Ordering::SeqCst);
    let (header, tip) = look_up(&sources, 800_000);
    assert!(
        header.as_deref() == Some(TEST_HEADER_A) && tip == 800_000,
        "with both explorers reporting the block: agreed {}, tip {tip}",
        header.is_some()
    );

    // Two explorers that name different blocks at that height: neither is used.
    let other = mined_stand_in_explorer(TEST_HEADER_B_HASH, TEST_HEADER_B);
    sources.set_explorers(vec![stand_in_handler(&first), stand_in_handler(&other)]);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.is_none(),
        "a header was taken although the explorers disagree"
    );
    // An explorer whose header does not match the hash it gave, or is not a
    // Bitcoin header at all, counts for nothing, even if two say the same.
    let lying_a = mined_stand_in_explorer(TEST_HEADER_HASH, TEST_HEADER_B);
    let lying_b = mined_stand_in_explorer(TEST_HEADER_HASH, TEST_HEADER_B);
    let junk = "0".repeat(160);
    let junk_a = mined_stand_in_explorer(TEST_HEADER_HASH, &junk);
    let junk_b = mined_stand_in_explorer(TEST_HEADER_HASH, &junk);
    sources.set_explorers(vec![stand_in_handler(&lying_a), stand_in_handler(&lying_b)]);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.is_none(),
        "a header that does not match the hash at that height was taken"
    );
    sources.set_explorers(vec![stand_in_handler(&junk_a), stand_in_handler(&junk_b)]);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.is_none(),
        "something that is not a Bitcoin header was taken"
    );
}

/// Go: TestAnchorLookupSurvivesExplorersBeingDown
///
/// One explorer out of reach, or several, delays nobody as long as two
/// answer.
#[test]
fn anchor_lookup_survives_explorers_being_down() {
    let good = || stand_in_handler(&mined_stand_in_explorer(TEST_HEADER_HASH, TEST_HEADER_A));
    let other = || stand_in_handler(&mined_stand_in_explorer(TEST_HEADER_B_HASH, TEST_HEADER_B));
    let sources = Arc::new(Sources::default());

    sources.set_explorers(vec![
        down_handler(),
        good(),
        down_handler(),
        good(),
        down_handler(),
    ]);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.as_deref() == Some(TEST_HEADER_A),
        "two explorers agreed and three were down, and the header was not taken"
    );
    // One explorer naming another block does not stop two that agree.
    sources.set_explorers(vec![good(), other(), good()]);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.as_deref() == Some(TEST_HEADER_A),
        "two explorers agreed against one, and the header was not taken"
    );
    // Two against two: Bitcoin itself is undecided, and so is the node.
    sources.set_explorers(vec![good(), other(), good(), other()]);
    let (header, _) = look_up(&sources, 800_000);
    assert!(
        header.is_none(),
        "a header was taken although two explorers named each of two blocks"
    );
}
