//! Blocks and transfers as they travel between nodes.
//!
//! The field names in a message are the Go program's and are given beside
//! each field here. Reading follows `crate::json`: a message is read the way
//! the Go program reads it, oddities included.

use std::sync::{Condvar, Mutex, PoisonError};

use crate::amount::Amount;
use crate::json::{self, GoList, JsonError, Kind, Reader};
use crate::network::Network;

/// One coin a transfer spends.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Input {
    /// `source_tx_id`: the transaction that made the coin.
    pub source_tx_id: String,
    /// `output_index`: which of that transaction's outputs it is.
    pub index: i64,
    /// `signature`: not used; a transfer that fills it in is refused.
    pub signature: String,
    /// `amount_units`: what the sender believes the coin gives when spent.
    /// It is part of what is signed and must match the coin exactly.
    pub amount_units: i64,
}

/// One coin a transaction makes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Output {
    /// `recipient`: the address the coin is made out to.
    pub recipient: String,
    /// `amount`.
    pub amount: Amount,
}

/// A transfer, or a block's reward transaction.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Transaction {
    /// `version`.
    pub version: u32,
    /// `tx_id`: the identifier.
    pub id: String,
    /// `inputs`.
    pub inputs: GoList<Input>,
    /// `outputs`.
    pub outputs: GoList<Output>,
    /// `signature`: the two numbers of the signature with a bar between.
    pub signature: String,
    /// `public_key`.
    pub public_key: String,
    /// `timestamp`: seconds since 1970.
    pub timestamp: i64,
    /// `free_will_offering`: the fee.
    pub fee: Amount,
    /// `data_size_kb`: not used; must be nought.
    pub data_size_kb: f64,
    /// Whether the size came written as anything but `0`: as `-0`, `0.0`,
    /// `1e-400` or `null`, or as a number thousands of digits long that is
    /// read as nought. A node that makes a transfer or a block writes `0`.
    /// A node that passes one on writes the size it read, and that is `0`
    /// again for every one of those forms but one: a size read as minus
    /// nought is written back as `-0`, as the Go program writes it (see
    /// [`Transaction::size_is_written_plain`]). This is noted when a
    /// message or a stored block is read, and is not itself sent or
    /// stored. From the height a network names, a block that carries such
    /// a transfer is refused (numbers 6, 46 and 47 in `PARITY.md`).
    pub size_oddly_written: bool,
    /// `witness`: the sender's address, or the miner's in a reward.
    pub witness: String,
    /// `extra`: not used; must be empty.
    pub extra: GoList<u8>,
}

/// A block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Block {
    /// `version`.
    pub version: u32,
    /// `current_height`: the block's place in the chain; the first is 0.
    pub height: i64,
    /// `timestamp`: seconds since 1970.
    pub timestamp: i64,
    /// `transactions`: the reward transaction, then the transfers.
    pub transactions: GoList<Transaction>,
    /// `prev_hash`: the identifier of the block before.
    pub prev_hash: String,
    /// `block_hash`: the block's own identifier.
    pub hash: String,
    /// `difficulty`.
    pub difficulty: i64,
    /// `nonce`.
    pub nonce: i64,
    /// `guard_matrix`: text in the header. Only the first block has any.
    pub guard_matrix: String,
    /// `uncle_hash`: not used; must hold its empty value.
    pub uncle_hash: String,
    /// `uncle_miner`: not used; must hold its empty value.
    pub uncle_miner: String,
}

/// Why a message from another node was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("more list items than a valid one can hold")]
    TooManyListItems,
    #[error(transparent)]
    Json(#[from] JsonError),
}

// ---------------------------------------------------------------------------
// Limits on what is read at all
// ---------------------------------------------------------------------------

/// As nodes write them, the transfers, inputs and outputs of valid blocks
/// take about 79 bytes of JSON each at the very least. 48 leaves a margin.
const MIN_WIRE_BYTES_PER_LIST_ITEM: usize = 48;

/// The most list items a valid transfer can hold: its inputs and outputs.
const MAX_TRANSFER_LIST_ITEMS: usize =
    crate::economics::TX_MAX_INPUTS + crate::economics::TX_MAX_OUTPUTS;

/// Counts the items in every list in `data`, at any depth. It assumes the
/// data is well-formed; on anything else its count may be wrong, and the
/// data is then refused when it is read.
pub fn list_items(data: &[u8]) -> usize {
    let mut inside: Vec<bool> = Vec::new(); // true for a list
    let mut count = 0;
    let mut expect_item = false; // just after "[" or after "," in a list
    let (mut in_text, mut escaped) = (false, false);
    for &c in data {
        if in_text {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_text = false;
            }
            continue;
        }
        if matches!(c, b' ' | b'\t' | b'\n' | b'\r') {
            continue;
        }
        if expect_item && c != b']' {
            count += 1;
        }
        expect_item = false;
        match c {
            b'"' => in_text = true,
            b'[' => {
                inside.push(true);
                expect_item = true;
            }
            b'{' => inside.push(false),
            b']' | b'}' => {
                inside.pop();
            }
            b',' => expect_item = inside.last() == Some(&true),
            _ => {}
        }
    }
    count
}

/// Whether data has more list items than any valid block or transfer of its
/// length could have.
fn too_dense_for_its_length(items: usize, length: usize) -> bool {
    items > length / MIN_WIRE_BYTES_PER_LIST_ITEM + 16
}

/// The most list items a valid block can hold, or nothing on a network with
/// no block size limit.
fn max_block_list_items(network: &Network) -> Option<usize> {
    usize::try_from(network.max_block_bytes)
        .ok()
        .filter(|bytes| *bytes > 0)
        .map(|bytes| bytes / 7 + 64)
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Reads an amount. Reading never fails on one: anything but a number
/// written in plain digits gives an amount the rules will refuse.
pub(crate) fn read_amount(reader: &mut Reader, into: &mut Amount) {
    *into = match reader.kind() {
        Kind::Number => Amount::from_message_number(reader.number()),
        _ => {
            reader.skip();
            Amount::unusable()
        }
    };
}

fn read_input(reader: &mut Reader, into: &mut Input) -> Result<(), JsonError> {
    json::read_object(reader, "inputs", |reader, name| {
        if json::names_field(name, "source_tx_id") {
            json::read_text(reader, &mut into.source_tx_id, "source_tx_id")
        } else if json::names_field(name, "output_index") {
            json::read_i64(reader, &mut into.index, "output_index")
        } else if json::names_field(name, "signature") {
            json::read_text(reader, &mut into.signature, "signature")
        } else if json::names_field(name, "amount_units") {
            json::read_i64(reader, &mut into.amount_units, "amount_units")
        } else {
            Ok(())
        }
    })
}

fn read_output(reader: &mut Reader, into: &mut Output) -> Result<(), JsonError> {
    json::read_object(reader, "outputs", |reader, name| {
        if json::names_field(name, "recipient") {
            json::read_text(reader, &mut into.recipient, "recipient")
        } else if json::names_field(name, "amount") {
            read_amount(reader, &mut into.amount);
            Ok(())
        } else {
            Ok(())
        }
    })
}

fn read_transaction(reader: &mut Reader, into: &mut Transaction) -> Result<(), JsonError> {
    json::read_object(reader, "transactions", |reader, name| {
        if json::names_field(name, "version") {
            json::read_u32(reader, &mut into.version, "version")
        } else if json::names_field(name, "tx_id") {
            json::read_text(reader, &mut into.id, "tx_id")
        } else if json::names_field(name, "inputs") {
            json::read_list(reader, &mut into.inputs, "inputs", read_input)
        } else if json::names_field(name, "outputs") {
            json::read_list(reader, &mut into.outputs, "outputs", read_output)
        } else if json::names_field(name, "signature") {
            json::read_text(reader, &mut into.signature, "signature")
        } else if json::names_field(name, "public_key") {
            json::read_text(reader, &mut into.public_key, "public_key")
        } else if json::names_field(name, "timestamp") {
            json::read_i64(reader, &mut into.timestamp, "timestamp")
        } else if json::names_field(name, "free_will_offering") {
            read_amount(reader, &mut into.fee);
            Ok(())
        } else if json::names_field(name, "data_size_kb") {
            json::read_f64_noting_its_form(
                reader,
                &mut into.data_size_kb,
                &mut into.size_oddly_written,
                "data_size_kb",
            )
        } else if json::names_field(name, "witness") {
            json::read_text(reader, &mut into.witness, "witness")
        } else if json::names_field(name, "extra") {
            json::read_bytes(reader, &mut into.extra, "extra")
        } else {
            Ok(())
        }
    })
}

fn read_block(reader: &mut Reader, into: &mut Block) -> Result<(), JsonError> {
    json::read_object(reader, "block", |reader, name| {
        if json::names_field(name, "version") {
            json::read_u32(reader, &mut into.version, "version")
        } else if json::names_field(name, "current_height") {
            json::read_i64(reader, &mut into.height, "current_height")
        } else if json::names_field(name, "timestamp") {
            json::read_i64(reader, &mut into.timestamp, "timestamp")
        } else if json::names_field(name, "transactions") {
            json::read_list(
                reader,
                &mut into.transactions,
                "transactions",
                read_transaction,
            )
        } else if json::names_field(name, "prev_hash") {
            json::read_text(reader, &mut into.prev_hash, "prev_hash")
        } else if json::names_field(name, "block_hash") {
            json::read_text(reader, &mut into.hash, "block_hash")
        } else if json::names_field(name, "difficulty") {
            json::read_i64(reader, &mut into.difficulty, "difficulty")
        } else if json::names_field(name, "nonce") {
            json::read_i64(reader, &mut into.nonce, "nonce")
        } else if json::names_field(name, "guard_matrix") {
            json::read_text(reader, &mut into.guard_matrix, "guard_matrix")
        } else if json::names_field(name, "uncle_hash") {
            json::read_text(reader, &mut into.uncle_hash, "uncle_hash")
        } else if json::names_field(name, "uncle_miner") {
            json::read_text(reader, &mut into.uncle_miner, "uncle_miner")
        } else {
            Ok(())
        }
    })
}

/// Reads a transfer another node or a wallet sent, refusing it unread if it
/// has more inputs and outputs than a valid one can.
pub fn decode_transfer_from_peer(data: &[u8]) -> Result<Transaction, WireError> {
    let items = list_items(data);
    if items > MAX_TRANSFER_LIST_ITEMS || too_dense_for_its_length(items, data.len()) {
        return Err(WireError::TooManyListItems);
    }
    let mut reader = Reader::new(data)?;
    let mut transfer = Transaction::default();
    read_transaction(&mut reader, &mut transfer)?;
    Ok(transfer)
}

/// A block's message longer than this is a large one.
pub const LARGE_BLOCK_MESSAGE_BYTES: usize = 256 << 10;

/// How many large blocks from other nodes are read at once. Within the
/// limits above a block can still take some megabytes to read; a few at a
/// time keeps that bounded however many connections send one together.
pub const LARGE_BLOCKS_READ_AT_ONCE: usize = 4;

/// The places to read a large block, shared by the whole program as the
/// Go program's are (`largeBlockDecodes`).
static LARGE_BLOCK_PLACES: Places = Places {
    free: Mutex::new(LARGE_BLOCKS_READ_AT_ONCE),
    given_back: Condvar::new(),
};

struct Places {
    free: Mutex<usize>,
    given_back: Condvar,
}

/// One of the places to read a large block, held. It is given back when
/// this is let go, however the reading ended.
#[must_use = "the place is given back as soon as this is let go"]
pub struct LargeBlockPlace(());

impl Drop for LargeBlockPlace {
    fn drop(&mut self) {
        let mut free = LARGE_BLOCK_PLACES
            .free
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *free += 1;
        LARGE_BLOCK_PLACES.given_back.notify_one();
    }
}

/// Takes one of the places to read a large block, waiting until one is
/// free. A block that is read takes one by itself; this is for whoever
/// must know that the places are taken, as a test must.
pub fn take_large_block_place() -> LargeBlockPlace {
    let mut free = LARGE_BLOCK_PLACES
        .free
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    while *free == 0 {
        free = LARGE_BLOCK_PLACES
            .given_back
            .wait(free)
            .unwrap_or_else(PoisonError::into_inner);
    }
    *free -= 1;
    LargeBlockPlace(())
}

/// Reads a block another node sent, refusing it unread if its lists hold
/// more than a valid block can. A large block waits its turn: no more than
/// [`LARGE_BLOCKS_READ_AT_ONCE`] are read at once.
pub fn decode_block_from_peer(data: &[u8], network: &Network) -> Result<Block, WireError> {
    let items = list_items(data);
    if max_block_list_items(network).is_some_and(|most| items > most)
        || too_dense_for_its_length(items, data.len())
    {
        return Err(WireError::TooManyListItems);
    }
    let place = (data.len() > LARGE_BLOCK_MESSAGE_BYTES).then(take_large_block_place);
    let read = read_whole_block(data);
    // The place is held until the reading has ended, well or badly, and
    // is let go here by name so that it cannot be let go sooner unseen.
    drop(place);
    read
}

/// Reads a block's bytes, with no limit of its own on lists or places.
fn read_whole_block(data: &[u8]) -> Result<Block, WireError> {
    let mut reader = Reader::new(data)?;
    let mut block = Block::default();
    read_block(&mut reader, &mut block)?;
    Ok(block)
}

/// Reads a reply of blocks to a request for part of the chain.
pub fn decode_block_batch_from_peer(data: &[u8]) -> Result<Vec<Block>, WireError> {
    if too_dense_for_its_length(list_items(data), data.len()) {
        return Err(WireError::TooManyListItems);
    }
    let mut reader = Reader::new(data)?;
    let mut blocks: GoList<Block> = GoList::null();
    json::read_list(&mut reader, &mut blocks, "blocks", read_block)?;
    Ok(blocks.to_vec())
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn write_name(out: &mut String, first: &mut bool, name: &str) {
    if !std::mem::take(first) {
        out.push(',');
    }
    out.push('"');
    out.push_str(name);
    out.push_str("\":");
}

fn write_list<T>(out: &mut String, list: &GoList<T>, mut each: impl FnMut(&mut String, &T)) {
    if list.is_null() {
        out.push_str("null");
        return;
    }
    out.push('[');
    for (place, item) in list.iter().enumerate() {
        if place > 0 {
            out.push(',');
        }
        each(out, item);
    }
    out.push(']');
}

fn write_input(out: &mut String, input: &Input) {
    let mut first = true;
    out.push('{');
    write_name(out, &mut first, "source_tx_id");
    json::write_text(out, &input.source_tx_id);
    write_name(out, &mut first, "output_index");
    out.push_str(&input.index.to_string());
    write_name(out, &mut first, "signature");
    json::write_text(out, &input.signature);
    if input.amount_units != 0 {
        write_name(out, &mut first, "amount_units");
        out.push_str(&input.amount_units.to_string());
    }
    out.push('}');
}

fn write_output(out: &mut String, output: &Output) {
    let mut first = true;
    out.push('{');
    write_name(out, &mut first, "recipient");
    json::write_text(out, &output.recipient);
    write_name(out, &mut first, "amount");
    out.push_str(&output.amount.units().to_string());
    out.push('}');
}

fn write_transaction(out: &mut String, tx: &Transaction) {
    let mut first = true;
    out.push('{');
    write_name(out, &mut first, "version");
    out.push_str(&tx.version.to_string());
    write_name(out, &mut first, "tx_id");
    json::write_text(out, &tx.id);
    write_name(out, &mut first, "inputs");
    write_list(out, &tx.inputs, write_input);
    write_name(out, &mut first, "outputs");
    write_list(out, &tx.outputs, write_output);
    write_name(out, &mut first, "signature");
    json::write_text(out, &tx.signature);
    write_name(out, &mut first, "public_key");
    json::write_text(out, &tx.public_key);
    write_name(out, &mut first, "timestamp");
    out.push_str(&tx.timestamp.to_string());
    write_name(out, &mut first, "free_will_offering");
    out.push_str(&tx.fee.units().to_string());
    write_name(out, &mut first, "data_size_kb");
    json::write_f64(out, tx.data_size_kb);
    write_name(out, &mut first, "witness");
    json::write_text(out, &tx.witness);
    if !tx.extra.is_empty() {
        write_name(out, &mut first, "extra");
        json::write_base64(out, &tx.extra);
    }
    out.push('}');
}

fn write_block(out: &mut String, block: &Block) {
    let mut first = true;
    out.push('{');
    write_name(out, &mut first, "version");
    out.push_str(&block.version.to_string());
    write_name(out, &mut first, "current_height");
    out.push_str(&block.height.to_string());
    write_name(out, &mut first, "timestamp");
    out.push_str(&block.timestamp.to_string());
    write_name(out, &mut first, "transactions");
    write_list(out, &block.transactions, write_transaction);
    write_name(out, &mut first, "prev_hash");
    json::write_text(out, &block.prev_hash);
    write_name(out, &mut first, "block_hash");
    json::write_text(out, &block.hash);
    write_name(out, &mut first, "difficulty");
    out.push_str(&block.difficulty.to_string());
    write_name(out, &mut first, "nonce");
    out.push_str(&block.nonce.to_string());
    write_name(out, &mut first, "guard_matrix");
    json::write_text(out, &block.guard_matrix);
    write_name(out, &mut first, "uncle_hash");
    json::write_text(out, &block.uncle_hash);
    write_name(out, &mut first, "uncle_miner");
    json::write_text(out, &block.uncle_miner);
    out.push('}');
}

/// Reads a block out of a node's own file. Nothing limits its size here: the
/// node wrote it. A block that is not well-formed, or that holds a value of
/// the wrong kind, is one that cannot be read.
pub fn decode_stored_block(data: &[u8]) -> Result<Block, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut block = Block::default();
    read_block(&mut reader, &mut block)?;
    Ok(block)
}

impl Transaction {
    /// The transaction as it is sent to another node.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        write_transaction(&mut out, self);
        out
    }

    /// Whether this node writes the size as the text `0`, whatever form it
    /// came in. It does for nought. It does not for minus nought, which is
    /// written `-0`, nor for any other number.
    pub fn size_is_written_plain(&self) -> bool {
        self.data_size_kb == 0.0 && self.data_size_kb.is_sign_positive()
    }
}

impl Block {
    /// The block as it is sent to another node.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        write_block(&mut out, self);
        out
    }
}

/// One transaction as JSON, as it stands in a block's list of them.
pub fn transaction_to_json(transaction: &Transaction) -> String {
    let mut out = String::new();
    write_transaction(&mut out, transaction);
    out
}

/// A block's transactions as a node writes them in a page: a list, or
/// `null` for a block that has none at all.
pub fn transactions_to_json(transactions: &GoList<Transaction>) -> String {
    let mut out = String::new();
    write_list(&mut out, transactions, write_transaction);
    out
}

/// Blocks as a node sends them to one that is catching up: a list, or
/// `null` if there are none to send.
pub fn blocks_to_json(blocks: &[Block]) -> String {
    if blocks.is_empty() {
        return "null".to_string();
    }
    let written: Vec<String> = blocks.iter().map(Block::to_json).collect();
    format!("[{}]", written.join(","))
}
