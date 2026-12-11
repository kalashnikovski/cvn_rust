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
//!   them in `non_text_settings` of each script.
//! - A settings file that holds a setting that is no text: Go's menu reads
//!   none of it and shows no address, Rust's reads the address as the node
//!   reads it (number 111, mended). Three scripts start with such a file,
//!   and the menu each shows before the file is written again is expected
//!   with the file's address; one of them makes a new wallet and is asked
//!   whether to replace that address. The number of such lines is fixed.
//! - A typed address with a letter outside ASCII, a quote or an angle
//!   bracket in it, asked after as the coins of that address: Go sends the
//!   bytes as they are, Rust sends them as escapes (`address_as_asked` in
//!   `nodes.rs` says so; `PARITY.md` has no number for it). The two scripts
//!   are named in `ESCAPED_ADDRESSES`, and the escaped form is the exact
//!   one expected.
//! - A key saved where a key of another address is saved already: Go puts
//!   it in the place of the first, Rust keeps both (`PARITY.md`, "More than
//!   one saved key"). One script does that, `A_SECOND_KEY_IS_SAVED`. Its
//!   file is expected to hold the first key as it was, to the letter, and
//!   then the key Go's file holds; and one line more is printed, which says
//!   that two keys are saved.
//! - Combining, renewing and a second try of a renewal sign what was shown
//!   and agreed to. Go asks the node for the coins again after the yes, and
//!   when renewing for the newest block again too, and signs by the second
//!   answers (the second outside review, part 4, F-01; mended here alone).
//!   So where Go asks a second time, Rust does not: those asks are left
//!   out of what Go asked before the two are compared, and they are
//!   counted, so that no other ask can go missing unseen. In one script
//!   the second answer is not the first: `BY_THE_HEIGHT_SHOWN`, where the
//!   newest block is known when the renewal is shown and no node says it
//!   after the yes. Go then renews nothing; Rust renews what it showed,
//!   and is expected to print, ask and leave behind what the script beside
//!   it does, `THE_SAME_RENEWAL_IN_GO`, in which Go's second answer is
//!   there.
//!
//! Nothing here touches a real node, a real key or a real folder: the nodes
//! are tables in this file and the folder is a new one for each script.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use cvn_core::giving::GiftError;
use cvn_core::hash::decode_hex;
use cvn_core::network::Network;
use cvn_core::recovery::PasswordLock;
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::Nodes;
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::text::TextWallet;
use serde_json::{Map, Value, json};

mod stand_ins;
use stand_ins::{
    Logged, NOW, StandIns, file_texts, first_difference, renewals_as_ages, request_value, text_of,
    without_library_words, write_before,
};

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
    let network = Network::named_as_go("devnet").unwrap();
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

/// The one script that saves a key where a key of another address is saved
/// already. Go's file holds the new key alone; Rust's holds both.
const A_SECOND_KEY_IS_SAVED: &str =
    "keys: c, the words are saved with a password, and the key was saved before";
/// The last line both programs print when a key is saved, and the line the
/// Rust program adds when the file then holds two.
const SAVED_KEY_LAST_LINE: &str =
    "   only the 24 recovery words (or the private key) on paper bring the coins back.
";
const TWO_KEYS_NOW: &str =
    "   2 keys are saved here now. The password you type picks the key: each has its own.
";

/// The script in which a node says what the newest block is when a renewal
/// is shown, and no node says it after the yes.
const BY_THE_HEIGHT_SHOWN: &str = "renew: the height is known at the menu and gone at the renewal";
/// A script that shows the same renewal, of the same coin, in which Go's
/// second asks are answered, and Go renews.
const THE_SAME_RENEWAL_IN_GO: &str =
    "renew: the height is known at the renewal and was not at the menu";
/// What Go says where no node told it the newest block the second time.
const NO_HEIGHT_THE_SECOND_TIME: &str = "❌ no node could say what the newest block is, so the wallet cannot tell which coins are near their date\n";
/// How many asks of Go's are expected to be second asks, over all the
/// scripts. It is counted so that it cannot grow unseen.
static ASKED_A_SECOND_TIME_IN_GO: AtomicUsize = AtomicUsize::new(0);

/// `BY_THE_HEIGHT_SHOWN` as Rust is expected to play it: Go's script up to
/// the yes, and from there what `THE_SAME_RENEWAL_IN_GO` printed, asked and
/// left behind.
fn by_the_height_shown(script: &Value, beside: &Value) -> Value {
    const ASKED: &str = "Renew these coins? (y/n): ";
    let mut script = script.clone();
    let output = script["output"].as_str().unwrap().to_string();
    assert_eq!(output.matches(NO_HEIGHT_THE_SECOND_TIME).count(), 1);
    let renewed = beside["output"].as_str().unwrap();
    let (_, after) = renewed.split_once(ASKED).expect("the renewal is asked");
    let (line, _) = after.split_once('\n').expect("a line");
    assert!(line.starts_with("✅ Renewed 1 coin(s) with 1 transfer(s) to "));
    script["output"] = Value::from(output.replace(NO_HEIGHT_THE_SECOND_TIME, &format!("{line}\n")));
    for what in ["requests", "files_after", "renewals_after"] {
        script[what] = beside[what].clone();
    }
    script
}

/// What Go asked of the nodes, without what it asked a second time after a
/// yes (see the top of this file). An ask is left out only where it is not
/// the ask Rust made in its place, asks for the coins of an address or for
/// the newest block, and was made already, word for word, since the coins
/// were first asked for after the menu was last shown.
fn without_second_asks(asked_go: &[Value], asked_here: &[Value]) -> Vec<Value> {
    let is = |ask: &Value, begins: &str| {
        ask["method"] == "GET"
            && ask["path"]
                .as_str()
                .is_some_and(|path| path.starts_with(begins))
    };
    let mut kept: Vec<Value> = Vec::new();
    // Where, in what is kept, the coins were first asked for since the menu.
    let mut coins_asked_at: Option<usize> = None;
    for ask in asked_go {
        if is(ask, "/status") {
            coins_asked_at = None;
        }
        let second = coins_asked_at.is_some_and(|from| {
            (is(ask, "/utxos?address=") || is(ask, "/block"))
                && kept[from..].contains(ask)
                && asked_here.get(kept.len()) != Some(ask)
        });
        if second {
            ASKED_A_SECOND_TIME_IN_GO.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        if coins_asked_at.is_none() && is(ask, "/utxos?address=") {
            coins_asked_at = Some(kept.len());
        }
        kept.push(ask.clone());
    }
    kept
}

/// How the questions end whose answer the Go program reads unseen
/// (`readSecretLine` in `wallet.go`: a key, the 24 words, a password).
const UNSEEN: [&str; 2] = ["(not shown while typing): ", "The same password again: "];

/// What is typed and what is expected to be printed and asked, where a
/// point alone is typed (number 9 in `PARITY.md`); otherwise as Go's.
struct Expected {
    typed: Vec<String>,
    output: String,
}

/// What the menu says of a machine whose settings file gives no address.
const NO_ADDRESS: &str = " This machine has no address yet (no miner_config.json here).\n";

/// What the menu asks after a new wallet is made on a machine with no address.
const USE_THIS: &str = "Use this address for mining on this machine? (y/n): ";

/// How many times a script's menu is expected to show an address where the
/// Go menu shows none, or to ask about replacing one (number 111). It is
/// counted so that it cannot grow unseen.
static READ_AS_THE_NODE_READS: AtomicUsize = AtomicUsize::new(0);

fn expected_for(script: &Value) -> Expected {
    let typed: Vec<String> = script["typed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap().to_string())
        .collect();
    let mut output = script["output"].as_str().unwrap().to_string();
    if !script["non_text_settings"].as_object().unwrap().is_empty() {
        // The file the script starts with holds a setting that is no text.
        // Go's menu then reads none of the file and says the machine has no
        // address; Rust reads the address as the node reads it (number 111
        // in `PARITY.md`, mended). That holds until the file is written
        // again: Go writes it from the texts alone, and from then on both
        // menus show the address just saved.
        let before: Value = serde_json::from_str(text_of(&script["miner_config_before"]).unwrap())
            .expect("the settings file of such a script is JSON");
        let address = before["miner_address"].as_str().expect("an address").trim();
        let until = output.find(SAVED).unwrap_or(output.len());
        let (while_it_stands, after) = output.split_at(until);
        let mut changed = String::new();
        for line in while_it_stands.split_inclusive('\n') {
            if line == NO_ADDRESS {
                changed.push_str(&format!(" This machine's address: {address}\n"));
                READ_AS_THE_NODE_READS.fetch_add(1, Ordering::Relaxed);
            } else {
                changed.push_str(line);
            }
        }
        // And where a new wallet is made, the Go menu asks whether to use
        // its address, as on a machine that has none; the Rust menu asks
        // whether to replace the one the file holds.
        READ_AS_THE_NODE_READS.fetch_add(changed.matches(USE_THIS).count(), Ordering::Relaxed);
        let changed = changed.replace(
            USE_THIS,
            &format!("Replace this machine's mining address ({address}) with the new one? (y/n): "),
        );
        output = format!("{changed}{after}");
    }
    if script["name"] == A_SECOND_KEY_IS_SAVED {
        assert_eq!(output.matches(SAVED_KEY_LAST_LINE).count(), 1);
        output = output.replace(
            SAVED_KEY_LAST_LINE,
            &format!("{SAVED_KEY_LAST_LINE}{TWO_KEYS_NOW}"),
        );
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
    let asked_here: Vec<Value> = played.requests.iter().map(request_value).collect();
    let asked_go = without_second_asks(script["requests"].as_array().unwrap(), &asked_here);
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
    // The file a program holds while it changes the key file stays beside
    // it, empty. The Go program holds nothing and leaves none (number 137
    // in `PARITY.md`).
    if let Some(held_beside) = files.remove("wallet_key.json.lock")
        && !held_beside.is_empty()
    {
        differ(
            "files left",
            format!("the file held beside the key file is not empty: {held_beside:?}"),
        );
    }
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
            // One key in the file, as in Go's; but for the one script that
            // saves a second, whose file must hold the first key untouched
            // and then the key Go's file holds.
            let mut all = cvn_core::recovery::SavedKey::read_all(&raw);
            let before = text_of(&script["wallet_key_before"])
                .and_then(|text| cvn_core::recovery::SavedKey::read(text.as_bytes()));
            let keys_wanted = if name == A_SECOND_KEY_IS_SAVED {
                if before.is_none() || all.first() != before.as_ref() {
                    differ(
                        "wallet_key.json",
                        "the key saved before is not the first of the file, as it was".to_string(),
                    );
                }
                2
            } else {
                1
            };
            if all.len() != keys_wanted {
                differ(
                    "wallet_key.json",
                    format!("the file holds {} keys, not {keys_wanted}", all.len()),
                );
                return (differences, compared);
            }
            let mut saved = all.pop().expect("a key");
            if let Some(first) = all.first() {
                // A key after the first is written without the words of
                // `about`, which the file says once, with its first key.
                assert_eq!(saved.about, "", "{name}");
                saved.about = first.about.clone();
            }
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
    let beside = scripts
        .iter()
        .find(|script| script["name"] == THE_SAME_RENEWAL_IN_GO)
        .expect("the script beside");
    for script in scripts {
        let changed;
        let script = if script["name"] == BY_THE_HEIGHT_SHOWN {
            changed = by_the_height_shown(script, beside);
            &changed
        } else {
            script
        };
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
    // 100 fewer asks are compared than Go made: those it made a second time
    // after a yes, which Rust does not make (and one more in the script
    // that is played as the script beside it).
    assert_eq!(compared, 4566, "how many answers were compared");
    assert_eq!(
        ASKED_A_SECOND_TIME_IN_GO.load(Ordering::Relaxed),
        100,
        "how many asks Go made a second time after a yes (part 4, F-01)"
    );
    // Three scripts start with a settings file that holds a setting that is
    // no text, and each shows its menu once before the file is written. One
    // of them makes a new wallet, and is asked about replacing the address.
    assert_eq!(
        READ_AS_THE_NODE_READS.load(Ordering::Relaxed),
        4,
        "how many lines know of an address where Go's know of none (number 111)"
    );
}
