//! What a pool's node and the paying command say to each other (Go: the
//! reply and request types of `pool_pay.go`, `fromThisMachine`,
//! `poolPayPort`, `poolPayHost` and `passwordFileTooOpen`).
//!
//! The two talk over a port that listens on this machine only (the port
//! for mining work plus one). A request that came through another program
//! on the way, such as a web server put in front of the node, is refused.
//!
//! Not as the Go program writes them: every message here is one JSON
//! object whose values are all texts, and a payment travels as the record
//! keeps it. Both ends are this program on one machine, and nothing else
//! ever speaks to this port, so the messages need not be the Go program's.
//! A Go paying command cannot pay from a Rust pool, nor a Rust one from a
//! Go pool; neither could read the other's record in any case.

use std::collections::BTreeMap;
use std::net::IpAddr;

use cvn_core::hash::{hex_lower, hmac_sha256, is_lower_hex, same_bytes, sha256_hex};
use cvn_core::json::{quoted, read_text_map};

use crate::coding::{payment_bytes, payment_from, payment_key};
use crate::payments::Payment;

/// The most a signed transfer handed to the pool may take (Go: the
/// `MaxBytesReader` of `/signed`).
pub const SIGNED_AT_MOST: u64 = 512 * 1024;
/// The most a list of payments given back may take (Go: that of
/// `/release`).
pub const RELEASE_AT_MOST: u64 = 64 * 1024;

/// What a caller from anywhere but this machine is told.
pub const NOT_THIS_MACHINE: &str =
    "payments are prepared for a command on the pool's own machine only";

/// The headers a web server in front of the node puts on what it passes
/// on, by the names the Go library gives them.
pub const SAYS_PASSED_ON: [&str; 5] = [
    "X-Forwarded-For",
    "X-Forwarded-Host",
    "X-Real-Ip",
    "Forwarded",
    "Via",
];

/// The name of the file the pool's node keeps its key for the paying
/// command in, in the folder that holds the pool's record. The node makes
/// it when it is not there, and the paying command reads it (the third
/// round of outside review, part R11, P-01).
pub const PAY_KEY_FILE: &str = "pay_port.key";

/// The header a request to the pool's port carries its number used once
/// in: 32 random bytes the paying command draws for each request, as 64 hex
/// digits.
pub const NONCE_HEADER: &str = "X-CVN-Pay-Nonce";
/// The header a request and an answer carry their proof in: SHA-256 with
/// the key of [`PAY_KEY_FILE`] ([`request_proof`], [`reply_proof`]), as 64
/// hex digits.
pub const PROOF_HEADER: &str = "X-CVN-Pay-Proof";
/// The header a request carries the time it was sent in: the paying
/// command's clock, in whole seconds since 1970, in decimal figures. The
/// request's proof covers it (the fourth round of outside review, part
/// R14-1).
pub const TIME_HEADER: &str = "X-CVN-Pay-Time";

/// How far, in seconds, the time a request was sent may be from the node's
/// clock, either way. The two are on one machine and read one clock.
pub const TIME_WITHIN: i64 = 60;

/// The most numbers used once the node keeps in mind at a time. Only those
/// of proved requests are kept, and only for as long as such a request
/// could still be taken; a paying run makes a few.
pub const NONCES_KEPT_AT_MOST: usize = 4096;

/// The most a request to prepare payments may take. The paying command
/// sends `{}`.
pub const PREPARE_AT_MOST: u64 = 1024;

/// What a request without the proof made with the pool's key is told.
pub const NOT_PROVED: &str = "this port answers only the paying command of this pool, which proves each request with the key kept beside the pool's record";

/// What a proved request is told that was sent at a time too far from the
/// node's clock.
pub const NOT_NOW: &str = "this request was proved for a time more than 60 seconds from this machine's clock; the paying command proves each request for the time it sends it";

/// What a proved request is told that was taken before.
pub const ANSWERED_BEFORE: &str = "this request was answered before; the paying command proves each request afresh, with a number used once";

/// What a proved request is told when the node has as many numbers in mind
/// as it keeps.
pub const TOO_MANY: &str =
    "this port has taken as many requests as it keeps in mind for a minute; try again in a minute";

/// Whether a text is a number used once as the paying command sends it.
pub fn is_nonce(text: &str) -> bool {
    is_lower_hex(text, 64)
}

/// Whether a text is a proof as either end writes it.
pub fn is_proof(text: &str) -> bool {
    is_lower_hex(text, 64)
}

/// The time a request says it was sent, from its [`TIME_HEADER`]: one to
/// nineteen decimal figures and nothing else. Nothing for any other text.
pub fn pay_time(text: &str) -> Option<i64> {
    if text.is_empty() || text.len() > 19 || !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Whether a request sent at `sent` may be taken at `now`.
pub fn sent_lately(sent: i64, now: i64) -> bool {
    sent.abs_diff(now) <= TIME_WITHIN.unsigned_abs()
}

/// The proof a request carries: SHA-256 with the pool's key of the
/// network's name, the page asked for, the request's number used once, the
/// time it was sent and the SHA-256 of what the request holds. Only who
/// holds the key can make it, and it is good for no other network, page,
/// number, time or request.
///
/// The first version did not cover a time, and the node kept no note of
/// the numbers it had taken, so a request was good for ever (the fourth
/// round of outside review, part R14-1). Both ends come from one release.
pub fn request_proof(
    key: &[u8],
    network: &str,
    path: &str,
    nonce: &str,
    sent: i64,
    body: &[u8],
) -> String {
    let said = format!(
        "CVN pay request v2|{network}|{path}|{nonce}|{sent}|{}",
        sha256_hex(body)
    );
    hex_lower(&hmac_sha256(key, said.as_bytes()))
}

/// The numbers used once of the proved requests the node took lately,
/// each with the time its request was sent, so that no request is taken
/// twice (the fourth round of outside review, part R14-1). A number is
/// forgotten once its request could no longer be taken in any case: when
/// the time it was sent is more than [`TIME_WITHIN`] from the clock.
#[derive(Debug, Default)]
pub struct NoncesTaken {
    taken: BTreeMap<String, i64>,
}

/// Why a request's number used once was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonceRefused {
    /// A request with this number was taken before.
    TakenBefore,
    /// As many numbers as are kept are in mind.
    TooMany,
}

impl NoncesTaken {
    /// Takes the number of a request sent at `sent`, at `now`, if no
    /// request with it was taken before and there is room for it.
    pub fn take(&mut self, nonce: &str, sent: i64, now: i64) -> Result<(), NonceRefused> {
        self.taken.retain(|_, at| sent_lately(*at, now));
        if self.taken.contains_key(nonce) {
            return Err(NonceRefused::TakenBefore);
        }
        if self.taken.len() >= NONCES_KEPT_AT_MOST {
            return Err(NonceRefused::TooMany);
        }
        self.taken.insert(nonce.to_string(), sent);
        Ok(())
    }

    /// How many numbers are in mind.
    pub fn len(&self) -> usize {
        self.taken.len()
    }

    pub fn is_empty(&self) -> bool {
        self.taken.is_empty()
    }
}

/// The proof an answer carries: the same, of the answer's status and what
/// it holds, and for the number used once of the request it answers. An
/// answer made for one request is no answer to another.
pub fn reply_proof(
    key: &[u8],
    network: &str,
    path: &str,
    nonce: &str,
    status: u16,
    body: &[u8],
) -> String {
    let said = format!(
        "CVN pay reply v1|{network}|{path}|{nonce}|{status}|{}",
        sha256_hex(body)
    );
    hex_lower(&hmac_sha256(key, said.as_bytes()))
}

/// Whether a proof that was given is the one that was made, compared in a
/// time that tells nothing of how much of it was right.
pub fn proof_holds(made: &str, given: &str) -> bool {
    same_bytes(made.as_bytes(), given.as_bytes())
}

/// Where the paying command reaches the pool's node: the port for mining
/// work plus one.
pub fn pay_port(stratum_port: i64) -> i64 {
    stratum_port.saturating_add(1)
}

/// The address of this machine the two talk over: its own loopback
/// address. (The local test network gives every node a loopback address of
/// its own.)
pub fn pay_host(listen_host: &str) -> String {
    match listen_host.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() => listen_host.to_string(),
        _ => "127.0.0.1".to_string(),
    }
}

/// Whether a request was made on this machine and came straight here.
/// `remote` is where it came from, as "address:port", and `came_with` says
/// whether the request has a header of a name, whatever the header holds.
///
/// Go: the first header of each name is read, and one that holds nothing
/// counts as none. A caller who sends such a header empty, before a web
/// server in front adds its own of the same name, is then taken to have
/// come straight here. A header of such a name says it here whatever it
/// holds (the third round of outside review, part R11, P-05).
pub fn from_this_machine(remote: &str, came_with: impl Fn(&str) -> bool) -> bool {
    let Some((host, _)) = remote.rsplit_once(':') else {
        return false;
    };
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    if !host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
        return false;
    }
    // A web server in front of the node calls from this machine too, on
    // behalf of anyone. It says so in these headers.
    !SAYS_PASSED_ON.iter().any(|name| came_with(name))
}

/// What a caller is told that did not call the port by its own address.
pub const NOT_BY_ITS_ADDRESS: &str =
    "this port answers only a command that calls it by its own address on this machine";

/// The names the paying command's port answers to, as a caller writes
/// them in its `Host` header: this machine's own address and the port, in
/// the three ways there are to write it, and the address the port listens
/// on if that is another of this machine's own (the local test network
/// gives every node one). `host` is that address, without brackets.
pub fn pay_port_names(host: &str, port: u16) -> Vec<String> {
    let mut names = vec![
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ];
    if let Ok(ip) = host.parse::<IpAddr>()
        && ip.is_loopback()
    {
        let own = match ip {
            IpAddr::V4(ip) => format!("{ip}:{port}"),
            IpAddr::V6(ip) => format!("[{ip}]:{port}"),
        };
        if !names.contains(&own) {
            names.push(own);
        }
    }
    names
}

/// Whether a request named the paying command's port as its host. A page
/// open in a browser on this machine can have the browser post here, from
/// a site whose name has been pointed at this machine; the browser then
/// names that site, and never one of these (the third round of outside
/// review, part R11, P-02; the Go program does not ask).
pub fn called_by_its_address(host: &str, names: &[String]) -> bool {
    let host = host.trim().to_ascii_lowercase();
    names.contains(&host)
}

/// Whether a file's permissions let anyone but its owner read it or write
/// to it. The password file opens the pool's key, so the paying command
/// will not use one that does. (Windows does not write a file's
/// permissions this way, and nothing is checked there.)
pub fn password_file_too_open(mode: u32) -> bool {
    mode & 0o077 != 0
}

/// A text from another program as it may be shown: at most `at_most`
/// bytes of it, with a blank in place of every control character and of
/// the invisible ones that turn text round or hide it (Go: `shownPlainly`).
///
/// The Go program asks its library which characters are of the invisible
/// kinds. They are written out here, and one that Unicode adds later is
/// not among them until it is added.
pub fn shown_plainly(text: &str, at_most: usize) -> String {
    let invisible = |c: char| {
        matches!(
            u32::from(c),
            0x00..=0x1f
                | 0x7f..=0x9f
                | 0xad
                | 0x600..=0x605
                | 0x61c
                | 0x6dd
                | 0x70f
                | 0x890..=0x891
                | 0x8e2
                | 0x180e
                | 0x200b..=0x200f
                | 0x2028..=0x202e
                | 0x2060..=0x2064
                | 0x2066..=0x206f
                | 0xfeff
                | 0xfff9..=0xfffb
                | 0x110bd
                | 0x110cd
                | 0x13430..=0x1343f
                | 0x1bca0..=0x1bca3
                | 0x1d173..=0x1d17a
                | 0xe0001
                | 0xe0020..=0xe007f
        )
    };
    let mut plain = String::new();
    for c in text.chars() {
        if plain.len() >= at_most {
            plain.push_str("...");
            break;
        }
        plain.push(if invisible(c) { ' ' } else { c });
    }
    plain.trim().to_string()
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    text
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.as_bytes();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    text.chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

fn object(fields: &[(&str, String)]) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("{}:{}", quoted(name), quoted(value)))
        .collect();
    format!("{{{}}}", fields.join(","))
}

fn numbers(text: &str) -> Option<Vec<u64>> {
    text.split(',')
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().ok())
        .collect()
}

/// What the node answers when it is asked to prepare a run of payments.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prepared {
    pub pool_address: String,
    pub network: String,
    pub payments: Vec<Payment>,
    /// Why not everything that is due is among them, if it is not.
    pub reason: String,
    pub minimum_units: i64,
    pub fee_units: i64,
    /// Why nothing could be prepared, if nothing could.
    pub error: String,
}

impl Prepared {
    pub fn to_json(&self) -> String {
        let payments: Vec<String> = self
            .payments
            .iter()
            .map(|payment| {
                format!(
                    "{}{}",
                    hex(&payment_key(payment.serial)),
                    hex(&payment_bytes(payment))
                )
            })
            .collect();
        object(&[
            ("pool_address", self.pool_address.clone()),
            ("network", self.network.clone()),
            ("payments", payments.join(",")),
            ("reason", self.reason.clone()),
            ("minimum_units", self.minimum_units.to_string()),
            ("fee_units", self.fee_units.to_string()),
            ("error", self.error.clone()),
        ])
    }

    /// Reads an answer. Nothing if it is not one: a payment that cannot be
    /// read whole refuses all of it, since nothing is signed from an
    /// answer half understood.
    pub fn from_json(data: &[u8]) -> Option<Prepared> {
        let map = read_text_map(data).ok()?;
        let text = |name: &str| map.get(name).cloned().unwrap_or_default();
        let number = |name: &str| match map.get(name) {
            Some(text) if !text.is_empty() => text.parse::<i64>().ok(),
            _ => Some(0),
        };
        let mut payments = Vec::new();
        for part in text("payments").split(',').filter(|part| !part.is_empty()) {
            let bytes = from_hex(part)?;
            let (key, rest) = bytes.split_at_checked(8)?;
            payments.push(payment_from(key, rest)?);
        }
        Some(Prepared {
            pool_address: text("pool_address"),
            network: text("network"),
            payments,
            reason: text("reason"),
            minimum_units: number("minimum_units")?,
            fee_units: number("fee_units")?,
            error: text("error"),
        })
    }
}

/// A signed transfer handed in for the payment of a number. `transfer` is
/// the transfer as the network takes it.
pub fn signed_request(serial: u64, transfer: &str) -> String {
    object(&[("serial", serial.to_string()), ("tx", transfer.to_string())])
}

/// Reads what [`signed_request`] writes: the payment's number and the
/// transfer.
pub fn read_signed_request(data: &[u8]) -> Option<(u64, String)> {
    let mut map = read_text_map(data).ok()?;
    Some((map.get("serial")?.parse().ok()?, map.remove("tx")?))
}

/// What the node answers to a signed transfer: its identifier, or why it
/// was not taken.
pub fn signed_reply(answer: &Result<String, String>) -> String {
    match answer {
        Ok(id) => object(&[("tx_id", id.clone())]),
        Err(error) => object(&[("error", error.clone())]),
    }
}

/// Reads what [`signed_reply`] writes. An answer that is neither is no
/// acceptance.
pub fn read_signed_reply(data: &[u8]) -> Result<String, String> {
    let map: BTreeMap<String, String> =
        read_text_map(data).map_err(|_| "the pool's answer could not be read".to_string())?;
    match (map.get("tx_id"), map.get("error")) {
        (_, Some(error)) if !error.is_empty() => Err(error.clone()),
        (Some(id), _) if !id.is_empty() => Ok(id.clone()),
        _ => {
            Err("the pool's answer says neither that it took the transfer nor why not".to_string())
        }
    }
}

/// Payments the command will not sign after all, given back by number.
pub fn release_request(serials: &[u64]) -> String {
    let serials: Vec<String> = serials.iter().map(u64::to_string).collect();
    object(&[("serials", serials.join(","))])
}

/// Reads what [`release_request`] writes.
pub fn read_release_request(data: &[u8]) -> Option<Vec<u64>> {
    numbers(read_text_map(data).ok()?.get("serials")?)
}

/// What the node answers to payments given back: how many it took back.
pub fn release_reply(released: usize) -> String {
    object(&[("released", released.to_string())])
}

/// A refusal with its reason.
pub fn error_reply(error: &str) -> String {
    object(&[("error", error.to_string())])
}
