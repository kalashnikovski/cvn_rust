//! The rules applied block after block: judging a block, storing it, and
//! taking it off.
//!
//! The rules here read a chain through its records (see `records.rs`) and do
//! not ask where those are kept. [`Chain`] keeps them in memory and writes
//! nothing to disk; a node's file keeps the same things, and is read by the
//! same rules.
//!
//! Order within a block, so that every node works out the same figures: the
//! vault's payout is worked out from the vault as it stood after the block
//! before and taken out; the block's transfers spend and make coins; then the
//! coins that reach the sweep age at this block are swept; and last, the
//! sweep's share and anything the block left unclaimed are put in the vault.
//!
//! A block is stored on top of the newest block or in its place, and nowhere
//! else. Beside every block the chain keeps what is needed to take it off
//! again: the coins its transfers spent, as they were, and the coins its
//! sweep touched, as they were. Taking a block off undoes the sweep first,
//! since the sweep was the last thing the block did, then removes the coins
//! the block made, then puts back the coins it spent.
//!
//! Every change is worked out whole before any of it is made (a `Change`).
//! A record that is needed and is missing, or cannot be read, stops the
//! change, and the chain stays as it was. In memory that never happens.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use num_bigint::BigUint;

use crate::amount::{Amount, AmountError, MAX_AMOUNT_UNITS, add_units};
use crate::block::{
    block_hash, block_size_bytes, block_work, check_block_format, check_reward_format, sibling_wins,
};
use crate::difficulty::{BlockSummary, ChainHistory, HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS};
use crate::economics::{BlockAccounting, TX_MAX_PER_BLOCK};
use crate::hash::sha256_hex;
use crate::network::{Network, PowAlgorithm};
use crate::pow::{RandomX, judge_proof};
pub use crate::records::SweptCoin;
use crate::records::{
    Change, Damage, Records, StoredBlock, Unreadable, coin_record_sound, first_coin,
    spent_coins_of, swept_coins, vault_units_after, work_from_blocks,
};
use crate::transfer::{
    BlockRuleError, Coin, SpentCoin, check_transfer_format, coin_key, validate_block_transactions,
    version_is_refused_at,
};
use crate::wire::Block;

/// How much of a competing branch is examined at most when it is measured.
pub const MAX_CANDIDATE_BRANCH_BLOCKS: usize = 20_000;

/// What a node can say of a block it was asked to check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The block was not accepted, and that says nothing against it or
    /// against whoever sent it: it does not stand on a block this node
    /// holds, or it is dated ahead of this node's clock, or its proof of
    /// work fails (which is dealt with where the block came in).
    NotJudged,
    /// The block keeps every rule, and may be stored.
    Sound,
    /// The block stands on a block this node holds, and breaks a rule that
    /// every node reads the same way. No honest node passes such a block on.
    BreaksARule,
    /// The block could not be checked because of something on this node's
    /// own side. The block is not accepted, and is not at fault.
    OwnDamage,
}

/// Why a block was not stored.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("block #{0}: the first block is written once and is never stored again")]
    FirstBlockIsNeverStored(i64),
    #[error("block #{height} is below stored tip #{tip}")]
    BelowTheTip { height: i64, tip: i64 },
    #[error("block #{height} does not follow stored tip #{tip}")]
    DoesNotFollowTheTip { height: i64, tip: i64 },
    #[error("block already stored")]
    AlreadyStored,
    #[error("lower-hash sibling already stored at #{0}")]
    LowerHashSiblingStored(i64),
    #[error("block #{0}: its identifier or its proof of work is not valid")]
    IdentifierOrProof(i64),
    #[error("block #{0} does not attach to the stored parent")]
    DoesNotAttach(i64),
    #[error("block #{0} is not dated after its parent")]
    NotDatedAfterParent(i64),
    #[error("block #{height} claims difficulty {claimed} where the rule gives {expected}")]
    WrongDifficulty {
        height: i64,
        claimed: i64,
        expected: i64,
    },
    #[error(transparent)]
    Rules(#[from] BlockRuleError),
    #[error("block #{0} pays more than it is allowed")]
    PaysMoreThanAllowed(i64),
    #[error(transparent)]
    Amount(#[from] AmountError),
    #[error("coin {0} cannot be swept as it stands: this chain's own records are damaged")]
    SweepDamage(String),
    /// A coin the block's transfers were held against is kept by this node
    /// and cannot be read. The block is not at fault.
    #[error("coin {0} is kept by this node and cannot be read: this node's database is damaged")]
    CoinCannotBeRead(String),
    /// Something this node keeps, and needs for this block, is missing or
    /// cannot be read. The block is not at fault.
    #[error(transparent)]
    OwnDamage(#[from] Damage),
}

impl StoreError {
    /// Whether the store itself met something wrong on this node's own
    /// side: a record that is missing, cannot be read or does not fit.
    ///
    /// "No" here does not mean the block is at fault. Whether a block is to
    /// be held against anyone is for the verdict alone, which a node asks
    /// for first, as the Go program does.
    pub fn is_own_damage(&self) -> bool {
        matches!(
            self,
            StoreError::OwnDamage(_) | StoreError::SweepDamage(_) | StoreError::CoinCannotBeRead(_)
        )
    }
}

/// Whether another node's chain should be preferred to this one. Work
/// decides when the other node reports it; otherwise height does.
pub fn peer_chain_is_better(
    peer_height: i64,
    peer_work: Option<&BigUint>,
    local_height: i64,
    local_work: u128,
) -> bool {
    if peer_height <= 0 {
        return false;
    }
    match peer_work {
        Some(work) => *work > BigUint::from(local_work),
        None => peer_height > local_height,
    }
}

// ---------------------------------------------------------------------------
// The rules, over a chain's records
// ---------------------------------------------------------------------------

/// A chain's blocks as the difficulty rule reads them. A block that is
/// missing or cannot be read is "not held", and the rule goes on without it.
struct History<'a, R: ?Sized>(&'a R);

impl<R: Records + ?Sized> ChainHistory for History<'_, R> {
    fn summary_at(&self, height: i64) -> Option<BlockSummary> {
        held_block(self.0, height).map(|block| BlockSummary::from(&*block))
    }
}

/// The block a chain holds at a height, if it holds one that can be read.
fn held_block<R: Records + ?Sized>(records: &R, height: i64) -> Option<Cow<'_, Block>> {
    records.block(height).ok().flatten()
}

/// The identifier of the block that is the RandomX key at a height, or an
/// empty text if the chain does not hold that block.
fn key_block_hash<R: Records + ?Sized>(network: &Network, records: &R, height: i64) -> String {
    held_block(records, network.pow_key_height(height))
        .map_or_else(String::new, |block| block.hash.clone())
}

/// Whether a chain holds this very block at the block's own height.
pub fn holds_block<R: Records + ?Sized>(records: &R, block: &Block) -> bool {
    !block.hash.is_empty()
        && held_block(records, block.height).is_some_and(|held| held.hash == block.hash)
}

/// The difficulty the block after the one at `held_height` would need if it
/// were dated `timestamp`, or nothing if that block cannot be read.
pub fn next_difficulty_on<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    held_height: i64,
    timestamp: i64,
) -> Option<i64> {
    let tip = held_block(records, held_height)?;
    Some(network.next_difficulty(&History(records), &BlockSummary::from(&*tip), timestamp))
}

/// The difficulty a block built on `tip` would need if it were dated
/// `timestamp`. The block before it is the one handed in, whatever the
/// chain holds at that height by now; the blocks further back are read from
/// the chain. A miner asks this for the block it took as the newest when it
/// began, as the Go program's miner does (`CalculateNextDifficulty`).
pub fn next_difficulty_from<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    tip: &Block,
    timestamp: i64,
) -> i64 {
    network.next_difficulty(&History(records), &BlockSummary::from(tip), timestamp)
}

/// The difficulty asked of a block that claims to stand on the newest
/// block, or beside it on the same parent, where this chain can say it for
/// certain (Go: the middle of `blockCarriesBadWork`, which is read with the
/// chain held still). Nothing for a block that does neither. Nothing either
/// where the block's difficulty is not the one worked out and a block the
/// rule reads was not there to be read: the figure is then no reason to
/// call anybody's block bad.
pub fn difficulty_asked_of<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    tip_height: i64,
    block: &Block,
) -> Option<i64> {
    let tip = held_block(records, tip_height)?;
    if tip.hash.is_empty() {
        return None;
    }
    // The block this one builds on, if it is held: the newest block, or
    // the newest block's parent when the block is a rival of the newest.
    let parent = if block.height == tip.height.wrapping_add(1) && block.prev_hash == tip.hash {
        tip
    } else if block.height == tip.height
        && block.prev_hash == tip.prev_hash
        && block.hash != tip.hash
        && tip.height > 0
    {
        // A block that cannot be read is an empty one to the Go program,
        // and its empty identifier is compared like any other.
        let parent =
            held_block(records, tip.height - 1).unwrap_or_else(|| Cow::Owned(Block::default()));
        if parent.hash != block.prev_hash {
            return None;
        }
        parent
    } else {
        return None;
    };
    let history = History(records);
    let summary = BlockSummary::from(&*parent);
    let expected = network.next_difficulty(&history, &summary, block.timestamp);
    (block.difficulty == expected || network.difficulty_records_readable(&history, &summary))
        .then_some(expected)
}

/// Whether a block of which the difficulty `expected` is asked is certainly
/// one no honest node could pass on: it claims another difficulty, its
/// identifier is not its own, or its proof of work does not meet the
/// difficulty (Go: the end of `blockCarriesBadWork`). A proof that could
/// not be checked here, for want of the key block or of an engine, is not a
/// false proof.
pub fn work_is_false<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    block: &Block,
    expected: i64,
    engine: &dyn RandomX,
) -> bool {
    work_is_false_under(
        network,
        block,
        expected,
        &key_block_hash(network, records, block.height),
        engine,
    )
}

/// [`work_is_false`] with the identifier of the key block handed in. It is
/// empty where the chain does not hold that block, or cannot be read at
/// all: a RandomX proof is then not checked, and what needs no key is
/// judged all the same (the fast hash, a nonce out of range, a difficulty
/// below the least allowed).
pub fn work_is_false_under(
    network: &Network,
    block: &Block,
    expected: i64,
    key_block_hash: &str,
    engine: &dyn RandomX,
) -> bool {
    if block.difficulty != expected || block.hash != block_hash(network, block) {
        return true;
    }
    let proof = judge_proof(network, block, expected, key_block_hash, engine);
    proof.checked && !proof.valid
}

/// A coin as a block check sees it, noting in `damaged` a coin that is kept
/// and cannot be read, or is kept with an amount no coin can have. What is
/// answered about each coin is the same with or without the note: a coin
/// that cannot be read is answered as no coin, and a block that spends it is
/// not accepted. The note is there so that "the block spends a coin that
/// does not exist", which is the block's fault, can be told from "this node
/// cannot read one of its own coins", which is not.
fn coin_noting<R: Records + ?Sized>(records: &R, key: &str, damaged: &Cell<bool>) -> Option<Coin> {
    match records.coin(key) {
        Ok(Some(coin)) => {
            // Every coin was checked when it was made. One that reads as
            // having an amount no coin can have was not written that way.
            if !coin_record_sound(&coin) {
                damaged.set(true);
            }
            Some(coin)
        }
        Ok(None) => None,
        Err(Unreadable) => {
            damaged.set(true);
            None
        }
    }
}

/// The coins as they stood before the newest block was stored: the coins it
/// made are hidden, and the coins it spent or its sweep changed are seen as
/// they were. This is what a block for the newest block's own place is held
/// against.
struct BeforeNewest {
    restored: HashMap<String, Coin>,
    created: HashSet<String>,
}

impl BeforeNewest {
    /// Works out what the newest block changed, from the block and the
    /// records kept beside it.
    fn of<R: Records + ?Sized>(
        network: &Network,
        records: &R,
        newest: &Block,
    ) -> Result<Self, Damage> {
        let created = newest
            .transactions
            .iter()
            .flat_map(|tx| (0..tx.outputs.len()).map(|index| format!("{}_{index}", tx.id)))
            .collect();
        // The coins the newest block spent, as they were; then the coins its
        // sweep changed, seen as they were before it, with whatever was set
        // aside on them then.
        let mut restored = HashMap::new();
        for record in spent_coins_of(records, newest)?.iter() {
            restored.insert(record.key.clone(), record.coin.clone());
        }
        for record in swept_coins(network, records, newest.height)?.iter() {
            restored.insert(record.key.clone(), record.before.clone());
        }
        Ok(BeforeNewest { restored, created })
    }

    /// A coin as it stood then. `kept_now` is asked for a coin the newest
    /// block did not touch.
    fn coin(&self, key: &str, kept_now: impl FnOnce() -> Option<Coin>) -> Option<Coin> {
        match self.restored.get(key) {
            Some(coin) => Some(coin.clone()),
            None if self.created.contains(key) => None,
            None => kept_now(),
        }
    }
}

/// A coin as it stood before the newest block was stored, if there was such
/// a coin then. It cannot be said without the newest block and the records
/// kept beside it.
pub fn coin_before_newest_on<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    held_height: i64,
    key: &str,
) -> Result<Option<Coin>, Damage> {
    let Some(newest) = held_block(records, held_height) else {
        return Err(Damage(format!(
            "the newest block, #{held_height}, cannot be read: this node's database is damaged"
        )));
    };
    let before = BeforeNewest::of(network, records, &newest)?;
    Ok(before.coin(key, || records.coin(key).ok().flatten()))
}

/// Checks a block against every rule and says why it failed, if it did.
/// `held_height` is the height of the block this node takes for its newest,
/// and `now` is this node's clock, in seconds since 1970.
///
/// A verdict of "breaks a rule" is given only where every record the check
/// read was there to be read. Where one was not, the block is not at fault.
pub fn judge_block<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    held_height: i64,
    block: &Block,
    now: i64,
    engine: &dyn RandomX,
) -> Verdict {
    // There is exactly one first block, and the program builds it itself.
    // Nothing else at height 0, or below it, is a block.
    if block.height <= 0 {
        let is_genesis = block.height == 0
            && block.hash == network.genesis_block().hash
            && block.hash == block_hash(network, block);
        return if is_genesis {
            Verdict::Sound
        } else {
            Verdict::NotJudged
        };
    }
    if check_block_format(block).is_err() {
        return Verdict::BreaksARule;
    }
    // A block is judged against its parent, which must be the block held at
    // the height below.
    //
    // Go: `judgeBlock` takes a parent that is there and cannot be read for a
    // parent that is not held, and leaves the block "not judged". That is
    // mended here: a record that is there and cannot be read is this node's
    // own damage, like every other record the check needs. A parent that is
    // not held leaves the block "not judged", as before. (Number 27 in
    // `PARITY.md`.)
    let parent = match records.block(block.height - 1) {
        Ok(Some(held)) if !held.hash.is_empty() => held,
        Ok(_) => return Verdict::NotJudged,
        Err(Unreadable) => return Verdict::OwnDamage,
    };
    // A failure of the checks that follow says something about the block
    // only if the block held at the height below is the one it names as its
    // parent.
    let broken = if parent.hash == block.prev_hash {
        Verdict::BreaksARule
    } else {
        Verdict::NotJudged
    };
    // A block must move time forward, and may not be dated far ahead of the
    // clock: a later date is what eases difficulty.
    if block.timestamp <= parent.timestamp {
        return broken;
    }
    if block.timestamp > now.saturating_add(HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS) {
        // The one check that reads the clock. The same block is good a
        // little later, so this is never held against it.
        return Verdict::NotJudged;
    }
    let history = History(records);
    let parent_summary = BlockSummary::from(&*parent);
    let expected_difficulty = network.next_difficulty(&history, &parent_summary, block.timestamp);
    if block.difficulty != expected_difficulty {
        // Where a block the rule reads was not to be had, the rule went on
        // with a figure of its own, and the comparison says nothing about
        // the block.
        return if broken == Verdict::BreaksARule
            && !network.difficulty_records_readable(&history, &parent_summary)
        {
            Verdict::OwnDamage
        } else {
            broken
        };
    }
    // The cheap check first: the identifier must be the block's own. Only
    // then the proof of work, which under RandomX costs real time.
    if block.hash != block_hash(network, block) {
        return broken;
    }
    let proof = judge_proof(
        network,
        block,
        expected_difficulty,
        &key_block_hash(network, records, block.height),
        engine,
    );
    if !proof.valid {
        return if !proof.checked && broken == Verdict::BreaksARule {
            Verdict::OwnDamage
        } else {
            Verdict::NotJudged
        };
    }
    if block.transactions.is_empty() {
        return broken;
    }
    // Transfers can only be judged against the coins as they stand just
    // before this block. That is known when the block sits on the newest
    // block, or competes with the newest block for the same parent; anything
    // else is settled by comparing whole chains.
    let Some(tip) = held_block(records, held_height) else {
        return Verdict::NotJudged;
    };
    let before_newest = if block.height == tip.height.wrapping_add(1) && block.prev_hash == tip.hash
    {
        None
    } else if block.height == tip.height && block.prev_hash == tip.prev_hash {
        match BeforeNewest::of(network, records, &tip) {
            Ok(before) => Some(before),
            // Not a fault in the block: this node cannot say what its coins
            // were before its newest block.
            Err(_) => return Verdict::OwnDamage,
        }
    } else {
        return Verdict::NotJudged;
    };
    // In both cases the block's parent is held at the height below it, and
    // the record of the vault after it is this node's own.
    let Ok(vault_before) = vault_units_after(records, block.height - 1, &block.prev_hash) else {
        return Verdict::OwnDamage;
    };
    let damaged = Cell::new(false);
    let coin = |key: &str| match &before_newest {
        Some(before) => before.coin(key, || coin_noting(records, key, &damaged)),
        None => coin_noting(records, key, &damaged),
    };
    let Ok((accounting, _)) = validate_block_transactions(network, block, &coin, vault_before)
    else {
        return if holds_block(records, block) {
            // A second copy of a block the chain holds is not a bad block.
            Verdict::NotJudged
        } else if damaged.get() {
            // One of the coins the check looked up is kept by this node and
            // cannot be read. Whatever the check then said of the block is
            // not to be believed.
            Verdict::OwnDamage
        } else {
            broken
        };
    };
    // The reward, in whole units with no tolerance.
    let mut claimed = 0i64;
    for output in block.transactions[0].outputs.iter() {
        if !(0..=MAX_AMOUNT_UNITS).contains(&output.amount.units()) {
            return broken;
        }
        claimed = claimed.wrapping_add(output.amount.units());
    }
    if claimed > accounting.subsidy_units() + accounting.miner_fee_units {
        return broken;
    }
    Verdict::Sound
}

/// Reverses, in `coins`, what storing `block` did to the coins: the coins
/// its sweep touched are put back as they were, the coins it made are
/// removed and the coins it spent are put back.
///
/// The records are read first, so that nothing has been changed if one of
/// them is missing, cannot be read or does not fit the block. The caller
/// must then give up the whole change: a block half undone leaves coins that
/// belong to no chain.
fn undo_coin_changes<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    block: &Block,
    coins: &mut BTreeMap<String, Option<Coin>>,
) -> Result<(), Damage> {
    let spent = spent_coins_of(records, block)?;
    let swept = swept_coins(network, records, block.height)?;
    // The sweep was the last thing the block did, so it is undone first.
    for record in swept.iter() {
        coins.insert(record.key.clone(), Some(record.before.clone()));
    }
    for tx in block.transactions.iter() {
        for index in 0..tx.outputs.len() {
            coins.insert(format!("{}_{index}", tx.id), None);
        }
    }
    for record in spent.iter() {
        coins.insert(record.key.clone(), Some(record.coin.clone()));
    }
    Ok(())
}

/// Sweeps, in `coins`, every coin that reaches the sweep age at the block of
/// this height. Returns the units that go to the vault (what was set aside
/// one interval ago and not taken back; never what is set aside now) and the
/// coins the sweep touched.
fn sweep<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    coins: &mut BTreeMap<String, Option<Coin>>,
    height: i64,
) -> Result<(i64, Vec<SweptCoin>), StoreError> {
    if !network.sweeps() {
        return Ok((0, Vec::new()));
    }
    let born_at = height - network.economics.sweep_interval_blocks;
    if born_at < 1 {
        return Ok((0, Vec::new()));
    }
    // A block of the chain that is gone or cannot be read is never taken for
    // a block that made no coins.
    let Some(born) = held_block(records, born_at) else {
        return Err(Damage(format!(
            "block #{born_at} is missing or cannot be read during the sweep: this node's database is damaged"
        ))
        .into());
    };
    let earlier = swept_coins(network, records, born_at)?;
    // Candidates: coins made by the block at `born_at`, then coins that
    // block's own sweep gave a new date. The order is fixed, so every node
    // does the same.
    let made = born
        .transactions
        .iter()
        .flat_map(|tx| (0..tx.outputs.len()).map(|index| format!("{}_{index}", tx.id)));
    let candidates = made.chain(
        earlier
            .iter()
            .filter(|coin| coin.kept)
            .map(|coin| coin.key.clone()),
    );

    let mut to_vault = 0i64;
    let mut touched = Vec::new();
    let mut seen = HashSet::new();
    for key in candidates {
        if !seen.insert(key.clone()) {
            continue;
        }
        let kept_now = match coins.get(&key) {
            Some(changed) => changed.clone(),
            None => match records.coin(&key) {
                Ok(kept) => kept,
                // A coin that is due and cannot be read is never passed
                // over: every other node sweeps it at this block.
                Err(Unreadable) => return Err(StoreError::SweepDamage(key)),
            },
        };
        let Some(coin) = kept_now else {
            continue; // already spent, and anything set aside on it with it
        };
        if !coin.amount.is_valid_fee() {
            return Err(StoreError::SweepDamage(key));
        }
        if coin.age != born_at {
            continue; // moved or swept since: its date is another block's
        }
        if coin.held_units < 0 {
            return Err(StoreError::SweepDamage(key)); // cannot arise: only the sweep writes the figure
        }
        // What was set aside one interval ago was not taken back: it is the
        // vault's now.
        let expired = coin.held_units;
        // A new part is set aside: a fifth, or all of a coin too small to
        // lose a fifth and still be a coin.
        let (set_aside, stays) = network.sweep_amounts(coin.amount.units());
        if expired == 0 && set_aside == 0 {
            return Err(StoreError::SweepDamage(key));
        }
        let kept = stays > 0 || set_aside > 0;
        let after = kept.then(|| Coin {
            amount: Amount::from_units(stays),
            recipient: coin.recipient.clone(),
            age: height,
            held_units: set_aside,
        });
        // Where nothing stays, all of the coin was set aside one interval
        // ago and nobody came for it. It is the vault's now.
        coins.insert(key.clone(), after);
        to_vault = add_units(to_vault, expired)?;
        touched.push(SweptCoin {
            key,
            before: coin,
            kept,
        });
    }
    Ok((to_vault, touched))
}

/// Works out what storing a block changes: the block goes on top of the
/// newest block, or in its place; its transfers spend and make coins, the
/// coins that are due are swept, and the vault is settled.
///
/// A block for the newest block's place takes it if it stands on another
/// parent, or has more work, or the same work and the lower identifier.
///
/// This checks less than the verdict does: it does not read the clock, so a
/// block dated ahead of it is not refused here. A node asks for the verdict
/// first.
pub fn plan_store<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    block: Block,
    engine: &dyn RandomX,
) -> Result<Change, StoreError> {
    let height = block.height;
    // The first block is written once, when the chain is made, and is never
    // stored again or replaced.
    if height <= 0 {
        return Err(StoreError::FirstBlockIsNeverStored(height));
    }
    // A block carries its own difficulty; the proof check holds it to the
    // network's lowest.
    if block.hash != block_hash(network, &block) {
        return Err(StoreError::IdentifierOrProof(height));
    }
    let proof = judge_proof(
        network,
        &block,
        block.difficulty,
        &key_block_hash(network, records, height),
        engine,
    );
    if !proof.valid {
        return Err(StoreError::IdentifierOrProof(height));
    }
    // A block is stored on top of the newest block or in its place, and
    // nowhere else. The height the records give must itself be sound: with
    // none, a block could take the place of an old one while the blocks
    // above it, and their coins, stayed.
    let tip = records.newest_height()?;
    if height < tip {
        return Err(StoreError::BelowTheTip { height, tip });
    }
    if height > tip.wrapping_add(1) {
        return Err(StoreError::DoesNotFollowTheTip { height, tip });
    }

    // Everything from here on is worked out apart from the chain, so that a
    // block refused part-way leaves the chain as it was.
    let mut coins: BTreeMap<String, Option<Coin>> = BTreeMap::new();
    let mut taken_off = Vec::new();
    match records.block(height) {
        // Not "the same block again": nothing says what the block in this
        // place is, so it can neither be kept nor taken off.
        Err(Unreadable) => {
            return Err(Damage(format!(
                "the block stored at #{height} cannot be read: this node's database is damaged"
            ))
            .into());
        }
        Ok(Some(old)) => {
            if old.hash == block.hash {
                // The very same block is already stored. Nothing to do.
                return Err(StoreError::AlreadyStored);
            }
            // Same parent, and the block already stored wins the tie-break:
            // it is kept.
            if old.prev_hash == block.prev_hash && sibling_wins(&old, &block) {
                return Err(StoreError::LowerHashSiblingStored(height));
            }
            // Take back the coins the old block made and return the ones it
            // spent.
            undo_coin_changes(network, records, &old, &mut coins)?;
            taken_off.push(height);
        }
        Ok(None) => {}
    }
    let Some(parent) = held_block(records, height - 1).filter(|held| held.hash == block.prev_hash)
    else {
        return Err(StoreError::DoesNotAttach(height));
    };
    // Go: `SaveBlockToStorageInternal` does not look at a block's date and
    // does not work out the difficulty the block should have, so a block
    // that claims more difficulty than the rule gives, and has done that
    // work, would be stored. That is mended here: the store too holds a
    // block to a date after its parent's and to the difficulty the rule
    // gives. The clock is not read here; a date ahead of it is for the
    // verdict alone. (Number 20 in `PARITY.md`.)
    if block.timestamp <= parent.timestamp {
        return Err(StoreError::NotDatedAfterParent(height));
    }
    let history = History(records);
    let parent_summary = BlockSummary::from(&*parent);
    let expected = network.next_difficulty(&history, &parent_summary, block.timestamp);
    // Where a block the rule reads was not to be had, the rule went on with
    // a figure of its own, and no block is held to that here: the store
    // then asks no more than it did before, so that a node whose file is
    // damaged can still put back blocks of its own that it took off.
    if block.difficulty != expected
        && network.difficulty_records_readable(&history, &parent_summary)
    {
        return Err(StoreError::WrongDifficulty {
            height,
            claimed: block.difficulty,
            expected,
        });
    }
    let vault_before = vault_units_after(records, height - 1, &block.prev_hash)?;
    // Final gate: every transfer against the coins exactly as they stand.
    //
    // Go: `SaveBlockToStorageInternal` reads a coin it cannot read as no
    // coin, and refuses the block that spends it with "coin does not
    // exist", as if the block were at fault. That is mended here: the first
    // coin that is kept and cannot be read is noted, and a block that then
    // fails is refused for that, with an error of its own. (Number 28 in
    // `PARITY.md`.)
    let unreadable: RefCell<Option<String>> = RefCell::new(None);
    let checked = validate_block_transactions(
        network,
        &block,
        &|key| match coins.get(key) {
            Some(changed) => changed.clone(),
            None => records.coin(key).unwrap_or_else(|Unreadable| {
                unreadable
                    .borrow_mut()
                    .get_or_insert_with(|| key.to_string());
                None
            }),
        },
        vault_before,
    );
    let (accounting, spent) = match (checked, unreadable.into_inner()) {
        (Err(_), Some(key)) => return Err(StoreError::CoinCannotBeRead(key)),
        (checked, _) => checked?,
    };
    // The total of work through the parent: what is recorded for it, or
    // else the sum over every block below. It is never guessed.
    let work_before = match records.work_through(height - 1, &block.prev_hash) {
        Some(recorded) => recorded,
        None => work_from_blocks(records, height - 1)?,
    };
    for (place, tx) in block.transactions.iter().enumerate() {
        if place != 0 {
            for input in tx.inputs.iter() {
                coins.insert(coin_key(&input.source_tx_id, input.index), None);
            }
        }
        for (index, output) in tx.outputs.iter().enumerate() {
            let coin = Coin {
                amount: output.amount,
                recipient: output.recipient.trim().to_string(),
                age: if network.sweeps() { height } else { 0 },
                held_units: 0,
            };
            coins.insert(format!("{}_{index}", tx.id), Some(coin));
        }
    }

    // Last, once the block's own coins are in place: sweep the coins that
    // reach the sweep age at this block, and settle the vault. Whatever the
    // block was entitled to pay its miner but did not goes into the vault
    // too, so nothing issued is ever destroyed.
    let (expired_units, swept) = sweep(network, records, &mut coins, height)?;
    let claimed: i64 = block.transactions[0]
        .outputs
        .iter()
        .map(|output| output.amount.units())
        .sum();
    let unclaimed = accounting.miner_allowance_units() - claimed;
    if unclaimed < 0 {
        return Err(StoreError::PaysMoreThanAllowed(height));
    }
    let vault_after = add_units(
        add_units(accounting.vault_after_units, expired_units)?,
        unclaimed,
    )?;
    // A total of work is a 128-bit number here, and no chain comes near
    // filling it. A record that would overflow it was not written by a node.
    let Some(work_through) = work_before.checked_add(block_work(&block)) else {
        return Err(Damage(format!(
            "the total work recorded through block #{} is more than any chain can hold: this node's database is damaged",
            height - 1
        ))
        .into());
    };
    Ok(Change {
        height,
        taken_off,
        put_on: Some(StoredBlock {
            block,
            vault_after,
            work_through,
            spent,
            swept,
        }),
        coins,
    })
}

/// Works out what taking every block above `target` off the chain changes,
/// newest first: the coins they spent are given back and the ones they made
/// are taken back. With the change come the blocks taken off, oldest first,
/// so that they can be put back if what replaces them turns out to be worse.
///
/// Nothing is to be done when `target` is the newest block's height or above
/// it, or when the newest block cannot be read. Nothing is done either when
/// `target` is below nought: the first block is never removed.
///
/// All of the blocks are taken off or none. A block that is missing or
/// cannot be read cannot be undone, since nothing says which coins it made,
/// and neither can one whose records are gone; either stops the whole
/// rollback.
pub fn plan_roll_back<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    held_height: i64,
    target: i64,
) -> Result<Option<(Change, Vec<Block>)>, Damage> {
    if target < 0 {
        return Ok(None);
    }
    let Some(tip) = held_block(records, held_height) else {
        return Ok(None);
    };
    if target >= tip.height {
        return Ok(None);
    }
    // The rollback starts from the newest block the records hold, which must
    // be the block this node takes for its newest.
    let stored = records.newest_height()?;
    if stored != tip.height {
        return Err(Damage(format!(
            "the database's newest block is #{stored} and this node takes #{} for it: this node's database is damaged",
            tip.height
        )));
    }
    let mut coins = BTreeMap::new();
    let mut taken_off = Vec::new();
    let mut removed = Vec::new();
    // Newest block first, so that coins spent and made again across the
    // removed blocks unwind in the right order.
    for height in (target + 1..=tip.height).rev() {
        // The block must also say it is the block of this height: the
        // records that undo it are kept under the height it says.
        let Some(block) = held_block(records, height).filter(|block| block.height == height) else {
            return Err(Damage(format!(
                "block #{height} is missing or cannot be read: this node's database is damaged"
            )));
        };
        undo_coin_changes(network, records, &block, &mut coins)?;
        taken_off.push(height);
        removed.push(block.into_owned());
    }
    removed.reverse();
    Ok(Some((
        Change {
            height: target,
            taken_off,
            put_on: None,
            coins,
        },
        removed,
    )))
}

/// Checks what can be checked about a block without its parent's state:
/// that its identifier is really its own, and that it carries the work its
/// own difficulty asks for. `key_block_hash` is the identifier of the block
/// that is the RandomX key at the block's height, on the chain the block
/// belongs to.
fn candidate_proof_valid_with_key(
    network: &Network,
    block: &Block,
    key_block_hash: &str,
    engine: &dyn RandomX,
) -> bool {
    // The first block is never taken from another node.
    block.height > 0
        && block.hash == block_hash(network, block)
        && judge_proof(network, block, block.difficulty, key_block_hash, engine).valid
}

/// Whether a block is one that no chain could hold, whatever stands below
/// it: one that breaks a rule which looks at nothing but the block itself.
/// These are the rules of that kind which a block's identifier does not
/// stand for. A block's identifier covers its header and what its
/// transactions say, and leaves out a few fields that must be empty, and
/// the way a size was written. So a block as it was mined, and a copy of
/// it with one of those fields filled in, have one identifier and one
/// proof of work, and the rules refuse the copy alone.
///
/// Every check here is one [`judge_block`] makes of every block above the
/// first, so a block this refuses is a block that is refused there too.
pub fn no_chain_could_hold(network: &Network, block: &Block) -> bool {
    if check_block_format(block).is_err() {
        return true;
    }
    let Some((reward, transfers)) = block.transactions.split_first() else {
        return true;
    };
    if block.transactions.len() > TX_MAX_PER_BLOCK
        || check_reward_format(reward, block).is_err()
        || transfers
            .iter()
            .any(|tx| check_transfer_format(tx).is_err())
        || transfers
            .iter()
            .any(|tx| version_is_refused_at(network, block.height, tx))
    {
        return true;
    }
    if network.sizes_must_be_plain_at(block.height)
        && block.transactions.iter().any(|tx| tx.size_oddly_written)
    {
        return true;
    }
    network.max_block_bytes > 0
        && i64::try_from(block_size_bytes(network, block))
            .map_or(true, |size| size > network.max_block_bytes)
}

/// Checks what can be checked about a block without its parent's state,
/// taking the RandomX key from this chain. Work claimed this way is work
/// done.
pub fn candidate_proof_valid<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    block: &Block,
    engine: &dyn RandomX,
) -> bool {
    candidate_proof_valid_with_key(
        network,
        block,
        &key_block_hash(network, records, block.height),
        engine,
    )
}

/// Goes through another node's branch above the shared block and adds up its
/// proven work. `fetch_batch` hands over that node's blocks from a height
/// on. Counting stops as soon as the branch has more work than
/// `work_to_beat`, at the first block that does not link or prove its work,
/// or at the size limit. It returns the work found and whether it beat the
/// target.
///
/// A block's RandomX key is the identifier of an earlier block of its own
/// chain. Usually that key block is far below the point where the branches
/// part and is the same on both. Where the branch parts from this chain
/// below a key block, the key blocks of that branch are blocks of that
/// branch: their identifiers are remembered here as they are measured, and
/// used as the keys for the blocks that depend on them.
#[allow(clippy::too_many_arguments)]
pub fn measure_branch<R: Records + ?Sized>(
    network: &Network,
    records: &R,
    fetch_batch: &mut dyn FnMut(i64) -> Vec<Block>,
    ancestor_height: i64,
    ancestor_hash: &str,
    peer_tip_height: i64,
    work_to_beat: u128,
    engine: &dyn RandomX,
) -> (u128, bool) {
    // Go: `measureCandidateBranch` trusts its caller to have found the
    // shared block, and checks a block whose RandomX key block is at or
    // below it with whatever block this node holds at that height. That is
    // mended here: the block said to be shared must be the block this node
    // holds at that height, so that the first block of the branch names a
    // block of this chain as its parent. Where it is not, or cannot be
    // read, the branch is measured as proving nothing. (Number 24 in
    // `PARITY.md`.)
    let shares_the_block = !ancestor_hash.is_empty()
        && held_block(records, ancestor_height).is_some_and(|held| held.hash == ancestor_hash);
    if !shares_the_block {
        return (0, false);
    }
    let mut total = 0u128;
    let mut previous_hash = ancestor_hash.to_string();
    let mut next = ancestor_height.wrapping_add(1);
    let mut examined = 0usize;
    let mut branch_hashes: HashMap<i64, String> = HashMap::new();
    while next <= peer_tip_height && examined < MAX_CANDIDATE_BRANCH_BLOCKS {
        let batch = fetch_batch(next);
        if batch.is_empty() {
            break;
        }
        let mut advanced = false;
        for block in batch {
            if block.height != next {
                continue;
            }
            let key_height = network.pow_key_height(block.height);
            let key_hash = if network.pow_algorithm_at(block.height) != PowAlgorithm::RandomX
                || key_height <= ancestor_height
            {
                // The key block is one both chains share.
                Some(key_block_hash(network, records, block.height))
            } else {
                branch_hashes.get(&key_height).cloned()
            };
            // Go: `measureCandidateBranch` counts the work of any block
            // that is what its identifier says and has done its work. A
            // copy of a mined block, changed where the identifier does not
            // look, is such a block, and no node stores it: the node took
            // its own blocks off for that branch, was refused the copy,
            // and put its own back. Here such a copy ends the measuring
            // like a block that proves no work. (Number 115 in
            // `PARITY.md`.)
            let proven = block.prev_hash.trim() == previous_hash
                && !no_chain_could_hold(network, &block)
                && key_hash.is_some_and(|key| {
                    candidate_proof_valid_with_key(network, &block, &key, engine)
                });
            if !proven {
                return (total, total > work_to_beat);
            }
            branch_hashes.insert(block.height, block.hash.clone());
            total += block_work(&block);
            if total > work_to_beat {
                return (total, true);
            }
            previous_hash = block.hash;
            next = next.wrapping_add(1);
            examined += 1;
            advanced = true;
            if next > peer_tip_height || examined >= MAX_CANDIDATE_BRANCH_BLOCKS {
                break;
            }
        }
        if !advanced {
            break;
        }
    }
    (total, total > work_to_beat)
}

// ---------------------------------------------------------------------------
// A chain held in memory
// ---------------------------------------------------------------------------

/// A chain and everything the rules keep of it, held in memory.
#[derive(Debug, Clone)]
pub struct Chain {
    network: Network,
    /// Every block, by height. There is always the first.
    stored: Vec<StoredBlock>,
    coins: BTreeMap<String, Coin>,
}

impl ChainHistory for Chain {
    fn summary_at(&self, height: i64) -> Option<BlockSummary> {
        self.block_at(height).map(BlockSummary::from)
    }
}

impl Records for Chain {
    fn newest_height(&self) -> Result<i64, Damage> {
        Ok(self.height())
    }

    fn block(&self, height: i64) -> Result<Option<Cow<'_, Block>>, Unreadable> {
        Ok(self.block_at(height).map(Cow::Borrowed))
    }

    fn coin(&self, key: &str) -> Result<Option<Coin>, Unreadable> {
        Ok(self.coins.get(key).cloned())
    }

    fn spent(&self, height: i64) -> Result<Cow<'_, [SpentCoin]>, Unreadable> {
        Ok(self
            .stored_at(height)
            .map_or(Cow::Borrowed(&[]), |stored| Cow::Borrowed(&stored.spent)))
    }

    fn swept(&self, height: i64) -> Result<Option<Cow<'_, [SweptCoin]>>, Unreadable> {
        Ok(self
            .stored_at(height)
            .map(|stored| Cow::Borrowed(stored.swept.as_slice())))
    }

    fn vault_after(&self, height: i64, block_hash: &str) -> Option<i64> {
        self.stored_at(height)
            .filter(|stored| stored.block.hash == block_hash)
            .map(|stored| stored.vault_after)
    }

    fn work_through(&self, height: i64, block_hash: &str) -> Option<u128> {
        self.stored_at(height)
            .filter(|stored| stored.block.hash == block_hash)
            .map(|stored| stored.work_through)
    }
}

impl Chain {
    /// A chain that holds only the network's first block.
    pub fn new(network: Network) -> Self {
        let genesis = network.genesis_block();
        Chain {
            coins: BTreeMap::from([first_coin()]),
            stored: vec![StoredBlock {
                work_through: block_work(&genesis),
                block: genesis,
                vault_after: 0,
                spent: Vec::new(),
                swept: Vec::new(),
            }],
            network,
        }
    }

    pub fn network(&self) -> &Network {
        &self.network
    }

    fn newest(&self) -> &StoredBlock {
        self.stored
            .last()
            .expect("a chain always holds its first block")
    }

    fn stored_at(&self, height: i64) -> Option<&StoredBlock> {
        usize::try_from(height)
            .ok()
            .and_then(|height| self.stored.get(height))
    }

    /// Makes a change that has been worked out.
    fn make(&mut self, change: Change) {
        if let Some(lowest) = change
            .taken_off
            .iter()
            .min()
            .and_then(|lowest| usize::try_from(*lowest).ok())
        {
            self.stored.truncate(lowest);
        }
        for (key, coin) in change.coins {
            match coin {
                Some(coin) => self.coins.insert(key, coin),
                None => self.coins.remove(&key),
            };
        }
        self.stored.extend(change.put_on);
    }

    /// The newest block.
    pub fn tip(&self) -> &Block {
        &self.newest().block
    }

    /// The height of the newest block.
    pub fn height(&self) -> i64 {
        self.tip().height
    }

    /// The block at a height, if the chain reaches it.
    pub fn block_at(&self, height: i64) -> Option<&Block> {
        self.stored_at(height).map(|stored| &stored.block)
    }

    /// Whether the chain holds this very block at the block's own height.
    pub fn holds(&self, block: &Block) -> bool {
        holds_block(self, block)
    }

    /// An unspent coin, by the name it is kept under.
    pub fn coin(&self, key: &str) -> Option<&Coin> {
        self.coins.get(key)
    }

    /// Every unspent coin, in the order of their names as bytes.
    pub fn coins(&self) -> impl Iterator<Item = (&String, &Coin)> {
        self.coins.iter()
    }

    /// The vault's balance at the newest block.
    pub fn vault_units(&self) -> i64 {
        self.newest().vault_after
    }

    /// The vault's balance after the block at a height, if the chain
    /// reaches it. The vault is empty after the first block.
    pub fn vault_units_after(&self, height: i64) -> Option<i64> {
        self.stored_at(height).map(|stored| stored.vault_after)
    }

    /// The total work of the chain up to and including the block at a
    /// height, if the chain reaches it.
    pub fn work_through(&self, height: i64) -> Option<u128> {
        self.stored_at(height).map(|stored| stored.work_through)
    }

    /// The total work of the chain.
    pub fn total_work(&self) -> u128 {
        self.newest().work_through
    }

    /// What the sweep of the block at a height touched, in the order it
    /// came to the coins, if the chain reaches that height.
    pub fn sweep_records(&self, height: i64) -> Option<&[SweptCoin]> {
        self.stored_at(height).map(|stored| stored.swept.as_slice())
    }

    /// What each address's coins give when spent.
    pub fn balances(&self) -> BTreeMap<String, i64> {
        balances_of(self.coins.values())
    }

    /// The total that sweeps have set aside on coins for their owners.
    pub fn set_aside_units(&self) -> i64 {
        set_aside_of(self.coins.values())
    }

    /// A digest of every unspent coin: the SHA-256 of one line for each
    /// coin, in the order of their names as bytes.
    pub fn coin_set_digest(&self) -> String {
        coin_set_digest_of(self.coins.iter().map(|(key, coin)| (key.as_str(), coin)))
    }

    /// The difficulty the next block would need if it were dated `timestamp`.
    pub fn next_difficulty(&self, timestamp: i64) -> i64 {
        self.network
            .next_difficulty(self, &BlockSummary::from(self.tip()), timestamp)
    }

    /// What the rules for a block's transactions say of a block that would
    /// stand on the newest block.
    pub fn check_transactions(
        &self,
        block: &Block,
    ) -> Result<(BlockAccounting, Vec<SpentCoin>), BlockRuleError> {
        validate_block_transactions(
            &self.network,
            block,
            &|key| self.coins.get(key).cloned(),
            self.vault_units(),
        )
    }

    /// The coins as they stood before the newest block was stored. In memory
    /// the records of the newest block are always there.
    fn before_newest(&self) -> BeforeNewest {
        BeforeNewest::of(&self.network, self, self.tip())
            .expect("a chain held in memory has every record of its newest block")
    }

    /// A coin as it stood before the newest block was stored, if there was
    /// such a coin then.
    pub fn coin_before_newest(&self, key: &str) -> Option<Coin> {
        self.before_newest()
            .coin(key, || self.coins.get(key).cloned())
    }

    /// What the rules for a block's transactions say of a block that would
    /// stand in the newest block's own place, on the same parent. It is held
    /// against the coins as they stood before the newest block.
    pub fn check_transactions_in_place_of_newest(
        &self,
        block: &Block,
    ) -> Result<(BlockAccounting, Vec<SpentCoin>), BlockRuleError> {
        let before = self.before_newest();
        let vault_before = self
            .vault_units_after(self.height() - 1)
            .unwrap_or_default();
        validate_block_transactions(
            &self.network,
            block,
            &|key| before.coin(key, || self.coins.get(key).cloned()),
            vault_before,
        )
    }

    /// Checks a block against every rule and says why it failed, if it did.
    /// `now` is this node's clock, in seconds since 1970.
    pub fn judge(&self, block: &Block, now: i64, engine: &dyn RandomX) -> Verdict {
        judge_block(&self.network, self, self.height(), block, now, engine)
    }

    /// Stores a block on top of the newest block, or in its place: its
    /// transfers spend and make coins, the coins that are due are swept, and
    /// the vault is settled. Nothing of a block is kept unless all of it is,
    /// and a block that was to be replaced stays unless the new one is kept.
    ///
    /// A block for the newest block's place takes it if it stands on another
    /// parent, or has more work, or the same work and the lower identifier.
    ///
    /// This checks less than `judge` does: it does not read the clock, so a
    /// block dated ahead of it is not refused here. A node asks for the
    /// verdict first.
    pub fn store(&mut self, block: Block, engine: &dyn RandomX) -> Result<(), StoreError> {
        let change = plan_store(&self.network, &*self, block, engine)?;
        self.make(change);
        Ok(())
    }

    /// Takes every block above `target` off the chain, newest first, giving
    /// back the coins they spent and taking back the ones they made. It
    /// returns the blocks taken off, oldest first, so that they can be put
    /// back if what replaces them turns out to be worse.
    ///
    /// Nothing is taken off when `target` is the newest block's height or
    /// above it. Nothing is taken off either when `target` is below nought:
    /// the first block is never removed.
    pub fn roll_back_to(&mut self, target: i64) -> Vec<Block> {
        match plan_roll_back(&self.network, &*self, self.height(), target) {
            Ok(Some((change, removed))) => {
                self.make(change);
                removed
            }
            _ => Vec::new(),
        }
    }

    /// Takes off whatever stands above `ancestor_height` and stores these
    /// blocks in its place, one after another. It stops at the first block
    /// that is refused and says why; the blocks before it stay stored.
    pub fn restore(
        &mut self,
        ancestor_height: i64,
        blocks: Vec<Block>,
        engine: &dyn RandomX,
    ) -> Result<(), StoreError> {
        self.roll_back_to(ancestor_height);
        for block in blocks {
            self.store(block, engine)?;
        }
        Ok(())
    }

    /// Checks what can be checked about a block without its parent's state,
    /// taking the RandomX key from this chain. Work claimed this way is work
    /// done.
    pub fn candidate_block_proof_valid(&self, block: &Block, engine: &dyn RandomX) -> bool {
        candidate_proof_valid(&self.network, self, block, engine)
    }

    /// Goes through another node's branch above the shared block and adds up
    /// its proven work (see [`measure_branch`]).
    pub fn measure_candidate_branch(
        &self,
        fetch_batch: &mut dyn FnMut(i64) -> Vec<Block>,
        ancestor_height: i64,
        ancestor_hash: &str,
        peer_tip_height: i64,
        work_to_beat: u128,
        engine: &dyn RandomX,
    ) -> (u128, bool) {
        measure_branch(
            &self.network,
            self,
            fetch_batch,
            ancestor_height,
            ancestor_hash,
            peer_tip_height,
            work_to_beat,
            engine,
        )
    }
}

/// The total that sweeps have set aside on some coins. Like the balances,
/// it is a plain sum that wraps round on figures no sound file holds, as the
/// Go program's does.
pub fn set_aside_of<'a>(coins: impl Iterator<Item = &'a Coin>) -> i64 {
    coins.fold(0i64, |total, coin| total.wrapping_add(coin.held_units))
}

/// What each address's coins give when spent.
pub fn balances_of<'a>(coins: impl Iterator<Item = &'a Coin>) -> BTreeMap<String, i64> {
    let mut balances = BTreeMap::new();
    for coin in coins {
        let balance: &mut i64 = balances
            .entry(coin.recipient.trim().to_string())
            .or_insert(0);
        *balance = balance.wrapping_add(coin.spend_units());
    }
    balances
}

/// A digest of a set of unspent coins: the SHA-256 of one line for each
/// coin. The coins must come in the order of their names as bytes.
pub fn coin_set_digest_of<'a>(coins: impl Iterator<Item = (&'a str, &'a Coin)>) -> String {
    let mut lines = String::new();
    for (key, coin) in coins {
        lines.push_str(&format!(
            "{key}|{}|{}|{}|{}\n",
            coin.amount.units(),
            coin.recipient,
            coin.age,
            coin.held_units
        ));
    }
    sha256_hex(lines.as_bytes())
}
