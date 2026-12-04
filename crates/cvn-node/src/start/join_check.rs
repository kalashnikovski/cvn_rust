//! Joining a network that is already running (Go: `join_check.go`).
//!
//! A node that has no blocks and cannot reach the machines it was told of
//! must not start mining. If the internet is down, the seeds mistyped, or
//! the program started for a different first block, it would begin a chain
//! of its own and say nothing, and every coin mined on it would exist
//! nowhere else.
//!
//! So a node that mines, and that has been told of other nodes, asks them
//! for their first block before it does anything else:
//!
//! - one of them has this node's first block: carry on;
//! - some answer and none has it: they are another chain. The program
//!   stops and says so, whatever height this node is at;
//! - none answers and this node has no blocks yet: it waits and keeps
//!   asking, and does not mine;
//! - none answers and this node has blocks: carry on. The node has been on
//!   the network before, and the readiness check holds it back while it
//!   cannot confirm it is up to date.
//!
//! `--start-alone` skips all of it, for whoever means to mine the first
//! blocks of a network before its other machines are up. A node that does
//! not mine is not asked: it cannot start a chain.

use std::collections::HashSet;
use std::time::Duration;

use cvn_core::network::Network;

/// How long a waiting node leaves between rounds of asking (Go:
/// `joinRetryEvery`).
pub const JOIN_RETRY_EVERY: Duration = Duration::from_secs(10);

/// What a node does about the answers it got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Go,
    Wait,
    Refuse,
}

/// The rule itself, kept free of the network (Go: `decideJoin`).
pub fn decide_join(our_height: i64, agree: usize, differ: usize) -> Join {
    if agree > 0 {
        Join::Go
    } else if differ > 0 {
        Join::Refuse
    } else if our_height == 0 {
        Join::Wait
    } else {
        Join::Go
    }
}

/// The seeds and the nodes the owner named, then every other node this one
/// knows of, each once (Go: `nodesToAskBeforeJoining`). `tiers` is whom a
/// node asks when it catches up, the trusted first.
pub fn nodes_to_ask_before_joining(tiers: &[Vec<String>]) -> (Vec<String>, Vec<String>) {
    let (mut named, mut others) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for (place, tier) in tiers.iter().enumerate() {
        for source in tier {
            if !seen.insert(source.clone()) {
                continue;
            }
            if place == 0 {
                named.push(source.clone());
            } else {
                others.push(source.clone());
            }
        }
    }
    (named, others)
}

/// Asks each node for its first block, all at once, and counts how many
/// have ours and how many have another; it remembers one that differs
/// (Go: `compareFirstBlocks`). `first_block_of` gives nothing for a node
/// that did not answer.
///
/// The Go program remembers whichever differing answer came in last; here
/// it is the last in the order the nodes were given. It is only shown.
pub fn compare_first_blocks(
    sources: &[String],
    ours: &str,
    first_block_of: &(dyn Fn(&str) -> Option<String> + Sync),
) -> (usize, usize, String) {
    let answers: Vec<Option<String>> = std::thread::scope(|scope| {
        let asked: Vec<_> = sources
            .iter()
            .map(|source| scope.spawn(move || first_block_of(source)))
            .collect();
        asked
            .into_iter()
            .map(|answer| answer.join().unwrap_or(None))
            .collect()
    });
    let (mut agree, mut differ, mut theirs) = (0, 0, String::new());
    for hash in answers.into_iter().flatten() {
        if hash == ours {
            agree += 1;
        } else {
            differ += 1;
            theirs = hash;
        }
    }
    (agree, differ, theirs)
}

/// The nodes as a person names them: without `http://` and without the
/// network's own download port (Go: `hostsOf`).
pub fn hosts_of(sources: &[String], sync_port: u16) -> String {
    let port = format!(":{sync_port}");
    sources
        .iter()
        .map(|source| {
            let host = source.strip_prefix("http://").unwrap_or(source);
            host.strip_suffix(&port).unwrap_or(host)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The first sixteen bytes of an identifier and three dots, or all of a
/// shorter one (Go: `shortHash`).
pub fn short_hash(hash: &str) -> String {
    if hash.len() > 16 {
        format!("{}...", String::from_utf8_lossy(&hash.as_bytes()[..16]))
    } else {
        hash.to_string()
    }
}

/// What a person is told when the nodes they named are on another chain
/// (Go: `otherChainMessage`).
pub fn other_chain_message(
    named: &[String],
    ours: &str,
    theirs: &str,
    network: &Network,
    sync_port: u16,
) -> String {
    let started = if network.anchor.bitcoin_height > 0 {
        format!("Bitcoin block {}", network.anchor.bitcoin_height)
    } else {
        "its built-in first block".to_string()
    };
    let mut text = format!(
        "🚨 The other machines are on a DIFFERENT CHAIN from the one this program would run.\n   Asked: {}\n   Their first block: {}\n   This program's:    {}  (network {}, started from {started})\n   Nothing was mined. Check three things with whoever runs the network:\n     1. the network name given with --network;\n",
        hosts_of(named, sync_port),
        short_hash(theirs),
        short_hash(ours),
        network.name
    );
    if network.name == "devnet" {
        text.push_str(
            "     2. the Bitcoin block it started from. It is set before the command, and must be\n        set again in every new window:\n            PowerShell:      $env:CVN_DEVNET_ANCHOR_HEIGHT=\"HEIGHT\"\n            Command Prompt:  set CVN_DEVNET_ANCHOR_HEIGHT=HEIGHT\n            Linux:           export CVN_DEVNET_ANCHOR_HEIGHT=HEIGHT\n",
        );
    } else {
        text.push_str("     2. that the addresses given are machines of this network;\n");
    }
    text.push_str(
        "     3. that this is the release they are running.\n   To start a separate chain on purpose, add --start-alone.",
    );
    text
}

/// What is said once when a node begins to wait for the other machines.
pub fn waiting_lines(named: &[String], sync_port: u16, retry_every: Duration) -> Vec<String> {
    vec![
        "⏳ NOT MINING YET: none of the other machines answered, and this one has no blocks."
            .to_string(),
        format!("   Asked: {}", hosts_of(named, sync_port)),
        "   Mining now would start a separate chain that nobody else has, so this node waits"
            .to_string(),
        format!(
            "   and asks again every {} seconds. If it stays like this, check:",
            retry_every.as_secs()
        ),
        "     1. the addresses above are the ones you were given (numbers and dots only,"
            .to_string(),
        "        with commas between them, no spaces and no port numbers);".to_string(),
        "     2. this computer is online, and its firewall or antivirus lets this program"
            .to_string(),
        "        connect to the internet.".to_string(),
        "   To mine the first blocks of a network on purpose, add --start-alone.".to_string(),
    ]
}

/// What the check is handed of the rest of the node.
pub struct Asking<'a> {
    /// Whom a node asks when it catches up, the trusted first.
    pub tiers: &'a dyn Fn() -> Vec<Vec<String>>,
    /// A node's first block, or nothing if it did not answer.
    pub first_block_of: &'a (dyn Fn(&str) -> Option<String> + Sync),
    /// The height of this node's newest block.
    pub height: &'a dyn Fn() -> i64,
    /// Shows the owner a line.
    pub say: &'a dyn Fn(String),
    /// Waits.
    pub sleep: &'a dyn Fn(Duration),
}

/// How the check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The node may carry on.
    CarryOn,
    /// The nodes it was told of are on another chain: the program shows
    /// this and ends.
    AnotherChain(String),
}

/// Run once, before the start-up download. It comes back when the node may
/// carry on, or with what to tell the owner when the nodes it was told of
/// are on another chain (Go: `joinBeforeMining`). `ours` is this node's
/// first block.
pub fn join_before_mining(
    args: &[String],
    mines: bool,
    ours: &str,
    network: &Network,
    sync_port: u16,
    retry_every: Duration,
    asking: &Asking,
) -> Outcome {
    if !mines {
        return Outcome::CarryOn;
    }
    if args.iter().any(|arg| arg == "--start-alone") {
        (asking.say)(
            "🌐 --start-alone: not checking the other machines' chain before mining.".to_string(),
        );
        return Outcome::CarryOn;
    }
    if nodes_to_ask_before_joining(&(asking.tiers)()).0.is_empty() {
        return Outcome::CarryOn; // a network of one machine
    }
    let mut said = false;
    loop {
        let (named, others) = nodes_to_ask_before_joining(&(asking.tiers)());
        let (mut agree, differ, theirs) = compare_first_blocks(&named, ours, asking.first_block_of);
        if agree == 0 && differ == 0 {
            // The named machines are all silent. Any other node that holds
            // our first block shows the network is there.
            agree = compare_first_blocks(&others, ours, asking.first_block_of).0;
        }
        match decide_join((asking.height)(), agree, differ) {
            Join::Go => {
                if said {
                    (asking.say)("✅ Another machine answered. Carrying on.".to_string());
                }
                return Outcome::CarryOn;
            }
            Join::Refuse => {
                return Outcome::AnotherChain(other_chain_message(
                    &named, ours, &theirs, network, sync_port,
                ));
            }
            Join::Wait => {}
        }
        if !said {
            said = true;
            for line in waiting_lines(&named, sync_port, retry_every) {
                (asking.say)(line);
            }
        }
        (asking.sleep)(retry_every);
    }
}
