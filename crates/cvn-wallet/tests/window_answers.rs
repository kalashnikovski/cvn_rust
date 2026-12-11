//! The wallet window's seven calls, put to the answers the Go program wrote
//! (`vectors\wallet_window.json`, made by `answer_key_wallet_window_test.go`).
//!
//! Every script of the file is played through `WindowWallet`: the files it
//! starts with are put in a new folder, two stand-in nodes answer as the
//! script says, and the script's calls are made in order on one wallet in
//! that one folder (a later call sees what an earlier one left). After each
//! call what it answered and how many requests the nodes had been sent in
//! all are held against Go's. After the last call what was asked of the
//! nodes (in order, with the transfer handed in), and what was left in the
//! folder, are held against Go's too.
//!
//! The stand-in nodes, the files put in the folder beforehand and the ways
//! of comparing are those of the menu replay (`menu_answers.rs`); they live
//! in `stand_ins/mod.rs`. With "now" fixed at the file's 1,800,000,000, the
//! identifiers of the transfers and the dates in the sentences are those the
//! Go tool wrote, so they are compared as they are.
//!
//! The differences that are known and on purpose are expected, and exactly
//! these and nothing wider:
//!
//! - What a web library says after "could not reach the node: ": only the
//!   sentence up to those words is compared, on both sides (the Go tool
//!   writes the port of its stand-in as PORT there). It is applied to the
//!   answers of the calls only, the same cut as in the menu replay.
//! - What a signing library says of a key it cannot sign with, after
//!   "failed to compute asymmetric ecdsa mathematical signatures: ": Go's
//!   library says "input overflows the modulus", Rust says the key is no
//!   usable key for the curve. The sentence up to those words is compared,
//!   and what follows the library's words (the address sent from) too. One
//!   call gives such a key, in "send: short and long hex keys".
//! - What the system says when a file cannot be moved, in the sentence that
//!   says the note of a renewal could not be written, after "could not be
//!   set aside as wallet_renewals.json.unreadable: " and before ". The
//!   renewal is not affected". One call meets it, in "renew: the note
//!   cannot be written, the record is a folder".
//!
//! - The address of a settings file that holds a setting that is no text:
//!   Go reads none of such a file and tells no address, Rust reads the
//!   address as the node reads it (number 111 in `PARITY.md`, mended). One
//!   call meets it, in "telemetry: the file holds a setting that is not a
//!   text", and there the file's address is the one expected.
//! - A yes to sending a renewal again is a yes to what was asked. The Go
//!   window asks the node for the coins again when the yes comes, and
//!   sends by the second answer (the second outside review, part 4, F-01;
//!   mended here alone). Rust sends by the coins it asked about. So where
//!   a call that says "again" follows the question, Go's second ask for
//!   the coins is left out before the two are compared, and counted:
//!   three calls, in three scripts.
//!
//! - What was typed as the recipient is not shown back when it is no
//!   address. The Go window writes it out in quotes at the head of the
//!   refusal, so a private key pasted into that box is put on the screen
//!   (the second outside review, part 4, F-05; mended here alone, number
//!   129 in `PARITY.md`). Rust says "what was typed as the recipient" in
//!   its place, and the rest of the sentence is Go's. So Go's quoted text
//!   is changed for those words before the two are compared, and counted:
//!   nine calls, in two scripts.
//!
//! The folder of a script has another name every time. Where an answer
//! names it, the Go tool wrote FOLDER, and so does this replay.
//!
//! No script gives a point alone (".") as a fee or a gift (the Go tool says
//! so), so that difference is not expected here and none is made room for.
//! Nothing here touches a real node, a real key or a real folder.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

use cvn_core::network::Network;
use cvn_core::recovery::PasswordLock;
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::Nodes;
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::window::{AskedAgainKept, WindowWallet};
use serde_json::Value;

mod stand_ins;
use stand_ins::{
    IS_NO_ADDRESS, NOT_SHOWN_BACK, NOW, StandIns, file_texts, first_difference, renewals_as_ages,
    request_value, text_of, with_the_files_address, without_library_words, without_second_asks,
    without_the_recipient_shown_back, write_before,
};

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/wallet_window.json");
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

const COULD_NOT_SIGN: &str = "failed to compute asymmetric ecdsa mathematical signatures: ";
const SENDING_FROM: &str = " (sending from ";

const NOT_SET_ASIDE: &str = "could not be set aside as wallet_renewals.json.unreadable: ";
const NOT_AFFECTED: &str = ". The renewal is not affected";

/// An answer without the words of a library or of the system: they are cut
/// out from after `after` to where `until` begins, or to the end. Gives
/// whether anything was cut.
fn without_words_between(text: &str, after: &str, until: &str) -> (String, bool) {
    let Some(at) = text.find(after) else {
        return (text.to_string(), false);
    };
    let (kept, rest) = text.split_at(at + after.len());
    let tail = rest.find(until).map_or("", |from| &rest[from..]);
    (format!("{kept}{tail}"), true)
}

/// A number written as Go's `strconv.FormatFloat(value, 'g', -1, 64)` writes
/// it: the shortest digits that give it back, in the form with an exponent
/// when the exponent is below -4 or at least 6 (the `%e` form of Go has at
/// least two digits of exponent).
fn go_shortest(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "+Inf" } else { "-Inf" }.to_string();
    }
    // Rust writes the shortest digits too: "d.ddde<exponent>".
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

/// Everything that differs between what a script did in Go and what it did
/// here, how many answers were compared, and how many calls were made.
///
/// The last two counts are of the answers in which the words of a signing
/// library were passed over, and those in which the words of the system
/// about a file that would not move were.
fn compare(script: &Value) -> (Vec<String>, usize, usize, [usize; 5]) {
    let name = script["name"].as_str().unwrap();
    let mut differences = Vec::new();
    let mut compared = 0;
    let mut could_not_sign = 0;
    let mut no_note = 0;
    let mut read_as_the_node = 0;
    let mut not_shown_back = 0;
    let mut differ = |what: &str, why: String| differences.push(format!("[{name}] {what}: {why}"));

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
    let mut args = vec!["cvn".to_string()];
    args.extend(strings_of(&script["args"]));
    let now = || NOW;
    let asked_again = AskedAgainKept::default();
    let window = WindowWallet {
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
        east_of_utc: script["east_of_utc"].as_i64().unwrap_or(0),
        asked_again: &asked_again,
    };

    // The calls, in order, on the one wallet.
    let calls = script["calls"].as_array().unwrap();
    let mut asked_after = Vec::new();
    for (number, call) in calls.iter().enumerate() {
        let method = call["method"].as_str().unwrap();
        let a = strings_of(&call["args"]);
        let (answer, bits) = match (method, a.as_slice()) {
            ("GetLocalNodeTelemetry", []) => (window.telemetry(), None),
            ("FetchWalletBalanceQuery", [address]) => {
                let value = window.balance(address);
                (
                    go_shortest(value),
                    Some(format!("{:016x}", value.to_bits())),
                )
            }
            ("BroadcastLocalTransactionSubmit", [recipient, amount, fee, key]) => {
                (window.send(recipient, amount, fee, key), None)
            }
            ("SendWithGiftSubmit", [recipient, amount, fee, gift_to, gift, key]) => (
                window.send_with_gift(recipient, amount, fee, gift_to, gift, key),
                None,
            ),
            ("GiftPreview", [recipient, amount, fee, gift_to, gift]) => (
                window.gift_preview(recipient, amount, fee, gift_to, gift),
                None,
            ),
            ("RenewCoinsSubmit", [fee, key, mode]) => (window.renew(fee, key, mode), None),
            ("CombineCoinsSubmit", [fee, key]) => (window.combine(fee, key), None),
            _ => panic!(
                "[{name}] call {number}: {method} is not one of the seven, or has the wrong number of arguments"
            ),
        };
        let asked_so_far = nodes.log.lock().unwrap().len();

        compared += 1;
        // The Go answers were made on Windows, where a file in the folder
        // is written with a backslash after FOLDER; on Linux it is
        // written with a slash.
        let answer = answer
            .replace(&folder.path().display().to_string(), "FOLDER")
            .replace("FOLDER/", "FOLDER\\");
        let (go_answer, as_the_node_reads) =
            with_the_files_address(script, call["answer"].as_str().unwrap());
        if as_the_node_reads {
            read_as_the_node += 1;
        }
        let (go_answer, shown_back) = without_the_recipient_shown_back(&go_answer);
        if shown_back {
            not_shown_back += 1;
        }
        let (want, go_could_not_sign) =
            without_words_between(&go_answer, COULD_NOT_SIGN, SENDING_FROM);
        let (found, rust_could_not_sign) =
            without_words_between(&answer, COULD_NOT_SIGN, SENDING_FROM);
        if go_could_not_sign && rust_could_not_sign {
            could_not_sign += 1;
        }
        let (want, go_no_note) = without_words_between(&want, NOT_SET_ASIDE, NOT_AFFECTED);
        let (found, rust_no_note) = without_words_between(&found, NOT_SET_ASIDE, NOT_AFFECTED);
        if go_no_note && rust_no_note {
            no_note += 1;
        }
        let want = without_library_words(&want);
        let found = without_library_words(&found);
        if want != found {
            differ(
                &format!("call {number} ({method}) answer"),
                first_difference(&want, &found),
            );
        }
        if method == "FetchWalletBalanceQuery" {
            compared += 1;
            let want = call["balance_bits"].as_str().unwrap_or_default();
            if bits.as_deref() != Some(want) {
                differ(
                    &format!("call {number} ({method}) balance bits"),
                    format!("Go {want}, Rust {bits:?}"),
                );
            }
        }
        asked_after.push((number, method, asked_so_far));
    }

    // What was asked of the nodes.
    let requests = std::mem::take(&mut *nodes.log.lock().unwrap());
    let asked_here: Vec<Value> = requests.iter().map(request_value).collect();
    let (asked_go, left_out) = without_second_asks(script, &asked_here);
    let second_asks = left_out.len();

    // How many requests the nodes had been sent after each call: Go's
    // count, less the asks it made a second time up to there.
    for (number, method, asked_so_far) in asked_after {
        compared += 1;
        let want = usize::try_from(calls[number]["requests_after"].as_u64().unwrap()).unwrap();
        let want = want - left_out.iter().filter(|&&at| at < want).count();
        if want != asked_so_far {
            differ(
                &format!("call {number} ({method}) requests so far"),
                format!("Go {want}, Rust {asked_so_far}"),
            );
        }
    }
    compared += asked_go.len().max(asked_here.len());
    if asked_go.len() != asked_here.len() {
        differ(
            "requests",
            format!(
                "Go asked {} times, Rust {}.\n    Go:   {:?}\n    Rust: {:?}",
                asked_go.len(),
                asked_here.len(),
                asked_go
                    .iter()
                    .map(|ask| ask.to_string())
                    .collect::<Vec<_>>(),
                asked_here.iter().map(Value::to_string).collect::<Vec<_>>(),
            ),
        );
    }
    for (at, (go, here)) in asked_go.iter().zip(&asked_here).enumerate() {
        if *go != here {
            differ(
                "request",
                format!("number {at}\n    Go:   {go}\n    Rust: {here}"),
            );
        }
    }

    // What was left in the folder.
    let mut files = file_texts(folder.path());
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
    let config = files
        .remove("miner_config.json")
        .map(|raw| String::from_utf8_lossy(&raw).into_owned());
    if text_of(&script["miner_config_after"]).map(str::to_string) != config {
        differ(
            "miner_config.json",
            format!("Go {:?}, Rust {config:?}", script["miner_config_after"]),
        );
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

    // The saved key: the window never writes one, so it is as it was.
    compared += 1;
    let key = files
        .remove("wallet_key.json")
        .map(|raw| String::from_utf8_lossy(&raw).into_owned());
    let unchanged = key.as_deref() == text_of(&script["wallet_key_before"]);
    if script["wallet_key_unchanged"].as_bool() != Some(unchanged) {
        differ(
            "wallet_key.json",
            format!(
                "Go says unchanged: {}, Rust's file is unchanged: {unchanged}",
                script["wallet_key_unchanged"]
            ),
        );
    }

    // Every other file.
    compared += 1;
    let left: BTreeMap<String, String> = files
        .into_iter()
        .filter(|(name, _)| !name.ends_with('/'))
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
    (
        differences,
        compared,
        calls.len(),
        [
            could_not_sign,
            no_note,
            read_as_the_node,
            second_asks,
            not_shown_back,
        ],
    )
}

#[test]
fn every_script_of_the_window_goes_as_it_went_in_go() {
    let answers = answers();
    assert_eq!(answers["now"].as_i64(), Some(NOW));
    let scripts = answers["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 232, "how many scripts the file holds");
    let mut differences = Vec::new();
    let (mut compared, mut calls, mut passed_over) = (0, 0, [0, 0, 0, 0, 0]);
    for script in scripts {
        let (found, count, made, words) = compare(script);
        differences.extend(found);
        compared += count;
        calls += made;
        for (sum, one) in passed_over.iter_mut().zip(words) {
            *sum += one;
        }
    }
    println!(
        "window answers: {} scripts played, {calls} calls made, {compared} answers compared, {} differ",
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
    // 3 fewer asks are compared than Go made: the coins it asked for a
    // second time after a yes to sending a renewal again (part 4, F-01).
    assert_eq!(compared, 2526, "how many answers were compared");
    // The words of the signing library are passed over once, and no more.
    // And the words of the system about a file that would not move, once.
    // And one answer tells the address of a settings file that holds a
    // setting that is no text, where Go's tells none (number 111, mended).
    // And Go asks for the coins a second time in three calls.
    // And Go shows back a recipient that is no address in nine.
    assert_eq!(passed_over, [1, 1, 1, 3, 9]);
}

/// A private key pasted into the box for the recipient is not put on the
/// screen. The Go window shows back what was typed there, in quotes, when
/// it is no address; here the refusal says what is wrong without it (the
/// second outside review, part 4, F-05).
#[test]
fn what_was_typed_as_the_recipient_is_not_shown_back() {
    let folder = tempfile::tempdir().unwrap();
    let network = Network::named_as_go("devnet").unwrap();
    let nobody = Value::Null;
    let nodes = StandIns {
        local: &nobody,
        fallback: &nobody,
        log: Mutex::new(Vec::new()),
        hits: Mutex::new(HashMap::new()),
        network: &network,
    };
    let args = vec!["cvn".to_string()];
    let now = || NOW;
    let asked_again = AskedAgainKept::default();
    let window = WindowWallet {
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
        east_of_utc: 0,
        asked_again: &asked_again,
    };
    // A key made up for this test, of the right form; nothing is held by it.
    let key = "1".repeat(64);
    let pasted = "2".repeat(64);

    let answer = window.send(&pasted, "1", "0.001", &key);
    let want = format!("REJECTED: {NOT_SHOWN_BACK}{IS_NO_ADDRESS}. An address is ");
    assert!(answer.starts_with(&want), "{answer}");
    assert!(
        !answer.contains(&pasted),
        "what was typed as the recipient is shown back: {answer}"
    );
    assert!(
        answer.contains("Nothing was sent (sending from CVN_"),
        "{answer}"
    );

    // The same with a gift. The address the test's key sends from is taken
    // as the one to give to.
    let sender = answer
        .rsplit_once("(sending from ")
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .expect("the answer names the address sent from")
        .to_string();
    let answer = window.send_with_gift(&pasted, "1", "0.001", &sender, "10%", &key);
    assert!(answer.starts_with(&want), "{answer}");
    assert!(
        !answer.contains(&pasted),
        "what was typed as the recipient is shown back: {answer}"
    );
    // No node was asked for anything.
    assert!(nodes.log.lock().unwrap().is_empty());
}
