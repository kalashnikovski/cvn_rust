//! The web server a node answers requests with.
//!
//! The Go program uses the web server of its library (`net/http`), with
//! limits on how long a caller may take (`serveHTTP` in `sync_pass.go`).
//! Other nodes, wallets, exchanges and browsers talk to it, so what it
//! does with a request is part of what a node is: which requests it reads
//! and which it refuses and with what words, when it keeps a connection
//! and when it hangs up, and every byte of an answer. This file does the
//! same, rule for rule, as far as a request for a node's pages can reach.
//! Each rule has an answer of the Go program in `vectors/pages.json`, and
//! `tests/pages.rs` holds this server to every byte of them but the date.
//!
//! The Go library's own source is named where a rule is taken from it
//! (`server.go`, `request.go` and `transfer.go` of `net/http`,
//! `reader.go` of `net/textproto`, `chunked.go` of `net/http/internal`),
//! as it stands in the Go version the Go program is built with.
//!
//! What it does not do: TLS, HTTP/2, switching protocols, and trailers
//! sent after an answer. A node uses none of them.

use std::any::Any;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cvn_net::hosts::{ip_text, is_loopback, join_host_port, parse_ip};
use cvn_net::room::address_key;

use crate::urls::{Address, parse_request_address};

/// The limits a caller is held to (Go: the fields of `http.Server` that
/// `serveHTTP` sets, and the library's own).
#[derive(Debug, Clone)]
pub struct Limits {
    /// How long the lines before a body may take to arrive.
    pub header_time: Duration,
    /// How long a whole request may take to arrive, body and all.
    pub request_time: Duration,
    /// How long an answer may take to be sent.
    pub write_time: Duration,
    /// How long a connection may stay open with nothing asked.
    pub idle_time: Duration,
    /// How many bytes the lines before a body may take.
    pub header_bytes: usize,
    /// How many headers a request may have (Go:
    /// `DefaultMaxHeaderValueCount`).
    pub header_lines: usize,
    /// How many connections are served at once. The Go program has no
    /// such limit: a connection there costs a few kilobytes, and here it
    /// costs a thread. Past it a caller is hung up on at once. (It used
    /// to wait to be let in, and while it waited nobody else was let in
    /// either.)
    pub connections: usize,
    /// How many of them one address may hold, so that one caller cannot
    /// take every place. An IPv6 address is counted under its first 64
    /// bits. This machine's own callers are not held to it.
    pub connections_per_address: usize,
    /// How many of the places are kept for this machine's own callers:
    /// the owner's wallet and tools are let in when callers from outside
    /// have taken all of theirs.
    pub connections_kept_for_this_machine: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            header_time: Duration::from_secs(10),
            request_time: Duration::from_secs(30),
            write_time: Duration::from_secs(120),
            idle_time: Duration::from_secs(120),
            // `MaxHeaderBytes` of 64 KiB, and the 4,096 bytes the Go
            // library allows on top.
            header_bytes: (64 << 10) + 4096,
            header_lines: 500,
            connections: 1024,
            connections_per_address: 32,
            connections_kept_for_this_machine: 64,
        }
    }
}

/// Why a caller was given no place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPlace {
    /// Every place a caller like this one may have is taken.
    AllTaken,
    /// This address holds as many as one address may.
    TooManyForItsAddress,
}

/// A fixed number of places, of which one address may hold only so many
/// and some are kept for this machine's own callers. The web server
/// gives its connections out of one of these, and the pages the answers
/// that are large and held until they are sent.
#[derive(Debug)]
pub struct Places {
    in_all: usize,
    per_address: usize,
    kept_for_this_machine: usize,
    /// How many are taken, and how many by each address from outside.
    taken: Mutex<(usize, HashMap<String, usize>)>,
}

/// One place, given back when this is let go.
#[derive(Debug)]
pub struct Place {
    places: Arc<Places>,
    /// The address it is counted under, if it is one from outside.
    counted_under: Option<String>,
}

impl Places {
    pub fn new(in_all: usize, per_address: usize, kept_for_this_machine: usize) -> Arc<Self> {
        Arc::new(Places {
            in_all,
            per_address,
            kept_for_this_machine,
            taken: Mutex::default(),
        })
    }

    /// Takes a place for a caller, by its address as it is written (and
    /// not its port). A caller whose address cannot be read is one from
    /// outside, counted under what it is called.
    pub fn take(self: &Arc<Self>, host: &str) -> Result<Place, NoPlace> {
        let own = parse_ip(host).is_some_and(is_loopback);
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let open_to_it = if own {
            self.in_all
        } else {
            self.in_all.saturating_sub(self.kept_for_this_machine)
        };
        if taken.0 >= open_to_it {
            return Err(NoPlace::AllTaken);
        }
        let counted_under = if own {
            None
        } else {
            let key = address_key(host);
            let held = taken.1.get(&key).copied().unwrap_or(0);
            if held >= self.per_address {
                return Err(NoPlace::TooManyForItsAddress);
            }
            taken.1.insert(key.clone(), held + 1);
            Some(key)
        };
        taken.0 += 1;
        Ok(Place {
            places: Arc::clone(self),
            counted_under,
        })
    }

    /// How many places are taken, and by how many addresses from outside.
    pub fn taken(&self) -> (usize, usize) {
        let taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        (taken.0, taken.1.len())
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = self
            .places
            .taken
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        taken.0 = taken.0.saturating_sub(1);
        if let Some(key) = &self.counted_under {
            match taken.1.get_mut(key) {
                Some(held) if *held > 1 => *held -= 1,
                _ => {
                    taken.1.remove(key);
                }
            }
        }
    }
}

/// What a page may read of a body at most before the caller is taken to
/// be sending too much (Go: `http.MaxBytesReader` in `/transaction`), and
/// how much of a body nobody read is still read off the connection so that
/// it can be used again (Go: `maxPostHandlerReadBytes`).
pub const BODY_READ_OFF_AT_MOST: u64 = 256 << 10;

/// An answer no longer than this is sent with its length, a longer one in
/// pieces (Go: `bufferBeforeChunkingSize`).
pub const SENT_WITH_ITS_LENGTH: usize = 2048;

/// How long a line of a body sent in pieces may be, its end counted, and
/// how far the lines after the last piece may run (Go: the 4,096 bytes
/// the server reads ahead).
const READ_AHEAD: usize = 4096;

/// The name of the thread one caller is served on. A fault while a page is
/// served ends that connection and nothing else, in Go's library as here;
/// the program knows such a thread by this name (`cvn_miner`, `main.rs`).
pub const CONNECTION_THREAD: &str = "web connection";

/// How much of an answer is handed to the system in one write.
const WRITTEN_AT_ONCE: usize = 64 << 10;

/// How much a body in pieces may carry beside its data before it is taken
/// for an attempt to keep the server reading (Go: `chunkedReader.excess`).
const PIECES_OVERHEAD_AT_MOST: i64 = 16 * 1024;

/// A request as the pages see it (Go: `http.Request`).
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    /// The address in the request line, as it came.
    pub target: Vec<u8>,
    pub address: Address,
    pub major: u8,
    pub minor: u8,
    /// The host the caller named: the host of a whole address in the
    /// request line, or else the `Host` header.
    pub host: String,
    /// Where the request came from, as "address:port".
    pub remote: String,
    /// The headers, by the names the Go library gives them.
    pub headers: Vec<(String, String)>,
}

impl Request {
    /// The first value of a header, or nothing.
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    }

    /// Whether the request came with a header of this name, whatever it
    /// holds.
    pub fn has_header(&self, name: &str) -> bool {
        self.headers.iter().any(|(key, _)| key == name)
    }

    fn at_least(&self, major: u8, minor: u8) -> bool {
        self.major > major || (self.major == major && self.minor >= minor)
    }
}

/// Something a page holds until its answer has been sent. The Go program's
/// pages give such things back when they return, which is after the
/// answer was written to the connection.
#[derive(Clone)]
pub struct UntilSent(pub Arc<dyn Any + Send + Sync>);

impl std::fmt::Debug for UntilSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UntilSent")
    }
}

/// An answer as a page gives it. The web server adds the rest.
#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
    /// Held until the answer has been sent.
    pub until_sent: Option<UntilSent>,
}

impl Response {
    pub fn new(status: u16) -> Self {
        Response {
            status,
            ..Response::default()
        }
    }

    /// Sets a header, in place of any value it had.
    pub fn set(&mut self, name: &str, value: impl AsRef<[u8]>) {
        self.headers.retain(|(key, _)| key != name);
        self.headers
            .push((name.to_string(), value.as_ref().to_vec()));
    }

    pub fn header(&self, name: &str) -> Option<&[u8]> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_slice())
    }
}

/// The body of a request, for the page that wants it.
pub trait Body {
    /// Reads the whole body if it is no longer than `limit` bytes. Nothing
    /// if it is longer, or could not be read to its end.
    fn read_all(&mut self, limit: u64) -> Option<Vec<u8>>;
}

/// The pages a web server answers with.
pub trait Site: Send + Sync {
    fn answer(&self, request: &Request, body: &mut dyn Body) -> Response;
}

/// The words that go with a status (Go: `http.StatusText`), for those a
/// node can send.
pub fn status_text(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        417 => "Expectation Failed",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Where the bytes of a connection come from.
pub trait Source {
    /// Reads some bytes, waiting no longer than until the moment given.
    fn read_some(&mut self, into: &mut [u8], until: Option<Instant>) -> io::Result<usize>;
}

impl Source for &TcpStream {
    fn read_some(&mut self, into: &mut [u8], until: Option<Instant>) -> io::Result<usize> {
        let wait = match until {
            None => None,
            Some(until) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Some(left)
            }
        };
        self.set_read_timeout(wait)?;
        self.read(into)
    }
}

impl Source for &[u8] {
    fn read_some(&mut self, into: &mut [u8], _until: Option<Instant>) -> io::Result<usize> {
        self.read(into)
    }
}

/// A connection's bytes, read ahead.
pub struct Incoming<S: Source> {
    source: S,
    held: Vec<u8>,
    /// How far into `held` has been used.
    used: usize,
    ended: bool,
}

/// Why a line did not come.
enum NoLine {
    /// The connection ended, after so many bytes of the line.
    Ended(usize),
    /// The lines took more room than they may.
    TooLarge,
    /// Nothing came in time, or the connection failed.
    Failed,
}

/// A line without its end.
struct Line {
    bytes: Vec<u8>,
    /// Whether a return stood before the newline that ended it.
    with_return: bool,
}

impl<S: Source> Incoming<S> {
    pub fn new(source: S) -> Self {
        Incoming {
            source,
            held: Vec::new(),
            used: 0,
            ended: false,
        }
    }

    fn waiting(&self) -> &[u8] {
        &self.held[self.used..]
    }

    /// Reads more from the connection. Nought means it has ended. What
    /// was used already is let go of first, so that no more is kept than
    /// has come and is still unread.
    fn more(&mut self, until: Option<Instant>) -> io::Result<usize> {
        if self.ended {
            return Ok(0);
        }
        if self.used > 0 {
            self.held.drain(..self.used);
            self.used = 0;
        }
        let mut piece = [0u8; READ_AHEAD];
        let got = self.source.read_some(&mut piece, until)?;
        if got == 0 {
            self.ended = true;
        }
        self.held.extend_from_slice(&piece[..got]);
        Ok(got)
    }

    /// Waits until so many bytes are there to be read, and says whether
    /// they are.
    fn has(&mut self, bytes: usize, until: Option<Instant>) -> bool {
        while self.waiting().len() < bytes {
            match self.more(until) {
                Ok(0) | Err(_) => return false,
                Ok(_) => {}
            }
        }
        true
    }

    /// The next byte, left where it is. Nothing if none comes.
    fn peek(&mut self, until: Option<Instant>) -> Option<u8> {
        self.has(1, until).then(|| self.waiting()[0])
    }

    /// Passes over so many bytes that are there.
    fn skip(&mut self, count: usize) {
        self.used += count.min(self.waiting().len());
    }

    /// One line without its end, which is a newline and perhaps a return
    /// before it. `room` is how many bytes the line may still take, its
    /// end counted, and is brought down by what the line took.
    fn line(&mut self, room: &mut usize, until: Option<Instant>) -> Result<Line, NoLine> {
        let mut looked = 0;
        loop {
            let waiting = self.waiting();
            if let Some(at) = waiting[looked..].iter().position(|&byte| byte == b'\n') {
                let end = looked + at;
                if end + 1 > *room {
                    return Err(NoLine::TooLarge);
                }
                let mut bytes = waiting[..end].to_vec();
                let with_return = bytes.last() == Some(&b'\r');
                if with_return {
                    bytes.pop();
                }
                self.used += end + 1;
                *room -= end + 1;
                return Ok(Line { bytes, with_return });
            }
            looked = waiting.len();
            if looked >= *room {
                return Err(NoLine::TooLarge);
            }
            match self.more(until) {
                Ok(0) => return Err(NoLine::Ended(looked)),
                Ok(_) => {}
                Err(_) => return Err(NoLine::Failed),
            }
        }
    }

    /// Takes up to so many bytes that are already there or arrive.
    fn take(&mut self, most: usize, until: Option<Instant>) -> io::Result<Vec<u8>> {
        if self.waiting().is_empty() && self.more(until)? == 0 {
            return Ok(Vec::new());
        }
        let count = most.min(self.waiting().len());
        let taken = self.waiting()[..count].to_vec();
        self.used += count;
        Ok(taken)
    }
}

/// Why a request was not handed to the pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Nothing is said: the caller sent nothing, or took too long.
    Silent,
    /// The caller is told, and the connection ends. The text follows the
    /// number in the first line and is the whole body.
    Told(u16, &'static str),
    /// A way of sending the body that is not known (Go: 501 with a body
    /// of its own).
    UnknownEncoding,
}

const BAD: Refusal = Refusal::Told(400, "Bad Request");
const TOO_LARGE: Refusal = Refusal::Told(431, "Request Header Fields Too Large");

/// What follows the headers of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    /// So many bytes.
    Length(u64),
    Pieces,
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// The name of a header as the Go library keeps it: the first letter and
/// each letter after a hyphen in capitals. A name with a space in it is
/// kept as it came, and one with any other byte no name may hold is no
/// name (Go: `canonicalMIMEHeaderKey`).
fn header_name(raw: &[u8]) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let mut with_space = false;
    for &byte in raw {
        if is_token_byte(byte) {
            continue;
        }
        if byte == b' ' {
            with_space = true;
            continue;
        }
        return None;
    }
    let mut name = String::with_capacity(raw.len());
    let mut upper = true;
    for &byte in raw {
        let letter = if with_space {
            byte
        } else if upper {
            byte.to_ascii_uppercase()
        } else {
            byte.to_ascii_lowercase()
        };
        name.push(char::from(letter));
        upper = byte == b'-';
    }
    Some(name)
}

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn trim(text: &[u8]) -> &[u8] {
    let start = text
        .iter()
        .position(|&byte| !is_blank(byte))
        .unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|&byte| !is_blank(byte))
        .map_or(start, |at| at + 1);
    &text[start..end]
}

/// Whether a header's value names a word, as one of the words between its
/// commas and spaces, in letters large or small (Go: `hasToken`).
fn has_token(value: &str, token: &str) -> bool {
    let (value, token) = (value.as_bytes(), token.as_bytes());
    if token.is_empty() || token.len() > value.len() {
        return false;
    }
    let boundary = |byte: u8| byte == b' ' || byte == b',' || byte == b'\t';
    (0..=value.len() - token.len()).any(|start| {
        let end = start + token.len();
        (start == 0 || boundary(value[start - 1]))
            && (end == value.len() || boundary(value[end]))
            && value[start..end].eq_ignore_ascii_case(token)
    })
}

/// Whether any value of a header holds a word between its commas (Go:
/// `httpguts.HeaderValuesContainsToken`).
fn values_contain(headers: &[(String, String)], name: &str, token: &str) -> bool {
    headers
        .iter()
        .filter(|(key, _)| key == name)
        .flat_map(|(_, value)| value.split(','))
        .any(|word| trim(word.as_bytes()).eq_ignore_ascii_case(token.as_bytes()))
}

/// What a `Host` header may hold (Go: `httpguts.ValidHostHeader`).
fn valid_host_header(host: &str) -> bool {
    host.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"!$%&'()*+,-.:;=[]_~".contains(&byte))
}

/// Reads the version at the end of a request line (Go:
/// `http.ParseHTTPVersion`).
fn parse_version(text: &[u8]) -> Option<(u8, u8)> {
    match text {
        b"HTTP/1.1" => return Some((1, 1)),
        b"HTTP/1.0" => return Some((1, 0)),
        _ => {}
    }
    if text.len() != 8 || &text[..5] != b"HTTP/" || text[6] != b'.' {
        return None;
    }
    let digit = |byte: u8| byte.is_ascii_digit().then(|| byte - b'0');
    Some((digit(text[5])?, digit(text[7])?))
}

/// What was wrong with a run of header lines.
enum NoHeaders {
    /// A line that is no header line.
    Malformed,
    /// More lines, or longer ones, than may be.
    TooLarge,
    /// The connection ended in the middle of them.
    Ended,
    /// Nothing came in time, or the connection failed.
    Failed,
}

impl From<NoLine> for NoHeaders {
    fn from(fault: NoLine) -> Self {
        match fault {
            NoLine::Ended(_) => NoHeaders::Ended,
            NoLine::TooLarge => NoHeaders::TooLarge,
            NoLine::Failed => NoHeaders::Failed,
        }
    }
}

/// Reads header lines up to the empty line that ends them, as the Go
/// library reads them (`readMIMEHeader` and `readContinuedLineSlice` of
/// `net/textproto`).
///
/// A line must hold a colon. A line that begins with a blank goes on from
/// the one before it: its blanks are passed over, and what is left of it
/// is joined on after one space. The value of a header is what follows
/// the colon without the blanks before it; blanks at its end stay only
/// where a line that went on brought nothing.
fn read_header_lines<S: Source>(
    incoming: &mut Incoming<S>,
    room: &mut usize,
    until: Option<Instant>,
    most: usize,
) -> Result<Vec<(String, String)>, NoHeaders> {
    let mut headers = Vec::new();
    if incoming.peek(until).is_some_and(is_blank) {
        // The first line may not begin with a blank. The Go library reads
        // up to eighty bytes of it to say what was wrong.
        let line = incoming.line(room, until)?;
        return Err(if line.bytes.len() > 80 {
            NoHeaders::TooLarge
        } else {
            NoHeaders::Malformed
        });
    }
    loop {
        let line = incoming.line(room, until)?.bytes;
        if line.is_empty() {
            return Ok(headers);
        }
        if !line.contains(&b':') {
            return Err(NoHeaders::Malformed);
        }
        let mut whole = trim(&line).to_vec();
        while incoming.peek(until).is_some_and(is_blank) {
            while incoming.peek(until).is_some_and(is_blank) {
                // The blanks count against the room the lines may take.
                // Without this a caller could send blanks without end,
                // and be read until its time ran out.
                if *room == 0 {
                    return Err(NoHeaders::TooLarge);
                }
                incoming.skip(1);
                *room -= 1;
            }
            whole.push(b' ');
            let more = incoming.line(room, until)?.bytes;
            whole.extend_from_slice(trim(&more));
        }
        let colon = whole
            .iter()
            .position(|&byte| byte == b':')
            .ok_or(NoHeaders::Malformed)?;
        let name = header_name(&whole[..colon]).ok_or(NoHeaders::Malformed)?;
        let value = &whole[colon + 1..];
        if value
            .iter()
            .any(|&byte| (byte < b' ' && byte != b'\t') || byte == 0x7f)
        {
            return Err(NoHeaders::Malformed);
        }
        if headers.len() >= most {
            return Err(NoHeaders::TooLarge);
        }
        let start = value
            .iter()
            .position(|&byte| !is_blank(byte))
            .unwrap_or(value.len());
        headers.push((name, String::from_utf8_lossy(&value[start..]).into_owned()));
    }
}

/// Reads one request up to its body (Go: `http.readRequest`, and what
/// `conn.readRequest` of the server checks after it). What is wrong with
/// a request is said as soon as it is met, not when all of it has come.
fn read_head<S: Source>(
    incoming: &mut Incoming<S>,
    limits: &Limits,
    until: Option<Instant>,
    after_post: bool,
) -> Result<(Request, Framing), Refusal> {
    let mut room = limits.header_bytes;
    if after_post {
        // Up to four returns and newlines after a POST are passed over:
        // some old programs send them.
        let stray = incoming
            .waiting()
            .iter()
            .take(4)
            .take_while(|&&byte| byte == b'\r' || byte == b'\n')
            .count();
        incoming.skip(stray);
    }

    // The request line: a method, an address and a version, with one
    // space between them.
    let line = match incoming.line(&mut room, until) {
        Ok(line) => line.bytes,
        // A caller that connected and sent nothing is not told anything.
        Err(NoLine::Ended(0)) => return Err(Refusal::Silent),
        // The connection ended in the middle of the line: what came of it
        // is read as the line.
        Err(NoLine::Ended(_)) => {
            let rest = incoming.waiting().to_vec();
            incoming.skip(rest.len());
            rest
        }
        Err(NoLine::TooLarge) => return Err(TOO_LARGE),
        Err(NoLine::Failed) => return Err(Refusal::Silent),
    };
    let mut request = Request::default();
    let space = line.iter().position(|&byte| byte == b' ').ok_or(BAD)?;
    let (method, rest) = (&line[..space], &line[space + 1..]);
    let second = rest.iter().position(|&byte| byte == b' ').ok_or(BAD)?;
    let (target, version) = (&rest[..second], &rest[second + 1..]);
    if method.is_empty() || !method.iter().all(|&byte| is_token_byte(byte)) {
        return Err(BAD);
    }
    request.method = String::from_utf8_lossy(method).into_owned();
    (request.major, request.minor) = parse_version(version).ok_or(BAD)?;
    request.target = target.to_vec();
    // CONNECT names a host and a port, not a path.
    let just_authority = request.method == "CONNECT" && !target.starts_with(b"/");
    let parsed = if just_authority {
        let mut whole = b"http://".to_vec();
        whole.extend_from_slice(target);
        parse_request_address(&whole).map(|mut address| {
            address.scheme.clear();
            address
        })
    } else {
        parse_request_address(target)
    };
    request.address = parsed.ok_or(BAD)?;

    request.headers =
        read_header_lines(incoming, &mut room, until, limits.header_lines).map_err(|fault| {
            match fault {
                NoHeaders::Malformed | NoHeaders::Ended => BAD,
                NoHeaders::TooLarge => TOO_LARGE,
                NoHeaders::Failed => Refusal::Silent,
            }
        })?;
    let hosts: Vec<&str> = request
        .headers
        .iter()
        .filter(|(name, _)| name == "Host")
        .map(|(_, value)| value.as_str())
        .collect();
    if hosts.len() > 1 {
        return Err(BAD);
    }
    request.host = if request.address.host.is_empty() {
        hosts.first().copied().unwrap_or("").to_string()
    } else {
        request.address.host.clone()
    };

    // How the body is sent. Pieces are known only to callers that speak
    // version 1.1 or later; from an older one the header is passed over.
    let encodings: Vec<&str> = request
        .headers
        .iter()
        .filter(|(name, _)| name == "Transfer-Encoding")
        .map(|(_, value)| value.as_str())
        .collect();
    let mut pieces = false;
    if !encodings.is_empty() && request.at_least(1, 1) {
        if encodings.len() != 1 || !encodings[0].eq_ignore_ascii_case("chunked") {
            return Err(Refusal::UnknownEncoding);
        }
        pieces = true;
    }
    let lengths: Vec<&[u8]> = request
        .headers
        .iter()
        .filter(|(name, _)| name == "Content-Length")
        .map(|(_, value)| trim(value.as_bytes()))
        .collect();
    let mut length = 0u64;
    if let Some(first) = lengths.first() {
        if lengths.iter().any(|other| other != first) {
            return Err(BAD);
        }
        // Digits and nothing else, and no more than 63 bits.
        let text = std::str::from_utf8(first).map_err(|_| BAD)?;
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(BAD);
        }
        length = text
            .parse::<u64>()
            .ok()
            .filter(|&length| length <= i64::MAX as u64)
            .ok_or(BAD)?;
    }
    if pieces {
        // What a body in pieces says will follow it may not be one of the
        // headers that say how the body itself is sent (Go: `fixTrailer`).
        let mut named = 0usize;
        for (_, value) in request.headers.iter().filter(|(name, _)| name == "Trailer") {
            for key in value.split(',') {
                named += 1;
                let key = header_name(trim(key.as_bytes())).unwrap_or_default();
                if matches!(
                    key.as_str(),
                    "Transfer-Encoding" | "Trailer" | "Content-Length"
                ) {
                    return Err(BAD);
                }
            }
        }
        if named > limits.header_lines {
            return Err(TOO_LARGE);
        }
    }
    let framing = if pieces {
        Framing::Pieces
    } else {
        Framing::Length(length)
    };

    // What the server asks of a request beyond its being readable.
    if request.major != 1 {
        let begins_version_two = (request.major, request.minor) == (2, 0)
            && request.method == "PRI"
            && request.target == b"*";
        if !begins_version_two {
            return Err(Refusal::Told(
                505,
                "HTTP Version Not Supported: unsupported protocol version",
            ));
        }
    }
    let begins_version_two = request.method == "PRI"
        && request.headers.is_empty()
        && request.address.path == b"*"
        && (request.major, request.minor) == (2, 0);
    if request.at_least(1, 1)
        && hosts.is_empty()
        && !begins_version_two
        && request.method != "CONNECT"
    {
        return Err(Refusal::Told(
            400,
            "Bad Request: missing required Host header",
        ));
    }
    if hosts.len() == 1 && !valid_host_header(hosts[0]) {
        return Err(Refusal::Told(400, "Bad Request: malformed Host header"));
    }
    if request
        .headers
        .iter()
        .any(|(name, _)| !name.bytes().all(is_token_byte))
    {
        return Err(Refusal::Told(400, "Bad Request: invalid header name"));
    }
    Ok((request, framing))
}

/// Reads a request from its bytes, as the web server reads one from a
/// connection, without its body. For tests, and for whoever holds a
/// request in memory.
pub fn request_from_bytes(raw: &[u8], remote: &str) -> Result<Request, Refusal> {
    let mut incoming = Incoming::new(raw);
    let (mut request, _) = read_head(&mut incoming, &Limits::default(), None, false)?;
    request.remote = remote.to_string();
    Ok(request)
}

/// The body of a request that is in memory already. For tests.
pub struct BodyInMemory(pub Vec<u8>);

impl Body for BodyInMemory {
    fn read_all(&mut self, limit: u64) -> Option<Vec<u8>> {
        (self.0.len() as u64 <= limit).then(|| self.0.clone())
    }
}

/// How the body of a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyState {
    /// Some of it has not been read.
    Unread,
    /// All of it was read.
    AtItsEnd,
    /// The connection ended before the length that was said. Whoever was
    /// reading has been told.
    EndedEarly,
    /// Its pieces were not as pieces are written, or it stopped coming.
    Broken,
}

/// The body of a request on a connection.
struct BodyOnTheLine<'a, S: Source, W: Write> {
    incoming: &'a mut Incoming<S>,
    out: &'a mut W,
    framing: Framing,
    /// For a body of a said length: how much is still to come.
    left: u64,
    /// For a body in pieces: how much of the piece being read is left.
    piece_left: u64,
    /// For a body in pieces: how much it has carried beside its data,
    /// over what a body may.
    overhead: i64,
    state: BodyState,
    until: Option<Instant>,
    /// The caller waits to be told to go on before it sends the body.
    asks_to_go_on: bool,
    told_to_go_on: bool,
    /// A page was refused more than it would read.
    too_large: bool,
}

/// Reads the size of a piece: hexadecimal digits, at most sixteen (Go:
/// `parseHexUint`).
fn piece_size(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    let mut size = 0u64;
    for &digit in digits {
        size = size << 4 | u64::from(char::from(digit).to_digit(16)?);
    }
    Some(size)
}

impl<S: Source, W: Write> BodyOnTheLine<'_, S, W> {
    /// Whether some of the body may still be on its way (Go:
    /// `body.bodyRemains`).
    fn remains(&self) -> bool {
        matches!(self.state, BodyState::Unread | BodyState::Broken)
    }

    /// The next bytes of the body, at most `most` of them. Nothing at all
    /// at its end.
    fn next(&mut self, most: usize) -> Vec<u8> {
        if self.state != BodyState::Unread || most == 0 {
            return Vec::new();
        }
        if self.asks_to_go_on && !self.told_to_go_on {
            self.told_to_go_on = true;
            let _ = self.out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
            let _ = self.out.flush();
        }
        match self.framing {
            Framing::Length(_) => {
                if self.left == 0 {
                    self.state = BodyState::AtItsEnd;
                    return Vec::new();
                }
                let want = most.min(usize::try_from(self.left).unwrap_or(usize::MAX));
                match self.incoming.take(want, self.until) {
                    Ok(bytes) if bytes.is_empty() => {
                        self.state = BodyState::EndedEarly;
                        bytes
                    }
                    Ok(bytes) => {
                        self.left -= bytes.len() as u64;
                        if self.left == 0 {
                            self.state = BodyState::AtItsEnd;
                        }
                        bytes
                    }
                    Err(_) => {
                        self.state = BodyState::Broken;
                        Vec::new()
                    }
                }
            }
            Framing::Pieces => self.next_of_pieces(most).unwrap_or_else(|| {
                self.state = BodyState::Broken;
                Vec::new()
            }),
        }
    }

    /// Reads the line that begins a piece and gives the piece's size (Go:
    /// `chunkedReader.beginChunk`, `readChunkLine`). The line must end in
    /// a return and a newline and hold no other return, and with its end
    /// be no longer than the server reads ahead.
    fn begin_piece(&mut self) -> Option<u64> {
        let mut room = READ_AHEAD;
        let line = self.incoming.line(&mut room, self.until).ok()?;
        if !line.with_return || line.bytes.contains(&b'\r') {
            return None;
        }
        self.overhead += line.bytes.len() as i64 + 2;
        // Blanks at the end are taken off, then a note after a semicolon.
        // What is left must be the size and nothing else.
        let end = line
            .bytes
            .iter()
            .rposition(|&byte| !is_blank(byte))
            .map_or(0, |at| at + 1);
        let size = line.bytes[..end]
            .split(|&byte| byte == b';')
            .next()
            .unwrap_or(&[]);
        let size = piece_size(size)?;
        // Sixteen bytes beside the data are allowed for each piece, and
        // twice the data itself. More than that, added up, and the body
        // is taken for an attempt to keep the server reading.
        let allowed = i64::try_from(size)
            .ok()
            .and_then(|size| size.checked_mul(2))
            .and_then(|twice| twice.checked_add(16))
            .unwrap_or(i64::MAX);
        self.overhead = self.overhead.saturating_sub(allowed).max(0);
        if self.overhead > PIECES_OVERHEAD_AT_MOST {
            return None;
        }
        Some(size)
    }

    /// Reads what follows the last piece: nothing, or header lines up to
    /// an empty line, all of it within what the server reads ahead (Go:
    /// `body.readTrailer`).
    fn after_the_last_piece(&mut self) -> Option<()> {
        if !self.incoming.has(2, self.until) {
            return None;
        }
        if &self.incoming.waiting()[..2] == b"\r\n" {
            self.incoming.skip(2);
            return Some(());
        }
        // The lines must end in sight.
        let mut ends = false;
        loop {
            let waiting = self.incoming.waiting();
            let within = &waiting[..waiting.len().min(READ_AHEAD)];
            if within.windows(4).any(|four| four == b"\r\n\r\n") {
                ends = true;
                break;
            }
            if waiting.len() >= READ_AHEAD {
                break;
            }
            if !matches!(self.incoming.more(self.until), Ok(got) if got > 0) {
                break;
            }
        }
        if !ends {
            return None;
        }
        let mut room = READ_AHEAD;
        read_header_lines(self.incoming, &mut room, self.until, usize::MAX).ok()?;
        Some(())
    }

    fn next_of_pieces(&mut self, most: usize) -> Option<Vec<u8>> {
        if self.piece_left == 0 {
            let size = self.begin_piece()?;
            if size == 0 {
                self.after_the_last_piece()?;
                self.state = BodyState::AtItsEnd;
                return Some(Vec::new());
            }
            self.piece_left = size;
        }
        let want = most.min(usize::try_from(self.piece_left).unwrap_or(usize::MAX));
        let bytes = self.incoming.take(want, self.until).ok()?;
        if bytes.is_empty() {
            return None;
        }
        self.piece_left -= bytes.len() as u64;
        if self.piece_left == 0 {
            // A return and a newline close every piece.
            if !self.incoming.has(2, self.until) || &self.incoming.waiting()[..2] != b"\r\n" {
                self.state = BodyState::Broken;
                return Some(bytes);
            }
            self.incoming.skip(2);
        }
        Some(bytes)
    }
}

impl<S: Source, W: Write> Body for BodyOnTheLine<'_, S, W> {
    fn read_all(&mut self, limit: u64) -> Option<Vec<u8>> {
        let mut all = Vec::new();
        loop {
            // One byte more than may be read tells a body that is too
            // long from one that is just long enough.
            let room = limit + 1 - all.len() as u64;
            let bytes = self.next(usize::try_from(room).unwrap_or(usize::MAX));
            all.extend_from_slice(&bytes);
            if all.len() as u64 > limit {
                self.too_large = true;
                return None;
            }
            match self.state {
                BodyState::Unread => {}
                BodyState::AtItsEnd => return Some(all),
                BodyState::EndedEarly | BodyState::Broken => return None,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// A moment as the `Date` header writes it.
pub fn http_date(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (days, of_day) = (seconds / 86400, seconds % 86400);
    // Days since 1 January 1970 to a year, a month and a day.
    let shifted = days as i64 + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        day,
        MONTHS[(month - 1) as usize],
        year,
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60
    )
}

/// What became of the part of a body no page read.
#[derive(Debug, Clone, Copy, Default)]
struct Leftover {
    /// There was more of it than is read off a connection.
    too_large: bool,
    /// It could not be read off, and the connection cannot be used again.
    close: bool,
}

/// What the web server knows of a request when it writes the answer.
struct Asked<'a> {
    request: &'a Request,
    /// The caller asked for the connection to end after the answer, or
    /// speaks a version in which it ends unless asked otherwise.
    wants_close: bool,
    /// The connection ends after this answer, whatever the caller asked.
    close_after: bool,
}

/// An answer as it goes down the connection: what comes before the page's
/// body, whether the body is sent, and what comes after it. The body is
/// not copied in here: a page of blocks is megabytes, and a caller may
/// take minutes over it.
struct Framed {
    before: Vec<u8>,
    with_body: bool,
    after: &'static [u8],
    /// Whether the connection ends after it.
    close_after: bool,
}

/// Sends an answer, taking no longer over it than until the moment given.
/// A short one goes in one piece, as it always did.
fn write_answer(
    stream: &TcpStream,
    framed: &Framed,
    body: &[u8],
    until: Instant,
) -> io::Result<()> {
    if !framed.with_body {
        return write_until(stream, &framed.before, until);
    }
    if body.len() <= WRITTEN_AT_ONCE {
        let mut all = Vec::with_capacity(framed.before.len() + body.len() + framed.after.len());
        all.extend_from_slice(&framed.before);
        all.extend_from_slice(body);
        all.extend_from_slice(framed.after);
        return write_until(stream, &all, until);
    }
    write_until(stream, &framed.before, until)?;
    write_until(stream, body, until)?;
    write_until(stream, framed.after, until)
}

/// Frames an answer as the Go library's web server writes it (Go:
/// `chunkWriter.writeHeader`), and says whether the connection ends after
/// it. `read_off` reads what is left of the request's body off the
/// connection; it is asked to only if the connection is to be used again.
fn answer_bytes(
    asked: &Asked<'_>,
    response: &Response,
    date: &str,
    read_off: &mut dyn FnMut() -> Leftover,
) -> Framed {
    let request = asked.request;
    let is_head = request.method == "HEAD";
    let is_connect = request.method == "CONNECT";
    let status = response.status;
    let body_allowed = !(100..=199).contains(&status) && status != 204 && status != 304;
    let modern = request.at_least(1, 1);
    let connect_went_well = is_connect && (200..=299).contains(&status);
    let mut headers: Vec<(String, Vec<u8>)> = response.headers.clone();
    let has =
        |headers: &[(String, Vec<u8>)], name: &str| headers.iter().any(|(key, _)| key == name);

    // The length is said for an answer short enough to be held back until
    // the page has finished it.
    let mut length: Option<usize> = None;
    if !has(&headers, "Content-Length")
        && body_allowed
        && !connect_went_well
        && response.body.len() <= SENT_WITH_ITS_LENGTH
        && (!is_head || !response.body.is_empty())
    {
        length = Some(response.body.len());
    }
    let has_length = length.is_some() || has(&headers, "Content-Length");

    let wants_keep_alive = (request.major, request.minor) == (1, 0)
        && has_token(request.header("Connection"), "keep-alive");
    let mut close_after = false;
    let mut connection: Option<&str> = None;
    if wants_keep_alive && (is_head || has_length || !body_allowed) {
        if !has(&headers, "Connection") {
            connection = Some("keep-alive");
        }
    } else if !modern || asked.wants_close {
        close_after = true;
    }
    if response.header("Connection") == Some(b"close") {
        close_after = true;
    }
    // What the server found out while the page was at work: a body larger
    // than the page would read, a caller left waiting to be told to go on,
    // a request to be joined through.
    if asked.close_after || is_connect {
        close_after = true;
    }
    if !close_after {
        let leftover = read_off();
        if leftover.close {
            close_after = true;
        }
        if leftover.too_large {
            close_after = true;
            headers.retain(|(key, _)| key != "Connection");
            connection = Some("close");
        }
    }
    let mut in_pieces = false;
    if is_head || !body_allowed || connect_went_well || has_length {
    } else if modern {
        in_pieces = true;
    } else {
        // An older caller knows no pieces: the end of the connection is
        // the end of the answer.
        close_after = true;
    }
    let says_close = headers
        .iter()
        .find(|(key, _)| key == "Connection")
        .is_some_and(|(_, value)| has_token(&String::from_utf8_lossy(value), "close"));
    if close_after && !says_close {
        // The caller is told the connection ends, if it speaks a version
        // in which that needs saying. An older caller is told nothing, not
        // even that it is kept on the line.
        headers.retain(|(key, _)| key != "Connection");
        connection = (modern && !connect_went_well).then_some("close");
    }

    let mut out = Vec::with_capacity(512);
    out.extend_from_slice(if modern { b"HTTP/1.1 " } else { b"HTTP/1.0 " });
    out.extend_from_slice(format!("{status} {}\r\n", status_text(status)).as_bytes());
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, value) in &headers {
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("Date: {date}\r\n").as_bytes());
    if let Some(length) = length {
        out.extend_from_slice(format!("Content-Length: {length}\r\n").as_bytes());
    }
    if let Some(connection) = connection {
        out.extend_from_slice(format!("Connection: {connection}\r\n").as_bytes());
    }
    if in_pieces {
        out.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
    }
    out.extend_from_slice(b"\r\n");
    let with_body = !is_head && body_allowed;
    let mut after: &'static [u8] = b"";
    if with_body && in_pieces {
        // The whole answer as one piece, and the piece of no bytes that
        // ends it.
        out.extend_from_slice(format!("{:x}\r\n", response.body.len()).as_bytes());
        after = b"\r\n0\r\n\r\n";
    }
    Framed {
        before: out,
        with_body,
        after,
        close_after,
    }
}

/// Writes all of an answer, taking no longer over it than until the moment
/// given, however slowly the caller takes it.
fn write_until(mut stream: &TcpStream, bytes: &[u8], until: Instant) -> io::Result<()> {
    let mut written = 0;
    while written < bytes.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(left))?;
        // A piece at a time: some systems take the whole of one large
        // write into their own keeping at once, however slowly the caller
        // takes it, and the time would then never be looked at again.
        let end = bytes.len().min(written + WRITTEN_AT_ONCE);
        match stream.write(&bytes[written..end]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => written += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    stream.flush()
}

/// Waits a moment for the caller to hang up before hanging up. Without
/// it, bytes the caller sent and nobody read can make its machine throw
/// the answer away unread.
fn hang_up(mut stream: &TcpStream) {
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    let until = Instant::now() + Duration::from_millis(500);
    let mut unread = [0u8; READ_AHEAD];
    while let Ok(got) = stream.read_some(&mut unread, Some(until)) {
        if got == 0 {
            break;
        }
    }
}

/// Serves one connection until it ends (Go: `conn.serve`).
pub fn serve_connection(stream: TcpStream, remote: SocketAddr, site: &dyn Site, limits: &Limits) {
    let stream = &stream;
    let mut out = stream;
    let mut incoming = Incoming::new(stream);
    // As Go's library writes a caller's address. On a port that listens
    // on every address of the machine an IPv4 caller arrives written
    // inside an IPv6 address, and is the IPv4 address all the same.
    let remote = join_host_port(&ip_text(remote.ip()), &remote.port().to_string());
    let mut first = true;
    let mut last_method = String::new();
    loop {
        if !first {
            // The next request must begin within the time a connection
            // may stay idle, and its first four bytes must come.
            let idle_until = Instant::now() + limits.idle_time;
            if !incoming.has(4, Some(idle_until)) {
                return;
            }
        }
        let began = Instant::now();
        let head = read_head(
            &mut incoming,
            limits,
            Some(began + limits.header_time),
            !first && last_method == "POST",
        );
        first = false;
        let write_by = Instant::now() + limits.write_time;
        let (mut request, framing) = match head {
            Ok(head) => head,
            Err(Refusal::Silent) => return,
            Err(refusal) => {
                let (line, body) = match refusal {
                    Refusal::Told(status, text) => (format!("{status} {text}"), None),
                    _ => (
                        "501 Not Implemented".to_string(),
                        Some("Unsupported transfer encoding"),
                    ),
                };
                let body = body.unwrap_or(&line);
                let told = format!(
                    "HTTP/1.1 {line}\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n{body}"
                );
                let _ = write_until(stream, told.as_bytes(), write_by);
                hang_up(stream);
                return;
            }
        };
        request.remote = remote.clone();
        last_method = request.method.clone();

        let modern = request.at_least(1, 1);
        let expects = request.header("Expect");
        let asks_to_go_on = has_token(expects, "100-continue");
        // Go: `shouldClose`, and `Request.wantsClose`.
        let should_close = if (request.major, request.minor) == (1, 0) {
            values_contain(&request.headers, "Connection", "close")
                || !values_contain(&request.headers, "Connection", "keep-alive")
        } else {
            request.major < 1 || values_contain(&request.headers, "Connection", "close")
        };
        let wants_close = should_close || has_token(request.header("Connection"), "close");
        let date = http_date(SystemTime::now());

        if !asks_to_go_on && !expects.is_empty() {
            // Something is expected that this server does not do.
            let mut response = Response::new(417);
            response.set("Connection", "close");
            let asked = Asked {
                request: &request,
                wants_close,
                close_after: false,
            };
            let framed = answer_bytes(&asked, &response, &date, &mut Leftover::default);
            let _ = write_answer(stream, &framed, &response.body, write_by);
            hang_up(stream);
            return;
        }

        let has_body = framing != Framing::Length(0);
        let mut body = BodyOnTheLine {
            incoming: &mut incoming,
            out: &mut out,
            framing,
            left: match framing {
                Framing::Length(length) => length,
                Framing::Pieces => 0,
            },
            piece_left: 0,
            overhead: 0,
            state: if has_body {
                BodyState::Unread
            } else {
                BodyState::AtItsEnd
            },
            until: Some(began + limits.request_time),
            asks_to_go_on: asks_to_go_on && modern && has_body,
            told_to_go_on: false,
            too_large: false,
        };
        let response = if request.target == b"*" {
            // A request about the server itself and no page of it.
            if request.method == "OPTIONS" {
                let mut response = Response::new(200);
                response.set("Content-Length", "0");
                if has_body {
                    let _ = body.read_all(4 << 10);
                }
                response
            } else {
                let mut response = Response::new(400);
                if modern {
                    response.set("Connection", "close");
                }
                response
            }
        } else {
            site.answer(&request, &mut body)
        };

        // A body larger than a page would read ends the connection. So
        // does a caller that asked whether to send its body, if the body
        // may still be on its way: what comes next on the connection
        // cannot be told.
        let asked = Asked {
            request: &request,
            wants_close,
            close_after: body.too_large || (body.asks_to_go_on && body.remains()),
        };
        // What is left of the body is read off the connection, so that
        // the next request can be read from it. Not without end: past a
        // quarter of a megabyte the connection is given up instead.
        let mut read_off = || {
            let mut leftover = Leftover::default();
            match body.state {
                // A page read it to its end.
                BodyState::AtItsEnd => return leftover,
                BodyState::EndedEarly | BodyState::Unread
                    if matches!(body.framing, Framing::Length(_))
                        && body.left >= BODY_READ_OFF_AT_MOST =>
                {
                    // A said length that leaves so much still to come is
                    // not read off, whether or not it is still coming.
                    leftover.too_large = true;
                    return leftover;
                }
                // A page read it to where it ended early.
                BodyState::EndedEarly => return leftover,
                BodyState::Broken => {
                    leftover.close = true;
                    return leftover;
                }
                BodyState::Unread => {}
            }
            let mut read = 0u64;
            while body.state == BodyState::Unread && read <= BODY_READ_OFF_AT_MOST {
                let room = BODY_READ_OFF_AT_MOST + 1 - read;
                read += body.next(usize::try_from(room).unwrap_or(usize::MAX)).len() as u64;
            }
            match body.state {
                BodyState::Unread => leftover.too_large = true,
                // It broke, or ended early, while it was being read off.
                BodyState::Broken | BodyState::EndedEarly => leftover.close = true,
                BodyState::AtItsEnd => {}
            }
            leftover
        };
        let framed = answer_bytes(&asked, &response, &date, &mut read_off);
        let close_after = framed.close_after;
        if write_answer(stream, &framed, &response.body, write_by).is_err() {
            return;
        }
        // What a page held until its answer was sent is let go of here.
        drop(response);
        if close_after {
            hang_up(stream);
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// Listening
// ---------------------------------------------------------------------------

/// A web server that is running.
pub struct Serving {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
}

impl Serving {
    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Lets no more callers in. Connections that are open are served to
    /// their end.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        // The thread that lets callers in is waiting for one. A server
        // that listens on every address is called on this machine's own.
        let mut call = self.address;
        if call.ip().is_unspecified() {
            call.set_ip(match call {
                SocketAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
                SocketAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
            });
        }
        let _ = TcpStream::connect_timeout(&call, Duration::from_secs(1));
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Answers requests on an address for as long as the program runs, each
/// connection on a thread of its own (Go: `serveHTTP`). It gives back as
/// soon as it listens.
pub fn serve(address: &str, site: Arc<dyn Site>, limits: Limits) -> io::Result<Serving> {
    serve_on(TcpListener::bind(address)?, site, limits)
}

/// The same, on a port that is open already.
pub fn serve_on(listener: TcpListener, site: Arc<dyn Site>, limits: Limits) -> io::Result<Serving> {
    let serving = Serving {
        address: listener.local_addr()?,
        stopping: Arc::new(AtomicBool::new(false)),
    };
    let stopping = Arc::clone(&serving.stopping);
    let places = Places::new(
        limits.connections,
        limits.connections_per_address,
        limits.connections_kept_for_this_machine,
    );
    std::thread::Builder::new()
        .name("web server".to_string())
        .spawn(move || {
            // How long to wait after the system refused to hand over a
            // caller: from five thousandths of a second, doubling to one
            // second, as the Go library waits.
            let mut wait = Duration::ZERO;
            loop {
                let accepted = listener.accept();
                if stopping.load(Ordering::SeqCst) {
                    return;
                }
                let (stream, remote) = match accepted {
                    Ok(accepted) => accepted,
                    Err(_) => {
                        wait = (wait * 2).clamp(Duration::from_millis(5), Duration::from_secs(1));
                        std::thread::sleep(wait);
                        continue;
                    }
                };
                wait = Duration::ZERO;
                // A caller for whom there is no place is hung up on, with
                // nothing said, and the next caller is looked at. Nobody
                // waits here: a caller from outside that held every place
                // would otherwise keep this machine's own callers out,
                // for whom places are kept.
                let Ok(place) = places.take(&ip_text(remote.ip())) else {
                    drop(stream);
                    continue;
                };
                let (site, limits) = (Arc::clone(&site), limits.clone());
                // A machine that will start no more threads: the caller
                // is hung up on, and its place is free again.
                let _ = std::thread::Builder::new()
                    .name(CONNECTION_THREAD.to_string())
                    .spawn(move || {
                        let _place = place;
                        serve_connection(stream, remote, &*site, &limits);
                    });
            }
        })?;
    Ok(serving)
}
