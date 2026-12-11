//! What the translated tests share: a chain to mine on, keys and addresses.
//!
//! These stand in for the helpers of the Go program's tests
//! (`testchain_test.go` and `amount_test.go`), and are named after them.
//! Every test chain is held in memory and is gone when the test ends.
//!
//! Three things differ from the Go helpers, none of them in what is tested:
//!
//! - The Go program keeps the chosen network in one shared place, and a test
//!   changes it there. Here a test chain owns its network. Settings a test
//!   needs are given before the chain is made (`start_test_chain_with`).
//! - The Go tests read the machine's clock. Here a chain has its own clock,
//!   `now`, which stands still unless a test moves it.
//! - The Go tests make keys at random. Here keys are made from a count, so
//!   that a test that fails fails the same way again.

#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use cvn_core::address::{address_of_public_key, address_with_body};
use cvn_core::amount::{Amount, parse_cvn};
use cvn_core::block::{
    EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash_with_digest, block_work, transactions_digest,
};
use cvn_core::chain::{Chain, Verdict};
use cvn_core::difficulty::{
    HEARTBEAT_MIN_DIFFICULTY, HEARTBEAT_STALL_AFTER_SECONDS, HEARTBEAT_STALL_STEP_SECONDS,
};
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER};
use cvn_core::hash::{hex_lower, sha256};
use cvn_core::json::GoList;
use cvn_core::network::{Network, PowAlgorithm};
use cvn_core::pow::{ProofVerdict, RandomX, judge_proof};
use cvn_core::signature::{public_key_of, sign};
use cvn_core::transfer::{check_transfer_against_coins, transaction_id};
use cvn_core::wire::{Block, Input, Output, Transaction};

/// The moment a test chain takes as "now", in seconds since 1970, unless a
/// test sets another. It is later than any date a test gives a block, so no
/// block is refused for being ahead of the clock by accident.
pub const NOW: i64 = 3_000_000_000;

/// No RandomX at all. Test chains are mined with plain SHA-256 and never
/// ask for one.
pub struct NoRandomX;

impl RandomX for NoRandomX {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        None
    }
}

/// RandomX as the Rust program itself works it out, with the settings of CVN.
/// A hash takes a fraction of a second, so a test that mines with it mines
/// few blocks, at a low difficulty.
pub struct OwnRandomX(cvn_randomx::Verifier);

impl OwnRandomX {
    pub fn new() -> Self {
        OwnRandomX(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()))
    }
}

impl RandomX for OwnRandomX {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_published(key, input)
    }
}

/// Turns a figure written in CVN, such as "120.25", into units.
pub fn cvn(text: &str) -> i64 {
    parse_cvn(text).unwrap_or_else(|error| panic!("{text:?} is not an amount of CVN: {error}"))
}

/// A well-formed address for a made-up owner, the same one every time for
/// the same name. Nobody holds a key for it; tests use it as somewhere to pay.
pub fn test_address(name: &str) -> String {
    address_with_body(&hex_lower(
        &sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

/// The settings of the named network (Go: `onNetwork`).
pub fn network(name: &str) -> Network {
    Network::named_as_go(name).unwrap_or_else(|error| panic!("select network: {error}"))
}

/// A key pair and its address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestKey {
    pub private_key: String,
    pub public_key: String,
    pub address: String,
}

/// A fresh key pair (Go: `GenerateKeyPair`). Each call gives another one.
pub fn generate_key_pair() -> TestKey {
    static MADE: AtomicU64 = AtomicU64::new(0);
    loop {
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let private_key = hex_lower(&sha256(format!("CVN test key number {count}").as_bytes()));
        // One hash in four thousand million is not a usable key for the
        // curve; the next one is then taken.
        if let Ok(public_key) = public_key_of(&private_key) {
            let address = address_of_public_key(&public_key).expect("a public key has an address");
            return TestKey {
                private_key,
                public_key,
                address,
            };
        }
    }
}

/// Gives a transfer its identifier and its signature.
pub fn signed(network: &Network, mut tx: Transaction, private_key: &str) -> Transaction {
    tx.id = transaction_id(network, &tx);
    let (r, s) = sign(private_key, &tx.id).expect("a test key signs");
    tx.signature = format!("{r}|{s}");
    tx
}

/// A transfer that spends one named coin of 50 CVN and pays `units` to the
/// address of "recipient"; what is left over is its fee (Go:
/// `signedTestTransfer`).
pub fn signed_test_transfer(
    network: &Network,
    key: &TestKey,
    source_tx: &str,
    units: i64,
) -> Transaction {
    let fee = cvn("50") - units;
    let tx = Transaction {
        version: 1,
        public_key: key.public_key.clone(),
        timestamp: 1,
        witness: key.address.clone(),
        // The sender signs the amount of the coin spent and the fee.
        inputs: GoList::from(vec![Input {
            source_tx_id: source_tx.to_string(),
            index: 0,
            signature: String::new(),
            amount_units: cvn("50"),
        }]),
        outputs: GoList::from(vec![Output {
            recipient: test_address("recipient"),
            amount: Amount::from_units(units),
        }]),
        fee: Amount::from_units(fee.max(0)),
        ..Transaction::default()
    };
    signed(network, tx, &key.private_key)
}

/// The total work of some blocks.
pub fn sum_block_work(blocks: &[Block]) -> u128 {
    blocks.iter().map(block_work).sum()
}

/// Finds the first nonce, counting up from nought, that gives a block the
/// work its difficulty asks for, and gives the block its identifier.
pub fn mined(network: &Network, mut block: Block) -> Block {
    let digest = transactions_digest(network, block.height, &block.transactions);
    for nonce in 0.. {
        block.nonce = nonce;
        block.hash = block_hash_with_digest(&block, &digest);
        if judge_proof(network, &block, block.difficulty, "", &NoRandomX).valid {
            break;
        }
    }
    block
}

/// A chain for a test to mine on.
pub struct TestChain {
    pub chain: Chain,
    /// The chain's clock, in seconds since 1970. It stands still.
    pub now: i64,
    /// Keeps every test reward transaction's name unique.
    rewards_named: u64,
    /// What works out RandomX hashes for this chain. Chains mined with
    /// plain SHA-256 never ask it.
    engine: Box<dyn RandomX>,
}

/// Opens an empty chain on the named network (Go: `startTestChain`).
pub fn start_test_chain(network_name: &str) -> TestChain {
    start_test_chain_with(network_name, |_| {})
}

/// Opens an empty chain on the named network. `prepare` is given the
/// network's settings after the network is chosen and before the chain is
/// made, and may change them (Go: the `prepare` functions of
/// `startTestChain`, and changes a test makes to `Params` afterwards that do
/// not touch the first block).
pub fn start_test_chain_with(network_name: &str, prepare: impl FnOnce(&mut Network)) -> TestChain {
    let mut network = network(network_name);
    // Tests of the chain's rules mine with the fast hash, so that a test
    // chain of dozens of blocks takes a second. RandomX itself, and its
    // place in the rules, are tested apart.
    if !network.pow_schedule.is_empty() {
        network.pow_schedule.clear();
        network.initial_difficulty = HEARTBEAT_MIN_DIFFICULTY;
    }
    prepare(&mut network);
    TestChain {
        chain: Chain::new(network),
        now: NOW,
        rewards_named: 0,
        engine: Box::new(NoRandomX),
    }
}

impl TestChain {
    pub fn network(&self) -> &Network {
        self.chain.network()
    }

    /// The newest block (Go: `GetLatestBlockInternal`).
    pub fn tip(&self) -> Block {
        self.chain.tip().clone()
    }

    /// What the node says of a block, by this chain's clock (Go: `judgeBlock`).
    pub fn judge(&self, block: &Block) -> Verdict {
        self.chain.judge(block, self.now, self.engine.as_ref())
    }

    /// Whether a block keeps every rule (Go: `ValidateBlockSignatures`).
    pub fn validates(&self, block: &Block) -> bool {
        self.judge(block) == Verdict::Sound
    }

    /// Stores a block and says whether it was stored (Go:
    /// `SaveBlockToStorageInternal`).
    pub fn store(&mut self, block: Block) -> bool {
        self.chain.store(block, self.engine.as_ref()).is_ok()
    }

    /// The fee a transfer pays, by the coins as they stand. The transfer
    /// must be a valid one.
    pub fn fee_of(&self, tx: &Transaction) -> i64 {
        let lookup = |key: &str| self.chain.coin(key).cloned();
        match check_transfer_against_coins(self.network(), tx, &lookup, &HashSet::new()) {
            Ok((fee, _)) => fee,
            Err(error) => panic!("test transfer is not valid: {error}"),
        }
    }

    /// Builds a valid block on the newest block without storing it.
    /// `reward_override_units`, when above nought, takes the place of the
    /// correct reward, to build blocks that must be refused (Go:
    /// `mineTestBlock`).
    pub fn mine_test_block(
        &mut self,
        timestamp: i64,
        miner: &str,
        transfers: &[Transaction],
        reward_override_units: i64,
    ) -> Block {
        let tip = self.tip();
        let height = tip.height + 1;
        let fee_units: i64 = transfers.iter().map(|tx| self.fee_of(tx)).sum();
        let mut reward_units = self
            .network()
            .account_for_block(height, fee_units, self.chain.vault_units())
            .miner_allowance_units();
        if reward_override_units > 0 {
            reward_units = reward_override_units;
        }
        self.rewards_named += 1;
        let mut reward = Transaction {
            version: 1,
            id: format!("TX_COINBASE_H{height}_{}", self.rewards_named),
            witness: miner.to_string(),
            public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
            signature: REWARD_SIGNATURE_MARKER.to_string(),
            timestamp,
            inputs: GoList::from(Vec::new()),
            ..Transaction::default()
        };
        if reward_units > 0 {
            reward.outputs = GoList::from(vec![Output {
                recipient: miner.to_string(),
                amount: Amount::from_units(reward_units),
            }]);
        }
        let mut transactions = vec![reward];
        transactions.extend_from_slice(transfers);
        let block = Block {
            version: 1,
            height,
            timestamp,
            prev_hash: tip.hash,
            difficulty: self.chain.next_difficulty(timestamp),
            transactions: GoList::from(transactions),
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        };
        self.mined(block)
    }

    /// From here on this chain works RandomX hashes out for real (Go: the
    /// engine a test chain has whenever its schedule names RandomX).
    pub fn use_own_random_x(&mut self) {
        self.engine = Box::new(OwnRandomX::new());
    }

    /// From here on this chain asks this engine for its RandomX hashes. A
    /// test that is not of RandomX itself can hand in one that answers at
    /// once.
    pub fn use_engine(&mut self, engine: Box<dyn RandomX>) {
        self.engine = engine;
    }

    /// What can be said of a block's proof of work at the difficulty the
    /// block itself states, with the key block this chain holds (Go:
    /// `blockProofJudged(block, block.Difficulty, "")`).
    pub fn proof_judged(&self, block: &Block) -> ProofVerdict {
        let key_height = self.network().pow_key_height(block.height);
        let key_block = self
            .chain
            .block_at(key_height)
            .map_or("", |held| held.hash.as_str());
        judge_proof(
            self.network(),
            block,
            block.difficulty,
            key_block,
            self.engine.as_ref(),
        )
    }

    /// Whether a block carries the work its own difficulty asks for (Go:
    /// `BlockProofValid(block, block.Difficulty)`).
    pub fn proof_valid(&self, block: &Block) -> bool {
        self.proof_judged(block).valid
    }

    /// The check made of a block of another branch, with no state to hold it
    /// against (Go: `candidateBlockProofValid`).
    pub fn candidate_block_proof_valid(&self, block: &Block) -> bool {
        self.chain
            .candidate_block_proof_valid(block, self.engine.as_ref())
    }

    /// Finds the first nonce, counting up from nought, that gives a block the
    /// proof of work its height asks for, and gives the block its identifier
    /// (Go: the loop that ends `mineTestBlock`).
    pub fn mined(&self, mut block: Block) -> Block {
        if self.network().pow_algorithm_at(block.height) != PowAlgorithm::RandomX {
            return mined(self.network(), block);
        }
        let digest = transactions_digest(self.network(), block.height, &block.transactions);
        for nonce in 0.. {
            block.nonce = nonce;
            block.hash = block_hash_with_digest(&block, &digest);
            if self.proof_valid(&block) {
                break;
            }
        }
        block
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
        assert!(
            self.store(block.clone()),
            "block #{} was not stored",
            block.height
        );
        block
    }

    /// Mines blocks 1 to 12 and returns the last one and its date. The first
    /// ten come from one miner and, after a long gap, the last two from
    /// another (Go: `buildSharedHistory`).
    pub fn build_shared_history(&mut self, early_miner: &str, late_miner: &str) -> (Block, i64) {
        let mut timestamp = self.network().genesis_timestamp + 100;
        for _ in 0..10 {
            timestamp += 45;
            self.extend_test_chain(timestamp, early_miner, &[]);
        }
        timestamp += HEARTBEAT_STALL_AFTER_SECONDS + HEARTBEAT_STALL_STEP_SECONDS * 12;
        self.extend_test_chain(timestamp, late_miner, &[]);
        timestamp += 45;
        (
            self.extend_test_chain(timestamp, late_miner, &[]),
            timestamp,
        )
    }

    /// An address's balance in units, counted afresh from the coins (Go:
    /// `balanceOf`).
    pub fn balance_of(&self, address: &str) -> i64 {
        self.chain.balances().get(address).copied().unwrap_or(0)
    }

    /// The vault's balance at the newest block (Go: `VaultBalanceUnits`).
    pub fn vault_units(&self) -> i64 {
        self.chain.vault_units()
    }

    /// Takes every block above a height off the chain and returns them,
    /// oldest first (Go: `rollbackChainToHeightLocked`, between
    /// `StateMutex.Lock()` and `StateMutex.Unlock()`).
    pub fn roll_back_to(&mut self, height: i64) -> Vec<Block> {
        self.chain.roll_back_to(height)
    }

    /// Takes off whatever stands above a height and stores these blocks in
    /// its place, as far as they are accepted (Go: `restoreChainLocked`).
    pub fn restore(&mut self, ancestor_height: i64, blocks: &[Block]) {
        // Like the Go function, this says nothing of a block that was
        // refused: a test looks at the chain afterwards.
        let _ = self
            .chain
            .restore(ancestor_height, blocks.to_vec(), self.engine.as_ref());
    }

    /// Adds up the proven work of a branch another node serves, and says
    /// whether it beats `work_to_beat` (Go: `measureCandidateBranch` with
    /// `serveBlocks(blocks)` as the other node).
    pub fn measure_candidate_branch(
        &self,
        served: &[Block],
        ancestor_height: i64,
        ancestor_hash: &str,
        peer_tip_height: i64,
        work_to_beat: u128,
    ) -> (u128, bool) {
        // Hands out the blocks at a height or above, the way another node's
        // block download does.
        let mut serve = |start: i64| -> Vec<Block> {
            served
                .iter()
                .filter(|block| block.height >= start)
                .cloned()
                .collect()
        };
        self.chain.measure_candidate_branch(
            &mut serve,
            ancestor_height,
            ancestor_hash,
            peer_tip_height,
            work_to_beat,
            self.engine.as_ref(),
        )
    }
}
