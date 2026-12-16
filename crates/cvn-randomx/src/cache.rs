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
use crate::made::RunnableMemory;
use crate::made_items::ItemCode;
use crate::superscalar::{Maker, Program, ProgramError};

/// The size of the memory, in blocks of 1,024 bytes: 256 MiB.
pub const MEMORY_KIB: u32 = 262_144;
/// How many passes Argon2 makes over the memory.
pub const PASSES: u32 = 3;
/// How many times an item reads from the memory, and so how many programs
/// there are.
pub const CACHE_ACCESSES: usize = 8;
/// How many hashes are worked out side by side, and so how many items of
/// the dataset at once. More than a few gain little: each hash has a
/// scratchpad of 2 MiB, and the processor's own fast memory is soon full.
pub const SIDE_BY_SIDE: usize = 8;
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
    /// Gives memory the processor may run, if whoever made this had any
    /// to give: the programs are then run as code of the processor's own
    /// where they can be ([`crate::made_items`]).
    runnable_memory: Option<RunnableMemory>,
}

/// The eight programs of a key, the way of one maker or the other. This
/// takes a few thousandths of a second.
pub fn programs_of(maker: Maker, key: &[u8]) -> Result<Vec<Program>, ProgramError> {
    let mut generator = Generator::new(key, 0);
    (0..CACHE_ACCESSES)
        .map(|_| Program::generate_as(maker, &mut generator))
        .collect()
}

/// Whether a key's programs come out the same whichever maker makes them,
/// as they do for all but about one key in 530,000. Where the Go program's
/// way cannot make them at all, they do not agree.
pub fn makers_agree(key: &[u8]) -> bool {
    match (
        programs_of(Maker::AsGo, key),
        programs_of(Maker::Published, key),
    ) {
        (Ok(as_go), Ok(published)) => as_go == published,
        _ => false,
    }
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
            runnable_memory: None,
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
            runnable_memory: self.runnable_memory.clone(),
        })
    }

    /// The same cache, given memory the processor may run. Its hashes are
    /// the same. Several asked for together ([`Cache::hash_each`]) are
    /// worked out sooner where the programs can be made into code; one
    /// asked for alone ([`Cache::hash`]) is worked out the plain way all
    /// the same.
    pub fn with_runnable_memory(mut self, give: RunnableMemory) -> Cache {
        self.runnable_memory = Some(give);
        self
    }

    /// The programs as the processor's own code, made now and tried
    /// against the programs themselves, or nothing where the cache was
    /// given no memory to run or the code cannot be had
    /// ([`ItemCode::of`]). It is for one thread's use, and takes some
    /// tens of millionths of a second to make.
    pub fn item_code(&self) -> Option<ItemCode> {
        ItemCode::of(&self.programs, self.runnable_memory.as_ref()?)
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
        self.item_by(number, |which, r| self.programs[which].execute(r))
    }

    /// The same item, with the programs run as the code made of them.
    /// `code` must be this cache's own ([`Cache::item_code`]).
    pub(crate) fn dataset_item_made(&self, code: &ItemCode, number: u64) -> [u64; 8] {
        self.item_by(number, |which, r| code.run(which, r))
    }

    /// An item, with each program run by `run`, which is handed the
    /// program's number and the registers.
    #[inline(always)]
    fn item_by(&self, number: u64, mut run: impl FnMut(usize, &mut [u64; 8])) -> [u64; 8] {
        let constants = &*ITEM_CONSTANTS;
        let mut r = [0u64; 8];
        r[0] = number.wrapping_add(1).wrapping_mul(constants[0]);
        for i in 1..8 {
            r[i] = r[0] ^ constants[i];
        }
        let mut address = number;
        for (which, program) in self.programs.iter().enumerate() {
            let line = self.line(address);
            run(which, &mut r);
            for (register, word) in r.iter_mut().zip(line) {
                *register ^= *word;
            }
            address = r[usize::from(program.address_register)];
        }
        r
    }

    /// Works out several items of the dataset at once, each as
    /// [`Cache::dataset_item`] works it out alone: `items[i]` becomes the
    /// item with the number `numbers[i]`. Worked out together they take
    /// far less time than one after another (see
    /// [`Program::execute_each`]). The two lists are of one length.
    pub fn dataset_items(&self, numbers: &[u64], items: &mut [[u64; 8]]) {
        assert_eq!(numbers.len(), items.len(), "an item for every number");
        let constants = &*ITEM_CONSTANTS;
        for (r, number) in items.iter_mut().zip(numbers) {
            r[0] = number.wrapping_add(1).wrapping_mul(constants[0]);
            for i in 1..8 {
                r[i] = r[0] ^ constants[i];
            }
        }
        // Where each item reads its next line of the memory from. The
        // first line is read at the item's own number. No more are worked
        // out together than `SIDE_BY_SIDE`, so this is not a list that
        // grows.
        let mut addresses = [0u64; SIDE_BY_SIDE];
        for (some_items, some_numbers) in items
            .chunks_mut(SIDE_BY_SIDE)
            .zip(numbers.chunks(SIDE_BY_SIDE))
        {
            let addresses = &mut addresses[..some_numbers.len()];
            addresses.copy_from_slice(some_numbers);
            for program in &self.programs {
                program.execute_each(some_items);
                let register = usize::from(program.address_register & 7);
                for (r, address) in some_items.iter_mut().zip(addresses.iter_mut()) {
                    let line = self.line(*address);
                    for (word, kept) in r.iter_mut().zip(line) {
                        *word ^= *kept;
                    }
                    *address = r[register];
                }
            }
        }
    }

    /// The RandomX hash of some bytes under this cache's key. It is always
    /// worked out the plain way, with nothing of the processor's own code:
    /// this is the hash a new block is judged by.
    pub fn hash(&self, input: &[u8]) -> [u8; 32] {
        crate::vm::Vm::new(self).hash(input)
    }

    /// The same hash worked out with the programs as the processor's own
    /// code, or nothing, and no work done, where that cannot be had
    /// ([`Cache::item_code`]). Making the code anew for each hash is a
    /// thousandth part of the hash.
    pub fn hash_quick(&self, input: &[u8]) -> Option<[u8; 32]> {
        let code = self.item_code()?;
        let mut machine = crate::vm::Vm::new(self).with_made_items(Some(code));
        Some(machine.hash(input))
    }

    /// The RandomX hash of each of several inputs under this cache's key,
    /// in their order: what [`Cache::hash`] gives for each alone. Worked
    /// out together, a few at a time, they take well under half the time.
    /// Each one being worked out holds a scratchpad of 2 MiB.
    ///
    /// Where the programs are had as the processor's own code, the hashes
    /// are worked out one after another with it: 54 thousandths of a
    /// second a hash where it was measured, against 131 side by side the
    /// plain way, and against 84 side by side with the code, since one
    /// hash's 2 MiB stays in the processor's fast memory.
    pub fn hash_each(&self, inputs: &[&[u8]]) -> Vec<[u8; 32]> {
        if let Some(code) = self.item_code() {
            let mut machine = crate::vm::Vm::new(self).with_made_items(Some(code));
            return inputs.iter().map(|input| machine.hash(input)).collect();
        }
        let mut hashes = Vec::with_capacity(inputs.len());
        for some in inputs.chunks(SIDE_BY_SIDE) {
            crate::vm::hash_side_by_side(self, some, &mut hashes);
        }
        hashes
    }
}
