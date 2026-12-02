//! The check of a chain file.
//!
//! A copy of the chain is only worth keeping if it is whole. This opens a
//! chain file without changing it and checks that it is a whole chain of
//! this network:
//!
//! - it has blocks, and the height it records is its newest block;
//! - its first block is this network's (when asked);
//! - every block from the first to the newest is present, is what its
//!   identifier says, and names the block before it as its parent;
//! - the vault recorded after every block is what that block and the vault
//!   before it make it;
//! - every block has the record of its sweep, and its record of the coins it
//!   spent names the coins the block names. Whether a coin in those records
//!   is written as it was is not checked here;
//! - the coins it holds (with what sweeps have set aside on them for their
//!   owners), with the vault, are exactly what has been issued.
//!
//! It does not repeat the proof of work of every block: that takes hours on
//! a long chain, and this is a check that a copy is whole, not that a
//! stranger's chain is honest.

use std::path::Path;

use cvn_core::amount::{add_units, format_units};
use cvn_core::block::block_hash;
use cvn_core::network::Network;
use cvn_core::records::{
    Damage, Records, coins_held_against_issued, height_from_key, height_key, spent_coins_of,
    swept_coins,
};
use cvn_core::wire::{Block, decode_stored_block};
use redb::{ReadOnlyDatabase, ReadableDatabase, ReadableTable};

use crate::{HEIGHT, ReadTable, Tables, kept};

/// What the check found in a file that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReport {
    pub height: i64,
    pub tip_hash: String,
    pub tip_time: i64,
    /// What every coin gives when spent: its amount and whatever a sweep has
    /// set aside on it.
    pub coins_units: i64,
    /// The part of that which is set aside.
    pub set_aside_units: i64,
    pub vault_units: i64,
}

/// Why a file is not a whole chain of this network.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{path}: {reason}")]
pub struct CheckError {
    pub path: String,
    pub reason: String,
}

/// Works out what the vault holds after `block`, given what it held before,
/// by the same sum that stores a block: less its payout, plus what the
/// block's sweep found unclaimed, plus whatever the block could have paid
/// its miner and did not. It is an error unless the file records exactly
/// that for the block.
///
/// The fees and the reward's outputs are the block's own, which its
/// identifier covers. What the sweep found is read from the file's record of
/// the sweep, which no identifier covers: this holds the file's records to
/// each other and to its blocks, and is not a replay of every transfer.
fn vault_after_block_in_file(
    network: &Network,
    tables: &Tables<ReadTable>,
    block: &Block,
    vault_before: i64,
) -> Result<i64, String> {
    let height = block.height;
    let Some(reward) = block.transactions.first() else {
        return Err(format!("block #{height} has no reward"));
    };
    let mut claimed = 0i64;
    for output in reward.outputs.iter() {
        claimed = add_units(claimed, output.amount.units())
            .map_err(|_| format!("the reward of block #{height} cannot be added up"))?;
    }
    let mut fees = 0i64;
    for transfer in block.transactions.iter().skip(1) {
        fees = add_units(fees, transfer.fee.units())
            .map_err(|_| format!("the fees of block #{height} cannot be added up"))?;
    }
    let mut expired = 0i64;
    for record in swept_coins(network, tables, height)
        .map_err(|Damage(reason)| reason)?
        .iter()
    {
        expired = add_units(expired, record.before.held_units).map_err(|_| {
            format!("the record of the sweep of block #{height} cannot be added up")
        })?;
    }
    let account = network.account_for_block(height, fees, vault_before);
    // The difference wraps round, as the allowance itself does and as the
    // Go program's does. Only a damaged record of the vault on made-up
    // settings gets there; the sum below then refuses the block.
    let unclaimed = account.miner_allowance_units().wrapping_sub(claimed);
    if unclaimed < 0 {
        return Err(format!("block #{height} pays more than it is allowed"));
    }
    let want = add_units(account.vault_after_units, expired)
        .and_then(|sum| add_units(sum, unclaimed))
        .map_err(|_| format!("the vault after block #{height} cannot be added up"))?;
    let Some(recorded) = tables.vault_after(height, &block.hash) else {
        return Err(format!(
            "the vault's balance is missing for block #{height}"
        ));
    };
    if recorded != want {
        return Err(format!(
            "the vault's balance recorded after block #{height} is {} CVN, and the blocks make it {} CVN: the file has been altered or damaged",
            format_units(recorded),
            format_units(want)
        ));
    }
    Ok(want)
}

fn check_tables(
    network: &Network,
    tables: &Tables<ReadTable>,
    want_first_block: Option<&str>,
) -> Result<FileReport, String> {
    let raw_height = kept(&tables.meta, HEIGHT).ok().flatten();
    // It must be written exactly as a node writes it. A node does not start
    // on a height written any other way, and a file that passes here must be
    // one a node starts on.
    let Some(height) = raw_height.as_deref().and_then(height_from_key) else {
        return Err("the file does not say what its newest block is".to_string());
    };
    match tables.blocks.last() {
        Ok(Some((last, _))) => {
            if Some(last.value()) != raw_height.as_deref() {
                return Err(format!(
                    "the file says its newest block is #{height} but its last stored block is #{}",
                    String::from_utf8_lossy(last.value()).trim_start_matches('0')
                ));
            }
        }
        _ => return Err("the file holds no blocks".to_string()),
    }

    let mut previous: Option<Block> = None;
    let (mut issued, mut vault_before) = (0i64, 0i64);
    for at in 0..=height {
        let Some(raw) = kept(&tables.blocks, height_key(at).as_bytes())
            .ok()
            .flatten()
        else {
            return Err(format!("block #{at} is missing"));
        };
        let Some(block) = decode_stored_block(&raw)
            .ok()
            .filter(|block| block.height == at)
        else {
            return Err(format!("block #{at} cannot be read"));
        };
        match &previous {
            None => {
                if let Some(want) = want_first_block
                    && block.hash != want
                {
                    return Err(format!(
                        "the file's first block is {:.16}..., and this network's is {:.16}...: it belongs to another network or another start",
                        block.hash, want
                    ));
                }
                // The first block is held to its identifier like every
                // other. Whether it is this network's first block in every
                // part is for the full check, and for the node when it
                // starts.
                if block_hash(network, &block) != block.hash {
                    return Err("the file's first block is not what its identifier says: its contents have been altered or damaged".to_string());
                }
            }
            Some(previous) => {
                if block.prev_hash != previous.hash {
                    return Err(format!("block #{at} does not follow block #{}", at - 1));
                }
                if block_hash(network, &block) != block.hash {
                    return Err(format!(
                        "block #{at} is not what its identifier says: its contents have been altered or damaged"
                    ));
                }
                issued = issued.wrapping_add(network.block_reward_units(at));
                // The vault after this block is worked out from the block
                // and the vault before it, and must be what the file
                // records. A later block's allowance is taken from the vault
                // recorded here, so a figure that was altered would let a
                // node pay out coins that were never issued.
                vault_before = vault_after_block_in_file(network, tables, &block, vault_before)?;
                // The record of the coins the block spent must be there and
                // must name the coins the block names. A node with a copy
                // that lacks it could never take the block off again.
                spent_coins_of(tables, &block).map_err(|Damage(reason)| reason)?;
            }
        }
        previous = Some(block);
    }
    let Some(tip) = previous else {
        return Err("the file holds no blocks".to_string());
    };
    let coins = tables
        .every_coin()
        .map_err(|fault| fault.to_string())?
        .into_iter()
        .map(|(_, coin)| coin);
    let vault_after_newest = if height <= 0 {
        Some(0)
    } else {
        tables.vault_after(height, &tip.hash)
    };
    let held = coins_held_against_issued(coins, vault_after_newest, issued, height)
        .map_err(|Damage(reason)| reason)?;
    Ok(FileReport {
        height,
        tip_hash: tip.hash,
        tip_time: tip.timestamp,
        coins_units: held.coins_units,
        set_aside_units: held.set_aside_units,
        vault_units: held.vault_units,
    })
}

/// Checks that a chain file is a whole chain of this network (see the top of
/// this file). `want_first_block`, when given, is the identifier its first
/// block must bear. The file is not changed.
pub fn check_chain_file(
    path: impl AsRef<Path>,
    network: &Network,
    want_first_block: Option<&str>,
) -> Result<FileReport, CheckError> {
    let path_text = path.as_ref().display().to_string();
    let refused = |reason: String| CheckError {
        path: path_text.clone(),
        reason,
    };
    match std::fs::metadata(path.as_ref()) {
        Err(error) => return Err(refused(format!("cannot be read: {error}"))),
        Ok(found) if found.len() == 0 => return Err(refused("is empty".to_string())),
        Ok(_) => {}
    }
    let database = ReadOnlyDatabase::open(path.as_ref()).map_err(|error| match error {
        redb::DatabaseError::DatabaseAlreadyOpen => {
            refused("is in use by a running node. Stop the node first".to_string())
        }
        other => refused(format!("is not a chain file, or is damaged: {other}")),
    })?;
    let txn = database
        .begin_read()
        .map_err(|error| refused(format!("is not a chain file, or is damaged: {error}")))?;
    let Ok(tables) = Tables::for_reading(&txn) else {
        return Err(refused(
            "parts of the chain are missing from the file (blocks, records or coins). It is not a usable copy".to_string(),
        ));
    };
    check_tables(network, &tables, want_first_block).map_err(refused)
}
