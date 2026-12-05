//! Asking a web proxy for a plain page.
//!
//! A seed's address is a plain one (`http://host:port`). For such an
//! address Go's web client does not ask a web proxy for a tunnel: it asks
//! the proxy for the page, with the whole address in the first line of the
//! request. Many proxies give a tunnel to port 443 and to no other (Squid
//! and Privoxy as they are installed), so a wallet that asked for a tunnel
//! would reach no seed where the Go wallet reaches them all. The web
//! library used elsewhere in this program only tunnels, so this one request
//! is written by hand, and held to what Go's client sends in
//! `vectors/wallet_proxy.json`.
//!
//! What is not as Go's client sends it: the request names this program as
//! its other requests do, asks for no compressed answer, does not say which
//! page it was sent on from, and uses a connection once.
//!
//! Everything read here comes from a stranger, so every part of it has an
//! end: the head of an answer, a line, the body, and the time.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::hosts::web_address;

/// How the web library names this program to a node. A request written by
/// hand says the same, so that a node cannot tell the two apart.
const NAMED_AS: &str = "ureq/3.5.2";

/// The most that is read of an answer before its body.
const HEAD_AT_MOST: u64 = 1 << 20;

/// The longest line read inside a body that comes in pieces.
const LINE_AT_MOST: u64 = 4096;

/// How many times a proxy may say that the answer is coming before it
/// comes (Go's client: five).
const EARLY_WORDS_AT_MOST: usize = 5;

/// What a proxy answered.
pub(crate) struct Reply {
    pub status: u16,
    /// Where the page is said to be, if the answer points elsewhere.
    pub elsewhere: Option<String>,
    pub body: Vec<u8>,
    /// Whether the body was read without a fault.
    pub whole: bool,
}

/// A plain web address in its parts.
struct Plain<'a> {
    /// The name and password written before the host, if any.
    who: Option<&'a str>,
    /// The host, with its port if one is written.
    host: &'a str,
    /// The path and the question, beginning with a `/`.
    rest: String,
}

/// The parts of a plain web address. Nothing for any other address, and
/// nothing for one with a character that would break the first line of a
/// request or begin a line of its own.
fn plain(address: &str) -> Option<Plain<'_>> {
    if address.bytes().any(|byte| !(0x21..=0x7e).contains(&byte)) {
        return None;
    }
    let (scheme, after) = address.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let after = after.split('#').next().unwrap_or("");
    let end = after.find(['/', '?']).unwrap_or(after.len());
    let (authority, rest) = after.split_at(end);
    let (who, host) = match authority.rsplit_once('@') {
        Some((who, host)) => (Some(who), host),
        None => (None, authority),
    };
    if host.is_empty() {
        return None;
    }
    let rest = if rest.starts_with('/') {
        rest.to_string()
    } else {
        format!("/{rest}")
    };
    Some(Plain { who, host, rest })
}

/// A proxy's host and port, and what it is told about who asks. Nothing
/// for a proxy that is not itself at a plain web address.
fn proxy_parts(proxy: &str) -> Option<(String, u16, Option<String>)> {
    let (scheme, after) = proxy.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let parts = web_address(proxy)?;
    let port = if parts.port.is_empty() {
        80
    } else {
        parts.port.parse().ok()?
    };
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let who = authority.rsplit_once('@').map(|(who, _)| basic(who));
    Some((parts.hostname, port, who))
}

/// Whether a page at this address is asked of this proxy by hand: a plain
/// address, and a proxy at a plain address. Any other pair is left to the
/// web library, which tunnels.
pub(crate) fn asks_for_pages(proxy: &str, address: &str) -> bool {
    plain(address).is_some() && proxy_parts(proxy).is_some()
}

/// A name and a password as a proxy or a node is told them (Go:
/// `basicAuth`): the two as they are written in a web address, with their
/// escapes worked out, a colon between them, in base64.
fn basic(who: &str) -> String {
    let (name, password) = who.split_once(':').unwrap_or((who, ""));
    let mut told = unescaped(name);
    told.push(b':');
    told.extend(unescaped(password));
    format!("Basic {}", base64(&told))
}

/// A text with its `%41` escapes worked out. What is no escape stays.
fn unescaped(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let hex = |byte: u8| char::from(byte).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2]))
        {
            out.push((high * 16 + low) as u8);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// Bytes in base64, with its padding.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let group = (u32::from(three[0]) << 16)
            | (u32::from(*three.get(1).unwrap_or(&0)) << 8)
            | u32::from(*three.get(2).unwrap_or(&0));
        for place in 0..4 {
            if place <= three.len() {
                let six = (group >> (18 - 6 * place)) & 0x3f;
                out.push(char::from(LETTERS[six as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The time left until a moment, if any is.
fn time_left(until: Instant) -> Option<Duration> {
    until
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
}

/// A connection that gives up at a set moment, whatever is being read or
/// written then.
struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Timed {
    fn left(&self) -> io::Result<Duration> {
        time_left(self.until)
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "no answer in time"))
    }
}

impl Read for Timed {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        self.stream.read(into)
    }
}

impl Write for Timed {
    fn write(&mut self, from: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.left()?))?;
        self.stream.write(from)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Connects to the proxy before the moment given.
fn connect(host: &str, port: u16, until: Instant) -> Result<TcpStream, String> {
    let mut why = String::from("the proxy has no address");
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|fault| fault.to_string())?;
    for address in addresses {
        let left = time_left(until).ok_or("the proxy did not answer in time")?;
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(stream),
            Err(fault) => why = fault.to_string(),
        }
    }
    Err(why)
}

/// Asks a web proxy for the page at a plain address, or hands a JSON text
/// to that address through it, and reads at most `at_most` bytes of the
/// answer's body. The answer is given as it came, whatever its status and
/// wherever it points: going on to another address is the caller's matter.
pub(crate) fn ask(
    proxy: &str,
    method: &str,
    address: &str,
    json: Option<&[u8]>,
    until: Instant,
    at_most: u64,
) -> Result<Reply, String> {
    let target = plain(address).ok_or("the address cannot be asked for through the proxy")?;
    let (host, port, who) =
        proxy_parts(proxy).ok_or("the proxy named in the environment cannot be used")?;

    let mut request = format!(
        "{method} http://{}{} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {NAMED_AS}\r\nAccept: */*\r\n",
        target.host, target.rest, target.host
    );
    if let Some(who) = target.who {
        request.push_str(&format!("Authorization: {}\r\n", basic(who)));
    }
    if let Some(json) = json {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            json.len()
        ));
    }
    if let Some(who) = who {
        request.push_str(&format!("Proxy-Authorization: {who}\r\n"));
    }
    request.push_str("Connection: close\r\n\r\n");

    let mut line = Timed {
        stream: connect(&host, port, until)?,
        until,
    };
    line.write_all(request.as_bytes())
        .and_then(|()| line.write_all(json.unwrap_or_default()))
        .and_then(|()| line.flush())
        .map_err(|fault| fault.to_string())?;
    read_reply(BufReader::new(line), method, at_most)
}

/// One line of the head of an answer, without its end. `left` is how much
/// of the head may still be read.
fn head_line(from: &mut impl BufRead, left: &mut u64) -> Result<String, String> {
    let mut raw = Vec::new();
    let read = from
        .take(*left)
        .read_until(b'\n', &mut raw)
        .map_err(|fault| fault.to_string())?;
    *left -= read as u64;
    if raw.pop() != Some(b'\n') {
        return Err(String::from("the proxy's answer broke off"));
    }
    if raw.last() == Some(&b'\r') {
        raw.pop();
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// The status in the first line of an answer: `HTTP/1.1 200 OK`.
fn status_of(first_line: &str) -> Option<u16> {
    let (version, rest) = first_line.split_once(' ')?;
    let (major, minor) = version.strip_prefix("HTTP/")?.split_once('.')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let status = rest.split(' ').next()?;
    (digits(major) && digits(minor) && status.len() == 3 && digits(status))
        .then(|| status.parse().ok())?
}

fn read_reply(mut from: impl BufRead, method: &str, at_most: u64) -> Result<Reply, String> {
    const NO_ANSWER: &str = "what the proxy sent is no answer";
    let mut head_left = HEAD_AT_MOST;
    for _ in 0..=EARLY_WORDS_AT_MOST {
        let status = status_of(&head_line(&mut from, &mut head_left)?).ok_or(NO_ANSWER)?;
        let (mut length, mut in_pieces, mut elsewhere) = (None, false, None);
        loop {
            let header = head_line(&mut from, &mut head_left)?;
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').ok_or(NO_ANSWER)?;
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => {
                    let said: u64 = value.parse().map_err(|_| NO_ANSWER)?;
                    if length.is_some_and(|before| before != said) {
                        return Err(NO_ANSWER.into());
                    }
                    length = Some(said);
                }
                "transfer-encoding" => {
                    if !value.eq_ignore_ascii_case("chunked") {
                        return Err(NO_ANSWER.into());
                    }
                    in_pieces = true;
                }
                "location" if elsewhere.is_none() => elsewhere = Some(value.to_string()),
                _ => {}
            }
        }
        let early = (100..200).contains(&status);
        if early && status != 101 {
            // Word that the answer is coming. The answer follows.
            continue;
        }
        let mut body = if method == "HEAD" || early || status == 204 || status == 304 {
            Body::Sized(from, 0)
        } else if in_pieces {
            Body::Pieces {
                from,
                left: 0,
                begun: false,
                ended: false,
            }
        } else if let Some(length) = length {
            Body::Sized(from, length)
        } else {
            Body::ToTheEnd(from)
        };
        let mut read = Vec::new();
        let whole = (&mut body).take(at_most).read_to_end(&mut read).is_ok();
        return Ok(Reply {
            status,
            elsewhere: elsewhere
                .filter(|place| !place.is_empty() && matches!(status, 301 | 302 | 303 | 307 | 308)),
            body: read,
            whole,
        });
    }
    Err(String::from(
        "the proxy said again and again that the answer was coming, and it did not come",
    ))
}

/// The body of an answer, by the way its end is told.
enum Body<R> {
    /// As many bytes as the answer said.
    Sized(R, u64),
    /// In pieces, each with its length before it, the last of length
    /// nought.
    Pieces {
        from: R,
        /// How much of the piece being read is still to come.
        left: u64,
        /// A piece has been read: a line end stands before the next
        /// length.
        begun: bool,
        ended: bool,
    },
    /// Until the proxy hangs up.
    ToTheEnd(R),
}

fn broke_off() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "the answer broke off")
}

/// A short line inside a body in pieces, without its end.
fn piece_line(from: &mut impl BufRead) -> io::Result<String> {
    let mut raw = Vec::new();
    from.take(LINE_AT_MOST).read_until(b'\n', &mut raw)?;
    if raw.pop() != Some(b'\n') {
        return Err(broke_off());
    }
    if raw.last() == Some(&b'\r') {
        raw.pop();
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// Reads up to `left` bytes, and fails if the line ends before they came.
fn counted(from: &mut impl BufRead, left: &mut u64, into: &mut [u8]) -> io::Result<usize> {
    let want = into.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
    let got = from.read(&mut into[..want])?;
    if got == 0 {
        return Err(broke_off());
    }
    *left -= got as u64;
    Ok(got)
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if into.is_empty() {
            return Ok(0);
        }
        match self {
            Body::ToTheEnd(from) => from.read(into),
            Body::Sized(_, 0) => Ok(0),
            Body::Sized(from, left) => counted(from, left, into),
            Body::Pieces { ended: true, .. } => Ok(0),
            Body::Pieces {
                from,
                left,
                begun,
                ended,
            } => {
                if *left == 0 {
                    if *begun && !piece_line(from)?.is_empty() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "a piece is longer than it said",
                        ));
                    }
                    *begun = true;
                    let line = piece_line(from)?;
                    let length = line.split(';').next().unwrap_or("").trim();
                    *left = u64::from_str_radix(length, 16).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "a piece has no length")
                    })?;
                    if *left == 0 {
                        // What follows the last piece is read and dropped.
                        while !piece_line(from)?.is_empty() {}
                        *ended = true;
                        return Ok(0);
                    }
                }
                counted(from, left, into)
            }
        }
    }
}

/// Where an answer that points elsewhere points, read against the address
/// that was asked (Go: `URL.Parse`, the rule of RFC 3986). Nothing for
/// what cannot be an address to ask.
pub(crate) fn next_address(asked: &str, elsewhere: &str) -> Option<String> {
    if elsewhere.bytes().any(|byte| !(0x21..=0x7e).contains(&byte)) {
        return None;
    }
    let elsewhere = elsewhere.split('#').next().unwrap_or("");
    let asked = asked.split('#').next().unwrap_or("");

    // A whole address stands for itself.
    let before_path = elsewhere.split(['/', '?']).next().unwrap_or("");
    if let Some((scheme, _)) = before_path.split_once(':')
        && scheme
            .bytes()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return Some(elsewhere.to_string());
    }

    let (scheme, after) = asked.split_once("://")?;
    let end = after.find(['/', '?']).unwrap_or(after.len());
    let (authority, rest) = after.split_at(end);
    let (path, question) = match rest.split_once('?') {
        Some((path, question)) => (path, Some(question)),
        None => (rest, None),
    };
    let path = if path.is_empty() { "/" } else { path };

    if let Some(host_and_on) = elsewhere.strip_prefix("//") {
        return Some(format!("{scheme}://{host_and_on}"));
    }
    if elsewhere.is_empty() {
        let question = question.map_or(String::new(), |question| format!("?{question}"));
        return Some(format!("{scheme}://{authority}{path}{question}"));
    }
    if elsewhere.starts_with('?') {
        return Some(format!("{scheme}://{authority}{path}{elsewhere}"));
    }
    let (new_path, new_question) = match elsewhere.split_once('?') {
        Some((new_path, question)) => (new_path, format!("?{question}")),
        None => (elsewhere, String::new()),
    };
    let joined = if new_path.starts_with('/') {
        new_path.to_string()
    } else {
        // Beside the page that was asked: in its folder.
        let folder = &path[..=path.rfind('/').unwrap_or(0)];
        format!("{folder}{new_path}")
    };
    Some(format!(
        "{scheme}://{authority}{}{new_question}",
        without_steps(&joined)
    ))
}

/// A path that begins with a `/`, with its steps that stay (`.`) and its
/// steps back (`..`) worked out.
fn without_steps(path: &str) -> String {
    let steps: Vec<&str> = path.split('/').skip(1).collect();
    let mut kept: Vec<&str> = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let last = at + 1 == steps.len();
        match *step {
            "." => {
                if last {
                    kept.push("");
                }
            }
            ".." => {
                kept.pop();
                if last {
                    kept.push("");
                }
            }
            step => kept.push(step),
        }
    }
    format!("/{}", kept.join("/"))
}
