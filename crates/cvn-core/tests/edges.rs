//! Edges no test tried, held to the Go program's answers.
//!
//! An outside review of these rules (review R1, 3 December 2026) put small
//! faults into them, one at a time, and ran the tests after each. Thirty-six
//! faults went unnoticed. Twenty-four of those cannot show on a sound chain.
//! Twelve were real gaps: with the fault in, every test still passed, and
//! the Rust program would have read, accepted or written something the Go
//! program does not. Four of the twelve are closed in `at_the_limits`. This
//! file closes seven more, each with what the Go program answered when it
//! was asked (`vectors/edges.json`):
//!
//! - a list given, then given empty, then given again longer;
//! - a byte that is not a letter, as it stands inside a text;
//! - the line separator and the paragraph separator, written out again;
//! - a character written in two halves that do not go together;
//! - one list item more than a message of its length may hold;
//! - one list item more than a block of the largest size can hold;
//! - a signature whose key has a number written below nought.
//!
//! The twelfth, a branch that parts from a node's chain exactly at a RandomX
//! key block, is tried in `chains.rs`, on a chain mined with RandomX.

use std::path::PathBuf;

use cvn_core::hash::sha256_hex;
use cvn_core::network::Network;
use cvn_core::signature::verify_signature;
use cvn_core::wire::{WireError, decode_block_from_peer, decode_transfer_from_peer};
use serde_json::Value;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
}

/// The bytes a list of parts stands for: each part is bytes in hex, or one
/// byte repeated.
fn bytes_of(parts: &Value) -> Vec<u8> {
    let mut all = Vec::new();
    for part in parts.as_array().expect("a list of parts") {
        match part.get("repeat").and_then(Value::as_str) {
            Some(one) => {
                let count = part.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
                all.extend(std::iter::repeat_n(unhex(one)[0], count));
            }
            None => all.extend(unhex(part.get("hex").and_then(Value::as_str).unwrap_or(""))),
        }
    }
    all
}

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/edges.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

#[test]
fn a_message_at_the_edge_of_what_a_node_reads_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let network = Network::named_as_go("devnet").expect("the development network");
    let cases = answers["messages"].as_array().expect("the messages");

    let mut differing = Vec::new();
    for case in cases {
        let note = case["note"].as_str().expect("a note");
        let message = bytes_of(&case["message"]);
        assert_eq!(
            message.len() as u64,
            case["length"].as_u64().expect("a length"),
            "{note}: the message was not put together as the Go tool wrote it"
        );
        let read = match case["kind"].as_str().expect("a kind") {
            "block" => decode_block_from_peer(&message, &network).map(|block| block.to_json()),
            _ => decode_transfer_from_peer(&message).map(|transfer| transfer.to_json()),
        };
        let (outcome, written) = match read {
            Ok(written) => ("read", written),
            Err(WireError::TooManyListItems) => ("too many list items", String::new()),
            Err(_) => ("refused", String::new()),
        };
        let digest = if outcome == "read" {
            sha256_hex(written.as_bytes())
        } else {
            String::new()
        };
        let go = (
            case["outcome"].as_str().expect("an outcome"),
            case["written_length"].as_u64().expect("a length") as usize,
            case["written_digest"].as_str().unwrap_or(""),
        );
        if (outcome, written.len(), digest.as_str()) != go {
            differing.push(format!(
                "{note}: Rust {outcome}, {} bytes written out; Go {}, {} bytes\n  Rust: {:.300}\n  Go:   {:.300}",
                written.len(),
                go.0,
                go.1,
                written,
                case["written"].as_str().unwrap_or("")
            ));
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} messages are read differently:\n{}",
        differing.len(),
        cases.len(),
        differing.join("\n")
    );
    assert_eq!(
        cases.len(),
        45,
        "the answer file holds another count of messages than the Go tool wrote"
    );
}

#[test]
fn a_signature_with_a_number_written_below_nought_is_judged_as_the_go_program_judges_it() {
    let answers = answers();
    let cases = answers["signatures"].as_array().expect("the signatures");

    // A plus sign in front of a number is a form the transfer format
    // refuses before the check is reached. The Go program's check by itself
    // takes it; that answer is number 11 in `PARITY.md`. The Rust program's
    // check is mended and refuses these three.
    let plus_signs_no_longer_taken = [
        "a plus sign in front of the key's first number",
        "a plus sign in front of the key's second number",
        "a plus sign in front of the signature's first number",
    ];
    let mut differing = Vec::new();
    let mut plus_signs_refused = 0;
    for case in cases {
        let field = |name: &str| case[name].as_str().expect("a text");
        let good = verify_signature(
            field("public_key"),
            field("message"),
            field("r"),
            field("s"),
        );
        let go = case["good"].as_bool().expect("a verdict");
        if plus_signs_no_longer_taken.contains(&field("note")) {
            assert!(
                go,
                "{}: the Go program's answer is no longer the one that was mended",
                field("note")
            );
            plus_signs_refused += 1;
            if good {
                differing.push(format!(
                    "{}: Rust takes it, though the check was mended to refuse it",
                    field("note")
                ));
            }
            continue;
        }
        if good != go {
            differing.push(format!("{}: Rust says {good}, Go the other", field("note")));
        }
    }
    assert_eq!(
        plus_signs_refused,
        plus_signs_no_longer_taken.len(),
        "the answer file no longer holds every plus sign that was mended"
    );
    assert!(
        differing.is_empty(),
        "{} of {} signatures are judged differently:\n{}",
        differing.len(),
        cases.len(),
        differing.join("\n")
    );
    assert_eq!(
        cases.len(),
        13,
        "the answer file holds another count of signatures than the Go tool wrote"
    );
}
