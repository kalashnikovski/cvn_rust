//! Where Bitcoin's headers come from, held to the Go program's answers.
//!
//! `vectors/fetching.json` is what the Go program did when it fetched
//! Bitcoin's headers: how it reads a text an explorer sent, counts and
//! messages as Bitcoin writes them, what it made of pages of blocks, what
//! it said to computers that sent what they were told to and what it made
//! of their bytes, what a follower did round by round with a computer and
//! an explorer that stood in on the Go tool's machine, and when it took a
//! header several explorers were asked for at once. The Rust code is put
//! through the same and must answer the same.
//!
//! The computer that stands in here answers with the bytes the Go tool's
//! computer answered with, and is asked what that one was asked: a question
//! that differs by a byte fails the test. The explorer likewise: the paths
//! it is asked for must be the paths the Go program asked for, in order.
//!
//! The headers are of a small Bitcoin of the Go tool's own, dated in
//! September and October 2026, so nothing here depends on the day the test
//! is run.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use cvn_core::bitcoin_chain::BitcoinFigures;
use cvn_core::hash::{decode_hex, hex_lower};
use cvn_net::bitcoin_peers::{
    BitcoinFollower, BitcoinPeer, BitcoinSetting, BitcoinSources, Patience, PeerError,
    bitcoin_message, headers_of_page, look_up_anchor, parse_int_as_go, read_bitcoin_message,
    read_count, trim_space_as_go, write_count,
};
use serde_json::Value;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/fetching.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn number(value: &Value, name: &str) -> i64 {
    value
        .get(name)
        .and_then(Value::as_i64)
        .unwrap_or_else(|| panic!("no number {name} in {value}"))
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn bytes(value: &Value, name: &str) -> Vec<u8> {
    decode_hex(text(value, name)).unwrap_or_else(|| panic!("{name} is not hex in {value}"))
}

/// Runs of bytes written out, or so many noughts.
fn parts(value: &Value, name: &str) -> Vec<u8> {
    let mut all = Vec::new();
    for part in list(value, name) {
        all.extend(bytes(part, "hex"));
        all.resize(all.len() + number(part, "zeros") as usize, 0);
    }
    all
}

/// A fault as the Go tool names one: the program's own words where it has
/// some, and one name for every fault of the connection.
fn fault<T>(outcome: &Result<T, PeerError>) -> String {
    match outcome {
        Ok(_) => String::new(),
        Err(PeerError::Line(_)) => "the connection".to_string(),
        Err(other) => other.to_string(),
    }
}

fn setting(answers: &Value, start_height: i64, start_header: &str) -> BitcoinSetting {
    BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(answers, "period_blocks"),
            period_seconds: number(answers, "period_seconds"),
            easiest_bits: number(answers, "easiest_bits") as u32,
        },
        start_height,
        start_header: start_header.to_string(),
        anchor_easiest_bits: number(answers, "anchor_easiest_bits") as u32,
    }
}

#[test]
fn a_text_is_read_as_go_reads_it() {
    let answers = answers();
    let texts = list(&answers, "texts");
    assert_eq!(texts.len(), 51);
    for case in texts {
        let given = bytes(case, "text");
        assert_eq!(
            hex_lower(trim_space_as_go(&given)),
            text(case, "trimmed"),
            "the blank space round {given:?}"
        );
        assert_eq!(
            parse_int_as_go(&given),
            (number(case, "number"), flag(case, "read")),
            "{given:?} as a number"
        );
    }
}

#[test]
fn a_count_is_read_and_written_as_the_go_program_does() {
    let answers = answers();
    let counts = list(&answers, "counts");
    assert_eq!(counts.len(), 22);
    for case in counts {
        let data = bytes(case, "data");
        let read = read_count(&data);
        assert_eq!(read.is_some(), flag(case, "read"), "{}", text(case, "data"));
        let (count, rest) = read.unwrap_or((0, &[]));
        assert_eq!(
            count.to_string(),
            text(case, "count"),
            "{}",
            text(case, "data")
        );
        assert_eq!(
            rest.len() as i64,
            number(case, "rest"),
            "{}",
            text(case, "data")
        );
    }
    let written = list(&answers, "written");
    assert_eq!(written.len(), 12);
    let mut mended = 0;
    for case in written {
        let count = number(case, "count");
        let mut into = Vec::new();
        write_count(&mut into, count as usize);
        // Above 65,535 the Go program's answer is number 80 in `PARITY.md`:
        // the mark for two bytes and the count's lowest two bytes. The Rust
        // program writes such a count as Bitcoin does, on purpose.
        let wanted = match WRITTEN_AS_BITCOIN_WRITES
            .iter()
            .find(|(written_otherwise, _)| *written_otherwise == count)
        {
            Some((_, as_bitcoin_writes)) => {
                assert!(count > 65_535, "{count} is written the same by both");
                let lowest_two = (count as u16).to_le_bytes();
                assert_eq!(
                    text(case, "bytes"),
                    format!("fd{}", hex_lower(&lowest_two)),
                    "{count}: the Go program's answer"
                );
                mended += 1;
                *as_bitcoin_writes
            }
            None => {
                assert!(count <= 65_535, "{count} is not written as Bitcoin writes");
                text(case, "bytes")
            }
        };
        assert_eq!(hex_lower(&into), wanted, "{count}");
    }
    assert_eq!(mended, WRITTEN_AS_BITCOIN_WRITES.len());
}

/// The counts the Rust program writes otherwise than the Go program, as
/// Bitcoin writes them: the mark for four bytes, and the count in four
/// bytes, lowest first (number 80 in `PARITY.md`, mended in the Rust
/// program on Nikola's word). Worked out by hand: 65,536 is 0x00010000,
/// 65,537 is 0x00010001 and 70,000 is 0x00011170.
const WRITTEN_AS_BITCOIN_WRITES: [(i64, &str); 3] = [
    (65_536, "fe00000100"),
    (65_537, "fe01000100"),
    (70_000, "fe70110100"),
];

#[test]
fn a_message_is_written_and_read_as_the_go_program_does() {
    let answers = answers();
    let messages = list(&answers, "messages");
    assert_eq!(messages.len(), 7);
    for case in messages {
        assert_eq!(
            hex_lower(&bitcoin_message(
                text(case, "command"),
                &bytes(case, "payload")
            )),
            text(case, "bytes"),
            "{}",
            text(case, "command")
        );
    }
    let readings = list(&answers, "readings");
    assert_eq!(readings.len(), 18);
    for case in readings {
        let note = text(case, "note");
        let arrived = parts(case, "parts");
        let read = read_bitcoin_message(&mut arrived.as_slice());
        assert_eq!(fault(&read), text(case, "error"), "{note}");
        let (command, payload) = read.unwrap_or_default();
        assert_eq!(hex_lower(&command), text(case, "command"), "{note}");
        assert_eq!(
            payload.len() as i64,
            number(case, "payload_length"),
            "{note}"
        );
        assert_eq!(
            hex_lower(&payload[..payload.len().min(16)]),
            text(case, "payload_start"),
            "{note}"
        );
    }
}

#[test]
fn a_page_of_blocks_is_read_as_the_go_program_reads_it() {
    let answers = answers();
    let pages = list(&answers, "pages");
    assert_eq!(pages.len(), 58);
    for case in pages {
        let note = text(case, "note");
        let headers = headers_of_page(&bytes(case, "body"));
        assert_eq!(headers.is_some(), flag(case, "read"), "{note}");
        let headers: Vec<String> = headers
            .unwrap_or_default()
            .iter()
            .map(|raw| hex_lower(raw))
            .collect();
        let wanted: Vec<&str> = list(case, "headers")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(headers, wanted, "{note}");
    }
}

/// Sets the moment, the dice and the sum of a greeting to noughts: they
/// differ every time.
fn masked(mut wrote: Vec<u8>) -> Vec<u8> {
    if wrote.len() >= 24 + 80 && wrote[4..16].starts_with(b"version\0") {
        wrote[20..24].fill(0);
        wrote[24 + 12..24 + 20].fill(0);
        wrote[24 + 72..24 + 80].fill(0);
    }
    wrote
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// The computer whose second greeting the Rust program does not acknowledge
/// again, where the Go program does (number 80 in `PARITY.md`, mended in
/// the Rust program on Nikola's word).
const GREETED_TWICE: &str = "a greeting twice";

/// The computers whose reply of headers the Rust program does not take,
/// where the Go program takes headers out of it: one with bytes after its
/// last header, and one in which the count after each header is not nought
/// (number 80 in `PARITY.md`, mended likewise). Bitcoin's own nodes send
/// neither.
const REPLY_NOT_TAKEN: [&str; 2] = [
    "a count that says two where there are three",
    "a byte after each header that is not nought",
];

#[test]
fn a_computer_on_the_bitcoin_network_is_spoken_to_as_the_go_program_speaks() {
    let answers = answers();
    let peers = list(&answers, "peers");
    assert_eq!(peers.len(), 37);
    let mut replies_held = 0;
    let (mut greetings_mended, mut replies_mended) = (0, 0);
    for case in peers {
        let note = text(case, "note");
        let script = parts(case, "script");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("its address").to_string();
        let (heard, hears) = channel();
        // The computer takes the caller's greeting in before it sends
        // anything, sends what it was told to, sends no more, and goes on
        // listening: as the Go tool's does.
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                let _ = heard.send(Vec::new());
                return;
            };
            let mut greeting = vec![0u8; 24 + 101];
            let mut got = 0;
            while got < greeting.len() {
                match stream.read(&mut greeting[got..]) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => got += count,
                }
            }
            greeting.truncate(got);
            let _ = stream.write_all(&script);
            let _ = stream.shutdown(Shutdown::Write);
            let _ = stream.read_to_end(&mut greeting);
            let _ = heard.send(greeting);
        });
        let locator: Vec<[u8; 32]> = list(case, "locator")
            .iter()
            .map(|hash| {
                let raw = decode_hex(hash.as_str().unwrap_or("")).expect("hex");
                <[u8; 32]>::try_from(raw.as_slice()).expect("32 bytes")
            })
            .collect();
        let connected = BitcoinPeer::connect(&address, &Patience::default(), now());
        assert_eq!(fault(&connected), text(case, "connect"), "{note}");
        if let Ok(mut peer) = connected {
            let wanted = list(case, "replies");
            assert_eq!(wanted.len() as i64, number(case, "asks"), "{note}");
            for reply in wanted {
                let headers = peer.headers_after(&locator);
                // Here the Go program takes headers out of a reply the Rust
                // program does not take, on purpose: the Go program's
                // answer is number 80 in `PARITY.md`. The Rust program
                // says the reply cannot be read, as it says of a reply that
                // is too short.
                if REPLY_NOT_TAKEN.contains(&note) {
                    assert_eq!(text(reply, "error"), "", "{note}: the Go program's answer");
                    assert!(
                        number(reply, "count") > 0,
                        "{note}: the Go program's answer"
                    );
                    assert_eq!(
                        fault(&headers),
                        "a reply of headers that cannot be read",
                        "{note}"
                    );
                    replies_mended += 1;
                    replies_held += 1;
                    continue;
                }
                assert_eq!(fault(&headers), text(reply, "error"), "{note}");
                let headers = headers.unwrap_or_default();
                assert_eq!(headers.len() as i64, number(reply, "count"), "{note}");
                assert_eq!(
                    headers
                        .first()
                        .map(|raw| hex_lower(raw))
                        .unwrap_or_default(),
                    text(reply, "first"),
                    "{note}"
                );
                assert_eq!(
                    headers.last().map(|raw| hex_lower(raw)).unwrap_or_default(),
                    text(reply, "last"),
                    "{note}"
                );
                replies_held += 1;
            }
            // What was sent is given time to arrive before the line is cut.
            std::thread::sleep(Duration::from_millis(30));
            peer.close();
        }
        let wrote = hears
            .recv_timeout(Duration::from_secs(10))
            .expect("the computer's account of what it heard");
        // To a computer that greets twice the Go program sends two
        // acknowledgements, one after the other: number 80 in `PARITY.md`.
        // The Rust program sends one, on purpose, and everything else it
        // sends is the same.
        let mut go_wrote = text(case, "wrote").to_string();
        if note == GREETED_TWICE {
            let acknowledgement = hex_lower(&bitcoin_message("verack", &[]));
            let twice = acknowledgement.repeat(2);
            assert_eq!(
                go_wrote.matches(&twice).count(),
                1,
                "{note}: the Go program's answer"
            );
            go_wrote = go_wrote.replacen(&twice, &acknowledgement, 1);
            greetings_mended += 1;
        }
        assert_eq!(hex_lower(&masked(wrote)), go_wrote, "{note}");
    }
    assert_eq!(replies_held, 30);
    assert_eq!(
        (greetings_mended, replies_mended),
        (1, REPLY_NOT_TAKEN.len())
    );
}

// ---------------------------------------------------------------------------
// A follower, round by round
// ---------------------------------------------------------------------------

/// What stands in for the Bitcoin network and the explorers.
struct World {
    computer: String,
    listed: AtomicBool,
    finds: AtomicUsize,
    has_explorer: bool,
    /// What the explorer is to be asked, and what it answers.
    pages: Mutex<VecDeque<(String, i64, Vec<u8>)>>,
    /// What went otherwise than the Go program's round.
    wrong: Mutex<Vec<String>>,
}

const EXPLORER: &str = "http://explorer.test/api";

impl BitcoinSources for World {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        self.finds.fetch_add(1, Ordering::SeqCst);
        if self.listed.load(Ordering::SeqCst) {
            vec![self.computer.clone()]
        } else {
            Vec::new()
        }
    }

    fn explorers(&self) -> Vec<String> {
        if self.has_explorer {
            vec![EXPLORER.to_string()]
        } else {
            Vec::new()
        }
    }

    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        let next = self.pages.lock().unwrap().pop_front();
        let Some((path, status, body)) = next else {
            self.wrong.lock().unwrap().push(format!(
                "the explorer was asked for {url}, which the Go program did not ask"
            ));
            return None;
        };
        if url != format!("{EXPLORER}{path}") {
            self.wrong.lock().unwrap().push(format!(
                "the explorer was asked for {url}, where the Go program asked for {path}"
            ));
            return None;
        }
        if status != 200 {
            return None;
        }
        let kept = &body[..body.len().min(at_most as usize)];
        Some(trim_space_as_go(kept).to_vec())
    }
}

/// What a computer is to be asked, and the bytes it answers with.
type Exchanges = Arc<Mutex<VecDeque<(Vec<u8>, Vec<u8>)>>>;

/// One computer on the Bitcoin network, played here. It answers a greeting
/// as the Go tool's did, and each question for headers with the bytes the
/// Go tool's answered with, if the question is the one that was put there.
struct Computer {
    address: String,
    connections: Arc<AtomicUsize>,
    exchanges: Exchanges,
    wrong: Arc<Mutex<Vec<String>>>,
}

fn serve_computer(greeting_reply: Vec<u8>) -> Computer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let computer = Computer {
        address: listener.local_addr().expect("its address").to_string(),
        connections: Arc::new(AtomicUsize::new(0)),
        exchanges: Arc::new(Mutex::new(VecDeque::new())),
        wrong: Arc::new(Mutex::new(Vec::new())),
    };
    let (connections, exchanges, wrong) = (
        Arc::clone(&computer.connections),
        Arc::clone(&computer.exchanges),
        Arc::clone(&computer.wrong),
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            connections.fetch_add(1, Ordering::SeqCst);
            let (greeting_reply, exchanges, wrong) = (
                greeting_reply.clone(),
                Arc::clone(&exchanges),
                Arc::clone(&wrong),
            );
            std::thread::spawn(move || {
                let mut reading: TcpStream = stream.try_clone().expect("a second hold on the line");
                while let Ok((command, payload)) = read_bitcoin_message(&mut reading) {
                    match command.as_slice() {
                        b"version" => {
                            let _ = stream.write_all(&greeting_reply);
                        }
                        b"getheaders" => {
                            let next = exchanges.lock().unwrap().pop_front();
                            match next {
                                Some((asked, reply)) if asked == payload => {
                                    let _ = stream.write_all(&reply);
                                }
                                Some((asked, _)) => {
                                    wrong.lock().unwrap().push(format!(
                                        "the computer was asked {}, where the Go program asked {}",
                                        hex_lower(&payload),
                                        hex_lower(&asked)
                                    ));
                                    return;
                                }
                                None => {
                                    wrong.lock().unwrap().push(
                                        "the computer was asked once more than the Go program asked"
                                            .to_string(),
                                    );
                                    return;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    computer
}

/// The steps from which a script is no longer replayed: the script's name
/// and the step's note. From there the Rust follower moves over to the
/// explorer's branch where the Go program stays (number 78 in `PARITY.md`,
/// mended in the Rust program on Nikola's word).
const MENDED_FROM: [(&str, &str); 2] = [
    (
        "explorers alone, a page at a time",
        "the last three blocks replaced, with twenty-four more on them",
    ),
    (
        "an explorer on a branch that parts far below",
        "a branch from fifteen blocks down",
    ),
];

#[test]
fn a_follower_goes_round_by_round_as_the_go_program_does() {
    let answers = answers();
    let followers = list(&answers, "followers");
    assert_eq!(followers.len(), 10);
    let greeting_reply = bytes(&answers, "greeting_reply");
    let (mut steps_held, mut questions, mut pages_asked, mut mended) = (0, 0, 0, 0);
    for script in followers {
        let name = text(script, "name");
        let computer = serve_computer(greeting_reply.clone());
        let world = Arc::new(World {
            computer: computer.address.clone(),
            listed: AtomicBool::new(false),
            finds: AtomicUsize::new(0),
            has_explorer: flag(script, "has_explorer"),
            pages: Mutex::new(VecDeque::new()),
            wrong: Mutex::new(Vec::new()),
        });
        let setting = setting(
            &answers,
            number(script, "start_height"),
            text(script, "start_header"),
        );
        let follower =
            BitcoinFollower::new(number(script, "height"), &setting).expect("a follower");
        for step in list(script, "steps") {
            let note = format!("{name}: {}", text(step, "note"));
            // Where the explorer has gone over to a branch that does not
            // join what the node holds within one page, the Rust follower
            // does not do as the Go program does, on purpose: it moves
            // over, and asks for pages the Go program never asked for. The
            // rest of such a script is not replayed here; it is held by
            // `explorers_only.rs`, with every page the explorer serves.
            if MENDED_FROM.contains(&(name, text(step, "note"))) {
                mended += 1;
                break;
            }
            world
                .listed
                .store(flag(step, "computer_listed"), Ordering::SeqCst);
            for exchange in list(step, "computer") {
                computer
                    .exchanges
                    .lock()
                    .unwrap()
                    .push_back((bytes(exchange, "asked"), bytes(exchange, "reply")));
                questions += 1;
            }
            for asked in list(step, "explorer") {
                world.pages.lock().unwrap().push_back((
                    text(asked, "path").to_string(),
                    number(asked, "status"),
                    bytes(asked, "body"),
                ));
                pages_asked += 1;
            }
            match text(step, "act") {
                "advance" => {
                    follower.advance(world.as_ref());
                }
                "done" => {
                    follower.done();
                    std::thread::sleep(Duration::from_millis(30));
                }
                other => panic!("{note}: no such act as {other}"),
            }
            assert_eq!(*world.wrong.lock().unwrap(), Vec::<String>::new(), "{note}");
            assert_eq!(
                *computer.wrong.lock().unwrap(),
                Vec::<String>::new(),
                "{note}"
            );
            assert_eq!(
                world.pages.lock().unwrap().len(),
                0,
                "{note}: the Go program asked the explorer for more"
            );
            assert_eq!(
                computer.exchanges.lock().unwrap().len(),
                0,
                "{note}: the Go program asked the computer for more"
            );
            assert_eq!(follower.tip_height(), number(step, "tip"), "{note}");
            assert_eq!(follower.source().as_str(), text(step, "source"), "{note}");
            assert_eq!(
                follower.connected() as i64,
                number(step, "connected"),
                "{note}"
            );
            assert_eq!(
                follower.addresses_to_try().len() as i64,
                number(step, "to_try"),
                "{note}"
            );
            assert_eq!(
                world.finds.load(Ordering::SeqCst) as i64,
                number(step, "finds"),
                "{note}"
            );
            assert_eq!(
                computer.connections.load(Ordering::SeqCst) as i64,
                number(step, "connections"),
                "{note}"
            );
            for lookup in list(step, "lookups") {
                let header = follower.header_at(number(lookup, "height"));
                assert_eq!(header.is_some(), flag(lookup, "found"), "{note}");
                assert_eq!(header.unwrap_or_default(), text(lookup, "header"), "{note}");
            }
            steps_held += 1;
        }
        follower.done();
    }
    assert_eq!(
        mended,
        MENDED_FROM.len(),
        "the scripts left at a mended step"
    );
    assert_eq!((steps_held, questions, pages_asked), (44, 14, 131));
}

// ---------------------------------------------------------------------------
// One block, asked of several explorers at once
// ---------------------------------------------------------------------------

/// Explorers that answer only when they are let.
struct Gated {
    sources: Vec<Value>,
    let_answer: Mutex<Vec<bool>>,
    opened: Condvar,
}

impl BitcoinSources for Gated {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        (0..self.sources.len())
            .map(|place| format!("http://explorer{place}.test"))
            .collect()
    }

    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        let rest = url.strip_prefix("http://explorer")?;
        let (place, path) = rest.split_once(".test")?;
        let place: usize = place.parse().ok()?;
        let mut let_answer = self.let_answer.lock().unwrap();
        while !let_answer[place] {
            let_answer = self.opened.wait(let_answer).unwrap();
        }
        drop(let_answer);
        let source = &self.sources[place];
        let (status, body) = if path == "/blocks/tip/height" {
            (number(source, "tip_status"), text(source, "tip"))
        } else if path == "/block-height/812" {
            (number(source, "hash_status"), text(source, "hash"))
        } else if path.starts_with("/block/") && path.ends_with("/header") {
            (number(source, "header_status"), text(source, "header"))
        } else {
            (404, "not found")
        };
        if status != 200 {
            return None;
        }
        let body = body.as_bytes();
        Some(trim_space_as_go(&body[..body.len().min(at_most as usize)]).to_vec())
    }
}

/// The lookups in which one explorer gives a height too large for 64 bits,
/// and the height the Rust program then says Bitcoin has reached: the other
/// explorer's. The Go program takes the largest number there is (number 81
/// in `PARITY.md`, mended in the Rust program on Nikola's word). Such a
/// height is no answer here, also with a letter after its digits.
const HEIGHT_NOT_TAKEN: [(&str, i64); 2] = [
    ("a height too large for 64 bits", 812),
    ("a height too large for 64 bits with a letter after it", 811),
];

#[test]
fn a_header_is_taken_when_the_go_program_takes_it() {
    let answers = answers();
    let lookups = list(&answers, "lookups");
    assert_eq!(lookups.len(), 29);
    let easiest = number(&answers, "anchor_easiest_bits") as u32;
    let mut mended = 0;
    for case in lookups {
        let note = text(case, "note");
        let sources = list(case, "sources").to_vec();
        let gated = Arc::new(Gated {
            let_answer: Mutex::new(vec![false; sources.len()]),
            sources,
            opened: Condvar::new(),
        });
        let (settled, settles) = channel();
        let asked: Arc<dyn BitcoinSources> = gated.clone();
        let height = number(case, "height");
        std::thread::spawn(move || {
            let _ = settled.send(look_up_anchor(&asked, height, easiest));
        });
        let mut outcome = None;
        let mut settled_after = 0;
        if gated.sources.is_empty() {
            outcome = settles.recv_timeout(Duration::from_secs(10)).ok();
        }
        for (so_far, place) in list(case, "order").iter().enumerate() {
            gated.let_answer.lock().unwrap()[place.as_u64().expect("a place") as usize] = true;
            gated.opened.notify_all();
            if outcome.is_none() {
                outcome = settles.recv_timeout(Duration::from_millis(400)).ok();
                if outcome.is_some() {
                    settled_after = so_far + 1;
                }
            }
        }
        let (header, tip) = outcome
            .unwrap_or_else(|| panic!("{note}: not settled when every explorer had answered"));
        assert_eq!(
            settled_after as i64,
            number(case, "settled_after"),
            "{note}"
        );
        assert_eq!(header.is_some(), flag(case, "agreed"), "{note}");
        assert_eq!(header.unwrap_or_default(), text(case, "header"), "{note}");
        // Where an explorer gives a height too large for 64 bits, the Go
        // program's answer is number 81 in `PARITY.md`: the largest number
        // there is. The Rust program takes that explorer to have given no
        // height, on purpose. Whether a header is taken, which, and when
        // the matter is settled are the Go program's all the same.
        let wanted_tip = match HEIGHT_NOT_TAKEN.iter().find(|(name, _)| *name == note) {
            Some((_, of_the_other_explorer)) => {
                assert_eq!(
                    number(case, "tip"),
                    i64::MAX,
                    "{note}: the Go program's answer"
                );
                mended += 1;
                *of_the_other_explorer
            }
            None => number(case, "tip"),
        };
        assert_eq!(tip, wanted_tip, "{note}");
    }
    assert_eq!(mended, HEIGHT_NOT_TAKEN.len());
}
