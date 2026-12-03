//! Private and public nodes.
//!
//! A node that others can connect to has an address that others must know.
//! It need not be every node. A miner at home receives blocks down a
//! connection it opens itself and sends its own blocks up the same
//! connection, so nobody needs to call it and nobody needs its address.
//!
//! A node is one of two things, decided when it starts.
//!
//! A private node, which a miner is unless told otherwise: does not ask its
//! router to open a port; says with each hello that it is not to be passed
//! on; and opens connections to the seeds and to the nodes its owner named,
//! and to no other, unless no seed has answered for a minute and a half.
//!
//! A public node, which a seed or a pool is unless told otherwise: asks its
//! router to open the ports, and is passed on to others once a node has
//! called it back and had an answer.
//!
//! None of this is a rule of the chain. It is the Go program's
//! `private_node.go`. That program keeps all of it in shared variables and
//! reads the clock; here it is one value a node owns, and the moment is
//! handed in.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::chain::Node;
use crate::hosts::{host_of_address, is_loopback, parse_ip, split_host_port};
use crate::known::{KnownNodes, gossip_address};
use crate::mesh::Mesh;
use crate::moment::{MINUTE, Moment, SECOND, Span};
use crate::params::NetParams;
use crate::room::address_key;
use crate::talk::{LIST_PRIVATE_MARK, PING_PRIVATE_MARK, PING_TEXT, trimmed};

/// A node that answered a call is passed on for this long before it must
/// answer another.
pub const PEER_PROOF_LASTS: Span = 30 * MINUTE;
/// An address is called back to see whether it answers at most this often.
pub const PEER_CALL_BACK_EVERY: Span = 10 * MINUTE;
/// How many such calls may be under way at once.
pub const PEER_CALL_BACKS_AT_ONCE: usize = 8;
/// A private node connects to other public nodes once no seed has answered
/// for this long.
pub const PRIVATE_FALLBACK_AFTER: Span = 90 * SECOND;
/// How often a private node looks whether the seeds have gone quiet, to
/// tell its owner.
pub const PRIVACY_WATCH_EVERY: Span = 20 * SECOND;
/// How many nodes heard from a node keeps, and so how many it passes on.
pub const PEERS_PASSED_ON_AT_MOST: usize = 200;
/// How many entries each of the two tables of calls holds.
pub const PEER_PROOFS_KEPT: usize = 2 * PEERS_PASSED_ON_AT_MOST;

/// The three marks the sentences begin with: a closed lock, an open lock
/// and a globe.
const LOCKED: char = char::from_u32(0x1f512).unwrap();
const UNLOCKED: char = char::from_u32(0x1f513).unwrap();
const GLOBE: char = char::from_u32(0x1f30d).unwrap();

/// What a private node tells its owner when it begins to connect to other
/// nodes because the seeds have gone quiet.
pub fn said_seeds_quiet() -> String {
    format!(
        "{UNLOCKED} [PRIVATE] No seed has answered for a minute and a half. Until one does, this node also connects to the other public nodes it knows of, and those see its address."
    )
}

/// And when it stops.
pub fn said_seeds_answer() -> String {
    format!("{LOCKED} [PRIVATE] A seed answers again. This node connects to the seeds only.")
}

/// Why a private node did not open a connection.
pub const PRIVATE_NODE_DOES_NOT_CALL: &str = "this node is private and connects to the seeds only";

/// Why a node was not started as asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("--public and --private were both given. Give one of the two")]
pub struct BothGiven;

/// Decides whether a node is private. A node that serves the network (a
/// seed, a pool) is public unless started with `--private`; any other is
/// private unless started with `--public`.
pub fn privacy_requested(args: &[String], serves_the_network: bool) -> Result<bool, BothGiven> {
    let has = |option: &str| args.iter().any(|arg| arg == option);
    let (public, private) = (has("--public"), has("--private"));
    if public && private {
        return Err(BothGiven);
    }
    if public {
        return Ok(false);
    }
    Ok(private || !serves_the_network)
}

/// Whether a hello carries the mark that its sender is not to be passed on.
pub fn ping_asks_not_to_be_listed(message: &[u8]) -> bool {
    trimmed(message).ends_with(PING_PRIVATE_MARK.as_bytes())
}

/// Whether a list of nodes is a private node's.
pub fn list_asks_not_to_be_listed(listed: &[String]) -> bool {
    listed
        .first()
        .is_some_and(|first| trimmed(first.as_bytes()) == LIST_PRIVATE_MARK.as_bytes())
}

#[derive(Default)]
struct Proofs {
    /// An address -> when it last answered a call from this node.
    answered: HashMap<String, Moment>,
    /// An address, or the name its limits are kept by -> when it was last
    /// called back to see.
    called: HashMap<String, Moment>,
}

/// Drops the entry of the earliest moment, if any is before now. (Between
/// two of the same moment the Go program takes whichever its table gives
/// first; here it is the one whose name comes first.)
fn drop_oldest(table: &mut HashMap<String, Moment>, now: Moment) {
    let mut oldest: Option<(&String, Moment)> = None;
    for (address, at) in table.iter() {
        let earlier = match oldest {
            None => at.before(now),
            Some((name, found)) => at.before(found) || (*at == found && address < name),
        };
        if earlier {
            oldest = Some((address, *at));
        }
    }
    if let Some(address) = oldest.map(|(address, _)| address.clone()) {
        table.remove(&address);
    }
}

/// One of the places for a call back. It is given back when this is let go.
pub struct CallBackPlace {
    under_way: Arc<AtomicUsize>,
}

impl Drop for CallBackPlace {
    fn drop(&mut self) {
        self.under_way.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether a node is private, and what follows from it.
pub struct Privacy {
    net: NetParams,
    /// The address this node listens at, when its network names one.
    listen_host: String,
    private: AtomicBool,
    serves: AtomicBool,
    /// When a seed, or a node the owner named, last answered this node, in
    /// whole seconds.
    last_seed_answer: AtomicI64,
    /// The nodes this node's owner named: in its settings file, with
    /// `--connect`, and the network's own further download addresses. With
    /// nothing named in the settings file, the first of these is the seeds
    /// themselves.
    owner_named: Mutex<Vec<String>>,
    proofs: Mutex<Proofs>,
    call_backs: Arc<AtomicUsize>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Privacy {
    /// A public node on a network, with nothing known of any other node.
    /// `owner_named` is as [`Privacy::set_owner_named`] takes it.
    pub fn new(net: NetParams, listen_host: &str, owner_named: Vec<String>) -> Self {
        Privacy {
            net,
            listen_host: listen_host.to_string(),
            private: AtomicBool::new(false),
            serves: AtomicBool::new(false),
            last_seed_answer: AtomicI64::new(0),
            owner_named: Mutex::new(owner_named),
            proofs: Mutex::default(),
            call_backs: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// The seeds, each at the network's port for messages.
    pub fn seed_gossip_addresses(&self) -> Vec<String> {
        self.net
            .seed_hosts
            .iter()
            .map(|host| gossip_address(host, self.net.gossip_port))
            .collect()
    }

    fn is_seed_host(&self, host: &str) -> bool {
        self.net.seed_hosts.iter().any(|seed| seed == host)
    }

    pub fn is_private(&self) -> bool {
        self.private.load(Ordering::SeqCst)
    }

    /// Makes the node private or public. This is done once, when the
    /// program starts, and the count of how long the seeds have been quiet
    /// starts with it.
    pub fn set_private(&self, private: bool, now: Moment) {
        self.private.store(private, Ordering::SeqCst);
        self.last_seed_answer.store(now.unix(), Ordering::SeqCst);
    }

    /// Says whether the node serves the network: a seed or a pool. It only
    /// changes what the node says of itself.
    pub fn set_serves(&self, serves: bool) {
        self.serves.store(serves, Ordering::SeqCst);
    }

    /// Names the nodes this node's owner named.
    pub fn set_owner_named(&self, named: Vec<String>) {
        *locked(&self.owner_named) = named;
    }

    pub fn owner_named(&self) -> Vec<String> {
        locked(&self.owner_named).clone()
    }

    /// Whether there is any node a private node keeps to: a seed, or one
    /// its owner named.
    pub fn has_trusted_nodes(&self) -> bool {
        !self.net.seed_hosts.is_empty() || !locked(&self.owner_named).is_empty()
    }

    /// What the node says of itself when it starts.
    pub fn privacy_line(&self) -> String {
        if self.is_private() {
            let calls = if self.has_trusted_nodes() {
                "connects only to the seeds and to any node its owner named"
            } else {
                "would connect to the seeds only, but this network has none and its owner named no node, so it connects to whichever nodes it knows of"
            };
            return format!(
                "{LOCKED} [PRIVATE] This node is private. It does not ask the router to open ports, asks other nodes not to pass its address on, and {calls}. To let other nodes connect to it and help the network, start it with --public (on Windows: LaunchMinerPublic.bat)."
            );
        }
        if self.serves.load(Ordering::SeqCst) {
            // A seed's address is in the program, and a pool's is given to
            // its miners: neither is told how to hide.
            return format!(
                "{GLOBE} [PUBLIC] This node is public. Other nodes may connect to it and are told its address."
            );
        }
        format!(
            "{GLOBE} [PUBLIC] This node is public. Other nodes may connect to it and are told its address. To keep its address to the seeds, start it with --private."
        )
    }

    /// This node's hello.
    pub fn peer_ping(&self) -> String {
        if self.is_private() {
            format!("{PING_TEXT}{PING_PRIVATE_MARK}")
        } else {
            PING_TEXT.to_string()
        }
    }

    /// Whether this node asks its router to open the network's ports. A
    /// private node does not: it is not to be reached.
    pub fn asks_its_router(&self) -> bool {
        !self.is_private()
    }

    // ----------------------------------------------------------------------
    // Which nodes accept connections
    // ----------------------------------------------------------------------

    /// Records that a node answered a call from this node and did not ask
    /// to be left off the list: it accepts connections.
    pub fn note_peer_answered(&self, address: &str, now: Moment) {
        let mut proofs = locked(&self.proofs);
        if !proofs.answered.contains_key(address) && proofs.answered.len() >= PEER_PROOFS_KEPT {
            drop_oldest(&mut proofs.answered, now);
        }
        proofs.answered.insert(address.to_string(), now);
    }

    /// Drops what was known of a node that now asks not to be passed on.
    pub fn forget_peer_answered(&self, address: &str) {
        locked(&self.proofs).answered.remove(address);
    }

    /// Whether a node answered a call lately enough to be passed on.
    pub fn peer_has_answered(&self, address: &str, now: Moment) -> bool {
        locked(&self.proofs)
            .answered
            .get(address)
            .is_some_and(|at| now.since(*at) <= PEER_PROOF_LASTS)
    }

    /// What a node this one called answered with: a list that says it is
    /// not to be passed on, or any other.
    pub fn note_list_from(&self, address: &str, listed: &[String], now: Moment) {
        if list_asks_not_to_be_listed(listed) {
            self.forget_peer_answered(address);
        } else {
            self.note_peer_answered(address, now);
        }
    }

    /// The list this node gives a node that asks for others: the seeds, and
    /// the nodes it has heard from lately that have answered a call. A
    /// private node keeps no such list; it gives the seeds, under the mark
    /// that says it is not to be passed on itself.
    pub fn peers_to_pass_on(&self, heard_from: &[String], now: Moment) -> Vec<String> {
        let seeds = self.seed_gossip_addresses();
        if self.is_private() {
            let mut list = vec![LIST_PRIVATE_MARK.to_string()];
            list.extend(seeds);
            return list;
        }
        let mut others: Vec<String> = Vec::new();
        for address in heard_from {
            if !seeds.contains(address)
                && !others.contains(address)
                && self.peer_has_answered(address, now)
            {
                others.push(address.clone());
            }
        }
        // In a fixed order, so that the list does not depend on the order
        // the nodes heard from happen to be given in.
        others.sort();
        others.truncate(PEERS_PASSED_ON_AT_MOST);
        let mut list = seeds;
        list.extend(others);
        list
    }

    /// Decides whether a node that said hello is called now, to see whether
    /// it accepts connections. Only a node that does is passed on. The
    /// address is the one the hello really came from, at the network's
    /// port, so a stranger can have this node call nobody but the stranger.
    ///
    /// When the answer is a place, the caller makes the call and then lets
    /// the place go. `is_own` says whether an address is this node's own.
    pub fn consider_calling_back(
        &self,
        address: &str,
        is_own: impl FnOnce(&str) -> bool,
        now: Moment,
    ) -> Option<CallBackPlace> {
        if self.is_private() {
            return None; // a private node passes nobody on
        }
        let (host, _) = split_host_port(address)?;
        if self.is_seed_host(host) || is_own(address) {
            return None;
        }
        // A program on this same machine is not a node to pass on to the
        // world. (A node given one loopback address to live at is one of
        // several on a machine, and there they are called.)
        if parse_ip(host).is_some_and(is_loopback) && self.listen_host.is_empty() {
            return None;
        }
        // How lately it was called is kept by the name the limits on an
        // address are kept by, so that one owner of many IPv6 addresses is
        // called once in a while and not once for each of them.
        let key = address_key(host);
        let call_key = if key != host { key.as_str() } else { address };

        let mut proofs = locked(&self.proofs);
        if proofs
            .called
            .get(call_key)
            .is_some_and(|at| now.since(*at) < PEER_CALL_BACK_EVERY)
        {
            return None;
        }
        if proofs
            .answered
            .get(address)
            .is_some_and(|at| now.since(*at) < PEER_CALL_BACK_EVERY)
        {
            return None;
        }
        // Enough calls are under way; its next hello will do.
        if self
            .call_backs
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |under_way| {
                (under_way < PEER_CALL_BACKS_AT_ONCE).then_some(under_way + 1)
            })
            .is_err()
        {
            return None;
        }
        if !proofs.called.contains_key(call_key) && proofs.called.len() >= PEER_PROOFS_KEPT {
            drop_oldest(&mut proofs.called, now);
        }
        proofs.called.insert(call_key.to_string(), now);
        Some(CallBackPlace {
            under_way: self.call_backs.clone(),
        })
    }

    /// How many calls back are under way.
    pub fn calls_back_under_way(&self) -> usize {
        self.call_backs.load(Ordering::SeqCst)
    }

    // ----------------------------------------------------------------------
    // Whom a private node may call
    // ----------------------------------------------------------------------

    /// Starts the count of how long the seeds have been quiet. It is called
    /// when the node is about to ask its first node.
    pub fn count_seed_silence_from(&self, now: Moment) {
        self.last_seed_answer.store(now.unix(), Ordering::SeqCst);
    }

    /// Records an answer from a node this one called.
    pub fn note_answer_from(&self, address: &str, now: Moment) {
        if self.is_trusted_address(address) {
            self.last_seed_answer.store(now.unix(), Ordering::SeqCst);
        }
    }

    /// Whether no seed has answered for so long that a private node may
    /// connect to other nodes as well. The moment of the last answer is
    /// kept in whole seconds, as in the Go program.
    pub fn seeds_have_gone_quiet(&self, now: Moment) -> bool {
        let last = Moment::from_unix(self.last_seed_answer.load(Ordering::SeqCst));
        now.since(last) > PRIVATE_FALLBACK_AFTER
    }

    /// Whether an address (host and port, or a web address) is a seed's or
    /// one this node's owner named.
    pub fn is_trusted_address(&self, address: &str) -> bool {
        let address = text_trimmed(address);
        let host = host_of_address(address);
        if host.is_empty() {
            return false;
        }
        // A node-to-node address is trusted at the network's own ports, or
        // exactly as this node's owner wrote it. A list from a stranger can
        // name any port of a seed's machine.
        let off_port = !address.contains("://")
            && split_host_port(address).is_some_and(|(_, port)| {
                port != self.net.gossip_port.to_string() && port != self.net.sync_port.to_string()
            });
        // The seeds first: they are the usual answer.
        if !off_port && self.is_seed_host(&host) {
            return true;
        }
        locked(&self.owner_named).iter().any(|other| {
            if off_port {
                text_trimmed(other) == address
            } else {
                host_of_address(other) == host
            }
        })
    }

    /// Whether this node may open a connection to an address. A public node
    /// may call anyone. A private node calls the seeds and the nodes its
    /// owner named, unless the seeds have gone quiet. On a network with no
    /// seeds, where its owner named no node either, it calls whom it knows.
    pub fn may_call(&self, address: &str, now: Moment) -> bool {
        if !self.is_private() || !self.has_trusted_nodes() {
            return true;
        }
        self.is_trusted_address(address) || self.seeds_have_gone_quiet(now)
    }

    /// Leaves out the addresses a private node does not connect to.
    pub fn only_those_this_node_may_call(&self, addresses: &[String], now: Moment) -> Vec<String> {
        addresses
            .iter()
            .filter(|address| self.may_call(address, now))
            .cloned()
            .collect()
    }
}

/// A text without the blank space at its ends, as the Go program takes it.
fn text_trimmed(text: &str) -> &str {
    let kept = trimmed(text.as_bytes());
    // What is taken off is whole characters, so what is left is text.
    std::str::from_utf8(kept).unwrap_or(text)
}

/// Tells the owner when a private node begins to connect to other nodes
/// because the seeds have gone quiet, and when it stops.
#[derive(Debug, Default)]
pub struct PrivacyWatch {
    widened: bool,
}

impl PrivacyWatch {
    /// One look, which a node takes every [`PRIVACY_WATCH_EVERY`]. It gives
    /// the sentence to say, if there is one.
    pub fn look(&mut self, privacy: &Privacy, now: Moment) -> Option<String> {
        if !privacy.is_private() || !privacy.has_trusted_nodes() {
            return None;
        }
        let quiet = privacy.seeds_have_gone_quiet(now);
        if quiet && !self.widened {
            self.widened = true;
            return Some(said_seeds_quiet());
        }
        if !quiet && self.widened {
            self.widened = false;
            return Some(said_seeds_answer());
        }
        None
    }
}

/// The call a node makes to see whether another accepts connections.
type CallBack = Arc<dyn Fn(&str) + Send + Sync>;
/// Whether an address is this node's own.
type IsOwn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// What a node knows of the nodes around it, put together: whether it is
/// private, which nodes accept connections, and the nodes it remembers from
/// earlier runs.
///
/// Networking asks the rest of the node about other nodes through the
/// questions of `Node` in `chain.rs`. In a node these are the answers: each
/// question there has a function of the same name here, which reads the
/// clock and answers as the Go program does.
pub struct Neighbours {
    pub privacy: Privacy,
    pub known: Mutex<KnownNodes>,
    /// The nodes the owner listed in the settings file to ask and to keep
    /// connections to, in place of the seeds. With none listed, the seeds.
    static_seeds: Mutex<Vec<String>>,
    is_own: Mutex<IsOwn>,
    call_back: Mutex<CallBack>,
}

impl Neighbours {
    /// What a node knows when it starts. Until [`Neighbours::join`] is
    /// called, no address counts as this node's own and a call back does
    /// nothing.
    pub fn new(privacy: Privacy, known: KnownNodes) -> Self {
        Neighbours {
            static_seeds: Mutex::new(privacy.seed_gossip_addresses()),
            privacy,
            known: Mutex::new(known),
            is_own: Mutex::new(Arc::new(|_| false)),
            call_back: Mutex::new(Arc::new(|_| {})),
        }
    }

    /// Says how this node tells its own address, and how it calls a node
    /// back. (Tests put a call of their own here, as the Go tests do.)
    pub fn set_calls(&self, is_own: IsOwn, call_back: CallBack) {
        *locked(&self.is_own) = is_own;
        *locked(&self.call_back) = call_back;
    }

    /// Names the nodes the owner listed in the settings file, which stand
    /// in place of the seeds as the nodes to ask and to keep connections
    /// to. With none listed, they are the seeds again.
    pub fn set_static_seeds(&self, listed: Vec<String>) {
        *locked(&self.static_seeds) = if listed.is_empty() {
            self.privacy.seed_gossip_addresses()
        } else {
            listed
        };
    }

    /// Takes everything the owner named, in one go, so that the two places
    /// it is kept agree: the list in the settings file (none listed means
    /// the seeds), what was named with `--connect`, and the network's own
    /// further download addresses. Whom the node asks and keeps
    /// connections to is the first; whom it trusts is all three, in that
    /// order, as the Go program lists them.
    pub fn set_owner_lists(
        &self,
        in_settings_file: Vec<String>,
        connect: &[String],
        extra: &[String],
    ) {
        self.set_static_seeds(in_settings_file);
        let mut named = locked(&self.static_seeds).clone();
        named.extend(connect.iter().cloned());
        named.extend(extra.iter().cloned());
        self.privacy.set_owner_named(named);
    }

    /// Joins this to the networking of the node it belongs to: an address
    /// is this node's own when that networking says so, and a call back
    /// asks the node called which nodes it knows of.
    pub fn join<N: Node>(&self, mesh: &Arc<Mesh<N>>) {
        let (own, calls) = (Arc::downgrade(mesh), Arc::downgrade(mesh));
        self.set_calls(
            Arc::new(move |address| {
                own.upgrade().is_some_and(|mesh| {
                    let port = mesh.net.gossip_port;
                    mesh.own
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .is_own_gossip_address(address, port)
                })
            }),
            Arc::new(move |address| {
                if let Some(mesh) = calls.upgrade() {
                    mesh.ask_peer(address);
                }
            }),
        );
    }

    pub fn is_private(&self) -> bool {
        self.privacy.is_private()
    }

    pub fn may_call(&self, address: &str) -> bool {
        self.privacy.may_call(address, Moment::now())
    }

    pub fn hello(&self) -> String {
        self.privacy.peer_ping()
    }

    pub fn is_trusted_address(&self, address: &str) -> bool {
        self.privacy.is_trusted_address(address)
    }

    /// A node said hello from this address. If it is its turn, it is called
    /// back on a thread of its own, to see whether it accepts connections.
    pub fn consider_calling_back(&self, address: &str) {
        let is_own = locked(&self.is_own).clone();
        let place =
            self.privacy
                .consider_calling_back(address, |address| is_own(address), Moment::now());
        if let Some(place) = place {
            let call = locked(&self.call_back).clone();
            let address = address.to_string();
            std::thread::spawn(move || {
                call(&address);
                drop(place);
            });
        }
    }

    pub fn peers_to_pass_on(&self, heard_from: Vec<String>) -> Vec<String> {
        self.privacy.peers_to_pass_on(&heard_from, Moment::now())
    }

    pub fn note_answer_from(&self, address: &str) {
        self.privacy.note_answer_from(address, Moment::now());
    }

    pub fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.privacy.note_list_from(address, listed, Moment::now());
    }

    pub fn remember_reachable_peer(&self, address: &str) {
        locked(&self.known).remember_reachable(address, Moment::now());
    }

    pub fn forget_cached_peer(&self, address: &str) {
        locked(&self.known).forget(address);
    }

    /// The seeds and the nodes remembered from earlier runs, without this
    /// node itself: whom a node asks for other nodes, and whom it keeps a
    /// connection open to.
    pub fn seeds_and_known(&self) -> Vec<String> {
        let is_own = locked(&self.is_own).clone();
        let first = locked(&self.static_seeds).clone();
        locked(&self.known).seeds_and_known(&first, |address| is_own(address))
    }
}
