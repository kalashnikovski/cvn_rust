//! The start of a node, tried by hand.
//!
//! Each test starts whole nodes in this one program with
//! `start::run::start`, as the program itself starts one: the chain file is
//! opened, the node is joined to its networking, its ports are opened and
//! the work that goes on while it runs is begun. Every node lives at a
//! loopback address of its own (127.77.9.x), on ports no network uses, as
//! the nodes of `joined.rs` do. Nothing outside this machine can reach
//! them, and they reach nothing outside it: no router is asked (a node
//! that listens at one named address asks none), and nobody is asked about
//! Bitcoin.
//!
//! What the Go program prints at each step is held by `start.rs`, against
//! the Go program's own answers. These tests hold that the steps are taken,
//! in order, and that the parts started are the parts that answer.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
mod support;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::wire::Block;
use cvn_net::bitcoin_peers::{BitcoinSetting, BitcoinSources};
use cvn_net::known::KnownNodes;
use cvn_net::moment::Moment;
use cvn_net::standing::Standing;
use cvn_node::Clock;
use cvn_node::start::chosen::{Miner, fast_miner_file_name, fast_miner_unpacked};
use cvn_node::start::join_check::{
    Asking, Outcome, join_before_mining, nodes_to_ask_before_joining, other_chain_message,
};
use cvn_node::start::places::listen_address;
use cvn_node::start::run::{
    Decided, MakeReady, Plan, Program, Running, decide, look_at_readiness, not_ported_yet, start,
    warm_next_key, window_round,
};
use cvn_node::start::voice::{Kept, Voice, log_stamp_at, time_of_day_at};
use cvn_node::start::window::Readings;
use cvn_store::StoredChain;

use common::{start_test_chain, test_address};
use support::{NOW, NoRandomX, SetClock, test_network};

/// Ports no network of the program uses.
const GOSSIP_PORT: u16 = 39490;
const SYNC_PORT: u16 = 39491;
const STATUS_PORT: u16 = 39492;
const STRATUM_PORT: i64 = 39493;
const FALLBACK_PORT: u16 = 39494;

struct Nobody;

impl BitcoinSources for Nobody {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        Vec::new()
    }

    fn get(&self, _url: &str, _at_most: u64) -> Option<Vec<u8>> {
        None
    }
}

/// A program in a folder of its own, with what it prints kept.
struct Stage {
    program: Arc<Program>,
    screen: Kept,
    log: Kept,
    cleared: Arc<AtomicUsize>,
    folder: tempfile::TempDir,
}

fn stage(args: &[&str], on_screen: bool) -> Stage {
    stage_with(args, on_screen, Arc::new(NoRandomX))
}

/// The same, with an engine of its own for RandomX hashes.
fn stage_with(
    args: &[&str],
    on_screen: bool,
    engine: Arc<dyn cvn_core::pow::RandomX + Send + Sync>,
) -> Stage {
    stage_made(args, on_screen, engine, Arc::new(|_| false))
}

/// The same, with what stands in for making a key's memory ready ahead.
fn stage_made(
    args: &[&str],
    on_screen: bool,
    engine: Arc<dyn cvn_core::pow::RandomX + Send + Sync>,
    make_ready: MakeReady,
) -> Stage {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let (screen, log) = (Kept::new(), Kept::new());
    let clock: Arc<dyn Clock> = Arc::new(SetClock::new());
    let cleared = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&cleared);
    let mut command_line = vec!["cvn_miner".to_string()];
    command_line.extend(args.iter().map(|arg| arg.to_string()));
    let env: BTreeMap<String, String> = BTreeMap::new();
    let program = Program {
        args: command_line,
        getenv: Arc::new(move |name| env.get(name).cloned().unwrap_or_default()),
        folder: folder.path().to_path_buf(),
        program_folder: Some(folder.path().join("where the program is")),
        voice: Arc::new(Voice::new(
            Arc::clone(&clock),
            0,
            Box::new(screen.clone()),
            Box::new(log.clone()),
        )),
        clock,
        engine,
        make_ready,
        cores: 1,
        on_screen,
        terminal_rows: Arc::new(|| 0),
        clear_screen: Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }),
        bitcoin: Arc::new(Nobody),
        bitcoin_setting: BitcoinSetting::default(),
        random_bytes: Arc::new(|| Some([9u8; 32])),
        join_retry_every: Duration::from_millis(100),
    };
    Stage {
        program: Arc::new(program),
        screen,
        log,
        cleared,
        folder,
    }
}

/// What the owner chose, with the network changed to one a test can run:
/// mined with the fast hash, at a loopback address of its own, on ports no
/// network uses, with these seeds.
fn plan_for(stage: &Stage, host: &str, seeds: &[&str]) -> Plan {
    let mut plan = match decide(&stage.program) {
        Decided::Node(plan) => *plan,
        Decided::Ends(answer) => panic!(
            "the program ends with {answer} before a node is started:\n{}",
            stage.screen.text()
        ),
    };
    plan.chosen.network = test_network("devnet", |_| {});
    plan.chosen.net.gossip_port = GOSSIP_PORT;
    plan.chosen.net.sync_port = SYNC_PORT;
    plan.chosen.net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    plan.chosen.places.listen_host = host.to_string();
    plan.chosen.places.status_port = STATUS_PORT;
    plan.chosen.places.stratum_port = STRATUM_PORT;
    plan.chosen.places.sync_fallback_port = FALLBACK_PORT;
    plan
}

/// How long a start may take before the test gives up on it. A correct
/// one takes well under five seconds.
const START_LIMIT: Duration = Duration::from_secs(30);

/// How many rounds of waiting a test lets a check before joining go through
/// before it fails: none of those here needs more than a few.
const ROUNDS_AT_MOST: usize = 100;

/// Starts a node on a thread of its own and gives what the start gave. A
/// start that neither ends nor is refused (a node that waits for ever for
/// machines it should have gone on without, or stopped for) fails the test
/// with a message instead of holding it for ever.
fn start_within_a_limit(stage: &Stage, plan: Plan) -> Started {
    let (give, receive) = std::sync::mpsc::channel();
    let program = Arc::clone(&stage.program);
    std::thread::spawn(move || {
        let _ = give.send(start(&program, plan));
    });
    match receive.recv_timeout(START_LIMIT) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!(
            "the node was neither started nor refused within {START_LIMIT:?}; it waits for ever:\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        ),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!(
            "the start of the node ended by a fault:\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        ),
    }
}

fn started(stage: &Stage, host: &str, seeds: &[&str]) -> Arc<Running> {
    let plan = plan_for(stage, host, seeds);
    start_within_a_limit(stage, plan).unwrap_or_else(|answer| {
        panic!(
            "{host} was not started (the program's answer is {answer}):\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        )
    })
}

fn a_seed(host: &str, seeds: &[&str]) -> (Stage, Arc<Running>) {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let running = started(&stage, host, seeds);
    (stage, running)
}

/// How a start ended: a node that runs, or the program's answer.
type Started = Result<Arc<Running>, i32>;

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

/// Asks a web server for a page and gives the whole of its answer.
fn get(host: &str, port: u16, path: &str) -> String {
    let Ok(mut stream) = TcpStream::connect((host, port)) else {
        return String::new();
    };
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return String::new();
    }
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
}

fn listed(stage: &Stage) -> Vec<String> {
    stage.program.voice.with_list(|list| list.clone())
}

fn list_holds(stage: &Stage, part: &str) -> bool {
    listed(stage).iter().any(|line| line.contains(part))
}

/// Blocks on the test network's first block, made by a miner's own copy of
/// the chain.
fn blocks(count: usize) -> Vec<Block> {
    let mut miner = start_test_chain("devnet");
    let mut timestamp = miner.network().genesis_timestamp + 100;
    (0..count)
        .map(|_| {
            timestamp += 45;
            miner.extend_test_chain(timestamp, &test_address("early"), &[])
        })
        .collect()
}

fn store(running: &Running, blocks: &[Block]) {
    for block in blocks {
        let _still = running.node.keeper.hold_still();
        assert!(
            running.node.keeper.store(block),
            "set-up: block #{} was not stored",
            block.height
        );
    }
    running.node.keeper.wait_for_background();
}

// ---------------------------------------------------------------------------
// a. A node that does not mine
// ---------------------------------------------------------------------------

#[test]
fn a_seed_opens_its_ports_and_says_what_the_go_program_says() {
    let host = "127.77.9.1";
    let (stage, running) = a_seed(host, &[]);

    // The three ports: other nodes, the pages they download from, and the
    // node's own state.
    assert!(
        TcpStream::connect((host, GOSSIP_PORT)).is_ok(),
        "nothing listens for other nodes"
    );
    let tip = get(host, SYNC_PORT, "/tip");
    assert!(tip.starts_with("HTTP/1.1 200"), "the pages answer: {tip}");
    let status = get(host, STATUS_PORT, "/status");
    assert!(
        status.contains("\"status\":\"ONLINE\"") && status.contains("\"height\":0"),
        "the node's own state: {status}"
    );
    assert!(running.sync_pages.is_some() && running.status_pages.is_some());
    // A node that does not mine hands out no work and holds no address.
    assert!(running.work_server.get().is_none());
    assert_eq!(running.plan.miner_address, "");

    // The screen, in the order things are started.
    assert!(
        until(
            || stage.screen.text().contains("Starting at block #0."),
            Duration::from_secs(10)
        ),
        "the screen:\n{}",
        stage.screen.text()
    );
    let screen = stage.screen.text();
    let order = [
        "🌐 NETWORK: devnet",
        "🌐 This network has no seeds.",
        "📡 [PORT 39491] Initializing HTTP Bulk Sync api channels...",
        "📡 Listening for other nodes on port 39490...",
        "🚀 Catching up with the network...",
        "✅ [SYNC] Starting at block #0.",
    ];
    let mut from = 0;
    for part in order {
        let at = screen[from..].find(part).unwrap_or_else(|| {
            panic!("{part:?} is not on the screen after the line before it:\n{screen}")
        });
        from += at;
    }

    // The log, with the date and time before each line, by the node's
    // clock.
    let stamp = log_stamp_at(NOW);
    assert!(
        stage.log.text().contains(&format!(
            "{stamp} 🌱 This node does not mine. It keeps the chain, checks every block and passes blocks on.\n"
        )),
        "the log:\n{}",
        stage.log.text()
    );
    // What stays in the window's list: which of the two the node is, that
    // it does not mine, and that no backups are made.
    let at = time_of_day_at(NOW);
    let list = listed(&stage);
    assert_eq!(
        list[0],
        format!(
            "[{at}] 🌍 [PUBLIC] This node is public. Other nodes may connect to it and are told its address."
        )
    );
    assert!(list_holds(
        &stage,
        "[SEED] Mining is switched off on this node (--no-mining)."
    ));
    assert!(list_holds(
        &stage,
        "[BACKUP] The Rust program makes no backups of the chain yet (the Go program would make one every 24 hours and keep 7)."
    ));
    // What is announced is in the log as well.
    assert!(
        stage
            .log
            .text()
            .contains(&format!("{stamp} 🌍 [PUBLIC] This node is public."))
    );

    // It mines nothing.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(running.node.keeper.height(), 0);
    // The keeper goes by the clock the program was handed.
    assert_eq!(running.node.keeper.clock.unix(), NOW);
}

#[test]
fn with_nobody_watching_a_line_is_written_every_seventy_five_rounds() {
    let (stage, running) = a_seed("127.77.9.2", &[]);
    let mut readings = Readings::default();
    let lines = || stage.log.text().matches("💓 Running. Height #0.").count();
    window_round(&stage.program, &running, &mut readings, 1);
    assert_eq!(lines(), 1, "the first round writes the line");
    let told = || {
        listed(&stage)
            .iter()
            .filter(|line| line.contains("[SEED] Not mining."))
            .count()
    };
    for tick in 2..=9 {
        window_round(&stage.program, &running, &mut readings, tick);
    }
    assert_eq!(told(), 0, "nine rounds tell the list nothing");
    for tick in 10..=75 {
        window_round(&stage.program, &running, &mut readings, tick);
    }
    assert_eq!(told(), 7, "one line each tenth round, up to the seventieth");
    assert_eq!(lines(), 1, "the rounds up to the seventy-fifth write none");
    window_round(&stage.program, &running, &mut readings, 76);
    assert_eq!(lines(), 2);
    // Nothing is drawn, and the screen is not cleared.
    assert_eq!(stage.cleared.load(Ordering::SeqCst), 0);
    assert!(!stage.screen.text().contains("COVENANT STANDARD"));
    // Every tenth round the list is told what the node is doing, and the
    // list is kept to twelve lines.
    assert!(list_holds(
        &stage,
        "🌱 [SEED] Not mining. Following the network // Ledger Height: #0"
    ));
    for line in 0..40 {
        stage.program.voice.list(format!("line {line}"));
    }
    window_round(&stage.program, &running, &mut readings, 77);
    let list = listed(&stage);
    assert_eq!(list.len(), 12);
    assert_eq!(list[11], "line 39");
}

// ---------------------------------------------------------------------------
// b. A node that mines
// ---------------------------------------------------------------------------

#[test]
fn a_miner_alone_mines_and_its_window_shows_it() {
    let address = test_address("a miner alone");
    let stage = stage(
        &[
            "--network",
            "devnet",
            "--miner-address",
            &address,
            "--miner",
            "xmrig",
        ],
        true,
    );
    let running = started(&stage, "127.77.9.3", &[]);
    assert_eq!(running.plan.miner, Miner::Xmrig);

    assert!(
        until(
            || running.node.keeper.height() >= 3,
            Duration::from_secs(30)
        ),
        "the miner is at #{} after thirty seconds:\n{}\n{}",
        running.node.keeper.height(),
        stage.screen.text(),
        stage.log.text()
    );
    running.switches.stop.store(true, Ordering::SeqCst);
    // Every block pays the address the owner gave.
    let first = running.node.keeper.block_at(1).expect("block #1");
    assert_eq!(first.transactions[0].outputs[0].recipient, address);

    assert!(
        stage.log.text().contains(&format!(
            "{} 🪪 Mining rewards go to {address}\n",
            log_stamp_at(NOW)
        )),
        "the log:\n{}",
        stage.log.text()
    );
    // A miner is private unless told otherwise, and here has nobody to
    // keep to.
    assert!(list_holds(
        &stage,
        "🔒 [PRIVATE] This node is private. It does not ask the router to open ports, asks other nodes not to pass its address on, and would connect to the seeds only, but this network has none"
    ));
    // The fast miner was asked for. On a network not mined with RandomX
    // there is no work to hand it, as in the Go program.
    assert!(running.work_server.get().is_none());
    assert!(list_holds(
        &stage,
        "[MINER] The fast miner works on RandomX networks only. This network is mined with the built-in miner."
    ));
    // A mined block is printed at once, and listed once it is stored.
    assert!(
        stage
            .screen
            .text()
            .contains("\n🟩 [SUCCESS] Block #1 Mined by Worker 0 | Hash: ")
    );
    assert!(list_holds(
        &stage,
        "🎉 [SUCCESS] Solved valid block #1   | Hash: "
    ));

    // The window: the screen is cleared and the heading drawn.
    let mut readings = Readings::default();
    window_round(&stage.program, &running, &mut readings, 1);
    assert_eq!(stage.cleared.load(Ordering::SeqCst), 1);
    let screen = stage.screen.text();
    assert!(
        screen.contains("💎 COVENANT STANDARD (CVN) MINER"),
        "{screen}"
    );
    assert!(screen.contains(&format!("🪪 MINING ADDRESS: {:<16.16}...", address)));
    assert!(screen.contains("📶 STATUS: UP TO DATE"));
    // The balance shown is the mining address's: it has mined blocks.
    assert!(!screen.contains("💰 WALLET BALANCE: 0.00 "), "{screen}");
    // The node's own state names the address to a program on this machine.
    let status = get("127.77.9.3", STATUS_PORT, "/status");
    assert!(
        status.contains(&format!("\"miner_address\":\"{address}\"")),
        "{status}"
    );
    // With the screen drawn, the line for nobody watching is not written.
    assert!(!stage.log.text().contains("💓 Running."));
}

#[test]
fn a_miner_catches_up_from_its_seed_and_its_blocks_reach_the_seed() {
    let (_seed_stage, seed) = a_seed("127.77.9.4", &[]);
    let chain = blocks(5);
    store(&seed, &chain);

    let address = test_address("a miner with a seed");
    let stage = stage(&["--network", "devnet", "--miner-address", &address], false);
    let running = started(&stage, "127.77.9.5", &["127.77.9.4"]);
    // Before it mined a block, the miner held the seed's chain.
    assert_eq!(
        running.node.keeper.block_at(5).map(|block| block.hash),
        Some(chain[4].hash.clone()),
        "the miner did not catch up:\n{}\n{}",
        stage.screen.text(),
        stage.log.text()
    );
    assert!(
        until(
            || stage.screen.text().contains("Starting at block #5."),
            Duration::from_secs(10)
        ),
        "the screen:\n{}",
        stage.screen.text()
    );
    // A miner with a seed keeps to it.
    assert!(list_holds(
        &stage,
        "connects only to the seeds and to any node its owner named"
    ));
    // Its own blocks go up the connection it keeps to the seed.
    assert!(
        until(|| seed.node.keeper.height() >= 6, Duration::from_secs(40)),
        "the seed is at #{} and the miner at #{}:\n{}",
        seed.node.keeper.height(),
        running.node.keeper.height(),
        stage.log.text()
    );
    running.switches.stop.store(true, Ordering::SeqCst);
    assert_eq!(
        seed.node
            .keeper
            .block_at(6)
            .map(|block| block.transactions[0].outputs[0].recipient.clone()),
        Some(address)
    );
    // The miner keeps a connection open to its seed, which pushes blocks
    // down it.
    assert!(
        until(
            || running.node.mesh.uplinks.live_count() >= 1,
            Duration::from_secs(20)
        ),
        "the miner keeps no connection to its seed"
    );
}

#[test]
fn a_node_named_with_connect_is_asked_and_caught_up_from() {
    let (_seed_stage, seed) = a_seed("127.77.9.18", &[]);
    let chain = blocks(3);
    store(&seed, &chain);

    // No seeds: the one node the miner knows of is the one its owner named.
    let address = test_address("a miner told of a node");
    let stage = stage(
        &[
            "--network",
            "devnet",
            "--miner-address",
            &address,
            "--connect",
            "127.77.9.18",
        ],
        false,
    );
    let running = started(&stage, "127.77.9.19", &[]);
    running.switches.stop.store(true, Ordering::SeqCst);
    assert_eq!(
        running.node.keeper.block_at(3).map(|block| block.hash),
        Some(chain[2].hash.clone()),
        "the miner did not catch up from the node its owner named:\n{}\n{}",
        stage.screen.text(),
        stage.log.text()
    );
    // A private miner keeps to the nodes its owner named.
    let near = &running.node.joined.near;
    assert!(near.is_trusted_address("127.77.9.18:39490"));
    assert!(list_holds(
        &stage,
        "connects only to the seeds and to any node its owner named"
    ));
}

#[test]
fn on_windows_the_pages_move_to_a_second_port_when_the_first_is_taken() {
    let host = "127.77.9.20";
    let _taken = TcpListener::bind((host, SYNC_PORT)).expect("the port is free for the test");
    let (_stage, running) = a_seed(host, &[]);
    if cfg!(windows) {
        assert!(running.sync_pages.is_some());
        let tip = get(host, FALLBACK_PORT, "/tip");
        assert!(
            tip.starts_with("HTTP/1.1 200"),
            "the second port answers: {tip}"
        );
    } else {
        // Elsewhere the node runs without its pages, as the Go program does.
        assert!(running.sync_pages.is_none());
    }
}

#[test]
fn a_miner_whose_seed_is_on_another_chain_is_not_started() {
    // A seed of a network that began a second later: another first block.
    let seed_stage = stage(&["--network", "devnet", "--no-mining"], false);
    let mut seed_plan = plan_for(&seed_stage, "127.77.9.6", &[]);
    seed_plan.chosen.network = test_network("devnet", |network| network.genesis_timestamp += 1);
    let _seed = start_within_a_limit(&seed_stage, seed_plan).expect("the seed starts");

    let address = test_address("a miner on the wrong chain");
    let stage = stage(&["--network", "devnet", "--miner-address", &address], false);
    let plan = plan_for(&stage, "127.77.9.7", &["127.77.9.6"]);
    let answer = match start_within_a_limit(&stage, plan) {
        Err(answer) => answer,
        Ok(running) => {
            running.switches.stop.store(true, Ordering::SeqCst);
            panic!("the miner was started:\n{}", stage.screen.text())
        }
    };
    assert_eq!(answer, 1);
    let screen = stage.screen.text();
    assert!(
        screen.contains("🚨 The other machines are on a DIFFERENT CHAIN from the one this program would run.\n   Asked: 127.77.9.6\n"),
        "{screen}"
    );
    assert!(screen.contains("   Nothing was mined."));
    assert!(!screen.contains("Catching up with the network"));

    // The same miner started alone on purpose is not asked.
    let alone = self::stage(
        &[
            "--network",
            "devnet",
            "--miner-address",
            &address,
            "--start-alone",
        ],
        false,
    );
    let running = started(&alone, "127.77.9.8", &["127.77.9.6"]);
    running.switches.stop.store(true, Ordering::SeqCst);
    assert!(
        alone
            .screen
            .text()
            .contains("🌐 --start-alone: not checking the other machines' chain before mining.")
    );
}

#[test]
fn a_miner_waits_for_a_silent_seed_and_goes_on_when_it_answers() {
    let address = test_address("a miner that waits");
    let stage = Arc::new(stage(
        &["--network", "devnet", "--miner-address", &address],
        false,
    ));
    let plan = plan_for(&stage, "127.77.9.10", &["127.77.9.9"]);
    let outcome: Arc<Mutex<Option<Started>>> = Arc::new(Mutex::new(None));
    {
        let (stage, outcome) = (Arc::clone(&stage), Arc::clone(&outcome));
        std::thread::spawn(move || {
            let result = start(&stage.program, plan);
            *outcome.lock().unwrap() = Some(result);
        });
    }
    assert!(
        until(
            || {
                stage.screen.text().contains("⏳ NOT MINING YET: none of the other machines answered, and this one has no blocks.")
            },
            Duration::from_secs(30)
        ),
        "the screen:\n{}",
        stage.screen.text()
    );
    assert!(stage.screen.text().contains("   Asked: 127.77.9.9\n"));
    // It goes on asking, and neither mines nor catches up meanwhile.
    std::thread::sleep(Duration::from_secs(1));
    assert!(outcome.lock().unwrap().is_none(), "the node did not wait");
    assert!(!stage.screen.text().contains("Catching up with the network"));

    let (_seed_stage, _seed) = a_seed("127.77.9.9", &[]);
    assert!(
        until(
            || outcome.lock().unwrap().is_some(),
            Duration::from_secs(40)
        ),
        "the node went on waiting:\n{}",
        stage.screen.text()
    );
    let running = outcome
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .expect("the node starts once its seed answers");
    assert!(
        stage
            .screen
            .text()
            .contains("✅ Another machine answered. Carrying on.\n")
    );
    assert!(
        until(
            || running.node.keeper.height() >= 1,
            Duration::from_secs(30)
        ),
        "the node does not mine after its seed answered"
    );
    running.switches.stop.store(true, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// c. What stops a node from starting
// ---------------------------------------------------------------------------

#[test]
fn a_node_whose_port_is_taken_is_not_started_and_says_why() {
    let host = "127.77.9.11";
    let _taken = TcpListener::bind((host, GOSSIP_PORT)).expect("the port is free for the test");
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let plan = plan_for(&stage, host, &[]);
    assert_eq!(start_within_a_limit(&stage, plan).err(), Some(1));
    let screen = stage.screen.text();
    assert!(
        screen.contains("\n🚨 This node cannot use port 39490: "),
        "{screen}"
    );
    assert!(screen.contains(
        "   Another copy of the node is probably running on this computer, or another program holds the port.\n   Close it and start again. The node has stopped; nothing was changed.\n"
    ));
    assert!(
        stage
            .log
            .text()
            .contains("🚨 Could not listen for other nodes on port 39490: ")
    );
    assert!(stage.log.text().contains(". Stopping.\n"));
}

fn chain_file(folder: &Path) -> std::path::PathBuf {
    folder.join("cvn_devnet.db")
}

#[test]
fn a_chain_file_of_another_network_is_refused() {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let other = test_network("devnet", |network| network.genesis_timestamp += 1);
    let other_first = other.genesis_block().hash;
    drop(StoredChain::open(chain_file(stage.folder.path()), other).expect("a chain file"));
    let plan = plan_for(&stage, "127.77.9.12", &[]);
    let ours = plan.chosen.network.genesis_block().hash;
    assert_eq!(start_within_a_limit(&stage, plan).err(), Some(1));
    assert_eq!(
        stage.screen.text().lines().skip(2).collect::<Vec<_>>(),
        vec![
            "🚨 the database cvn_devnet.db was started from a different genesis block than this network and anchor give.".to_string(),
            format!("   In the database:  {other_first}"),
            format!("   Expected here:    {ours}"),
            "   Use the same --network and --genesis-anchor as before, or move that file away to start afresh".to_string(),
        ]
    );
    // Nothing was opened.
    assert!(TcpStream::connect(("127.77.9.12", GOSSIP_PORT)).is_err());
}

#[test]
fn a_file_that_is_no_chain_file_is_refused() {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    std::fs::write(chain_file(stage.folder.path()), b"this is not a chain file").unwrap();
    let plan = plan_for(&stage, "127.77.9.13", &[]);
    let answer = start_within_a_limit(&stage, plan).err();
    let screen = stage.screen.text();
    // Go: a file its storage library cannot open ends the program with 2
    // and "CRITICAL STORAGE FAULT: Unable to allocate BoltDB file handles:
    // " and the library's own reason; a file it opened and found damaged
    // ends it with 1 and "DATABASE DAMAGED". This one is no database at
    // all, so it is the first. (The reason is the storage library's own
    // words.)
    assert_eq!(answer, Some(2), "{screen}");
    let told: Vec<&str> = screen.lines().skip(2).collect();
    assert_eq!(told.len(), 1, "{screen}");
    assert!(
        told[0].starts_with("🚨 CRITICAL STORAGE FAULT: Unable to allocate BoltDB file handles: ")
            && told[0].len()
                > "🚨 CRITICAL STORAGE FAULT: Unable to allocate BoltDB file handles: ".len(),
        "{screen}"
    );
    assert!(!screen.contains("DATABASE DAMAGED"), "{screen}");
    assert!(TcpStream::connect(("127.77.9.13", GOSSIP_PORT)).is_err());
}

#[test]
fn a_chain_file_another_program_holds_is_waited_for_without_a_word() {
    let stage = Arc::new(stage(&["--network", "devnet", "--no-mining"], false));
    let plan = plan_for(&stage, "127.77.9.14", &[]);
    let held = StoredChain::open(chain_file(stage.folder.path()), plan.chosen.network.clone())
        .expect("a chain file");
    let outcome: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
    {
        let (stage, outcome) = (Arc::clone(&stage), Arc::clone(&outcome));
        std::thread::spawn(move || {
            let result = start(&stage.program, plan);
            *outcome.lock().unwrap() = Some(result.is_ok());
        });
    }
    std::thread::sleep(Duration::from_millis(700));
    assert!(
        outcome.lock().unwrap().is_none(),
        "the node did not wait for the file"
    );
    assert!(
        !stage.screen.text().contains("🚨"),
        "{}",
        stage.screen.text()
    );
    drop(held);
    assert!(
        until(
            || outcome.lock().unwrap().is_some(),
            Duration::from_secs(20)
        ),
        "the node went on waiting for a file that is free"
    );
    assert_eq!(*outcome.lock().unwrap(), Some(true));
}

// ---------------------------------------------------------------------------
// d. What an earlier run left, and the settings file
// ---------------------------------------------------------------------------

#[test]
fn the_files_an_earlier_run_left_are_read() {
    // A private node with a seed calls its seed alone, so the node read
    // from the file is remembered and not called: its address is one set
    // aside for examples, which no test may reach out to. (A loopback
    // address is not remembered at all.)
    let stage = stage(&["--network", "devnet", "--no-mining", "--private"], false);
    let folder = stage.folder.path();
    let now = Moment::now();
    // A node reached before, and an address shut out a moment ago.
    let mut known = KnownNodes::new();
    known.remember_reachable("203.0.113.30:39490", now);
    known.remember_reachable("127.77.9.30:39490", now);
    assert_eq!(known.len(), 1, "set-up");
    std::fs::write(folder.join("peers_devnet.json"), known.text()).unwrap();
    let mut standing = Standing::new(|_| false);
    standing.ban("127.77.9.31", "set-up", now);
    assert!(standing.save_refusals(
        &folder.join("peers_devnet_refused.json").to_string_lossy(),
        now
    ));
    // And an address that delivered a block within the day.
    standing.note_good_block_from("203.0.113.32", now);
    assert!(standing.save_good_records(
        &folder.join("peers_devnet_good.json").to_string_lossy(),
        now
    ));

    let running = started(&stage, "127.77.9.15", &["127.77.9.33"]);
    assert!(running.node.mesh.has_good_record("203.0.113.32"));
    assert!(!running.node.mesh.has_good_record("203.0.113.30"));
    assert!(
        list_holds(
            &stage,
            "📒 [PEER CACHE] Loaded 1 known peers from peers_devnet.json."
        ),
        "the list: {:?}",
        listed(&stage)
    );
    assert!(list_holds(
        &stage,
        "🚫 [PEERS] 1 address(es) this node had shut out when it was stopped are still shut out, for ten minutes at most."
    ));
    assert!(running.node.mesh.is_refused("127.77.9.31"));
    let near = &running.node.joined.near;
    assert!(
        near.seeds_and_known()
            .contains(&"203.0.113.30:39490".to_string())
    );
    assert!(!near.may_call("203.0.113.30:39490"));
    assert!(near.may_call("127.77.9.33:39490"));
}

#[test]
fn an_address_shut_out_while_the_node_runs_is_written_to_its_file() {
    let (stage, running) = a_seed("127.77.9.17", &[]);
    let file = stage.folder.path().join("peers_devnet_refused.json");
    assert!(!file.exists(), "set-up: nothing is shut out yet");
    running.node.mesh.ban("203.0.113.77", "set-up");
    // The file is written within the five seconds between two looks.
    assert!(
        until(
            || std::fs::read_to_string(&file).is_ok_and(|text| text.contains("203.0.113.77")),
            Duration::from_secs(12)
        ),
        "the file of addresses shut out: {:?}",
        std::fs::read_to_string(&file)
    );
    // What it holds is what a node reads when it starts.
    let mut read_back = Standing::new(|_| false);
    let read = read_back.load_refusals(&file.to_string_lossy(), Moment::now());
    assert_eq!(read.taken, 1);
    assert!(read_back.is_refused("203.0.113.77", Moment::now()));
}

#[test]
fn the_nodes_listed_in_the_settings_file_are_read_again_when_it_changes() {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let settings = stage.folder.path().join("miner_config.json");
    std::fs::write(
        &settings,
        r#"{"mining": "off", "static_mesh_seeds": [" 127.77.9.40:39490 "]}"#,
    )
    .unwrap();
    let running = started(&stage, "127.77.9.16", &[]);
    let near = &running.node.joined.near;
    // Each entry trimmed, as the Go program trims it.
    assert_eq!(near.privacy.owner_named(), vec!["127.77.9.40:39490"]);
    assert!(
        near.seeds_and_known()
            .contains(&"127.77.9.40:39490".to_string())
    );

    std::fs::write(
        &settings,
        r#"{"mining": "off", "static_mesh_seeds": ["127.77.9.41:39490", "127.77.9.42:39490"]}"#,
    )
    .unwrap();
    assert!(
        until(
            || near.privacy.owner_named() == vec!["127.77.9.41:39490", "127.77.9.42:39490"],
            Duration::from_secs(10)
        ),
        "the owner's list is still {:?}",
        near.privacy.owner_named()
    );
    // With the list taken away, the seeds stand again: here there are none.
    std::fs::write(&settings, r#"{"mining": "off"}"#).unwrap();
    assert!(
        until(
            || near.privacy.owner_named().is_empty(),
            Duration::from_secs(10)
        ),
        "the owner's list is still {:?}",
        near.privacy.owner_named()
    );
}

// Go: `json.Unmarshal` reads values nested up to 10,000 deep and refuses one
// level more with "exceeded max depth". Go's own stacks grow as needed; here
// the reading and the letting go of what was read must not overflow a small
// stack, which is what a thread of a node's is.
#[test]
fn a_settings_file_nested_as_deep_as_go_allows_is_read_and_let_go_on_a_small_stack() {
    use cvn_node::start::chosen::{read_settings, settings_problem};
    use cvn_node::start::go_json::{MAX_NESTING_DEPTH, read_map};

    // `levels` of one kind of value, the innermost holding a one.
    let deep = |levels: usize, objects: bool| -> String {
        let (open, close) = if objects {
            ("{\"a\": ", "}")
        } else {
            ("[", "]")
        };
        let inner = if objects { "1" } else { "" };
        format!(
            "{{\"a\": {}{inner}{}, \"miner\": \"cpu\"}}",
            open.repeat(levels),
            close.repeat(levels)
        )
    };
    let on_a_small_stack = |work: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(work)
            .expect("a thread")
            .join()
            .expect("the reading overflowed the stack or failed");
    };
    // The top object is one level, so this many beneath it make 10,000.
    let beneath = MAX_NESTING_DEPTH - 1;
    for objects in [true, false] {
        let text = deep(beneath, objects);
        on_a_small_stack(Box::new(move || {
            let raw = text.into_bytes();
            let settings = read_settings(Some(&raw));
            assert_eq!(settings.text("miner"), "cpu");
            assert_eq!(settings_problem(Some(&raw)), None);
            let read = read_map(&raw).expect("a map");
            assert!(read.contains_key("a"));
            drop(read);
            drop(settings);
        }));
        // One level more is more than Go reads.
        let text = deep(beneath + 1, objects);
        on_a_small_stack(Box::new(move || {
            let raw = text.into_bytes();
            let fault = read_map(&raw).expect_err("one level too deep");
            assert_eq!(fault.said, "exceeded max depth");
            assert_eq!(read_settings(Some(&raw)).text("miner"), "");
            let problem = settings_problem(Some(&raw)).expect("a problem is reported");
            assert!(
                problem.ends_with("(what the program said: exceeded max depth)"),
                "{problem}"
            );
        }));
    }
}

// ---------------------------------------------------------------------------
// e. Small things
// ---------------------------------------------------------------------------

#[test]
fn a_moment_is_written_as_the_go_program_writes_it() {
    // 14 November 2026, 00:00 UTC: the development network's first day.
    assert_eq!(log_stamp_at(1_794_614_400), "2026/11/14 00:00:00");
    assert_eq!(log_stamp_at(0), "1970/01/01 00:00:00");
    assert_eq!(log_stamp_at(951_782_399), "2000/02/28 23:59:59");
    assert_eq!(log_stamp_at(951_782_400), "2000/02/29 00:00:00");
    assert_eq!(log_stamp_at(4_107_542_399), "2100/02/28 23:59:59");
    assert_eq!(log_stamp_at(4_107_542_400), "2100/03/01 00:00:00");
    assert_eq!(log_stamp_at(-1), "1969/12/31 23:59:59");
    assert_eq!(time_of_day_at(86_399), "23:59:59");
    assert_eq!(time_of_day_at(3_661), "01:01:01");
    // A machine eleven hours ahead of UTC shows its own time.
    let clock: Arc<dyn Clock> = Arc::new(SetClock::new());
    let (screen, log) = (Kept::new(), Kept::new());
    let voice = Voice::new(
        clock,
        11 * 3600,
        Box::new(screen.clone()),
        Box::new(log.clone()),
    );
    assert_eq!(voice.time_of_day(), time_of_day_at(NOW + 11 * 3600));
    voice.print("as it stands");
    voice.log("with its date");
    voice.announce("for the window too");
    assert_eq!(screen.text(), "as it stands\n");
    let stamp = log_stamp_at(NOW + 11 * 3600);
    assert_eq!(
        log.text(),
        format!("{stamp} with its date\n{stamp} for the window too\n")
    );
    assert_eq!(
        voice.with_list(|list| list.clone()),
        vec![format!("[{}] for the window too", voice.time_of_day())]
    );
}

#[test]
fn a_node_listens_where_its_network_says() {
    // Every address of the machine, as the Go program writes that.
    assert_eq!(listen_address("", 28080), ":28080");
    assert_eq!(listen_address("127.77.9.1", 28080), "127.77.9.1:28080");
    assert_eq!(listen_address("::1", 28080), "[::1]:28080");
}

#[test]
fn the_nodes_asked_before_joining_are_the_trusted_first_and_each_once() {
    let tiers = vec![
        vec!["a".to_string(), "b".to_string(), "a".to_string()],
        vec!["b".to_string(), "c".to_string()],
        vec!["c".to_string(), "d".to_string(), "a".to_string()],
    ];
    assert_eq!(
        nodes_to_ask_before_joining(&tiers),
        (
            vec!["a".to_string(), "b".to_string()],
            vec!["c".to_string(), "d".to_string()]
        )
    );
    assert_eq!(nodes_to_ask_before_joining(&[]), (Vec::new(), Vec::new()));
}

// Go: `joinBeforeMining`, "The named machines are all silent. Any other node
// that holds our first block shows the network is there."
#[test]
fn a_node_whose_named_machines_are_silent_goes_by_any_other_that_holds_its_first_block() {
    let ours = "5a".repeat(32);
    let network = test_network("devnet", |_| {});
    let run = |others_answer: Option<String>, rounds_until_it_answers: usize| {
        let asked_named = AtomicUsize::new(0);
        let asked_others = AtomicUsize::new(0);
        let waits = Mutex::new(Vec::new());
        let said = Mutex::new(Vec::new());
        let outcome = join_before_mining(
            &["cvn_miner".to_string()],
            true,
            &ours,
            &network,
            SYNC_PORT,
            Duration::from_secs(10),
            &Asking {
                tiers: &|| {
                    vec![
                        vec!["http://named:39491".to_string()],
                        vec!["http://other:39491".to_string()],
                    ]
                },
                first_block_of: &|source| {
                    if source.contains("named") {
                        asked_named.fetch_add(1, Ordering::SeqCst);
                        return None;
                    }
                    let round = asked_others.fetch_add(1, Ordering::SeqCst) + 1;
                    (round >= rounds_until_it_answers)
                        .then(|| others_answer.clone())
                        .flatten()
                },
                height: &|| 0,
                say: &|line| said.lock().unwrap().push(line),
                sleep: &|long| {
                    let mut waits = waits.lock().unwrap();
                    waits.push(long);
                    assert!(
                        waits.len() < ROUNDS_AT_MOST,
                        "the node went on waiting for ever: {ROUNDS_AT_MOST} rounds"
                    );
                },
            },
        );
        (
            outcome,
            asked_named.load(Ordering::SeqCst),
            said.into_inner().unwrap(),
            waits.into_inner().unwrap(),
        )
    };
    // Another node holds this node's first block: it carries on at once.
    let (outcome, asked, said, waits) = run(Some(ours.clone()), 1);
    assert_eq!(outcome, Outcome::CarryOn);
    assert_eq!((asked, said.len(), waits.len()), (1, 0, 0));
    // Another node on another chain says nothing of this one: the node
    // waits, ten seconds between rounds, and is told once.
    let (outcome, _, said, waits) = run(Some(ours.clone()), 3);
    assert_eq!(outcome, Outcome::CarryOn);
    assert_eq!(waits, vec![Duration::from_secs(10); 2]);
    assert_eq!(said.len(), 10, "{said:?}");
    assert_eq!(
        said[3],
        "   and asks again every 10 seconds. If it stays like this, check:"
    );
    assert_eq!(said[9], "✅ Another machine answered. Carrying on.");
}

// Go: `joinBeforeMining` asks the other nodes only when none of the named
// machines answered either way. A named machine that is on another chain has
// answered: the others are not asked, and the node is refused however many of
// them hold its first block.
#[test]
fn a_named_node_on_another_chain_is_believed_and_the_others_are_not_asked() {
    let ours = "5a".repeat(32);
    let theirs = "c3".repeat(32);
    let network = test_network("devnet", |_| {});
    let named = "http://named:39491".to_string();
    let (asked_named, asked_others) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let said = Mutex::new(Vec::new());
    let waits = AtomicUsize::new(0);
    let outcome = join_before_mining(
        &["cvn_miner".to_string()],
        true,
        &ours,
        &network,
        SYNC_PORT,
        Duration::from_secs(10),
        &Asking {
            tiers: &|| {
                vec![
                    vec!["http://named:39491".to_string()],
                    vec!["http://other:39491".to_string()],
                ]
            },
            first_block_of: &|source| {
                if source.contains("named") {
                    asked_named.fetch_add(1, Ordering::SeqCst);
                    Some(theirs.clone())
                } else {
                    asked_others.fetch_add(1, Ordering::SeqCst);
                    Some(ours.clone())
                }
            },
            height: &|| 0,
            say: &|line| said.lock().unwrap().push(line),
            sleep: &|_| {
                assert!(
                    waits.fetch_add(1, Ordering::SeqCst) < ROUNDS_AT_MOST,
                    "the node went on waiting for ever: {ROUNDS_AT_MOST} rounds"
                );
            },
        },
    );
    assert_eq!(
        outcome,
        Outcome::AnotherChain(other_chain_message(
            &[named],
            &ours,
            &theirs,
            &network,
            SYNC_PORT
        ))
    );
    assert_eq!(asked_named.load(Ordering::SeqCst), 1);
    assert_eq!(
        asked_others.load(Ordering::SeqCst),
        0,
        "the other nodes were asked although a named one had answered"
    );
    assert!(said.into_inner().unwrap().is_empty());
}

// Go: `showGenesis` writes " Genesis block pays:       %s CVN" with the
// amount the first block's reward pays, which is nothing on every network.
// (The sentence takes the amount through the same writer as any other, and
// the amount is nought, so that the writer cannot be told from the bare
// number by this text.)
#[test]
fn the_first_block_is_shown_with_what_it_pays() {
    let stage = stage(&["--network", "devnet", "--show-genesis"], false);
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert_eq!(answer, 0);
    let screen = stage.screen.text();
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.starts_with(" Genesis block date:"))
        .unwrap_or_else(|| panic!("the date of the first block is not shown:\n{screen}"));
    assert_eq!(
        lines[at + 1],
        " Genesis block pays:       0 CVN",
        "{screen}"
    );
}

// Go: `net.Listen("tcp", ":18080")`: a network that names no host is
// listened to on every address of the machine, for the other nodes, for the
// pages they download from and for the node's own state, and a second node
// on the same ports is told of the port as `:PORT`.
#[test]
fn a_node_whose_network_names_no_host_listens_on_every_address_of_the_machine() {
    // Ports of their own: no other test of this file opens these.
    let on_its_own_ports = |stage: &Stage| {
        let mut plan = plan_for(stage, "", &[]);
        plan.chosen.net.gossip_port = 39531;
        plan.chosen.net.sync_port = 39532;
        plan.chosen.places.status_port = 39533;
        plan.chosen.places.stratum_port = 39534;
        plan.chosen.places.sync_fallback_port = 39535;
        plan
    };
    // Private, so that no router is asked.
    let args = ["--network", "devnet", "--no-mining", "--private"];
    let stage = stage(&args, false);
    let running = start_within_a_limit(&stage, on_its_own_ports(&stage)).unwrap_or_else(|answer| {
        panic!(
            "the node was not started (the program's answer is {answer}):\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        )
    });
    assert!(running.sync_pages.is_some() && running.status_pages.is_some());
    // This machine's own address reaches each port, and so does another
    // address of the same machine.
    for host in ["127.0.0.1", "127.77.9.50"] {
        assert!(
            TcpStream::connect((host, 39531)).is_ok(),
            "nothing listens for other nodes at {host}"
        );
        let tip = get(host, 39532, "/tip");
        assert!(
            tip.starts_with("HTTP/1.1 200"),
            "the pages do not answer at {host}: {tip}"
        );
        let status = get(host, 39533, "/status");
        assert!(
            status.contains("\"status\":\"ONLINE\""),
            "the node's own state is not told at {host}: {status}"
        );
    }
    let screen = stage.screen.text();
    assert!(screen.contains("📡 Listening for other nodes on port 39531...\n"));

    // Another node on the same ports finds the first one holding them, and
    // is told of the address as Go's library writes one that names no host.
    let second = self::stage(&args, false);
    assert_eq!(
        start_within_a_limit(&second, on_its_own_ports(&second)).err(),
        Some(1)
    );
    let told = second.screen.text();
    assert!(
        told.contains("\n🚨 This node cannot use port 39531: listen tcp :39531: bind: "),
        "{told}"
    );
    assert!(
        second.log.text().contains(
            "🚨 Could not listen for other nodes on port 39531: listen tcp :39531: bind: "
        ),
        "{}",
        second.log.text()
    );
}

/// A RandomX engine that is none: no hash it gives has the work asked for.
struct NeverHasTheWork;

impl cvn_core::pow::RandomX for NeverHasTheWork {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0xff; 32])
    }
}

// Go: `StartChosenMiner` with the fast miner chosen, on a network mined with
// RandomX: the work server says where external miners can connect, and the
// owner is told the fast miner is not there yet (in the Rust program), and
// that the built-in miner mines.
#[test]
fn a_miner_that_chose_the_fast_miner_on_a_randomx_network_is_told_where_work_is_offered() {
    use cvn_core::network::{PowAlgorithm, PowEra};

    let address = test_address("a fast miner chosen");
    let stage = stage_with(
        &[
            "--network",
            "devnet",
            "--miner-address",
            &address,
            "--miner",
            "xmrig",
        ],
        false,
        Arc::new(NeverHasTheWork),
    );
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .expect("a port on this machine");
    let mut plan = plan_for(&stage, "127.77.9.51", &[]);
    plan.chosen.network = test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 32;
    });
    plan.chosen.places.stratum_port = i64::from(port);
    let running = start_within_a_limit(&stage, plan).unwrap_or_else(|answer| {
        panic!(
            "the node was not started (the program's answer is {answer}):\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        )
    });
    running.switches.stop.store(true, Ordering::SeqCst);
    assert_eq!(
        running.work_server.get().map(|offered| offered.to_string()),
        Some(format!("127.0.0.1:{port}"))
    );
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());

    let character = |code_point: u32| char::from_u32(code_point).expect("a character");
    let picture = character(0xfe0f);
    let work = format!(
        "{}{picture} [WORK SERVER] External miners can connect to 127.0.0.1:{port}.",
        character(0x26cf)
    );
    let fast = format!(
        "{}{picture} [MINER] The fast miner is not in the Rust program yet. Mining with the built-in miner.",
        character(0x26a0)
    );
    let log = stage.log.text();
    let stamp = log_stamp_at(NOW);
    let work_at = log
        .find(&format!("{stamp} {work}\n"))
        .unwrap_or_else(|| panic!("the work server's line is not in the log:\n{log}"));
    let fast_at = log
        .find(&format!("{stamp} {fast}\n"))
        .unwrap_or_else(|| panic!("the fast miner's line is not in the log:\n{log}"));
    assert!(
        work_at < fast_at,
        "the lines are in the wrong order:\n{log}"
    );
    assert!(list_holds(&stage, &work), "the list: {:?}", listed(&stage));
    assert!(list_holds(&stage, &fast), "the list: {:?}", listed(&stage));
    assert!(!list_holds(&stage, "works on RandomX networks only"));
}

#[test]
fn the_longer_averages_cover_an_hour_and_a_day_and_no_more() {
    // One reading of a million hashes a second, and then nothing mined.
    let mut readings = Readings::default();
    let first = readings.record(4_000_000, None);
    assert_eq!(first.last_hour, 1.0);
    let mut hour = first;
    for _ in 0..899 {
        hour = readings.record(0, None);
    }
    // Nine hundred readings make the hour: the first is still among them.
    assert_eq!(hour.last_hour, 1.0 / 900.0);
    assert_eq!(readings.record(0, None).last_hour, 0.0);
    let mut day = hour;
    for _ in 0..(21_600 - 901) {
        day = readings.record(0, None);
    }
    assert_eq!(day.last_day, 1.0 / 21_600.0);
    assert_eq!(readings.record(0, None).last_day, 0.0);
}

#[test]
fn a_fast_miner_is_found_where_the_go_program_looks_for_it() {
    let folder = tempfile::tempdir().unwrap();
    let name = fast_miner_file_name();
    assert!(!fast_miner_unpacked(None));
    assert!(!fast_miner_unpacked(Some(folder.path())));
    // A folder of that name is not the miner.
    std::fs::create_dir_all(folder.path().join("xmrig-cvn").join(name)).unwrap();
    assert!(!fast_miner_unpacked(Some(folder.path())));
    // One level further down, where it lands when the download is unpacked
    // into a folder made first.
    let deeper = folder.path().join("xmrig-cvn").join("xmrig-cvn");
    std::fs::create_dir_all(&deeper).unwrap();
    std::fs::write(deeper.join(name), b"a miner").unwrap();
    assert!(fast_miner_unpacked(Some(folder.path())));
    // Or beside the program itself.
    let beside = tempfile::tempdir().unwrap();
    std::fs::write(beside.path().join(name), b"a miner").unwrap();
    assert!(fast_miner_unpacked(Some(beside.path())));
}

#[test]
fn what_is_not_ported_is_refused_in_one_sentence() {
    let address = test_address("a pool");
    let cases: [(&[&str], &str); 8] = [
        (
            &["--network", "devnet", "--wallet"],
            "The wallet (--wallet)",
        ),
        (
            &["--network", "devnet", "--randomx-bench"],
            "The speed test (--randomx-bench)",
        ),
        (
            &["--network", "devnet", "--pool-pay"],
            "Paying out from a pool (--pool-pay)",
        ),
        (
            &["--network", "devnet", "--check-backup", "copy.db"],
            "Checking and putting back a backup (--check-backup)",
        ),
        (
            &["--network", "devnet", "--restore-backup=copy.db"],
            "Checking and putting back a backup (--restore-backup)",
        ),
        (
            &["--network", "devnet", "--check-pool-backup", "pool.db"],
            "A pool's record (--check-pool-backup)",
        ),
        (
            &["--network", "devnet", "--pool", &address],
            "A pool (--pool)",
        ),
        (
            &[
                "--network",
                "devnet",
                "--pool-mine",
                "pool.example",
                "--miner-address",
                &address,
            ],
            "Mining at a pool (--pool-mine)",
        ),
    ];
    for (args, what) in cases {
        let stage = stage(args, false);
        let Decided::Ends(answer) = decide(&stage.program) else {
            panic!("{args:?}: a node would be started");
        };
        assert_eq!(answer, 1, "{args:?}");
        assert_eq!(
            stage.screen.text().lines().last(),
            Some(not_ported_yet(what).as_str()),
            "{args:?}"
        );
        assert_eq!(
            not_ported_yet(what),
            format!("🚨 {what} is not in the Rust program yet. Use the Go program for it.")
        );
    }
    // A backup option with nothing after it asks for nothing, as in the Go
    // program, and the node's own start is what is refused next.
    let stage = stage(&["--network", "devnet", "--check-backup"], false);
    let Decided::Ends(1) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert!(
        stage
            .screen
            .text()
            .contains("🚨 this machine has no mining address.")
    );
}

// Go: `warmNextVerifyKey` makes the checking engine ready for the key of
// the block `KeyLagBlocks` above the newest, if that block is mined with
// RandomX, and says whether there was an engine to make.
#[test]
fn the_key_made_ready_ahead_is_that_of_the_block_a_keys_lag_above_the_newest() {
    use cvn_core::network::{PowAlgorithm, PowEra};

    const KEY_LAG: i64 = 5;
    // A node that does not mine, on a network mined with RandomX from one
    // height on, and the keys it asked to have made ready.
    let node_on = |host: &str, randomx_from: i64, there_was_one: bool| {
        let asked: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let noted = Arc::clone(&asked);
        let stage = stage_made(
            &["--network", "devnet", "--no-mining"],
            false,
            Arc::new(NeverHasTheWork),
            Arc::new(move |key: &[u8]| {
                noted.lock().unwrap().push(key.to_vec());
                there_was_one
            }),
        );
        let mut plan = plan_for(&stage, host, &[]);
        plan.chosen.network = test_network("devnet", |network| {
            network.pow_schedule = vec![PowEra {
                from_height: randomx_from,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 32,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 32;
            network.key_lag_blocks = KEY_LAG;
        });
        let first_block = plan.chosen.network.genesis_block().hash;
        let running = start_within_a_limit(&stage, plan).unwrap_or_else(|answer| {
            panic!(
                "the node was not started (the program's answer is {answer}):\n{}\n{}",
                stage.screen.text(),
                stage.log.text()
            )
        });
        assert_eq!(running.node.keeper.height(), 0);
        let made = warm_next_key(&stage.program, &running);
        let asked = asked.lock().unwrap().clone();
        let key = cvn_core::hash::decode_hex(&first_block).expect("the first block's hash");
        (made, asked, key)
    };

    // The newest block is the first, so the block looked at is at the
    // key's lag. It is mined with RandomX, and its key is the first block:
    // that key is made ready, once.
    let (made, asked, key) = node_on("127.77.9.52", KEY_LAG, true);
    assert!(made, "there was a key to make ready");
    assert_eq!(asked, vec![key]);

    // What is said is what the engine says: a key that is ready already
    // is asked about all the same, and nothing was made.
    let (made, asked, key) = node_on("127.77.9.53", KEY_LAG, false);
    assert!(!made);
    assert_eq!(asked, vec![key]);

    // RandomX begins one block above the block looked at: nothing is
    // asked for yet.
    let (made, asked, _) = node_on("127.77.9.54", KEY_LAG + 1, true);
    assert!(!made);
    assert!(asked.is_empty(), "asked for {asked:?}");
}

// Go: `minerStatus` reads what the last look at whether to mine left
// behind, and never waits for a look that is asking the seeds. Here the
// window reads a copy each look writes when it is done.
#[test]
fn what_the_window_says_of_mining_is_what_the_last_look_saw() {
    let (stage, running) = a_seed("127.77.9.55", &[]);
    // A hold that the next look lifts: this node has nobody to ask.
    let held = {
        let mut hold = running.hold.lock().unwrap();
        hold.set(true, "a reason made for the test");
        hold.clone()
    };
    assert!(held.is_active());
    *running.hold_seen.lock().unwrap() = held;
    look_at_readiness(&running, &stage.program.voice);
    let seen = running.hold_seen.lock().unwrap().clone();
    assert!(
        !seen.is_active(),
        "the window still shows a hold the look lifted"
    );
    assert_eq!(seen.status(false, 0), ("UP TO DATE".to_string(), true));
    assert!(!running.switches.hold.load(Ordering::SeqCst));
}
