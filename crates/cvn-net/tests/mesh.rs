//! Whole conversations between nodes, held to the Go program's answers.
//!
//! `vectors/mesh.json` is what the Go program did on real connections on
//! one machine: what it answered to each message that came down a
//! connection another node opened, and what it held afterwards; what it
//! said when it called another node with a block or a transfer, and for
//! how long it kept the call; and what it made of the list a hello is
//! answered with. The Rust code for a connection is put through the same
//! conversations here and must say the same things.
//!
//! What lies beyond networking is not the Go program's here: the chain is
//! a list of blocks, and what the node makes of a block or a transfer that
//! arrived is only noted. Where an answer of the Go program rests on that
//! (a transfer checked against its coins), the Go tool marked the step, and
//! only what came back down the connection is compared from there on.
//!
//! The calls are made in real time, as the Go program made them, so this
//! test takes about a minute.

use std::collections::HashSet;
use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction, decode_block_from_peer, decode_stored_block};
use cvn_net::chain::{Chain, Node};
use cvn_net::line::Line;
use cvn_net::mesh::{Mesh, wire_block_passes_the_first_look};
use cvn_net::own::OwnHosts;
use cvn_net::params::NetParams;
use cvn_net::standing::Standing;
use cvn_net::talk::{LIST_PRIVATE_MARK, PING_PRIVATE_MARK, PING_TEXT};
use cvn_net::wire::{FrameError, read_frame, send_frame};
use serde_json::Value;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/mesh.json");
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

fn shown(hex_text: &str) -> String {
    let bytes = unhex(hex_text);
    String::from_utf8_lossy(&bytes[..bytes.len().min(90)]).into_owned()
}

/// A frame with a signature of noughts.
fn unsigned_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(&[0u8; 32]);
    frame.extend_from_slice(payload);
    frame
}

/// The rest of the node, as far as these conversations go: a chain that is
/// a list of blocks, and a note of everything networking handed over.
struct TestNode {
    chain: Arc<Mutex<Vec<Block>>>,
    work: Vec<String>,
    private: bool,
    list: Vec<String>,
    /// The identifiers of the blocks the Go program found to carry bad
    /// work.
    bad_work: Mutex<HashSet<String>>,
    transfers: Mutex<usize>,
    answers_from: Mutex<Vec<String>>,
    answered: Mutex<Vec<(String, Vec<String>)>>,
}

impl TestNode {
    fn new(chain: &Arc<Mutex<Vec<Block>>>, work: &[String]) -> TestNode {
        TestNode {
            chain: chain.clone(),
            work: work.to_vec(),
            private: false,
            list: Vec::new(),
            bad_work: Mutex::default(),
            transfers: Mutex::default(),
            answers_from: Mutex::default(),
            answered: Mutex::default(),
        }
    }
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        let chain = self.chain.lock().expect("the chain");
        let newest = chain.last().expect("a chain has a first block");
        (newest.height, newest.hash.clone())
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        let chain = self.chain.lock().expect("the chain");
        usize::try_from(height)
            .ok()
            .and_then(|at| chain.get(at))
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
    fn block_arrived(&self, block: Block, _from: &str) {
        // A block that stands on the newest block is placed on it. Nothing
        // else is done with a block here.
        let mut chain = self.chain.lock().expect("the chain");
        let newest = chain.last().expect("a chain has a first block");
        if block.height == newest.height + 1 && block.prev_hash == newest.hash {
            chain.push(block);
        }
    }
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {
        *self.transfers.lock().expect("the count") += 1;
    }
    fn is_private(&self) -> bool {
        self.private
    }
    fn may_call(&self, _address: &str) -> bool {
        true
    }
    fn hello(&self) -> String {
        if self.private {
            format!("{PING_TEXT}{PING_PRIVATE_MARK}")
        } else {
            PING_TEXT.to_string()
        }
    }
    fn consider_calling_back(&self, _address: &str) {}
    fn peers_to_pass_on(&self, _heard_from: Vec<String>) -> Vec<String> {
        self.list.clone()
    }
    fn note_answer_from(&self, address: &str) {
        self.answers_from
            .lock()
            .expect("the list")
            .push(address.to_string());
    }
    fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.answered
            .lock()
            .expect("the list")
            .push((address.to_string(), listed.to_vec()));
    }
    fn is_trusted_address(&self, _address: &str) -> bool {
        false
    }
    fn remember_reachable_peer(&self, _address: &str) {}
    fn forget_cached_peer(&self, _address: &str) {}
}

fn mesh_of(node: TestNode, seeds: Vec<String>, name: &str) -> Arc<Mesh<TestNode>> {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds;
    let network = Network::named_as_go("devnet").expect("the development network");
    let mut mesh = Mesh::new(net, network, Arc::new(node), Standing::new(|_| false));
    mesh.instance_id = name.to_string();
    Arc::new(mesh)
}

/// What one "hear" of a call found.
#[derive(Debug, PartialEq)]
enum Heard {
    Message(String),
    Nothing,
    HungUp,
}

fn hear(conn: &mut TcpStream, millis: u64) -> Heard {
    conn.set_read_timeout(Some(Duration::from_millis(millis)))
        .expect("a time limit");
    match read_frame(conn) {
        Ok(frame) => Heard::Message(hex(&frame.payload)),
        Err(FrameError::Io(std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock, _)) => {
            Heard::Nothing
        }
        Err(_) => Heard::HungUp,
    }
}

#[test]
fn a_node_says_on_a_connection_what_the_go_program_says() {
    let answers = answers();
    let name = text(&answers, "name");
    let network = Network::named_as_go("devnet").expect("the development network");
    let mut differing: Vec<String> = Vec::new();
    let mut compared = 0;

    // The chain as the conversations begin. It is one chain for them all,
    // as it was for the Go program: a block placed in one conversation is
    // there in the next.
    let mut blocks = Vec::new();
    let mut work = Vec::new();
    for entry in list(&answers, "chain") {
        let written = text(entry, "block");
        blocks.push(decode_stored_block(written.as_bytes()).expect("a block of the chain"));
        work.push(text(entry, "work_through").to_string());
    }
    assert_eq!(blocks.len(), 6);
    let chain = Arc::new(Mutex::new(blocks));
    let tip_now =
        |chain: &Arc<Mutex<Vec<Block>>>| chain.lock().expect("the chain").len() as i64 - 1;

    // --- Conversations down a connection another node opened -------------
    for talk in list(&answers, "conversations") {
        let talk_name = text(talk, "name");
        let mut node = TestNode::new(&chain, &work);
        node.private = flag(talk, "private");
        node.list = texts(talk, "list");
        let mesh = mesh_of(node, texts(talk, "seeds"), name);
        if flag(talk, "from_one_of_this_machines_own_addresses") {
            // The Go tool wrote the loopback address into the node's table
            // of its own addresses by hand. A node never notes that address
            // itself, in either program. Here the node is one that was
            // given it to live at, which makes it the node's own.
            *mesh.own.lock().expect("own addresses") = OwnHosts::new("127.0.0.1");
        }
        let key = mesh.key.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let mut far = TcpStream::connect(listener.local_addr().expect("its address"))
            .expect("a connection to this machine");
        let (near, remote) = listener.accept().expect("the other end");
        let line = Line::open(near, &key);
        let served = {
            let (mesh, line) = (mesh.clone(), line.clone());
            std::thread::spawn(move || mesh.serve_inbound(line, remote, false))
        };
        let frames: Arc<Mutex<(Vec<String>, bool)>> = Arc::default();
        {
            let frames = frames.clone();
            let mut reader = far.try_clone().expect("a second handle");
            std::thread::spawn(move || {
                loop {
                    match read_frame(&mut reader) {
                        Ok(frame) => frames.lock().expect("frames").0.push(hex(&frame.payload)),
                        Err(_) => {
                            frames.lock().expect("frames").1 = true;
                            return;
                        }
                    }
                }
            });
        }

        let mut beyond = false;
        for (at, step) in list(talk, "steps").iter().enumerate() {
            let is_block = !text(step, "block").is_empty();
            let sent = if !text(step, "send").is_empty() {
                let payload = unhex(text(step, "send"));
                if is_block {
                    let body = payload
                        .strip_prefix(b"BLOCK_BROADCAST:")
                        .expect("a block message");
                    let block = decode_block_from_peer(body, &network).expect("a block");
                    compared += 1;
                    if wire_block_passes_the_first_look(&network, &block)
                        != flag(step, "passes_the_first_look")
                    {
                        differing.push(format!(
                            "{talk_name}, step {at}: the first look at {}",
                            text(step, "block")
                        ));
                    }
                    if flag(step, "carries_bad_work") {
                        mesh.node
                            .bad_work
                            .lock()
                            .expect("the list")
                            .insert(block.hash.clone());
                    }
                }
                send_frame(&far, &key, &payload);
                shown(text(step, "send"))
            } else if !text(step, "unsigned").is_empty() {
                let _ = far.write_all(&unsigned_frame(&unhex(text(step, "unsigned"))));
                format!("unsigned {}", shown(text(step, "unsigned")))
            } else if !text(step, "raw").is_empty() {
                let _ = far.write_all(&unhex(text(step, "raw")));
                format!("raw bytes {:?}", shown(text(step, "raw")))
            } else {
                // The Go tool's step with nothing to send sent nothing.
                "nothing sent".to_string()
            };
            std::thread::sleep(Duration::from_millis(if is_block { 400 } else { 150 }));
            beyond = beyond || flag(step, "beyond");

            let (replies, closed) = {
                let mut frames = frames.lock().expect("frames");
                (std::mem::take(&mut frames.0), frames.1)
            };
            let mut check = |what: &str, ours: String, theirs: String| {
                compared += 1;
                if ours != theirs {
                    differing.push(format!(
                        "{talk_name}, step {at} ({sent:.60}): {what}: Rust {ours:.200} Go {theirs:.200}"
                    ));
                }
            };
            let said = |replies: &[String]| -> String {
                replies
                    .iter()
                    .map(|reply| shown(reply))
                    .collect::<Vec<_>>()
                    .join(" | ")
            };
            let theirs = texts(step, "replies");
            if replies != theirs {
                check("what came back", said(&replies), said(&theirs));
            } else {
                check("what came back", String::new(), String::new());
            }
            check(
                "whether the connection was closed",
                closed.to_string(),
                flag(step, "closed").to_string(),
            );
            let (subscribed, identity, announces) = mesh.relay.noted_of(line.id());
            check(
                "subscribed",
                subscribed.to_string(),
                flag(step, "subscribed").to_string(),
            );
            check(
                "the name it gave",
                String::from_utf8_lossy(&identity).into_owned(),
                text(step, "identity").to_string(),
            );
            check(
                "understands announcements",
                announces.to_string(),
                flag(step, "announces").to_string(),
            );
            check(
                "answers questions",
                mesh.asks.answers_questions(line.id()).to_string(),
                flag(step, "answers").to_string(),
            );
            check(
                "heard from",
                format!("{:?}", mesh.heard_from()),
                format!("{:?}", texts(step, "heard")),
            );
            check(
                "the newest block",
                tip_now(&chain).to_string(),
                whole(step, "tip").to_string(),
            );
            // What the Go program holds against the address after a
            // transfer rests on its own check of the transfer.
            if !beyond {
                let faults = mesh
                    .standing
                    .lock()
                    .expect("standing")
                    .faults()
                    .get("127.0.0.1")
                    .copied()
                    .unwrap_or(0);
                check(
                    "faults counted",
                    faults.to_string(),
                    whole(step, "faults").to_string(),
                );
                check(
                    "refused",
                    mesh.is_refused("127.0.0.1").to_string(),
                    flag(step, "refused").to_string(),
                );
            }
        }
        if beyond {
            compared += 1;
            if *mesh.node.transfers.lock().expect("the count") == 0 {
                differing.push(format!(
                    "{talk_name}: the transfer was not handed to the node"
                ));
            }
        }
        // The far end hangs up, and the node stops serving the connection.
        let _ = far.shutdown(Shutdown::Both);
        let _ = served.join();
    }
    assert_eq!(list(&answers, "conversations").len(), 17);

    // --- Calls this node makes with a block or a transfer -----------------
    let newest = chain
        .lock()
        .expect("the chain")
        .last()
        .cloned()
        .expect("a block");
    assert_eq!(
        newest.height, 6,
        "the block placed in a conversation above should be the newest"
    );
    for call in list(&answers, "calls") {
        let call_name = text(call, "name");
        let mesh = mesh_of(TestNode::new(&chain, &work), Vec::new(), name);
        let key = mesh.key.clone();
        // As the Go tool did before its calls with an announcement.
        mesh.relay.remember_block_passed_on(
            &newest.hash,
            &format!("BLOCK_BROADCAST:{}", newest.to_json()),
        );
        let payload = String::from_utf8(unhex(text(call, "payload"))).expect("text");
        let announcement = String::from_utf8(unhex(text(call, "announcement"))).expect("text");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let address = listener.local_addr().expect("its address").to_string();
        let calling = std::thread::spawn(move || {
            let began = Instant::now();
            mesh.call_and_send(&address, &payload, &announcement);
            began.elapsed()
        });
        let (mut conn, _) = listener.accept().expect("the call");
        for (at, act) in list(call, "acts").iter().enumerate() {
            match text(act, "do") {
                "say" => {
                    send_frame(&conn, &key, &unhex(text(act, "text")));
                }
                "say unsigned" => {
                    let _ = conn.write_all(&unsigned_frame(&unhex(text(act, "text"))));
                }
                "hear" => {
                    let ours = hear(&mut conn, whole(act, "millis") as u64);
                    let theirs = if flag(act, "nothing") {
                        Heard::Nothing
                    } else if flag(act, "closed") {
                        Heard::HungUp
                    } else {
                        Heard::Message(text(act, "heard").to_string())
                    };
                    compared += 1;
                    if ours != theirs {
                        let show = |heard: &Heard| match heard {
                            Heard::Message(message) => shown(message),
                            other => format!("{other:?}"),
                        };
                        differing.push(format!(
                            "{call_name}, act {at}: Rust heard {:.120}, Go {:.120}",
                            show(&ours),
                            show(&theirs)
                        ));
                    }
                }
                other => panic!("{call_name}: no such act as {other:?}"),
            }
        }
        drop(conn);
        let lasted = calling.join().expect("the call").as_secs_f64().round() as i64;
        compared += 1;
        if lasted != whole(call, "seconds") {
            differing.push(format!(
                "{call_name}: the call lasted {lasted} seconds, Go's {}",
                whole(call, "seconds")
            ));
        }
    }
    assert_eq!(list(&answers, "calls").len(), 11);

    // --- What is made of the list a hello is answered with ----------------
    for case in list(&answers, "hellos") {
        let case_name = text(case, "name");
        let mut node = TestNode::new(&chain, &work);
        node.private = flag(case, "private");
        let mesh = mesh_of(node, Vec::new(), name);
        let key = mesh.key.clone();
        let answer = unhex(text(case, "answer"));
        let unsigned = flag(case, "unsigned");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let address = listener.local_addr().expect("its address").to_string();
        let answering = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("the call");
            conn.set_read_timeout(Some(Duration::from_secs(3)))
                .expect("a time limit");
            let hello = read_frame(&mut conn)
                .map(|frame| String::from_utf8_lossy(&frame.payload).into_owned())
                .unwrap_or_default();
            if answer.is_empty() {
                std::thread::sleep(Duration::from_millis(4500));
            } else if unsigned {
                let _ = conn.write_all(&unsigned_frame(&answer));
            } else {
                send_frame(&conn, &key, &answer);
            }
            std::thread::sleep(Duration::from_millis(100));
            hello
        });
        let listed = mesh.ask_peer(&address);
        let hello = answering.join().expect("the node that was called");
        let heard = mesh.heard_from().contains(&address);
        let passed_on = mesh
            .node
            .answered
            .lock()
            .expect("the list")
            .last()
            .is_some_and(|(_, listed)| {
                listed.first().map(|first| first.trim()) != Some(LIST_PRIVATE_MARK)
            });
        let ours = (
            listed.is_some(),
            listed.unwrap_or_default(),
            heard,
            passed_on,
            hello,
        );
        let theirs = (
            flag(case, "answered"),
            texts(case, "listed"),
            flag(case, "listed_as_heard_from"),
            flag(case, "may_be_passed_on"),
            text(case, "hello").to_string(),
        );
        compared += 5;
        if ours != theirs {
            differing.push(format!("{case_name}: Rust {ours:?}, Go {theirs:?}"));
        }
    }
    assert_eq!(list(&answers, "hellos").len(), 13);

    assert!(
        differing.is_empty(),
        "{} of {compared} answers about conversations differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
    assert_eq!(compared, ANSWERS_ABOUT_CONVERSATIONS);
}

/// How many answers the conversations, the calls and the hellos make.
const ANSWERS_ABOUT_CONVERSATIONS: usize = 863;
