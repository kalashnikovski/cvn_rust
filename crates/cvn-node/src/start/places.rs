//! The network a program runs on, with what a node needs of it beyond the
//! rules and the networking: its ports for the pages and for mining work,
//! and the names of its files.
//!
//! The rules of a network are in `cvn_core::network` and the settings of
//! its networking in `cvn_net::params`. The Go program keeps all three in
//! one record (`ChainParams`); what is here is the rest of that record.

use cvn_core::network::{Anchor, Network};
use cvn_net::params::NetParams;

use super::chosen::{Getenv, atoi_as_go};

/// What a node needs of its network beyond the rules and the networking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The network in a sentence, shown when the program starts.
    pub description: String,
    /// The port the pages are served on when the usual one cannot be had,
    /// on Windows (Go: `SyncFallbackPort`).
    pub sync_fallback_port: u16,
    /// The port a node tells its own state on (Go: `StatusPort`).
    pub status_port: u16,
    /// The port mining work is handed out on (Go: `StratumPort`).
    pub stratum_port: i64,
    /// The chain file (Go: `DatabaseFile`).
    pub database_file: String,
    /// The file of nodes remembered from earlier runs (Go:
    /// `PeerCacheFile`).
    pub peer_cache_file: String,
    /// The one address of this machine the node listens at and calls
    /// from, when the network names one (Go: `ListenHost`). No published
    /// network does.
    pub listen_host: String,
    /// The network's further download addresses (Go: `ExtraSyncURLs`). No
    /// network has any.
    pub extra_sync_urls: Vec<String>,
}

/// A network as a program runs on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub network: Network,
    pub net: NetParams,
    pub places: Places,
}

impl Places {
    fn devnet() -> Self {
        Places {
            description: "Development network, for building and rehearsing the launch rules; may be wiped at any time".to_string(),
            sync_fallback_port: 29091,
            status_port: 28082,
            stratum_port: 28083,
            database_file: "cvn_devnet.db".to_string(),
            peer_cache_file: "peers_devnet.json".to_string(),
            listen_host: String::new(),
            extra_sync_urls: Vec::new(),
        }
    }

    fn cvn_testnet() -> Self {
        Places {
            description:
                "CVN Testnet: the public test network of the launch rules. Its coins have no value"
                    .to_string(),
            sync_fallback_port: 19091,
            status_port: 18082,
            stratum_port: 18083,
            database_file: "cvn_testnet.db".to_string(),
            peer_cache_file: "peers_testnet.json".to_string(),
            listen_host: String::new(),
            extra_sync_urls: Vec::new(),
        }
    }
}

/// A whole number above nought in the environment, or nothing.
fn above_nought(getenv: Getenv, name: &str) -> Option<i64> {
    atoi_as_go(&getenv(name)).filter(|&number| number > 0)
}

/// Lets a developer shorten the sweep interval and the vault's payout
/// period on the development network, and start it from a Bitcoin block as
/// a launch network starts (Go: `applyDevnetOverrides`):
///
/// - `CVN_DEVNET_SWEEP_BLOCKS=30` sweeps a coin after 30 blocks;
/// - `CVN_DEVNET_VAULT_BLOCKS=100` pays out 1/100 of the vault per block;
/// - `CVN_DEVNET_ANCHOR_HEIGHT=N` starts from Bitcoin block N.
///
/// Every node on a development network must use the same values. No other
/// network reads these.
fn apply_devnet_overrides(network: &mut Network, getenv: Getenv) {
    if let Some(blocks) = above_nought(getenv, "CVN_DEVNET_SWEEP_BLOCKS") {
        network.economics.sweep_interval_blocks = blocks;
    }
    if let Some(blocks) = above_nought(getenv, "CVN_DEVNET_VAULT_BLOCKS") {
        network.economics.vault_payout_blocks = blocks;
    }
    if let Some(height) = above_nought(getenv, "CVN_DEVNET_ANCHOR_HEIGHT") {
        network.anchor = Anchor {
            bitcoin_height: height,
            ..Anchor::default()
        };
        network.genesis_timestamp = 0;
    }
}

/// Switches to the network of this name, as a person gives it (Go:
/// `SelectNetwork`). With no name given it is the CVN Testnet. What comes
/// back otherwise is what the person is told.
pub fn select_network(name: &str, getenv: Getenv) -> Result<Chosen, String> {
    let mut network = Network::named(name).map_err(|unknown| unknown.to_string())?;
    let places = if network.name == "devnet" {
        apply_devnet_overrides(&mut network, getenv);
        Places::devnet()
    } else {
        Places::cvn_testnet()
    };
    let net = NetParams::named(&network.name).map_err(|unknown| unknown.to_string())?;
    Ok(Chosen {
        network,
        net,
        places,
    })
}

impl Chosen {
    /// What the owner is told when the pool's address names a port this
    /// network keeps for something else, or nothing when it does not.
    ///
    /// A pool shows its page on one port and hands out work on another,
    /// and a miner sent to the wrong one knocks there for ever. The Go
    /// program takes any port. `target` is the address as
    /// [`super::chosen::pool_mine_target`] gives it, host and port.
    pub fn no_mining_port(&self, target: &str) -> Option<String> {
        let (host, port) = cvn_net::hosts::split_host_port(target)?;
        let port: u16 = port.parse().ok()?;
        let name = &self.network.name;
        let kept_for = if port == self.net.sync_port || port == self.places.sync_fallback_port {
            format!("where a pool on {name} shows its page")
        } else if port == self.net.gossip_port {
            format!("where nodes on {name} pass blocks to each other")
        } else if port == self.places.status_port {
            format!("where a node on {name} tells its own state")
        } else {
            return None;
        };
        let usual = self.places.stratum_port;
        if i64::from(port) == usual {
            return None;
        }
        let instead = cvn_net::hosts::join_host_port(host, &usual.to_string());
        Some(format!(
            "{target} is {kept_for}, and no mining work is handed out there. A pool on {name} hands out work on port {usual} unless its page names another: give {instead}, or the address without a port"
        ))
    }
}

/// Where this node listens for a port (Go: `listenAddress`).
pub fn listen_address(listen_host: &str, port: u16) -> String {
    if listen_host.contains(':') {
        format!("[{listen_host}]:{port}")
    } else {
        format!("{listen_host}:{port}")
    }
}

/// What identifies a network's starting point, so that anyone can check it
/// for themselves (Go: `ShowGenesis`). One line to an entry.
pub fn genesis_shown(chosen: &Chosen) -> Vec<String> {
    const RULE: &str = "====================================================================";
    let network = &chosen.network;
    let anchor = &network.anchor;
    let mut lines = vec![
        RULE.to_string(),
        format!(" CVN network: {}", network.name),
        format!(" {}", chosen.places.description),
        RULE.to_string(),
    ];
    if anchor.is_required() {
        lines.push(format!(
            " Anchored to Bitcoin block: {}",
            anchor.bitcoin_height
        ));
        lines.push(format!(
            " That block's hash:         {}",
            anchor.bitcoin_hash
        ));
        lines.push(format!(
            " That block's header:       {}",
            anchor.bitcoin_header
        ));
        lines.push(" To check it yourself, look up that block on any Bitcoin block".to_string());
        lines.push(
            " explorer and compare the hash and the time. This network's genesis".to_string(),
        );
        lines.push(
            " block could not have been built before that Bitcoin block was mined.".to_string(),
        );
    } else if !anchor.placeholder.is_empty() {
        lines.push(format!(" No anchor: {}", anchor.placeholder));
    } else {
        lines.push(" No anchor.".to_string());
    }
    let genesis = network.genesis_block();
    lines.push("--------------------------------------------------------------------".to_string());
    lines.push(format!(" Genesis block identifier: {}", genesis.hash));
    lines.push(format!(
        " Genesis block date:       {} (seconds since 1 January 1970, UTC)",
        genesis.timestamp
    ));
    if anchor.is_required() {
        lines.push(
            "                           (the Bitcoin block's own time, less two hours)".to_string(),
        );
    }
    let pays = genesis
        .transactions
        .first()
        .and_then(|reward| reward.outputs.first())
        .map_or(0, |output| output.amount.units());
    lines.push(format!(
        " Genesis block pays:       {} CVN",
        cvn_core::amount::format_units(pays)
    ));
    let statement = network.genesis_statement();
    if !statement.is_empty() {
        lines.push(format!(" Written in its header:    {statement}"));
    }
    lines.push(RULE.to_string());
    lines
}
