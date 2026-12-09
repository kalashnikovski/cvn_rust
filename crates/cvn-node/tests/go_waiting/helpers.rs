//! What only these tests need.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};

use std::collections::HashMap;
use std::time::{Duration, Instant};

use cvn_core::amount::{Amount, format_units};
use cvn_core::json::GoList;
use cvn_core::network::{Economics, Network};
use cvn_core::recovery::PasswordLock;
use cvn_core::transfer::{Coin, SpentCoin, TransferError, check_transfer_against_coins};
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_core::wire::{Block, Input, Output, Transaction};
use cvn_node::Clock;
use cvn_node::waiting::Candidate;
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::Nodes;
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::text::TextWallet;
use cvn_wallet::window::WindowWallet;

use crate::common::{TestKey, cvn, generate_key_pair, test_address};
use crate::node::{Mined, start_test_node_with};

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what these tests check.
pub const DATED: i64 = 1_794_614_500;

/// The coins an address can spend, counted from the miner's copy of the
/// chain, brought up to the node's first (Go: `ListSpendableCoins`).
pub fn spendable(mined: &mut Mined, address: &str) -> Vec<SpendableCoin> {
    mined.follow();
    mined.shadow.chain.spendable_coins(address, &HashSet::new())
}

/// A transfer of `amount` from a key's coins to someone, paying `fee_units`
/// (Go: `BuildSignedTransfer` as the tests call it).
pub fn transfer(
    mined: &Mined,
    key: &TestKey,
    amount_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
) -> Transaction {
    build_signed_transfer(
        mined.network(),
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        amount_units,
        fee_units,
        coins,
        DATED,
    )
    .unwrap_or_else(|error| panic!("{error}"))
}

/// A block that holds these transfers after its reward, for taking them out
/// of the waiting ones (`Waiting::remove_confirmed` reads nothing else).
pub fn block_holding(transfers: &[Transaction]) -> Block {
    let mut transactions = vec![Transaction::default()];
    transactions.extend_from_slice(transfers);
    Block {
        transactions: GoList::from(transactions),
        ..Block::default()
    }
}

/// The economy of a network that sweeps coins, with the dates so far apart
/// that no coin is swept while a test runs (the figures of `tests\waiting.rs`).
pub fn economy_that_sweeps_late() -> Economics {
    Economics {
        block_seconds: 45,
        epoch_blocks: 1_000_000,
        emission_epochs: 7,
        initial_reward_units: 50 * 100_000_000,
        sweep_interval_blocks: 1000,
        sweep_divisor: 5,
        vault_payout_blocks: 1_000_000_000_000_000,
        min_output_units: 10_000,
        reorg_limit_blocks: 100,
    }
}

pub fn set_economy(network: &mut Network) {
    network.economics = economy_that_sweeps_late();
}

/// A copy of the node's chain (a backup) passes the quick check and then the
/// full check, which works the chain out again from its blocks (Go:
/// `writeBackup`, `checkChainFile`, `replayChainFile`, as the end of
/// `TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack` makes them).
/// The backup is made in a folder of its own; `what` says which test asks.
pub fn a_backup_passes_both_checks(mined: &Mined, what: &str) {
    let folder = tempfile::tempdir().expect("a folder for the backup");
    let chain_file = folder.path().join("cvn_devnet.db");
    let directory = folder.path().join("backups");
    let genesis = mined.network().genesis_block().hash;
    let (path, _) = mined
        .node
        .keeper
        .with_chain(|chain| {
            cvn_store::backup::write_backup(chain, &chain_file, &directory, 7, crate::support::NOW)
        })
        .unwrap_or_else(|error| {
            panic!("{what}: a backup did not pass its own check: {error}");
        });
    if let Err(error) =
        cvn_store::check::check_chain_file(&path, mined.network(), Some(genesis.as_str()))
    {
        panic!("{what}: the quick check refused it: {error}");
    }
    if let Err(error) = cvn_store::replay::replay_chain_file(
        &path,
        &chain_file,
        mined.network(),
        Some(genesis.as_str()),
        &crate::support::NoRandomX,
        None,
        &|| mined.node.clock.unix(),
        &mut |_| {},
    ) {
        panic!("{what}: the full check refused it: {error}");
    }
}

/// How old a coin must be for the free lane, in the tests of the pool.
pub const POOL_FREE_LANE_AGE: i64 = 15;

/// What kind a made-up waiting entry is (Go: a `mempoolEntry` with a fee, or
/// `settled`, or neither).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// No fee, and every coin it spends is old enough for the free lane.
    Settled,
    /// No fee, and a coin that is not.
    Young,
    /// Pays the fee in units.
    Paid(i64),
}

/// A node with the coins to make waiting transfers of every kind, and the
/// ways of getting a transfer of a kind in: the Go tests write entries into
/// the table by hand (`fillPool`) and call `makeRoomInMempool` (`tryRoom`),
/// which the Rust table does not let a test do. Here each entry is a real
/// transfer, admitted in the order the Go helper gives them an arrival
/// (settled, then young, then paying, each a millisecond after the one
/// before), and `try_room` admits a real transfer and takes it out again.
pub struct Pool {
    pub mined: Mined,
    pub key: TestKey,
    settled: Vec<SpendableCoin>,
    young: Vec<SpendableCoin>,
    /// The size the pool was given.
    max: usize,
}

/// Mines eighty blocks to one owner on a network that sweeps late, so that the
/// coins of the first 66 are old enough for the free lane and the other 14
/// are not (the age asked is `POOL_FREE_LANE_AGE`).
pub fn a_pool() -> Pool {
    let mut mined = start_test_node_with("devnet", set_economy);
    let key = generate_key_pair();
    let mut timestamp = mined.network().genesis_timestamp;
    for _ in 0..80 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &key.address, &[]);
    }
    mined
        .node
        .keeper
        .waiting
        .set_free_lane_min_age(POOL_FREE_LANE_AGE);
    let next_height = mined.tip().height + 1;
    let mut coins = spendable(&mut mined, &key.address);
    let created = |coin: &SpendableCoin| -> i64 {
        mined
            .node
            .keeper
            .with_chain(|chain| {
                chain
                    .coin(&cvn_core::transfer::coin_key(&coin.tx_id, coin.index))
                    .ok()
                    .flatten()
                    .map(|coin| coin.age)
            })
            .expect("the coin is held")
    };
    let (mut settled, mut young) = (Vec::new(), Vec::new());
    for coin in coins.drain(..) {
        if next_height - created(&coin) >= POOL_FREE_LANE_AGE {
            settled.push(coin);
        } else {
            young.push(coin);
        }
    }
    Pool {
        mined,
        key,
        settled,
        young,
        max: 0,
    }
}

impl Pool {
    pub fn keeper(&self) -> std::sync::Arc<cvn_node::Keeper> {
        self.mined.node.keeper.clone()
    }

    /// A transfer of a kind, spending a coin nothing waiting spends.
    fn made(&mut self, kind: Kind) -> Transaction {
        let (coin, fee) = match kind {
            Kind::Settled => (self.settled.pop(), 0),
            Kind::Young => (self.young.pop(), 0),
            Kind::Paid(fee) => (self.settled.pop(), fee),
        };
        let coin = coin.expect("a coin left for the kind of transfer");
        transfer(&self.mined, &self.key, cvn("1"), fee, &[coin])
    }

    /// Empties the pool, sets its size, and puts in the entries: `settled`,
    /// `young` and paying ones at the fee, in that order (Go: `fillPool`).
    pub fn fill(&mut self, limit: usize, settled: usize, young: usize, paid: usize, fee: i64) {
        let keeper = self.keeper();
        keeper.waiting.clear();
        keeper.waiting.set_max(limit);
        self.max = limit;
        for (kind, count) in [
            (Kind::Settled, settled),
            (Kind::Young, young),
            (Kind::Paid(fee), paid),
        ] {
            for _ in 0..count {
                let tx = self.made(kind);
                if let Err(error) = keeper.admit_transfer(tx) {
                    panic!("set-up: a {kind:?} transfer was refused: {error}");
                }
                self.mined
                    .node
                    .clock
                    .move_on(std::time::Duration::from_millis(1));
            }
        }
    }

    /// Whether a transfer of this kind would find a place in the pool, and
    /// the pool left as it would be if only room had been made for it (Go:
    /// `tryRoom`, which makes room whether the pool is full or not). The
    /// Rust table makes room only when it is full, so a pool with a place
    /// free is first filled with transfers paying more than any a test
    /// makes, which no kind of transfer here would push out ahead of the
    /// others; then the transfer is admitted; then all of them are taken out
    /// again, whatever was pushed out for them staying out.
    pub fn try_room(&mut self, kind: Kind) -> bool {
        let keeper = self.keeper();
        let mut leaving = Vec::new();
        while keeper.waiting.len() < self.max {
            let filler = self.made(Kind::Paid(cvn("40")));
            if let Err(error) = keeper.admit_transfer(filler.clone()) {
                panic!("set-up: a transfer that fills a free place was refused: {error}");
            }
            leaving.push(filler);
        }
        let tx = self.made(kind);
        let let_in = keeper.admit_transfer(tx.clone()).is_ok();
        if let_in {
            leaving.push(tx);
        }
        keeper.waiting.remove_confirmed(&block_holding(&leaving));
        let_in
    }

    /// Puts one more transfer in, which the pool must have room for (Go: an
    /// entry written by hand after `tryRoom`).
    pub fn put_in(&mut self, kind: Kind) {
        let tx = self.made(kind);
        if let Err(error) = self.keeper().admit_transfer(tx) {
            panic!("set-up: a {kind:?} transfer was refused: {error}");
        }
    }

    /// How many waiting transfers are settled free ones, young free ones and
    /// paying ones (Go: `poolCounts`).
    pub fn counts(&self) -> (usize, usize, usize) {
        let (mut settled, mut young, mut paid) = (0, 0, 0);
        for (_, fee, is_settled) in self.keeper().waiting.remembered() {
            if fee > 0 {
                paid += 1;
            } else if is_settled {
                settled += 1;
            } else {
                young += 1;
            }
        }
        (settled, young, paid)
    }
}

/// Builds a list of valid waiting transfers for the block-filling tests.
/// Each spends one coin of its own, created at height `age` (Go: `waiting`).
pub fn waiting(
    prefix: &str,
    count: usize,
    fee: impl Fn(i64) -> i64,
    age: i64,
    size: usize,
) -> Vec<Candidate> {
    let base = Instant::now();
    (0..count)
        .map(|i| {
            let id = format!("{prefix}{i:04}");
            Candidate {
                tx: Transaction {
                    id: id.clone(),
                    ..Transaction::default()
                },
                fee: fee(i as i64),
                spent: vec![SpentCoin {
                    key: format!("coin-of-{id}"),
                    coin: Coin {
                        age,
                        ..Coin::default()
                    },
                }],
                arrived: base + Duration::from_secs(i as u64), // later entries arrived later
                size,
            }
        })
        .collect()
}

pub fn no_fee(_: i64) -> i64 {
    0
}

pub fn count_by_prefix(chosen: &[Transaction]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for tx in chosen {
        *counts.entry(tx.id[..1].to_string()).or_insert(0) += 1;
    }
    counts
}

pub fn of(counts: &HashMap<String, usize>, prefix: &str) -> usize {
    counts.get(prefix).copied().unwrap_or(0)
}

// ---------------------------------------------------------------------------
// A node on the small economy where a coin is swept after five blocks
// ---------------------------------------------------------------------------

/// A small economy where a coin is swept after only five blocks. The vault
/// pays out so slowly here that its payouts round to nothing, which keeps the
/// sums in these tests easy to follow. Returns the node and the date of the
/// last block (Go: `startSweepChain`, which sets the figures after the chain
/// is started; here they are given when the node is started).
pub fn start_sweep_node() -> (Mined, i64) {
    let mined = start_test_node_with("devnet", |network| {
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
    let timestamp = mined.network().genesis_timestamp + 100;
    (mined, timestamp)
}

/// Mines the next block, 45 seconds after the last, and stores it through the
/// file (Go: `mineNext`, which also takes the block's transfers out of those
/// waiting; use `place_next` where that matters).
pub fn mine_next(
    mined: &mut Mined,
    timestamp: &mut i64,
    miner: &str,
    transfers: &[Transaction],
) -> Block {
    *timestamp += 45;
    mined.extend_test_chain(*timestamp, miner, transfers)
}

/// The same, but the block is placed the way a block is, so that its
/// transfers stop waiting (Go: `mineNext` through `SaveBlockToStorageInternal`).
pub fn place_next(
    mined: &mut Mined,
    timestamp: &mut i64,
    miner: &str,
    transfers: &[Transaction],
) -> Block {
    *timestamp += 45;
    let block = mined.mine_test_block(*timestamp, miner, transfers, 0);
    assert!(
        mined.node.keeper.place_on_tip(&block),
        "block #{} was not placed",
        block.height
    );
    block
}

/// Mines empty blocks, paid to `miner`, until the chain is at `height` (Go:
/// `mineTo`).
pub fn mine_to(mined: &mut Mined, timestamp: &mut i64, height: i64, miner: &str) {
    while mined.tip().height < height {
        mine_next(mined, timestamp, miner, &[]);
    }
}

/// Every coin, by its key (Go: `everyStoredCoin`).
pub fn every_stored_coin(mined: &Mined) -> BTreeMap<String, Coin> {
    mined
        .node
        .keeper
        .with_chain(|chain| chain.coins())
        .expect("the coins can be read")
}

/// The one coin an address holds, with its key. Fails the test if the address
/// holds none or several (Go: `theCoinOf`).
pub fn the_coin_of(mined: &Mined, address: &str) -> (String, Coin) {
    let found: Vec<(String, Coin)> = every_stored_coin(mined)
        .into_iter()
        .filter(|(_, coin)| coin.recipient == address)
        .collect();
    assert!(
        found.len() == 1,
        "{address} holds {} coins, want one",
        found.len()
    );
    found.into_iter().next().expect("one coin")
}

/// Fails the test unless the address's one coin has this amount, this much
/// set aside and this age (Go: `wantCoin`).
pub fn want_coin(mined: &Mined, when: &str, address: &str, amount: i64, held: i64, age: i64) {
    let (_, coin) = the_coin_of(mined, address);
    assert!(
        coin.amount.units() == amount && coin.held_units == held && coin.age == age,
        "{when}: the coin holds {} with {} set aside, age {}; want {} with {} set aside, age {}",
        format_units(coin.amount.units()),
        format_units(coin.held_units),
        coin.age,
        format_units(amount),
        format_units(held),
        age
    );
}

/// What the rules say of a transfer against the coins as they are now: Ok if
/// it may be mined, and the reason if not (Go: `verdictOnTransfer`).
pub fn verdict_on_transfer(mined: &Mined, tx: &Transaction) -> Result<(), TransferError> {
    let keeper = &mined.node.keeper;
    let lookup = |key: &str| keeper.with_chain(|chain| chain.coin(key).ok().flatten());
    check_transfer_against_coins(mined.network(), tx, &lookup, &HashSet::new()).map(|_| ())
}

/// Builds a transfer that spends the owner's one coin, stating it to hold
/// `stated` units, and pays all of that back to the owner (Go: `spendStating`).
pub fn spend_stating(mined: &Mined, owner: &TestKey, stated: i64) -> Transaction {
    let (key, _) = the_coin_of(mined, &owner.address);
    let (source, _) = key
        .rsplit_once('_')
        .expect("a coin's name ends in its place");
    cvn_core::wallet::sign_transfer(
        mined.network(),
        &owner.private_key,
        &owner.public_key,
        &owner.address,
        vec![Input {
            source_tx_id: source.to_string(),
            index: 0,
            signature: String::new(),
            amount_units: stated,
        }],
        vec![Output {
            recipient: owner.address.clone(),
            amount: Amount::from_units(stated),
        }],
        0,
        DATED,
    )
    .expect("the transfer is signed")
}

/// The vault's balance after the newest block (Go: `vaultRecord`).
pub fn vault_record(mined: &Mined) -> i64 {
    let tip = mined.tip();
    mined
        .node
        .keeper
        .with_chain(|chain| chain.vault_units_after(&tip))
}

/// The sum of every fifth set aside, read from the coins (Go: `heldOnCoins`).
pub fn held_on_coins(mined: &Mined) -> i64 {
    every_stored_coin(mined)
        .values()
        .map(|coin| coin.held_units)
        .sum()
}

/// Checks that every coin, with what is set aside on it, and the vault
/// together are exactly what has been issued (Go: `nothingCreatedOrLost`).
pub fn nothing_created_or_lost(mined: &Mined, when: &str) {
    let height = mined.tip().height;
    let coins: i64 = every_stored_coin(mined)
        .values()
        .map(|coin| coin.spend_units())
        .sum();
    let vault = vault_record(mined);
    let issued: i64 = (1..=height)
        .map(|h| mined.network().block_reward_units(h))
        .sum();
    assert!(
        coins + vault == issued,
        "{when} (block {height}): coins {} and vault {} make {}, but {} has been issued",
        format_units(coins),
        format_units(vault),
        format_units(coins + vault),
        format_units(issued)
    );
}

/// A digest of every coin record and of the vault's balance (Go:
/// `coinSetFingerprint`).
pub fn coin_set_fingerprint(mined: &Mined) -> String {
    let keeper = &mined.node.keeper;
    format!(
        "{}|vault:{}",
        keeper
            .with_chain(|chain| chain.coin_set_digest())
            .expect("the coins can be read"),
        vault_record(mined)
    )
}

/// Starts the sweep node and pays `units` to a new address in block 2, so the
/// coin's first date is the end of block 7 and its second the end of block
/// 12. Returns the node, the date of its last block and the keys of the
/// coin's owner (Go: `aSmallCoin`).
pub fn a_small_coin(units: i64) -> (Mined, i64, TestKey) {
    let (mut mined, mut timestamp) = start_sweep_node();
    let payer = generate_key_pair();
    let owner = generate_key_pair();
    mine_next(&mut mined, &mut timestamp, &payer.address, &[]); // block 1
    let coins = spendable(&mut mined, &payer.address);
    let pay = build_signed_transfer(
        mined.network(),
        &payer.private_key,
        &payer.public_key,
        &owner.address,
        units,
        0,
        &coins,
        DATED,
    )
    .expect("the wallet builds the payment");
    mine_next(&mut mined, &mut timestamp, &test_address("other"), &[pay]); // block 2
    want_coin(&mined, "when made", &owner.address, units, 0, 2);
    (mined, timestamp, owner)
}

/// Waits until a transfer is among those waiting, as the Go test does with a
/// loop up to a deadline: the transfers of blocks taken off go back on a
/// thread of their own (`Keeper::wait_for_background` waits for it).
pub fn is_waiting(mined: &Mined, id: &str) -> bool {
    mined.node.keeper.wait_for_background();
    mined.node.keeper.waiting.holds(id)
}

/// Mines blocks 1 to 12 and returns the last one and its date. The first ten
/// come from one miner and, after a long gap, the last two from another (Go:
/// `buildSharedHistory`).
pub fn build_shared_history(
    mined: &mut Mined,
    early_miner: &str,
    late_miner: &str,
) -> (Block, i64) {
    use cvn_core::difficulty::{HEARTBEAT_STALL_AFTER_SECONDS, HEARTBEAT_STALL_STEP_SECONDS};
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..10 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, early_miner, &[]);
    }
    timestamp += HEARTBEAT_STALL_AFTER_SECONDS + HEARTBEAT_STALL_STEP_SECONDS * 12;
    mined.extend_test_chain(timestamp, late_miner, &[]);
    timestamp += 45;
    (
        mined.extend_test_chain(timestamp, late_miner, &[]),
        timestamp,
    )
}

/// A block on the newest block whose reward has the outputs given, with
/// these transfers, not stored. The transfers are not looked at, so one that
/// breaks a rule can be put in (Go: `mineTestBlockPaying`).
pub fn block_paying(
    mined: &mut Mined,
    timestamp: i64,
    miner: &str,
    outputs: Vec<Output>,
    transfers: &[Transaction],
) -> Block {
    use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER};
    use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER};
    mined.follow();
    let tip = mined.tip();
    let height = tip.height + 1;
    let reward = Transaction {
        version: 1,
        id: format!("TX_COINBASE_H{height}_paying"),
        witness: miner.to_string(),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        timestamp,
        inputs: GoList::from(Vec::new()),
        outputs: GoList::from(outputs),
        ..Transaction::default()
    };
    let mut transactions = vec![reward];
    transactions.extend_from_slice(transfers);
    let block = Block {
        version: 1,
        height,
        timestamp,
        prev_hash: tip.hash,
        difficulty: mined.shadow.chain.next_difficulty(timestamp),
        transactions: GoList::from(transactions),
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    };
    crate::common::mined(mined.network(), block)
}

/// Whether a block passes the check a neighbour's block gets and is then
/// stored (Go: `ValidateBlockSignatures(block) && SaveBlockToStorageInternal(block)`).
pub fn checked_and_stored(mined: &Mined, block: &Block) -> bool {
    let keeper = &mined.node.keeper;
    keeper.judge(block) == cvn_core::chain::Verdict::Sound
        && keeper
            .with_file(|chain| chain.store(block.clone(), &crate::common::NoRandomX))
            .is_ok()
}

// ---------------------------------------------------------------------------
// A wallet that asks a node (the tests of `wallet_gifts.rs`, `wallet_renewals.rs`
// and `combine.rs`)
// ---------------------------------------------------------------------------

/// The coins an address can spend as the node lists them: those that no
/// waiting transfer spends (Go: `ListSpendableCoins`, which leaves out the
/// coins the waiting transfers have spoken for).
pub fn spendable_not_waiting(mined: &mut Mined, address: &str) -> Vec<SpendableCoin> {
    mined.follow();
    let pending = mined.node.keeper.waiting.pending_spends();
    mined.shadow.chain.spendable_coins(address, &pending)
}

/// Every transfer a node holds for the next blocks (Go: `transfersWaiting`,
/// `waitingTransfers`).
pub fn transfers_waiting(mined: &Mined) -> Vec<Transaction> {
    mined.node.keeper.waiting.transactions()
}

/// What every node does to a transfer that has waited two hours: it drops
/// it, and the coins are as they were (Go: `forgetWaitingTransfers`).
pub fn forget_waiting_transfers(mined: &Mined) {
    mined.node.keeper.waiting.clear();
}

/// Fails the test unless every coin and the vault together are exactly what
/// has been issued, and no coin holds nothing or less (Go: `everyUnitIsThere`,
/// with `coinCount`).
pub fn every_unit_is_there(mined: &Mined, when: &str) {
    use cvn_core::genesis::GENESIS_TRANSACTION_ID;
    use cvn_core::transfer::coin_key;
    let height = mined.tip().height;
    let mut coins = 0i64;
    for (key, coin) in every_stored_coin(mined) {
        let worth = coin.spend_units();
        assert!(
            coin.amount.units() >= 0 && (worth != 0 || key == coin_key(GENESIS_TRANSACTION_ID, 0)),
            "coin {key} holds {} units with {} set aside",
            coin.amount.units(),
            coin.held_units
        );
        assert!(
            coin.held_units >= 0,
            "coin {key} has {} units set aside",
            coin.held_units
        );
        coins += worth;
    }
    let vault = mined.node.keeper.with_chain(|chain| chain.vault_units());
    let issued: i64 = (1..=height)
        .map(|h| mined.network().block_reward_units(h))
        .sum();
    assert!(
        coins + vault == issued,
        "{when}: coins {} and vault {} make {}, but {} has been issued",
        format_units(coins),
        format_units(vault),
        format_units(coins + vault),
        format_units(issued)
    );
}

/// A transfer that spends the coins named, as far as the wallet's notes are
/// concerned: only its inputs matter to them (Go: `renewalOf`).
pub fn renewal_of(coins: &[SpendableCoin]) -> Transaction {
    let inputs: Vec<Input> = coins
        .iter()
        .map(|coin| Input {
            source_tx_id: coin.tx_id.clone(),
            index: coin.index,
            amount_units: coin.amount.units(),
            ..Input::default()
        })
        .collect();
    Transaction {
        inputs: GoList::from(inputs),
        ..Transaction::default()
    }
}

/// The way from a wallet to the one node of a test, over a real connection
/// to this machine, and to nowhere else. A wallet that gets no answer from the
/// first node tries the second port on this machine and then the network's
/// seeds; in a test there must be nowhere else to go, not the miner that may
/// be running on this machine and not a real server (Go:
/// `Params.SyncFallbackPort = Params.SyncPort`, `Params.SeedHosts = nil`).
pub struct ThisNodeOnly {
    gateway: String,
}

impl cvn_wallet::nodes::Web for ThisNodeOnly {
    fn get(
        &self,
        url: &str,
        within: std::time::Duration,
        at_most: u64,
    ) -> Option<cvn_wallet::nodes::Answer> {
        if !url.starts_with(&self.gateway) {
            return None;
        }
        cvn_node::start::wallet::OverHttp.get(url, within, at_most)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: std::time::Duration,
        at_most: u64,
    ) -> Result<cvn_wallet::nodes::Answer, String> {
        if !url.starts_with(&self.gateway) {
            return Err("there is no other node in this test".to_string());
        }
        cvn_node::start::wallet::OverHttp.post_json(url, body, within, at_most)
    }
}

/// One question the text wallet asked and the line that was typed in answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// What was shown after the last line break since the answer before was
    /// read: the question.
    pub question: String,
    pub answer: String,
}

/// What the text wallet showed and asked while a script was played.
pub struct Played {
    pub screen: String,
    /// Every question, in order, the menu's own included.
    pub asked: Vec<Asked>,
}

impl Played {
    /// The questions the menu itself asks ("Choose 1-7: ") are not among
    /// them, and nor is the one for the key, which a Go test gives its
    /// functions as a reader of its own and does not count among the
    /// questions put to `ask`.
    pub fn questions(&self) -> Vec<&Asked> {
        self.asked
            .iter()
            .filter(|asked| {
                !asked.question.starts_with("Choose 1-7")
                    && !asked.question.starts_with(KEY_QUESTION)
            })
            .collect()
    }

    /// Where in the questions of the whole menu the one for the key stands,
    /// and the first that has this text in it, as numbers of place. Nothing
    /// for a text that was never asked.
    pub fn place_of(&self, text: &str) -> Option<usize> {
        self.asked
            .iter()
            .position(|asked| asked.question.contains(text))
    }
}

/// How the wallet's question for the key begins.
pub const KEY_QUESTION: &str = "Private key, 24 recovery words";

#[derive(Default)]
struct Log {
    screen: Vec<u8>,
    asked: Vec<Asked>,
    /// How much of the screen had been shown when the last answer was read:
    /// what is typed is not echoed, so a question is what was shown since.
    read_up_to: usize,
}

/// The screen: it writes into the log.
struct Screen(std::rc::Rc<std::cell::RefCell<Log>>);

impl std::io::Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().screen.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The person at the wallet: each line is given when the wallet asks for
/// one, and what was on the screen at that moment is the question.
struct Person {
    log: std::rc::Rc<std::cell::RefCell<Log>>,
    lines: std::collections::VecDeque<String>,
    line: Vec<u8>,
    at: usize,
}

impl std::io::Read for Person {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        use std::io::BufRead;
        let available = self.fill_buf()?;
        let count = available.len().min(into.len());
        into[..count].copy_from_slice(&available[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl std::io::BufRead for Person {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.at >= self.line.len() {
            self.at = 0;
            match self.lines.pop_front() {
                None => self.line.clear(),
                Some(answer) => {
                    let mut log = self.log.borrow_mut();
                    let since = log.screen[log.read_up_to..].to_vec();
                    log.read_up_to = log.screen.len();
                    let tail = since
                        .rsplit(|byte| *byte == b'\n')
                        .next()
                        .unwrap_or_default();
                    log.asked.push(Asked {
                        question: String::from_utf8_lossy(tail).into_owned(),
                        answer: answer.clone(),
                    });
                    self.line = format!("{answer}\n").into_bytes();
                }
            }
        }
        Ok(&self.line[self.at..])
    }

    fn consume(&mut self, count: usize) {
        self.at += count;
    }
}

/// A node served to a wallet over a connection to this machine, and the wallet
/// that asks it (Go: `serveWalletFromThisChain`, `serveWalletRequests`,
/// `serveTheWallet`, which serve `syncAPI()` with `httptest.NewServer` and
/// point the wallet at it).
pub struct WalletRig {
    /// The node's pages.
    pub pages: std::sync::Arc<cvn_node::pages::Pages>,
    pub network: Network,
    /// The folder the wallet is started in: its notes of renewals are kept
    /// there, and no key of this machine is saved there (Go: `t.Chdir(t.TempDir())`
    /// and `keepRenewalNotesIn`).
    pub folder: tempfile::TempDir,
    /// The wallet's clock: the moment the node's own clock shows (Go:
    /// `time.Now()`).
    pub now: i64,
    gateway: String,
    web: ThisNodeOnly,
    /// What the window last asked about sending a renewal again.
    asked_again: cvn_wallet::window::AskedAgainKept,
    _serving: cvn_node::web::Serving,
}

impl WalletRig {
    pub fn new(mined: &Mined) -> Self {
        use cvn_node::pages::{Pages, SyncPages};
        use cvn_node::races::Races;
        use cvn_node::web::{Limits, serve};
        let pages = std::sync::Arc::new(Pages::new(
            mined.node.keeper.clone(),
            std::sync::Arc::new(Races::new()),
            Vec::new(),
            Box::new(|| None),
        ));
        let serving = serve(
            "127.0.0.1:0",
            std::sync::Arc::new(SyncPages(std::sync::Arc::clone(&pages))),
            Limits::default(),
        )
        .expect("a web server on this machine");
        let gateway = format!("http://127.0.0.1:{}", serving.address().port());
        WalletRig {
            pages,
            network: mined.network().clone(),
            folder: tempfile::tempdir().expect("a folder for the wallet"),
            now: mined.node.clock.unix(),
            web: ThisNodeOnly {
                gateway: gateway.clone(),
            },
            asked_again: Default::default(),
            gateway,
            _serving: serving,
        }
    }

    /// The record of renewals in the wallet's own folder.
    pub fn record(&self) -> RenewalRecord {
        RenewalRecord::in_folder(self.folder.path())
    }

    /// The wallet's actions, with a record and a clock.
    pub fn wallet<'a>(&'a self, record: RenewalRecord, now: &'a dyn Fn() -> i64) -> Wallet<'a> {
        Wallet {
            network: &self.network,
            nodes: Nodes {
                web: &self.web,
                gateways: vec![self.gateway.clone()],
            },
            record,
            now,
        }
    }

    /// The wallet behind a window, over the same node, folder and record as
    /// the text wallet of `play`: no saved key of this machine is looked at,
    /// and nobody on this machine is mining (Go: `&App{}`, `NewApp()`).
    pub fn window<'a>(&'a self, now: &'a dyn Fn() -> i64, args: &'a [String]) -> WindowWallet<'a> {
        WindowWallet {
            wallet: self.wallet(self.record(), now),
            keys: KeyFile::in_folder(self.folder.path(), &PasswordLock),
            args,
            status_url: "http://127.0.0.1:1/status".to_string(),
            settings_file: self.folder.path().join("miner_config.json"),
            east_of_utc: 0,
            asked_again: &self.asked_again,
        }
    }

    /// Plays a script through the whole menu of the text wallet: each line is
    /// typed when the wallet asks for one. The script must end with the choice
    /// of 7, which leaves.
    pub fn play(&self, typed: &[&str]) -> Played {
        let log = std::rc::Rc::new(std::cell::RefCell::new(Log::default()));
        let now = || self.now;
        let save_miner_address =
            |_: &str| -> Result<(), String> { Err("no settings file in this test".to_string()) };
        let random_bytes = || None;
        let hide_typing = || -> (Box<dyn FnOnce()>, bool) { (Box::new(|| {}), false) };
        let args: Vec<String> = Vec::new();
        let wallet = TextWallet {
            wallet: self.wallet(self.record(), &now),
            keys: KeyFile::in_folder(self.folder.path(), &PasswordLock),
            args: &args,
            // Nobody on this machine is mining: this is asked of no node.
            status_url: "http://127.0.0.1:1/status".to_string(),
            settings_file: self.folder.path().join("miner_config.json"),
            save_miner_address: &save_miner_address,
            random_bytes: &random_bytes,
            east_of_utc: 0,
            hide_typing: &hide_typing,
        };
        let mut person = Person {
            log: std::rc::Rc::clone(&log),
            lines: typed.iter().map(|line| line.to_string()).collect(),
            line: Vec::new(),
            at: 0,
        };
        let mut screen = Screen(std::rc::Rc::clone(&log));
        wallet.run(&mut person, &mut screen);
        drop(wallet);
        let log = log.borrow();
        Played {
            screen: String::from_utf8_lossy(&log.screen).into_owned(),
            asked: log.asked.clone(),
        }
    }
}
