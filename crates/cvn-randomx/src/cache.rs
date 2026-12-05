//! What a key is turned into: 256 MiB of memory and eight programs.
//!
//! An item of the dataset is worked out from these whenever a hash asks for
//! one: eight times over, a 64-byte line is read from the memory, the
//! registers are run through one of the programs, and the line is worked
//! into them.

use std::sync::{Arc, LazyLock};

use crate::Settings;
use crate::argon2;
use crate::blake::{Generator, blake2b_512};
use crate::superscalar::{Maker, Program, ProgramError};

/// The size of the memory, in blocks of 1,024 bytes: 256 MiB.
pub const MEMORY_KIB: u32 = 262_144;
/// How many passes Argon2 makes over the memory.
pub const PASSES: u32 = 3;
/// How many times an item reads from the memory, and so how many programs
/// there are.
pub const CACHE_ACCESSES: usize = 8;
/// How many 64-byte lines the memory holds, less one: a mask for a line's
/// number.
const LINE_MASK: u64 = (MEMORY_KIB as u64 * 1024 / 64) - 1;

/// The eight numbers an item's registers start from. The first is a
/// multiplier, the rest come from the BLAKE2b hash of a phrase.
static ITEM_CONSTANTS: LazyLock<[u64; 8]> = LazyLock::new(|| {
    let data = blake2b_512(b"RandomX SuperScalarHash initialize");
    let mut out: [u64; 8] = std::array::from_fn(|i| {
        u64::from_le_bytes(data[8 * i..8 * i + 8].try_into().expect("eight bytes"))
    });
    // The multiplier was chosen because it spreads values well (D. Knuth,
    // The Art of Computer Programming, volume 2).
    out[0] = 6_364_136_223_846_793_005;
    out[1] = out[1].wrapping_add((1 << 33) + 700);
    out[3] = out[3].wrapping_add(1 << 14);
    out
});

/// Why the memory and programs for a key could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CacheError {
    #[error("the programs for this key cannot be made: {0}")]
    Program(#[from] ProgramError),
}

/// The memory and the programs made from one key.
pub struct Cache {
    settings: Settings,
    /// 262,144 blocks of 128 words. It is the same whoever makes the
    /// programs, so two caches of one key share it.
    memory: Arc<Vec<u64>>,
    programs: Vec<Program>,
    maker: Maker,
}

/// The eight programs of a key, the way of one maker or the other. This
/// takes a few thousandths of a second.
pub fn programs_of(maker: Maker, key: &[u8]) -> Result<Vec<Program>, ProgramError> {
    let mut generator = Generator::new(key, 0);
    (0..CACHE_ACCESSES)
        .map(|_| Program::generate_as(maker, &mut generator))
        .collect()
}

impl Cache {
    /// Makes the memory and the programs for a key, the programs as the Go
    /// program makes them. This takes a second or so and 256 MiB.
    pub fn new(key: &[u8], settings: &Settings) -> Result<Cache, CacheError> {
        Cache::made_by(Maker::AsGo, key, settings)
    }

    /// The same, with the programs made the way of one maker or the other.
    /// The programs are made first: a key whose programs cannot be made
    /// costs no memory.
    pub fn made_by(maker: Maker, key: &[u8], settings: &Settings) -> Result<Cache, CacheError> {
        let programs = programs_of(maker, key)?;
        let memory = argon2::fill(key, &settings.argon_salt, PASSES, MEMORY_KIB);
        Ok(Cache {
            settings: settings.clone(),
            memory: Arc::new(memory),
            programs,
            maker,
        })
    }

    /// This key's cache with the programs made the other maker's way. The
    /// memory is shared, not made again, so this costs next to nothing.
    /// `key` must be the key this cache was made from.
    pub fn remade_by(&self, maker: Maker, key: &[u8]) -> Result<Cache, CacheError> {
        Ok(Cache {
            settings: self.settings.clone(),
            memory: Arc::clone(&self.memory),
            programs: programs_of(maker, key)?,
            maker,
        })
    }

    /// Whose way the programs were made.
    pub fn maker(&self) -> Maker {
        self.maker
    }

    /// The settings this cache was made with.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The whole memory, as 64-bit words.
    pub fn memory(&self) -> &[u64] {
        &self.memory
    }

    /// The eight programs.
    pub fn programs(&self) -> &[Program] {
        &self.programs
    }

    /// The 64-byte line of the memory a number points at.
    fn line(&self, address: u64) -> &[u64] {
        let line = (address & LINE_MASK) as usize;
        &self.memory[line * 8..line * 8 + 8]
    }

    /// Works out the item of the dataset with this number.
    pub fn dataset_item(&self, number: u64) -> [u64; 8] {
        let constants = &*ITEM_CONSTANTS;
        let mut r = [0u64; 8];
        r[0] = number.wrapping_add(1).wrapping_mul(constants[0]);
        for i in 1..8 {
            r[i] = r[0] ^ constants[i];
        }
        let mut address = number;
        for program in &self.programs {
            let line = self.line(address);
            program.execute(&mut r);
            for (register, word) in r.iter_mut().zip(line) {
                *register ^= *word;
            }
            address = r[usize::from(program.address_register)];
        }
        r
    }

    /// The RandomX hash of some bytes under this cache's key.
    pub fn hash(&self, input: &[u8]) -> [u8; 32] {
        crate::vm::Vm::new(self).hash(input)
    }
}
