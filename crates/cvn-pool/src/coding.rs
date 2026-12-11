//! How the record's entries are written in its file.
//!
//! Each entry begins with one byte, the number of the form it is written
//! in: there is one form yet, the first. After it come the entry's fields
//! in a fixed order: a number is eight bytes, highest first; a text is its
//! length in four bytes and then its bytes; a yes or no is one byte, 1 or
//! 0. An entry that does not read to its very end in this form is one that
//! cannot be read, and none is ever half-believed.
//!
//! The Go program writes its pool's record as JSON in another kind of file.
//! Neither program reads the other's record.

use std::sync::Arc;

use crate::{Account, BlockState, Coin, FoundBlock, Part, Share};

/// The form entries are written in.
const FORM: u8 = 1;

/// The most parts a block's division is read with. A window cannot hold
/// more shares than the record keeps.
const PARTS_AT_MOST: u64 = crate::SHARES_KEPT_AT_MOST as u64;

struct Writer(Vec<u8>);

impl Writer {
    fn new() -> Self {
        Writer(vec![FORM])
    }

    fn i64(mut self, number: i64) -> Self {
        self.0.extend_from_slice(&number.to_be_bytes());
        self
    }

    fn u64(mut self, number: u64) -> Self {
        self.0.extend_from_slice(&number.to_be_bytes());
        self
    }

    fn text(mut self, text: &str) -> Self {
        // No address, hash or identifier is anywhere near this long.
        let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
        self.0.extend_from_slice(&length.to_be_bytes());
        self.0
            .extend_from_slice(&text.as_bytes()[..length as usize]);
        self
    }

    fn flag(mut self, flag: bool) -> Self {
        self.0.push(u8::from(flag));
        self
    }

    fn byte(mut self, byte: u8) -> Self {
        self.0.push(byte);
        self
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        match bytes.split_first() {
            Some((&FORM, rest)) => Some(Reader(rest)),
            _ => None,
        }
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<&'a str> {
        let length = u32::from_be_bytes(self.take(4)?.try_into().ok()?);
        std::str::from_utf8(self.take(length as usize)?).ok()
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Nothing may follow an entry's last field.
    fn end(self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

/// The name a share is kept under: its place, so that the shares lie in the
/// file in the order they came.
pub fn share_key(seq: u64) -> [u8; 8] {
    seq.to_be_bytes()
}

pub fn share_bytes(share: &Share) -> Vec<u8> {
    Writer::new()
        .i64(share.at)
        .i64(share.weight)
        .text(&share.address)
        .0
}

/// A share as it is kept under `key`. One without work or without an
/// address is no share.
pub fn share_from(key: &[u8], bytes: &[u8]) -> Option<Share> {
    let seq = u64::from_be_bytes(key.try_into().ok()?);
    let mut reader = Reader::new(bytes)?;
    let (at, weight, address) = (reader.i64()?, reader.i64()?, reader.text()?);
    reader.end()?;
    (weight > 0 && !address.is_empty()).then(|| Share {
        seq,
        at,
        address: Arc::from(address),
        weight,
    })
}

/// The name a block the pool found is kept under: its height and then its
/// hash, so that the blocks lie in the file lowest first.
pub fn block_key(height: i64, hash: &str) -> Vec<u8> {
    let mut key = height.max(0).to_be_bytes().to_vec();
    key.extend_from_slice(hash.as_bytes());
    key
}

pub fn block_bytes(block: &FoundBlock) -> Vec<u8> {
    let state = match block.state {
        BlockState::Waiting => 0,
        BlockState::Confirmed => 1,
        BlockState::Lost => 2,
    };
    let mut writer = Writer::new()
        .i64(block.height)
        .text(&block.hash)
        .i64(block.at)
        .text(&block.finder)
        .i64(block.difficulty)
        .i64(block.reward_units)
        .i64(block.window_work)
        .byte(state)
        .i64(block.pool_output)
        .i64(block.pool_units)
        .i64(block.decided_at_height)
        .u64(block.parts.len() as u64);
    for part in &block.parts {
        writer = writer
            .text(&part.address)
            .i64(part.units)
            .i64(part.work)
            .flag(part.in_block);
    }
    writer.0
}

/// A block as it is kept under `key`. One whose name is not its own height
/// and hash, that has no hash or stands below the first block that can be
/// mined, is no block the pool found.
pub fn block_from(key: &[u8], bytes: &[u8]) -> Option<FoundBlock> {
    let mut reader = Reader::new(bytes)?;
    let height = reader.i64()?;
    let hash = reader.text()?.to_string();
    let at = reader.i64()?;
    let finder = reader.text()?.to_string();
    let (difficulty, reward_units, window_work) = (reader.i64()?, reader.i64()?, reader.i64()?);
    let state = match reader.byte()? {
        0 => BlockState::Waiting,
        1 => BlockState::Confirmed,
        2 => BlockState::Lost,
        _ => return None,
    };
    let (pool_output, pool_units, decided_at_height) =
        (reader.i64()?, reader.i64()?, reader.i64()?);
    let count = reader.u64()?;
    if count > PARTS_AT_MOST {
        return None;
    }
    let mut parts = Vec::new();
    for _ in 0..count {
        parts.push(Part {
            address: reader.text()?.to_string(),
            units: reader.i64()?,
            work: reader.i64()?,
            in_block: reader.flag()?,
        });
    }
    reader.end()?;
    (height >= 1 && !hash.is_empty() && key == block_key(height, &hash)).then_some(FoundBlock {
        height,
        hash,
        at,
        finder,
        difficulty,
        reward_units,
        window_work,
        state,
        parts,
        pool_output,
        pool_units,
        decided_at_height,
    })
}

pub fn account_bytes(account: &Account) -> Vec<u8> {
    Writer::new()
        .i64(account.earned)
        .i64(account.in_block)
        .i64(account.owed)
        .i64(account.pending)
        .i64(account.paid)
        .0
}

pub fn account_from(bytes: &[u8]) -> Option<Account> {
    let mut reader = Reader::new(bytes)?;
    let account = Account {
        earned: reader.i64()?,
        in_block: reader.i64()?,
        owed: reader.i64()?,
        pending: reader.i64()?,
        paid: reader.i64()?,
    };
    reader.end()?;
    Some(account)
}

/// The name a coin is kept under: the transaction that made it, and its
/// place among that transaction's outputs.
pub fn coin_key(txid: &str, index: i64) -> String {
    format!("{txid}:{index}")
}

pub fn coin_bytes(coin: &Coin) -> Vec<u8> {
    Writer::new()
        .text(&coin.txid)
        .i64(coin.index)
        .i64(coin.units)
        .u64(coin.held_by)
        .0
}

/// A coin as it is kept under `key`. One that holds nothing, or whose name
/// is not its own, is no coin.
pub fn coin_from(key: &[u8], bytes: &[u8]) -> Option<Coin> {
    let mut reader = Reader::new(bytes)?;
    let coin = Coin {
        txid: reader.text()?.to_string(),
        index: reader.i64()?,
        units: reader.i64()?,
        held_by: reader.u64()?,
    };
    reader.end()?;
    (coin.units > 0 && key == coin_key(&coin.txid, coin.index).as_bytes()).then_some(coin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_what_is_read_and_nothing_else_is() {
        let share = Share {
            seq: 9,
            at: -3,
            address: Arc::from("ANN"),
            weight: 40_000,
        };
        let bytes = share_bytes(&share);
        assert_eq!(share_from(&share_key(9), &bytes), Some(share));
        // Cut short, with something after it, in another form, or under a
        // name that is no place: none of them is a share.
        assert_eq!(share_from(&share_key(9), &bytes[..bytes.len() - 1]), None);
        assert_eq!(
            share_from(&share_key(9), &[bytes.as_slice(), b"x"].concat()),
            None
        );
        assert_eq!(
            share_from(&share_key(9), &[&[2u8][..], &bytes[1..]].concat()),
            None
        );
        assert_eq!(share_from(b"nine", &bytes), None);
        assert_eq!(share_from(&share_key(9), b""), None);

        let block = FoundBlock {
            height: 7,
            hash: "aa".to_string(),
            at: 1,
            finder: "ANN".to_string(),
            difficulty: 50,
            reward_units: 100,
            window_work: 100,
            state: BlockState::Lost,
            parts: vec![
                Part {
                    address: "ANN".to_string(),
                    units: 60,
                    work: 60,
                    in_block: true,
                },
                Part {
                    address: "BEN".to_string(),
                    units: 40,
                    work: 40,
                    in_block: false,
                },
            ],
            pool_output: 1,
            pool_units: 40,
            decided_at_height: 20,
        };
        let bytes = block_bytes(&block);
        assert_eq!(block_from(&block_key(7, "aa"), &bytes), Some(block));
        // Under another block's name it is not believed.
        assert_eq!(block_from(&block_key(8, "aa"), &bytes), None);
        assert_eq!(block_from(&block_key(7, "ab"), &bytes), None);

        let account = Account {
            earned: 5,
            in_block: 1,
            owed: 2,
            pending: 1,
            paid: 1,
        };
        assert_eq!(account_from(&account_bytes(&account)), Some(account));
        assert_eq!(account_from(b"{}"), None);

        let coin = Coin {
            txid: "reward".to_string(),
            index: 1,
            units: 40,
            held_by: 0,
        };
        let bytes = coin_bytes(&coin);
        assert_eq!(coin_from(b"reward:1", &bytes), Some(coin));
        assert_eq!(coin_from(b"reward:2", &bytes), None);
    }
}
