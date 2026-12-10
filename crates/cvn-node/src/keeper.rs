//! The chain a node keeps, and the one place it is changed from.
//!
//! Several parts of a node add blocks: a block from a neighbour, a block
//! the node's own miner found, and a pass that is catching up with another
//! node. Each looks at the newest block, checks, and stores. So the chain
//! is held still while any of them does, and each sees the chain as the
//! other left it.
//!
//! One lock holds the chain still (Go: `StateMutex`): whoever means to
//! change the chain takes it, and a reader that needs two readings to agree
//! takes it too. A single reading takes no lock at all: the file answers it
//! as the last finished write left it, and never keeps it waiting (Go: the
//! database, and `chainWriteMutex` for its writes).
//!
//! The transfers that wait for a block are kept beside the chain
//! (`waiting.rs`): a block that is stored takes its transfers out of them,
//! and the transfers of blocks that come off go back among them.
//!
//! What the rest of the node knows and does is asked through [`Others`].

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use cvn_core::chain::{StoreError, Verdict};
use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_core::records::Damage;
use cvn_core::wire::{Block, Transaction};
use cvn_net::sync::{Download, PassRequests, Sources};
use cvn_store::StoredChain;
use num_bigint::BigUint;

use crate::balances::Balances;
use crate::own_damage::{OwnDamage, block_trouble, own_damage_sentence};
use crate::proofs::Proofs;
use crate::said::Said;
use crate::waiting::{CoinView, Lookup, NotAdmitted, Refused, Waiting};

/// The clock a node goes by.
pub trait Clock: Send + Sync {
    /// Seconds since 1970.
    fn unix(&self) -> i64;
    /// Nanoseconds since 1970.
    fn unix_nanos(&self) -> i64;
    /// A moment to measure waits from.
    fn instant(&self) -> Instant;
}

/// The machine's own clock.
pub struct MachineClock;

impl Clock for MachineClock {
    fn unix(&self) -> i64 {
        self.unix_nanos().div_euclid(1_000_000_000)
    }

    fn unix_nanos(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(since) => i64::try_from(since.as_nanos()).unwrap_or(i64::MAX),
            Err(before) => i64::try_from(before.duration().as_nanos()).map_or(i64::MIN, |n| -n),
        }
    }

    fn instant(&self) -> Instant {
        Instant::now()
    }
}

/// What catching up asks of the rest of the node: the other nodes, and
/// what follows when the chain changes.
pub trait Others: Send + Sync {
    /// The nodes a pass may catch up from, most trusted first (see
    /// `cvn_net::sync::Sources::tiers`).
    fn tiers(&self) -> Vec<Vec<String>>;
    /// Asks a node for its height and its total work. The work is nothing
    /// when the node does not say; the height is nought when it did not
    /// answer.
    fn chain_status(&self, source: &str) -> (i64, Option<BigUint>);
    /// Asks a node for the identifier of its block at a height. Nothing if
    /// it did not answer.
    fn block_hash(&self, source: &str, height: i64) -> Option<String>;
    /// Asks a node for its blocks from a height on, and says whether it
    /// answered at all.
    fn block_batch(&self, source: &str, start: i64) -> (Vec<Block>, bool);
    /// A pass chose this source: one asked down its own connection has now
    /// had its turn.
    fn note_wire_source_chosen(&self, _source: &str) {}
    /// Whether a source asked down its own connection gave no answer to
    /// some question since a pass chose it.
    fn wire_source_gave_no_answer(&self, _source: &str) -> bool {
        false
    }
    /// A node asked down its own connection delivered blocks this node
    /// placed: its address has a good record.
    fn note_good_block_from(&self, _host: &str) {}
    /// Blocks were taken off the chain, oldest first. Their transfers have
    /// gone back to waiting by the time this is called; that is done here.
    /// It is called on a thread of its own, so it may read the chain or
    /// wait for it to stand still. The Go program has no such call: it is
    /// there for the parts of a node that are not written yet.
    fn blocks_removed(&self, _removed: &[Block]) {}
    /// A block was stored. This is called at once, by whoever stored it,
    /// with the chain held still: it must not ask for the chain to be held
    /// still, nor wait for anything that does.
    fn block_stored(&self, _block: &Block) {}
    /// Whether nothing is taken from an address for now (Go:
    /// `peerIsBanned`).
    fn refuses(&self, _host: &str) -> bool {
        false
    }
    /// A transfer was handed in over HTTP and let in. It is passed on to
    /// other nodes. This is called on a thread of its own (Go:
    /// `BroadcastNewTransaction`).
    fn transfer_taken(&self, _transfer: &Transaction) {}
    /// The nodes the owner named with `--connect`.
    fn operator_sources(&self) -> Vec<String> {
        Vec::new()
    }
    /// The seeds' download addresses, and then the network's further ones.
    fn seed_urls(&self) -> Vec<String> {
        Vec::new()
    }
    /// Whether a seed's download address is left out on this machine.
    fn skip_seed_on_this_machine(&self, _seed: &str) -> bool {
        false
    }
    /// Whether this node is private.
    fn is_private(&self) -> bool {
        false
    }
}

/// Work started on a thread of its own, which a test can wait for.
#[derive(Default)]
struct Background {
    running: Mutex<usize>,
    ended: Condvar,
}

/// The chain a node keeps.
pub struct Keeper {
    network: Network,
    /// Holds the chain still (Go: `StateMutex`).
    still: RwLock<()>,
    chain: Arc<StoredChain>,
    /// The transfers that wait for a block.
    pub waiting: Arc<Waiting>,
    /// What every address holds, for the pages that show it.
    pub balances: Arc<Balances>,
    /// The RandomX engine, with what it has already worked out.
    pub proofs: Proofs,
    pub clock: Arc<dyn Clock>,
    pub others: Arc<dyn Others>,
    /// The name of the chain file, for the sentences that name it.
    pub database_file: String,
    /// A pass is changing the chain: miners stop, and blocks arriving from
    /// other nodes are left for the pass to fetch (Go: `IsSyncingActive`).
    changing: AtomicBool,
    /// How often a pass has asked the node to stand still. Tests read it.
    pauses: AtomicI64,
    /// The height the node last chosen to catch up from reported.
    height_heard: Arc<AtomicI64>,
    pub requests: PassRequests,
    pub sources: Sources,
    pub download: Download,
    pub own_damage: OwnDamage,
    /// What the owner is to be told, oldest first, until somebody takes
    /// it. Past [`SAID_KEPT`] the oldest is let go.
    said: Mutex<VecDeque<Said>>,
    background: Arc<Background>,
}

/// How many sentences are kept for whoever shows them. A node tells its
/// owner a few things in each pass; if nothing took them they would
/// otherwise be kept without end.
pub const SAID_KEPT: usize = 1024;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Keeper {
    /// `threads` is how many cores may work on proofs at once: as many as
    /// mining may use.
    pub fn new(
        chain: StoredChain,
        engine: Box<dyn RandomX + Send + Sync>,
        threads: usize,
        clock: Arc<dyn Clock>,
        others: Arc<dyn Others>,
        database_file: &str,
    ) -> Self {
        // The balances are counted when the file is opened.
        let balances = Balances::new();
        balances.recount(&chain);
        Keeper {
            network: chain.network().clone(),
            still: RwLock::new(()),
            chain: Arc::new(chain),
            waiting: Arc::new(Waiting::new()),
            balances: Arc::new(balances),
            proofs: Proofs::new(engine, threads),
            clock,
            others,
            database_file: database_file.to_string(),
            changing: AtomicBool::new(false),
            pauses: AtomicI64::new(0),
            height_heard: Arc::new(AtomicI64::new(0)),
            requests: PassRequests::new(),
            sources: Sources::new(),
            download: Download::new(),
            own_damage: OwnDamage::new(),
            said: Mutex::new(VecDeque::new()),
            background: Arc::new(Background::default()),
        }
    }

    pub fn network(&self) -> &Network {
        &self.network
    }

    /// The file.
    pub(crate) fn reading(&self) -> &StoredChain {
        &self.chain
    }

    /// Holds the chain still until what this gives is let go. Nothing that
    /// adds or removes blocks runs meanwhile. Whoever holds it must not ask
    /// for it again.
    pub fn hold_still(&self) -> RwLockWriteGuard<'_, ()> {
        self.still.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until nothing is adding or removing blocks, and keeps it so
    /// until what this gives is let go. Others may read meanwhile (Go:
    /// `StateMutex.RLock`). Whoever holds it must not ask for the chain to
    /// be held still.
    pub(crate) fn read_still(&self) -> RwLockReadGuard<'_, ()> {
        self.still.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the file with whatever `read` asks of it. For the parts of a
    /// node that only look, and for tests.
    pub fn with_chain<A>(&self, read: impl FnOnce(&StoredChain) -> A) -> A {
        read(&self.chain)
    }

    /// Hands over the file itself, to be written to. Nothing in a node
    /// calls this outside this crate; a test uses it to make the damage a
    /// disk can do.
    pub fn with_file<A>(&self, change: impl FnOnce(&StoredChain) -> A) -> A {
        change(&self.chain)
    }

    /// The newest block. An empty block where it cannot be read (Go:
    /// `GetLatestBlockInternal`).
    pub fn tip(&self) -> Block {
        self.reading().tip().unwrap_or_default()
    }

    /// The height and identifier of the newest block, without reading the
    /// block itself where the small record of total work names it (Go:
    /// `latestTipID`).
    pub fn tip_id(&self) -> (i64, String) {
        self.reading().tip_id()
    }

    /// The newest block, read while nothing is changing the chain (Go:
    /// `GetLatestBlockInternal` under `StateMutex.RLock`).
    pub fn tip_while_still(&self) -> Block {
        let _still = self.still.read().unwrap_or_else(PoisonError::into_inner);
        self.tip()
    }

    pub fn height(&self) -> i64 {
        self.reading().height()
    }

    pub fn block_at(&self, height: i64) -> Option<Block> {
        self.reading().block_at(height)
    }

    /// The identifier of the block at a height, or nothing written at all
    /// where the chain holds none (Go: `GetBlockByHeightFromDB(h).Hash`).
    pub fn hash_at(&self, height: i64) -> String {
        self.block_at(height)
            .map_or_else(String::new, |block| block.hash)
    }

    /// The total work of the chain. Nought where it cannot be worked out,
    /// which claims nothing for this node's chain (Go: `TotalChainWork`).
    pub fn total_work(&self) -> u128 {
        self.reading().total_work().unwrap_or(0)
    }

    /// The total work, or why it cannot be said.
    pub(crate) fn total_work_checked(&self) -> Result<u128, Damage> {
        self.reading().total_work()
    }

    pub(crate) fn work_through_checked(&self, height: i64) -> Result<u128, Damage> {
        self.reading().work_through(height)
    }

    /// Whether a pass is changing the chain at this moment.
    pub fn is_changing(&self) -> bool {
        self.changing.load(Ordering::SeqCst)
    }

    pub(crate) fn set_changing(&self, changing: bool) {
        self.changing.store(changing, Ordering::SeqCst);
    }

    pub fn pauses(&self) -> i64 {
        self.pauses.load(Ordering::SeqCst)
    }

    pub fn height_heard(&self) -> i64 {
        self.height_heard.load(Ordering::SeqCst)
    }

    /// The same value, for the miner's hold to share: the Go program keeps
    /// one figure (`networkHeightHeard`) that a pass and the miner's
    /// readiness check both write, and that the download's progress and the
    /// miner's window both read.
    pub fn height_heard_shared(&self) -> Arc<AtomicI64> {
        Arc::clone(&self.height_heard)
    }

    pub(crate) fn set_height_heard(&self, height: i64) {
        self.height_heard.store(height, Ordering::SeqCst);
    }

    /// Tells the rest of the node that the chain is about to change under
    /// it. A pass does so only once it is about to remove or add blocks.
    /// Comparing chains disturbs nothing: otherwise anyone could idle a
    /// node's miner, and deafen it to new blocks, just by claiming a better
    /// chain again and again.
    pub(crate) fn pause_for_chain_change(&self) {
        self.pauses.fetch_add(1, Ordering::SeqCst);
        if self
            .changing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            self.say(Said::Pausing);
        }
    }

    pub(crate) fn say(&self, said: Said) {
        let mut kept = locked(&self.said);
        if kept.len() >= SAID_KEPT {
            kept.pop_front();
        }
        kept.push_back(said);
    }

    /// What was said since this was last asked, oldest first.
    pub fn take_said(&self) -> Vec<Said> {
        std::mem::take(&mut *locked(&self.said)).into()
    }

    /// Checks a block against every rule, by this node's clock.
    pub fn judge(&self, block: &Block) -> Verdict {
        self.reading().judge(block, self.clock.unix(), &self.proofs)
    }

    /// Stores a block on top of the newest block or in its place, and says
    /// whether it was stored (Go: `SaveBlockToStorageInternal`). Whoever
    /// calls it holds the chain still.
    pub fn store(&self, block: &Block) -> bool {
        // A block in the place of one this node holds: the one it holds
        // was counted in the balances already.
        let replaces = self.chain.height() >= block.height;
        let stored = self.chain.store(block.clone(), &self.proofs);
        match stored {
            Ok(()) => {
                // The transfers the block carries wait no longer.
                self.waiting.remove_confirmed(block);
                // A block that moves coins between addresses, takes the
                // place of another or brings a sweep is counted afresh
                // from the coins. One that holds only its reward is added.
                let swept = self
                    .chain
                    .sweep_records(block.height)
                    .map_or(true, |swept| !swept.is_empty());
                if replaces || swept || block.transactions.len() > 1 {
                    self.balances.recount(&self.chain);
                } else {
                    self.balances.add_reward_block(block);
                }
                self.others.block_stored(block);
                true
            }
            Err(error) => {
                if says_why(&error) {
                    self.say(Said::StorageRefusal {
                        height: block.height,
                        why: error.to_string(),
                    });
                }
                false
            }
        }
    }

    /// Takes every block above `target` off the chain and returns them,
    /// oldest first: all of them or none (Go:
    /// `rollbackChainToHeightLocked`). Whoever calls it holds the chain
    /// still.
    pub fn roll_back_to(&self, target: i64) -> Vec<Block> {
        let removed = self.chain.roll_back_to(target);
        match removed {
            Ok(removed) => {
                if !removed.is_empty() {
                    self.balances.recount(&self.chain);
                    // The transfers in the removed blocks go back to
                    // waiting. Their senders were told they were sent, and
                    // unless the blocks that replace these carry them too
                    // they would otherwise be lost without a word. It is
                    // done here, before the chain is let go of: the Go
                    // program does it on a thread of its own, and until
                    // that thread had run the page of coins showed the
                    // coins these transfers spend as free (the second
                    // outside review, part 5, F-07). Only the telling of
                    // others is left to a thread of its own.
                    for block in &removed {
                        for transfer in block.transactions.iter().skip(1) {
                            let _ = admit_to(
                                &self.waiting,
                                &self.network,
                                &self.chain,
                                &*self.clock,
                                transfer.clone(),
                            );
                        }
                    }
                    let (others, blocks) = (Arc::clone(&self.others), removed.clone());
                    self.in_background(move || others.blocks_removed(&blocks));
                }
                removed
            }
            Err(Damage(why)) => {
                // Nothing was removed: the newest block is where it was.
                self.say(Said::CouldNotRollBack { target, why });
                Vec::new()
            }
        }
    }

    /// Puts back blocks that were taken off, after first removing whatever
    /// replaced them (Go: `restoreChainLocked`). Whoever calls it holds the
    /// chain still.
    pub(crate) fn restore(&self, ancestor: i64, original: &[Block]) {
        self.roll_back_to(ancestor);
        for block in original {
            if !self.store(block) {
                self.say(Said::CouldNotPutBack {
                    height: block.height,
                });
                return;
            }
        }
    }

    /// Takes a transfer in among those that wait for a block, if it could
    /// be mined on the chain as it stands. This is the only way one enters
    /// (Go: `AdmitTransactionToMempool`).
    pub fn admit_transfer(&self, transfer: Transaction) -> Result<(), NotAdmitted> {
        self.admit_transfer_judged(transfer)
            .map_err(|refused| refused.why)
    }

    /// [`Keeper::admit_transfer`], which also says of a transfer it does
    /// not take whether the transfer was sound in itself: the answer of
    /// the check made at the door, for whoever holds a sender to it.
    pub fn admit_transfer_judged(&self, transfer: Transaction) -> Result<(), Refused> {
        admit_to(
            &self.waiting,
            &self.network,
            &self.chain,
            &*self.clock,
            transfer,
        )
    }

    /// The waiting transfers a miner puts in a block on the newest block,
    /// at most `limit` of them, with their total fee in units (Go:
    /// `SelectMempoolTransactionsForBlock`).
    pub fn transfers_for_block(&self, limit: usize) -> (Vec<Transaction>, i64) {
        self.waiting.select_for_block(
            &self.network,
            limit,
            next_height(&self.chain),
            &OneLook(&self.chain),
            self.clock.instant(),
        )
    }

    /// The same choice, made once for a newest block and used again for
    /// five seconds by every mining thread (Go: `selectionForTip`).
    pub fn transfers_for_block_on(&self, tip_hash: &str, limit: usize) -> (Vec<Transaction>, i64) {
        self.waiting
            .selection_for_tip(tip_hash, limit, &|| self.clock.instant(), || {
                self.transfers_for_block(limit)
            })
    }

    /// Tells the owner that the node's own file is in the way, at most once
    /// in ten minutes for each kind of trouble.
    pub fn say_own_damage(&self, kind: &str, what: &str) {
        if self.own_damage.may_say(kind, self.clock.instant()) {
            self.say(Said::OwnDamage(own_damage_sentence(
                what,
                &self.database_file,
            )));
        }
    }

    /// Tells the owner that a block could not be checked or stored because
    /// of this node's own file, and holds nothing off.
    pub(crate) fn say_block_trouble(&self, block: &Block) {
        self.say_own_damage("block", &block_trouble(block.height));
    }

    /// A block could not be checked or stored because of this node's own
    /// file, while `tip_hash` was its newest block.
    fn own_trouble_with_block(&self, block: &Block, tip_hash: &str) {
        self.own_damage
            .note_block_not_checkable(tip_hash, self.clock.instant());
        self.say_block_trouble(block);
    }

    /// Checks a block that is to follow the newest block and stores it.
    /// Every block that is added one at a time comes through here. It says
    /// whether the block was placed, and what the check of it found. The
    /// verdict is "not judged" whenever the block was not checked at all:
    /// the chain was being changed, or the block does not stand on the
    /// newest block.
    pub fn place_on_tip_judged(&self, block: &Block) -> (bool, Verdict) {
        let (placed, verdict, _) = self.place_on_tip_seen(block);
        (placed, verdict)
    }

    /// [`Keeper::place_on_tip_judged`], which also says whether the block
    /// was left unchecked because, with the chain held still, it did not
    /// stand on the newest block. A caller that looked at the newest block
    /// first learns from it that the newest block changed in between.
    pub fn place_on_tip_seen(&self, block: &Block) -> (bool, Verdict, bool) {
        let _still = self.hold_still();
        if self.is_changing() {
            self.requests.note_missed();
            return (false, Verdict::NotJudged, false);
        }
        let tip = self.tip();
        if block.height != tip.height.wrapping_add(1) || block.prev_hash != tip.hash {
            return (false, Verdict::NotJudged, true);
        }
        let mut verdict = self.judge(block);
        if verdict == Verdict::Sound && !self.store(block) {
            // Checked a moment ago and found sound, with the chain held
            // still in between, and yet it could not be stored. Storing
            // makes the same checks again, against the same coins, so what
            // stopped it is this node's own.
            verdict = Verdict::OwnDamage;
        }
        if verdict == Verdict::OwnDamage {
            self.own_trouble_with_block(block, &tip.hash);
        }
        (verdict == Verdict::Sound, verdict, false)
    }

    /// [`Keeper::place_on_tip_judged`] for a caller with nobody to hold to
    /// what the check found.
    pub fn place_on_tip(&self, block: &Block) -> bool {
        self.place_on_tip_judged(block).0
    }

    /// Starts work on a thread of its own.
    pub(crate) fn in_background(&self, work: impl FnOnce() + Send + 'static) {
        // Counted down whatever becomes of the work.
        struct Ended(Arc<Background>);
        impl Drop for Ended {
            fn drop(&mut self) {
                *locked(&self.0.running) -= 1;
                self.0.ended.notify_all();
            }
        }
        *locked(&self.background.running) += 1;
        let ended = Ended(Arc::clone(&self.background));
        // The work is kept where both this thread and the new one can
        // reach it. A machine that will not start one more thread refuses
        // here, where a goroutine cannot be refused. The work is then done
        // at once by whoever asked, which is late for no one.
        type Work = Box<dyn FnOnce() + Send>;
        let kept: Arc<Mutex<Option<Work>>> = Arc::new(Mutex::new(Some(Box::new(work))));
        let for_thread = Arc::clone(&kept);
        let started = std::thread::Builder::new().spawn(move || {
            let _ended = ended;
            let work = locked(&for_thread).take();
            if let Some(work) = work {
                work();
            }
        });
        if started.is_err() {
            // The thread was never made, and what it was to count down was
            // let go with it: the count is right already.
            let work = locked(&kept).take();
            if let Some(work) = work {
                work();
            }
        }
    }

    /// Waits until nothing started in the background is still running. The
    /// program never waits; tests do.
    pub fn wait_for_background(&self) {
        let mut running = locked(&self.background.running);
        while *running > 0 {
            running = self
                .background
                .ended
                .wait(running)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The height the next block will have, as the Go program works it out
/// for waiting transfers: one above the newest block, and 1 where the
/// newest block cannot be read (Go: `GetLatestBlockInternal().Index + 1`).
fn next_height(chain: &StoredChain) -> i64 {
    chain.tip().unwrap_or_default().height.wrapping_add(1)
}

/// The coins of a chain file, all from one look at it.
struct OneLook<'a>(&'a StoredChain);

impl CoinView for OneLook<'_> {
    fn look(&self, read: &mut dyn FnMut(Lookup<'_>)) -> bool {
        self.0.with_coins(|lookup| read(lookup)).is_ok()
    }
}

/// Takes a transfer in among those that wait, by the chain as it stands. A
/// coin that cannot be read is taken for no coin, as the Go program takes
/// it here; a file whose coins cannot be looked at at all refuses every
/// transfer with the Go program's words for it.
fn admit_to(
    waiting: &Waiting,
    network: &Network,
    chain: &StoredChain,
    clock: &dyn Clock,
    transfer: Transaction,
) -> Result<(), Refused> {
    waiting.admit_judged(
        network,
        transfer,
        next_height(chain),
        &OneLook(chain),
        clock.instant(),
    )
}

/// Whether the reason a block was not stored is said to the owner. The Go
/// program says it of a block that fails a check or meets damage, and says
/// nothing of a block that merely has no place: one already stored, one
/// below the newest, one that lost to the block in its place.
fn says_why(error: &StoreError) -> bool {
    !matches!(
        error,
        StoreError::FirstBlockIsNeverStored(_)
            | StoreError::BelowTheTip { .. }
            | StoreError::DoesNotFollowTheTip { .. }
            | StoreError::AlreadyStored
            | StoreError::LowerHashSiblingStored(_)
            | StoreError::DoesNotAttach(_)
    )
}

impl cvn_net::chain::Chain for Keeper {
    fn tip(&self) -> (i64, String) {
        let tip = Keeper::tip(self);
        (tip.height, tip.hash)
    }

    fn block_at(&self, height: i64) -> Option<Block> {
        Keeper::block_at(self, height)
    }

    fn is_changing(&self) -> bool {
        Keeper::is_changing(self)
    }

    fn work_through(&self, height: i64) -> String {
        self.work_through_checked(height).unwrap_or(0).to_string()
    }

    fn held_still(&self, read: &mut dyn FnMut()) {
        let _still = self.still.read().unwrap_or_else(PoisonError::into_inner);
        read();
    }
}
