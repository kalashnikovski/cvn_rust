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
use cvn_net::uplink::Uplinks;
use cvn_node::Clock;
use cvn_node::start::backups::{BackupSchedule, run_backup_command};
use cvn_node::start::chosen::{Miner, backup_settings, fast_miner_file_name, fast_miner_unpacked};
use cvn_node::start::join_check::{
    Asking, Outcome, join_before_mining, nodes_to_ask_before_joining, other_chain_message,
};
use cvn_node::start::newer_release;
use cvn_node::start::places::listen_address;
use cvn_node::start::run::{
    Decided, FILE_IN_USE_TOLD_AFTER, FILE_IN_USE_TOLD_EVERY, MakeReady, NAMES_LOOKED_UP_EVERY,
    Plan, Program, Running, SettingsWatch, decide, lag_watch_is_due, lag_watch_is_due_for,
    look_at_readiness, start, warm_next_key, window_round,
};
use cvn_node::start::voice::{Kept, Voice, file_stamp_at, log_stamp_at, time_of_day_at};
use cvn_node::start::window::Readings;
use cvn_store::StoredChain;
use cvn_store::backup::write_backup;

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
    /// The program's clock, for a test to let time pass on.
    clock: Arc<SetClock>,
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
    stage_made(args, on_screen, engine, Arc::new(|_, _| false))
}

/// The same, with what stands in for making a key's memory ready ahead.
fn stage_made(
    args: &[&str],
    on_screen: bool,
    engine: Arc<dyn cvn_core::pow::RandomX + Send + Sync>,
    make_ready: MakeReady,
) -> Stage {
    stage_changed(args, on_screen, |program| {
        program.engine = engine;
        program.make_ready = make_ready;
    })
}

/// A program in a folder of its own, with anything of what it is handed
/// changed before it is started.
fn stage_changed(args: &[&str], on_screen: bool, change: impl FnOnce(&mut Program)) -> Stage {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let (screen, log) = (Kept::new(), Kept::new());
    let set_clock = Arc::new(SetClock::new());
    let clock: Arc<dyn Clock> = set_clock.clone();
    let cleared = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&cleared);
    let mut command_line = vec!["cvn_miner".to_string()];
    command_line.extend(args.iter().map(|arg| arg.to_string()));
    let env: BTreeMap<String, String> = BTreeMap::new();
    let mut program = Program {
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
        engine: Arc::new(NoRandomX),
        make_ready: Arc::new(|_, _| false),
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
        // No test looks a name up on the network: no name stands for a number.
        look_up: Arc::new(|_| Vec::new()),
        wallet_world: cvn_node::start::wallet::WalletWorld::nobody_there(),
        fast_miner: cvn_node::start::fast_miner::OfTheMachine::plain(),
        watch_for_the_end: Arc::new(|_| {}),
    };
    change(&mut program);
    Stage {
        program: Arc::new(program),
        screen,
        log,
        cleared,
        clock: set_clock,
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
    // it does not mine.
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
    // Backups are made by the schedule, after two minutes (see the tests
    // of the schedule at the end of this file), so nothing about them is
    // said at the start.
    assert!(!list_holds(&stage, "[BACKUP]"));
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

// A private node does not ask GitHub whether a newer release is out,
// since GitHub would see its address, and says so once at its start. It
// used to ask all the same (the third round of outside review, part R13,
// N-05). A public node says nothing of it, and asks.
#[test]
fn a_private_node_does_not_ask_for_newer_releases_and_says_so_once() {
    let not_asked = "🔒 [PRIVATE] This node is private, so it does not ask GitHub whether a newer release of this program is out: GitHub would see its address. The releases are listed at https://github.com/kalashnikovski/cvn_rust/releases";
    assert_eq!(newer_release::NOT_ASKED_WHEN_PRIVATE, not_asked);
    assert!(!newer_release::is_asked(true, ""));
    assert!(newer_release::is_asked(false, ""));
    assert!(!newer_release::is_asked(false, "1"));

    let stage = stage(&["--network", "devnet", "--no-mining", "--private"], false);
    let _running = started(&stage, "127.77.9.80", &["127.77.9.81"]);
    let said = listed(&stage)
        .iter()
        .filter(|line| line.ends_with(not_asked))
        .count();
    assert_eq!(said, 1, "the list: {:?}", listed(&stage));

    let (stage, _running) = a_seed("127.77.9.82", &[]);
    assert!(
        !list_holds(&stage, "newer release"),
        "the list: {:?}",
        listed(&stage)
    );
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

// The outside review, round 2, part 3, F-02, the part that was left. A
// restore copies the backup beside the chain file, sets the chain file
// aside and moves the copy into its place. Ended in the instant between the
// two moves it leaves no chain file, and a node started then began a new
// chain from the first block without a word, with the whole chain lying
// beside it under two other names. The Go program does the same. Here such
// a node is not started, and its owner is told what lies there and what to
// do. Nothing is made and nothing is opened.
#[test]
fn a_node_does_not_begin_a_new_chain_where_a_restore_was_cut_off() {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let chain = chain_file(stage.folder.path());
    let working = stage.folder.path().join("cvn_devnet.db.restoring");
    let aside = stage
        .folder
        .path()
        .join("cvn_devnet.db.replaced-20261211-101500");
    std::fs::write(&working, b"the backup, copied and checked").unwrap();
    std::fs::write(&aside, b"the chain file that was set aside").unwrap();
    let plan = plan_for(&stage, "127.77.9.77", &[]);

    assert_eq!(start_within_a_limit(&stage, plan).err(), Some(1));
    let screen = stage.screen.text();
    assert_eq!(
        screen.lines().skip(2).collect::<Vec<_>>(),
        vec![
            "🚨 There is no chain file cvn_devnet.db here, and cvn_devnet.db.restoring lies beside its place: putting back a backup was cut off before it was done. The node is not started, since it would begin a new chain.",
            "   To finish it, put the backup back again (--restore-backup). The chain file that was set aside is cvn_devnet.db.replaced-20261211-101500: to go back to it, rename it to cvn_devnet.db.",
            "   To begin a new chain and download it again, remove cvn_devnet.db.restoring first.",
        ],
        "{screen}"
    );
    assert!(!chain.exists(), "a chain file was made");
    assert!(working.exists() && aside.exists(), "a file was taken away");
    assert!(TcpStream::connect(("127.77.9.77", GOSSIP_PORT)).is_err());
}

// The outside review, round 2, part 3, F-03, the part that was left. A
// check of a chain file its node never closed reads from a copy as large as
// the chain, `<file>.checking-<process id>`, and one that was ended (Ctrl+C,
// the power) leaves the copy. A later check cleared it away, and a node did
// not: it lay there until the file was next checked. A node now clears such
// copies of its own chain file away when it starts, and leaves every other
// file alone.
#[test]
fn a_node_clears_away_the_copies_a_check_left_of_its_chain_file() {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let left = stage.folder.path().join("cvn_devnet.db.checking-4242");
    let left_too = stage.folder.path().join("cvn_devnet.db.checking-4242-2");
    let aside = stage
        .folder
        .path()
        .join("cvn_devnet.db.replaced-20261211-101500");
    let others = stage.folder.path().join("cvn_devnet.db.notes");
    for file in [&left, &left_too, &aside, &others] {
        std::fs::write(file, b"left lying").unwrap();
    }
    let running = started(&stage, "127.77.9.78", &[]);

    assert!(
        !left.exists() && !left_too.exists(),
        "a copy left by a check is still there"
    );
    assert!(
        aside.exists() && others.exists(),
        "a file that is no copy of a check's was cleared away"
    );
    drop(running);
}

// Go: the database library waits for a file another program holds, for
// ever and without a word. The Rust program waits as long, and after five
// seconds tells its owner what it waits for, and again once a minute
// (number 101 in `PARITY.md`). The seconds are the program's clock's, which
// the test moves on.
#[test]
fn a_chain_file_another_program_holds_is_waited_for_and_the_owner_is_told_what_for() {
    assert_eq!(FILE_IN_USE_TOLD_AFTER, Duration::from_secs(5));
    assert_eq!(FILE_IN_USE_TOLD_EVERY, Duration::from_secs(60));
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
    const TOLD: &str = "⏳ The chain file cvn_devnet.db is held by another program, most likely another copy of the node running in this folder. This one waits for it to be let go.\n";
    let told = || stage.screen.text().matches(TOLD).count();
    std::thread::sleep(Duration::from_millis(700));
    assert!(
        outcome.lock().unwrap().is_none(),
        "the node did not wait for the file"
    );
    // Within the first five seconds nothing is said.
    assert_eq!(told(), 0, "{}", stage.screen.text());
    assert!(
        !stage.screen.text().contains("🚨"),
        "{}",
        stage.screen.text()
    );
    // Five seconds on, the owner is told, once.
    stage.clock.move_on(Duration::from_secs(5));
    assert!(
        until(|| told() == 1, Duration::from_secs(10)),
        "{}",
        stage.screen.text()
    );
    // It is not said again at each look at the file, nor fifty seconds
    // later; it is at a minute.
    stage.clock.move_on(Duration::from_secs(50));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(told(), 1, "{}", stage.screen.text());
    stage.clock.move_on(Duration::from_secs(10));
    assert!(
        until(|| told() == 2, Duration::from_secs(10)),
        "{}",
        stage.screen.text()
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(told(), 2, "{}", stage.screen.text());
    // And the node still waits, and says nothing but that.
    assert!(
        outcome.lock().unwrap().is_none(),
        "the node did not go on waiting for the file"
    );
    assert_eq!(
        stage.screen.text().lines().skip(2).collect::<Vec<_>>(),
        vec![TOLD.trim_end(); 2]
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

// The outside review, round 2, part 2, F-04. Go: `loadStaticMeshSeeds`
// reads the file again when it has changed, and a file it cannot read then
// gives the seeds, without a word. A file saved half-written while it is
// being edited so takes the owner's own nodes away from a running node.
// Here such a file changes nothing, and its owner is told.
#[test]
fn a_settings_file_damaged_while_the_node_runs_keeps_the_nodes_listed() {
    use cvn_node::start::chosen::SETTINGS_FILE_MAX_SIZE;
    const LISTED: &str = "127.77.9.73:39490";
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let settings = stage.folder.path().join("miner_config.json");
    std::fs::write(
        &settings,
        format!(r#"{{"mining": "off", "static_mesh_seeds": ["{LISTED}"]}}"#),
    )
    .unwrap();
    let running = started(&stage, "127.77.9.72", &[]);
    let near = &running.node.joined.near;
    let mut watch = SettingsWatch::begin(&stage.program, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec![LISTED]);

    // Saved half-written.
    std::fs::write(&settings, r#"{"mining": "off", "static_mesh_se"#).unwrap();
    watch.round(&running, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec![LISTED]);
    assert!(
        stage.log.text().contains(
            "miner_config.json was changed and cannot be read; the settings stay as they were"
        ),
        "{}",
        stage.log.text()
    );

    // Emptied: a file is empty for a moment each time it is written
    // again, and the watcher may look in that moment. It changes nothing,
    // and nothing is said of it.
    let said_before = stage.log.text().matches("cannot be read").count();
    std::fs::write(&settings, "").unwrap();
    watch.round(&running, Instant::now());
    std::fs::write(&settings, " \n").unwrap();
    watch.round(&running, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec![LISTED]);
    assert_eq!(
        stage.log.text().matches("cannot be read").count(),
        said_before
    );

    // Larger than a settings file is read for.
    let large = format!(
        r#"{{"mining": "off", "static_mesh_seeds": ["127.77.9.74:39490"], "note": "{}"}}"#,
        "a".repeat(SETTINGS_FILE_MAX_SIZE)
    );
    std::fs::write(&settings, large).unwrap();
    watch.round(&running, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec![LISTED]);
    assert!(
        stage.log.text().contains("is larger than"),
        "{}",
        stage.log.text()
    );

    // Written whole again, it is read.
    std::fs::write(
        &settings,
        r#"{"mining": "off", "static_mesh_seeds": ["127.77.9.75:39490"]}"#,
    )
    .unwrap();
    watch.round(&running, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec!["127.77.9.75:39490"]);

    // Taken away, it lists no nodes, as before: the seeds stand.
    std::fs::remove_file(&settings).unwrap();
    watch.round(&running, Instant::now());
    assert!(near.privacy.owner_named().is_empty());
}

// Each node listed under `static_mesh_seeds` is a machine's name or number
// and a port from 1 to 65535 (`HOST:PORT`, an IPv6 number in brackets),
// and at most 64 are listed. A list that holds anything else is a mistake
// in the file: the start stops on it, and while the node runs the nodes
// listed stay as they were and the owner is told. A bare name used to
// stand in place of the seeds and fail every call, and a list had no
// limit, with a thread started for each entry every fifteen seconds (the
// third round of outside review, part R13, N-10). Entries that are no
// text, and blank ones, are still dropped, as the Go program drops them.
#[test]
fn the_nodes_listed_in_the_settings_file_are_held_to_host_and_port() {
    use cvn_node::start::chosen::{LISTED_NODES_AT_MOST, settings_problem};

    assert_eq!(LISTED_NODES_AT_MOST, 64);
    let problem = |list: &str| {
        settings_problem(Some(
            format!(r#"{{"static_mesh_seeds": {list}}}"#).as_bytes(),
        ))
    };
    for sound in [
        r#"["203.0.113.5:28080"]"#,
        r#"[" seed.example.org:28080 ", "a:1", "a-b.c9:65535"]"#,
        r#"["[2001:db8::5]:28080", "[::1]:1"]"#,
        r#"["127.0.0.1:28080", "localhost:28080"]"#,
        r#"["", 5, null, " ", "a:1"]"#,
        r#"[]"#,
        r#""not a list""#,
    ] {
        assert_eq!(problem(sound), None, "{sound}");
    }
    let sixty_four: Vec<String> = (1..=64)
        .map(|n| format!("\"203.0.113.{n}:28080\""))
        .collect();
    assert_eq!(problem(&format!("[{}]", sixty_four.join(","))), None);
    let sixty_five = format!("[{},\"203.0.113.65:28080\"]", sixty_four.join(","));
    assert_eq!(
        problem(&sixty_five).as_deref(),
        Some(
            "miner_config.json lists 65 nodes under static_mesh_seeds, and at most 64 are read, so none of it can be used."
        )
    );
    for (entry, shown) in [
        ("seed.example.org", "\"seed.example.org\""),
        ("203.0.113.5", "\"203.0.113.5\""),
        ("2001:db8::5", "\"2001:db8::5\""),
        ("2001:db8::5:28080", "\"2001:db8::5:28080\""),
        ("203.0.113.5:0", "\"203.0.113.5:0\""),
        ("203.0.113.5:65536", "\"203.0.113.5:65536\""),
        ("203.0.113.5:080", "\"203.0.113.5:080\""),
        ("203.0.113.5:+80", "\"203.0.113.5:+80\""),
        ("203.0.113.5:", "\"203.0.113.5:\""),
        (":28080", "\":28080\""),
        (
            "http://seed.example.org:28080",
            "\"http://seed.example.org:28080\"",
        ),
        ("seed example.org:28080", "\"seed example.org:28080\""),
        ("seed_1.example.org:28080", "\"seed_1.example.org:28080\""),
        ("-seed.example.org:28080", "\"-seed.example.org:28080\""),
        ("256.1.1.1:28080", "\"256.1.1.1:28080\""),
        ("[seed.example.org]:28080", "\"[seed.example.org]:28080\""),
        ("[203.0.113.5]:28080", "\"[203.0.113.5]:28080\""),
    ] {
        assert_eq!(
            problem(&format!(r#"["203.0.113.9:28080", "{entry}"]"#)),
            Some(format!(
                "miner_config.json lists {shown} under static_mesh_seeds, which is not a node's address and port, so none of it can be used.\n   Write each node as HOST:PORT, such as \"203.0.113.5:28080\", \"seed.example.org:28080\" or \"[2001:db8::5]:28080\"."
            )),
            "{entry}"
        );
    }
    // A long entry is shown in part.
    let long = format!("{}.org", "a".repeat(300));
    let shown = problem(&format!(r#"["{long}:28080"]"#)).unwrap();
    assert!(
        shown.starts_with(&format!(
            "miner_config.json lists \"{}...\" under",
            "a".repeat(64)
        )),
        "{shown}"
    );

    // At the start.
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    std::fs::write(
        stage.folder.path().join("miner_config.json"),
        r#"{"static_mesh_seeds": ["seed.example.org"]}"#,
    )
    .unwrap();
    assert_eq!(ends(&stage), 1);
    assert!(
        stage
            .screen
            .text()
            .contains("🚨 miner_config.json lists \"seed.example.org\" under static_mesh_seeds"),
        "{}",
        stage.screen.text()
    );

    // While the node runs.
    const LISTED: &str = "127.77.9.83:39490";
    let stage = self::stage(&["--network", "devnet", "--no-mining"], false);
    let settings = stage.folder.path().join("miner_config.json");
    std::fs::write(
        &settings,
        format!(r#"{{"mining": "off", "static_mesh_seeds": ["{LISTED}"]}}"#),
    )
    .unwrap();
    let running = started(&stage, "127.77.9.84", &[]);
    let near = &running.node.joined.near;
    let mut watch = SettingsWatch::begin(&stage.program, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec![LISTED]);
    std::fs::write(
        &settings,
        r#"{"mining": "off", "static_mesh_seeds": ["127.77.9.85"]}"#,
    )
    .unwrap();
    watch.round(&running, Instant::now());
    assert_eq!(near.privacy.owner_named(), vec![LISTED]);
    assert!(
        stage.log.text().contains(
            "miner_config.json was changed and cannot be read; the settings stay as they were until it can. miner_config.json lists \"127.77.9.85\" under static_mesh_seeds"
        ),
        "{}",
        stage.log.text()
    );
}

// A new mining address is saved by writing the whole file anew beside the
// old one and moving it into its place, so that the file is never seen
// half-written, and a file the settings file was a second name of (a hard
// link) is left as it was. It used to be written over where it stood. What
// is read of the old file is held to the settings file's largest size, and
// a file that cannot be read is not written over (the third round of
// outside review, part R13, N-18).
#[test]
fn a_new_mining_address_is_saved_by_a_new_file_moved_into_place() {
    use cvn_node::start::chosen::{read_settings_in, save_miner_address};

    let folder = tempfile::tempdir().unwrap();
    let settings = folder.path().join("miner_config.json");
    let elsewhere = folder.path().join("another name.json");
    const BEFORE: &str = r#"{"miner": "builtin"}"#;
    std::fs::write(&elsewhere, BEFORE).unwrap();
    std::fs::hard_link(&elsewhere, &settings).unwrap();
    // What a write cut off before left behind.
    std::fs::write(folder.path().join("miner_config.json.writing"), "{").unwrap();

    let address = test_address("saved");
    save_miner_address(folder.path(), &address).unwrap();
    let saved = read_settings_in(folder.path());
    assert_eq!(saved.text("miner_address"), address);
    assert_eq!(saved.text("miner"), "builtin");
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), BEFORE);
    let mut names: Vec<String> = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["another name.json", "miner_config.json"]);

    // A settings file that cannot be read (here a folder) is not written
    // over, and the owner is told why.
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("miner_config.json")).unwrap();
    assert!(save_miner_address(folder.path(), &address).is_err());
    assert!(folder.path().join("miner_config.json").is_dir());
}

#[test]
fn a_settings_file_is_read_for_no_more_than_its_largest_size() {
    use cvn_node::start::chosen::{
        SETTINGS_FILE_MAX_SIZE, read_settings, read_settings_file, read_settings_in,
        settings_problem,
    };
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("miner_config.json");
    assert_eq!(read_settings_file(&file).unwrap(), None);

    let whole =
        |padding: usize| format!(r#"{{"miner": "xmrig", "note": "{}"}}"#, "a".repeat(padding));
    // Within the size: read as before.
    std::fs::write(&file, whole(SETTINGS_FILE_MAX_SIZE - 100)).unwrap();
    let raw = read_settings_file(&file).unwrap().unwrap();
    assert_eq!(settings_problem(Some(&raw)), None);
    assert_eq!(read_settings_in(folder.path()).text("miner"), "xmrig");

    // Larger: no more of it is taken in than shows that it is larger, none
    // of it is used, and its owner is told why.
    std::fs::write(&file, whole(3 * SETTINGS_FILE_MAX_SIZE)).unwrap();
    let raw = read_settings_file(&file).unwrap().unwrap();
    assert_eq!(raw.len(), SETTINGS_FILE_MAX_SIZE + 1);
    assert_eq!(read_settings(Some(&raw)).text("miner"), "");
    assert_eq!(read_settings_in(folder.path()).text("miner"), "");
    let problem = settings_problem(Some(&raw)).expect("a problem is reported");
    assert!(problem.contains("is larger than"), "{problem}");
    assert!(!problem.contains("missing comma"), "{problem}");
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
    // A list that holds blank space alone names no node, and does not
    // stand in place of the seeds: here there are none. (The Go program
    // keeps one empty entry for the first of these two, which then stands
    // in place of the seeds: number 99 in `PARITY.md`.)
    std::fs::write(
        &settings,
        r#"{"mining": "off", "static_mesh_seeds": ["   ", "\t"]}"#,
    )
    .unwrap();
    assert!(
        until(
            || near.privacy.owner_named().is_empty(),
            Duration::from_secs(10)
        ),
        "the owner's list is still {:?}",
        near.privacy.owner_named()
    );
    assert!(near.seeds_and_known().is_empty());
    std::fs::write(
        &settings,
        r#"{"mining": "off", "static_mesh_seeds": ["127.77.9.43:39490"]}"#,
    )
    .unwrap();
    assert!(
        until(
            || near.privacy.owner_named() == vec!["127.77.9.43:39490"],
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

// Number 99 in `PARITY.md`, where the settings file is read.
#[test]
fn blank_entries_in_the_list_of_nodes_are_dropped() {
    use cvn_node::start::chosen::read_settings;

    let listed = |file: &str| read_settings(Some(file.as_bytes())).listed_nodes;
    assert_eq!(
        listed(r#"{"static_mesh_seeds": ["  ", " a:1 ", "", "\t\n", 5, "b:2"]}"#),
        vec!["a:1", "b:2"]
    );
    // The Go program reads one empty entry here.
    assert!(listed(r#"{"static_mesh_seeds": ["   "]}"#).is_empty());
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
    // Ports of their own: no other test of this file opens these. They are
    // below 32768, where Linux begins to hand ports out by itself: a port of
    // every address is refused while any program holds the same number at
    // one address, and the other tests are given such ports all the while
    // (Windows hands out none below 49152).
    let on_its_own_ports = |stage: &Stage| {
        let mut plan = plan_for(stage, "", &[]);
        plan.chosen.net.gossip_port = 29531;
        plan.chosen.net.sync_port = 29532;
        plan.chosen.places.status_port = 29533;
        plan.chosen.places.stratum_port = 29534;
        plan.chosen.places.sync_fallback_port = 29535;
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
    assert!(
        running.sync_pages.is_some() && running.status_pages.is_some(),
        "a port of the pages could not be had (the pages for other nodes: {}, the node's own state: {}):\n{}\n{}",
        running.sync_pages.is_some(),
        running.status_pages.is_some(),
        stage.screen.text(),
        stage.log.text()
    );
    // This machine's own address reaches each port, and so does another
    // address of the same machine.
    for host in ["127.0.0.1", "127.77.9.50"] {
        assert!(
            TcpStream::connect((host, 29531)).is_ok(),
            "nothing listens for other nodes at {host}"
        );
        let tip = get(host, 29532, "/tip");
        assert!(
            tip.starts_with("HTTP/1.1 200"),
            "the pages do not answer at {host}: {tip}"
        );
        let status = get(host, 29533, "/status");
        assert!(
            status.contains("\"status\":\"ONLINE\""),
            "the node's own state is not told at {host}: {status}"
        );
    }
    let screen = stage.screen.text();
    assert!(screen.contains("📡 Listening for other nodes on port 29531...\n"));

    // Another node on the same ports finds the first one holding them, and
    // is told of the address as Go's library writes one that names no host.
    let second = self::stage(&args, false);
    assert_eq!(
        start_within_a_limit(&second, on_its_own_ports(&second)).err(),
        Some(1)
    );
    let told = second.screen.text();
    assert!(
        told.contains("\n🚨 This node cannot use port 29531: listen tcp :29531: bind: "),
        "{told}"
    );
    assert!(
        second.log.text().contains(
            "🚨 Could not listen for other nodes on port 29531: listen tcp :29531: bind: "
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
// RandomX, and no fast miner on the machine: the work server says where
// external miners can connect, and the owner is told where to get the fast
// miner and where to put it, and that the built-in miner mines.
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
        "{}{picture} [MINER] the CVN edition of XMRig was not found. Download it from https://github.com/kalashnikovski/cvn-xmrig/releases and unpack it so that {} is in a folder named xmrig-cvn inside the folder this program is in ({}), or point to it with --xmrig-path. Mining with the built-in miner.",
        character(0x26a0),
        fast_miner_file_name(),
        stage.folder.path().join("where the program is").display()
    );
    assert!(!running.switches.fast_miner.load(Ordering::SeqCst));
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

// Go: `StartChosenMiner` with a fast miner unpacked beside the program,
// and nothing said about which miner to use: it is asked which edition it
// is, started, and the built-in miner stands by. The file here says it is
// the CVN edition (what it would print is stood in for) and is no program,
// so it cannot be started; after three tries the built-in miner takes
// over, as it does when a real one keeps failing.
#[test]
fn a_fast_miner_beside_the_program_is_started_and_given_up_on_when_it_cannot_run() {
    use cvn_core::network::{PowAlgorithm, PowEra};
    use cvn_node::start::fast_miner::Times;

    let address = test_address("a fast miner beside the program");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&asked);
    let stage = stage_changed(
        &["--network", "devnet", "--miner-address", &address],
        false,
        move |program| {
            let beside = program
                .program_folder
                .clone()
                .expect("the folder the program is in")
                .join("xmrig-cvn");
            std::fs::create_dir_all(&beside).expect("a folder for the miner");
            std::fs::write(beside.join(fast_miner_file_name()), b"not a program")
                .expect("a file for the miner");
            program.fast_miner.version_of = Arc::new(move |path: &Path| {
                noted.lock().unwrap().push(path.to_path_buf());
                Ok("XMRig-CVN 6.26.0
 built on Nov 14 2026 with MSVC 2022
"
                .to_string())
            });
            program.fast_miner.times = Times {
                restart_pause: Duration::from_millis(50),
                ..Times::default()
            };
        },
    );
    let miner = stage
        .folder
        .path()
        .join("where the program is")
        .join("xmrig-cvn")
        .join(fast_miner_file_name());
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .expect("a port on this machine");
    let mut plan = plan_for(&stage, "127.77.9.64", &[]);
    // Nobody chose: the folder beside the program is the choice.
    assert_eq!(plan.miner, Miner::Xmrig);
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
            "the node was not started (the program's answer is {answer}):
{}
{}",
            stage.screen.text(),
            stage.log.text()
        )
    });
    assert_eq!(*asked.lock().unwrap(), vec![miner.clone()]);
    assert!(
        list_holds(
            &stage,
            &format!("[MINER] Starting the fast miner: {}", miner.display())
        ),
        "the list: {:?}",
        listed(&stage)
    );
    assert!(
        until(
            || list_holds(&stage, "The built-in miner is taking over."),
            Duration::from_secs(20)
        ),
        "the list: {:?}",
        listed(&stage)
    );
    assert!(!running.switches.fast_miner.load(Ordering::SeqCst));
    assert!(list_holds(
        &stage,
        "[MINER] The fast miner failed 3 times in a row ("
    ));
    assert_eq!(
        listed(&stage)
            .iter()
            .filter(|line| line.contains("The fast miner is not running ("))
            .count(),
        2,
        "the list: {:?}",
        listed(&stage)
    );
    running.switches.stop.store(true, Ordering::SeqCst);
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

// `"xmrig_path"` in the settings file is run, to be asked which edition
// it is, before anything else is known of it. It must be the whole path of
// a file on this machine: a path from the folder the program was started
// in, a share of another machine (`\\host\share\...`, `//host/...`) and a
// device's name (`\\?\...`, `\\.\...`) are refused, with a plain message,
// and nothing is run. Any of them used to be run (the third round of
// outside review, part R13, N-03). The command line's `--xmrig-path` is
// typed by the owner and is read as it was.
#[test]
fn the_settings_file_may_name_the_fast_miner_by_its_whole_path_on_this_machine_only() {
    use cvn_node::start::chosen::SettingsFile;
    use cvn_node::start::fast_miner::{VersionOf, locate_fast_miner};

    let folder = tempfile::tempdir().unwrap();
    let miner = folder.path().join("xmrig-cvn").join(fast_miner_file_name());
    std::fs::create_dir_all(miner.parent().unwrap()).unwrap();
    std::fs::write(&miner, b"a miner").unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&asked);
    let cvn: VersionOf = Arc::new(move |path: &Path| {
        noted.lock().unwrap().push(path.to_path_buf());
        Ok("XMRig-CVN 6.26.0\n".to_string())
    });
    let located = |given: &str| {
        let mut settings = SettingsFile::default();
        settings
            .texts
            .insert("xmrig_path".to_string(), given.to_string());
        locate_fast_miner(
            &["cvn_miner".to_string()],
            &settings,
            None,
            folder.path(),
            &cvn,
        )
    };
    // Its whole path, and its folder's.
    let whole = miner.to_string_lossy().into_owned();
    assert_eq!(located(&whole), Ok(miner.clone()));
    let its_folder = miner.parent().unwrap().to_string_lossy().into_owned();
    assert_eq!(located(&its_folder), Ok(miner.clone()));
    assert_eq!(asked.lock().unwrap().len(), 2);

    asked.lock().unwrap().clear();
    let relative = format!("xmrig-cvn/{}", fast_miner_file_name());
    for refused in [
        relative.as_str(),
        "xmrig-cvn",
        r"\\host\share\xmrig.exe",
        "//host/share/xmrig",
        r"\/host\share\xmrig.exe",
        r"\\?\UNC\host\share\xmrig.exe",
        r"\\?\C:\xmrig-cvn\xmrig.exe",
        r"\\.\C:\xmrig-cvn\xmrig.exe",
        r"\\.\pipe\xmrig",
        r"C:xmrig.exe",
        r"\xmrig-cvn\xmrig.exe",
    ] {
        let why = located(refused).expect_err(refused);
        assert_eq!(
            why,
            format!(
                "\"xmrig_path\" in miner_config.json must be the whole path of the miner on this machine, such as {}, and {refused} is not; a path from the folder the program was started in, a shared folder of another machine and a device are not taken from that file",
                if cfg!(windows) {
                    r"C:\cvn\xmrig-cvn\xmrig.exe"
                } else {
                    "/opt/cvn/xmrig-cvn/xmrig"
                }
            ),
            "{refused}"
        );
    }
    assert!(asked.lock().unwrap().is_empty(), "{:?}", asked.lock());

    // The command line is the owner's own, and is read as before.
    assert_eq!(
        locate_fast_miner(
            &[
                "cvn_miner".to_string(),
                "--xmrig-path".to_string(),
                "xmrig-cvn".to_string()
            ],
            &SettingsFile::default(),
            None,
            folder.path(),
            &cvn,
        ),
        Ok(miner.clone())
    );
}

// The speed test (`--randomx-bench`, `randomx_bench.go`): it measures the
// engine, starts no node and ends with nought.
/// An engine that takes a thousandth of a second for a hash, and notes the
/// keys and inputs it was given.
#[derive(Default)]
struct QuickEngine {
    given: std::sync::Mutex<Vec<(Vec<u8>, Vec<u8>)>>,
}

impl cvn_core::pow::RandomX for QuickEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        std::thread::sleep(std::time::Duration::from_millis(1));
        self.given
            .lock()
            .unwrap()
            .push((key.to_vec(), input.to_vec()));
        Some([1; 32])
    }
}

/// An engine that hashes four times and then fails.
#[derive(Default)]
struct TiringEngine {
    hashed: std::sync::atomic::AtomicUsize,
}

impl cvn_core::pow::RandomX for TiringEngine {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        std::thread::sleep(std::time::Duration::from_millis(1));
        let before = self
            .hashed
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        (before < 4).then_some([1; 32])
    }
}

// An engine that fails part way is said in lines of their own before the
// result, and the result is still given, with nought as the answer.
#[test]
fn the_speed_test_says_so_when_a_thread_stops_early() {
    let stage = stage_with(
        &[
            "--network",
            "devnet",
            "--randomx-bench",
            "--threads",
            "2",
            "--seconds",
            "1",
        ],
        false,
        Arc::new(TiringEngine::default()),
    );
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert_eq!(answer, 0);
    let text = stage.screen.text();
    let lines: Vec<&str> = text.lines().collect();
    let said = lines
        .iter()
        .position(|line| line.starts_with(" Some threads could not be started or stopped early"))
        .expect("nothing is said of the thread that stopped");
    assert_eq!(lines[said - 1], "-".repeat(68));
    assert!(lines[said + 1].starts_with(" hashed, and the figure for a thread"));
    assert!(
        lines[said + 2].starts_with(" Result: "),
        "{}",
        lines[said + 2]
    );
    assert!(lines[said + 3].ends_with(" hashes per second per thread"));
}

// Where no memory can be made for the key, the speed test says so and
// ends, with nought as the Go program does.
#[test]
fn the_speed_test_says_so_when_the_engine_cannot_be_made_ready() {
    let stage = stage(&["--network", "devnet", "--randomx-bench"], false);
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert_eq!(answer, 0);
    let text = stage.screen.text();
    let last = text.lines().last().expect("a line");
    assert!(last.starts_with("🚨 Could not prepare RandomX:"), "{last}");
    assert!(!text.contains("Measuring"));
}

#[test]
fn the_speed_test_measures_the_engine_and_starts_no_node() {
    let engine = Arc::new(QuickEngine::default());
    let stage = stage_with(
        &[
            "--network",
            "devnet",
            "--randomx-bench",
            "--threads",
            "2",
            "--seconds",
            "1",
        ],
        false,
        engine.clone(),
    );
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert_eq!(answer, 0);
    let text = stage.screen.text();
    let lines: Vec<&str> = text.lines().collect();
    let from = lines
        .iter()
        .position(|line| line.contains("CVN RANDOMX SPEED TEST"))
        .expect("the heading");
    let rule = "=".repeat(68);
    assert_eq!(lines[from - 1], rule);
    assert_eq!(lines[from], "⚙️  CVN RANDOMX SPEED TEST");
    assert_eq!(lines[from + 1], rule);
    assert_eq!(lines[from + 2], " Threads: 2   Duration: 1 s");
    assert!(
        lines[from + 3].starts_with(" Mode: low-memory   Set-up time: "),
        "{}",
        lines[from + 3]
    );
    // Go: `fmt.Println(" Threads pinned to processor threads: yes")`,
    // whenever `CVN_NO_PINNING` is not set.
    assert_eq!(lines[from + 4], " Threads pinned to processor threads: yes");
    let from = from + 1;
    assert_eq!(lines[from + 4], " Measuring...");
    assert_eq!(lines[from + 5], "-".repeat(68));
    let total: f64 = lines[from + 6]
        .strip_prefix(" Result: ")
        .and_then(|rest| rest.strip_suffix(" hashes per second in total"))
        .expect("the total")
        .parse()
        .expect("a number");
    let each: f64 = lines[from + 7]
        .strip_prefix("         ")
        .and_then(|rest| rest.strip_suffix(" hashes per second per thread"))
        .expect("the share of a thread")
        .parse()
        .expect("a number");
    assert!(total >= 1.0, "nothing was hashed in a second");
    assert!((each - total / 2.0).abs() <= 1.0, "{each} of {total}");
    assert_eq!(lines[from + 8], rule);
    assert_eq!(lines.len(), from + 9, "nothing is said after the result");
    // Every hash was under the speed test's key, of 32 bytes, from one of
    // the two threads, and each thread counted up from nought.
    let given = engine.given.lock().unwrap();
    assert!(given.len() as f64 >= total);
    for thread in 0..2u32 {
        let mut counts: Vec<u32> = given
            .iter()
            .filter(|(_, input)| input[4..8] == thread.to_le_bytes())
            .map(|(_, input)| u32::from_le_bytes(input[..4].try_into().unwrap()))
            .collect();
        counts.sort_unstable();
        counts.dedup();
        assert!(counts.len() > 1, "thread {thread} hashed nothing");
        assert_eq!(counts, (0..counts.len() as u32).collect::<Vec<_>>());
    }
    for (key, input) in given.iter() {
        assert_eq!(key.as_slice(), b"CVN speed test key");
        assert_eq!(input.len(), 32);
        assert!(input[4..8] == 0u32.to_le_bytes() || input[4..8] == 1u32.to_le_bytes());
    }
}

/// An engine that mines another way than it checks, and says which.
struct MiningEngine {
    mode: cvn_core::pow::MiningMode,
    checked: std::sync::atomic::AtomicUsize,
    /// The numbers of the workers that asked to be tied to a processor
    /// thread.
    settled: Mutex<Vec<usize>>,
}

impl cvn_core::pow::RandomX for MiningEngine {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.checked
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some([1; 32])
    }

    fn mine(&self, _published: bool, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        std::thread::sleep(std::time::Duration::from_millis(1));
        Some([1; 32])
    }

    fn mining_mode(&self) -> Option<cvn_core::pow::MiningMode> {
        Some(self.mode)
    }

    fn settle_worker(&self, worker: usize) -> bool {
        self.settled.lock().expect("a list").push(worker);
        true
    }
}

/// What the speed test says of its mode with an engine mining in one, and
/// the lines before that one from the count of threads on.
fn speed_test_mode_lines(mode: cvn_core::pow::MiningMode, light: bool) -> Vec<String> {
    speed_test_lines_with(mode, if light { "CVN_RANDOMX_LIGHT" } else { "" })
}

/// The same, with one setting of the environment set, or none.
fn speed_test_lines_with(mode: cvn_core::pow::MiningMode, set: &'static str) -> Vec<String> {
    let engine = Arc::new(MiningEngine {
        mode,
        checked: std::sync::atomic::AtomicUsize::new(0),
        settled: Mutex::new(Vec::new()),
    });
    let handed = engine.clone();
    let stage = stage_changed(
        &[
            "--network",
            "devnet",
            "--randomx-bench",
            "--threads",
            "1",
            "--seconds",
            "1",
        ],
        false,
        move |program| {
            program.engine = handed;
            if !set.is_empty() {
                program.getenv = Arc::new(move |name| {
                    if name == set {
                        "1".to_string()
                    } else {
                        String::new()
                    }
                });
            }
        },
    );
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert_eq!(answer, 0);
    // The engine a miner hashes with is what is measured: the checking
    // hash is never asked for.
    assert_eq!(engine.checked.load(std::sync::atomic::Ordering::SeqCst), 0);
    // Go: `pinMiningThread(thread)` in each thread of the test. The one
    // thread asked to be tied, as worker nought.
    assert_eq!(*engine.settled.lock().expect("a list"), [0]);
    let text = stage.screen.text();
    let lines: Vec<&str> = text.lines().collect();
    let from = lines
        .iter()
        .position(|line| line.starts_with(" Threads: "))
        .expect("the threads");
    let to = lines
        .iter()
        .position(|line| *line == " Measuring...")
        .expect("the measuring");
    lines[from + 1..to]
        .iter()
        .map(|line| match line.split_once("Set-up time: ") {
            Some((before, _)) => before.to_string(),
            None => line.to_string(),
        })
        .collect()
}

// Go: `mode := "low-memory"`, `"full-memory"` once the dataset is made, and
// " Not enough memory for the full dataset; measuring low-memory mode."
// where it could not be made and `CVN_RANDOMX_LIGHT` did not ask for that.
#[test]
fn the_speed_test_measures_the_way_a_miner_hashes_and_names_it() {
    use cvn_core::pow::MiningMode;
    assert_eq!(
        speed_test_mode_lines(MiningMode::FullMemory, false),
        [
            " Mode: full-memory   ",
            " Threads pinned to processor threads: yes"
        ]
    );
    // Go: `mode = "full-memory, large pages"`.
    assert_eq!(
        speed_test_mode_lines(MiningMode::FullMemoryLargePages, false),
        [
            " Mode: full-memory, large pages   ",
            " Threads pinned to processor threads: yes"
        ]
    );
    assert_eq!(
        speed_test_mode_lines(MiningMode::LowMemory, false),
        [
            " Not enough memory for the full dataset; measuring low-memory mode.",
            " Mode: low-memory   ",
            " Threads pinned to processor threads: yes"
        ]
    );
    // Go: the line of the threads is left out with `CVN_NO_PINNING` set.
    assert_eq!(
        speed_test_lines_with(MiningMode::FullMemoryLargePages, "CVN_NO_PINNING"),
        [" Mode: full-memory, large pages   "]
    );
    assert_eq!(
        speed_test_mode_lines(MiningMode::LowMemory, true),
        [
            " Mode: low-memory   ",
            " Threads pinned to processor threads: yes"
        ]
    );
}

#[test]
fn the_speed_test_reads_its_numbers_as_the_go_program_does() {
    use cvn_node::start::speed_test::{
        bench_argument, go_duration_in_tenths, measuring_time, speed_test_input,
    };
    let args = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
    assert_eq!(
        bench_argument(&args(&["x", "--seconds", "5"]), "--seconds", 30),
        5
    );
    assert_eq!(bench_argument(&args(&["x"]), "--seconds", 30), 30);
    // Nought, a number below nought, a word and a missing number are not
    // taken; the next good one is.
    // A digit of another script (the Arabic-Indic three) is no number to
    // the Go program, nor is a number too large for 64 bits.
    let foreign_three = char::from_u32(0x0663).unwrap().to_string();
    for bad in [
        "0",
        "-0",
        "-3",
        "ten",
        "1.5",
        "",
        "99999999999999999999",
        foreign_three.as_str(),
    ] {
        assert_eq!(
            bench_argument(&args(&["x", "--seconds", bad]), "--seconds", 30),
            30,
            "{bad:?}"
        );
        assert_eq!(
            bench_argument(
                &args(&["x", "--seconds", bad, "--seconds", "7"]),
                "--seconds",
                30
            ),
            7,
            "{bad:?}"
        );
    }
    assert_eq!(
        bench_argument(&args(&["x", "--seconds"]), "--seconds", 30),
        30
    );
    // The first good one wins, and the form with an equals sign is not read.
    assert_eq!(
        bench_argument(
            &args(&["x", "--threads", "3", "--threads", "9"]),
            "--threads",
            1
        ),
        3
    );
    assert_eq!(
        bench_argument(&args(&["x", "--threads=3"]), "--threads", 1),
        1
    );
    // More threads than the machine has are taken as asked.
    assert_eq!(
        bench_argument(&args(&["x", "--threads", "500"]), "--threads", 8),
        500
    );
    assert_eq!(
        bench_argument(&args(&["x", "--threads", "+4"]), "--threads", 8),
        4
    );

    let ms = std::time::Duration::from_millis;
    for (length, written) in [
        (0, "0s"),
        (49, "0s"),
        (50, "100ms"),
        (449, "400ms"),
        (949, "900ms"),
        (950, "1s"),
        (1_000, "1s"),
        (2_540, "2.5s"),
        (59_949, "59.9s"),
        (59_950, "1m0s"),
        (60_300, "1m0.3s"),
        (3_723_000, "1h2m3s"),
        (3_723_400, "1h2m3.4s"),
        (3_600_000, "1h0m0s"),
    ] {
        assert_eq!(go_duration_in_tenths(ms(length)), written, "{length} ms");
    }

    // The seconds are multiplied in a 64-bit number as the Go program
    // does: a count too large goes round on itself, and a length that
    // comes out below nought measures for no time at all.
    let seconds = std::time::Duration::from_secs;
    assert_eq!(measuring_time(30), seconds(30));
    assert_eq!(measuring_time(9_223_372_036), seconds(9_223_372_036));
    assert_eq!(measuring_time(9_223_372_037), seconds(0));
    assert_eq!(
        measuring_time(18_446_744_074),
        std::time::Duration::from_nanos(290_448_384)
    );

    let input = speed_test_input(0x0403_0201, 0x0807_0605);
    assert_eq!(&input[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(input[8..].iter().all(|byte| *byte == 0));
}

#[test]
fn a_backup_option_with_nothing_after_it_asks_for_nothing() {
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

// Go: `--wallet` opens the text wallet in the terminal and never starts a
// node (`main.go`, `RunTextWallet`). The menu itself is tried in the crate
// `cvn-wallet`. This tries what the program adds: that the menu is opened
// before any file or port, that it is handed the nodes in the Go program's
// order (this machine's status page for its address, then this machine at
// its usual port and at the one it falls back to, then each seed at the
// network's port), and that the program ends with 0 when the person leaves.
// The ports are devnet's, as written in `chain_params.go`: 28081, 29091 and
// 28082.
#[test]
fn the_text_wallet_is_opened_and_asks_this_machine_first_and_then_the_seeds() {
    use cvn_node::start::wallet::WalletWorld;
    use cvn_wallet::nodes::{Answer, Web};

    /// A way to a node that notes what it is asked and answers nothing.
    struct Asked(Mutex<Vec<String>>);
    impl Web for Asked {
        fn get(&self, url: &str, _: Duration, _: u64) -> Option<Answer> {
            self.0.lock().unwrap().push(format!("GET {url}"));
            None
        }
        fn post_json(&self, url: &str, _: &[u8], _: Duration, _: u64) -> Result<Answer, String> {
            self.0.lock().unwrap().push(format!("POST {url}"));
            Err("there is no node".to_string())
        }
    }

    let asked = Arc::new(Asked(Mutex::new(Vec::new())));
    let web = Arc::clone(&asked);
    let stage = stage_changed(
        &[
            "--network",
            "devnet",
            "--seeds",
            "203.0.113.5,203.0.113.6",
            "--wallet",
        ],
        false,
        move |program| {
            program.wallet_world = WalletWorld {
                web,
                typed: Mutex::new(Box::new(std::io::Cursor::new(b"7\n".to_vec()))),
                hide_typing: Arc::new(|| (Box::new(|| {}), false)),
            };
        },
    );
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    assert_eq!(answer, 0, "{}", stage.screen.text());
    let shown = stage.screen.text();
    assert!(
        shown.contains("💎 COVENANT STANDARD (CVN) TEXT WALLET"),
        "{shown}"
    );
    assert!(
        shown.contains(" This machine has no address yet (no miner_config.json here)."),
        "{shown}"
    );
    assert!(
        shown.contains(" ⚠️  No node could be reached. Start your miner or check your connection."),
        "{shown}"
    );
    assert_eq!(
        shown.lines().last(),
        Some("Choose 1-7: Wallet closed."),
        "{shown}"
    );
    assert_eq!(
        *asked.0.lock().unwrap(),
        [
            "GET http://localhost:28082/status",
            "GET http://localhost:28081/block",
            "GET http://localhost:29091/block",
            "GET http://203.0.113.5:28081/block",
            "GET http://203.0.113.6:28081/block",
        ]
    );
    // The wallet opens no chain file and writes nothing in the folder.
    assert_eq!(
        std::fs::read_dir(stage.folder.path()).unwrap().count(),
        0,
        "the wallet left a file in the folder"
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
    let node_with =
        |host: &str, randomx_from: i64, published_from: Option<i64>, there_was_one: bool| {
            let asked: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
            let asked_published: Arc<Mutex<Vec<bool>>> = Arc::default();
            let noted_published = Arc::clone(&asked_published);
            let noted = Arc::clone(&asked);
            let stage = stage_made(
                &["--network", "devnet", "--no-mining"],
                false,
                Arc::new(NeverHasTheWork),
                Arc::new(move |key: &[u8], published: bool| {
                    noted.lock().unwrap().push(key.to_vec());
                    noted_published.lock().unwrap().push(published);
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
                network.published_randomx_from = published_from;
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
            let published = asked_published.lock().unwrap().clone();
            (made, asked, key, published)
        };
    let node_on = |host: &str, randomx_from: i64, there_was_one: bool| {
        let (made, asked, key, published) = node_with(host, randomx_from, None, there_was_one);
        assert!(
            published.iter().all(|published| !published),
            "a network that names no height has its keys made ready the Go way"
        );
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

    // Not in the Go program, which has no such height: where the block
    // looked at is one whose proof is checked as published RandomX makes
    // a key's programs, the key is made ready that way, and one block
    // below that height it is made ready the Go way (the second outside
    // review, part 1, F-07).
    let (made, asked, key, published) = node_with("127.77.9.70", KEY_LAG, Some(KEY_LAG), true);
    assert!(made);
    assert_eq!((asked, published), (vec![key], vec![true]));
    let (_, asked, key, published) = node_with("127.77.9.71", KEY_LAG, Some(KEY_LAG + 1), true);
    assert_eq!((asked, published), (vec![key], vec![false]));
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

// ---------------------------------------------------------------------------
// f. Odd things the Go program does at the start, mended in the Rust program
// ---------------------------------------------------------------------------

/// The program's answer where it ends before a node is started.
fn ends(stage: &Stage) -> i32 {
    match decide(&stage.program) {
        Decided::Ends(answer) => answer,
        Decided::Node(_) => panic!("a node would be started:\n{}", stage.screen.text()),
    }
}

// A settings file that is there and cannot be read (here a folder of that
// name, which no system reads as a file) stops the start, as one with a
// mistake in it does, with a message that names the file and what kept it
// from being read; no new wallet is written over it either. It used to be
// taken for no file at all, and the node started without the settings its
// owner wrote (the third round of outside review, part R13, N-10).
#[test]
fn a_settings_file_that_cannot_be_read_stops_the_start() {
    for args in [
        &["--network", "devnet", "--no-mining"][..],
        &["--network", "devnet", "--generate-wallet"][..],
    ] {
        let stage = stage(args, false);
        let settings = stage.folder.path().join("miner_config.json");
        std::fs::create_dir(&settings).unwrap();
        let why = std::fs::File::open(&settings)
            .and_then(|mut file| std::io::Read::read_to_end(&mut file, &mut Vec::new()))
            .expect_err("set-up: a folder cannot be read as a file");
        assert_eq!(ends(&stage), 1, "{args:?}");
        let screen = stage.screen.text();
        let said = format!(
            "miner_config.json could not be read ({}: {why}), so none of it can be used. Let the program read it, or move it away.",
            why.kind()
        );
        let refused = if args.contains(&"--generate-wallet") {
            format!("🚨 No wallet was created. {said}")
        } else {
            format!("🚨 {said}")
        };
        assert!(screen.contains(&refused), "{args:?}: {screen}");
        assert!(
            settings.is_dir() && !screen.contains("PRIVATE KEY"),
            "{screen}"
        );
    }
}

/// An environment in which one name is set.
fn with_one_set(name: &'static str, to: &'static str) -> impl FnOnce(&mut Program) {
    move |program| {
        program.getenv = Arc::new(move |asked| {
            if asked == name {
                to.to_string()
            } else {
                String::new()
            }
        });
    }
}

// Go: `requestedNetworkName` takes the first `--network` and passes the rest
// over. The Rust program ends when they name different networks (number 95
// in `PARITY.md`).
#[test]
fn a_network_named_twice_with_different_networks_ends_the_program() {
    let cases: [(&[&str], &str, &str); 3] = [
        (
            &[
                "--network",
                "devnet",
                "--network",
                "cvn_testnet",
                "--no-mining",
            ],
            "devnet",
            "cvn_testnet",
        ),
        (
            &["--network=devnet", "--no-mining", "--network", "other"],
            "devnet",
            "other",
        ),
        (
            &["--network=", "--network=Devnet", "--show-genesis"],
            "",
            "Devnet",
        ),
    ];
    for (args, first, other) in cases {
        let stage = stage(args, false);
        assert_eq!(ends(&stage), 1, "{args:?}");
        // One sentence, and nothing before it: no network was chosen.
        assert_eq!(
            stage.screen.text(),
            format!(
                "🚨 --network was given more than once, and names different networks: \"{first}\" and \"{other}\". Give it once\n"
            ),
            "{args:?}"
        );
        assert_eq!(stage.log.text(), "", "{args:?}");
    }

    // The same network named twice, under any of its names, is as before.
    let same = stage(
        &[
            "--network",
            "devnet",
            "--network=DEVNET",
            "--network",
            " devnet ",
            "--show-genesis",
        ],
        false,
    );
    assert_eq!(ends(&same), 0);
    assert!(
        same.screen.text().starts_with("🌐 NETWORK: devnet "),
        "{}",
        same.screen.text()
    );
    let same = stage(
        &["--network=", "--network", "cvn-testnet", "--show-genesis"],
        false,
    );
    assert_eq!(ends(&same), 1);
    assert!(
        same.screen.text().starts_with("🌐 NETWORK: cvn_testnet "),
        "{}",
        same.screen.text()
    );
    // The word after `--network` is a network's name and no option, as in
    // the Go program.
    let named_oddly = stage(&["--network", "--network=devnet"], false);
    assert_eq!(ends(&named_oddly), 1);
    assert_eq!(
        named_oddly.screen.text(),
        "🚨 unknown network \"--network=devnet\" (known: cvn_testnet, devnet)\n"
    );
    // A network in the environment is not a second `--network`: the
    // command line comes first, as it always did.
    let with_environment = stage_changed(
        &["--network", "devnet", "--show-genesis"],
        false,
        with_one_set("CVN_NETWORK", "cvn_testnet"),
    );
    assert_eq!(ends(&with_environment), 0);
    assert!(
        with_environment
            .screen
            .text()
            .starts_with("🌐 NETWORK: devnet ")
    );
}

// Go: `applySeedOverride` passes seeds over without a word on a network that
// has seeds of its own. The Rust program passes them over too, and says so
// (number 96 in `PARITY.md`).
#[test]
fn seeds_given_on_a_network_with_seeds_of_its_own_are_said_not_to_be_used() {
    const NOT_USED: &str = "🌐 The seeds given with --seeds (or in CVN_SEEDS) are not used: the cvn_testnet network has seeds of its own. --seeds is for a network that has none.";
    // Asked to show its start, the program ends once the network is named:
    // the Bitcoin block it starts from is not mined yet.
    const NOT_KNOWN: &str = "🚨 the anchor is not known yet: the cvn_testnet network starts from Bitcoin block 982000, and this software was released before that block was mined.";
    let screen_of = |stage: &Stage| {
        assert_eq!(ends(stage), 1);
        let screen = stage.screen.text();
        screen.lines().map(str::to_string).collect::<Vec<_>>()
    };
    // On the command line, in the environment, and written so that they
    // could not be read on a network that reads them: one line, after the
    // line that names the network, and the program goes on as it did.
    let given = [
        stage(&["--seeds", "203.0.113.5", "--show-genesis"], false),
        stage(&["--show-genesis", "--seeds=a b,http://x"], false),
        stage_changed(
            &["--show-genesis"],
            false,
            with_one_set("CVN_SEEDS", "203.0.113.5,203.0.113.9"),
        ),
    ];
    for stage in &given {
        let lines = screen_of(stage);
        assert!(
            lines[0].starts_with("🌐 NETWORK: cvn_testnet "),
            "{lines:?}"
        );
        assert_eq!(lines[1], NOT_USED, "{lines:?}");
        assert_eq!(lines[2], NOT_KNOWN, "{lines:?}");
    }
    // With none given, and with blank space given, nothing is said.
    for stage in [
        stage(&["--show-genesis"], false),
        stage(&["--show-genesis", "--seeds", "  "], false),
    ] {
        let lines = screen_of(&stage);
        assert_eq!(lines[1], NOT_KNOWN, "{lines:?}");
    }
    // A network with no seeds of its own uses the seeds given, and says
    // nothing of them.
    let devnet = stage(
        &[
            "--network",
            "devnet",
            "--seeds",
            "203.0.113.5",
            "--show-genesis",
        ],
        false,
    );
    assert_eq!(ends(&devnet), 0);
    assert!(!devnet.screen.text().contains("are not used"));
}

// Go: `saveMinerAddress` writes the file again from the texts alone. The
// Rust program writes every other setting back as it stood (number 97 in
// `PARITY.md`).
#[test]
fn a_new_address_is_saved_with_every_setting_that_is_no_text_as_its_owner_wrote_it() {
    use cvn_node::start::chosen::{read_settings, read_settings_in, settings_with_address};

    const BEFORE: &str = r#"{
  "miner": " xmrig ",
  "threads": 4,
  "static_mesh_seeds": [
    "203.0.113.5:28080",
    " node.example:28080 "
  ],
  "watch": true,
  "limits": {"a": [1, 2.50], "b": null},
  "miner_address": 7
}
"#;
    // The texts as the Go program writes them (trimmed, in the order of
    // their names), and the rest between them, each as it stood. An
    // address that was no text is replaced like one that was.
    const AFTER: &str = r#"{
  "address_saved_by": "cvn program: CVN_new",
  "limits": {"a": [1, 2.50], "b": null},
  "miner": "xmrig",
  "miner_address": "CVN_new",
  "static_mesh_seeds": [
    "203.0.113.5:28080",
    " node.example:28080 "
  ],
  "threads": 4,
  "watch": true
}"#;
    assert_eq!(
        settings_with_address(Some(BEFORE.as_bytes()), "CVN_new"),
        AFTER
    );
    // What was written is read back to the same settings.
    let (before, after) = (
        read_settings(Some(BEFORE.as_bytes())),
        read_settings(Some(AFTER.as_bytes())),
    );
    let nodes = vec!["203.0.113.5:28080", "node.example:28080"];
    assert_eq!(before.listed_nodes, nodes);
    assert_eq!(after.listed_nodes, nodes);
    assert_eq!(after.text("miner"), "xmrig");
    assert_eq!(after.text("miner_address"), "CVN_new");
    assert_eq!(after.kept_as_written["threads"], "4");
    assert_eq!(after.kept_as_written["watch"], "true");
    assert_eq!(
        after.kept_as_written["limits"],
        r#"{"a": [1, 2.50], "b": null}"#
    );
    // Saved a second time, nothing changes but the address.
    assert_eq!(
        settings_with_address(Some(AFTER.as_bytes()), "CVN_new"),
        AFTER
    );

    // And so through the program: a new wallet leaves the owner's list of
    // nodes in the file.
    let stage = stage(&["--network", "devnet", "--generate-wallet"], false);
    std::fs::write(stage.folder.path().join("miner_config.json"), BEFORE).unwrap();
    assert_eq!(ends(&stage), 0);
    let saved = read_settings_in(stage.folder.path());
    assert_eq!(saved.listed_nodes, nodes);
    assert_eq!(saved.kept_as_written["threads"], "4");
    assert_eq!(saved.text("miner"), "xmrig");
    assert!(
        saved.text("miner_address").starts_with("CVN_") && saved.text("miner_address").len() == 52,
        "{:?}",
        saved.texts
    );
    assert_eq!(
        saved.text("address_saved_by"),
        format!("cvn program: {}", saved.text("miner_address"))
    );
}

#[test]
fn a_moment_in_the_name_of_a_file_is_its_date_and_time() {
    assert_eq!(file_stamp_at(1_794_614_400), "20261114-000000");
    assert_eq!(file_stamp_at(951_782_399), "20000228-235959");
    assert_eq!(file_stamp_at(3_661), "19700101-010101");
    assert_eq!(file_stamp_at(NOW), "20650124-052000");
}

// Go: a settings file with a mistake in it does not stop `--generate-wallet`,
// which writes the file afresh, so that what its owner wrote is gone. The
// Rust program keeps the old file first (number 98 in `PARITY.md`).
#[test]
fn a_settings_file_with_a_mistake_is_kept_before_a_new_wallet_writes_over_it() {
    use cvn_node::start::chosen::{read_settings_in, settings_problem};

    // A comma too many: none of it can be read.
    const BROKEN: &str =
        "{\n  \"miner\": \"xmrig\",\n  \"static_mesh_seeds\": [\"203.0.113.5:28080\"],\n}";
    // The program's clock, in UTC.
    const KEPT_AS: &str = "miner_config.json.before-20650124-052000";
    let args = ["--network", "devnet", "--generate-wallet"];
    let files_in = |stage: &Stage| {
        let mut names: Vec<String> = std::fs::read_dir(stage.folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    let stage = self::stage(&args, false);
    let settings = stage.folder.path().join("miner_config.json");
    std::fs::write(&settings, BROKEN).unwrap();
    assert!(
        settings_problem(Some(BROKEN.as_bytes())).is_some(),
        "set-up"
    );
    assert_eq!(ends(&stage), 0);
    assert_eq!(files_in(&stage), vec!["miner_config.json", KEPT_AS]);
    assert_eq!(
        std::fs::read_to_string(stage.folder.path().join(KEPT_AS)).unwrap(),
        BROKEN
    );
    let screen = stage.screen.text();
    assert_eq!(
        screen.lines().nth(2),
        Some(
            format!(
                "💾 miner_config.json has a mistake in it and is written afresh, with the new address alone. What it held is kept in {KEPT_AS}"
            )
            .as_str()
        ),
        "{screen}"
    );
    assert!(screen.contains("\n NEW WALLET\n"), "{screen}");
    // The new file can be read, and holds the new address.
    assert_eq!(
        settings_problem(std::fs::read(&settings).ok().as_deref()),
        None
    );
    assert!(
        read_settings_in(stage.folder.path())
            .text("miner_address")
            .starts_with("CVN_")
    );

    // The old file cannot be kept, here because that name is taken: no
    // wallet is made, nothing is written, and the program says why.
    let stage = self::stage(&args, false);
    let settings = stage.folder.path().join("miner_config.json");
    std::fs::write(&settings, BROKEN).unwrap();
    std::fs::write(stage.folder.path().join(KEPT_AS), "kept earlier").unwrap();
    assert_eq!(ends(&stage), 1);
    let screen = stage.screen.text();
    assert!(
        screen.lines().nth(2).is_some_and(|line| line.starts_with(&format!(
            "🚨 No wallet was created. miner_config.json has a mistake in it and would be written afresh, and it could not first be kept as {KEPT_AS}: "
        ))),
        "{screen}"
    );
    assert_eq!(screen.lines().count(), 3, "{screen}");
    assert!(!screen.contains("PRIVATE KEY"), "{screen}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), BROKEN);
    assert_eq!(
        std::fs::read_to_string(stage.folder.path().join(KEPT_AS)).unwrap(),
        "kept earlier"
    );

    // A file without a mistake is written again as it always was, and no
    // copy is kept of it.
    let stage = self::stage(&args, false);
    let settings = stage.folder.path().join("miner_config.json");
    std::fs::write(&settings, r#"{"miner": "xmrig"}"#).unwrap();
    assert_eq!(ends(&stage), 0);
    assert_eq!(files_in(&stage), vec!["miner_config.json"]);
    assert!(!stage.screen.text().contains("has a mistake"));
}

// Go: a name in the settings file is matched as it is written, and one
// written with other capitals is passed over without a word. The Rust
// program passes it over too, and says so (number 100 in `PARITY.md`).
#[test]
fn a_name_written_with_other_capitals_is_said_not_to_be_read() {
    use cvn_node::start::chosen::read_settings;

    const FILE: &str = r#"{"Miner": "xmrig", "MINING": "off", "Static_Mesh_Seeds": ["a:1"],
        "colour": "blue", "Colour": 1, "miner": "builtin", "threads": 2}"#;
    let stage = stage(&["--network", "devnet", "--show-genesis"], false);
    std::fs::write(stage.folder.path().join("miner_config.json"), FILE).unwrap();
    assert_eq!(ends(&stage), 0);
    let screen = stage.screen.text();
    let lines: Vec<&str> = screen.lines().collect();
    let sign: String = [0x26a0, 0xfe0f]
        .into_iter()
        .filter_map(char::from_u32)
        .collect();
    let told = |written: &str, meant: &str| {
        format!(
            "{sign} \"{written}\" in miner_config.json is not read: a name must be written as the program writes it, capitals and all. Write it \"{meant}\""
        )
    };
    // One line for each, whatever it holds, after the two lines of the
    // network and before anything else.
    assert_eq!(
        lines[2..5],
        [
            told("MINING", "mining"),
            told("Miner", "miner"),
            told("Static_Mesh_Seeds", "static_mesh_seeds"),
        ],
        "{screen}"
    );
    assert!(lines[5].starts_with("===="), "{screen}");
    // Names the program does not know at all get no line.
    assert_eq!(screen.matches("is not read").count(), 3, "{screen}");
    // And such a setting is still not used.
    let settings = read_settings(Some(FILE.as_bytes()));
    assert_eq!(settings.text("mining"), "");
    assert_eq!(settings.text("miner"), "builtin");
    assert!(settings.listed_nodes.is_empty());

    // A file with its names as the program writes them gets no line.
    let stage = self::stage(&["--network", "devnet", "--show-genesis"], false);
    std::fs::write(
        stage.folder.path().join("miner_config.json"),
        r#"{"miner": "builtin", "mining": "off", "static_mesh_seeds": [], "mine_at_pool": ""}"#,
    )
    .unwrap();
    assert_eq!(ends(&stage), 0);
    assert!(!stage.screen.text().contains("is not read"));
}

// `"mining": false`, a JSON false and not a text, switches mining off, and
// `true` leaves it on. A value of another kind for a setting that takes a
// text is not read, and its owner is told so once, at the start. Both used
// to be passed over without a word, so that `"mining": false` mined (the
// third round of outside review, part R13, N-17). The Go program passes
// them over still.
#[test]
fn mining_false_switches_mining_off_and_a_setting_of_another_kind_is_said_not_to_be_read() {
    use cvn_node::start::chosen::{mining_switched_off, read_settings};

    let off = |file: &str| {
        mining_switched_off(
            &["cvn_miner".to_string()],
            &|_| String::new(),
            &read_settings(Some(file.as_bytes())),
        )
    };
    assert!(off(r#"{"mining": false}"#));
    assert!(off(r#"{"mining" : false }"#));
    assert!(!off(r#"{"mining": true}"#));
    assert!(off(r#"{"mining": "off"}"#));
    assert!(!off(r#"{"Mining": false}"#));

    const FILE: &str = r#"{"miner": 5, "mining": false, "xmrig_path": ["C:\\x"],
        "miner_address": null, "mine_at_pool": {"host": "a"}, "note": 7,
        "static_mesh_seeds": "a:1", "address_saved_by": true}"#;
    let stage = stage(&["--network", "devnet", "--show-genesis"], false);
    std::fs::write(stage.folder.path().join("miner_config.json"), FILE).unwrap();
    assert_eq!(ends(&stage), 0);
    let screen = stage.screen.text();
    let lines: Vec<&str> = screen.lines().collect();
    let sign: String = [0x26a0, 0xfe0f]
        .into_iter()
        .filter_map(char::from_u32)
        .collect();
    let told = |name: &str, written: &str| {
        format!(
            "{sign} \"{name}\" in miner_config.json is not read: it is {written}, and it must be a text, in quotes"
        )
    };
    assert_eq!(
        lines[2..7],
        [
            told("address_saved_by", "true"),
            told("mine_at_pool", "{\"host\": \"a\"}"),
            told("miner", "5"),
            told("miner_address", "null"),
            told("xmrig_path", "[\"C:\\\\x\"]"),
        ],
        "{screen}"
    );
    assert!(lines[7].starts_with("===="), "{screen}");
    assert_eq!(screen.matches("is not read").count(), 5, "{screen}");

    // What is shown of a long value is its beginning.
    let long = format!(r#"{{"miner": [{}1]}}"#, "1,".repeat(100));
    let stage = self::stage(&["--network", "devnet", "--show-genesis"], false);
    std::fs::write(stage.folder.path().join("miner_config.json"), &long).unwrap();
    assert_eq!(ends(&stage), 0);
    assert!(
        stage.screen.text().contains(&format!(
            "\"miner\" in miner_config.json is not read: it is {}..., and it must be a text",
            &format!("[{}", "1,".repeat(100))[..64]
        )),
        "{}",
        stage.screen.text()
    );
}

// Go: `looksLikeHostName` takes anything of digits and dots for a machine's
// name. The Rust program takes nothing for one whose last part is digits
// alone (number 107 in `PARITY.md`).
#[test]
fn what_ends_in_digits_and_is_no_ipv4_number_is_no_pools_address() {
    use cvn_node::start::chosen::pool_mine_target;

    for no_address in [
        "256.1.1.1",
        "203.0.113.09",
        "1.2.3",
        "1.2.3.4.5",
        "1",
        "7",
        "999",
        "pool.example.123",
        "0x10.1",
        "256.1.1.1:3333",
        "tcp://1.2.3",
        "[1.2.3]:3333",
    ] {
        let refused = pool_mine_target(no_address, 28083).expect_err(no_address);
        assert!(
            refused.contains(" is not a pool's address. Give the machine's name or number"),
            "{no_address}: {refused}"
        );
    }
    for (address, read_as) in [
        ("203.0.113.9", "203.0.113.9:28083"),
        ("1.2.3.4:5", "1.2.3.4:5"),
        ("0.0.0.0", "0.0.0.0:28083"),
        // A single letter is still a name, and so is a part that begins
        // with a digit, or one of digits that is not the last.
        ("p", "p:28083"),
        ("1a", "1a:28083"),
        ("123.example", "123.example:28083"),
        ("pool.example.a1", "pool.example.a1:28083"),
        ("1.2.3.example:4444", "1.2.3.example:4444"),
    ] {
        assert_eq!(
            pool_mine_target(address, 28083),
            Ok(read_as.to_string()),
            "{address}"
        );
    }
}

/// A RandomX engine whose two ways of making a key's programs could not
/// differ more: made as the Go program makes them, no hash has any work;
/// made as published RandomX makes them, every hash has all the work
/// there can be. It counts how often each was asked for.
#[derive(Default)]
struct OnlyThePublishedWayHasTheWork {
    as_go: AtomicUsize,
    published: AtomicUsize,
}

impl cvn_core::pow::RandomX for OnlyThePublishedWayHasTheWork {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.as_go.fetch_add(1, Ordering::SeqCst);
        Some([0xff; 32])
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.published.fetch_add(1, Ordering::SeqCst);
        Some([0x00; 32])
    }
}

// A network may name a height from which a RandomX key's programs are made
// as published RandomX makes them (`Network::published_randomx_from`). The
// miner asks the engine it was handed, and the node checks what was mined
// through an engine that hands the work on to that one (`SharedEngine`):
// both must ask the way the height asks for.
#[test]
fn a_miner_mines_the_published_way_from_the_height_its_network_names() {
    use cvn_core::network::{PowAlgorithm, PowEra};

    let address = test_address("a miner of two ways");
    let miner_on = |host: &str, published_from: i64| {
        let engine = Arc::new(OnlyThePublishedWayHasTheWork::default());
        let stage = stage_with(
            &["--network", "devnet", "--miner-address", &address],
            false,
            engine.clone(),
        );
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .map(|address| address.port())
            .expect("a port on this machine");
        let mut plan = plan_for(&stage, host, &[]);
        plan.chosen.network = test_network("devnet", |network| {
            network.pow_schedule = vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 32,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 32;
            network.published_randomx_from = Some(published_from);
        });
        plan.chosen.places.stratum_port = i64::from(port);
        let running = start_within_a_limit(&stage, plan).unwrap_or_else(|answer| {
            panic!(
                "the node was not started (the program's answer is {answer}):\n{}\n{}",
                stage.screen.text(),
                stage.log.text()
            )
        });
        (stage, running, engine)
    };

    // Named from the first block mined: the miner finds a block at once,
    // and the node stores it, so both asked the published way.
    let (stage, running, engine) = miner_on("127.77.9.57", 1);
    assert!(
        until(
            || running.node.keeper.height() >= 1,
            Duration::from_secs(30)
        ),
        "nothing was mined:\n{}\n{}",
        stage.screen.text(),
        stage.log.text()
    );
    running.switches.stop.store(true, Ordering::SeqCst);
    assert!(engine.published.load(Ordering::SeqCst) >= 1);
    assert_eq!(engine.as_go.load(Ordering::SeqCst), 0);

    // Named far above the chain: the miner asks the way the Go program
    // makes them, hundreds of times, and no hash has the work.
    let (stage, running, engine) = miner_on("127.77.9.58", 1_000);
    assert!(
        until(
            || engine.as_go.load(Ordering::SeqCst) >= 500,
            Duration::from_secs(30)
        ),
        "the miner did not try:\n{}\n{}",
        stage.screen.text(),
        stage.log.text()
    );
    running.switches.stop.store(true, Ordering::SeqCst);
    assert_eq!(running.node.keeper.height(), 0);
    assert_eq!(engine.published.load(Ordering::SeqCst), 0);
}

/// The other way about: made as the Go program makes a key's programs,
/// every hash has all the work there can be; made as published RandomX
/// makes them, none has any.
#[derive(Default)]
struct OnlyTheGoWayHasTheWork {
    as_go: AtomicUsize,
    published: AtomicUsize,
}

impl cvn_core::pow::RandomX for OnlyTheGoWayHasTheWork {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.as_go.fetch_add(1, Ordering::SeqCst);
        Some([0x00; 32])
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.published.fetch_add(1, Ordering::SeqCst);
        Some([0xff; 32])
    }
}

// The second outside review (part 1, section 8) had the built-in miner ask
// for the way of height 1 whatever height it mined at, and no test
// noticed: the test above names the height of the first block mined, or
// one far above. Here the height named is the second block's. The first
// block is mined the Go program's way; for the second the miner must ask
// the published way, where this engine has no work, and so mines nothing.
#[test]
fn a_miner_asks_the_way_of_the_height_it_mines_at_and_not_of_the_first() {
    use cvn_core::network::{PowAlgorithm, PowEra};

    let address = test_address("a miner past the first block");
    let engine = Arc::new(OnlyTheGoWayHasTheWork::default());
    let stage = stage_with(
        &["--network", "devnet", "--miner-address", &address],
        false,
        engine.clone(),
    );
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .expect("a port on this machine");
    let mut plan = plan_for(&stage, "127.77.9.76", &[]);
    plan.chosen.network = test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 32;
        network.published_randomx_from = Some(2);
    });
    plan.chosen.places.stratum_port = i64::from(port);
    let running = start_within_a_limit(&stage, plan).unwrap_or_else(|answer| {
        panic!(
            "the node was not started (the program's answer is {answer}):
{}
{}",
            stage.screen.text(),
            stage.log.text()
        )
    });
    assert!(
        until(
            || running.node.keeper.height() >= 1,
            Duration::from_secs(30)
        ),
        "the first block was not mined:
{}
{}",
        stage.screen.text(),
        stage.log.text()
    );
    // For the second block the miner tries the published way, hundreds of
    // times, and no hash has the work.
    assert!(
        until(
            || engine.published.load(Ordering::SeqCst) >= 500,
            Duration::from_secs(30)
        ),
        "the miner did not try the published way:
{}
{}",
        stage.screen.text(),
        stage.log.text()
    );
    running.switches.stop.store(true, Ordering::SeqCst);
    assert_eq!(running.node.keeper.height(), 1);
    // The Go program's way was asked for the first block only: by the
    // miner, and by the node as it checked the block.
    let as_go = engine.as_go.load(Ordering::SeqCst);
    assert!(as_go < 100, "asked the Go program's way {as_go} times");
}

// Go has no such thing: number 37 in `PARITY.md` is mended in the Rust
// program by looking up the names among the nodes an owner names. The start
// hands the node how names are looked up (`Program::look_up`). Here that is
// a stand-in, and the name is one the node never calls: it is named as
// trusted alone, after the node has started, so nothing asks the network
// about it.
#[test]
fn the_names_an_owner_names_are_looked_up_the_way_the_program_was_handed() {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let noted = Arc::clone(&asked);
    let stage = stage_changed(&["--network", "devnet", "--no-mining"], false, |program| {
        program.look_up = Arc::new(move |name| {
            noted.lock().unwrap().push(name.to_string());
            vec!["203.0.113.88".parse().expect("a number")]
        });
    });
    let running = started(&stage, "127.77.9.59", &[]);
    let near = &running.node.joined.near;
    // Nobody was named, so nothing was looked up.
    assert!(asked.lock().unwrap().is_empty());
    assert!(!near.privacy.is_number_of_a_named_node("203.0.113.88"));

    near.set_owner_lists(Vec::new(), &["node.example:39490".to_string()], &[]);
    assert!(
        until(
            || near.privacy.is_number_of_a_named_node("203.0.113.88"),
            Duration::from_secs(10)
        ),
        "the name was not looked up; asked: {:?}",
        asked.lock().unwrap()
    );
    assert_eq!(*asked.lock().unwrap(), vec!["node.example"]);
    // The node keeps no connection to it and asks it nothing.
    assert!(near.seeds_and_known().is_empty());
}

// Number 37 again. The names are looked up when the node starts and when
// the settings file changes. A lookup that fails then, the network not
// being up yet, was never made again, and a name that came to stand for
// another number was never followed. The loop that watches the settings
// file now has the names looked up again every ten minutes
// (`NAMES_LOOKED_UP_EVERY`).
//
// One round of that loop is made here by hand, with the moment handed in,
// so nothing waits. The stand-in knows no number the first time it is
// asked, one number the second time, nothing the third time and another
// number the fourth. A lookup that fails keeps what was known.
#[test]
fn a_name_that_could_not_be_looked_up_at_the_start_is_looked_up_again_every_ten_minutes() {
    const FIRST: &str = "203.0.113.89";
    const SECOND: &str = "203.0.113.90";
    assert_eq!(NAMES_LOOKED_UP_EVERY, Duration::from_secs(600));
    let asked: Arc<AtomicUsize> = Arc::default();
    let counted = Arc::clone(&asked);
    let stage = stage_changed(&["--network", "devnet", "--no-mining"], false, |program| {
        program.look_up = Arc::new(move |_name| match counted.fetch_add(1, Ordering::SeqCst) {
            1 => vec![FIRST.parse().expect("a number")],
            3 => vec![SECOND.parse().expect("a number")],
            _ => Vec::new(),
        });
    });
    let running = started(&stage, "127.77.9.60", &[]);
    let near = &running.node.joined.near;
    let began = Instant::now();
    let mut watch = SettingsWatch::begin(&stage.program, began);
    let times_asked = || asked.load(Ordering::SeqCst);
    let known = |number: &str| near.privacy.is_number_of_a_named_node(number);

    // The owner names a node by name. It is looked up at once, and the
    // lookup fails.
    near.set_owner_lists(Vec::new(), &["node.example:39490".to_string()], &[]);
    assert!(until(|| times_asked() == 1, Duration::from_secs(10)));
    assert!(!known(FIRST));

    // A second short of ten minutes later nothing is looked up.
    let almost = began + NAMES_LOOKED_UP_EVERY - Duration::from_secs(1);
    assert!(!watch.round(&running, almost), "looked up too soon");
    assert_eq!(times_asked(), 1);

    // At ten minutes it is looked up again, and this time there is an
    // answer: the number is never refused from now on.
    let mut at = began + NAMES_LOOKED_UP_EVERY;
    assert!(watch.round(&running, at), "not looked up after ten minutes");
    assert!(
        until(|| known(FIRST), Duration::from_secs(10)),
        "the name was not looked up again; asked {} times",
        times_asked()
    );
    assert_eq!(times_asked(), 2);

    // The ten minutes begin again with each lookup.
    assert!(!watch.round(&running, at + Duration::from_secs(1)));
    assert!(!watch.round(
        &running,
        at + NAMES_LOOKED_UP_EVERY - Duration::from_secs(1)
    ));
    assert_eq!(times_asked(), 2);

    // The third lookup fails: what was known is kept.
    at += NAMES_LOOKED_UP_EVERY;
    assert!(watch.round(&running, at));
    assert!(until(|| times_asked() == 3, Duration::from_secs(10)));
    assert!(known(FIRST), "a lookup that failed let the number go");

    // By the fourth the name stands for another number, which takes the
    // place of the first.
    at += NAMES_LOOKED_UP_EVERY;
    assert!(watch.round(&running, at));
    assert!(
        until(|| known(SECOND), Duration::from_secs(10)),
        "the name's new number was not noticed"
    );
    assert!(
        !known(FIRST),
        "the number the name stood for before is kept"
    );
    assert_eq!(times_asked(), 4);
}

// ---------------------------------------------------------------------------
// Backups of the chain: the three commands and the schedule
// ---------------------------------------------------------------------------

/// A chain of `count` blocks held by a node of its own, and a backup of it
/// made in `stage`'s folder, with the report of the backup.
fn a_backup_in(stage: &Stage, count: usize) -> (std::path::PathBuf, cvn_store::check::FileReport) {
    a_backup_made_in(stage, count, |_| {})
}

/// The heights the development network names as it is released. The test
/// networks are the Go program's, which names none; a command of the real
/// program reads a file by the released network's rules.
fn as_released(network: &mut cvn_core::network::Network) {
    let released = cvn_core::network::Network::devnet();
    network.plain_sizes_from = released.plain_sizes_from;
    network.published_randomx_from = released.published_randomx_from;
    network.transactions_root_from = released.transactions_root_from;
}

fn a_backup_made_in(
    stage: &Stage,
    count: usize,
    prepare: fn(&mut cvn_core::network::Network),
) -> (std::path::PathBuf, cvn_store::check::FileReport) {
    let node = support::start_node(test_network("devnet", prepare), "cvn_devnet.db");
    let mut miner = common::start_test_chain_with("devnet", prepare);
    let mut timestamp = miner.network().genesis_timestamp + 100;
    for _ in 0..count {
        timestamp += 45;
        let block = miner.extend_test_chain(timestamp, &test_address("early"), &[]);
        node.hold(&block);
    }
    let file = stage.folder.path().join("cvn_devnet.db");
    let directory = stage.folder.path().join("a place for backups");
    node.keeper
        .with_chain(|chain| write_backup(chain, &file, &directory, 7, NOW))
        .unwrap_or_else(|error| panic!("set-up: no backup was made: {error}"))
}

/// What a command printed, one line each.
fn said(stage: &Stage) -> Vec<String> {
    stage.screen.text().lines().map(str::to_string).collect()
}

fn command_stage(option: &str, file: &Path) -> Stage {
    stage(
        &[
            "--network",
            "devnet",
            option,
            file.to_str().expect("a name"),
        ],
        false,
    )
}

/// The same, started in a folder already made.
fn command_stage_in(option: &str, file: &Path, folder: &Path) -> Stage {
    let folder = folder.to_path_buf();
    stage_changed(
        &[
            "--network",
            "devnet",
            option,
            file.to_str().expect("a name"),
        ],
        false,
        move |program| program.folder = folder,
    )
}

// Go: `runBackupCommand`. With none of the three options it does nothing.
#[test]
fn without_a_backup_option_the_backup_commands_leave_the_start_alone() {
    let stage = stage(&["--network", "devnet"], false);
    let network = test_network("devnet", |_| {});
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        None
    );
    assert!(said(&stage).is_empty());
}

#[test]
fn check_backup_says_a_file_is_a_whole_chain_and_ends_the_program() {
    let stage = stage(&["--network", "devnet"], false);
    let (path, report) = a_backup_in(&stage, 3);
    let stage = command_stage("--check-backup", &path);
    let network = test_network("devnet", |_| {});

    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        Some(0)
    );
    assert_eq!(
        said(&stage),
        vec![format!(
            "✅ This file is a whole chain of the devnet network: {}.",
            report.sentence(0)
        )]
    );

    // A network whose first block is not known here yet cannot compare it.
    let stage = command_stage("--check-backup", &path);
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", false),
        Some(0)
    );
    assert_eq!(
        said(&stage),
        vec![
            format!(
                "✅ This file is a whole chain of the devnet network: {}.",
                report.sentence(0)
            ),
            "   Its first block was not compared with the network's, which is not known on this machine yet.".to_string(),
        ]
    );
}

#[test]
fn check_backup_says_what_is_wrong_with_a_file_and_ends_with_one() {
    let stage = stage(&["--network", "devnet"], false);
    let not_a_chain = stage.folder.path().join("not a chain");
    std::fs::write(&not_a_chain, b"this is not a chain file").unwrap();
    let empty = stage.folder.path().join("empty");
    std::fs::write(&empty, b"").unwrap();
    let network = test_network("devnet", |_| {});
    // What is said of the file itself follows its name with no colon, as
    // the Go program writes it ("FILE is empty").
    for (option, file, wrong) in [
        (
            "--check-backup",
            not_a_chain.clone(),
            " is not a chain file, or is damaged: ",
        ),
        (
            "--check-backup-fully",
            not_a_chain,
            " is not a chain file, or is damaged: ",
        ),
        (
            "--check-backup",
            stage.folder.path().join("nothing here"),
            " cannot be read: ",
        ),
        ("--check-backup", empty.clone(), " is empty"),
        ("--check-backup-fully", empty, " is empty"),
    ] {
        let stage = command_stage(option, &file);
        assert_eq!(
            run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
            Some(1),
            "{option}"
        );
        let lines = said(&stage);
        let start = format!("🚨 NOT USABLE. {}{wrong}", file.display());
        assert!(
            lines.last().is_some_and(|line| line.starts_with(&start)),
            "{option}: {lines:?}"
        );
        if wrong == " is empty" {
            assert_eq!(lines.last(), Some(&start), "{option}");
        }
    }
}

#[test]
fn a_backup_of_another_network_is_not_usable() {
    let stage = stage(&["--network", "devnet"], false);
    let (path, _) = a_backup_in(&stage, 2);
    let other = test_network("devnet", |network| network.genesis_timestamp += 1);
    for option in ["--check-backup", "--check-backup-fully"] {
        let stage = command_stage(option, &path);
        assert_eq!(
            run_backup_command(&stage.program, &other, "cvn_devnet.db", true),
            Some(1),
            "{option}"
        );
        let lines = said(&stage);
        assert!(
            lines
                .last()
                .is_some_and(|line| line.starts_with("🚨 NOT USABLE. ")),
            "{option}: {lines:?}"
        );
    }
}

#[test]
fn check_backup_fully_works_the_chain_out_again_before_it_says_so() {
    let stage = stage(&["--network", "devnet"], false);
    let (path, report) = a_backup_in(&stage, 3);
    let stage = command_stage("--check-backup-fully", &path);
    let network = test_network("devnet", |_| {});
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        Some(0),
        "{}",
        stage.screen.text()
    );
    let lines = said(&stage);
    assert_eq!(
        lines.first().map(String::as_str),
        Some(
            "Working the chain out again from the file's blocks. Every block's proof of work is repeated, so this takes a while on a long chain."
        )
    );
    assert_eq!(
        lines.last().map(String::as_str),
        Some(
            format!(
                "✅ This file is a whole chain of the devnet network, and its coins and records are what its blocks make them: {}.",
                report.sentence(0)
            )
            .as_str()
        )
    );
}

#[test]
fn restore_backup_puts_the_file_back_and_keeps_the_one_it_replaced() {
    let stage = stage(&["--network", "devnet"], false);
    let (path, report) = a_backup_in(&stage, 3);
    let network = test_network("devnet", |_| {});
    let home = tempfile::tempdir().expect("a folder");
    let chain_file = home.path().join("cvn_devnet.db");

    // Nothing to replace: nothing is kept.
    let stage = command_stage_in("--restore-backup", &path, home.path());
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        Some(0),
        "{}",
        stage.screen.text()
    );
    let lines = said(&stage);
    assert_eq!(
        lines.first().map(String::as_str),
        Some(
            "Checking the backup in full before anything is changed: the chain is worked out again from its blocks. This takes a while on a long chain."
        )
    );
    assert_eq!(
        &lines[lines.len() - 2..],
        [
            format!(
                "✅ Restored cvn_devnet.db from the backup: {}.",
                report.sentence(0)
            ),
            "   Start the node as usual. It will fetch any later blocks from the network."
                .to_string(),
        ]
    );
    assert!(!lines.iter().any(|line| line.contains("was kept as")));

    // The restored file is the backup's chain.
    let restored = cvn_store::check::check_chain_file(&chain_file, &network, None)
        .unwrap_or_else(|error| panic!("the restored file is not usable: {error}"));
    assert_eq!(restored.height, report.height);
    assert_eq!(restored.tip_hash, report.tip_hash);

    // A file in the way is set aside, and the owner told where.
    let stage = command_stage_in("--restore-backup", &path, home.path());
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        Some(0),
        "{}",
        stage.screen.text()
    );
    let lines = said(&stage);
    // Named as the program names the file: by its name alone.
    let kept = "cvn_devnet.db.replaced-20650124-052000";
    assert!(chain_file.with_file_name(kept).exists(), "{lines:?}");
    assert_eq!(
        &lines[lines.len() - 3..],
        [
            format!(
                "✅ Restored cvn_devnet.db from the backup: {}.",
                report.sentence(0)
            ),
            format!("   The file it replaced was kept as {kept}. Delete it once you are sure."),
            "   Start the node as usual. It will fetch any later blocks from the network."
                .to_string(),
        ]
    );
}

#[test]
fn restore_backup_that_cannot_be_done_says_so_and_ends_with_one() {
    let stage = stage(&["--network", "devnet"], false);
    let network = test_network("devnet", |_| {});
    let nothing = stage.folder.path().join("nothing here");
    let home = tempfile::tempdir().expect("a folder");
    let stage = command_stage_in("--restore-backup", &nothing, home.path());
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        Some(1)
    );
    let lines = said(&stage);
    assert!(
        lines.last().is_some_and(|line| line.starts_with("🚨 ")),
        "{lines:?}"
    );
    assert!(
        !home.path().join("cvn_devnet.db").exists(),
        "a file was made where there was none"
    );
}

/// A screen that falls over when it is written to.
struct FallsOver;

impl Write for FallsOver {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        panic!("the screen fell over")
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// A command that falls over where nothing catches the fault ends as a Go
// program that panics ends: with 2, and not as if all had gone well. No file
// is known that makes a command fall over, so the screen is made to.
#[test]
fn a_backup_command_that_falls_over_ends_with_two() {
    let stage = stage_changed(
        &["--network", "devnet", "--check-backup", "nothing here"],
        false,
        |program| {
            program.voice = Arc::new(Voice::new(
                Arc::clone(&program.clock),
                0,
                Box::new(FallsOver),
                Box::new(Kept::new()),
            ));
        },
    );
    let network = test_network("devnet", |_| {});
    assert_eq!(
        run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
        Some(2)
    );
}

/// A thread that asked an engine for a hash, and what the thread is called.
type Asker = (std::thread::ThreadId, Option<String>);

/// An engine that answers at once, with the SHA-256 of the key and the
/// input, and notes which thread asked it and what the thread is called.
#[derive(Clone, Default)]
struct NotingEngine {
    by: Arc<Mutex<Vec<Asker>>>,
}

impl cvn_core::pow::RandomX for NotingEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let thread = std::thread::current();
        self.by
            .lock()
            .unwrap()
            .push((thread.id(), thread.name().map(str::to_string)));
        Some(cvn_core::hash::sha256(&[key, input].concat()))
    }
}

// Not in the Go program, whose full check works every proof out on one
// core. The two commands that make the full check hand it a keeper of
// proofs, as a node catching up has: the proofs are worked out on as many
// cores as mining may use (`--threads`), on threads that bear the check's
// name, so that a fault in one does not end the program; and each proof is
// worked out once, where the judging of a block and the storing of it would
// each ask for it.
#[test]
fn the_full_check_of_a_command_works_its_proofs_out_on_the_cores_mining_may_use() {
    use cvn_core::network::{PowAlgorithm, PowEra};
    use cvn_node::start::backups::CHECK_THREAD;

    let mut miner = common::start_test_chain_with("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 0,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 1,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 4;
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
    });
    miner.use_engine(Box::new(NotingEngine::default()));
    let network = miner.network().clone();
    let mut timestamp = network.genesis_timestamp + 100;
    let node = support::start_node_with(
        network.clone(),
        "cvn_devnet.db",
        Box::new(NotingEngine::default()),
        1,
    );
    for _ in 0..12 {
        timestamp += 45;
        node.hold(&miner.extend_test_chain(timestamp, &test_address("early"), &[]));
    }
    let place = tempfile::tempdir().expect("a folder");
    let (backup, report) = node
        .keeper
        .with_chain(|chain| {
            write_backup(
                chain,
                &place.path().join("cvn_devnet.db"),
                &place.path().join("backups"),
                7,
                NOW,
            )
        })
        .unwrap_or_else(|error| panic!("set-up: no backup was made: {error}"));
    assert_eq!(report.height, 12);

    for (option, threads) in [
        ("--check-backup-fully", None),
        ("--restore-backup", None),
        ("--check-backup-fully", Some("1")),
        ("--restore-backup", Some("1")),
    ] {
        let engine = NotingEngine::default();
        let mut args = vec![
            "--network",
            "devnet",
            option,
            backup.to_str().expect("a name"),
        ];
        if let Some(threads) = threads {
            args.extend(["--threads", threads]);
        }
        let stage = stage_changed(&args, false, |program| {
            program.engine = Arc::new(engine.clone());
            program.cores = 4;
        });
        assert_eq!(
            run_backup_command(&stage.program, &network, "cvn_devnet.db", true),
            Some(0),
            "{option}: {}",
            stage.screen.text()
        );
        let by = engine.by.lock().unwrap().clone();
        assert_eq!(
            by.len(),
            12,
            "{option} {threads:?}: each of the twelve proofs is worked out once"
        );
        let different: std::collections::HashSet<_> =
            by.iter().map(|(thread, _)| *thread).collect();
        if threads.is_some() {
            assert_eq!(different.len(), 1, "{option}: on one core");
        } else {
            assert!(
                different.len() >= 2,
                "{option}: every proof was worked out on one thread"
            );
        }
        assert!(
            by.iter()
                .all(|(_, name)| name.as_deref() == Some(CHECK_THREAD)),
            "{option} {threads:?}: a thread that worked a proof out is not called as the check is: {by:?}"
        );
    }
}

// Go: `backupSettings`.
#[test]
fn the_backup_options_give_the_hours_and_the_number_kept() {
    let args = |rest: &[&str]| -> Vec<String> {
        std::iter::once("cvn")
            .chain(rest.iter().copied())
            .map(str::to_string)
            .collect()
    };
    assert_eq!(backup_settings(&args(&[])), Some((24, 7)));
    assert_eq!(
        backup_settings(&args(&["--backup-hours", "6", "--backup-keep", "30"])),
        Some((6, 30))
    );
    assert_eq!(backup_settings(&args(&["--no-backups"])), None);
    assert_eq!(
        backup_settings(&args(&["--backup-hours", "0", "--backup-keep", "-2"])),
        Some((24, 7))
    );
}

// Go: `runBackupSchedule`. One look at a time, at a moment the test gives.
#[test]
fn the_schedule_makes_a_backup_when_one_is_due_and_says_so() {
    let (stage, running) = a_seed("127.77.9.61", &[]);
    store(&running, &blocks(3));
    let schedule = BackupSchedule::new(&stage.program, "cvn_devnet.db", 24, 2);
    let directory = stage.folder.path().join("backups");
    let names = || -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&directory)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };
    assert_eq!(
        directory,
        cvn_store::backup::backup_directory(&stage.folder.path().join("cvn_devnet.db"))
    );

    // None yet: one is due, and one is made.
    let line = schedule
        .round(&running, NOW * NANOS)
        .expect("a backup is due when there is none");
    let made = names();
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(
        line,
        format!(
            "💾 [BACKUP] The chain up to block #3 was saved and checked: {}",
            directory.join(&made[0]).display()
        )
    );
    assert!(made[0].ends_with("_20650124-052000.db"), "{made:?}");
    assert!(list_holds(&stage, &line), "the owner was not told");

    // Not due again until a day after the last.
    let recent = directory.join(&made[0]);
    set_modified(&recent, NOW - 3600);
    assert_eq!(schedule.round(&running, NOW * NANOS), None);
    assert_eq!(names(), made);
    // To the fraction of a second, as the Go program judges it: a backup
    // last changed three tenths into a second is not due a day less a tenth
    // later, and is due a day and a tenth later. Judged by whole seconds the
    // second look would find it too young.
    let tenth = NANOS / 10;
    std::fs::File::options()
        .write(true)
        .open(&recent)
        .expect("the file opens")
        .set_modified(
            std::time::UNIX_EPOCH
                + Duration::from_nanos(((NOW + 1 - 24 * 3600) * NANOS + 3 * tenth) as u64),
        )
        .expect("the time is set");
    assert_eq!(
        schedule.round(&running, (NOW + 1) * NANOS + 2 * tenth),
        None
    );
    assert_eq!(names(), made);
    assert!(
        schedule
            .round(&running, (NOW + 1) * NANOS + 4 * tenth)
            .is_some()
    );
    assert_eq!(names().len(), 2);

    // Only the newest two are kept: the two there are are made old, and the
    // oldest of the three that then are is put away.
    let there = names();
    set_modified(&directory.join(&there[0]), 1_000_000);
    set_modified(&directory.join(&there[1]), 2_000_000);
    assert!(schedule.round(&running, (NOW + 2) * NANOS).is_some());
    let kept = names();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(!kept.contains(&there[0]), "{kept:?}");
    assert!(kept.contains(&there[1]), "{kept:?}");
}

// Number 109 in `PARITY.md`: the Go program counts the interval in
// nanoseconds, in a number that holds 2,562,047 hours, and with one hour
// more finds a backup due at every look. Here the interval is as many hours
// as was asked.
#[test]
fn an_interval_of_more_hours_than_the_go_program_can_count_is_still_that_many_hours() {
    let (stage, running) = a_seed("127.77.9.62", &[]);
    store(&running, &blocks(1));
    let schedule = BackupSchedule::new(&stage.program, "cvn_devnet.db", 2_562_048, 7);
    assert!(
        schedule.round(&running, NOW * NANOS).is_some(),
        "a backup is due when there is none"
    );
    // The backup just made bears the machine's own time, which is decades
    // before the moment of the test and nowhere near 292 years before it.
    assert_eq!(schedule.round(&running, (NOW + 600) * NANOS), None);
}

#[test]
fn the_schedule_that_cannot_make_a_backup_says_why() {
    let (stage, running) = a_seed("127.77.9.63", &[]);
    store(&running, &blocks(2));
    // A file where the folder for backups is to be.
    std::fs::write(stage.folder.path().join("backups"), b"in the way").unwrap();
    let schedule = BackupSchedule::new(&stage.program, "cvn_devnet.db", 24, 7);
    let line = schedule
        .round(&running, NOW * NANOS)
        .expect("a backup was due and was tried");
    assert!(
        line.starts_with("\u{26a0}\u{fe0f} [BACKUP] No backup was made: "),
        "{line}"
    );
    assert!(list_holds(&stage, &line));
}

/// The nanoseconds in a second.
const NANOS: i64 = 1_000_000_000;

fn set_modified(path: &Path, seconds: i64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("the file opens")
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds as u64))
        .expect("the time is set");
}

// ---------------------------------------------------------------------------
// Backups of the chain: what the tests above leave unheld
// ---------------------------------------------------------------------------

// Go: `runBackupCommand` passes `wantGenesis == ""` when the network's first
// block is not known on this machine, and `checkChainFile` then compares
// nothing. A backup that starts another network's chain is refused when the
// first block is known, and said to be a whole chain, with the second line,
// when it is not.
#[test]
fn a_first_block_not_known_here_is_compared_with_nothing() {
    let stage = stage(&["--network", "devnet"], false);
    let (path, _) = a_backup_in(&stage, 2);
    let other = test_network("devnet", |network| network.genesis_timestamp += 1);

    let known = command_stage("--check-backup", &path);
    assert_eq!(
        run_backup_command(&known.program, &other, "cvn_devnet.db", true),
        Some(1),
        "{}",
        known.screen.text()
    );

    let unknown = command_stage("--check-backup", &path);
    assert_eq!(
        run_backup_command(&unknown.program, &other, "cvn_devnet.db", false),
        Some(0),
        "{}",
        unknown.screen.text()
    );
    let lines = said(&unknown);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("✅ This file is a whole chain of the devnet network: "),
        "{lines:?}"
    );
    assert_eq!(
        lines[1],
        "   Its first block was not compared with the network's, which is not known on this machine yet."
    );
}

/// What a look of the schedule gave, from inside a pass, and how many files
/// the backups folder then held.
#[derive(Clone)]
struct Looked {
    gave: Option<String>,
    files: usize,
}

// Go: `runBackupSchedule` makes a backup only `if atomic.LoadInt32(
// &IsSyncingActive) == 0`. A test cannot set that from outside, so it is
// brought about as `a_worker_stands_by_while_a_pass_is_changing_the_chain`
// does it: a real pass is run on a node that is behind a seed, and the
// schedule looks while the pass waits for the answer to a later request for
// blocks, when the node is changing its chain.
#[test]
fn no_backup_is_made_while_a_pass_is_changing_the_chain() {
    let stage = stage(&["--network", "devnet", "--no-mining"], false);
    let network = test_network("devnet", |_| {});
    let genesis = network.genesis_block();
    let mut full = vec![genesis];
    full.extend(blocks(6));
    // The seed starts level with the node, so that the start takes nothing.
    let peer = support::StandIn::honest("seed", &full[..1]);
    let url = peer.serve();
    let mut plan = plan_for(&stage, "127.77.9.21", &[]);
    plan.chosen.places.extra_sync_urls = vec![url];
    let running = start_within_a_limit(&stage, plan).unwrap_or_else(|answer| {
        panic!(
            "the node was not started ({answer}):\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        )
    });
    // Then the seed is ahead, with one block in each answer.
    *peer.blocks.lock().unwrap() = full.iter().map(Block::to_json).collect();
    *peer.hashes.lock().unwrap() = full.iter().map(|block| block.hash.clone()).collect();
    peer.claim(6, &support::work_of(&full));
    *peer.batch_size.lock().unwrap() = 1;
    stage.clock.set_unix(NOW);

    let schedule = Arc::new(BackupSchedule::new(&stage.program, "cvn_devnet.db", 24, 7));
    let directory = cvn_store::backup::backup_directory(&stage.folder.path().join("cvn_devnet.db"));
    let in_folder = {
        let directory = directory.clone();
        move || -> usize { std::fs::read_dir(&directory).map_or(0, Iterator::count) }
    };
    // What the look saw from inside the pass: whether the node was changing,
    // what it gave, and how many files the folder held after.
    let seen: Arc<Mutex<Option<Looked>>> = Arc::default();
    {
        let (running, schedule, seen) = (
            Arc::downgrade(&running),
            Arc::clone(&schedule),
            Arc::clone(&seen),
        );
        let in_folder = in_folder.clone();
        peer.on_request(move |path, _| {
            let running = running.upgrade().expect("the node");
            if path != "/blocks/batch"
                || !running.node.keeper.is_changing()
                || seen.lock().unwrap().is_some()
            {
                return;
            }
            let gave = schedule.round(&running, NOW * NANOS);
            *seen.lock().unwrap() = Some(Looked {
                gave,
                files: in_folder(),
            });
        });
    }
    assert!(running.node.keeper.run_one_pass(), "a pass was running");
    assert_eq!(running.node.keeper.height(), 6, "the pass took the blocks");
    let Looked { gave, files } = seen
        .lock()
        .unwrap()
        .clone()
        .expect("the look was taken in the pass");
    assert_eq!(gave, None, "a backup was made while the chain changed");
    assert_eq!(files, 0, "a file was made while the chain changed");

    // The pass is over and a backup is still due: the same look makes one.
    assert!(!running.node.keeper.is_changing());
    let line = schedule
        .round(&running, NOW * NANOS)
        .expect("a backup is due once the pass is over");
    assert!(line.contains("block #6"), "{line}");
    assert_eq!(in_folder(), 1);
}

// Go: `time.Sleep(2 * time.Minute)` before the first look and
// `time.Sleep(10 * time.Minute)` between looks, in `runBackupSchedule`. The
// loop itself is not run here, because it sleeps and never returns (follow-up
// 20 in `PORTING.md`); only the two waits it is given are held.
#[test]
fn the_schedule_waits_two_minutes_and_then_ten_between_looks() {
    use cvn_node::start::backups::{BACKUP_LOOKED_FOR_EVERY, FIRST_BACKUP_LOOKED_FOR_AFTER};
    assert_eq!(FIRST_BACKUP_LOOKED_FOR_AFTER, Duration::from_secs(120));
    assert_eq!(BACKUP_LOOKED_FOR_EVERY, Duration::from_secs(600));
}

// Go: in `main`, `backupSettings(os.Args)` gives the interval and the number
// kept that `runBackupSchedule` is started with, and `on` false for
// `--no-backups`.
#[test]
fn the_schedule_of_a_node_is_made_from_its_backup_options() {
    let from = |options: &[&str]| {
        let mut args = vec!["--network", "devnet"];
        args.extend_from_slice(options);
        let stage = stage(&args, false);
        BackupSchedule::for_node(&stage.program, "cvn_devnet.db")
            .map(|schedule| (schedule.every(), schedule.keep()))
    };
    assert_eq!(
        from(&["--backup-hours", "6", "--backup-keep", "30"]),
        Some((Duration::from_secs(6 * 3600), 30))
    );
    assert_eq!(from(&[]), Some((Duration::from_secs(24 * 3600), 7)));
    assert_eq!(from(&["--no-backups"]), None);
}

// Go: `runBackupCommand(os.Args, anchorErr == nil)` in `main`. A network
// whose first block is not known yet (its Bitcoin block is awaited) has
// nothing to compare a backup's first block with: the command says so and
// the program ends with 0. Here the development network is started from a
// Bitcoin block nobody has given the header of.
#[test]
fn check_backup_on_a_network_awaiting_its_anchor_compares_no_first_block() {
    let first = stage(&["--network", "devnet"], false);
    let (path, report) = a_backup_made_in(&first, 2, as_released);
    let stage = stage_changed(
        &[
            "--network",
            "devnet",
            "--check-backup",
            path.to_str().expect("a name"),
        ],
        false,
        with_one_set("CVN_DEVNET_ANCHOR_HEIGHT", "100"),
    );
    assert_eq!(ends(&stage), 0, "{}", stage.screen.text());
    let lines = said(&stage);
    assert_eq!(
        &lines[lines.len() - 2..],
        [
            format!(
                "✅ This file is a whole chain of the devnet network: {}.",
                report.sentence(0)
            ),
            "   Its first block was not compared with the network's, which is not known on this machine yet.".to_string(),
        ]
    );
}

// Go: `if !anchorRefused && runBackupCommand(...)` in `main`. A network whose
// start is refused outright (here the CVN Testnet, handed a Bitcoin header
// that is none) takes no backup command: the program says what it says for
// the refused start, and ends with 1, though the command's own end would
// have been another.
#[test]
fn a_network_whose_start_is_refused_takes_no_backup_command() {
    let first = stage(&["--network", "devnet"], false);
    let (path, _) = a_backup_in(&first, 2);
    let file = path.to_str().expect("a name");
    for option in ["--check-backup", "--check-backup-fully", "--restore-backup"] {
        let stage = stage(&[option, file, "--genesis-anchor", "00"], false);
        assert_eq!(ends(&stage), 1, "{option}");
        let lines = said(&stage);
        assert!(
            lines[lines.len() - 1]
                .starts_with("🚨 the anchor for Bitcoin block 982000 was not accepted: "),
            "{option}: {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("NOT USABLE") || line.contains("Restored")),
            "{option}: the command was taken: {lines:?}"
        );
    }
}

// The Go program never named the CVN Testnet's start, and ends wherever a
// node is asked for there: "has not been scheduled yet". The Rust program
// names Bitcoin block 982,000 (number 202 in `PARITY.md`). These are the
// three starts the Go program's answers in `vectors/start.json` end so.
#[test]
fn the_cvn_testnet_waits_for_its_bitcoin_block_where_it_used_to_be_refused() {
    // A node that does not mine is started, and waits for the block.
    let seed = stage(&["--no-mining"], false);
    match decide(&seed.program) {
        Decided::Node(plan) => {
            assert!(plan.anchor_awaited);
            assert!(plan.seed_only);
            assert_eq!(plan.chosen.network.name, "cvn_testnet");
            assert_eq!(plan.chosen.network.anchor.bitcoin_height, 982_000);
        }
        Decided::Ends(answer) => panic!("ended with {answer}:\n{}", seed.screen.text()),
    }
    let screen = seed.screen.text();
    assert!(screen.starts_with("🌐 NETWORK: cvn_testnet "), "{screen}");
    assert!(!screen.contains("scheduled"), "{screen}");

    // Asked to show its start before the block is mined, it says which
    // block that is and how its header is handed over.
    let shown = stage(&["--show-genesis"], false);
    assert_eq!(ends(&shown), 1);
    let lines = said(&shown);
    assert_eq!(
        lines[1],
        "🚨 the anchor is not known yet: the cvn_testnet network starts from Bitcoin block 982000, and this software was released before that block was mined."
    );
    assert_eq!(
        lines[lines.len() - 1],
        "   or put the header in a file named genesis_anchor_cvn_testnet.txt"
    );

    // With no address to mine to it ends as on any network, and says
    // nothing of a start.
    let no_address = stage(&[], false);
    assert_eq!(ends(&no_address), 1);
    let screen = no_address.screen.text();
    assert!(screen.starts_with("🌐 NETWORK: cvn_testnet "), "{screen}");
    assert!(!screen.contains("scheduled"), "{screen}");
    let devnet = stage(&["--network", "devnet"], false);
    assert_eq!(ends(&devnet), 1);
    let last = |stage: &Stage| said(stage).last().cloned().unwrap_or_default();
    assert_eq!(last(&no_address), last(&devnet));
}

// ---------------------------------------------------------------------------
// A pool
// ---------------------------------------------------------------------------

/// An engine that is no RandomX: every hash it gives has the work.
struct Always;

impl cvn_core::pow::RandomX for Always {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0u8; 32])
    }
}

// Go: `main` with `--pool CVN_ADDRESS` and `startPool`: the record is
// opened beside the chain, the port for miners is opened where the node
// listens, the owner is told, and the pool does not mine itself. Then one
// turn of `runPoolSettler` and of `runPoolBackupSchedule`.
#[test]
fn a_pool_opens_its_record_and_its_port_for_miners_and_does_not_mine_itself() {
    let address = test_address("a pool");
    let stage = stage_with(
        &["--network", "devnet", "--pool", &address],
        true,
        Arc::new(Always),
    );
    let mut plan = plan_for(&stage, "127.77.9.79", &[]);
    assert!(plan.is_pool);
    assert!(!plan.seed_only);
    assert_eq!(plan.miner_address, address);
    // A pool serves the network: it is public unless told otherwise.
    assert!(!plan.private);
    plan.chosen.network.pow_schedule = vec![cvn_core::network::PowEra {
        from_height: 1,
        algorithm: cvn_core::network::PowAlgorithm::RandomX,
        min_difficulty: 32,
        start_difficulty: 0,
    }];
    plan.chosen.network.initial_difficulty = 32;
    let running = start_within_a_limit(&stage, plan).unwrap_or_else(|answer| {
        panic!(
            "the pool was not started (the program's answer is {answer}):\n{}\n{}",
            stage.screen.text(),
            stage.log.text()
        )
    });
    let pool = running.pool.get().expect("a pool that runs");
    assert!(stage.folder.path().join("pool_devnet.db").exists());
    assert_eq!(
        pool.record.path(),
        stage.folder.path().join("pool_devnet.db")
    );
    assert_eq!(pool.depth, 100);
    assert!(
        stage
            .log
            .text()
            .contains(&format!("This node is a pool. Its blocks pay {address}\n")),
        "the log:\n{}",
        stage.log.text()
    );
    assert!(list_holds(
        &stage,
        &format!(
            "[POOL] This node is a pool. Its blocks pay {address}. Miners connect to port {STRATUM_PORT} and log in with their own CVN address."
        )
    ));
    // A pool is for miners elsewhere: it listens where the node does, and
    // says nothing of external miners.
    assert_eq!(
        running.work_server.get().map(ToString::to_string),
        Some(format!("127.77.9.79:{STRATUM_PORT}"))
    );
    assert!(!list_holds(&stage, "[WORK SERVER]"));
    // The paying command reaches it at the next port, on this machine's
    // own address only.
    assert_eq!(
        pool.pay_address().map(|address| address.to_string()),
        Some(format!("127.77.9.79:{}", STRATUM_PORT + 1))
    );
    // With the key it proves its answers with beside the record, made at
    // the start (the third round of outside review, part R11, P-01).
    let key = std::fs::read_to_string(stage.folder.path().join("pay_port.key"))
        .expect("the key for the paying command");
    assert!(
        cvn_core::hash::is_lower_hex(key.trim_end_matches('\n'), 64),
        "{key:?}"
    );
    assert!(list_holds(
        &stage,
        "[POOL] A key for the paying command was made: "
    ));

    // A miner that logs in is given work.
    let mut miner = TcpStream::connect(("127.77.9.79", u16::try_from(STRATUM_PORT).unwrap()))
        .expect("the pool's port is open");
    let login = format!(
        "{{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"login\",\"params\":{{\"login\":\"{}\",\"pass\":\"x\"}}}}\n",
        test_address("a pool's miner")
    );
    miner.write_all(login.as_bytes()).expect("a login sent");
    let _ = miner.set_read_timeout(Some(Duration::from_secs(5)));
    let mut answer = [0u8; 2048];
    let read = miner.read(&mut answer).expect("an answer to the login");
    let answer = String::from_utf8_lossy(&answer[..read]).into_owned();
    assert!(answer.contains("\"status\":\"OK\""), "{answer}");
    assert!(answer.contains("\"job_id\""), "{answer}");

    // The pool does not mine itself: with no answer from a miner there is
    // no block.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(running.node.keeper.height(), 0);

    // One look at the blocks, the chain and the payments, and the copies
    // of the record: the first is due at once, the next after an hour or
    // when one is asked for.
    let now = stage.program.clock.unix();
    pool.settle_round(now);
    let copied = pool.backup_round(now).expect("the first copy is due");
    assert!(
        copied.contains(
            "[POOL] The pool's record was saved and checked (0 CVN owed to 0 address(es)): "
        ),
        "{copied}"
    );
    assert!(pool.backup_round(now + 60).is_none(), "not within the hour");
    pool.backup_soon();
    assert!(
        pool.backup_round(now + 61).is_some(),
        "one that was asked for"
    );
    assert!(
        pool.backup_round(now + 3_661).is_some(),
        "and after an hour"
    );

    // The window shows the pool where a miner's shows its address.
    let mut readings = Readings::default();
    window_round(&stage.program, &running, &mut readings, 10);
    let screen = stage.screen.text();
    assert!(screen.contains("POOL: 1    MINER(S) CONNECTED"), "{screen}");
    assert!(!screen.contains("MINING ADDRESS"), "{screen}");
    assert!(list_holds(
        &stage,
        "[POOL] 1 miner(s) at 0 H/s // height #0"
    ));
}

// Go: `runPoolBackupCommand`.
#[test]
fn a_copy_of_a_pools_record_is_checked_and_put_back_by_command() {
    let elsewhere = tempfile::tempdir().expect("a folder for the pool that was");
    let made = {
        let record = cvn_pool::PoolRecord::open(elsewhere.path().join("pool_devnet.db"), NOW)
            .expect("a pool's record");
        record
            .add_share(&test_address("a pool's miner"), 100, NOW, 1_000)
            .expect("a share");
        record
            .write_backup(&elsewhere.path().join("backups"), 3, NOW)
            .expect("a copy")
            .0
    };
    let copy = made.to_str().expect("a path that is text");

    let checked = stage(&["--network", "devnet", "--check-pool-backup", copy], false);
    let Decided::Ends(0) = decide(&checked.program) else {
        panic!("the copy was not passed:\n{}", checked.screen.text());
    };
    let screen = checked.screen.text();
    assert!(
        screen.contains("✅ This file is a whole pool's record, and it adds up: 0 address(es), "),
        "{screen}"
    );
    assert!(screen.contains("1 recent share(s).\n"), "{screen}");
    assert!(
        screen.contains("   It was made on 24 January 2065 at 05:20. It knows nothing of what the pool did after that.\n"),
        "{screen}"
    );

    // A file that is no pool's record.
    let other = elsewhere.path().join("no record.db");
    std::fs::write(&other, b"not a record").expect("a file");
    let refused = stage(
        &[
            "--network",
            "devnet",
            "--check-pool-backup",
            other.to_str().unwrap(),
        ],
        false,
    );
    let Decided::Ends(1) = decide(&refused.program) else {
        panic!("a file that is no record was passed");
    };
    assert!(refused.screen.text().contains("🚨 NOT USABLE. "));

    // Put back where this network's pool keeps its record.
    let stage = stage(
        &["--network", "devnet", "--restore-pool-backup", copy],
        false,
    );
    let Decided::Ends(0) = decide(&stage.program) else {
        panic!("the copy was not put back:\n{}", stage.screen.text());
    };
    let record_file = stage.folder.path().join("pool_devnet.db");
    let screen = stage.screen.text();
    assert!(
        screen.contains(&format!(
            "✅ Restored {} from the copy: ",
            record_file.display()
        )),
        "{screen}"
    );
    assert!(screen.contains("   Start the pool as usual."), "{screen}");
    // The third round of outside review, part R11, R-04: a payment sent
    // after the copy was made and not yet in a block is one the copy does
    // not know and the chain does not show.
    assert!(
        screen.contains("\u{26a0}\u{fe0f} Wait two hours before the next --pool-pay."),
        "{screen}"
    );
    let record = cvn_pool::PoolRecord::open(&record_file, NOW).expect("the record put back");
    assert_eq!(record.shares_held(), 1);
}

// Go: `main`, `if on, _ := node.PoolPayRequested(os.Args); on {
// os.Exit(node.RunPoolPay(os.Args)) }`, and `RunPoolPay`, which asks for the
// key before it asks the pool anything.
#[test]
fn paying_out_from_a_pool_is_a_command_that_starts_no_node() {
    // Nothing is typed, and nothing is no key.
    let asked = stage(&["--network", "devnet", "--pool-pay"], false);
    let Decided::Ends(1) = decide(&asked.program) else {
        panic!(
            "a node would be started, or the command passed:\n{}",
            asked.screen.text()
        );
    };
    let screen = asked.screen.text();
    assert!(
        screen.contains(&format!(
            "{line}\n PAYING OUT FROM THE POOL ON DEVNET\n{line}\n",
            line = "=".repeat(68)
        )),
        "{screen}"
    );
    assert!(
        screen.contains(" The pool's private key, its 24 recovery words, or the saved key's password (not shown while typing): "),
        "{screen}"
    );
    assert!(screen.contains("❌ "), "{screen}");

    // A password file that is not there.
    let missing = asked.folder.path().join("no such file");
    let asked = stage(
        &[
            "--network",
            "devnet",
            "--pool-pay",
            "--password-file",
            missing.to_str().unwrap(),
        ],
        false,
    );
    let Decided::Ends(1) = decide(&asked.program) else {
        panic!("a node would be started, or the command passed");
    };
    let screen = asked.screen.text();
    assert!(
        screen.contains(&format!("❌ {} could not be read: ", missing.display())),
        "{screen}"
    );
    assert!(!screen.contains("not shown while typing"), "{screen}");
}

// Go: `RunPoolPay`, `if info, err := os.Stat(passwordFile); err == nil &&
// runtime.GOOS != "windows" && passwordFileTooOpen(info.Mode())`.
#[cfg(unix)]
#[test]
fn a_password_file_others_can_read_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("key");
    std::fs::write(&file, "anything\n").expect("a file");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("permissions");
    let asked = stage(
        &[
            "--network",
            "devnet",
            "--pool-pay",
            "--password-file",
            file.to_str().unwrap(),
        ],
        false,
    );
    let Decided::Ends(1) = decide(&asked.program) else {
        panic!("a node would be started, or the command passed");
    };
    let screen = asked.screen.text();
    assert!(
        screen.contains(&format!(
            "❌ {} can be read by other users of this machine (its permissions are 0644).\n   It opens the pool's key. Make it readable by its owner alone and try again:  chmod 600 {}\n",
            file.display(),
            file.display()
        )),
        "{screen}"
    );
}

// ---------------------------------------------------------------------------
// Mining at a pool
// ---------------------------------------------------------------------------

/// A program started to mine at a pool, with a file beside it that says it
/// is the CVN edition of the fast miner and is no program, so that it
/// cannot be started.
fn stage_at_a_pool(args: &[&str], settings: Option<&str>, with_fast_miner: bool) -> Stage {
    stage_at_a_pool_that_says(args, settings, with_fast_miner, None)
}

/// The same, at a pool whose page gives `page` to whatever it is asked. It
/// notes what it was asked.
fn stage_at_a_pool_that_says(
    args: &[&str],
    settings: Option<&str>,
    with_fast_miner: bool,
    page: Option<(&str, Arc<Mutex<Vec<String>>>)>,
) -> Stage {
    stage_at_a_pool_changed(args, settings, with_fast_miner, page, |_| {})
}

/// The same, with anything else of what the program is handed changed
/// last.
fn stage_at_a_pool_changed(
    args: &[&str],
    settings: Option<&str>,
    with_fast_miner: bool,
    page: Option<(&str, Arc<Mutex<Vec<String>>>)>,
    more: impl FnOnce(&mut Program),
) -> Stage {
    use cvn_node::start::fast_miner::Times;
    use cvn_node::start::wallet::WalletWorld;
    use cvn_wallet::nodes::{Answer, Web};

    struct Says(String, Arc<Mutex<Vec<String>>>);
    impl Web for Says {
        fn get(&self, url: &str, _: Duration, _: u64) -> Option<Answer> {
            self.1.lock().unwrap().push(url.to_string());
            Some(Answer {
                status: 200,
                body: self.0.clone().into_bytes(),
                whole: true,
            })
        }
        fn post_json(&self, _: &str, _: &[u8], _: Duration, _: u64) -> Result<Answer, String> {
            Err("nothing is handed to a pool's page".to_string())
        }
    }

    let settings = settings.map(str::to_string);
    let page = page.map(|(body, asked)| (body.to_string(), asked));
    stage_changed(args, false, move |program| {
        if let Some((body, asked)) = &page {
            program.wallet_world = WalletWorld {
                web: Arc::new(Says(body.clone(), Arc::clone(asked))),
                ..WalletWorld::nobody_there()
            };
        }
        if let Some(settings) = &settings {
            std::fs::write(program.folder.join("miner_config.json"), settings)
                .expect("a settings file");
        }
        if with_fast_miner {
            let beside = program
                .program_folder
                .clone()
                .expect("the folder the program is in")
                .join("xmrig-cvn");
            std::fs::create_dir_all(&beside).expect("a folder for the miner");
            std::fs::write(beside.join(fast_miner_file_name()), b"not a program")
                .expect("a file for the miner");
        }
        program.fast_miner.version_of =
            Arc::new(|_: &Path| Ok("XMRig-CVN 6.26.0\n built on Nov 14 2026\n".to_string()));
        program.fast_miner.times = Times {
            restart_pause: Duration::from_millis(20),
            ..Times::default()
        };
        more(program);
    })
}

// Go: `main`, `if target, from, err := node.PoolMineRequested(os.Args); from
// != "" { ... os.Exit(node.RunPoolMiner(target, from, os.Args)) }`,
// `RunPoolMiner` and `supervisePoolMiner`. No node is started: the fast
// miner is pointed at the pool with this machine's address, and when it
// cannot be started three times running the program says so and ends.
#[test]
fn a_machine_told_to_mine_at_a_pool_starts_no_node_and_runs_the_fast_miner_there() {
    let address = test_address("a miner at a pool");
    let stage = stage_at_a_pool(
        &[
            "--network",
            "devnet",
            "--pool-mine",
            "pool.example.org",
            "--miner-address",
            &address,
        ],
        None,
        true,
    );
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    assert_eq!(answer, 1, "{screen}");
    let miner = stage
        .folder
        .path()
        .join("where the program is")
        .join("xmrig-cvn")
        .join(fast_miner_file_name());
    let rule = "=".repeat(68);
    for line in [
        format!("{rule}\n MINING AT A POOL ON DEVNET\n{rule}\n"),
        // The port is the one the pools of the network listen on.
        " Pool:          pool.example.org:28083   (asked for with --pool-mine)\n".to_string(),
        format!(
            " Your address:  {address}\n                The pool counts this machine's work for that address and pays it there.\n"
        ),
        format!(" Fast miner:    {}\n", miner.display()),
        " No node runs on this machine and no chain is kept. The pool builds the blocks.\n All of this machine's mining is for the pool: it does not mine for itself as well.\n".to_string(),
        // Nobody answers for the pool's page in this test. That stops
        // nothing: the page is for the owner to read.
        format!(" The pool's page at http://pool.example.org:28081/pool did not answer, so nothing is known of the pool yet.\n{rule}\n"),
        "🚨 The fast miner stopped 3 times in a row within seconds of starting (".to_string(),
        format!(
            "   Mining at a pool cannot go on without it. Start it by hand to see what it says:\n   {} -o pool.example.org:28083 -u {address} -a rx/0\n",
            miner.display()
        ),
    ] {
        assert!(screen.contains(&line), "no {line:?} in:\n{screen}");
    }
    assert!(
        !screen.contains("The built-in miner cannot work for a pool"),
        "{screen}"
    );
    // No node is started, so nothing is said of seeds to join other nodes
    // by (not in the Go program, which says it here too; seen on Melbourne
    // on 16 December 2026).
    assert!(!screen.contains("This network has no seeds"), "{screen}");
    // Started three times, and said twice that it is started again.
    assert_eq!(
        stage
            .log
            .text()
            .matches("[POOL] The fast miner is not running (")
            .count(),
        2,
        "{}",
        stage.log.text()
    );
    // No node: no chain file, and no file of nodes.
    let left: Vec<String> = std::fs::read_dir(stage.folder.path())
        .expect("the folder")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, vec!["where the program is".to_string()], "{left:?}");
}

// Go: `poolMineRequested`, `readMinerConfig()[poolMineSetting]`, and
// `RunPoolMiner`, `if choice, _ := chosenMiner(args); choice ==
// MinerBuiltIn`. One line in the settings file is all that joining takes.
#[test]
fn one_line_in_the_settings_file_joins_a_pool_whatever_miner_was_chosen() {
    let address = test_address("a miner at a pool");
    let settings = format!(
        r#"{{"miner_address": "{address}", "miner": "builtin", "mine_at_pool": "203.0.113.20:4444"}}"#
    );
    let stage = stage_at_a_pool(
        &["--network", "devnet", "--miner-address", &address],
        Some(&settings),
        true,
    );
    let Decided::Ends(1) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    assert!(
        screen.contains(
            " Pool:          203.0.113.20:4444   (asked for with \"mine_at_pool\" in miner_config.json)\n"
        ),
        "{screen}"
    );
    assert!(
        screen.contains(" The built-in miner cannot work for a pool, so the fast miner is used.\n"),
        "{screen}"
    );
}

// Go: `RunPoolMiner`, from `pageAddress := poolPageAddressOf(target)` to the
// second rule: what the pool says of itself is read from its page, on the
// port every node of the network answers on, and printed before the fast
// miner is started.
#[test]
fn what_the_pool_says_of_itself_is_printed_before_mining_begins() {
    let address = test_address("a miner at a pool");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let page = r#"{"network":"devnet","pool_address":"CVN_pool","fee_percent":0,"miners_connected":3,"speed_hashes_per_second":12345.5,"blocks_found":7,"minimum_payment":"1","confirm_blocks":100,"smallest_payment":"0.002","pay_any_amount_after_hours":12,"payments":null}"#;
    let stage = stage_at_a_pool_that_says(
        &[
            "--network",
            "devnet",
            "--pool-mine",
            "pool.example.org:4444",
            "--miner-address",
            &address,
        ],
        None,
        true,
        Some((page, Arc::clone(&asked))),
    );
    let Decided::Ends(1) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    let rule = "=".repeat(68);
    assert!(
        screen.contains(&format!(
            " All of this machine's mining is for the pool: it does not mine for itself as well.\n The pool says: 3 miner(s) connected, 12.35 kH/s, 7 block(s) found so far. It takes no fee\n                and pays every address it owes 1 CVN or more.\n                An address it has not paid for 12 hours is paid whatever it is owed, from 0.002 CVN up.\n Its page:      http://pool.example.org:28081/pool\n{rule}\n"
        )),
        "{screen}"
    );
    // The page is asked for on the network's port, whatever port the
    // pool hands out work on.
    assert_eq!(
        asked.lock().unwrap().first().map(String::as_str),
        Some("http://pool.example.org:28081/pool.json")
    );
}

// Go: `poolFactsProblem`, `if facts.Network != Params.Name`: the program
// ends before the fast miner is started.
#[test]
fn a_pool_of_another_network_is_not_mined_at() {
    let address = test_address("a miner at a pool");
    let stage = stage_at_a_pool_that_says(
        &[
            "--network",
            "devnet",
            "--pool-mine",
            "pool.example.org",
            "--miner-address",
            &address,
        ],
        None,
        true,
        Some((r#"{"network":"mainnet"}"#, Arc::default())),
    );
    let Decided::Ends(1) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    assert!(
        screen.contains("🚨 That pool is on the network \"mainnet\" and this program was started for \"devnet\".\n   Start again with --network and the pool's network, and a mining address of that network.\n"),
        "{screen}"
    );
    assert!(!screen.contains("The fast miner stopped"), "{screen}");
    assert!(
        !stage.log.text().contains("The fast miner is not running"),
        "{}",
        stage.log.text()
    );
}

// Go: `RunPoolMiner`, `if err != nil { fmt.Println("🚨 Mining at a pool needs
// the fast miner. ...`, and `resolveMinerAddress` before it.
#[test]
fn mining_at_a_pool_needs_the_fast_miner_and_an_address() {
    let address = test_address("a miner at a pool");
    let stage = stage_at_a_pool(
        &[
            "--network",
            "devnet",
            "--pool-mine=pool.example.org:4444",
            "--miner-address",
            &address,
        ],
        None,
        false,
    );
    let Decided::Ends(1) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    assert!(
        screen.contains("🚨 Mining at a pool needs the fast miner. The built-in miner takes its work from the node in\n   this program and cannot work for a pool.\n   the CVN edition of XMRig was not found. "),
        "{screen}"
    );
    assert!(
        screen.contains("   How to get it is in MINING_GUIDE.md, \"Using the fast miner\".\n"),
        "{screen}"
    );
    assert!(!screen.contains(" Pool:  "), "{screen}");

    let stage = stage_at_a_pool(
        &["--network", "devnet", "--pool-mine", "pool.example.org"],
        None,
        true,
    );
    let Decided::Ends(1) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    assert!(screen.contains(" MINING AT A POOL ON DEVNET\n"), "{screen}");
    assert!(
        screen.contains("🚨 this machine has no mining address."),
        "{screen}"
    );
    assert!(!screen.contains(" Pool:  "), "{screen}");
}

// A pool shows its page on one port and hands out work on another. A
// miner sent to the page's port would knock there for ever and be told
// only "JSON decode failed" (seen on 13 December 2026, with release
// candidate 17 and port 28081). So a port the network keeps for something
// else is refused before anything starts, with the port to use instead.
// The Go program takes any port.
#[test]
fn a_port_the_network_keeps_for_something_else_is_no_mining_port() {
    use cvn_node::start::places::select_network;

    let getenv = |_: &str| String::new();
    let devnet = select_network("devnet", &getenv).expect("devnet");
    assert_eq!(
        devnet.no_mining_port("173.199.93.189:28081").as_deref(),
        Some(
            "173.199.93.189:28081 is where a pool on devnet shows its page, and no mining work is handed out there. A pool on devnet hands out work on port 28083 unless its page names another: give 173.199.93.189:28083, or the address without a port"
        )
    );
    let said = devnet
        .no_mining_port("pool.example.org:28080")
        .expect("refused");
    assert!(
        said.starts_with("pool.example.org:28080 is where nodes on devnet pass blocks to each other, and no mining work"),
        "{said}"
    );
    assert!(
        said.ends_with("give pool.example.org:28083, or the address without a port"),
        "{said}"
    );
    let said = devnet
        .no_mining_port("[2001:db8::5]:28082")
        .expect("refused");
    assert!(
        said.starts_with(
            "[2001:db8::5]:28082 is where a node on devnet tells its own state, and no mining work"
        ),
        "{said}"
    );
    assert!(said.contains("give [2001:db8::5]:28083,"), "{said}");
    // The port pages are served on when the usual one cannot be had.
    assert!(devnet.no_mining_port("203.0.113.5:29091").is_some());
    // The usual port, a port of the pool's own choosing, and the ports
    // another network keeps are all taken.
    for taken in [
        "173.199.93.189:28083",
        "pool.example.org:3333",
        "pool.example.org:18081",
        "[2001:db8::5]:28083",
    ] {
        assert_eq!(devnet.no_mining_port(taken), None, "{taken}");
    }
    let testnet = select_network("cvn_testnet", &getenv).expect("the CVN Testnet");
    let said = testnet
        .no_mining_port("pool.example.org:18081")
        .expect("refused");
    assert!(
        said.contains("a pool on cvn_testnet shows its page")
            && said.contains("pool.example.org:18083"),
        "{said}"
    );
    assert_eq!(testnet.no_mining_port("pool.example.org:28081"), None);

    // And the program says so and starts nothing. It ends with an answer
    // of its own, 3, by which the launcher knows that the address it kept
    // is to be forgotten (`LaunchMinerPool.bat`).
    let stage = stage_at_a_pool(
        &["--network", "devnet", "--pool-mine", "173.199.93.189:28081"],
        None,
        true,
    );
    let Decided::Ends(3) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let screen = stage.screen.text();
    assert!(
        screen.contains("🚨 173.199.93.189:28081 is where a pool on devnet shows its page, and no mining work is handed out there."),
        "{screen}"
    );
    assert!(!screen.contains(" MINING AT A POOL"), "{screen}");
    // The same answer for what is no address at all.
    let stage = stage_at_a_pool(&["--network", "devnet", "--pool-mine", "1.2.3"], None, true);
    let Decided::Ends(3) = decide(&stage.program) else {
        panic!("a node would be started, or the answer is another");
    };
    assert!(
        stage.screen.text().contains("is not a pool's address."),
        "{}",
        stage.screen.text()
    );
    assert_eq!(cvn_node::start::run::POOL_ADDRESS_REFUSED, 3);
}

/// Starts a machine to mine at the pool `given`, on the command line or in
/// the settings file, and gives the program's answer, what it printed, and
/// what was asked of the pool's page and of the fast miner.
fn started_to_mine_at(given: &str, in_settings_file: bool) -> (i32, String, Vec<String>, String) {
    started_to_mine_at_looked_up(given, in_settings_file, Arc::new(|_| Vec::new()))
}

/// The same, with the numbers a name stands for looked up by `look_up`.
fn started_to_mine_at_looked_up(
    given: &str,
    in_settings_file: bool,
    look_up: cvn_net::private::LookUp,
) -> (i32, String, Vec<String>, String) {
    let address = test_address("a miner at a pool");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let settings = format!(r#"{{"mine_at_pool": "{given}"}}"#);
    let mut args = vec!["--network", "devnet", "--miner-address", &address];
    if !in_settings_file {
        args.extend(["--pool-mine", given]);
    }
    let stage = stage_at_a_pool_changed(
        &args,
        in_settings_file.then_some(settings.as_str()),
        true,
        Some((r#"{"network":"devnet"}"#, Arc::clone(&asked))),
        move |program| program.look_up = look_up,
    );
    let Decided::Ends(answer) = decide(&stage.program) else {
        panic!("a node would be started");
    };
    let asked = asked.lock().unwrap().clone();
    (answer, stage.screen.text(), asked, stage.log.text())
}

// Not the Go program's, which takes any address for a pool. Found by the
// third round of outside review, part R13, N-19: the miner opened its
// connection to an address where no pool can be, and asked for the pool's
// page there: on this machine's own link, for one, where many clouds answer
// questions about the machine itself (169.254.169.254, fe80::). Such an
// address is refused before anything starts, with the answer the launcher
// forgets an address by. Two clouds answer such questions elsewhere too,
// at 100.100.100.200 and fd00:ec2::254, but those lie in ranges real pools
// use, and are not refused (part R15, L-2).
#[test]
fn a_pool_at_an_address_where_no_pool_can_be_is_refused_before_anything_starts() {
    let link = "that address is on this machine's own link (169.254.0.0/16), where no pool can be. Nothing was started.";
    for (given, target, why) in [
        ("169.254.169.254", "169.254.169.254:28083", link.to_string()),
        (
            "[fe80::1]",
            "[fe80::1]:28083",
            "that address is on this machine's own link (fe80::/10), where no pool can be. Nothing was started.".to_string(),
        ),
        (
            "[::ffff:169.254.1.1]:3333",
            "[::ffff:169.254.1.1]:3333",
            link.to_string(),
        ),
        (
            "0.0.0.0",
            "0.0.0.0:28083",
            "that address is no address at all (0.0.0.0), where no pool can be. Nothing was started.".to_string(),
        ),
        (
            "[::]:3333",
            "[::]:3333",
            "that address is no address at all (::), where no pool can be. Nothing was started.".to_string(),
        ),
        (
            "224.0.0.1",
            "224.0.0.1:28083",
            "that address is one many machines listen on together (224.0.0.0/4), where no pool can be. Nothing was started.".to_string(),
        ),
        (
            "[ff02::1]",
            "[ff02::1]:28083",
            "that address is one many machines listen on together (ff00::/8), where no pool can be. Nothing was started.".to_string(),
        ),
        (
            "255.255.255.255:3333",
            "255.255.255.255:3333",
            "that address is the one for every machine on the local network at once (255.255.255.255), where no pool can be. Nothing was started.".to_string(),
        ),
    ] {
        for in_settings_file in [false, true] {
            let (answer, screen, asked, log) = started_to_mine_at(given, in_settings_file);
            let said = if in_settings_file {
                format!("🚨 {target}, given as \"mine_at_pool\" in miner_config.json: {why}\n")
            } else {
                format!("🚨 --pool-mine {target}: {why}\n")
            };
            assert!(screen.contains(&said), "{given}: no {said:?} in:\n{screen}");
            assert_eq!(
                answer,
                cvn_node::start::run::POOL_ADDRESS_REFUSED,
                "{given}:\n{screen}"
            );
            // Nothing started: no mining, no page asked for, no fast miner.
            assert!(!screen.contains(" MINING AT A POOL"), "{given}:\n{screen}");
            assert!(asked.is_empty(), "{given}: {asked:?}");
            assert!(!log.contains("fast miner"), "{given}:\n{log}");
            assert!(!screen.contains("fast miner"), "{given}:\n{screen}");
        }
    }
}

// Not the Go program's, which says nothing of where a pool is. A pool on
// this computer, or on the owner's own network, is mined at as before,
// and the owner is told in one line where it is, in case that was not
// meant (part R13, N-19). A pool on the internet is mined at as before,
// with nothing more said.
#[test]
fn a_pool_on_this_computer_or_on_ones_own_network_is_mined_at_and_the_owner_is_told_so() {
    let here = |target: &str| format!("📍 The pool is on this computer ({target}).\n");
    let own = |target: &str| {
        format!("📍 The pool is on your own network ({target}), not on the internet.\n")
    };
    for (given, in_settings_file, note) in [
        ("127.0.0.1", false, here("127.0.0.1:28083")),
        ("127.0.0.1:3333", true, here("127.0.0.1:3333")),
        ("[::1]:3333", false, here("[::1]:3333")),
        ("10.1.2.3", false, own("10.1.2.3:28083")),
        ("172.20.0.9:3333", false, own("172.20.0.9:3333")),
        ("192.168.1.5", true, own("192.168.1.5:28083")),
        ("192.168.1.5", false, own("192.168.1.5:28083")),
        ("100.64.7.7", false, own("100.64.7.7:28083")),
        ("[fd00::5]", false, own("[fd00::5]:28083")),
        // Where two clouds answer questions about the machine, outside its
        // own link: in ranges real pools use, so not refused (part R15,
        // L-2).
        ("100.100.100.200", false, own("100.100.100.200:28083")),
        ("[fd00:ec2::254]", false, own("[fd00:ec2::254]:28083")),
    ] {
        let (answer, screen, asked, _) = started_to_mine_at(given, in_settings_file);
        assert!(screen.contains(&note), "{given}: no {note:?} in:\n{screen}");
        // Mined at as before: the page asked for, the fast miner started,
        // and the program ends when it cannot be.
        assert_eq!(answer, 1, "{given}:\n{screen}");
        assert!(
            screen.contains(" MINING AT A POOL ON DEVNET\n"),
            "{given}:\n{screen}"
        );
        assert_eq!(asked.len(), 1, "{given}: {asked:?}");
        assert!(
            screen.contains("🚨 The fast miner stopped 3 times in a row"),
            "{given}:\n{screen}"
        );
        assert!(
            !screen.contains("Nothing was started"),
            "{given}:\n{screen}"
        );
    }
    // A pool on the internet: nothing more is said. The addresses kept for
    // examples in writing are no different here from any other.
    for given in ["203.0.113.5", "[2001:db8::5]:3333", "8.8.8.8"] {
        let (answer, screen, asked, _) = started_to_mine_at(given, false);
        assert_eq!(answer, 1, "{given}:\n{screen}");
        assert!(!screen.contains("The pool is on"), "{given}:\n{screen}");
        assert!(
            screen.contains(" MINING AT A POOL ON DEVNET\n"),
            "{given}:\n{screen}"
        );
        assert_eq!(asked.len(), 1, "{given}: {asked:?}");
    }
}

// Not the Go program's. A pool's name is looked up once, when the program
// starts, and is refused if it stands for an address where no pool can be,
// with the name and the address it stands for. A name that cannot be
// looked up is mined at as before: the fast miner looks it up itself, and
// it is not looked at again (part R13, N-19).
#[test]
fn a_pools_name_that_stands_for_an_address_where_no_pool_can_be_is_refused() {
    let asked_for = Arc::new(Mutex::new(Vec::<String>::new()));
    let noted = Arc::clone(&asked_for);
    let look_up: cvn_net::private::LookUp = Arc::new(move |name: &str| {
        noted.lock().unwrap().push(name.to_string());
        let numbers: &[&str] = match name {
            "metadata.example" => &["169.254.169.254"],
            "mixed.example" => &["203.0.113.5", "ff02::1"],
            "linkonly.example" => &["fe80::1"],
            "poolbox" => &["fe80::1", "192.168.1.5"],
            "pool.lan" => &["192.168.1.5"],
            "localhost" => &["::1", "127.0.0.1"],
            "pool.example.org" => &["203.0.113.5"],
            _ => &[],
        };
        numbers.iter().map(|ip| ip.parse().unwrap()).collect()
    });
    for (given, in_settings_file, said) in [
        (
            "metadata.example",
            false,
            "🚨 --pool-mine metadata.example:28083: metadata.example stands for 169.254.169.254, which is on this machine's own link (169.254.0.0/16), where no pool can be. Nothing was started.\n",
        ),
        (
            "metadata.example:3333",
            true,
            "🚨 metadata.example:3333, given as \"mine_at_pool\" in miner_config.json: metadata.example stands for 169.254.169.254, which is on this machine's own link (169.254.0.0/16), where no pool can be. Nothing was started.\n",
        ),
        (
            "stratum+tcp://mixed.example:3333",
            false,
            "🚨 --pool-mine mixed.example:3333: mixed.example stands for ff02::1, which is one many machines listen on together (ff00::/8), where no pool can be. Nothing was started.\n",
        ),
        // A name that stands for nothing but a link-local address is
        // refused, as one that stands for any other address where no pool
        // can be.
        (
            "linkonly.example",
            false,
            "🚨 --pool-mine linkonly.example:28083: linkonly.example stands for fe80::1, which is on this machine's own link (fe80::/10), where no pool can be. Nothing was started.\n",
        ),
    ] {
        asked_for.lock().unwrap().clear();
        let (answer, screen, asked, log) =
            started_to_mine_at_looked_up(given, in_settings_file, Arc::clone(&look_up));
        assert!(screen.contains(said), "{given}: no {said:?} in:\n{screen}");
        assert_eq!(
            answer,
            cvn_node::start::run::POOL_ADDRESS_REFUSED,
            "{given}:\n{screen}"
        );
        assert!(!screen.contains(" MINING AT A POOL"), "{given}:\n{screen}");
        assert!(asked.is_empty(), "{given}: {asked:?}");
        assert!(!log.contains("fast miner"), "{given}:\n{log}");
        // Looked up once, by its name alone.
        let host = given
            .trim_start_matches("stratum+tcp://")
            .split(':')
            .next()
            .unwrap();
        assert_eq!(
            *asked_for.lock().unwrap(),
            vec![host.to_string()],
            "{given}"
        );
    }
    // A name on this computer or on the owner's own network is mined at,
    // and the owner is told so; one on the internet, or one that cannot
    // be looked up, is mined at as before. A machine on the owner's own
    // network, given by its name, may answer for it with its IPv6
    // link-local address too (LLMNR, mDNS): that answer is left out, as
    // the name has another, and the pool is mined at (the fourth round of
    // outside review, part R15, L-1).
    for (given, note) in [
        (
            "poolbox",
            Some(
                "📍 The pool is on your own network (poolbox:28083, at 192.168.1.5), not on the internet.\n",
            ),
        ),
        (
            "pool.lan",
            Some(
                "📍 The pool is on your own network (pool.lan:28083, at 192.168.1.5), not on the internet.\n",
            ),
        ),
        (
            "localhost:3333",
            Some("📍 The pool is on this computer (localhost:3333, at ::1).\n"),
        ),
        ("pool.example.org", None),
        ("nobody-knows.example", None),
    ] {
        asked_for.lock().unwrap().clear();
        let (answer, screen, asked, _) =
            started_to_mine_at_looked_up(given, false, Arc::clone(&look_up));
        assert_eq!(answer, 1, "{given}:\n{screen}");
        assert!(
            screen.contains(" MINING AT A POOL ON DEVNET\n"),
            "{given}:\n{screen}"
        );
        assert_eq!(asked.len(), 1, "{given}: {asked:?}");
        match note {
            Some(note) => assert!(screen.contains(note), "{given}: no {note:?} in:\n{screen}"),
            None => assert!(!screen.contains("The pool is on"), "{given}:\n{screen}"),
        }
        assert_eq!(
            asked_for.lock().unwrap().len(),
            1,
            "{given}: looked up once"
        );
    }
    // A number is not looked up.
    asked_for.lock().unwrap().clear();
    started_to_mine_at_looked_up("203.0.113.5", false, Arc::clone(&look_up));
    assert!(asked_for.lock().unwrap().is_empty());
}

// Not the Go program's. A node that no other pushes blocks to, because
// the ones it is connected to said they have no place left, would learn
// of a new block only by its look at the others' chains, once a minute,
// with a block every 45 seconds. It looks every five seconds while that
// lasts. Tried on 13 December 2026 with real nodes (`PORTING.md`).
#[test]
fn a_node_nobody_has_a_place_for_looks_at_the_others_chains_every_five_seconds() {
    let secs = Duration::from_secs;
    // As before, where blocks are pushed to it or nobody refused it.
    assert!(!lag_watch_is_due(secs(59), 1, 0, false));
    assert!(lag_watch_is_due(secs(60), 1, 0, false));
    assert!(!lag_watch_is_due(secs(59), 0, 0, false));
    assert!(
        !lag_watch_is_due(secs(59), 1, 3, false),
        "one node pushes blocks to it"
    );
    // No place anywhere.
    assert!(!lag_watch_is_due(Duration::from_millis(4999), 0, 1, false));
    assert!(lag_watch_is_due(secs(5), 0, 1, false));
    assert!(lag_watch_is_due(secs(5), 0, 6, false));
}

// Not the Go program's. Found by the third round of outside review, part
// R11, C-01: a node that every seed hung up on, all 600 of their places
// being taken, was told nothing, so nothing turned the look every five
// seconds on, and it looked once a minute with a block every 45 seconds.
// A node now goes by what it sees for itself: while no node pushes blocks
// to it and a call it made has failed or been hung up on, it looks every
// five seconds, whether or not anybody told it anything.
#[test]
fn a_node_whose_calls_failed_or_were_hung_up_on_looks_every_five_seconds_untold() {
    let secs = Duration::from_secs;
    assert!(!lag_watch_is_due(Duration::from_millis(4999), 0, 0, true));
    assert!(lag_watch_is_due(secs(5), 0, 0, true));
    assert!(
        !lag_watch_is_due(secs(59), 1, 0, true),
        "one node pushes blocks to it"
    );
    assert!(lag_watch_is_due(secs(60), 1, 0, true));
    assert!(
        !lag_watch_is_due(secs(59), 0, 0, false),
        "a node that has called nobody looks once a minute"
    );

    // And read off the connections a node keeps. A seed is called and
    // cannot be reached, or hangs up before it has said anything.
    let seed = "198.51.100.7:28080".to_string();
    let call = |uplinks: &Uplinks| {
        let opened = uplinks.to_open(
            std::slice::from_ref(&seed),
            |_| true,
            |_| false,
            Instant::now(),
        );
        assert_eq!(opened, std::slice::from_ref(&seed));
    };
    let uplinks = Uplinks::new();
    assert!(!lag_watch_is_due_for(secs(59), &uplinks));
    call(&uplinks);
    assert!(
        !lag_watch_is_due_for(secs(59), &uplinks),
        "a call that is still being made is not one that failed"
    );
    uplinks.ended(&seed, false, secs(0), Instant::now());
    assert!(!lag_watch_is_due_for(Duration::from_millis(4999), &uplinks));
    assert!(
        lag_watch_is_due_for(secs(5), &uplinks),
        "the seed could not be reached, and the node waits a minute to look"
    );
    // It is called again and says it will push blocks: once a minute.
    call(&uplinks);
    assert!(lag_watch_is_due_for(secs(5), &uplinks), "still no feed");
    uplinks.note_live(&seed);
    assert!(!lag_watch_is_due_for(secs(59), &uplinks));
    assert!(lag_watch_is_due_for(secs(60), &uplinks));
    // That connection is over within two minutes: every five seconds.
    uplinks.ended_early(&seed, secs(0), false, Instant::now());
    assert!(lag_watch_is_due_for(secs(5), &uplinks));
}
