//! The text wallet's menu, put to the answers the Go program wrote
//! (`vectors\wallet_menu.json`, made by `answer_key_wallet_menu_test.go`).
//!
//! Every script of the file is played through `TextWallet::run`: the files
//! it starts with are put in a new folder, what it types is typed, and two
//! stand-in nodes answer as the script says. What was printed, what was
//! asked of the nodes (in order, with the transfer handed in), and what was
//! left in the folder are then held against what the Go program did.
//!
//! Two things more are looked at in every script. A line that holds bytes
//! that are no UTF-8 (a password typed at a terminal that is not set to
//! UTF-8) is typed byte for byte, from `typed_hex`. And the typing must be
//! hidden for every key and every password and for nothing else: it is to
//! be hidden when the question has been printed and shown again before
//! anything more is (Go: `readSecretLine`).
//!
//! The differences that are known and on purpose are expected, and exactly
//! these and nothing wider:
//!
//! - A point alone (".") as a fee or a gift: Go reads nought, Rust reads no
//!   number (number 9 in `PARITY.md`). The script says so in `point_alone`.
//! - What a web library says after "could not reach the node: ": only the
//!   sentence up to those words is compared, on both sides.
//! - The end of what is typed: every script ends with 7, so it never comes.
//!   (The wallet closing at the end of typing is in `by_hand.rs`.)
//! - Rewriting `miner_config.json`: Rust keeps the settings that are not
//!   texts, Go drops them (number 97 in `PARITY.md`). The answer file lists
//!   them in `non_text_settings` of each script. The menu reads the file
//!   as a list of texts, so after Rust has kept such a setting the menu
//!   shows no address, where Go (which dropped it) shows the new one.
//! - A typed address with a letter outside ASCII, a quote or an angle
//!   bracket in it, asked after as the coins of that address: Go sends the
//!   bytes as they are, Rust sends them as escapes (`address_as_asked` in
//!   `nodes.rs` says so; `PARITY.md` has no number for it). The two scripts
//!   are named in `ESCAPED_ADDRESSES`, and the escaped form is the exact
//!   one expected.
//!
//! Nothing here touches a real node, a real key or a real folder: the nodes
//! are tables in this file and the folder is a new one for each script.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

use cvn_core::giving::GiftError;
use cvn_core::hash::decode_hex;
use cvn_core::network::Network;
use cvn_core::recovery::PasswordLock;
use cvn_core::renewals::RenewalNote;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wire::decode_transfer_from_peer;
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::{Answer, Nodes, Web};
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::text::TextWallet;
use serde_json::{Map, Value, json};

/// The "now" of the file.
const NOW: i64 = 1_800_000_000;

// ---------------------------------------------------------------------------
// The answer file
// ---------------------------------------------------------------------------

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/wallet_menu.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut whole: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    assert_eq!(
        whole["network"], "devnet",
        "the file is for another network"
    );
    whole["answers"].take()
}

// ---------------------------------------------------------------------------
// Two stand-in nodes
// ---------------------------------------------------------------------------

/// What one request was.
struct Logged {
    node: &'static str,
    method: &'static str,
    path: String,
    transfer: Option<Value>,
}

/// The two nodes of a script, "local" at `http://local` and "fallback" at
/// `http://fallback`, and a note of every request.
struct StandIns<'a> {
    local: &'a Value,
    fallback: &'a Value,
    log: Mutex<Vec<Logged>>,
    hits: Mutex<HashMap<String, usize>>,
    network: &'a Network,
}

impl StandIns<'_> {
    fn answer(
        &self,
        method: &'static str,
        url: &str,
        body: Option<&[u8]>,
        at_most: u64,
    ) -> Option<Option<Answer>> {
        // Outer None: nobody listens. Inner None: hung up.
        let (name, table, path) = if let Some(path) = url.strip_prefix("http://local") {
            ("local", self.local, path)
        } else if let Some(path) = url.strip_prefix("http://fallback") {
            ("fallback", self.fallback, path)
        } else {
            panic!("the wallet asked {url}, which is no stand-in node");
        };
        assert!(path.starts_with('/'), "{url}");
        if table["down"].as_bool() == Some(true) {
            return None;
        }
        let path_only = path.split('?').next().unwrap_or(path);
        let mut transfer = None;
        if method == "POST"
            && path_only == "/transaction"
            && let Ok(tx) = decode_transfer_from_peer(body.unwrap_or_default())
        {
            transfer = Some(json!({
                "id": tx.id,
                "timestamp": tx.timestamp,
                "public_key": tx.public_key,
                "witness": tx.witness,
                "inputs": tx.inputs.iter().map(|input| json!({
                    "source_tx_id": input.source_tx_id,
                    "index": input.index,
                    "amount_units": input.amount_units,
                })).collect::<Vec<_>>(),
                "outputs": tx.outputs.iter().map(|output| json!({
                    "recipient": output.recipient,
                    "units": output.amount.units(),
                })).collect::<Vec<_>>(),
                "fee_units": tx.fee.units(),
                "signature_ok": check_transfer_standalone(self.network, &tx).is_ok(),
            }));
        }

        self.log.lock().unwrap().push(Logged {
            node: name,
            method,
            path: path.to_string(),
            transfer,
        });
        let replies = &table["replies"];
        let mut key = format!("{method} {path}");
        if replies.get(&key).is_none_or(Value::is_null) {
            key = format!("{method} {path_only}");
        }
        let list = replies
            .get(&key)
            .and_then(Value::as_array)
            .filter(|list| !list.is_empty());
        let Some(list) = list else {
            return Some(Some(Answer {
                status: 404,
                body: Vec::new(),
                whole: true,
            }));
        };
        let hit = {
            let mut hits = self.hits.lock().unwrap();
            let count = hits.entry(format!("{name}|{key}")).or_insert(0);
            let hit = *count;
            *count += 1;
            hit.min(list.len() - 1)
        };
        let reply = &list[hit];
        if reply["hang_up"].as_bool() == Some(true) {
            return Some(None);
        }
        let mut text = reply["body"]
            .as_str()
            .unwrap_or_default()
            .as_bytes()
            .to_vec();
        text.truncate(usize::try_from(at_most).unwrap_or(usize::MAX));
        Some(Some(Answer {
            status: u16::try_from(reply["status"].as_i64().unwrap()).unwrap(),
            body: text,
            whole: true,
        }))
    }
}

impl Web for StandIns<'_> {
    fn get(&self, url: &str, _: Duration, at_most: u64) -> Option<Answer> {
        self.answer("GET", url, None, at_most).flatten()
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        _: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        match self.answer("POST", url, Some(body), at_most) {
            None => Err("dial tcp: connection refused".to_string()),
            Some(None) => Err("EOF".to_string()),
            Some(Some(answer)) => Ok(answer),
        }
    }
}

// ---------------------------------------------------------------------------
// Playing a script
// ---------------------------------------------------------------------------

/// What a script left behind.
struct Played {
    output: String,
    /// What was printed, byte for byte.
    screen: Vec<u8>,
    /// Each time the typing was hidden: how much had been printed when it
    /// was hidden, and how much when it was shown again (nothing if it
    /// never was).
    hidings: Vec<(usize, Option<usize>)>,
    requests: Vec<Logged>,
    folder: tempfile::TempDir,
}

/// A screen that what hides the typing can look at too.
struct Screen(Rc<RefCell<Vec<u8>>>);

impl Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn text_of(value: &Value) -> Option<&str> {
    value.as_str()
}

fn write_before(folder: &Path, script: &Value) {
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    if let Some(text) = text_of(&script["miner_config_before"]) {
        write("miner_config.json", text);
    }
    if let Some(text) = text_of(&script["wallet_key_before"]) {
        write("wallet_key.json", text);
    }
    if let Some(text) = text_of(&script["renewals_raw_before"]) {
        write("wallet_renewals.json", text);
    }
    if let Some(notes) = script["renewals_before"].as_array() {
        let notes = notes
            .iter()
            .map(|note| RenewalNote {
                address: note["address"].as_str().unwrap().to_string(),
                sent: NOW - note["age_seconds"].as_i64().unwrap(),
                fee_units: note["fee_units"].as_i64().unwrap(),
                coins: note["coins"]
                    .as_array()
                    .map(|coins| {
                        coins
                            .iter()
                            .map(|coin| coin.as_str().unwrap().to_string())
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect();
        RenewalRecord::in_folder(folder).save(notes).unwrap();
    }
    if let Some(others) = script["other_before"].as_object() {
        for (name, text) in others {
            write(name, text.as_str().unwrap());
        }
    }
}

/// The private keys a menu prints for a new wallet, in order. The wallet is
/// handed these as its dice: the Go program's dice were fixed by a seed that
/// this program cannot repeat, and the key it printed is what it drew.
fn keys_printed(output: &str) -> Vec<[u8; 32]> {
    const MARK: &str = " PRIVATE KEY (keep secret): ";
    output
        .lines()
        .filter_map(|line| line.strip_prefix(MARK))
        .map(|hex| {
            let mut bytes = [0u8; 32];
            for (at, byte) in bytes.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).unwrap();
            }
            bytes
        })
        .collect()
}

fn play(script: &Value, typed: &[String], expected_output: &str) -> Played {
    let folder = tempfile::tempdir().unwrap();
    write_before(folder.path(), script);
    let network = Network::named("devnet").unwrap();
    let nodes = StandIns {
        local: &script["local"],
        fallback: &script["fallback"],
        log: Mutex::new(Vec::new()),
        hits: Mutex::new(HashMap::new()),
        network: &network,
    };
    let args: Vec<String> = script["args"]
        .as_array()
        .map(|args| {
            args.iter()
                .map(|arg| arg.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default();
    let now = || NOW;
    let keys = keys_printed(expected_output);
    let drawn = Cell::new(0usize);
    let random_bytes = || {
        let at = drawn.get();
        drawn.set(at + 1);
        Some(
            keys.get(at)
                .copied()
                .unwrap_or([(at as u8).wrapping_add(7); 32]),
        )
    };
    let save_miner_address = |address: &str| {
        cvn_node::start::chosen::save_miner_address(folder.path(), address)
            .map_err(|why| why.to_string())
    };
    // The typing is hidden from nobody here, as it was in Go, where what
    // was typed came from a file. When it is asked for is written down.
    let screen = Rc::new(RefCell::new(Vec::new()));
    let hidings = Rc::new(RefCell::new(Vec::new()));
    let hide_typing = {
        let (screen, hidings) = (Rc::clone(&screen), Rc::clone(&hidings));
        move || -> (Box<dyn FnOnce()>, bool) {
            let at = hidings.borrow().len();
            hidings.borrow_mut().push((screen.borrow().len(), None));
            let (screen, hidings) = (Rc::clone(&screen), Rc::clone(&hidings));
            let show_again = move || hidings.borrow_mut()[at].1 = Some(screen.borrow().len());
            (Box::new(show_again), false)
        }
    };
    let wallet = TextWallet {
        wallet: Wallet {
            network: &network,
            nodes: Nodes {
                web: &nodes,
                gateways: vec!["http://local".to_string(), "http://fallback".to_string()],
            },
            record: RenewalRecord::in_folder(folder.path()),
            now: &now,
        },
        keys: KeyFile::in_folder(folder.path(), &PasswordLock),
        args: &args,
        status_url: "http://local/status".to_string(),
        settings_file: folder.path().join("miner_config.json"),
        save_miner_address: &save_miner_address,
        random_bytes: &random_bytes,
        east_of_utc: script["east_of_utc"].as_i64().unwrap_or(0),
        hide_typing: &hide_typing,
    };
    // A line that holds bytes that are no UTF-8 cannot stand in a JSON
    // text: the file then gives every line again in hex.
    let lines: Vec<Vec<u8>> = match script["typed_hex"].as_array() {
        Some(in_hex) => {
            assert_eq!(in_hex.len(), typed.len(), "{}", script["name"]);
            in_hex
                .iter()
                .map(|line| decode_hex(line.as_str().unwrap()).expect("a line in hex"))
                .collect()
        }
        None => typed.iter().map(|line| line.as_bytes().to_vec()).collect(),
    };
    let mut input = lines.join(&b'\n');
    input.push(b'\n');
    wallet.run(&mut Cursor::new(input), &mut Screen(Rc::clone(&screen)));
    let requests = std::mem::take(&mut *nodes.log.lock().unwrap());
    drop(wallet);
    let screen = screen.borrow().clone();
    Played {
        output: String::from_utf8_lossy(&screen).into_owned(),
        screen,
        hidings: hidings.borrow().clone(),
        requests,
        folder,
    }
}

// ---------------------------------------------------------------------------
// What is expected, and the differences that are on purpose
// ---------------------------------------------------------------------------

const COULD_NOT_REACH: &str = "could not reach the node: ";

/// A text up to the words of a web library: each line that says the node
/// could not be reached is cut after those words.
fn without_library_words(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| match line.find(COULD_NOT_REACH) {
            Some(at) => format!("{}\n", &line[..at + COULD_NOT_REACH.len()]),
            None => line.to_string(),
        })
        .collect()
}

const FEE_PROMPT: &str = "Voluntary fee (press Enter for 0): ";
const CLOSED: &str = "Wallet closed.\n";
const SAVED: &str = "✅ Saved. Restart the miner for it to pay rewards to the new address.";
const SECOND_TRY: &str = " A second try with no fee is the same as renewing again. Nothing was sent: choose \"Renew my coins\" once more, type n here, and renew as usual.";
const SMALLEST_GIFT: &str = "the smallest amount that can be given is 0.0001 CVN";

/// The scripts whose typed address Rust asks for the coins of in escapes
/// where Go sends it as it is, and the path Rust is expected to ask.
const ESCAPED_ADDRESSES: [(&str, &str); 2] = [
    (
        "balance: a typed address with letters outside ASCII",
        "/utxos?address=CVN_%C3%A9%C3%A8",
    ),
    (
        "balance: a typed address with a quote and angle brackets",
        "/utxos?address=CVN_%22%3Cx%3E",
    ),
];

/// How the questions end whose answer the Go program reads unseen
/// (`readSecretLine` in `wallet.go`: a key, the 24 words, a password).
const UNSEEN: [&str; 2] = ["(not shown while typing): ", "The same password again: "];

/// What is typed and what is expected to be printed and asked, where a
/// point alone is typed (number 9 in `PARITY.md`); otherwise as Go's.
struct Expected {
    typed: Vec<String>,
    output: String,
}

fn expected_for(script: &Value) -> Expected {
    let typed: Vec<String> = script["typed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap().to_string())
        .collect();
    let mut output = script["output"].as_str().unwrap().to_string();
    let wrote_settings = script["miner_config_before"] != script["miner_config_after"];
    if wrote_settings && !script["non_text_settings"].as_object().unwrap().is_empty() {
        // Rust kept settings that are not texts, so the menu cannot read the
        // address the file now holds (number 97).
        let saved = output.find(SAVED).expect("the settings were written") + SAVED.len();
        let (before, after) = output.split_at(saved);
        let mut changed = String::new();
        for line in after.split_inclusive('\n') {
            if line.starts_with(" This machine's address: ") {
                changed.push_str(" This machine has no address yet (no miner_config.json here).\n");
            } else {
                changed.push_str(line);
            }
        }
        output = format!("{before}{changed}");
    }
    let Some(point) = script.get("point_alone").filter(|point| !point.is_null()) else {
        return Expected { typed, output };
    };
    let line = usize::try_from(point["line"].as_i64().unwrap()).unwrap();
    assert_eq!(typed[line], ".", "{}", script["name"]);
    match point["kind"].as_str().unwrap() {
        // Rust ends the sending at the fee, and the menu shows again. What
        // was typed after the fee is read by the menu: only the 7 that ends
        // the script is kept.
        "send_fee" => {
            let at = output.find(FEE_PROMPT).expect("the fee is asked") + FEE_PROMPT.len();
            let first_menu_ends = output.find("Choose 1-7: ").unwrap() + "Choose 1-7: ".len();
            let mut kept = typed[..=line].to_vec();
            kept.push("7".to_string());
            Expected {
                typed: kept,
                output: format!(
                    "{}❌ The fee must be zero or a positive number, with at most 8 decimal places.\n{}{CLOSED}",
                    &output[..at],
                    &output[..first_menu_ends],
                ),
            }
        }
        // Both end the matter at the same place; the sentence differs.
        "gift_text" => {
            assert_eq!(output.matches(SMALLEST_GIFT).count(), 1);
            Expected {
                typed,
                output: output.replace(SMALLEST_GIFT, &GiftError::NotAnAmount.to_string()),
            }
        }
        "renew_again_fee" => {
            assert_eq!(output.matches(SECOND_TRY).count(), 1);
            Expected {
                typed,
                output: output.replace(
                    SECOND_TRY,
                    "❌ The fee must be a positive number, with at most 8 decimal places. Nothing was sent.",
                ),
            }
        }
        other => panic!("a point alone of a kind this test does not know: {other}"),
    }
}

// ---------------------------------------------------------------------------
// Comparing
// ---------------------------------------------------------------------------

/// Where two texts first differ, with what is round it.
fn first_difference(expected: &str, found: &str) -> String {
    let at = expected
        .char_indices()
        .zip(found.chars())
        .find(|((_, a), b)| a != b)
        .map_or_else(|| expected.len().min(found.len()), |((at, _), _)| at);
    let show = |text: &str| -> String {
        let mut from = at.saturating_sub(80);
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        let mut to = (at + 120).min(text.len());
        while !text.is_char_boundary(to) {
            to += 1;
        }
        format!("{:?}", &text[from..to])
    };
    format!(
        "at byte {at}\n    Go:   {}\n    Rust: {}",
        show(expected),
        show(found)
    )
}

fn request_value(request: &Logged) -> Value {
    let mut value = json!({
        "node": request.node,
        "method": request.method,
        "path": request.path,
    });
    if let Some(transfer) = &request.transfer {
        value["transfer"] = transfer.clone();
    }
    value
}

fn file_texts(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        found.insert(
            entry.file_name().to_string_lossy().into_owned(),
            std::fs::read(entry.path()).unwrap(),
        );
    }
    found
}

/// The record of renewals with each time as an age, as the answer file has it.
fn renewals_as_ages(text: &str) -> String {
    const MARK: &str = "\"sent\": ";
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(MARK) {
        out.push_str(&rest[..at + MARK.len()]);
        rest = &rest[at + MARK.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let sent: i64 = rest[..digits].parse().unwrap();
        out.push_str(&format!("\"age {}\"", NOW - sent));
        rest = &rest[digits..];
    }
    out.push_str(rest);
    out
}

/// Everything that differs between what a script did in Go and what it did
/// here, and how many answers were compared.
fn compare(script: &Value) -> (Vec<String>, usize) {
    let name = script["name"].as_str().unwrap();
    let expected = expected_for(script);
    let played = play(script, &expected.typed, &expected.output);
    let mut differences = Vec::new();
    let mut compared = 0;
    let mut differ = |what: &str, why: String| differences.push(format!("[{name}] {what}: {why}"));

    // What was printed.
    compared += 1;
    let want = without_library_words(&expected.output);
    let found = without_library_words(&played.output);
    if want != found {
        differ("printed", first_difference(&want, &found));
    }

    // What was typed unseen: every key and every password, and nothing
    // else. The typing is hidden when the question has been printed, and
    // shown again before anything more is.
    compared += 1;
    let mut asked_unseen: Vec<usize> = UNSEEN
        .iter()
        .flat_map(|question| {
            played
                .screen
                .windows(question.len())
                .enumerate()
                .filter(|(_, found)| found == &question.as_bytes())
                .map(|(at, _)| at + question.len())
                .collect::<Vec<_>>()
        })
        .collect();
    asked_unseen.sort_unstable();
    let want: Vec<(usize, Option<usize>)> = asked_unseen
        .iter()
        .map(|printed| (*printed, Some(*printed)))
        .collect();
    if played.hidings != want {
        differ(
            "typed unseen",
            format!(
                "a key or a password was asked for where {want:?} had been printed; the typing was hidden and shown again at {:?}",
                played.hidings
            ),
        );
    }

    // What was asked of the nodes.
    let asked_go = script["requests"].as_array().unwrap();
    let asked_here: Vec<Value> = played.requests.iter().map(request_value).collect();
    compared += asked_go.len().max(asked_here.len());
    if asked_go.len() != asked_here.len() {
        differ(
            "requests",
            format!(
                "Go asked {} times, Rust {}.\n    Go:   {:?}\n    Rust: {:?}",
                asked_go.len(),
                asked_here.len(),
                asked_go.iter().map(Value::to_string).collect::<Vec<_>>(),
                asked_here.iter().map(Value::to_string).collect::<Vec<_>>(),
            ),
        );
    }
    let escaped = ESCAPED_ADDRESSES.iter().find(|(named, _)| *named == name);
    for (at, (go, here)) in asked_go.iter().zip(&asked_here).enumerate() {
        let mut go = go.clone();
        if let Some((_, path)) = escaped
            && go["path"]
                .as_str()
                .is_some_and(|asked| asked.starts_with("/utxos?address="))
        {
            go["path"] = Value::from(*path);
        }
        if &go != here {
            differ(
                "request",
                format!("number {at}\n    Go:   {go}\n    Rust: {here}"),
            );
        }
    }

    // What was left in the folder.
    let mut files = file_texts(played.folder.path());
    compared += 1;
    let names_here: Vec<&String> = files.keys().collect();
    let names_go: Vec<&str> = script["files_after"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    if names_here != names_go {
        differ(
            "files left",
            format!("Go {names_go:?}, Rust {names_here:?}"),
        );
    }

    // The settings file.
    compared += 1;
    let config = files.remove("miner_config.json");
    let config_here = config
        .as_deref()
        .map(|raw| String::from_utf8_lossy(raw).into_owned());
    match (text_of(&script["miner_config_after"]), config_here) {
        (None, None) => {}
        (Some(go), Some(here)) => {
            let non_text = script["non_text_settings"].as_object().unwrap();
            if non_text.is_empty() || text_of(&script["miner_config_before"]) == Some(go) {
                if go != here {
                    differ("miner_config.json", first_difference(go, &here));
                }
            } else {
                // Rust keeps the settings that are not texts (number 97).
                let mut want: Map<String, Value> = serde_json::from_str(go).unwrap();
                want.extend(
                    non_text
                        .iter()
                        .map(|(name, value)| (name.clone(), value.clone())),
                );
                match serde_json::from_str::<Value>(&here) {
                    Ok(found) if found == Value::Object(want.clone()) => {}
                    _ => differ(
                        "miner_config.json",
                        format!(
                            "Go's settings with the ones that are not texts are\n    {}\n    Rust wrote {here:?}",
                            Value::Object(want)
                        ),
                    ),
                }
            }
        }
        (go, here) => differ("miner_config.json", format!("Go {go:?}, Rust {here:?}")),
    }

    // The record of renewals.
    compared += 1;
    let renewals = files
        .remove("wallet_renewals.json")
        .map(|raw| renewals_as_ages(&String::from_utf8_lossy(&raw)));
    if text_of(&script["renewals_after"]).map(str::to_string) != renewals {
        differ(
            "wallet_renewals.json",
            format!("Go {:?}, Rust {renewals:?}", script["renewals_after"]),
        );
    }

    // The saved key.
    compared += 1;
    let key = files.remove("wallet_key.json");
    let key_go = &script["wallet_key_after"];
    match (key_go.as_object(), key) {
        (None, None) => {}
        (Some(go), Some(raw)) if go["unchanged"].as_bool() == Some(true) => {
            if Some(String::from_utf8_lossy(&raw).as_ref()) != text_of(&script["wallet_key_before"])
            {
                differ("wallet_key.json", "it was to be left as it was".to_string());
            }
        }
        (Some(go), Some(raw)) => {
            let Some(saved) = cvn_core::recovery::SavedKey::read(&raw) else {
                differ(
                    "wallet_key.json",
                    "the file left is not a saved key".to_string(),
                );
                return (differences, compared);
            };
            let opens = &go["opens"];
            let password = match opens["password_hex"].as_str() {
                Some(in_hex) => decode_hex(in_hex).expect("a password in hex"),
                None => opens["password"].as_str().unwrap().as_bytes().to_vec(),
            };
            let opened = saved.open(&password, &PasswordLock);
            let fields = json!({
                "about": saved.about,
                "address": saved.address,
                "method": saved.method,
                "rounds": saved.rounds,
                "salt_hex_length": saved.salt.len(),
                "nonce_hex_length": saved.nonce.len(),
            });
            let want = json!({
                "about": go["about"],
                "address": go["address"],
                "method": go["method"],
                "rounds": go["rounds"],
                "salt_hex_length": go["salt_hex_length"],
                "nonce_hex_length": go["nonce_hex_length"],
            });
            if fields != want {
                differ("wallet_key.json", format!("Go {want}, Rust {fields}"));
            }
            if opened.as_deref() != Ok(opens["private_key"].as_str().unwrap()) {
                differ(
                    "wallet_key.json",
                    format!("it opened to {opened:?}, not to the key it was made from"),
                );
            }
        }
        (go, here) => differ(
            "wallet_key.json",
            format!("Go {go:?}, Rust has a file: {}", here.is_some()),
        ),
    }

    // Every other file.
    compared += 1;
    let left: BTreeMap<String, String> = files
        .into_iter()
        .map(|(name, raw)| (name, String::from_utf8_lossy(&raw).into_owned()))
        .collect();
    let want: BTreeMap<String, String> = script["other_after"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, text)| (name.clone(), text.as_str().unwrap().to_string()))
        .collect();
    if left != want {
        differ("other files", format!("Go {want:?}, Rust {left:?}"));
    }
    (differences, compared)
}

#[test]
fn every_script_of_the_menu_goes_as_it_went_in_go() {
    let answers = answers();
    assert_eq!(answers["now"].as_i64(), Some(NOW));
    let scripts = answers["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 351, "how many scripts the file holds");
    let mut differences = Vec::new();
    let mut compared = 0;
    for script in scripts {
        let (found, count) = compare(script);
        differences.extend(found);
        compared += count;
    }
    println!(
        "menu answers: {} scripts played, {compared} answers compared, {} differ",
        scripts.len(),
        differences.len()
    );
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
    assert_eq!(compared, 4665, "how many answers were compared");
}
