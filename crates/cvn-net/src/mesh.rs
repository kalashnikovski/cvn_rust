//! The connections of a node: who is let in, what is made of each message
//! that comes, where a block or a transfer is sent on, and how other nodes
//! are found.
//!
//! This is the rest of the Go program's `gossip_mesh.go`, with the transfer
//! queue of `block_relay.go`. Every connection has a thread of its own, as
//! each has a goroutine of its own there. None of it is a rule of the
//! chain, but all of it is what a Go node sees of a Rust node and a Rust
//! node of a Go one, so the order of the checks and the words sent back are
//! the Go program's.
//!
//! What lies beyond networking is asked of the node through [`Node`]: the
//! chain, what becomes of a block or a transfer that arrived, and the rules
//! of a private node. Those are other parts of the program.

use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::block::{block_hash, block_size_bytes, check_block_format};
use cvn_core::chain::Verdict;
use cvn_core::difficulty::{hash_meets_difficulty, is_heartbeat_height};
use cvn_core::json::quoted;
use cvn_core::network::{Network, PowAlgorithm};
use cvn_core::wire::{Block, Transaction, decode_block_from_peer, decode_transfer_from_peer};

use crate::asks::Asks;
use crate::chain::Node;
use crate::hosts::{
    ip_text, is_loopback, join_host_port, listed_peer_address, parse_ip, split_host_port,
};
use crate::in_hand::{BlocksInHand, Placer};
use crate::known::read_peer_list;
use crate::line::{Line, LineId};
use crate::moment::Moment;
use crate::own::OwnHosts;
use crate::params::NetParams;
use crate::places::{Places, Taken};
use crate::relay::{
    ANNOUNCE_BLOCKS_OVER_BYTES, BLOCK_FETCH_PATIENCE, FRESH_CALL_FEATURE_WAIT,
    FRESH_CALLS_PER_MESSAGE, Follow, MISSING_PARENT_WALK, Relay, Subscription, ask_for_block,
    parent_to_ask_for,
};
use crate::room::{FrameRoom, RateLimiters, RoomShare, RoomTaker, address_key};
use crate::standing::Standing;
use crate::talk::{
    Announcement, BLOCK_ANNOUNCE, BLOCK_BROADCAST, BLOCK_REQUEST, CHAIN_ANSWER, FEATURE_ANNOUNCE,
    FEATURE_ASK, FEATURE_PLACE, PEER_LIST, PEER_PING, PING_PRIVATE_MARK, RELAY_ACK, RELAY_FEATURES,
    RELAY_PLACE, RELAY_SUBSCRIBE, TX_BROADCAST, body_of, holds, says_feature, trimmed,
};
use crate::uplink::Uplinks;
use crate::wire::{
    DEFAULT_READ_TIMEOUT, FRAMES_WITHOUT_ROOM_AT_MOST, FrameError, MessageKey, looks_like,
    read_frame_within, read_small_frame,
};

/// How many nodes heard from are kept on the list at once.
pub const MAX_PEER_MAP_CAPACITY: usize = 200;
/// How many connections one address may hold.
pub const MAX_CONNECTIONS_PER_ADDRESS: usize = 2;
/// How long a node stays on the list after it was last heard from.
pub const HEARD_FROM_LASTS: Duration = Duration::from_secs(90);
/// How often the seeds and the nodes remembered are asked which nodes they
/// know of.
pub const DISCOVERY_EVERY: Duration = Duration::from_secs(15);
/// How many nodes of one list are greeted.
pub const PEER_LIST_DIALS_AT_MOST: usize = 16;
/// How many transfers wait to be checked.
pub const INCOMING_TRANSFERS_KEPT: usize = 1024;
/// How many threads check them.
pub const INCOMING_TRANSFER_CHECKERS: usize = 2;
/// How long a call to give a node a block or a transfer may take to open.
pub const CALL_TO_SEND_WITHIN: Duration = Duration::from_secs(3);
/// How long telling a connection that it has made way among those blocks
/// are pushed to may take, before the word is given up.
pub const WORD_TO_ONE_TURNED_AWAY_WITHIN: Duration = Duration::from_millis(100);
/// How long a call to say hello may take to open.
pub const CALL_TO_GREET_WITHIN: Duration = Duration::from_secs(2);
/// How long the list a hello is answered with is waited for.
pub const PEER_LIST_WAIT: Duration = Duration::from_secs(4);

/// What a node tells its owner about what came down a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// Something that is not a CVN message at all.
    NotAMessage {
        ip: String,
        header: [u8; 4],
        length: u32,
    },
    /// A message that is not signed for this network.
    NotSigned { ip: String },
    /// What the table of addresses has to say (a refusal, a fault).
    Standing(crate::standing::Said),
    /// The other end of a connection asked to have blocks pushed down it.
    Subscribed { ip: String },
    /// A node this one keeps a connection open to has said it will push
    /// blocks down it. The first such is news for the owner; the others
    /// are only noted.
    FeedOpen { address: String, first: bool },
    /// Such a connection has closed.
    FeedClosed { address: String },
    /// A node this one keeps a connection open to has said that every
    /// place among those it pushes blocks to is taken.
    NoPlace { address: String },
    /// Such a node has a place for this one after all.
    PlaceHeld { address: String },
    /// A block that was announced is asked for, of the node that
    /// announced it.
    AskedFor { height: i64, from: String },
    /// A large message was taken off a connection and not kept, there
    /// being no room for it. Said once a minute at most; `dropped` is how
    /// many were not kept since the node started.
    NotKept { host: String, dropped: i64 },
    /// Nothing was heard from a node for a minute and a half.
    NothingHeard { address: String },
}

/// How many things to tell the owner are kept until somebody shows them.
/// Once there are more, the oldest goes. (The Go program writes each line
/// as it comes and keeps none.)
pub const SAID_KEPT: usize = 1024;

/// How often at most the owner is told of a large message that was not
/// kept, in seconds.
pub const NOT_KEPT_SAID_EVERY: i64 = 60;

impl std::fmt::Display for Said {
    /// The sentences are the Go program's.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Said::NotAMessage { ip, header, length } => write!(
                f,
                "🚨 [NETWORK] {ip} sent something that is not a CVN message: its first four bytes, {}, read as a length give {length} bytes ({}). Closing the connection.",
                quoted_as_go_quotes_bytes(header),
                looks_like(*header)
            ),
            Said::NotSigned { ip } => write!(
                f,
                "🚫 [NETWORK] {ip} sent a message that is not signed for this network. Closing the connection."
            ),
            Said::Standing(said) => said.fmt(f),
            Said::Subscribed { ip } => {
                write!(f, "📡 [RELAY] {ip} subscribed to live block pushes.")
            }
            Said::FeedOpen {
                address,
                first: true,
            } => write!(
                f,
                "📡 [RELAY] Live block feed open through {address} (no port forwarding needed to receive blocks)."
            ),
            Said::FeedOpen {
                address,
                first: false,
            } => write!(f, "📡 [RELAY] Live block feed open through {address}."),
            Said::FeedClosed { address } => write!(
                f,
                "🔌 [RELAY] Live block feed from {address} closed; reconnecting."
            ),
            Said::NoPlace { address } => write!(
                f,
                "📡 [RELAY] {address} has no place free among the nodes it pushes blocks to, and sends this node none. This node asks it for a place again every 15 seconds. While no other node sends it blocks, it looks for newer ones every 5 seconds."
            ),
            Said::PlaceHeld { address } => write!(
                f,
                "📡 [RELAY] {address} has a place for this node now. Live block feed open through it."
            ),
            Said::AskedFor { height, from } => write!(
                f,
                "📦 [RELAY] Block #{height} was announced by {from}; asking for it."
            ),
            Said::NotKept { host, dropped } => write!(
                f,
                "{}{} [NETWORK] A large message from {host} was not kept: too many large messages are being held at once, or that address already holds its share ({dropped} not kept since this node started). The block it carried will come another way.",
                char::from_u32(0x26a0).unwrap_or(' '),
                char::from_u32(0xfe0f).unwrap_or(' ')
            ),
            Said::NothingHeard { address } => write!(
                f,
                "🔌 [NETWORK] Nothing heard from {address} for 90 seconds; no longer sending to it until it is heard from again."
            ),
        }
    }
}

/// Four bytes in quotes, with what cannot be shown written as an escape.
/// (The Go program shows them with `%q`; the two agree for plain letters
/// and for bytes that are not text, and may differ for rare characters, as
/// `PARITY.md` says of a refused amount.)
fn quoted_as_go_quotes_bytes(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for byte in bytes {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            7 => out.push_str("\\a"),
            8 => out.push_str("\\b"),
            12 => out.push_str("\\f"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            11 => out.push_str("\\v"),
            0x20..=0x7e => out.push(char::from(*byte)),
            other => out.push_str(&format!("\\x{other:02x}")),
        }
    }
    out.push('"');
    out
}

/// Whether a block that came from another node passes the first look: its
/// shape, its size, that its identifier is its own, and that it claims at
/// least the least difficulty there is (or, where blocks are mined with
/// plain SHA-256, that its identifier carries the work it claims). Whether
/// the difficulty is the right one, and the proof of work itself, need the
/// parent and are decided later.
pub fn wire_block_passes_the_first_look(network: &Network, block: &Block) -> bool {
    if block.height <= 0 {
        return false; // the first block is never taken from the network
    }
    if check_block_format(block).is_err() {
        return false;
    }
    if network.max_block_bytes > 0
        && i64::try_from(block_size_bytes(network, block)).unwrap_or(i64::MAX)
            > network.max_block_bytes
    {
        return false;
    }
    let its_own = block.hash == block_hash(network, block);
    if network.pow_algorithm_at(block.height) == PowAlgorithm::RandomX {
        return its_own && block.difficulty >= network.min_difficulty_at(block.height);
    }
    its_own && hash_meets_difficulty(network, &block.hash, block.height, block.difficulty)
}

/// A transfer waiting to be checked, and the address it came from.
type TransferFrom = (Transaction, String);

/// The networking of one node.
pub struct Mesh<N: Node> {
    pub net: NetParams,
    pub network: Network,
    pub key: MessageKey,
    /// The address this node listens at and calls from, when its network
    /// names one. Empty on every published network.
    pub listen_host: String,
    /// The name this node made up for itself when it started.
    pub instance_id: String,
    pub relay: Relay,
    pub asks: Asks,
    /// Blocks that came whole and are being placed, or wait to be.
    pub blocks_in_hand: Arc<BlocksInHand>,
    pub standing: Mutex<Standing>,
    pub own: Mutex<OwnHosts>,
    pub node: Arc<N>,
    places: Mutex<Places<LineId>>,
    /// The connections that hold a place, so that one that makes way for
    /// another can be closed.
    placed: Mutex<HashMap<LineId, Arc<Line>>>,
    pub(crate) limiters: Mutex<RateLimiters>,
    /// The connections this node keeps open to other nodes.
    pub uplinks: Uplinks,
    /// The room the large messages of strangers share, and the seeds'.
    pub strangers_room: Arc<FrameRoom>,
    pub seeds_room: Arc<FrameRoom>,
    /// How many connections each address holds.
    connections: Mutex<HashMap<String, usize>>,
    /// The nodes heard from, each with when.
    heard: Mutex<HashMap<String, Instant>>,
    transfers: SyncSender<TransferFrom>,
    waiting_transfers: Mutex<Option<Receiver<TransferFrom>>>,
    /// What the owner is told, for whoever shows it.
    said: Mutex<Vec<Said>>,
    /// How many large messages were not kept, and when the owner was last
    /// told so, in seconds since 1970 (Go: `framesWithoutRoom` and
    /// `lastSaidNoRoom`).
    frames_without_room: AtomicI64,
    last_said_no_room: AtomicI64,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A name for this run of the program: twelve random bytes in hex.
pub fn new_instance_id() -> String {
    let mut raw = [0u8; 12];
    match getrandom::fill(&mut raw) {
        Ok(()) => raw.iter().map(|byte| format!("{byte:02x}")).collect(),
        Err(_) => format!(
            "node-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or(0)
        ),
    }
}

impl<N: Node> Mesh<N> {
    /// The networking of a node on a network, with nothing heard yet.
    /// `standing` is the node's table of addresses, with whoever is never
    /// refused already in it.
    pub fn new(net: NetParams, network: Network, node: Arc<N>, standing: Standing) -> Self {
        let (transfers, waiting) = sync_channel(INCOMING_TRANSFERS_KEPT);
        Mesh {
            key: MessageKey::of(&net),
            net,
            network,
            listen_host: String::new(),
            instance_id: new_instance_id(),
            relay: Relay::new(),
            asks: Asks::new(),
            blocks_in_hand: Arc::new(BlocksInHand::new()),
            standing: Mutex::new(standing),
            own: Mutex::new(OwnHosts::new("")),
            node,
            places: Mutex::new(Places::of_a_node()),
            placed: Mutex::default(),
            limiters: Mutex::new(RateLimiters::for_messages(Instant::now())),
            uplinks: Uplinks::new(),
            strangers_room: Arc::new(FrameRoom::for_strangers()),
            seeds_room: Arc::new(FrameRoom::for_seeds()),
            connections: Mutex::default(),
            heard: Mutex::default(),
            transfers,
            waiting_transfers: Mutex::new(Some(waiting)),
            said: Mutex::default(),
            frames_without_room: AtomicI64::new(0),
            last_said_no_room: AtomicI64::new(0),
        }
    }

    pub(crate) fn say(&self, said: Said) {
        let mut kept = locked(&self.said);
        if kept.len() >= SAID_KEPT {
            kept.remove(0);
        }
        kept.push(said);
    }

    /// Counts a large message that was taken off a connection and not
    /// kept, and tells the owner, once a minute at most (Go:
    /// `noteFrameWithoutRoom`).
    pub(crate) fn note_frame_without_room(&self, host: &str) {
        self.note_frame_without_room_at(host, Moment::now().unix());
    }

    /// The same, at a moment the caller gives.
    pub fn note_frame_without_room_at(&self, host: &str, now_unix: i64) {
        let dropped = self
            .frames_without_room
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let last = self.last_said_no_room.load(Ordering::SeqCst);
        if now_unix.wrapping_sub(last) >= NOT_KEPT_SAID_EVERY
            && self
                .last_said_no_room
                .compare_exchange(last, now_unix, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            self.say(Said::NotKept {
                host: host.to_string(),
                dropped,
            });
        }
    }

    /// How many large messages were not kept since the node started.
    pub fn frames_without_room(&self) -> i64 {
        self.frames_without_room.load(Ordering::SeqCst)
    }

    /// What the owner has been told since this was last asked.
    pub fn take_said(&self) -> Vec<Said> {
        std::mem::take(&mut *locked(&self.said))
    }

    // ----------------------------------------------------------------------
    // What is known of addresses
    // ----------------------------------------------------------------------

    /// Whether an address is one of this network's seeds, as it is written.
    pub fn is_seed_host(&self, host: &str) -> bool {
        self.net.seed_hosts.iter().any(|seed| seed == host)
    }

    /// Whether an address, by the name its limits are kept under, is a
    /// seed's.
    pub fn is_seed_key(&self, key: &str) -> bool {
        self.net
            .seed_hosts
            .iter()
            .any(|seed| address_key(seed) == key)
    }

    pub fn is_refused(&self, host: &str) -> bool {
        locked(&self.standing).is_refused(host, Moment::now())
    }

    /// Whether this node was given a loopback address to live at. Such a
    /// node is one of several on one machine, and the others are reached
    /// through loopback addresses too (see `hosts::listed_peer_address`).
    pub fn lives_at_loopback(&self) -> bool {
        parse_ip(&self.listen_host).is_some_and(is_loopback)
    }

    /// Forgets what no longer matters about the addresses this node deals
    /// with: refusals that have run out, good records older than a day,
    /// every count of points, and allowances of messages not used for half
    /// an hour. A node does this every ten minutes; without it these
    /// tables grow for as long as it runs (Go: `pruneNetworkTables`, but
    /// for the sources set aside, which the node's own part forgets).
    pub fn prune_tables(&self, now: Moment, at: Instant) {
        locked(&self.standing).prune(now);
        locked(&self.limiters).forget_idle(at);
    }

    /// How many addresses have an allowance of messages kept.
    pub fn limiters_kept(&self) -> usize {
        locked(&self.limiters).kept()
    }

    pub fn has_good_record(&self, host: &str) -> bool {
        locked(&self.standing).has_good_record(host, Moment::now())
    }

    /// Counts a malformed message against an address. One can be an
    /// accident of the network. Ten are not.
    pub fn flag_malformed(&self, ip: &str) {
        let said = locked(&self.standing).note_malformed_message(ip, Moment::now());
        if let Some(said) = said {
            self.say(Said::Standing(said));
        }
    }

    /// Shuts an address out for what it sent.
    pub fn ban(&self, ip: &str, reason: &str) {
        let said = locked(&self.standing).ban(ip, reason, Moment::now());
        if let Some(said) = said {
            self.say(Said::Standing(said));
        }
    }

    /// Holds whoever sent a block to what the node made of it (Go:
    /// `holdSenderToBlock`), and tells the owner what the table says.
    pub fn hold_sender_to_block(&self, from: &str, height: i64, placed: bool, verdict: Verdict) {
        let said = locked(&self.standing).hold_sender_to_block(
            from,
            height,
            placed,
            verdict,
            Moment::now(),
        );
        if let Some(said) = said {
            self.say(Said::Standing(said));
        }
    }

    /// Holds whoever sent a transfer that was not taken to why it was not
    /// (Go: `holdSenderToTransfer`). `sound_in_itself` makes the checks
    /// that need nothing but the transfer, and is asked only when the
    /// answer matters.
    pub fn hold_sender_to_transfer(
        &self,
        from: &str,
        refusal: &str,
        sound_in_itself: impl FnOnce() -> bool,
    ) {
        // The table asks only when the answer matters, and the Go program
        // makes the check with nothing held: it works out a hash and checks
        // a signature, and nobody who asks about an address waits for that.
        if from.is_empty() || refusal == "already known" {
            return;
        }
        let sound = sound_in_itself();
        let said = locked(&self.standing).hold_sender_to_transfer(
            from,
            Some(refusal),
            || sound,
            Moment::now(),
        );
        if let Some(said) = said {
            self.say(Said::Standing(said));
        }
    }

    /// The address of a node at a host, at this network's port.
    pub fn gossip_address(&self, host: &str) -> String {
        join_host_port(host, &self.net.gossip_port.to_string())
    }

    pub fn seed_gossip_addresses(&self) -> Vec<String> {
        self.net
            .seed_hosts
            .iter()
            .map(|host| self.gossip_address(host))
            .collect()
    }

    // ----------------------------------------------------------------------
    // The nodes heard from
    // ----------------------------------------------------------------------

    /// Records that a node was heard from just now. When the list is full,
    /// the node heard from longest ago gives way, but never a seed. If
    /// every node on a full list is a seed, the newcomer is not listed.
    pub fn note_heard_from(&self, address: &str, now: Instant) {
        let mut heard = locked(&self.heard);
        if !heard.contains_key(address) && heard.len() >= MAX_PEER_MAP_CAPACITY {
            // Between two heard from at the same moment the Go program
            // takes whichever its table gives first; here it is the one
            // whose address comes first.
            let oldest = heard
                .iter()
                .filter(|(other, _)| {
                    !split_host_port(other).is_some_and(|(host, _)| self.is_seed_host(host))
                })
                .map(|(other, at)| (*at, other.clone()))
                .min();
            let Some((_, oldest)) = oldest else {
                return;
            };
            heard.remove(&oldest);
        }
        heard.insert(address.to_string(), now);
    }

    /// The nodes heard from.
    pub fn heard_from(&self) -> Vec<String> {
        let mut addresses: Vec<String> = locked(&self.heard).keys().cloned().collect();
        addresses.sort();
        addresses
    }

    /// The nodes heard from, each with when, in an order drawn afresh each
    /// time (Go: `ActivePeerMap`, which a pass reads to find the nodes
    /// heard from lately). A pass asks only so many of them, and the Go
    /// program reads its table in an order that changes with every
    /// reading, so that it is not the same few every time.
    pub fn heard_with_when(&self) -> Vec<(String, Instant)> {
        let mut heard: Vec<(String, Instant)> = locked(&self.heard)
            .iter()
            .map(|(address, when)| (address.clone(), *when))
            .collect();
        for last in (1..heard.len()).rev() {
            heard.swap(last, random_below(last + 1));
        }
        heard
    }

    /// Forgets every node not heard from for a minute and a half, and says
    /// which they were.
    pub fn forget_the_silent(&self, now: Instant) -> Vec<String> {
        let mut heard = locked(&self.heard);
        let mut gone: Vec<String> = heard
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) > HEARD_FROM_LASTS)
            .map(|(address, _)| address.clone())
            .collect();
        gone.sort();
        for address in &gone {
            heard.remove(address);
        }
        gone
    }

    // ----------------------------------------------------------------------
    // Letting a connection in
    // ----------------------------------------------------------------------

    /// Decides what becomes of a connection another node has just opened,
    /// and serves it on a thread of its own if it is let in. An address
    /// that is shut out is turned away; so is a third connection from one
    /// address. A seed is always let in. The other places are first come,
    /// first kept, and when every place is taken an address that has
    /// delivered blocks is given the place of one that has not.
    pub fn let_in(self: &Arc<Self>, stream: TcpStream) -> bool {
        let Ok(remote) = stream.peer_addr() else {
            return false;
        };
        let remote_ip = ip_text(remote.ip());
        let who = address_key(&remote_ip);
        if self.is_refused(&who) {
            return false;
        }
        {
            let mut connections = locked(&self.connections);
            let open = connections.get(&who).copied().unwrap_or(0);
            if open >= MAX_CONNECTIONS_PER_ADDRESS {
                return false;
            }
            connections.insert(who.clone(), open + 1);
        }
        let line = Line::open(stream, &self.key);
        let pooled = !self.is_seed_host(&remote_ip);
        if pooled {
            let taken = locked(&self.places).take(
                line.id(),
                &who,
                Moment::now(),
                |address| self.has_good_record(address),
                |among| random_below(among) as i64,
            );
            match taken {
                Taken::TurnedAway => {
                    // Hung up on with nothing said, as ever. A version of
                    // 15 December 2026 told it `RELAY_PLACE:none` first
                    // (the third round of outside review, part R11,
                    // C-01), and that was taken out the same day: the word is not what
                    // has a caller look for blocks itself (its own side
                    // does, `Uplinks::has_lost_a_call`); about one caller
                    // in seven that speaks first never heard it on
                    // Windows; and an older caller that is sent a frame
                    // comes back sooner than one hung up on untold.
                    self.one_connection_fewer(&who);
                    return false;
                }
                Taken::InPlaceOf { connection, .. } => {
                    // The one that makes way is closed. Whoever serves it
                    // finds it ended and gives back what it held.
                    if let Some(made_way) = locked(&self.placed).remove(&connection) {
                        made_way.close();
                    }
                }
                Taken::Free => {}
            }
            locked(&self.placed).insert(line.id(), line.clone());
        }
        let mesh = self.clone();
        std::thread::spawn(move || mesh.serve_inbound(line, remote, pooled));
        true
    }

    fn one_connection_fewer(&self, who: &str) {
        let mut connections = locked(&self.connections);
        match connections.get_mut(who) {
            Some(open) if *open > 1 => *open -= 1,
            _ => {
                connections.remove(who);
            }
        }
    }

    /// How many of the shared places are free.
    pub fn places_free(&self) -> usize {
        locked(&self.places).free()
    }

    /// How many connections an address holds.
    pub fn connections_of(&self, who: &str) -> usize {
        locked(&self.connections).get(who).copied().unwrap_or(0)
    }

    /// Listens for other nodes and lets them in, for as long as the
    /// listener lives.
    pub fn listen(self: &Arc<Self>, listener: TcpListener) {
        for stream in listener.incoming().flatten() {
            self.let_in(stream);
        }
    }

    // ----------------------------------------------------------------------
    // Serving a connection
    // ----------------------------------------------------------------------

    /// Serves one connection another node opened, until it ends. `pooled`
    /// says whether it holds one of the shared places, which it gives back
    /// at the end. (Whoever calls this has counted the connection against
    /// its address, as [`Mesh::let_in`] does.)
    pub fn serve_inbound(self: &Arc<Self>, line: Arc<Line>, remote: SocketAddr, pooled: bool) {
        let remote_ip = ip_text(remote.ip());
        // The name the limits on this address are kept by.
        let who = address_key(&remote_ip);
        // The room this connection's present message takes: a seed's from
        // the seeds' room, anyone else's from that address's share of the
        // strangers' room.
        let mut room: Box<dyn RoomTaker> = if self.is_seed_host(&remote_ip) {
            Box::new(self.seeds_room.clone())
        } else {
            let (records, awaited, id) = (self.clone(), self.clone(), line.id());
            Box::new(
                RoomShare::new(self.strangers_room.clone(), who.clone(), move |address| {
                    records.has_good_record(address)
                })
                .on_a_connection_that_may_answer(move || awaited.asks.answer_awaited_on(id)),
            )
        };
        let mut held = 0i64;
        let mut without_room = 0;

        // However the serving ends, a fault in this program included, what
        // the connection held is given back below: its room, its place and
        // its count against the address.
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            loop {
                // The last message has been dealt with: whatever was made from
                // it is its own copy, and its room is given back.
                room.give(held);
                held = 0;
                // The whole of the next message must have come by one moment,
                // the wait for it to begin included.
                let mut stream = line.read_within(DEFAULT_READ_TIMEOUT);
                let frame = match read_frame_within(&mut stream, Some(room.as_mut())) {
                    Ok(frame) => frame,
                    Err(FrameError::NoRoom) => {
                        self.note_frame_without_room(&remote_ip);
                        // It may have been the answer to a question this node
                        // asked.
                        self.asks.fail_asks_on(line.id());
                        without_room += 1;
                        if without_room >= FRAMES_WITHOUT_ROOM_AT_MOST {
                            break;
                        }
                        continue;
                    }
                    Err(FrameError::TooLarge { header, length }) => {
                        self.say(Said::NotAMessage {
                            ip: remote_ip.clone(),
                            header,
                            length,
                        });
                        self.flag_malformed(&remote_ip);
                        break;
                    }
                    Err(_) => break,
                };
                held = frame.held;
                // A message that is not signed for this network is dropped
                // unread.
                if !self.key.verifies(&frame.payload, &frame.signature) {
                    self.say(Said::NotSigned {
                        ip: remote_ip.clone(),
                    });
                    self.flag_malformed(&remote_ip);
                    break;
                }
                // An address that has been shut out since this connection was
                // opened is heard no further on it.
                if self.is_refused(&remote_ip) {
                    break;
                }
                // A message came whole and is signed for this network, so the
                // count of large messages that found no room starts again.
                without_room = 0;
                let message = trimmed(&frame.payload);
                if message.is_empty() {
                    continue;
                }
                // Transfers have an allowance of their own, so that a burst of
                // them does not have the next block ignored.
                let allowance = if message.starts_with(TX_BROADCAST.as_bytes()) {
                    format!("transfers|{who}")
                } else {
                    who.clone()
                };
                if !locked(&self.limiters).allow(&allowance, Instant::now()) {
                    continue;
                }
                if !self.on_message(&line, &remote_ip, &who, message) {
                    break;
                }
            }
        }));

        room.give(held);
        self.relay.unregister_subscriber(line.id());
        self.relay.forget_connection(line.id());
        self.asks.forget_connection(line.id());
        line.close();
        self.one_connection_fewer(&who);
        if pooled {
            locked(&self.places).give_back(&line.id());
            locked(&self.placed).remove(&line.id());
        }
        if let Err(fault) = ended {
            std::panic::resume_unwind(fault);
        }
    }

    /// Tells the other end of a connection that it has no place among
    /// those blocks are pushed to, or that it has one after all, where
    /// there is such news for it ([`Relay::place_news`]).
    fn tell_of_its_place(&self, line: &Arc<Line>) {
        if let Some(news) = self.relay.place_news(line.id()) {
            line.send(&format!("{RELAY_PLACE}{news}"));
        }
    }

    /// Deals with one message that came down a connection another node
    /// opened, and says whether the connection is to be kept.
    fn on_message(
        self: &Arc<Self>,
        line: &Arc<Line>,
        remote_ip: &str,
        who: &str,
        message: &[u8],
    ) -> bool {
        if message.starts_with(RELAY_FEATURES.as_bytes()) {
            // The other end says what it understands. It is told the same
            // about this node, once.
            if says_feature(message, FEATURE_ASK) {
                self.asks.note_connection_answers_questions(line.id());
            }
            // One that understands is told if it asked for blocks and
            // there was no place for it. It is told before anything else
            // is sent after the answer to its asking, so that it need not
            // take the connection for a feed even for a moment.
            if says_feature(message, FEATURE_PLACE) {
                self.relay.note_understands_place(line.id());
                self.tell_of_its_place(line);
            }
            if holds(message, FEATURE_ANNOUNCE) && self.relay.note_connection_announces(line.id()) {
                line.send(&format!("{RELAY_FEATURES}{FEATURE_ANNOUNCE}"));
            }
            return true;
        }
        // An answer to a question this node put down this connection.
        // Questions are not answered here: a node answers only down a
        // connection it opened itself.
        if let Some(body) = body_of(message, CHAIN_ANSWER) {
            self.asks.deliver_chain_answer(line.id(), body);
            return true;
        }
        if let Some(body) = body_of(message, BLOCK_ANNOUNCE) {
            if let Some(announced) =
                Announcement::read(body).filter(|a| a.height > 0 && a.names_a_block())
            {
                self.follow(line, who, &announced);
            }
            return true;
        }
        if let Some(body) = body_of(message, BLOCK_REQUEST) {
            if let Some(payload) = self.relay.block_to_hand_over(body, self.node.as_ref()) {
                line.send(&payload);
            }
            return true;
        }
        if let Some(body) = body_of(message, RELAY_SUBSCRIBE) {
            // The other end asks to have new blocks and transfers pushed
            // back down this connection, which it opened itself. This
            // node's own name means it called itself.
            let subscriber = trimmed(body);
            if subscriber != self.instance_id.as_bytes() {
                // When every place is taken, one with a good record is
                // given the place of one without, as with the places for
                // connections ([`Mesh::let_in`]). A seed takes none of
                // those places and so never makes way there; it does not
                // make way here either.
                let (became, made_way) = self.relay.subscribe_or_take_a_place(
                    line,
                    remote_ip,
                    Instant::now(),
                    self.has_good_record(remote_ip),
                    |host| self.is_seed_host(host) || self.has_good_record(host),
                    random_below,
                );
                if became == Subscription::Taken {
                    self.say(Said::Subscribed {
                        ip: remote_ip.to_string(),
                    });
                }
                // The one that made way is told that it is pushed no more
                // blocks, so that it looks for them itself. Its
                // connection is another's to serve, so the word is given
                // up after a moment if it does not go.
                if let Some(made_way) = made_way
                    && let Some(news) = self.relay.place_news(made_way.id())
                {
                    made_way.send_within(
                        &format!("{RELAY_PLACE}{news}"),
                        WORD_TO_ONE_TURNED_AWAY_WITHIN,
                    );
                }
                self.relay.note_identity(line.id(), subscriber);
            }
            // Answered as ever, so that a program that knows nothing of
            // places goes on as before. One that does is told the truth
            // after it.
            line.send(&format!("{RELAY_ACK}{}", self.instance_id));
            self.tell_of_its_place(line);
            return true;
        }
        if message.starts_with(PEER_PING.as_bytes()) {
            let address = self.gossip_address(remote_ip);
            // A hello that asks not to be listed is a private node's. No
            // note is made of it and it is not called back. A hello from
            // one of this machine's own addresses is answered, and not
            // kept.
            if !message.ends_with(PING_PRIVATE_MARK.as_bytes())
                && !locked(&self.own).is_own_host(remote_ip)
            {
                self.note_heard_from(&address, Instant::now());
                // It is passed on to others only once it has answered a
                // call.
                self.node.consider_calling_back(&address);
            }
            // The seeds, and the nodes heard from that accept connections.
            let list = self.node.peers_to_pass_on(self.heard_from());
            line.send(&format!("{PEER_LIST}{}", text_list(&list)));
            return true;
        }
        if let Some(body) = body_of(message, TX_BROADCAST) {
            match decode_transfer_from_peer(body) {
                Ok(transfer) => self.queue_incoming_transfer(transfer, who),
                Err(_) => self.flag_malformed(remote_ip),
            }
            return true;
        }
        if let Some(body) = body_of(message, BLOCK_BROADCAST) {
            let Ok(block) = decode_block_from_peer(body, &self.network) else {
                self.flag_malformed(remote_ip);
                return true;
            };
            if !wire_block_passes_the_first_look(&self.network, &block) {
                // This check is the same for every node, so a block that
                // fails it is malformed, and counts against the sender.
                if is_heartbeat_height(block.height) {
                    self.flag_malformed(remote_ip);
                }
                return true;
            }
            if self.node.block_carries_bad_work(&block) {
                // Checking a proof costs real time. A node that makes this
                // one do it for nothing is cut off before it can again.
                self.ban(remote_ip, "sent a block with invalid proof of work");
                return false;
            }
            // A node that sends a block this one does not hold may be asked
            // for the rest of its chain down this connection.
            self.asks.note_block_sender(
                line,
                remote_ip,
                self.is_seed_host(remote_ip),
                || {
                    self.node
                        .block_at(block.height)
                        .map(|held| held.hash)
                        .unwrap_or_default()
                        == block.hash
                },
                |address| self.has_good_record(address),
            );
            // If it came without the block it stands on, the sender is
            // asked for that one down this connection.
            if let Some(parent) =
                parent_to_ask_for(block.height, &block.prev_hash, self.node.tip().0)
            {
                self.follow(line, who, &parent);
            }
            self.hand_block_to_the_node(block, who, body.len());
            return true;
        }
        true
    }

    /// Hands a block that came whole, `bytes` long as it was sent, to the
    /// rest of the node, away from the connection it came down. So many
    /// are in hand at once, those from one address are placed one after
    /// another, and one that finds no room is let go (see
    /// [`crate::in_hand`]).
    ///
    /// Go: a goroutine is started for every block (`go
    /// bc.processWireBlockFrom`), however many come (the third round of
    /// outside review, part R13, N-12).
    pub fn hand_block_to_the_node(self: &Arc<Self>, block: Block, who: &str, bytes: usize) {
        let node = self.node.clone();
        let place: Placer = Arc::new(move |block, from| node.block_arrived(block, from));
        self.blocks_in_hand.take(who, block, bytes, place);
    }

    /// Does what [`Relay::follow_announced_block`] decides about a block
    /// that was announced, or whose child came without it.
    pub fn follow(self: &Arc<Self>, line: &Arc<Line>, from: &str, announced: &Announcement) {
        self.follow_at(line, from, announced, Instant::now());
    }

    /// The same, at a moment the caller gives. A node goes by its clock;
    /// a test names the moment.
    pub fn follow_at(
        self: &Arc<Self>,
        line: &Arc<Line>,
        from: &str,
        announced: &Announcement,
        now: Instant,
    ) {
        if self.relay.have_block(announced, self.node.as_ref()) {
            return;
        }
        // A seed, and an address that has delivered a block to this node
        // in the last day, are asked before the others.
        let preferred = self.has_good_record(from) || self.is_seed_key(from);
        match self
            .relay
            .follow_announced_block(line, from, announced, preferred, now)
        {
            Follow::Nothing => {}
            Follow::AskNow => {
                self.say(Said::AskedFor {
                    height: announced.height,
                    from: from.to_string(),
                });
                ask_for_block(line, announced);
            }
            Follow::AskLater => self.ask_the_next_in_turn(announced),
        }
    }

    /// Starts the wait for whoever was asked last for a block, on a thread
    /// of its own, and asks the next node that announced it when that wait
    /// is over (see [`Relay::ask_the_next_in_turn`]).
    fn ask_the_next_in_turn(self: &Arc<Self>, announced: &Announcement) {
        let (mesh, announced) = (self.clone(), announced.clone());
        std::thread::spawn(move || {
            mesh.relay.ask_the_next_in_turn(
                &announced,
                |announced| mesh.relay.have_block(announced, mesh.node.as_ref()),
                |from| {
                    mesh.say(Said::AskedFor {
                        height: announced.height,
                        from: from.to_string(),
                    });
                },
            );
        });
    }

    /// Takes back the note that a copy of a block has come in, for a copy
    /// that could be neither placed nor kept, and goes on asking those
    /// that announced the block before the copy came (see
    /// [`Relay::forget_announced_block_arrived`]).
    pub fn forget_announced_block_arrived(self: &Arc<Self>, announced: &Announcement) {
        if self.relay.forget_announced_block_arrived(&announced.hash) {
            self.ask_the_next_in_turn(announced);
        }
    }

    // ----------------------------------------------------------------------
    // Transfers that arrive
    // ----------------------------------------------------------------------

    /// Puts a transfer that arrived in the queue to be checked, away from
    /// the connection it came in on. A transfer that finds the queue full
    /// is let go: whoever sent it still has it, and it reaches this node
    /// again in the block that carries it.
    pub fn queue_incoming_transfer(self: &Arc<Self>, transfer: Transaction, from: &str) {
        if let Some(waiting) = locked(&self.waiting_transfers).take() {
            let waiting = Arc::new(Mutex::new(waiting));
            for _ in 0..INCOMING_TRANSFER_CHECKERS {
                let (node, waiting) = (self.node.clone(), waiting.clone());
                std::thread::spawn(move || {
                    loop {
                        let next = locked(&waiting).recv();
                        let Ok((transfer, from)) = next else {
                            return;
                        };
                        node.transfer_arrived(transfer, &from);
                    }
                });
            }
        }
        let _ = self.transfers.try_send((transfer, from.to_string()));
    }

    // ----------------------------------------------------------------------
    // Sending a block or a transfer on
    // ----------------------------------------------------------------------

    /// Passes a block on, once, however many parts of the program ask. A
    /// large block is announced to the nodes that understand that, and
    /// sent whole only to those that ask.
    pub fn broadcast_block(self: &Arc<Self>, block: &Block) {
        let payload = format!("{BLOCK_BROADCAST}{}", block.to_json());
        if !self.relay.remember_block_passed_on(&block.hash, &payload) {
            return;
        }
        let announcement = if payload.len() > ANNOUNCE_BLOCKS_OVER_BYTES {
            let short = Announcement {
                height: block.height,
                hash: block.hash.clone(),
            };
            format!("{BLOCK_ANNOUNCE}{}", short.to_json())
        } else {
            String::new()
        };
        self.send_to_network(&payload, &announcement);
    }

    /// Sends this node's newest block to whoever sent it a block that
    /// loses to it by the rule of rivals (see [`Relay::winner_back_to`]).
    /// `from` is the address the loser came from, as a block that arrives
    /// carries it.
    pub fn send_winner_back(self: &Arc<Self>, from: &str, winner: &Block) {
        let payload = format!("{BLOCK_BROADCAST}{}", winner.to_json());
        let announcement = if payload.len() > ANNOUNCE_BLOCKS_OVER_BYTES {
            let short = Announcement {
                height: winner.height,
                hash: winner.hash.clone(),
            };
            format!("{BLOCK_ANNOUNCE}{}", short.to_json())
        } else {
            String::new()
        };
        let to_send =
            self.relay
                .winner_back_to(from, &winner.hash, &payload, &announcement, |host| {
                    self.is_refused(host)
                });
        for sending in to_send {
            std::thread::spawn(move || sending.line.send(&sending.message));
        }
    }

    /// Passes a transfer on.
    pub fn broadcast_transfer(self: &Arc<Self>, transfer: &Transaction) {
        self.send_to_network(&format!("{TX_BROADCAST}{}", transfer.to_json()), "");
    }

    /// The nodes with no open connection either way that are called up
    /// afresh for a block or a transfer: a fixed number, chosen afresh each
    /// time. `reached` is who got it down an open connection, and `shuffle`
    /// puts the nodes heard from in the order of the draw.
    pub fn whom_to_call(
        &self,
        reached: &HashSet<String>,
        shuffle: impl FnOnce(&mut [String]),
    ) -> Vec<String> {
        let mut targets = self.heard_from();
        if self.node.is_private() {
            // A private node calls the seeds and nobody else, so the seeds
            // are always among those it may call up afresh, heard from or
            // not.
            for seed in self.seed_gossip_addresses() {
                let listed = locked(&self.own).is_own_gossip_address(&seed, self.net.gossip_port)
                    || targets.contains(&seed);
                if !listed {
                    targets.push(seed);
                }
            }
        }
        // An address the owner of a Windows machine asked to have passed
        // over (no network names one of its own).
        let passed_over = std::env::var("CVN_BYPASS_SEED_IP").unwrap_or_default();
        shuffle(&mut targets);
        let mut called = Vec::new();
        for address in targets {
            if cfg!(windows) && !passed_over.is_empty() && address.contains(&passed_over) {
                continue;
            }
            let host = split_host_port(&address).map(|(host, _)| host);
            if host.is_some_and(|host| reached.contains(host)) {
                continue;
            }
            // A node this one may not call is passed over before the
            // count, not after. Nor one that is shut out for what it sent.
            if !self.node.may_call(&address) || host.is_some_and(|host| self.is_refused(host)) {
                continue;
            }
            if called.len() >= FRESH_CALLS_PER_MESSAGE {
                break;
            }
            called.push(address);
        }
        called
    }

    /// Passes a block or a transfer on: down every connection already
    /// open, and to a few nodes with no open connection by calling them
    /// up. `announcement`, when not empty, is sent in place of the payload
    /// to the open connections whose other end understands it.
    pub fn send_to_network(self: &Arc<Self>, payload: &str, announcement: &str) {
        // Nodes with a connection open to this one, or that this one has
        // one open to, get it down that connection.
        let (reached, to_send) = self
            .relay
            .over_open_connections(payload, announcement, |host| self.is_refused(host));
        for sending in to_send {
            std::thread::spawn(move || sending.line.send(&sending.message));
        }
        for address in self.whom_to_call(&reached, shuffle_in_place) {
            let (mesh, payload, announcement) =
                (self.clone(), payload.to_string(), announcement.to_string());
            std::thread::spawn(move || mesh.call_and_send(&address, &payload, &announcement));
        }
    }

    /// Opens a connection to another node. A private node opens
    /// connections to the seeds only.
    pub fn dial(&self, address: &str, within: Duration) -> Option<Arc<Line>> {
        if !self.node.may_call(address) {
            return None;
        }
        // A name may stand for several addresses, and each is tried in
        // turn until one answers or the time is over, as the Go program's
        // library does.
        let until = Instant::now() + within;
        for to in address.to_socket_addrs().ok()? {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let stream = if self.listen_host.is_empty() {
                TcpStream::connect_timeout(&to, left).ok()
            } else {
                connect_from(&self.listen_host, &to, left)
            };
            if let Some(stream) = stream {
                return Some(Line::open(stream, &self.key));
            }
        }
        None
    }

    /// Calls a node up and gives it a block or a transfer.
    ///
    /// A large block is not sent whole to a node that can ask for it. The
    /// caller says it understands announcements; a node of this version
    /// says the same back, is sent the announcement, and is handed the
    /// block if it asks. A node of an older version says nothing back, and
    /// after a moment is sent the whole block. After a block the call is
    /// kept for a moment, and the blocks below it are handed over if they
    /// are asked for.
    pub fn call_and_send(&self, address: &str, payload: &str, announcement: &str) {
        let Some(line) = self.dial(address, CALL_TO_SEND_WITHIN) else {
            return;
        };
        if announcement.is_empty() {
            line.send(payload);
            if payload.starts_with(BLOCK_BROADCAST) {
                self.answer_block_requests_on(&line, BLOCK_FETCH_PATIENCE);
            }
            line.close();
            return;
        }
        line.send(&format!("{RELAY_FEATURES}{FEATURE_ANNOUNCE}"));
        let mut stream = line.read_within(FRESH_CALL_FEATURE_WAIT);
        let understands = read_small_frame(&mut stream).is_ok_and(|answer| {
            self.key.verifies(&answer.payload, &answer.signature)
                && answer.payload.starts_with(RELAY_FEATURES.as_bytes())
                && holds(&answer.payload, FEATURE_ANNOUNCE)
        });
        if understands {
            line.send(announcement);
            // The other node may ask at once, or only after waiting on
            // someone it asked first.
            self.answer_block_requests_on(&line, 3 * BLOCK_FETCH_PATIENCE);
        } else {
            line.send(payload);
            self.answer_block_requests_on(&line, BLOCK_FETCH_PATIENCE);
        }
        line.close();
    }

    /// Keeps a call this node made open for a moment and hands over the
    /// blocks asked for down it: the block that was announced, and the
    /// blocks below the one that was sent, a block at a time, for a node
    /// that is missing them.
    ///
    /// The first request is waited for as long as the caller says. Each
    /// request answered earns the wait for one block more, and nothing
    /// else earns any time. No more blocks are handed over than a gap is
    /// mended this way, and none is handed over twice.
    pub fn answer_block_requests_on(&self, line: &Line, first_wait: Duration) {
        let mut until = Instant::now() + first_wait;
        let mut asked: HashSet<String> = HashSet::new();
        let mut answered = 0;
        while answered <= MISSING_PARENT_WALK {
            // A request must have come whole by the moment the call is kept
            // until, however slowly it is sent.
            let mut stream = line.read_until(until);
            let Ok(request) = read_small_frame(&mut stream) else {
                return;
            };
            if !self.key.verifies(&request.payload, &request.signature) {
                return;
            }
            let Some(body) = body_of(&request.payload, BLOCK_REQUEST) else {
                continue;
            };
            let Some(wanted) = Announcement::read(body) else {
                return;
            };
            if !asked.insert(wanted.hash) {
                return;
            }
            // Asked for a block this node does not hand over. That is not
            // the mending of a gap, and it earns no time: the call ends.
            let Some(payload) = self.relay.block_to_hand_over(body, self.node.as_ref()) else {
                return;
            };
            line.send(&payload);
            answered += 1;
            until = Instant::now() + BLOCK_FETCH_PATIENCE;
        }
    }

    // ----------------------------------------------------------------------
    // Finding other nodes
    // ----------------------------------------------------------------------

    /// Calls one node, says hello and reads the list it answers with. It
    /// gives the list, or nothing if the node did not answer with one
    /// signed for this network. A list that cannot be read is an answer
    /// all the same, and comes back empty.
    pub fn ask_peer(&self, address: &str) -> Option<Vec<String>> {
        // Not a node that is shut out for what it sent.
        if split_host_port(address).is_some_and(|(host, _)| self.is_refused(host)) {
            return None;
        }
        let line = self.dial(address, CALL_TO_GREET_WITHIN)?;
        line.send(&self.node.hello());
        let mut stream = line.read_within(PEER_LIST_WAIT);
        let answer = read_small_frame(&mut stream);
        line.close();
        let answer = answer.ok()?;
        let body = body_of(&answer.payload, PEER_LIST)?;
        // A list that is not signed for this network is not read at all.
        if !self.key.verifies(&answer.payload, &answer.signature) {
            return None;
        }
        // A node that answered with a correctly signed list is alive, so
        // it is listed now.
        self.note_heard_from(address, Instant::now());
        self.node.note_answer_from(address);
        let Ok(listed) = read_peer_list(body) else {
            return Some(Vec::new());
        };
        // It answered a call, so it accepts connections and may be passed
        // on to others, unless it is a private node that happened to be
        // within reach.
        self.node.note_peer_answered(address, &listed);
        Some(listed)
    }

    /// Asks one node which nodes it knows of, and says hello to each of
    /// those this node has not met.
    pub fn ask_for_peers(self: &Arc<Self>, address: &str) {
        let Some(listed) = self.ask_peer(address) else {
            return;
        };
        let mut greeted: HashSet<String> = HashSet::new();
        for entry in listed {
            if greeted.len() >= PEER_LIST_DIALS_AT_MOST {
                break;
            }
            // Only an address at the network's own port is greeted, and
            // each is written one way.
            let (other, well_formed) = listed_peer_address(
                &entry,
                self.net.gossip_port,
                self.lives_at_loopback(),
                |host| self.is_seed_host(host),
            );
            if !well_formed
                || greeted.contains(&other)
                || other.starts_with("127.0.0.1")
                || locked(&self.own).is_own_gossip_address(&other, self.net.gossip_port)
                || locked(&self.heard).contains_key(&other)
            {
                continue;
            }
            greeted.insert(other.clone());
            // A hello is how the other node comes to list this one.
            let mesh = self.clone();
            std::thread::spawn(move || {
                if let Some(line) = mesh.dial(&other, CALL_TO_GREET_WITHIN) {
                    line.send(&mesh.node.hello());
                    line.close();
                }
            });
        }
    }

    /// One round of keeping the list of other nodes fresh: each of
    /// `to_ask` (the seeds, and the nodes remembered from earlier runs) is
    /// asked which nodes it knows of. A node does this every fifteen
    /// seconds, and then forgets the nodes not heard from
    /// ([`Mesh::forget_the_silent`]).
    pub fn discover(self: &Arc<Self>, to_ask: &[String]) {
        for address in to_ask {
            let (mesh, address) = (self.clone(), address.clone());
            std::thread::spawn(move || mesh.ask_for_peers(&address));
        }
    }

    /// Keeps the list of other nodes fresh for as long as the node runs.
    /// `to_ask` gives, each round, the seeds and the nodes remembered.
    pub fn keep_finding_nodes(self: &Arc<Self>, to_ask: impl Fn() -> Vec<String>) {
        loop {
            self.discover(&to_ask());
            std::thread::sleep(DISCOVERY_EVERY);
            for address in self.forget_the_silent(Instant::now()) {
                self.say(Said::NothingHeard { address });
            }
        }
    }
}

/// A list of texts as the Go program writes one.
pub fn text_list(list: &[String]) -> String {
    let items: Vec<String> = list.iter().map(|item| quoted(item)).collect();
    format!("[{}]", items.join(","))
}

/// A number below `among`, drawn at random; nought when there is nothing
/// to draw from.
fn random_below(among: usize) -> usize {
    if among == 0 {
        return 0;
    }
    let mut raw = [0u8; 8];
    let _ = getrandom::fill(&mut raw);
    (u64::from_le_bytes(raw) % among as u64) as usize
}

/// Puts a list in an order drawn at random.
fn shuffle_in_place(list: &mut [String]) {
    for last in (1..list.len()).rev() {
        list.swap(last, random_below(last + 1));
    }
}

/// Opens a connection that leaves from one address of this machine (Go:
/// `dialPeer`, which sets the dialler's `LocalAddr` when `ListenHost` is an
/// address). No published network names one; it is for several nodes on
/// one machine, each at a loopback address of its own, so that each is
/// seen to call from its own address. The standard library cannot say
/// where a connection leaves from, so the socket is made by hand.
///
/// A `listen_host` that is no address is passed over, as in the Go
/// program. One of another kind than the address called (IPv4 for IPv6)
/// makes no connection, as there too. Two things Go's library does are
/// done here by hand: an IPv4 address written inside an IPv6 one is taken
/// as the IPv4 address it is, and the address that means "any" leaves the
/// choice to the system.
fn connect_from(listen_host: &str, to: &SocketAddr, within: Duration) -> Option<TcpStream> {
    let from = parse_ip(listen_host).map(|from| from.to_canonical());
    let Some(from) = from.filter(|from| !from.is_unspecified()) else {
        return TcpStream::connect_timeout(to, within).ok();
    };
    let socket = socket2::Socket::new(
        socket2::Domain::for_address(*to),
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .ok()?;
    socket.bind(&SocketAddr::new(from, 0).into()).ok()?;
    socket.connect_timeout(&(*to).into(), within).ok()?;
    Some(socket.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The address a call to a listener on this machine was seen to come
    /// from, or nothing if no connection was made.
    fn seen_from(listen_host: &str, listener: &TcpListener) -> Option<std::net::IpAddr> {
        let to = listener.local_addr().expect("its address");
        let _stream = connect_from(listen_host, &to, Duration::from_secs(2))?;
        let (_, from) = listener.accept().expect("the call arrives");
        Some(from.ip())
    }

    // Go: `dialPeer` sets the dialler's `LocalAddr` to `ListenHost` when it
    // is an address, and Go's library then makes the connection from it. An
    // IPv4 address written inside an IPv6 one is the IPv4 address; the
    // address that means "any" leaves the choice to the system; a host that
    // is no address is passed over; and an address of another kind than the
    // one called makes no connection.
    #[test]
    fn a_call_leaves_from_the_address_a_node_was_given() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let ip = |text: &str| text.parse::<std::net::IpAddr>().expect("an address");
        assert_eq!(seen_from("127.0.0.8", &listener), Some(ip("127.0.0.8")));
        assert_eq!(
            seen_from("::ffff:127.0.0.9", &listener),
            Some(ip("127.0.0.9"))
        );
        assert_eq!(seen_from("0.0.0.0", &listener), Some(ip("127.0.0.1")));
        assert_eq!(seen_from("::", &listener), Some(ip("127.0.0.1")));
        assert_eq!(seen_from("no address", &listener), Some(ip("127.0.0.1")));
        assert_eq!(seen_from("", &listener), Some(ip("127.0.0.1")));
        assert_eq!(seen_from("::1", &listener), None, "IPv6 to IPv4");
    }
}
