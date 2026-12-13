//! Private and public nodes, and the connections a node keeps, held to the
//! Go program's answers.
//!
//! `vectors/uplink.json` is what the Go program did as a private and as a
//! public node: which of the two it took itself for, what it said of
//! itself, whom it trusted and might call, whom it passed on and whom it
//! called back; and what it said and held on connections it opened itself,
//! to a node played by the Go tool on this machine. The Rust code is put
//! through the same and must answer the same.
//!
//! The node the program calls listens at a port of its own, and for the
//! length of a conversation that port is the network's port for messages.
//! Wherever the port would stand in an answer, the file has `<port>`.
//!
//! The Go program reads the clock. Where time had to pass, its tool moved
//! the moments in its tables back; here the moment is handed in. What
//! happens exactly at a limit of time is not in the answers and is tried
//! by hand in `uplink_by_hand.rs`.
//!
//! The conversations wait in real time, as the Go program's did. They are
//! held one beside another, so the test takes as long as the longest of
//! them: about twenty seconds.

use std::collections::HashSet;
use std::io::Write;
use std::net::{Shutdown, TcpListener};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction, decode_block_from_peer, decode_stored_block};
use cvn_net::chain::{Chain, Node};
use cvn_net::hosts::split_host_port;
use cvn_net::known::{KnownNodes, gossip_address};
use cvn_net::mesh::{Mesh, wire_block_passes_the_first_look};
use cvn_net::moment::{MINUTE, Moment, SECOND};
use cvn_net::params::NetParams;
use cvn_net::private::{
    Neighbours, Privacy, list_asks_not_to_be_listed, ping_asks_not_to_be_listed, privacy_requested,
};
use cvn_net::standing::{Standing, never_refused_keys};
use cvn_net::wire::{read_frame, send_frame};
use serde_json::Value;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/uplink.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn whole(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Every answer that differs, and how many were compared.
#[derive(Default)]
struct Compared {
    differing: Vec<String>,
    count: usize,
}

impl Compared {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, what: String, rust: T, go: T) {
        self.count += 1;
        if rust != go {
            self.differing
                .push(format!("{what}: Rust {rust:?}, Go {go:?}"));
        }
    }

    fn end(self, what: &str, expected: usize) {
        assert!(
            self.differing.is_empty(),
            "{} of {} {what} differ:\n{}",
            self.differing.len(),
            self.count,
            self.differing.join("\n")
        );
        assert_eq!(self.count, expected, "how many {what} were compared");
    }
}

/// The settings of the development network with the seeds a case names.
fn net_with(seeds: Vec<String>) -> NetParams {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds;
    net
}

/// The nodes a node's owner named, as the Go program lists them when the
/// settings file names none: the seeds themselves, and then what was named
/// with `--connect`.
fn owner_named(net: &NetParams, connect: &[String]) -> Vec<String> {
    let mut named: Vec<String> = net
        .seed_hosts
        .iter()
        .map(|host| gossip_address(host, net.gossip_port))
        .collect();
    named.extend(connect.iter().cloned());
    named
}

/// A moment that is a whole second, for the tables to be handed.
fn noon() -> Moment {
    Moment::from_unix(1_800_000_000)
}

#[test]
fn a_node_is_private_or_public_as_the_go_program_decides() {
    let answers = answers();
    let mut compared = Compared::default();

    for case in list(&answers, "requested") {
        let args = texts(case, "args");
        let serves = flag(case, "serves_the_network");
        let what = format!("{args:?}, serves the network {serves}");
        let (private, refused) = match privacy_requested(&args, serves) {
            Ok(private) => (private, String::new()),
            Err(error) => (false, error.to_string()),
        };
        compared.check(format!("{what}: private"), private, flag(case, "private"));
        compared.check(
            format!("{what}: refused"),
            refused,
            text(case, "refused").to_string(),
        );
    }

    for case in list(&answers, "says") {
        let net = net_with(texts(case, "seeds"));
        let named = owner_named(&net, &texts(case, "named_with_connect"));
        let privacy = Privacy::new(net, "", named);
        privacy.set_private(flag(case, "private"), noon());
        privacy.set_serves(flag(case, "serves_the_network"));
        let what = format!(
            "private {}, serves {}, seeds {:?}, named {:?}",
            flag(case, "private"),
            flag(case, "serves_the_network"),
            texts(case, "seeds"),
            texts(case, "named_with_connect")
        );
        compared.check(
            format!("{what}: what it says of itself"),
            privacy.privacy_line(),
            text(case, "line").to_string(),
        );
        compared.check(
            format!("{what}: its hello"),
            privacy.peer_ping(),
            text(case, "hello").to_string(),
        );
        compared.check(
            format!("{what}: its list"),
            privacy.peers_to_pass_on(&[], noon()),
            texts(case, "list_with_nobody_heard_from"),
        );
        compared.check(
            format!("{what}: asks its router"),
            privacy.asks_its_router(),
            flag(case, "asks_its_router"),
        );
    }

    for case in list(&answers, "hellos") {
        let message = unhex(text(case, "text"));
        compared.check(
            format!("the hello {:?}", String::from_utf8_lossy(&message)),
            ping_asks_not_to_be_listed(&message),
            flag(case, "asks_not_to_be_listed"),
        );
    }
    for case in list(&answers, "lists") {
        let listed = texts(case, "list");
        compared.check(
            format!("the list {listed:?}"),
            list_asks_not_to_be_listed(&listed),
            flag(case, "asks_not_to_be_listed"),
        );
    }
    compared.end(
        "answers about what a node is and says",
        22 * 2 + 16 * 4 + 14 + 10,
    );
}

/// The addresses the Rust program does not trust where the Go program
/// does: the setting's name and the address. Each is written as a web
/// address and names a port that is neither of the network's two, on the
/// machine of a seed or of a node the owner named at another port. The Go
/// program reads the port only of an address written as a host and a port
/// (number 57 in `PARITY.md`); the Rust program reads both written forms
/// one way, on Nikola's word.
const NOT_TRUSTED_AT_ANOTHER_PORT: [(&str, &str); 6] = [
    ("two seeds by number", "http://198.51.100.7:9999/x"),
    (
        "a seed, and a node named with a port of its own",
        "http://198.51.100.7:9999/x",
    ),
    (
        "a seed, and a node named as a web address",
        "http://198.51.100.7:9999/x",
    ),
    (
        "a seed, and a node named as a web address",
        "http://203.0.113.9:4000",
    ),
    (
        "a seed, and a further download address of the network",
        "http://198.51.100.7:9999/x",
    ),
    ("no seed, and a node named", "http://203.0.113.9:4000"),
];

#[test]
fn a_node_trusts_and_may_call_whom_the_go_program_does() {
    let answers = answers();
    let mut compared = Compared::default();
    let mut mended = 0;
    for setting in list(&answers, "trust") {
        let name = text(setting, "name");
        let net = net_with(texts(setting, "seeds"));
        let privacy = Privacy::new(net, "", texts(setting, "owner_named"));
        compared.check(
            format!("{name}: has nodes it keeps to"),
            privacy.has_trusted_nodes(),
            flag(setting, "has_trusted_nodes"),
        );
        for case in list(setting, "cases") {
            let address = text(case, "address");
            let what = format!("{name}, {address:?}");
            // Where the Go program's answer is number 57, the Rust program
            // does not trust the address, and a private node may not call
            // it while its seeds answer. The other two answers of the case
            // are compared as recorded.
            let at_another_port = NOT_TRUSTED_AT_ANOTHER_PORT.contains(&(name, address));
            if at_another_port {
                mended += 1;
                assert!(
                    flag(case, "trusted") && flag(case, "a_private_node_may_call"),
                    "{what}: the Go program is recorded as trusting it"
                );
            }
            compared.check(
                format!("{what}: trusted"),
                privacy.is_trusted_address(address),
                flag(case, "trusted") && !at_another_port,
            );
            privacy.set_private(false, noon());
            compared.check(
                format!("{what}: a public node may call"),
                privacy.may_call(address, noon()),
                flag(case, "a_public_node_may_call"),
            );
            privacy.set_private(true, noon().plus(-10 * SECOND));
            compared.check(
                format!("{what}: a private node may call"),
                privacy.may_call(address, noon()),
                flag(case, "a_private_node_may_call") && !at_another_port,
            );
            privacy.count_seed_silence_from(noon().plus(-200 * SECOND));
            compared.check(
                format!("{what}: a private node may call when the seeds are quiet"),
                privacy.may_call(address, noon()),
                flag(case, "a_private_node_may_call_when_the_seeds_are_quiet"),
            );
            privacy.set_private(false, noon());
        }
    }
    compared.end("answers about whom a node trusts", 7 * (1 + 33 * 4));
    assert_eq!(mended, NOT_TRUSTED_AT_ANOTHER_PORT.len());
}

#[test]
fn a_node_passes_on_and_calls_back_whom_the_go_program_does() {
    let answers = answers();
    let mut compared = Compared::default();

    for case in list(&answers, "passed_on") {
        let name = text(case, "name");
        let net = net_with(texts(case, "seeds"));
        let named = owner_named(&net, &[]);
        let privacy = Privacy::new(net, "", named);
        privacy.set_private(flag(case, "private"), noon());
        let answered = case["answered_minutes_ago"]
            .as_object()
            .expect("who answered, and when");
        for (address, minutes) in answered {
            let minutes = minutes.as_i64().expect("minutes");
            privacy.note_peer_answered(address, noon().plus(-minutes * MINUTE));
        }
        compared.check(
            format!("{name}: the list"),
            privacy.peers_to_pass_on(&texts(case, "heard_from"), noon()),
            texts(case, "list"),
        );
    }

    let mut events = 0;
    for script in list(&answers, "calls_back") {
        let name = text(script, "name");
        let net = net_with(texts(script, "seeds"));
        let port = net.gossip_port.to_string();
        let privacy = Privacy::new(net, text(script, "listen_host"), Vec::new());
        privacy.set_private(flag(script, "private"), noon());
        let own: HashSet<String> = texts(script, "own_hosts").into_iter().collect();
        let is_own = |address: &str| {
            split_host_port(address)
                .is_some_and(|(host, at)| at == port.as_str() && own.contains(host))
        };
        let mut now = noon();
        let mut places = Vec::new();
        for (at, event) in list(script, "events").iter().enumerate() {
            events += 1;
            let mut called = false;
            match text(event, "do") {
                "hello" => {
                    let place = privacy.consider_calling_back(text(event, "address"), is_own, now);
                    called = place.is_some();
                    places.extend(place);
                }
                "minutes" => now = now.plus(whole(event, "minutes") * MINUTE),
                "answered" => privacy.note_peer_answered(text(event, "address"), now),
                "end" => places.clear(),
                other => panic!("{name}: no such event as {other:?}"),
            }
            let what = format!(
                "{name}, step {at} ({} {})",
                text(event, "do"),
                text(event, "address")
            );
            compared.check(format!("{what}: called"), called, flag(event, "called"));
            compared.check(
                format!("{what}: calls under way"),
                privacy.calls_back_under_way() as i64,
                whole(event, "calls_under_way"),
            );
        }
    }
    assert_eq!(events, 58, "the events of calling back");
    compared.end("answers about passing on and calling back", 9 + 58 * 2);
}

// ---------------------------------------------------------------------------
// Conversations on a connection the node opened
// ---------------------------------------------------------------------------

/// The rest of the node: the chain the Go program held, the Go program's
/// own verdict on which blocks carry bad work, and the node's own knowledge
/// of the nodes around it, which is the program's and not a stand-in.
struct TestNode {
    chain: Vec<Block>,
    work: Vec<String>,
    bad_work: Mutex<HashSet<String>>,
    neighbours: Neighbours,
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        let newest = self.chain.last().expect("a chain has a first block");
        (newest.height, newest.hash.clone())
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.chain.get(at))
            .cloned()
    }
    fn is_changing(&self) -> bool {
        false
    }
    fn work_through(&self, height: i64) -> String {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.work.get(at))
            .cloned()
            .unwrap_or_default()
    }
    fn held_still(&self, read: &mut dyn FnMut()) {
        read()
    }
}

impl Node for TestNode {
    fn block_carries_bad_work(&self, block: &Block) -> bool {
        self.bad_work
            .lock()
            .expect("the list")
            .contains(&block.hash)
    }
    fn block_arrived(&self, _block: Block, _from: &str) {}
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {}
    fn is_private(&self) -> bool {
        self.neighbours.is_private()
    }
    fn may_call(&self, address: &str) -> bool {
        self.neighbours.may_call(address)
    }
    fn hello(&self) -> String {
        self.neighbours.hello()
    }
    fn consider_calling_back(&self, address: &str) {
        self.neighbours.consider_calling_back(address)
    }
    fn peers_to_pass_on(&self, heard_from: Vec<String>) -> Vec<String> {
        self.neighbours.peers_to_pass_on(heard_from)
    }
    fn note_answer_from(&self, address: &str) {
        self.neighbours.note_answer_from(address)
    }
    fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.neighbours.note_peer_answered(address, listed)
    }
    fn is_trusted_address(&self, address: &str) -> bool {
        self.neighbours.is_trusted_address(address)
    }
    fn remember_reachable_peer(&self, address: &str) {
        self.neighbours.remember_reachable_peer(address)
    }
    fn forget_cached_peer(&self, address: &str) {
        self.neighbours.forget_cached_peer(address)
    }
}

/// Puts the port of this run where the file has `<port>`.
fn with_port(text: &[u8], port: u16) -> Vec<u8> {
    String::from_utf8_lossy(text)
        .replace("<port>", &port.to_string())
        .into_bytes()
}

/// Puts `<port>` where the port of this run stands.
fn without_port(text: &str, port: u16) -> String {
    text.replace(&format!(":{port}"), ":<port>")
}

/// A frame with a signature of noughts.
fn unsigned_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(&[0u8; 32]);
    frame.extend_from_slice(payload);
    frame
}

/// The steps at which the Rust program counts a point against the far end
/// of a connection it opened, where the Go program counts none: the
/// conversation's name and the step. At the first three a transfer or a
/// block cannot be read; at the last three a message is not signed. On a
/// connection another node opened both programs count a point for each
/// (number 55 in `PARITY.md`, mended in the Rust program on Nikola's word).
const POINTS_THE_GO_PROGRAM_DOES_NOT_COUNT: [(&str, usize); 6] = [
    (
        "messages that cannot be read count for nothing on a connection a node opened",
        1,
    ),
    (
        "messages that cannot be read count for nothing on a connection a node opened",
        2,
    ),
    (
        "messages that cannot be read count for nothing on a connection a node opened",
        4,
    ),
    (
        "a message that is not signed ends the connection, and a stranger is left alone for two minutes",
        1,
    ),
    (
        "a message that is not signed from a seed, which is left alone for twenty seconds",
        1,
    ),
    (
        "a message that is not signed after one that was: the address is not left alone",
        2,
    ),
];

/// One conversation, and every answer of it that differs.
fn hold_conversation(
    talk: &Value,
    name: &str,
    chain: &[Block],
    work: &[String],
    network: &Network,
) -> Compared {
    let talk_name = text(talk, "name");
    let mut compared = Compared::default();

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    let address = format!("127.0.0.1:{port}");
    let mut seeds = Vec::new();
    if flag(talk, "the_far_end_is_a_seed") {
        seeds.push("127.0.0.1".to_string());
    }
    if !text(talk, "another_seed").is_empty() {
        seeds.push(text(talk, "another_seed").to_string());
    }
    let mut net = net_with(seeds);
    net.gossip_port = port;

    let privacy = Privacy::new(net.clone(), "", owner_named(&net, &[]));
    let began = Moment::now();
    privacy.set_private(flag(talk, "private"), began);
    privacy.count_seed_silence_from(began.plus(-whole(talk, "seeds_quiet_for_seconds") * SECOND));
    let node = TestNode {
        chain: chain.to_vec(),
        work: work.to_vec(),
        bad_work: Mutex::default(),
        neighbours: Neighbours::new(privacy, KnownNodes::new()),
    };
    let never_refused = never_refused_keys(&net.seed_hosts, &[]);
    let standing = Standing::new(move |key| never_refused.contains(key));
    let mut mesh = Mesh::new(net, network.clone(), Arc::new(node), standing);
    mesh.instance_id = name.to_string();
    let mesh = Arc::new(mesh);
    mesh.node.neighbours.join(&mesh);
    let key = mesh.key.clone();

    // The address is noted as open, as the node's own round does it.
    let opened = mesh.uplinks.to_open(
        std::slice::from_ref(&address),
        |_| true,
        |_| false,
        Instant::now(),
    );
    assert_eq!(
        opened,
        std::slice::from_ref(&address),
        "{talk_name}: set-up"
    );
    let (ended, has_ended) = channel();
    let running = {
        let (mesh, address, name) = (mesh.clone(), address.clone(), name.to_string());
        std::thread::spawn(move || {
            mesh.run_uplink(&address, &name);
            let _ = ended.send(());
        })
    };
    let (mut far, _) = listener.accept().expect("the node calls");

    let mut steps = 0;
    // The points the Rust program has counted in this conversation that
    // the Go program does not count (number 55).
    let mut points_of_number_55 = 0;
    let mut ended_by_itself = false;
    if flag(talk, "the_far_end_says_nothing") {
        std::thread::sleep(Duration::from_millis(300));
        let _ = far.shutdown(Shutdown::Both);
    } else {
        let frames: Arc<Mutex<(Vec<String>, bool)>> = Arc::default();
        {
            let frames = frames.clone();
            let mut reading = far.try_clone().expect("a second handle");
            std::thread::spawn(move || {
                loop {
                    let _ = reading.set_read_timeout(Some(Duration::from_secs(120)));
                    match read_frame(&mut reading) {
                        Ok(frame) => {
                            let said = String::from_utf8_lossy(&frame.payload).into_owned();
                            frames
                                .lock()
                                .expect("the frames")
                                .0
                                .push(hex(without_port(&said, port).as_bytes()));
                        }
                        Err(_) => {
                            frames.lock().expect("the frames").1 = true;
                            return;
                        }
                    }
                }
            });
        }
        for (at, step) in list(talk, "steps").iter().enumerate() {
            steps += 1;
            if flag(step, "the_seeds_answer_again") {
                mesh.node
                    .neighbours
                    .privacy
                    .count_seed_silence_from(Moment::now());
            }
            let mut sent = String::from("(listening)");
            if !text(step, "send").is_empty() {
                let payload = with_port(&unhex(text(step, "send")), port);
                sent = String::from_utf8_lossy(&payload[..payload.len().min(70)]).into_owned();
                if !text(step, "block").is_empty() {
                    let body = payload
                        .strip_prefix(b"BLOCK_BROADCAST:")
                        .expect("a block message");
                    let block = decode_block_from_peer(body, network).expect("a block");
                    compared.check(
                        format!(
                            "{talk_name}, step {at}: the first look at {}",
                            text(step, "block")
                        ),
                        wire_block_passes_the_first_look(network, &block),
                        flag(step, "passes_the_first_look"),
                    );
                    if flag(step, "carries_bad_work") {
                        mesh.node
                            .bad_work
                            .lock()
                            .expect("the list")
                            .insert(block.hash.clone());
                    }
                }
                send_frame(&far, &key, &payload);
            } else if !text(step, "unsigned").is_empty() {
                let payload = unhex(text(step, "unsigned"));
                sent = format!("not signed: {}", String::from_utf8_lossy(&payload));
                let _ = far.write_all(&unsigned_frame(&payload));
            }
            std::thread::sleep(Duration::from_millis(whole(step, "millis") as u64));

            let what = |of: &str| format!("{talk_name}, step {at} ({sent}): {of}");
            let (heard, closed) = {
                let mut frames = frames.lock().expect("the frames");
                (std::mem::take(&mut frames.0), frames.1)
            };
            // The Go program says it understands "announce,ask". This one
            // says "place" as well, since 13 December 2026: it understands
            // being told that the far end has no place left to push blocks
            // to it (number 173 in `PARITY.md`). The Go program lets a
            // word it does not know pass.
            let go_says = hex(b"RELAY_FEATURES:announce,ask");
            let go_heard: Vec<String> = texts(step, "heard")
                .into_iter()
                .map(|message| {
                    if message == go_says {
                        hex(b"RELAY_FEATURES:announce,ask,place")
                    } else {
                        message
                    }
                })
                .collect();
            compared.check(what("what came up the connection"), heard, go_heard);
            compared.check(what("closed"), closed, flag(step, "closed"));
            compared.check(
                what("live"),
                mesh.uplinks.live_count() == 1,
                flag(step, "live"),
            );
            compared.check(
                what("taken for this node itself"),
                mesh.uplinks.is_self(&address),
                flag(step, "taken_for_this_node_itself"),
            );
            let (identity, announces) = match mesh.relay.uplink_lines().first() {
                Some(line) => {
                    let (_, identity, announces) = mesh.relay.noted_of(*line);
                    (String::from_utf8_lossy(&identity).into_owned(), announces)
                }
                None => (String::new(), false),
            };
            compared.check(
                what("the name the far end gave"),
                identity,
                text(step, "identity").to_string(),
            );
            compared.check(
                what("understands announcements"),
                announces,
                flag(step, "announces"),
            );
            compared.check(
                what("listed as heard from"),
                mesh.heard_from().contains(&address),
                flag(step, "listed_as_heard_from"),
            );
            compared.check(
                what("remembered"),
                !mesh
                    .node
                    .neighbours
                    .known
                    .lock()
                    .expect("known nodes")
                    .is_empty(),
                flag(step, "remembered"),
            );
            compared.check(
                what("may be passed on"),
                mesh.node
                    .neighbours
                    .privacy
                    .peer_has_answered(&address, Moment::now()),
                flag(step, "may_be_passed_on"),
            );
            let candidates: Vec<String> = mesh
                .uplinks
                .candidates()
                .iter()
                .map(|candidate| without_port(candidate, port))
                .collect();
            compared.check(what("nodes to call"), candidates, texts(step, "candidates"));
            let faults = mesh
                .standing
                .lock()
                .expect("standing")
                .faults()
                .get("127.0.0.1")
                .copied()
                .unwrap_or(0);
            // Everything else of the step is compared as recorded. The
            // count of faults is the Go program's, and one more for each
            // step so far at which only the Rust program counts a point.
            if POINTS_THE_GO_PROGRAM_DOES_NOT_COUNT.contains(&(talk_name, at)) {
                points_of_number_55 += 1;
            }
            compared.check(
                what("faults counted"),
                faults,
                whole(step, "faults") + points_of_number_55,
            );
            compared.check(
                what("refused"),
                mesh.is_refused("127.0.0.1"),
                flag(step, "refused"),
            );
            compared.check(
                what("blocks followed"),
                mesh.relay.followed_blocks(),
                texts(step, "blocks_followed"),
            );
        }
        ended_by_itself = has_ended.recv_timeout(Duration::from_millis(200)).is_ok();
        let _ = far.shutdown(Shutdown::Both);
    }
    running.join().expect("the connection ends");
    assert_eq!(steps, list(talk, "steps").len());
    assert_eq!(
        points_of_number_55,
        POINTS_THE_GO_PROGRAM_DOES_NOT_COUNT
            .iter()
            .filter(|(of, _)| *of == talk_name)
            .count() as i64,
        "{talk_name}: every step of number 55 was played"
    );

    compared.check(
        format!("{talk_name}: the node ended the connection"),
        ended_by_itself,
        flag(talk, "the_node_ended_the_connection"),
    );
    let said: Vec<String> = mesh
        .take_said()
        .iter()
        .map(|said| without_port(&said.to_string(), port))
        .filter(|said| said.contains("[RELAY]"))
        .collect();
    compared.check(
        format!("{talk_name}: what the owner was told"),
        said,
        texts(talk, "said"),
    );
    compared.check(
        format!("{talk_name}: still noted as open"),
        mesh.uplinks.open().contains(&address),
        flag(talk, "still_noted_as_open"),
    );
    let left_alone = mesh
        .uplinks
        .retry_not_until(&address)
        .map(|until| {
            until
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
        })
        .map_or(0, |left| (left / 10.0).round() as i64 * 10);
    // Where the Go program does not leave the address alone, the far end
    // had shown that it is a node of this network. Every conversation here
    // is over within two minutes, and the Rust program then leaves the
    // address alone like one that could not be called: two minutes for a
    // stranger, twenty seconds for a seed or a node the owner named. (This
    // is mended on purpose, on Nikola's word: number 58 in `PARITY.md`.
    // The Go program calls such an address again within ten seconds.)
    let go_left_alone = whole(talk, "left_alone_seconds");
    let expected = if go_left_alone == 0 {
        let trusted = cvn_net::chain::Node::is_trusted_address(&*mesh.node, &address);
        cvn_net::uplink::Uplinks::retry_wait(trusted).as_secs() as i64
    } else {
        go_left_alone
    };
    compared.check(
        format!("{talk_name}: left alone, in seconds"),
        left_alone,
        expected,
    );
    compared
}

#[test]
fn a_node_says_on_a_connection_it_opened_what_the_go_program_says() {
    let answers = answers();
    let name = text(&answers, "name");
    let network = Network::named_as_go("devnet").expect("the development network");
    let mut chain = Vec::new();
    let mut work = Vec::new();
    for entry in list(&answers, "chain") {
        let written = text(entry, "block");
        chain.push(decode_stored_block(written.as_bytes()).expect("a block of the chain"));
        work.push(text(entry, "work_through").to_string());
    }
    assert_eq!(chain.len(), 6);

    let talks = list(&answers, "conversations");
    assert_eq!(talks.len(), 18);
    let mut all = Compared::default();
    std::thread::scope(|scope| {
        let held: Vec<_> = talks
            .iter()
            .map(|talk| {
                let (chain, work, network) = (&chain, &work, &network);
                scope.spawn(move || hold_conversation(talk, name, chain, work, network))
            })
            .collect();
        for one in held {
            let one = one.join().expect("a conversation");
            all.count += one.count;
            all.differing.extend(one.differing);
        }
    });
    all.end("answers about connections a node opened", ANSWERS);
}

/// How many answers the conversations hold.
const ANSWERS: usize = 1078;
