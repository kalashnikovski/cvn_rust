//! Watching for a second first block.
//!
//! Every node on a network must start from the same first block. On a
//! launch network the first block is made from a Bitcoin block, and once in
//! a few hundred times Bitcoin replaces a block moments after it appears.
//! If that happened to the anchor, some nodes would have started from one
//! header and some from the other: two networks with the same name, each
//! unable to hear the other, each looking healthy to the people on it.
//!
//! Which of the two is the network is not for anyone to choose. The rule is
//! fixed in advance: the network is the one whose first block comes from
//! the Bitcoin block that is still in Bitcoin's chain six blocks later.
//! Blocks mined on the other are void. Bitcoin decides, not the seeds and
//! not the people who run them.
//!
//! A node therefore does two things from time to time:
//!
//! - Until the anchor is six Bitcoin blocks deep, it goes on following
//!   Bitcoin's headers and looks whether the block it started from is still
//!   the one at that height. If Bitcoin has replaced it, the node says so
//!   and says how to move over. This does not depend on the seeds. (A
//!   rehearsal from an old Bitcoin block, whose height cannot be counted up
//!   to, asks the block explorers.)
//! - It compares its first block with the seeds' and says so, plainly and
//!   repeatedly, if they differ.
//!
//! It does not stop mining or change anything by itself. A warning can be
//! wrong (a seed can be, and for a moment Bitcoin itself can hold two
//! blocks at one height), and deleting a chain is for the operator to do.
//!
//! This is the Go program's `genesis_watch.go`. The loop that repeats the
//! two checks every five minutes is the node's; one round of it is here.

use std::sync::Arc;
use std::time::Duration;

use cvn_core::bitcoin::parse_bitcoin_header_with_limit;
use cvn_core::hash::is_lower_hex;
use cvn_core::network::Network;
use cvn_net::bitcoin_peers::{BitcoinFollower, BitcoinSetting, BitcoinSources, look_up_anchor};

use crate::anchor_wait::genesis_anchor_file_name;

const SIREN: char = char::from_u32(0x1f6a8).unwrap();

/// How long passes between two rounds of the watch.
pub const GENESIS_WATCH_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// How many Bitcoin blocks must follow the anchor before it counts as
/// settled.
pub const ANCHOR_SETTLED_DEPTH: i64 = 6;

/// What the seeds hold as their first block, beside this node's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeedsCompared {
    /// How many seeds answered with this node's first block.
    pub same: usize,
    /// How many answered with another.
    pub different: usize,
    /// The other first block: the last one heard.
    pub theirs: String,
}

/// Asks every seed for its first block's identifier. `ours` is this node's;
/// `first_block_of` asks one seed, and gives nothing if it did not answer.
pub fn compare_genesis_with_seeds(
    ours: &str,
    seeds: &[String],
    first_block_of: &dyn Fn(&str) -> Option<String>,
) -> SeedsCompared {
    let mut compared = SeedsCompared::default();
    if ours.is_empty() {
        return compared;
    }
    for seed in seeds {
        match first_block_of(seed) {
            // No answer, or not an identifier: this says nothing.
            None => {}
            Some(hash) if !is_lower_hex(&hash, 64) => {}
            Some(hash) if hash == ours => compared.same += 1,
            Some(hash) => {
                compared.different += 1;
                compared.theirs = hash;
            }
        }
    }
    compared
}

/// The line shown when seeds hold another first block, or nothing when
/// none does.
pub fn genesis_warning(
    ours: &str,
    seeds: &[String],
    first_block_of: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let SeedsCompared {
        same,
        different,
        theirs,
    } = compare_genesis_with_seeds(ours, seeds, first_block_of);
    if different == 0 {
        return None;
    }
    Some(format!(
        "{SIREN} [FIRST BLOCK] {different} of the {} seeds that answered started from a different first block than this node. This node: {ours}. Theirs: {theirs}. This node and they are on separate networks and will never share a block. The network is the one that begins from the Bitcoin block still in Bitcoin's chain: run with --show-genesis to see which Bitcoin block this node started from, and compare it with a Bitcoin block explorer before mining further.",
        same + different
    ))
}

/// Looks whether the block this network started from is still the one at
/// its height in Bitcoin's chain. The first answer is whether it is settled:
/// it is the one, and `ANCHOR_SETTLED_DEPTH` blocks deep, so there is
/// nothing more to watch. The second is the line to show if Bitcoin now has
/// another block there.
pub fn anchor_warning(
    network: &Network,
    follower: Option<&BitcoinFollower>,
    sources: &Arc<dyn BitcoinSources>,
    setting: &BitcoinSetting,
    database_file: &str,
) -> (bool, Option<String>) {
    let anchor = &network.anchor;
    if anchor.bitcoin_height <= 0 || anchor.bitcoin_header.is_empty() {
        return (true, None);
    }
    let (header, tip) = match follower {
        Some(follower) => {
            let tip = follower.advance(sources.as_ref());
            follower.done();
            (follower.header_at(anchor.bitcoin_height), tip)
        }
        None => look_up_anchor(sources, anchor.bitcoin_height, setting.anchor_easiest_bits),
    };
    let Some(header) = header else {
        return (false, None);
    };
    if header == anchor.bitcoin_header {
        return (
            tip >= anchor.bitcoin_height.wrapping_add(ANCHOR_SETTLED_DEPTH),
            None,
        );
    }
    let Ok((hash, _)) = parse_bitcoin_header_with_limit(&header, setting.anchor_easiest_bits)
    else {
        return (false, None);
    };
    (
        false,
        Some(format!(
            "{SIREN} [FIRST BLOCK] Bitcoin has replaced block {height}. This node started from {ours}; Bitcoin's chain now has {hash} there. By the rule fixed before the start, the network is the one that begins from the block still in Bitcoin's chain six blocks later, and blocks mined on the other are void. Check block {height} on a Bitcoin block explorer. If it has changed for good: stop this node, delete {file} and {database_file}, and start again.",
            height = anchor.bitcoin_height,
            ours = anchor.bitcoin_hash,
            file = genesis_anchor_file_name(network),
        )),
    )
}

/// The watch, between its rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GenesisWatch {
    anchor_settled: bool,
}

impl GenesisWatch {
    /// A node that may not look anchors up does not watch the anchor: it
    /// compares its first block with the seeds' and no more.
    pub fn new(look_up_anchors: bool) -> Self {
        GenesisWatch {
            anchor_settled: !look_up_anchors,
        }
    }

    /// Whether the anchor needs no more watching.
    pub fn anchor_settled(&self) -> bool {
        self.anchor_settled
    }

    /// One round of both checks: the lines the owner is to be shown, in
    /// order. `anchor` looks at the anchor (see [`anchor_warning`]) and is
    /// not asked once the anchor is settled; `seeds` compares the first
    /// block with the seeds' (see [`genesis_warning`]).
    pub fn round(
        &mut self,
        anchor: &dyn Fn() -> (bool, Option<String>),
        seeds: &dyn Fn() -> Option<String>,
    ) -> Vec<String> {
        let mut warnings = Vec::new();
        if !self.anchor_settled {
            let (settled, warning) = anchor();
            self.anchor_settled = settled;
            warnings.extend(warning);
        }
        warnings.extend(seeds());
        warnings
    }
}
