//! BLAKE2b as RandomX uses it, and the generator of numbers built on it.

use blake2::digest::consts::U32;
use blake2::{Blake2b, Blake2b512, Digest};

/// The BLAKE2b hash of some bytes, 64 bytes long.
pub fn blake2b_512(data: &[u8]) -> [u8; 64] {
    Blake2b512::digest(data).into()
}

/// The BLAKE2b hash of some bytes, 32 bytes long.
pub fn blake2b_256(data: &[u8]) -> [u8; 32] {
    Blake2b::<U32>::digest(data).into()
}

/// The BLAKE2b hash, 64 bytes long, of several pieces one after another.
pub fn blake2b_512_of(pieces: &[&[u8]]) -> [u8; 64] {
    let mut hasher = Blake2b512::new();
    for piece in pieces {
        hasher.update(piece);
    }
    hasher.finalize().into()
}

/// A run of numbers made from a seed: 64 bytes at a time, each 64 the
/// BLAKE2b hash of the 64 before.
#[derive(Debug, Clone)]
pub struct Generator {
    state: [u8; 64],
    used: usize,
}

impl Generator {
    /// Starts from the first 60 bytes of a seed, with noughts after a
    /// shorter one, and a number in the last four.
    pub fn new(seed: &[u8], nonce: u32) -> Self {
        let mut state = [0u8; 64];
        let taken = seed.len().min(60);
        state[..taken].copy_from_slice(&seed[..taken]);
        state[60..].copy_from_slice(&nonce.to_le_bytes());
        Generator { state, used: 64 }
    }

    fn make_more(&mut self) {
        self.state = blake2b_512(&self.state);
        self.used = 0;
    }

    /// The next byte.
    pub fn byte(&mut self) -> u8 {
        if self.used + 1 > self.state.len() {
            self.make_more();
        }
        let value = self.state[self.used];
        self.used += 1;
        value
    }

    /// The next four bytes as a number, lowest byte first.
    pub fn u32(&mut self) -> u32 {
        if self.used + 4 > self.state.len() {
            self.make_more();
        }
        let at = self.used;
        let value = u32::from_le_bytes([
            self.state[at],
            self.state[at + 1],
            self.state[at + 2],
            self.state[at + 3],
        ]);
        self.used += 4;
        value
    }
}
