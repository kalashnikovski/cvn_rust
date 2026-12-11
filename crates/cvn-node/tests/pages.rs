//! What a node answers over HTTP, held to the Go program's own answers.
//!
//! `vectors/pages.json` was written by a tool in the Go repository
//! (`node/answer_key_pages_test.go`). It holds a chain, and then a run of
//! events: requests handed to the Go program's pages with the status,
//! headers and body of each answer; requests sent down a real connection
//! to the Go program's web server with every byte that came back; and
//! between them the changes the tool made to what the node holds.
//!
//! Here the same chain is given to a Rust node, the same changes are made
//! to it, and every request is put to it: to the pages for an "ask", and
//! down a real connection to the Rust web server for a "wire". Every
//! status, header and body must be the Go program's, and of what comes
//! back down a connection every byte but the date.
//!
//! A few oddities of the Go program are mended in the Rust program on
//! purpose. The answers they change are listed in `MENDED_ASKS` and
//! `MENDED_WIRES`, each with the number of the oddity in `PARITY.md`. At
//! those the Go program's answer is looked at, and the Rust program is held
//! to its own.

mod support;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cvn_core::difficulty::HEARTBEAT_MIN_DIFFICULTY;
use cvn_core::network::{Economics, Network};
use cvn_core::wire::decode_stored_block;
use cvn_net::hosts::join_host_port;
use cvn_node::pages::{Pages, SyncPages};
use cvn_node::races::Races;
use cvn_node::web::{BodyInMemory, Limits, request_from_bytes, serve};
use cvn_store::Table;
use serde_json::Value;

use support::start_node;

fn answers() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../vectors/pages.json");
    let text = std::fs::read_to_string(path).expect("vectors/pages.json");
    let file: Value = serde_json::from_str(&text).expect("the answers are JSON");
    assert_eq!(file["network"], "devnet");
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn whole(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

/// The network the Go tool's chain is on: the development network, mined
/// with the fast hash, on the small economy where a coin is swept after
/// five blocks.
fn network(max_block_bytes: i64) -> Network {
    let mut network = Network::named_as_go("devnet").expect("the development network");
    network.pow_schedule.clear();
    network.initial_difficulty = HEARTBEAT_MIN_DIFFICULTY;
    network.max_block_bytes = max_block_bytes;
    network.economics = Economics {
        block_seconds: 45,
        epoch_blocks: 1_000_000,
        emission_epochs: 7,
        initial_reward_units: 50 * 100_000_000,
        sweep_interval_blocks: 5,
        sweep_divisor: 5,
        vault_payout_blocks: 1_000_000_000_000_000,
        min_output_units: 10_000,
        reorg_limit_blocks: 100,
    };
    network
}

/// Sends bytes down a connection and gives everything that comes back,
/// with the date left out as the Go tool leaves it out.
fn down_a_connection(address: std::net::SocketAddr, raw: &[u8]) -> String {
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(5)).expect("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    // A server may answer and hang up before all of a large request is
    // sent. What it said is still to be read.
    let _ = stream.write_all(raw);
    let _ = stream.shutdown(Shutdown::Write);
    let mut came = Vec::new();
    let _ = stream.read_to_end(&mut came);
    let came = String::from_utf8_lossy(&came).into_owned();
    came.split_inclusive("\r\n")
        .map(|line| {
            if line.starts_with("Date: ") {
                "Date: (left out)\r\n"
            } else {
                line
            }
        })
        .collect()
}

/// Shortens a long text for a message, so that a difference can be read.
fn shown(text: &str) -> String {
    if text.len() <= 900 {
        return format!("{text:?}");
    }
    let head: String = text.chars().take(500).collect();
    let tail: String = text
        .chars()
        .rev()
        .take(300)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head:?} ... {tail:?} ({} bytes)", text.len())
}

/// What the Rust program answers otherwise than the Go program, on purpose.
/// Each is an oddity of the Go program listed in `PARITY.md` and mended in
/// the Rust program on Nikola's word. Everything else of such an answer is
/// still held to the Go program's.
enum Mended {
    /// Number 74. The Go program answers a page that only reads however it
    /// is asked, as for `GET`. The Rust program answers "not allowed" with
    /// these headers and no body.
    NotAskedSo(&'static [(&'static str, &'static str)]),
    /// Number 73. The Go program sends the refusal to list coins as JSON
    /// under the label of plain text. The Rust program sends the same
    /// status and the same bytes with these headers.
    Labelled(&'static [(&'static str, &'static str)]),
    /// The body differs in one place: what the Go program says there, and
    /// what the Rust program says. Status and headers are the Go program's.
    Says(&'static str, &'static str),
}

/// "Not allowed" from a page of JSON that any site may read.
const NOT_ALLOWED: &[(&str, &str)] = &[
    ("Access-Control-Allow-Origin", "*"),
    ("Allow", "GET, HEAD"),
    ("Content-Type", "application/json"),
];

/// "Not allowed" from the two pages that only their own site may read: the
/// page of one address's balance, and the small page.
const NOT_ALLOWED_OWN_SITE: &[(&str, &str)] = &[
    ("Access-Control-Allow-Origin", ""),
    ("Allow", "GET, HEAD"),
    ("Content-Type", "application/json"),
];

/// "Not allowed" from the first page and the pages beside it, which also
/// say what may be asked of them.
const NOT_ALLOWED_FIRST_PAGE: &[(&str, &str)] = &[
    ("Access-Control-Allow-Headers", "Content-Type"),
    ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
    ("Access-Control-Allow-Origin", "*"),
    ("Allow", "GET, HEAD, OPTIONS"),
];

/// A refusal to list coins, labelled as what it is.
const REFUSAL_IN_JSON: &[(&str, &str)] = &[
    ("Access-Control-Allow-Origin", "*"),
    ("Content-Type", "application/json"),
];

const NOT_THERE: &str = r#""balance":0,"balance_units":0,"exists":false"#;
const THERE_WITH_NOTHING: &str = r#""balance":0,"balance_units":0,"exists":true"#;

/// The requests handed to the pages that the Rust program answers
/// otherwise: the event's note, the first line of the request, and the
/// answer.
const MENDED_ASKS: &[(&str, &str, Mended)] = &[
    // Number 74: pages that only read, asked in some other way.
    (
        "the first page asked for with POST",
        "POST / HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED_FIRST_PAGE),
    ),
    (
        "the same with POST",
        "POST /tip HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED),
    ),
    (
        "the same with OPTIONS",
        "OPTIONS /tip HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED),
    ),
    (
        "the same with DELETE",
        "DELETE /tip HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED),
    ),
    (
        "the newest block in full, with POST",
        "POST /block HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED),
    ),
    (
        "blocks asked for with POST",
        "POST /blocks/batch?start=13 HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED),
    ),
    (
        "the same with POST",
        "POST /addresses HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED_FIRST_PAGE),
    ),
    (
        "one address's balance with POST",
        "POST /audit?address=CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37 HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED_OWN_SITE),
    ),
    (
        "the coins of an address with POST",
        "POST /utxos?address=CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37 HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED),
    ),
    (
        "the small page with POST",
        "POST /status HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED_OWN_SITE),
    ),
    (
        "what may be asked, of the small page",
        "OPTIONS /status HTTP/1.1",
        Mended::NotAskedSo(NOT_ALLOWED_OWN_SITE),
    ),
    // Number 71: the Go program looks an address up with the spaces round
    // it, and finds nothing. The Rust program takes them off, and finds
    // what the address holds: 80 CVN in two coins, and a coin of 7 units.
    (
        "one address's balance: address=CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37%20",
        "GET /audit?address=CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37%20 HTTP/1.1",
        Mended::Says(
            NOT_THERE,
            r#""balance":80,"balance_units":8000000000,"exists":true"#,
        ),
    ),
    (
        "one address's balance: address=%20CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37",
        "GET /audit?address=%20CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37 HTTP/1.1",
        Mended::Says(
            NOT_THERE,
            r#""balance":80,"balance_units":8000000000,"exists":true"#,
        ),
    ),
    (
        "the balance of:   spaces round it  ",
        "GET /audit?address=++spaces+round+it++ HTTP/1.1",
        Mended::Says(
            NOT_THERE,
            r#""balance":7e-8,"balance_units":7,"exists":true"#,
        ),
    ),
    // Number 73: the caller asks too often.
    (
        "list 11 of eleven asked for at once from one address",
        "GET /utxos?address=CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37 HTTP/1.1",
        Mended::Labelled(REFUSAL_IN_JSON),
    ),
    (
        "list 11 of eleven from eleven addresses of one network",
        "GET /utxos?address=CVN_be9ad425a13e58cbdec3cad34334fce1e7e0dd4963742c37 HTTP/1.1",
        Mended::Labelled(REFUSAL_IN_JSON),
    ),
    // Number 75: the Go program lists the coin with no address at all
    // under an empty name. The Rust program does not list it.
    (
        "every address, with coins of every size",
        "GET /addresses HTTP/1.1",
        Mended::Says(r#"{"":7e-8,"#, "{"),
    ),
    // Number 70: the only coin of each of these addresses has an amount
    // that is not written as a node writes one. The Go program counts it
    // as a coin of nought, so the address is there and holds nothing. The
    // Rust program passes the coin over, and the address is not there.
    (
        "the balance of: the most",
        "GET /audit?address=the+most HTTP/1.1",
        Mended::Says(THERE_WITH_NOTHING, NOT_THERE),
    ),
    (
        "the balance of: less than nothing",
        "GET /audit?address=less+than+nothing HTTP/1.1",
        Mended::Says(THERE_WITH_NOTHING, NOT_THERE),
    ),
    (
        "the balance of: a fraction",
        "GET /audit?address=a+fraction HTTP/1.1",
        Mended::Says(THERE_WITH_NOTHING, NOT_THERE),
    ),
    (
        "the balance of: an exponent",
        "GET /audit?address=an+exponent HTTP/1.1",
        Mended::Says(THERE_WITH_NOTHING, NOT_THERE),
    ),
    (
        "the balance of: an amount in quotes",
        "GET /audit?address=an+amount+in+quotes HTTP/1.1",
        Mended::Says(THERE_WITH_NOTHING, NOT_THERE),
    ),
];

/// "Not allowed" as it goes down a connection that stays open.
const NOT_ALLOWED_ON_THE_LINE: &str = "HTTP/1.1 405 Method Not Allowed\r\nAccess-Control-Allow-Origin: *\r\nAllow: GET, HEAD\r\nContent-Type: application/json\r\nDate: (left out)\r\nContent-Length: 0\r\n\r\n";

/// The same to a request to be joined through, after which the connection
/// always ends.
const NOT_ALLOWED_AND_CLOSED: &str = "HTTP/1.1 405 Method Not Allowed\r\nAccess-Control-Allow-Origin: *\r\nAllow: GET, HEAD\r\nContent-Type: application/json\r\nDate: (left out)\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The requests sent down a connection that the Rust program answers
/// otherwise: the event's note, what the Go program sends in one place
/// (everything it sends, where that is empty), and what the Rust program
/// sends in its place.
const MENDED_WIRES: &[(&str, &str, &str)] = &[
    // Number 74: the Go program answers `get /tip`, `FETCH /tip` and
    // `CONNECT /tip` as it answers `GET /tip`. To the last it sends the
    // page and ends the connection, whatever came after the request.
    ("the method in small letters", "", NOT_ALLOWED_ON_THE_LINE),
    ("a method nobody knows", "", NOT_ALLOWED_ON_THE_LINE),
    ("CONNECT to a path", "", NOT_ALLOWED_AND_CLOSED),
    (
        "CONNECT to a page with a long body that is not sent",
        "",
        NOT_ALLOWED_AND_CLOSED,
    ),
    (
        "CONNECT to a page with a short body",
        "",
        NOT_ALLOWED_AND_CLOSED,
    ),
    // Number 73: the eleventh list asked for down one connection.
    (
        "the coins of an address eleven times down one connection",
        "Content-Type: text/plain; charset=utf-8\r\nX-Content-Type-Options: nosniff\r\n",
        "Content-Type: application/json\r\n",
    ),
];

/// What came down a connection without the header lines that say which
/// block a page read (number 132 in `PARITY.md`).
fn without_which_block(came: &str) -> String {
    came.split_inclusive('\n')
        .filter(|line| {
            !(line.starts_with("X-CVN-Height: ")
                || line.starts_with("X-CVN-Block-Hash: ")
                || line
                    .starts_with("Access-Control-Expose-Headers: X-CVN-Height, X-CVN-Block-Hash"))
        })
        .collect()
}

#[test]
fn a_node_answers_over_http_as_the_go_program_does() {
    let answers = answers();
    let node = start_node(network(whole(&answers, "max_block_bytes")), "cvn_devnet.db");
    let keeper = &node.keeper;
    keeper
        .waiting
        .set_free_lane_min_age(whole(&answers, "free_lane_min_age"));
    for block in answers["blocks"].as_array().expect("the chain") {
        let block = decode_stored_block(block.as_str().unwrap().as_bytes()).expect("a block");
        assert!(
            keeper.place_on_tip(&block),
            "set-up: block #{}",
            block.height
        );
    }
    let gossip_port = whole(&answers, "gossip_port").to_string();
    let seeds: Vec<String> = answers["seed_hosts"]
        .as_array()
        .expect("the seeds")
        .iter()
        .map(|host| join_host_port(host.as_str().unwrap(), &gossip_port))
        .collect();
    let explorer: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let page = Arc::clone(&explorer);
    let races = Arc::new(Races::new());
    let pages = Arc::new(Pages::new(
        Arc::clone(keeper),
        Arc::clone(&races),
        seeds,
        Box::new(move || page.lock().unwrap().clone()),
    ));
    let serving = serve(
        "127.0.0.1:0",
        Arc::new(SyncPages(Arc::clone(&pages))),
        Limits::default(),
    )
    .expect("a web server");

    let mut differing: Vec<String> = Vec::new();
    let (mut asked, mut wired, mut changed) = (0, 0, 0);
    // How often each answer mended on purpose was met.
    let mut asks_mended = vec![0; MENDED_ASKS.len()];
    let mut wires_mended = vec![0; MENDED_WIRES.len()];
    let mut accepted: Vec<String> = Vec::new();
    for (number, event) in answers["events"]
        .as_array()
        .expect("the events")
        .iter()
        .enumerate()
    {
        let note = text(event, "note");
        match text(event, "do") {
            "ask" => {
                asked += 1;
                let raw = text(event, "raw").as_bytes();
                let request = request_from_bytes(raw, text(event, "remote"))
                    .unwrap_or_else(|refusal| panic!("event {number} ({note}): {refusal:?}"));
                let body_at = raw
                    .windows(4)
                    .position(|four| four == b"\r\n\r\n")
                    .map_or(raw.len(), |at| at + 4);
                let mut body = BodyInMemory(raw[body_at..].to_vec());
                let response = if text(event, "pages") == "status" {
                    pages.status(&request)
                } else {
                    pages.answer(&request, &mut body)
                };
                // A transfer taken in is passed on in the background.
                keeper.wait_for_background();
                let mut headers: Vec<(String, String)> = response
                    .headers
                    .iter()
                    .map(|(name, value)| {
                        (name.clone(), String::from_utf8_lossy(value).into_owned())
                    })
                    .collect();
                headers.sort();
                let mut want: Vec<(String, String)> = Vec::new();
                if let Some(given) = event["headers"].as_object() {
                    for (name, values) in given {
                        for value in values.as_array().unwrap() {
                            want.push((name.clone(), value.as_str().unwrap().to_string()));
                        }
                    }
                }
                want.sort();
                let got_body = String::from_utf8_lossy(&response.body).into_owned();
                let first_line = text(event, "raw").lines().next().unwrap_or("");
                let mut want_status = whole(event, "status");
                let mut want_body = text(event, "body").to_string();
                // Where the Rust program answers otherwise on purpose, the
                // Go program's answer is looked at first, and then the Rust
                // program is held to its own.
                let mend = MENDED_ASKS
                    .iter()
                    .position(|(of, line, _)| (*of, *line) == (note, first_line));
                if let Some(mend) = mend {
                    asks_mended[mend] += 1;
                    let listed = |headers: &[(&str, &str)]| -> Vec<(String, String)> {
                        headers
                            .iter()
                            .map(|(name, value)| (name.to_string(), value.to_string()))
                            .collect()
                    };
                    match &MENDED_ASKS[mend].2 {
                        Mended::NotAskedSo(headers) => {
                            assert_eq!(want_status, 200, "event {number}: the Go program's");
                            assert!(!want_body.is_empty(), "event {number}: the Go program's");
                            want_status = 405;
                            want = listed(headers);
                            want_body.clear();
                        }
                        Mended::Labelled(headers) => {
                            assert!(
                                want.contains(&(
                                    "Content-Type".to_string(),
                                    "text/plain; charset=utf-8".to_string()
                                )),
                                "event {number}: the Go program's label"
                            );
                            want = listed(headers);
                        }
                        Mended::Says(go, rust) => {
                            assert_eq!(
                                want_body.matches(go).count(),
                                1,
                                "event {number}: what the Go program says"
                            );
                            want_body = want_body.replacen(go, rust, 1);
                        }
                    }
                }
                if i64::from(response.status) != want_status {
                    differing.push(format!(
                        "event {number} ({note}) {first_line:?}: status {} where Go gives {want_status}",
                        response.status,
                    ));
                }
                // The pages of an address's coins and of its balance say
                // which block they read, in headers the Go program does
                // not send (the second outside review, part 5, F-07;
                // number 132 in `PARITY.md`). They are held to the newest
                // block here and then left out of the comparison.
                let of_one_address =
                    first_line.starts_with("GET /utxos") || first_line.starts_with("GET /audit");
                let says_which = headers.iter().any(|(name, _)| name == "X-CVN-Height");
                if says_which || (of_one_address && response.status == 200) {
                    let (height, hash) = keeper.tip_id();
                    for told in [
                        ("X-CVN-Height", height.to_string()),
                        ("X-CVN-Block-Hash", hash),
                        (
                            "Access-Control-Expose-Headers",
                            "X-CVN-Height, X-CVN-Block-Hash".to_string(),
                        ),
                    ] {
                        let told = (told.0.to_string(), told.1);
                        let before = headers.len();
                        headers.retain(|header| *header != told);
                        if !of_one_address || headers.len() + 1 != before {
                            differing.push(format!(
                                "event {number} ({note}) {first_line:?}: {told:?} is not said once, on a page of one address"
                            ));
                        }
                    }
                }
                if headers != want {
                    differing.push(format!(
                        "event {number} ({note}) {first_line:?}: headers {headers:?} where Go gives {want:?}"
                    ));
                }
                if response.status == 201 {
                    let answer: Value = serde_json::from_str(&got_body).expect("an answer");
                    accepted.push(text(&answer, "tx_id").to_string());
                }
                if got_body != want_body {
                    differing.push(format!(
                        "event {number} ({note}) {first_line:?}: body {} where Go gives {}",
                        shown(&got_body),
                        shown(&want_body)
                    ));
                }
            }
            "wire" => {
                wired += 1;
                let came = down_a_connection(serving.address(), text(event, "raw").as_bytes());
                // What says which block was read is left out, as above;
                // the asks of pages above hold it to the newest block.
                let came = without_which_block(&came);
                keeper.wait_for_background();
                let mut want = text(event, "came").to_string();
                if let Some(mend) = MENDED_WIRES.iter().position(|(of, _, _)| *of == note) {
                    wires_mended[mend] += 1;
                    let (_, go, rust) = MENDED_WIRES[mend];
                    if go.is_empty() {
                        // The Go program sends the page, as for `GET`.
                        assert!(
                            want.starts_with("HTTP/1.1 200 OK\r\n"),
                            "event {number}: what the Go program sends"
                        );
                        want = rust.to_string();
                    } else {
                        assert_eq!(
                            want.matches(go).count(),
                            1,
                            "event {number}: what the Go program sends"
                        );
                        want = want.replacen(go, rust, 1);
                    }
                }
                if came != want {
                    differing.push(format!(
                        "event {number} ({note}): down a connection came {} where Go sends {}",
                        shown(&came),
                        shown(&want)
                    ));
                }
            }
            "block" => {
                changed += 1;
                let block = decode_stored_block(text(event, "block").as_bytes()).expect("a block");
                assert!(
                    keeper.place_on_tip(&block),
                    "event {number}: block #{} was not stored",
                    block.height
                );
                keeper.wait_for_background();
            }
            "rollback" => {
                changed += 1;
                {
                    let _still = keeper.hold_still();
                    let removed = keeper.roll_back_to(whole(event, "height"));
                    assert!(!removed.is_empty(), "event {number}: no block came off");
                }
                // The transfers of the blocks go back to waiting.
                keeper.wait_for_background();
            }
            "races_begin" => {
                changed += 1;
                races.begin(whole(event, "height"), whole(event, "since"));
            }
            "race" => {
                changed += 1;
                let said = races
                    .note(
                        whole(event, "height"),
                        whole(event, "tip"),
                        text(event, "kept"),
                        text(event, "lost"),
                        0,
                    )
                    .map_or(String::new(), |sentence| format!("{sentence}\n"));
                if said != text(event, "said") {
                    differing.push(format!(
                        "event {number} ({note}): said {said:?} where Go says {:?}",
                        text(event, "said")
                    ));
                }
            }
            "refuse" => {
                changed += 1;
                node.world
                    .refused
                    .lock()
                    .unwrap()
                    .push(cvn_net::room::address_key(text(event, "address")));
            }
            "explorer" => {
                changed += 1;
                *explorer.lock().unwrap() = Some(text(event, "page").as_bytes().to_vec());
            }
            "miner_address" => {
                changed += 1;
                pages.set_miner_address(text(event, "address"));
            }
            "allowances_forgotten" => {
                changed += 1;
                pages.forget_allowances();
            }
            "coin" => {
                // A coin written straight into the file, as no block
                // could make it.
                changed += 1;
                keeper
                    .with_file(|chain| {
                        chain.raw_set(
                            Table::Coins,
                            text(event, "key").as_bytes(),
                            Some(text(event, "record").as_bytes()),
                        )
                    })
                    .expect("a coin written into the file");
            }
            "recount" => {
                changed += 1;
                keeper.with_chain(|chain| keeper.balances.recount(chain));
            }
            other => panic!("event {number}: nothing is known of {other:?}"),
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} answers differ:\n{}",
        differing.len(),
        asked + wired,
        differing.join("\n")
    );
    assert_eq!((asked, wired, changed), (359, 248, 54));
    // Each answer mended on purpose was met once, and so each is held.
    assert_eq!(asks_mended, vec![1; MENDED_ASKS.len()]);
    assert_eq!(wires_mended, vec![1; MENDED_WIRES.len()]);
    // Every transfer that was let in was handed on, to be passed to other
    // nodes, and no other was: two handed to the pages, and none down a
    // connection.
    let taken: Vec<String> = node
        .world
        .taken
        .lock()
        .unwrap()
        .iter()
        .map(|transfer| transfer.id.clone())
        .collect();
    assert_eq!(taken, accepted, "the transfers passed on");
    assert_eq!(accepted.len(), 2);
}
