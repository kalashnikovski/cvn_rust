//! A message on the wire, held to the Go program's answers.
//!
//! `vectors/wire.json` is what the Go program wrote down about its own
//! frames: what each looks like on the wire, which signatures it takes for
//! good, what its reader makes of streams that are whole, cut short, too
//! long or not a node's at all, and how the room large messages share is
//! counted, step by step. The Rust code must give the same answers. A Rust
//! node and a Go node have to read each other's messages, so every one of
//! these is a way two nodes could fail to understand each other.
//!
//! The test lists every answer that differs, and says how many it compared.
//!
//! Three of the Go program's answers about room and names are odd things
//! that the Rust program mends on purpose (numbers 32, 33 and 34 in
//! `PARITY.md`). The tests say where, and hold the Rust program there to
//! what it gives.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Cursor, Read};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use cvn_net::params::NetParams;
use cvn_net::room::{self, FrameRoom, address_key};
use cvn_net::wire::{
    self, Frame, FrameError, MessageKey, frame, looks_like, read_frame, read_frame_within,
    read_small_frame, send_frame,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/wire.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("{name} is not a text in {value}"))
}

fn whole(value: &Value, name: &str) -> i64 {
    value[name]
        .as_i64()
        .unwrap_or_else(|| panic!("{name} is not a whole number in {value}"))
}

fn flag(value: &Value, name: &str) -> bool {
    value[name]
        .as_bool()
        .unwrap_or_else(|| panic!("{name} is not a yes or no in {value}"))
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name]
        .as_array()
        .unwrap_or_else(|| panic!("{name} is not a list in {value}"))
}

/// A text that may be left out of an answer, and is then empty.
fn text_or_none<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "{text:?} is not hex");
    (0..text.len())
        .step_by(2)
        .map(|at| {
            u8::from_str_radix(&text[at..at + 2], 16)
                .unwrap_or_else(|_| panic!("{text:?} is not hex"))
        })
        .collect()
}

fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The bytes a list of parts stands for: each part is bytes in hex, or one
/// byte repeated.
fn bytes_of(parts: &Value) -> Vec<u8> {
    let mut all = Vec::new();
    for part in parts.as_array().map_or(&[][..], Vec::as_slice) {
        match part.get("repeat").and_then(Value::as_str) {
            Some(one) => {
                let count = usize::try_from(whole(part, "count")).expect("a count");
                all.extend(std::iter::repeat_n(unhex(one)[0], count));
            }
            None => all.extend(unhex(text_or_none(part, "hex"))),
        }
    }
    all
}

/// Every answer that differs, and how many were compared.
#[derive(Default)]
struct Differences {
    compared: usize,
    found: Vec<String>,
}

impl Differences {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, at: &str, what: &str, rust: T, go: T) {
        self.compared += 1;
        if rust != go {
            self.found.push(format!(
                "{at}: {what}: Rust gives {rust:?}, Go gives {go:?}"
            ));
        }
    }

    fn finish(self, what: &str, at_least: usize) {
        println!("{what}: {} answers compared", self.compared);
        assert!(
            self.found.is_empty(),
            "{what}: {} of {} answers differ:\n{}",
            self.found.len(),
            self.compared,
            self.found.join("\n")
        );
        assert!(
            self.compared >= at_least,
            "{what}: only {} answers were compared, where at least {at_least} were expected",
            self.compared
        );
    }
}

fn key_of(network: &str, token: &str) -> MessageKey {
    if token.is_empty() {
        let params = NetParams::named(network).expect("a network");
        MessageKey::new(params.auth_key.as_bytes())
    } else {
        MessageKey::new(token.as_bytes())
    }
}

#[test]
fn a_networks_own_settings_and_the_limits_are_the_go_programs() {
    let answers = answers();
    let mut differences = Differences::default();
    for network in list(&answers, "networks") {
        let name = text(network, "name");
        let params = NetParams::named(name).unwrap_or_else(|error| panic!("{error}"));
        differences.check(name, "name", params.name.as_str(), name);
        differences.check(
            name,
            "message key",
            params.auth_key.as_str(),
            text(network, "auth_key"),
        );
        differences.check(
            name,
            "gossip port",
            i64::from(params.gossip_port),
            whole(network, "gossip_port"),
        );
        differences.check(
            name,
            "sync port",
            i64::from(params.sync_port),
            whole(network, "sync_port"),
        );
    }
    assert!(NetParams::named("no such network").is_err());

    let limits = &answers["limits"];
    for (name, rust) in [
        (
            "max_payload_frame_size",
            wire::MAX_PAYLOAD_FRAME_SIZE as i64,
        ),
        (
            "frame_counted_over_bytes",
            wire::FRAME_COUNTED_OVER_BYTES as i64,
        ),
        (
            "frame_read_piece_bytes",
            wire::FRAME_READ_PIECE_BYTES as i64,
        ),
        ("small_answer_bytes", wire::SMALL_ANSWER_BYTES),
        (
            "frames_without_room_at_most",
            wire::FRAMES_WITHOUT_ROOM_AT_MOST as i64,
        ),
        (
            "default_read_timeout_seconds",
            wire::DEFAULT_READ_TIMEOUT.as_secs() as i64,
        ),
        ("stranger_share_bytes", room::STRANGER_SHARE_BYTES),
        ("newcomers_room_bytes", room::NEWCOMERS_ROOM_BYTES),
        ("strangers_room_bytes", room::STRANGERS_ROOM_BYTES),
        ("seeds_room_bytes", room::SEEDS_ROOM_BYTES),
    ] {
        differences.check("limits", name, rust, whole(limits, name));
    }
    differences.check(
        "limits",
        "how many are written down",
        limits.as_object().map_or(0, serde_json::Map::len),
        10,
    );
    differences.finish("settings and limits", 19);
}

#[test]
fn a_frame_is_written_as_the_go_program_writes_it() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "frames") {
        let at = format!("{} on {}", text(case, "note"), text(case, "network"));
        let key = key_of(text(case, "network"), text_or_none(case, "token"));
        let payload = bytes_of(&case["payload"]);
        let made = frame(&key, &payload);
        differences.check(
            &at,
            "whether it is sent",
            made.is_some(),
            flag(case, "sent"),
        );
        let made = made.unwrap_or_default();
        differences.check(
            &at,
            "length",
            made.len() as i64,
            whole(case, "frame_length"),
        );
        if flag(case, "sent") {
            differences.check(
                &at,
                "signature",
                hex(&key.sign(&payload)),
                text(case, "signature").to_string(),
            );
            differences.check(
                &at,
                "digest of the frame",
                digest(&made),
                text(case, "frame_sha256").to_string(),
            );
            if let Some(whole_frame) = case.get("frame").and_then(Value::as_str) {
                differences.check(&at, "the frame", hex(&made), whole_frame.to_string());
            }
            // And what was written is read back as it was.
            let read = read_frame(&mut Cursor::new(&made));
            differences.check(
                &at,
                "read back",
                read.map(|frame| {
                    (
                        frame.payload == payload,
                        key.verifies(&frame.payload, &frame.signature),
                    )
                }),
                Ok((true, true)),
            );
        }
    }
    differences.finish("frames", 100);
}

#[test]
fn a_signature_is_good_or_not_as_the_go_program_says() {
    let answers = answers();
    let mut differences = Differences::default();
    let key = key_of("devnet", "");
    for case in list(&answers, "verified") {
        differences.check(
            text(case, "note"),
            "good",
            key.verifies(&unhex(text(case, "payload")), &unhex(text(case, "mac"))),
            flag(case, "good"),
        );
    }
    differences.finish("signatures", 9);
}

/// What came of one reading, in the answer file's words.
#[derive(Debug, PartialEq)]
struct Reading {
    outcome: &'static str,
    error: String,
    looks_like: String,
    payload_length: i64,
    payload_digest: String,
    signature: String,
    held: i64,
}

fn reading_of(read: &Result<Frame, FrameError>) -> Reading {
    let mut reading = Reading {
        outcome: "read",
        error: String::new(),
        looks_like: String::new(),
        payload_length: 0,
        payload_digest: String::new(),
        signature: String::new(),
        held: 0,
    };
    match read {
        Ok(frame) => {
            reading.payload_length = frame.payload.len() as i64;
            reading.payload_digest = digest(&frame.payload);
            reading.signature = hex(&frame.signature);
            reading.held = frame.held;
        }
        Err(error) => {
            reading.error = error.to_string();
            reading.outcome = match error {
                FrameError::End => "end",
                FrameError::CutShort => "cut short",
                FrameError::NoRoom => "no room",
                FrameError::TooLarge { header, .. } => {
                    reading.looks_like = looks_like(*header).to_string();
                    "too large"
                }
                FrameError::Io(..) => "a failure of the connection",
            };
        }
    }
    reading
}

#[test]
fn a_stream_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "reads") {
        let kind = text(case, "room");
        let at = format!("{} ({kind})", text(case, "note"));
        let mut stream = Cursor::new(bytes_of(&case["stream"]));
        let room = FrameRoom::new(case.get("room_most").and_then(Value::as_i64).unwrap_or(0));
        room.take(
            case.get("room_held_before")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        );
        let given_back = flag(case, "given_back");
        let wanted = list(case, "results");
        let mut readings = 0;
        loop {
            let read = match kind {
                "none" => read_frame(&mut stream),
                "small answer" => read_small_frame(&mut stream),
                "room" => read_frame_within(&mut stream, Some(&mut &room)),
                other => panic!("{at}: no such kind of room as {other:?}"),
            };
            let Some(want) = wanted.get(readings) else {
                differences.check(
                    &at,
                    "how many readings there were",
                    readings + 1,
                    wanted.len(),
                );
                break;
            };
            readings += 1;
            let at = format!("{at}, reading {readings}");
            differences.check(
                &at,
                "what came of it",
                reading_of(&read),
                Reading {
                    outcome: match text(want, "outcome") {
                        "read" => "read",
                        "end" => "end",
                        "cut short" => "cut short",
                        "no room" => "no room",
                        "too large" => "too large",
                        other => panic!("{at}: no such outcome as {other:?}"),
                    },
                    error: text_or_none(want, "error").to_string(),
                    looks_like: text_or_none(want, "looks_like").to_string(),
                    payload_length: whole(want, "payload_length"),
                    payload_digest: text_or_none(want, "payload_sha256").to_string(),
                    signature: text_or_none(want, "signature").to_string(),
                    held: whole(want, "held"),
                },
            );
            if kind == "room" {
                differences.check(
                    &at,
                    "what the room holds",
                    room.held(),
                    whole(want, "room_held"),
                );
            }
            match read {
                Ok(frame) if given_back => room.give(frame.held),
                Ok(_) | Err(FrameError::NoRoom) => {}
                Err(_) => break,
            }
        }
        differences.check(&at, "how many readings there were", readings, wanted.len());
    }
    differences.finish("streams", 270);
}

#[test]
fn four_bytes_that_are_not_a_length_are_guessed_at_as_the_go_program_guesses() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "looks_like") {
        let header: [u8; 4] = unhex(text(case, "header")).try_into().expect("four bytes");
        differences.check(
            text(case, "header"),
            "what it looks like",
            looks_like(header),
            text(case, "looks_like"),
        );
    }
    differences.finish("guesses", 24);
}

/// The script whose steps from the second on are not replayed, and that
/// step. There the Go program takes room for the largest number there is:
/// its count wraps round to far below nought, and every step after counts
/// from that. The Rust program's counts stop and never wrap (number 34 in
/// `PARITY.md`, mended in the Rust program on Nikola's word), so it says no
/// at that step and its counts part from the Go program's for good. The
/// whole script is held, with the Rust program's answers worked out by
/// hand, by `a_count_of_room_stops_at_the_largest_number_and_never_wraps`
/// in `allowances.rs`.
const MENDED_FROM: (&str, usize) = ("counts so large that they wrap round", 2);

/// The step at which an address takes nothing from a room shared out. The
/// Go program writes the address into the table with nought beside it; the
/// Rust program writes nothing for nothing (number 33 in `PARITY.md`,
/// mended likewise). Every other answer of that step is compared.
const NOTHING_TAKEN_AT: (&str, usize) = ("a room shared out among addresses", 23);

#[test]
fn a_room_is_counted_as_the_go_program_counts_it() {
    let answers = answers();
    let mut differences = Differences::default();
    let (mut left_at_a_mended_step, mut mended) = (0, 0);
    for script in list(&answers, "rooms") {
        let room = FrameRoom::shared_out(
            whole(script, "most"),
            whole(script, "share"),
            whole(script, "newcomers_most"),
        );
        for (number, step) in list(script, "steps").iter().enumerate() {
            if (text(script, "note"), number + 1) == MENDED_FROM {
                left_at_a_mended_step += 1;
                break;
            }
            let at = format!("{}, step {} ({step})", text(script, "note"), number + 1);
            let key = text_or_none(step, "key");
            let newcomer = step
                .get("newcomer")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let bytes = whole(step, "bytes");
            let taken = match text(step, "do") {
                "take" => room.take(bytes),
                "give" => {
                    room.give(bytes);
                    false
                }
                "take_for" => room.take_for(key, newcomer, bytes),
                "give_for" => {
                    room.give_for(key, newcomer, bytes);
                    false
                }
                other => panic!("{at}: no such step as {other:?}"),
            };
            differences.check(&at, "taken", taken, flag(step, "taken"));
            differences.check(&at, "held", room.held(), whole(step, "held"));
            differences.check(
                &at,
                "held by newcomers",
                room.newcomers_held(),
                whole(step, "newcomers_held"),
            );
            let by_address: BTreeMap<String, i64> = step["by_address"]
                .as_object()
                .expect("a list of addresses")
                .iter()
                .map(|(key, held)| (key.clone(), held.as_i64().expect("a count")))
                .collect();
            if (text(script, "note"), number + 1) == NOTHING_TAKEN_AT {
                mended += 1;
                assert_eq!(
                    by_address,
                    BTreeMap::from([("f".to_string(), 0)]),
                    "{at}: the Go program's answer is no longer the odd one"
                );
                assert_eq!(
                    room.by_address(),
                    BTreeMap::new(),
                    "{at}: an address that took nothing is written into the table"
                );
                continue;
            }
            differences.check(&at, "held by each address", room.by_address(), by_address);
        }
    }
    assert_eq!(
        (left_at_a_mended_step, mended),
        (1, 1),
        "the script left at a mended step, and the one answer mended on purpose"
    );
    // Six steps of four answers each are not replayed, and one answer is
    // held to what the Rust program gives.
    differences.finish("rooms", 231);
}

#[test]
fn an_address_is_kept_under_the_name_the_go_program_keeps_it_under() {
    let answers = answers();
    let mut differences = Differences::default();
    let mut mended = 0;
    for case in list(&answers, "address_keys") {
        let host = text(case, "host");
        // The Go program keeps a link-local address with a zone after it
        // under its whole text, and one without a zone under its first 64
        // bits: its answers here are number 32 in `PARITY.md`. The Rust
        // program takes the zone off and keeps a link-local address whole.
        let go = match host {
            "fe80::1%eth0" => Some("fe80::1%eth0"),
            "fe80::1" => Some("fe80::/64"),
            _ => None,
        };
        if let Some(go) = go {
            mended += 1;
            assert_eq!(text(case, "key"), go, "the Go program's answer");
            assert_eq!(address_key(host), "fe80::1");
            continue;
        }
        differences.check(
            &format!("{host:?}"),
            "the name it is kept under",
            address_key(host),
            text(case, "key").to_string(),
        );
    }
    assert_eq!(mended, 2, "the two answers mended on purpose");
    differences.finish("address names", 23);
}

// The two tests below are not held to an answer of the Go program. What
// they try is read from its code, and no Go test tries either.

/// The setting that makes this test program the second copy of itself that
/// `a_node_signs_with_the_key_its_owner_set` starts. It names the network.
const SECOND_COPY: &str = "CVN_NET_TEST_SECOND_COPY";

// A node signs with its network's key unless its owner has set another in
// `CVN_NETWORK_AUTH_TOKEN`. That setting belongs to the whole program, and
// a test must not change it under the other tests, which run at the same
// time. So this test starts the test program a second time with the setting
// in place, as an owner would start a node, and reads what that copy signed.
/// Go: `getNetworkAuthSecret` in `security_harness.go`.
#[test]
fn a_node_signs_with_the_key_its_owner_set() {
    let payload = b"PEER_PING:which key";
    if let Ok(network) = std::env::var(SECOND_COPY) {
        let params = NetParams::named(&network).expect("a network");
        println!("SIGNED {}", hex(&MessageKey::of(&params).sign(payload)));
        return;
    }
    let program = std::env::current_exe().expect("this test program");
    // A key that is not valid text is still the key: the setting is taken
    // as the bytes it holds, as the Go program takes it. How such a value
    // is made, and what bytes it comes to, differs by system.
    #[cfg(windows)]
    let not_text: (OsString, Vec<u8>) = {
        use std::os::windows::ffi::OsStringExt;
        // One half of a pair of UTF-16 units, between a k and a y. Go's
        // own source says it reads that half as three bytes (WTF-8).
        (
            OsString::from_wide(&[0x6b, 0xd800, 0x79]),
            vec![0x6b, 0xed, 0xa0, 0x80, 0x79],
        )
    };
    #[cfg(unix)]
    let not_text: (OsString, Vec<u8>) = {
        use std::os::unix::ffi::OsStringExt;
        (
            OsString::from_vec(vec![0x6b, 0xff, 0x79]),
            vec![0x6b, 0xff, 0x79],
        )
    };
    let accented = "cl\u{e9} du r\u{e9}seau";
    // Each setting with the bytes of the key it must give. No bytes means
    // the network's own key.
    let settings: Vec<(Option<OsString>, Vec<u8>)> = vec![
        (None, Vec::new()),
        (Some(OsString::new()), Vec::new()),
        (
            Some("another key, set by the owner".into()),
            b"another key, set by the owner".to_vec(),
        ),
        (Some(accented.into()), accented.as_bytes().to_vec()),
        (Some(not_text.0), not_text.1),
    ];
    for network in ["devnet", "cvn_testnet"] {
        for (setting, key_bytes) in &settings {
            let mut second = Command::new(&program);
            second
                .args([
                    "a_node_signs_with_the_key_its_owner_set",
                    "--exact",
                    "--nocapture",
                ])
                .env(SECOND_COPY, network);
            match setting {
                Some(token) => second.env(wire::AUTH_TOKEN_SETTING, token),
                None => second.env_remove(wire::AUTH_TOKEN_SETTING),
            };
            let output = second.output().expect("the second copy runs");
            let said = String::from_utf8_lossy(&output.stdout);
            let signed = said
                .split("SIGNED ")
                .nth(1)
                .and_then(|rest| rest.get(..64))
                .unwrap_or_else(|| panic!("the second copy signed nothing: {said}"));
            let key = if key_bytes.is_empty() {
                key_of(network, "")
            } else {
                MessageKey::new(key_bytes)
            };
            let want = hex(&key.sign(payload));
            assert_eq!(
                signed, want,
                "on {network}, with the setting {setting:?}, a node signed with another key than it should"
            );
        }
    }
}

// A frame that could not be written whole leaves the connection closed.
// Part of it may have gone, and whatever was written next would be read as
// the rest of it. A message too large to send is another matter: nothing of
// it goes, and the connection stays as it was.
/// Go: the end of `writeFrame` in `gossip_mesh.go`.
#[test]
fn a_connection_is_closed_when_a_frame_could_not_be_written() {
    let key = MessageKey::new(b"a key for this test");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let ours = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (mut theirs, _) = listener.accept().expect("the other end");
    theirs
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a time limit");
    let mut arrives = |payload: &[u8]| {
        let frame = read_frame(&mut theirs)
            .unwrap_or_else(|error| panic!("a frame that was sent did not arrive: {error}"));
        assert!(
            frame.payload == payload && key.verifies(&frame.payload, &frame.signature),
            "what arrived is not what was sent, whole and signed"
        );
    };

    assert!(
        send_frame(&ours, &key, b"PEER_PING:first"),
        "a frame was not sent down a good connection"
    );
    arrives(b"PEER_PING:first");

    assert!(
        !send_frame(&ours, &key, &vec![0u8; wire::MAX_PAYLOAD_FRAME_SIZE + 1]),
        "a message one byte over the limit was said to be sent"
    );
    assert!(
        send_frame(&ours, &key, b"PEER_PING:second"),
        "the connection was not left good by a message too large to send"
    );
    // Had any of the large one gone, this would not be read as a frame.
    arrives(b"PEER_PING:second");

    // A write that fails: this end has stopped writing.
    ours.shutdown(Shutdown::Write)
        .expect("this end stops writing");
    assert!(
        !send_frame(&ours, &key, b"PEER_PING:third"),
        "a frame was said to be sent down a connection that cannot be written to"
    );
    // The connection is now closed for reading too. Reading from it ends at
    // once, where a connection still open would wait for the other end.
    ours.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("a time limit");
    let mut byte = [0u8; 1];
    match (&ours).read(&mut byte) {
        Ok(0) => {}
        Err(error)
            if !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) => {}
        other => {
            panic!("after a write that failed the connection still waits to be read: {other:?}")
        }
    }
}
