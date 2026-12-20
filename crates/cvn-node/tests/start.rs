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
use cvn_node::start::voice::{Kept, Voice, file_stamp_at};
use cvn_node::start::wallet::WalletWorld;
use cvn_node::start::window::{
    Readings, Shown, Speeds, activity_line, append_keeping, colour_log_tags, dashboard_log_lines,
    drawn, format_hashrate,
};
use serde_json::Value;
use support::{NOW, NoRandomX, SetClock};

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

/// The files in which the owner had settings that are no texts, by the
/// case's note, and those settings as they stand in the file. The Go
/// program writes such a file again without them (number 97 in
/// `PARITY.md`); the Rust program writes them back as they stood, on
/// Nikola's word.
const KEPT_AS_WRITTEN: [(&str, &[(&str, &str)]); 8] = [
    (
        "what is not a text is passed over",
        &[
            ("a", "null"),
            ("b", r#"["x"]"#),
            ("c", r#"{"d": "e"}"#),
            ("miner", "5"),
            ("mining", "true"),
        ],
    ),
    (
        "a later entry that is no text removes the earlier text",
        &[("miner", "7")],
    ),
    ("a number too small to tell from nought", &[("a", "1e-999")]),
    (
        "the nodes its owner listed",
        &[(
            "static_mesh_seeds",
            r#"["203.0.113.5:28080", " 203.0.113.9:28080 "]"#,
        )],
    ),
    (
        "a list of nodes with other things in it",
        &[("static_mesh_seeds", r#"["", 5, null, " ", "a:1"]"#)],
    ),
    ("an empty list of nodes", &[("static_mesh_seeds", "[]")]),
    (
        "a list of nodes with nothing usable",
        &[("static_mesh_seeds", r#"["", 7]"#)],
    ),
    ("a number with a capital E", &[("a", "1E5")]),
];

/// A settings file as the Go program wrote it, with further settings put
/// in under their names, each where its name belongs in order. It is for
/// files in which no name holds a quote and no value ends in a comma.
fn with_members(written: &str, further: &[(&str, &str)]) -> String {
    let mut members: BTreeMap<String, String> = written
        .lines()
        .filter_map(|line| {
            let (name, value) = line.strip_prefix("  \"")?.split_once("\": ")?;
            Some((name.to_string(), value.trim_end_matches(',').to_string()))
        })
        .collect();
    for (name, value) in further {
        members.insert(name.to_string(), value.to_string());
    }
    let lines: Vec<String> = members
        .iter()
        .map(|(name, value)| format!("  \"{name}\": {value}"))
        .collect();
    format!("{{\n{}\n}}", lines.join(",\n"))
}

#[test]
fn the_settings_file_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let address = text(&answers["address_saved"]);
    let cases = answers["settings"].as_array().unwrap();
    assert!(cases.len() >= 60, "{} cases", cases.len());
    let (mut problems, mut kept, mut blank_entries) = (0, 0, 0);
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
        if note == "a list of nodes with other things in it" {
            // The Go program's answer here is number 99 in `PARITY.md`: it
            // keeps the entry of blank space as an empty entry. The Rust
            // program drops it.
            assert_eq!(texts(&case["listed"]), vec!["", "a:1"], "{note}");
            assert_eq!(settings.listed_nodes, vec!["a:1"], "{note}");
            blank_entries += 1;
        } else {
            assert_eq!(
                settings.listed_nodes,
                texts(&case["listed"]),
                "{note}: the nodes listed"
            );
        }
        let problem = settings_problem(raw.as_deref()).unwrap_or_default();
        assert_eq!(
            problem,
            text(&case["problem"]),
            "{note}: what is wrong with it"
        );
        problems += usize::from(!problem.is_empty());
        // Where the owner had settings that are no texts, the Go program's
        // answer is number 97 in `PARITY.md`: the file without them. The
        // Rust program's is that file with each of them back under its
        // name, as it stood.
        let saved = settings_with_address(raw.as_deref(), address);
        let go_saved = text(&case["saved"]);
        match KEPT_AS_WRITTEN.iter().find(|(of, _)| *of == note) {
            Some((_, further)) => {
                assert_eq!(saved, with_members(go_saved, further), "{note}");
                assert_ne!(saved, go_saved, "{note}");
                kept += 1;
            }
            None => assert_eq!(
                saved, go_saved,
                "{note}: the file with a new address saved in it"
            ),
        }
        // Whatever the file held, what was written is read back to the
        // same settings, with the new address in them.
        let again = read_settings(Some(saved.as_bytes()));
        let mut texts_expected = settings.texts.clone();
        texts_expected.insert("miner_address".to_string(), address.to_string());
        texts_expected.insert(
            "address_saved_by".to_string(),
            format!("cvn program: {address}"),
        );
        assert_eq!(again.texts, texts_expected, "{note}: read back");
        assert_eq!(
            again.listed_nodes, settings.listed_nodes,
            "{note}: read back"
        );
        assert_eq!(
            again.kept_as_written, settings.kept_as_written,
            "{note}: read back"
        );
        assert_eq!(settings_problem(Some(saved.as_bytes())), None, "{note}");
    }
    assert!(problems >= 30, "only {problems} files with something wrong");
    assert_eq!(kept, KEPT_AS_WRITTEN.len());
    assert_eq!(blank_entries, 1);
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

/// What looks like an IPv4 number and is none, and a single digit: the Go
/// program takes each for the name of a machine (number 107 in
/// `PARITY.md`), and the Rust program for no pool's address.
const NO_NAMES_AND_NO_NUMBERS: [&str; 4] = ["203.0.113.09", "256.1.1.1", "1.2.3", "1"];

#[test]
fn a_pools_address_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let cases = answers["pool_addresses"].as_array().unwrap();
    assert!(cases.len() >= 77, "the answer file holds too few addresses");
    let (mut read, mut refused, mut no_names) = (0, 0, 0);
    for case in cases {
        let written = text(&case["text"]);
        let (target, error) = match pool_mine_target(written, 3333) {
            Ok(target) => (target, String::new()),
            Err(why) => (String::new(), why),
        };
        if NO_NAMES_AND_NO_NUMBERS.contains(&written) {
            // The Go program's answer here is number 107 in `PARITY.md`: it
            // takes each for a machine's name. The Rust program refuses
            // them, in the words every other refusal is made in.
            assert_eq!(text(&case["target"]), format!("{written}:3333"));
            assert_eq!(text(&case["error"]), "");
            assert_eq!(target, "", "{written:?}: the address");
            assert_eq!(
                error,
                format!(
                    "\"{written}\" is not a pool's address. Give the machine's name or number, with or without a port, and nothing else: pool.example.org or pool.example.org:3333"
                ),
                "{written:?}: what is said"
            );
            no_names += 1;
        } else {
            assert_eq!(target, text(&case["target"]), "{written:?}: the address");
            assert_eq!(error, text(&case["error"]), "{written:?}: what is said");
        }
        if error.is_empty() {
            read += 1;
        } else {
            refused += 1;
        }
    }
    assert_eq!(no_names, NO_NAMES_AND_NO_NUMBERS.len());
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
    let mut started = 0;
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
        if chosen.network.name == "cvn_testnet" {
            // The Go program never named the CVN Testnet's start, and its
            // answer here is a network that is unscheduled for good. The
            // Rust program names it (number 202 in `PARITY.md`).
            assert_eq!(number("anchor_height"), 0, "{note}");
            assert!(case["unscheduled"].as_bool().unwrap(), "{note}");
            assert_eq!(anchor.bitcoin_height, 982_000, "{note}");
            assert!(!anchor.unscheduled, "{note}");
            started += 1;
        } else {
            assert_eq!(anchor.bitcoin_height, number("anchor_height"), "{note}");
            assert_eq!(
                anchor.unscheduled,
                case["unscheduled"].as_bool().unwrap(),
                "{note}"
            );
        }
        assert_eq!(anchor.placeholder, text(&case["placeholder"]), "{note}");
        assert_eq!(
            chosen.network.genesis_timestamp,
            number("genesis_timestamp"),
            "{note}"
        );
    }
    assert!(started >= 6, "{started} cases of the CVN Testnet");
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
        make_ready: Arc::new(|_, _| false),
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
        // No test looks a name up on the network: no name stands for a number.
        look_up: Arc::new(|_| Vec::new()),
        wallet_world: WalletWorld::nobody_there(),
        fast_miner: cvn_node::start::fast_miner::OfTheMachine::plain(),
        watch_for_the_end: Arc::new(|_| {}),
    };
    (program, screen, log)
}

#[test]
fn the_program_ends_where_the_go_program_ends_and_says_the_same() {
    let answers = answers();
    let cases = answers["programs"].as_array().unwrap();
    assert!(cases.len() >= 40, "{} cases", cases.len());
    let mut mended = 0;
    let mut refused_addresses = 0;
    let mut seeds_unsaid = 0;
    let mut not_scheduled = 0;
    for case in cases {
        let note = text(&case["note"]);
        // The Go program never named the CVN Testnet's start: it ends here
        // and says the network has not been scheduled. The Rust program
        // names the start (number 202 in `PARITY.md`) and goes on to wait
        // for it; what it does in each of these cases is held in
        // `the_cvn_testnet_waits_for_its_bitcoin_block_where_it_used_to_be_refused`
        // of `start_by_hand.rs`.
        if text(&case["screen"]).contains("🚨 the cvn_testnet network has not been scheduled yet.")
        {
            assert_eq!(case["answer"].as_i64(), Some(1), "{note}");
            not_scheduled += 1;
            continue;
        }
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
        let mut screen_expected = text(&case["screen"]).to_string();
        let mut after_expected = text(&case["settings_after"]).to_string();
        // The copy a new wallet leaves of a settings file it wrote over.
        let mut kept_as = None;
        match note {
            // The Go program's answer here is number 98 in `PARITY.md`: the
            // broken file is written over and what it held is gone. The
            // Rust program first keeps it beside the new one, and says so
            // in one line before the wallet is shown.
            "a broken settings file does not stop a new wallet" => {
                let name = format!("miner_config.json.before-{}", file_stamp_at(NOW));
                screen_expected = screen_expected.replacen(
                    "\n\n",
                    &format!(
                        "\n💾 miner_config.json has a mistake in it and is written afresh, with the new address alone. What it held is kept in {name}\n\n"
                    ),
                    1,
                );
                kept_as = Some(name);
                mended += 1;
            }
            // The Go program's answer here is number 97 in `PARITY.md`: the
            // file afterwards is without the owner's `"threads": 4`. The
            // Rust program writes it back.
            "a new wallet, with settings to keep" => {
                after_expected = with_members(&after_expected, &[("threads", "4")]);
                mended += 1;
            }
            _ => {}
        }
        // A machine asked to mine at a pool starts no node, and the Rust
        // program says nothing to it of seeds (number 192 in `PARITY.md`).
        const NO_SEEDS: &str = "🌐 This network has no seeds. To join other machines, start every one with --seeds HOST,HOST,...\n";
        let mine_at_pool = case["args"].as_array().is_some_and(|args| {
            args.iter().any(|arg| {
                arg.as_str()
                    .is_some_and(|arg| arg.starts_with("--pool-mine"))
            })
        }) || text(&case["settings_hex"]).contains(&hex_of("mine_at_pool"));
        if mine_at_pool && screen_expected.contains(NO_SEEDS) {
            screen_expected = screen_expected.replacen(NO_SEEDS, "", 1);
            seeds_unsaid += 1;
        }
        assert_eq!(mask(screen.text()), screen_expected, "{note}: the screen");
        assert_eq!(log.text(), text(&case["log"]), "{note}: the log");
        // The Go program answers 1 for every refusal. For a pool's address
        // that is none, the Rust program answers 3, so that the launcher
        // that kept the address can forget it (number 170 in
        // `PARITY.md`). What it says is the Go program's.
        let mut answer_expected = case["answer"].as_i64().unwrap();
        if screen_expected.contains(" is not a pool's address. ") {
            assert_eq!(answer_expected, 1, "{note}");
            answer_expected = i64::from(cvn_node::start::run::POOL_ADDRESS_REFUSED);
            refused_addresses += 1;
        }
        assert_eq!(
            i64::from(answer),
            answer_expected,
            "{note}: the program's answer"
        );
        let after = std::fs::read(&settings_path)
            .map(|raw| String::from_utf8_lossy(&raw).into_owned())
            .unwrap_or_else(|_| "none".to_string());
        assert_eq!(
            mask(after),
            after_expected,
            "{note}: the settings file afterwards"
        );
        // What else is in the folder: the copy, where one is kept, holding
        // what the settings file held, and nowhere else anything.
        let mut others: Vec<String> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != "miner_config.json")
            .collect();
        others.sort();
        assert_eq!(
            others,
            kept_as.iter().cloned().collect::<Vec<_>>(),
            "{note}"
        );
        if let Some(name) = kept_as {
            assert_eq!(
                std::fs::read(folder.path().join(name)).ok(),
                from_hex(text(&case["settings_hex"])),
                "{note}: the copy kept"
            );
        }
    }
    assert_eq!(mended, 2);
    assert_eq!(not_scheduled, 3);
    assert!(
        seeds_unsaid >= 1,
        "no case mines at a pool on a network without seeds"
    );
    assert!(
        refused_addresses >= 1,
        "no case gives what is no pool's address"
    );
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
        let mut network = Network::named_as_go(name).unwrap();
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
    let network = Network::devnet_as_go();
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
            pool_miners: None,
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
                None,
                &status,
                &format_hashrate(speeds.now, shown.next_block_is_randomx),
                height
            ),
            text(&case["activity"]),
            "{note}: the line for the list"
        );
    }
}

/// A text written as the hex of its bytes, in small letters.
fn hex_of(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}
