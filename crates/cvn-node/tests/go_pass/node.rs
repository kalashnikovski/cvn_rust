//! A node on a file, with a miner beside it.
//!
//! This stands in for the Go tests' one node (`startTestChain`, the open
//! database and the helpers that mine on it). Three things differ from the
//! Go helpers, none of them in what is tested:
//!
//! - The Go tests mine their blocks from the node's own database. Here a
//!   second copy of the chain is held in memory (`shadow`), is brought up
//!   to the node's chain before it mines, and does the mining. So a sound
//!   block can be mined whatever state the node's file is in.
//! - The Go tests read the machine's clock. Here the node has its own
//!   clock, `node.clock`, which shows a moment later than any date a test
//!   gives a block unless the test sets another.
//! - The other nodes are web servers on this machine, as in the Go tests,
//!   and the node asks them over HTTP. Which of them a pass may ask is set
//!   in `node.world` (Go: `Params.SeedHosts`, `Params.ExtraSyncURLs` and
//!   `operatorSyncSources`).

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Instant;

use cvn_core::chain::Verdict;
use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction};

use cvn_net::sync::Probed;
use cvn_node::{Clock, Others};

use crate::common::{TestChain, start_test_chain_with, test_address};
use crate::support::{StandIn, TestNode, start_node};

/// A node and the miner beside it.
pub struct Mined {
    pub node: TestNode,
    /// The same chain, held in memory. It mines.
    pub shadow: TestChain,
}

/// Starts a node on a new file on the named network (Go: `startTestChain`).
pub fn start_test_node(network_name: &str) -> Mined {
    start_test_node_with(network_name, |_| {})
}

/// The same, with the network's settings changed before the chain is made.
pub fn start_test_node_with(network_name: &str, prepare: impl FnOnce(&mut Network)) -> Mined {
    let shadow = start_test_chain_with(network_name, prepare);
    let node = start_node(shadow.network().clone(), "cvn_devnet.db");
    Mined { node, shadow }
}

impl Mined {
    pub fn network(&self) -> &Network {
        self.shadow.network()
    }

    /// The newest block (Go: `GetLatestBlockInternal`).
    pub fn tip(&self) -> Block {
        self.node.keeper.tip()
    }

    /// The node's chain from the first block on (Go: `localChain`).
    pub fn local_chain(&self) -> Vec<Block> {
        self.node.chain()
    }

    /// Brings the miner's copy up to the node's chain as it stands.
    pub fn follow(&mut self) {
        let keeper = &self.node.keeper;
        let height = keeper.height();
        let mut shared = self.shadow.tip().height.min(height);
        while shared > 0
            && self
                .shadow
                .chain
                .block_at(shared)
                .is_none_or(|block| block.hash != keeper.hash_at(shared))
        {
            shared -= 1;
        }
        self.shadow.roll_back_to(shared);
        for at in shared + 1..=height {
            let block = keeper.block_at(at).expect("a block of the node's chain");
            assert!(
                self.shadow.store(block),
                "the miner's copy did not take block #{at} of the node's chain"
            );
        }
    }

    /// Builds a valid block on the node's newest block without storing it
    /// (Go: `mineTestBlock`).
    pub fn mine_test_block(
        &mut self,
        timestamp: i64,
        miner: &str,
        transfers: &[Transaction],
        reward_override_units: i64,
    ) -> Block {
        self.follow();
        self.shadow
            .mine_test_block(timestamp, miner, transfers, reward_override_units)
    }

    /// Mines a block and adds it to the node's chain the way the Go helper
    /// does: checked, then stored, with nobody told (Go: `extendTestChain`).
    pub fn extend_test_chain(
        &mut self,
        timestamp: i64,
        miner: &str,
        transfers: &[Transaction],
    ) -> Block {
        let block = self.mine_test_block(timestamp, miner, transfers, 0);
        assert_eq!(
            self.node.keeper.judge(&block),
            Verdict::Sound,
            "block #{} failed validation",
            block.height
        );
        self.node.hold(&block);
        block
    }

    /// Mines `length` blocks, 45 seconds apart from a hundred seconds after
    /// the first block, and gives the node's chain (Go: `buildTestChain`).
    pub fn build_test_chain(&mut self, length: usize) -> Vec<Block> {
        let mut timestamp = self.network().genesis_timestamp + 100;
        for _ in 0..length {
            timestamp += 45;
            self.extend_test_chain(timestamp, &test_address("miner"), &[]);
        }
        self.local_chain()
    }

    /// Mines `count` blocks on the node's chain, 45 seconds apart, and
    /// gives the last and its date (Go: `minedAfter`).
    pub fn mined_after(&mut self, mut timestamp: i64, count: usize, miner: &str) -> (Block, i64) {
        let mut last = Block::default();
        for _ in 0..count {
            timestamp += 45;
            last = self.extend_test_chain(timestamp, &test_address(miner), &[]);
        }
        (last, timestamp)
    }

    /// Takes the node's blocks above a height off and gives them, oldest
    /// first (Go: `StateMutex.Lock()`, `rollbackChainToHeightLocked`,
    /// `StateMutex.Unlock()`). Nothing if the file refused.
    pub fn roll_back_to(&mut self, height: i64) -> Vec<Block> {
        let _still = self.node.keeper.hold_still();
        self.node
            .keeper
            .with_file(|chain| chain.roll_back_to(height))
            .unwrap_or_default()
    }

    /// Takes off whatever stands above a height and stores these blocks in
    /// its place, as far as they are accepted (Go: `restoreChainLocked`,
    /// and the test helper `putBranchInPlace`).
    pub fn put_branch_in_place(&mut self, ancestor_height: i64, blocks: &[Block]) {
        let _still = self.node.keeper.hold_still();
        let _ = self.node.keeper.with_file(|chain| {
            chain.restore(ancestor_height, blocks.to_vec(), &self.node.keeper.proofs)
        });
    }

    /// The node a pass would catch up from at this moment, or nothing
    /// written if none claims a better chain (Go: the first answer of
    /// `chooseSyncSource(tip.Index, TotalChainWork())`).
    pub fn chosen(&self) -> String {
        let keeper = &self.node.keeper;
        let world = &self.node.world;
        let tiers = world.tiers();
        let (source, _) = keeper.sources.choose(
            &tiers,
            keeper.tip().height,
            keeper.total_work(),
            self.node.clock.instant(),
            |gateway| {
                let asked_at = Instant::now();
                let (height, work) = world.chain_status(gateway);
                Probed {
                    height,
                    work,
                    answered_in: asked_at.elapsed(),
                }
            },
        );
        source
    }

    /// Whether a source is set aside at this moment (Go:
    /// `syncSourceIsSetAside`).
    pub fn is_set_aside(&self, source: &str) -> bool {
        self.node
            .keeper
            .sources
            .is_set_aside(source, self.node.clock.instant())
    }

    /// An address's balance in units, counted afresh from the node's coins
    /// (Go: `balanceOf`).
    pub fn balance_of(&self, address: &str) -> i64 {
        self.node
            .keeper
            .with_chain(|chain| chain.balances())
            .expect("the coins can be read")
            .get(address)
            .copied()
            .unwrap_or(0)
    }

    /// Makes one stand-in the only node this one knows of, as a seed, and
    /// gives its address (Go: `asOnlySeed`).
    pub fn as_only_seed(&self, peer: &Arc<StandIn>) -> String {
        let url = peer.serve();
        *self.node.world.seeds.lock().unwrap() = vec![url.clone()];
        *self.node.world.operator.lock().unwrap() = Vec::new();
        url
    }
}
