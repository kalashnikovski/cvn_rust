//! Rewards, the vault, the sweep and the limits that go with them.
//!
//! The vault is a number kept by the rules, not an address. Coins enter it
//! by rule and leave it by rule: every block pays out a fixed share of it to
//! that block's miner.

use crate::network::{Economics, Network};

/// The most transactions in one block, the reward transaction included.
pub const TX_MAX_PER_BLOCK: usize = 500;
/// The most coins one transfer may spend.
pub const TX_MAX_INPUTS: usize = 200;
/// The most coins one transfer may make.
pub const TX_MAX_OUTPUTS: usize = 50;
/// The most characters the sender field of a transfer may hold.
pub const TX_MAX_ADDRESS_LENGTH: usize = 128;
/// How many addresses one block's reward may pay.
pub const REWARD_MAX_OUTPUTS: usize = 50;
/// The most hex digits after the height in a reward transaction's name.
pub const REWARD_ID_SUFFIX_MAX: usize = 64;
/// The room a miner leaves in a block for its header and reward.
pub const BLOCK_REWARD_RESERVE_BYTES: i64 = 6000;
/// One part in this many of a block is kept for transfers that pay no fee.
pub const FREE_SHARE_OF_BLOCK: i64 = 5;

/// What stands in a reward transaction where a transfer has its key.
pub const REWARD_PUBLIC_KEY_MARKER: &str = "NO_KEY_BLOCK_REWARD";
/// What stands in a reward transaction where a transfer has its signature.
pub const REWARD_SIGNATURE_MARKER: &str = "NO_SIGNATURE_BLOCK_REWARD";

/// A number shifted right as the Go program shifts one: a shift by 64 or
/// more leaves nought (or -1 for a number below nought), where Rust would
/// stop the program.
pub(crate) fn shifted_right(value: i64, places: u64) -> i64 {
    match u32::try_from(places) {
        Ok(places) if places < 64 => value >> places,
        _ if value < 0 => -1,
        _ => 0,
    }
}

impl Economics {
    /// The last height that carries a block reward.
    pub fn emission_end_height(&self) -> i64 {
        self.epoch_blocks.wrapping_mul(self.emission_epochs)
    }

    /// The newly issued reward at a height: the initial reward, halved at
    /// the start of each epoch, and nothing after the last. The genesis
    /// block pays nothing.
    pub fn reward_units_at(&self, height: i64) -> i64 {
        if height < 1 || height > self.emission_end_height() {
            return 0;
        }
        let epoch = (height - 1) / self.epoch_blocks; // 0 for the first epoch
        shifted_right(self.initial_reward_units, epoch as u64)
    }

    /// Everything that will ever be issued.
    pub fn total_supply_units(&self) -> i64 {
        (0..self.emission_epochs).fold(0i64, |total, epoch| {
            total.wrapping_add(
                shifted_right(self.initial_reward_units, epoch as u64)
                    .wrapping_mul(self.epoch_blocks),
            )
        })
    }
}

/// Where every unit in one block comes from and goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockAccounting {
    /// Newly issued by the schedule.
    pub reward_units: i64,
    /// Paid out of the vault to this block's miner.
    pub vault_payout_units: i64,
    /// Total fees of the block's transfers.
    pub fee_units: i64,
    /// The fees the miner may claim: all of them.
    pub miner_fee_units: i64,
    /// The vault's balance once the payout is taken out.
    pub vault_after_units: i64,
}

impl BlockAccounting {
    /// What the block pays apart from fees: the new reward plus the vault's
    /// payout.
    pub fn subsidy_units(&self) -> i64 {
        self.reward_units.wrapping_add(self.vault_payout_units)
    }

    /// The most the block's reward outputs may add up to.
    pub fn miner_allowance_units(&self) -> i64 {
        self.subsidy_units().wrapping_add(self.miner_fee_units)
    }
}

impl Network {
    /// The newly issued reward for a height, in units.
    pub fn block_reward_units(&self, height: i64) -> i64 {
        self.economics.reward_units_at(height)
    }

    /// The accounting of a block at `height` whose transfers pay `fee_units`
    /// in all, given the vault's balance just before it. The vault's balance
    /// here is before the block's sweep and anything the block leaves
    /// unclaimed are added.
    pub fn account_for_block(
        &self,
        height: i64,
        fee_units: i64,
        vault_before_units: i64,
    ) -> BlockAccounting {
        let vault_payout_units = if self.economics.vault_payout_blocks > 0 {
            vault_before_units / self.economics.vault_payout_blocks
        } else {
            0
        };
        BlockAccounting {
            reward_units: self.block_reward_units(height),
            vault_payout_units,
            fee_units,
            miner_fee_units: fee_units,
            vault_after_units: vault_before_units - vault_payout_units,
        }
    }

    /// The smallest amount a coin may be made with.
    pub fn minimum_output_units(&self) -> i64 {
        self.economics.min_output_units.max(1)
    }

    /// Whether this network sweeps long-unmoved coins.
    pub fn sweeps(&self) -> bool {
        self.economics.sweep_interval_blocks > 0 && self.economics.sweep_divisor > 0
    }

    /// Splits the amount of a coin into the part a sweep sets aside on the
    /// coin for its owner and the part that stays its amount.
    ///
    /// A coin so small that what stayed would be less than the smallest coin
    /// allowed is set aside whole: nothing stays, and all of it waits one
    /// more interval for its owner.
    pub fn sweep_amounts(&self, units: i64) -> (i64, i64) {
        if units <= 0 {
            return (0, 0);
        }
        let set_aside = units / self.economics.sweep_divisor;
        let stays = units - set_aside;
        if set_aside == 0 || stays < self.minimum_output_units() {
            return (units, 0);
        }
        (set_aside, stays)
    }

    /// Whether a node may replace `depth` of its own newest blocks with a
    /// competing branch.
    pub fn reorg_depth_allowed(&self, depth: i64) -> bool {
        self.economics.reorg_limit_blocks <= 0 || depth <= self.economics.reorg_limit_blocks
    }

    /// The most transfers in one block that may pay a fee, and the most
    /// bytes they may measure together. Nought bytes means no such limit.
    pub fn paid_transfer_limits(&self) -> (usize, i64) {
        let count = TX_MAX_PER_BLOCK - TX_MAX_PER_BLOCK / FREE_SHARE_OF_BLOCK as usize;
        let bytes = if self.max_block_bytes > 0 {
            self.max_block_bytes - self.max_block_bytes / FREE_SHARE_OF_BLOCK
        } else {
            0
        };
        (count, bytes)
    }

    /// How many bytes of transfers a miner puts in a block, leaving room for
    /// the header and reward. Nought means no limit.
    pub fn block_transfer_budget_bytes(&self) -> i64 {
        if self.max_block_bytes <= 0 {
            0
        } else {
            self.max_block_bytes - BLOCK_REWARD_RESERVE_BYTES
        }
    }
}
