//! What a node remembers of addresses, held to the Go program's answers.
//!
//! `vectors/standing.json` is what the Go program wrote down about the
//! addresses it deals with: the names it keeps them under, the points it
//! gives for faults, whom it refuses and for how long, who has a good
//! record, what it reads from and writes to its three small files, whom it
//! gives a place when every place is taken, and which addresses it takes
//! for its own. The Rust code must give the same answers.
//!
//! The Go program reads the clock itself, so its answers are about moments
//! "so many seconds from now", kept well away from every limit and rounded
//! to the second. Here the moment is handed in, and each case is run at a
//! moment of this file's choosing. What happens exactly at a limit is not
//! in the answers; it is tried in `standing_at_the_limits.rs`.
//!
//! Each test lists every answer that differs, and says how many it compared.
//!
//! Some of the Go program's answers here are odd things that the Rust
//! program mends on purpose (numbers 32, 35, 36, 38, 39, 40 and 41 in
//! `PARITY.md`). At each such answer the test says what the Rust program
//! gives, worked out by hand, and holds it to that; it also counts those
//! answers, so that none is passed over unseen. Every other answer is
//! compared with the Go program's as before.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use cvn_core::chain::Verdict;
use cvn_net::hosts::{
    host_of_address, limit_key, listed_peer_address, looks_like_limit_key, normalize_peer_address,
};
use cvn_net::known::{self, KnownNodes, gossip_address, read_peer_list};
use cvn_net::moment::{Moment, SECOND, Span};
use cvn_net::own::OwnHosts;
use cvn_net::params::NetParams;
use cvn_net::places::{self, Places, Taken};
use cvn_net::standing::{self, Standing, never_refused_keys};
use cvn_net::{room, wire};
use serde_json::Value;

/// The whole second every case is run in.
const BASE: i64 = 1_796_000_000;

/// The moment a case begins: a little into that second, as in the Go tool.
fn start() -> Moment {
    Moment::from_unix_nanos(BASE, 200_000_000)
}

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/standing.json");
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

/// A text that may be left out of an answer, and is then empty.
fn text_or_none<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

/// A whole number that may be left out of an answer, and is then nought.
fn whole_or_nought(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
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

/// A yes or no that may be left out of an answer, and is then no.
fn flag_or_no(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name]
        .as_array()
        .unwrap_or_else(|| panic!("{name} is not a list in {value}"))
}

/// A list that may be left out of an answer, and is then empty.
fn list_or_none<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn texts(value: &Value, name: &str) -> Vec<String> {
    list(value, name)
        .iter()
        .map(|item| item.as_str().expect("a text").to_string())
        .collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
}

/// Every answer that differs, and how many were compared.
#[derive(Default)]
struct Differences {
    compared: usize,
    found: Vec<String>,
    /// How many answers were met where the Rust program does not give the
    /// Go program's answer, on purpose.
    mended: usize,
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

    /// `check`, for an answer that may be one where an odd thing of the Go
    /// program is mended in the Rust program (those of `PARITY.md` that the
    /// tests name). `mended` is then what the Rust program gives there,
    /// worked out by hand, and the Go program's answer must be another. For
    /// every other answer `mended` is nothing, and the two are compared as
    /// everywhere.
    fn check_or_mended<T: PartialEq + std::fmt::Debug>(
        &mut self,
        at: &str,
        what: &str,
        rust: T,
        go: T,
        mended: Option<T>,
    ) {
        let Some(mended) = mended else {
            return self.check(at, what, rust, go);
        };
        self.compared += 1;
        self.mended += 1;
        if rust != mended {
            self.found.push(format!(
                "{at}: {what}: Rust gives {rust:?}, where it is mended to give {mended:?}"
            ));
        }
        if go == mended {
            self.found.push(format!(
                "{at}: {what}: Go gives {go:?} too, so nothing is mended here"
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

/// A span in whole seconds, rounded as the Go tool rounds.
fn rounded_seconds(span: Span) -> i64 {
    (span as f64 / SECOND as f64).round() as i64
}

/// A file's text with a moment written wherever the text says how many
/// seconds from "now" it is, as `<+300>` or `<-60>`.
fn filled(template: &str, base: i64) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let offset = after.find('>').and_then(|close| {
            let inside = &after[..close];
            let signed = inside.starts_with('+') || inside.starts_with('-');
            let digits = inside.len() > 1 && inside[1..].bytes().all(|b| b.is_ascii_digit());
            (signed && digits).then(|| (close, inside.parse::<i64>().expect("an offset")))
        });
        match offset {
            Some((close, seconds)) => {
                out.push_str(&rest[..open]);
                out.push_str(&(base + seconds).to_string());
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out + rest
}

/// A file's text with every moment in it replaced by what `shown` makes of
/// it. A moment is the number after `"until": `, `"at": ` or
/// `"last_seen": `.
fn with_moments(text: &str, shown: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    loop {
        let next = ["\"until\": ", "\"at\": ", "\"last_seen\": "]
            .iter()
            .filter_map(|name| rest.find(name).map(|at| at + name.len()))
            .min();
        let Some(at) = next else {
            return out + rest;
        };
        let number = &rest[at..];
        let length = number
            .bytes()
            .enumerate()
            .take_while(|(place, byte)| byte.is_ascii_digit() || (*place == 0 && *byte == b'-'))
            .count();
        out.push_str(&rest[..at]);
        if length == 0 || number[..length] == *"-" {
            rest = number;
            continue;
        }
        out.push_str(&shown(&number[..length]));
        rest = &number[length..];
    }
}

/// A moment as the Go tool shows one in a list of known nodes: so many
/// seconds from now, or the number itself when it is nowhere near now.
fn shown_moment(number: &str, base: i64) -> String {
    match number.parse::<i64>() {
        Ok(value) if value > 0 && (value - base).abs() < 100_000_000 => {
            format!("<{:+}>", value - base)
        }
        _ => number.to_string(),
    }
}

/// So many entries, 10.0.0.0 onwards, as the Go tool writes them.
fn many_entries(count: i64, name: &str, offset: &str) -> String {
    let entries: Vec<String> = (0..count)
        .map(|n| {
            format!(
                "{{\"address\":\"10.{}.{}.{}\",\"{name}\":{offset}}}",
                n >> 16,
                (n >> 8) & 255,
                n & 255
            )
        })
        .collect();
    format!("[{}]", entries.join(","))
}

fn nth_address(n: i64) -> String {
    format!("10.{}.{}.{}", n >> 16, (n >> 8) & 255, n & 255)
}

/// The text of a file a case describes, or nothing if there is no file.
fn file_text(case: &Value, name: &str, offset: &str, base: i64) -> Option<String> {
    if flag_or_no(case, "missing") {
        return None;
    }
    let mut text = filled(text_or_none(case, "template"), base);
    let many = whole_or_nought(case, "many");
    if many > 0 {
        text = filled(&many_entries(many, name, offset), base);
    }
    let pad_to = usize::try_from(whole_or_nought(case, "pad_to")).expect("a size");
    if pad_to > text.len() {
        text.push_str(&" ".repeat(pad_to - text.len()));
    }
    Some(text)
}

/// A file of this test's own, in a folder that is removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!(
            "cvn_standing_{name}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        Scratch(folder)
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Who is never refused on a network, with the nodes the owner named.
fn trusted(network: &str, named: &[String]) -> HashSet<String> {
    let params = NetParams::named(network).expect("a network");
    never_refused_keys(&params.seed_hosts, named)
}

fn a_standing(network: &str, named: &[String]) -> Standing {
    let trusted = trusted(network, named);
    Standing::new(move |key| trusted.contains(key))
}

#[test]
fn the_figures_are_the_go_programs() {
    let answers = answers();
    let limits = &answers["limits"];
    let mut differences = Differences::default();
    let seconds = |span: Span| span / SECOND;
    for (name, rust) in [
        ("fault_malformed_message", standing::FAULT_MALFORMED_MESSAGE),
        ("fault_bad_transfer", standing::FAULT_BAD_TRANSFER),
        ("faults_before_refusal", standing::FAULTS_BEFORE_REFUSAL),
        (
            "fault_refusal_seconds",
            seconds(standing::FAULT_REFUSAL_LASTS),
        ),
        ("refusal_seconds", seconds(standing::REFUSAL_LASTS)),
        ("good_record_seconds", seconds(standing::GOOD_RECORD_LASTS)),
        ("good_records_kept", standing::GOOD_RECORDS_KEPT as i64),
        ("refusals_kept", standing::REFUSALS_KEPT as i64),
        ("fault_counts_kept", standing::FAULT_COUNTS_KEPT as i64),
        ("file_bytes_at_most", standing::STANDING_FILE_LIMIT as i64),
        (
            "file_written_every_seconds",
            seconds(standing::STANDING_FILES_SAVED_EVERY),
        ),
        (
            "place_taking_every_seconds",
            seconds(places::PLACE_TAKING_EVERY),
        ),
        ("places", places::PLACES as i64),
        ("known_nodes_kept", known::KNOWN_NODES_KEPT as i64),
        (
            "known_node_kept_seconds",
            seconds(known::KNOWN_NODE_KEPT_FOR),
        ),
        (
            "known_nodes_written_seconds",
            seconds(known::KNOWN_NODES_SAVED_EVERY),
        ),
        (
            "known_nodes_asked_for_blocks",
            known::KNOWN_NODES_ASKED_FOR_BLOCKS as i64,
        ),
        ("nodes_heard_from_kept", known::NODES_HEARD_FROM_KEPT as i64),
        (
            "peer_list_items_at_most",
            known::PEER_LIST_ITEMS_AT_MOST as i64,
        ),
        (
            "connections_for_one_address",
            known::CONNECTIONS_FOR_ONE_ADDRESS as i64,
        ),
        (
            "limiter_idle_forgotten_seconds",
            room::LIMITER_FORGOTTEN_AFTER.as_secs() as i64,
        ),
    ] {
        differences.check(name, "the figure", rust, whole(limits, name));
    }
    differences.check(
        "limits",
        "how many figures the Go program gave",
        21,
        limits.as_object().expect("the figures").len(),
    );
    // The file of answers about frames names the same places differently.
    let _ = wire::MAX_PAYLOAD_FRAME_SIZE;
    differences.finish("figures", 22);
}

#[test]
fn an_address_is_named_as_the_go_program_names_it() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "hosts") {
        let host = text(case, "host");
        let at = format!("{host:?}");
        // The Go program keeps a link-local address with a zone after it
        // under its whole text, and one without a zone under its first 64
        // bits: its answers here are number 32 in `PARITY.md`. The Rust
        // program takes the zone off and keeps a link-local address whole,
        // and such a name is then one the limits keep.
        let link_local = matches!(host, "fe80::1" | "fe80::1%eth0");
        differences.check_or_mended(
            &at,
            "the name its limits are kept under",
            limit_key(host),
            text(case, "limit_key").to_string(),
            link_local.then(|| "fe80::1".to_string()),
        );
        differences.check_or_mended(
            &at,
            "whether it is such a name",
            looks_like_limit_key(host),
            flag(case, "looks_like_limit_key"),
            (host == "fe80::1").then_some(true),
        );
        let mut own = OwnHosts::new("");
        own.note(host);
        differences.check(
            &at,
            "the name it is noted under as this machine's own",
            own.names().first().cloned().unwrap_or_default(),
            text(case, "own_name").to_string(),
        );
        differences.check(
            &at,
            "the host of it",
            host_of_address(host),
            text(case, "host_of_address").to_string(),
        );
    }
    assert_eq!(differences.mended, 3, "the answers mended on purpose");
    differences.finish("names of addresses", 264);
}

#[test]
fn an_address_with_its_port_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "addresses") {
        let address = text(case, "text");
        let at = format!("{address:?}");
        differences.check(
            &at,
            "written the one way",
            normalize_peer_address(address),
            text(case, "normalized").to_string(),
        );
        differences.check(
            &at,
            "the host of it",
            host_of_address(address),
            text(case, "host_of_address").to_string(),
        );
        for (network, name) in [
            ("devnet", "listed_on_devnet"),
            ("cvn_testnet", "listed_on_cvn_testnet"),
        ] {
            let params = NetParams::named(network).expect("a network");
            let go = (
                text(&case[name], "address").to_string(),
                flag(&case[name], "taken"),
            );
            // The Go program asks nothing about where the node lives. The
            // Rust program is asked both ways: as a node that was given a
            // loopback address to live at, and as any other.
            for lives_at_loopback in [true, false] {
                let listed =
                    listed_peer_address(address, params.gossip_port, lives_at_loopback, |host| {
                        params.seed_hosts.iter().any(|seed| seed == host)
                    });
                // Two kinds of the Go program's answers are number 40 in
                // `PARITY.md`. It drops a zone written after an IPv4
                // address in its IPv6 form and takes the entry, where the
                // Rust program refuses an entry with a zone whatever the
                // form. And it takes an entry that names a loopback
                // address, which the Rust program passes over unless the
                // node lives at one itself. (On the other network each of
                // these is at the wrong port, and refused by both.)
                let with_a_zone = [
                    "[::ffff:203.0.113.9%eth0]:18080",
                    "[::ffff:cb00:7109%1]:28080",
                ]
                .contains(&address);
                let names_loopback = [
                    "127.0.0.1:18080",
                    "127.0.0.1:28080",
                    "[::ffff:127.0.0.1]:18080",
                    "[::1]:18080",
                ]
                .contains(&address);
                let passed_over = with_a_zone || (names_loopback && !lives_at_loopback);
                let mended = (passed_over && go.1).then(|| (String::new(), false));
                let lives = if lives_at_loopback {
                    "that lives at a loopback address"
                } else {
                    "that does not live at a loopback address"
                };
                differences.check_or_mended(
                    &at,
                    &format!("as an entry of another node's list on {network}, to a node {lives}"),
                    listed,
                    go.clone(),
                    mended,
                );
            }
        }
    }
    // Two entries with a zone, each asked both ways, and four that name a
    // loopback address, each asked once of a node that does not live at one.
    assert_eq!(differences.mended, 8, "the answers mended on purpose");
    differences.finish("addresses with a port", 948);
}

#[test]
fn a_list_of_nodes_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "peer_lists") {
        let note = text(case, "note");
        let many = whole_or_nought(case, "many");
        let data = if many > 0 {
            format!("[\"n\"{}]", ",\"n\"".repeat(many as usize - 1)).into_bytes()
        } else {
            unhex(text_or_none(case, "data_hex"))
        };
        let read = read_peer_list(&data);
        let outcome = match &read {
            Ok(_) => "read",
            Err(known::PeerListError::TooMany) => "too many",
            Err(known::PeerListError::NotAList(_)) => "refused",
        };
        differences.check(note, "whether it is read", outcome, text(case, "outcome"));
        if many > 0 {
            differences.check(
                note,
                "how many items",
                read.map(|items| items.len()).unwrap_or(0),
                if outcome == "read" { many as usize } else { 0 },
            );
        } else {
            differences.check(
                note,
                "the items",
                read.unwrap_or_default(),
                texts(case, "items"),
            );
        }
    }
    differences.finish("lists of nodes", 56);
}

#[test]
fn the_same_nodes_are_never_refused_as_in_the_go_program() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "never_refused") {
        let network = text(case, "network");
        let named = texts(case, "named");
        let mut keys: Vec<String> = trusted(network, &named).into_iter().collect();
        keys.sort();
        differences.check(
            &format!("{network}, {} named", named.len()),
            "who is never refused",
            keys,
            texts(case, "keys"),
        );
    }
    differences.finish("who is never refused", 4);
}

/// The three tables as the Go tool shows them: seconds each refusal still
/// has to run, seconds since each good record was earned, and the points.
type Tables = (
    BTreeMap<String, i64>,
    BTreeMap<String, i64>,
    BTreeMap<String, i64>,
);

fn tables(standing: &Standing, now: Moment) -> Tables {
    let refused = standing
        .refusals()
        .iter()
        .map(|(key, until)| (key.clone(), rounded_seconds(until.since(now))))
        .collect();
    let good = standing
        .good_records()
        .iter()
        .map(|(key, at)| (key.clone(), rounded_seconds(now.since(*at))))
        .collect();
    let faults = standing
        .faults()
        .iter()
        .map(|(key, points)| (key.clone(), *points))
        .collect();
    (refused, good, faults)
}

/// A table out of an answer: a name and a whole number for each.
fn table_of(value: &Value) -> BTreeMap<String, i64> {
    value
        .as_object()
        .expect("a table")
        .iter()
        .map(|(key, number)| (key.clone(), number.as_i64().expect("a whole number")))
        .collect()
}

/// Number 94 in `PARITY.md`, mended in the Rust program: nothing is counted
/// against an address while it is refused. In this script the Go program
/// gives the address it refused at step 7 one point at step 9, "one more
/// while refused", and the address holds that point to the end of the
/// script. The script, the address, and the steps.
const NOT_COUNTED_WHILE_REFUSED: (&str, &str, std::ops::RangeInclusive<usize>) = (
    "points add up to a refusal of five minutes",
    "203.0.113.40",
    9..=14,
);

/// Number 94 again: the owner is told that a seed reached ten points at
/// most once in ten minutes. In this script a seed reaches ten points at
/// step 1 and again at step 2, a moment later, and the Go program says so
/// both times. The script and the step.
const A_SEEDS_POINTS_ARE_SAID_ONCE: (&str, usize) = (
    "a seed is not shut out, and its owner is told once in ten minutes",
    2,
);

#[test]
fn faults_refusals_and_good_records_go_as_in_the_go_program() {
    let answers = answers();
    let mut differences = Differences::default();
    for script in list(&answers, "standing") {
        let note = text(script, "note");
        let mut standing = a_standing(text(script, "network"), &texts(script, "named"));
        let mut now = start();
        for (place, step) in list(script, "steps").iter().enumerate() {
            // Each step comes a moment after the last, as on a real clock.
            now = now.plus(1_000_000);
            let action = text(step, "do");
            let at = format!("{note}, step {} ({action})", place + 1);
            let address = text_or_none(step, "address");
            let seconds = whole_or_nought(step, "seconds");
            let count = whole_or_nought(step, "count");
            let (refused_before, good_before, _) = tables(&standing, now);
            standing.set_to_write(false, false);
            let said = match action {
                "fault" => standing.note_fault(
                    address,
                    whole_or_nought(step, "points"),
                    text_or_none(step, "what"),
                    now,
                ),
                "malformed" => standing.note_malformed_message(address, now),
                "ban" => standing.ban(address, text_or_none(step, "what"), now),
                "refuse" => {
                    standing.refuse(address, seconds * SECOND, now);
                    None
                }
                "good_block" => {
                    standing.note_good_block_from(address, now);
                    None
                }
                "forget_good" => {
                    standing.forget_good_record(address);
                    None
                }
                "block" => {
                    let verdict = match text(step, "verdict") {
                        "not judged" => Verdict::NotJudged,
                        "sound" => Verdict::Sound,
                        "breaks a rule" => Verdict::BreaksARule,
                        other => panic!("{at}: no such verdict as {other:?}"),
                    };
                    standing.hold_sender_to_block(
                        address,
                        whole_or_nought(step, "height"),
                        flag_or_no(step, "placed"),
                        verdict,
                        now,
                    )
                }
                "transfer" => {
                    let refusal = match text(step, "refusal") {
                        "none" => None,
                        "already known" => Some("already known"),
                        "another" => Some("coin does not exist"),
                        other => panic!("{at}: no such refusal as {other:?}"),
                    };
                    let sound = flag_or_no(step, "sound");
                    standing.hold_sender_to_transfer(address, refusal, || sound, now)
                }
                "set_refused" => {
                    standing.set_refused_until(address, now.plus(seconds * SECOND));
                    None
                }
                "set_good" => {
                    standing.set_good_record_at(address, now.plus(-seconds * SECOND));
                    None
                }
                "set_said" => {
                    standing.set_said_of_a_trusted_node_at(now.unix() - seconds);
                    None
                }
                "fill_refused" => {
                    for n in 0..count {
                        standing.set_refused_until(&nth_address(n), now.plus((1000 + n) * SECOND));
                    }
                    None
                }
                "fill_good" => {
                    for n in 0..count {
                        standing
                            .set_good_record_at(&nth_address(n), now.plus(-(40000 - n) * SECOND));
                    }
                    None
                }
                "fill_faults" => {
                    for n in 0..count {
                        standing.set_faults(&nth_address(n), 1);
                    }
                    None
                }
                "prune" => {
                    standing.prune(now.plus(seconds * SECOND));
                    None
                }
                "ask" => None,
                other => panic!("{at}: no such step as {other:?}"),
            };
            let says: Vec<String> = said.iter().map(ToString::to_string).collect();
            let said_once = ((note, place + 1) == A_SEEDS_POINTS_ARE_SAID_ONCE).then(Vec::new);
            differences.check_or_mended(&at, "what is said", says, texts(step, "says"), said_once);
            let not_counted = (note == NOT_COUNTED_WHILE_REFUSED.0
                && NOT_COUNTED_WHILE_REFUSED.2.contains(&(place + 1)))
            .then_some(NOT_COUNTED_WHILE_REFUSED.1);
            differences.check(
                &at,
                "whether the address is refused",
                standing.is_refused(address, now),
                flag(step, "is_refused"),
            );
            differences.check(
                &at,
                "whether the address has a good record",
                standing.has_good_record(address, now),
                flag(step, "has_good_record"),
            );
            differences.check(
                &at,
                "whether the refusals are to be written",
                standing.refusals_to_write(),
                flag(step, "refusals_to_write"),
            );
            differences.check(
                &at,
                "whether the good records are to be written",
                standing.good_records_to_write(),
                flag(step, "good_to_write"),
            );
            let (refused, good, faults) = tables(&standing, now);
            differences.check(
                &at,
                "how many are refused",
                refused.len() as i64,
                whole(step, "refused_count"),
            );
            differences.check(
                &at,
                "how many have a good record",
                good.len() as i64,
                whole(step, "good_count"),
            );
            differences.check_or_mended(
                &at,
                "how many have points",
                faults.len() as i64,
                whole(step, "faults_count"),
                not_counted.map(|_| whole(step, "faults_count") - 1),
            );
            for (name, table) in [("refused", &refused), ("good", &good), ("faults", &faults)] {
                // A table of more than twelve is left out of the answers,
                // and an empty one too.
                if table.len() <= 12 {
                    let go = step.get(name).map(table_of).unwrap_or_default();
                    // Where the Go program counted a point against an
                    // address it had refused, the Rust program holds the
                    // same table without that point.
                    let mended = not_counted.filter(|_| name == "faults").map(|address| {
                        let mut without = go.clone();
                        assert_eq!(
                            without.remove(address),
                            Some(1),
                            "{at}: the point the Go program counted"
                        );
                        without
                    });
                    differences.check_or_mended(
                        &at,
                        &format!("the table of {name}"),
                        table.clone(),
                        go,
                        mended,
                    );
                }
            }
            let mut gone: Vec<String> = refused_before
                .keys()
                .filter(|key| !refused.contains_key(*key))
                .map(|key| format!("refused:{key}"))
                .chain(
                    good_before
                        .keys()
                        .filter(|key| !good.contains_key(*key))
                        .map(|key| format!("good:{key}")),
                )
                .collect();
            gone.sort();
            differences.check(&at, "what left the tables", gone, texts(step, "gone"));
        }
    }
    // Six steps with a count and a table each, and one sentence.
    assert_eq!(differences.mended, 13, "the answers mended on purpose");
    differences.finish("faults, refusals and good records", 1567);
}

/// The entries of a table in an answer about a file.
fn entries(value: &Value, name: &str) -> Vec<(String, i64)> {
    list_or_none(value, name)
        .iter()
        .map(|entry| (text(entry, "key").to_string(), whole(entry, "seconds")))
        .collect()
}

/// A table worked out by hand: a name and a number of seconds for each.
type ByHand = Vec<(String, i64)>;

/// A table worked out by hand, as `entries` gives one.
fn by_hand(table: &[(&str, i64)]) -> ByHand {
    table
        .iter()
        .map(|(key, seconds)| (key.to_string(), *seconds))
        .collect()
}

/// A file of records as the tests show one, each moment as `moment`: what
/// the file holds when it is written with these entries in this order.
fn file_shown(entries: &[(&str, &str)], moment_name: &str) -> String {
    if entries.is_empty() {
        return "[]".to_string();
    }
    let shown: Vec<String> = entries
        .iter()
        .map(|(address, moment)| {
            format!("  {{\n    \"address\": \"{address}\",\n    \"{moment_name}\": {moment}\n  }}")
        })
        .collect();
    format!("[\n{}\n]", shown.join(",\n"))
}

/// `file_shown` for a table worked out by hand, with `N` for each moment.
fn shape_of(table: &[(String, i64)], moment_name: &str) -> String {
    let entries: Vec<(&str, &str)> = table.iter().map(|(key, _)| (key.as_str(), "N")).collect();
    file_shown(&entries, moment_name)
}

/// Where reading the file of refusals is mended in the Rust program, by the
/// note of the case: how many addresses it reports, and, where that differs
/// from the Go program's answer too, who is refused afterwards and for how
/// many seconds, in the order of their names.
fn refusals_mended(note: &str) -> Option<(i64, Option<ByHand>)> {
    match note {
        // Number 35 in `PARITY.md`. The Go program passes over the two
        // refusals that end at a number too large to count from the year 1
        // (198.51.100.8 and 198.51.100.11): they wrap round into the past.
        // The Rust program takes them as dated far ahead and cuts them down
        // to ten minutes, like 198.51.100.3, .5, .10 and .12. So nine are
        // taken where the Go program takes seven.
        "refusals that are sound, ended, far ahead, and at the limits of a number" => Some((
            9,
            Some(by_hand(&[
                ("198.51.100.1", 300),
                ("198.51.100.10", 600),
                ("198.51.100.11", 600),
                ("198.51.100.12", 600),
                ("198.51.100.13", 5),
                ("198.51.100.3", 600),
                ("198.51.100.4", 590),
                ("198.51.100.5", 600),
                ("198.51.100.8", 600),
            ])),
        )),
        // Number 41. The Go program takes `0.0.0.0`, `127.0.0.1` and
        // `::/64` from the file with the two others. The Rust program
        // passes those three over: two are taken, not five.
        "names that are and are not what the limits keep" => Some((
            2,
            Some(by_hand(&[("2001:db8::/64", 300), ("fe80::/64", 300)])),
        )),
        // Number 36. The file names 198.51.100.30 three times, and .31 and
        // .32 once each. The Go program counts five entries. The Rust
        // program counts the three addresses. Who is refused, and for how
        // long, is the same in both.
        "the same address twice, and one already refused for longer and one for less" => {
            Some((3, None))
        }
        _ => None,
    }
}

#[test]
fn the_file_of_refusals_is_read_and_written_as_the_go_program_does() {
    let answers = answers();
    let scratch = Scratch::new("refusals");
    let path = scratch.path("peers_refused.json");
    assert_eq!(
        standing::refusals_file(&scratch.path("peers.json")).as_deref(),
        Some(path.as_str())
    );
    assert_eq!(standing::refusals_file(""), None);
    let mut differences = Differences::default();
    for case in list(&answers, "refusal_files") {
        let note = text(case, "note");
        let now = start();
        let base_moment = Moment::from_unix(BASE);
        let mut standing = a_standing(text(case, "network"), &texts(case, "named"));
        let _ = std::fs::remove_file(&path);
        if let Some(text) = file_text(case, "until", "<+300>", BASE) {
            std::fs::write(&path, text).expect("the file is written");
        }
        for (key, seconds) in entries(case, "before") {
            standing.set_refused_until(&key, now.plus(seconds * SECOND));
        }
        let read = standing.load_refusals(&path, now);
        // Where the Go program's answers are odd things of `PARITY.md` that
        // the Rust program mends: see `refusals_mended`.
        let (mended_taken, mended_after) = refusals_mended(note).unzip();
        let mended_after = mended_after.flatten();
        differences.check_or_mended(
            note,
            "how many were taken",
            read.taken as i64,
            whole(case, "taken"),
            mended_taken,
        );
        let says: Vec<String> = read
            .said
            .iter()
            .map(|said| said.to_string().replace(&path, "FILE"))
            .collect();
        differences.check(note, "what is said", says, texts(case, "says"));
        differences.check(
            note,
            "whether the file is to be written again",
            standing.refusals_to_write(),
            flag(case, "to_write"),
        );
        differences.check_or_mended(
            note,
            "how many are refused afterwards",
            standing.refusals().len() as i64,
            whole(case, "after_count"),
            mended_after.as_ref().map(|after| after.len() as i64),
        );
        if standing.refusals().len() <= 12 {
            let mut after: Vec<(String, i64)> = standing
                .refusals()
                .iter()
                .map(|(key, until)| (key.clone(), rounded_seconds(until.since(base_moment))))
                .collect();
            after.sort();
            differences.check_or_mended(
                note,
                "who is refused afterwards, and for how long",
                after,
                entries(case, "after"),
                mended_after.clone(),
            );
        }
        let _ = std::fs::remove_file(&path);
        differences.check(
            note,
            "whether the file could be written",
            standing.save_refusals(&path, now),
            flag(case, "written"),
        );
        if standing.refusals().len() <= 12 {
            let saved = std::fs::read_to_string(&path).unwrap_or_default();
            differences.check_or_mended(
                note,
                "the file as written",
                with_moments(&saved, |_| "N".to_string()),
                text_or_none(case, "saved_shape").to_string(),
                mended_after.as_ref().map(|after| shape_of(after, "until")),
            );
        }
    }
    // Four answers of each of two cases (numbers 35 and 41), and one of a
    // third (number 36).
    assert_eq!(differences.mended, 9, "the answers mended on purpose");
    differences.finish("the file of refusals", 157);
}

#[test]
fn the_file_of_good_records_is_read_and_written_as_the_go_program_does() {
    let answers = answers();
    let scratch = Scratch::new("good");
    let path = scratch.path("peers_good.json");
    assert_eq!(
        standing::good_records_file(&scratch.path("peers.json")).as_deref(),
        Some(path.as_str())
    );
    assert_eq!(standing::good_records_file(""), None);
    let mut differences = Differences::default();
    for case in list(&answers, "good_files") {
        let note = text(case, "note");
        let now = start();
        let base_moment = Moment::from_unix(BASE);
        let mut standing = a_standing(text(case, "network"), &texts(case, "named"));
        let _ = std::fs::remove_file(&path);
        if let Some(text) = file_text(case, "at", "<-300>", BASE) {
            std::fs::write(&path, text).expect("the file is written");
        }
        for (key, seconds) in entries(case, "refused") {
            standing.set_refused_until(&key, now.plus(seconds * SECOND));
        }
        for (key, seconds) in entries(case, "before") {
            standing.set_good_record_at(&key, now.plus(-seconds * SECOND));
        }
        standing.set_to_write(false, false);
        let taken = standing.load_good_records(&path, now);
        // Number 35 in `PARITY.md`. The Go program passes over the two
        // records dated at a number too large to count from the year 1
        // (198.51.100.8 and 198.51.100.11): they wrap round into the far
        // past, and are older than a day. The Rust program takes them as
        // dated ahead of the clock and dates them now, like 198.51.100.4,
        // .5 and .10. So eight are taken where the Go program takes six.
        let mended = (note
            == "records that are fresh, a day old, ahead of the clock, and at the limits of a number")
            .then(|| {
                by_hand(&[
                    ("198.51.100.1", 300),
                    ("198.51.100.10", 0),
                    ("198.51.100.11", 0),
                    ("198.51.100.12", 5),
                    ("198.51.100.2", 86390),
                    ("198.51.100.4", 0),
                    ("198.51.100.5", 0),
                    ("198.51.100.8", 0),
                ])
            });
        let mended_count = mended.as_ref().map(|after| after.len() as i64);
        differences.check_or_mended(
            note,
            "how many were taken",
            taken as i64,
            whole(case, "taken"),
            mended_count,
        );
        differences.check(
            note,
            "whether the file is to be written again",
            standing.good_records_to_write(),
            flag(case, "to_write"),
        );
        differences.check_or_mended(
            note,
            "how many have a good record afterwards",
            standing.good_records().len() as i64,
            whole(case, "after_count"),
            mended_count,
        );
        if standing.good_records().len() <= 12 {
            let mut after: Vec<(String, i64)> = standing
                .good_records()
                .iter()
                .map(|(key, at)| (key.clone(), rounded_seconds(base_moment.since(*at))))
                .collect();
            after.sort();
            differences.check_or_mended(
                note,
                "who has a good record afterwards, and how old",
                after,
                entries(case, "after"),
                mended.clone(),
            );
        }
        let _ = std::fs::remove_file(&path);
        differences.check(
            note,
            "whether the file could be written",
            standing.save_good_records(&path, now),
            flag(case, "written"),
        );
        if standing.good_records().len() <= 12 {
            let saved = std::fs::read_to_string(&path).unwrap_or_default();
            differences.check_or_mended(
                note,
                "the file as written",
                with_moments(&saved, |_| "N".to_string()),
                text_or_none(case, "saved_shape").to_string(),
                mended.as_ref().map(|after| shape_of(after, "at")),
            );
        }
    }
    assert_eq!(differences.mended, 4, "the answers mended on purpose");
    differences.finish("the file of good records", 62);
}

/// The known nodes as the Go tool shows them.
fn known_shown(known: &KnownNodes, base: i64) -> Vec<(String, String)> {
    known
        .sorted()
        .into_iter()
        .map(|(address, last_seen)| {
            (
                address.to_string(),
                shown_moment(&last_seen.to_string(), base),
            )
        })
        .collect()
}

fn known_in(value: &Value, name: &str) -> Vec<(String, String)> {
    list_or_none(value, name)
        .iter()
        .map(|node| {
            (
                text(node, "address").to_string(),
                text(node, "last_seen").to_string(),
            )
        })
        .collect()
}

#[test]
fn the_list_of_known_nodes_is_kept_as_the_go_program_keeps_it() {
    let answers = answers();
    let scratch = Scratch::new("known");
    let path = scratch.path("peers.json");
    let mut differences = Differences::default();
    for case in list(&answers, "known_files") {
        let note = text(case, "note");
        let now = start();
        let params = NetParams::named(text(case, "network")).expect("a network");
        let mut known = KnownNodes::new();
        let _ = std::fs::remove_file(&path);
        if !flag_or_no(case, "missing") {
            let many = whole_or_nought(case, "many");
            let text = if many > 0 {
                let entries: Vec<String> = (0..many)
                    .map(|n| {
                        format!(
                            "{{\"address\":\"198.18.{}.{}:{}\",\"last_seen\":{}}}",
                            n >> 8,
                            n & 255,
                            params.gossip_port,
                            BASE - n
                        )
                    })
                    .collect();
                format!("[{}]", entries.join(","))
            } else {
                filled(text_or_none(case, "template"), BASE)
            };
            std::fs::write(&path, text).expect("the file is written");
        }
        let says: Vec<String> = known
            .load(&path, now)
            .iter()
            .map(|said| said.to_string().replace(&path, "FILE"))
            .collect();
        differences.check(note, "what is said", says, texts(case, "says"));
        let shown = known_shown(&known, BASE);
        differences.check(
            note,
            "how many are known",
            shown.len() as i64,
            whole(case, "known_count"),
        );
        // Number 39 in `PARITY.md`. The file names 198.51.100.20:28080
        // three ways: reached ten seconds ago, five seconds ago (as an IPv4
        // address in its IPv6 form), and two hundred seconds ago (with a
        // nought in front of the port). The Go program keeps the last, the
        // oldest, and the node is tried last of the four. The Rust program
        // keeps the newest, five seconds ago, and it is tried first.
        let mended = (note
            == "addresses that are and are not usable, and the same node written several ways")
            .then_some([
                ("198.51.100.20:28080", "<-5>"),
                ("198.51.100.21:28080", "<-20>"),
                ("[2001:db8::1]:28080", "<-100>"),
                ("198.51.100.25:9", "<-110>"),
            ]);
        if shown.len() <= 12 {
            differences.check_or_mended(
                note,
                "who is known, in the order they are tried",
                shown.clone(),
                known_in(case, "known"),
                mended.map(|known| {
                    known
                        .iter()
                        .map(|(address, moment)| (address.to_string(), moment.to_string()))
                        .collect()
                }),
            );
        } else {
            differences.check(
                note,
                "the first three",
                shown[..3].to_vec(),
                known_in(case, "first"),
            );
            differences.check(
                note,
                "the last three",
                shown[shown.len() - 3..].to_vec(),
                known_in(case, "last"),
            );
        }
        let _ = std::fs::remove_file(&path);
        known.set_to_write(true);
        known.save_if_changed(&path);
        differences.check(
            note,
            "whether the list is still marked to be written once it is written",
            known.to_write(),
            flag(case, "marked_after_saving"),
        );
        if shown.len() <= 12 {
            let saved = std::fs::read_to_string(&path).unwrap_or_default();
            differences.check_or_mended(
                note,
                "the file as written again",
                with_moments(&saved, |number| shown_moment(number, BASE)),
                text_or_none(case, "saved_text").to_string(),
                mended.map(|known| file_shown(&known, "last_seen")),
            );
        }
        // A running node has the list hand its text over and writes the
        // file itself, with the list let go meanwhile (Go:
        // `savePeerCacheIfDirty` copies and then writes). What is handed
        // over is what the file holds, and it is handed over once.
        let marked = known.to_write();
        known.set_to_write(true);
        let handed = known.text_to_write();
        differences.check(
            note,
            "whether the text handed over to be written is the file's",
            handed == std::fs::read_to_string(&path).ok(),
            true,
        );
        differences.check(
            note,
            "whether the text is handed over a second time",
            known.text_to_write().is_some(),
            false,
        );
        known.set_to_write(marked);
        for (place, step) in list(case, "steps").iter().enumerate() {
            let action = text(step, "do");
            let at = format!("{note}, step {} ({action})", place + 1);
            let address = text(step, "address");
            known.set_to_write(false);
            match action {
                "set" => known.set_last_seen(address, BASE - whole_or_nought(step, "seconds")),
                "remember" => known.remember_reachable(address, now),
                "forget" => known.forget(address),
                other => panic!("{at}: no such step as {other:?}"),
            }
            differences.check(
                &at,
                "whether the file is to be written",
                known.to_write(),
                flag(step, "to_write"),
            );
            let shown: Vec<(String, String)> = known_shown(&known, BASE)
                .into_iter()
                .map(|(address, moment)| {
                    let now_or_moment = match moment.as_str() {
                        "<+0>" | "<+1>" | "<-1>" => "now".to_string(),
                        _ => moment,
                    };
                    (address, now_or_moment)
                })
                .collect();
            differences.check(&at, "who is known", shown, known_in(step, "known"));
        }
    }
    assert_eq!(differences.mended, 2, "the answers mended on purpose");
    differences.finish("the list of known nodes", 72);
}

#[test]
fn a_node_asks_and_calls_whom_the_go_program_would() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "asks") {
        let note = text(case, "note");
        let params = NetParams::named(text(case, "network")).expect("a network");
        let own = OwnHosts::new(text(case, "listen_host"));
        let mut known = KnownNodes::new();
        for (n, address) in texts(case, "known").iter().enumerate() {
            known.set_last_seen(address, BASE - 10 * n as i64);
        }
        // Three of the Go program's answers are number 38 in `PARITY.md`.
        // It looks for `//host:` in each address listed already, so it does
        // not find an IPv6 host, which stands in square brackets there, and
        // asks it again; and it asks a node remembered under two ports
        // twice. The Rust program compares the hosts, and asks each once.
        let mended: Option<&[&str]> = match note {
            // 2001:db8::3 is listed already, like 198.51.100.1 and .4.
            "seven known, three listed already" => Some(&[
                "http://198.51.100.2:18081",
                "http://198.51.100.5:18081",
                "http://198.51.100.6:18081",
                "http://198.51.100.7:18081",
            ]),
            // 207.148.67.11 is remembered at ports 18080 and 9999.
            "a seed among the known, and this node is a seed" => {
                Some(&["http://207.148.67.11:18081", "http://198.51.100.1:18081"])
            }
            // 198.51.100.1 is remembered at ports 28080 and 28081.
            "a known node on the development network" => {
                Some(&["http://198.51.100.1:28081", "http://198.51.100.2:28081"])
            }
            _ => None,
        };
        differences.check_or_mended(
            note,
            "whom it asks for blocks",
            known.http_gateways(&texts(case, "already_listed"), params.sync_port, |_| true),
            texts(case, "gateways"),
            mended.map(|asked| asked.iter().map(|address| address.to_string()).collect()),
        );
        let seeds: Vec<String> = params
            .seed_hosts
            .iter()
            .map(|host| gossip_address(host, params.gossip_port))
            .collect();
        differences.check(
            note,
            "whom it calls first",
            known.seeds_and_known(&seeds, |address| {
                own.is_own_gossip_address(address, params.gossip_port)
            }),
            texts(case, "call_first"),
        );
    }
    assert_eq!(differences.mended, 3, "the answers mended on purpose");
    differences.finish("whom a node asks and calls", 12);
}

#[test]
fn a_node_knows_its_own_addresses_as_the_go_program_does() {
    let answers = answers();
    let mut differences = Differences::default();
    for case in list(&answers, "own") {
        let note = text(case, "note");
        let params = NetParams::named(text(case, "network")).expect("a network");
        let mut own = OwnHosts::new(text(case, "listen_host"));
        for host in texts(case, "noted") {
            own.note(&host);
        }
        differences.check(note, "the names kept", own.names(), texts(case, "own"));
        for asked in list(case, "asked") {
            let address = text(asked, "text");
            let at = format!("{note}: {address:?}");
            differences.check(
                &at,
                "whether it is this machine's address",
                own.is_own_host(address),
                flag(asked, "own_host"),
            );
            differences.check(
                &at,
                "whether it is this node",
                own.is_own_gossip_address(address, params.gossip_port),
                flag(asked, "own_gossip_address"),
            );
            differences.check(
                &at,
                "whether it is this node's address for blocks",
                own.is_own_sync_url(address, params.sync_port),
                flag(asked, "own_sync_url"),
            );
        }
    }
    differences.finish("a node's own addresses", 888);
}

#[test]
fn places_are_given_as_the_go_program_gives_them() {
    let answers = answers();
    let mut differences = Differences::default();
    for script in list(&answers, "places") {
        let note = text(script, "note");
        let mut places: Places<i64> = Places::new(whole(script, "places") as usize);
        let mut standing = Standing::new(|_| false);
        let mut now = start();
        for (place, step) in list(script, "steps").iter().enumerate() {
            // Each step comes two thousandths of a second after the last.
            now = now.plus(2_000_000);
            let action = text(step, "do");
            let at = format!("{note}, step {} ({action})", place + 1);
            let connection = whole_or_nought(step, "conn");
            let who = text_or_none(step, "who");
            let mut lot_among = 0;
            let mut given = false;
            let mut closed: Vec<i64> = Vec::new();
            let mut says: Vec<String> = Vec::new();
            match action {
                "take" => {
                    let taken = places.take(
                        connection,
                        who,
                        now,
                        |address| standing.has_good_record(address, now),
                        |among| {
                            lot_among = among as i64;
                            whole_or_nought(step, "lot")
                        },
                    );
                    given = taken.given();
                    if let Taken::InPlaceOf { connection, .. } = &taken {
                        closed.push(*connection);
                        says.push(taken.to_string());
                    }
                }
                "give_back" => places.give_back(&connection),
                "good" => standing.note_good_block_from(who, now),
                "set_took" => {
                    places.set_took_at(who, now.plus(-whole_or_nought(step, "seconds") * SECOND));
                }
                other => panic!("{at}: no such step as {other:?}"),
            }
            differences.check(&at, "whether a place was given", given, flag(step, "given"));
            differences.check(
                &at,
                "how many the lot was drawn among",
                lot_among,
                whole(step, "lot_among"),
            );
            let go_closed: Vec<i64> = list(step, "closed")
                .iter()
                .map(|n| n.as_i64().expect("a number"))
                .collect();
            differences.check(&at, "which connections were closed", closed, go_closed);
            differences.check(
                &at,
                "how many places are free",
                places.free() as i64,
                whole(step, "free"),
            );
            let holders: Vec<String> = places
                .holders()
                .into_iter()
                .map(|(connection, who)| format!("{connection} {who}"))
                .collect();
            differences.check(&at, "who holds a place", holders, texts(step, "holders"));
            differences.check(
                &at,
                "who was given another's place lately",
                places.took_lately(),
                texts(step, "took_lately"),
            );
            differences.check(&at, "what is said", says, texts(step, "says"));
        }
    }
    differences.finish("places for nodes that connect", 287);
}
