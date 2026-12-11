//! The work server held to the Go program's answers.
//!
//! `vectors/work.json` is what a Go node's work server for miners of other
//! makes said in scripted conversations, on a chain that mines with RandomX
//! from its first block: what it answered to logins, to requests for work,
//! to nonces and to lines that are no proper request; when it hung up; how
//! many external miners it counted; the height of the chain; and what it told
//! its owner. It also holds calls to the limits kept on miners that are not
//! on this machine. The Rust work server is put through the same and must
//! answer the same, line for line.
//!
//! A few oddities of the Go program are mended in the Rust program on
//! purpose (numbers 32, 82 and the first part of 84 in `PARITY.md`). Where
//! one changes an answer, the Go program's answer is looked at and the Rust
//! program is held to its own: `WORK_ASKED_BEFORE_A_LOGIN`,
//! `all_after_the_mend`, and the address with a zone in `replay_limits`.
//!
//! Each script is played on a node of its own, with a real RandomX engine
//! (one is made for the whole test: the memory for a key is 256 MiB). The
//! test finds its own good and bad nonces for its own jobs, by the rule of
//! the Go test's `fakeMiner.search`. The blob of a job holds the date and the
//! transfers of the block, so it is compared as the Go tool wrote it: left out,
//! with its length, its first two digits and its last eight.
//!
//! Work that the server pushes without being asked is set aside as it
//! arrives and compared only where a script waits for it, as the Go tool
//! did. A script that needs the node to be catching up with the network is
//! left out and counted: no test can say that of a `Keeper` (`set_changing`
//! is private to the crate). `WorkSettings` is fixed when a `WorkServer` is
//! made, so a script that changes `stratumJobAtMostEvery` or
//! `stratumLoginWithin` is played by making the server with them, if the
//! change is made before the first connection opens; one that changes them
//! later would be left out and counted (the Go tool has none).

mod support;

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::hash::decode_hex;
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::{RandomX, work_value};
use cvn_net::room::address_key;
use cvn_node::built_in_miner::MinerSwitches;
use cvn_node::work_server::{MinerLimits, WorkSaid, WorkServer, WorkSettings, is_this_machine};
use serde_json::Value;
use support::{TestNode, start_node_with, test_network};

/// A well-formed address for a made-up owner, the same one every time for
/// the same name (Go: `testAddress`).
fn test_address(name: &str) -> String {
    cvn_core::address::address_with_body(&cvn_core::hash::hex_lower(
        &cvn_core::hash::sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/work.json");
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
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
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

fn texts(value: &Value, name: &str) -> Vec<String> {
    list(value, name)
        .iter()
        .map(|line| line.as_str().unwrap_or("").to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// The engine and the node
// ---------------------------------------------------------------------------

/// One engine, held by the test and handed to every node it makes.
struct Engine(Arc<cvn_randomx::Verifier>);

impl RandomX for Engine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }
}

/// A node on a chain that mines with RandomX from its first block, as the Go
/// tool's `startRandomXChain` makes one (with a first difficulty of 32).
fn node_mined_with_random_x(engine: &Arc<cvn_randomx::Verifier>) -> TestNode {
    let network = test_network("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 32,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 32;
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
    });
    start_node_with(
        network,
        "cvn_devnet.db",
        Box::new(Engine(Arc::clone(engine))),
        1,
    )
}

// ---------------------------------------------------------------------------
// What a step came to
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Got {
    replies: Vec<String>,
    pushed: String,
    /// Length, first two digits and last eight of each blob.
    blobs: Vec<(i64, String, String)>,
    closed: bool,
    silent: bool,
    miners: i64,
    height: i64,
    logged: Vec<String>,
    announced: Vec<String>,
    solved: Vec<i64>,
}

/// A line with its blob left out, and the facts of the blob kept.
fn masked(line: &str, got: &mut Got) -> String {
    const MARK: &str = r#""blob":""#;
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(MARK) {
        let after = &rest[at + MARK.len()..];
        let digits = after
            .bytes()
            .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            .count();
        if after.as_bytes().get(digits) != Some(&b'"') {
            out.push_str(&rest[..at + MARK.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        out.push_str(r#""blob":"<blob>""#);
        let blob = &after[..digits];
        let last = if blob.len() >= 8 {
            &blob[blob.len() - 8..]
        } else {
            ""
        };
        got.blobs.push((
            blob.len() as i64,
            blob.get(..2).unwrap_or("").to_string(),
            last.to_string(),
        ));
        rest = &after[digits + 1..];
    }
    out.push_str(rest);
    out
}

/// A line with the port of a miner's address written as <port>.
fn port_hidden(line: &str) -> String {
    const MARK: &str = "127.0.0.1:";
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(MARK) {
        let after = &rest[at + MARK.len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push_str(&rest[..at + MARK.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        out.push_str("127.0.0.1:<port>");
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// One miner's connection
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Job {
    id: String,
    blob: String,
    target: String,
    seed: String,
    height: i64,
}

struct Conn {
    stream: TcpStream,
    lines: Receiver<String>,
    dead: bool,
    /// Work that was pushed, not yet looked at.
    queue: VecDeque<String>,
    jobs: Vec<Job>,
    session: String,
}

impl Conn {
    fn open(address: SocketAddr) -> Conn {
        let stream = TcpStream::connect(address).expect("the work server accepts");
        let _ = stream.set_nodelay(true);
        let (sender, lines) = mpsc::channel::<String>();
        let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
        std::thread::spawn(move || {
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        if line.last() == Some(&b'\n') {
                            line.pop();
                        }
                        if sender
                            .send(String::from_utf8_lossy(&line).into_owned())
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
        });
        Conn {
            stream,
            lines,
            dead: false,
            queue: VecDeque::new(),
            jobs: Vec::new(),
            session: String::new(),
        }
    }

    fn remember(&mut self, job: Job, session: Option<String>) {
        if let Some(session) = session {
            self.session = session;
        }
        if !self.jobs.iter().any(|known| known.id == job.id) {
            self.jobs.push(job);
        }
    }
}

fn is_push(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .ok()
        .is_some_and(|parsed| parsed.get("method").and_then(Value::as_str) == Some("job"))
}

/// The work a line carries, if it carries any, and the session of a login.
fn job_in(line: &str, pushed: bool) -> Option<(Job, Option<String>)> {
    let parsed: Value = serde_json::from_str(line).ok()?;
    let body = parsed.get(if pushed { "params" } else { "result" })?;
    let (job, session) = match body.get("job") {
        Some(job) if job.is_object() => (job, Some(text(body, "id").to_string())),
        _ => (body, None),
    };
    let (id, blob) = (text(job, "job_id"), text(job, "blob"));
    if id.is_empty() || blob.is_empty() {
        return None;
    }
    Some((
        Job {
            id: id.to_string(),
            blob: blob.to_string(),
            target: text(job, "target").to_string(),
            seed: text(job, "seed_hash").to_string(),
            height: number(job, "height"),
        },
        session,
    ))
}

/// Deals with one line that came from the server. It says whether it was
/// an answer to a request.
fn take_in(conn: &mut Conn, got: &mut Got, line: &str) -> bool {
    if is_push(line) {
        conn.queue.push_back(line.to_string());
        return false;
    }
    if let Some((job, session)) = job_in(line, false) {
        conn.remember(job, session);
    }
    let shown = masked(line, got);
    got.replies.push(shown);
    true
}

/// Waits for so many answers, and then for a moment to see whether the
/// server hangs up.
fn gather(conn: &mut Conn, got: &mut Got, expect: usize, wait: Duration) {
    let until = Instant::now() + wait;
    let mut count = 0;
    while count < expect {
        match conn
            .lines
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            Ok(line) => {
                if take_in(conn, got, &line) {
                    count += 1;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                conn.dead = true;
                got.closed = true;
                return;
            }
            Err(RecvTimeoutError::Timeout) => {
                got.silent = true;
                return;
            }
        }
    }
    loop {
        match conn.lines.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                take_in(conn, got, &line);
            }
            Err(RecvTimeoutError::Disconnected) => {
                conn.dead = true;
                got.closed = true;
                return;
            }
            Err(RecvTimeoutError::Timeout) => return,
        }
    }
}

fn wait_for_push(conn: &mut Conn, got: &mut Got) {
    let last = conn.jobs.last().map_or(0, |job| job.height);
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let line = match conn.queue.pop_front() {
            Some(line) => line,
            None => match conn
                .lines
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(line) => line,
                Err(RecvTimeoutError::Disconnected) => {
                    conn.dead = true;
                    got.closed = true;
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {
                    got.silent = true;
                    return;
                }
            },
        };
        if is_push(&line) {
            if let Some((job, _)) = job_in(&line, true)
                && job.height > last
            {
                conn.remember(job, None);
                got.pushed = masked(&line, got);
                return;
            }
            continue;
        }
        take_in(conn, got, &line);
    }
}

// ---------------------------------------------------------------------------
// Nonces
// ---------------------------------------------------------------------------

/// A nonce for a job as the Go test's `fakeMiner.search` finds one: the first
/// that is good, or the first that is not. `kind` is "good", "bad", or
/// "letters" (the first that is not good and has a letter in its hex).
/// Several are worked out at once, and the first that fits is taken.
fn find_nonce(engine: &cvn_randomx::Verifier, job: &Job, kind: &str) -> String {
    let blob = decode_hex(&job.blob).expect("a blob in hex");
    let key = decode_hex(&job.seed).expect("a key in hex");
    let target_bytes = decode_hex(&job.target).expect("a target in hex");
    let target = u64::from_le_bytes(target_bytes.try_into().expect("a target of 8 bytes"));
    let mut start = 0u32;
    let mut batch = 8u32;
    while start < 100_000 {
        let nonces: Vec<u32> = (start..start + batch).collect();
        let per_thread = nonces.len().div_ceil(16);
        let works: Vec<(u32, u64)> = std::thread::scope(|scope| {
            let workers: Vec<_> = nonces
                .chunks(per_thread)
                .map(|chunk| {
                    let (blob, key) = (&blob, &key);
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|nonce| {
                                let mut one = blob.clone();
                                one[39..43].copy_from_slice(&nonce.to_le_bytes());
                                let hash = engine.hash(key, &one).expect("RandomX works");
                                let work = work_value(&hash);
                                (*nonce, u64::from_str_radix(&work[..16], 16).expect("hex"))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().expect("a worker"))
                .collect()
        });
        for (nonce, top) in works {
            let good = top < target;
            let hex = cvn_core::hash::hex_lower(&nonce.to_le_bytes());
            let fits = match kind {
                "good" => good,
                "bad" => !good,
                _ => !good && hex.bytes().any(|byte| byte.is_ascii_lowercase()),
            };
            if fits {
                return hex;
            }
        }
        start += batch;
        if batch < 256 {
            batch *= 2;
        }
    }
    panic!("no {kind} nonce found for job {}", job.id);
}

// ---------------------------------------------------------------------------
// One script
// ---------------------------------------------------------------------------

/// What a script that changes `stratumJobAtMostEvery` or `stratumLoginWithin`
/// before its first connection asks of the server, and whether it changes
/// them after (which this test cannot play).
fn settings_of(steps: &[Value]) -> Result<WorkSettings, String> {
    // The Go answers were made on a quick machine, where no script lasts
    // the fifteen seconds after which a miner is sent new work unasked.
    // On a slow machine one does, and the work sent then takes the next
    // job's name, so that every job after it is named one further on than
    // in the Go answers (seen on GitHub's Windows runner). No script waits
    // for that sending, so here it never comes.
    let mut settings = WorkSettings {
        job_refresh: Duration::from_secs(24 * 3600),
        ..WorkSettings::default()
    };
    let mut connected = false;
    for step in steps {
        match text(step, "do") {
            "send" | "wait_for_push" | "close" | "sleep" => connected = true,
            "set" => {
                let (variable, value) = (text(step, "variable"), number(step, "value"));
                let span = Duration::from_millis(u64::try_from(value).unwrap_or(0));
                match variable {
                    "stratumJobAtMostEvery" | "stratumLoginWithin" if connected => {
                        return Err(format!(
                            "it changes {variable} after a connection has opened, and a WorkServer's settings are fixed when it is made"
                        ));
                    }
                    "stratumJobAtMostEvery" => settings.job_at_most_every = span,
                    "stratumLoginWithin" => settings.login_within = span,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(settings)
}

struct Played {
    engine: Arc<cvn_randomx::Verifier>,
    node: TestNode,
    switches: Arc<MinerSwitches>,
    said: Arc<Mutex<Vec<WorkSaid>>>,
    address: SocketAddr,
    conns: HashMap<String, Conn>,
    nonces: HashMap<String, String>,
}

impl Played {
    fn start(engine: &Arc<cvn_randomx::Verifier>, settings: WorkSettings) -> Played {
        let node = node_mined_with_random_x(engine);
        let switches = Arc::new(MinerSwitches::default());
        let said = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&said);
        let server = WorkServer::new(
            Arc::clone(&node.keeper),
            Arc::clone(&switches),
            &test_address("the-node"),
            settings,
            Box::new(move |what| heard.lock().unwrap().push(what)),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let address = listener.local_addr().expect("its address");
        std::thread::spawn(move || server.serve(listener));
        Played {
            engine: Arc::clone(engine),
            node,
            switches,
            said,
            address,
            conns: HashMap::new(),
            nonces: HashMap::new(),
        }
    }

    /// A line with the placeholders of the Go tool filled in.
    fn fill(&mut self, name: &str, line: &str) -> String {
        let (jobs, session) = {
            let conn = &self.conns[name];
            (conn.jobs.clone(), conn.session.clone())
        };
        let mut out = String::new();
        let mut rest = line;
        while let Some(open) = rest.find('<') {
            out.push_str(&rest[..open]);
            rest = &rest[open..];
            let Some(close) = rest.find('>') else { break };
            let inner = &rest[1..close];
            let (kind, number) = match inner.rsplit_once(' ') {
                Some((kind, digits))
                    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) =>
                {
                    (kind, digits.parse::<usize>().ok())
                }
                _ => (inner, None),
            };
            let known = matches!(
                kind,
                "job" | "session" | "good nonce" | "bad nonce" | "bad nonce letters"
            );
            if !known {
                out.push('<');
                rest = &rest[1..];
                continue;
            }
            let given = if kind == "session" {
                session.clone()
            } else {
                let pick = number.map_or(jobs.len().checked_sub(1), |n| n.checked_sub(1));
                let job = pick
                    .and_then(|pick| jobs.get(pick))
                    .unwrap_or_else(|| panic!("{name}: no job to fill <{inner}> from"));
                match kind {
                    "job" => job.id.clone(),
                    other => {
                        let kind = match other {
                            "good nonce" => "good",
                            "bad nonce" => "bad",
                            _ => "letters",
                        };
                        let nonce = self
                            .nonces
                            .entry(format!("{}|{kind}", job.id))
                            .or_insert_with(|| find_nonce(&self.engine, job, kind))
                            .clone();
                        if kind == "letters" {
                            nonce.to_uppercase()
                        } else {
                            nonce
                        }
                    }
                }
            };
            out.push_str(&given);
            rest = &rest[close + 1..];
        }
        out.push_str(rest);
        out
    }

    fn play(&mut self, step: &Value) -> Got {
        let mut got = Got::default();
        let mut settle = Duration::from_millis(60);
        let name = text(step, "conn").to_string();
        match text(step, "do") {
            "send" => {
                if !self.conns.contains_key(&name) {
                    self.conns.insert(name.clone(), Conn::open(self.address));
                }
                let line = self.fill(&name, text(step, "send"));
                let conn = self.conns.get_mut(&name).expect("the connection");
                if conn.dead {
                    got.closed = true;
                } else {
                    let mut data = line.clone().into_bytes();
                    if !flag(step, "no_newline") {
                        data.push(b'\n');
                    }
                    let _ = (&conn.stream).write_all(&data);
                    if flag(step, "end_sending") {
                        let _ = conn.stream.shutdown(Shutdown::Write);
                    }
                    let expect = match number(step, "expect") {
                        0 => 1,
                        more => more as usize,
                    };
                    let wait = if line.contains(r#""submit""#) {
                        Duration::from_secs(40)
                    } else {
                        Duration::from_secs(6)
                    };
                    gather(conn, &mut got, expect, wait);
                }
            }
            "wait_for_push" => {
                let conn = self.conns.get_mut(&name).expect("the connection");
                wait_for_push(conn, &mut got);
            }
            "close" => {
                let conn = self.conns.get_mut(&name).expect("the connection");
                let _ = conn.stream.shutdown(Shutdown::Both);
                conn.dead = true;
                settle = Duration::from_millis(150);
            }
            "sleep" => {
                std::thread::sleep(Duration::from_millis(number(step, "value") as u64));
                if let Some(conn) = self.conns.get_mut(&name) {
                    gather(conn, &mut got, 0, Duration::from_secs(1));
                }
            }
            "set" => {
                // The two settings of the server are in the server already.
                if text(step, "variable") == "MiningHoldActive" {
                    self.switches
                        .hold
                        .store(number(step, "value") != 0, Ordering::SeqCst);
                }
            }
            other => panic!("no step called {other}"),
        }
        std::thread::sleep(settle);
        got.miners = i64::from(self.switches.external_miners.load(Ordering::SeqCst));
        got.height = self.node.keeper.height();
        for said in self.said.lock().unwrap().drain(..) {
            match said {
                WorkSaid::Announced(line) => {
                    got.logged.push(port_hidden(&line));
                    got.announced.push(port_hidden(&line));
                }
                WorkSaid::Noted(line) => got.logged.push(port_hidden(&line)),
                WorkSaid::Solved { height, .. } | WorkSaid::PoolFound { height, .. } => {
                    got.solved.push(height);
                }
            }
        }
        got
    }

    fn end(&mut self) {
        for conn in self.conns.values() {
            let _ = conn.stream.shutdown(Shutdown::Both);
        }
    }
}

/// Puts what Rust did beside what Go did, and tells of each difference.
fn compare(problems: &mut Vec<String>, script: &str, index: usize, step: &Value, got: &Got) {
    let mut differs = |what: &str, go: String, rust: String| {
        if go != rust {
            problems.push(format!(
                "script {script:?}, step {index} ({} {}): {what}\n    Go:   {go}\n    Rust: {rust}",
                text(step, "do"),
                text(step, "conn"),
            ));
        }
    };
    differs(
        "what was sent",
        format!("{:#?}", texts(step, "replies")),
        format!("{:#?}", got.replies),
    );
    differs(
        "the work pushed",
        format!("{:?}", text(step, "pushed")),
        format!("{:?}", got.pushed),
    );
    let go_blobs: Vec<(i64, String, String)> = list(step, "blobs")
        .iter()
        .map(|fact| {
            (
                number(fact, "length"),
                text(fact, "first").to_string(),
                text(fact, "last").to_string(),
            )
        })
        .collect();
    differs(
        "the facts of the blobs",
        format!("{go_blobs:?}"),
        format!("{:?}", got.blobs),
    );
    differs(
        "whether the server hung up",
        flag(step, "closed").to_string(),
        got.closed.to_string(),
    );
    differs(
        "whether it said nothing",
        flag(step, "silent").to_string(),
        got.silent.to_string(),
    );
    differs(
        "the miners counted",
        number(step, "miners").to_string(),
        got.miners.to_string(),
    );
    differs(
        "the height of the chain",
        number(step, "height").to_string(),
        got.height.to_string(),
    );
    differs(
        "what was logged",
        format!("{:#?}", texts(step, "logged")),
        format!("{:#?}", got.logged),
    );
    differs(
        "what was announced",
        format!("{:#?}", texts(step, "announced")),
        format!("{:#?}", got.announced),
    );
    differs(
        "the blocks found that were listed",
        format!(
            "{:?}",
            list(step, "solved")
                .iter()
                .filter_map(Value::as_i64)
                .collect::<Vec<_>>()
        ),
        format!("{:?}", got.solved),
    );
}

// ---------------------------------------------------------------------------
// The limits
// ---------------------------------------------------------------------------

/// The count of all connections after each call where the Rust program's
/// differs from the Go program's, by the place of the call among the calls.
/// The Go program lowers the count when a place is given back by an address
/// that holds none (number 82 in `PARITY.md`); the Rust program does not.
///
/// Worked out by hand from the calls. Before call 38 one address holds 32
/// places and two others one each: 34 in all. Call 38 gives one of the
/// single places back, which leaves 33 in both programs. Call 39 gives that
/// place back a second time and call 40 gives back a place for an address
/// that never held one: the Go program counts 32 and then 31, the Rust
/// program still 33. Calls 41 to 73 give back a place of the first address
/// thirty-three times, and it holds thirty-two: the Rust program counts
/// from 32 down to 1 and stays at 1 at the thirty-third, the 1 being the
/// place the third address holds (the Go program counts from 30 down to
/// nought and stays there). Call 81 gives back the places of 2,000
/// addresses, one of which had given its place back already (call 78),
/// while one more address holds a place: the Rust program counts 1 where
/// the Go program counts nought.
fn all_after_the_mend(call: usize) -> Option<i64> {
    match call {
        39 | 40 => Some(33),
        41..=72 => Some(32 - (call as i64 - 41)),
        73 | 81 => Some(1),
        _ => None,
    }
}

/// Plays the calls to the limits, and tells of each difference. It says how
/// many calls it compared.
fn replay_limits(problems: &mut Vec<String>, calls: &[Value]) -> usize {
    let limits = MinerLimits::default();
    let mut settings = WorkSettings::default();
    let base = Instant::now();
    let at = |call: &Value| base + Duration::from_secs(number(call, "at") as u64);
    let mut mended = 0;
    let mut counts_mended = 0;
    for (index, call) in calls.iter().enumerate() {
        let (what, host) = (text(call, "do"), text(call, "host"));
        let mut answer = false;
        let mut admitted = 0;
        let mut key = String::new();
        match what {
            "set_strikes_allowed" => settings.strikes_allowed = number(call, "value") as usize,
            // Reads the real clock, as the Go function does.
            "admit" => answer = limits.admit(host, Instant::now()),
            "release" => limits.release(host),
            "note_bad_work" => answer = limits.note_bad_work(host, at(call), &settings),
            "struck_out" => answer = limits.struck_out(host, at(call)),
            "admit_many" => {
                let count = number(call, "count") as usize;
                admitted = (0..count)
                    .filter(|number| limits.admit(&format!("{host}-{number}"), Instant::now()))
                    .count();
                answer = admitted == count;
            }
            "release_many" => {
                for number in 0..number(call, "count") {
                    limits.release(&format!("{host}-{number}"));
                }
            }
            "host_key" => key = address_key(host),
            "is_this_machine" => {
                answer = host.parse::<IpAddr>().is_ok_and(is_this_machine);
            }
            other => panic!("no call called {other}"),
        }
        let (all, held) = limits.held(host);
        let rust =
            format!("answer {answer}, text {key:?}, admitted {admitted}, all {all}, held {held}");
        // The Go program keeps an address with a zone after it under its
        // whole text: its answer to this one call is number 32 in
        // `PARITY.md`. The Rust program takes the zone off and keeps the
        // link-local address whole, and is held to that here. Everything
        // else the call answers is compared.
        let go_text = if (what, host) == ("host_key", "fe80::1%eth0") {
            mended += 1;
            assert_eq!(text(call, "text"), host, "the Go program's answer");
            "fe80::1"
        } else {
            text(call, "text")
        };
        // The Go program's count of all connections after a place was
        // given back that was not held is number 82 in `PARITY.md`. The
        // Rust program's count is higher by what was not held, and is held
        // to that here. Everything else the call answers is compared.
        let go_all = match all_after_the_mend(index) {
            Some(rust_all) => {
                counts_mended += 1;
                assert!(
                    matches!(what, "release" | "release_many") && number(call, "all") < rust_all,
                    "call {index}: the Go program's answer"
                );
                rust_all
            }
            None => number(call, "all"),
        };
        let go = format!(
            "answer {}, text {:?}, admitted {}, all {}, held {}",
            flag(call, "answer"),
            go_text,
            number(call, "admitted"),
            go_all,
            number(call, "held"),
        );
        if go != rust {
            problems.push(format!(
                "limits, call {index} ({what} {host:?} at {}):\n    Go:   {go}\n    Rust: {rust}",
                number(call, "at")
            ));
        }
    }
    assert_eq!(mended, 1, "the one answer mended on purpose");
    assert_eq!(counts_mended, 36, "the counts mended on purpose");
    calls.len()
}

// ---------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------

/// The steps at which a connection that has not logged in asks for work:
/// the script's name, the place of the step, what the Rust program answers
/// there, and how many miners the Go program goes on to count on that
/// connection. The Go program answers with work that pays the node's own
/// address and keeps the connection (the first part of number 84 in
/// `PARITY.md`). The Rust program refuses, as both refuse a nonce sent
/// before a login, and hangs up.
const WORK_ASKED_BEFORE_A_LOGIN: [(&str, usize, &str, i64); 2] = [
    // A line that names two methods, of which the last, `getjob`, is the
    // one that counts. Nothing more is sent on its connection.
    (
        "what a line may look like",
        17,
        r#"{"error":{"code":-1,"message":"log in first"},"id":1,"jsonrpc":"2.0","result":null}"#,
        0,
    ),
    // In the Go program the connection asks again, logs in, asks once more
    // and is closed by the miner at the end of the script.
    (
        "before logging in",
        1,
        r#"{"error":{"code":-1,"message":"log in first"},"id":2,"jsonrpc":"2.0","result":null}"#,
        1,
    ),
];

#[test]
fn the_work_server_says_what_the_go_server_says() {
    let started = Instant::now();
    let answers = answers();
    let engine = Arc::new(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()));
    let mut problems = Vec::new();
    let (mut played, mut steps, mut skipped) = (0, 0, Vec::new());
    let (mut left_at_the_mend, mut work_refused) = (0, 0);

    for script in list(&answers, "scripts") {
        let name = text(script, "name");
        let all = list(script, "steps");
        if flag(script, "needs_catching_up") {
            skipped.push(format!(
                "{name}: it needs the node to be catching up with the network, which a test cannot say of a Keeper (set_changing is private to the crate)"
            ));
            continue;
        }
        let settings = match settings_of(all) {
            Ok(settings) => settings,
            Err(reason) => {
                skipped.push(format!("{name}: {reason}"));
                continue;
            }
        };
        let mut script_played = Played::start(&engine, settings);
        // The connection the Rust program hung up on at a mended step, and
        // how many miners the Go program goes on to count on it.
        let mut hung_up_on: Option<(&str, i64)> = None;
        for (index, step) in all.iter().enumerate() {
            if hung_up_on.is_some_and(|(conn, _)| conn == text(step, "conn")) {
                // What the Go program went on to say down a connection it
                // kept is not replayed: there is no such connection here.
                left_at_the_mend += 1;
                continue;
            }
            let got = script_played.play(step);
            let mended = WORK_ASKED_BEFORE_A_LOGIN
                .iter()
                .find(|(script, place, _, _)| (*script, *place) == (name, index));
            let mut step = step.clone();
            if let Some((_, _, rust, counted_later)) = mended {
                // The Go program's answer is looked at, and then the Rust
                // program is held to its own. Everything else of the step
                // is compared as it stands.
                let go = texts(&step, "replies");
                assert!(
                    go.len() == 1 && go[0].contains(r#""job_id":"1""#) && !flag(&step, "closed"),
                    "the Go program's answer: {go:?}"
                );
                step["replies"] = serde_json::json!([rust]);
                step["blobs"] = serde_json::json!([]);
                step["closed"] = serde_json::json!(true);
                hung_up_on = Some((text(&all[index], "conn"), *counted_later));
                work_refused += 1;
            } else if let Some((_, counted_later)) = hung_up_on {
                // A miner the Go program counts because it logged in later
                // on that connection is not counted here: it never logged
                // in.
                let go = number(&step, "miners");
                assert!(go >= counted_later, "the Go program's count");
                step["miners"] = serde_json::json!(go - counted_later);
            }
            compare(&mut problems, name, index, &step, &got);
            steps += 1;
        }
        script_played.end();
        played += 1;
    }

    let calls = replay_limits(&mut problems, list(&answers, "limits"));

    eprintln!(
        "{played} scripts played, {steps} steps compared, {} scripts left out, {calls} calls to the limits compared, in {:?}",
        skipped.len(),
        started.elapsed()
    );
    for reason in &skipped {
        eprintln!("left out: {reason}");
    }
    eprintln!(
        "{} differences from the Go server:\n{}",
        problems.len(),
        problems.join("\n")
    );
    assert_eq!(played, 12, "scripts played");
    // 208 steps in all. Four are the Go program's on a connection the
    // Rust program hangs up on at a mended step.
    assert_eq!(steps, 204, "steps compared");
    assert_eq!(left_at_the_mend, 4, "steps on a connection hung up on");
    assert_eq!(
        work_refused,
        WORK_ASKED_BEFORE_A_LOGIN.len(),
        "the answers mended on purpose"
    );
    assert_eq!(skipped.len(), 1, "scripts left out: {skipped:?}");
    assert_eq!(calls, 552, "calls to the limits compared");
    assert!(
        problems.is_empty(),
        "{} differences from the Go server (listed above)",
        problems.len()
    );
}
