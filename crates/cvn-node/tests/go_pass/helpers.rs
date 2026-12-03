//! What only some of these tests need, written here so that nothing shared
//! is touched.
//!
//! - `wait_for_passes_to_end`, `mock_sync_peer` and `also_serve_on`: the Go
//!   helpers of the same names (`waitForPassesToEnd`, `serveMockSyncPeer`,
//!   `alsoServeOn`).
//! - `ChainState`, `state_of_chain`, `want_nothing_changed` and
//!   `want_rollback_refused`: Go's `chainState`, `stateOfChain`,
//!   `wantNothingChanged` and `wantRollbackRefused`.
//! - `CompetingBranches`: Go's `buildCompetingBranches`, made on a node.
//! - `OwnNode`: a node like `node::Mined`, with three things `Mined` cannot
//!   give: a node heard from but not a seed (Go: `ActivePeerMap`), as many
//!   cores for proofs as a test says, and RandomX that works hashes out for
//!   real. The shared `World` has none of these, and its keeper is private,
//!   so this node has a small `Others` of its own.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cvn_core::block::block_work;
use cvn_core::difficulty::{HEARTBEAT_STALL_AFTER_SECONDS, HEARTBEAT_STALL_STEP_SECONDS};
use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::{Block, Transaction};
use cvn_net::asks::Asks;
use cvn_net::sync::{Around, Asker, Probed};
use cvn_node::{Clock, Keeper, Others};
use cvn_store::{StoredChain, Table};
use num_bigint::BigUint;

use crate::common::{
    TestChain, cvn, generate_key_pair, start_test_chain_with, sum_block_work, test_address,
};
use crate::support::{SetClock, StandIn, work_of};

// ---------------------------------------------------------------------------
// Waiting, and other nodes
// ---------------------------------------------------------------------------

/// Waits until no pass is running and none is about to follow for a block
/// that was missed (Go: `waitForPassesToEnd`).
pub fn wait_for_passes_to_end(keeper: &Keeper) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut quiet = 0;
    while quiet < 5 {
        assert!(
            Instant::now() < deadline,
            "passes were still running after 20 seconds"
        );
        keeper.wait_for_background();
        if !keeper.requests.is_running() && !keeper.requests.has_missed() {
            quiet += 1;
        } else {
            quiet = 0;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Another node that serves a whole chain, the way a peer does (Go:
/// `serveMockSyncPeer`). It claims the work of the chain without its first
/// block.
pub fn mock_sync_peer(chain: &[Block]) -> Arc<StandIn> {
    let peer = StandIn::honest("mock", chain);
    peer.claim(chain.len() as i64 - 1, &work_of(&chain[1..]));
    peer
}

/// Makes a stand-in that is serving answer on a second loopback address too
/// (Go: `alsoServeOn`). A node addresses every other node by host and the
/// network's one download port, so two nodes in one test need two hosts. It
/// gives the address, or nothing if this machine cannot listen on the host,
/// where the Go test is skipped.
pub fn also_serve_on(peer: &Arc<StandIn>, host: &str, port: u16) -> Option<String> {
    let target = peer.url().trim_start_matches("http://").to_string();
    let listener = TcpListener::bind((host, port)).ok()?;
    let port = listener.local_addr().ok()?.port();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let target = target.clone();
            std::thread::spawn(move || {
                let Ok(server) = TcpStream::connect(&target) else {
                    return;
                };
                let (Ok(mut from_client), Ok(mut to_server)) =
                    (client.try_clone(), server.try_clone())
                else {
                    return;
                };
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from_client, &mut to_server);
                    let _ = to_server.shutdown(Shutdown::Write);
                });
                let (mut from_server, mut to_client) = (server, client);
                let _ = std::io::copy(&mut from_server, &mut to_client);
                let _ = to_client.shutdown(Shutdown::Both);
            });
        }
    });
    Some(format!("http://{host}:{port}"))
}

// ---------------------------------------------------------------------------
// The state of a chain, and branches
// ---------------------------------------------------------------------------

/// Everything a refused change must leave as it was: every coin (key and
/// bytes), the newest block, and the stored height (Go: `chainState`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainState {
    pub coins: BTreeMap<Vec<u8>, Vec<u8>>,
    pub tip: String,
    pub stored: Option<Vec<u8>>,
    pub memory: i64,
}

/// Go: `stateOfChain`.
pub fn state_of_chain(keeper: &Keeper) -> ChainState {
    let tip = keeper.tip();
    keeper.with_chain(|chain| {
        let mut coins = BTreeMap::new();
        for key in chain.raw_keys(Table::Coins).expect("the coins can be read") {
            let raw = chain
                .raw(Table::Coins, &key)
                .expect("the coins can be read")
                .expect("a name the table just gave");
            coins.insert(key, raw);
        }
        ChainState {
            coins,
            tip: tip.hash.clone(),
            stored: chain
                .raw(Table::Meta, b"height")
                .expect("the height can be read"),
            memory: tip.height,
        }
    })
}

/// Fails unless the chain is as `before` says (Go: `wantNothingChanged`).
pub fn want_nothing_changed(keeper: &Keeper, before: &ChainState, what: &str) {
    let after = state_of_chain(keeper);
    let text = |stored: &Option<Vec<u8>>| {
        stored
            .as_ref()
            .map_or(String::new(), |bytes| String::from_utf8_lossy(bytes).into())
    };
    assert!(
        *before == after,
        "{what}: the coins, the newest block or the stored height changed (tip {:.12} to {:.12}, height {} to {}, {} coins to {})",
        before.tip,
        after.tip,
        text(&before.stored),
        text(&after.stored),
        before.coins.len(),
        after.coins.len()
    );
}

/// Rolls back to `target` and fails unless nothing came off and nothing
/// changed (Go: `wantRollbackRefused`).
pub fn want_rollback_refused(keeper: &Keeper, target: i64, what: &str) {
    let before = state_of_chain(keeper);
    let removed = {
        let _still = keeper.hold_still();
        keeper
            .with_file(|chain| chain.roll_back_to(target))
            .unwrap_or_default()
    };
    assert!(
        removed.is_empty(),
        "{what}: {} block(s) were removed; want the rollback refused",
        removed.len()
    );
    want_nothing_changed(keeper, &before, what);
}

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what these tests check.
pub const DATED: i64 = 1_794_614_500;

/// Two branches that part at a shared block (Go: `competingBranches`).
pub struct CompetingBranches {
    pub ancestor: Block,
    pub heavy: Vec<Block>,
    pub light: Vec<Block>,
}

/// Mines the shared history to block 12 on a node, and gives the last block
/// and its date (Go: `buildSharedHistory`).
fn build_shared_history(
    node: &mut crate::node::Mined,
    early_miner: &str,
    late_miner: &str,
) -> (Block, i64) {
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..10 {
        timestamp += 45;
        node.extend_test_chain(timestamp, early_miner, &[]);
    }
    timestamp += HEARTBEAT_STALL_AFTER_SECONDS + HEARTBEAT_STALL_STEP_SECONDS * 12;
    node.extend_test_chain(timestamp, late_miner, &[]);
    timestamp += 45;
    (
        node.extend_test_chain(timestamp, late_miner, &[]),
        timestamp,
    )
}

/// Builds a shared history to block 12 and two branches on top of it, on a
/// node, and leaves the node at block 12 (Go: `buildCompetingBranches`).
///
/// - heavy: 8 blocks one second apart, so difficulty climbs; its third block
///   carries a transfer with a fee
/// - light: 9 blocks 45 seconds apart, so difficulty stays at the minimum
///
/// light is longer; heavy holds more work.
pub fn build_competing_branches(node: &mut crate::node::Mined) -> CompetingBranches {
    let key = generate_key_pair();
    let early_miner = key.address.clone();
    let (ancestor, timestamp) = build_shared_history(node, &early_miner, &test_address("minerA"));

    let mut heavy_time = timestamp;
    for i in 0..8 {
        heavy_time += 1;
        let mut transfers = Vec::new();
        if i == 2 {
            let spendable = node
                .shadow
                .chain
                .spendable_coins(&early_miner, &std::collections::HashSet::new());
            let transfer = build_signed_transfer(
                node.network(),
                &key.private_key,
                &key.public_key,
                &test_address("recipient"),
                cvn("120.25"),
                cvn("0.5"),
                &spendable,
                DATED,
            )
            .unwrap_or_else(|error| panic!("build transfer: {error}"));
            transfers = vec![transfer];
        }
        node.extend_test_chain(heavy_time, &test_address("minerA"), &transfers);
    }
    let heavy = node.roll_back_to(ancestor.height);

    let mut light_time = timestamp;
    for _ in 0..9 {
        light_time += 45;
        node.extend_test_chain(light_time, &test_address("minerB"), &[]);
    }
    let light = node.roll_back_to(ancestor.height);

    assert!(
        heavy.len() == 8 && light.len() == 9 && heavy[0].height == 13 && light[0].height == 13,
        "branches not built as expected: {} and {} blocks",
        heavy.len(),
        light.len()
    );
    assert!(
        sum_block_work(&light) < sum_block_work(&heavy),
        "set-up: the longer branch ({}) must hold less work than the shorter ({})",
        sum_block_work(&light),
        sum_block_work(&heavy)
    );
    assert!(
        node.tip().hash == ancestor.hash,
        "chain is not back at the shared block"
    );
    CompetingBranches {
        ancestor,
        heavy,
        light,
    }
}

/// Takes a node's blocks off down to a height, and fails unless it is there
/// (Go: `rollBackTo`).
pub fn roll_back_checked(node: &mut crate::node::Mined, height: i64) {
    node.node.keeper.wait_for_background();
    node.roll_back_to(height);
    let at = node.tip().height;
    assert_eq!(
        at, height,
        "set-up: after going back the chain is at block {at}, want {height}"
    );
}

/// The chain from the first block to a height, as the node holds it.
pub fn chain_up_to(keeper: &Keeper, height: i64) -> Vec<Block> {
    (0..=height)
        .map(|at| keeper.block_at(at).expect("a block of the chain"))
        .collect()
}

// ---------------------------------------------------------------------------
// A node with its own world
// ---------------------------------------------------------------------------

/// RandomX that keeps a note of every key it was asked for, and works the
/// hashes out for real unless it is told not to.
pub struct Recording {
    verifier: Option<cvn_randomx::Verifier>,
    pub keys: Mutex<Vec<Vec<u8>>>,
}

impl Recording {
    fn new(random_x: bool) -> Self {
        Recording {
            verifier: random_x.then(|| cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn())),
            keys: Mutex::new(Vec::new()),
        }
    }

    /// Whether a hash was ever asked for under this key.
    pub fn was_asked_for(&self, key: &[u8]) -> bool {
        self.keys.lock().unwrap().iter().any(|asked| asked == key)
    }
}

impl RandomX for Recording {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        {
            let mut keys = self.keys.lock().unwrap();
            if !keys.iter().any(|asked| asked == key) {
                keys.push(key.to_vec());
            }
        }
        self.verifier.as_ref()?.hash(key, input)
    }
}

/// The same engine, handed to a keeper while a test keeps a hold of it.
struct Shared(Arc<Recording>);

impl RandomX for Shared {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }
}

/// The rest of the node, for an `OwnNode`: other nodes are asked over HTTP
/// as a node asks them, and a node can be heard from without being a seed.
pub struct OwnWorld {
    asks: Asks,
    keeper: OnceLock<Weak<Keeper>>,
    pub seeds: Mutex<Vec<String>>,
    pub operator: Mutex<Vec<String>>,
    pub private: AtomicBool,
    /// The nodes heard from, with when (Go: `ActivePeerMap`).
    pub heard: Mutex<Vec<(String, Instant)>>,
    /// The network's one download port (Go: `Params.SyncPort`).
    pub sync_port: AtomicU16,
    /// The blocks taken off, each time some were.
    pub removed: Mutex<Vec<Vec<Block>>>,
}

impl OwnWorld {
    fn keeper(&self) -> Arc<Keeper> {
        self.keeper
            .get()
            .and_then(Weak::upgrade)
            .expect("the node is running")
    }

    fn asker(&self) -> Asker<'_> {
        Asker { asks: &self.asks }
    }
}

impl Others for OwnWorld {
    fn tiers(&self) -> Vec<Vec<String>> {
        let keeper = self.keeper();
        let operator = self.operator.lock().unwrap().clone();
        let seeds = self.seeds.lock().unwrap().clone();
        let heard = self.heard.lock().unwrap().clone();
        let private = self.private.load(Ordering::SeqCst);
        keeper.sources.tiers(
            &Around {
                operator: &operator,
                seed_urls: &seeds,
                sync_port: self.sync_port.load(Ordering::SeqCst),
                heard: &heard,
                wire_sources: &[],
                skip_on_this_machine: &|_| false,
                known_gateways: &|_| Vec::new(),
                has_answered: &|_| false,
                may_call: &|_| !private,
                is_refused: &|_| false,
            },
            keeper.clock.instant(),
        )
    }

    fn chain_status(&self, source: &str) -> (i64, Option<BigUint>) {
        self.asker().chain_status(source, |_| {})
    }

    fn block_hash(&self, source: &str, height: i64) -> Option<String> {
        self.asker().block_hash(source, height)
    }

    fn block_batch(&self, source: &str, start: i64) -> (Vec<Block>, bool) {
        self.asker().block_batch(source, start)
    }

    fn blocks_removed(&self, removed: &[Block]) {
        self.removed.lock().unwrap().push(removed.to_vec());
    }

    fn operator_sources(&self) -> Vec<String> {
        self.operator.lock().unwrap().clone()
    }

    fn seed_urls(&self) -> Vec<String> {
        self.seeds.lock().unwrap().clone()
    }

    fn is_private(&self) -> bool {
        self.private.load(Ordering::SeqCst)
    }
}

/// A node on a file of its own, with a miner beside it, like `Mined`, and
/// the three things named at the top of this file.
pub struct OwnNode {
    pub keeper: Arc<Keeper>,
    pub world: Arc<OwnWorld>,
    pub clock: Arc<SetClock>,
    /// The same chain, held in memory. It mines.
    pub shadow: TestChain,
    /// What the node's file is written with, and the keys it was asked for.
    /// The node's own checking engine is another, so that what the file is
    /// written with leaves nothing remembered there.
    pub engine: Arc<Recording>,
    /// What the node's checking engine was asked for.
    pub checking: Arc<Recording>,
    _folder: tempfile::TempDir,
}

/// Starts a node on a new file on devnet. `threads` is how many cores may
/// work on proofs; `random_x` makes the node, and its miner, work RandomX
/// hashes out for real.
pub fn own_node(prepare: impl FnOnce(&mut Network), threads: usize, random_x: bool) -> OwnNode {
    let mut shadow = start_test_chain_with("devnet", prepare);
    if random_x {
        shadow.use_own_random_x();
    }
    let folder = tempfile::tempdir().expect("a folder for the test");
    let chain = StoredChain::open(folder.path().join("chain.redb"), shadow.network().clone())
        .expect("a new chain file");
    let world = Arc::new(OwnWorld {
        asks: Asks::new(),
        keeper: OnceLock::new(),
        seeds: Mutex::new(Vec::new()),
        operator: Mutex::new(Vec::new()),
        private: AtomicBool::new(false),
        heard: Mutex::new(Vec::new()),
        sync_port: AtomicU16::new(28081),
        removed: Mutex::new(Vec::new()),
    });
    let clock = Arc::new(SetClock::new());
    let checking = Arc::new(Recording::new(random_x));
    let keeper = Arc::new(Keeper::new(
        chain,
        Box::new(Shared(Arc::clone(&checking))),
        threads,
        Arc::clone(&clock) as Arc<dyn Clock>,
        Arc::clone(&world) as Arc<dyn Others>,
        "cvn_devnet.db",
    ));
    let _ = world.keeper.set(Arc::downgrade(&keeper));
    OwnNode {
        keeper,
        world,
        clock,
        shadow,
        engine: Arc::new(Recording::new(random_x)),
        checking,
        _folder: folder,
    }
}

impl OwnNode {
    pub fn network(&self) -> &Network {
        self.shadow.network()
    }

    pub fn tip(&self) -> Block {
        self.keeper.tip()
    }

    /// The node's chain from the first block on (Go: `localChain`).
    pub fn local_chain(&self) -> Vec<Block> {
        chain_up_to(&self.keeper, self.keeper.height())
    }

    /// Gives the node a block as its file would be given one, with nothing
    /// said and nobody told (Go: `SaveBlockToStorageInternal` in a set-up).
    pub fn hold(&self, block: &Block) {
        self.keeper
            .with_file(|chain| chain.store(block.clone(), &*self.engine))
            .unwrap_or_else(|error| panic!("set-up: block #{}: {error}", block.height));
    }

    /// Brings the miner's copy up to the node's chain as it stands.
    pub fn follow(&mut self) {
        let keeper = &self.keeper;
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

    /// Mines a block on the node's chain and adds it to the node's file with
    /// nobody told (Go: `extendTestChain`).
    pub fn extend_test_chain(
        &mut self,
        timestamp: i64,
        miner: &str,
        transfers: &[Transaction],
    ) -> Block {
        self.follow();
        let block = self.shadow.extend_test_chain(timestamp, miner, transfers);
        self.hold(&block);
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

    /// Takes the node's blocks above a height off and gives them, oldest
    /// first (Go: `rollbackChainToHeightLocked`).
    pub fn roll_back_to(&mut self, height: i64) -> Vec<Block> {
        let removed = {
            let _still = self.keeper.hold_still();
            self.keeper
                .with_file(|chain| chain.roll_back_to(height))
                .unwrap_or_default()
        };
        self.shadow.roll_back_to(height);
        removed
    }

    /// Makes one stand-in the only node this one knows of, as a seed, and
    /// gives its address (Go: `asOnlySeed`).
    pub fn as_only_seed(&self, peer: &Arc<StandIn>) -> String {
        let url = peer.serve();
        *self.world.seeds.lock().unwrap() = vec![url.clone()];
        *self.world.operator.lock().unwrap() = Vec::new();
        self.world.heard.lock().unwrap().clear();
        url
    }

    /// Makes a node at an address this node has heard from, which is not a
    /// seed (Go: `ActivePeerMap = {Params.gossipAddress(host): now}`). The
    /// node is asked at the network's download port on that host.
    pub fn hears_from(&self, host: &str, port: u16) {
        self.world.sync_port.store(port, Ordering::SeqCst);
        *self.world.heard.lock().unwrap() = vec![(format!("{host}:28080"), Instant::now())];
    }

    /// The node a pass would catch up from at this moment, or nothing
    /// written if none claims a better chain (Go: the first answer of
    /// `chooseSyncSource`).
    pub fn chosen(&self) -> String {
        let tiers = self.world.tiers();
        let (source, _) = self.keeper.sources.choose(
            &tiers,
            self.keeper.tip().height,
            self.keeper.total_work(),
            self.clock.instant(),
            |gateway| {
                let asked_at = Instant::now();
                let (height, work) = self.world.chain_status(gateway);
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
        self.keeper
            .sources
            .is_set_aside(source, self.clock.instant())
    }
}

/// The work of a chain's blocks, as a node says its own.
pub fn work_text(blocks: &[Block]) -> String {
    blocks.iter().map(block_work).sum::<u128>().to_string()
}
