//! A node on a file, for a test to damage.
//!
//! This stands in for the Go tests' open database (`GlobalBoltEngine`) and
//! the helpers that reach into it. Three things differ from the Go helpers,
//! none of them in what is tested:
//!
//! - The Go tests mine their blocks from the database they are about to
//!   damage, so a block has to be mined before the damage is done. Here a
//!   second copy of the chain is held in memory (`shadow`), is given every
//!   block the node stores, and does the mining. It always knows the chain
//!   as it truly is, so a sound block can be mined at any moment.
//! - Where a Go test writes into a bucket inside `updateDB`, a test here
//!   calls `put` or `delete` with the table's name. The records are the same
//!   JSON, under the same names.
//! - "Nothing changed" is asked of the whole file here, every table, and of
//!   the height the node holds in memory. The Go helper compares the coins,
//!   the newest block and the stored height.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use cvn_core::chain::{StoreError, Verdict};
use cvn_core::network::{Economics, Network};
use cvn_core::records::{Damage, height_key};
use cvn_core::wallet::SpendableCoin;
use cvn_core::wire::{Block, Transaction};
use cvn_store::{OpenError, StoredChain, Table};

use crate::common::{NoRandomX, TestChain, cvn, start_test_chain_with};

/// Every table of a chain file, with the name a failed comparison shows.
pub const TABLES: [(&str, Table); 7] = [
    ("blocks", Table::Blocks),
    ("meta", Table::Meta),
    ("coins", Table::Coins),
    ("spent", Table::Spent),
    ("sweeps", Table::Sweeps),
    ("vault", Table::Vault),
    ("work", Table::Work),
];

/// Everything a file holds, and what the node holds in memory beside it
/// (Go: `chainState`, which holds the coins, the newest block and the stored
/// height).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeState {
    /// Every record of every table, exactly as written.
    pub file: BTreeMap<(&'static str, Vec<u8>), Vec<u8>>,
    /// The identifier of the newest block, or nothing if it cannot be read.
    pub tip: Option<String>,
    /// The height the node takes for its newest block.
    pub height: i64,
}

/// A node on a file of its own, and the same chain held in memory.
pub struct TestNode {
    /// The node under test. Nothing while it is stopped.
    node: Option<StoredChain>,
    /// The same chain, held in memory. It is given every block the node
    /// stores and loses every block the node takes off, and it mines.
    pub shadow: TestChain,
    // Removed with the file when the test ends.
    _folder: tempfile::TempDir,
    pub path: PathBuf,
}

/// Starts a node on a new file on the named network (Go: `startTestChain`).
pub fn start_test_node(network_name: &str) -> TestNode {
    start_test_node_with(network_name, |_| {})
}

/// The same, with the network's settings changed before the chain is made.
pub fn start_test_node_with(network_name: &str, prepare: impl FnOnce(&mut Network)) -> TestNode {
    let shadow = start_test_chain_with(network_name, prepare);
    let folder = tempfile::tempdir().expect("a folder for the test");
    let path = folder.path().join("chain.redb");
    let node = StoredChain::open(&path, shadow.network().clone()).expect("a new chain file");
    TestNode {
        node: Some(node),
        shadow,
        _folder: folder,
        path,
    }
}

/// A node on the small economy where a coin is swept after only five
/// blocks, and the date to count block dates from (Go: `startSweepChain`).
pub fn start_sweep_node() -> (TestNode, i64) {
    let node = start_test_node_with("devnet", |network| {
        network.economics = Economics {
            block_seconds: 45,
            epoch_blocks: 1_000_000,
            emission_epochs: 7,
            initial_reward_units: cvn("50"),
            sweep_interval_blocks: 5,
            sweep_divisor: 5,
            vault_payout_blocks: 1_000_000_000_000_000,
            min_output_units: 10_000,
            reorg_limit_blocks: 100,
        };
    });
    let timestamp = node.network().genesis_timestamp + 100;
    (node, timestamp)
}

impl TestNode {
    /// The node itself. It must be running.
    pub fn node(&self) -> &StoredChain {
        self.node.as_ref().expect("the node is running")
    }

    pub fn node_mut(&mut self) -> &mut StoredChain {
        self.node.as_mut().expect("the node is running")
    }

    pub fn network(&self) -> &Network {
        self.shadow.network()
    }

    /// The newest block as the node reads it: a block with nothing in it if
    /// it cannot be read (Go: `GetLatestBlockInternal`).
    pub fn tip(&self) -> Block {
        self.node().tip().unwrap_or_default()
    }

    /// What the node says of a block, by the test's clock (Go: `judgeBlock`).
    pub fn judge(&self, block: &Block) -> Verdict {
        self.node().judge(block, self.shadow.now, &NoRandomX)
    }

    /// Whether the node finds a block sound (Go: `ValidateBlockSignatures`).
    pub fn validates(&self, block: &Block) -> bool {
        self.judge(block) == Verdict::Sound
    }

    /// Offers a block to the node's store and says how it ended. A block the
    /// node stores is given to the copy in memory too.
    pub fn try_store(&mut self, block: Block) -> Result<(), StoreError> {
        self.node_mut().store(block.clone(), &NoRandomX)?;
        assert!(
            self.shadow.store(block),
            "the node stored a block that the chain in memory refuses"
        );
        Ok(())
    }

    /// Offers a block to the node's store and says whether it was stored
    /// (Go: `SaveBlockToStorageInternal`).
    pub fn store(&mut self, block: Block) -> bool {
        self.try_store(block).is_ok()
    }

    /// Builds a valid block on the newest block without storing it (Go:
    /// `mineTestBlock`). It is mined from the copy in memory.
    pub fn mine_test_block(
        &mut self,
        timestamp: i64,
        miner: &str,
        transfers: &[Transaction],
        reward_override_units: i64,
    ) -> Block {
        self.shadow
            .mine_test_block(timestamp, miner, transfers, reward_override_units)
    }

    /// Mines a block and adds it to the chain the way a node does (Go:
    /// `extendTestChain`).
    pub fn extend_test_chain(
        &mut self,
        timestamp: i64,
        miner: &str,
        transfers: &[Transaction],
    ) -> Block {
        let block = self.mine_test_block(timestamp, miner, transfers, 0);
        assert!(
            self.validates(&block),
            "block #{} failed validation: it is judged {:?}",
            block.height,
            self.judge(&block)
        );
        if let Err(error) = self.try_store(block.clone()) {
            panic!("block #{} was not stored: {error}", block.height);
        }
        block
    }

    /// Mines the next block, 45 seconds after the last (Go: `mineNext`).
    pub fn mine_next(
        &mut self,
        timestamp: &mut i64,
        miner: &str,
        transfers: &[Transaction],
    ) -> Block {
        *timestamp += 45;
        self.extend_test_chain(*timestamp, miner, transfers)
    }

    /// Mines until the newest block is at `height` (Go: `mineTo`).
    pub fn mine_to(&mut self, timestamp: &mut i64, height: i64, miner: &str) {
        while self.shadow.chain.height() < height {
            self.mine_next(timestamp, miner, &[]);
        }
    }

    /// The coins an address can spend (Go: `ListSpendableCoins`).
    pub fn spendable_coins(&self, address: &str) -> Vec<SpendableCoin> {
        self.shadow.chain.spendable_coins(address, &HashSet::new())
    }

    /// Takes every block above a height off the node's chain and says how it
    /// ended. What the node takes off, the copy in memory takes off too.
    pub fn try_roll_back_to(&mut self, target: i64) -> Result<Vec<Block>, Damage> {
        let removed = self.node_mut().roll_back_to(target)?;
        if !removed.is_empty() {
            let also = self.shadow.roll_back_to(target);
            assert_eq!(
                removed, also,
                "the node and the chain in memory took off other blocks"
            );
        }
        Ok(removed)
    }

    /// Takes every block above a height off the node's chain and returns
    /// them, oldest first: nothing if the rollback was refused (Go:
    /// `rollbackChainToHeightLocked`).
    pub fn roll_back_to(&mut self, target: i64) -> Vec<Block> {
        self.try_roll_back_to(target).unwrap_or_default()
    }

    /// What is written under a name in a table, exactly as it is written.
    pub fn raw(&self, table: Table, key: impl AsRef<[u8]>) -> Option<Vec<u8>> {
        self.node()
            .raw(table, key.as_ref())
            .expect("the file can be read")
    }

    /// What is written under a block's height in a table.
    pub fn raw_at(&self, table: Table, height: i64) -> Option<Vec<u8>> {
        self.raw(table, height_key(height))
    }

    /// Writes bytes under a name in a table, behind the node's back (Go:
    /// `bucket.Put` inside `updateDB`).
    pub fn put(&mut self, table: Table, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) {
        self.node_mut()
            .raw_set(table, key.as_ref(), Some(value.as_ref()))
            .expect("the file can be written");
    }

    /// Removes what is under a name in a table, behind the node's back (Go:
    /// `bucket.Delete` inside `updateDB`).
    pub fn delete(&mut self, table: Table, key: impl AsRef<[u8]>) {
        self.node_mut()
            .raw_set(table, key.as_ref(), None)
            .expect("the file can be written");
    }

    /// Writes bytes under a block's height in a table.
    pub fn put_at(&mut self, table: Table, height: i64, value: impl AsRef<[u8]>) {
        self.put(table, height_key(height), value);
    }

    /// Removes what is under a block's height in a table.
    pub fn delete_at(&mut self, table: Table, height: i64) {
        self.delete(table, height_key(height));
    }

    /// Everything the file holds and what the node holds in memory (Go:
    /// `stateOfChain`).
    pub fn state(&self) -> NodeState {
        let mut file = BTreeMap::new();
        for (name, table) in TABLES {
            for key in self.node().raw_keys(table).expect("the file can be read") {
                let value = self.raw(table, &key).expect("a name the table just gave");
                file.insert((name, key), value);
            }
        }
        NodeState {
            file,
            tip: self.node().tip().map(|tip| tip.hash),
            height: self.node().height(),
        }
    }

    /// Fails the test unless the file and the node are as `before` says (Go:
    /// `wantNothingChanged`).
    pub fn want_nothing_changed(&self, before: &NodeState, what: &str) {
        let after = self.state();
        for (name, _) in TABLES {
            let of_table = |state: &NodeState| -> Vec<(Vec<u8>, Vec<u8>)> {
                state
                    .file
                    .iter()
                    .filter(|((table, _), _)| *table == name)
                    .map(|((_, key), value)| (key.clone(), value.clone()))
                    .collect()
            };
            assert!(
                of_table(before) == of_table(&after),
                "{what}: the table {name} of the file changed"
            );
        }
        assert_eq!(before.tip, after.tip, "{what}: the newest block changed");
        assert_eq!(
            before.height, after.height,
            "{what}: the height the node holds changed"
        );
    }

    /// Rolls back to `target` and fails unless the rollback was refused as
    /// this node's own damage, nothing came off and nothing changed (Go:
    /// `wantRollbackRefused`, which can only see that nothing came off).
    pub fn want_rollback_refused(&mut self, target: i64, what: &str) {
        let before = self.state();
        match self.try_roll_back_to(target) {
            Err(Damage(_)) => {}
            Ok(removed) => panic!(
                "{what}: the rollback was not refused; {} block(s) were removed",
                removed.len()
            ),
        }
        self.want_nothing_changed(&before, what);
    }

    /// Stops the node: the file is let go (Go: `closeAfterWork`).
    pub fn stop(&mut self) {
        self.node = None;
    }

    /// Starts the node again on the same file (Go: `InitBoltEngine`, and
    /// `checkStoredGenesis` after it, as the program does when it starts).
    pub fn start_again(&mut self) -> Result<(), OpenError> {
        self.stop();
        self.node = Some(StoredChain::open(&self.path, self.network().clone())?);
        Ok(())
    }

    /// Stops the node and fails the test unless it refuses to start again
    /// because its file is damaged, and leaves the file free (Go:
    /// `mustRefuseToStartOn`). Returns what it said.
    pub fn must_refuse_to_start(&mut self, what: &str) -> String {
        let refusal = match self.start_again() {
            Ok(()) => panic!("{what}: the node started"),
            Err(error) => error,
        };
        assert!(
            matches!(refusal, OpenError::Damaged { .. }),
            "{what}: the node stopped with {refusal:?}; want it to say the database is damaged"
        );
        // The file is not held: it can be opened again by something else.
        let free = redb::Database::open(&self.path);
        assert!(
            free.is_ok(),
            "{what}: the file is still held after the node stopped: {:?}",
            free.err()
        );
        refusal.to_string()
    }
}
