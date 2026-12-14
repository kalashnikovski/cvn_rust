//! The rules for a transfer and for the transactions of a block.
//!
//! A transfer has no fields beyond the ones its sender signs, and the
//! signature covers the network's name, so a transfer made for one CVN
//! network is worthless on every other.
//!
//! # Two of three
//!
//! From a height a network names (`Network::shared_addresses_from`), a
//! transfer of version 2 spends the coins of an address three keys share
//! (`address.rs`). It differs from an ordinary transfer in two fields and
//! in nothing else:
//!
//! - `public_key` holds the three keys as the address is made from them.
//! - `signature` holds three places with a comma between, one for each
//!   key in its order. Exactly two hold a signature of the transfer's
//!   identifier by that place's key, written as an ordinary transfer
//!   writes one; the third is empty.
//!
//! The identifier covers the version and all three keys, so what one key
//! signs cannot be read as an ordinary transfer or as a transfer of other
//! keys. The Go program has no such rule: to it, and to a network that
//! names no height, version 2 is a version nobody knows.

use std::collections::HashSet;

use crate::address::{
    AddressError, SHARED_KEYS, SHARED_SIGNERS, address_of_public_key,
    address_of_shared_keys_as_written, looks_like_address, shared_keys,
};
use crate::amount::{Amount, AmountError, add_units, format_units};
use crate::block::{
    RewardFormatError, block_size_bytes, check_reward_format, transaction_size_bytes, write_field,
};
use crate::economics::{
    BlockAccounting, REWARD_MAX_OUTPUTS, TX_MAX_ADDRESS_LENGTH, TX_MAX_INPUTS, TX_MAX_OUTPUTS,
    TX_MAX_PER_BLOCK,
};
use crate::hash::{is_lower_hex, sha256_hex};
use crate::network::Network;
use crate::signature::{is_lower_form, verify_signature};
use crate::wire::{Block, Transaction};

/// An unspent coin as the rules keep it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coin {
    pub amount: Amount,
    /// The address the coin is made out to.
    pub recipient: String,
    /// The height of the block that made the coin, or that last swept it.
    /// Nought on a network that does not sweep.
    pub age: i64,
    /// What a sweep took off the amount and set aside on the coin for its
    /// owner. Spending the coin spends it too.
    pub held_units: i64,
}

impl Coin {
    /// What spending the coin gives its owner: its amount and whatever is
    /// set aside on it.
    pub fn spend_units(&self) -> i64 {
        // A coin read from a damaged file can hold any figure. The sum
        // wraps round then, as the Go program's does, and the rules refuse
        // the coin for what it comes to.
        self.amount.units().wrapping_add(self.held_units)
    }
}

/// One coin a block consumed. It is kept so that removing the block can put
/// the coin back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpentCoin {
    pub key: String,
    pub coin: Coin,
}

/// The name a coin is kept under: the transaction that made it and its
/// place among that transaction's outputs.
pub fn coin_key(tx_id: &str, index: i64) -> String {
    format!("{tx_id}_{index}")
}

/// Everything a sender commits to: who pays, which coins are spent, who
/// receives how much. It leaves out the identifier and the signature.
pub fn signing_body(network: &Network, tx: &Transaction) -> String {
    let mut out = String::new();
    write_field(&mut out, "CVN_TX_V2");
    write_field(&mut out, &network.name);
    write_field(&mut out, &tx.version.to_string());
    write_field(&mut out, &tx.public_key);
    write_field(&mut out, &tx.timestamp.to_string());
    write_field(&mut out, &tx.fee.hash_text());
    write_field(&mut out, &tx.witness);
    write_field(&mut out, &tx.inputs.len().to_string());
    for input in tx.inputs.iter() {
        write_field(&mut out, &input.source_tx_id);
        write_field(&mut out, &input.index.to_string());
        write_field(&mut out, &input.amount_units.to_string());
    }
    write_field(&mut out, &tx.outputs.len().to_string());
    for output in tx.outputs.iter() {
        write_field(&mut out, &output.recipient);
        write_field(&mut out, &output.amount.hash_text());
    }
    out
}

/// The only valid identifier for a transfer.
pub fn transaction_id(network: &Network, tx: &Transaction) -> String {
    format!("TX_{}", sha256_hex(signing_body(network, tx).as_bytes()))
}

/// A digest of every stored field of a transaction, signature included. A
/// block's identifier is built from these.
pub fn content_digest(network: &Network, tx: &Transaction) -> String {
    let mut out = String::new();
    write_field(&mut out, &tx.id);
    write_field(&mut out, &signing_body(network, tx));
    write_field(&mut out, &tx.signature);
    sha256_hex(out.as_bytes())
}

/// Why a transfer is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransferError {
    #[error("transfer spends no coins")]
    NoInputs,
    #[error("transfer has {0} inputs (limit {limit})", limit = TX_MAX_INPUTS)]
    TooManyInputs(usize),
    #[error("transfer has {0} outputs (allowed 1-{limit})", limit = TX_MAX_OUTPUTS)]
    OutputCount(usize),
    #[error("invalid fee field")]
    InvalidFee,
    #[error("invalid size field")]
    InvalidSize,
    #[error("oversized transfer fields")]
    OversizedFields,
    #[error("transfer version {0} is not known")]
    UnknownVersion(u32),
    #[error("transfer carries fields that are not part of the format")]
    ExtraFields,
    #[error("public key must be 128 lower-case hex digits")]
    PublicKeyForm,
    #[error("signature must be two numbers of 64 lower-case hex digits each")]
    SignatureForm,
    #[error("signature is not in its lower form")]
    SignatureNotLower,
    #[error("malformed input")]
    MalformedInput,
    #[error("coin {0} listed twice")]
    CoinListedTwice(String),
    #[error("invalid recipient address")]
    InvalidRecipient,
    #[error("an output must be at least {} CVN and no more than can exist", format_units(*.0))]
    OutputAmount(i64),
    #[error("public key must be 128 hex characters")]
    PublicKeyLength,
    #[error(transparent)]
    Address(#[from] AddressError),
    #[error("the sender field must hold the sender's address and nothing else")]
    SenderField,
    #[error("transfer ID does not match its contents")]
    IdMismatch,
    #[error("malformed signature")]
    MalformedSignature,
    #[error("signature does not match the sender's key")]
    BadSignature,
    #[error(
        "a transfer from a shared address must name its three public keys, each 128 lower-case hex digits, in rising order with a bar between"
    )]
    SharedKeysForm,
    #[error(
        "a transfer from a shared address must have three places for signatures with a comma between, each empty or two numbers of 64 lower-case hex digits"
    )]
    SharedSignatureForm,
    #[error("a transfer from a shared address needs the signatures of {needed} of its keys, and has {0}", needed = SHARED_SIGNERS)]
    SharedSignatureCount(usize),
    #[error("signature number {0} does not match key number {0} of the shared address")]
    BadSharedSignature(usize),
    #[error("transfer {0} is already on the chain")]
    AlreadyOnChain(String),
    #[error("coin {0} is already being spent")]
    AlreadyBeingSpent(String),
    #[error("coin {0} does not exist or is already spent")]
    NoSuchCoin(String),
    #[error("coin {0} does not belong to the signer")]
    NotTheSigners(String),
    #[error("coin {0} has an unusable amount")]
    UnusableCoin(String),
    #[error(
        "coin {key} holds {} CVN and {} CVN set aside for its owner, {} CVN in all, not the {} CVN the sender signed for",
        format_units(*.amount), format_units(*.held), format_units(*.worth), format_units(*.stated)
    )]
    WrongAmountWithHeld {
        key: String,
        amount: i64,
        held: i64,
        worth: i64,
        stated: i64,
    },
    #[error("coin {key} holds {} CVN, not the {} CVN the sender signed for", format_units(*.worth), format_units(*.stated))]
    WrongAmount {
        key: String,
        worth: i64,
        stated: i64,
    },
    #[error(transparent)]
    Amount(#[from] AmountError),
    #[error("transfer pays out {} but only takes in {}", format_units(*.outputs), format_units(*.inputs))]
    PaysOutMore { outputs: i64, inputs: i64 },
    #[error("transfer states a fee of {} CVN but leaves {} CVN unaccounted for", format_units(*.stated), format_units(*.left))]
    FeeMismatch { stated: i64, left: i64 },
}

/// Refuses a transfer that carries anything its sender did not sign, or that
/// is written in a form another could be rewritten into.
///
/// It takes both versions a transfer can have. Whether a network knows
/// version 2, and from which height, is asked apart
/// ([`check_transfer_standalone`], [`version_is_refused_at`]).
pub fn check_transfer_format(tx: &Transaction) -> Result<(), TransferError> {
    checked_format(tx, SHARED_SIGNERS).map(|_| ())
}

/// [`check_transfer_format`], which hands back what it read of the keys
/// and signatures of a transfer from a shared address, so that they are
/// read once (the third round of outside review, part R9: they were read
/// three times over, each key being shown a point of the curve each time).
///
/// `signers` is how many signatures a transfer from a shared address must
/// have: two by the rules, one for a transfer a holder has begun.
fn checked_format(
    tx: &Transaction,
    signers: usize,
) -> Result<Option<SharedPlaces<'_>>, TransferError> {
    if tx.version != 1 && tx.version != SHARED_TRANSFER_VERSION {
        return Err(TransferError::UnknownVersion(tx.version));
    }
    if tx.data_size_kb != 0.0
        || !tx.extra.is_empty()
        || tx.inputs.iter().any(|input| !input.signature.is_empty())
    {
        return Err(TransferError::ExtraFields);
    }
    // One way to write a key and a signature, so that nobody can rewrite a
    // signed transfer into a different-looking one that is just as valid.
    if tx.version == SHARED_TRANSFER_VERSION {
        return shared_signatures(tx, signers).map(Some);
    }
    if !is_lower_hex(&tx.public_key, 128) {
        return Err(TransferError::PublicKeyForm);
    }
    let parts: Vec<&str> = tx.signature.split('|').collect();
    if parts.len() != 2 || !is_lower_hex(parts[0], 64) || !is_lower_hex(parts[1], 64) {
        return Err(TransferError::SignatureForm);
    }
    if !is_lower_form(parts[1]) {
        return Err(TransferError::SignatureNotLower);
    }
    Ok(None)
}

/// The version of a transfer that two of the three keys of a shared
/// address sign.
pub const SHARED_TRANSFER_VERSION: u32 = 2;

/// One key of a shared address, and the two numbers of its signature if it
/// signed.
type SharedPlace<'a> = (&'a str, Option<(&'a str, &'a str)>);
/// The three keys of a shared address, each with its signature if it
/// signed.
type SharedPlaces<'a> = [SharedPlace<'a>; SHARED_KEYS];

/// The keys of a transfer from a shared address, and beside each the two
/// numbers of its signature if it signed. Refuses any way of writing them
/// but the one.
fn shared_signatures(tx: &Transaction, signers: usize) -> Result<SharedPlaces<'_>, TransferError> {
    let (out, signed) = shared_places(tx)?;
    if signed != signers {
        return Err(TransferError::SharedSignatureCount(signed));
    }
    Ok(out)
}

/// The keys of a transfer from a shared address with the signatures
/// written beside them, however many that is, and their number.
fn shared_places(tx: &Transaction) -> Result<(SharedPlaces<'_>, usize), TransferError> {
    let keys = shared_keys(&tx.public_key).ok_or(TransferError::SharedKeysForm)?;
    let mut places = tx.signature.split(',');
    let mut out = [(keys[0], None), (keys[1], None), (keys[2], None)];
    let mut signed = 0;
    for slot in out.iter_mut() {
        let place = places.next().ok_or(TransferError::SharedSignatureForm)?;
        if place.is_empty() {
            continue;
        }
        let (r, s) = place
            .split_once('|')
            .filter(|(r, s)| is_lower_hex(r, 64) && is_lower_hex(s, 64))
            .ok_or(TransferError::SharedSignatureForm)?;
        if !is_lower_form(s) {
            return Err(TransferError::SignatureNotLower);
        }
        slot.1 = Some((r, s));
        signed += 1;
    }
    if places.next().is_some() {
        return Err(TransferError::SharedSignatureForm);
    }
    Ok((out, signed))
}

/// How many signatures a transfer from a shared address has, if every one
/// written is by the key of its place: none, one, two or three. For a
/// transfer that is still being signed, which the rules would refuse for
/// their number alone. A holder asked to sign second is shown nothing
/// whose first signature does not stand.
///
/// The signatures are of the identifier as it is written; whether that is
/// the transfer's own is for the one who asks to check.
pub fn shared_signatures_that_stand(tx: &Transaction) -> Result<usize, TransferError> {
    if tx.version != SHARED_TRANSFER_VERSION {
        return Err(TransferError::UnknownVersion(tx.version));
    }
    let (places, signed) = shared_places(tx)?;
    for (number, (key, signature)) in places.into_iter().enumerate() {
        if let Some((r, s)) = signature
            && !verify_signature(key, &tx.id, r, s)
        {
            return Err(TransferError::BadSharedSignature(number + 1));
        }
    }
    Ok(signed)
}

/// Whether a transfer could not be in a block at a height for its version:
/// one from a shared address, below the height from which the network has
/// such addresses or on a network that has none. A node asks this of a
/// block's transfers and of a transfer that waits to be put in the next
/// block.
pub fn version_is_refused_at(network: &Network, height: i64, tx: &Transaction) -> bool {
    tx.version == SHARED_TRANSFER_VERSION && !network.shared_addresses_at(height)
}

/// Whether a transfer could not be in a block at a height for the way its
/// size was written. A node asks this of a transfer that waits to be put
/// in the next block.
pub fn size_is_refused_at(network: &Network, height: i64, tx: &Transaction) -> bool {
    network.sizes_must_be_plain_at(height) && tx.size_oddly_written
}

/// Checks everything about a transfer that needs no coins: shape, identifier
/// and signature. Returns the address that signed it.
pub fn check_transfer_standalone(
    network: &Network,
    tx: &Transaction,
) -> Result<String, TransferError> {
    check_standalone(network, tx, SHARED_SIGNERS)
}

/// Checks a transfer from a shared address that one holder has begun and
/// signed, for the holder asked to sign second: everything
/// [`check_transfer_standalone`] checks, with one signature where the
/// rules want two, and that what it says its coins give is what it pays
/// out and its fee together. So nothing is shown for signing that no node
/// would take, and the fee shown is the fee that would be taken. Whether
/// its coins are there, and give what it says, only a node can tell.
pub fn check_begun_shared_transfer(
    network: &Network,
    tx: &Transaction,
) -> Result<String, TransferError> {
    if tx.version != SHARED_TRANSFER_VERSION {
        return Err(TransferError::UnknownVersion(tx.version));
    }
    let sender = check_standalone(network, tx, 1)?;
    let mut inputs = 0i64;
    for input in tx.inputs.iter() {
        if input.amount_units < 0 {
            return Err(TransferError::MalformedInput);
        }
        inputs = add_units(inputs, input.amount_units)?;
    }
    let mut outputs = 0i64;
    for output in tx.outputs.iter() {
        outputs = add_units(outputs, output.amount.units())?;
    }
    if outputs > inputs {
        return Err(TransferError::PaysOutMore { outputs, inputs });
    }
    if tx.fee.units() != inputs - outputs {
        return Err(TransferError::FeeMismatch {
            stated: tx.fee.units(),
            left: inputs - outputs,
        });
    }
    Ok(sender)
}

/// [`check_transfer_standalone`], for a transfer that must have `signers`
/// signatures if it is from a shared address.
fn check_standalone(
    network: &Network,
    tx: &Transaction,
    signers: usize,
) -> Result<String, TransferError> {
    if tx.inputs.is_empty() {
        return Err(TransferError::NoInputs);
    }
    if tx.inputs.len() > TX_MAX_INPUTS {
        return Err(TransferError::TooManyInputs(tx.inputs.len()));
    }
    if tx.outputs.is_empty() || tx.outputs.len() > TX_MAX_OUTPUTS {
        return Err(TransferError::OutputCount(tx.outputs.len()));
    }
    if !tx.fee.is_valid_fee() {
        return Err(TransferError::InvalidFee);
    }
    if !tx.data_size_kb.is_finite() {
        return Err(TransferError::InvalidSize);
    }
    if tx.extra.len() > 1024 || tx.witness.len() > TX_MAX_ADDRESS_LENGTH {
        return Err(TransferError::OversizedFields);
    }
    // A network that names no height for shared addresses knows one
    // version, as the Go program does.
    if tx.version != 1 && network.shared_addresses_from.is_none() {
        return Err(TransferError::UnknownVersion(tx.version));
    }
    let shared = checked_format(tx, signers)?;
    let mut seen = HashSet::with_capacity(tx.inputs.len());
    for input in tx.inputs.iter() {
        if input.source_tx_id.is_empty()
            || input.index < 0
            || input.source_tx_id.len() > 200
            || input.signature.len() > 300
        {
            return Err(TransferError::MalformedInput);
        }
        let key = coin_key(&input.source_tx_id, input.index);
        if !seen.insert(key.clone()) {
            return Err(TransferError::CoinListedTwice(key));
        }
    }
    let minimum = network.minimum_output_units();
    for output in tx.outputs.iter() {
        if !looks_like_address(&output.recipient) {
            return Err(TransferError::InvalidRecipient);
        }
        if !output.amount.is_spendable() || output.amount.units() < minimum {
            return Err(TransferError::OutputAmount(minimum));
        }
    }
    if let Some(places) = shared {
        return check_shared_signatures(network, tx, places);
    }
    if tx.public_key.len() != 128 {
        return Err(TransferError::PublicKeyLength);
    }
    let sender = address_of_public_key(&tx.public_key)?;
    if tx.witness != sender {
        return Err(TransferError::SenderField);
    }
    if tx.id != transaction_id(network, tx) {
        return Err(TransferError::IdMismatch);
    }
    let parts: Vec<&str> = tx.signature.split('|').collect();
    if parts.len() != 2 || tx.signature.len() > 300 {
        return Err(TransferError::MalformedSignature);
    }
    if !verify_signature(&tx.public_key, &tx.id, parts[0], parts[1]) {
        return Err(TransferError::BadSignature);
    }
    Ok(sender)
}

/// The last of what [`check_transfer_standalone`] checks, for a transfer
/// from a shared address: that the sender is the address its three keys
/// make, that the identifier is the transfer's own, and that each of the
/// two signatures is by the key of its place.
///
/// `places` is what [`checked_format`] read of the transfer: its three
/// keys, each shown to be a point of the curve, written the one way.
fn check_shared_signatures(
    network: &Network,
    tx: &Transaction,
    places: SharedPlaces<'_>,
) -> Result<String, TransferError> {
    let sender = address_of_shared_keys_as_written(&tx.public_key);
    if tx.witness != sender {
        return Err(TransferError::SenderField);
    }
    if tx.id != transaction_id(network, tx) {
        return Err(TransferError::IdMismatch);
    }
    for (number, (key, signature)) in places.into_iter().enumerate() {
        if let Some((r, s)) = signature
            && !verify_signature(key, &tx.id, r, s)
        {
            return Err(TransferError::BadSharedSignature(number + 1));
        }
    }
    Ok(sender)
}

/// Checks a transfer against the coins: every input must exist, be unspent
/// (also within this block, by `already_spent`) and belong to the signer,
/// and outputs may not exceed inputs. All amounts are whole units and every
/// comparison is exact. Returns the fee in units and the coins consumed.
///
/// A coin gives its spender its amount and whatever a sweep has set aside on
/// it. That whole figure is what the input must state and what the sender
/// signed for.
pub fn check_transfer_against_coins(
    network: &Network,
    tx: &Transaction,
    lookup: &dyn Fn(&str) -> Option<Coin>,
    already_spent: &HashSet<String>,
) -> Result<(i64, Vec<SpentCoin>), TransferError> {
    let sender = check_transfer_standalone(network, tx)?;
    check_sound_transfer_against_coins(tx, &sender, lookup, already_spent)
}

/// [`check_transfer_against_coins`] for a transfer already shown sound in
/// itself: `sender` is what [`check_transfer_standalone`] answered for
/// this very transfer. A node that has just made that check at its door
/// does not make it a second time (the third round of outside review,
/// part R9: every transfer that came in had its signatures checked
/// twice).
pub fn check_sound_transfer_against_coins(
    tx: &Transaction,
    sender: &str,
    lookup: &dyn Fn(&str) -> Option<Coin>,
    already_spent: &HashSet<String>,
) -> Result<(i64, Vec<SpentCoin>), TransferError> {
    if lookup(&coin_key(&tx.id, 0)).is_some() {
        return Err(TransferError::AlreadyOnChain(tx.id.clone()));
    }
    let mut input_units = 0i64;
    let mut consumed = Vec::with_capacity(tx.inputs.len());
    for input in tx.inputs.iter() {
        let key = coin_key(&input.source_tx_id, input.index);
        if already_spent.contains(&key) {
            return Err(TransferError::AlreadyBeingSpent(key));
        }
        let Some(coin) = lookup(&key) else {
            return Err(TransferError::NoSuchCoin(key));
        };
        if coin.recipient.trim() != sender {
            return Err(TransferError::NotTheSigners(key));
        }
        if !coin.amount.is_valid_fee() || coin.held_units < 0 {
            return Err(TransferError::UnusableCoin(key));
        }
        let worth = coin.spend_units();
        if input.amount_units != worth {
            return Err(if coin.held_units > 0 {
                TransferError::WrongAmountWithHeld {
                    key,
                    amount: coin.amount.units(),
                    held: coin.held_units,
                    worth,
                    stated: input.amount_units,
                }
            } else {
                TransferError::WrongAmount {
                    key,
                    worth,
                    stated: input.amount_units,
                }
            });
        }
        input_units = add_units(input_units, worth)?;
        consumed.push(SpentCoin { key, coin });
    }
    let mut output_units = 0i64;
    for output in tx.outputs.iter() {
        output_units = add_units(output_units, output.amount.units())?;
    }
    if output_units > input_units {
        return Err(TransferError::PaysOutMore {
            outputs: output_units,
            inputs: input_units,
        });
    }
    // The fee a sender signs is the fee that is taken: no more can leave the
    // sender's coins than they agreed to.
    if tx.fee.units() != input_units - output_units {
        return Err(TransferError::FeeMismatch {
            stated: tx.fee.units(),
            left: input_units - output_units,
        });
    }
    Ok((input_units - output_units, consumed))
}

/// Why the transactions of a block are refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BlockRuleError {
    #[error("block has no reward transaction")]
    NoReward,
    #[error("block has {0} transactions (limit {limit})", limit = TX_MAX_PER_BLOCK)]
    TooManyTransactions(usize),
    #[error("reward transaction must not spend coins")]
    RewardSpendsCoins,
    #[error("reward transaction ID does not name height {0}")]
    RewardNamesAnotherHeight(i64),
    #[error("reward transaction pays {0} addresses (limit {limit})", limit = REWARD_MAX_OUTPUTS)]
    RewardPaysTooMany(usize),
    #[error(transparent)]
    RewardFormat(#[from] RewardFormatError),
    #[error("block is {size} bytes (limit {limit})")]
    TooLarge { size: usize, limit: i64 },
    #[error("invalid reward output")]
    InvalidRewardOutput,
    #[error("reward transaction pays {0} twice")]
    RewardPaysTwice(String),
    #[error("a reward output must be at least {} CVN", format_units(*.0))]
    RewardOutputTooSmall(i64),
    #[error(transparent)]
    Amount(#[from] AmountError),
    #[error("reward transaction ID already used")]
    RewardNameUsed,
    #[error("transaction {0} appears twice")]
    AppearsTwice(String),
    #[error("transfer {} rejected: {source}", first_20(.id))]
    Transfer { id: String, source: TransferError },
    #[error(
        "block has more than {0} transfers that pay a fee; the rest of a block is for transfers that pay nothing"
    )]
    TooManyPaidTransfers(usize),
    #[error(
        "the transfers in the block that pay a fee measure more than {0} bytes; the rest of a block is for transfers that pay nothing"
    )]
    PaidTransfersTooLarge(i64),
    #[error("reward of {} exceeds the allowed {}", format_units(*.claimed), format_units(*.allowed))]
    RewardTooHigh { claimed: i64, allowed: i64 },
    #[error("transaction {} gives its size in a form no node writes", first_20(.0))]
    SizeOddlyWritten(String),
}

fn first_20(text: &str) -> String {
    text.chars().take(20).collect()
}

/// Applies the transaction rules to every transaction in a block. `lookup`
/// must describe the coins as they stand just before this block, and
/// `vault_before_units` the vault's balance at that point. Returns the
/// block's accounting and the coins the block consumes.
pub fn validate_block_transactions(
    network: &Network,
    block: &Block,
    lookup: &dyn Fn(&str) -> Option<Coin>,
    vault_before_units: i64,
) -> Result<(BlockAccounting, Vec<SpentCoin>), BlockRuleError> {
    let Some((reward, transfers)) = block.transactions.split_first() else {
        return Err(BlockRuleError::NoReward);
    };
    if block.transactions.len() > TX_MAX_PER_BLOCK {
        return Err(BlockRuleError::TooManyTransactions(
            block.transactions.len(),
        ));
    }
    // From the height a network names, a size must have come written as a
    // node writes it. Before that height, and on a network that names
    // none, a size that reads as nought passes however it was written, as
    // in the Go program (numbers 6, 46 and 47 in `PARITY.md`).
    if network.sizes_must_be_plain_at(block.height)
        && let Some(odd) = block.transactions.iter().find(|tx| tx.size_oddly_written)
    {
        return Err(BlockRuleError::SizeOddlyWritten(odd.id.clone()));
    }
    if !reward.inputs.is_empty() {
        return Err(BlockRuleError::RewardSpendsCoins);
    }
    if !reward
        .id
        .starts_with(&format!("TX_COINBASE_H{}_", block.height))
        || reward.id.len() > 200
    {
        return Err(BlockRuleError::RewardNamesAnotherHeight(block.height));
    }
    // A reward may pay up to REWARD_MAX_OUTPUTS addresses, each of them
    // once. The reward one day reaches nought, and a block with no fees then
    // has nothing to pay out, so no output at all is allowed too.
    if reward.outputs.len() > REWARD_MAX_OUTPUTS {
        return Err(BlockRuleError::RewardPaysTooMany(reward.outputs.len()));
    }
    check_reward_format(reward, block)?;
    if network.max_block_bytes > 0 {
        let size = block_size_bytes(network, block);
        if i64::try_from(size).map_or(true, |size| size > network.max_block_bytes) {
            return Err(BlockRuleError::TooLarge {
                size,
                limit: network.max_block_bytes,
            });
        }
    }
    let minimum = network.minimum_output_units();
    let mut reward_units = 0i64;
    let mut rewarded: HashSet<&str> = HashSet::with_capacity(reward.outputs.len());
    for output in reward.outputs.iter() {
        if !looks_like_address(&output.recipient) || !output.amount.is_spendable() {
            return Err(BlockRuleError::InvalidRewardOutput);
        }
        // One coin for each address: paying an address twice in one reward
        // would only make more coins of the same amount.
        if !rewarded.insert(&output.recipient) {
            return Err(BlockRuleError::RewardPaysTwice(output.recipient.clone()));
        }
        // A reward coin obeys the same minimum as every other coin. What a
        // block cannot pay because of it stays in the vault.
        if output.amount.units() < minimum {
            return Err(BlockRuleError::RewardOutputTooSmall(minimum));
        }
        reward_units = add_units(reward_units, output.amount.units())?;
    }
    if lookup(&coin_key(&reward.id, 0)).is_some() {
        return Err(BlockRuleError::RewardNameUsed);
    }

    let mut seen: HashSet<&str> = HashSet::from([reward.id.as_str()]);
    let mut spent_in_block: HashSet<String> = HashSet::new();
    let mut total_fee_units = 0i64;
    let mut consumed = Vec::new();
    // The transfers that pay a fee are counted and measured as they are
    // checked. The reward transaction is not a transfer and is in neither
    // figure.
    let (paid_limit, paid_bytes_limit) = network.paid_transfer_limits();
    let (mut paid_count, mut paid_bytes) = (0usize, 0i64);
    for tx in transfers {
        if !seen.insert(&tx.id) {
            return Err(BlockRuleError::AppearsTwice(tx.id.clone()));
        }
        // A transfer from a shared address is in no block below the
        // height the network names for them. Asked before anything is
        // worked out of it: no signature is checked and no coin looked
        // for on the way to refusing the block.
        if version_is_refused_at(network, block.height, tx) {
            return Err(BlockRuleError::Transfer {
                id: tx.id.clone(),
                source: TransferError::UnknownVersion(tx.version),
            });
        }
        let (fee_units, spent) = check_transfer_against_coins(network, tx, lookup, &spent_in_block)
            .map_err(|source| BlockRuleError::Transfer {
                id: tx.id.clone(),
                source,
            })?;
        if fee_units > 0 {
            paid_count += 1;
            paid_bytes = paid_bytes.wrapping_add(
                i64::try_from(transaction_size_bytes(network, tx)).unwrap_or(i64::MAX),
            );
            if paid_count > paid_limit {
                return Err(BlockRuleError::TooManyPaidTransfers(paid_limit));
            }
            if paid_bytes_limit > 0 && paid_bytes > paid_bytes_limit {
                return Err(BlockRuleError::PaidTransfersTooLarge(paid_bytes_limit));
            }
        }
        spent_in_block.extend(spent.iter().map(|coin| coin.key.clone()));
        total_fee_units = add_units(total_fee_units, fee_units)?;
        consumed.extend(spent);
    }

    // The reward outputs may pay at most the newly issued reward, the
    // vault's payout for this block, and the transfers' fees. Exact, with no
    // tolerance.
    let accounting = network.account_for_block(block.height, total_fee_units, vault_before_units);
    if reward_units > accounting.miner_allowance_units() {
        return Err(BlockRuleError::RewardTooHigh {
            claimed: reward_units,
            allowed: accounting.miner_allowance_units(),
        });
    }
    Ok((accounting, consumed))
}
