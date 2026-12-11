//! The built-in miner's worker on a network that mines with RandomX, by
//! hand.
//!
//! The other tests of the worker mine with the fast hash, where three of
//! its rules never come into play: under RandomX a nonce is four bytes, a
//! block is built afresh after ten seconds, and a hash the engine cannot
//! give is waited out. Real RandomX takes a third of a second for a hash
//! here, so these tests hand the worker and the node an engine that is no
//! RandomX at all: it gives a hash that never has the work until a test
//! says so, and one that always has it from then on. The rules under test
//! are the worker's, not the engine's.
//!
//! Each figure was worked out from `miningWorker` in the Go program's
//! `builtin_miner.go`.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cvn_core::block::block_hash;
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_node::Clock;
use cvn_node::built_in_miner::{MinerSaid, MinerSwitches, mining_worker};
use support::{start_node_with, test_network};

/// What the stand-in engines of one test share.
#[derive(Default)]
struct Gate {
    /// Once set, every hash has the work.
    open: AtomicBool,
    /// Once set, no hash is given at all.
    broken: AtomicBool,
    asked: AtomicUsize,
}

/// An engine that is no RandomX: see the head of this file.
struct StandInEngine(Arc<Gate>);

impl RandomX for StandInEngine {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.0.asked.fetch_add(1, Ordering::SeqCst);
        if self.0.broken.load(Ordering::SeqCst) {
            return None;
        }
        if self.0.open.load(Ordering::SeqCst) {
            return Some([0u8; 32]);
        }
        // A millisecond for a hash that has no work, so that a hundred
        // thousand tries take far longer than a test.
        std::thread::sleep(Duration::from_millis(1));
        Some([0xff; 32])
    }
}

fn address() -> String {
    cvn_core::address::address_with_body(&cvn_core::hash::hex_lower(
        &cvn_core::hash::sha256(b"test owner randomx-miner")[..20],
    ))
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

fn randomx_network() -> cvn_core::network::Network {
    test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 32;
    })
}

// Go: `if usesRandomX && i%64 == 0 && time.Since(templateBuilt) >
// minerTemplateLife { break }` with `minerTemplateLife = 10 * time.Second`,
// and `templateNonce = int64(uint32(nonce))` with `var nonce int64 =
// workerID * 100000000`.
#[test]
fn under_randomx_a_block_is_built_afresh_after_ten_seconds_and_its_nonce_is_four_bytes() {
    let gate = Arc::new(Gate::default());
    let node = start_node_with(
        randomx_network(),
        "cvn_devnet.db",
        Box::new(StandInEngine(Arc::clone(&gate))),
        1,
    );
    let keeper = Arc::clone(&node.keeper);
    let began = node.clock.unix();
    let switches = Arc::new(MinerSwitches::default());
    let said = Arc::new(std::sync::Mutex::new(Vec::new()));
    let worker = {
        let (keeper, switches, said, gate) = (
            Arc::clone(&keeper),
            Arc::clone(&switches),
            Arc::clone(&said),
            Arc::clone(&gate),
        );
        std::thread::spawn(move || {
            // Worker 43 begins at nonce 4,300,000,000, which does not fit
            // four bytes.
            mining_worker(
                &keeper,
                &StandInEngine(gate),
                &switches,
                &address(),
                43,
                &|line| said.lock().unwrap().push(line),
            );
        })
    };
    // The worker is trying nonces on a block dated by the clock as it was.
    assert!(
        until(
            || gate.asked.load(Ordering::SeqCst) >= 10,
            Duration::from_secs(5)
        ),
        "the worker tried no nonce"
    );
    assert_eq!(keeper.height(), 0);
    // Eleven seconds on, the block is built afresh, and dated by the clock
    // as it is now.
    node.clock.set_unix(began + 20);
    node.clock.move_on(Duration::from_secs(11));
    let asked_then = gate.asked.load(Ordering::SeqCst);
    assert!(
        until(
            || gate.asked.load(Ordering::SeqCst) >= asked_then + 80,
            Duration::from_secs(5)
        ),
        "the worker stopped trying"
    );
    gate.open.store(true, Ordering::SeqCst);
    assert!(
        until(|| keeper.height() >= 1, Duration::from_secs(5)),
        "no block was found"
    );
    switches.stop.store(true, Ordering::SeqCst);
    worker.join().expect("the worker");

    let block = keeper.block_at(1).expect("the first block mined");
    assert_eq!(
        block.timestamp,
        began + 20,
        "the block was not built afresh after ten seconds"
    );
    assert_eq!(block.hash, block_hash(keeper.network(), &block));
    // 4,300,000,000 and the tries since, in four bytes: 5,032,704 and on.
    let first_in_four_bytes = 4_300_000_000i64 - (1i64 << 32);
    assert_eq!(first_in_four_bytes, 5_032_704);
    assert!(
        block.nonce > first_in_four_bytes && block.nonce < first_in_four_bytes + 100_000,
        "the nonce is {}",
        block.nonce
    );
    let said = said.lock().unwrap();
    assert_eq!(
        said[..2],
        [
            MinerSaid::Mined {
                height: 1,
                worker: 43,
                hash: block.hash.clone()
            },
            MinerSaid::Stored {
                height: 1,
                hash: block.hash.clone()
            },
        ]
    );
}

// Go: `if workHex, ok := randomXMine(...); ok && blobOK { ... } else {
// time.Sleep(200 * time.Millisecond) }`: a hash the engine cannot give is
// waited out for a fifth of a second, and the nonce is passed over.
#[test]
fn a_hash_the_engine_cannot_give_is_waited_out() {
    let gate = Arc::new(Gate::default());
    gate.broken.store(true, Ordering::SeqCst);
    let node = start_node_with(
        randomx_network(),
        "cvn_devnet.db",
        Box::new(StandInEngine(Arc::clone(&gate))),
        1,
    );
    let keeper = Arc::clone(&node.keeper);
    let switches = Arc::new(MinerSwitches::default());
    let worker = {
        let (keeper, switches, gate) = (
            Arc::clone(&keeper),
            Arc::clone(&switches),
            Arc::clone(&gate),
        );
        std::thread::spawn(move || {
            mining_worker(
                &keeper,
                &StandInEngine(gate),
                &switches,
                &address(),
                0,
                &|_| {},
            );
        })
    };
    std::thread::sleep(Duration::from_millis(1100));
    switches.stop.store(true, Ordering::SeqCst);
    worker.join().expect("the worker");
    // About five tries in a second, where an engine that answers would be
    // asked hundreds of times.
    let asked = gate.asked.load(Ordering::SeqCst);
    assert!(
        (3..=8).contains(&asked),
        "the engine was asked {asked} times"
    );
    assert_eq!(switches.hashes.load(Ordering::SeqCst) as usize, asked);
    assert_eq!(keeper.height(), 0);
}

// ---------------------------------------------------------------------------
// What an outside reviewer found no test held
// ---------------------------------------------------------------------------

/// An engine that is no RandomX but does depend on what it is given: the
/// SHA-256 of the key and the input. A node that checks with it refuses a
/// block whose miner hashed anything but the block's own blob.
struct ShaEngine;

impl RandomX for ShaEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let mut both = key.to_vec();
        both.extend_from_slice(input);
        Some(cvn_core::hash::sha256(&both))
    }
}

/// An engine that never has the work, takes a millisecond, and remembers
/// the last thing it was given.
#[derive(Default)]
struct Watching {
    last: std::sync::Mutex<Vec<u8>>,
    asked: AtomicUsize,
}

struct WatchingEngine(Arc<Watching>);

impl RandomX for WatchingEngine {
    fn hash(&self, _key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        *self.0.last.lock().unwrap() = input.to_vec();
        self.0.asked.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1));
        Some([0xff; 32])
    }
}

// Go: the commitment is the block with its nonce at nought
// (`CalculateHashWithTxDigest` before the loop), the blob carries the nonce
// in four bytes (`powBlob(randomXCommitment, uint32(templateNonce))`), and
// the work is read last byte first (`workHex <= targetHex`). A node checks
// all three again when it places the block, so a worker that got one of
// them wrong would find blocks its own node refuses.
#[test]
fn what_a_worker_hashes_under_randomx_is_what_its_node_checks() {
    let node = start_node_with(randomx_network(), "cvn_devnet.db", Box::new(ShaEngine), 1);
    let keeper = Arc::clone(&node.keeper);
    let switches = Arc::new(MinerSwitches::default());
    let said = Arc::new(std::sync::Mutex::new(Vec::new()));
    let worker = {
        let (keeper, switches, said) = (
            Arc::clone(&keeper),
            Arc::clone(&switches),
            Arc::clone(&said),
        );
        std::thread::spawn(move || {
            mining_worker(&keeper, &ShaEngine, &switches, &address(), 0, &|line| {
                said.lock().unwrap().push(line)
            });
        })
    };
    assert!(
        until(|| keeper.height() >= 3, Duration::from_secs(10)),
        "the node stored no block its own worker found"
    );
    switches.stop.store(true, Ordering::SeqCst);
    worker.join().expect("the worker");
    // Every nonce found was a block stored: mined, then stored, in turn.
    let said = said.lock().unwrap();
    for pair in said.chunks(2) {
        assert!(matches!(pair[0], MinerSaid::Mined { .. }), "{said:?}");
        if let Some(second) = pair.get(1) {
            assert!(matches!(second, MinerSaid::Stored { .. }), "{said:?}");
        }
    }
    assert_eq!(
        switches.claimed.load(Ordering::SeqCst) as i64,
        keeper.height()
    );
}

// Go: `if placeOnTip(candidate) { ... } else { atomic.StoreUint64(
// &heightClaimedByMiner, uint64(nextIndex-1)) }`: a height whose block was
// not stored is given back, or no worker could ever mine it again.
#[test]
fn a_height_whose_block_was_refused_is_given_back() {
    // The worker's engine says every hash has the work. The node's says
    // none has, until the gate is opened.
    let (workers, nodes) = (Arc::new(Gate::default()), Arc::new(Gate::default()));
    workers.open.store(true, Ordering::SeqCst);
    let node = start_node_with(
        randomx_network(),
        "cvn_devnet.db",
        Box::new(StandInEngine(Arc::clone(&nodes))),
        1,
    );
    let keeper = Arc::clone(&node.keeper);
    let switches = Arc::new(MinerSwitches::default());
    let said = Arc::new(std::sync::Mutex::new(Vec::new()));
    let worker = {
        let (keeper, switches, said, gate) = (
            Arc::clone(&keeper),
            Arc::clone(&switches),
            Arc::clone(&said),
            Arc::clone(&workers),
        );
        std::thread::spawn(move || {
            mining_worker(
                &keeper,
                &StandInEngine(gate),
                &switches,
                &address(),
                0,
                &|line| said.lock().unwrap().push(line),
            );
        })
    };
    assert!(
        until(|| said.lock().unwrap().len() >= 3, Duration::from_secs(5)),
        "the worker found no nonce"
    );
    // Found, refused, found again: the height was given back each time.
    assert_eq!(keeper.height(), 0);
    assert!(
        said.lock()
            .unwrap()
            .iter()
            .all(|line| matches!(line, MinerSaid::Mined { height: 1, .. })),
        "{:?}",
        said.lock().unwrap()
    );
    nodes.open.store(true, Ordering::SeqCst);
    assert!(
        until(|| keeper.height() >= 1, Duration::from_secs(5)),
        "the height was not given back"
    );
    switches.stop.store(true, Ordering::SeqCst);
    worker.join().expect("the worker");
}

// Go: `if !usesRandomX || i%4 == 0 { ... if tipNow.Index != (nextIndex-1) ||
// tipNow.Hash != parentHash { break } }`: under RandomX the newest block is
// looked at every fourth hash, and a block that is no longer built on it is
// given up at once.
#[test]
fn under_randomx_a_block_is_given_up_within_four_hashes_of_the_newest_block_changing() {
    let nodes = Arc::new(Gate::default());
    nodes.open.store(true, Ordering::SeqCst);
    let node = start_node_with(
        randomx_network(),
        "cvn_devnet.db",
        Box::new(StandInEngine(Arc::clone(&nodes))),
        1,
    );
    let keeper = Arc::clone(&node.keeper);
    // One worker never finds anything, and shows what it is hashing.
    let watching = Arc::new(Watching::default());
    let slow_switches = Arc::new(MinerSwitches::default());
    let slow = {
        let (keeper, switches, watching) = (
            Arc::clone(&keeper),
            Arc::clone(&slow_switches),
            Arc::clone(&watching),
        );
        std::thread::spawn(move || {
            mining_worker(
                &keeper,
                &WatchingEngine(watching),
                &switches,
                &address(),
                1,
                &|_| {},
            );
        })
    };
    assert!(until(
        || watching.asked.load(Ordering::SeqCst) >= 8,
        Duration::from_secs(5)
    ));
    let commitment = |blob: &[u8]| blob[7..39].to_vec();
    let before = commitment(&watching.last.lock().unwrap());
    // Another finds the next block.
    let quick_switches = Arc::new(MinerSwitches::default());
    let quick = {
        let (keeper, switches, gate) = (
            Arc::clone(&keeper),
            Arc::clone(&quick_switches),
            Arc::clone(&nodes),
        );
        std::thread::spawn(move || {
            mining_worker(
                &keeper,
                &StandInEngine(gate),
                &switches,
                &address(),
                0,
                &|_| {},
            );
        })
    };
    assert!(until(|| keeper.height() >= 1, Duration::from_secs(5)));
    quick_switches.stop.store(true, Ordering::SeqCst);
    quick.join().expect("the quick worker");
    // Within a few hashes (a millisecond each) the slow worker is hashing
    // another block.
    let asked = watching.asked.load(Ordering::SeqCst);
    assert!(until(
        || watching.asked.load(Ordering::SeqCst) >= asked + 12,
        Duration::from_secs(5)
    ));
    let after = commitment(&watching.last.lock().unwrap());
    slow_switches.stop.store(true, Ordering::SeqCst);
    slow.join().expect("the slow worker");
    assert_ne!(
        before, after,
        "the worker went on with a block that was no longer the newest"
    );
}

// Go: `networkHeightHeard` is one figure. A pass that compares chains
// writes it (`sync_pass.go`), the miner's readiness check writes it, the
// download's progress reads it and the miner's window reads it.
#[test]
fn the_height_the_network_was_heard_at_is_one_figure_for_the_node_and_the_miner() {
    use cvn_node::miner::MiningHold;
    let node = start_node_with(randomx_network(), "cvn_devnet.db", Box::new(ShaEngine), 1);
    let keeper = &node.keeper;
    let mut hold = MiningHold::sharing(keeper.height_heard_shared());
    // What the node heard (here written as a pass writes it) shows in the
    // miner's window.
    keeper.height_heard_shared().store(500, Ordering::SeqCst);
    assert_eq!(hold.network_height_heard(), 500);
    assert_eq!(
        hold.status(true, 100).0,
        "CATCHING UP: block #100 of #500 [####................] 20%"
    );
    // What the readiness check hears is what the node shows of a download.
    let stale = 10_000;
    let looked = hold.look(false, 30, 0, stale, true, || (700, true));
    assert!(looked.resync);
    assert_eq!(keeper.height_heard(), 700);
}

/// An engine that mines another way than it checks, as the program's own
/// does (over the whole dataset): every hash it gives a miner has the
/// work, and a hash it gives the checking has the work only once
/// `checks_agree` is set.
struct MiningEngine {
    mined: Arc<AtomicUsize>,
    checks_agree: Arc<AtomicBool>,
    /// The numbers of the workers that asked to be tied to a processor
    /// thread, and how many miner's hashes had been asked for by then.
    settled: Arc<std::sync::Mutex<Vec<(usize, usize)>>>,
}

impl RandomX for MiningEngine {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        if self.checks_agree.load(Ordering::SeqCst) {
            Some([0u8; 32])
        } else {
            Some([0xff; 32])
        }
    }

    fn mine(&self, _published: bool, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.mined.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1));
        Some([0u8; 32])
    }

    fn settle_worker(&self, worker: usize) -> bool {
        self.settled
            .lock()
            .unwrap()
            .push((worker, self.mined.load(Ordering::SeqCst)));
        true
    }
}

// Go: `randomXMine(workerID, powKey, blob)` in `miningWorker`, and the
// block found is then checked as any other is (`randomXVerify`). A worker
// asks its engine for a miner's hash, and what the engine says there puts
// no block on the chain by itself: the block is checked with the checking
// hash before it is stored.
#[test]
fn a_worker_asks_for_a_miners_hash_and_its_block_is_stored_only_if_the_checking_agrees() {
    let (mined, checks_agree) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let settled = Arc::new(std::sync::Mutex::new(Vec::new()));
    let engine = || MiningEngine {
        mined: Arc::clone(&mined),
        checks_agree: Arc::clone(&checks_agree),
        settled: Arc::clone(&settled),
    };
    let node = start_node_with(randomx_network(), "cvn_devnet.db", Box::new(engine()), 1);
    let keeper = Arc::clone(&node.keeper);
    let switches = Arc::new(MinerSwitches::default());
    let worker = {
        let (keeper, switches, engine) = (Arc::clone(&keeper), Arc::clone(&switches), engine());
        std::thread::spawn(move || {
            mining_worker(&keeper, &engine, &switches, &address(), 3, &|_| {});
        })
    };
    // Every nonce "has the work" by the miner's hash, and none by the
    // checking: nothing is stored.
    assert!(
        until(
            || mined.load(Ordering::SeqCst) >= 20,
            Duration::from_secs(5)
        ),
        "the worker asked for no miner's hash"
    );
    assert_eq!(
        keeper.height(),
        0,
        "a block the checking refuses was stored"
    );
    // Once the checking agrees, the next block found is stored.
    checks_agree.store(true, Ordering::SeqCst);
    assert!(
        until(|| keeper.height() >= 1, Duration::from_secs(5)),
        "no block was stored"
    );
    switches.stop.store(true, Ordering::SeqCst);
    worker.join().expect("the worker");
    // Go: `pinMiningThread(int(workerID))`, once, when the worker first
    // comes to mine with RandomX: the worker asked to be tied by its own
    // number, before its first hash, and never again over many blocks'
    // worth of tries.
    assert_eq!(*settled.lock().unwrap(), [(3, 0)]);
}
