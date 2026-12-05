//! Where Bitcoin's headers come from.
//!
//! The headers checked in `cvn_core::bitcoin_chain` have to be fetched from
//! somewhere. Two kinds of source are used, and neither is believed: every
//! header from either goes through the same checks.
//!
//! - Computers on the Bitcoin network. The node finds some through the
//!   Bitcoin project's own published look-up names, connects to a few, and
//!   asks each for the headers after the ones it has. This is the same
//!   exchange two Bitcoin nodes have with each other, and it is the only
//!   part of Bitcoin's protocol used here: no blocks, no transactions, and
//!   nothing is sent that other Bitcoin nodes would pass on.
//! - Public Bitcoin block explorers. They are asked only when no computer
//!   on the Bitcoin network brought anything new, which happens on networks
//!   that block Bitcoin's port.
//!
//! This is the Go program's `bitcoin_peers.go`, and with it the part of
//! `anchor_wait.go` that asks the explorers for one block (`anchorGet`,
//! `anchorFromSource`, `lookUpAnchor`). Waiting for the anchor, and what
//! the owner is told meanwhile, are the node's.
//!
//! Where the Go program has variables that its tests change (the look-up
//! of computers, the list of explorers, Bitcoin's figures and starting
//! block), the things are handed in here: [`BitcoinSources`] and
//! [`BitcoinSetting`].

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cvn_core::bitcoin::{
    BITCOIN_ANCHOR_EASIEST_BITS, BITCOIN_START_HEADER, BITCOIN_START_HEIGHT,
    parse_bitcoin_header_with_limit,
};
use cvn_core::bitcoin_chain::{BitcoinFigures, BitcoinHeaderChain, FollowingError};
use cvn_core::hash::{decode_hex, double_sha256, is_lower_hex, lowercase_as_go};
use cvn_core::json::read_records;

use crate::mesh::locked;
use crate::proxy::ProxySettings;
use crate::wire::ReadUntil;

/// Names the Bitcoin project publishes for finding computers on its
/// network.
pub const BITCOIN_LOOKUP_NAMES: [&str; 8] = [
    "seed.bitcoin.sipa.be",
    "dnsseed.bluematt.me",
    "seed.bitcoin.jonasschnelli.ch",
    "seed.btc.petertodd.net",
    "seed.bitcoin.sprovoost.nl",
    "dnsseed.emzy.de",
    "seed.bitcoin.wiz.biz",
    "seed.mainnet.achownodes.xyz",
];

/// The port computers on the Bitcoin network listen on.
pub const BITCOIN_PORT: u16 = 8333;
/// An old, widely understood version of Bitcoin's protocol: everything
/// needed here has been in it since 2012.
pub const BITCOIN_PROTOCOL_VERSION: i32 = 70015;
/// How many headers one reply holds at most. Fewer means the other
/// computer has no more.
pub const BITCOIN_HEADERS_PER_REPLY: usize = 2000;
/// The most that is read of one message from another computer. A full
/// reply of headers is about 162,000 bytes.
pub const BITCOIN_LARGEST_MESSAGE: u32 = 1 << 20;
/// How many computers on the Bitcoin network a node keeps a connection to.
pub const BITCOIN_PEERS_WANTED: usize = 3;
/// What begins every message on Bitcoin's main network.
pub const BITCOIN_MAGIC: [u8; 4] = [0xf9, 0xbe, 0xb4, 0xd9];
/// What this program calls itself to computers on the Bitcoin network.
pub const BITCOIN_AGENT_NAME: &str = "/cvn-headers:1/";

/// The public Bitcoin block explorers asked. Each offers the same simple
/// interface.
pub const ANCHOR_SOURCES: [&str; 5] = [
    "https://mempool.space/api",
    "https://blockstream.info/api",
    "https://mempool.emzy.de/api",
    "https://btcscan.org/api",
    "https://mempool.ninja/api",
];
/// How many explorers must give the same header for it to be taken.
pub const ANCHOR_SOURCES_NEEDED: usize = 2;
/// How many pages of blocks are asked of the explorers in one round.
pub const EXPLORER_PAGES_PER_ROUND: usize = 60;
/// How many pages lower one explorer is asked to look, in one round, for
/// where its blocks join what the node holds: six pages, sixty blocks.
/// Bitcoin has never replaced that many. (The Go program looks lower
/// once.)
pub const EXPLORER_LOOKS_LOWER: usize = 6;
/// The most that is read of a small answer from an explorer.
pub const EXPLORER_SMALL_ANSWER: u64 = 4096;
/// The most that is read of a page of blocks from an explorer.
pub const EXPLORER_PAGE_BYTES: u64 = 256 * 1024;

/// How long each thing is waited for. Every node uses the figures of
/// `Patience::default()`, which are the Go program's; others are for tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    /// Opening a connection to a computer on the Bitcoin network.
    pub dial: Duration,
    /// The whole greeting, from the first byte sent.
    pub greeting: Duration,
    /// One question for headers and its answer.
    pub headers: Duration,
    /// Looking one name up.
    pub lookup: Duration,
    /// One answer from an explorer.
    pub page: Duration,
    /// Before the names are looked up again.
    pub find_again: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Patience {
            dial: Duration::from_secs(5),
            greeting: Duration::from_secs(10),
            headers: Duration::from_secs(20),
            lookup: Duration::from_secs(5),
            page: Duration::from_secs(10),
            find_again: Duration::from_secs(60),
        }
    }
}

/// Bitcoin as this program takes it: its figures, the block the following
/// begins from, and the easiest target a header may state and still pass
/// for a Bitcoin block of today. Every node uses `BitcoinSetting::default()`;
/// another is for tests that follow a small Bitcoin of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitcoinSetting {
    pub figures: BitcoinFigures,
    pub start_height: i64,
    /// The starting block's header: 160 hex digits.
    pub start_header: String,
    pub anchor_easiest_bits: u32,
}

impl Default for BitcoinSetting {
    fn default() -> Self {
        BitcoinSetting {
            figures: BitcoinFigures::default(),
            start_height: BITCOIN_START_HEIGHT,
            start_header: BITCOIN_START_HEADER.to_string(),
            anchor_easiest_bits: BITCOIN_ANCHOR_EASIEST_BITS,
        }
    }
}

/// What lies outside the program: where computers on the Bitcoin network
/// are found, which explorers there are, and how one is asked.
pub trait BitcoinSources: Send + Sync {
    /// Addresses of computers on the Bitcoin network to try, in no
    /// particular order (Go: `findBitcoinPeers`).
    fn find_bitcoin_peers(&self) -> Vec<String>;

    /// The explorers (Go: `anchorSources`).
    fn explorers(&self) -> Vec<String>;

    /// Fetches an answer of at most `at_most` bytes, with the blank space
    /// at both ends taken off. Nothing unless the explorer answered and
    /// said the answer is good (Go: `anchorGetUpTo`).
    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>>;

    /// The moment, in seconds since 1970.
    fn now_unix(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
            Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |s| -s),
        }
    }

    /// The same list in an order nobody can foretell.
    fn shuffled(&self, list: Vec<String>) -> Vec<String> {
        shuffled(list)
    }
}

/// A number below `limit` that nobody can foretell, or nought for a limit
/// of nought.
pub fn random_below(limit: u64) -> u64 {
    if limit == 0 {
        return 0;
    }
    let mut raw = [0u8; 8];
    let _ = getrandom::fill(&mut raw);
    u64::from_le_bytes(raw) % limit
}

/// A list in an order nobody can foretell.
pub fn shuffled(mut list: Vec<String>) -> Vec<String> {
    for last in (1..list.len()).rev() {
        let other = random_below(last as u64 + 1) as usize;
        list.swap(last, other);
    }
    list
}

// ---------------------------------------------------------------------------
// Go's own readings of a text, which the answers of explorers go through
// ---------------------------------------------------------------------------

/// The character a run of bytes ends with, if its last bytes are one whole
/// character.
fn last_char(bytes: &[u8]) -> Option<(char, usize)> {
    (1..=bytes.len().min(4)).find_map(|width| {
        let text = std::str::from_utf8(&bytes[bytes.len() - width..]).ok()?;
        let mut letters = text.chars();
        let letter = letters.next()?;
        letters.next().is_none().then_some((letter, width))
    })
}

/// The character a run of bytes begins with, if its first bytes are one
/// whole character.
fn first_char(bytes: &[u8]) -> Option<(char, usize)> {
    (1..=bytes.len().min(4)).find_map(|width| {
        let text = std::str::from_utf8(&bytes[..width]).ok()?;
        let letter = text.chars().next()?;
        Some((letter, width))
    })
}

/// Bytes without the blank space at either end, as Go's `strings.TrimSpace`
/// leaves them. A byte that is part of no character is not blank space.
pub fn trim_space_as_go(mut bytes: &[u8]) -> &[u8] {
    while let Some((letter, width)) = first_char(bytes) {
        if !letter.is_whitespace() {
            break;
        }
        bytes = &bytes[width..];
    }
    while let Some((letter, width)) = last_char(bytes) {
        if !letter.is_whitespace() {
            break;
        }
        bytes = &bytes[..bytes.len() - width];
    }
    bytes
}

/// A whole number in tens, as Go's `strconv.ParseInt(text, 10, 64)` reads
/// one: the number, and whether it was read without a fault. A number too
/// large for 64 bits comes back as the largest or the smallest there is,
/// with the fault, whatever stands after the digits that made it too
/// large; anything else that is not a number comes back as nought.
pub fn parse_int_as_go(text: &[u8]) -> (i64, bool) {
    let (negative, digits) = match text.split_first() {
        Some((b'+', rest)) => (false, rest),
        Some((b'-', rest)) => (true, rest),
        _ => (false, text),
    };
    if digits.is_empty() {
        return (0, false);
    }
    let mut value: u64 = 0;
    let mut too_large = false;
    for digit in digits {
        // A byte that is no digit makes the whole no number. But Go reads
        // from the left and stops where the number grows too large for 64
        // bits, so what stands after that point is never looked at: a
        // number too large with other bytes after it is still "too large".
        if !digit.is_ascii_digit() {
            return (0, false);
        }
        match value
            .checked_mul(10)
            .and_then(|tens| tens.checked_add(u64::from(digit - b'0')))
        {
            Some(next) => value = next,
            None => {
                too_large = true;
                break;
            }
        }
    }
    const CUTOFF: u64 = 1 << 63;
    if negative {
        if too_large || value > CUTOFF {
            return (i64::MIN, false);
        }
        // Nought less the number, in the 64 bits it is kept in.
        (0i64.wrapping_sub_unsigned(value), true)
    } else {
        if too_large || value >= CUTOFF {
            return (i64::MAX, false);
        }
        (value as i64, true)
    }
}

// ---------------------------------------------------------------------------
// A message of Bitcoin's
// ---------------------------------------------------------------------------

/// Why a computer on the Bitcoin network was given up on. The owner is not
/// shown these: the computer is closed and another is tried.
#[derive(Debug, thiserror::Error)]
pub enum PeerError {
    #[error("not a Bitcoin message")]
    NotBitcoin,
    #[error("message too large")]
    TooLarge,
    #[error("message damaged on the way")]
    Damaged,
    #[error("the greeting was not completed")]
    GreetingNotCompleted,
    #[error("a reply of headers that cannot be read")]
    HeadersCannotBeRead,
    #[error("no headers were sent")]
    NoHeaders,
    #[error("the connection: {0}")]
    Line(#[from] std::io::Error),
}

/// One message: Bitcoin's four-byte mark, the command, the length, the
/// first four bytes of the payload's double hash, the payload.
pub fn bitcoin_message(command: &str, payload: &[u8]) -> Vec<u8> {
    let mut message = vec![0u8; 24];
    message[0..4].copy_from_slice(&BITCOIN_MAGIC);
    let name = command.as_bytes();
    let length = name.len().min(12);
    message[4..4 + length].copy_from_slice(&name[..length]);
    message[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    message[20..24].copy_from_slice(&double_sha256(payload)[..4]);
    message.extend_from_slice(payload);
    message
}

/// Takes one message off a connection: its command and its payload.
pub fn read_bitcoin_message(from: &mut impl Read) -> Result<(Vec<u8>, Vec<u8>), PeerError> {
    let mut head = [0u8; 24];
    from.read_exact(&mut head)?;
    if head[0..4] != BITCOIN_MAGIC {
        return Err(PeerError::NotBitcoin);
    }
    let length = u32::from_le_bytes([head[16], head[17], head[18], head[19]]);
    if length > BITCOIN_LARGEST_MESSAGE {
        return Err(PeerError::TooLarge);
    }
    let mut payload = vec![0u8; length as usize];
    from.read_exact(&mut payload)?;
    if double_sha256(&payload)[..4] != head[20..24] {
        return Err(PeerError::Damaged);
    }
    let mut command = &head[4..16];
    while let Some((0, shorter)) = command.split_last() {
        command = shorter;
    }
    Ok((command.to_vec(), payload))
}

/// Reads one of Bitcoin's variable-length counts: the count, and what
/// follows it.
pub fn read_count(data: &[u8]) -> Option<(u64, &[u8])> {
    let first = *data.first()?;
    match first {
        0..=0xfc => Some((u64::from(first), &data[1..])),
        0xfd if data.len() >= 3 => Some((
            u64::from(u16::from_le_bytes([data[1], data[2]])),
            &data[3..],
        )),
        0xfe if data.len() >= 5 => Some((
            u64::from(u32::from_le_bytes([data[1], data[2], data[3], data[4]])),
            &data[5..],
        )),
        0xff if data.len() >= 9 => {
            let mut raw = [0u8; 8];
            raw.copy_from_slice(&data[1..9]);
            Some((u64::from_le_bytes(raw), &data[9..]))
        }
        _ => None,
    }
}

/// Writes a count as Bitcoin writes one of any size: in one byte below 253,
/// in two bytes after the mark for two up to 65,535, in four after the mark
/// for four up to 4,294,967,295, and in eight after the mark for eight
/// above that.
///
/// Go: `writeCount` writes two bytes after the mark for two whatever the
/// count's size, which is wrong above 65,535 and is never reached. That is
/// mended here (number 80 in `PARITY.md`). Up to 65,535 the bytes are the
/// Go program's.
pub fn write_count(into: &mut Vec<u8>, count: usize) {
    let count = count as u64;
    match count {
        0..=0xfc => into.push(count as u8),
        0xfd..=0xffff => {
            into.push(0xfd);
            into.extend_from_slice(&(count as u16).to_le_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            into.push(0xfe);
            into.extend_from_slice(&(count as u32).to_le_bytes());
        }
        _ => {
            into.push(0xff);
            into.extend_from_slice(&count.to_le_bytes());
        }
    }
}

/// The greeting every Bitcoin connection begins with, as this program
/// sends it: it offers no services, gives no addresses and no height, and
/// asks to be sent no transactions.
pub fn greeting(now_unix: i64, nonce: [u8; 8]) -> Vec<u8> {
    let mut greeting = Vec::with_capacity(101);
    greeting.extend_from_slice(&BITCOIN_PROTOCOL_VERSION.to_le_bytes());
    greeting.extend_from_slice(&0u64.to_le_bytes());
    greeting.extend_from_slice(&now_unix.to_le_bytes());
    greeting.extend_from_slice(&[0u8; 26]); // the other side's address: not needed
    greeting.extend_from_slice(&[0u8; 26]); // this side's address: not given
    greeting.extend_from_slice(&nonce);
    greeting.push(BITCOIN_AGENT_NAME.len() as u8);
    greeting.extend_from_slice(BITCOIN_AGENT_NAME.as_bytes());
    greeting.extend_from_slice(&0i32.to_le_bytes()); // height: not given
    greeting.push(0); // send no transactions
    greeting
}

/// The question for the headers that follow the first block of `locator`
/// the other computer recognises.
pub fn headers_request(locator: &[[u8; 32]]) -> Vec<u8> {
    let mut request = Vec::with_capacity(4 + 3 + 32 * locator.len() + 32);
    request.extend_from_slice(&(BITCOIN_PROTOCOL_VERSION as u32).to_le_bytes());
    write_count(&mut request, locator.len());
    for hash in locator {
        request.extend_from_slice(hash);
    }
    request.extend_from_slice(&[0u8; 32]); // no stopping point: as many as it will send
    request
}

/// The headers in a reply. Each is followed by a count that is always
/// nought, and the reply ends with the last of them.
///
/// Go: `headersAfter` does not look at the count after each header, nor at
/// bytes after the last header. That is mended here (number 80 in
/// `PARITY.md`): a reply in which such a count is not nought, or which
/// carries bytes after its last header, cannot be read, like one that is
/// too short. Bitcoin's own nodes send neither.
pub fn headers_of_reply(payload: &[u8]) -> Result<Vec<Vec<u8>>, PeerError> {
    let Some((count, mut rest)) = read_count(payload) else {
        return Err(PeerError::HeadersCannotBeRead);
    };
    if count > BITCOIN_HEADERS_PER_REPLY as u64 || rest.len() as u64 != count * 81 {
        return Err(PeerError::HeadersCannotBeRead);
    }
    let mut headers = Vec::with_capacity(count as usize);
    for _ in 0..count {
        if rest[80] != 0 {
            return Err(PeerError::HeadersCannotBeRead);
        }
        headers.push(rest[..80].to_vec());
        rest = &rest[81..];
    }
    Ok(headers)
}

// ---------------------------------------------------------------------------
// A computer on the Bitcoin network
// ---------------------------------------------------------------------------

/// An open connection to one computer on the Bitcoin network.
pub struct BitcoinPeer {
    stream: TcpStream,
    address: String,
    /// The moment by which what is being done must be done.
    until: Instant,
    patience: Patience,
}

/// Writes all of `bytes` by the moment given.
fn write_until(mut stream: &TcpStream, bytes: &[u8], until: Instant) -> std::io::Result<()> {
    let mut gone = 0;
    while gone < bytes.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the time for this message is over",
            ));
        }
        stream.set_write_timeout(Some(left))?;
        match stream.write(&bytes[gone..]) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(count) => gone += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Opens a connection to an address, allowing so long for all of it.
fn dial(address: &str, within: Duration) -> std::io::Result<TcpStream> {
    let until = Instant::now() + within;
    let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "no address to call");
    for candidate in address.to_socket_addrs()? {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(&candidate, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

impl BitcoinPeer {
    /// The address this computer was called at.
    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    fn send(&self, command: &str, payload: &[u8]) -> Result<(), PeerError> {
        write_until(&self.stream, &bitcoin_message(command, payload), self.until)?;
        Ok(())
    }

    fn read(&self) -> Result<(Vec<u8>, Vec<u8>), PeerError> {
        read_bitcoin_message(&mut ReadUntil::new(&self.stream, self.until))
    }

    /// Opens a connection and exchanges the greeting every Bitcoin
    /// connection begins with (Go: `connectBitcoinPeer`).
    pub fn connect(
        address: &str,
        patience: &Patience,
        now_unix: i64,
    ) -> Result<BitcoinPeer, PeerError> {
        let stream = dial(address, patience.dial)?;
        let peer = BitcoinPeer {
            stream,
            address: address.to_string(),
            until: Instant::now() + patience.greeting,
            patience: *patience,
        };
        let greeted = peer.greet(now_unix);
        if greeted.is_err() {
            peer.close();
        }
        greeted.map(|()| peer)
    }

    fn greet(&self, now_unix: i64) -> Result<(), PeerError> {
        let mut nonce = [0u8; 8];
        let _ = getrandom::fill(&mut nonce);
        self.send("version", &greeting(now_unix, nonce))?;
        let (mut greeted, mut acknowledged) = (false, false);
        let mut messages = 0;
        while messages < 20 && !(greeted && acknowledged) {
            let (command, _) = self.read()?;
            match command.as_slice() {
                // Go: `connectBitcoinPeer` acknowledges a greeting each
                // time one is sent. That is mended here (number 80 in
                // `PARITY.md`): the first is acknowledged, and a second is
                // let go like any other message.
                b"version" if !greeted => {
                    greeted = true;
                    self.send("verack", &[])?;
                }
                b"verack" => acknowledged = true,
                _ => {}
            }
            messages += 1;
        }
        if !greeted || !acknowledged {
            return Err(PeerError::GreetingNotCompleted);
        }
        Ok(())
    }

    /// Asks for the headers that follow the first block in `locator` the
    /// other computer recognises. At most 2,000 come back; fewer means the
    /// other computer has no more.
    pub fn headers_after(&mut self, locator: &[[u8; 32]]) -> Result<Vec<Vec<u8>>, PeerError> {
        self.until = Instant::now() + self.patience.headers;
        self.send("getheaders", &headers_request(locator))?;
        // Other messages may arrive first. A ping is answered; the rest
        // are let go.
        for _ in 0..50 {
            let (command, payload) = self.read()?;
            match command.as_slice() {
                b"ping" => self.send("pong", &payload)?,
                b"headers" => return headers_of_reply(&payload),
                _ => {}
            }
        }
        Err(PeerError::NoHeaders)
    }
}

// ---------------------------------------------------------------------------
// Following
// ---------------------------------------------------------------------------

/// Where the latest round's headers came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    /// Nobody answered.
    Nobody,
    BitcoinNetwork,
    Explorers,
}

impl Reached {
    /// As the owner is told it. Empty when nobody answered.
    pub fn as_str(self) -> &'static str {
        match self {
            Reached::Nobody => "",
            Reached::BitcoinNetwork => "the Bitcoin network",
            Reached::Explorers => "block explorers",
        }
    }
}

struct Reaching {
    peers: Vec<BitcoinPeer>,
    addresses: Vec<String>,
    last_found: Option<Instant>,
    reached: Reached,
}

/// Keeps one chain of checked headers moving forward.
pub struct BitcoinFollower {
    chain: Mutex<BitcoinHeaderChain>,
    reaching: Mutex<Reaching>,
    patience: Patience,
    /// The height of the block following began from.
    start_height: i64,
}

/// The names of what an explorer says about one block, from which its
/// 80-byte header can be put back together.
const EXPLORER_NUMBERS: [&str; 5] = ["height", "version", "timestamp", "bits", "nonce"];
const EXPLORER_TEXTS: [&str; 2] = ["previousblockhash", "merkle_root"];

/// Rebuilds a block's 80 bytes from what an explorer says of it. Explorers
/// show hashes reversed. Each number is cut to its lowest 32 bits.
pub fn explorer_header(
    version: i64,
    previous: &str,
    merkle: &str,
    time: i64,
    bits: i64,
    nonce: i64,
) -> Option<Vec<u8>> {
    let previous = decode_hex(previous).filter(|hash| hash.len() == 32)?;
    let merkle = decode_hex(merkle).filter(|hash| hash.len() == 32)?;
    let mut raw = vec![0u8; 80];
    raw[0..4].copy_from_slice(&(version as u32).to_le_bytes());
    for i in 0..32 {
        raw[4 + i] = previous[31 - i];
        raw[36 + i] = merkle[31 - i];
    }
    raw[68..72].copy_from_slice(&(time as u32).to_le_bytes());
    raw[72..76].copy_from_slice(&(bits as u32).to_le_bytes());
    raw[76..80].copy_from_slice(&(nonce as u32).to_le_bytes());
    Some(raw)
}

/// The headers of a page of blocks from an explorer, lowest first. Nothing
/// if the page cannot be read or holds no block. A block whose hashes
/// cannot be read is left out.
pub fn headers_of_page(body: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut blocks = read_records(body, &EXPLORER_NUMBERS, &EXPLORER_TEXTS).ok()?;
    if blocks.is_empty() {
        return None;
    }
    // Blocks of one height stay in the order they came in. The Go program
    // does not promise that for a page of more than twelve blocks: see
    // `PARITY.md`.
    blocks.sort_by_key(|(numbers, _)| numbers[0]);
    Some(
        blocks
            .iter()
            .filter_map(|(numbers, texts)| {
                explorer_header(
                    numbers[1], &texts[0], &texts[1], numbers[2], numbers[3], numbers[4],
                )
            })
            .collect(),
    )
}

/// Puts after a run of headers those of a second run that carry it on: the
/// first of them that names the last header of the run as the block before
/// it, and each one after that for as long as it names the one before.
/// Headers of the second run that are in the first already, or that do not
/// join it, are left out.
fn continue_with(run: &mut Vec<Vec<u8>>, more: &[Vec<u8>]) {
    let names = |header: &[u8], before: &[u8]| {
        header.len() == 80 && before.len() == 80 && header[4..36] == double_sha256(before)
    };
    let Some(last) = run.last() else {
        return;
    };
    let Some(first) = more.iter().position(|header| names(header, last)) else {
        return;
    };
    for header in &more[first..] {
        match run.last() {
            Some(last) if names(header, last) => run.push(header.clone()),
            _ => break,
        }
    }
}

impl BitcoinFollower {
    /// Begins following from the starting block. Nothing when a height
    /// cannot be reached that way: the height is not after the starting
    /// block (Go: `newBitcoinFollower`).
    pub fn new(height: i64, setting: &BitcoinSetting) -> Option<Self> {
        BitcoinFollower::with_patience(height, setting, Patience::default())
    }

    /// The same, with the waits given by the caller.
    pub fn with_patience(
        height: i64,
        setting: &BitcoinSetting,
        patience: Patience,
    ) -> Option<Self> {
        if height <= setting.start_height {
            return None;
        }
        let chain =
            BitcoinHeaderChain::new(setting.figures, setting.start_height, &setting.start_header)
                .ok()?;
        Some(BitcoinFollower {
            chain: Mutex::new(chain),
            reaching: Mutex::new(Reaching {
                peers: Vec::new(),
                addresses: Vec::new(),
                last_found: None,
                reached: Reached::Nobody,
            }),
            patience,
            start_height: setting.start_height,
        })
    }

    /// The height followed to.
    pub fn tip_height(&self) -> i64 {
        locked(&self.chain).tip_height()
    }

    /// The header followed at a height, if that height has been reached.
    pub fn header_at(&self, height: i64) -> Option<String> {
        locked(&self.chain).header_at(height)
    }

    /// How many computers on the Bitcoin network are connected.
    pub fn connected(&self) -> usize {
        locked(&self.reaching).peers.len()
    }

    /// The addresses still to be tried, in the order they will be.
    pub fn addresses_to_try(&self) -> Vec<String> {
        locked(&self.reaching).addresses.clone()
    }

    /// Brings the open connections up to the number wanted.
    fn connect_more(&self, reaching: &mut Reaching, sources: &dyn BitcoinSources) {
        let missing = BITCOIN_PEERS_WANTED.saturating_sub(reaching.peers.len());
        if missing == 0 {
            return;
        }
        if reaching.addresses.len() < missing * 2
            && reaching
                .last_found
                .is_none_or(|found| found.elapsed() > self.patience.find_again)
        {
            reaching.last_found = Some(Instant::now());
            reaching.addresses.extend(sources.find_bitcoin_peers());
        }
        // Twice as many are tried as are wanted: many listed computers are
        // not reachable at any given moment.
        let attempts = (missing * 2).min(reaching.addresses.len());
        let trying: Vec<String> = reaching.addresses.drain(..attempts).collect();
        let now = sources.now_unix();
        let patience = self.patience;
        let (connected, results) = mpsc::channel();
        std::thread::scope(|scope| {
            for address in &trying {
                let connected = connected.clone();
                scope.spawn(move || {
                    let _ = connected.send(BitcoinPeer::connect(address, &patience, now).ok());
                });
            }
            drop(connected);
            for _ in &trying {
                if let Ok(Some(peer)) = results.recv() {
                    if reaching.peers.len() < BITCOIN_PEERS_WANTED {
                        reaching.peers.push(peer);
                    } else {
                        peer.close();
                    }
                }
            }
        });
    }

    /// Asks each connected computer for what follows, until it has no
    /// more. It says whether any of them answered.
    fn ask_the_bitcoin_network(
        &self,
        reaching: &mut Reaching,
        sources: &dyn BitcoinSources,
    ) -> bool {
        self.connect_more(reaching, sources);
        let mut answered = false;
        let mut kept = Vec::new();
        for mut peer in std::mem::take(&mut reaching.peers) {
            let mut good = true;
            for _ in 0..50 {
                let locator = locked(&self.chain).locator();
                let Ok(headers) = peer.headers_after(&locator) else {
                    good = false;
                    break;
                };
                answered = true;
                // A computer whose headers fail the checks is on some other
                // chain, or is not honest. Either way it is not asked again.
                let (_, refused) = locked(&self.chain).offer(&headers, sources.now_unix());
                if refused.is_some() && !headers.is_empty() {
                    good = false;
                    break;
                }
                if headers.len() < BITCOIN_HEADERS_PER_REPLY {
                    break;
                }
            }
            if good {
                kept.push(peer);
            } else {
                peer.close();
            }
        }
        reaching.peers = kept;
        answered
    }

    /// Fills in from public block explorers, a page of blocks at a time.
    /// It says whether any of them answered.
    fn ask_the_explorers(&self, sources: &dyn BitcoinSources) -> bool {
        let mut answered = false;
        let mut pages = 0;
        for source in sources.shuffled(sources.explorers()) {
            let Some(text) = sources.get(
                &format!("{source}/blocks/tip/height"),
                EXPLORER_SMALL_ANSWER,
            ) else {
                continue;
            };
            let (their_tip, read) = parse_int_as_go(&text);
            if !read {
                continue;
            }
            answered = true;
            // A page holds the blocks at and below the height asked for.
            // The first page asked reaches back over the newest blocks
            // held, so that a replaced block is noticed.
            let mut back = 0i64;
            // The pages that began above anything held here, kept while
            // the page below them is asked for, and how often this
            // explorer has been asked to look lower.
            let mut above: Option<Vec<Vec<u8>>> = None;
            let mut looked_lower = 0;
            while pages < EXPLORER_PAGES_PER_ROUND {
                let ours = self.tip_height();
                if ours >= their_tip && back == 0 {
                    break;
                }
                let top = ours.wrapping_add(10).wrapping_sub(back).min(their_tip);
                // Nothing below the starting block can join what is held.
                if back > 0 && top < self.start_height {
                    break;
                }
                pages += 1;
                let Some(body) =
                    sources.get(&format!("{source}/blocks/{top}"), EXPLORER_PAGE_BYTES)
                else {
                    break;
                };
                let Some(mut headers) = headers_of_page(&body) else {
                    break;
                };
                // A page asked for after one that began above anything
                // held is shown together with what was fetched above it. By
                // itself it reaches no higher than what is held, and a
                // branch no longer than the one held is not taken: a node
                // whose newest blocks were replaced would then never move
                // over. And the looking lower goes on, a page at a time,
                // until the explorer's blocks join what is held or the
                // pages of this round are used up. (The Go program looks
                // lower once and shows that page alone: see `PORTING.md`,
                // "Changed on purpose".)
                if let Some(above) = above.take() {
                    continue_with(&mut headers, &above);
                }
                let (added, refused) = locked(&self.chain).offer(&headers, sources.now_unix());
                if refused == Some(FollowingError::DoNotConnect) {
                    // What was fetched begins above anything held here:
                    // look ten blocks lower. One explorer is asked to do
                    // so only so often: an explorer whose blocks never join
                    // would otherwise use up the pages of the whole round,
                    // and the explorers after it would not be asked.
                    if looked_lower >= EXPLORER_LOOKS_LOWER {
                        break;
                    }
                    looked_lower += 1;
                    back = back.wrapping_add(10);
                    above = Some(headers);
                    continue;
                }
                back = 0;
                if added == 0 {
                    break;
                }
            }
            if self.tip_height() >= their_tip {
                break;
            }
        }
        answered
    }

    /// Fetches whatever headers are new, and returns the height followed
    /// to. It is safe to call from more than one place.
    pub fn advance(&self, sources: &dyn BitcoinSources) -> i64 {
        let mut reaching = locked(&self.reaching);
        let before = self.tip_height();
        reaching.reached = Reached::Nobody;
        if self.ask_the_bitcoin_network(&mut reaching, sources) {
            reaching.reached = Reached::BitcoinNetwork;
        }
        // The explorers are asked whenever the Bitcoin network brought
        // nothing new: usually there is nothing new, and it costs one small
        // question, but it also means that computers which answer and hold
        // headers back cannot keep this node waiting.
        if self.tip_height() == before
            && self.ask_the_explorers(sources)
            && (reaching.reached == Reached::Nobody || self.tip_height() > before)
        {
            reaching.reached = Reached::Explorers;
        }
        self.tip_height()
    }

    /// Where the latest round's headers came from.
    pub fn source(&self) -> Reached {
        locked(&self.reaching).reached
    }

    /// Closes the connections. The headers followed are kept.
    pub fn done(&self) {
        let mut reaching = locked(&self.reaching);
        // Their addresses are tried first next time: they are known to
        // answer.
        for peer in std::mem::take(&mut reaching.peers) {
            peer.close();
            reaching.addresses.insert(0, peer.address);
        }
    }
}

// ---------------------------------------------------------------------------
// One block, asked of the explorers
// ---------------------------------------------------------------------------

/// Asks one explorer for the header of the Bitcoin block at `height`. The
/// header is nothing while that block does not exist yet. The height is the
/// one Bitcoin has reached according to this explorer, or nought if it did
/// not say (Go: `anchorFromSource`).
pub fn anchor_from_source(
    sources: &dyn BitcoinSources,
    source: &str,
    height: i64,
    easiest_bits: u32,
) -> (Option<String>, i64) {
    let mut tip = 0;
    // Go: `anchorFromSource` keeps what `strconv.ParseInt` gives back with
    // a fault, and for a number too large for 64 bits that is the largest
    // number there is, also with other bytes after the digits. A waiting
    // node then says Bitcoin has reached the height. That is mended here
    // (number 81 in `PARITY.md`): a height that is not read without a fault
    // is no answer, as it is in a follower's round.
    if let Some(text) = sources.get(
        &format!("{source}/blocks/tip/height"),
        EXPLORER_SMALL_ANSWER,
    ) && let (said, true) = parse_int_as_go(&text)
    {
        tip = said;
    }
    let found = || {
        let hash = sources.get(
            &format!("{source}/block-height/{height}"),
            EXPLORER_SMALL_ANSWER,
        )?;
        let hash = String::from_utf8(hash).ok()?;
        if !is_lower_hex(&hash, 64) {
            return None;
        }
        let header = sources.get(
            &format!("{source}/block/{hash}/header"),
            EXPLORER_SMALL_ANSWER,
        )?;
        // A header that is not text is no header: it could not be hex.
        let header = lowercase_as_go(&String::from_utf8(header).ok()?);
        // The header must be a real Bitcoin header, and the one this
        // explorer itself says sits at that height.
        let (its_hash, _) = parse_bitcoin_header_with_limit(&header, easiest_bits).ok()?;
        (its_hash == hash).then_some(header)
    };
    (found(), tip)
}

/// Asks every explorer at once and returns the header that enough of them
/// agree on, or nothing. The height is the highest any of them reported
/// before the matter was settled (Go: `lookUpAnchor`).
pub fn look_up_anchor(
    sources: &Arc<dyn BitcoinSources>,
    height: i64,
    easiest_bits: u32,
) -> (Option<String>, i64) {
    let asked = sources.explorers();
    let (answer, answers) = mpsc::channel();
    for source in &asked {
        let (sources, source, answer) = (Arc::clone(sources), source.clone(), answer.clone());
        // Not waited for: a slow explorer delays nobody once the matter is
        // settled.
        std::thread::spawn(move || {
            let _ = answer.send(anchor_from_source(
                sources.as_ref(),
                &source,
                height,
                easiest_bits,
            ));
        });
    }
    drop(answer);
    // One header must have the votes it needs, and no other may. If Bitcoin
    // itself is undecided between two blocks at that height, the explorers
    // will be too, and the node waits for them to settle.
    let mut votes: Vec<(String, usize)> = Vec::new();
    let mut tip = 0;
    let mut header = None;
    let mut with_enough = 0;
    let mut waiting = asked.len();
    while waiting > 0 {
        // An explorer whose thread came to a sudden end counts as one that
        // found nothing.
        let (candidate, its_tip) = answers.recv().unwrap_or((None, 0));
        waiting -= 1;
        if its_tip > tip {
            tip = its_tip;
        }
        if let Some(candidate) = candidate {
            match votes.iter_mut().find(|(held, _)| *held == candidate) {
                Some((_, count)) => *count += 1,
                None => votes.push((candidate, 1)),
            }
        }
        with_enough = 0;
        let mut rival_could_still_reach = false;
        for (candidate, count) in &votes {
            if *count >= ANCHOR_SOURCES_NEEDED {
                header = Some(candidate.clone());
                with_enough += 1;
            } else if count + waiting >= ANCHOR_SOURCES_NEEDED {
                rival_could_still_reach = true;
            }
        }
        // Settled early: one header has its votes, and the explorers still
        // to answer could not give any other header as many.
        if with_enough == 1 && !rival_could_still_reach && waiting < ANCHOR_SOURCES_NEEDED {
            break;
        }
    }
    if with_enough != 1 {
        return (None, tip);
    }
    (header, tip)
}

// ---------------------------------------------------------------------------
// The real thing
// ---------------------------------------------------------------------------

/// The Bitcoin network and the explorers as they are: the names are looked
/// up, and the explorers are asked over the web.
#[derive(Debug, Clone, Default)]
pub struct TheInternet {
    pub patience: Patience,
}

impl BitcoinSources for TheInternet {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        let (found, findings) = mpsc::channel();
        for name in BITCOIN_LOOKUP_NAMES {
            let found = found.clone();
            std::thread::spawn(move || {
                let addresses: Vec<String> = (name, BITCOIN_PORT)
                    .to_socket_addrs()
                    .map(|hosts| hosts.map(|host| host.to_string()).collect())
                    .unwrap_or_default();
                let _ = found.send(addresses);
            });
        }
        drop(found);
        let until = Instant::now() + self.patience.lookup;
        let mut addresses = Vec::new();
        // A name that is not answered in time is left out. Its look-up is
        // not waited for.
        while let Ok(more) = findings.recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            addresses.extend(more);
        }
        shuffled(addresses)
    }

    fn explorers(&self) -> Vec<String> {
        ANCHOR_SOURCES
            .iter()
            .map(|source| source.to_string())
            .collect()
    }

    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        get_from_explorer(url, at_most, self.patience.page)
    }
}

/// The system's list of certificate authorities, read once.
fn system_roots() -> ureq::tls::RootCerts {
    static ROOTS: OnceLock<ureq::tls::RootCerts> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let found = rustls_native_certs::load_native_certs();
            let certificates: Vec<ureq::tls::Certificate<'static>> = found
                .certs
                .iter()
                .map(|certificate| {
                    ureq::tls::Certificate::from_der(certificate.as_ref()).to_owned()
                })
                .collect();
            ureq::tls::RootCerts::new_with_certs(&certificates)
        })
        .clone()
}

/// The web client the explorers are asked with, straight or through a
/// proxy. One is kept for each proxy, so that a connection to an explorer
/// is used again for the next page, as the Go program's one client uses
/// it. Nothing when a proxy is named that cannot be used: an owner who
/// set one would rather have no answer than be asked for straight.
fn explorer_agent(proxy: Option<&str>) -> Option<ureq::Agent> {
    static AGENTS: OnceLock<Mutex<HashMap<String, Option<ureq::Agent>>>> = OnceLock::new();
    let agents = AGENTS.get_or_init(Mutex::default);
    let mut agents = agents.lock().unwrap_or_else(PoisonError::into_inner);
    agents
        .entry(proxy.unwrap_or_default().to_string())
        .or_insert_with(|| {
            let through = match proxy {
                Some(proxy) => Some(ureq::Proxy::new(proxy).ok()?),
                None => None,
            };
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(system_roots())
                .build();
            Some(
                ureq::Agent::config_builder()
                    .http_status_as_error(false)
                    .tls_config(tls)
                    // Set by hand in either case: left alone, the library
                    // would read the environment by rules of its own.
                    .proxy(through)
                    // Go's client asks ten times at most: the address and
                    // nine it was sent on to.
                    .max_redirects(9)
                    .build()
                    .into(),
            )
        })
        .clone()
}

/// What the environment says about proxies, read once, as Go's client
/// reads it once.
fn proxies() -> &'static ProxySettings {
    static PROXIES: OnceLock<ProxySettings> = OnceLock::new();
    PROXIES.get_or_init(ProxySettings::from_environment)
}

/// Fetches an answer of at most `at_most` bytes within the time given, and
/// takes the blank space off both ends (Go: `anchorGetUpTo`). Nothing
/// unless the answer is "done".
///
/// Every explorer the program names is asked over `https://`. The Go
/// program uses Go's own TLS and holds an explorer's certificate to the
/// list of authorities the system keeps. Here the TLS is `rustls`, and the
/// certificate is held to the same list. Neither program asks whether a
/// certificate has been withdrawn. An explorer whose certificate does not
/// hold gives no answer.
///
/// A proxy named in the environment is used as Go's client uses it
/// (`proxy.rs`): `HTTPS_PROXY` for these addresses, a SOCKS proxy included,
/// and never for this machine itself.
pub fn get_from_explorer(url: &str, at_most: u64, within: Duration) -> Option<Vec<u8>> {
    get_through(url, at_most, within, proxies().proxy_for(url).as_deref())
}

/// [`get_from_explorer`] with the proxy handed in: nothing for none.
pub fn get_through(
    url: &str,
    at_most: u64,
    within: Duration,
    proxy: Option<&str>,
) -> Option<Vec<u8>> {
    let agent = explorer_agent(proxy)?;
    let mut response = agent
        .get(url)
        .config()
        .timeout_global(Some(within))
        .build()
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(at_most)
        .read_to_end(&mut body)
        .ok()?;
    Some(trim_space_as_go(&body).to_vec())
}
