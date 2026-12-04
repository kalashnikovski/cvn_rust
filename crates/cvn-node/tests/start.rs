//! The start of a node held to the Go program's answers.
//!
//! `vectors/start.json` is what the Go program made of its command line,
//! its environment and its settings file before a node is started, what it
//! said when the other machines did not answer or were on another chain,
//! and what its window showed (the tool is `answer_key_start_test.go`).
//! For the questions that end the program, the tool started the Go program
//! itself with the arguments given; the Rust start (`start::run::decide`)
//! is put the same cases and must print the same and end the same.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cvn_core::network::Network;
use cvn_net::bitcoin_peers::{BitcoinSetting, BitcoinSources};
use cvn_net::private::privacy_requested;
use cvn_node::Clock;
use cvn_node::anchor_wait::argument_value;
use cvn_node::miner::MiningHold;
use cvn_node::start::chosen::{
    Miner, backup_settings, chosen_miner, mining_switched_off, pool_address_requested,
    pool_mine_requested, pool_mine_target, read_settings, requested_network_name,
    resolve_miner_address, seeds_given, settings_problem, settings_with_address,
};
use cvn_node::start::join_check::{
    Asking, Join, Outcome, decide_join, hosts_of, join_before_mining, other_chain_message,
    short_hash,
};
use cvn_node::start::places::select_network;
use cvn_node::start::run::{Decided, Program, decide, recovery_words_lines};
use cvn_node::start::voice::{Kept, Voice};
use cvn_node::start::window::{
    Readings, Shown, Speeds, activity_line, append_keeping, colour_log_tags, dashboard_log_lines,
    drawn, format_hashrate,
};
use serde_json::Value;
use support::{NoRandomX, SetClock};

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/start.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value = serde_json::from_str(&text).expect("the answer file is JSON");
    file["answers"].clone()
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a text in the answer file")
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list in the answer file")
        .iter()
        .map(|entry| text(entry).to_string())
        .collect()
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if hex == "none" {
        return None;
    }
    Some(cvn_core::hash::decode_hex(hex).expect("hex in the answer file"))
}

fn environment(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .expect("an environment in the answer file")
        .iter()
        .map(|(name, set_to)| (name.clone(), text(set_to).to_string()))
        .collect()
}

/// The command line as the program is handed it: its own name first.
fn command_line(value: &Value) -> Vec<String> {
    let mut args = vec!["cvn_miner".to_string()];
    args.extend(texts(value));
    args
}

// ---------------------------------------------------------------------------
// The settings file
// ---------------------------------------------------------------------------

#[test]
fn the_settings_file_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let address = text(&answers["address_saved"]);
    let cases = answers["settings"].as_array().unwrap();
    assert!(cases.len() >= 60, "{} cases", cases.len());
    let mut problems = 0;
    for case in cases {
        let note = text(&case["note"]);
        let raw = from_hex(text(&case["raw_hex"]));
        let settings = read_settings(raw.as_deref());
        let expected: BTreeMap<String, String> = case["texts"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| (name.clone(), text(value).to_string()))
            .collect();
        assert_eq!(settings.texts, expected, "{note}: the settings read");
        assert_eq!(
            settings.listed_nodes,
            texts(&case["listed"]),
            "{note}: the nodes listed"
        );
        let problem = settings_problem(raw.as_deref()).unwrap_or_default();
        assert_eq!(
            problem,
            text(&case["problem"]),
            "{note}: what is wrong with it"
        );
        problems += usize::from(!problem.is_empty());
        assert_eq!(
            settings_with_address(raw.as_deref(), address),
            text(&case["saved"]),
            "{note}: the file with a new address saved in it"
        );
    }
    assert!(problems >= 30, "only {problems} files with something wrong");
}

// ---------------------------------------------------------------------------
// The owner's choices
// ---------------------------------------------------------------------------

#[test]
fn the_owners_choices_are_read_as_the_go_program_reads_them() {
    let answers = answers();
    let cases = answers["choices"].as_array().unwrap();
    assert!(cases.len() >= 55, "{} cases", cases.len());
    for case in cases {
        let note = text(&case["note"]);
        let args = command_line(&case["args"]);
        let env = environment(&case["env"]);
        let getenv = |name: &str| env.get(name).cloned().unwrap_or_default();
        let raw = from_hex(text(&case["settings_hex"]));
        let settings = read_settings(raw.as_deref());

        assert_eq!(
            requested_network_name(&args, &getenv),
            text(&case["network_asked"]),
            "{note}: the network asked for"
        );
        let (seeds, unreadable) = seeds_given(&args, &getenv);
        assert_eq!(seeds, texts(&case["seeds"]), "{note}: the seeds");
        assert_eq!(
            unreadable,
            texts(&case["seeds_unreadable"]),
            "{note}: the seeds that cannot be read"
        );
        assert_eq!(
            mining_switched_off(&args, &getenv, &settings),
            case["mining_switched_off"].as_bool().unwrap(),
            "{note}: whether mining is switched off"
        );

        let named = |miner: Miner| match miner {
            Miner::BuiltIn => "builtin",
            Miner::Xmrig => "xmrig",
        };
        let (miner, miner_error) = match chosen_miner(&args, &getenv, &settings, false) {
            Ok(miner) => (named(miner), String::new()),
            Err(why) => ("", why),
        };
        assert_eq!(miner, text(&case["miner"]), "{note}: the miner");
        assert_eq!(
            miner_error,
            text(&case["miner_error"]),
            "{note}: the miner refused"
        );
        let with_one_unpacked = match chosen_miner(&args, &getenv, &settings, true) {
            Ok(miner) => named(miner),
            Err(_) => "error",
        };
        assert_eq!(
            with_one_unpacked,
            text(&case["miner_with_one_unpacked"]),
            "{note}: the miner with a fast one unpacked"
        );

        let (address, address_error, said) = match resolve_miner_address(&args, &getenv, &settings)
        {
            Ok(resolved) => (
                resolved.address,
                String::new(),
                resolved
                    .said
                    .map_or(String::new(), |line| format!("{line}\n")),
            ),
            Err(why) => (String::new(), why, String::new()),
        };
        assert_eq!(
            address,
            text(&case["address"]),
            "{note}: the mining address"
        );
        assert_eq!(
            address_error,
            text(&case["address_error"]),
            "{note}: the mining address refused"
        );
        assert_eq!(
            said,
            text(&case["address_said"]),
            "{note}: what is said of it"
        );

        let (pool, pool_on, pool_error) = match pool_address_requested(&args) {
            Ok(Some(pool)) => (pool, true, String::new()),
            Ok(None) => (String::new(), false, String::new()),
            Err(why) => (String::new(), false, why),
        };
        assert_eq!(pool, text(&case["pool"]), "{note}: the pool's address");
        assert_eq!(
            pool_on,
            case["pool_on"].as_bool().unwrap(),
            "{note}: a pool"
        );
        assert_eq!(
            pool_error,
            text(&case["pool_error"]),
            "{note}: the pool refused"
        );

        let asked = pool_mine_requested(&args, &settings);
        assert_eq!(
            asked.as_ref().map_or("", |asked| asked.asked_by.as_str()),
            text(&case["pool_mine_asked_by"]),
            "{note}: where mining at a pool was asked"
        );
        assert_eq!(
            asked.is_some_and(|asked| asked.given.trim().is_empty()),
            case["pool_mine_given_blank"].as_bool().unwrap(),
            "{note}: whether no pool was given"
        );

        let private = |serves: bool| match privacy_requested(&args, serves) {
            Ok(private) => private.to_string(),
            Err(both) => format!("error: {both}"),
        };
        assert_eq!(
            private(false),
            text(&case["private_as_a_miner"]),
            "{note}: a miner"
        );
        assert_eq!(
            private(true),
            text(&case["private_as_a_seed"]),
            "{note}: a seed"
        );

        let backups = match backup_settings(&args) {
            Some((hours, keep)) => format!("{hours} hours, {keep} kept"),
            None => "none".to_string(),
        };
        assert_eq!(backups, text(&case["backups"]), "{note}: the backups");
        assert_eq!(
            argument_value(&args, "--connect"),
            text(&case["connect"]),
            "{note}: the nodes named with --connect"
        );
    }
}

// ---------------------------------------------------------------------------
// The networks
// ---------------------------------------------------------------------------

#[test]
fn a_pools_address_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let cases = answers["pool_addresses"].as_array().unwrap();
    assert!(cases.len() >= 77, "the answer file holds too few addresses");
    let (mut read, mut refused) = (0, 0);
    for case in cases {
        let written = text(&case["text"]);
        let (target, error) = match pool_mine_target(written, 3333) {
            Ok(target) => (target, String::new()),
            Err(why) => (String::new(), why),
        };
        assert_eq!(target, text(&case["target"]), "{written:?}: the address");
        assert_eq!(error, text(&case["error"]), "{written:?}: what is said");
        if error.is_empty() {
            read += 1;
        } else {
            refused += 1;
        }
    }
    assert!(
        read >= 20 && refused >= 40,
        "{read} read, {refused} refused"
    );
    // The port a pool is usually at is the network's own.
    assert_eq!(
        pool_mine_target("pool.example", 28083),
        Ok("pool.example:28083".to_string())
    );
    assert!(
        pool_mine_target("x!", 28083)
            .unwrap_err()
            .ends_with("pool.example.org or pool.example.org:28083")
    );
}

#[test]
fn a_network_is_chosen_as_the_go_program_chooses_it() {
    let answers = answers();
    let cases = answers["networks"].as_array().unwrap();
    assert!(cases.len() >= 17, "{} cases", cases.len());
    for case in cases {
        let asked = text(&case["asked"]);
        let env = environment(&case["env"]);
        let getenv = |name: &str| env.get(name).cloned().unwrap_or_default();
        let note = format!("{asked:?} with {env:?}");
        let chosen = match select_network(asked, &getenv) {
            Ok(chosen) => chosen,
            Err(why) => {
                assert_eq!(why, text(&case["error"]), "{note}: refused");
                continue;
            }
        };
        assert_eq!(
            "",
            text(&case["error"]),
            "{note}: the Go program refuses it"
        );
        let number = |name: &str| case[name].as_i64().unwrap();
        assert_eq!(chosen.network.name, text(&case["name"]), "{note}");
        assert_eq!(chosen.net.name, text(&case["name"]), "{note}");
        assert_eq!(
            chosen.places.description,
            text(&case["description"]),
            "{note}"
        );
        assert_eq!(
            i64::from(chosen.net.gossip_port),
            number("gossip_port"),
            "{note}"
        );
        assert_eq!(
            i64::from(chosen.net.sync_port),
            number("sync_port"),
            "{note}"
        );
        assert_eq!(
            i64::from(chosen.places.sync_fallback_port),
            number("sync_fallback_port"),
            "{note}"
        );
        assert_eq!(
            i64::from(chosen.places.status_port),
            number("status_port"),
            "{note}"
        );
        assert_eq!(chosen.places.stratum_port, number("stratum_port"), "{note}");
        assert_eq!(
            chosen.places.database_file,
            text(&case["database_file"]),
            "{note}"
        );
        assert_eq!(
            chosen.places.peer_cache_file,
            text(&case["peer_cache_file"]),
            "{note}"
        );
        assert_eq!(
            chosen.places.listen_host,
            text(&case["listen_host"]),
            "{note}"
        );
        assert_eq!(
            chosen.net.seed_hosts.len() as i64,
            number("seeds"),
            "{note}"
        );
        assert_eq!(
            chosen.places.extra_sync_urls.len() as i64,
            number("extra_sync_urls"),
            "{note}"
        );
        let economics = &chosen.network.economics;
        assert_eq!(
            economics.sweep_interval_blocks,
            number("sweep_interval_blocks"),
            "{note}"
        );
        assert_eq!(
            economics.vault_payout_blocks,
            number("vault_payout_blocks"),
            "{note}"
        );
        let anchor = &chosen.network.anchor;
        assert_eq!(anchor.bitcoin_height, number("anchor_height"), "{note}");
        assert_eq!(
            anchor.unscheduled,
            case["unscheduled"].as_bool().unwrap(),
            "{note}"
        );
        assert_eq!(anchor.placeholder, text(&case["placeholder"]), "{note}");
        assert_eq!(
            chosen.network.genesis_timestamp,
            number("genesis_timestamp"),
            "{note}"
        );
    }
}

// ---------------------------------------------------------------------------
// The program, where it ends before a node is started
// ---------------------------------------------------------------------------

/// Nobody to ask about Bitcoin: none of these cases gets that far.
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

/// Whether a line is a row of numbered recovery words and nothing else.
fn is_row_of_words(line: &str) -> bool {
    if !line.starts_with(' ') {
        return false;
    }
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.is_empty() || !parts.len().is_multiple_of(2) {
        return false;
    }
    parts.chunks(2).all(|pair| {
        let numbered = pair[0]
            .strip_suffix('.')
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        numbered && pair[1].bytes().all(|b| b.is_ascii_lowercase())
    })
}

/// Replaces what differs from one new wallet to the next, as the Go tool
/// does: every run of 48 or more hex digits, and every row of recovery
/// words.
fn masked(text: &str) -> String {
    let is_hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 48 {
            out.push_str(&format!("<{} hex>", run.len()));
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if is_hex(c) {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out.split('\n')
        .map(|line| {
            if is_row_of_words(line) {
                let first = line.split_whitespace().next().unwrap_or_default();
                format!("   <a row of words from {}>", first.trim_end_matches('.'))
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn program_in(
    folder: &std::path::Path,
    args: Vec<String>,
    env: BTreeMap<String, String>,
) -> (Program, Kept, Kept) {
    let (screen, log) = (Kept::new(), Kept::new());
    let clock: Arc<dyn Clock> = Arc::new(SetClock::new());
    let drawn = AtomicUsize::new(0);
    let program = Program {
        args,
        getenv: Arc::new(move |name| env.get(name).cloned().unwrap_or_default()),
        folder: folder.to_path_buf(),
        // A folder with no fast miner in it.
        program_folder: Some(folder.join("where the program is")),
        voice: Arc::new(Voice::new(
            Arc::clone(&clock),
            0,
            Box::new(screen.clone()),
            Box::new(log.clone()),
        )),
        clock,
        engine: Arc::new(NoRandomX),
        make_ready: Arc::new(|_| false),
        cores: 2,
        on_screen: false,
        terminal_rows: Arc::new(|| 0),
        clear_screen: Arc::new(|| {}),
        bitcoin: Arc::new(Nobody),
        bitcoin_setting: BitcoinSetting::default(),
        random_bytes: Arc::new(move || {
            // Another key each time, and each a key of the curve.
            let made = drawn.fetch_add(1, Ordering::SeqCst) as u8;
            Some([made.wrapping_add(7); 32])
        }),
        join_retry_every: Duration::from_millis(1),
    };
    (program, screen, log)
}

#[test]
fn the_program_ends_where_the_go_program_ends_and_says_the_same() {
    let answers = answers();
    let cases = answers["programs"].as_array().unwrap();
    assert!(cases.len() >= 40, "{} cases", cases.len());
    for case in cases {
        let note = text(&case["note"]);
        let folder = tempfile::tempdir().expect("a folder for the case");
        let settings_path = folder.path().join("miner_config.json");
        if let Some(raw) = from_hex(text(&case["settings_hex"])) {
            std::fs::write(&settings_path, raw).unwrap();
        }
        let (program, screen, log) = program_in(
            folder.path(),
            command_line(&case["args"]),
            environment(&case["env"]),
        );
        let answer = match decide(&program) {
            Decided::Ends(answer) => answer,
            Decided::Node(_) => panic!("{note}: a node would be started"),
        };
        let is_masked = case["masked"].as_bool().unwrap();
        let mask = |text: String| if is_masked { masked(&text) } else { text };
        assert_eq!(
            mask(screen.text()),
            text(&case["screen"]),
            "{note}: the screen"
        );
        assert_eq!(log.text(), text(&case["log"]), "{note}: the log");
        assert_eq!(
            i64::from(answer),
            case["answer"].as_i64().unwrap(),
            "{note}: the program's answer"
        );
        let after = std::fs::read(&settings_path)
            .map(|raw| String::from_utf8_lossy(&raw).into_owned())
            .unwrap_or_else(|_| "none".to_string());
        assert_eq!(
            mask(after),
            text(&case["settings_after"]),
            "{note}: the settings file afterwards"
        );
    }
}

#[test]
fn recovery_words_are_shown_as_the_go_program_shows_them() {
    let answers = answers();
    let shown: String = recovery_words_lines(text(&answers["recovery_words_key"]))
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(shown, text(&answers["recovery_words_shown"]));
    assert!(recovery_words_lines("not a key").is_empty());
}

// ---------------------------------------------------------------------------
// Joining a network that is running
// ---------------------------------------------------------------------------

#[test]
fn the_rule_for_joining_is_the_go_programs() {
    let answers = answers();
    let join = &answers["join"];
    let named = |decision: Join| match decision {
        Join::Go => join["go"].as_i64().unwrap(),
        Join::Wait => join["wait"].as_i64().unwrap(),
        Join::Refuse => join["refuse"].as_i64().unwrap(),
    };
    let decisions = join["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 27);
    for case in decisions {
        let (height, agree, differ) = (
            case["height"].as_i64().unwrap(),
            case["agree"].as_u64().unwrap() as usize,
            case["differ"].as_u64().unwrap() as usize,
        );
        assert_eq!(
            named(decide_join(height, agree, differ)),
            case["decision"].as_i64().unwrap(),
            "height {height}, {agree} agree, {differ} differ"
        );
    }
    for case in join["hosts_of"].as_array().unwrap() {
        assert_eq!(
            hosts_of(&texts(&case["sources"]), 28081),
            text(&case["hosts"])
        );
    }
    for case in join["short_hash"].as_array().unwrap() {
        assert_eq!(short_hash(text(&case["hash"])), text(&case["short"]));
    }
    let chains = join["other_chain"].as_array().unwrap();
    assert_eq!(chains.len(), 4);
    for case in chains {
        let name = text(&case["network"]);
        let mut network = Network::named(name).unwrap();
        network.anchor.bitcoin_height = case["anchor_height"].as_i64().unwrap();
        let sync_port = if name == "devnet" { 28081 } else { 18081 };
        assert_eq!(
            other_chain_message(
                &texts(&case["named"]),
                text(&case["ours"]),
                text(&case["theirs"]),
                &network,
                sync_port
            ),
            text(&case["message"]),
            "{name} from Bitcoin block {}",
            network.anchor.bitcoin_height
        );
    }
}

#[test]
fn a_node_joins_or_waits_or_stops_as_the_go_program_does() {
    let answers = answers();
    let runs = answers["join"]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 9);
    let ours = "5a".repeat(32);
    let other = "c3".repeat(32);
    let network = Network::devnet();
    let seeds = vec![
        "http://203.0.113.5:28081".to_string(),
        "http://203.0.113.9:28081".to_string(),
    ];
    for run in runs {
        let note = text(&run["note"]);
        let rounds: Vec<Vec<String>> = run["rounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(texts)
            .collect();
        let asked = AtomicI64::new(0);
        let slept = AtomicI64::new(0);
        let said = Mutex::new(String::new());
        let outcome = join_before_mining(
            &command_line(&run["args"]),
            run["mines"].as_bool().unwrap(),
            &ours,
            &network,
            28081,
            Duration::from_millis(1),
            &Asking {
                tiers: &|| vec![seeds.clone()],
                first_block_of: &|source| {
                    let seed = usize::from(source.contains("203.0.113.9"));
                    let count = asked.fetch_add(1, Ordering::SeqCst) + 1;
                    let round = (((count - 1) / 2) as usize).min(rounds.len() - 1);
                    match rounds[round][seed].as_str() {
                        "ours" => Some(ours.clone()),
                        "other" => Some(other.clone()),
                        _ => None,
                    }
                },
                height: &|| run["blocks_of_our_own"].as_i64().unwrap(),
                say: &|line| {
                    let mut said = said.lock().unwrap();
                    said.push_str(&line);
                    said.push('\n');
                },
                // A check that waits where the Go program goes on or stops
                // would wait for ever: it fails the test instead.
                sleep: &|_| {
                    assert!(
                        slept.fetch_add(1, Ordering::SeqCst) < 100,
                        "{note}: the node went on waiting for ever"
                    );
                },
            },
        );
        let mut printed = said.into_inner().unwrap();
        let refuses = run["refuses"].as_bool().unwrap();
        match outcome {
            Outcome::CarryOn => assert!(!refuses, "{note}: the Go program stops here"),
            Outcome::AnotherChain(message) => {
                assert!(refuses, "{note}: the Go program carries on");
                printed.push_str(&message);
                printed.push('\n');
            }
        }
        assert_eq!(
            printed,
            text(&run["printed"]).replace("<ours, short>", &short_hash(&ours)),
            "{note}: what is printed"
        );
        assert_eq!(
            (asked.load(Ordering::SeqCst) + 1) / 2,
            run["rounds_asked"].as_i64().unwrap(),
            "{note}: how many rounds were asked"
        );
    }
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

/// Writes every time of day in a text as the Go tool wrote it.
fn without_times(text: &str) -> String {
    let bytes = text.as_bytes();
    let is_time = |at: usize| {
        bytes.len() >= at + 10
            && bytes[at] == b'['
            && bytes[at + 9] == b']'
            && [1, 2, 4, 5, 7, 8]
                .iter()
                .all(|&i| bytes[at + i].is_ascii_digit())
            && bytes[at + 3] == b':'
            && bytes[at + 6] == b':'
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if is_time(at) {
            out.extend_from_slice(b"[<time>]");
            at += 10;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).expect("text with its times replaced is text")
}

fn figures(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .expect("a list of figures in the answer file")
        .iter()
        .map(|figure| figure.as_f64().expect("a figure"))
        .collect()
}

#[test]
fn the_windows_figures_are_the_go_programs() {
    let answers = answers();
    let window = &answers["window"];
    for case in window["log_lines_for_rows"].as_array().unwrap() {
        let rows = case["rows"].as_i64().unwrap();
        assert_eq!(
            dashboard_log_lines(rows),
            case["lines"].as_i64().unwrap(),
            "a terminal of {rows} lines"
        );
    }
    let rates = window["hashrates"].as_array().unwrap();
    assert!(rates.len() >= 17);
    for case in rates {
        let speed = case["mega_hashes"].as_f64().unwrap();
        assert_eq!(
            format_hashrate(speed, true),
            text(&case["randomx"]),
            "{speed} with RandomX"
        );
        assert_eq!(
            format_hashrate(speed, false),
            text(&case["other"]),
            "{speed} without"
        );
    }
    for case in window["tags_coloured"].as_array().unwrap() {
        let line = text(&case["line"]);
        assert_eq!(
            colour_log_tags(line, true),
            text(&case["coloured"]),
            "{line}"
        );
        assert_eq!(
            colour_log_tags(line, false),
            line,
            "{line}, without colours"
        );
    }

    // The readings, one by one from an empty start.
    let hashes = window["speeds"]["hashes_each_round"].as_array().unwrap();
    let after = window["speeds"]["speeds_after_each"].as_array().unwrap();
    assert_eq!(hashes.len(), 240);
    let mut readings = Readings::default();
    for (round, (hashes, after)) in hashes.iter().zip(after).enumerate() {
        let speeds = readings.record(hashes.as_u64().unwrap(), None);
        assert_eq!(
            vec![
                speeds.now,
                speeds.last_minute,
                speeds.last_15_minutes,
                speeds.last_hour,
                speeds.last_day
            ],
            figures(after),
            "after round {round}"
        );
    }
    // The fast miner's own figure stands in for the count, as hashes a
    // second.
    assert_eq!(
        Readings::default().record(4_000_000, Some(2_500.0)).now,
        0.0025
    );

    let mut kept = Vec::new();
    for (reading, expected) in window["append_keeping_three"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        append_keeping(&mut kept, (reading + 1) as f64, 3);
        assert_eq!(kept, figures(expected));
    }
}

#[test]
fn the_window_is_drawn_as_the_go_program_draws_it() {
    let answers = answers();
    let cases = answers["window"]["drawn"].as_array().unwrap();
    assert!(cases.len() >= 17, "{} cases", cases.len());
    for case in cases {
        let note = text(&case["note"]);
        let flag = |name: &str| case[name].as_bool().unwrap();
        let number = |name: &str| case[name].as_i64().unwrap();
        let figure = |name: &str| case[name].as_f64().unwrap();
        let height = number("height");

        // What the miner says of itself.
        let heard = Arc::new(AtomicI64::new(number("network_height_heard")));
        let mut hold = MiningHold::sharing(heard);
        if flag("held") {
            hold.set(true, text(&case["reason"]));
        }
        let status = hold.status(flag("syncing"), height);
        assert_eq!(status.0, text(&case["status"]), "{note}: the status");
        assert_eq!(status.1, flag("working"), "{note}: whether it mines");
        let status_short = hold.status_short(flag("syncing"), height);
        assert_eq!(
            status_short,
            text(&case["status_short"]),
            "{note}: the status in short"
        );

        let speeds = Speeds {
            now: figure("now"),
            last_minute: figure("last_minute"),
            last_15_minutes: figure("last_15_minutes"),
            last_hour: figure("last_hour"),
            last_day: figure("last_day"),
        };
        let shown = Shown {
            seed_only: flag("seed_only"),
            height,
            balance_units: number("balance_units"),
            speeds,
            miner_address: text(&case["miner_address"]).to_string(),
            status: status.clone(),
            status_short,
            next_block_is_randomx: flag("randomx"),
            colours: !flag("no_colour"),
            terminal_rows: 0,
            at: "<time>".to_string(),
        };
        let mut list = texts(&case["list_before"]);
        let lines: String = drawn(&shown, &mut list)
            .iter()
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(
            without_times(&lines),
            text(&case["drawn"]),
            "{note}: the window"
        );
        assert_eq!(
            list,
            texts(&case["list_after"]),
            "{note}: the list afterwards"
        );
        assert_eq!(
            activity_line(
                "<time>",
                shown.seed_only,
                &status,
                &format_hashrate(speeds.now, shown.next_block_is_randomx),
                height
            ),
            text(&case["activity"]),
            "{note}: the line for the list"
        );
    }
}
