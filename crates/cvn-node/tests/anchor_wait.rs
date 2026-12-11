//! The wait for the anchor, held to the Go program's answers.
//!
//! `vectors/anchor_wait.json` is what a Go node printed and decided while it
//! waited for its network's anchor, phase by phase, with a computer on the
//! Bitcoin network and block explorers played by the Go tool; how its
//! network stood when the wait was over; what its watch said afterwards
//! when Bitcoin went on, or replaced the block; and anchors settled before
//! a node starts, from the command line and from the file. The Rust code is
//! put through the same and must print and decide the same.
//!
//! The Go node looked every twenty milliseconds for as long as a phase
//! lasted, and its tool wrote a line that was printed many times running
//! once. Here a phase is three looks, and what they print is put together
//! the same way. Where the Go tool let a minute pass, the clock handed in
//! here is moved on by as much.
//!
//! The computer and the explorers that stand in here hold the chains the Go
//! tool's held, which are in the file. How the node asks them is held to
//! the Go program in `cvn-net` (`tests/fetching.rs`); what is held here is
//! what the node makes of what it finds.

mod support;

use std::collections::HashMap;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::bitcoin_chain::BitcoinFigures;
use cvn_core::hash::{decode_hex, double_sha256, hex_lower, reversed};
use cvn_core::network::{Anchor, Network};
use cvn_net::bitcoin_peers::{
    BitcoinFollower, BitcoinSetting, BitcoinSources, bitcoin_message, read_bitcoin_message,
    read_count, trim_space_as_go, write_count,
};
use cvn_node::Clock;
use cvn_node::anchor_wait::{
    ANCHOR_FRESHNESS, AnchorSaid, AnchorTrouble, AnchorWait, Outside, anchor_lookup_allowed,
    genesis_anchor_file_name, resolve_genesis_anchor,
};
use cvn_node::genesis_watch::{
    ANCHOR_SETTLED_DEPTH, GENESIS_WATCH_INTERVAL, GenesisWatch, SeedsCompared, anchor_warning,
    compare_genesis_with_seeds, genesis_warning,
};
use serde_json::Value;
use support::SetClock;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/anchor_wait.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn number(value: &Value, name: &str) -> i64 {
    value
        .get(name)
        .and_then(Value::as_i64)
        .unwrap_or_else(|| panic!("no number {name} in {value}"))
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn texts(value: &Value, name: &str) -> Vec<String> {
    list(value, name)
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn headers(value: &Value, name: &str) -> Vec<Vec<u8>> {
    list(value, name)
        .iter()
        .map(|header| decode_hex(header.as_str().unwrap_or("")).expect("a header in hex"))
        .collect()
}

fn setting(answers: &Value) -> BitcoinSetting {
    BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(answers, "period_blocks"),
            period_seconds: number(answers, "period_seconds"),
            easiest_bits: number(answers, "easiest_bits") as u32,
        },
        start_height: number(answers, "start_height"),
        start_header: text(answers, "start_header").to_string(),
        anchor_easiest_bits: number(answers, "anchor_easiest_bits") as u32,
    }
}

/// What a script's world holds at the moment.
#[derive(Default)]
struct Held {
    /// The chain the computer and the explorer of a follower hold, from the
    /// starting block on.
    chain: Vec<Vec<u8>>,
    /// What each explorer answers when one block is asked of several.
    sources: Vec<Value>,
}

/// What stands in for the Bitcoin network and the explorers.
struct World {
    start: i64,
    held: Arc<Mutex<Held>>,
    /// The computer's address, if one is in reach.
    computer: Option<String>,
    /// Whether an explorer that holds the same chain is in reach.
    explorer: bool,
    /// Whether one block is asked of several explorers.
    several: bool,
    now: i64,
}

const EXPLORER: &str = "http://explorer.test";

/// What an explorer says of one block.
fn block_of(height: i64, raw: &[u8]) -> String {
    let word =
        |from: usize| u32::from_le_bytes([raw[from], raw[from + 1], raw[from + 2], raw[from + 3]]);
    format!(
        r#"{{"height":{height},"version":{},"timestamp":{},"bits":{},"nonce":{},"merkle_root":"{}","previousblockhash":"{}"}}"#,
        word(0),
        word(68),
        word(72),
        word(76),
        hex_lower(&reversed(&raw[36..68])),
        hex_lower(&reversed(&raw[4..36]))
    )
}

impl World {
    /// The explorer that holds the chain, asked for a path.
    fn of_the_chain(&self, path: &str) -> Option<String> {
        let held = self.held.lock().unwrap();
        let tip = self.start + held.chain.len() as i64 - 1;
        if path == "/blocks/tip/height" {
            return Some(tip.to_string());
        }
        let top: i64 = path.strip_prefix("/blocks/")?.parse().ok()?;
        if top > tip || top < self.start {
            return None;
        }
        let low = (top - 9).max(self.start);
        let blocks: Vec<String> = (low..=top)
            .rev()
            .map(|height| block_of(height, &held.chain[(height - self.start) as usize]))
            .collect();
        Some(format!("[{}]", blocks.join(",")))
    }

    /// One of the several explorers, asked for a path.
    fn of_several(&self, place: usize, path: &str) -> Option<String> {
        let held = self.held.lock().unwrap();
        let source = held.sources.get(place)?;
        if number(source, "tip_status") == 0 {
            return None;
        }
        let (status, body) = if path == "/blocks/tip/height" {
            (number(source, "tip_status"), text(source, "tip"))
        } else if path.starts_with("/block-height/") {
            (number(source, "hash_status"), text(source, "hash"))
        } else if path.starts_with("/block/") && path.ends_with("/header") {
            (number(source, "header_status"), text(source, "header"))
        } else {
            (404, "not found")
        };
        (status == 200).then(|| body.to_string())
    }
}

impl BitcoinSources for World {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        self.computer.iter().cloned().collect()
    }

    fn explorers(&self) -> Vec<String> {
        if self.several {
            (0..3)
                .map(|place| format!("http://several{place}.test"))
                .collect()
        } else if self.explorer {
            vec![EXPLORER.to_string()]
        } else {
            Vec::new()
        }
    }

    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        let body = match url.strip_prefix(EXPLORER) {
            Some(path) => self.of_the_chain(path)?,
            None => {
                let rest = url.strip_prefix("http://several")?;
                let (place, path) = rest.split_once(".test")?;
                self.of_several(place.parse().ok()?, path)?
            }
        };
        let body = body.as_bytes();
        Some(trim_space_as_go(&body[..body.len().min(at_most as usize)]).to_vec())
    }

    fn now_unix(&self) -> i64 {
        self.now
    }

    fn shuffled(&self, list: Vec<String>) -> Vec<String> {
        list
    }
}

/// Plays one computer on the Bitcoin network that holds the chain of the
/// world it is in, and gives its address.
fn serve_computer(held: Arc<Mutex<Held>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let held = Arc::clone(&held);
            std::thread::spawn(move || {
                let mut reading: TcpStream = stream.try_clone().expect("a second hold on the line");
                while let Ok((command, payload)) = read_bitcoin_message(&mut reading) {
                    match command.as_slice() {
                        b"version" => {
                            let mut reply = bitcoin_message("version", &[0u8; 86]);
                            reply.extend(bitcoin_message("verack", &[]));
                            reply.extend(bitcoin_message("ping", &[1, 2, 3, 4, 5, 6, 7, 8]));
                            let _ = stream.write_all(&reply);
                        }
                        b"getheaders" => {
                            let chain = held.lock().unwrap().chain.clone();
                            let known: HashMap<[u8; 32], usize> = chain
                                .iter()
                                .enumerate()
                                .map(|(place, raw)| (double_sha256(raw), place))
                                .collect();
                            let named = payload.get(4..).and_then(read_count);
                            let from = named.and_then(|(count, rest)| {
                                rest.as_chunks::<32>()
                                    .0
                                    .iter()
                                    .take(count as usize)
                                    .find_map(|hash| known.get(hash).copied())
                            });
                            let mut reply = Vec::new();
                            match from {
                                None => write_count(&mut reply, 0),
                                Some(from) => {
                                    let following = &chain[from + 1..];
                                    let following = &following[..following.len().min(2000)];
                                    write_count(&mut reply, following.len());
                                    for raw in following {
                                        reply.extend_from_slice(raw);
                                        reply.push(0);
                                    }
                                }
                            }
                            let _ = stream.write_all(&bitcoin_message("headers", &reply));
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    address
}

/// What was printed, with a line that was printed many times running given
/// once, as the Go tool gives it.
fn as_the_tool_gives_it(printed: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in printed.split('\n') {
        if !line.is_empty() && lines.last() == Some(&line) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn network_of(name: &str, anchor: Anchor) -> Network {
    let mut network = Network::devnet_as_go();
    network.name = name.to_string();
    network.anchor = anchor;
    network.genesis_timestamp = 0;
    network
}

#[test]
fn a_node_waits_for_its_anchor_as_the_go_program_does() {
    let answers = answers();
    let setting = setting(&answers);
    let database_file = text(&answers, "database_file");
    let scripts = list(&answers, "scripts");
    assert_eq!(scripts.len(), 15);
    let (mut phases_held, mut warnings_held) = (0, 0);
    for script in scripts {
        let name = text(script, "name");
        let height = number(script, "height");
        let mut network = network_of(
            text(script, "network"),
            Anchor {
                bitcoin_height: height,
                not_before: number(script, "not_before"),
                ..Anchor::default()
            },
        );
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join(genesis_anchor_file_name(&network));
        let held = Arc::new(Mutex::new(Held::default()));
        let clock = SetClock::new();
        let world: Arc<dyn BitcoinSources> = Arc::new(World {
            start: setting.start_height,
            held: Arc::clone(&held),
            computer: flag(script, "computer").then(|| serve_computer(Arc::clone(&held))),
            explorer: flag(script, "explorer"),
            several: height <= setting.start_height,
            now: clock.unix(),
        });
        let follower = BitcoinFollower::new(height, &setting);
        let freshness = if flag(script, "fresh") {
            ANCHOR_FRESHNESS
        } else {
            Duration::from_secs(100 * 365 * 24 * 3600)
        };
        let outside = Outside {
            clock: &clock,
            folder: folder.path(),
            sources: &world,
            follower: follower.as_ref(),
            setting: &setting,
            freshness,
        };
        let mut wait = AnchorWait::new(
            &texts(script, "args"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );
        let mut printed = wait.banner(&network, &outside).printed("<time>") + "\n";
        let mut started = false;
        for phase in list(script, "phases") {
            let note = format!("{name}: {}", text(phase, "note"));
            assert!(!started, "{note}: the wait was over before this phase");
            clock.move_on(Duration::from_secs(number(phase, "after") as u64));
            if flag(phase, "set_file") {
                let content = decode_hex(text(phase, "file_hex")).expect("the file in hex");
                std::fs::write(&file, content).expect("the anchor file");
            }
            if flag(phase, "set_holding") {
                held.lock().unwrap().chain = headers(phase, "holding");
            }
            if flag(phase, "set_sources") {
                held.lock().unwrap().sources = list(phase, "sources").to_vec();
            }
            let mut all_said = Vec::new();
            for _ in 0..3 {
                if started {
                    break;
                }
                let mut say = |said: AnchorSaid| {
                    printed.push_str(&said.printed("<time>"));
                    printed.push('\n');
                    all_said.push(said);
                };
                started = wait.look(&mut network, &outside, &mut say).is_none();
            }
            assert_eq!(started, flag(phase, "started"), "{note}");
            // A node that may look its anchor up says each thing at most
            // once a minute, so nothing is said twice in three looks. (The
            // Go tool gives a line printed many times running once, which
            // would hide a line said at every look.)
            if anchor_lookup_allowed(&texts(script, "args")) {
                for (place, said) in all_said.iter().enumerate() {
                    assert!(
                        !all_said[..place].contains(said),
                        "{note}: said twice within a minute: {said}"
                    );
                }
            }
            assert_eq!(
                as_the_tool_gives_it(&printed),
                text(phase, "printed"),
                "{note}"
            );
            printed.clear();
            phases_held += 1;
        }
        assert!(started, "{name}: the wait was never over");
        assert_eq!(
            network.anchor.bitcoin_header,
            text(script, "anchor_header"),
            "{name}"
        );
        assert_eq!(
            network.anchor.bitcoin_hash,
            text(script, "anchor_hash"),
            "{name}"
        );
        assert_eq!(
            network.genesis_timestamp,
            number(script, "genesis_timestamp"),
            "{name}"
        );
        assert_eq!(
            hex_lower(&std::fs::read(&file).unwrap_or_default()),
            text(script, "file_after_hex"),
            "{name}"
        );
        for warned in list(script, "warnings") {
            let note = format!("{name}: {}", text(warned, "note"));
            if flag(warned, "set_holding") {
                held.lock().unwrap().chain = headers(warned, "holding");
            }
            if flag(warned, "set_sources") {
                held.lock().unwrap().sources = list(warned, "sources").to_vec();
            }
            let (settled, warning) =
                anchor_warning(&network, follower.as_ref(), &world, &setting, database_file);
            assert_eq!(settled, flag(warned, "settled"), "{note}");
            assert_eq!(
                warning.unwrap_or_default(),
                text(warned, "warning"),
                "{note}"
            );
            warnings_held += 1;
        }
    }
    assert_eq!((phases_held, warnings_held), (40, 11));
}

#[test]
fn an_anchor_is_settled_before_the_start_as_the_go_program_settles_it() {
    let answers = answers();
    let setting = setting(&answers);
    let resolved = list(&answers, "resolved");
    assert_eq!(resolved.len(), 28);
    for case in resolved {
        let note = text(case, "note");
        let mut network = network_of(
            text(case, "network"),
            Anchor {
                bitcoin_height: number(case, "height"),
                not_before: number(case, "not_before"),
                unscheduled: flag(case, "unscheduled"),
                bitcoin_header: text(case, "released").to_string(),
                ..Anchor::default()
            },
        );
        let folder = tempfile::tempdir().expect("a folder");
        if flag(case, "has_file") {
            let content = decode_hex(text(case, "file_hex")).expect("the file in hex");
            std::fs::write(
                folder.path().join(genesis_anchor_file_name(&network)),
                content,
            )
            .expect("the anchor file");
        }
        let settled = resolve_genesis_anchor(
            &mut network,
            &texts(case, "args"),
            folder.path(),
            setting.anchor_easiest_bits,
        );
        assert_eq!(
            settled
                .as_ref()
                .err()
                .map(ToString::to_string)
                .unwrap_or_default(),
            text(case, "error"),
            "{note}"
        );
        assert_eq!(
            matches!(settled, Err(AnchorTrouble::NotYetKnown { .. })),
            flag(case, "can_wait"),
            "{note}"
        );
        assert_eq!(
            network.anchor.bitcoin_header,
            text(case, "anchor_header"),
            "{note}"
        );
        assert_eq!(
            network.anchor.bitcoin_hash,
            text(case, "anchor_hash"),
            "{note}"
        );
        assert_eq!(
            network.genesis_timestamp,
            number(case, "genesis_timestamp"),
            "{note}"
        );
    }
}

// ---------------------------------------------------------------------------
// By hand: what the Go program's printing cannot show
// ---------------------------------------------------------------------------

/// The chain the computer held in a phase of a script of the answer file.
fn chain_held(answers: &Value, script: &str, phase: usize) -> Vec<Vec<u8>> {
    let script = list(answers, "scripts")
        .iter()
        .find(|entry| text(entry, "name") == script)
        .unwrap_or_else(|| panic!("no script {script}"));
    headers(&list(script, "phases")[phase], "holding")
}

fn args(given: &[&str]) -> Vec<String> {
    given.iter().map(|arg| arg.to_string()).collect()
}

const NEAR: Duration = Duration::from_secs(10);
const FAR: Duration = Duration::from_secs(60);

// Go: `if height-tip <= 3 { interval = nearInterval }` in the branch of
// `waitForGenesisAnchor` that follows Bitcoin's headers.
#[test]
fn a_node_that_follows_bitcoin_looks_often_once_bitcoin_is_three_blocks_short() {
    let answers = answers();
    let setting = setting(&answers);
    // The first script's computer holds Bitcoin to block 810 at first.
    let to_810 = chain_held(
        &answers,
        "a node follows Bitcoin to its block and starts",
        0,
    );
    assert_eq!(to_810.len(), 11);
    for (height, wanted) in [(815, FAR), (814, FAR), (813, NEAR), (811, NEAR)] {
        let mut network = network_of(
            "launch-test",
            Anchor {
                bitcoin_height: height,
                ..Anchor::default()
            },
        );
        let folder = tempfile::tempdir().expect("a folder");
        let held = Arc::new(Mutex::new(Held {
            chain: to_810.clone(),
            sources: Vec::new(),
        }));
        let clock = SetClock::new();
        let world: Arc<dyn BitcoinSources> = Arc::new(World {
            start: setting.start_height,
            held: Arc::clone(&held),
            computer: Some(serve_computer(Arc::clone(&held))),
            explorer: false,
            several: false,
            now: clock.unix(),
        });
        let follower = BitcoinFollower::new(height, &setting);
        let outside = Outside {
            clock: &clock,
            folder: folder.path(),
            sources: &world,
            follower: follower.as_ref(),
            setting: &setting,
            freshness: ANCHOR_FRESHNESS,
        };
        let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
        assert_eq!(
            wait.look(&mut network, &outside, &mut |_| {}),
            Some(wanted),
            "Bitcoin at 810, waiting for {height}"
        );
    }
}

fn source(tip: &str) -> Value {
    serde_json::json!({
        "tip_status": 200, "tip": tip,
        "hash_status": 404, "hash": "Block height out of range",
        "header_status": 404, "header": "Block not found",
    })
}

// Go: `if tip > 0 && height-tip <= 3 { near = true }` and `if near {
// interval = nearInterval }` in the branch that watches the explorers.
#[test]
fn a_rehearsal_looks_often_once_bitcoin_is_three_blocks_short_and_goes_on_looking_often() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 700,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = SetClock::new();
    let world: Arc<dyn BitcoinSources> = Arc::new(World {
        start: setting.start_height,
        held: Arc::clone(&held),
        computer: None,
        explorer: false,
        several: true,
        now: clock.unix(),
    });
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    let mut look = |tips: &[&str]| {
        held.lock().unwrap().sources = tips.iter().map(|tip| source(tip)).collect();
        wait.look(&mut network, &outside, &mut |_| {})
    };
    // Explorers that do not answer say nothing of how near Bitcoin is.
    assert_eq!(look(&[]), Some(FAR), "nobody answers");
    assert_eq!(look(&["690", "696"]), Some(FAR), "four blocks short");
    assert_eq!(
        look(&["no number", "-3"]),
        Some(FAR),
        "no height that counts"
    );
    assert_eq!(look(&["690", "697"]), Some(NEAR), "three blocks short");
    // Once near, always near: even when the explorers say Bitcoin is far,
    // or say nothing.
    assert_eq!(
        look(&["600", "601"]),
        Some(NEAR),
        "far again, by their word"
    );
    assert_eq!(look(&[]), Some(NEAR), "nobody answers any more");
}

// Go: with `--no-anchor-lookup` neither branch runs, and the wait is
// `farInterval`.
#[test]
fn a_node_that_may_not_look_its_anchor_up_looks_at_its_file_at_the_long_interval() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 812,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = SetClock::new();
    let world: Arc<dyn BitcoinSources> = Arc::new(World {
        start: setting.start_height,
        held,
        computer: None,
        explorer: false,
        several: false,
        now: clock.unix(),
    });
    let follower = BitcoinFollower::new(812, &setting);
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: follower.as_ref(),
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node", "--no-anchor-lookup"]), NEAR, FAR);
    assert_eq!(wait.look(&mut network, &outside, &mut |_| {}), Some(FAR));
    assert!(!anchor_lookup_allowed(&args(&[
        "cvn_node",
        "--no-anchor-lookup"
    ])));
    assert!(anchor_lookup_allowed(&args(&[
        "cvn_node",
        "--no-anchor-lookups"
    ])));
    assert!(anchor_lookup_allowed(&args(&[
        "cvn_node",
        "--no-anchor-lookup=1"
    ])));
    assert!(anchor_lookup_allowed(&args(&[])));
}

const OURS: &str = "aa00000000000000000000000000000000000000000000000000000000000001";
const OTHER: &str = "bb00000000000000000000000000000000000000000000000000000000000002";
const THIRD: &str = "cc00000000000000000000000000000000000000000000000000000000000003";

fn seeds(count: usize) -> Vec<String> {
    (0..count).map(|place| format!("seed{place}")).collect()
}

/// A seed's answer, by the seed's place in a list of answers.
fn answer_of(answers: &'static [Option<&'static str>]) -> impl Fn(&str) -> Option<String> {
    move |seed: &str| {
        let place: usize = seed.strip_prefix("seed")?.parse().ok()?;
        answers[place].map(str::to_string)
    }
}

// Go: `compareGenesisWithSeeds` in `genesis_watch.go`.
#[test]
fn the_first_block_is_compared_with_the_seeds_as_the_go_program_compares_it() {
    // A node without a first block compares nothing, and asks nobody.
    let asked = std::cell::Cell::new(0);
    let counting = |_: &str| {
        asked.set(asked.get() + 1);
        Some(OTHER.to_string())
    };
    assert_eq!(
        compare_genesis_with_seeds("", &seeds(3), &counting),
        SeedsCompared::default()
    );
    assert_eq!(asked.get(), 0);
    // No answer, "none", an identifier in capitals or a digit short, or an
    // empty answer: these say nothing either way.
    static NOTHING_SAID: [Option<&str>; 5] = [
        None,
        Some("none"),
        Some("AA00000000000000000000000000000000000000000000000000000000000001"),
        Some("aa0000000000000000000000000000000000000000000000000000000000001"),
        Some(""),
    ];
    assert_eq!(NOTHING_SAID[2].unwrap().to_lowercase(), OURS);
    assert_eq!(NOTHING_SAID[3].unwrap().len(), 63);
    assert_eq!(
        compare_genesis_with_seeds(OURS, &seeds(5), &answer_of(&NOTHING_SAID)),
        SeedsCompared::default()
    );
    // Seeds that agree, and seeds that do not. The other first block shown
    // is the last one heard.
    static MIXED: [Option<&str>; 5] = [Some(OURS), Some(OTHER), None, Some(THIRD), Some(OURS)];
    assert_eq!(
        compare_genesis_with_seeds(OURS, &seeds(5), &answer_of(&MIXED)),
        SeedsCompared {
            same: 2,
            different: 2,
            theirs: THIRD.to_string(),
        }
    );
    assert_eq!(
        compare_genesis_with_seeds(OURS, &[], &answer_of(&MIXED)),
        SeedsCompared::default()
    );
}

// Go: `genesisWarning` in `genesis_watch.go`. The sentence is typed here
// from the Go file, not taken from the Rust code.
#[test]
fn the_owner_is_warned_of_seeds_on_another_first_block_in_the_go_programs_words() {
    static AGREE: [Option<&str>; 3] = [Some(OURS), None, Some(OURS)];
    static DIFFER: [Option<&str>; 4] = [Some(OURS), Some(OTHER), None, Some(OTHER)];
    static ALL_DIFFER: [Option<&str>; 1] = [Some(THIRD)];
    assert_eq!(genesis_warning(OURS, &seeds(3), &answer_of(&AGREE)), None);
    assert_eq!(genesis_warning("", &seeds(4), &answer_of(&DIFFER)), None);
    let siren = char::from_u32(0x1f6a8).unwrap();
    let sentence = |different: usize, answered: usize, theirs: &str| {
        [
            format!("{siren} [FIRST BLOCK] {different} of the {answered} seeds that answered started from a different first block than this node. "),
            format!("This node: {OURS}. Theirs: {theirs}. This node and they are on separate networks and will never share a block. "),
            "The network is the one that begins from the Bitcoin block still in Bitcoin's chain: run with --show-genesis to see which Bitcoin block this node started from, and compare it with a Bitcoin block explorer before mining further.".to_string(),
        ]
        .concat()
    };
    assert_eq!(
        genesis_warning(OURS, &seeds(4), &answer_of(&DIFFER)),
        Some(sentence(2, 3, OTHER))
    );
    assert_eq!(
        genesis_warning(OURS, &seeds(1), &answer_of(&ALL_DIFFER)),
        Some(sentence(1, 1, THIRD))
    );
}

// Go: `runGenesisWatch` in `genesis_watch.go`, one turn of its loop.
#[test]
fn the_watch_looks_at_the_anchor_until_it_is_settled_and_at_the_seeds_always() {
    assert_eq!(GENESIS_WATCH_INTERVAL, Duration::from_secs(300));
    assert_eq!(ANCHOR_SETTLED_DEPTH, 6);
    let anchor_asked = std::cell::Cell::new(0);
    let anchor_says = std::cell::RefCell::new((false, Some("the anchor".to_string())));
    let anchor = || {
        anchor_asked.set(anchor_asked.get() + 1);
        anchor_says.borrow().clone()
    };
    let seeds_say = std::cell::RefCell::new(Some("the seeds".to_string()));
    let seeds = || seeds_say.borrow().clone();

    // A node that may look anchors up watches the anchor first, then the
    // seeds, and shows both lines in that order.
    let mut watch = GenesisWatch::new(true);
    assert!(!watch.anchor_settled());
    assert_eq!(
        watch.round(&anchor, &seeds),
        vec!["the anchor", "the seeds"]
    );
    *anchor_says.borrow_mut() = (false, None);
    *seeds_say.borrow_mut() = None;
    assert_eq!(watch.round(&anchor, &seeds), Vec::<String>::new());
    assert_eq!(anchor_asked.get(), 2);
    // Settled, with a last line: the line is shown, and the anchor is not
    // looked at again.
    *anchor_says.borrow_mut() = (true, Some("a last word".to_string()));
    assert_eq!(watch.round(&anchor, &seeds), vec!["a last word"]);
    assert!(watch.anchor_settled());
    *seeds_say.borrow_mut() = Some("the seeds".to_string());
    assert_eq!(watch.round(&anchor, &seeds), vec!["the seeds"]);
    assert_eq!(anchor_asked.get(), 3);

    // A node that may not look anchors up never looks at the anchor.
    let mut seeds_only = GenesisWatch::new(false);
    assert!(seeds_only.anchor_settled());
    assert_eq!(seeds_only.round(&anchor, &seeds), vec!["the seeds"]);
    assert_eq!(anchor_asked.get(), 3);
}

// Go: `if anchor.BitcoinHeight <= 0 || anchor.BitcoinHeader == ""` at the
// head of `anchorWarning`.
#[test]
fn a_network_without_an_anchor_has_nothing_to_watch() {
    let answers = answers();
    let setting = setting(&answers);
    let header = text(&list(&answers, "scripts")[0], "anchor_header").to_string();
    let world: Arc<dyn BitcoinSources> = Arc::new(World {
        start: setting.start_height,
        held: Arc::new(Mutex::new(Held::default())),
        computer: None,
        explorer: false,
        several: true,
        now: 0,
    });
    for (height, header, settled) in [
        (0, header.as_str(), true),
        (-1, header.as_str(), true),
        (700, "", true),
        // An anchor, and nobody to ask about it: not settled, and no line.
        (700, header.as_str(), false),
    ] {
        let network = network_of(
            "launch-test",
            Anchor {
                bitcoin_height: height,
                bitcoin_header: header.to_string(),
                ..Anchor::default()
            },
        );
        assert_eq!(
            anchor_warning(&network, None, &world, &setting, "cvn.db"),
            (settled, None),
            "height {height}, header {header:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// By hand: figures an outside reviewer found no test held
// ---------------------------------------------------------------------------

/// A header of the small Bitcoin dated at a moment, made here: its hash
/// and the header in hex.
fn header_dated(answers: &Value, seconds: i64) -> (String, String) {
    let easiest = number(answers, "anchor_easiest_bits") as u32;
    let mut raw = [0u8; 80];
    raw[0] = 1;
    raw[36] = 7;
    raw[68..72].copy_from_slice(&(seconds as u32).to_le_bytes());
    raw[72..76].copy_from_slice(&easiest.to_le_bytes());
    for nonce in 0u32.. {
        raw[76..80].copy_from_slice(&nonce.to_le_bytes());
        let header = hex_lower(&raw);
        if let Ok((hash, _)) = cvn_core::bitcoin::parse_bitcoin_header_with_limit(&header, easiest)
        {
            return (hash, header);
        }
    }
    unreachable!("some nonce gives a header its work")
}

fn holding(tip: &str, hash: &str, header: &str) -> Value {
    serde_json::json!({
        "tip_status": 200, "tip": tip,
        "hash_status": 200, "hash": hash,
        "header_status": 200, "header": header,
    })
}

// Go: `anchorFreshnessNanos = int64(3 * time.Hour)` and `if age :=
// time.Since(time.Unix(dated, 0)); age > anchorFreshness() || age <
// -anchorFreshness()` in `waitForGenesisAnchor`. The recorded scripts hand
// in blocks dated decades from the clock; here the block is dated a few
// seconds inside and a few seconds outside the three hours, both ways.
#[test]
fn a_node_that_saw_bitcoin_short_takes_a_block_dated_within_three_hours_of_its_clock() {
    let answers = answers();
    let setting = setting(&answers);
    assert_eq!(ANCHOR_FRESHNESS, Duration::from_secs(3 * 60 * 60));
    let three_hours = 3 * 60 * 60;
    for (away, taken) in [
        (-three_hours + 5, true),
        (-three_hours - 5, false),
        (three_hours - 5, true),
        (three_hours + 5, false),
        (0, true),
    ] {
        let mut network = network_of(
            "launch-test",
            Anchor {
                bitcoin_height: 700,
                ..Anchor::default()
            },
        );
        let folder = tempfile::tempdir().expect("a folder");
        let held = Arc::new(Mutex::new(Held::default()));
        let clock = SetClock::new();
        let world: Arc<dyn BitcoinSources> = Arc::new(World {
            start: setting.start_height,
            held: Arc::clone(&held),
            computer: None,
            explorer: false,
            several: true,
            now: clock.unix(),
        });
        let outside = Outside {
            clock: &clock,
            folder: folder.path(),
            sources: &world,
            follower: None,
            setting: &setting,
            freshness: ANCHOR_FRESHNESS,
        };
        let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
        // The node sees Bitcoin one block short.
        held.lock().unwrap().sources = vec![source("699"), source("699")];
        assert!(wait.look(&mut network, &outside, &mut |_| {}).is_some());
        // Then two explorers hand it a block dated so far from its clock.
        let (hash, header) = header_dated(&answers, clock.unix() + away);
        held.lock().unwrap().sources = vec![
            holding("700", &hash, &header),
            holding("700", &hash, &header),
        ];
        let started = wait.look(&mut network, &outside, &mut |_| {}).is_none();
        assert_eq!(
            started, taken,
            "a block dated {away} seconds from the clock"
        );
        assert_eq!(network.anchor.bitcoin_header.is_empty(), !taken, "{away}");
    }
}

// Go: `time.Since(lastReport) > time.Minute` in `waitForGenesisAnchor`.
#[test]
fn how_the_wait_stands_is_told_again_after_a_minute_and_not_before() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 700,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held::default()));
    held.lock().unwrap().sources = vec![source("650"), source("650")];
    let clock = SetClock::new();
    let world: Arc<dyn BitcoinSources> = Arc::new(World {
        start: setting.start_height,
        held: Arc::clone(&held),
        computer: None,
        explorer: false,
        several: true,
        now: clock.unix(),
    });
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    let mut said_at = |seconds_on: u64| {
        clock.move_on(Duration::from_secs(seconds_on));
        let mut said = Vec::new();
        assert!(
            wait.look(&mut network, &outside, &mut |line| said.push(line))
                .is_some()
        );
        said
    };
    let told = vec![AnchorSaid::BitcoinAt {
        height: 700,
        tip: 650,
    }];
    assert_eq!(said_at(0), told, "the first look");
    assert_eq!(said_at(0), Vec::new(), "a moment later");
    assert_eq!(said_at(55), Vec::new(), "55 seconds later");
    // Now 65 seconds after the first telling.
    assert_eq!(said_at(10), told, "65 seconds later");
    assert_eq!(
        said_at(55),
        Vec::new(),
        "55 seconds after the second telling"
    );
    assert_eq!(said_at(10), told, "65 seconds after the second telling");
}

// ---------------------------------------------------------------------------
// By hand: what faults put in on purpose showed no test held
// ---------------------------------------------------------------------------

/// A rehearsal's world: several explorers and no computer.
fn rehearsal(
    setting: &BitcoinSetting,
    held: &Arc<Mutex<Held>>,
    now: i64,
) -> Arc<dyn BitcoinSources> {
    Arc::new(World {
        start: setting.start_height,
        held: Arc::clone(held),
        computer: None,
        explorer: false,
        several: true,
        now,
    })
}

// Go: `anchorFromFile` gives nothing for a file that holds only blank
// space (`strings.TrimSpace(string(raw)) == ""`), so such a file is not
// tried as a header and the owner is told nothing about it.
#[test]
fn a_file_of_blank_space_is_no_header_and_nothing_is_said_of_it() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 700,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join(genesis_anchor_file_name(&network));
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = SetClock::new();
    let world = rehearsal(&setting, &held, clock.unix());
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    // Look-ups off: a file that cannot be used would be told of at every
    // look.
    let mut wait = AnchorWait::new(&args(&["cvn_node", "--no-anchor-lookup"]), NEAR, FAR);
    for content in ["", " ", " \r\n\t\n"] {
        std::fs::write(&file, content).expect("the anchor file");
        let mut said = Vec::new();
        assert!(
            wait.look(&mut network, &outside, &mut |line| said.push(line))
                .is_some()
        );
        assert_eq!(said, Vec::new(), "a file holding {content:?}");
    }
    std::fs::write(&file, "x").expect("the anchor file");
    let mut said = Vec::new();
    assert!(
        wait.look(&mut network, &outside, &mut |line| said.push(line))
            .is_some()
    );
    assert_eq!(said.len(), 1, "a file holding a letter");
}

// Go: `time.Unix(dated, 0).UTC().Format("2 January 2006 15:04 UTC")` in
// `waitForGenesisAnchor`: the day as it is, the hour and the minute in two
// digits. The moments were worked out by hand from the calendar.
#[test]
fn a_date_is_written_as_the_go_program_writes_it() {
    let warning = char::from_u32(0x26a0).unwrap();
    let picture = char::from_u32(0xfe0f).unwrap();
    for (dated, written) in [
        (1_688_526_245, "5 July 2023 03:04 UTC"),
        (1_709_251_140, "29 February 2024 23:59 UTC"),
        (946_684_800, "1 January 2000 00:00 UTC"),
        (0, "1 January 1970 00:00 UTC"),
    ] {
        assert_eq!(
            AnchorSaid::NotTheBlockWaitedFor { height: 700, dated }.printed("12:00:00"),
            format!(
                "{warning}{picture}  The explorers gave a block for height 700 dated {written}, which cannot be the block this node has been waiting for. Not using it."
            )
        );
    }
}

// Go: `if tip > 0 && tip < height { sawItMissing = true }`: Bitcoin at the
// height is not Bitcoin short of it, so a node that first sees Bitcoin at
// the height (with the explorers not yet agreed) does not hold the block's
// date to its clock afterwards.
#[test]
fn a_node_that_first_sees_bitcoin_at_the_height_has_not_seen_it_short() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 700,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = SetClock::new();
    let world = rehearsal(&setting, &held, clock.unix());
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    // A block dated a year before the clock.
    let (hash, header) = header_dated(&answers, clock.unix() - 365 * 86_400);
    held.lock().unwrap().sources = vec![holding("700", &hash, &header), source("700")];
    assert!(wait.look(&mut network, &outside, &mut |_| {}).is_some());
    held.lock().unwrap().sources = vec![
        holding("700", &hash, &header),
        holding("700", &hash, &header),
    ];
    assert!(
        wait.look(&mut network, &outside, &mut |_| {}).is_none(),
        "the block was held to the clock though Bitcoin was never seen short"
    );
}

// Go: `if tip > 0 && height-tip <= 3 { near = true }`: explorers that give
// no height have not shown Bitcoin to be near, however low the height
// waited for is.
#[test]
fn explorers_that_give_no_height_do_not_make_a_rehearsal_look_often() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 2,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = SetClock::new();
    let world = rehearsal(&setting, &held, clock.unix());
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    assert_eq!(wait.look(&mut network, &outside, &mut |_| {}), Some(FAR));
    held.lock().unwrap().sources = vec![source("1"), source("1")];
    assert_eq!(wait.look(&mut network, &outside, &mut |_| {}), Some(NEAR));
}

// Go: `follower.done()` in `waitForGenesisAnchor` once the block is reached,
// and in `anchorWarning` after every look: the lines to computers on the
// Bitcoin network are closed, and the computer's address is kept to be
// tried first next time.
#[test]
fn the_lines_to_the_bitcoin_network_are_closed_when_the_block_is_reached_and_after_each_look_of_the_watch()
 {
    let answers = answers();
    let setting = setting(&answers);
    let script = "a node follows Bitcoin to its block and starts";
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 812,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held {
        chain: chain_held(&answers, script, 0),
        sources: Vec::new(),
    }));
    let clock = SetClock::new();
    let world: Arc<dyn BitcoinSources> = Arc::new(World {
        start: setting.start_height,
        held: Arc::clone(&held),
        computer: Some(serve_computer(Arc::clone(&held))),
        explorer: false,
        several: false,
        now: clock.unix(),
    });
    let follower = BitcoinFollower::new(812, &setting).expect("a follower");
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: Some(&follower),
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    // Two blocks short: the line stays open between looks.
    assert!(wait.look(&mut network, &outside, &mut |_| {}).is_some());
    assert_eq!(follower.connected(), 1);
    // The block is mined: the node starts, and the line is closed.
    held.lock().unwrap().chain = chain_held(&answers, script, 2);
    assert!(wait.look(&mut network, &outside, &mut |_| {}).is_none());
    assert_eq!(follower.connected(), 0);
    assert_eq!(follower.addresses_to_try().len(), 1);
    // The watch opens a line to look, and closes it again.
    let (settled, warning) = anchor_warning(&network, Some(&follower), &world, &setting, "cvn.db");
    assert_eq!((settled, warning), (false, None));
    assert_eq!(follower.connected(), 0);
    assert_eq!(follower.addresses_to_try().len(), 1);
}

// ---------------------------------------------------------------------------
// By hand: where the Rust program does otherwise than the Go program, on
// purpose
// ---------------------------------------------------------------------------

/// A clock that is 35 seconds further on each time it is asked for a moment
/// to measure from, and counts how often it is asked.
struct StepClock {
    started: Instant,
    readings: AtomicUsize,
}

impl Clock for StepClock {
    fn unix(&self) -> i64 {
        1_800_000_000
    }

    fn unix_nanos(&self) -> i64 {
        self.unix() * 1_000_000_000
    }

    fn instant(&self) -> Instant {
        let nth = self.readings.fetch_add(1, Ordering::SeqCst);
        self.started + Duration::from_secs(35 * nth as u64)
    }
}

// Number 79 in `PARITY.md`. Go: `waitForGenesisAnchor` asks
// `time.Since(lastReport) > time.Minute` up to three times within one look:
// for the anchor file, for a block that cannot be used, and for how the
// wait stands. With a clock that moves 35 seconds at every reading, the Go
// program's second look finds the minute not yet over for the file (35
// seconds) and over for the other two (70 and 105 seconds), so the warning
// about the file misses its turn. Here the clock is read once for a look:
// at 0, 35, 70, 105 and 140 seconds, and everything is told at the first,
// the third and the fifth, 70 seconds apart.
#[test]
fn everything_a_look_has_to_tell_goes_by_one_reading_of_the_clock() {
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 700,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join(genesis_anchor_file_name(&network));
    // A file that holds no usable header: there is a warning about it.
    std::fs::write(&file, "x").expect("the anchor file");
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = StepClock {
        started: Instant::now(),
        readings: AtomicUsize::new(0),
    };
    let world = rehearsal(&setting, &held, clock.unix());
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    let mut look = || {
        let mut told = Vec::new();
        let waits = wait.look(&mut network, &outside, &mut |said| {
            told.push(match said {
                AnchorSaid::FileNotUsable { .. } => "the file",
                AnchorSaid::NotTheBlockWaitedFor { .. } => "not the block",
                AnchorSaid::ReachedButNotAgreed { .. } => "reached",
                AnchorSaid::BitcoinAt { .. } => "short",
                _ => "something else",
            });
        });
        assert!(waits.is_some(), "the wait was over");
        told
    };
    // The node sees Bitcoin one block short.
    held.lock().unwrap().sources = vec![source("699"), source("699")];
    assert_eq!(
        look(),
        ["the file", "short"],
        "the first look, at 0 seconds"
    );
    // From here two explorers hand it a block dated a year before its
    // clock, which cannot be the block it has been waiting for.
    let (hash, header) = header_dated(&answers, clock.unix() - 365 * 86_400);
    held.lock().unwrap().sources = vec![
        holding("700", &hash, &header),
        holding("700", &hash, &header),
    ];
    let everything = ["the file", "not the block", "reached"];
    assert_eq!(look(), [""; 0], "the second look, at 35 seconds");
    assert_eq!(look(), everything, "the third look, at 70 seconds");
    assert_eq!(look(), [""; 0], "the fourth look, at 105 seconds");
    assert_eq!(look(), everything, "the fifth look, at 140 seconds");
    assert_eq!(
        clock.readings.load(Ordering::SeqCst),
        5,
        "how often the clock was read in five looks"
    );
}

// Number 81 in `PARITY.md`. Go: `anchorFromSource` takes a height too large
// for 64 bits as 9,223,372,036,854,775,807, also with other bytes after the
// digits, and `waitForGenesisAnchor` then says Bitcoin has reached the
// height and looks often from then on (`height-tip <= 3`). Here such a
// height is no answer at all.
#[test]
fn a_height_too_large_for_64_bits_does_not_make_a_waiting_node_say_bitcoin_has_reached_the_height()
{
    let answers = answers();
    let setting = setting(&answers);
    let mut network = network_of(
        "launch-test",
        Anchor {
            bitcoin_height: 700,
            ..Anchor::default()
        },
    );
    let folder = tempfile::tempdir().expect("a folder");
    let held = Arc::new(Mutex::new(Held::default()));
    let clock = SetClock::new();
    let world = rehearsal(&setting, &held, clock.unix());
    let outside = Outside {
        clock: &clock,
        folder: folder.path(),
        sources: &world,
        follower: None,
        setting: &setting,
        freshness: ANCHOR_FRESHNESS,
    };
    let mut wait = AnchorWait::new(&args(&["cvn_node"]), NEAR, FAR);
    let mut look = |tips: &[&str]| {
        held.lock().unwrap().sources = tips.iter().map(|tip| source(tip)).collect();
        let mut said = Vec::new();
        let waits = wait.look(&mut network, &outside, &mut |line| said.push(line));
        (said, waits)
    };
    // Every explorer gives such a height: none of them has said how far
    // Bitcoin is.
    assert_eq!(
        look(&["99999999999999999999", "99999999999999999999x"]),
        (vec![AnchorSaid::ExplorersSilent { height: 700 }], Some(FAR))
    );
    // One of them gives a height that can be read: that one counts.
    clock.move_on(Duration::from_secs(61));
    assert_eq!(
        look(&["99999999999999999999", "650"]),
        (
            vec![AnchorSaid::BitcoinAt {
                height: 700,
                tip: 650
            }],
            Some(FAR)
        )
    );
}
