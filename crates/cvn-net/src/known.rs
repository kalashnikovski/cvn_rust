//! The nodes a node knows of.
//!
//! A node used to know only the built-in seed addresses when it started. If
//! the seeds were offline it could not find the network, even though it had
//! been talking to other reachable nodes an hour earlier.
//!
//! So every node this node has itself called and had a correctly signed
//! answer from is remembered in a file. On the next start those nodes are
//! tried alongside the seeds. Addresses merely mentioned by other nodes are
//! not saved until this node has reached them itself, so nobody can fill
//! the file with junk.
//!
//! This is a port of `peer_cache.go`, and of the reading of a list of nodes
//! that another node sent (`decodePeerList` in `decode_limits.go`). The Go
//! program keeps the list in a shared variable and reads the clock itself.
//! Here it is one value, and the moment is handed in. Starting the work
//! that writes the file every thirty seconds is the node's, and is not
//! here. Neither is reading the owner's own list of nodes from
//! `miner_config.json`: whoever calls is handed the list.

use std::collections::{HashMap, HashSet};
use std::fmt;

use cvn_core::json;

use crate::hosts::{
    host_of_address, ip_text, join_host_port, normalize_peer_address, parse_ip, split_host_port,
};
use crate::moment::{HOUR, Moment, SECOND, Span};
use crate::standing::write_whole;

/// How many nodes are remembered.
pub const KNOWN_NODES_KEPT: usize = 100;
/// How long a node that was not reached again is remembered.
pub const KNOWN_NODE_KEPT_FOR: Span = 30 * 24 * HOUR;
/// How often the file is written, if anything has changed.
pub const KNOWN_NODES_SAVED_EVERY: Span = 30 * SECOND;
/// How many remembered nodes are asked for blocks.
pub const KNOWN_NODES_ASKED_FOR_BLOCKS: usize = 5;
/// How many nodes a node keeps on its list of nodes heard from.
pub const NODES_HEARD_FROM_KEPT: usize = 200;
/// The longest list of nodes read from another node.
pub const PEER_LIST_ITEMS_AT_MOST: usize = 2 * NODES_HEARD_FROM_KEPT;
/// How many connections one address may hold.
pub const CONNECTIONS_FOR_ONE_ADDRESS: usize = 2;

/// What the person at the screen is told. The sentences are the Go
/// program's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The file cannot be read.
    Unreadable { path: String },
    /// So many nodes were read from the file.
    Loaded { count: usize, path: String },
}

impl fmt::Display for Said {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Said::Unreadable { path } => write!(
                f,
                "⚠️ [PEER CACHE] {path} is unreadable; starting with seeds only."
            ),
            Said::Loaded { count, path } => {
                write!(f, "📒 [PEER CACHE] Loaded {count} known peers from {path}.")
            }
        }
    }
}

/// Why a list of nodes that another node sent was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PeerListError {
    #[error("more list items than a valid one can hold")]
    TooMany,
    #[error("the list of nodes cannot be read: {0}")]
    NotAList(#[from] json::JsonError),
}

/// Reads a list of nodes another node sent, refusing a list longer than any
/// node sends.
pub fn read_peer_list(data: &[u8]) -> Result<Vec<String>, PeerListError> {
    if cvn_core::wire::list_items(data) > PEER_LIST_ITEMS_AT_MOST {
        return Err(PeerListError::TooMany);
    }
    Ok(json::read_text_list(data)?)
}

/// The nodes this node has reached, with when it last reached each, in
/// seconds since 1970.
#[derive(Debug, Default)]
pub struct KnownNodes {
    last_seen: HashMap<String, i64>,
    to_write: bool,
}

impl KnownNodes {
    /// Nobody known.
    pub fn new() -> Self {
        KnownNodes::default()
    }

    /// Whether the file no longer says what the list holds.
    pub fn to_write(&self) -> bool {
        self.to_write
    }

    /// Notes that the file is to be written, or has been.
    pub fn set_to_write(&mut self, to_write: bool) {
        self.to_write = to_write;
    }

    /// How many nodes are known.
    pub fn len(&self) -> usize {
        self.last_seen.len()
    }

    /// Whether nobody is known.
    pub fn is_empty(&self) -> bool {
        self.last_seen.is_empty()
    }

    /// Puts a node straight into the list, as it is written. For a test.
    pub fn set_last_seen(&mut self, address: &str, unix_seconds: i64) {
        self.last_seen.insert(address.to_string(), unix_seconds);
    }

    /// The nodes with when each was last reached: the most lately reached
    /// first, and those reached at the same moment in the order of their
    /// addresses.
    pub fn sorted(&self) -> Vec<(&str, i64)> {
        let mut ordered: Vec<(&str, i64)> = self
            .last_seen
            .iter()
            .map(|(address, last_seen)| (address.as_str(), *last_seen))
            .collect();
        ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        ordered
    }

    /// The remembered nodes, most lately reached first.
    pub fn addresses(&self) -> Vec<String> {
        self.sorted()
            .into_iter()
            .map(|(address, _)| address.to_string())
            .collect()
    }

    /// Lets go of the nodes reached longest ago, beyond how many are kept.
    fn trim(&mut self) {
        if self.last_seen.len() <= KNOWN_NODES_KEPT {
            return;
        }
        let beyond: Vec<String> = self
            .sorted()
            .into_iter()
            .skip(KNOWN_NODES_KEPT)
            .map(|(address, _)| address.to_string())
            .collect();
        for address in beyond {
            self.last_seen.remove(&address);
        }
    }

    /// Takes the nodes out of the text of the file, or says the text is not
    /// a list of nodes. An address that is not usable is passed over, and
    /// so is a node dated more than an hour ahead of the clock or not
    /// reached for thirty days.
    pub fn take(&mut self, text: &[u8], now: Moment) -> Result<(), json::JsonError> {
        let stored = json::read_text_and_number_records(text, "address", "last_seen")?;
        for (address, last_seen) in stored {
            let address = normalize_peer_address(&address);
            if address.is_empty() || last_seen > now.unix().wrapping_add(3600) {
                continue;
            }
            if now.since(Moment::from_unix(last_seen)) > KNOWN_NODE_KEPT_FOR {
                continue;
            }
            // Go: `loadPeerCache` writes each entry over the last, so of
            // one node named more than once, written different ways, the
            // last entry in the file is kept, also when it is the older.
            // That is mended here: the one with the newest moment is kept
            // (number 39 in `PARITY.md`).
            let kept = self.last_seen.entry(address).or_insert(last_seen);
            *kept = (*kept).max(last_seen);
        }
        self.trim();
        Ok(())
    }

    /// Reads the file into the list, and gives what the owner is told, if
    /// anything.
    pub fn load(&mut self, path: &str, now: Moment) -> Option<Said> {
        let text = std::fs::read(path).ok()?;
        if self.take(&text, now).is_err() {
            return Some(Said::Unreadable {
                path: path.to_string(),
            });
        }
        (!self.is_empty()).then(|| Said::Loaded {
            count: self.len(),
            path: path.to_string(),
        })
    }

    /// Records a node this node called and had a correctly signed answer
    /// from.
    pub fn remember_reachable(&mut self, address: &str, now: Moment) {
        let address = normalize_peer_address(address);
        if address.is_empty() {
            return;
        }
        let now = now.unix();
        // Writing the file again for every ping would be wasteful; a node's
        // moment only needs refreshing now and then.
        let stale = self
            .last_seen
            .get(&address)
            .is_none_or(|previous| now.wrapping_sub(*previous) > 600);
        if stale {
            self.last_seen.insert(address, now);
            self.to_write = true;
            self.trim();
        }
    }

    /// Forgets a node.
    pub fn forget(&mut self, address: &str) {
        if self
            .last_seen
            .remove(&normalize_peer_address(address))
            .is_some()
        {
            self.to_write = true;
        }
    }

    /// The list as the file holds it.
    pub fn text(&self) -> String {
        crate::standing::records_text(&self.sorted(), "last_seen")
    }

    /// The list as the file is to hold it, if it has changed since it was
    /// last asked for or written. Whoever asks writes it, with the list
    /// let go meanwhile (Go: `savePeerCacheIfDirty`, which copies the list
    /// and then writes).
    pub fn text_to_write(&mut self) -> Option<String> {
        if !self.to_write {
            return None;
        }
        self.to_write = false;
        Some(self.text())
    }

    /// Writes the file if the list has changed since it was last written.
    pub fn save_if_changed(&mut self, path: &str) {
        if !self.to_write {
            return;
        }
        self.to_write = false;
        write_whole(path, &self.text());
    }

    /// The addresses to ask for blocks ("http://host:port" on the network's
    /// port for that) of the most lately reached nodes, leaving out any
    /// host already in `already_listed`. `may_call` says whether this node
    /// may call an address: a private node asks nothing of a node that is
    /// not a seed.
    ///
    /// Go: `cachedPeerHTTPGateways` leaves a host out by looking for
    /// `//host:` in each listed address. An IPv6 host stands in square
    /// brackets there, so it is never found and is asked again; and a node
    /// remembered under two ports is asked twice. That is mended here: the
    /// hosts themselves are compared, read out of each address, and each
    /// host is asked once (number 38 in `PARITY.md`).
    pub fn http_gateways(
        &self,
        already_listed: &[String],
        sync_port: u16,
        may_call: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        // The hosts not to ask: those listed already, and then those this
        // list has come to hold. A host that is a number is kept as the
        // number, so that it is found however it was written.
        let as_asked = |host: &str| parse_ip(host).map_or_else(|| host.to_string(), ip_text);
        let mut asked: HashSet<String> = already_listed
            .iter()
            .map(|listed| as_asked(&host_of_address(listed)))
            .collect();
        let mut gateways = Vec::new();
        for address in self.addresses() {
            let Some((host, _)) = split_host_port(&address) else {
                continue;
            };
            if !may_call(&address) {
                continue;
            }
            if !asked.insert(as_asked(host)) {
                continue;
            }
            gateways.push(sync_url(host, sync_port));
            if gateways.len() >= KNOWN_NODES_ASKED_FOR_BLOCKS {
                break;
            }
        }
        gateways
    }

    /// Whom a node calls first: `seeds` (the network's, or the owner's own
    /// list) and then the remembered nodes, each once. `is_own` says whether
    /// an address is this node itself: every seed is given the list of all
    /// the seeds, and a node is not another node to itself.
    pub fn seeds_and_known(&self, seeds: &[String], is_own: impl Fn(&str) -> bool) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut combined = Vec::new();
        for address in seeds.iter().cloned().chain(self.addresses()) {
            let address = address.trim();
            if address.is_empty() || seen.contains(address) || is_own(address) {
                continue;
            }
            seen.insert(address.to_string());
            combined.push(address.to_string());
        }
        combined
    }
}

/// The address blocks are downloaded from on a host.
pub fn sync_url(host: &str, sync_port: u16) -> String {
    format!("http://{}", join_host_port(host, &sync_port.to_string()))
}

/// The address other nodes call a host on.
pub fn gossip_address(host: &str, gossip_port: u16) -> String {
    join_host_port(host, &gossip_port.to_string())
}
