//! A network's first block.
//!
//! The first block holds one transaction, shaped like a block reward, that
//! pays nothing to nobody. No person, group or key stands behind the name;
//! it is not an address and nothing can ever be sent to it or spent from it.
//!
//! A launch network's first block is tied to a Bitcoin block named in
//! advance: it is dated two hours before that Bitcoin block, and carries the
//! Bitcoin block's height and hash in its header. A development network
//! carries a statement in place of an anchor and proves nothing about when
//! it started.

use crate::amount::Amount;
use crate::bitcoin::{
    BITCOIN_ANCHOR_EASIEST_BITS, BitcoinHeaderError, parse_bitcoin_header_with_limit,
};
use crate::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash};
use crate::difficulty::BITCOIN_CLOCK_ALLOWANCE;
use crate::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER};
use crate::json::GoList;
use crate::network::Network;
use crate::wire::{Block, Output, Transaction};

/// The name of the first block's one transaction.
pub const GENESIS_TRANSACTION_ID: &str = "TX_GENESIS";
/// Who the first block's transaction pays nothing to.
pub const GENESIS_RECIPIENT: &str = "NOBODY";

/// Why a header was not accepted as a network's anchor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnchorError {
    #[error(transparent)]
    Header(#[from] BitcoinHeaderError),
    #[error(
        "this is the header of a Bitcoin block mined before this network's start was announced, so it cannot be block {height} (its hash is {hash})"
    )]
    BeforeTheAnnouncement { height: i64, hash: String },
}

impl Network {
    /// Makes a checked Bitcoin header this network's anchor: it fixes the
    /// anchor's hash and dates the first block.
    pub fn use_anchor_header(&mut self, header_hex: &str) -> Result<(), AnchorError> {
        self.use_anchor_header_with_limit(header_hex, BITCOIN_ANCHOR_EASIEST_BITS)
    }

    /// The same with the easiest target a header may state given by the
    /// caller. Every network uses `BITCOIN_ANCHOR_EASIEST_BITS`; another
    /// figure is for tests that follow a small Bitcoin of their own, as
    /// the Go program's tests do by changing `bitcoinAnchorEasiestBits`.
    pub fn use_anchor_header_with_limit(
        &mut self,
        header_hex: &str,
        easiest_bits: u32,
    ) -> Result<(), AnchorError> {
        let (hash, timestamp) = parse_bitcoin_header_with_limit(header_hex, easiest_bits)?;
        if self.anchor.not_before > 0 && timestamp < self.anchor.not_before {
            return Err(AnchorError::BeforeTheAnnouncement {
                height: self.anchor.bitcoin_height,
                hash,
            });
        }
        self.anchor.bitcoin_header = crate::hash::lowercase_as_go(header_hex.trim());
        self.anchor.bitcoin_hash = hash;
        self.genesis_timestamp = timestamp - BITCOIN_CLOCK_ALLOWANCE;
        Ok(())
    }

    /// The text written into the first block's header.
    pub fn genesis_statement(&self) -> String {
        if self.anchor.is_required() {
            format!(
                "CVN genesis | network {} | Bitcoin block {} | {}",
                self.name, self.anchor.bitcoin_height, self.anchor.bitcoin_hash
            )
        } else if !self.anchor.placeholder.is_empty() {
            format!(
                "CVN genesis | network {} | {}",
                self.name, self.anchor.placeholder
            )
        } else {
            String::new()
        }
    }

    /// This network's first block. It pays nothing to anyone.
    pub fn genesis_block(&self) -> Block {
        let transaction = Transaction {
            version: 1,
            id: GENESIS_TRANSACTION_ID.to_string(),
            witness: GENESIS_RECIPIENT.to_string(),
            public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
            inputs: GoList::from(Vec::new()),
            outputs: GoList::from(vec![Output {
                recipient: GENESIS_RECIPIENT.to_string(),
                amount: Amount::from_units(0),
            }]),
            timestamp: self.genesis_timestamp,
            signature: REWARD_SIGNATURE_MARKER.to_string(),
            ..Transaction::default()
        };
        let mut block = Block {
            version: 1,
            height: 0,
            timestamp: self.genesis_timestamp,
            transactions: GoList::from(vec![transaction]),
            prev_hash: EMPTY_UNCLE_HASH.to_string(),
            difficulty: 2,
            nonce: 0,
            guard_matrix: self.genesis_statement(),
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
            ..Block::default()
        };
        block.hash = block_hash(self, &block);
        block
    }
}
