//! Which proxy a web address is asked through.
//!
//! The Go program asks block explorers with Go's own web client, which
//! reads `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` from the environment
//! (`http.ProxyFromEnvironment`). An owner who sends a node's web requests
//! through a proxy, to keep the node's address from the explorers for one,
//! relies on that. This is the same rule, held to Go's own answers in
//! `vectors/proxy.json`.
//!
//! It is used for the explorers only. What nodes ask of each other over
//! HTTP goes through no proxy in the Rust program (see `PARITY.md`).

use std::net::IpAddr;

use crate::hosts::{split_host_port, web_address};

/// What the environment says about proxies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxySettings {
    /// `HTTP_PROXY`: the proxy for addresses that begin `http://`.
    pub http: String,
    /// `HTTPS_PROXY`: the proxy for addresses that begin `https://`.
    pub https: String,
    /// `NO_PROXY`: the hosts that are asked straight, with commas between.
    pub no_proxy: String,
}

/// One entry of `NO_PROXY`.
enum Passed {
    /// An address, with the port it is for if one was written.
    Address(IpAddr, String),
    /// A network: an address and how many of its leading bits count.
    Network(IpAddr, u32),
    /// A name as it ends, with a dot before it; whether the bare name is
    /// meant too; and the port it is for if one was written.
    Name(String, bool, String),
}

impl ProxySettings {
    /// Reads the environment as Go's library does: of the name in capitals
    /// and the name in small letters, the first that is not empty.
    pub fn from_environment() -> Self {
        let first = |names: [&str; 2]| {
            names
                .iter()
                .filter_map(|name| std::env::var(name).ok())
                .find(|value| !value.is_empty())
                .unwrap_or_default()
        };
        ProxySettings {
            http: first(["HTTP_PROXY", "http_proxy"]),
            https: first(["HTTPS_PROXY", "https_proxy"]),
            no_proxy: first(["NO_PROXY", "no_proxy"]),
        }
    }

    /// The proxy a web address is asked through, as Go's library writes it,
    /// or nothing when it is asked straight.
    pub fn proxy_for(&self, address: &str) -> Option<String> {
        let (scheme, _) = address.split_once("://")?;
        let (proxy, default_port) = match scheme.to_ascii_lowercase().as_str() {
            "https" => (&self.https, "443"),
            "http" => (&self.http, "80"),
            _ => return None,
        };
        if proxy.is_empty() {
            return None;
        }
        let parts = web_address(address)?;
        let port = if parts.port.is_empty() {
            default_port
        } else {
            parts.port.as_str()
        };
        self.uses_proxy(&parts.hostname, port)
            .then(|| proxy_as_go_writes_it(proxy))
    }

    /// Whether a host is asked through the proxy at all (Go: `useProxy`).
    /// This machine never is.
    fn uses_proxy(&self, host: &str, port: &str) -> bool {
        if host == "localhost" {
            return false;
        }
        let ip = host.parse::<IpAddr>().ok();
        if ip.is_some_and(|ip| ip.is_loopback()) {
            return false;
        }
        let host = host.trim().to_lowercase();
        let Some(passed) = self.passed() else {
            // A star among the entries: nothing goes through the proxy.
            return false;
        };
        !passed.iter().any(|entry| match entry {
            Passed::Address(address, for_port) => {
                ip == Some(*address) && (for_port.is_empty() || for_port == port)
            }
            Passed::Network(network, bits) => ip.is_some_and(|ip| within(ip, *network, *bits)),
            // Names are looked at for a host written as an address too, as
            // Go's library looks at them.
            Passed::Name(ending, bare_too, for_port) => {
                (host.ends_with(ending.as_str()) || (*bare_too && host == ending[1..]))
                    && (for_port.is_empty() || for_port == port)
            }
        })
    }

    /// The entries of `NO_PROXY`. Nothing at all if one of them is a star.
    fn passed(&self) -> Option<Vec<Passed>> {
        let mut passed = Vec::new();
        for entry in self.no_proxy.split(',') {
            let entry = entry.trim().to_lowercase();
            if entry.is_empty() {
                continue;
            }
            if entry == "*" {
                return None;
            }
            if let Some(network) = network_of(&entry) {
                passed.push(network);
                continue;
            }
            let (mut host, mut port) = (entry.as_str(), "");
            if let Some((with_host, with_port)) = split_host_port(&entry) {
                if with_host.is_empty() {
                    continue;
                }
                (host, port) = (with_host, with_port);
                if host.starts_with('[') && host.ends_with(']') {
                    host = &host[1..host.len() - 1];
                }
            }
            if let Ok(address) = host.parse::<IpAddr>() {
                passed.push(Passed::Address(address, port.to_string()));
                continue;
            }
            if host.is_empty() {
                continue;
            }
            // "name" stands for the name and everything under it, ".name"
            // and "*.name" for what is under it only.
            let host = match host.strip_prefix("*.") {
                Some(rest) => format!(".{rest}"),
                None => host.to_string(),
            };
            let (ending, bare_too) = if host.starts_with('.') {
                (host, false)
            } else {
                (format!(".{host}"), true)
            };
            passed.push(Passed::Name(ending, bare_too, port.to_string()));
        }
        Some(passed)
    }
}

/// An entry written as a network, "address/bits".
fn network_of(entry: &str) -> Option<Passed> {
    let (address, bits) = entry.split_once('/')?;
    let address = address.parse::<IpAddr>().ok()?;
    if bits.is_empty() || !bits.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let bits: u32 = bits.parse().ok()?;
    let most = if address.is_ipv4() { 32 } else { 128 };
    (bits <= most).then_some(Passed::Network(address, bits))
}

/// Whether an address lies in a network.
fn within(address: IpAddr, network: IpAddr, bits: u32) -> bool {
    let (address, network): (Vec<u8>, Vec<u8>) = match (address, network) {
        (IpAddr::V4(address), IpAddr::V4(network)) => {
            (address.octets().to_vec(), network.octets().to_vec())
        }
        (IpAddr::V6(address), IpAddr::V6(network)) => {
            (address.octets().to_vec(), network.octets().to_vec())
        }
        _ => return false,
    };
    let whole = (bits / 8) as usize;
    if address[..whole] != network[..whole] {
        return false;
    }
    let rest = bits % 8;
    if rest == 0 {
        return true;
    }
    let mask = 0xffu8 << (8 - rest);
    address[whole] & mask == network[whole] & mask
}

/// A proxy as Go's library writes it: one that names no scheme, or no host,
/// has `http://` put before it.
fn proxy_as_go_writes_it(proxy: &str) -> String {
    let whole = proxy.split_once("://").is_some_and(|(scheme, rest)| {
        let mut letters = scheme.bytes();
        letters
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
            && !rest.split(['/', '?', '#']).next().unwrap_or("").is_empty()
    });
    if whole {
        proxy.to_string()
    } else {
        format!("http://{proxy}")
    }
}
