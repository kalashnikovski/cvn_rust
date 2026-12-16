//! The wiring of the window, and nothing else: that what the screen hands
//! over arrives, argument by argument, where the wallet takes it.
//!
//! The wallet's behaviour is held to the Go program in `window_answers.rs`
//! of the `cvn-wallet` crate, which calls `WindowWallet` directly. What that
//! test cannot see is the way between the screen and the wallet, and in a
//! wallet a swapped amount and fee would cost money. So two things are
//! held here:
//!
//! - The screen's names. `src/calls.js` is read as text, and each of its
//!   fourteen functions is held to one table written below: the command it
//!   calls and the names it hands over, in the Go program's order.
//! - Every call of the Go program's answer file, made through the real
//!   commands as the screen makes them: a window of Tauri's test runtime,
//!   the same `wired` that `main` uses, and a JSON body built from that
//!   same table. What comes back is held to Go's answer as
//!   `window_answers.rs` holds it.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::hash::sha256_hex;
use cvn_core::network::Network;
use cvn_node::Clock;
use cvn_wallet::nodes::{Answer, Web};
use serde_json::{Map, Value};
use tauri::WebviewWindowBuilder;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;

use crate::machine::{Machine, start};
use crate::wired;

// The stand-in nodes and the ways of comparing are those of the replay in
// the `cvn-wallet` crate, used as they stand.
#[allow(dead_code)]
#[path = "../../../crates/cvn-wallet/tests/stand_ins/mod.rs"]
mod stand_ins;
use stand_ins::{
    NOW, StandIns, first_difference, text_of, with_the_files_address, without_library_words,
    without_second_asks, without_the_recipient_shown_back, write_before,
};

/// The fourteen calls. The first seven are the Go program's: its name for
/// each, the command in `main.rs`, and the names of its arguments in the
/// Go program's order, as the page writes them (Rust's `gift_to` is
/// `giftTo` there). The last seven are the Rust program's own, for an
/// address three keys share.
const CALLS: [(&str, &str, &[&str]); 14] = [
    ("GetLocalNodeTelemetry", "get_local_node_telemetry", &[]),
    (
        "FetchWalletBalanceQuery",
        "fetch_wallet_balance_query",
        &["address"],
    ),
    (
        "BroadcastLocalTransactionSubmit",
        "broadcast_local_transaction_submit",
        &["recipient", "amount", "fee", "key"],
    ),
    (
        "SendWithGiftSubmit",
        "send_with_gift_submit",
        &["recipient", "amount", "fee", "giftTo", "gift", "key"],
    ),
    (
        "GiftPreview",
        "gift_preview",
        &["recipient", "amount", "fee", "giftTo", "gift"],
    ),
    (
        "RenewCoinsSubmit",
        "renew_coins_submit",
        &["fee", "key", "mode"],
    ),
    (
        "CombineCoinsSubmit",
        "combine_coins_submit",
        &["fee", "key"],
    ),
    ("SharedAddressesHere", "shared_addresses_here", &[]),
    ("SharedPublicKey", "shared_public_key", &["key"]),
    (
        "SharedAddressMake",
        "shared_address_make",
        &["first", "second", "third"],
    ),
    (
        "SharedTransferBegin",
        "shared_transfer_begin",
        &[
            "keys",
            "recipient",
            "amount",
            "fee",
            "giftTo",
            "gift",
            "key",
        ],
    ),
    (
        "SharedTransferToItself",
        "shared_transfer_to_itself",
        &["keys", "fee", "what", "key"],
    ),
    (
        "SharedTransferPreview",
        "shared_transfer_preview",
        &["transfer"],
    ),
    (
        "SharedTransferSignAndSend",
        "shared_transfer_sign_and_send",
        &["transfer", "key"],
    ),
];

fn entry(method: &str) -> &'static (&'static str, &'static str, &'static [&'static str]) {
    CALLS
        .iter()
        .find(|one| one.0 == method)
        .unwrap_or_else(|| panic!("{method} is not one of the fourteen"))
}

fn read_beside(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

/// What a list of names between two marks holds, split at the commas.
fn names_between(text: &str, open: char, close: char) -> Vec<String> {
    let from = text.find(open).expect("an opening mark") + 1;
    let to = from + text[from..].find(close).expect("a closing mark");
    text[from..to]
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// One function of `calls.js` as written there.
struct Written {
    name: String,
    parameters: Vec<String>,
    command: String,
    handed_over: Vec<String>,
}

/// Reads `export function Name(a, b) { return invoke('command', { a, b }); }`
/// as many times as the file has it.
fn functions_of(text: &str) -> Vec<Written> {
    text.split("export function ")
        .skip(1)
        .map(|piece| {
            let (name, rest) = piece.split_once('(').expect("a parameter list");
            let (parameters, body) = rest.split_once(')').expect("the list ends");
            let (_, after) = body.split_once("invoke('").expect("an invoke");
            let (command, after) = after.split_once('\'').expect("a command name");
            let handed_over = match after.trim_start().strip_prefix(',') {
                Some(keys) => names_between(keys, '{', '}'),
                None => Vec::new(),
            };
            Written {
                name: name.trim().to_string(),
                parameters: names_between(&format!("({parameters})"), '(', ')'),
                command: command.to_string(),
                handed_over,
            }
        })
        .collect()
}

#[test]
fn the_screens_names_are_those_of_the_table() {
    let written = functions_of(&read_beside("../src/calls.js"));
    assert_eq!(written.len(), 14, "how many functions calls.js has");
    for (method, command, names) in CALLS {
        let found: Vec<&Written> = written.iter().filter(|one| one.name == method).collect();
        assert_eq!(found.len(), 1, "{method} in calls.js");
        let one = found[0];
        assert_eq!(one.parameters, names, "{method}: its parameters");
        assert_eq!(one.handed_over, names, "{method}: the names it hands over");
        assert_eq!(one.command, command, "{method}: its command");
    }

    // The screen takes in these fourteen and no others.
    let screen = read_beside("../src/App.svelte");
    let end = screen
        .find("from './calls.js'")
        .expect("an import from calls.js");
    let before = &screen[..end];
    let (_, named) = before.rsplit_once("import {").expect("an import");
    let named = named
        .trim_end()
        .strip_suffix('}')
        .expect("the import's end");
    assert_eq!(
        screen.matches("./calls.js").count(),
        1,
        "calls.js is imported once"
    );
    let mut named: Vec<String> = named
        .split(',')
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    named.sort();
    let mut table: Vec<String> = CALLS.iter().map(|one| one.0.to_string()).collect();
    table.sort();
    assert_eq!(named, table, "what App.svelte imports from calls.js");
}

/// The screen is no longer the Go program's file to the letter (Nikola's
/// word of 10 December 2026, the Go program being frozen): two things the
/// second outside review found in it are mended here (part 4, F-04 and
/// F-09).
///
/// An answer is a success only where it begins with the word. Combining
/// and renewing took any answer that held it, so a refusal that repeated
/// a node's words with "SUCCESS" among them was shown as done. And the
/// key typed is taken out of its field whenever it has been handed to the
/// wallet, however that ended; it used to stay after a refusal.
#[test]
fn the_screen_reads_a_success_by_its_first_word_and_keeps_no_key_it_has_used() {
    let screen = read_beside("../src/App.svelte");
    assert_eq!(
        screen.matches("includes(\"SUCCESS\")").count(),
        0,
        "an answer that only holds the word is taken for a success"
    );
    assert_eq!(
        screen
            .matches("resultMessage.startsWith(\"SUCCESS\")")
            .count(),
        9,
        "sending, combining and renewing each read the first word, and so do the six answers for a shared address"
    );
    // Each of the three hands the key over inside a `try`, and whatever
    // comes of it the key is cleared when the `try` is left. So do the
    // four for a shared address that take a key, which has a field of
    // its own there.
    let cleared: Vec<&str> = screen.split("} finally {").skip(1).collect();
    assert_eq!(
        cleared.len(),
        7,
        "sending, combining and renewing; a public key shown, a transfer begun, one that pays the address itself begun, and one signed"
    );
    let (mut own, mut shared) = (0, 0);
    for after in cleared {
        let after = after.trim_start();
        if after.starts_with("txPrivateKey = \"\";") {
            own += 1;
        } else if after.starts_with("sharedKey = \"\";") {
            shared += 1;
        } else {
            panic!(
                "the key is not cleared first: {}",
                &after[..after.len().min(80)]
            );
        }
    }
    assert_eq!((own, shared), (3, 4));
    assert_eq!(
        screen.matches("String(sharedKey).trim()").count(),
        4,
        "set-up: how often the key of a shared address's holder is handed over"
    );
    assert_eq!(
        screen.matches("String(txPrivateKey).trim()").count(),
        7,
        "set-up: how often the key is handed over"
    );
}

/// The shared-address panel has one field for a holder's key, at its top,
/// and steps 3 and 4 sign with it from far below. Tried against the
/// development network on 17 December 2026, the refusal "Enter the private
/// key you are signing with." left Nikola asking where: it named no field.
/// Each step that signs now says, when the field is empty, that the key
/// goes in the field at the top of the panel, and puts the cursor there;
/// the field says which steps use it, and steps 3 and 4 say whose key.
#[test]
fn the_shared_panel_says_where_its_key_goes() {
    let screen = read_beside("../src/App.svelte");
    assert_eq!(
        screen
            .matches("\"❌ ERROR: Enter the private key you are signing with.\"")
            .count(),
        0,
        "a refusal that does not say where the key goes"
    );
    // One way of asking, used by the three steps that sign.
    let (_, asking) = screen
        .split_once("function askForTheSharedKey() {")
        .expect("one way of asking for the key");
    let asking = &asking[..asking.find("\n\t}").expect("its end")];
    assert!(
        asking.contains("in the field at the top of this panel"),
        "the refusal names the field: {asking}"
    );
    assert!(
        asking.contains("document.getElementById(\"sharedKeyInput\")")
            && asking.contains(".focus()"),
        "the cursor is put in the field: {asking}"
    );
    assert_eq!(
        screen.matches("askForTheSharedKey();").count(),
        3,
        "a transfer begun, one that pays the address itself begun, and one signed"
    );
    // The field says which steps use it.
    let label = screen
        .split("<label for=\"sharedKeyInput\"")
        .nth(1)
        .and_then(|rest| rest.split("</label>").next())
        .expect("the key field's label");
    assert!(
        label.contains("STEPS 1, 3 AND 4"),
        "the field says which steps use it: {label}"
    );
    // Steps 3 and 4 say whose key, and where it goes.
    for step in [
        "3. BEGIN A TRANSFER FROM THE SHARED ADDRESS",
        "4. SIGN A TRANSFER ANOTHER HOLDER BEGAN",
    ] {
        let (_, after) = screen.split_once(step).expect(step);
        let next = &after[..after.find("<button").expect("the step's first button")];
        assert!(
            next.contains("KEY IN THE FIELD AT THE TOP OF THIS PANEL"),
            "{step}: says where the key goes"
        );
    }
}

/// Every file under a folder of the screen (`wallet-window`), as
/// `folder/name` with `/` between, whatever the system writes.
fn files_under(folder: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(folder);
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
    {
        let entry = entry.expect("an entry of the folder");
        let name = format!("{folder}/{}", entry.file_name().to_string_lossy());
        if entry.file_type().expect("what the entry is").is_dir() {
            found.extend(files_under(&name));
        } else {
            found.push(name);
        }
    }
    found
}

/// `cargo build` packs whatever `dist` holds and builds no screen itself, and
/// the tests above read the screen as it is written, not as it was built. So
/// a screen changed and not built again would be carried by the program
/// unseen. `npm run build` notes the sum of every file the screen is built
/// from, and of every file it built, in `built_from.json` (`stamp.mjs`);
/// here the same sums are worked out again. Line ends are made the same
/// first, as there, since git may write them either way.
#[test]
fn the_built_screen_is_built_from_the_screen_as_it_stands() {
    let noted: BTreeMap<String, String> =
        serde_json::from_str(&read_beside("../built_from.json")).expect("built_from.json");
    let mut files: Vec<String> = [
        "index.html",
        "package.json",
        "package-lock.json",
        "vite.config.js",
    ]
    .map(str::to_string)
    .into();
    files.extend(files_under("src"));
    let built = files_under("dist");
    assert!(
        built.contains(&"dist/index.html".to_string())
            && built.iter().any(|file| file.ends_with(".js")),
        "the built screen is not whole: {built:?}"
    );
    files.extend(built);
    let mut as_it_stands = BTreeMap::new();
    for file in files {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(&file);
        let raw = std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        let mut same_ends = Vec::with_capacity(raw.len());
        for (at, byte) in raw.iter().enumerate() {
            if *byte == b'\r' && raw.get(at + 1) == Some(&b'\n') {
                continue;
            }
            same_ends.push(*byte);
        }
        as_it_stands.insert(file, sha256_hex(&same_ends));
    }
    assert_eq!(
        noted, as_it_stands,
        "the screen is not the one that was built: build it again in wallet-window with `npm run build`"
    );
}

/// The built screen itself, the file the program carries: each of the fourteen
/// commands is called in it once, with the table's names in the table's
/// order, each given the argument that stands in its place.
#[test]
fn the_built_screen_hands_over_the_names_of_the_table() {
    let scripts: Vec<String> = files_under("dist/assets")
        .into_iter()
        .filter(|file| file.ends_with(".js"))
        .collect();
    assert_eq!(scripts.len(), 1, "the built screen is one script");
    let built = read_beside(&format!("../{}", scripts[0]));
    for (method, command, names) in CALLS {
        let mark = format!("`{command}`");
        assert_eq!(
            built.matches(&mark).count(),
            1,
            "{command} in the built screen"
        );
        let at = built.find(&mark).expect("the command");
        let function = built[..at].rfind("function ").expect("a function");
        let parameters = names_between(&built[function..at], '(', ')');
        let handed_over: Vec<(String, String)> = match built[at + mark.len()..].strip_prefix(",{") {
            Some(rest) => rest[..rest.find('}').expect("the names end")]
                .split(',')
                .map(|pair| {
                    let (name, given) = pair.split_once(':').expect("a name and what it is given");
                    (name.to_string(), given.to_string())
                })
                .collect(),
            None => Vec::new(),
        };
        let handed_names: Vec<&str> = handed_over.iter().map(|pair| pair.0.as_str()).collect();
        let given: Vec<&str> = handed_over.iter().map(|pair| pair.1.as_str()).collect();
        assert_eq!(handed_names, names, "{method}: the names it hands over");
        assert_eq!(
            given, parameters,
            "{method}: each name is given the argument in its place"
        );
    }
}

/// What keeps a page that is not the wallet's own screen away from a key.
/// The program shows the screen built into it and no other: there is no
/// address to fetch a screen from, and with `custom-protocol` every build
/// carries its screen. That screen may load nothing from outside and ask
/// nothing but the program. No capability is given, so no page from
/// elsewhere may call the fourteen commands and the screen may call none of
/// Tauri's own. A change to any of these is a change to a wallet's safety,
/// and is to be made here in the same breath.
#[test]
fn the_window_shows_its_own_screen_and_lets_nothing_else_reach_the_wallet() {
    let settings: Value = serde_json::from_str(&read_beside("tauri.conf.json")).expect("JSON");
    assert_eq!(settings["build"]["frontendDist"], "../dist");
    assert!(settings["build"].get("devUrl").is_none(), "a devUrl");
    assert_eq!(settings["app"]["withGlobalTauri"], false);
    let windows = settings["app"]["windows"].as_array().expect("windows");
    assert_eq!(windows.len(), 1, "one window");
    assert!(
        windows[0].get("url").is_none(),
        "the window shows another page"
    );
    let security = &settings["app"]["security"];
    assert_eq!(
        security["csp"],
        serde_json::json!({
            "default-src": "'self'",
            "script-src": "'self'",
            "style-src": "'self' 'unsafe-inline'",
            "img-src": "'self' data:",
            "connect-src": "ipc: http://ipc.localhost"
        })
    );
    assert_eq!(
        security["dangerousDisableAssetCspModification"],
        serde_json::json!(["style-src"])
    );
    assert!(security.get("capabilities").is_none(), "a capability");
    assert!(
        security.get("dangerousRemoteDomainIpcAccess").is_none()
            && security.get("assetProtocol").is_none(),
        "{security}"
    );
    assert!(settings.get("plugins").is_none(), "a plugin's settings");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(
        !manifest.join("capabilities").exists() && !manifest.join("permissions").exists(),
        "a folder of capabilities or permissions"
    );
    let cargo = read_beside("Cargo.toml");
    assert!(
        cargo.contains("tauri = { version = \"2\", features = [\"custom-protocol\"] }"),
        "the program must carry its own screen in every build"
    );
    assert!(
        !cargo.contains("devtools"),
        "a release build must not open the web view's tools"
    );
}

/// How an answer of the Go program begins when a renewal could not go
/// through. Such an answer names the day a renewal was sent, told in the
/// time of the machine in both programs.
const NOT_THROUGH: &str = "NOT THROUGH: ";
const SENT_ON: &str = " days ago, on ";

/// The clock of the answer file: always its "now".
struct FixedClock;

impl Clock for FixedClock {
    fn unix(&self) -> i64 {
        NOW
    }

    fn unix_nanos(&self) -> i64 {
        NOW * 1_000_000_000
    }

    fn instant(&self) -> Instant {
        Instant::now()
    }
}

/// The stand-in nodes, behind the addresses the machine really asks at.
/// The stand-ins answer at `http://local` and `http://fallback`; the
/// machine asks at the devnet's own `http://localhost:PORT`. The ports are
/// those of the `Chosen` the machine was started with, not written here.
struct Mapped {
    inner: StandIns<'static>,
    local: String,
    fallback: String,
    status: String,
}

impl Mapped {
    fn standing(&self, url: &str) -> String {
        if url == self.status {
            return "http://local/status".to_string();
        }
        if let Some(path) = url.strip_prefix(&self.local) {
            return format!("http://local{path}");
        }
        if let Some(path) = url.strip_prefix(&self.fallback) {
            return format!("http://fallback{path}");
        }
        panic!("the machine asked {url}, which is none of the three addresses it should ask at");
    }
}

impl Web for Mapped {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        self.inner.get(&self.standing(url), within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        self.inner
            .post_json(&self.standing(url), body, within, at_most)
    }
}

/// Shares one stand-in with the machine, which holds its web as it likes.
struct Shared(Arc<Mapped>);

impl Web for Shared {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        self.0.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        self.0.post_json(url, body, within, at_most)
    }
}

/// A number written as Go's `strconv.FormatFloat(value, 'g', -1, 64)` writes
/// it (as in `window_answers.rs`): the shortest digits that give it back,
/// with an exponent when it is below -4 or at least 6.
fn go_shortest(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "+Inf" } else { "-Inf" }.to_string();
    }
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if !(-4..6).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        return format!(
            "{sign}{first}{point}{rest}e{exponent_sign}{:02}",
            exponent.abs()
        );
    }
    let plain = if exponent < 0 {
        format!(
            "0.{}{digits}",
            "0".repeat(usize::try_from(-exponent - 1).unwrap())
        )
    } else {
        let whole = usize::try_from(exponent).unwrap() + 1;
        if digits.len() <= whole {
            format!("{digits}{}", "0".repeat(whole - digits.len()))
        } else {
            format!("{}.{}", &digits[..whole], &digits[whole..])
        }
    };
    format!("{sign}{plain}")
}

const COULD_NOT_SIGN: &str = "failed to compute asymmetric ecdsa mathematical signatures: ";
const SENDING_FROM: &str = " (sending from ";
const NOT_SET_ASIDE: &str = "could not be set aside as wallet_renewals.json.unreadable: ";
const NOT_AFFECTED: &str = ". The renewal is not affected";

/// An answer without the words of a library or of the system: cut out from
/// after `after` to where `until` begins, or to the end.
fn without_words_between(text: &str, after: &str, until: &str) -> String {
    let Some(at) = text.find(after) else {
        return text.to_string();
    };
    let (kept, rest) = text.split_at(at + after.len());
    let tail = rest.find(until).map_or("", |from| &rest[from..]);
    format!("{kept}{tail}")
}

/// The answer as `window_answers.rs` holds it: the folder is FOLDER, and
/// the words of a signing library, of the system and of a web library are
/// cut out.
fn as_compared(answer: &str, folder: Option<&str>) -> String {
    let text = folder.map_or_else(
        || answer.to_string(),
        |folder| answer.replace(folder, "FOLDER"),
    );
    let text = without_words_between(&text, COULD_NOT_SIGN, SENDING_FROM);
    let text = without_words_between(&text, NOT_SET_ASIDE, NOT_AFFECTED);
    without_library_words(&text)
}

fn strings_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .map(|item| item.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// What one script found: the differences, the number of calls made, the
/// number of answers that tell a day by a time other than UTC, and the number that tell
/// an address where Go's tells none (number 111), and the number in which
/// Go shows back a recipient that is no address (number 129).
fn play(script: &'static Value) -> (Vec<String>, usize, usize, usize, usize, usize) {
    let name = script["name"].as_str().unwrap();
    let mut differences = Vec::new();
    let mut told_by_the_machines_time = 0;
    let mut read_as_the_node = 0;
    let mut not_shown_back = 0;
    let mut differ =
        |what: String, why: String| differences.push(format!("[{name}] {what}: {why}"));

    let folder = tempfile::tempdir().unwrap();
    write_before(folder.path(), script);
    let network: &'static Network = Box::leak(Box::new(Network::named("devnet").unwrap()));
    let mut args = vec!["cvn".to_string()];
    args.extend(strings_of(&script["args"]));

    // The machine as the program makes it on the devnet; its addresses are
    // mapped onto the script's two stand-in nodes.
    let nowhere = tempfile::tempdir().unwrap();
    let (_, chosen) = start(
        &[
            "cvn".to_string(),
            "--network".to_string(),
            "devnet".to_string(),
        ],
        &|_: &str| String::new(),
        nowhere.path(),
    );
    let chosen = chosen.expect("the devnet");
    let nodes = Arc::new(Mapped {
        inner: StandIns {
            local: &script["local"],
            fallback: &script["fallback"],
            log: Mutex::new(Vec::new()),
            hits: Mutex::new(HashMap::new()),
            network,
        },
        local: format!("http://localhost:{}", chosen.net.sync_port),
        fallback: format!("http://localhost:{}", chosen.places.sync_fallback_port),
        status: format!("http://localhost:{}/status", chosen.places.status_port),
    });
    // The machine's time in the script: the Go window told its days by it.
    let east_of_utc = script["east_of_utc"].as_i64().unwrap_or(0);
    let machine = Arc::new(Machine {
        args,
        chosen,
        folder: folder.path().to_path_buf(),
        web: Arc::new(Shared(Arc::clone(&nodes))),
        clock: Arc::new(FixedClock),
        east_of_utc: Arc::new(move || east_of_utc),
        asked_again: Default::default(),
        newest_block_asked: Default::default(),
        balance_asked: Default::default(),
    });
    let app = wired(mock_builder(), machine)
        .build(mock_context(noop_assets()))
        .expect("the app");
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("the window");

    let calls = script["calls"].as_array().unwrap();
    let mut asked_after = Vec::new();
    for (number, call) in calls.iter().enumerate() {
        let method = call["method"].as_str().unwrap();
        let (_, command, names) = entry(method);
        let given = strings_of(&call["args"]);
        assert_eq!(
            given.len(),
            names.len(),
            "[{name}] call {number}: {method} has the wrong number of arguments"
        );
        let body: Map<String, Value> = names
            .iter()
            .zip(&given)
            .map(|(key, text)| (key.to_string(), Value::String(text.clone())))
            .collect();
        let response = get_ipc_response(
            &window,
            InvokeRequest {
                cmd: command.to_string(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "http://tauri.localhost".parse().unwrap(),
                body: InvokeBody::Json(Value::Object(body)),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        );
        let response = match response {
            Ok(response) => response,
            Err(fault) => {
                differ(
                    format!("call {number} ({method})"),
                    format!("the command failed: {fault}"),
                );
                continue;
            }
        };
        let (answer, bits) = if method == "FetchWalletBalanceQuery" {
            let value: f64 = response.deserialize().expect("a number");
            (
                go_shortest(value),
                Some(format!("{:016x}", value.to_bits())),
            )
        } else {
            (response.deserialize::<String>().expect("a text"), None)
        };

        let (go_answer, as_the_node_reads) =
            with_the_files_address(script, call["answer"].as_str().unwrap());
        if as_the_node_reads {
            read_as_the_node += 1;
        }
        // A recipient that is no address is not shown back (number 129).
        let (go_answer, shown_back) = without_the_recipient_shown_back(&go_answer);
        if shown_back {
            not_shown_back += 1;
        }
        let go_answer = go_answer.as_str();
        let folder_text = folder.path().display().to_string();
        let want = as_compared(go_answer, None);
        let found = as_compared(&answer, Some(&folder_text));
        if east_of_utc != 0 && go_answer.starts_with(NOT_THROUGH) {
            // A day told by a machine whose time is not UTC: the window
            // tells it by the machine's time, as the Go window does, and
            // the whole sentence is compared. Counted, so that it is
            // known the answers hold such days.
            told_by_the_machines_time += 1;
            assert!(
                want.contains(SENT_ON),
                "[{name}] call {number}: no day in {go_answer:?}"
            );
        }
        if want != found {
            differ(
                format!("call {number} ({method}) answer"),
                first_difference(&want, &found),
            );
        }
        if method == "FetchWalletBalanceQuery" {
            let want = call["balance_bits"].as_str().unwrap_or_default();
            if bits.as_deref() != Some(want) {
                differ(
                    format!("call {number} ({method}) balance bits"),
                    format!("Go {want}, Rust {bits:?}"),
                );
            }
        }
        asked_after.push((number, method, nodes.inner.log.lock().unwrap().len()));
    }

    // How many requests the nodes had been sent after each call: Go's
    // count, less the coins it asked for a second time up to there when
    // the owner said yes to sending a renewal again (the second outside
    // review, part 4, F-01; mended here alone). As in `window_answers.rs`.
    let asked_here: Vec<Value> = nodes
        .inner
        .log
        .lock()
        .unwrap()
        .iter()
        .map(stand_ins::request_value)
        .collect();
    let (_, left_out) = without_second_asks(script, &asked_here);
    let second_asks = left_out.len();
    for (number, method, asked_so_far) in asked_after {
        let want = usize::try_from(calls[number]["requests_after"].as_u64().unwrap()).unwrap();
        let want = want - left_out.iter().filter(|&&at| at < want).count();
        if want != asked_so_far {
            differ(
                format!("call {number} ({method}) requests so far"),
                format!("Go {want}, Rust {asked_so_far}"),
            );
        }
    }

    // What was left in the folder: the files, and the two the wallet writes.
    let mut files = stand_ins::file_texts(folder.path());
    let names_here: Vec<&String> = files.keys().collect();
    let names_go: Vec<&str> = script["files_after"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file.as_str().unwrap())
        .collect();
    if names_here != names_go {
        differ(
            "files left".to_string(),
            format!("Go {names_go:?}, Rust {names_here:?}"),
        );
    }
    let config = files
        .remove("miner_config.json")
        .map(|raw| String::from_utf8_lossy(&raw).into_owned());
    if text_of(&script["miner_config_after"]).map(str::to_string) != config {
        differ(
            "miner_config.json".to_string(),
            format!("Go {:?}, Rust {config:?}", script["miner_config_after"]),
        );
    }
    let renewals = files
        .remove("wallet_renewals.json")
        .map(|raw| stand_ins::renewals_as_ages(&String::from_utf8_lossy(&raw)));
    if text_of(&script["renewals_after"]).map(str::to_string) != renewals {
        differ(
            "wallet_renewals.json".to_string(),
            format!("Go {:?}, Rust {renewals:?}", script["renewals_after"]),
        );
    }
    (
        differences,
        calls.len(),
        told_by_the_machines_time,
        read_as_the_node,
        not_shown_back,
        second_asks,
    )
}

/// In how many answers of scripts with another time zone than UTC a day
/// is told: the ones that begin "NOT THROUGH: ". It is fixed so that it is
/// known the day by the machine's time is compared, and how often.
const TOLD_BY_THE_MACHINES_TIME: usize = 2;

#[test]
fn every_call_of_the_go_answer_file_goes_through_the_real_commands() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/wallet_window.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    // The script's text is kept for the whole run: the stand-in nodes
    // borrow it, and the machine they are handed to is held for as long.
    let whole: &'static Value = Box::leak(Box::new(
        serde_json::from_str::<Value>(&text)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    ));
    assert_eq!(
        whole["network"], "devnet",
        "the file is for another network"
    );
    let answers = &whole["answers"];
    assert_eq!(answers["now"].as_i64(), Some(NOW));
    let scripts = answers["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 232, "how many scripts the file holds");

    let mut differences = Vec::new();
    let (mut calls, mut told_by_the_machines_time, mut read_as_the_node) = (0, 0, 0);
    let (mut not_shown_back, mut second_asks) = (0, 0);
    for script in scripts {
        let (found, made, over, as_the_node, not_shown, second) = play(script);
        not_shown_back += not_shown;
        second_asks += second;
        differences.extend(found);
        calls += made;
        told_by_the_machines_time += over;
        read_as_the_node += as_the_node;
    }
    println!(
        "window wiring: {} scripts, {calls} calls made through the commands, {told_by_the_machines_time} with a day told by another time than UTC, {} differ",
        scripts.len(),
        differences.len()
    );
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
    assert_eq!(calls, 426, "how many calls the file holds");
    // One answer tells the address of a settings file that holds a setting
    // that is no text, where Go's tells none (number 111, mended).
    assert_eq!(read_as_the_node, 1, "number 111");
    // Nine answers of Go's show back a recipient that is no address, and
    // the window's do not (number 129, mended).
    assert_eq!(not_shown_back, 9, "number 129");
    // Go asks for the coins a second time in three calls (part 4, F-01).
    assert_eq!(second_asks, 3, "part 4, F-01");
    assert_eq!(
        told_by_the_machines_time, TOLD_BY_THE_MACHINES_TIME,
        "in how many answers a day is told by another time than UTC"
    );
}

/// A node that does not answer until it is let: every asking waits at the
/// gate, and how many came is counted.
struct HeldBack {
    asked: Mutex<usize>,
    gate: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Web for HeldBack {
    fn get(&self, _url: &str, _within: Duration, _at_most: u64) -> Option<Answer> {
        *self.asked.lock().unwrap() += 1;
        let _ = self.gate.lock().unwrap().recv();
        None
    }

    fn post_json(
        &self,
        _url: &str,
        _body: &[u8],
        _within: Duration,
        _at_most: u64,
    ) -> Result<Answer, String> {
        Err("no node".to_string())
    }
}

/// The screen asks for the newest block every second and a half, whether
/// or not the last asking was answered, and with no node to be reached an
/// asking takes many seconds. Before the mend every asking was begun, so
/// they piled up for as long as the machine was offline (the second outside
/// review, part 4, F-09). An asking that comes while the last one is still
/// going is now answered at once that it is, and asks no node.
#[test]
fn an_asking_that_comes_while_the_last_is_still_going_asks_no_node() {
    let nowhere = tempfile::tempdir().unwrap();
    let (_, chosen) = start(
        &[
            "cvn".to_string(),
            "--network".to_string(),
            "devnet".to_string(),
        ],
        &|_: &str| String::new(),
        nowhere.path(),
    );
    let (let_go, gate) = std::sync::mpsc::channel();
    let node = Arc::new(HeldBack {
        asked: Mutex::new(0),
        gate: Mutex::new(gate),
    });
    struct Through(Arc<HeldBack>);
    impl Web for Through {
        fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
            self.0.get(url, within, at_most)
        }
        fn post_json(
            &self,
            url: &str,
            body: &[u8],
            within: Duration,
            at_most: u64,
        ) -> Result<Answer, String> {
            self.0.post_json(url, body, within, at_most)
        }
    }
    let machine = Arc::new(Machine {
        args: vec!["cvn".to_string()],
        chosen: chosen.expect("the devnet"),
        folder: nowhere.path().to_path_buf(),
        web: Arc::new(Through(Arc::clone(&node))),
        clock: Arc::new(FixedClock),
        east_of_utc: Arc::new(|| 0),
        asked_again: Default::default(),
        newest_block_asked: Default::default(),
        balance_asked: Default::default(),
    });

    // The first asking goes out and waits on the node.
    let first = {
        let machine = Arc::clone(&machine);
        std::thread::spawn(move || {
            machine.ask_if_none_is_going(&machine.newest_block_asked, |wallet| wallet.telemetry())
        })
    };
    let waited_from = Instant::now();
    while *node.asked.lock().unwrap() == 0 {
        assert!(
            waited_from.elapsed() < Duration::from_secs(20),
            "the first asking never reached the node"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // Five more come, as the screen sends them. None waits, none asks.
    for _ in 0..5 {
        assert_eq!(
            machine.ask_if_none_is_going(&machine.newest_block_asked, |wallet| wallet.telemetry()),
            None
        );
    }
    assert_eq!(*node.asked.lock().unwrap(), 1, "an asking was begun");
    // An asking for a balance is another matter and is not held up by it.
    let balance = {
        let machine = Arc::clone(&machine);
        std::thread::spawn(move || {
            machine.ask_if_none_is_going(&machine.balance_asked, |wallet| wallet.balance("CVN_x"))
        })
    };
    // The node is let answer everything from here on.
    drop(let_go);
    assert!(first.join().unwrap().is_some(), "the first asking");
    assert!(balance.join().unwrap().is_some(), "the balance");
    // And the next asking goes out again.
    let asked_before = *node.asked.lock().unwrap();
    assert!(
        machine
            .ask_if_none_is_going(&machine.newest_block_asked, |wallet| wallet.telemetry())
            .is_some()
    );
    assert!(*node.asked.lock().unwrap() > asked_before);
}

/// A node that lists one coin of 50 CVN for any address and takes any
/// transfer, noting what it was sent.
struct OneCoin {
    posted: Mutex<Vec<String>>,
}

impl Web for OneCoin {
    fn get(&self, url: &str, _within: Duration, _at_most: u64) -> Option<Answer> {
        url.contains("/utxos").then(|| Answer {
            status: 200,
            body: b"[{\"tx_id\":\"SHARED_COIN\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]".to_vec(),
            whole: true,
        })
    }

    fn post_json(
        &self,
        _url: &str,
        body: &[u8],
        _within: Duration,
        _at_most: u64,
    ) -> Result<Answer, String> {
        self.posted
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(body).into_owned());
        Ok(Answer {
            status: 200,
            body: b"{}".to_vec(),
            whole: true,
        })
    }
}

/// The seven calls for a shared address are the Rust program's own, so no
/// answer of the Go program holds them. Here each goes through the real
/// command, with the names of the table, on a network that is given
/// shared addresses: three holders, from their keys to a transfer sent.
/// The amount is 10 and the fee 1, so that the two swapped on the way
/// would show in what the second holder is told it pays.
#[test]
fn the_seven_calls_for_a_shared_address_go_through_the_real_commands() {
    use cvn_core::signature::public_key_of;

    const KEYS: [&str; 3] = [
        "641c8893f0a2b60c625765cb0cfe0e63e2a2cfba7e8d50ccc7b7fcea5dcc3c30",
        "0000000000000000000000000000000000000000000000000000000000000002",
        "0000000000000000000000000000000000000000000000000000000000000003",
    ];
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";
    let folder = tempfile::tempdir().unwrap();
    let (_, chosen) = start(
        &[
            "cvn".to_string(),
            "--network".to_string(),
            "devnet".to_string(),
        ],
        &|_: &str| String::new(),
        folder.path(),
    );
    let mut chosen = chosen.expect("the devnet");
    let node = Arc::new(OneCoin {
        posted: Mutex::new(Vec::new()),
    });
    struct Through(Arc<OneCoin>);
    impl Web for Through {
        fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
            self.0.get(url, within, at_most)
        }
        fn post_json(
            &self,
            url: &str,
            body: &[u8],
            within: Duration,
            at_most: u64,
        ) -> Result<Answer, String> {
            self.0.post_json(url, body, within, at_most)
        }
    }
    let machine_on = |chosen: &cvn_node::start::places::Chosen| {
        Arc::new(Machine {
            args: vec!["cvn".to_string()],
            chosen: chosen.clone(),
            folder: folder.path().to_path_buf(),
            web: Arc::new(Through(Arc::clone(&node))),
            clock: Arc::new(FixedClock),
            east_of_utc: Arc::new(|| 0),
            asked_again: Default::default(),
            newest_block_asked: Default::default(),
            balance_asked: Default::default(),
        })
    };
    let call_on = |machine: Arc<Machine>, method: &str, given: &[&str]| -> Value {
        let app = wired(mock_builder(), machine)
            .build(mock_context(noop_assets()))
            .expect("the app");
        let window = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the window");
        let (_, command, names) = entry(method);
        assert_eq!(given.len(), names.len(), "{method}");
        let body: Map<String, Value> = names
            .iter()
            .zip(given)
            .map(|(key, text)| (key.to_string(), Value::String(text.to_string())))
            .collect();
        get_ipc_response(
            &window,
            InvokeRequest {
                cmd: command.to_string(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "http://tauri.localhost".parse().unwrap(),
                body: InvokeBody::Json(Value::Object(body)),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .unwrap_or_else(|fault| panic!("{method}: the command failed: {fault}"))
        .deserialize::<Value>()
        .expect("an answer")
    };

    // A network without shared addresses, as the Go program has the
    // development network: the window is told so.
    chosen.network.shared_addresses_from = None;
    assert_eq!(
        call_on(machine_on(&chosen), "SharedAddressesHere", &[]),
        Value::Bool(false)
    );

    chosen.network.shared_addresses_from = Some(1);
    let call = |method: &str, given: &[&str]| call_on(machine_on(&chosen), method, given);
    let text = |answer: Value| answer.as_str().expect("a text").to_string();
    assert_eq!(call("SharedAddressesHere", &[]), Value::Bool(true));

    let public: Vec<String> = KEYS.iter().map(|key| public_key_of(key).unwrap()).collect();
    for (key, public) in KEYS.iter().zip(&public) {
        assert_eq!(
            text(call("SharedPublicKey", &[key])),
            format!("SUCCESS: {public}")
        );
    }
    let made = text(call(
        "SharedAddressMake",
        &[&public[2], &public[0], &public[1]],
    ));
    let (address, keys_line) = made
        .strip_prefix("SUCCESS: ")
        .and_then(|rest| rest.split_once('\n'))
        .unwrap_or_else(|| panic!("{made}"));
    let mut sorted = public.clone();
    sorted.sort();
    assert_eq!(keys_line, sorted.join("|"));

    let begun = text(call(
        "SharedTransferBegin",
        &[keys_line, recipient, "10", "1", "", "", KEYS[0]],
    ));
    let (said, transfer) = begun.split_once('\n').unwrap_or_else(|| panic!("{begun}"));
    assert!(said.starts_with("SUCCESS: Signed by one key."), "{said}");
    assert!(node.posted.lock().unwrap().is_empty());

    let shown = text(call("SharedTransferPreview", &[transfer]));
    let want = format!(
        "SUCCESS: From:   {address} (shared)\nTo:     {recipient}\nAmount: 10 CVN\nChange: 39 CVN back to the shared address\nFee:    1 CVN\nIn all: 50 CVN, from 1 coin(s) of the shared address\nTransfer ID: "
    );
    assert!(shown.starts_with(&want), "{shown}");

    // The key and the transfer the wrong way round are neither.
    let swapped = text(call("SharedTransferSignAndSend", &[KEYS[2], transfer]));
    assert_eq!(swapped, "REJECTED: that does not hold a transfer.");
    assert!(node.posted.lock().unwrap().is_empty());

    let sent = text(call("SharedTransferSignAndSend", &[transfer, KEYS[2]]));
    assert!(sent.starts_with("SUCCESS: Transfer TX_"), "{sent}");
    let posted = node.posted.lock().unwrap();
    assert_eq!(posted.len(), 1);
    // What reached the node is a transfer two keys signed, and holds none
    // of the private keys.
    let handed_in: Value = serde_json::from_str(&posted[0]).expect("JSON");
    assert_eq!(handed_in["version"], 2);
    assert_eq!(handed_in["witness"], address);
    let places: Vec<&str> = handed_in["signature"]
        .as_str()
        .unwrap()
        .split(',')
        .collect();
    assert_eq!(places.len(), 3);
    assert_eq!(places.iter().filter(|place| !place.is_empty()).count(), 2);
    for key in KEYS {
        assert!(!posted[0].contains(key));
    }
    drop(posted);

    // Renewing every coin pays the address its one coin back, less the
    // fee, and is only begun: nothing more reaches the node. The fee and
    // what is asked for swapped on the way would be refused.
    let renewal = text(call(
        "SharedTransferToItself",
        &[keys_line, "1", "all", KEYS[1]],
    ));
    let (said, transfer) = (renewal.split_once('\n')).unwrap_or_else(|| panic!("{renewal}"));
    assert!(
        said.starts_with("SUCCESS: Signed by one key. Nothing has been sent. It spends 1 coin(s) of the shared address and pays 49 CVN back to it as one new coin, with a fee of 1 CVN. The coins are renewed only once"),
        "{said}"
    );
    let shown = text(call("SharedTransferPreview", &[transfer]));
    let want = format!(
        "SUCCESS: From:   {address} (shared)\nPays nobody: 49 CVN comes back to the shared address as one new coin\nFee:    1 CVN\nIn all: 50 CVN, from 1 coin(s) of the shared address\nTransfer ID: "
    );
    assert!(shown.starts_with(&want), "{shown}");
    assert_eq!(
        text(call(
            "SharedTransferToItself",
            &[keys_line, "all", "1", KEYS[1]]
        )),
        "REJECTED: The fee must be zero or a positive number, with at most 8 decimal places."
    );
    // A transfer that gives a tenth of the amount to another address
    // too: the second holder is shown it as a payment.
    let gift_to = "CVN_f2a9798145702ab434964ed33c42b5568679a7378702e642";
    let given = text(call(
        "SharedTransferBegin",
        &[keys_line, recipient, "10", "1", gift_to, "10%", KEYS[0]],
    ));
    let (said, transfer) = given.split_once('\n').unwrap_or_else(|| panic!("{given}"));
    assert!(said.starts_with("SUCCESS: Signed by one key."), "{said}");
    let shown = text(call("SharedTransferPreview", &[transfer]));
    let want = format!(
        "SUCCESS: From:   {address} (shared)\nTo:     {recipient}\nAmount: 10 CVN\nTo:     {gift_to}\nAmount: 1 CVN\nChange: 38 CVN back to the shared address\nFee:    1 CVN\nIn all: 50 CVN, from 1 coin(s) of the shared address\nTransfer ID: "
    );
    assert!(shown.starts_with(&want), "{shown}");
    // A gift with no address to give to is refused, and nothing is signed.
    let half = text(call(
        "SharedTransferBegin",
        &[keys_line, recipient, "10", "1", "", "10%", KEYS[0]],
    ));
    assert!(half.starts_with("REJECTED: "), "{half}");
    assert!(half.ends_with("Nothing was signed."), "{half}");
    // No renewal of this address was sent from here, so none is begun
    // again.
    let again = text(call(
        "SharedTransferToItself",
        &[keys_line, "", "again", KEYS[1]],
    ));
    assert_eq!(
        again,
        "REJECTED: no renewal of this wallet is waiting to be sent again"
    );
    // One coin is nothing to combine.
    let combine = text(call(
        "SharedTransferToItself",
        &[keys_line, "0", "combine", KEYS[1]],
    ));
    assert!(combine.starts_with("REJECTED: "), "{combine}");
    assert!(combine.contains("nothing to combine"), "{combine}");
    assert_eq!(node.posted.lock().unwrap().len(), 1);
}
