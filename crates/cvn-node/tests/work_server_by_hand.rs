//! The work server, by hand: what the recorded conversations do not reach.
//!
//! `tests/work_server.rs` plays conversations recorded from the Go server.
//! Here each expected figure and sentence is worked out from the Go source
//! (`stratum.go` as a node that mines for itself runs it, with `poolAdmit`,
//! `poolRelease`, `poolNoteBadWork` and `poolStruckOut` of `pool.go`), and
//! the comment above each test names the Go function and the lines.
//!
//! None of these tests is about the proof of work itself, so the node is
//! handed an engine that stands in for RandomX: `Never` gives a hash that
//! never has the work, `Always` one that always has it. A test takes
//! milliseconds, not minutes.
//!
//! Nothing here leaves this machine. The tests of the limits on miners
//! that are not on this machine need another address of this machine
//! (`another_address_of_this_machine`); where there is none they say so and
//! pass.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_net::room::address_key;
use cvn_node::Clock;
use cvn_node::built_in_miner::MinerSwitches;
use cvn_node::work_server::{
    CONNECTIONS_PER_HOST, MINERS_AT_MOST, MinerLimits, WorkSaid, WorkServer, WorkSettings,
    address_form_description,
};
use serde_json::Value;
use support::{StandIn, TestNode, start_node_with, test_network};

// ---------------------------------------------------------------------------
// Sentences, built from their code points
// ---------------------------------------------------------------------------

fn character(code_point: u32) -> char {
    char::from_u32(code_point).expect("a character")
}

/// The pick sign and the sign that makes it a picture, which the Go program
/// writes before `[WORK SERVER]`.
fn pick() -> String {
    format!("{}{}", character(0x26cf), character(0xfe0f))
}

/// The warning sign and the sign that makes it a picture.
fn warning() -> String {
    format!("{}{}", character(0x26a0), character(0xfe0f))
}

// ---------------------------------------------------------------------------
// Engines and nodes
// ---------------------------------------------------------------------------

/// An engine that is no RandomX: no hash it gives has the work.
struct Never;

impl RandomX for Never {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0xff; 32])
    }
}

/// An engine that is no RandomX: every hash it gives has the work.
struct Always;

impl RandomX for Always {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0u8; 32])
    }
}

fn randomx_from_the_first_block(network: &mut Network) {
    network.pow_schedule = vec![PowEra {
        from_height: 1,
        algorithm: PowAlgorithm::RandomX,
        min_difficulty: 32,
        start_difficulty: 0,
    }];
    network.initial_difficulty = 32;
}

fn randomx_network() -> Network {
    test_network("devnet", randomx_from_the_first_block)
}

fn node_with(engine: Box<dyn RandomX + Send + Sync>) -> TestNode {
    start_node_with(randomx_network(), "cvn_devnet.db", engine, 1)
}

// ---------------------------------------------------------------------------
// A server on a node
// ---------------------------------------------------------------------------

type Said = Arc<Mutex<Vec<WorkSaid>>>;

/// A work server, serving on a listener of its own.
struct Served {
    node: TestNode,
    server: Arc<WorkServer>,
    switches: Arc<MinerSwitches>,
    said: Said,
    address: SocketAddr,
}

/// A server that is not yet listening, and what it shares.
fn server_on(
    node: &TestNode,
    settings: WorkSettings,
) -> (Arc<WorkServer>, Arc<MinerSwitches>, Said) {
    let switches = Arc::new(MinerSwitches::default());
    let said: Said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::clone(&switches),
        &common::test_address("the node"),
        settings,
        Box::new(move |what| heard.lock().unwrap().push(what)),
    );
    (server, switches, said)
}

impl Served {
    fn around(node: TestNode, bind: &str, settings: WorkSettings) -> Served {
        let (server, switches, said) = server_on(&node, settings);
        let listener = TcpListener::bind(bind).expect("a port on this machine");
        let address = listener.local_addr().expect("its address");
        let running = Arc::clone(&server);
        std::thread::spawn(move || running.serve(listener));
        Served {
            node,
            server,
            switches,
            said,
            address,
        }
    }

    /// Serves on 127.0.0.1 a node that has this engine.
    fn on_loopback(engine: Box<dyn RandomX + Send + Sync>, settings: WorkSettings) -> Served {
        Served::around(node_with(engine), "127.0.0.1:0", settings)
    }

    /// Serves on every address of this machine.
    fn on_every_address(engine: Box<dyn RandomX + Send + Sync>, settings: WorkSettings) -> Served {
        Served::around(node_with(engine), "0.0.0.0:0", settings)
    }

    /// Everything said so far, as printed.
    fn lines(&self) -> Vec<String> {
        self.said
            .lock()
            .unwrap()
            .iter()
            .map(|what| what.printed("00:00:00"))
            .collect()
    }

    fn has_said(&self, line: &str) -> bool {
        self.lines().iter().any(|said| said == line)
    }

    fn miners(&self) -> i32 {
        self.switches.external_miners.load(Ordering::SeqCst)
    }
}

fn until(what: impl Fn() -> bool, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    what()
}

fn free_port() -> i64 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    i64::from(listener.local_addr().expect("its address").port())
}

/// Another address of this machine, found without sending anything: a UDP
/// socket that is `connect`ed only names the way out, and its local address
/// is the address of this machine on that way. Nothing is sent. Nothing if
/// there is none, or if it is a loopback address; the test then says so.
fn another_address_of_this_machine(test: &str) -> Option<IpAddr> {
    let found = UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("192.0.2.1:9")?;
            socket.local_addr()
        })
        .map(|address| address.ip())
        .ok()
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified());
    if found.is_none() {
        eprintln!("skipped {test}: this machine has no address other than its loopback address");
    }
    found
}

// ---------------------------------------------------------------------------
// A miner
// ---------------------------------------------------------------------------

enum Heard {
    Line(Vec<u8>),
    Silence,
    Hung,
}

enum Reply {
    Answer(Value),
    Silence,
    Hung,
}

static NOTHING: Value = Value::Null;

impl Reply {
    fn value(&self) -> &Value {
        match self {
            Reply::Answer(value) => value,
            _ => &NOTHING,
        }
    }

    fn error(&self) -> Option<&str> {
        self.value().get("error")?.get("message")?.as_str()
    }

    fn result(&self) -> &Value {
        self.value().get("result").unwrap_or(&NOTHING)
    }

    fn status(&self) -> Option<&str> {
        self.result().get("status")?.as_str()
    }

    fn job_id(&self) -> String {
        self.result()["job"]["job_id"]
            .as_str()
            .expect("a job in the answer")
            .to_string()
    }

    fn is_hung(&self) -> bool {
        matches!(self, Reply::Hung)
    }
}

struct Miner {
    stream: TcpStream,
    held: Vec<u8>,
    pushed: Vec<Value>,
    next_id: i64,
}

impl Miner {
    fn connect(address: SocketAddr) -> Miner {
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))
            .expect("the work server accepts");
        let _ = stream.set_nodelay(true);
        Miner {
            stream,
            held: Vec::new(),
            pushed: Vec::new(),
            next_id: 0,
        }
    }

    fn send_raw(&mut self, bytes: &[u8]) {
        let _ = self.stream.write_all(bytes);
    }

    fn send_line(&mut self, text: &str) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(b'\n');
        self.send_raw(&bytes);
    }

    /// The next line, nothing if none comes in time, or the end if the
    /// server hung up.
    fn hear(&mut self, within: Duration) -> Heard {
        let end = Instant::now() + within;
        loop {
            if let Some(at) = self.held.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = self.held.drain(..=at).collect();
                line.pop();
                return Heard::Line(line);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || self.stream.set_read_timeout(Some(left)).is_err() {
                return Heard::Silence;
            }
            let mut piece = [0u8; 4096];
            match self.stream.read(&mut piece) {
                Ok(0) => return Heard::Hung,
                Ok(count) => self.held.extend_from_slice(&piece[..count]),
                Err(fault)
                    if matches!(
                        fault.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Heard::Silence;
                }
                Err(fault) if fault.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Heard::Hung,
            }
        }
    }

    /// The next answer, setting aside any work pushed in between.
    fn answer(&mut self, within: Duration) -> Reply {
        let end = Instant::now() + within;
        loop {
            match self.hear(end.saturating_duration_since(Instant::now())) {
                Heard::Line(line) => {
                    let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                        return Reply::Answer(Value::String(
                            String::from_utf8_lossy(&line).into_owned(),
                        ));
                    };
                    if value.get("method").and_then(Value::as_str) == Some("job") {
                        self.pushed.push(value);
                        continue;
                    }
                    return Reply::Answer(value);
                }
                Heard::Silence => return Reply::Silence,
                Heard::Hung => return Reply::Hung,
            }
        }
    }

    /// The next piece of work the server pushes, nothing if none comes in
    /// time.
    fn next_push(&mut self, within: Duration) -> Option<Value> {
        if !self.pushed.is_empty() {
            return Some(self.pushed.remove(0));
        }
        let end = Instant::now() + within;
        loop {
            match self.hear(end.saturating_duration_since(Instant::now())) {
                Heard::Line(line) => {
                    let value: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
                    if value.get("method").and_then(Value::as_str) == Some("job") {
                        return Some(value);
                    }
                }
                Heard::Silence | Heard::Hung => return None,
            }
        }
    }

    fn call(&mut self, method: &str, params: &str) -> Reply {
        self.next_id += 1;
        let line = format!(
            r#"{{"id":{},"jsonrpc":"2.0","method":"{method}","params":{params}}}"#,
            self.next_id
        );
        self.send_line(&line);
        self.answer(Duration::from_secs(6))
    }

    fn login(&mut self, address: &str) -> Reply {
        self.call("login", &login_params(address))
    }

    fn submit(&mut self, session: &str, job_id: &str, nonce: &str) -> Reply {
        self.call(
            "submit",
            &format!(r#"{{"id":"{session}","job_id":"{job_id}","nonce":"{nonce}"}}"#),
        )
    }

    fn keepalive(&mut self) -> Reply {
        self.call("keepalived", "{}")
    }
}

fn login_params(address: &str) -> String {
    format!(r#"{{"login":"{address}","pass":"x","agent":"test"}}"#)
}

fn login_line(address: &str) -> String {
    format!(
        r#"{{"id":1,"jsonrpc":"2.0","method":"login","params":{}}}"#,
        login_params(address)
    )
}

fn address_of(name: &str) -> String {
    common::test_address(name)
}

fn session_of(reply: &Reply) -> String {
    reply.result()["id"]
        .as_str()
        .expect("a session in the answer")
        .to_string()
}

// ---------------------------------------------------------------------------
// a. A request without its newline, and a connection that sends nothing
// ---------------------------------------------------------------------------

// Go: `handleStratumClient`, lines 408 to 414. A connection that has not
// logged in has `opened.Add(stratumLoginWithin)` as its read deadline. The
// request is read by `reader.ReadLine()`, which is `ReadSlice('\n')`: when
// the read fails (here: the deadline) with some bytes buffered, ReadLine
// hands those bytes back as a line and no error ("if len(line) == 0 { if err
// != nil { line = nil }; return }; err = nil"). So the login is read and
// answered at about 300 ms. Once logged in the deadline is ten minutes from
// the next loop, so the connection stays open.
#[test]
fn a_login_sent_without_its_newline_is_answered_when_the_time_for_reading_runs_out() {
    let served = Served::on_loopback(
        Box::new(Never),
        WorkSettings {
            login_within: Duration::from_millis(300),
            ..WorkSettings::default()
        },
    );
    let mut miner = Miner::connect(served.address);
    let began = Instant::now();
    miner.send_raw(login_line(&address_of("no newline")).as_bytes());
    let reply = miner.answer(Duration::from_secs(3));
    let waited = began.elapsed();
    assert_eq!(reply.status(), Some("OK"), "the login was not answered");
    assert!(reply.result()["job"]["job_id"].is_string());
    assert!(
        waited >= Duration::from_millis(250),
        "answered after {waited:?}, before the time for reading ran out"
    );
    assert!(
        waited < Duration::from_secs(2),
        "answered only after {waited:?}"
    );
    // The server answers the login and only then counts the miner, as the
    // Go server does, so the count may follow the answer by a moment.
    assert!(
        until(|| served.miners() == 1, Duration::from_secs(2)),
        "the miner that logged in was not counted"
    );
    // The connection stays open: it is under the ten-minute limit now.
    let again = miner.keepalive();
    assert_eq!(again.status(), Some("KEEPALIVED"));
}

// Go: the same lines. A connection that sends nothing has no bytes buffered,
// so ReadLine gives the error, and `if err != nil || isPrefix { return }`
// hangs up at the deadline, 300 ms after it opened.
#[test]
fn a_connection_that_sends_nothing_is_hung_up_on_when_the_time_for_logging_in_is_over() {
    let served = Served::on_loopback(
        Box::new(Never),
        WorkSettings {
            login_within: Duration::from_millis(300),
            ..WorkSettings::default()
        },
    );
    let mut miner = Miner::connect(served.address);
    let began = Instant::now();
    let heard = miner.hear(Duration::from_secs(3));
    let waited = began.elapsed();
    assert!(matches!(heard, Heard::Hung), "the server did not hang up");
    assert!(
        waited >= Duration::from_millis(250),
        "hung up on after {waited:?}, before the time was over"
    );
    assert!(
        waited < Duration::from_secs(2),
        "hung up on only after {waited:?}"
    );
    assert_eq!(served.miners(), 0);
}

// ---------------------------------------------------------------------------
// g. A miner that has logged in may be silent
// ---------------------------------------------------------------------------

// Go: lines 408 to 412. `if loggedIn { SetReadDeadline(now + stratumIdleTimeout)
// } else { SetReadDeadline(opened.Add(stratumLoginWithin)) }`. The login time
// is for a connection that has not logged in; one that has is given ten
// minutes of silence, however short the time for logging in is.
#[test]
fn a_miner_that_has_logged_in_is_not_hung_up_on_when_the_time_for_logging_in_is_over() {
    let served = Served::on_loopback(
        Box::new(Never),
        WorkSettings {
            login_within: Duration::from_millis(300),
            ..WorkSettings::default()
        },
    );
    let mut miner = Miner::connect(served.address);
    let login = miner.login(&address_of("quiet one"));
    assert_eq!(login.status(), Some("OK"));
    std::thread::sleep(Duration::from_millis(600));
    let reply = miner.keepalive();
    assert_eq!(reply.status(), Some("KEEPALIVED"));
    // The server answers the login and only then counts the miner, as the
    // Go server does, so the count may follow the answer by a moment.
    assert!(
        until(|| served.miners() == 1, Duration::from_secs(2)),
        "the miner that logged in was not counted"
    );
}

// ---------------------------------------------------------------------------
// b. A request's number is sent back byte for byte
// ---------------------------------------------------------------------------

// Go: `stratumRequest.ID` is a `json.RawMessage`, and `reply` puts it in a
// map that `json.Marshal` writes. `json.Unmarshal` does not look inside a
// string for text that is no UTF-8 (`checkValid` only refuses bytes below
// 0x20 there), and writing a RawMessage is `compact`, which copies each byte
// that is not `<`, `>`, `&` or the start of U+2028 and U+2029. The keys of
// the map are written in the order of the alphabet: error, id, jsonrpc,
// result (`stratum.go:262` and `:533`).
#[test]
fn a_request_number_with_bytes_that_are_no_text_is_sent_back_byte_for_byte() {
    let served = Served::on_loopback(Box::new(Never), WorkSettings::default());
    let mut miner = Miner::connect(served.address);
    miner.send_raw(b"{\"id\":\"a\xffb\",\"method\":\"keepalived\"}\n");
    let Heard::Line(line) = miner.hear(Duration::from_secs(3)) else {
        panic!("no answer to a request with bytes that are no text in its number");
    };
    let wanted: &[u8] = b"\"id\":\"a\xffb\"";
    assert!(
        line.windows(wanted.len()).any(|window| window == wanted),
        "the answer does not hold the number as it came: {line:?}"
    );
    assert_eq!(
        line,
        b"{\"error\":null,\"id\":\"a\xffb\",\"jsonrpc\":\"2.0\",\"result\":{\"status\":\"KEEPALIVED\"}}"
            .to_vec()
    );
}

// Go: the same RawMessage is compacted when it is written (`compact` takes
// out the blank space between tokens), so a number that is an array written
// with spaces comes back without them.
#[test]
fn a_request_number_that_is_a_list_comes_back_without_blank_space() {
    let served = Served::on_loopback(Box::new(Never), WorkSettings::default());
    let mut miner = Miner::connect(served.address);
    miner.send_raw(b"{\"id\": [1, 2 , {\"a\" : 3}], \"method\":\"keepalived\"}\n");
    let Heard::Line(line) = miner.hear(Duration::from_secs(3)) else {
        panic!("no answer");
    };
    assert_eq!(
        String::from_utf8_lossy(&line),
        r#"{"error":null,"id":[1,2,{"a":3}],"jsonrpc":"2.0","result":{"status":"KEEPALIVED"}}"#
    );
}

// ---------------------------------------------------------------------------
// c. The limits in a real conversation
// ---------------------------------------------------------------------------

// Go: `handleStratumClient` lines 375 to 381 and `poolAdmit`, `poolRelease`
// (`pool.go` 283 to 308). `limited := onPool || !isThisMachine(from)`: a
// caller from an address that is not loopback is limited. `poolAdmit` refuses
// when `poolConnections.byHost[host] >= poolConnectionsPerHost` (32), and
// the connection is closed by `defer conn.Close()` at once. A connection
// that ends runs `defer poolRelease(client.host)`, which gives its place
// back.
#[test]
fn thirty_two_connections_from_one_other_address_are_let_in_and_the_next_is_hung_up_on() {
    let Some(ip) = another_address_of_this_machine(
        "thirty_two_connections_from_one_other_address_are_let_in_and_the_next_is_hung_up_on",
    ) else {
        return;
    };
    assert_eq!(CONNECTIONS_PER_HOST, 32);
    let served = Served::on_every_address(Box::new(Never), WorkSettings::default());
    let target = SocketAddr::new(ip, served.address.port());
    let host = address_key(&ip.to_string());
    let mut held: Vec<Miner> = (0..32).map(|_| Miner::connect(target)).collect();
    assert!(
        until(
            || served.server.limits.held(&host) == (32, 32),
            Duration::from_secs(5)
        ),
        "the server counts {:?} connections, not 32",
        served.server.limits.held(&host)
    );
    // The thirty-third is hung up on at once.
    let began = Instant::now();
    let mut extra = Miner::connect(target);
    assert!(
        matches!(extra.hear(Duration::from_secs(3)), Heard::Hung),
        "the thirty-third connection was not hung up on"
    );
    assert!(began.elapsed() < Duration::from_secs(2));
    // Nobody else was hung up on, and the count did not move.
    for miner in &mut held {
        assert!(matches!(
            miner.hear(Duration::from_millis(15)),
            Heard::Silence
        ));
    }
    assert_eq!(served.server.limits.held(&host), (32, 32));
    // One leaves, and another is let in.
    drop(held.pop());
    assert!(
        until(
            || served.server.limits.held(&host) == (31, 31),
            Duration::from_secs(5)
        ),
        "a connection that left did not give its place back"
    );
    let mut another = Miner::connect(target);
    assert!(
        until(
            || served.server.limits.held(&host) == (32, 32),
            Duration::from_secs(5)
        ),
        "a place that was given back was not taken again"
    );
    assert!(matches!(
        another.hear(Duration::from_millis(300)),
        Heard::Silence
    ));
}

// Go: `handleStratumClient` lines 511 to 523. A "low difficulty share" from
// a limited caller goes to `poolNoteBadWork(client.host, now)`. With
// `poolStrikesAllowed` 3 the third makes `strikes.count >= 3`, so `till` is
// set and the function returns `now.Before(till)`: true. The server then
// says "Refusing <host> for a while: too many answers without the work."
// (line 520) and returns, which hangs up. `poolAdmit` then refuses the
// address by `poolStruckOut`. A caller on this machine is not limited.
#[test]
fn an_address_that_sends_three_answers_without_the_work_is_refused_for_a_while() {
    let Some(ip) = another_address_of_this_machine(
        "an_address_that_sends_three_answers_without_the_work_is_refused_for_a_while",
    ) else {
        return;
    };
    let settings = WorkSettings {
        strikes_allowed: 3,
        ..WorkSettings::default()
    };
    let served = Served::on_every_address(Box::new(Never), settings);
    let target = SocketAddr::new(ip, served.address.port());
    let host = address_key(&ip.to_string());
    let line = format!(
        "{} [WORK SERVER] Refusing {host} for a while: too many answers without the work.",
        pick()
    );
    let mut miner = Miner::connect(target);
    let login = miner.login(&address_of("far away"));
    assert_eq!(login.status(), Some("OK"));
    let (session, job) = (session_of(&login), login.job_id());
    for count in 1..=2 {
        let reply = miner.submit(&session, &job, "00000000");
        assert_eq!(reply.error(), Some("low difficulty share"), "nonce {count}");
    }
    assert!(!served.has_said(&line), "refused after two answers");
    // The third is answered, and then the server hangs up.
    let third = miner.submit(&session, &job, "00000000");
    assert_eq!(third.error(), Some("low difficulty share"));
    assert!(matches!(miner.hear(Duration::from_secs(3)), Heard::Hung));
    assert!(
        until(|| served.has_said(&line), Duration::from_secs(3)),
        "the server said {:?}",
        served.lines()
    );
    assert!(
        served
            .said
            .lock()
            .unwrap()
            .contains(&WorkSaid::Noted(line.clone())),
        "the line is for the log only"
    );
    assert!(
        served
            .server
            .limits
            .struck_out(&host, served.node.clock.instant())
    );
    // A new connection from that address is hung up on at once.
    let began = Instant::now();
    let mut again = Miner::connect(target);
    assert!(matches!(again.hear(Duration::from_secs(3)), Heard::Hung));
    assert!(began.elapsed() < Duration::from_secs(2));
    // A miner on 127.0.0.1 is still served.
    let mut near = Miner::connect(SocketAddr::new(
        IpAddr::from([127, 0, 0, 1]),
        served.address.port(),
    ));
    assert_eq!(near.login(&address_of("near")).status(), Some("OK"));
}

// Go: the same lines with `limited` false (`isThisMachine("127.0.0.1")`):
// `if limited && poolNoteBadWork(...)` is never asked, so only
// `client.badWork` counts, and it disconnects at `stratumBadWorkLimit` (30).
// Three answers without the work change nothing.
#[test]
fn on_this_machine_three_answers_without_the_work_do_not_get_a_miner_refused() {
    let settings = WorkSettings {
        strikes_allowed: 3,
        ..WorkSettings::default()
    };
    let served = Served::on_loopback(Box::new(Never), settings);
    let mut miner = Miner::connect(served.address);
    let login = miner.login(&address_of("near"));
    let (session, job) = (session_of(&login), login.job_id());
    for count in 1..=3 {
        let reply = miner.submit(&session, &job, "00000000");
        assert_eq!(reply.error(), Some("low difficulty share"), "nonce {count}");
    }
    assert_eq!(miner.keepalive().status(), Some("KEEPALIVED"));
    assert!(
        !served
            .lines()
            .iter()
            .any(|line| line.contains("Refusing") || line.contains("Disconnecting")),
        "said {:?}",
        served.lines()
    );
    let mut other = Miner::connect(served.address);
    assert_eq!(other.login(&address_of("near too")).status(), Some("OK"));
}

// ---------------------------------------------------------------------------
// d. The node is catching up
// ---------------------------------------------------------------------------

// Go: `buildStratumJobDivided` line 183 (`IsSyncingActive == 1` gives no
// work), `handleStratumClient` lines 466 to 470 (no job: the error "the node
// is not ready to hand out work yet", then return), `submit` lines 606 to
// 608 (the first thing: "stale job: the node is catching up with the
// network"), and line 511 (only `stratumBadWork` counts as an answer without
// the work, so this answer is not counted: thirty of them do not disconnect
// the miner).
//
// The state is brought about as `a_worker_stands_by_while_a_pass_is_changing_
// the_chain` (tests/miner_by_hand.rs) does it: a node that is behind a seed
// runs a real pass, and the seed's second answer waits while this test talks
// to the work server. The pass waits for that answer, so the node is
// changing the chain for as long as the test needs.
#[test]
fn while_the_node_is_catching_up_no_work_is_handed_out_and_no_answer_is_counted() {
    let mut shadow = common::start_test_chain_with("devnet", randomx_from_the_first_block);
    shadow.use_engine(Box::new(Always));
    let node = start_node_with(
        shadow.network().clone(),
        "cvn_devnet.db",
        Box::new(Always),
        1,
    );
    let mut mined = node::Mined { node, shadow };
    let full = mined.build_test_chain(12);
    mined.roll_back_to(5);
    let peer = StandIn::honest("seed", &full);
    mined.as_only_seed(&peer);
    // One block in each answer, so that there are many requests.
    *peer.batch_size.lock().unwrap() = 1;
    mined
        .node
        .clock
        .set_unix(full.last().expect("a chain").timestamp + 30);
    let node::Mined { node, .. } = mined;
    let served = Served::around(node, "127.0.0.1:0", WorkSettings::default());
    let keeper = Arc::clone(&served.node.keeper);

    // A miner logs in while the node is not yet changing its chain.
    let mut first = Miner::connect(served.address);
    let login = first.login(&address_of("already in"));
    assert_eq!(login.status(), Some("OK"));
    let (session, job) = (session_of(&login), login.job_id());
    let first = Arc::new(Mutex::new(first));

    struct Caught {
        changing: bool,
        refused: Option<String>,
        hung_up_on: bool,
        answers: Vec<Option<String>>,
        keepalive: Option<String>,
        miners: i32,
    }
    let caught: Arc<Mutex<Option<Caught>>> = Arc::new(Mutex::new(None));
    {
        let (weak, first, caught, switches) = (
            Arc::downgrade(&keeper),
            Arc::clone(&first),
            Arc::clone(&caught),
            Arc::clone(&served.switches),
        );
        let target = served.address;
        peer.on_request(move |path, nth| {
            if path == "/blocks/batch" && nth == 2 {
                let keeper = weak.upgrade().expect("the node");
                let changing = keeper.is_changing();
                // A new miner cannot log in.
                let mut newcomer = Miner::connect(target);
                let refused = newcomer
                    .login(&address_of("newcomer"))
                    .error()
                    .map(str::to_string);
                let hung_up_on = newcomer.answer(Duration::from_secs(2)).is_hung();
                // A miner that is in sends more than thirty nonces.
                let mut miner = first.lock().unwrap();
                let answers = (0..35)
                    .map(|_| {
                        miner
                            .submit(&session, &job, "00000000")
                            .error()
                            .map(str::to_string)
                    })
                    .collect();
                let keepalive = miner.keepalive().status().map(str::to_string);
                *caught.lock().unwrap() = Some(Caught {
                    changing,
                    refused,
                    hung_up_on,
                    answers,
                    keepalive,
                    miners: switches.external_miners.load(Ordering::SeqCst),
                });
            }
        });
    }
    assert!(keeper.run_one_pass());
    let caught = caught.lock().unwrap();
    let caught = caught.as_ref().expect("the hook ran");
    assert!(caught.changing, "the node was not changing its chain");
    assert_eq!(
        caught.refused.as_deref(),
        Some("the node is not ready to hand out work yet")
    );
    assert!(caught.hung_up_on, "a refused login was not hung up on");
    assert_eq!(caught.answers.len(), 35);
    for (number, answer) in caught.answers.iter().enumerate() {
        assert_eq!(
            answer.as_deref(),
            Some("stale job: the node is catching up with the network"),
            "nonce {}",
            number + 1
        );
    }
    assert_eq!(
        caught.keepalive.as_deref(),
        Some("KEEPALIVED"),
        "the miner that sent the nonces was disconnected"
    );
    assert_eq!(caught.miners, 1, "the refused login was counted");
    assert!(!keeper.is_changing());
    assert_eq!(keeper.height(), 12);
}

// ---------------------------------------------------------------------------
// e. Work is pushed when the newest block changes
// ---------------------------------------------------------------------------

// Go: `pushJobs` (lines 557 to 595): every `stratumTipPoll` (250 ms) the tip
// is read, and `tipHash != lastTip` builds a new job and sends it as
// `{"jsonrpc":"2.0","method":"job","params":...}` (line 591).
#[test]
fn work_is_pushed_within_a_second_of_a_block_being_stored() {
    let served = Served::on_loopback(Box::new(Always), WorkSettings::default());
    let mut watcher = Miner::connect(served.address);
    let first = watcher.login(&address_of("the watcher"));
    assert_eq!(first.status(), Some("OK"));
    let first_job = first.job_id();
    assert_eq!(first.result()["job"]["height"], 1);
    let mut finder = Miner::connect(served.address);
    let login = finder.login(&address_of("the finder"));
    let found = finder.submit(&session_of(&login), &login.job_id(), "00000000");
    assert_eq!(
        found.status(),
        Some("OK"),
        "the nonce was refused: {:?}",
        found.error()
    );
    assert_eq!(served.node.keeper.height(), 1);
    let stored = Instant::now();
    let push = watcher
        .next_push(Duration::from_secs(3))
        .expect("no work was pushed");
    let waited = stored.elapsed();
    assert!(
        waited < Duration::from_secs(1),
        "the work came {waited:?} after the block was stored"
    );
    assert_eq!(push["jsonrpc"], "2.0");
    assert_eq!(push["method"], "job");
    assert_eq!(push["params"]["height"], 2);
    assert_ne!(push["params"]["job_id"].as_str(), Some(first_job.as_str()));
}

// ---------------------------------------------------------------------------
// f. Work is pushed again after fifteen seconds
// ---------------------------------------------------------------------------

// Go: `stratumJobRefresh = 15 * time.Second` and line 583: `if tipHash ==
// lastTip && time.Since(lastSent) < stratumJobRefresh && !retargeted {
// continue }`. With no new block, the next job is built and pushed at the
// first tick after fifteen seconds. Each job has a new serial, so a new job
// id, on top of the same tip, so the same height. Takes about 16 seconds.
#[test]
fn work_is_pushed_again_after_fifteen_seconds_with_no_new_block() {
    let served = Served::on_loopback(Box::new(Never), WorkSettings::default());
    let mut miner = Miner::connect(served.address);
    let login = miner.login(&address_of("patient"));
    assert_eq!(login.status(), Some("OK"));
    let first_job = login.job_id();
    let height = login.result()["job"]["height"].clone();
    let began = Instant::now();
    let push = miner
        .next_push(Duration::from_secs(17))
        .expect("no work was pushed in 17 seconds");
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_secs(14) && waited <= Duration::from_secs(17),
        "the work was pushed after {waited:?}"
    );
    assert_eq!(push["method"], "job");
    assert_eq!(push["params"]["height"], height);
    let id = push["params"]["job_id"].as_str().expect("a job id");
    assert_ne!(id, first_job);
    assert_eq!(served.node.keeper.height(), 0);
}

// ---------------------------------------------------------------------------
// h. Starting the server
// ---------------------------------------------------------------------------

// Go: `StartMiningWorkServer`, line 110: `if Params.StratumPort <= 0 ||
// !networkUsesRandomX() { return "" }`, before anything is said.
#[test]
fn a_network_that_does_not_mine_with_randomx_starts_no_work_server_and_says_nothing() {
    let network = test_network("devnet", |network| network.pow_schedule.clear());
    let node = start_node_with(network, "cvn_devnet.db", Box::new(Never), 1);
    let (server, _, said) = server_on(&node, WorkSettings::default());
    let port = free_port();
    assert_eq!(server.start(port, &[]), None);
    assert!(said.lock().unwrap().is_empty());
    // Nothing listens on the port.
    assert!(TcpListener::bind(("127.0.0.1", u16::try_from(port).unwrap())).is_ok());
}

#[test]
fn a_port_of_nought_or_below_starts_no_work_server_and_says_nothing() {
    let node = node_with(Box::new(Never));
    let (server, _, said) = server_on(&node, WorkSettings::default());
    assert_eq!(server.start(0, &[]), None);
    assert_eq!(server.start(-1, &[]), None);
    assert_eq!(server.start(-28083, &[]), None);
    assert!(said.lock().unwrap().is_empty());
}

// Go: lines 113 and 123 to 133. The host is 127.0.0.1; the sentence is
// "(pick sign) [WORK SERVER] External miners can connect to %s." with
// `listener.Addr()`, which is `127.0.0.1:PORT`.
#[test]
fn on_a_randomx_network_the_work_server_listens_on_this_machine_and_says_so() {
    let node = node_with(Box::new(Never));
    let (server, _, said) = server_on(&node, WorkSettings::default());
    let port = free_port();
    let address = server.start(port, &[]).expect("the server started");
    assert_eq!(address, format!("127.0.0.1:{port}").parse().unwrap());
    assert_eq!(
        *said.lock().unwrap(),
        vec![WorkSaid::Announced(format!(
            "{} [WORK SERVER] External miners can connect to 127.0.0.1:{port}.",
            pick()
        ))]
    );
    let mut miner = Miner::connect(address);
    assert_eq!(miner.login(&address_of("at home")).status(), Some("OK"));
    // Another address of this machine is not listened on.
    if let Some(ip) = another_address_of_this_machine(
        "on_a_randomx_network_the_work_server_listens_on_this_machine_and_says_so (other address)",
    ) {
        let other = SocketAddr::new(ip, address.port());
        assert!(
            TcpStream::connect_timeout(&other, Duration::from_secs(2)).is_err(),
            "the work server listens on {ip} as well"
        );
    }
}

// Go: lines 118 to 122. `--mining-listen ADDRESS` in `os.Args` replaces the
// host, the last one winning; one with nothing after it (`i+1 < len`) is
// ignored. `listener.Addr()` of a listener on 0.0.0.0 is `0.0.0.0:PORT`.
#[test]
fn with_mining_listen_the_work_server_listens_on_every_address() {
    let node = node_with(Box::new(Never));
    let (server, _, said) = server_on(&node, WorkSettings::default());
    let port = free_port();
    let args: Vec<String> = ["cvn", "--mining-listen", "0.0.0.0"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let address = server.start(port, &args).expect("the server started");
    assert_eq!(address, format!("0.0.0.0:{port}").parse().unwrap());
    assert_eq!(
        *said.lock().unwrap(),
        vec![WorkSaid::Announced(format!(
            "{} [WORK SERVER] External miners can connect to 0.0.0.0:{port}.",
            pick()
        ))]
    );
    let mut near = Miner::connect(SocketAddr::new(
        IpAddr::from([127, 0, 0, 1]),
        address.port(),
    ));
    assert_eq!(near.login(&address_of("at home")).status(), Some("OK"));
    if let Some(ip) = another_address_of_this_machine(
        "with_mining_listen_the_work_server_listens_on_every_address (other address)",
    ) {
        let mut far = Miner::connect(SocketAddr::new(ip, address.port()));
        assert_eq!(far.login(&address_of("far away")).status(), Some("OK"));
    }
}

#[test]
fn the_last_mining_listen_wins_and_one_with_nothing_after_it_is_ignored() {
    let node = node_with(Box::new(Never));
    let (server, _, _) = server_on(&node, WorkSettings::default());
    let port = free_port();
    let args: Vec<String> = [
        "cvn",
        "--mining-listen",
        "999.1.1.1",
        "--mining-listen",
        "0.0.0.0",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let address = server.start(port, &args).expect("the last one was used");
    assert!(address.ip().is_unspecified());
    let other = node_with(Box::new(Never));
    let (server, _, _) = server_on(&other, WorkSettings::default());
    let port = free_port();
    let args: Vec<String> = ["cvn", "--mining-listen"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let address = server.start(port, &args).expect("the server started");
    assert_eq!(address, format!("127.0.0.1:{port}").parse().unwrap());
}

// Go: `--mining-listen ""` gives `net.Listen("tcp", ":PORT")`, which Go's
// library takes to mean every address of the machine.
#[test]
fn a_work_server_told_to_listen_at_no_address_listens_at_every_one() {
    let node = node_with(Box::new(Never));
    let (server, _, said) = server_on(&node, WorkSettings::default());
    let port = free_port();
    let args: Vec<String> = ["cvn", "--mining-listen", ""]
        .iter()
        .map(ToString::to_string)
        .collect();
    let address = server
        .start(port, &args)
        .unwrap_or_else(|| panic!("not started: {:?}", said.lock().unwrap()));
    assert!(address.ip().is_unspecified(), "listens at {address}");
    let port = u16::try_from(port).expect("a port");
    assert_eq!(address.port(), port);
    assert!(
        TcpStream::connect(("127.0.0.1", port)).is_ok(),
        "this machine's own address does not reach it"
    );
}

// Go: line 125. A failed listen is announced (not only logged) as "(warning sign) [WORK
// SERVER] Could not listen on port %d: %v" and "" is returned, with nothing
// said of connecting.
#[test]
fn when_the_port_is_taken_the_work_server_says_so_and_starts_nothing() {
    let node = node_with(Box::new(Never));
    let (server, _, said) = server_on(&node, WorkSettings::default());
    let holder = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = i64::from(holder.local_addr().unwrap().port());
    assert_eq!(server.start(port, &[]), None);
    let said = said.lock().unwrap();
    assert_eq!(said.len(), 1, "said {said:?}");
    let WorkSaid::Announced(line) = &said[0] else {
        panic!("not announced: {said:?}");
    };
    // The reason is worded as Go's library words it: where it would have
    // listened, then the system's own sentence, without the number Rust's
    // library adds.
    let beginning = format!(
        "{} [WORK SERVER] Could not listen on port {port}: listen tcp 127.0.0.1:{port}: bind: ",
        warning()
    );
    assert!(line.starts_with(&beginning), "said {line:?}");
    assert!(
        line.len() > beginning.len() && !line.contains("os error"),
        "said {line:?}"
    );
}

// ---------------------------------------------------------------------------
// i. The limits at their edges
// ---------------------------------------------------------------------------

fn counted(allowed: usize, over_seconds: u64, out_seconds: u64) -> WorkSettings {
    WorkSettings {
        strikes_allowed: allowed,
        strikes_over: Duration::from_secs(over_seconds),
        strikeout_for: Duration::from_secs(out_seconds),
        ..WorkSettings::default()
    }
}

fn seconds(base: Instant, seconds: u64) -> Instant {
    base + Duration::from_secs(seconds)
}

// Go: `poolNoteBadWork` and `poolStruckOut` return `now.Before(till)`, so a
// host is refused until the very moment `till`, and not at it. `poolAdmit`
// refuses a struck-out host first, and a host that is admitted holds a place.
#[test]
fn a_host_is_refused_while_struck_out_and_admitted_again_when_the_strike_out_ends() {
    let limits = MinerLimits::default();
    let settings = counted(2, 600, 600);
    let base = Instant::now();
    assert!(!limits.note_bad_work("h", base, &settings));
    assert!(!limits.struck_out("h", base));
    // The second reaches poolStrikesAllowed: till is base + 600 s.
    assert!(limits.note_bad_work("h", base, &settings));
    assert!(limits.struck_out("h", base));
    assert!(limits.struck_out("h", base + Duration::from_millis(599_999)));
    assert!(!limits.struck_out("h", seconds(base, 600)));
    assert!(!limits.admit("h", seconds(base, 599)));
    assert_eq!(limits.held("h"), (0, 0));
    assert!(limits.admit("h", seconds(base, 600)));
    assert_eq!(limits.held("h"), (1, 1));
    // Another host was never struck.
    assert!(limits.admit("other", base));
    assert!(!limits.struck_out("other", base));
    // A third answer inside the span counts again and moves till on.
    assert!(limits.note_bad_work("h", seconds(base, 1), &settings));
    assert!(limits.struck_out("h", seconds(base, 600)));
    assert!(!limits.struck_out("h", seconds(base, 601)));
}

// Go: line 256, `now.Sub(strikes.since) > poolStrikesOver`: strictly more.
// At exactly the span the count goes on; a moment later it starts again.
#[test]
fn the_count_of_answers_without_the_work_starts_again_only_after_more_than_the_span() {
    let limits = MinerLimits::default();
    let settings = counted(3, 600, 600);
    let base = Instant::now();
    assert!(!limits.note_bad_work("exactly", base, &settings));
    assert!(!limits.note_bad_work("exactly", seconds(base, 600), &settings));
    assert!(
        limits.note_bad_work("exactly", seconds(base, 600), &settings),
        "the third inside the span did not strike out"
    );
    assert!(!limits.note_bad_work("later", base, &settings));
    assert!(!limits.note_bad_work("later", seconds(base, 600), &settings));
    assert!(
        !limits.note_bad_work("later", base + Duration::from_millis(600_001), &settings),
        "the count did not start again after the span"
    );
}

// The third round of outside review, part R11, W-05 (Go: `poolNoteBadWork`
// forgets only what is long past, when it holds more than 8,000 addresses):
// somebody with a great many addresses, sending one answer without the
// work from each, made the table grow for as long as they went on, and all
// of it was looked through at every such answer. It holds no more than it
// has room for now. The counts begun longest ago go first; a refusal that
// has not ended is never among them.
#[test]
fn answers_without_the_work_are_counted_for_no_more_addresses_than_there_is_room_for() {
    use cvn_node::work_server::STRIKES_KEPT_AT_MOST;
    let limits = MinerLimits::default();
    let settings = counted(2, 600, 600);
    let base = Instant::now();
    assert!(!limits.note_bad_work("refused", base, &settings));
    assert!(limits.note_bad_work("refused", base, &settings));
    let many = 2 * STRIKES_KEPT_AT_MOST + STRIKES_KEPT_AT_MOST / 2;
    for number in 0..many {
        let at = base + Duration::from_millis(number as u64);
        assert!(!limits.note_bad_work(&format!("host{number}"), at, &settings));
        assert!(
            limits.strikes_kept() <= STRIKES_KEPT_AT_MOST + 1,
            "{} addresses are kept",
            limits.strikes_kept()
        );
    }
    let now = base + Duration::from_millis(many as u64);
    assert!(limits.struck_out("refused", now));
    // The newest count is still at work: one more from that address and
    // it is refused.
    assert!(limits.note_bad_work(&format!("host{}", many - 1), now, &settings));
}

// Go: line 257, `strikes = poolStrikeCount{since: now}`: when a count starts
// again its `till` is set to nought too, so an address that is refused is
// forgiven by its next answer after the span of its count, though the
// refusal has not ended (number 83 in `PARITY.md`). That is mended in the
// Rust program: the count begins afresh, and the refusal lasts to its own
// end.
#[test]
fn a_refusal_lasts_to_its_own_end_though_the_count_begins_afresh() {
    // With the figures a node uses, but for three answers in place of a
    // hundred: three within ten minutes, and refused for ten minutes.
    let limits = MinerLimits::default();
    let settings = counted(3, 600, 600);
    let base = Instant::now();
    assert!(!limits.note_bad_work("late", base, &settings));
    assert!(!limits.note_bad_work("late", base, &settings));
    // The third comes 500 seconds into the count: refused until 500 + 600
    // = 1,100 seconds.
    assert!(limits.note_bad_work("late", seconds(base, 500), &settings));
    // 601 seconds after the count began, an answer on a connection the
    // address still holds. The count begins afresh with it. The Go program
    // says "not refused" here and lets the address in again from this
    // moment, 499 seconds early.
    assert!(
        limits.note_bad_work("late", seconds(base, 601), &settings),
        "the refusal ended when the count began afresh"
    );
    assert!(limits.struck_out("late", seconds(base, 601)));
    assert!(!limits.admit("late", seconds(base, 1099)));
    assert!(limits.struck_out("late", seconds(base, 1099)));
    assert!(!limits.struck_out("late", seconds(base, 1100)));
    assert!(limits.admit("late", seconds(base, 1100)));
    // The count did begin afresh at 601 seconds: the answer at 1,100 is
    // its second and the address is not refused for it (it would be if it
    // were the fifth of the old count), and the one after is its third.
    assert!(!limits.note_bad_work("late", seconds(base, 1100), &settings));
    assert!(!limits.struck_out("late", seconds(base, 1100)));
    assert!(limits.note_bad_work("late", seconds(base, 1150), &settings));
    assert!(limits.struck_out("late", seconds(base, 1749)));
    assert!(!limits.struck_out("late", seconds(base, 1750)));

    // A refusal that is longer than the span of the count: two answers,
    // and refused for an hour from the second, until 3,601 seconds.
    let settings = counted(2, 600, 3600);
    assert!(!limits.note_bad_work("long", base, &settings));
    assert!(limits.note_bad_work("long", seconds(base, 1), &settings));
    assert!(limits.struck_out("long", seconds(base, 600)));
    // 601 seconds after the count began it begins again, and the refusal
    // stands.
    assert!(limits.note_bad_work("long", seconds(base, 601), &settings));
    assert!(limits.struck_out("long", seconds(base, 602)));
    assert!(!limits.admit("long", seconds(base, 3600)));
    assert!(!limits.struck_out("long", seconds(base, 3601)));
    assert!(limits.admit("long", seconds(base, 3601)));

    // A refusal that has ended is forgotten with the count, as in the Go
    // program: three answers at once, refused until 600 seconds, and an
    // answer at 700 that is the first of a fresh count.
    let settings = counted(3, 600, 600);
    for _ in 0..3 {
        limits.note_bad_work("over", base, &settings);
    }
    assert!(limits.struck_out("over", seconds(base, 599)));
    assert!(!limits.note_bad_work("over", seconds(base, 700), &settings));
    assert!(!limits.struck_out("over", seconds(base, 700)));
}

// Go: `poolAdmit`, `poolRelease`. A release takes a place off the host (and
// forgets the host at its last place) and one off the total if there is one
// to take, whoever the host is: also for a host that holds no place (number
// 82 in `PARITY.md`). That last is mended in the Rust program: the total is
// lowered only when a place was really held.
#[test]
fn what_is_held_follows_the_admits_and_the_releases() {
    let limits = MinerLimits::default();
    let now = Instant::now();
    for _ in 0..3 {
        assert!(limits.admit("one", now));
    }
    assert!(limits.admit("two", now));
    assert_eq!(limits.held("one"), (4, 3));
    assert_eq!(limits.held("two"), (4, 1));
    assert_eq!(limits.held("nobody"), (4, 0));
    limits.release("one");
    assert_eq!(limits.held("one"), (3, 2));
    limits.release("one");
    limits.release("one");
    assert_eq!(limits.held("one"), (1, 0));
    // Go: `delete(poolConnections, host)` at the last place. The host is
    // forgotten, not kept with a count of nought. The table is private, so
    // this is read from its Debug text.
    assert!(
        !format!("{limits:?}").contains("\"one\""),
        "a host with no connection left is still in the table"
    );
    assert!(format!("{limits:?}").contains("\"two\""));
    limits.release("two");
    assert_eq!(limits.held("two"), (0, 0));
    // Nothing is held, and another release goes below nothing in neither.
    limits.release("two");
    assert_eq!(limits.held("two"), (0, 0));
    // Go: `if poolConnections.all > 0 { poolConnections.all-- }` is done
    // whoever the host is, so the total here would fall to nought while
    // "one" still holds its place (number 82 in `PARITY.md`). Mended in the
    // Rust program: giving back a place that was never held changes
    // nothing.
    assert!(limits.admit("one", now));
    limits.release("a host that was never let in");
    assert_eq!(limits.held("one"), (1, 1));
    // Nor does giving back one place twice take a place from another host.
    assert!(limits.admit("two", now));
    limits.release("one");
    limits.release("one");
    assert_eq!(limits.held("one"), (1, 0));
    assert_eq!(limits.held("two"), (1, 1));
    // So no more than 2,000 are let in, whatever is given back that was
    // never held: "two" holds a place, 1,999 more hosts are let in, and the
    // next is not. (In the Go program the total would stand at nought
    // here, and 2,000 more would be let in beside "two".)
    for _ in 0..5 {
        limits.release("a host that was never let in");
    }
    for number in 0..MINERS_AT_MOST - 1 {
        assert!(
            limits.admit(&format!("host {number}"), now),
            "host {number}"
        );
    }
    assert!(!limits.admit("one too many", now));
    assert_eq!(limits.held("two"), (MINERS_AT_MOST, 1));
}

// Go: `poolConnectionsPerHost = 32` and `poolMinersAtMost = 2000`, and the
// test in `poolAdmit` line 289 that refuses at or above each.
#[test]
fn one_host_holds_thirty_two_places_and_all_hosts_together_two_thousand() {
    assert_eq!(CONNECTIONS_PER_HOST, 32);
    assert_eq!(MINERS_AT_MOST, 2000);
    let limits = MinerLimits::default();
    let now = Instant::now();
    for _ in 0..32 {
        assert!(limits.admit("busy", now));
    }
    assert!(!limits.admit("busy", now));
    assert_eq!(limits.held("busy"), (32, 32));
    limits.release("busy");
    assert!(limits.admit("busy", now));
    // The total: 32 are held already; 1,968 more hosts make 2,000.
    for number in 0..1968 {
        assert!(
            limits.admit(&format!("host {number}"), now),
            "host {number}"
        );
    }
    assert_eq!(limits.held("busy"), (2000, 32));
    assert!(!limits.admit("one too many", now));
    limits.release("host 0");
    assert!(limits.admit("one too many", now));
}

// Number 32 in `PARITY.md`. Go: a mining rig on the node's own local
// network that comes over a link-local IPv6 address comes with a zone
// (`fe80::1%eth0`), which `minerAddressKey` cannot read, so each such rig is
// counted under its whole address. The Rust program takes the zone off. It
// must not then count the rig under its first 64 bits, which every rig of
// the local network shares: they would have 32 places between them, and
// one rig's answers without the work would get them all refused. A
// link-local address is counted for itself.
//
// The work server names a caller by `address_key` of the number it came
// from (`WorkServer::serve`), and the number of a connection carries no
// zone. Two rigs at fe80::a and fe80::b are named here as it names them.
#[test]
fn two_mining_rigs_with_link_local_addresses_are_counted_apart() {
    let name_of = |number: &str| {
        let from: IpAddr = number.parse().expect("an address");
        address_key(&from.to_string())
    };
    let (one, other) = (name_of("fe80::a"), name_of("fe80::b"));
    assert_eq!((one.as_str(), other.as_str()), ("fe80::a", "fe80::b"));

    let limits = MinerLimits::default();
    let now = Instant::now();
    // Each has its own 32 places.
    for _ in 0..CONNECTIONS_PER_HOST {
        assert!(limits.admit(&one, now));
    }
    assert!(!limits.admit(&one, now), "the first rig has a 33rd place");
    for _ in 0..CONNECTIONS_PER_HOST {
        assert!(
            limits.admit(&other, now),
            "the second rig is counted with the first"
        );
    }
    assert_eq!(limits.held(&one), (64, 32));
    assert_eq!(limits.held(&other), (64, 32));

    // And one that is refused for its answers does not get the other
    // refused.
    let settings = counted(2, 600, 600);
    assert!(!limits.note_bad_work(&one, now, &settings));
    assert!(limits.note_bad_work(&one, now, &settings));
    assert!(limits.struck_out(&one, now));
    assert!(
        !limits.struck_out(&other, now),
        "the second rig is refused for what the first sent"
    );

    // Two addresses that share the first 64 bits anywhere else are one
    // caller, as in the Go program.
    assert_eq!(name_of("2001:db8:1:2::a"), name_of("2001:db8:1:2::b"));
    assert_eq!(name_of("2001:db8:1:2::a"), "2001:db8:1:2::/64");
}

// Go: `poolNoteBadWork` lines 264 to 271. When there are more than
// 4 * poolMinersAtMost = 8,000 addresses in the table, each whose count began
// more than the span ago and whose strike-out is over (`now.After(till)`) is
// forgotten. The table is private, so what it holds is read from its Debug
// text.
#[test]
fn the_table_of_strikes_is_kept_small_by_forgetting_the_long_past() {
    let limits = MinerLimits::default();
    let counting = counted(2, 600, 600);
    let for_an_hour = counted(1, 600, 3600);
    let base = Instant::now();
    // Counted long ago: forgotten once the table is too big.
    limits.note_bad_work("long-past-quiet", base, &counting);
    // Struck out for an hour: not forgotten until the hour is over.
    limits.note_bad_work("long-past-struck-out", base, &for_an_hour);
    let later = seconds(base, 660);
    // Counted recently: never forgotten here.
    limits.note_bad_work("recent", seconds(base, 650), &counting);
    // 3 in the table so far; 7,997 more make 8,000, which is not more.
    for number in 0..7997 {
        limits.note_bad_work(&format!("fill-{number}"), later, &counting);
    }
    let kept =
        |limits: &MinerLimits, name: &str| format!("{limits:?}").contains(&format!("\"{name}\""));
    let table = format!("{limits:?}");
    for name in ["long-past-quiet", "long-past-struck-out", "recent"] {
        assert!(
            table.contains(&format!("\"{name}\"")),
            "{name} was forgotten with 8,000 in the table"
        );
    }
    // The 8,001st makes it too big, and the long past is forgotten.
    limits.note_bad_work("fill-last", seconds(base, 661), &counting);
    assert!(!kept(&limits, "long-past-quiet"), "it was not forgotten");
    assert!(
        kept(&limits, "long-past-struck-out"),
        "it was forgotten while struck out"
    );
    // Go: nothing else is forgotten, and the table goes on growing. Here
    // that leaves it more than half full, so the counts begun longest ago
    // go too, down to half (the third round of outside review, part R11,
    // W-05): the oldest of those at work is forgotten, the newest kept.
    assert!(!kept(&limits, "recent"));
    assert!(kept(&limits, "fill-last"));
    assert_eq!(limits.strikes_kept(), 4_000);
    // What was kept still counts: a second answer from the newest strikes
    // it out, as it would not if its first had been forgotten.
    assert!(limits.note_bad_work("fill-last", seconds(base, 662), &counting));
    assert!(limits.struck_out("long-past-struck-out", seconds(base, 662)));
}

// ---------------------------------------------------------------------------
// j. The words of a refused login
// ---------------------------------------------------------------------------

// Go: `addressFormDescription` (`block_format.go:257`): "%s followed by %d
// characters, each a digit or a letter from a to f; the last %d are a check
// on the rest" with "CVN_", 40 + 8 and 8.
#[test]
fn the_form_of_an_address_is_described_as_the_go_program_describes_it() {
    assert_eq!(
        address_form_description(),
        "CVN_ followed by 48 characters, each a digit or a letter from a to f; the last 8 are a check on the rest"
    );
}

// Go: `handleStratumClient` line 438: `client.reply(request.ID, nil, "log in
// with a CVN wallet address: "+addressFormDescription())`, and then return.
// A login with no `params`, a text that is no address, and an address with a
// wrong check on the end all come to it.
#[test]
fn a_login_that_names_no_address_is_refused_with_the_form_of_an_address_and_hung_up_on() {
    let served = Served::on_loopback(Box::new(Never), WorkSettings::default());
    let wanted = "log in with a CVN wallet address: CVN_ followed by 48 characters, each a digit or a letter from a to f; the last 8 are a check on the rest";
    let mut wrong_check = address_of("slip of the hand");
    let last = wrong_check.pop().expect("an address");
    wrong_check.push(if last == '0' { '1' } else { '0' });
    let logins = [
        r#"{"id":7,"method":"login","params":{"login":"not-an-address"}}"#.to_string(),
        r#"{"id":7,"method":"login"}"#.to_string(),
        format!(r#"{{"id":7,"method":"login","params":{{"login":"{wrong_check}"}}}}"#),
    ];
    for login in logins {
        let mut miner = Miner::connect(served.address);
        miner.send_line(&login);
        let Heard::Line(line) = miner.hear(Duration::from_secs(3)) else {
            panic!("no answer to {login}");
        };
        assert_eq!(
            String::from_utf8_lossy(&line),
            format!(
                r#"{{"error":{{"code":-1,"message":"{wanted}"}},"id":7,"jsonrpc":"2.0","result":null}}"#
            ),
            "for {login}"
        );
        assert!(matches!(miner.hear(Duration::from_secs(3)), Heard::Hung));
    }
    assert_eq!(served.miners(), 0);
}

// ---------------------------------------------------------------------------
// k. The line of a block found
// ---------------------------------------------------------------------------

// Go: `stratum.go:638`: "[%s] (party sign) [SUCCESS] External miner solved valid block
// #%-3d | Hash: %s" with the time as 15:04:05, the height left-aligned in at
// least three places, and `block.Hash[:16]`.
#[test]
fn a_block_found_by_a_miner_is_printed_as_the_go_program_prints_it() {
    let hash = "0123456789abcdef".repeat(4);
    let party = character(0x1f389);
    let printed = |height: i64| {
        WorkSaid::Solved {
            height,
            hash: hash.clone(),
        }
        .printed("15:04:05")
    };
    assert_eq!(
        printed(7),
        format!(
            "[15:04:05] {party} [SUCCESS] External miner solved valid block #7   | Hash: 0123456789abcdef"
        )
    );
    assert_eq!(
        printed(42),
        format!(
            "[15:04:05] {party} [SUCCESS] External miner solved valid block #42  | Hash: 0123456789abcdef"
        )
    );
    assert_eq!(
        printed(100),
        format!(
            "[15:04:05] {party} [SUCCESS] External miner solved valid block #100 | Hash: 0123456789abcdef"
        )
    );
    assert_eq!(
        printed(12345),
        format!(
            "[15:04:05] {party} [SUCCESS] External miner solved valid block #12345 | Hash: 0123456789abcdef"
        )
    );
    // The other things said are printed as they are.
    assert_eq!(
        WorkSaid::Announced("a line".into()).printed("15:04:05"),
        "a line"
    );
    assert_eq!(
        WorkSaid::Noted("a line".into()).printed("15:04:05"),
        "a line"
    );
}

// ---------------------------------------------------------------------------
// What faults put in on purpose showed no test held
// ---------------------------------------------------------------------------

// Go: `timestamp := minerBlockDate(tip, time.Now().Unix())` and `if
// mustWaitForClock(timestamp, time.Now().Unix()) { return nil, false }` in
// `buildStratumJobDivided`, and `workWaitsForClock`: while the newest block
// is dated more than 110 seconds ahead of the clock no work is handed out,
// and a login is told the node is not ready. Once the clock has caught up
// work is handed out again.
#[test]
fn no_work_is_handed_out_while_the_newest_block_is_dated_ahead_of_the_clock() {
    let served = Served::on_loopback(Box::new(Never), WorkSettings::default());
    let tip = served.node.keeper.tip();
    // A block built now would be dated a second after the newest, which is
    // 111 seconds ahead of the clock: one more than a miner will go.
    served.node.clock.set_unix(tip.timestamp + 1 - 111);
    assert!(served.server.work_waits_for_clock());
    assert!(served.server.build_job(&address_of("a miner")).is_none());
    let mut miner = Miner::connect(served.address);
    miner.send_line(&login_line(&address_of("a miner")));
    let Heard::Line(line) = miner.hear(Duration::from_secs(3)) else {
        panic!("no answer to the login");
    };
    assert_eq!(
        String::from_utf8_lossy(&line),
        r#"{"error":{"code":-1,"message":"the node is not ready to hand out work yet"},"id":1,"jsonrpc":"2.0","result":null}"#
    );
    assert!(matches!(miner.hear(Duration::from_secs(3)), Heard::Hung));
    // A second later the block would be dated 110 seconds ahead, and that
    // a miner will do.
    served.node.clock.set_unix(tip.timestamp + 1 - 110);
    assert!(!served.server.work_waits_for_clock());
    let job = served
        .server
        .build_job(&address_of("a miner"))
        .expect("work, once the clock has caught up");
    assert_eq!(job.template.timestamp, tip.timestamp + 1);
    assert_eq!(job.template.height, tip.height + 1);
}

// Go: `conn.SetReadDeadline(opened.Add(stratumLoginWithin))` for a
// connection that has not logged in (`handleStratumClient`, lines 404 to
// 412): the time is counted from when the connection opened, however much
// else it sends. A stranger cannot hold a place by saying it is still
// there.
#[test]
fn a_connection_that_keeps_talking_without_logging_in_is_hung_up_on_all_the_same() {
    let served = Served::on_loopback(
        Box::new(Never),
        WorkSettings {
            login_within: Duration::from_millis(400),
            ..WorkSettings::default()
        },
    );
    let mut miner = Miner::connect(served.address);
    let began = Instant::now();
    let mut answered = 0;
    while began.elapsed() < Duration::from_secs(3) {
        if miner.keepalive().is_hung() {
            break;
        }
        answered += 1;
        std::thread::sleep(Duration::from_millis(100));
    }
    let waited = began.elapsed();
    assert!(answered >= 2, "only {answered} keep-alives were answered");
    assert!(
        waited >= Duration::from_millis(350) && waited < Duration::from_millis(1500),
        "hung up on after {waited:?}, with the time to log in at 400 ms"
    );
    assert_eq!(served.miners(), 0);
}

// Go: `c.jobs = append(c.jobs, job)` and `if len(c.jobs) > stratumJobsKept {
// c.jobs = c.jobs[len(c.jobs)-stratumJobsKept:] }` with `stratumJobsKept =
// 8` (`newJob`): the eight jobs given last are remembered, and the ninth
// drives the first out.
#[test]
fn eight_jobs_are_remembered_for_a_miner_and_the_ninth_drives_the_first_out() {
    let served = Served::on_loopback(
        Box::new(Never),
        WorkSettings {
            job_at_most_every: Duration::ZERO,
            ..WorkSettings::default()
        },
    );
    let mut miner = Miner::connect(served.address);
    let login = miner.login(&address_of("a miner"));
    let (session, first) = (session_of(&login), login.job_id());
    let mut seen = vec![first.clone()];
    for _ in 0..7 {
        let reply = miner.call("getjob", "{}");
        let id = reply.result()["job_id"]
            .as_str()
            .expect("a job")
            .to_string();
        assert!(!seen.contains(&id), "job {id} was given twice");
        seen.push(id);
    }
    // Eight jobs given: the first is still known, and its nonce is judged.
    assert_eq!(
        miner.submit(&session, &first, "00000000").error(),
        Some("low difficulty share")
    );
    // A ninth, and the first is forgotten; the second is not.
    assert!(miner.call("getjob", "{}").result()["job_id"].is_string());
    assert_eq!(
        miner.submit(&session, &first, "00000000").error(),
        Some("unknown or expired job")
    );
    assert_eq!(
        miner.submit(&session, &seen[1], "00000000").error(),
        Some("low difficulty share")
    );
}

// ---------------------------------------------------------------------------
// The Go program's oddities that are mended here
// ---------------------------------------------------------------------------

// Go: `case "getjob":` in `handleStratumClient` does not look at `loggedIn`,
// and a connection starts with `address: strings.TrimSpace(CustomMinerAddress)`,
// so a request for work before a login is answered with work that pays the
// node's own address (the first part of number 84 in `PARITY.md`). That is
// mended in the Rust program: it is refused as `case "submit":` refuses an
// answer before a login, `client.reply(request.ID, nil, "log in first")` and
// `return`, which hangs up. The miner the notes name (`MINING_SOFTWARE.md`:
// the CVN edition of XMRig) logs in first, and those notes list `getjob`
// after the login. A sign of life before a login is still answered.
#[test]
fn work_asked_for_before_a_login_is_refused_and_the_connection_closed() {
    let served = Served::on_loopback(Box::new(Never), WorkSettings::default());
    let mut miner = Miner::connect(served.address);
    assert_eq!(miner.keepalive().status(), Some("KEEPALIVED"));
    let refused = miner.call("getjob", "{}");
    assert_eq!(refused.error(), Some("log in first"));
    assert!(refused.result().is_null(), "work was handed out");
    assert_eq!(refused.value()["id"], 2);
    assert!(
        miner.answer(Duration::from_secs(3)).is_hung(),
        "the connection was kept"
    );
    assert_eq!(served.miners(), 0);
    assert_eq!(served.lines(), Vec::<String>::new());

    // Once logged in, a miner that asks for work is given it: here the
    // work it was given a moment ago, as within a second of it.
    let mut miner = Miner::connect(served.address);
    let login = miner.login(&address_of("a miner"));
    assert_eq!(login.status(), Some("OK"));
    let asked = miner.call("getjob", "{}");
    assert_eq!(asked.error(), None);
    assert_eq!(
        asked.result()["job_id"].as_str(),
        Some(login.job_id().as_str())
    );
}

// ---------------------------------------------------------------------------
// The second outside review, part 1, F-02. Miners of other makes work out
// published RandomX. Below the height a network names, a block's proof is
// checked with the key's programs made the Go way, and on about one key in
// 530,000 the two are not the same programs: every answer such a miner
// found under that key was refused. The Go program hands the work out all
// the same; mended here on Nikola's word.
// ---------------------------------------------------------------------------

/// An engine that is no RandomX: every hash has the work, and under every
/// key the two ways of making the programs part.
struct Parted;

impl RandomX for Parted {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0u8; 32])
    }

    fn makers_agree(&self, _key: &[u8]) -> bool {
        false
    }
}

#[test]
fn no_work_goes_to_other_miners_under_a_key_whose_programs_are_not_the_published_ones() {
    let address = address_of("a miner");
    let told = |said: &Said| {
        said.lock()
            .unwrap()
            .iter()
            .filter(|what| matches!(what, WorkSaid::Announced(line) if line.contains("published RandomX")))
            .count()
    };

    let node = node_with(Box::new(Parted));
    let (server, switches, said) = server_on(&node, WorkSettings::default());
    // A fast miner is expected to do the mining, and a miner is connected.
    switches.fast_miner.store(true, Ordering::SeqCst);
    switches.external_miners.store(1, Ordering::SeqCst);
    assert!(switches.outside_miners_do_the_mining());
    assert!(server.build_job(&address).is_none(), "work was handed out");
    assert!(server.build_job(&address).is_none());
    // The built-in miner, which makes the programs the Go way, mines.
    assert!(!switches.outside_miners_do_the_mining());
    assert_eq!(told(&said), 1, "the owner is told once for a key");

    // Under a key whose programs are the same both ways, work goes out.
    let node = node_with(Box::new(Always));
    let (server, switches, said) = server_on(&node, WorkSettings::default());
    switches.fast_miner.store(true, Ordering::SeqCst);
    assert!(server.build_job(&address).is_some());
    assert!(switches.outside_miners_do_the_mining());
    assert_eq!(told(&said), 0);

    // From the height a network names, the proof is checked the published
    // way, and such a key is no trouble to anyone.
    let network = test_network("devnet", |network| {
        randomx_from_the_first_block(network);
        network.published_randomx_from = Some(1);
    });
    let node = start_node_with(network, "cvn_devnet.db", Box::new(Parted), 1);
    let (server, switches, said) = server_on(&node, WorkSettings::default());
    switches.fast_miner.store(true, Ordering::SeqCst);
    assert!(server.build_job(&address).is_some());
    assert!(switches.outside_miners_do_the_mining());
    assert_eq!(told(&said), 0);
}

/// An engine that is no RandomX: made as published RandomX makes a key's
/// programs every hash has the work, made as the Go program makes them
/// none has.
struct OnlyThePublishedWayHasTheWork;

impl RandomX for OnlyThePublishedWayHasTheWork {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0xff; 32])
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0u8; 32])
    }
}

/// The other way about: only the Go program's way has the work.
struct OnlyTheGoWayHasTheWork;

impl RandomX for OnlyTheGoWayHasTheWork {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0u8; 32])
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0xff; 32])
    }
}

// The second outside review (part 1, section 8) had the work server check
// what a miner hands in the Go program's way at every height, and no test
// noticed: no test handed work in on a network that names a height for the
// published way.
#[test]
fn what_a_miner_hands_in_is_checked_the_way_the_height_names() {
    let published_from_the_first_block = || {
        test_network("devnet", |network| {
            randomx_from_the_first_block(network);
            network.published_randomx_from = Some(1);
        })
    };
    let handed_in = |engine: Box<dyn RandomX + Send + Sync>| {
        let node = start_node_with(published_from_the_first_block(), "cvn_devnet.db", engine, 1);
        let served = Served::around(node, "127.0.0.1:0", WorkSettings::default());
        let mut miner = Miner::connect(served.address);
        let login = miner.login(&address_of("a miner"));
        assert_eq!(login.status(), Some("OK"));
        let reply = miner.submit(&session_of(&login), &login.job_id(), "00000000");
        (served, reply)
    };

    // Work done the published way is taken, and the block stored.
    let (served, reply) = handed_in(Box::new(OnlyThePublishedWayHasTheWork));
    assert_eq!(
        reply.status(),
        Some("OK"),
        "the nonce was refused: {:?}",
        reply.error()
    );
    assert_eq!(served.node.keeper.height(), 1);

    // Work done the Go program's way is no work there.
    let (served, reply) = handed_in(Box::new(OnlyTheGoWayHasTheWork));
    assert_eq!(reply.error(), Some("low difficulty share"));
    assert_eq!(served.node.keeper.height(), 0);
}
