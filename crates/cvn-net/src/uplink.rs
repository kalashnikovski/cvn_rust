//! The connections a node opens and keeps.
//!
//! A node behind a home router can open connections out, but nobody can
//! connect in to it unless ports are forwarded. So every node keeps one
//! long-lived connection open to each seed and public node it knows of,
//! and asks the far end to push new blocks and transfers back down it.
//! Because the node opened the connection itself, its router lets the
//! answers through.
//!
//! The same connection is used the other way too: a node sends its own
//! blocks and transfers up it, and answers the far end's questions about
//! its chain down it, and down no other.
//!
//! This is the Go program's `relay_uplink.go`. None of it is a rule of the
//! chain. The table of who is called and when is handed the moment; the
//! connections wait in real time.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::difficulty::is_heartbeat_height;
use cvn_core::wire::{decode_block_from_peer, decode_transfer_from_peer};

use crate::chain::Node;
use crate::hosts::{listed_peer_address, split_host_port};
use crate::known::read_peer_list;
use crate::mesh::{MAX_PEER_MAP_CAPACITY, Mesh, Said, locked, wire_block_passes_the_first_look};
use crate::private::list_asks_not_to_be_listed;
use crate::relay::{parent_to_ask_for, tip_announcement};
use crate::room::{RoomShare, RoomTaker, address_key};
use crate::talk::{
    Announcement, BLOCK_ANNOUNCE, BLOCK_BROADCAST, BLOCK_REQUEST, CHAIN_ASK, FEATURE_ANNOUNCE,
    FEATURES_SAID, PEER_LIST, PLACE_HELD, PLACE_NONE, RELAY_ACK, RELAY_FEATURES, RELAY_PLACE,
    RELAY_SUBSCRIBE, TX_BROADCAST, body_of, holds, trimmed,
};
use crate::wire::{FrameError, read_frame_within};

/// How many connections a node keeps open to other nodes.
pub const MAX_UPLINKS: usize = 8;
/// How often a hello goes up each of them.
pub const UPLINK_PING_EVERY: Duration = Duration::from_secs(15);
/// How long a whole message may take to come down one.
pub const UPLINK_READ_TIMEOUT: Duration = Duration::from_secs(45);
/// How long a node that could not be called is left alone.
pub const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(120);
/// The same wait for a seed, or a node this node's owner named. Such a
/// node is known to accept connections, so one that could not be reached is
/// down for the moment, or this node's own line is.
pub const RETRY_A_SEED: Duration = Duration::from_secs(20);
/// How long a node another node named is kept as one to call.
pub const CANDIDATE_KEPT_FOR: Duration = Duration::from_secs(600);
/// How often a node looks whether it should open more connections.
pub const UPLINKS_LOOKED_AT_EVERY: Duration = Duration::from_secs(10);
/// How long opening one may take.
pub const CALL_TO_OPEN_WITHIN: Duration = Duration::from_secs(3);
/// How long a connection must have lasted for its far end to be called
/// again at once when it ends. A node that is there stays connected for
/// hours; one whose connection is over sooner is left alone for a while.
pub const UPLINK_PROVED_AFTER: Duration = Duration::from_secs(120);
/// The longest an address is left alone after connections that were over
/// early, one after another.
pub const RETRY_AT_MOST: Duration = Duration::from_secs(3600);
/// How long an address that turned out to be this node itself is not
/// called. After that it is tried once more, and noted again if it still
/// is. (The Go program never forgets one.)
pub const SELF_REMEMBERED_FOR: Duration = Duration::from_secs(3600);
/// How long a node that sent a block with false work is not called again:
/// as long as it is shut out.
pub const BAD_WORK_KEEPS_AWAY: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Tables {
    /// An address -> whether its far end has said it will push blocks.
    open: HashMap<String, bool>,
    /// An address -> the moment before which it is not called again.
    retry_not_until: HashMap<String, Instant>,
    /// Addresses that turned out to be this node itself, each with when.
    selves: HashMap<String, Instant>,
    /// An address -> how many of its connections in a row were over within
    /// two minutes, and when the last of them ended.
    early_ends: HashMap<String, (u32, Instant)>,
    /// Public nodes learned of from other nodes' lists, each with when.
    candidates: HashMap<String, Instant>,
    /// Addresses a connection is open to whose far end said that it has
    /// no place left to push blocks to this node.
    without_place: std::collections::HashSet<String>,
    /// A call failed or was hung up on, and no far end has said since
    /// that it will push blocks.
    lost_a_call: bool,
}

impl Tables {
    /// A call to an address has failed or ended. One that turned out to
    /// be to this node itself is no loss.
    fn note_call_lost(&mut self, address: &str) {
        if !self.selves.contains_key(address) {
            self.lost_a_call = true;
        }
    }
}

/// Which nodes this node keeps a connection open to, and which it leaves
/// alone for a while.
#[derive(Default)]
pub struct Uplinks {
    tables: Mutex<Tables>,
    /// Whether the owner has been told that a live feed of blocks is open.
    feed_announced: AtomicBool,
}

impl Uplinks {
    pub fn new() -> Self {
        Uplinks::default()
    }

    fn tables(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How long a node that could not be called is left alone.
    pub fn retry_wait(trusted: bool) -> Duration {
        if trusted {
            RETRY_A_SEED
        } else {
            RETRY_AFTER_FAILURE
        }
    }

    /// How many nodes are pushing blocks to this one.
    pub fn live_count(&self) -> usize {
        self.tables().open.values().filter(|live| **live).count()
    }

    /// How many nodes this one is connected to that said they have no
    /// place left to push blocks to it.
    pub fn without_place_count(&self) -> usize {
        self.tables().without_place.len()
    }

    /// Whether a call this node made failed, or was hung up on, and no
    /// node has said since that it will push blocks to this one. A call
    /// that turned out to be to this node itself is not counted.
    ///
    /// Found by the third round of outside review, part R11, C-01: a node
    /// that every seed hung up on, all their places being taken, was told
    /// nothing and so looked for newer blocks once a minute, with a block
    /// every 45 seconds. A seed that is full hangs up with nothing said
    /// (one that said something would be hung up on a moment later, and
    /// what it said forgotten with the connection). So the node goes by
    /// what it can see for itself (`lag_watch_is_due` in the node's `run.rs`).
    pub fn has_lost_a_call(&self) -> bool {
        self.tables().lost_a_call
    }

    /// Whether the far end of the connection to an address said so.
    pub fn is_without_place(&self, address: &str) -> bool {
        self.tables().without_place.contains(address)
    }

    /// The far end of an open connection has said that it has no place
    /// left to push blocks to this node: the connection is not one that
    /// brings blocks. It says whether that is news.
    pub fn note_without_place(&self, address: &str) -> bool {
        let mut tables = self.tables();
        match tables.open.get_mut(address) {
            Some(live) => *live = false,
            None => return false,
        }
        tables.without_place.insert(address.to_string())
    }

    /// The far end has a place for this node after all. It says whether
    /// that is news: whether it had said it had none.
    pub fn note_place_held(&self, address: &str) -> bool {
        let mut tables = self.tables();
        if !tables.without_place.remove(address) {
            return false;
        }
        if let Some(live) = tables.open.get_mut(address) {
            *live = true;
        }
        true
    }

    /// The addresses a connection is open to, or being opened to.
    pub fn open(&self) -> Vec<String> {
        let mut open: Vec<String> = self.tables().open.keys().cloned().collect();
        open.sort();
        open
    }

    /// The nodes learned of from other nodes' lists.
    pub fn candidates(&self) -> Vec<String> {
        let mut candidates: Vec<String> = self.tables().candidates.keys().cloned().collect();
        candidates.sort();
        candidates
    }

    /// The moment before which an address is not called again, if one is
    /// noted.
    pub fn retry_not_until(&self, address: &str) -> Option<Instant> {
        self.tables().retry_not_until.get(address).copied()
    }

    /// Whether an address turned out to be this node itself.
    pub fn is_self(&self, address: &str) -> bool {
        self.tables().selves.contains_key(address)
    }

    /// One look at whom to open a connection to. `wanted` is the seeds, the
    /// nodes remembered and the nodes heard from, in that order; the nodes
    /// learned of from lists in the last ten minutes are added after them.
    /// Each address this gives is noted as open, and the caller opens it.
    ///
    /// Passed over: this node itself, an address already open, one this
    /// node may not call (which is not noted as having failed, so that it
    /// is called at once should the seeds go quiet), one still left alone
    /// after a failure, and one that is shut out. At most
    /// [`MAX_UPLINKS`] are open at once.
    ///
    /// (The Go program takes the nodes learned of from lists in whatever
    /// order its table gives them; here they come in the order of their
    /// names.)
    pub fn to_open(
        &self,
        wanted: &[String],
        may_call: impl Fn(&str) -> bool,
        is_refused: impl Fn(&str) -> bool,
        now: Instant,
    ) -> Vec<String> {
        let mut tables = self.tables();
        tables
            .candidates
            .retain(|_, learned| now.saturating_duration_since(*learned) <= CANDIDATE_KEPT_FOR);
        // What has run out is forgotten: a moment that has passed keeps
        // nobody from being called, and an address that turned out to be
        // this node is tried again once in a while. (The Go program keeps
        // both for as long as it runs, and they only ever grow: see
        // `PORTING.md`, "Changed on purpose".)
        tables.retry_not_until.retain(|_, until| now < *until);
        tables
            .selves
            .retain(|_, noted| now.saturating_duration_since(*noted) <= SELF_REMEMBERED_FOR);
        tables
            .early_ends
            .retain(|_, (_, last)| now.saturating_duration_since(*last) <= 2 * RETRY_AT_MOST);
        let mut learned: Vec<String> = tables.candidates.keys().cloned().collect();
        learned.sort();

        let mut opened = Vec::new();
        for address in wanted.iter().chain(learned.iter()) {
            let Ok(address) = std::str::from_utf8(trimmed(address.as_bytes())) else {
                continue;
            };
            if address.is_empty()
                || tables.selves.contains_key(address)
                || tables.open.contains_key(address)
            {
                continue;
            }
            if !may_call(address) {
                continue;
            }
            if tables
                .retry_not_until
                .get(address)
                .is_some_and(|until| now < *until)
            {
                continue;
            }
            if split_host_port(address).is_some_and(|(host, _)| is_refused(host)) {
                continue;
            }
            if tables.open.len() >= MAX_UPLINKS {
                break;
            }
            tables.open.insert(address.to_string(), false);
            opened.push(address.to_string());
        }
        opened
    }

    /// A connection has ended, or could not be opened. One whose far end
    /// never showed that it is a node of this network is left alone for
    /// `wait`.
    pub fn ended(&self, address: &str, ever_connected: bool, wait: Duration, now: Instant) {
        let mut tables = self.tables();
        tables.open.remove(address);
        tables.without_place.remove(address);
        tables.note_call_lost(address);
        if ever_connected {
            // A connection that lasted: what went before is forgotten.
            tables.early_ends.remove(address);
        } else {
            tables
                .retry_not_until
                .insert(address.to_string(), now + wait);
        }
    }

    /// A connection whose far end showed itself a node of this network was
    /// over within [`UPLINK_PROVED_AFTER`]. The address is left alone for
    /// `wait`; with `doubles`, for twice as long each time this happens
    /// again with no lasting connection between, up to [`RETRY_AT_MOST`].
    /// A moment further off that is noted already is kept: a node kept
    /// away for false work is kept away as long as it was.
    pub fn ended_early(&self, address: &str, wait: Duration, doubles: bool, now: Instant) {
        let mut tables = self.tables();
        tables.open.remove(address);
        tables.without_place.remove(address);
        tables.note_call_lost(address);
        let ends = tables
            .early_ends
            .entry(address.to_string())
            .or_insert((0, now));
        ends.0 = ends.0.saturating_add(1);
        ends.1 = now;
        let wait = if doubles {
            wait.saturating_mul(1 << (ends.0 - 1).min(16))
                .min(RETRY_AT_MOST)
        } else {
            wait
        };
        let until = now + wait;
        let further_off = tables
            .retry_not_until
            .get(address)
            .is_some_and(|noted| *noted > until);
        if !further_off {
            tables.retry_not_until.insert(address.to_string(), until);
        }
    }

    /// The address called was this node's own.
    pub fn note_self(&self, address: &str) {
        self.note_self_at(address, Instant::now());
    }

    /// The same, at a moment the caller gives. At most
    /// [`MAX_PEER_MAP_CAPACITY`] are kept: when the table is full, the one
    /// noted longest ago makes way.
    pub fn note_self_at(&self, address: &str, now: Instant) {
        let mut tables = self.tables();
        if !tables.selves.contains_key(address) && tables.selves.len() >= MAX_PEER_MAP_CAPACITY {
            let oldest = tables
                .selves
                .iter()
                .min_by_key(|(address, noted)| (**noted, (*address).clone()))
                .map(|(address, _)| address.clone());
            if let Some(oldest) = oldest {
                tables.selves.remove(&oldest);
            }
        }
        tables.selves.insert(address.to_string(), now);
    }

    /// How many addresses are noted as this node's own, and how many
    /// moments before which an address is not called again. For tests.
    pub fn kept(&self) -> (usize, usize) {
        let tables = self.tables();
        (tables.selves.len(), tables.retry_not_until.len())
    }

    /// The far end of an open connection has said it will push blocks.
    pub fn note_live(&self, address: &str) {
        let mut tables = self.tables();
        if let Some(live) = tables.open.get_mut(address) {
            *live = true;
            tables.lost_a_call = false;
        }
    }

    /// Whether this is the first live feed the owner is told of.
    pub fn is_the_first_feed(&self) -> bool {
        !self.feed_announced.swap(true, Ordering::SeqCst)
    }

    /// An address is not to be called again before a moment.
    pub fn keep_away(&self, address: &str, until: Instant) {
        self.tables()
            .retry_not_until
            .insert(address.to_string(), until);
    }

    /// Notes the nodes another node named as ones to call. Only an address
    /// at the network's own port, written one way, and not this machine's
    /// own. When 200 are noted no more are, but one that is noted already
    /// and is named again has its moment made fresh.
    /// `lives_at_loopback` is as `listed_peer_address` takes it.
    ///
    /// Go: `runRelayUplink` passes over every entry once 200 are noted
    /// (`len(relayCandidates) >= MaxPeerMapCapacity`), one that is noted
    /// already too, so such a node stops being one to call ten minutes
    /// after it was first named, however often it is named. That is
    /// mended here: number 56 in `PARITY.md`.
    pub fn note_candidates(
        &self,
        listed: &[String],
        gossip_port: u16,
        lives_at_loopback: bool,
        is_seed_host: impl Fn(&str) -> bool,
        now: Instant,
    ) {
        let mut tables = self.tables();
        for entry in listed {
            let (peer, well_formed) =
                listed_peer_address(entry, gossip_port, lives_at_loopback, &is_seed_host);
            if !well_formed || peer.starts_with("127.0.0.1") {
                continue;
            }
            if tables.candidates.len() >= MAX_PEER_MAP_CAPACITY
                && !tables.candidates.contains_key(&peer)
            {
                continue;
            }
            tables.candidates.insert(peer, now);
        }
    }
}

impl<N: Node> Mesh<N> {
    /// One look at whom to open a connection to, and the opening of each.
    /// `seeds_and_known` is the seeds and the nodes remembered from earlier
    /// runs. It gives the addresses a connection was begun to.
    pub fn open_uplinks(self: &Arc<Self>, seeds_and_known: &[String]) -> Vec<String> {
        let mut wanted = seeds_and_known.to_vec();
        wanted.extend(self.heard_from());
        let opened = self.uplinks.to_open(
            &wanted,
            |address| self.node.may_call(address),
            |host| self.is_refused(host),
            Instant::now(),
        );
        for address in &opened {
            let (mesh, address) = (self.clone(), address.clone());
            std::thread::spawn(move || {
                let name = mesh.instance_id.clone();
                mesh.run_uplink(&address, &name);
            });
        }
        opened
    }

    /// Keeps connections open to other nodes for as long as the node runs.
    pub fn keep_uplinks(self: &Arc<Self>, seeds_and_known: impl Fn() -> Vec<String>) {
        loop {
            self.open_uplinks(&seeds_and_known());
            std::thread::sleep(UPLINKS_LOOKED_AT_EVERY);
        }
    }

    /// Holds one connection to another node open until it breaks.
    /// `announced_id` is the name sent to the far end: this node's own,
    /// outside tests. The address is noted as open by whoever calls this
    /// ([`Uplinks::to_open`]), and is noted as ended here.
    pub fn run_uplink(self: &Arc<Self>, address: &str, announced_id: &str) {
        let began = Instant::now();
        // A connection whose serving came to a sudden end, by a fault in
        // this program, is noted as ended like any other: its address
        // would otherwise count as open for as long as the node runs, and
        // never be called again.
        let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.serve_uplink(address, announced_id)
        }));
        // A fault while the connection is read comes back with what the
        // connection had learned by then, so that the address is treated
        // as it would have been had the connection ended some other way
        // at that moment. (In the program itself a fault ends the program,
        // as it ends the Go program: `cvn_miner`, `main.rs`.)
        let (was_live, ever_connected, fault) = match served {
            Ok(learned) => learned,
            Err(fault) => (false, false, Some(fault)),
        };
        // Worked out before the table is touched: it may read the list of
        // nodes this node's owner named.
        let trusted = self.node.is_trusted_address(address);
        let wait = Uplinks::retry_wait(trusted);
        let now = Instant::now();
        if ever_connected && now.saturating_duration_since(began) < UPLINK_PROVED_AFTER {
            // The far end showed that it is a node of this network, and
            // the connection was over within two minutes, however it
            // ended. It is left alone like a node that could not be
            // called, and a stranger for twice as long each time this
            // happens again. (The Go program calls it again within ten
            // seconds. The key messages are signed with is in the program,
            // so anyone could hold one of a node's eight connections most
            // of the time for the price of one message every minute: see
            // `PORTING.md`, "Changed on purpose".)
            self.uplinks.ended_early(address, wait, !trusted, now);
        } else {
            self.uplinks.ended(address, ever_connected, wait, now);
        }
        if was_live {
            self.say(Said::FeedClosed {
                address: address.to_string(),
            });
        }
        if let Some(fault) = fault {
            std::panic::resume_unwind(fault);
        }
    }

    /// Counts a malformed message against the far end of a connection this
    /// node opened, as [`Mesh::flag_malformed`] counts one against whoever
    /// opened a connection to this node. A seed, and a node the owner
    /// named, are never refused for it: the table of addresses sees to
    /// that. Nothing is counted when the address called had no host to
    /// count against.
    fn flag_malformed_far_end(&self, far_host: &str) {
        if !far_host.is_empty() {
            self.flag_malformed(far_host);
        }
    }

    /// The connection itself. It says whether the far end ever said it
    /// would push blocks, and whether it ever showed that it is a node of
    /// this network. If the reading of it ended by a fault in this
    /// program, the fault is the third answer, for the caller to pass on
    /// once it has noted the first two.
    fn serve_uplink(
        self: &Arc<Self>,
        address: &str,
        announced_id: &str,
    ) -> (bool, bool, Option<Box<dyn std::any::Any + Send>>) {
        let mut was_live = false;
        // The far end has answered and the owner has not yet been told
        // that a feed is open.
        let mut feed_unsaid = false;
        let mut ever_connected = false;
        let Some(line) = self.dial(address, CALL_TO_OPEN_WITHIN) else {
            return (was_live, ever_connected, None);
        };

        // This connection also carries this node's own blocks and transfers
        // to the far end.
        let far_host = split_host_port(address)
            .map(|(host, _)| host.to_string())
            .unwrap_or_default();
        self.relay.register_uplink(&line, &far_host);

        line.send(&format!("{RELAY_SUBSCRIBE}{announced_id}"));
        // A far end running an older version does not know this line and
        // lets it pass; it is then sent whole blocks, as before.
        line.send(&format!("{RELAY_FEATURES}{FEATURES_SAID}"));
        line.send(&self.node.hello());

        // A hello every fifteen seconds, until the connection is done with.
        let (done, is_done) = channel::<()>();
        {
            let (mesh, line, address) = (self.clone(), line.clone(), address.to_string());
            let asked_as = format!("{RELAY_SUBSCRIBE}{announced_id}");
            std::thread::spawn(move || {
                loop {
                    match is_done.recv_timeout(UPLINK_PING_EVERY) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                    if !mesh.node.may_call(&address) {
                        // A private node opened this connection while the
                        // seeds were quiet. They answer again, so it is
                        // closed.
                        line.close();
                        return;
                    }
                    // A far end that had no place for this node is asked
                    // again: one may have come free.
                    if mesh.uplinks.is_without_place(&address) {
                        line.send(&asked_as);
                    }
                    line.send(&mesh.node.hello());
                }
            });
        }

        // What arrives on a connection this node opened is held to the same
        // allowance as what arrives on one opened to it, and to the same
        // room for large messages, counted against the same address.
        let who = address_key(&far_host);
        let mut room: Box<dyn RoomTaker> = if self.is_seed_host(&far_host) {
            Box::new(self.seeds_room.clone())
        } else {
            let records = self.clone();
            Box::new(RoomShare::new(
                self.strangers_room.clone(),
                who.clone(),
                move |address| records.has_good_record(address),
            ))
        };
        let mut held = 0i64;

        // However the connection ends, a fault in this program included,
        // what it held is given back below.
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            loop {
                room.give(held);
                held = 0;
                let mut stream = line.read_within(UPLINK_READ_TIMEOUT);
                let frame = match read_frame_within(&mut stream, Some(room.as_mut())) {
                    Ok(frame) => frame,
                    // A large message that found no room is let go, and the
                    // connection is kept.
                    Err(FrameError::NoRoom) => {
                        self.note_frame_without_room(&far_host);
                        continue;
                    }
                    Err(_) => break,
                };
                held = frame.held;
                if !self.key.verifies(&frame.payload, &frame.signature) {
                    // Go: on a connection the node opened itself, a message
                    // that is not signed ends the connection and costs its
                    // sender nothing. Here it costs the point it costs on a
                    // connection another node opened (number 55 in
                    // `PARITY.md`).
                    self.flag_malformed_far_end(&far_host);
                    break;
                }
                // Only now has the far end shown that it is a node of this
                // network. One that took the call and said nothing is not one
                // that connected.
                ever_connected = true;
                // A node that has been shut out since this connection was
                // opened is heard no further on it.
                if self.is_refused(&far_host) {
                    break;
                }
                let message = trimmed(&frame.payload);
                // Go: on a connection the node opened itself, an empty
                // message uses one of the address's allowance of messages.
                // Here it is passed over before the allowance is looked at,
                // as on a connection another node opened (number 54 in
                // `PARITY.md`).
                if message.is_empty() {
                    continue;
                }
                let allowance = if message.starts_with(TX_BROADCAST.as_bytes()) {
                    format!("transfers|{who}")
                } else {
                    who.clone()
                };
                if !locked(&self.limiters).allow(&allowance, Instant::now()) {
                    continue;
                }
                if feed_unsaid {
                    // The first message after the far end's answer. A far
                    // end with no place for this node says so here, before
                    // anything else (`Mesh::on_message`), and then the
                    // owner is told that and not that a feed is open.
                    // Until 13 December 2026 the line was written at the
                    // answer, a line before the one that took it back.
                    feed_unsaid = false;
                    let no_place = body_of(message, RELAY_PLACE)
                        .is_some_and(|body| trimmed(body) == PLACE_NONE.as_bytes());
                    if !no_place {
                        // The first feed is news; the hundredth is not.
                        self.say(Said::FeedOpen {
                            address: address.to_string(),
                            first: self.uplinks.is_the_first_feed(),
                        });
                    }
                }

                if message.starts_with(RELAY_FEATURES.as_bytes()) {
                    if holds(message, FEATURE_ANNOUNCE)
                        && self.relay.note_connection_announces(line.id())
                    {
                        // The far end is told which block this node has on top.
                        // If it does not hold that block it asks for it, and so
                        // learns that this node is ahead of it or on another
                        // branch.
                        if let Some(told) = tip_announcement(self.node.as_ref()) {
                            line.send(&told);
                        }
                    }
                } else if let Some(body) = body_of(message, CHAIN_ASK) {
                    // A question about this node's chain. It is answered here
                    // and nowhere else: this node opened this connection.
                    self.asks
                        .answer_chain_question(&line, body, self.node.as_ref());
                } else if let Some(body) = body_of(message, BLOCK_ANNOUNCE) {
                    if let Some(announced) =
                        Announcement::read(body).filter(|a| a.height > 0 && a.names_a_block())
                    {
                        self.follow(&line, &who, &announced);
                    }
                } else if let Some(body) = body_of(message, BLOCK_REQUEST) {
                    if let Some(payload) = self.relay.block_to_hand_over(body, self.node.as_ref()) {
                        line.send(&payload);
                    }
                } else if let Some(body) = body_of(message, RELAY_ACK) {
                    let name = trimmed(body);
                    if name == announced_id.as_bytes() {
                        // This node called its own address.
                        self.uplinks.note_self(address);
                        self.node.forget_cached_peer(address);
                        break;
                    }
                    self.relay.note_identity(line.id(), name);
                    self.node.note_answer_from(address);
                    if !was_live {
                        was_live = true;
                        self.uplinks.note_live(address);
                        // The owner is told at the next message, when the
                        // far end has had its chance to say that it has no
                        // place for this node.
                        feed_unsaid = true;
                    }
                } else if let Some(body) = body_of(message, RELAY_PLACE) {
                    // The far end says whether it pushes blocks down this
                    // connection. Until 13 December 2026 a node was never
                    // told, and took a connection it was sent nothing on
                    // for a live feed.
                    let word = trimmed(body);
                    if word == PLACE_NONE.as_bytes() {
                        // The owner is told of a far end that answered
                        // and keeps the connection. One that says this
                        // before any answer is taken to be about to hang
                        // up, as a node of a version of 15 December 2026
                        // did when every place for a connection was
                        // taken; it is called again like any that hung
                        // up, and a line each time would be a line every
                        // 20 seconds for each seed. That the call was lost
                        // is noted when it ends.
                        if self.uplinks.note_without_place(address) && was_live {
                            self.say(Said::NoPlace {
                                address: address.to_string(),
                            });
                        }
                    } else if word == PLACE_HELD.as_bytes() && self.uplinks.note_place_held(address)
                    {
                        self.say(Said::PlaceHeld {
                            address: address.to_string(),
                        });
                    }
                } else if let Some(body) = body_of(message, PEER_LIST) {
                    // The far end answered a hello with a signed list: it is
                    // alive.
                    self.note_heard_from(address, Instant::now());
                    self.node.note_answer_from(address);
                    let listed = read_peer_list(body).ok();
                    match &listed {
                        Some(listed) if list_asks_not_to_be_listed(listed) => {
                            // A private node that happened to be within reach.
                            // It is not remembered for another day and not
                            // passed on to others.
                            self.node.note_peer_answered(address, listed);
                            self.node.forget_cached_peer(address);
                        }
                        _ => {
                            self.node.remember_reachable_peer(address);
                            if let Some(listed) = &listed {
                                // It answered a call: it accepts connections.
                                self.node.note_peer_answered(address, listed);
                            }
                        }
                    }
                    if let Some(listed) = &listed {
                        self.uplinks.note_candidates(
                            listed,
                            self.net.gossip_port,
                            self.lives_at_loopback(),
                            |host| self.is_seed_host(host),
                            Instant::now(),
                        );
                    }
                } else if let Some(body) = body_of(message, BLOCK_BROADCAST) {
                    let Ok(block) = decode_block_from_peer(body, &self.network) else {
                        // Go: a block that cannot be read counts for
                        // nothing against its sender on a connection the
                        // node opened itself. Here it costs the point it
                        // costs on a connection another node opened
                        // (number 55 in `PARITY.md`).
                        self.flag_malformed_far_end(&far_host);
                        continue;
                    };
                    if !wire_block_passes_the_first_look(&self.network, &block) {
                        // Malformed, as judged by a check every node applies
                        // alike: it counts against the sender, as on a
                        // connection another node opened.
                        if is_heartbeat_height(block.height)
                            && let Some((host, _)) = split_host_port(address)
                        {
                            self.flag_malformed(host);
                        }
                        continue;
                    }
                    if self.node.block_carries_bad_work(&block) {
                        // This connection is dropped and not opened again while
                        // the node is shut out.
                        if let Some((host, _)) = split_host_port(address) {
                            self.ban(host, "sent a block with invalid proof of work");
                        }
                        self.uplinks
                            .keep_away(address, Instant::now() + BAD_WORK_KEEPS_AWAY);
                        break;
                    }
                    if let Some(parent) =
                        parent_to_ask_for(block.height, &block.prev_hash, self.node.tip().0)
                    {
                        self.follow(&line, &who, &parent);
                    }
                    let (node, from) = (self.node.clone(), who.clone());
                    std::thread::spawn(move || node.block_arrived(block, &from));
                } else if let Some(body) = body_of(message, TX_BROADCAST) {
                    match decode_transfer_from_peer(body) {
                        Ok(transfer) => self.queue_incoming_transfer(transfer, &who),
                        // Go: nothing is made of a transfer that cannot be
                        // read on a connection the node opened itself. Here
                        // it costs its sender a point, as on a connection
                        // another node opened (number 55 in `PARITY.md`).
                        Err(_) => self.flag_malformed_far_end(&far_host),
                    }
                }
            }
        }));
        if feed_unsaid {
            // The connection ended at the far end's answer, with nothing
            // after it. The owner is told it was open before being told
            // it is closed, as the Go program tells it.
            self.say(Said::FeedOpen {
                address: address.to_string(),
                first: self.uplinks.is_the_first_feed(),
            });
        }

        room.give(held);
        drop(done);
        self.relay.forget_connection(line.id());
        self.asks.forget_connection(line.id());
        line.close();
        (was_live, ever_connected, ended.err())
    }
}
