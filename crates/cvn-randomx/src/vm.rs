//! The virtual machine a hash is worked out on.
//!
//! A hash runs eight programs, one after another. Each program is 256
//! instructions made from the state the program before it left, and is run
//! 2,048 times over a scratchpad of 2 MiB, reading one item of the dataset
//! on every run. What the registers hold after the eighth program, with a
//! fingerprint of the scratchpad, is hashed into the 32 bytes of the result.
//!
//! This is the plain form of the machine: each instruction is looked at and
//! carried out in turn. It follows the Go program's interpreter. A miner's
//! machine may have the processor run a program as code of its own instead
//! ([`crate::made`]), which leaves everything as the plain form leaves it.

use std::ops::DerefMut;

use crate::aes;
use crate::blake::{blake2b_256, blake2b_512};
use crate::cache::Cache;
use crate::dataset::Dataset;
use crate::float::{self, Rounding};
use crate::made::{Made, Run};
use crate::made_items::ItemCode;
use crate::processor::Help;
use crate::superscalar::reciprocal;

/// The size of the scratchpad, in bytes.
pub const SCRATCHPAD_SIZE: usize = 2_097_152;
/// How many instructions a program holds.
pub const PROGRAM_SIZE: usize = 256;
/// How many times a program is run.
pub const PROGRAM_ITERATIONS: usize = 2048;
// `Vm::run_program` works out the items of two runs at a time.
const _: () = assert!(PROGRAM_ITERATIONS.is_multiple_of(2));
/// How many programs a hash runs.
pub const PROGRAM_COUNT: usize = 8;
/// The bytes a program is made from: 128 of settings, 8 for an instruction.
const PROGRAM_BYTES: usize = 16 * 8 + PROGRAM_SIZE * 8;

// Masks that keep an address inside a level of the scratchpad, on a
// boundary of 8 or of 64 bytes.
const L1_MASK: u32 = (16_384 / 8 - 1) * 8;
const L2_MASK: u32 = (262_144 / 8 - 1) * 8;
const L3_MASK: u32 = (2_097_152 / 8 - 1) * 8;
const L3_MASK_64: u64 = (2_097_152 / 64 - 1) * 64;
/// Keeps an address inside the first 2 GiB of the dataset, on a boundary of
/// 64 bytes.
const DATASET_ALIGN_MASK: u64 = (crate::DATASET_BASE_SIZE - 1) & !63;

const CONDITION_OFFSET: u64 = 8;
const CONDITION_MASK: u32 = (1 << 8) - 1;
/// A store with its condition at or above this goes anywhere in the
/// scratchpad.
const STORE_L3_CONDITION: u8 = 14;

const MANTISSA_MASK: u64 = (1 << 52) - 1;
/// Keeps the mantissa and the low four bits of the exponent of an E value.
const DYNAMIC_MANTISSA_MASK: u64 = (1 << (52 + 4)) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Nop,
    IaddRs,
    IaddM,
    IaddMz,
    IsubR,
    IsubI,
    IsubM,
    IsubMz,
    ImulR,
    ImulI,
    ImulM,
    ImulMz,
    ImulhR,
    ImulhM,
    ImulhMz,
    IsmulhR,
    IsmulhM,
    IsmulhMz,
    InegR,
    IxorR,
    IxorI,
    IxorM,
    IxorMz,
    IrorR,
    IrorI,
    IrolR,
    IrolI,
    IswapR,
    FswapRf,
    FswapRe,
    FaddR,
    FaddM,
    FsubR,
    FsubM,
    FscalR,
    FmulR,
    FdivM,
    FsqrtR,
    Cfround,
    Cbranch,
    Istore,
}

/// One instruction, made ready to carry out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Instruction {
    pub(crate) op: Op,
    pub(crate) dst: usize,
    pub(crate) src: usize,
    pub(crate) shift: u32,
    pub(crate) mem_mask: u32,
    pub(crate) imm: u64,
    /// Where a branch goes back to: the instruction before the one that
    /// runs next. It may be -1.
    pub(crate) target: i32,
}

/// A small positive number from 64 made-up bits: its exponent from the top
/// five, its mantissa from the low 52.
fn small_positive_float(entropy: u64) -> f64 {
    let exponent = ((entropy >> 59) + 1023) & 0x7ff;
    f64::from_bits((exponent << 52) | (entropy & MANTISSA_MASK))
}

/// The bits that are forced into every E value of a program: 22 low bits
/// of mantissa and the upper part of the exponent.
fn exponent_mask(entropy: u64) -> u64 {
    let exponent = 0x300 | ((entropy >> 60) << 4);
    (entropy & ((1 << 22) - 1)) | (exponent << 52)
}

fn mask_register(value: f64, mask: u64) -> f64 {
    f64::from_bits((value.to_bits() & DYNAMIC_MANTISSA_MASK) | mask)
}

fn sign_extend(value: u32) -> u64 {
    i64::from(value as i32) as u64
}

/// Makes 256 instructions ready from their 8 bytes each.
pub(crate) fn compile(bytes: &[u8]) -> Vec<Instruction> {
    // For each register, the last instruction that changed it: where a
    // branch on that register goes back to.
    let mut last_changed = [-1i32; 8];
    let mut program = Vec::with_capacity(PROGRAM_SIZE);
    for (i, raw) in bytes
        .as_chunks::<8>()
        .0
        .iter()
        .take(PROGRAM_SIZE)
        .enumerate()
    {
        let at = i as i32;
        let (opcode, modifier) = (raw[0], raw[3]);
        let imm32 = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let imm64 = sign_extend(imm32);
        let dst = usize::from(raw[1] % 8);
        let src = usize::from(raw[2] % 8);
        let mut ins = Instruction {
            op: Op::Nop,
            dst,
            src,
            shift: 0,
            mem_mask: 0,
            imm: 0,
            target: 0,
        };
        let level = if modifier % 4 != 0 { L1_MASK } else { L2_MASK };
        // An instruction that reads the scratchpad at an address from a
        // register, or, when source and destination are the same register,
        // at a fixed address anywhere in the scratchpad.
        let memory_operand = |ins: &mut Instruction, from_register: Op, fixed: Op| {
            if src != dst {
                ins.op = from_register;
                ins.imm = imm64;
                ins.mem_mask = level;
            } else {
                ins.op = fixed;
                ins.mem_mask = L3_MASK;
                ins.imm = u64::from(imm64 as u32 & L3_MASK);
            }
        };
        // An instruction on two registers, or, when they are the same
        // register, on the register and a constant.
        let register_operand = |ins: &mut Instruction, two: Op, constant: Op| {
            if src != dst {
                ins.op = two;
            } else {
                ins.op = constant;
                ins.imm = imm64;
            }
        };
        let float_memory = |ins: &mut Instruction, op: Op| {
            ins.op = op;
            ins.dst = usize::from(raw[1] % 4);
            ins.mem_mask = level;
            ins.imm = imm64;
        };
        match opcode {
            0..=15 => {
                ins.op = Op::IaddRs;
                ins.shift = u32::from((modifier >> 2) % 4);
                if dst == 5 {
                    ins.imm = imm64;
                }
                last_changed[dst] = at;
            }
            16..=22 => {
                memory_operand(&mut ins, Op::IaddM, Op::IaddMz);
                last_changed[dst] = at;
            }
            23..=38 => {
                register_operand(&mut ins, Op::IsubR, Op::IsubI);
                last_changed[dst] = at;
            }
            39..=45 => {
                memory_operand(&mut ins, Op::IsubM, Op::IsubMz);
                last_changed[dst] = at;
            }
            46..=61 => {
                register_operand(&mut ins, Op::ImulR, Op::ImulI);
                last_changed[dst] = at;
            }
            62..=65 => {
                memory_operand(&mut ins, Op::ImulM, Op::ImulMz);
                last_changed[dst] = at;
            }
            66..=69 => {
                ins.op = Op::ImulhR;
                last_changed[dst] = at;
            }
            70 => {
                memory_operand(&mut ins, Op::ImulhM, Op::ImulhMz);
                last_changed[dst] = at;
            }
            71..=74 => {
                ins.op = Op::IsmulhR;
                last_changed[dst] = at;
            }
            75 => {
                memory_operand(&mut ins, Op::IsmulhM, Op::IsmulhMz);
                last_changed[dst] = at;
            }
            76..=83 => {
                // A multiplication by the reciprocal of a constant. Nought
                // and powers of two have none worth multiplying by.
                if imm32 & imm32.wrapping_sub(1) != 0 {
                    ins.op = Op::ImulI;
                    ins.imm = reciprocal(imm32);
                    last_changed[dst] = at;
                }
            }
            84..=85 => {
                ins.op = Op::InegR;
                last_changed[dst] = at;
            }
            86..=100 => {
                register_operand(&mut ins, Op::IxorR, Op::IxorI);
                last_changed[dst] = at;
            }
            101..=105 => {
                memory_operand(&mut ins, Op::IxorM, Op::IxorMz);
                last_changed[dst] = at;
            }
            106..=113 => {
                register_operand(&mut ins, Op::IrorR, Op::IrorI);
                last_changed[dst] = at;
            }
            114..=115 => {
                register_operand(&mut ins, Op::IrolR, Op::IrolI);
                last_changed[dst] = at;
            }
            116..=119 => {
                if src != dst {
                    ins.op = Op::IswapR;
                    last_changed[dst] = at;
                    last_changed[src] = at;
                }
            }
            120..=123 => {
                if dst < 4 {
                    ins.op = Op::FswapRf;
                } else {
                    ins.op = Op::FswapRe;
                    ins.dst = dst - 4;
                }
            }
            124..=139 => {
                ins.op = Op::FaddR;
                ins.dst = usize::from(raw[1] % 4);
                ins.src = usize::from(raw[2] % 4);
            }
            140..=144 => float_memory(&mut ins, Op::FaddM),
            145..=160 => {
                ins.op = Op::FsubR;
                ins.dst = usize::from(raw[1] % 4);
                ins.src = usize::from(raw[2] % 4);
            }
            161..=165 => float_memory(&mut ins, Op::FsubM),
            166..=171 => {
                ins.op = Op::FscalR;
                ins.dst = usize::from(raw[1] % 4);
            }
            172..=203 => {
                ins.op = Op::FmulR;
                ins.dst = usize::from(raw[1] % 4);
                ins.src = usize::from(raw[2] % 4);
            }
            204..=207 => float_memory(&mut ins, Op::FdivM),
            208..=213 => {
                ins.op = Op::FsqrtR;
                ins.dst = usize::from(raw[1] % 4);
            }
            214..=238 => {
                ins.op = Op::Cbranch;
                ins.target = last_changed[dst];
                let shift = u64::from(modifier >> 4) + CONDITION_OFFSET;
                // The constant added has the bit at `shift` set and the bit
                // below it clear, so that a jump is not taken twice running.
                ins.imm = (imm64 | (1 << shift)) & !(1 << (shift - 1));
                ins.mem_mask = CONDITION_MASK << shift;
                last_changed = [at; 8];
            }
            239 => {
                ins.op = Op::Cfround;
                ins.imm = u64::from(imm32 & 63);
            }
            240..=255 => {
                ins.op = Op::Istore;
                ins.imm = imm64;
                ins.mem_mask = if (modifier >> 4) < STORE_L3_CONDITION {
                    level
                } else {
                    L3_MASK
                };
            }
        }
        program.push(ins);
    }
    program
}

/// The registers of the machine.
#[derive(Debug, Clone)]
struct Registers {
    r: [u64; 8],
    f: [[f64; 2]; 4],
    e: [[f64; 2]; 4],
    a: [[f64; 2]; 4],
}

impl Registers {
    fn cleared() -> Self {
        Registers {
            r: [0; 8],
            f: [[0.0; 2]; 4],
            e: [[0.0; 2]; 4],
            a: [[0.0; 2]; 4],
        }
    }

    /// The registers as 256 bytes: r0 to r7, then f, e and a.
    fn bytes(&self) -> [u8; 256] {
        let mut out = [0u8; 256];
        for (i, value) in self.r.iter().enumerate() {
            out[8 * i..8 * i + 8].copy_from_slice(&value.to_le_bytes());
        }
        for (group, values) in [&self.f, &self.e, &self.a].into_iter().enumerate() {
            for (i, value) in values.iter().flatten().enumerate() {
                let at = 64 + 64 * group + 8 * i;
                out[at..at + 8].copy_from_slice(&value.to_bits().to_le_bytes());
            }
        }
        out
    }
}

/// What a program keeps from one of its runs to the next.
struct Running {
    program: Vec<Instruction>,
    /// Where in the dataset this run reads, and where the next will.
    ma: u32,
    mx: u32,
    /// Which registers say where to read: one of each pair.
    read_reg: [usize; 4],
    dataset_offset: u64,
    e_mask: [u64; 2],
    /// Where in the scratchpad this run reads and writes.
    sp_addr0: u64,
    sp_addr1: u64,
}

impl Running {
    /// The number of the item a run reads that looks at this place of the
    /// dataset (`ma`, or for the next run `mx`).
    fn number_at(&self, place: u32) -> u64 {
        (self.dataset_offset + u64::from(place)) / 64
    }
}

/// Works out the hashes of several inputs under one key side by side, and
/// adds them to `hashes` in the inputs' order. Each is what
/// [`Vm::hash`] gives for it alone.
///
/// Every hash runs eight programs 2,048 times each and reads one item of
/// the dataset on every run, so the machines are kept in step: each is run
/// as far as its item, the items of all of them are worked out together
/// (which is where the time is saved, see [`Cache::dataset_items`]), and
/// each is run on.
pub(crate) fn hash_side_by_side(cache: &Cache, inputs: &[&[u8]], hashes: &mut Vec<[u8; 32]>) {
    let mut machines: Vec<Vm> = inputs.iter().map(|_| Vm::new(cache)).collect();
    for (machine, input) in machines.iter_mut().zip(inputs) {
        machine.begin(input);
    }
    let mut numbers = vec![0u64; machines.len()];
    let mut items = vec![[0u64; 8]; machines.len()];
    for _ in 0..PROGRAM_COUNT {
        let mut running: Vec<Running> = machines.iter_mut().map(Vm::start_program).collect();
        for _ in 0..PROGRAM_ITERATIONS {
            for ((machine, running), number) in
                machines.iter_mut().zip(&mut running).zip(&mut numbers)
            {
                *number = machine.run_to_the_item(running);
            }
            cache.dataset_items(&numbers, &mut items);
            for ((machine, running), item) in machines.iter_mut().zip(&mut running).zip(&items) {
                machine.run_on_from_the_item(running, item);
            }
        }
        for machine in &mut machines {
            machine.end_program();
        }
    }
    hashes.extend(machines.iter_mut().map(Vm::finish));
}

/// Where a machine has its items of the dataset from.
#[derive(Clone, Copy)]
enum Items<'a> {
    /// Each is worked out from a key's memory when it is asked for.
    WorkedOut(&'a Cache),
    /// All of them were worked out before, and are read.
    Kept(&'a Dataset),
}

/// A machine for working out hashes under one key. `S` is the 2 MiB it
/// works in: memory of its own, or memory lent to it for a hash (see
/// [`Vm::over_in`]).
pub struct Vm<'a, S = Vec<u8>> {
    items: Items<'a>,
    /// How many items the extra part of the dataset holds.
    extra_items: u64,
    scratchpad: S,
    /// The 64 bytes the next program is made from.
    seed: [u8; 64],
    registers: Registers,
    rounding: Rounding,
    /// The bytes the last program was made from.
    program_bytes: Vec<u8>,
    programs_run: usize,
    /// What the machine may ask of the processor.
    help: Help,
    /// Memory to have the processor run programs in as code of its own,
    /// if the machine was given any.
    made: Option<Made>,
    /// The key's eight programs as the processor's own code, if the
    /// machine works its items out and was given the code.
    item_code: Option<ItemCode>,
}

impl<'a> Vm<'a> {
    pub fn new(cache: &'a Cache) -> Self {
        Vm::with(
            Items::WorkedOut(cache),
            cache.settings().dataset_extra_items(),
        )
    }

    /// A machine that reads its items from a table of them all. Its
    /// hashes are those of a machine made from the key's memory.
    pub fn over(dataset: &'a Dataset) -> Self {
        Vm::with(Items::Kept(dataset), dataset.extra_items())
    }

    fn with(items: Items<'a>, extra_items: u64) -> Self {
        Vm::working_in(items, extra_items, vec![0u8; SCRATCHPAD_SIZE])
    }
}

impl<'a, S: DerefMut<Target = [u8]>> Vm<'a, S> {
    /// A machine over a table, working in memory that is lent to it: a
    /// thread keeps the 2 MiB from one hash to the next, and a miner may
    /// have them from the system in a large page. A hash fills all of the
    /// memory before it reads any, so what it held does not matter.
    ///
    /// # Panics
    ///
    /// If the memory is not exactly [`SCRATCHPAD_SIZE`] bytes.
    pub fn over_in(dataset: &'a Dataset, scratchpad: S) -> Self {
        assert_eq!(
            scratchpad.len(),
            SCRATCHPAD_SIZE,
            "a machine works in exactly 2 MiB"
        );
        Vm::working_in(Items::Kept(dataset), dataset.extra_items(), scratchpad)
    }

    fn working_in(items: Items<'a>, extra_items: u64, scratchpad: S) -> Self {
        Vm {
            items,
            extra_items,
            scratchpad,
            seed: [0u8; 64],
            registers: Registers::cleared(),
            rounding: Rounding::Nearest,
            program_bytes: vec![0u8; PROGRAM_BYTES],
            programs_run: 0,
            // A machine that checks works with plain arithmetic alone. A
            // machine over a table is a miner's, and what it finds is
            // checked by one of the other kind.
            help: match items {
                Items::WorkedOut(_) => Help::none(),
                Items::Kept(_) => Help::found(),
            },
            made: None,
            item_code: None,
        }
    }

    /// The same machine, asking of the processor what `help` says and no
    /// more. Its hashes are the same whatever is given here.
    pub fn with_help(mut self, help: Help) -> Self {
        self.help = help;
        self
    }

    /// The same machine, which has the processor run its programs as code
    /// of its own in the memory handed in, where it reads a table and the
    /// processor is of the kind the code is for. Its hashes are the same
    /// whatever is given here.
    /// The same machine, working its items out with the code made of its
    /// key's programs. The code must be that of the cache the machine was
    /// made from ([`Cache::item_code`]). The hashes are the same.
    pub fn with_made_items(mut self, code: Option<ItemCode>) -> Self {
        self.item_code = code;
        self
    }

    pub fn with_made(mut self, made: Option<Made>) -> Self {
        self.made = made;
        self
    }

    /// The memory the machine was given to run programs in, for the next
    /// machine to have. There is none if none was given, or if the system
    /// would not have code run in it.
    pub fn into_made(self) -> Option<Made> {
        self.made
    }

    /// The RandomX hash of some bytes.
    pub fn hash(&mut self, input: &[u8]) -> [u8; 32] {
        self.begin(input);
        for _ in 0..PROGRAM_COUNT {
            self.run_program();
        }
        self.finish()
    }

    /// The first step of a hash: the seed is the BLAKE2b hash of the input,
    /// and the scratchpad is filled from it.
    pub fn begin(&mut self, input: &[u8]) {
        self.seed = blake2b_512(input);
        aes::fill_1r_with(self.help, &mut self.seed, &mut self.scratchpad);
        self.rounding = Rounding::Nearest;
        self.programs_run = 0;
    }

    /// Makes the next program from the seed and runs it. After every program
    /// but the eighth, the seed for the next is the BLAKE2b hash of the
    /// registers.
    pub fn run_program(&mut self) {
        let mut running = self.start_program();
        if !self.run_made(&running) {
            // The item of the next run, where it was worked out with this
            // one's.
            let mut ahead: Option<[u64; 8]> = None;
            for _ in 0..PROGRAM_ITERATIONS {
                let number = self.run_to_the_item(&mut running);
                match self.items {
                    Items::WorkedOut(cache) => {
                        let item = match &self.item_code {
                            Some(code) => cache.dataset_item_made(code, number),
                            // Which item the next run reads is settled
                            // before this one's is read, so the two are
                            // worked out together, in far less time than
                            // one after the other. A program has an even
                            // number of runs: none is worked out in vain.
                            None => ahead.take().unwrap_or_else(|| {
                                let next = running.number_at(running.mx);
                                let mut items = [[0u64; 8]; 2];
                                cache.dataset_items(&[number, next], &mut items);
                                ahead = Some(items[1]);
                                items[0]
                            }),
                        };
                        self.run_on_from_the_item(&mut running, &item);
                    }
                    Items::Kept(dataset) => {
                        self.run_on_from_the_item(&mut running, dataset.item(number));
                    }
                }
            }
        }
        self.end_program();
    }

    /// Has the processor run the program, all its 2,048 times, as code of
    /// its own, where the machine reads a table and was given memory for
    /// code. It says whether it did. If not, nothing has changed, and the
    /// memory is let go: what refused once is not asked 16,000 times more.
    fn run_made(&mut self, running: &Running) -> bool {
        let (Items::Kept(dataset), Some(made)) = (self.items, self.made.as_mut()) else {
            return false;
        };
        let first = usize::try_from(running.dataset_offset / 64).unwrap_or(usize::MAX);
        let ran = dataset.items().get(first..).is_some_and(|items| {
            made.run(Run {
                program: &running.program,
                read_reg: running.read_reg,
                r: &mut self.registers.r,
                f: &mut self.registers.f,
                e: &mut self.registers.e,
                a: &self.registers.a,
                e_mask: running.e_mask,
                scratchpad: &mut self.scratchpad,
                items,
                ma: running.ma,
                mx: running.mx,
                rounding: &mut self.rounding,
            })
        });
        if !ran {
            self.made = None;
        }
        ran
    }

    /// What follows a program's last run: the seed for the next program.
    fn end_program(&mut self) {
        self.programs_run += 1;
        if self.programs_run < PROGRAM_COUNT {
            self.seed = blake2b_512(&self.registers.bytes());
        }
    }

    /// The last step of a hash, after the eighth program.
    pub fn finish(&mut self) -> [u8; 32] {
        self.seed = aes::hash_1r_with(self.help, &self.scratchpad);
        let mut bytes = self.registers.bytes();
        bytes[192..].copy_from_slice(&self.seed);
        blake2b_256(&bytes)
    }

    /// The 64 bytes the next program is made from, or after `finish` the
    /// fingerprint of the scratchpad.
    pub fn seed(&self) -> &[u8; 64] {
        &self.seed
    }

    pub fn scratchpad(&self) -> &[u8] {
        &self.scratchpad
    }

    /// The registers as 256 bytes: r0 to r7, then f, e and a.
    pub fn register_bytes(&self) -> [u8; 256] {
        self.registers.bytes()
    }

    /// The rounding mode as the two bits a program sets it with.
    pub fn rounding_mode(&self) -> u8 {
        self.rounding as u8
    }

    /// The bytes the last program was made from.
    pub fn program_bytes(&self) -> &[u8] {
        &self.program_bytes
    }

    fn load64(&self, address: u32) -> u64 {
        let at = address as usize;
        u64::from_le_bytes(self.scratchpad[at..at + 8].try_into().expect("eight bytes"))
    }

    /// Two whole numbers of 32 bits read from the scratchpad as two floats.
    fn load_floats(&self, address: u32) -> [f64; 2] {
        let at = address as usize;
        let word = |at: usize| {
            i32::from_le_bytes(self.scratchpad[at..at + 4].try_into().expect("four bytes"))
        };
        [f64::from(word(at)), f64::from(word(at + 4))]
    }

    /// Makes the next program from the seed, and the registers ready for
    /// its first run.
    fn start_program(&mut self) -> Running {
        aes::fill_4r_with(self.help, &mut self.seed, &mut self.program_bytes);
        let entropy: [u64; 16] = std::array::from_fn(|i| {
            u64::from_le_bytes(
                self.program_bytes[8 * i..8 * i + 8]
                    .try_into()
                    .expect("eight bytes"),
            )
        });
        self.registers = Registers::cleared();
        for (i, bits) in entropy[..8].iter().enumerate() {
            self.registers.a[i / 2][i % 2] = small_positive_float(*bits);
        }
        let ma = (entropy[8] & DATASET_ALIGN_MASK) as u32;
        let mx = entropy[10] as u32;
        // Which registers say where to read: one of each pair.
        let read_reg: [usize; 4] =
            std::array::from_fn(|i| 2 * i + ((entropy[12] >> i) & 1) as usize);
        let extra_items = self.extra_items;
        let dataset_offset = (entropy[13] % (extra_items + 1)) * 64;
        let e_mask = [exponent_mask(entropy[14]), exponent_mask(entropy[15])];
        let program = compile(&self.program_bytes[128..]);
        Running {
            program,
            ma,
            mx,
            read_reg,
            dataset_offset,
            e_mask,
            sp_addr0: u64::from(mx),
            sp_addr1: u64::from(ma),
        }
    }

    /// One run of the program as far as the item of the dataset it reads:
    /// the registers are stirred with the scratchpad and the instructions
    /// carried out. It gives the number of the item.
    fn run_to_the_item(&mut self, running: &mut Running) -> u64 {
        let read_reg = running.read_reg;
        let e_mask = running.e_mask;
        let mix = self.registers.r[read_reg[0]] ^ self.registers.r[read_reg[1]];
        running.sp_addr0 = (running.sp_addr0 ^ mix) & L3_MASK_64;
        running.sp_addr1 = (running.sp_addr1 ^ (mix >> 32)) & L3_MASK_64;
        let (sp_addr0, sp_addr1) = (running.sp_addr0, running.sp_addr1);

        for i in 0..8 {
            self.registers.r[i] ^= self.load64(sp_addr0 as u32 + 8 * i as u32);
        }
        for i in 0..4 {
            self.registers.f[i] = self.load_floats(sp_addr1 as u32 + 8 * i as u32);
        }
        for i in 0..4 {
            let loaded = self.load_floats(sp_addr1 as u32 + 8 * (i as u32 + 4));
            self.registers.e[i] = [
                mask_register(loaded[0], e_mask[0]),
                mask_register(loaded[1], e_mask[1]),
            ];
        }

        self.execute(&running.program, &e_mask);

        running.mx ^= (self.registers.r[read_reg[2]] ^ self.registers.r[read_reg[3]]) as u32;
        running.mx &= DATASET_ALIGN_MASK as u32;
        // The run after this one reads its item from where `mx` now says.
        if let Items::Kept(dataset) = self.items {
            dataset.fetch_ahead(running.number_at(running.mx));
        }
        running.number_at(running.ma)
    }

    /// The rest of the run: the item is worked into the registers, and the
    /// registers written back to the scratchpad.
    fn run_on_from_the_item(&mut self, running: &mut Running, item: &[u64; 8]) {
        for (register, word) in self.registers.r.iter_mut().zip(item) {
            *register ^= *word;
        }
        std::mem::swap(&mut running.mx, &mut running.ma);

        let at = running.sp_addr1 as usize;
        for (i, value) in self.registers.r.iter().enumerate() {
            self.scratchpad[at + 8 * i..at + 8 * i + 8].copy_from_slice(&value.to_le_bytes());
        }
        let at = running.sp_addr0 as usize;
        for i in 0..4 {
            for half in 0..2 {
                let mixed =
                    self.registers.f[i][half].to_bits() ^ self.registers.e[i][half].to_bits();
                self.registers.f[i][half] = f64::from_bits(mixed);
                let place = at + 16 * i + 8 * half;
                self.scratchpad[place..place + 8].copy_from_slice(&mixed.to_le_bytes());
            }
        }
        running.sp_addr0 = 0;
        running.sp_addr1 = 0;
    }

    /// Carries out a program's instructions once.
    fn execute(&mut self, program: &[Instruction], e_mask: &[u64; 2]) {
        #[cfg(target_arch = "x86_64")]
        if self.help.fma() {
            // SAFETY: `execute_with_fma` is the same code built for a
            // processor that multiplies and adds in one step. A `Help`
            // says it does only when the processor was asked and said so
            // (`Help::found`); it cannot be made otherwise.
            #[allow(unsafe_code)]
            unsafe {
                self.execute_with_fma(program, e_mask);
            }
            return;
        }
        self.execute_as_written(program, e_mask);
    }

    /// The instructions carried out by a processor that multiplies and
    /// adds in one step: what a rounding left out of a product is then one
    /// instruction where it was a call to the C library. The result is
    /// the same to the last bit, for both are exact.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "fma")]
    fn execute_with_fma(&mut self, program: &[Instruction], e_mask: &[u64; 2]) {
        self.execute_as_written(program, e_mask);
    }

    #[inline(always)]
    fn execute_as_written(&mut self, program: &[Instruction], e_mask: &[u64; 2]) {
        let mode = |vm: &Self| vm.rounding;
        let mut pc = 0i32;
        while (pc as usize) < program.len() {
            let i = &program[pc as usize];
            let address = |vm: &Self, register: usize| {
                (vm.registers.r[register].wrapping_add(i.imm) as u32) & i.mem_mask
            };
            match i.op {
                Op::Nop => {}
                Op::IaddRs => {
                    self.registers.r[i.dst] = self.registers.r[i.dst]
                        .wrapping_add((self.registers.r[i.src] << i.shift).wrapping_add(i.imm));
                }
                Op::IaddM => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_add(self.load64(address(self, i.src)));
                }
                Op::IaddMz => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_add(self.load64(i.imm as u32))
                }
                Op::IsubR => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_sub(self.registers.r[i.src])
                }
                Op::IsubI => self.registers.r[i.dst] = self.registers.r[i.dst].wrapping_sub(i.imm),
                Op::IsubM => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_sub(self.load64(address(self, i.src)));
                }
                Op::IsubMz => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_sub(self.load64(i.imm as u32))
                }
                Op::ImulR => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_mul(self.registers.r[i.src])
                }
                Op::ImulI => self.registers.r[i.dst] = self.registers.r[i.dst].wrapping_mul(i.imm),
                Op::ImulM => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_mul(self.load64(address(self, i.src)));
                }
                Op::ImulMz => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].wrapping_mul(self.load64(i.imm as u32))
                }
                Op::ImulhR => {
                    self.registers.r[i.dst] =
                        high_unsigned(self.registers.r[i.dst], self.registers.r[i.src])
                }
                Op::ImulhM => {
                    self.registers.r[i.dst] =
                        high_unsigned(self.registers.r[i.dst], self.load64(address(self, i.src)));
                }
                Op::ImulhMz => {
                    self.registers.r[i.dst] =
                        high_unsigned(self.registers.r[i.dst], self.load64(i.imm as u32))
                }
                Op::IsmulhR => {
                    self.registers.r[i.dst] =
                        high_signed(self.registers.r[i.dst], self.registers.r[i.src])
                }
                Op::IsmulhM => {
                    self.registers.r[i.dst] =
                        high_signed(self.registers.r[i.dst], self.load64(address(self, i.src)));
                }
                Op::IsmulhMz => {
                    self.registers.r[i.dst] =
                        high_signed(self.registers.r[i.dst], self.load64(i.imm as u32))
                }
                Op::InegR => self.registers.r[i.dst] = self.registers.r[i.dst].wrapping_neg(),
                Op::IxorR => self.registers.r[i.dst] ^= self.registers.r[i.src],
                Op::IxorI => self.registers.r[i.dst] ^= i.imm,
                Op::IxorM => self.registers.r[i.dst] ^= self.load64(address(self, i.src)),
                Op::IxorMz => self.registers.r[i.dst] ^= self.load64(i.imm as u32),
                Op::IrorR => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].rotate_right((self.registers.r[i.src] & 63) as u32)
                }
                Op::IrorI => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].rotate_right((i.imm & 63) as u32)
                }
                Op::IrolR => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].rotate_left((self.registers.r[i.src] & 63) as u32)
                }
                Op::IrolI => {
                    self.registers.r[i.dst] =
                        self.registers.r[i.dst].rotate_left((i.imm & 63) as u32)
                }
                Op::IswapR => self.registers.r.swap(i.dst, i.src),
                Op::FswapRf => self.registers.f[i.dst].swap(0, 1),
                Op::FswapRe => self.registers.e[i.dst].swap(0, 1),
                Op::FaddR => {
                    let (f, a) = (self.registers.f[i.dst], self.registers.a[i.src]);
                    self.registers.f[i.dst] = [
                        float::add(f[0], a[0], mode(self)),
                        float::add(f[1], a[1], mode(self)),
                    ];
                }
                Op::FaddM => {
                    let (f, m) = (
                        self.registers.f[i.dst],
                        self.load_floats(address(self, i.src)),
                    );
                    self.registers.f[i.dst] = [
                        float::add(f[0], m[0], mode(self)),
                        float::add(f[1], m[1], mode(self)),
                    ];
                }
                Op::FsubR => {
                    let (f, a) = (self.registers.f[i.dst], self.registers.a[i.src]);
                    self.registers.f[i.dst] = [
                        float::sub(f[0], a[0], mode(self)),
                        float::sub(f[1], a[1], mode(self)),
                    ];
                }
                Op::FsubM => {
                    let (f, m) = (
                        self.registers.f[i.dst],
                        self.load_floats(address(self, i.src)),
                    );
                    self.registers.f[i.dst] = [
                        float::sub(f[0], m[0], mode(self)),
                        float::sub(f[1], m[1], mode(self)),
                    ];
                }
                Op::FscalR => {
                    // The sign is turned and the exponent stirred.
                    for half in &mut self.registers.f[i.dst] {
                        *half = f64::from_bits(half.to_bits() ^ 0x80F0_0000_0000_0000);
                    }
                }
                Op::FmulR => {
                    let (e, a) = (self.registers.e[i.dst], self.registers.a[i.src]);
                    self.registers.e[i.dst] = [
                        float::mul(e[0], a[0], mode(self)),
                        float::mul(e[1], a[1], mode(self)),
                    ];
                }
                Op::FdivM => {
                    let m = self.load_floats(address(self, i.src));
                    let divisor = [
                        mask_register(m[0], e_mask[0]),
                        mask_register(m[1], e_mask[1]),
                    ];
                    let e = self.registers.e[i.dst];
                    self.registers.e[i.dst] = [
                        float::div(e[0], divisor[0], mode(self)),
                        float::div(e[1], divisor[1], mode(self)),
                    ];
                }
                Op::FsqrtR => {
                    let e = self.registers.e[i.dst];
                    self.registers.e[i.dst] =
                        [float::sqrt(e[0], mode(self)), float::sqrt(e[1], mode(self))];
                }
                Op::Cfround => {
                    self.rounding =
                        Rounding::from_bits(self.registers.r[i.src].rotate_right(i.imm as u32));
                }
                Op::Cbranch => {
                    let value = self.registers.r[i.dst].wrapping_add(i.imm);
                    self.registers.r[i.dst] = value;
                    if value & u64::from(i.mem_mask) == 0 {
                        pc = i.target;
                    }
                }
                Op::Istore => {
                    let at = address(self, i.dst) as usize;
                    let value = self.registers.r[i.src];
                    self.scratchpad[at..at + 8].copy_from_slice(&value.to_le_bytes());
                }
            }
            pc += 1;
        }
    }
}

fn high_unsigned(a: u64, b: u64) -> u64 {
    ((u128::from(a) * u128::from(b)) >> 64) as u64
}

fn high_signed(a: u64, b: u64) -> u64 {
    ((i128::from(a as i64) * i128::from(b as i64)) >> 64) as u64
}

/// The hash of an input worked out from a key's memory, and the
/// numbers of the items it read, in their order.
#[cfg(test)]
pub(crate) fn hash_and_items_read(cache: &Cache, input: &[u8]) -> ([u8; 32], Vec<u64>) {
    let mut machine = Vm::new(cache);
    let mut numbers = Vec::new();
    machine.begin(input);
    for _ in 0..PROGRAM_COUNT {
        let mut running = machine.start_program();
        for _ in 0..PROGRAM_ITERATIONS {
            let number = machine.run_to_the_item(&mut running);
            numbers.push(number);
            let item = cache.dataset_item(number);
            machine.run_on_from_the_item(&mut running, &item);
        }
        machine.end_program();
    }
    (machine.finish(), numbers)
}

/// One run of a program carried out the plain way on what `run` hands in,
/// as the code made of the program carries out each of its runs: for the
/// tests of `made.rs`, which have the code do one run alone. The run
/// begins as a program's first does, with the whole registers at nought,
/// so that the places in the working memory come from `ma` and `mx` alone.
/// The item it reads is the one of `run.items` at `ma`.
#[cfg(test)]
pub(crate) fn one_plain_run(cache: &Cache, run: Run<'_>) {
    assert_eq!(*run.r, [0; 8], "a run begun as a program's first");
    let mut machine = Vm::working_in(Items::WorkedOut(cache), 0, &mut *run.scratchpad);
    machine.registers = Registers {
        r: *run.r,
        f: *run.f,
        e: *run.e,
        a: *run.a,
    };
    machine.rounding = *run.rounding;
    let mut running = Running {
        program: run.program.to_vec(),
        ma: run.ma,
        mx: run.mx,
        read_reg: run.read_reg,
        dataset_offset: 0,
        e_mask: run.e_mask,
        sp_addr0: u64::from(run.mx),
        sp_addr1: u64::from(run.ma),
    };
    let number = machine.run_to_the_item(&mut running);
    machine.run_on_from_the_item(&mut running, &run.items[number as usize]);
    *run.r = machine.registers.r;
    *run.f = machine.registers.f;
    *run.e = machine.registers.e;
    *run.rounding = machine.rounding;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    // A miner reads its items from a table of them all. Over a table that
    // holds what the key's memory gives, a machine gives the hash it gives
    // from the memory. The table here holds only the items the hashes
    // read, which takes a second, where the whole of one takes minutes.
    #[test]
    fn a_machine_over_a_table_gives_the_hash_it_gives_from_the_keys_memory() {
        let cache = Cache::new(b"a key for the table", &Settings::cvn()).expect("a cache");
        let inputs: [&[u8]; 3] = [b"", b"a block", &[7u8; 43]];
        let mut hashes = Vec::new();
        let mut read = Vec::new();
        for input in inputs {
            let (hash, numbers) = hash_and_items_read(&cache, input);
            assert_eq!(hash, cache.hash(input), "the items were noted rightly");
            assert_eq!(numbers.len(), PROGRAM_COUNT * PROGRAM_ITERATIONS);
            hashes.push(hash);
            read.extend(numbers);
        }
        let count = cache.settings().dataset_item_count();
        assert!(read.iter().all(|number| *number < count));
        let table = Dataset::with_only(&cache, &read);
        assert_eq!(table.len() as u64, count);
        for (input, hash) in inputs.iter().zip(&hashes) {
            assert_eq!(table.hash(input), *hash);
        }
        // A table that does not hold what the memory gives does not give
        // the hash: the items are read from it, not worked out.
        let wrong = Dataset::with_only(&cache, &read[1..]);
        assert_ne!(wrong.hash(inputs[0]), hashes[0]);
    }

    // A miner's machine asks the processor for what it has: its own
    // multiplying and adding in one step, and its own rounds of AES. The
    // hash is the same with them and without, over a table and from the
    // key's memory. (On a processor that has neither, both are the plain
    // code and the test says nothing.)
    #[test]
    fn a_hash_is_the_same_whatever_is_asked_of_the_processor() {
        let cache = Cache::new(b"a key for the processor", &Settings::cvn()).expect("a cache");
        let inputs: [&[u8]; 3] = [b"", b"another block", &[201u8; 76]];
        let mut read = Vec::new();
        let mut hashes = Vec::new();
        for input in inputs {
            let (hash, numbers) = hash_and_items_read(&cache, input);
            hashes.push(hash);
            read.extend(numbers);
        }
        let table = Dataset::with_only(&cache, &read);
        for (input, hash) in inputs.iter().zip(&hashes) {
            for help in [Help::none(), Help::found()] {
                assert_eq!(Vm::over(&table).with_help(help).hash(input), *hash);
                assert_eq!(Vm::new(&cache).with_help(help).hash(input), *hash);
            }
        }
        // A machine that checks asks for nothing unless it is told to, and
        // a miner's asks for what there is.
        assert_eq!(Vm::new(&cache).help, Help::none());
        assert_eq!(Vm::over(&table).help, Help::found());
    }
}
