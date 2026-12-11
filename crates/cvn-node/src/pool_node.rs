//! The node a pool runs on, as the pool's record and its paying ask it.
//!
//! A pool keeps its record in the `cvn-pool` crate, which knows nothing of
//! a node: it asks what it needs through two small sets of questions
//! (`cvn_pool::chain::Chain` and `cvn_pool::pay::Node`). This is a real
//! node's answers to them (Go: the parts of `pool.go`, `pool_chain.go` and
//! `pool_pay.go` that read the chain, the coins and the waiting transfers).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use cvn_core::amount::Amount;
use cvn_core::records::coin_record_sound;
use cvn_core::transfer::{check_transfer_against_coins, check_transfer_standalone, coin_key};
use cvn_core::wire::Transaction;
use cvn_pool::Coin;
use cvn_pool::chain::{Chain, SeenBlock};
use cvn_pool::pay::Node;

use crate::built_in_miner::MinerSwitches;
use crate::keeper::Keeper;
use crate::waiting::NotAdmitted;

/// How close to being swept a coin may come before the pool stops spending
/// it: about a day (Go: `poolSweepMarginBlocks`).
pub const SWEEP_MARGIN_BLOCKS: i64 = 1920;

/// A node, as its pool sees it.
#[derive(Clone)]
pub struct PoolNode {
    pub keeper: Arc<Keeper>,
    pub switches: Arc<MinerSwitches>,
    /// The address the pool's own outputs pay.
    pub pools_address: String,
}

impl Chain for PoolNode {
    fn tip_height(&self) -> i64 {
        self.keeper.tip_while_still().height
    }

    fn block_at(&self, height: i64) -> Option<SeenBlock> {
        self.keeper
            .block_at(height)
            .map(|block| SeenBlock::of(&block))
    }

    fn changing(&self) -> bool {
        self.keeper.is_changing()
    }
}

impl Node for PoolNode {
    fn catching_up(&self) -> bool {
        self.keeper.is_changing() || self.switches.hold.load(Ordering::SeqCst)
    }

    fn min_output_units(&self) -> i64 {
        self.keeper.network().minimum_output_units()
    }

    /// Go: `poolCoinUsable`.
    fn coin_usable(&self, coin: &Coin) -> bool {
        let keeper = &self.keeper;
        let key = coin_key(&coin.txid, coin.index);
        if keeper.waiting.pending_spends().contains(&key) {
            return false;
        }
        let Ok(Some(held)) = keeper.with_chain(|chain| chain.coin(&key)) else {
            return false;
        };
        // A coin is worth what spending it gives (its amount and anything
        // a sweep has set aside on it), which is what a payment spending
        // it must state.
        let usable = held.recipient.trim() == self.pools_address
            && held.spend_units() == coin.units
            && coin_record_sound(&held)
            && Amount::from_units(held.spend_units()).is_spendable();
        let network = keeper.network();
        if !usable || !network.sweeps() {
            return usable;
        }
        // A coin a day or less from being swept is left alone: a payment
        // spending it could be made invalid by the sweep before it is
        // mined.
        held.age
            .saturating_add(network.economics.sweep_interval_blocks)
            .saturating_sub(SWEEP_MARGIN_BLOCKS)
            > keeper.height()
    }

    fn signer_of(&self, signed: &Transaction) -> Result<String, String> {
        check_transfer_standalone(self.keeper.network(), signed).map_err(|error| error.to_string())
    }

    /// Go: `poolTransferWouldBeTaken`.
    fn would_take(&self, signed: &Transaction) -> Result<(), String> {
        let keeper = &self.keeper;
        let pending = keeper.waiting.pending_spends();
        let checked = keeper.with_chain(|chain| {
            chain.with_coins(|lookup| {
                check_transfer_against_coins(keeper.network(), signed, lookup, &pending)
            })
        });
        match checked {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(refused)) => Err(refused.to_string()),
            Err(_) => Err("coin database missing".to_string()),
        }
    }

    /// Go: `poolHandToNetwork`.
    fn hand_to_network(&self, signed: &Transaction) -> Result<(), String> {
        match self.keeper.admit_transfer(signed.clone()) {
            Ok(()) | Err(NotAdmitted::AlreadyKnown) => {}
            Err(refused) => return Err(refused.to_string()),
        }
        let others = Arc::clone(&self.keeper.others);
        let passed_on = signed.clone();
        self.keeper
            .in_background(move || others.transfer_taken(&passed_on));
        Ok(())
    }
}
