//! SuperscalarHash: the small programs a dataset item is worked out with.
//!
//! Eight programs are made from a key. Each is a few hundred simple
//! instructions on eight 64-bit registers, chosen so that a processor that
//! runs several instructions at once is kept busy for about 170 cycles. To
//! choose them, the generator plays out a model of such a processor: how its
//! decoder takes instructions in groups of 16 bytes, and which of three
//! execution ports each small operation can use and when.
//!
//! Two makers are here. One follows the Go program's generator step by
//! step, with the four things it does that published RandomX does not
//! (numbers 25, 26, 44 and 45 in `PARITY.md`):
//!
//! - A multiplication by a reciprocal draws its divisor again only when the
//!   divisor is 1. Published RandomX draws again for nought and for every
//!   power of two. For such a divisor the two make different programs. A
//!   draw is such a divisor about once in 130 million. A divisor of nought
//!   stops the Go program dead.
//! - The count of instructions that should stop a program at its largest
//!   size is never raised, so that limit never applies. Programs end by the
//!   other limits.
//! - An operation that cannot be given its ports the second time it is
//!   tried is kept, where published RandomX ends the program there.
//! - When 256 instructions in a row have been thrown away, the instruction
//!   in hand is kept for the next group, where published RandomX drops it.
//!
//! The other maker is published RandomX's (`generateSuperscalar` in its
//! `src/superscalar.cpp`) in all four places. Which of the two a network's
//! blocks are checked with at a height is the network's to say
//! (`Network::published_randomx_from` in `cvn-core`). No key is known for
//! which the last three matter: among 8,388,608 programs none reached them.

use crate::blake::Generator;

/// How many cycles of the modelled processor a program should keep busy.
pub const LATENCY: i32 = 170;
/// How many cycles the model keeps track of.
const CYCLE_MAP_SIZE: i32 = LATENCY + 4;
/// How many cycles ahead the generator looks for a free register.
const LOOK_FORWARD_CYCLES: i32 = 4;
/// How many instructions in a row may be thrown away for want of a register.
const MAX_THROWAWAY_COUNT: i32 = 256;
/// The most instructions a program of published RandomX holds.
pub const MAX_PROGRAM_SIZE: usize = 3 * LATENCY as usize + 2;

/// Whose way of making the programs is followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Maker {
    /// The Go program's. Every CVN network uses it until the network names
    /// a height from which it uses the other.
    AsGo,
    /// Published RandomX's.
    Published,
}

impl Maker {
    /// Whether a divisor drawn for a multiplication by a reciprocal is
    /// thrown back and another drawn. The Go program draws again only for
    /// 1, so it can be left with nought, at which it stops dead, or with a
    /// power of two. Published RandomX draws again for nought and for every
    /// power of two, 1 among them (`isZeroOrPowerOf2`).
    pub fn draws_again(self, divisor: u32) -> bool {
        match self {
            Maker::AsGo => divisor == 1,
            Maker::Published => divisor & divisor.wrapping_sub(1) == 0,
        }
    }
}

/// Register 5 stands for the processor register that needs a displacement
/// in an address (x86 r13), which one instruction cannot use.
const REGISTER_NEEDS_DISPLACEMENT: u8 = 5;

/// The kinds of instruction a program is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Opcode {
    /// dst = dst - src
    IsubR = 0,
    /// dst = dst ^ src
    IxorR = 1,
    /// dst = dst + (src << shift)
    IaddRs = 2,
    /// dst = dst * src
    ImulR = 3,
    /// dst = dst rotated right by a constant
    IrorC = 4,
    /// dst = dst + a constant (three lengths of the same instruction)
    IaddC7 = 5,
    /// dst = dst ^ a constant (three lengths of the same instruction)
    IxorC7 = 6,
    IaddC8 = 7,
    IxorC8 = 8,
    IaddC9 = 9,
    IxorC9 = 10,
    /// dst = the high half of dst * src
    ImulhR = 11,
    /// dst = the high half of dst * src, both taken as signed
    IsmulhR = 12,
    /// dst = dst * the reciprocal of a constant
    ImulRcp = 13,
    /// No instruction: what the generator starts from.
    Nop = 0xfe,
    /// Not yet chosen.
    Unset = 99,
}

// Which execution ports a small operation may use.
const NULL: u8 = 0;
const P0: u8 = 1;
const P1: u8 = 2;
const P5: u8 = 4;
const P01: u8 = P0 | P1;
const P05: u8 = P0 | P5;
const P015: u8 = P0 | P1 | P5;

/// One operation as the modelled processor sees it.
#[derive(Debug, Clone, Copy)]
struct MacroOp {
    latency: i32,
    uop1: u8,
    uop2: u8,
    /// It waits for the result of the operation before it.
    dependent: bool,
}

const fn macro_op(latency: i32, uop1: u8, uop2: u8, dependent: bool) -> MacroOp {
    MacroOp {
        latency,
        uop1,
        uop2,
        dependent,
    }
}

const SUB_RR: MacroOp = macro_op(1, P015, NULL, false);
const XOR_RR: MacroOp = macro_op(1, P015, NULL, false);
const IMUL_R: MacroOp = macro_op(4, P1, P5, false);
const MUL_R: MacroOp = macro_op(4, P1, P5, false);
const MOV_RR: MacroOp = macro_op(0, NULL, NULL, false);
const IMUL_R_DEPENDENT: MacroOp = macro_op(3, P1, NULL, true);
const LEA_SIB: MacroOp = macro_op(1, P01, NULL, false);
const IMUL_RR: MacroOp = macro_op(3, P1, NULL, false);
const ROR_RI: MacroOp = macro_op(1, P05, NULL, false);
const ADD_RI: MacroOp = macro_op(1, P015, NULL, false);
const XOR_RI: MacroOp = macro_op(1, P015, NULL, false);
const MOV_RI64: MacroOp = macro_op(1, P015, NULL, false);

/// What the generator knows of a kind of instruction: its operations, and at
/// which of them the source, the destination and the result are settled.
#[derive(Debug, Clone, Copy)]
struct Template {
    opcode: Opcode,
    ops: &'static [MacroOp],
    src_op: i32,
    result_op: i32,
    dst_op: i32,
}

const fn template(
    opcode: Opcode,
    ops: &'static [MacroOp],
    src_op: i32,
    result_op: i32,
    dst_op: i32,
) -> Template {
    Template {
        opcode,
        ops,
        src_op,
        result_op,
        dst_op,
    }
}

const T_NOP: Template = template(Opcode::Nop, &[], 0, 0, 0);
const T_ISUB_R: Template = template(Opcode::IsubR, &[SUB_RR], 0, 0, 0);
const T_IXOR_R: Template = template(Opcode::IxorR, &[XOR_RR], 0, 0, 0);
const T_IADD_RS: Template = template(Opcode::IaddRs, &[LEA_SIB], 0, 0, 0);
const T_IMUL_R: Template = template(Opcode::ImulR, &[IMUL_RR], 0, 0, 0);
const T_IROR_C: Template = template(Opcode::IrorC, &[ROR_RI], -1, 0, 0);
const T_IADD_C7: Template = template(Opcode::IaddC7, &[ADD_RI], -1, 0, 0);
const T_IXOR_C7: Template = template(Opcode::IxorC7, &[XOR_RI], -1, 0, 0);
const T_IADD_C8: Template = template(Opcode::IaddC8, &[ADD_RI], -1, 0, 0);
const T_IXOR_C8: Template = template(Opcode::IxorC8, &[XOR_RI], -1, 0, 0);
const T_IADD_C9: Template = template(Opcode::IaddC9, &[ADD_RI], -1, 0, 0);
const T_IXOR_C9: Template = template(Opcode::IxorC9, &[XOR_RI], -1, 0, 0);
const T_IMULH_R: Template = template(Opcode::ImulhR, &[MOV_RR, MUL_R, MOV_RR], 1, 1, 0);
const T_ISMULH_R: Template = template(Opcode::IsmulhR, &[MOV_RR, IMUL_R, MOV_RR], 1, 1, 0);
const T_IMUL_RCP: Template = template(Opcode::ImulRcp, &[MOV_RI64, IMUL_R_DEPENDENT], -1, 1, 1);

/// How the decoder splits 16 bytes into instructions, by their lengths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decoder {
    D484,
    D7333,
    D3733,
    D493,
    D4444,
    D3310,
}

impl Decoder {
    fn lengths(self) -> &'static [i32] {
        match self {
            Decoder::D484 => &[4, 8, 4],
            Decoder::D7333 => &[7, 3, 3, 3],
            Decoder::D3733 => &[3, 7, 3, 3],
            Decoder::D493 => &[4, 9, 3],
            Decoder::D4444 => &[4, 4, 4, 4],
            Decoder::D3310 => &[3, 3, 10],
        }
    }
}

fn next_decoder(
    last: Opcode,
    cycle: i32,
    multiplications: i32,
    generator: &mut Generator,
) -> Decoder {
    if last == Opcode::ImulhR || last == Opcode::IsmulhR {
        return Decoder::D3310;
    }
    // Keep the multiplication port busy: with fewer multiplications than
    // cycles so far, the next group is four of them.
    if multiplications < cycle + 1 {
        return Decoder::D4444;
    }
    if last == Opcode::ImulRcp {
        return if generator.byte() & 1 == 1 {
            Decoder::D484
        } else {
            Decoder::D493
        };
    }
    match generator.byte() & 3 {
        0 => Decoder::D484,
        1 => Decoder::D7333,
        2 => Decoder::D3733,
        _ => Decoder::D493,
    }
}

/// One instruction of a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instruction {
    pub opcode: Opcode,
    pub dst: u8,
    pub src: u8,
    /// A constant: a shift, a rotation, or a number to add or combine.
    pub imm32: u32,
    /// The reciprocal a multiplication by a reciprocal multiplies by. For
    /// other instructions it holds whatever the last such instruction left.
    pub imm64: u64,
}

/// An instruction while it is being chosen.
#[derive(Debug, Clone, Copy)]
struct Draft {
    opcode: Opcode,
    dst: u8,
    src: u8,
    imm32: u32,
    imm64: u64,
    op_group: i64,
    op_group_par: i64,
    group_par_is_source: bool,
    can_reuse: bool,
    template: Template,
}

/// What the generator keeps of each register.
#[derive(Debug, Clone, Copy, Default)]
struct Register {
    /// The cycle at which its value is ready.
    latency: i32,
    last_op_group: i64,
    last_op_par: i64,
}

/// Why a program could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProgramError {
    /// The Go program stops dead here (it divides by nought).
    #[error("a multiplication by a reciprocal drew nought as its divisor")]
    DivisorOfNought,
}

/// 2^x / divisor for the highest whole x that keeps the result below 2^64.
/// The divisor must not be nought.
pub fn reciprocal(divisor: u32) -> u64 {
    const TWO_TO_63: u64 = 1 << 63;
    let divisor64 = u64::from(divisor);
    let quotient = TWO_TO_63 / divisor64;
    let remainder = TWO_TO_63 % divisor64;
    let shift = 32 - divisor.leading_zeros();
    (quotient << shift).wrapping_add((remainder << shift) / divisor64)
}

impl Draft {
    fn new() -> Self {
        Draft {
            opcode: Opcode::Unset,
            dst: 0xff,
            src: 0xff,
            imm32: 0,
            imm64: 0,
            op_group: 0,
            op_group_par: 0,
            group_par_is_source: false,
            can_reuse: false,
            template: T_NOP,
        }
    }

    fn become_one_of(
        &mut self,
        template: Template,
        generator: &mut Generator,
        maker: Maker,
    ) -> Result<(), ProgramError> {
        self.opcode = template.opcode;
        self.src = 0xff;
        self.dst = 0xff;
        self.can_reuse = false;
        self.group_par_is_source = false;
        self.template = template;
        self.op_group_par = -1;
        match template.opcode {
            Opcode::IsubR => {
                self.imm32 = 0;
                self.op_group = Opcode::IaddRs as i64;
                self.group_par_is_source = true;
            }
            Opcode::IxorR => {
                self.imm32 = 0;
                self.op_group = Opcode::IxorR as i64;
                self.group_par_is_source = true;
            }
            Opcode::IaddRs => {
                let modifier = generator.byte();
                self.imm32 = u32::from((modifier >> 2) % 4);
                self.op_group = Opcode::IaddRs as i64;
                self.group_par_is_source = true;
            }
            Opcode::ImulR => {
                self.imm32 = 0;
                self.op_group = Opcode::ImulR as i64;
                self.group_par_is_source = true;
            }
            Opcode::IrorC => {
                self.imm32 = 0;
                while self.imm32 == 0 {
                    self.imm32 = u32::from(generator.byte() & 63);
                }
                self.op_group = Opcode::IrorC as i64;
            }
            Opcode::IaddC7 | Opcode::IaddC8 | Opcode::IaddC9 => {
                self.imm32 = generator.u32();
                self.op_group = Opcode::IaddC7 as i64;
            }
            Opcode::IxorC7 | Opcode::IxorC8 | Opcode::IxorC9 => {
                self.imm32 = generator.u32();
                self.op_group = Opcode::IxorC7 as i64;
            }
            Opcode::ImulhR => {
                self.can_reuse = true;
                self.imm32 = 0;
                self.op_group = Opcode::ImulhR as i64;
                self.op_group_par = i64::from(generator.u32());
            }
            Opcode::IsmulhR => {
                self.can_reuse = true;
                self.imm32 = 0;
                self.op_group = Opcode::IsmulhR as i64;
                self.op_group_par = i64::from(generator.u32());
            }
            Opcode::ImulRcp => {
                loop {
                    self.imm32 = generator.u32();
                    if !maker.draws_again(self.imm32) {
                        break;
                    }
                }
                if self.imm32 == 0 {
                    return Err(ProgramError::DivisorOfNought);
                }
                self.imm64 = reciprocal(self.imm32);
                self.op_group = Opcode::ImulRcp as i64;
            }
            Opcode::Nop | Opcode::Unset => unreachable!("no slot holds this kind of instruction"),
        }
        Ok(())
    }

    /// Chooses the kind of instruction for a slot of a given length.
    fn choose(
        &mut self,
        generator: &mut Generator,
        length: i32,
        decoder: Decoder,
        last: bool,
        maker: Maker,
    ) -> Result<(), ProgramError> {
        let template = match length {
            3 if last => {
                [T_ISUB_R, T_IXOR_R, T_IMULH_R, T_ISMULH_R][usize::from(generator.byte() & 3)]
            }
            3 => [T_ISUB_R, T_IXOR_R][usize::from(generator.byte() & 1)],
            // In a group of four 4-byte slots, the first three are
            // multiplications.
            4 if decoder == Decoder::D4444 && !last => T_IMUL_R,
            4 => [T_IROR_C, T_IADD_RS][usize::from(generator.byte() & 1)],
            7 => [T_IXOR_C7, T_IADD_C7][usize::from(generator.byte() & 1)],
            8 => [T_IXOR_C8, T_IADD_C8][usize::from(generator.byte() & 1)],
            9 => [T_IXOR_C9, T_IADD_C9][usize::from(generator.byte() & 1)],
            10 => T_IMUL_RCP,
            _ => unreachable!("no decoder has a slot of this length"),
        };
        self.become_one_of(template, generator, maker)
    }

    fn select_source(
        &mut self,
        cycle: i32,
        registers: &[Register; 8],
        generator: &mut Generator,
    ) -> bool {
        let available: Vec<u8> = (0..8u8)
            .filter(|i| registers[usize::from(*i)].latency <= cycle)
            .collect();
        if available.len() == 2
            && self.opcode == Opcode::IaddRs
            && (available[0] == REGISTER_NEEDS_DISPLACEMENT
                || available[1] == REGISTER_NEEDS_DISPLACEMENT)
        {
            self.src = REGISTER_NEEDS_DISPLACEMENT;
            self.op_group_par = i64::from(self.src);
            return true;
        }
        let Some(chosen) = select_register(&available, generator) else {
            return false;
        };
        self.src = chosen;
        if self.group_par_is_source {
            self.op_group_par = i64::from(self.src);
        }
        true
    }

    fn select_destination(
        &mut self,
        cycle: i32,
        allow_chained_multiplication: bool,
        registers: &[Register; 8],
        generator: &mut Generator,
    ) -> bool {
        let multiplication = Opcode::ImulR as i64;
        let available: Vec<u8> = (0..8u8)
            .filter(|i| {
                let register = &registers[usize::from(*i)];
                register.latency <= cycle
                    && (self.can_reuse || *i != self.src)
                    && (allow_chained_multiplication
                        || self.op_group != multiplication
                        || register.last_op_group != multiplication)
                    && (register.last_op_group != self.op_group
                        || register.last_op_par != self.op_group_par)
                    && (self.opcode != Opcode::IaddRs || *i != REGISTER_NEEDS_DISPLACEMENT)
            })
            .collect();
        let Some(chosen) = select_register(&available, generator) else {
            return false;
        };
        self.dst = chosen;
        true
    }
}

fn select_register(available: &[u8], generator: &mut Generator) -> Option<u8> {
    match available.len() {
        0 => None,
        1 => Some(available[0]),
        many => Some(available[(generator.u32() % many as u32) as usize]),
    }
}

/// Which ports are taken in each cycle of the model.
type PortBusy = Vec<[u8; 3]>;

/// Finds the earliest cycle at which a small operation has a free port, and
/// takes the port if asked to. Nothing free: -1.
fn schedule_uop(uop: u8, busy: &mut PortBusy, cycle: i32, commit: bool) -> i32 {
    let mut cycle = cycle;
    while cycle < CYCLE_MAP_SIZE {
        let ports = &mut busy[cycle as usize];
        // Port 5 first, then port 0, then port 1.
        for (port, place) in [(P5, 2), (P0, 0), (P1, 1)] {
            if uop & port != 0 && ports[place] == 0 {
                if commit {
                    ports[place] = uop;
                }
                return cycle;
            }
        }
        cycle += 1;
    }
    -1
}

fn schedule_mop(
    op: &MacroOp,
    busy: &mut PortBusy,
    cycle: i32,
    dependency_cycle: i32,
    commit: bool,
) -> i32 {
    let mut cycle = if op.dependent {
        cycle.max(dependency_cycle)
    } else {
        cycle
    };
    if op.uop1 == NULL {
        // Done by renaming a register: it takes no port.
        return cycle;
    }
    if op.uop2 == NULL {
        return schedule_uop(op.uop1, busy, cycle, commit);
    }
    while cycle < CYCLE_MAP_SIZE {
        let first = schedule_uop(op.uop1, busy, cycle, false);
        let second = schedule_uop(op.uop2, busy, cycle, false);
        if first >= 0 && first == second {
            if commit {
                schedule_uop(op.uop1, busy, cycle, true);
                schedule_uop(op.uop2, busy, cycle, true);
            }
            return first;
        }
        cycle += 1;
    }
    -1
}

/// What an instruction does when it is run: one of the ten things the
/// fourteen kinds of instruction come to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deed {
    Sub,
    Xor,
    AddShifted,
    Mul,
    RotateRight,
    AddConstant,
    XorConstant,
    MulHigh,
    MulHighSigned,
    MulConstant,
}

/// An instruction made ready to run: what it does, on which registers, and
/// the one number it needs (a shift, a rotation, a constant with its sign
/// spread, or a reciprocal). It is 16 bytes, so four fit in a line of the
/// processor's memory. An instruction that does nothing has no step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) deed: Deed,
    pub(crate) dst: u8,
    pub(crate) src: u8,
    pub(crate) value: u64,
}

impl Step {
    fn of(instruction: &Instruction) -> Option<Step> {
        let constant = i64::from(instruction.imm32 as i32) as u64;
        let (deed, value) = match instruction.opcode {
            Opcode::IsubR => (Deed::Sub, 0),
            Opcode::IxorR => (Deed::Xor, 0),
            // A shift is by nought to three, a rotation by one to 63.
            Opcode::IaddRs => (Deed::AddShifted, u64::from(instruction.imm32)),
            Opcode::ImulR => (Deed::Mul, 0),
            Opcode::IrorC => (Deed::RotateRight, u64::from(instruction.imm32)),
            Opcode::IaddC7 | Opcode::IaddC8 | Opcode::IaddC9 => (Deed::AddConstant, constant),
            Opcode::IxorC7 | Opcode::IxorC8 | Opcode::IxorC9 => (Deed::XorConstant, constant),
            Opcode::ImulhR => (Deed::MulHigh, 0),
            Opcode::IsmulhR => (Deed::MulHighSigned, 0),
            Opcode::ImulRcp => (Deed::MulConstant, instruction.imm64),
            Opcode::Nop | Opcode::Unset => return None,
        };
        Some(Step {
            deed,
            dst: instruction.dst & 7,
            src: instruction.src & 7,
            value,
        })
    }

    /// What the step leaves in its register, given what the register and
    /// the other one hold.
    #[inline(always)]
    pub(crate) fn done_on(&self, dst: u64, src: u64) -> u64 {
        match self.deed {
            Deed::Sub => dst.wrapping_sub(src),
            Deed::Xor => dst ^ src,
            Deed::AddShifted => dst.wrapping_add(src.wrapping_shl(self.value as u32)),
            Deed::Mul => dst.wrapping_mul(src),
            Deed::RotateRight => dst.rotate_right(self.value as u32),
            Deed::AddConstant => dst.wrapping_add(self.value),
            Deed::XorConstant => dst ^ self.value,
            Deed::MulHigh => ((u128::from(dst) * u128::from(src)) >> 64) as u64,
            Deed::MulHighSigned => ((i128::from(dst as i64) * i128::from(src as i64)) >> 64) as u64,
            Deed::MulConstant => dst.wrapping_mul(self.value),
        }
    }

    /// Does the step on eight registers.
    #[inline(always)]
    fn do_on(&self, r: &mut [u64; 8]) {
        let (dst, src) = (usize::from(self.dst & 7), usize::from(self.src & 7));
        r[dst] = self.done_on(r[dst], r[src]);
    }
}

/// How many kinds of step there are.
const DEEDS: usize = 10;

/// Every kind, in the order of their numbers.
const ALL_DEEDS: [Deed; DEEDS] = [
    Deed::Sub,
    Deed::Xor,
    Deed::AddShifted,
    Deed::Mul,
    Deed::RotateRight,
    Deed::AddConstant,
    Deed::XorConstant,
    Deed::MulHigh,
    Deed::MulHighSigned,
    Deed::MulConstant,
];

/// Does two steps, one after the other, on each of `N` sets of registers.
type DoTwo<const N: usize> = fn(&Step, &Step, &mut [[u64; 8]; N]);

/// For each kind of step and each kind after it, what does the two.
struct TwoSteps<const N: usize>;

impl<const N: usize> TwoSteps<N> {
    const ALL: [[DoTwo<N>; DEEDS]; DEEDS] = {
        macro_rules! after {
            ($first:literal) => {
                [
                    do_two::<$first, 0, N>,
                    do_two::<$first, 1, N>,
                    do_two::<$first, 2, N>,
                    do_two::<$first, 3, N>,
                    do_two::<$first, 4, N>,
                    do_two::<$first, 5, N>,
                    do_two::<$first, 6, N>,
                    do_two::<$first, 7, N>,
                    do_two::<$first, 8, N>,
                    do_two::<$first, 9, N>,
                ]
            };
        }
        [
            after!(0),
            after!(1),
            after!(2),
            after!(3),
            after!(4),
            after!(5),
            after!(6),
            after!(7),
            after!(8),
            after!(9),
        ]
    };
}

/// Two steps whose kinds are known when the program is built, by their
/// numbers: nothing is left to look at while they are done.
fn do_two<const FIRST: usize, const SECOND: usize, const N: usize>(
    first: &Step,
    second: &Step,
    sets: &mut [[u64; 8]; N],
) {
    let first = Step {
        deed: const { ALL_DEEDS[FIRST] },
        ..*first
    };
    let second = Step {
        deed: const { ALL_DEEDS[SECOND] },
        ..*second
    };
    for r in sets.iter_mut() {
        first.do_on(r);
        second.do_on(r);
    }
}

/// One SuperscalarHash program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The register whose value says where in the cache to look next.
    pub address_register: u8,
    /// The instructions as they were made, for whoever reads a program.
    /// It is run from the steps made of them when it was made, so changing
    /// these afterwards changes nothing it does.
    pub instructions: Vec<Instruction>,
    steps: Vec<Step>,
}

impl Program {
    /// Makes the next program from a generator, as the Go program makes
    /// it.
    pub fn generate(generator: &mut Generator) -> Result<Program, ProgramError> {
        Program::generate_as(Maker::AsGo, generator)
    }

    /// Makes the next program from a generator, the way of one maker or
    /// the other.
    pub fn generate_as(maker: Maker, generator: &mut Generator) -> Result<Program, ProgramError> {
        // Published RandomX ends a program that has reached its largest
        // size. The Go program's count of instructions is never raised
        // (number 26 in `PARITY.md`).
        let full = |held: usize| maker == Maker::Published && held >= MAX_PROGRAM_SIZE;
        let mut cycle = 0i32;
        let mut dependency_cycle = 0i32;
        let mut multiplications = 0i32;
        let mut ports_saturated = false;
        let mut op_index = 0usize;
        let mut thrown_away = 0i32;
        let mut instructions: Vec<Instruction> = Vec::with_capacity(512);
        let mut registers = [Register::default(); 8];
        let mut draft = Draft::new();
        let mut busy: PortBusy = vec![[0u8; 3]; CYCLE_MAP_SIZE as usize];

        let mut decode_cycle = 0;
        while decode_cycle < LATENCY && !ports_saturated && !full(instructions.len()) {
            let decoder = next_decoder(
                draft.template.opcode,
                decode_cycle,
                multiplications,
                generator,
            );
            let lengths = decoder.lengths();
            let mut slot = 0usize;
            while slot < lengths.len() {
                let top_cycle = cycle;
                if op_index >= draft.template.ops.len() {
                    if ports_saturated || full(instructions.len()) {
                        break;
                    }
                    draft.choose(
                        generator,
                        lengths[slot],
                        decoder,
                        lengths.len() == slot + 1,
                        maker,
                    )?;
                    op_index = 0;
                }
                let op = draft.template.ops[op_index];
                // The earliest cycle at which this operation could run.
                let mut schedule_cycle =
                    schedule_mop(&op, &mut busy, cycle, dependency_cycle, false);
                if schedule_cycle < 0 {
                    ports_saturated = true;
                    break;
                }
                if op_index as i32 == draft.template.src_op {
                    let mut forward = 0;
                    while forward < LOOK_FORWARD_CYCLES
                        && !draft.select_source(schedule_cycle, &registers, generator)
                    {
                        schedule_cycle += 1;
                        cycle += 1;
                        forward += 1;
                    }
                    if forward == LOOK_FORWARD_CYCLES {
                        if thrown_away < MAX_THROWAWAY_COUNT {
                            thrown_away += 1;
                            op_index = draft.template.ops.len();
                            continue;
                        }
                        // Published RandomX drops the instruction in
                        // hand. The Go program keeps it for the next
                        // group (number 45 in `PARITY.md`).
                        if maker == Maker::Published {
                            draft = Draft::new();
                        }
                        break;
                    }
                }
                if op_index as i32 == draft.template.dst_op {
                    let mut forward = 0;
                    while forward < LOOK_FORWARD_CYCLES
                        && !draft.select_destination(
                            schedule_cycle,
                            thrown_away > 0,
                            &registers,
                            generator,
                        )
                    {
                        schedule_cycle += 1;
                        cycle += 1;
                        forward += 1;
                    }
                    if forward == LOOK_FORWARD_CYCLES {
                        if thrown_away < MAX_THROWAWAY_COUNT {
                            thrown_away += 1;
                            op_index = draft.template.ops.len();
                            continue;
                        }
                        if maker == Maker::Published {
                            draft = Draft::new();
                        }
                        break;
                    }
                }
                thrown_away = 0;
                // Now that its operands are known, take the ports.
                schedule_cycle = schedule_mop(&op, &mut busy, schedule_cycle, schedule_cycle, true);
                // Published RandomX ends the program if the ports cannot
                // be had after all. The Go program keeps the operation
                // (number 44 in `PARITY.md`).
                if maker == Maker::Published && schedule_cycle < 0 {
                    ports_saturated = true;
                    break;
                }
                dependency_cycle = schedule_cycle + op.latency;
                if op_index as i32 == draft.template.result_op {
                    let register = &mut registers[usize::from(draft.dst)];
                    register.latency = dependency_cycle;
                    register.last_op_group = draft.op_group;
                    register.last_op_par = draft.op_group_par;
                }
                slot += 1;
                op_index += 1;
                if schedule_cycle >= LATENCY {
                    ports_saturated = true;
                }
                cycle = top_cycle;
                // Every operation of the instruction is placed: it joins
                // the program.
                if op_index >= draft.template.ops.len() {
                    if draft.src == 0xff {
                        draft.src = draft.dst;
                    }
                    instructions.push(Instruction {
                        opcode: draft.opcode,
                        dst: draft.dst,
                        src: draft.src,
                        imm32: draft.imm32,
                        imm64: draft.imm64,
                    });
                    if matches!(
                        draft.opcode,
                        Opcode::ImulR | Opcode::ImulhR | Opcode::IsmulhR | Opcode::ImulRcp
                    ) {
                        multiplications += 1;
                    }
                }
            }
            cycle += 1;
            decode_cycle += 1;
        }

        // The register a chip built for this would be slowest to have ready
        // is the one that says where to look in the cache.
        let mut asic_latency = [0i32; 8];
        for instruction in &instructions {
            let (dst, src) = (usize::from(instruction.dst), usize::from(instruction.src));
            let last_dst = asic_latency[dst] + 1;
            let last_src = if dst != src { asic_latency[src] + 1 } else { 0 };
            asic_latency[dst] = last_dst.max(last_src);
        }
        let mut address_register = 0u8;
        let mut longest = 0;
        for (register, latency) in asic_latency.iter().enumerate() {
            if *latency > longest {
                longest = *latency;
                address_register = register as u8;
            }
        }
        let steps = instructions.iter().filter_map(Step::of).collect();
        Ok(Program {
            address_register,
            instructions,
            steps,
        })
    }

    /// The steps the program is run from, in their order.
    pub(crate) fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// Runs the program on eight registers.
    pub fn execute(&self, r: &mut [u64; 8]) {
        for step in &self.steps {
            step.do_on(r);
        }
    }

    /// Runs the program on several sets of eight registers, each as
    /// [`Program::execute`] would run it alone.
    ///
    /// Looking at what kind a step is costs more than the step: there is no
    /// telling which kind comes next, and a processor that guessed wrong
    /// begins again. So two steps are looked at together, in one look
    /// ([`TwoSteps`]), and done on every set before the next two are
    /// looked at: one set's sums do not wait for another's.
    pub fn execute_each(&self, sets: &mut [[u64; 8]]) {
        // How many sets there are is known where the steps are done.
        let mut rest = sets;
        while !rest.is_empty() {
            rest = match rest.len() {
                8.. => self.execute_the_first::<8>(rest),
                4.. => self.execute_the_first::<4>(rest),
                2.. => self.execute_the_first::<2>(rest),
                _ => self.execute_the_first::<1>(rest),
            };
        }
    }

    /// Runs the program on the first `N` sets, and gives those that are
    /// left.
    fn execute_the_first<'a, const N: usize>(
        &self,
        sets: &'a mut [[u64; 8]],
    ) -> &'a mut [[u64; 8]] {
        let (first, left) = sets.split_first_chunk_mut::<N>().expect("as many sets");
        let (two_at_a_time, last) = self.steps.as_chunks::<2>();
        for [one, next] in two_at_a_time {
            TwoSteps::<N>::ALL[one.deed as usize][next.deed as usize](one, next, first);
        }
        for step in last {
            for r in first.iter_mut() {
                step.do_on(r);
            }
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs programs of two steps, one for each kind after each kind, on
    /// `N` sets, and holds them to the steps done one at a time.
    fn every_two_steps_on<const N: usize>() {
        for (first, one) in ALL_DEEDS.into_iter().enumerate() {
            assert_eq!(one as usize, first, "the kinds are in their order");
            for (second, two) in ALL_DEEDS.into_iter().enumerate() {
                // The second step reads what the first wrote, and a step
                // may have one register for both.
                for (dst, src) in [(5, 2), (2, 5), (2, 2)] {
                    let steps = [
                        Step {
                            deed: one,
                            dst: 2,
                            src: 7,
                            value: 3,
                        },
                        Step {
                            deed: two,
                            dst,
                            src,
                            value: 0x2d,
                        },
                    ];
                    let mut sets = [[0u64; 8]; N];
                    let mut number = 0x9e37_79b9_7f4a_7c15_u64;
                    for register in sets.iter_mut().flatten() {
                        number = number.wrapping_mul(0xd134_2543_de82_ef95).wrapping_add(1);
                        *register = number;
                    }
                    let mut singly = sets;
                    for r in singly.iter_mut() {
                        for step in &steps {
                            let (dst, src) = (usize::from(step.dst), usize::from(step.src));
                            r[dst] = step.done_on(r[dst], r[src]);
                        }
                    }
                    TwoSteps::<N>::ALL[first][second](&steps[0], &steps[1], &mut sets);
                    assert_eq!(sets, singly, "{one:?} and then {two:?}");
                }
            }
        }
    }

    #[test]
    fn each_kind_of_step_after_each_kind_does_what_the_two_do_one_at_a_time() {
        every_two_steps_on::<1>();
        every_two_steps_on::<2>();
        every_two_steps_on::<4>();
        every_two_steps_on::<8>();
    }
}
