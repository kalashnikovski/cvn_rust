//! How a block travels, and how one node asks another about its chain,
//! held to the Go program's answers.
//!
//! `vectors/relay.json` is what the Go program wrote down about its own
//! tables: the figures and the words, what it makes of a block's height and
//! identifier in a few words, what it answers to each question about a
//! chain of six blocks, which block it hands over when asked, what it holds
//! of blocks that were announced after each of a run of events, which open
//! connections a block goes down, and who may be asked down a connection.
//! The Rust tables go through the same events and must end each step in
//! the same state.
//!
//! The Go program reads the clock. Its tool moved the moments in the table
//! back where time had to pass; here the moment is handed in. What happens
//! exactly at a limit of time is not in the answers. It is tried in
//! `relay_at_the_limits.rs`.
//!
//! Each test lists every answer that differs, and says how many it compared.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::wire::{Block, decode_stored_block};
use cvn_net::asks::{self, Asks, is_wire_source, wire_source_host, wire_source_name};
use cvn_net::chain::Chain;
use cvn_net::line::{Line, LineId};
use cvn_net::moment::Moment;
use cvn_net::relay::{self, Follow, Next, Relay, tip_announcement};
use cvn_net::room::address_key;
use cvn_net::standing::Standing;
use cvn_net::talk::{self, Announcement, holds, says_feature, trimmed};
use cvn_net::wire::{MessageKey, read_frame};
use serde_json::Value;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/relay.json");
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

fn whole(value: &Value, name: &str) -> i64 {
    value[name]
        .as_i64()
        .unwrap_or_else(|| panic!("{name} is not a whole number in {value}"))
}

/// A whole number that may be left out of an answer, and is then nought.
fn whole_or_nought(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

/// A yes or no that may be left out of an answer, and is then no.
fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// A list of texts that may be left out of an answer, and is then empty.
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes a hex field of an answer stands for.
fn bytes(value: &Value, name: &str) -> Vec<u8> {
    unhex(text(value, name))
}

fn fail_if_any(differing: Vec<String>, compared: usize, of_what: &str) {
    assert!(
        differing.is_empty(),
        "{} of {compared} {of_what} differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
}

/// Two ends of a real connection on this machine.
fn connected_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let near = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
}

fn key() -> MessageKey {
    MessageKey::new(b"a key for these tests")
}

/// The connections of one script, by the names the Go tool gave them. The
/// far ends are kept so that the connections stay open.
#[derive(Default)]
struct Lines {
    by_name: BTreeMap<String, Arc<Line>>,
    names: HashMap<LineId, String>,
    far_ends: Vec<TcpStream>,
}

impl Lines {
    fn line(&mut self, name: &str) -> Arc<Line> {
        if let Some(line) = self.by_name.get(name) {
            return line.clone();
        }
        let (near, far) = connected_pair();
        let line = Line::open(near, &key());
        self.by_name.insert(name.to_string(), line.clone());
        self.names.insert(line.id(), name.to_string());
        self.far_ends.push(far);
        line
    }

    fn name_of(&self, line: LineId) -> &str {
        &self.names[&line]
    }
}

/// The chain of six blocks the Go program answered about.
struct ListChain {
    blocks: Vec<Block>,
    work: Vec<String>,
    changing: Cell<bool>,
}

impl Chain for ListChain {
    fn tip(&self) -> (i64, String) {
        let newest = self.blocks.last().expect("a chain has a first block");
        (newest.height, newest.hash.clone())
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.blocks.get(at))
            .cloned()
    }
    fn is_changing(&self) -> bool {
        self.changing.get()
    }
    fn work_through(&self, height: i64) -> String {
        self.work[usize::try_from(height).expect("a height")].clone()
    }
    fn held_still(&self, read: &mut dyn FnMut()) {
        read()
    }
}

fn the_chain(answers: &Value) -> ListChain {
    let mut chain = ListChain {
        blocks: Vec::new(),
        work: Vec::new(),
        changing: Cell::new(false),
    };
    for (height, entry) in list(answers, "chain").iter().enumerate() {
        let written = text(entry, "block");
        let block = decode_stored_block(written.as_bytes()).expect("a block of the chain");
        assert_eq!(block.height, height as i64);
        assert_eq!(
            block.to_json(),
            written,
            "block #{height} is not written as the Go program writes it"
        );
        chain.blocks.push(block);
        chain.work.push(text(entry, "work_through").to_string());
    }
    assert_eq!(chain.blocks.len(), 6);
    chain
}

#[test]
fn the_figures_and_the_words_are_the_go_programs() {
    let answers = answers();
    let ours: BTreeMap<&str, i64> = BTreeMap::from([
        (
            "announce_blocks_over_bytes",
            relay::ANNOUNCE_BLOCKS_OVER_BYTES as i64,
        ),
        (
            "block_fetch_patience_seconds",
            relay::BLOCK_FETCH_PATIENCE.as_secs() as i64,
        ),
        ("recent_blocks_kept", relay::RECENT_BLOCKS_KEPT as i64),
        (
            "fresh_calls_per_message",
            relay::FRESH_CALLS_PER_MESSAGE as i64,
        ),
        ("block_fetches_kept", relay::BLOCK_FETCHES_KEPT as i64),
        (
            "block_fetches_per_address",
            relay::BLOCK_FETCHES_PER_ADDRESS as i64,
        ),
        ("block_announcers_kept", relay::BLOCK_ANNOUNCERS_KEPT as i64),
        (
            "block_fetch_kept_seconds",
            relay::BLOCK_FETCH_KEPT.as_secs() as i64,
        ),
        ("missing_parent_reach", relay::MISSING_PARENT_REACH),
        ("missing_parent_walk", relay::MISSING_PARENT_WALK),
        (
            "children_kept_per_parent",
            relay::CHILDREN_KEPT_PER_PARENT as i64,
        ),
        ("children_kept_in_all", relay::CHILDREN_KEPT_IN_ALL as i64),
        ("max_subscribers", relay::MAX_SUBSCRIBERS as i64),
        ("wire_sources_kept", asks::WIRE_SOURCES_KEPT as i64),
        (
            "wire_answer_wait_seconds",
            asks::WIRE_ANSWER_WAIT.as_secs() as i64,
        ),
        (
            "wire_blocks_answer_bytes",
            asks::WIRE_BLOCKS_ANSWER_BYTES as i64,
        ),
        ("wire_question_bytes", asks::WIRE_QUESTION_BYTES as i64),
        ("wire_blocks_at_once", asks::WIRE_BLOCKS_AT_ONCE as i64),
        (
            "wire_blocks_every_milliseconds",
            asks::WIRE_BLOCKS_EVERY.as_millis() as i64,
        ),
        ("sync_batch_max_blocks", asks::SYNC_BATCH_MAX_BLOCKS as i64),
        (
            "sync_batch_timeout_seconds",
            asks::SYNC_BATCH_TIMEOUT.as_secs() as i64,
        ),
        (
            "fresh_call_feature_wait_seconds",
            relay::FRESH_CALL_FEATURE_WAIT.as_secs() as i64,
        ),
    ]);
    let theirs: BTreeMap<&str, i64> = answers["limits"]
        .as_object()
        .expect("the figures")
        .iter()
        .map(|(name, figure)| (name.as_str(), figure.as_i64().expect("a figure")))
        .collect();
    assert_eq!(ours, theirs, "the figures");
    assert_eq!(ours.len(), 22);

    let words = &answers["words"];
    assert_eq!(text(words, "feature_announce"), talk::FEATURE_ANNOUNCE);
    assert_eq!(text(words, "feature_ask"), talk::FEATURE_ASK);
    // One word more than the Go program says, since 13 December 2026: this
    // program understands being told that the far end has no place left
    // to push blocks to it (number 173 in `PARITY.md`).
    assert_eq!(
        format!("{},{}", text(words, "features_said"), talk::FEATURE_PLACE),
        talk::FEATURES_SAID
    );
    assert_eq!(text(words, "wire_prefix"), asks::WIRE_SOURCE_PREFIX);
    assert_eq!(text(words, "busy"), asks::WIRE_BUSY);
    assert_eq!(text(words, "lost"), asks::WIRE_LOST);
}

#[test]
fn a_few_words_between_nodes_are_written_and_read_as_the_go_program_does() {
    let answers = answers();
    let mut differing = Vec::new();
    let mut compared = 0;

    for case in list(&answers, "announcements_written") {
        let announced = Announcement {
            height: whole(case, "height"),
            hash: String::from_utf8(bytes(case, "hash")).expect("text"),
        };
        compared += 1;
        if announced.to_json() != text(case, "text") {
            differing.push(format!(
                "written: Rust {} Go {}",
                announced.to_json(),
                text(case, "text")
            ));
        }
    }

    for case in list(&answers, "announcements_read") {
        let body = bytes(case, "body");
        let shown = String::from_utf8_lossy(&body).into_owned();
        let read = Announcement::read(&body);
        compared += 3;
        if read.is_some() != flag(case, "read") {
            differing.push(format!("read at all: {shown}"));
            continue;
        }
        let as_announced = read
            .as_ref()
            .is_some_and(|a| a.height > 0 && a.names_a_block());
        let as_request = read.as_ref().is_some_and(Announcement::names_a_block);
        if as_announced != flag(case, "taken_as_an_announcement")
            || as_request != flag(case, "taken_as_a_request")
        {
            differing.push(format!("taken as: {shown}"));
        }
        if let Some(read) = read
            && (read.height != whole(case, "height") || read.hash.as_bytes() != bytes(case, "hash"))
        {
            differing.push(format!(
                "what was read: {shown}: Rust {} {:?}",
                read.height, read.hash
            ));
        }
    }

    for case in list(&answers, "messages") {
        let message = bytes(case, "message");
        let shown = String::from_utf8_lossy(&message).into_owned();
        compared += 3;
        if says_feature(&message, talk::FEATURE_ASK) != flag(case, "says_ask") {
            differing.push(format!("says ask: {shown:?}"));
        }
        if holds(&message, talk::FEATURE_ANNOUNCE) != flag(case, "holds_announce") {
            differing.push(format!("holds announce: {shown:?}"));
        }
        if hex(trimmed(&message)) != text(case, "trimmed") {
            differing.push(format!(
                "blank space taken off: {shown:?}: Rust {} Go {}",
                hex(trimmed(&message)),
                text(case, "trimmed")
            ));
        }
    }

    for (at, case) in list(&answers, "source_names").iter().enumerate() {
        let name = text(case, "name");
        compared += 2;
        // The first eight are names made from a host. The rest are names as
        // they might be found, taken apart.
        if at < 8 {
            compared += 1;
            if wire_source_name(text(case, "host")) != name {
                differing.push(format!("the name of {:?}", text(case, "host")));
            }
        }
        if wire_source_host(name) != text(case, "host_again") {
            differing.push(format!(
                "the host in {name:?}: Rust {:?} Go {:?}",
                wire_source_host(name),
                text(case, "host_again")
            ));
        }
        if is_wire_source(name) != flag(case, "is_a_wire_source") {
            differing.push(format!("whether {name:?} is asked down a connection"));
        }
    }

    fail_if_any(differing, compared, "answers about words");
    assert_eq!(compared, 5 + 30 * 3 + 27 * 3 + 13 * 2 + 8);
}

#[test]
fn a_node_answers_about_its_chain_as_the_go_program_does() {
    let answers = answers();
    let chain = the_chain(&answers);
    let mut differing = Vec::new();
    let mut compared = 0;

    // Each question comes down a connection of its own, so that none waits
    // for the pause between two answers full of blocks.
    let asks = Asks::new();
    for (at, case) in list(&answers, "questions").iter().enumerate() {
        let body = bytes(case, "body");
        chain.changing.set(flag(case, "changing"));
        let answer = asks
            .chain_answer(1000 + at as LineId, &body, &chain)
            .map(|answer| answer.message.clone())
            .unwrap_or_default();
        compared += 1;
        if answer != text(case, "answer") {
            differing.push(format!(
                "question {:?}: Rust {answer:.120} Go {:.120}",
                String::from_utf8_lossy(&body),
                text(case, "answer")
            ));
        }
    }

    let relay = Relay::new();
    let kept = &answers["kept_ready"];
    assert!(relay.remember_block_passed_on(text(kept, "hash"), text(kept, "payload")));
    for case in list(&answers, "requests") {
        let body = bytes(case, "body");
        chain.changing.set(flag(case, "changing"));
        let handed = relay.block_to_hand_over(&body, &chain);
        compared += 2;
        if handed.is_some() != flag(case, "handed_over")
            || handed.clone().unwrap_or_default() != text(case, "sent")
        {
            differing.push(format!(
                "request {:?}: Rust {:.100?}",
                String::from_utf8_lossy(&body),
                handed
            ));
        }
    }
    chain.changing.set(false);

    for case in list(&answers, "held") {
        let announced = Announcement {
            height: whole(case, "height"),
            hash: text(case, "hash").to_string(),
        };
        compared += 1;
        if relay.have_block(&announced, &chain) != flag(case, "held") {
            differing.push(format!("whether {announced:?} is held"));
        }
    }

    compared += 1;
    if tip_announcement(&chain).unwrap_or_default() != text(&answers, "tip_announcement") {
        differing.push(format!(
            "the newest block told: {:?}",
            tip_announcement(&chain)
        ));
    }

    fail_if_any(differing, compared, "answers about the chain");
    assert_eq!(compared, 56 + 20 * 2 + 9 + 1);
}

/// The one who waits to ask the next node for a block, in a clock of the
/// test's own: the block, and the moment the wait is over.
struct Waiter {
    hash: String,
    wakes: Instant,
}

/// The announcers that give way to one with a good record on a full list:
/// the script's name, the step at which each gives way, and how the Go
/// program goes on noting it as having announced. The Go program keeps it
/// noted for as long as the block is followed, so nothing it announces
/// later puts it back on the list (number 49 in `PARITY.md`). The Rust
/// program notes it no longer from that step on, on Nikola's word. Neither
/// announces again in the script, so nothing else of it differs.
const GAVE_WAY_AND_ARE_NOTED_NO_LONGER: [(&str, usize, &str); 2] = [
    (
        "more nodes announce a block than are remembered for it",
        20,
        "10.0.0.17 on A",
    ),
    (
        "more nodes announce a block than are remembered for it",
        25,
        "10.0.0.16 on A",
    ),
];

#[test]
fn what_is_held_of_announced_blocks_is_the_same_after_every_event() {
    let answers = answers();
    let mut differing = Vec::new();
    let mut compared = 0;
    let mut events_in_all = 0;
    let mut mended_lists = 0;
    let mut kept_lists = 0;

    for (at, script) in list(&answers, "announced_scripts").iter().enumerate() {
        let name = text(script, "name");
        let base = (at as i64 + 1) * 100_000;
        let seeds = texts(script, "seeds");
        let relay = Relay::new();
        let mut lines = Lines::default();
        let mut standing = Standing::new(|_| false);
        let moment = Moment::now();
        let began = Instant::now();
        let mut passed = Duration::ZERO;
        let mut requests: BTreeMap<String, i64> = BTreeMap::new();
        let mut waiter: Option<Waiter> = None;
        // Who waited to be asked for each block when it was last looked at
        // with no copy of it here.
        let mut waited_before: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for (step, event) in list(script, "events").iter().enumerate() {
            events_in_all += 1;
            let what = text(event, "do");
            let now = began + passed + Duration::from_micros(step as u64);
            let number = base + whole_or_nought(event, "block");
            let announced = Announcement {
                height: 1000 + number,
                hash: format!("{number:064x}"),
            };
            let before: BTreeSet<String> = relay.followed_blocks().into_iter().collect();
            let mut outcome = "";

            match what {
                "announce" => {
                    let line = lines.line(text(event, "line"));
                    let from = text(event, "from");
                    let preferred = standing.has_good_record(from, moment)
                        || seeds.iter().any(|seed| address_key(seed) == from);
                    outcome = match relay
                        .follow_announced_block(&line, from, &announced, preferred, now)
                    {
                        Follow::AskNow => {
                            *requests.entry(text(event, "line").to_string()).or_default() += 1;
                            "ask now"
                        }
                        Follow::AskLater => {
                            let left = relay
                                .patience_left(&announced.hash, now)
                                .expect("a block that is followed");
                            waiter = Some(Waiter {
                                hash: announced.hash.clone(),
                                wakes: now + left,
                            });
                            "ask later"
                        }
                        Follow::Nothing => "nothing",
                    };
                }
                "good" => standing.note_good_block_from(text(event, "address"), moment),
                "age" => passed += Duration::from_secs(whole(event, "seconds") as u64),
                "arrived" => {
                    outcome = match relay.note_announced_block_arrived(&announced.hash, now) {
                        Some(_) => "was asked for",
                        None => "was not asked for",
                    };
                }
                "wait" => {
                    // The Go program waited in earnest, and the one it had
                    // set to ask the next node woke by itself. Here the
                    // clock is the test's, and the test does what that one
                    // does each time its wait is over.
                    let until = now + Duration::from_millis(whole(event, "millis") as u64);
                    while let Some(waiting) = waiter.take() {
                        if waiting.wakes > until {
                            waiter = Some(waiting);
                            break;
                        }
                        let again = |relay: &Relay| {
                            relay
                                .patience_left(&waiting.hash, waiting.wakes)
                                .map(|left| waiting.wakes + left)
                        };
                        let wakes = match relay.next_to_ask(&waiting.hash, false, waiting.wakes) {
                            Next::Gone | Next::Done => None,
                            Next::NotYet => {
                                // Told to wait at the very moment the wait
                                // was over, the one who waits would wake at
                                // this same moment for ever. Better a test
                                // that fails than one that never ends.
                                let wakes = again(&relay);
                                assert!(
                                    wakes != Some(waiting.wakes),
                                    "{name}, step {step}: the wait for {} is over, and the answer is to wait",
                                    waiting.hash
                                );
                                wakes
                            }
                            Next::Ask(line, _) => {
                                let asked = lines.name_of(line.id()).to_string();
                                *requests.entry(asked).or_default() += 1;
                                again(&relay)
                            }
                        };
                        waiter = wakes.map(|wakes| Waiter {
                            hash: waiting.hash.clone(),
                            wakes,
                        });
                    }
                    passed += Duration::from_millis(whole(event, "millis") as u64);
                    let theirs: BTreeMap<String, i64> = event["requests"]
                        .as_object()
                        .expect("the requests so far")
                        .iter()
                        .map(|(line, count)| (line.clone(), count.as_i64().expect("a count")))
                        .collect();
                    compared += 1;
                    if requests != theirs {
                        differing.push(format!(
                            "{name}, step {step}: asked so far, Rust {requests:?} Go {theirs:?}"
                        ));
                    }
                }
                other => panic!("{name}: no such event as {other:?}"),
            }

            let mut noted = |what_differs: String| {
                differing.push(format!("{name}, step {step} ({what}): {what_differs}"));
            };
            compared += 3;
            if outcome != text_or_none(event, "outcome") {
                noted(format!(
                    "Rust says {outcome:?}, Go {:?}",
                    text_or_none(event, "outcome")
                ));
            }
            if relay.fetches() as i64 != whole_or_nought(event, "fetches") {
                noted(format!(
                    "{} blocks followed, Go {}",
                    relay.fetches(),
                    whole_or_nought(event, "fetches")
                ));
            }
            let after: BTreeSet<String> = relay.followed_blocks().into_iter().collect();
            let mut gone: Vec<i64> = before
                .difference(&after)
                .map(|hash| i64::from_str_radix(hash, 16).expect("a number") - base)
                .collect();
            gone.sort_unstable();
            let theirs: Vec<i64> = list(event, "gone")
                .iter()
                .map(|n| n.as_i64().expect("a number"))
                .collect();
            if gone != theirs {
                noted(format!("gave way: Rust {gone:?} Go {theirs:?}"));
            }

            let held = (what != "age" && what != "good")
                .then(|| relay.followed(&announced.hash))
                .flatten();
            compared += 1;
            if held.is_some() != flag(event, "followed") {
                noted(format!(
                    "followed: Rust {} Go {}",
                    held.is_some(),
                    flag(event, "followed")
                ));
                continue;
            }
            let Some(held) = held else { continue };
            let on = |pairs: &[(String, LineId)]| -> Vec<String> {
                pairs
                    .iter()
                    .map(|(from, line)| format!("{from} on {}", lines.name_of(*line)))
                    .collect()
            };
            let mut heard = on(&held.heard);
            heard.sort();
            compared += 6;
            if held.arrived != flag(event, "arrived") {
                noted(format!("arrived: Rust {}", held.arrived));
            }
            if held.first != text_or_none(event, "first") {
                noted(format!("first: Rust {}", held.first));
            }
            // The Go program drops those waiting to be asked when a copy
            // comes. Here they are kept as they were, for a copy that
            // proves no good (number 90). Everything else is as recorded.
            let waiting = on(&held.waiting);
            let their_waiting = if held.arrived && flag(event, "arrived") {
                assert!(
                    texts(event, "waiting").is_empty(),
                    "{name}, step {step}: the Go program is recorded as keeping those waiting"
                );
                if !waiting.is_empty() {
                    kept_lists += 1;
                }
                waited_before
                    .get(&announced.hash)
                    .cloned()
                    .unwrap_or_default()
            } else {
                waited_before.insert(announced.hash.clone(), waiting.clone());
                texts(event, "waiting")
            };
            if waiting != their_waiting {
                noted(format!("waiting: Rust {waiting:?} Go {their_waiting:?}"));
            }
            // The Go program's list, without those that have given way by
            // this step (number 49). Everything else is as recorded.
            let mut their_heard = texts(event, "heard");
            for (of, from, gave_way) in GAVE_WAY_AND_ARE_NOTED_NO_LONGER {
                if of == name && step >= from {
                    let before = their_heard.len();
                    their_heard.retain(|entry| entry != gave_way);
                    assert_eq!(
                        their_heard.len() + 1,
                        before,
                        "{name}, step {step}: the Go program is recorded as still noting {gave_way}"
                    );
                    mended_lists += 1;
                }
            }
            if heard != their_heard {
                noted(format!("heard: Rust {heard:?} Go {their_heard:?}"));
            }
            if held.again != texts(event, "again") {
                noted(format!(
                    "again: Rust {:?} Go {:?}",
                    held.again,
                    texts(event, "again")
                ));
            }
            if held.following != flag(event, "following") {
                noted(format!("following: Rust {}", held.following));
            }
        }
    }

    fail_if_any(differing, compared, "answers about announced blocks");
    assert_eq!(
        mended_lists,
        8 + 5,
        "the first that gives way is noted in eight later lists of the Go program, the second in five"
    );
    assert_eq!(
        kept_lists, 6,
        "those waiting are kept, at six steps where the Go program has dropped them"
    );
    assert_eq!(list(&answers, "announced_scripts").len(), 9);
    assert_eq!(
        (events_in_all, compared),
        (EVENTS_OF_ANNOUNCED_BLOCKS, ANSWERS_ABOUT_ANNOUNCED_BLOCKS)
    );
}

/// How many events the Go tool put to the table of announced blocks, and
/// how many answers that makes.
const EVENTS_OF_ANNOUNCED_BLOCKS: usize = 877;
const ANSWERS_ABOUT_ANNOUNCED_BLOCKS: usize = 8659;

#[test]
fn a_block_goes_down_the_same_open_connections() {
    let answers = answers();
    let mut differing = Vec::new();
    let mut compared = 0;

    for case in list(&answers, "open_connections") {
        let name = text(case, "name");
        let relay = Relay::new();
        let mut lines = Lines::default();
        for line in list(case, "lines") {
            let open = lines.line(text(line, "name"));
            if text(line, "kind") == "uplink" {
                relay.register_uplink(&open, text(line, "host"));
            } else {
                relay.register_subscriber(&open, text(line, "host"));
            }
            relay.note_identity(open.id(), text_or_none(line, "identity").as_bytes());
            if flag(line, "announces") {
                relay.note_connection_announces(open.id());
            }
        }
        let refused: HashSet<String> = texts(case, "refused")
            .iter()
            .map(|host| address_key(host))
            .collect();
        let payload = text(case, "payload");
        let announcement = text(case, "announcement");
        let (reached, to_send) = relay.over_open_connections(payload, announcement, |host| {
            refused.contains(&address_key(host))
        });

        let mut reached: Vec<String> = reached.into_iter().collect();
        reached.sort();
        compared += 1;
        if reached != texts(case, "reached") {
            differing.push(format!(
                "{name}: reached, Rust {reached:?} Go {:?}",
                texts(case, "reached")
            ));
        }

        let got: HashMap<LineId, &str> = to_send
            .iter()
            .map(|sending| {
                let what = if sending.message == payload {
                    "the payload"
                } else if sending.message == announcement {
                    "the announcement"
                } else {
                    "something else"
                };
                (sending.line.id(), what)
            })
            .collect();
        let mut by_node: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for line in list(case, "lines") {
            let identity = text_or_none(line, "identity");
            let node = if identity.is_empty() || identity.len() > 64 {
                text(line, "name").to_string()
            } else {
                format!("{}|{identity}", text(line, "host"))
            };
            let open = lines.line(text(line, "name"));
            by_node.entry(node).or_default().push(
                got.get(&open.id())
                    .copied()
                    .unwrap_or("nothing")
                    .to_string(),
            );
        }
        by_node.values_mut().for_each(|got| got.sort());
        let theirs: BTreeMap<String, Vec<String>> = case["by_node"]
            .as_object()
            .expect("what each node got")
            .iter()
            .map(|(node, _)| (node.clone(), texts(&case["by_node"], node)))
            .collect();
        compared += theirs.len();
        if by_node != theirs {
            differing.push(format!(
                "{name}: what each node got, Rust {by_node:?} Go {theirs:?}"
            ));
        }
    }

    fail_if_any(differing, compared, "answers about open connections");
    assert_eq!(list(&answers, "open_connections").len(), 5);
    assert_eq!(compared, 5 + 3 + 4 + 8 + 4 + 2);
}

#[test]
fn who_may_be_asked_down_a_connection_is_the_same_after_every_event() {
    let answers = answers();
    let mut differing = Vec::new();
    let mut compared = 0;

    for script in list(&answers, "ask_scripts") {
        let name = text(script, "name");
        let seeds = texts(script, "seeds");
        let asks = Asks::new();
        let mut lines = Lines::default();
        let mut standing = Standing::new(|_| false);
        let moment = Moment::now();
        let began = Instant::now();
        let mut seen: BTreeSet<String> = BTreeSet::new();

        for (step, event) in list(script, "events").iter().enumerate() {
            let what = text(event, "do");
            let now = began + Duration::from_millis(step as u64);
            match what {
                "answers" => {
                    let line = lines.line(text(event, "line"));
                    asks.note_connection_answers_questions(line.id());
                }
                "block" => {
                    let line = lines.line(text(event, "line"));
                    let host = text_or_none(event, "host");
                    asks.note_block_sender(
                        &line,
                        host,
                        seeds.iter().any(|seed| seed == host),
                        || flag(event, "held"),
                        |address| standing.has_good_record(address, moment),
                    );
                    seen.insert(wire_source_name(&address_key(host)));
                }
                "good" => standing.note_good_block_from(text(event, "address"), moment),
                "chosen" => {
                    asks.note_wire_source_chosen(text(event, "source"), now);
                    seen.insert(text(event, "source").to_string());
                }
                "unanswered" => {
                    asks.note_wire_unanswered(text(event, "source"));
                    seen.insert(text(event, "source").to_string());
                }
                "forget" => asks.forget_wire_source(text(event, "source")),
                "close" => {
                    let line = lines.line(text(event, "line"));
                    asks.forget_connection(line.id());
                }
                other => panic!("{name}: no such event as {other:?}"),
            }

            let turns = asks.wire_sources(|address| standing.has_good_record(address, moment));
            let no_answer: Vec<String> = seen
                .iter()
                .filter(|source| asks.wire_source_gave_no_answer(source))
                .cloned()
                .collect();
            compared += 3;
            if asks.sources_in_order() != texts(event, "order") {
                differing.push(format!(
                    "{name}, step {step} ({what}): kept, Rust {:?} Go {:?}",
                    asks.sources_in_order(),
                    texts(event, "order")
                ));
            }
            if turns != texts(event, "turns") {
                differing.push(format!(
                    "{name}, step {step} ({what}): turns, Rust {turns:?} Go {:?}",
                    texts(event, "turns")
                ));
            }
            if no_answer != texts(event, "no_answer") {
                differing.push(format!(
                    "{name}, step {step} ({what}): gave no answer, Rust {no_answer:?} Go {:?}",
                    texts(event, "no_answer")
                ));
            }
        }
    }

    fail_if_any(differing, compared, "answers about who may be asked");
    assert_eq!(list(&answers, "ask_scripts").len(), 3);
    assert_eq!(compared, ANSWERS_ABOUT_WHO_MAY_BE_ASKED);
}

const ANSWERS_ABOUT_WHO_MAY_BE_ASKED: usize = 225;

/// Some bytes with every `%N` in them made the number of a question.
fn with_the_number(text: &[u8], number: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.windows(2).position(|pair| pair == b"%N") {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(number);
        rest = &rest[at + 2..];
    }
    out.extend_from_slice(rest);
    out
}

#[test]
fn an_answer_that_comes_back_is_made_the_same_thing_of() {
    let answers = answers();
    let mut differing = Vec::new();
    let mut compared = 0;

    // The far end answers every question with what the case says, as in
    // the Go tool. Its answer is handed straight to the table, as the
    // reader of the connection would hand it.
    const SOURCE: &str = "wire://10.9.9.9";
    let asks = Arc::new(Asks::new());
    let (near, mut far) = connected_pair();
    let (other_near, _other_far) = connected_pair();
    let line = Line::open(near, &key());
    let other = Line::open(other_near, &key());
    let reply: Arc<Mutex<Vec<u8>>> = Arc::default();
    {
        let (asks, reply, line, other) = (asks.clone(), reply.clone(), line.id(), other.id());
        std::thread::spawn(move || {
            while let Ok(frame) = read_frame(&mut far) {
                let Some(question) = frame.payload.strip_prefix(b"CHAIN_ASK:") else {
                    continue;
                };
                let Some(cut) = question.iter().position(|byte| *byte == b':') else {
                    continue;
                };
                let number = &question[..cut];
                let text = reply.lock().expect("the answer to give").clone();
                // A message loses the blank space round it before anything
                // is made of it, as on any connection.
                let deliver = |line: LineId, body: Vec<u8>| {
                    let message = [b"CHAIN_ANSWER:".as_slice(), &body].concat();
                    if let Some(body) = trimmed(&message).strip_prefix(b"CHAIN_ANSWER:") {
                        asks.deliver_chain_answer(line, body);
                    }
                };
                if text.is_empty() {
                } else if let Some(raw) = text.strip_prefix(b"raw:") {
                    deliver(line, with_the_number(raw, number));
                } else if let Some(elsewhere) = text.strip_prefix(b"other:") {
                    deliver(other, [number, b":", elsewhere].concat());
                } else {
                    deliver(line, [number, b":", &text[..]].concat());
                }
            }
        });
    }
    asks.note_connection_answers_questions(line.id());
    // Each case starts from the far end being a source nothing is held
    // against.
    let as_source = |text: &[u8]| {
        asks.note_block_sender(&line, "10.9.9.9", false, || false, |_| false);
        asks.note_wire_source_chosen(SOURCE, Instant::now());
        *reply.lock().expect("the answer to give") = text.to_vec();
    };
    let shown = |text: &[u8]| String::from_utf8_lossy(&text[..text.len().min(70)]).into_owned();

    let mut mended_status_answers = 0;
    for case in list(&answers, "status_answers") {
        let answer = bytes(case, "answer");
        as_source(&answer);
        let (height, work) = asks.wire_chain_status(SOURCE);
        let work = work.map(|work| work.to_string()).unwrap_or_default();
        let known = asks.sources_in_order().iter().any(|name| name == SOURCE);
        // The Go program forgets a source that answers `busy`, or whose
        // answer was lost on the way: number 48 in `PARITY.md`. The Rust
        // program keeps it, and notes that it gave no answer, as both
        // programs do for the other two questions. The height and the
        // work are compared as recorded.
        let mended = answer == b"busy" || answer == b"lost";
        if mended {
            mended_status_answers += 1;
            assert!(
                !flag(case, "still_known"),
                "the Go program is recorded as forgetting a source that answers {:?}",
                shown(&answer)
            );
            assert!(
                asks.wire_source_gave_no_answer(SOURCE),
                "a source that answers {:?} is noted as having given no answer",
                shown(&answer)
            );
        }
        let still_known = flag(case, "still_known") || mended;
        compared += 3;
        if (height, work.as_str(), known)
            != (whole(case, "height"), text(case, "work"), still_known)
        {
            differing.push(format!(
                "a chain's height and work from {:?}: Rust {height} {work:?} {known}, Go {} {:?} {}",
                shown(&answer),
                whole(case, "height"),
                text(case, "work"),
                flag(case, "still_known")
            ));
        }
    }

    for case in list(&answers, "hash_answers") {
        let answer = bytes(case, "answer");
        as_source(&answer);
        let hash = asks.wire_block_hash(SOURCE, 3);
        let noted = asks.wire_source_gave_no_answer(SOURCE);
        compared += 3;
        if (
            hash.clone().unwrap_or_default().as_str(),
            hash.is_some(),
            noted,
        ) != (
            text(case, "hash"),
            flag(case, "answered"),
            flag(case, "noted_as_no_answer"),
        ) {
            differing.push(format!(
                "a block's identifier from {:?}: Rust {hash:?} {noted}",
                shown(&answer)
            ));
        }
    }

    for case in list(&answers, "batch_answers") {
        let answer = bytes(case, "answer");
        as_source(&answer);
        let batch = asks.wire_block_batch(SOURCE, 1);
        let noted = asks.wire_source_gave_no_answer(SOURCE);
        compared += 3;
        if (
            batch.as_ref().map_or(0, Vec::len) as i64,
            batch.is_some(),
            noted,
        ) != (
            whole(case, "blocks"),
            flag(case, "answered"),
            flag(case, "noted_as_no_answer"),
        ) {
            differing.push(format!(
                "blocks from {:?}: Rust {:?} {noted}",
                shown(&answer),
                batch.as_ref().map(Vec::len)
            ));
        }
    }

    for case in list(&answers, "delivered_answers") {
        let sent = bytes(case, "sent");
        as_source(&sent);
        let answer = asks.ask_down_connection(SOURCE, "tip", Duration::from_millis(400));
        compared += 2;
        if (hex(answer.as_deref().unwrap_or_default()), answer.is_some())
            != (text(case, "answer").to_string(), flag(case, "answered"))
        {
            differing.push(format!(
                "an answer sent as {:?}: Rust {answer:?}",
                shown(&sent)
            ));
        }
    }
    assert_eq!(asks.waiting(), 0, "a question is still waiting");

    fail_if_any(differing, compared, "answers about answers");
    assert_eq!(compared, 34 * 3 + 11 * 3 + 9 * 3 + 16 * 2);
    assert_eq!(
        mended_status_answers, 2,
        "the two answers of number 48, `busy` and `lost`"
    );
}
