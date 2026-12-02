//! A number written very long, held to the Go program's answers.
//!
//! A message has one number that may carry a fraction or an exponent: a
//! transfer's size, which is not used and must be nought. It is not part of
//! what is signed, so anybody can write it again on any sound transfer or
//! block. The Go program's reader of numbers stops counting an exponent once
//! it has reached 10,000, so `0.000...1e100000`, which is one, is read as
//! nought, and `1000...e-100399`, which is too small to tell from nought, is
//! refused as too large. The Rust reader must do the same, or one program
//! takes a block the other refuses.
//!
//! This was found by an outside review of the Rust rules (review R1,
//! finding 1, 3 December 2026): the Rust reader counted the exponent in
//! full.
//!
//! A second review, of that mend, found a second such habit. When a
//! number's first 19 digits do not settle the answer, Go reads it again
//! into a store of 800 digits and takes the point to stand after the last
//! digit stored. A whole number of 1,000 digits beside a half-way mark is
//! then read as one 10^200 times smaller.
//!
//! `vectors/long_numbers.json` is what the Go program answered when asked.

use std::path::PathBuf;

use cvn_core::wire::decode_transfer_from_peer;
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

#[test]
fn a_number_written_very_long_is_read_as_the_go_program_reads_it() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/long_numbers.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let cases = file["answers"]["numbers"].as_array().expect("the numbers");

    let mut differing = Vec::new();
    for case in cases {
        let note = case["note"].as_str().expect("a note");
        let number = bytes_of(&case["number"]);
        assert_eq!(
            number.len() as u64,
            case["length"].as_u64().expect("a length"),
            "{note}: the number was not put together as the Go tool wrote it"
        );
        let message = [b"{\"data_size_kb\":".as_slice(), &number, b"}"].concat();
        let (outcome, bits) = match decode_transfer_from_peer(&message) {
            Ok(transfer) => ("read", format!("{:016x}", transfer.data_size_kb.to_bits())),
            Err(_) => ("refused", String::new()),
        };
        let go = (
            case["outcome"].as_str().expect("an outcome"),
            case["bits"].as_str().expect("the bits"),
        );
        if (outcome, bits.as_str()) != go {
            differing.push(format!(
                "{note}: Rust gives {outcome} {bits}, Go gives {} {} ({})",
                go.0,
                go.1,
                case["value"].as_str().unwrap_or("")
            ));
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} numbers are read differently:\n{}",
        differing.len(),
        cases.len(),
        differing.join("\n")
    );
    assert_eq!(
        cases.len(),
        860,
        "the answer file holds another count of numbers than the Go tool wrote"
    );
}
