//! Room for large messages, and an allowance of messages for each address.
//!
//! A message is read whole before anything is done with it, and may be 2 MB.
//! Hundreds of connections may be open at once. Six hundred connections each
//! sending a 2 MB message together came to more than a gigabyte, on seeds
//! that run with a memory cap of 800 MB, and the signature on a message does
//! not keep strangers out while the network's key is the one written in the
//! program.
//!
//! So the large messages held at one time share a fixed amount of room. A
//! message of 16 KiB or less is not counted: nearly every message is that
//! small, and all the connections there can be, each holding one, come to a
//! few megabytes. A larger one takes room as its bytes arrive, so that room
//! is held only by what has really been sent. If the room runs out, the
//! message is taken off the connection without being kept, the connection
//! stays open, and the block it carried reaches the node another way.
//!
//! The seeds have room of their own. In the room for everyone else, one
//! address holds at most one largest message's worth, whatever the number of
//! connections it has, and half the room is kept for addresses with a good
//! record: those that delivered a block this node placed on its chain in the
//! last day. Whoever fills the other half with messages that lead nowhere
//! does not stop a large block arriving from a node that has delivered
//! blocks before.
//!
//! This is a port of the part of `gossip_mesh.go` headed "Room for large
//! messages", of its allowance of messages (`TokenBucket`), and of the name
//! the limits keep for an address (`minerAddressKey` in `stratum.go`).

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::wire::MAX_PAYLOAD_FRAME_SIZE;

/// The most of the strangers' room one address may hold. It is the largest
/// message there can be, and must never be less: a message larger than its
/// sender's share could not be read.
pub const STRANGER_SHARE_BYTES: i64 = MAX_PAYLOAD_FRAME_SIZE as i64;
/// The most of the strangers' room that addresses without a good record may
/// hold between them. The rest is for those with one.
pub const NEWCOMERS_ROOM_BYTES: i64 = 8 << 20;
/// The room for the large messages of everyone but the seeds.
pub const STRANGERS_ROOM_BYTES: i64 = 16 << 20;
/// The room for the large messages of the seeds.
pub const SEEDS_ROOM_BYTES: i64 = 16 << 20;

/// Where a connection counts the large message it is reading: a room as a
/// whole, or one address's share of a room.
pub trait RoomTaker {
    /// Sets aside room for so many more bytes, or says there is none.
    fn take(&mut self, bytes: i64) -> bool;
    /// Gives back room that `take` set aside.
    fn give(&mut self, bytes: i64);
}

#[derive(Debug, Default)]
struct Counts {
    held: i64,
    newcomers_held: i64,
    by_address: HashMap<String, i64>,
}

/// A fixed amount of room that the large messages held at one time share.
#[derive(Debug)]
pub struct FrameRoom {
    /// The most the room holds, in bytes.
    most: i64,
    /// For a room that is shared out among addresses: the most one address
    /// may hold, and the most that addresses without a good record may hold
    /// between them. Nought means no such limit.
    share: i64,
    newcomers_most: i64,
    counts: Mutex<Counts>,
}

impl FrameRoom {
    /// A room of so many bytes, not shared out.
    pub fn new(most: i64) -> Self {
        FrameRoom::shared_out(most, 0, 0)
    }

    /// A room of so many bytes of which one address may hold `share` and
    /// addresses without a good record `newcomers_most` between them.
    pub fn shared_out(most: i64, share: i64, newcomers_most: i64) -> Self {
        FrameRoom {
            most,
            share,
            newcomers_most,
            counts: Mutex::default(),
        }
    }

    /// The room for everyone but the seeds, as a node has it.
    pub fn for_strangers() -> Self {
        FrameRoom::shared_out(
            STRANGERS_ROOM_BYTES,
            STRANGER_SHARE_BYTES,
            NEWCOMERS_ROOM_BYTES,
        )
    }

    /// The room for the seeds, as a node has it.
    pub fn for_seeds() -> Self {
        FrameRoom::new(SEEDS_ROOM_BYTES)
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        // A count is a few numbers, changed whole under the lock. One left
        // by a thread that stopped is still a count.
        self.counts
            .lock()
            .unwrap_or_else(|stopped| stopped.into_inner())
    }

    /// How much of the room is held.
    pub fn held(&self) -> i64 {
        self.counts().held
    }

    /// How much is held by addresses without a good record.
    pub fn newcomers_held(&self) -> i64 {
        self.counts().newcomers_held
    }

    /// How much each address holds, for those that hold anything.
    pub fn by_address(&self) -> BTreeMap<String, i64> {
        self.counts()
            .by_address
            .iter()
            .map(|(key, held)| (key.clone(), *held))
            .collect()
    }

    /// Sets aside room for a message of so many bytes, or says there is
    /// none.
    ///
    /// Go: the counts are 64-bit numbers that wrap round, so a count taken
    /// past the largest of them comes out far below nought, and room is
    /// then given as if the room were empty. That is mended here, and in
    /// everything below that counts room: a count stops at the largest and
    /// the smallest number and never wraps (number 34 in `PARITY.md`).
    /// Nothing a node reads comes near either: it takes room 32 KiB at a
    /// time.
    pub fn take(&self, bytes: i64) -> bool {
        let mut counts = self.counts();
        if bytes < 0 || counts.held.saturating_add(bytes) > self.most {
            return false;
        }
        counts.held = counts.held.saturating_add(bytes);
        true
    }

    /// Gives back room that `take` set aside.
    pub fn give(&self, bytes: i64) {
        if bytes <= 0 {
            return;
        }
        let mut counts = self.counts();
        counts.held = counts.held.saturating_sub(bytes).max(0);
    }

    /// `take` for an address that has a share of the room. `newcomer` says
    /// the address has no good record.
    pub fn take_for(&self, key: &str, newcomer: bool, bytes: i64) -> bool {
        let mut counts = self.counts();
        if bytes < 0 || counts.held.saturating_add(bytes) > self.most {
            return false;
        }
        let of_this_address = counts.by_address.get(key).copied().unwrap_or(0);
        if self.share > 0 && of_this_address.saturating_add(bytes) > self.share {
            return false;
        }
        if newcomer
            && self.newcomers_most > 0
            && counts.newcomers_held.saturating_add(bytes) > self.newcomers_most
        {
            return false;
        }
        counts.held = counts.held.saturating_add(bytes);
        // Go: an address that takes nothing is written into the table all
        // the same, with nought beside it, and stays there until it next
        // gives something back. That is mended here: nothing is written
        // down for nothing, so the table holds only addresses that hold
        // room (number 33 in `PARITY.md`). `give_for` takes an address out
        // when what it holds falls to nought.
        if bytes > 0 {
            let of_this_address = counts.by_address.entry(key.to_string()).or_insert(0);
            *of_this_address = of_this_address.saturating_add(bytes);
        }
        if newcomer {
            counts.newcomers_held = counts.newcomers_held.saturating_add(bytes);
        }
        true
    }

    /// Gives back room that `take_for` set aside for the same address,
    /// counted the same way.
    pub fn give_for(&self, key: &str, newcomer: bool, bytes: i64) {
        if bytes <= 0 {
            return;
        }
        let mut counts = self.counts();
        counts.held = counts.held.saturating_sub(bytes).max(0);
        let left = counts
            .by_address
            .get(key)
            .copied()
            .unwrap_or(0)
            .saturating_sub(bytes);
        if left > 0 {
            counts.by_address.insert(key.to_string(), left);
        } else {
            counts.by_address.remove(key);
        }
        if newcomer {
            counts.newcomers_held = counts.newcomers_held.saturating_sub(bytes).max(0);
        }
    }
}

impl RoomTaker for std::sync::Arc<FrameRoom> {
    fn take(&mut self, bytes: i64) -> bool {
        FrameRoom::take(self, bytes)
    }

    fn give(&mut self, bytes: i64) {
        FrameRoom::give(self, bytes);
    }
}

impl RoomTaker for &FrameRoom {
    fn take(&mut self, bytes: i64) -> bool {
        FrameRoom::take(self, bytes)
    }

    fn give(&mut self, bytes: i64) {
        FrameRoom::give(self, bytes);
    }
}

/// One connection's use of a room that is shared out among addresses. What
/// it takes is counted against its address, together with whatever the
/// address's other connections hold.
///
/// Whether the address has a good record is looked up when a message begins,
/// and the whole message is counted that way, so that what is given back is
/// taken off the same count it was put on.
pub struct RoomShare {
    room: Arc<FrameRoom>,
    key: String,
    held: i64,
    newcomer: bool,
    /// Whether an address has a good record: it delivered a block this node
    /// placed on its chain in the last day.
    has_good_record: Box<dyn Fn(&str) -> bool + Send>,
    /// Whether this node is waiting for an answer on this connection, where
    /// the connection is one it may be waiting on.
    answer_awaited: Option<Box<dyn Fn() -> bool + Send>>,
}

impl RoomShare {
    /// The share of the address kept under `key`. `has_good_record` is
    /// asked about that key each time a message begins.
    pub fn new(
        room: Arc<FrameRoom>,
        key: impl Into<String>,
        has_good_record: impl Fn(&str) -> bool + Send + 'static,
    ) -> Self {
        RoomShare {
            room,
            key: key.into(),
            held: 0,
            newcomer: false,
            has_good_record: Box::new(has_good_record),
            answer_awaited: None,
        }
    }

    /// The same share, on a connection this node may be waiting on for an
    /// answer. `answer_awaited` says whether it is waiting now.
    pub fn on_a_connection_that_may_answer(
        mut self,
        answer_awaited: impl Fn() -> bool + Send + 'static,
    ) -> Self {
        self.answer_awaited = Some(Box::new(answer_awaited));
        self
    }

    /// How much this connection holds.
    pub fn held(&self) -> i64 {
        self.held
    }
}

impl RoomTaker for RoomShare {
    fn take(&mut self, bytes: i64) -> bool {
        if self.held == 0 {
            self.newcomer = !(self.has_good_record)(&self.key);
            // An answer this node asked for is not held to the newcomers'
            // half. It is the one large message of that address this node
            // wants, and at most one question waits at a time. A few
            // addresses could fill the newcomers' half, and a seed that had
            // just been restarted then let go of every answer from the
            // miner it was asking for its chain.
            if self.newcomer
                && self
                    .answer_awaited
                    .as_ref()
                    .is_some_and(|awaited| awaited())
            {
                self.newcomer = false;
            }
        }
        if !self.room.take_for(&self.key, self.newcomer, bytes) {
            return false;
        }
        self.held = self.held.saturating_add(bytes);
        true
    }

    fn give(&mut self, bytes: i64) {
        let bytes = bytes.min(self.held);
        if bytes <= 0 {
            return;
        }
        self.room.give_for(&self.key, self.newcomer, bytes);
        self.held -= bytes;
    }
}

/// The name the limits keep for an address. An IPv4 address is itself,
/// however it is written. An IPv6 address is its first 64 bits: whoever has
/// one such address has all the others that share those bits, and would
/// otherwise be a newcomer at every connection. A link-local IPv6 address
/// (`fe80::/10`) is itself: every machine on one local network shares the
/// first 64 bits of such an address, and each has one of its own. Anything
/// that is not an address is kept as it is written.
///
/// Go: `minerAddressKey` works the name out only for an address Go's own
/// reader accepts, and that reader takes no zone. So an IPv6 address with a
/// zone after it (`fe80::1%eth0`), as a neighbour on the same local network
/// comes with, is kept as it is written, zone and all, and one written
/// without its zone (`fe80::1`) is counted under `fe80::/64` with every
/// other machine of every local network. That is mended here (number 32 in
/// `PARITY.md`): the zone is taken off first, and a link-local address is
/// then counted under its whole address, so that the mining rigs of one
/// local network each have their own places, as they do in the Go program,
/// where they come with a zone. Any other IPv6 address is counted under
/// its first 64 bits, zone or no zone. An address with a nought in front
/// of a number is no address, and is kept as it is written still.
pub fn address_key(host: &str) -> String {
    let without_zone = match host.split_once('%') {
        Some((number, zone)) if !zone.is_empty() && number.parse::<Ipv6Addr>().is_ok() => number,
        _ => host,
    };
    match without_zone.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.to_string(),
        Ok(IpAddr::V6(ip)) => match ip.to_ipv4_mapped() {
            Some(ip) => ip.to_string(),
            // fe80::/10 is link-local.
            None if ip.segments()[0] & 0xffc0 == 0xfe80 => ip.to_string(),
            None => {
                let mut segments = ip.segments();
                segments[4..].fill(0);
                format!("{}/64", Ipv6Addr::from(segments))
            }
        },
        Err(_) => host.to_string(),
    }
}

/// An allowance of messages for one address: so many at once, refilled at a
/// steady rate. A message beyond the allowance is dropped.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    tokens: f64,
    max_tokens: f64,
    /// Tokens a second.
    refill_rate: f64,
    last_refill: Instant,
}

impl TokenBucket {
    /// A full allowance of `max_tokens`, refilled at `refill_rate` a second.
    pub fn new(max_tokens: f64, refill_rate: f64, now: Instant) -> Self {
        TokenBucket {
            tokens: max_tokens,
            max_tokens,
            refill_rate,
            last_refill: now,
        }
    }

    /// Whether one more message is within the allowance, at the moment
    /// `now`. If it is, it is taken off the allowance.
    pub fn allow(&mut self, now: Instant) -> bool {
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        self.last_refill = now;
        self.tokens = (self.tokens + elapsed * self.refill_rate).min(self.max_tokens);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            return true;
        }
        false
    }
}

/// How many allowances are kept at once. Each address that sends anything
/// has one or two. Without a limit, whoever could come from very many
/// addresses could make the table as large as they liked.
pub const LIMITERS_KEPT: usize = 16384;

/// How long an allowance may go unused before it is let go of when the
/// tables are gone through.
pub const LIMITER_FORGOTTEN_AFTER: Duration = Duration::from_secs(30 * 60);

/// The allowances of every address a node hears from.
#[derive(Debug)]
pub struct RateLimiters {
    max_tokens: f64,
    refill_rate: f64,
    kept_at_most: usize,
    by_address: HashMap<String, TokenBucket>,
    /// When a full table was last gone through.
    swept_at: Option<Instant>,
    /// The one allowance for every address that came when the table was
    /// full, so that none of them is without a limit.
    shared: TokenBucket,
}

impl RateLimiters {
    /// A table of allowances of `max_tokens` each, refilled at
    /// `refill_rate` a second.
    pub fn new(max_tokens: f64, refill_rate: f64, now: Instant) -> Self {
        RateLimiters::keeping_at_most(LIMITERS_KEPT, max_tokens, refill_rate, now)
    }

    /// The allowances for messages between nodes, as a node has them: fifty
    /// at once, twenty more a second.
    pub fn for_messages(now: Instant) -> Self {
        RateLimiters::new(50.0, 20.0, now)
    }

    /// The same table with room for fewer addresses, for a test.
    pub fn keeping_at_most(
        kept_at_most: usize,
        max_tokens: f64,
        refill_rate: f64,
        now: Instant,
    ) -> Self {
        RateLimiters {
            max_tokens,
            refill_rate,
            kept_at_most,
            by_address: HashMap::new(),
            swept_at: None,
            shared: TokenBucket::new(max_tokens, refill_rate, now),
        }
    }

    /// How many addresses have an allowance of their own.
    pub fn kept(&self) -> usize {
        self.by_address.len()
    }

    /// Whether one more allowance may be kept. When the table is full it
    /// first lets go of those not used for a minute, at most once a second.
    fn room_for_one_more(&mut self, now: Instant) -> bool {
        if self.by_address.len() < self.kept_at_most {
            return true;
        }
        let swept_lately = self
            .swept_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1));
        if !swept_lately {
            self.swept_at = Some(now);
            self.by_address.retain(|_, kept| {
                now.saturating_duration_since(kept.last_refill) <= Duration::from_secs(60)
            });
        }
        self.by_address.len() < self.kept_at_most
    }

    /// Lets go of the allowances not used for half an hour. A node does this
    /// every ten minutes, with the other tables it keeps about addresses.
    pub fn forget_idle(&mut self, now: Instant) {
        self.by_address.retain(|_, kept| {
            now.saturating_duration_since(kept.last_refill) <= LIMITER_FORGOTTEN_AFTER
        });
    }

    /// Whether one more message from this address is within its allowance,
    /// at the moment `now`.
    pub fn allow(&mut self, address: &str, now: Instant) -> bool {
        if !self.by_address.contains_key(address) {
            if !self.room_for_one_more(now) {
                return self.shared.allow(now);
            }
            self.by_address.insert(
                address.to_string(),
                TokenBucket::new(self.max_tokens, self.refill_rate, now),
            );
        }
        self.by_address
            .get_mut(address)
            .is_some_and(|allowance| allowance.allow(now))
    }
}
