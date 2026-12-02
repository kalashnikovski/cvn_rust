//! The settings of a network that only the networking reads.
//!
//! The rules of a network (its first block, its figures, its difficulty) are
//! in `cvn_core::network`. What is here decides nothing about any block: the
//! key messages are signed with, and the ports nodes call each other on.
//! Nodes of different networks sign with different keys and listen on
//! different ports, so that one never takes the other's messages for its
//! own.

/// What a node needs to know to talk to the other nodes of its network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetParams {
    /// The network's name, as `cvn_core::network::Network` has it.
    pub name: String,
    /// The key every message between nodes is signed with. It is not a
    /// secret.
    pub auth_key: String,
    /// The port blocks and transfers travel on between nodes.
    pub gossip_port: u16,
    /// The port blocks are downloaded from, and wallets and explorers ask.
    pub sync_port: u16,
    /// The always-on nodes a new node contacts first.
    pub seed_hosts: Vec<String>,
}

/// The always-on nodes of the public networks. They keep the chain and pass
/// blocks on, and none of them mines: a seed is the best-connected place on
/// the network to mine from, and nobody should have that. They are spread
/// over several regions so that no single outage takes them all away and so
/// that a miner anywhere has one nearby.
pub const PUBLIC_SEED_HOSTS: [&str; 6] = [
    "207.148.67.11",  // Singapore
    "64.177.44.185",  // Atlanta, United States
    "149.28.69.173",  // Los Angeles, United States
    "149.248.54.9",   // Toronto, Canada
    "95.179.179.191", // Amsterdam, Netherlands
    "65.20.67.25",    // Mumbai, India
];

/// No network has this name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("there is no network called {0:?}")]
pub struct UnknownNetwork(pub String);

impl NetParams {
    /// The development network.
    pub fn devnet() -> Self {
        NetParams {
            name: "devnet".to_string(),
            auth_key: "CVN_DEVNET_NODE_MESSAGE_KEY_NOT_FOR_REAL_VALUE_2026".to_string(),
            gossip_port: 28080,
            sync_port: 28081,
            // The development network has no seeds of its own in the
            // program. Whoever runs one names its nodes when starting it.
            seed_hosts: Vec::new(),
        }
    }

    /// The CVN Testnet.
    pub fn cvn_testnet() -> Self {
        NetParams {
            name: "cvn_testnet".to_string(),
            auth_key: "CVN_TESTNET_NODE_MESSAGE_KEY_COINS_HAVE_NO_VALUE_2026".to_string(),
            gossip_port: 18080,
            sync_port: 18081,
            seed_hosts: PUBLIC_SEED_HOSTS
                .iter()
                .map(|host| host.to_string())
                .collect(),
        }
    }

    /// The settings of the network with this name.
    pub fn named(name: &str) -> Result<Self, UnknownNetwork> {
        match name {
            "devnet" => Ok(NetParams::devnet()),
            "cvn_testnet" => Ok(NetParams::cvn_testnet()),
            other => Err(UnknownNetwork(other.to_string())),
        }
    }
}
