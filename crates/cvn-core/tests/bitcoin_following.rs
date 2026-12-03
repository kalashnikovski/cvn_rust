//! Following Bitcoin's headers, held to the Go program's own answers.
//!
//! `vectors/bitcoin_following.json` was written by a tool in the Go
//! repository (`node/answer_key_bitcoin_test.go`). It holds starting
//! blocks with whether the Go program takes each and the words it refuses
//! one with, and scripts: runs of headers of a small made-up Bitcoin shown
//! to a chain one after another, with what the chain did with each. Here
//! the same is shown to the Rust chain, and everything must agree: how far
//! the newest block moved, the words a header was refused with, the newest
//! header, and the blocks named when more are asked for.

use cvn_core::bitcoin_chain::{BitcoinFigures, BitcoinHeaderChain};
use serde_json::Value;

fn answers() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vectors/bitcoin_following.json"
    );
    let text = std::fs::read_to_string(path).expect("vectors/bitcoin_following.json");
    let file: Value = serde_json::from_str(&text).expect("the answers are JSON");
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn whole(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn figures(answers: &Value) -> BitcoinFigures {
    BitcoinFigures {
        period_blocks: whole(answers, "period_blocks"),
        period_seconds: whole(answers, "period_seconds"),
        easiest_bits: u32::try_from(whole(answers, "easiest_bits")).expect("a compact target"),
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn a_starting_block_is_taken_or_refused_as_the_go_program_does() {
    let answers = answers();
    let figures = figures(&answers);
    let starts = list(&answers, "starts");
    for start in starts {
        let said = BitcoinHeaderChain::new(figures, whole(start, "height"), text(start, "header"))
            .err()
            .map_or(String::new(), |error| error.to_string());
        assert_eq!(said, text(start, "error"), "{}", text(start, "note"));
    }
    assert_eq!(starts.len(), 14);
}

#[test]
fn runs_of_headers_are_followed_as_the_go_program_follows_them() {
    let answers = answers();
    let figures = figures(&answers);
    let mut differing: Vec<String> = Vec::new();
    let (mut offers, mut lookups) = (0, 0);
    for script in list(&answers, "scripts") {
        let name = text(script, "name");
        let mut chain = BitcoinHeaderChain::new(
            figures,
            whole(script, "start_height"),
            text(script, "start_header"),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        for offer in list(script, "offers") {
            offers += 1;
            let note = text(offer, "note");
            let headers: Vec<Vec<u8>> = list(offer, "headers")
                .iter()
                .map(|header| unhex(header.as_str().expect("a header")))
                .collect();
            let (added, wrong) = chain.offer(&headers, whole(offer, "now"));
            let said = wrong.map_or(String::new(), |error| error.to_string());
            let locator: Vec<String> = chain.locator().iter().map(|hash| hex(hash)).collect();
            let want_locator: Vec<&str> = list(offer, "locator")
                .iter()
                .map(|hash| hash.as_str().expect("a hash"))
                .collect();
            let got = (
                added,
                said.as_str(),
                chain.tip_height(),
                chain.header_at(chain.tip_height()).unwrap_or_default(),
            );
            let want = (
                whole(offer, "added"),
                text(offer, "error"),
                whole(offer, "tip"),
                text(offer, "tip_header").to_string(),
            );
            if got != want {
                differing.push(format!("{name} / {note}: {got:?} where Go gives {want:?}"));
            }
            if locator != want_locator {
                differing.push(format!(
                    "{name} / {note}: {} blocks named where Go names {}",
                    locator.len(),
                    want_locator.len()
                ));
            }
        }
        for lookup in list(script, "lookups") {
            lookups += 1;
            let height = whole(lookup, "height");
            let found = lookup["found"].as_bool().expect("found or not");
            let got = chain.header_at(height);
            if got.is_some() != found || got.as_deref().unwrap_or("") != text(lookup, "header") {
                differing.push(format!("{name}: the header at {height}"));
            }
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
    assert_eq!((offers, lookups), (56, 26));
}

/// The one answer that surprises: a branch of fewer blocks and more work
/// is taken, and the newest block is then lower than it was. It is in the
/// answers; here it is shown by itself so that nobody mends it by mistake.
#[test]
fn a_branch_of_fewer_blocks_and_more_work_moves_the_newest_block_down() {
    let answers = answers();
    let script = list(&answers, "scripts")
        .iter()
        .find(|script| text(script, "name") == "a branch of fewer blocks and more work")
        .expect("the script");
    let moved: Vec<i64> = list(script, "offers")
        .iter()
        .map(|offer| whole(offer, "added"))
        .collect();
    assert_eq!(moved, vec![20, 0, -7]);
}
