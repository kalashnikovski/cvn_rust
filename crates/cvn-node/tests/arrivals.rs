//! What a node does with a block or a transfer that came from another
//! node, held to the Go program's answers.
//!
//! `vectors/arrivals.json` holds what the Go program did in each of a number
//! of scripts: a small chain, the blocks and transfers the Go tool made for
//! it, each as it is sent, and a run of steps. The answers were written by a
//! Go tool (`node\answer_key_arrive_test.go` of the Go repository). After
//! every step the Go tool wrote down the newest block, which addresses are
//! refused and which have a good record, the points held against each, the
//! count of races, whether a pass was asked for, whether a block was noted
//! as missed, which blocks were passed on, how many blocks are kept waiting
//! for a parent, how many announced blocks are followed, which transfers
//! wait, what was said of a transfer that was not taken, what
//! `blockCarriesBadWork` said of each block it was asked about, and the
//! sentences the program printed or logged.
//!
//! Each script is played here against `Arrivals`. What it asks of networking
//! is answered by a double that holds a real `Relay` and a real `Standing`,
//! so kept blocks, fetches, refusals and good records are the real tables.
//! Where the Go program was "changing the chain" (a pass is running), a real
//! pass is held at the moment it has paused the node, by the node's clock,
//! which a test may hand in.
//!
//! The Go program prints some sentences that the Rust node does not say at
//! all (the rules' own complaints about a block). They are counted here by
//! kind and compared with what is expected, not with what Rust says.

mod support;

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cvn_core::block::{block_size_bytes, block_work};
use cvn_core::chain::Verdict;
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_core::wire::{Block, Transaction, decode_stored_block, decode_transfer_from_peer};
use cvn_net::line::Line;
use cvn_net::moment::Moment;
use cvn_net::relay::{Follow, Relay};
use cvn_net::room::address_key;
use cvn_net::standing::Standing;
use cvn_net::talk::{Announcement, BLOCK_BROADCAST};
use cvn_net::wire::MessageKey;
use cvn_node::arrivals::{Arrivals, Networking};
use cvn_node::races::Races;
use cvn_node::said::AskedBlockOutcome;
use cvn_node::{Clock, Keeper, Others, Said};
use cvn_store::StoredChain;
use num_bigint::BigUint;
use serde_json::Value;

use support::{NoRandomX, SetClock, test_network};

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/arrivals.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn whole(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn texts(value: &Value, name: &str) -> Vec<String> {
    list(value, name)
        .iter()
        .map(|item| item.as_str().expect("a text").to_string())
        .collect()
}

/// Every answer that differs, and how many were compared.
#[derive(Default)]
struct Compared {
    differing: Vec<String>,
    count: usize,
}

impl Compared {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, what: String, rust: T, go: T) {
        self.count += 1;
        if rust != go {
            self.differing
                .push(format!("{what}:\n   Rust {rust:?}\n   Go   {go:?}"));
        }
    }
}

/// A sentence with the time a block took written as the Go tool writes it:
/// "1.3 seconds" becomes "<seconds> seconds".
fn marked(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(" seconds") {
        let before = &rest[..at];
        let length = before
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .count();
        let number = &before[before.len() - length..];
        let is_a_time = number.split_once('.').is_some_and(|(whole, tenth)| {
            !whole.is_empty()
                && whole.chars().all(|c| c.is_ascii_digit())
                && tenth.len() == 1
                && tenth.chars().all(|c| c.is_ascii_digit())
        });
        if is_a_time {
            out.push_str(&before[..before.len() - length]);
            out.push_str("<seconds>");
        } else {
            out.push_str(before);
        }
        out.push_str(" seconds");
        rest = &rest[at + " seconds".len()..];
    }
    out.push_str(rest);
    out
}

/// What kind of sentence this is: its first words, without the picture.
fn kind_of(line: &str) -> String {
    line.trim_start_matches(|c: char| !c.is_ascii() || c == ' ')
        .chars()
        .take_while(|c| *c != ':' && *c != '#')
        .collect::<String>()
        .trim()
        .to_string()
}

// ---------------------------------------------------------------------------
// What a node asks of networking, and of the rest of the node
// ---------------------------------------------------------------------------

/// Networking as the Go program has it, in the part that arrivals touch:
/// the table of blocks asked for and kept, the standing of addresses, and
/// what is passed on.
struct Neighbourhood {
    relay: Relay,
    standing: Mutex<Standing>,
    /// The sentences the standing table gave, oldest first.
    said: Mutex<Vec<String>>,
    /// The blocks passed on, oldest first.
    blocks_passed_on: Mutex<Vec<String>>,
    /// The transfers passed on, oldest first.
    transfers_passed_on: Mutex<Vec<String>>,
    /// Why the last transfer that was not taken was not.
    refusal: Mutex<Option<String>>,
}

impl Neighbourhood {
    fn new(seeds: &[String]) -> Self {
        let never_refused: Vec<String> = seeds.iter().map(|seed| address_key(seed)).collect();
        Neighbourhood {
            relay: Relay::new(),
            standing: Mutex::new(Standing::new(move |key| {
                never_refused.iter().any(|seed| seed == key)
            })),
            said: Mutex::new(Vec::new()),
            blocks_passed_on: Mutex::new(Vec::new()),
            transfers_passed_on: Mutex::new(Vec::new()),
            refusal: Mutex::new(None),
        }
    }

    fn note_said(&self, said: Option<cvn_net::standing::Said>) {
        if let Some(said) = said {
            self.said.lock().unwrap().push(said.to_string());
        }
    }
}

impl Networking for Neighbourhood {
    fn note_announced_block_arrived(&self, hash: &str) -> Option<Duration> {
        self.relay
            .note_announced_block_arrived(hash, Instant::now())
    }

    fn forget_announced_block_arrived(&self, _height: i64, hash: &str) {
        // These tests have no thread that asks the next node in its turn.
        let _ = self.relay.forget_announced_block_arrived(hash);
    }

    fn keep_until_parent(
        &self,
        parent: &str,
        parent_is_held: &dyn Fn() -> bool,
    ) -> Option<Instant> {
        self.relay
            .keep_until_parent(parent, parent_is_held, Instant::now())
    }

    fn done_keeping(&self, parent: &str) {
        self.relay.done_keeping(parent);
    }

    fn hold_sender_to_block(&self, from: &str, height: i64, placed: bool, verdict: Verdict) {
        let said = self.standing.lock().unwrap().hold_sender_to_block(
            from,
            height,
            placed,
            verdict,
            Moment::now(),
        );
        self.note_said(said);
    }

    fn hold_sender_to_transfer(
        &self,
        from: &str,
        refusal: &str,
        sound_in_itself: &dyn Fn() -> bool,
    ) {
        *self.refusal.lock().unwrap() = Some(refusal.to_string());
        let said = self.standing.lock().unwrap().hold_sender_to_transfer(
            from,
            Some(refusal),
            sound_in_itself,
            Moment::now(),
        );
        self.note_said(said);
    }

    // As `Mesh::broadcast_block` does.
    fn broadcast_block(&self, block: &Block) {
        let payload = format!("{BLOCK_BROADCAST}{}", block.to_json());
        if self.relay.remember_block_passed_on(&block.hash, &payload) {
            self.blocks_passed_on
                .lock()
                .unwrap()
                .push(block.hash.clone());
        }
    }

    fn broadcast_transfer(&self, transfer: &Transaction) {
        self.transfers_passed_on
            .lock()
            .unwrap()
            .push(transfer.id.clone());
    }

    fn send_winner_back(&self, _from: &str, _winner: &Block) {
        // These tests look at what is placed and passed on, not at what is
        // sent back to one address (`arrivals_by_hand.rs` does).
    }
}

/// The rest of the node as far as arrivals ask of it. No other node is
/// there to be asked: a pass that begins finds nobody, and is counted. When
/// a script has a pass hold the node still, there is one source: a node that
/// holds the chain and one block more.
struct Quiet {
    /// How often a pass has asked which nodes it may ask.
    passes: AtomicUsize,
    /// The chain the one source holds, and the work it holds.
    source: Mutex<Option<(Vec<Block>, u128)>>,
    /// Whether a block that is stored is passed on by the store itself, as
    /// the Go program's `SaveBlockToStorageInternal` does.
    passes_on_when_stored: AtomicBool,
    arrivals: OnceLock<Weak<Arrivals>>,
}

const THE_SOURCE: &str = "http://127.0.0.1:9";

impl Others for Quiet {
    fn tiers(&self) -> Vec<Vec<String>> {
        self.passes.fetch_add(1, Ordering::SeqCst);
        if self.source.lock().unwrap().is_some() {
            vec![vec![THE_SOURCE.to_string()], vec![], vec![]]
        } else {
            vec![vec![], vec![], vec![]]
        }
    }

    fn chain_status(&self, _source: &str) -> (i64, Option<BigUint>) {
        match &*self.source.lock().unwrap() {
            Some((blocks, work)) => (blocks.len() as i64 - 1, Some(BigUint::from(*work))),
            None => (0, None),
        }
    }

    fn block_hash(&self, _source: &str, height: i64) -> Option<String> {
        let source = self.source.lock().unwrap();
        let (blocks, _) = source.as_ref()?;
        usize::try_from(height)
            .ok()
            .and_then(|at| blocks.get(at))
            .map(|block| block.hash.clone())
    }

    fn block_batch(&self, _source: &str, start: i64) -> (Vec<Block>, bool) {
        let source = self.source.lock().unwrap();
        let Some((blocks, _)) = source.as_ref() else {
            return (Vec::new(), false);
        };
        let from = usize::try_from(start).unwrap_or(blocks.len());
        (blocks.get(from..).unwrap_or(&[]).to_vec(), true)
    }

    fn block_stored(&self, block: &Block) {
        if !self.passes_on_when_stored.load(Ordering::SeqCst) {
            return;
        }
        if let Some(arrivals) = self.arrivals.get().and_then(Weak::upgrade) {
            arrivals.block_stored(block);
        }
    }
}

thread_local! {
    /// Whether this thread is the pass a script has hold the node still.
    static IS_THE_HELD_PASS: Cell<bool> = const { Cell::new(false) };
}

/// A clock that holds the pass of a script at the moment it has paused the
/// node: the first time that pass asks the time after it has done so. The
/// time itself is the same every time.
struct GateClock {
    inner: SetClock,
    armed: AtomicBool,
    reached: (Mutex<bool>, Condvar),
    released: (Mutex<bool>, Condvar),
    keeper: OnceLock<Weak<Keeper>>,
}

impl GateClock {
    fn hold(&self) {
        if !IS_THE_HELD_PASS.with(Cell::get) {
            return;
        }
        let changing = self
            .keeper
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|keeper| keeper.is_changing());
        if !changing || !self.armed.swap(false, Ordering::SeqCst) {
            return;
        }
        *self.reached.0.lock().unwrap() = true;
        self.reached.1.notify_all();
        let mut released = self.released.0.lock().unwrap();
        while !*released {
            released = self.released.1.wait(released).unwrap();
        }
    }
}

impl Clock for GateClock {
    fn unix(&self) -> i64 {
        self.hold();
        self.inner.unix()
    }

    fn unix_nanos(&self) -> i64 {
        self.inner.unix_nanos()
    }

    fn instant(&self) -> Instant {
        self.inner.instant()
    }
}

/// One engine, held by the test and handed to every node it makes.
struct Engine(Arc<cvn_randomx::Verifier>);

impl RandomX for Engine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }
}

fn connected_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let near = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
}

// ---------------------------------------------------------------------------
// A script, set up
// ---------------------------------------------------------------------------

struct Played {
    keeper: Arc<Keeper>,
    arrivals: Arc<Arrivals>,
    hood: Arc<Neighbourhood>,
    quiet: Arc<Quiet>,
    clock: Arc<GateClock>,
    races: Arc<Races>,
    blocks: HashMap<String, Block>,
    transfers: HashMap<String, Transaction>,
    // Kept open for as long as the script runs.
    _far_ends: Vec<TcpStream>,
    _folder: tempfile::TempDir,
    /// The moment given when a note of a missed block is cleared; it goes
    /// on by ten seconds each time.
    cleared_at: i64,
}

fn block_of(text: &str) -> Block {
    decode_stored_block(text.as_bytes()).expect("a block of the script")
}

fn set_up(
    script: &Value,
    engine: &Arc<cvn_randomx::Verifier>,
    passes_on_when_stored: bool,
) -> Played {
    let random_x = flag(script, "random_x");
    let network = test_network("devnet", |network| {
        if random_x {
            // As the Go tool's `startRandomXChain` makes one, with a first
            // difficulty of 32.
            network.pow_schedule = vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 32,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 32;
            network.key_epoch_blocks = 4;
            network.key_lag_blocks = 2;
        }
    });
    let folder = tempfile::tempdir().expect("a folder for the test");
    let chain =
        StoredChain::open(folder.path().join("chain.redb"), network).expect("a new chain file");
    let clock = Arc::new(GateClock {
        inner: SetClock::new(),
        armed: AtomicBool::new(false),
        reached: (Mutex::new(false), Condvar::new()),
        released: (Mutex::new(false), Condvar::new()),
        keeper: OnceLock::new(),
    });
    let quiet = Arc::new(Quiet {
        passes: AtomicUsize::new(0),
        source: Mutex::new(None),
        // Not while the set-up stores the blocks the node starts from: the
        // Go tool starts from a node that has passed nothing on.
        passes_on_when_stored: AtomicBool::new(false),
        arrivals: OnceLock::new(),
    });
    let rx: Box<dyn RandomX + Send + Sync> = if random_x {
        Box::new(Engine(Arc::clone(engine)))
    } else {
        Box::new(NoRandomX)
    };
    let keeper = Arc::new(Keeper::new(
        chain,
        rx,
        1,
        Arc::clone(&clock) as Arc<dyn Clock>,
        Arc::clone(&quiet) as Arc<dyn Others>,
        "cvn_devnet.db",
    ));
    let hood = Arc::new(Neighbourhood::new(&texts(script, "seeds")));
    let _ = clock.keeper.set(Arc::downgrade(&keeper));
    let races = Arc::new(Races::new());
    let arrivals = Arc::new(Arrivals::new(
        Arc::clone(&keeper),
        Arc::clone(&races),
        Arc::clone(&hood) as Arc<dyn Networking>,
    ));
    let _ = quiet.arrivals.set(Arc::downgrade(&arrivals));

    // The node as it stands at the start.
    for block in texts(script, "blocks") {
        let block = block_of(&block);
        let _still = keeper.hold_still();
        assert!(
            keeper.store(&block),
            "set-up: block #{} was not stored: {:?}",
            block.height,
            keeper
                .take_said()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        );
    }
    quiet
        .passes_on_when_stored
        .store(passes_on_when_stored, Ordering::SeqCst);
    let mut blocks = HashMap::new();
    for (name, block) in script["named"].as_object().expect("the blocks") {
        blocks.insert(
            name.clone(),
            decode_stored_block(block.as_str().expect("a text").as_bytes())
                .unwrap_or_else(|error| panic!("{name}: {error:?}")),
        );
    }
    let mut transfers = HashMap::new();
    for (name, transfer) in script["transfers"].as_object().expect("the transfers") {
        transfers.insert(
            name.clone(),
            decode_transfer_from_peer(transfer.as_str().expect("a text").as_bytes())
                .unwrap_or_else(|error| panic!("{name}: {error:?}")),
        );
    }

    // Blocks that were asked for after an announcement.
    let mut far_ends = Vec::new();
    for asked in list(script, "asked") {
        let block = &blocks[text(asked, "block")];
        let at = Instant::now()
            .checked_sub(Duration::from_millis(whole(asked, "ago_ms") as u64))
            .expect("a moment that long ago");
        let (near, far) = connected_pair();
        far_ends.push(far);
        let line = Line::open(near, &MessageKey::new(b"a key for these tests"));
        let follow = hood.relay.follow_announced_block(
            &line,
            "198.51.100.200",
            &Announcement {
                height: block.height,
                hash: block.hash.clone(),
            },
            false,
            at,
        );
        assert!(
            matches!(follow, Follow::AskNow),
            "set-up: the block is asked for"
        );
    }
    Played {
        keeper,
        arrivals,
        hood,
        quiet,
        clock,
        races,
        blocks,
        transfers,
        _far_ends: far_ends,
        _folder: folder,
        cleared_at: 3_500_000_000_000_000_000,
    }
}

impl Played {
    /// Has a pass change the chain, and waits until it has paused the node
    /// (Go: `IsSyncingActive` set to 1). The pass is held there.
    fn begin_changing(&self, script: &Value) -> std::thread::JoinHandle<bool> {
        let gate_block = block_of(text(script, "gate_block"));
        let mut chain: Vec<Block> = (0..=self.keeper.height())
            .map(|height| self.keeper.block_at(height).expect("a block of the chain"))
            .collect();
        let work = self.keeper.total_work() + block_work(&gate_block);
        chain.push(gate_block);
        *self.quiet.source.lock().unwrap() = Some((chain, work));
        self.clock.armed.store(true, Ordering::SeqCst);
        let keeper = Arc::clone(&self.keeper);
        let held = std::thread::spawn(move || {
            IS_THE_HELD_PASS.with(|held| held.set(true));
            keeper.run_one_pass()
        });
        let (reached, signal) = &self.clock.reached;
        let mut reached = reached.lock().unwrap();
        let mut waited = 0;
        while !*reached {
            let (again, timeout) = signal
                .wait_timeout(reached, Duration::from_secs(60))
                .unwrap();
            reached = again;
            waited += usize::from(timeout.timed_out());
            assert!(
                waited < 2,
                "the pass never reached the moment it pauses the node"
            );
        }
        assert!(self.keeper.is_changing(), "the node is being changed");
        // What the pass said of itself is not what the steps are about.
        let _ = self.keeper.take_said();
        held
    }

    fn end_changing(&self, held: std::thread::JoinHandle<bool>) {
        *self.clock.released.0.lock().unwrap() = true;
        self.clock.released.1.notify_all();
        assert!(held.join().expect("the pass ends"), "a pass ran");
        self.keeper.wait_for_background();
    }

    /// Clears the note of a missed block, as the Go tool did before each step.
    fn forget_what_was_missed(&mut self) {
        if self.keeper.requests.has_missed() {
            // The table will not give back a note while a pass is running,
            // and a script may have one held. It is told, for a moment, that
            // none is.
            let running = self.keeper.requests.is_running();
            if running {
                self.keeper.requests.end_pass();
            }
            self.cleared_at += 10_000_000_000;
            let _ = self.keeper.requests.after_missed_block(self.cleared_at);
            if running {
                assert!(
                    self.keeper.requests.begin_pass(),
                    "the pass is running again"
                );
            }
            assert!(!self.keeper.requests.has_missed(), "the note was cleared");
        }
    }
}

// ---------------------------------------------------------------------------
// What a step came to
// ---------------------------------------------------------------------------

struct Got {
    tip_height: i64,
    tip_hash: String,
    refused: Vec<String>,
    good: Vec<String>,
    faults: BTreeMap<String, i64>,
    races: (i64, i64),
    pass_asked: bool,
    missed: bool,
    passed_on: Vec<String>,
    kept: i64,
    fetches: i64,
    waiting: Vec<String>,
    refusal: String,
    carries: Vec<bool>,
    keeper_lines: Vec<String>,
    standing_lines: Vec<String>,
    /// A transfer was passed on exactly when it was taken.
    transfer_passed_on_when_taken: bool,
}

/// The sentences of the Go program that the Rust node says through the
/// keeper, and those it says through the table of standing.
fn is_a_keeper_sentence(line: &str) -> bool {
    line.contains("[RACE]") || line.contains("[TIP SWITCH]") || line.contains("[RELAY] Block #")
}

fn is_a_standing_sentence(line: &str) -> bool {
    line.contains("[PEERS]") || line.contains("[NETWORK]")
}

fn play(played: &mut Played, script: &Value, step: &Value) -> Got {
    played.forget_what_was_missed();
    let keeper = Arc::clone(&played.keeper);
    let from = text(step, "from").to_string();
    let passes_before = played.quiet.passes.load(Ordering::SeqCst);
    let passed_blocks_before = played.hood.blocks_passed_on.lock().unwrap().len();
    let passed_transfers_before = played.hood.transfers_passed_on.lock().unwrap().len();
    *played.hood.refusal.lock().unwrap() = None;
    played.hood.said.lock().unwrap().clear();
    let _ = keeper.take_said();
    let mut carries = Vec::new();
    match text(step, "do") {
        "arrive" => {
            let block = played.blocks[text(step, "block")].clone();
            played.arrivals.block_arrived(block, &from);
        }
        "transfer" => {
            let transfer = played.transfers[text(step, "transfer")].clone();
            played.arrivals.transfer_arrived(transfer, &from);
        }
        "bad_work" => {
            for name in texts(step, "blocks") {
                carries.push(
                    played
                        .arrivals
                        .block_carries_bad_work(&played.blocks[&name]),
                );
            }
        }
        "settle" => {}
        other => panic!("no step called {other}"),
    }
    if flag(step, "no_wait") {
        // What the step started may still be running (a block kept for its
        // parent). A pass that was asked for is waited for, if the Go program
        // asked for one; if it did not, a moment is given for one that it
        // should not have asked for.
        if flag(step, "pass_asked") {
            let until = Instant::now() + Duration::from_secs(5);
            while played.quiet.passes.load(Ordering::SeqCst) == passes_before
                && Instant::now() < until
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        } else {
            std::thread::sleep(Duration::from_millis(100));
        }
    } else {
        keeper.wait_for_background();
    }

    let tip = keeper.tip();
    let addresses = texts(script, "addresses");
    let now = Moment::now();
    let standing = played.hood.standing.lock().unwrap();
    let refused = addresses
        .iter()
        .filter(|address| standing.is_refused(address, now))
        .cloned()
        .collect();
    let good = addresses
        .iter()
        .filter(|address| standing.has_good_record(address, now))
        .cloned()
        .collect();
    let faults = addresses
        .iter()
        .filter_map(|address| {
            standing
                .faults()
                .get(&address_key(address))
                .map(|points| (address.clone(), *points))
        })
        .collect();
    drop(standing);
    let (races, race_blocks, _) = played.races.count(tip.height);
    let mut passed_on: Vec<String> = script["named"]
        .as_object()
        .expect("the blocks")
        .keys()
        .filter(|name| {
            played
                .hood
                .relay
                .recent_block_payload(&played.blocks[*name].hash)
                .is_some()
        })
        .cloned()
        .collect();
    passed_on.sort();
    let mut waiting: Vec<String> = keeper
        .waiting
        .transactions()
        .iter()
        .map(|transfer| transfer.id.clone())
        .collect();
    waiting.sort();
    let refusal = played.hood.refusal.lock().unwrap().clone();
    let transfer_taken = refusal.is_none();
    let passed_transfers =
        played.hood.transfers_passed_on.lock().unwrap().len() - passed_transfers_before;
    let _ = passed_blocks_before;
    Got {
        tip_height: tip.height,
        tip_hash: tip.hash.clone(),
        refused,
        good,
        faults,
        races: (races, race_blocks),
        pass_asked: played.quiet.passes.load(Ordering::SeqCst) != passes_before,
        missed: keeper.requests.has_missed(),
        passed_on,
        kept: played.hood.relay.kept_in_all() as i64,
        fetches: played.hood.relay.fetches() as i64,
        waiting,
        refusal: refusal.unwrap_or_default(),
        carries,
        keeper_lines: keeper
            .take_said()
            .iter()
            .map(|said| marked(&said.to_string()))
            .collect(),
        standing_lines: played.hood.said.lock().unwrap().iter().cloned().collect(),
        transfer_passed_on_when_taken: if text(step, "do") == "transfer" {
            (passed_transfers == 1) == transfer_taken
        } else {
            true
        },
    }
}

/// The two steps at which the Rust program does not do as the Go program
/// did, on purpose: the script and the number of the step. Every other
/// answer of both scripts is compared as it was written.
///
/// A block that was asked for and kept for its parent gets a sentence
/// saying how it ended when its wait is over. The Go program says nothing
/// of it then (number 90 in `PARITY.md`, mended in the Rust program).
const A_KEPT_BLOCK_SAYS_HOW_IT_ENDED: (&str, usize) = (
    "a block that was asked for and kept for its parent says so",
    2,
);
/// What an address sends while it is refused is not counted against it.
/// The Go program counts it, so the points begin again while the address is
/// shut out (number 94 in `PARITY.md`, mended in the Rust program).
const A_REFUSED_ADDRESS_IS_NOT_COUNTED: (&str, usize) = (
    "a transfer that is not sound in itself costs its sender two points, and ten points shut the sender out",
    6,
);

/// Plays one script and compares every answer. It gives the number of
/// steps played, and of those how many were mended steps.
fn play_script(
    script: &Value,
    engine: &Arc<cvn_randomx::Verifier>,
    passes_on_when_stored: bool,
    compared: &mut Compared,
    unsaid: &mut BTreeMap<String, usize>,
) -> (usize, usize) {
    let name = text(script, "name");
    let mut mended = 0;
    let mut played = set_up(script, engine, passes_on_when_stored);
    let held = flag(script, "changing").then(|| played.begin_changing(script));
    let mut steps = 0;
    for (at, step) in list(script, "steps").iter().enumerate() {
        steps += 1;
        let what = |of: &str| {
            format!(
                "{name}, step {} ({} {}): {of}",
                at + 1,
                text(step, "do"),
                if text(step, "block").is_empty() {
                    text(step, "transfer")
                } else {
                    text(step, "block")
                }
            )
        };
        let got = play(&mut played, script, step);
        compared.check(
            what("the height"),
            got.tip_height,
            whole(step, "tip_height"),
        );
        compared.check(
            what("the newest block"),
            got.tip_hash,
            text(step, "tip_hash").to_string(),
        );
        compared.check(
            what("addresses refused"),
            got.refused,
            texts(step, "refused"),
        );
        compared.check(
            what("addresses with a good record"),
            got.good,
            texts(step, "good"),
        );
        let mut go_faults: BTreeMap<String, i64> = step["faults"]
            .as_object()
            .expect("the points")
            .iter()
            .map(|(address, points)| (address.clone(), points.as_i64().expect("points")))
            .collect();
        if (name, at + 1) == A_REFUSED_ADDRESS_IS_NOT_COUNTED {
            // The Go program's answer at this step is number 94 in
            // `PARITY.md`: the sender was refused at the step before, and
            // the Go program gives it two points for the transfer it sends
            // now. The Rust program counts nothing against an address
            // while it is refused.
            mended += 1;
            assert_eq!(
                go_faults,
                BTreeMap::from([(from_of(step), 2)]),
                "{name}: what the Go program counted at the mended step"
            );
            assert_eq!(
                texts(step, "refused"),
                vec![from_of(step)],
                "{name}: the sender is refused at the mended step"
            );
            go_faults.clear();
        }
        compared.check(what("points held against addresses"), got.faults, go_faults);
        compared.check(
            what("races counted, out of how many blocks"),
            got.races,
            (whole(step, "races"), whole(step, "race_blocks")),
        );
        compared.check(
            what("a pass was asked for"),
            got.pass_asked,
            flag(step, "pass_asked"),
        );
        compared.check(what("a block was missed"), got.missed, flag(step, "missed"));
        compared.check(
            what("blocks passed on"),
            got.passed_on,
            texts(step, "passed_on"),
        );
        compared.check(
            what("blocks kept waiting for a parent"),
            got.kept,
            whole(step, "kept"),
        );
        compared.check(
            what("announced blocks followed"),
            got.fetches,
            whole(step, "fetches"),
        );
        compared.check(
            what("transfers waiting"),
            got.waiting,
            texts(step, "waiting"),
        );
        compared.check(
            what("what was said of a transfer that was not taken"),
            got.refusal,
            text(step, "refusal").to_string(),
        );
        compared.check(
            what("what blockCarriesBadWork said"),
            got.carries,
            list(step, "carries")
                .iter()
                .map(|answer| answer.as_bool().expect("an answer"))
                .collect::<Vec<bool>>(),
        );
        compared.check(
            what("a transfer was passed on exactly when it was taken"),
            got.transfer_passed_on_when_taken,
            true,
        );
        // The sentences. Some the Go program prints are not said by the Rust
        // node at all; they are counted by kind.
        let go_lines: Vec<String> = texts(step, "lines");
        let mut go_keeper: Vec<String> = go_lines
            .iter()
            .filter(|line| is_a_keeper_sentence(line))
            .cloned()
            .collect();
        let mut keeper_lines = got.keeper_lines;
        if (name, at + 1) == A_KEPT_BLOCK_SAYS_HOW_IT_ENDED {
            // The Go program's answer at this step is number 90 in
            // `PARITY.md`: it says how the block that arrives now ended,
            // and nothing of the block that was kept for it and is placed
            // on it. The Rust program says how that one ended too. Which
            // of the two sentences comes first is a matter of two threads.
            mended += 1;
            let kept = &played.blocks["above2"];
            go_keeper.push(marked(
                &Said::AskedBlock {
                    height: kept.height,
                    after: Duration::ZERO,
                    outcome: AskedBlockOutcome::Placed {
                        bytes: block_size_bytes(played.keeper.network(), kept),
                        took: Duration::ZERO,
                    },
                }
                .to_string(),
            ));
            go_keeper.sort();
            keeper_lines.sort();
        }
        let go_standing: Vec<String> = go_lines
            .iter()
            .filter(|line| is_a_standing_sentence(line))
            .cloned()
            .collect();
        for line in go_lines
            .iter()
            .filter(|line| !is_a_keeper_sentence(line) && !is_a_standing_sentence(line))
        {
            *unsaid.entry(kind_of(line)).or_default() += 1;
        }
        compared.check(what("what the owner was told"), keeper_lines, go_keeper);
        compared.check(
            what("what the table of standing said"),
            got.standing_lines,
            go_standing,
        );
    }
    if let Some(held) = held {
        played.end_changing(held);
    }
    played.keeper.wait_for_background();
    (steps, mended)
}

/// The address a step's block or transfer came from.
fn from_of(step: &Value) -> String {
    text(step, "from").to_string()
}

#[test]
fn a_block_or_a_transfer_from_another_node_is_dealt_with_as_the_go_program_does() {
    let started = Instant::now();
    let answers = answers();
    let scripts = list(&answers, "scripts");
    let engine = Arc::new(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()));
    let mut compared = Compared::default();
    let mut unsaid: BTreeMap<String, usize> = BTreeMap::new();
    let (mut steps, mut mended, mut carries) = (0, 0, 0);
    for script in scripts {
        let played = play_script(script, &engine, true, &mut compared, &mut unsaid);
        steps += played.0;
        mended += played.1;
        for step in list(script, "steps") {
            carries += list(step, "carries").len();
        }
    }
    eprintln!(
        "{} scripts, {steps} steps, {carries} answers of blockCarriesBadWork, {} answers compared, in {:?}",
        scripts.len(),
        compared.count,
        started.elapsed()
    );
    eprintln!("sentences of the Go program that the Rust node does not say: {unsaid:?}");
    assert!(
        compared.differing.is_empty(),
        "{} of {} answers differ:\n{}",
        compared.differing.len(),
        compared.count,
        compared.differing.join("\n")
    );
    assert_eq!(
        unsaid,
        BTreeMap::from([("CONSENSUS REJECTION".to_string(), 11)]),
        "which sentences of the Go program the Rust node leaves unsaid"
    );
    assert_eq!(scripts.len(), 36, "how many scripts were played");
    assert_eq!(steps, 91, "how many steps were played");
    assert_eq!(
        mended, 2,
        "how many steps were met at which the Rust program is mended"
    );
    assert_eq!(carries, 57, "how many answers of blockCarriesBadWork");
    assert_eq!(compared.count, 1547, "how many answers were compared");
}

/// The Go program's `SaveBlockToStorageInternal` passes on every block it
/// stores, whoever stored it; `Arrivals` itself passes on only a block placed
/// on top of the newest block. A rival that wins is stored in the newest
/// block's place, and is passed on in Go. Here that is up to what is done
/// when a block is stored (`Others::block_stored`). Without it the rival that
/// wins is not passed on.
#[test]
fn a_rival_that_wins_is_not_passed_on_by_the_arrivals_themselves() {
    let answers = answers();
    let script = list(&answers, "scripts")
        .iter()
        .find(|script| text(script, "name").starts_with("a rival that wins takes the place"))
        .expect("the script of a rival that wins");
    let engine = Arc::new(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()));
    let mut played = set_up(script, &engine, false);
    let step = &list(script, "steps")[0];
    assert!(
        texts(step, "passed_on").contains(&"rival_wins".to_string()),
        "the Go program passes the rival on"
    );
    let got = play(&mut played, script, step);
    assert_eq!(
        got.tip_hash,
        text(step, "tip_hash"),
        "the rival took the place"
    );
    assert!(
        !got.passed_on.contains(&"rival_wins".to_string()),
        "without the store passing it on, the rival is not passed on"
    );
}
