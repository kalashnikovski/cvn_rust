//! What the two replays of the wallet share: the stand-in nodes that answer
//! as an answer file says, the files a script starts with, and the ways of
//! holding what was done against what the Go program did. The text wallet's
//! replay (`menu_answers.rs`) and the window's (`window_answers.rs`) both use
//! these, as they stand.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use cvn_core::network::Network;
use cvn_core::renewals::RenewalNote;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wire::decode_transfer_from_peer;
use cvn_wallet::nodes::{Answer, Web};
use cvn_wallet::record::RenewalRecord;
use serde_json::{Value, json};

/// The "now" of the files.
pub const NOW: i64 = 1_800_000_000;

// ---------------------------------------------------------------------------
// Two stand-in nodes
// ---------------------------------------------------------------------------

/// What one request was.
pub struct Logged {
    pub node: &'static str,
    pub method: &'static str,
    pub path: String,
    pub transfer: Option<Value>,
}

/// The two nodes of a script, "local" at `http://local` and "fallback" at
/// `http://fallback`, and a note of every request.
pub struct StandIns<'a> {
    pub local: &'a Value,
    pub fallback: &'a Value,
    pub log: Mutex<Vec<Logged>>,
    pub hits: Mutex<HashMap<String, usize>>,
    pub network: &'a Network,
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

pub fn text_of(value: &Value) -> Option<&str> {
    value.as_str()
}

pub fn write_before(folder: &Path, script: &Value) {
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
    // The record of renewals as a folder, so that no note can be written
    // where the record should be.
    if script["renewals_is_folder"].as_bool() == Some(true) {
        std::fs::create_dir(folder.join("wallet_renewals.json")).unwrap();
    }
    // A name with a stroke in it is a file inside a folder.
    if let Some(others) = script["other_before"].as_object() {
        for (name, text) in others {
            let path = folder.join(name);
            if let Some(inside) = path.parent() {
                std::fs::create_dir_all(inside).unwrap();
            }
            std::fs::write(path, text.as_str().unwrap()).unwrap();
        }
    }
}

pub const COULD_NOT_REACH: &str = "could not reach the node: ";

/// Number 111 in `PARITY.md`, mended. Where the settings file a script
/// starts with holds a setting that is no text beside an address, the Go
/// window reads none of the file and tells no address; the Rust window
/// reads the address as the node reads it. This gives Go's answer about
/// the newest block as the Rust window is expected to give it, and whether
/// it was changed. (The menu's replay has its own lines to change, and no
/// use for this.)
#[allow(dead_code)]
pub fn with_the_files_address(script: &Value, go_answer: &str) -> (String, bool) {
    const NO_ADDRESS: &str = r#""miner_address":""}"#;
    let address = text_of(&script["miner_config_before"])
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(|settings| {
            settings.as_object().is_some_and(|all| {
                all.values()
                    .any(|value| !value.is_string() && !value.is_null())
            })
        })
        .and_then(|settings| {
            settings["miner_address"]
                .as_str()
                .map(|address| address.trim().to_string())
        })
        .filter(|address| !address.is_empty());
    match (address, go_answer.strip_suffix(NO_ADDRESS)) {
        (Some(address), Some(start)) => (format!(r#"{start}"miner_address":"{address}"}}"#), true),
        _ => (go_answer.to_string(), false),
    }
}

/// What a window's wallet says after the reason a transfer was not sent.
pub const SENDING_FROM_ADDRESS: &str = " (sending from ";

/// A text up to the words of a web library: each line that says the node
/// could not be reached is cut after those words. What the wallet itself
/// says after them, the address a transfer was to be sent from, is kept.
pub fn without_library_words(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| match line.find(COULD_NOT_REACH) {
            Some(at) => {
                let (kept, library) = line.split_at(at + COULD_NOT_REACH.len());
                let after = library
                    .rfind(SENDING_FROM_ADDRESS)
                    .map_or("", |from| library[from..].trim_end_matches('\n'));
                format!("{kept}{after}\n")
            }
            None => line.to_string(),
        })
        .collect()
}

/// Where two texts first differ, with what is round it.
pub fn first_difference(expected: &str, found: &str) -> String {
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

pub fn request_value(request: &Logged) -> Value {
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

pub fn file_texts(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            // A folder is listed with a stroke after its name, as the Go
            // tool lists one, and is not read.
            found.insert(format!("{name}/"), Vec::new());
        } else {
            found.insert(name, std::fs::read(entry.path()).unwrap());
        }
    }
    found
}

/// The record of renewals with each time as an age, as the answer file has it.
pub fn renewals_as_ages(text: &str) -> String {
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

/// What follows the recipient, shown back in quotes, in the Go window's
/// refusal of one that is no address.
#[allow(dead_code)]
pub const IS_NO_ADDRESS: &str = " is not a CVN wallet address on this network";
/// What the Rust window says where the Go window shows the recipient back.
#[allow(dead_code)]
pub const NOT_SHOWN_BACK: &str = "what was typed as the recipient";

/// (The second outside review, part 4, F-05; number 129 in `PARITY.md`.)
///
/// Go's answer with the recipient it shows back changed for the words the
/// Rust window says in its place, and whether anything was changed. Only
/// an answer that begins with the refusal and a quoted text is changed.
#[allow(dead_code)]
pub fn without_the_recipient_shown_back(answer: &str) -> (String, bool) {
    let Some(rest) = answer.strip_prefix("REJECTED: \"") else {
        return (answer.to_string(), false);
    };
    let ending = format!("\"{IS_NO_ADDRESS}");
    match rest.find(&ending) {
        Some(at) => (
            format!("REJECTED: {NOT_SHOWN_BACK}{}", &rest[at + 1..]),
            true,
        ),
        None => (answer.to_string(), false),
    }
}

/// What Go asked of the nodes, without the coins it asked for a second
/// time when the owner said yes to sending a renewal again (the second outside
/// review, part 4, F-01; see the top of `window_answers.rs`), and where in Go's list each ask left out stood. An ask is
/// left out only where it is the first ask of a call that says "again", it
/// asks for the coins of an address, Go had made it already, word for
/// word, and Rust did not make it in its place.
#[allow(dead_code)]
pub fn without_second_asks<'a>(
    script: &'a Value,
    asked_here: &[Value],
) -> (Vec<&'a Value>, Vec<usize>) {
    let asked_go = script["requests"].as_array().unwrap();
    let first_of_an_again: Vec<usize> = script["calls"]
        .as_array()
        .unwrap()
        .iter()
        .scan(0, |before, call| {
            let from = *before;
            *before = usize::try_from(call["requests_after"].as_u64().unwrap()).unwrap();
            Some((call, from))
        })
        .filter(|(call, _)| {
            call["method"] == "RenewCoinsSubmit"
                && call["args"][2]
                    .as_str()
                    .is_some_and(|mode| mode.trim() == "again")
        })
        .map(|(_, from)| from)
        .collect();
    let (mut kept, mut left_out): (Vec<&Value>, Vec<usize>) = (Vec::new(), Vec::new());
    for (at, ask) in asked_go.iter().enumerate() {
        let second = first_of_an_again.contains(&at)
            && ask["method"] == "GET"
            && ask["path"]
                .as_str()
                .is_some_and(|path| path.starts_with("/utxos?address="))
            && kept.contains(&ask)
            && asked_here.get(kept.len()) != Some(ask);
        if second {
            left_out.push(at);
        } else {
            kept.push(ask);
        }
    }
    (kept, left_out)
}
