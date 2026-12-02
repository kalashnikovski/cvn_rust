//! This machine's own addresses.
//!
//! A node is often given a list of nodes that includes itself: every seed
//! is started with the same list of all the seeds, and nodes pass on lists
//! of the nodes they know. A node that does not recognise its own address
//! treats itself as another node: it asks itself for nodes, sends itself
//! every block, lists itself for others, and from time to time drops itself
//! for being silent. None of that does harm, and all of it is wasted.
//!
//! So a node keeps a note of the addresses that are its own: the addresses
//! of its network interfaces (on a server that is its public address), and
//! the public address its router reports when the node sits behind one.
//!
//! This is a port of `own_address.go`. The Go program reads the interfaces
//! the first time it is asked; here the node asks for them to be read when
//! it starts (`note_interface_addresses`).

use std::collections::HashSet;
use std::net::IpAddr;

use crate::hosts::{
    ip_text, is_loopback, is_unspecified, parse_ip, split_host_port, unmapped, web_address,
};

/// The addresses this machine answers to.
#[derive(Debug, Default)]
pub struct OwnHosts {
    names: HashSet<String>,
    /// The one address a node was given to live at, if it was given one.
    listen_host: String,
}

impl OwnHosts {
    /// Nothing noted. `listen_host` is the one address the node was given
    /// to live at, or an empty text.
    pub fn new(listen_host: &str) -> Self {
        OwnHosts {
            names: HashSet::new(),
            listen_host: listen_host.to_string(),
        }
    }

    /// The names kept, in order.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.names.iter().cloned().collect();
        names.sort();
        names
    }

    /// Records an address as this machine's own. The loopback address is
    /// not recorded, nor the address that means none.
    pub fn note(&mut self, host: &str) {
        if let Some(ip) = parse_ip(host)
            && !is_loopback(ip)
            && !is_unspecified(ip)
        {
            self.names.insert(ip_text(ip));
        }
    }

    /// Records the addresses of this machine's network interfaces.
    pub fn note_interface_addresses(&mut self) {
        for interface in netdev::get_interfaces() {
            for net in interface.ipv4 {
                self.note(&net.addr().to_string());
            }
            for net in interface.ipv6 {
                self.note(&net.addr().to_string());
            }
        }
    }

    /// Whether an address is one of this machine's own. The loopback
    /// address is not counted: other programs on the same machine, and the
    /// tests, are reached through it.
    pub fn is_own_host(&self, host: &str) -> bool {
        let Some(ip) = parse_ip(host) else {
            return false;
        };
        // A node given one address to live at knows that address as its
        // own.
        if !self.listen_host.is_empty()
            && parse_ip(&self.listen_host).is_some_and(|given| same(given, ip))
        {
            return true;
        }
        self.names.contains(&ip_text(ip))
    }

    /// Whether "host:port" is this node itself: one of this machine's
    /// addresses, on the port this node listens on for other nodes.
    pub fn is_own_gossip_address(&self, address: &str, gossip_port: u16) -> bool {
        split_host_port(address)
            .is_some_and(|(host, port)| port == gossip_port.to_string() && self.is_own_host(host))
    }

    /// Whether an address blocks are downloaded from ("http://host:port")
    /// is this node itself.
    pub fn is_own_sync_url(&self, endpoint: &str, sync_port: u16) -> bool {
        web_address(endpoint).is_some_and(|parts| {
            parts.port == sync_port.to_string() && self.is_own_host(&parts.hostname)
        })
    }
}

/// Whether two addresses are one, however each is written.
fn same(a: IpAddr, b: IpAddr) -> bool {
    unmapped(a) == unmapped(b)
}
