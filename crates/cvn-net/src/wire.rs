//! A message on the wire.
//!
//! Every message between nodes is one frame: four bytes giving the length of
//! the payload, 32 bytes of signature over the payload, and the payload,
//! which is a word, a colon, and what the word is about ("BLOCK_BROADCAST:"
//! and a block, for example).
//!
//! The signature is made with a key every node of one network shares (see
//! `MessageKey`). It is not a secret: it is in the source. It lets a node
//! drop, cheaply and before reading it, anything that was not written for
//! this network, such as a message from a node of another CVN network or the
//! stray traffic every open port receives.
//!
//! This is a port of the part of `gossip_mesh.go` headed "A message on the
//! wire", and of the signing in `security_harness.go`. A Rust node and a Go
//! node must read each other's frames, so every byte here is held to what
//! the Go program writes and reads.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::params::NetParams;
use crate::room::{FrameRoom, RoomTaker};

/// The largest message a node will read: 2 MB, several times the largest
/// block.
pub const MAX_PAYLOAD_FRAME_SIZE: usize = 2048 * 1024;
/// How long an inbound connection may say nothing before it is closed.
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The size above which a message needs room.
pub const FRAME_COUNTED_OVER_BYTES: usize = 16 << 10;
/// How much of a large message is read at a time.
pub const FRAME_READ_PIECE_BYTES: usize = 32 << 10;
/// How many large messages one connection may send that find no room before
/// it is closed. It may call again.
pub const FRAMES_WITHOUT_ROOM_AT_MOST: usize = 8;
/// The most read of an answer that is always short: a list of peers, or a
/// word about what the other node understands.
pub const SMALL_ANSWER_BYTES: i64 = 64 << 10;
/// How long a node waits for another to take a frame. A node that stops
/// reading must not be able to hang the sender.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The name of the setting that gives a node another message key than its
/// network's own.
pub const AUTH_TOKEN_SETTING: &str = "CVN_NETWORK_AUTH_TOKEN";

/// The key every message between nodes of one network is signed with:
/// HMAC with SHA-256 (RFC 2104).
#[derive(Clone)]
pub struct MessageKey {
    /// The key, padded to one block of the hash and mixed with each of the
    /// two fixed bytes, once, when the key is made.
    inner: [u8; 64],
    outer: [u8; 64],
}

impl MessageKey {
    /// A key from its bytes.
    pub fn new(key: &[u8]) -> Self {
        let mut block = [0u8; 64];
        if key.len() > block.len() {
            // A key longer than a block of the hash is its own digest.
            block[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        MessageKey {
            inner: block.map(|byte| byte ^ 0x36),
            outer: block.map(|byte| byte ^ 0x5c),
        }
    }

    /// The key a node of this network signs with: the network's own, unless
    /// the owner has set another in the environment. The setting is taken
    /// as the bytes it holds, as the Go program takes it, so that a key
    /// that is not valid text is still the key.
    pub fn of(params: &NetParams) -> Self {
        match std::env::var_os(AUTH_TOKEN_SETTING) {
            Some(token) if !token.is_empty() => MessageKey::new(token.as_encoded_bytes()),
            _ => MessageKey::new(params.auth_key.as_bytes()),
        }
    }

    /// The signature of a payload.
    pub fn sign(&self, payload: &[u8]) -> [u8; 32] {
        let first = Sha256::new()
            .chain_update(self.inner)
            .chain_update(payload)
            .finalize();
        Sha256::new()
            .chain_update(self.outer)
            .chain_update(first)
            .finalize()
            .into()
    }

    /// Whether a signature is this key's signature of the payload. The time
    /// it takes does not depend on where the two differ.
    pub fn verifies(&self, payload: &[u8], signature: &[u8]) -> bool {
        let expected = self.sign(payload);
        if signature.len() != expected.len() {
            return false;
        }
        let difference = expected
            .iter()
            .zip(signature)
            .fold(0u8, |so_far, (a, b)| so_far | (a ^ b));
        difference == 0
    }
}

impl std::fmt::Debug for MessageKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MessageKey")
    }
}

/// One message taken off a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub payload: Vec<u8>,
    /// The signature that came with it. Whether it is good is for the
    /// caller to ask, with [`MessageKey::verifies`].
    pub signature: [u8; 32],
    /// The room the message took, which the caller gives back when it has
    /// done with the message. Nought for a message too small to be counted.
    pub held: i64,
}

/// Why no message was read. The texts are the Go program's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// The connection ended where a message, or its signature, would begin.
    #[error("EOF")]
    End,
    /// The connection ended part-way through a message.
    #[error("unexpected EOF")]
    CutShort,
    /// The four bytes read as a length state more than a node reads.
    /// Whatever sent them is almost never a CVN node.
    #[error("a frame of {length} bytes is over the limit")]
    TooLarge { header: [u8; 4], length: u32 },
    /// A large message was taken off the connection and not kept. The
    /// connection is still good, and the next message can be read as usual.
    #[error("no room for a message this large just now")]
    NoRoom,
    /// The connection failed, or said nothing for too long.
    #[error("{1}")]
    Io(std::io::ErrorKind, String),
}

impl From<std::io::Error> for FrameError {
    fn from(error: std::io::Error) -> Self {
        FrameError::Io(error.kind(), error.to_string())
    }
}

/// A guess at what sent four bytes that were read as a length.
pub fn looks_like(header: [u8; 4]) -> &'static str {
    match &header {
        b"GET " | b"POST" | b"HEAD" | b"PUT " | b"OPTI" | b"CONN" => "an HTTP request",
        [0x16, 0x03, _, _] => "a TLS handshake",
        [b'S', b'S', b'H', _] => "an SSH client",
        _ => "unknown",
    }
}

/// Reads until `into` is full. If the connection ends before the first
/// byte, that is the end; if it ends later, the message was cut short.
/// A connection read until one moment and no longer.
///
/// The Go program sets one moment by which a whole message must have come
/// (`SetReadDeadline`): the wait for it to begin, its length, its signature
/// and its payload together. The time limit a connection has of itself is
/// for each read on its own, so a far end that sent a byte now and then
/// would be waited on for as long as it liked. Here every read is given
/// what is left until the moment, and none is made after it.
pub struct ReadUntil<'a> {
    connection: &'a TcpStream,
    until: Instant,
    /// Set when this end closes the connection. A read that is waiting is
    /// then given up, as it is at once in the Go program. (Shutting a
    /// connection down does not wake a read that waits on it on every
    /// system, so the read looks at this now and then.)
    closed: Option<&'a AtomicBool>,
}

/// How long a read waits before it looks whether this end has closed the
/// connection.
const LOOKS_WHETHER_CLOSED_EVERY: Duration = Duration::from_millis(100);

impl<'a> ReadUntil<'a> {
    pub fn new(connection: &'a TcpStream, until: Instant) -> Self {
        ReadUntil {
            connection,
            until,
            closed: None,
        }
    }

    /// The same, for a connection that this end may close while it is
    /// read: the read then ends as if the stream had.
    pub fn unless_closed(mut self, closed: &'a AtomicBool) -> Self {
        self.closed = Some(closed);
        self
    }

    /// The same, the moment being so long from now.
    pub fn within(connection: &'a TcpStream, limit: Duration) -> Self {
        ReadUntil::new(connection, Instant::now() + limit)
    }
}

impl Read for ReadUntil<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self
                .closed
                .is_some_and(|closed| closed.load(Ordering::SeqCst))
            {
                return Ok(0);
            }
            let left = self.until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the time for this message is over",
                ));
            }
            let wait = match self.closed {
                Some(_) => left.min(LOOKS_WHETHER_CLOSED_EVERY),
                None => left,
            };
            self.connection.set_read_timeout(Some(wait))?;
            let mut connection = self.connection;
            match connection.read(into) {
                Err(error)
                    if self.closed.is_some()
                        && matches!(
                            error.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) => {}
                other => return other,
            }
        }
    }
}

fn read_full(reader: &mut impl Read, into: &mut [u8]) -> Result<(), FrameError> {
    let mut filled = 0;
    while filled < into.len() {
        match reader.read(&mut into[filled..]) {
            Ok(0) if filled == 0 => return Err(FrameError::End),
            Ok(0) => return Err(FrameError::CutShort),
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Takes one frame off a connection, whatever its size up to the limit. It
/// checks the length against the limit and nothing else: whether the
/// signature is good is for the caller to decide.
pub fn read_frame(reader: &mut impl Read) -> Result<Frame, FrameError> {
    read_frame_within(reader, None)
}

/// Takes one frame off a connection where the answer expected is always
/// short. A longer one is taken off the connection without being kept, and
/// is an error.
pub fn read_small_frame(reader: &mut impl Read) -> Result<Frame, FrameError> {
    let room = FrameRoom::new(SMALL_ANSWER_BYTES);
    let mut frame = read_frame_within(reader, Some(&mut &room))?;
    // The room was this reading's own, so nothing is left to give back.
    frame.held = 0;
    Ok(frame)
}

/// Takes one frame off a connection that stays open and may be sent large
/// messages by a stranger. A message over [`FRAME_COUNTED_OVER_BYTES`] takes
/// room from `room` as its bytes arrive. If the room runs out the message is
/// taken off the connection without being kept, and the next message can be
/// read as usual. With no room given, every message is read.
pub fn read_frame_within(
    reader: &mut impl Read,
    room: Option<&mut dyn RoomTaker>,
) -> Result<Frame, FrameError> {
    let mut header = [0u8; 4];
    read_full(reader, &mut header)?;
    let length = u32::from_be_bytes(header);
    if length as usize > MAX_PAYLOAD_FRAME_SIZE {
        return Err(FrameError::TooLarge { header, length });
    }
    let length = length as usize;
    let mut signature = [0u8; 32];
    read_full(reader, &mut signature)?;
    if let Some(room) = room
        && length > FRAME_COUNTED_OVER_BYTES
    {
        let (payload, held) = read_large_payload(reader, room, length)?;
        return Ok(Frame {
            payload,
            signature,
            held,
        });
    }
    // The space for the payload grows with what arrives, instead of being
    // set aside in full on the word of the first four bytes: a stranger who
    // states the largest size and then sends nothing holds almost nothing.
    let mut payload = Vec::new();
    reader.take(length as u64).read_to_end(&mut payload)?;
    if payload.len() != length {
        return Err(FrameError::CutShort);
    }
    Ok(Frame {
        payload,
        signature,
        held: 0,
    })
}

/// Reads a large message's payload a piece at a time, taking room for each
/// piece once it has arrived. Room is never held on the word of the first
/// four bytes: a stranger who states the largest size and then sends
/// nothing, or sends slowly, holds only what it has sent. On any error the
/// room taken is given back.
fn read_large_payload(
    reader: &mut impl Read,
    room: &mut dyn RoomTaker,
    length: usize,
) -> Result<(Vec<u8>, i64), FrameError> {
    let mut piece = vec![0u8; FRAME_READ_PIECE_BYTES];
    let mut payload = Vec::new();
    let mut held = 0i64;
    while payload.len() < length {
        let want = (length - payload.len()).min(piece.len());
        let arrived = match reader.read(&mut piece[..want]) {
            Ok(0) => {
                room.give(held);
                return Err(FrameError::CutShort);
            }
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                room.give(held);
                return Err(error.into());
            }
        };
        if !room.take(arrived as i64) {
            room.give(held);
            // The rest of the message is taken off the connection, so that
            // the next one is read from its start.
            let rest = (length - payload.len() - arrived) as u64;
            let passed_over = std::io::copy(&mut reader.take(rest), &mut std::io::sink())?;
            if passed_over < rest {
                return Err(FrameError::End);
            }
            return Err(FrameError::NoRoom);
        }
        held += arrived as i64;
        payload.extend_from_slice(&piece[..arrived]);
    }
    Ok((payload, held))
}

/// A payload as it goes on the wire: its length, its signature, and itself.
/// Nothing is made of a payload larger than a node reads: no node would
/// read it, and it would be counted against the sender.
pub fn frame(key: &MessageKey, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD_FRAME_SIZE {
        return None;
    }
    let mut frame = Vec::with_capacity(4 + 32 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&key.sign(payload));
    frame.extend_from_slice(payload);
    Some(frame)
}

/// Why a frame was not sent.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error(
        "a message of {0} bytes was not sent: the largest a node reads is {MAX_PAYLOAD_FRAME_SIZE}"
    )]
    TooLarge(usize),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Writes one frame, in one write. A connection is written to from several
/// places at once (answers to pings, blocks, transfers), and separate writes
/// could interleave two frames into nonsense.
pub fn write_frame(
    writer: &mut impl Write,
    key: &MessageKey,
    payload: &[u8],
) -> Result<(), SendError> {
    let frame = frame(key, payload).ok_or(SendError::TooLarge(payload.len()))?;
    writer.write_all(&frame)?;
    Ok(())
}

/// Sends one frame to another node, and says whether it went. If the write
/// fails the connection is closed: part of the frame may have gone, and
/// whatever was written next would be read as the rest of it, as nonsense
/// counted against this node. Whoever holds the connection opens another.
pub fn send_frame(connection: &TcpStream, key: &MessageKey, payload: &[u8]) -> bool {
    send_frame_within(connection, key, payload, WRITE_TIMEOUT)
}

/// The same, with the time a whole frame is allowed given by the caller.
/// Every node allows `WRITE_TIMEOUT`, but for a word to a connection it
/// does not serve, which is allowed less ([`crate::line::Line::send_within`]);
/// another figure is for tests.
pub(crate) fn send_frame_within(
    mut connection: &TcpStream,
    key: &MessageKey,
    payload: &[u8],
    limit: Duration,
) -> bool {
    let Some(frame) = frame(key, payload) else {
        return false;
    };
    let sent = write_within(
        |bytes, left| {
            connection.set_write_timeout(Some(left))?;
            connection.write(bytes)
        },
        &frame,
        limit,
        Instant::now,
    );
    if sent.is_err() {
        let _ = connection.shutdown(Shutdown::Both);
        return false;
    }
    true
}

/// Writes all of `bytes`, allowing `limit` for the whole of them and not
/// for each write, as the Go program sets one moment by which a frame must
/// be gone. `write_some` is handed what is still to go and how long is
/// left, and says how much it took.
fn write_within(
    mut write_some: impl FnMut(&[u8], Duration) -> std::io::Result<usize>,
    mut bytes: &[u8],
    limit: Duration,
    now: impl Fn() -> Instant,
) -> std::io::Result<()> {
    let until = now() + limit;
    while !bytes.is_empty() {
        let left = until.saturating_duration_since(now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        match write_some(bytes, left) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_signature_is_hmac_with_sha256_as_its_standard_gives_it() {
        // RFC 4231, the published test cases for HMAC with SHA-256.
        // Test case 1.
        assert_eq!(
            hex(&MessageKey::new(&[0x0b; 20]).sign(b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        // Test case 2: a key shorter than the signature.
        assert_eq!(
            hex(&MessageKey::new(b"Jefe").sign(b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than a block of the hash.
        assert_eq!(
            hex(&MessageKey::new(&[0xaa; 131])
                .sign(b"Test Using Larger Than Block-Size Key - Hash Key First")),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    // Found by a second reviewer: the test below this one tries the
    // counting of time with a writer of its own, and would pass if a frame
    // sent to another node paid no heed to the time that is left. Here a
    // real connection is filled until the other end, which reads nothing,
    // can take no more. The frame that does not go must be given up within
    // the time allowed for a whole frame, and the connection closed.
    #[test]
    fn a_frame_to_an_end_that_reads_nothing_is_given_up_in_the_time_allowed() {
        let key = MessageKey::new(b"a key for this test");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let ours = TcpStream::connect(listener.local_addr().expect("its address"))
            .expect("a connection to this machine");
        let (_theirs, _) = listener.accept().expect("the other end");
        let allowed = Duration::from_millis(400);
        let payload = vec![0u8; MAX_PAYLOAD_FRAME_SIZE];

        let mut gone = 0;
        let took = loop {
            let began = Instant::now();
            if !send_frame_within(&ours, &key, &payload, allowed) {
                break began.elapsed();
            }
            gone += 1;
            assert!(
                gone < 2000,
                "2,000 frames of two megabytes went to an end that reads nothing"
            );
        };
        assert!(
            took >= allowed / 2 && took < allowed * 4,
            "the frame was given up after {took:?}, where a whole frame is allowed {allowed:?}"
        );
        // The connection is closed: nothing more goes down it.
        assert!(
            !send_frame_within(&ours, &key, b"PEER_PING", allowed),
            "a frame went down a connection that was closed after a frame failed"
        );
    }

    // Found by a reviewer (review R3, finding 7). The Go program sets one
    // moment, five seconds on, by which a whole frame must be gone. Allowing
    // five seconds for each write let an end that takes a little every few
    // seconds hold the sender for as long as it liked.
    #[test]
    fn a_frame_has_five_seconds_in_all_and_not_for_each_write() {
        use std::cell::{Cell, RefCell};
        let start = Instant::now();
        let clock = Cell::new(start);
        let allowed = RefCell::new(Vec::new());
        // An end that takes one byte every two seconds.
        let slow = |bytes: &[u8], left: Duration| {
            allowed.borrow_mut().push(left);
            clock.set(clock.get() + Duration::from_secs(2));
            Ok(bytes.len().min(1))
        };
        let sent = write_within(slow, &[7u8; 10], Duration::from_secs(5), || clock.get());
        assert_eq!(
            sent.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::TimedOut)
        );
        assert_eq!(
            *allowed.borrow(),
            [5, 3, 1].map(Duration::from_secs),
            "each write was allowed what was left of the five seconds"
        );

        // An end that takes what it is given is written to in one go.
        let written = RefCell::new(Vec::new());
        let quick = |bytes: &[u8], _: Duration| {
            written.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        };
        assert!(write_within(quick, &[7u8; 10], Duration::from_secs(5), Instant::now).is_ok());
        assert_eq!(*written.borrow(), [7u8; 10]);
    }

    #[test]
    fn a_signature_of_another_length_is_never_good() {
        let key = MessageKey::new(b"a key");
        let good = key.sign(b"payload");
        assert!(key.verifies(b"payload", &good));
        assert!(!key.verifies(b"payload", &good[..31]));
        assert!(!key.verifies(b"payload", &[&good[..], &[0]].concat()));
        assert!(!key.verifies(b"payload", &[]));
        assert!(!key.verifies(b"payloae", &good));
    }
}
