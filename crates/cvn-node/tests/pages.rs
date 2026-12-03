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
    let mut network = Network::named("devnet").expect("the development network");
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
                if i64::from(response.status) != whole(event, "status") {
                    differing.push(format!(
                        "event {number} ({note}) {first_line:?}: status {} where Go gives {}",
                        response.status,
                        whole(event, "status")
                    ));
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
                if got_body != text(event, "body") {
                    differing.push(format!(
                        "event {number} ({note}) {first_line:?}: body {} where Go gives {}",
                        shown(&got_body),
                        shown(text(event, "body"))
                    ));
                }
            }
            "wire" => {
                wired += 1;
                let came = down_a_connection(serving.address(), text(event, "raw").as_bytes());
                keeper.wait_for_background();
                if came != text(event, "came") {
                    differing.push(format!(
                        "event {number} ({note}): down a connection came {} where Go sends {}",
                        shown(&came),
                        shown(text(event, "came"))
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
