//! The block format: what is hashed, and what shape a block must have.
//!
//! These rules do not change what a block means. They make sure a block can
//! be written in exactly one way, and that nothing rides along that its
//! author did not commit to.
//!
//! - A block's identifier is the hash of its header's fields, each written
//!   with its length in front, so no field's content can pass for a
//!   separator or for part of its neighbour.
//! - Every header field has one permitted form. Text fields that have no
//!   use after the first block must be empty.
//!
//! A header still has two "uncle" fields from an earlier design. They stay
//! so that the header has one fixed form, and must hold their empty values.

use crate::address::looks_like_address;
use crate::economics::{
    REWARD_ID_SUFFIX_MAX, REWARD_MAX_OUTPUTS, REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER,
};
use crate::hash::{hex_lower, is_lower_hex, sha256, sha256_hex};
use crate::network::Network;
use crate::transactions_root;
use crate::transfer::{content_digest, signing_body};
use crate::wire::{Block, Transaction};

/// The value the unused uncle hash field must hold.
pub const EMPTY_UNCLE_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
/// The value the unused uncle miner field must hold.
pub const EMPTY_UNCLE_MINER: &str = "NONE";

/// Whether a block at this height follows the transaction rules: every
/// block except the first, which carries nothing but its own empty reward
/// transaction.
pub fn is_tx_fork_height(height: i64) -> bool {
    height >= 1
}

/// Appends a field with its length in front.
pub(crate) fn write_field(out: &mut String, value: &str) {
    out.push_str(&value.len().to_string());
    out.push(':');
    out.push_str(value);
    out.push('|');
}

/// The exact text whose hash is a block's identifier.
pub fn header_encoding(block: &Block, transactions_digest: &str) -> String {
    let mut out = String::new();
    write_field(&mut out, "CVN_BLOCK_V2");
    write_field(&mut out, &block.version.to_string());
    write_field(&mut out, &block.height.to_string());
    write_field(&mut out, &block.timestamp.to_string());
    write_field(&mut out, &block.prev_hash);
    write_field(&mut out, transactions_digest);
    write_field(&mut out, &block.difficulty.to_string());
    write_field(&mut out, &block.guard_matrix);
    write_field(&mut out, &block.nonce.to_string());
    write_field(&mut out, &block.uncle_hash);
    write_field(&mut out, &block.uncle_miner);
    out
}

/// The transaction part of a block's identifier. It covers the full contents
/// of every transaction. (The first block's is built from its one
/// transaction's name alone, as it always was.)
///
/// From the height a network names for it, the digest is made from the
/// root of a tree of the transactions (`transactions_root.rs`). The first
/// block keeps its own digest whatever height is named.
pub fn transactions_digest(network: &Network, height: i64, transactions: &[Transaction]) -> String {
    if is_tx_fork_height(height) && network.transactions_have_a_root_at(height) {
        return transactions_root::digest(&content_digests(network, transactions));
    }
    let mut text = String::new();
    if is_tx_fork_height(height) {
        text.push_str("CVN_BLOCK_TXS_V2|");
        for tx in transactions {
            text.push_str(&content_digest(network, tx));
            text.push('-');
        }
    } else {
        for tx in transactions {
            text.push_str(&tx.id);
            text.push('-');
        }
    }
    sha256_hex(text.as_bytes())
}

fn content_digests(network: &Network, transactions: &[Transaction]) -> Vec<String> {
    transactions
        .iter()
        .map(|tx| content_digest(network, tx))
        .collect()
}

/// The hashes that show the transaction at `place` to be in a block: the
/// path from its leaf to the root (`transactions_root::holds` checks one).
/// Nothing is returned for a block below the height its network names for
/// the root, where there is no tree, or for a place the block does not
/// have.
pub fn transaction_path(network: &Network, block: &Block, place: usize) -> Option<Vec<String>> {
    if !is_tx_fork_height(block.height) || !network.transactions_have_a_root_at(block.height) {
        return None;
    }
    let leaves: Vec<String> = content_digests(network, &block.transactions)
        .iter()
        .map(|digest| transactions_root::leaf(digest))
        .collect();
    transactions_root::path_to(&leaves, place)
}

/// A block's identifier, given the digest of its transactions. A miner works
/// that digest out once for a block and not once for every nonce it tries.
pub fn block_hash_with_digest(block: &Block, transactions_digest: &str) -> String {
    sha256_hex(header_encoding(block, transactions_digest).as_bytes())
}

/// A block's identifier.
pub fn block_hash(network: &Network, block: &Block) -> String {
    block_hash_with_digest(
        block,
        &transactions_digest(network, block.height, &block.transactions),
    )
}

/// What mining commits to: everything in a block except its nonce. It is
/// the block's identifier worked out with the nonce set to nought.
pub fn pow_commitment(network: &Network, block: &Block) -> String {
    let mut block = block.clone();
    block.nonce = 0;
    block_hash(network, &block)
}

/// The average number of hashes needed to find a block. The first block is
/// not mined and counts for a fixed 256.
pub fn block_work(block: &Block) -> u128 {
    if block.height <= 0 {
        256
    } else {
        u128::try_from(block.difficulty)
            .ok()
            .filter(|work| *work >= 1)
            .unwrap_or(1)
    }
}

/// Whether block `a` beats block `b` when both sit at one height on one
/// parent: more work first, then the lower identifier.
pub fn sibling_wins(a: &Block, b: &Block) -> bool {
    match block_work(a).cmp(&block_work(b)) {
        std::cmp::Ordering::Equal => a.hash < b.hash,
        order => order.is_gt(),
    }
}

/// How a block's header breaks the format.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BlockFormatError {
    #[error("block version {0} is not known")]
    UnknownVersion(u32),
    #[error("block identifiers must be 64 lower-case hex digits")]
    IdentifierForm,
    #[error("negative nonce")]
    NegativeNonce,
    #[error("the header text field is used by the genesis block only")]
    HeaderTextUsed,
    #[error("there is no uncle share; the uncle fields must be empty")]
    UncleFieldsUsed,
}

/// Checks the shape of a block's header. The first block is built by the
/// program itself and is exempt.
pub fn check_block_format(block: &Block) -> Result<(), BlockFormatError> {
    if block.height == 0 {
        return Ok(());
    }
    if block.version != 1 {
        return Err(BlockFormatError::UnknownVersion(block.version));
    }
    if !is_lower_hex(&block.prev_hash, 64) || !is_lower_hex(&block.hash, 64) {
        return Err(BlockFormatError::IdentifierForm);
    }
    if block.nonce < 0 {
        return Err(BlockFormatError::NegativeNonce);
    }
    if !block.guard_matrix.is_empty() {
        return Err(BlockFormatError::HeaderTextUsed);
    }
    if block.uncle_hash != EMPTY_UNCLE_HASH || block.uncle_miner != EMPTY_UNCLE_MINER {
        return Err(BlockFormatError::UncleFieldsUsed);
    }
    Ok(())
}

/// The name of a block's reward transaction. It names the block's height,
/// which keeps it from ever being used twice in one chain; `uniqueness` lets
/// separate miners work on different blocks.
pub fn reward_transaction_id(height: i64, uniqueness: &str) -> String {
    let hash = sha256(format!("{height}-{uniqueness}").as_bytes());
    format!("TX_COINBASE_H{height}_{}", hex_lower(&hash))
}

/// How a reward transaction breaks the format.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RewardFormatError {
    #[error("reward transaction ID must end in 1 to {max} lower-case hex digits", max = REWARD_ID_SUFFIX_MAX)]
    NameEnding,
    #[error("malformed reward transaction")]
    Malformed,
    #[error("reward transaction carries fields that are not part of the format")]
    ExtraFields,
    #[error("reward transaction must carry its block's date")]
    WrongDate,
    #[error("reward transaction names no valid miner")]
    NoValidMiner,
    #[error("a block's reward pays {max} addresses at most", max = REWARD_MAX_OUTPUTS)]
    TooManyOutputs,
}

/// Checks the shape of a block's reward transaction.
pub fn check_reward_format(reward: &Transaction, block: &Block) -> Result<(), RewardFormatError> {
    let prefix = format!("TX_COINBASE_H{}_", block.height);
    let ending = reward.id.strip_prefix(&prefix).unwrap_or(&reward.id);
    if ending.is_empty()
        || ending.len() > REWARD_ID_SUFFIX_MAX
        || !is_lower_hex(ending, ending.len())
    {
        return Err(RewardFormatError::NameEnding);
    }
    if reward.version != 1
        || reward.public_key != REWARD_PUBLIC_KEY_MARKER
        || reward.signature != REWARD_SIGNATURE_MARKER
    {
        return Err(RewardFormatError::Malformed);
    }
    if reward.data_size_kb != 0.0 || !reward.extra.is_empty() || reward.fee.units() != 0 {
        return Err(RewardFormatError::ExtraFields);
    }
    if reward.timestamp != block.timestamp {
        return Err(RewardFormatError::WrongDate);
    }
    if !looks_like_address(&reward.witness) {
        return Err(RewardFormatError::NoValidMiner);
    }
    if reward.outputs.len() > REWARD_MAX_OUTPUTS {
        return Err(RewardFormatError::TooManyOutputs);
    }
    Ok(())
}

/// The size of a transaction for the block size limit: the length of
/// everything in it that the block's identifier covers. It is counted from
/// the format's own encoding, not from how a program stores or sends it.
pub fn transaction_size_bytes(network: &Network, tx: &Transaction) -> usize {
    let own_signatures: usize = tx.inputs.iter().map(|input| input.signature.len()).sum();
    tx.id.len()
        + signing_body(network, tx).len()
        + tx.signature.len()
        + tx.extra.len()
        + own_signatures
}

/// The size of a block for the block size limit: its header plus every
/// transaction in it.
pub fn block_size_bytes(network: &Network, block: &Block) -> usize {
    let transactions: usize = block
        .transactions
        .iter()
        .map(|tx| transaction_size_bytes(network, tx))
        .sum();
    header_encoding(block, EMPTY_UNCLE_HASH).len() + transactions
}
