//! One open connection to another node, as everything that sends knows it.
//!
//! A connection is written to from several places at once: answers to
//! hellos, blocks, transfers, questions. The Go program writes each message
//! with one call, and its library lets one such call through at a time, so
//! two messages never run into each other. Here that is a lock held for the
//! whole of a message.
//!
//! Reading is another matter: one place reads a connection, the thread that
//! serves it, and it reads the stream itself.

use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use std::time::{Duration, Instant};

use crate::wire::{MessageKey, ReadUntil, send_frame, send_frame_within};

/// The name a connection is kept under in a node's tables: a number no
/// other connection of this program has had.
pub type LineId = u64;

static NEXT_LINE: AtomicU64 = AtomicU64::new(1);

/// One open connection and the key its messages are signed with.
pub struct Line {
    id: LineId,
    stream: TcpStream,
    key: MessageKey,
    writing: Mutex<()>,
    /// Whether this end has closed the connection.
    closed: AtomicBool,
}

impl Line {
    /// Takes a connection that has just been opened, by either end.
    pub fn open(stream: TcpStream, key: &MessageKey) -> Arc<Line> {
        // A message goes out when it is written, and is not held back to
        // be sent together with the next. The Go program's library sets
        // every connection so, one it opened and one it took alike.
        let _ = stream.set_nodelay(true);
        Arc::new(Line {
            id: NEXT_LINE.fetch_add(1, Ordering::Relaxed),
            stream,
            key: key.clone(),
            writing: Mutex::new(()),
            closed: AtomicBool::new(false),
        })
    }

    pub fn id(&self) -> LineId {
        self.id
    }

    /// The connection itself, for the one place that reads it.
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// Sends one message, whole, and says whether it went. Two senders never
    /// mix their messages. If the write fails the connection is closed, as
    /// `wire::send_frame` says; a message too large to send is not sent and
    /// the connection is left as it was.
    pub fn send(&self, payload: &str) -> bool {
        let _one_at_a_time = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        send_frame(&self.stream, &self.key, payload.as_bytes())
    }

    /// The same, with less time allowed than a message is given as a
    /// rule: for a word to a connection that whoever sends it does not
    /// serve, and must not be kept waiting by.
    pub fn send_within(&self, payload: &str, limit: Duration) -> bool {
        let _one_at_a_time = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        send_frame_within(&self.stream, &self.key, payload.as_bytes(), limit)
    }

    /// Closes the connection. Whoever is reading it finds it ended.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Reads the connection until one moment. If this end closes the
    /// connection meanwhile, the read ends as if the stream had.
    pub fn read_until(&self, until: Instant) -> ReadUntil<'_> {
        ReadUntil::new(&self.stream, until).unless_closed(&self.closed)
    }

    /// The same, the moment being so long from now.
    pub fn read_within(&self, limit: Duration) -> ReadUntil<'_> {
        self.read_until(Instant::now() + limit)
    }
}

impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Line({})", self.id)
    }
}
