//! A key's eight programs made into the processor's own code.
//!
//! An item of the dataset is eight programs run on eight registers, with a
//! line of the key's memory worked in after each ([`crate::cache`]). The
//! plain way looks at each of a program's few hundred steps and carries it
//! out. Here each program is written out once as the processor's own
//! instructions, and the processor runs that. A block is checked from
//! sixteen thousand such items, and most of the time of a check went on
//! looking at their steps.
//!
//! A step is one of ten things, every one of them whole-number arithmetic
//! that each processor of the x86-64 kind does the same way: nothing here
//! asks whether the processor has this or that, and nothing is rounded.
//! The code is a straight line. It has no jump, and it reads and writes
//! nothing but the eight registers it is handed.
//!
//! Four things keep a fault here from deciding a block:
//!
//! - The code for a key is tried when it is made, every program on several
//!   sets of registers, against the plain way. Code that gives another
//!   answer is not used ([`ItemCode::of`]).
//! - Where there is no code (a processor of another kind, a system that
//!   gives no memory to run, a refusal), items are worked out the plain
//!   way, as before.
//! - Only hashes asked for several together are worked out with it
//!   ([`crate::Cache::hash_each`]): the proofs a node works out ahead for
//!   blocks it is downloading. A hash asked for alone, which is what a
//!   new block is judged by, is worked out the plain way.
//! - A node keeps no answer worked out ahead that falls short of what its
//!   block asks for, so a block is only ever refused for its proof by the
//!   plain way (`Proofs::work_out` in `cvn-node`).
//!
//! The one `unsafe` block is the call into the code, in `ItemCode::call`.

use crate::cache::CACHE_ACCESSES;
use crate::made::{Runnable, RunnableMemory};
use crate::superscalar::{Deed, Program, Step};

/// What goes before a program: the four registers a function of this kind
/// must keep are kept, and the eight are read from where rdi says.
#[rustfmt::skip]
const ENTRY: &[u8] = &[
    0x41, 0x54, // push r12
    0x41, 0x55, // push r13
    0x41, 0x56, // push r14
    0x41, 0x57, // push r15
    0x4c, 0x8b, 0x07, // mov r8, [rdi]
    0x4c, 0x8b, 0x4f, 0x08, // mov r9, [rdi+8]
    0x4c, 0x8b, 0x57, 0x10, // mov r10, [rdi+16]
    0x4c, 0x8b, 0x5f, 0x18, // mov r11, [rdi+24]
    0x4c, 0x8b, 0x67, 0x20, // mov r12, [rdi+32]
    0x4c, 0x8b, 0x6f, 0x28, // mov r13, [rdi+40]
    0x4c, 0x8b, 0x77, 0x30, // mov r14, [rdi+48]
    0x4c, 0x8b, 0x7f, 0x38, // mov r15, [rdi+56]
];

/// What goes after a program: the eight registers are written back, and
/// the four that were kept are put back.
#[rustfmt::skip]
const EXIT: &[u8] = &[
    0x4c, 0x89, 0x07, // mov [rdi], r8
    0x4c, 0x89, 0x4f, 0x08, // mov [rdi+8], r9
    0x4c, 0x89, 0x57, 0x10, // mov [rdi+16], r10
    0x4c, 0x89, 0x5f, 0x18, // mov [rdi+24], r11
    0x4c, 0x89, 0x67, 0x20, // mov [rdi+32], r12
    0x4c, 0x89, 0x6f, 0x28, // mov [rdi+40], r13
    0x4c, 0x89, 0x77, 0x30, // mov [rdi+48], r14
    0x4c, 0x89, 0x7f, 0x38, // mov [rdi+56], r15
    0x41, 0x5f, // pop r15
    0x41, 0x5e, // pop r14
    0x41, 0x5d, // pop r13
    0x41, 0x5c, // pop r12
    0xc3, // ret
];

/// The most bytes of code one step comes to: a number of eight bytes moved
/// into rax (ten bytes) and a multiplication by it (four).
const LONGEST_STEP: usize = 14;

/// Writes one program out as a function that takes the address of eight
/// registers in rdi and leaves there what [`Program::execute`] leaves. The
/// registers are r8 to r15 while it runs; rax and rdx are for the moment's
/// use, and rdi is not touched.
fn write_program(code: &mut Vec<u8>, steps: &[Step]) {
    code.extend_from_slice(ENTRY);
    for step in steps {
        // A register is one of eight, whatever a step says.
        let (dst, src) = (step.dst & 7, step.src & 7);
        // Two registers named in one byte: the first is written to (or
        // read alone), the second read.
        let both = 0xc0 + 8 * dst + src;
        match step.deed {
            Deed::Sub => code.extend_from_slice(&[0x4d, 0x2b, both]), // sub dst, src
            Deed::Xor => code.extend_from_slice(&[0x4d, 0x33, both]), // xor dst, src
            Deed::AddShifted => {
                // lea dst, [dst + src * 1, 2, 4 or 8]
                let scaled = (((step.value & 3) as u8) << 6) | (src << 3) | dst;
                if dst == 5 {
                    // r13 cannot be added to without a constant: nought.
                    code.extend_from_slice(&[0x4f, 0x8d, 0xac, scaled, 0, 0, 0, 0]);
                } else {
                    code.extend_from_slice(&[0x4f, 0x8d, 0x04 + 8 * dst, scaled]);
                }
            }
            Deed::Mul => code.extend_from_slice(&[0x4d, 0x0f, 0xaf, both]), // imul dst, src
            Deed::RotateRight => {
                // ror dst, so many places
                code.extend_from_slice(&[0x49, 0xc1, 0xc8 + dst, (step.value & 63) as u8]);
            }
            Deed::AddConstant => {
                // add dst, a constant of 32 bits with its sign spread
                code.extend_from_slice(&[0x49, 0x81, 0xc0 + dst]);
                code.extend_from_slice(&(step.value as u32).to_le_bytes());
            }
            Deed::XorConstant => {
                // xor dst, a constant of 32 bits with its sign spread
                code.extend_from_slice(&[0x49, 0x81, 0xf0 + dst]);
                code.extend_from_slice(&(step.value as u32).to_le_bytes());
            }
            Deed::MulHigh => {
                code.extend_from_slice(&[0x4c, 0x89, 0xc0 + 8 * dst]); // mov rax, dst
                code.extend_from_slice(&[0x49, 0xf7, 0xe0 + src]); // mul src
                code.extend_from_slice(&[0x49, 0x89, 0xd0 + dst]); // mov dst, rdx
            }
            Deed::MulHighSigned => {
                code.extend_from_slice(&[0x4c, 0x89, 0xc0 + 8 * dst]); // mov rax, dst
                code.extend_from_slice(&[0x49, 0xf7, 0xe8 + src]); // imul src
                code.extend_from_slice(&[0x49, 0x89, 0xd0 + dst]); // mov dst, rdx
            }
            Deed::MulConstant => {
                code.extend_from_slice(&[0x48, 0xb8]); // mov rax, a number
                code.extend_from_slice(&step.value.to_le_bytes());
                code.extend_from_slice(&[0x4c, 0x0f, 0xaf, 0xc0 + 8 * dst]); // imul dst, rax
            }
        }
    }
    code.extend_from_slice(EXIT);
}

/// Writes a key's programs out one after another, and says where each
/// starts.
fn write(programs: &[Program]) -> (Vec<u8>, Vec<usize>) {
    let room: usize = programs
        .iter()
        .map(|program| ENTRY.len() + EXIT.len() + LONGEST_STEP * program.steps().len())
        .sum();
    let mut code = Vec::with_capacity(room);
    let mut starts = Vec::with_capacity(programs.len());
    for program in programs {
        starts.push(code.len());
        write_program(&mut code, program.steps());
    }
    (code, starts)
}

/// Registers to try a program on: made from a number by the mixing of
/// SplitMix64, so that every bit of every register is tried both ways
/// over a few sets.
fn registers_to_try(set: u64) -> [u64; 8] {
    let mut state = set.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    std::array::from_fn(|_| {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    })
}

/// How many sets of registers each program is tried on before its code is
/// used. Two of them are all noughts and all ones.
const SETS_TRIED: u64 = 8;

/// Whether a way of running a key's programs leaves, for every program and
/// every set of registers tried, what the plain way leaves.
fn agrees(programs: &[Program], mut run: impl FnMut(usize, &mut [u64; 8])) -> bool {
    programs.iter().enumerate().all(|(which, program)| {
        (0..SETS_TRIED).all(|set| {
            let from = match set {
                0 => [0u64; 8],
                1 => [u64::MAX; 8],
                _ => registers_to_try(set),
            };
            let mut plain = from;
            program.execute(&mut plain);
            let mut made = from;
            run(which, &mut made);
            made == plain
        })
    })
}

/// A key's programs as the processor's own code, held in memory the
/// processor may run.
pub struct ItemCode {
    memory: Box<dyn Runnable>,
    /// Where each program's code starts, from the start of the memory.
    starts: Vec<usize>,
}

impl ItemCode {
    /// Writes the programs out, has them held for good in memory asked of
    /// `give` ([`Runnable::hold_for_good`]: they are never written again,
    /// so no place is kept where they could be), and tries every one
    /// against the plain way. Nothing is given back,
    /// and the plain way goes on being used, on a processor of another
    /// kind, where no memory is given or the code is refused, and where
    /// the code and the plain way do not leave the same registers.
    pub fn of(programs: &[Program], give: &RunnableMemory) -> Option<ItemCode> {
        if !cfg!(target_arch = "x86_64") {
            return None;
        }
        let (code, starts) = write(programs);
        let mut memory = give(code.len())?;
        if !memory.hold_for_good(&code) {
            return None;
        }
        let made = ItemCode { memory, starts };
        agrees(programs, |which, r| made.call(which, r)).then_some(made)
    }

    /// Runs one of the programs on eight registers.
    ///
    /// # Panics
    ///
    /// If there is no program of that number.
    pub fn run(&self, which: usize, r: &mut [u64; 8]) {
        self.call(which, r);
    }

    #[cfg(target_arch = "x86_64")]
    fn call(&self, which: usize, r: &mut [u64; 8]) {
        let from_the_start = self.starts[which];
        // SAFETY: an `ItemCode` is made in `of` alone, after
        // `hold_for_good` said yes to the code `write` wrote, and the
        // memory is this value's own and is not held again; so by the
        // promise of `Runnable`,
        // `start` is where memory begins that the processor may run and
        // that holds those bytes. `from_the_start` is one of the places
        // `write` said a program starts, and within them. What starts
        // there is a function of the System V kind taking one address,
        // which is how it is called. It has no jump and no call, so it
        // runs from its first byte to its `ret`. It keeps the four
        // registers such a function must keep, and its stack is as it
        // found it. It reads 64 bytes at the address it is handed and
        // writes 64 bytes there, and touches no other memory; the address
        // is that of eight registers borrowed for writing for as long as
        // the call lasts.
        #[allow(unsafe_code)]
        unsafe {
            let made: extern "sysv64" fn(*mut [u64; 8]) =
                std::mem::transmute(self.memory.start().add(from_the_start));
            made(r);
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    fn call(&self, _which: usize, _r: &mut [u64; 8]) {}
}

/// How many programs a key has: what [`ItemCode`] holds code for.
pub const PROGRAMS: usize = CACHE_ACCESSES;

#[cfg(all(test, target_arch = "x86_64", any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use crate::cache::programs_of;
    use crate::made::tried_in;
    use crate::superscalar::Maker;
    use std::sync::Arc;

    fn giving() -> RunnableMemory {
        Arc::new(|bytes| {
            tried_in::Memory::of(bytes).map(|memory| Box::new(memory) as Box<dyn Runnable>)
        })
    }

    const KEYS: [&[u8]; 4] = [
        b"a key for made items",
        b"another key",
        &[0u8; 32],
        b"the third key that items are made under",
    ];

    // The whole of the matter: for the programs of several keys, made each
    // maker's way, the code leaves on every set of registers what the
    // plain program leaves. The programs are many enough to hold every
    // kind of step there is, which is looked at too, and every register
    // in both places.
    #[test]
    fn made_code_leaves_the_registers_the_plain_program_leaves() {
        let mut kinds = std::collections::HashSet::new();
        let mut written_to = [false; 8];
        let mut read = [false; 8];
        for key in KEYS {
            for maker in [Maker::AsGo, Maker::Published] {
                let programs = programs_of(maker, key).expect("programs");
                for step in programs.iter().flat_map(|program| program.steps()) {
                    kinds.insert(format!("{:?}", step.deed));
                    written_to[usize::from(step.dst & 7)] = true;
                    read[usize::from(step.src & 7)] = true;
                }
                let code = ItemCode::of(&programs, &giving()).expect("code for the programs");
                for (which, program) in programs.iter().enumerate() {
                    for set in 0..2_000u64 {
                        let from = registers_to_try(set ^ 0x5eed);
                        let mut plain = from;
                        program.execute(&mut plain);
                        let mut made = from;
                        code.run(which, &mut made);
                        assert_eq!(made, plain, "program {which}, set {set}");
                    }
                }
            }
        }
        assert_eq!(kinds.len(), 10, "every kind of step was tried: {kinds:?}");
        assert_eq!(written_to, [true; 8], "every register was written to");
        assert_eq!(read, [true; 8], "every register was read");
    }

    // A step's code is written from its kind, its two registers and its
    // number. Every kind is tried here with every pair of registers, on
    // its own, so that no pairing rests on a key happening to have it.
    #[test]
    fn every_kind_of_step_is_right_for_every_pair_of_registers() {
        let numbers: [(Deed, &[u64]); 10] = [
            (Deed::Sub, &[0]),
            (Deed::Xor, &[0]),
            (Deed::AddShifted, &[0, 1, 2, 3]),
            (Deed::Mul, &[0]),
            (Deed::RotateRight, &[1, 31, 32, 63]),
            (
                Deed::AddConstant,
                &[1, 0x7fff_ffff, 0xffff_ffff_8000_0000, u64::MAX],
            ),
            (
                Deed::XorConstant,
                &[1, 0x7fff_ffff, 0xffff_ffff_8000_0000, u64::MAX],
            ),
            (Deed::MulHigh, &[0]),
            (Deed::MulHighSigned, &[0]),
            (
                Deed::MulConstant,
                &[1, 0x8000_0000_0000_0001, u64::MAX, 0x0123_4567_89ab_cdef],
            ),
        ];
        let mut memory = tried_in::Memory::of(4096).expect("memory to run code in");
        for (deed, values) in numbers {
            for &value in values {
                for dst in 0..8u8 {
                    for src in 0..8u8 {
                        let step = Step {
                            deed,
                            dst,
                            src,
                            value,
                        };
                        let mut code = Vec::new();
                        write_program(&mut code, &[step]);
                        assert!(memory.hold(&code));
                        for set in 0..12u64 {
                            let from = match set {
                                0 => [0u64; 8],
                                1 => [u64::MAX; 8],
                                2 => [1u64 << 63; 8],
                                _ => registers_to_try(set),
                            };
                            let mut plain = from;
                            let (d, s) = (usize::from(dst), usize::from(src));
                            plain[d] = step.done_on(plain[d], plain[s]);
                            let mut made = from;
                            // SAFETY: as in `ItemCode::call`: the memory
                            // holds what `write_program` wrote for one
                            // step, a function taking eight registers.
                            #[allow(unsafe_code)]
                            unsafe {
                                let run: extern "sysv64" fn(*mut [u64; 8]) =
                                    std::mem::transmute(memory.start());
                                run(&mut made);
                            }
                            assert_eq!(
                                made, plain,
                                "{deed:?} {value:#x} dst {dst} src {src} set {set}"
                            );
                        }
                    }
                }
            }
        }
    }

    // What the code is tried by before it is used says no to a way of
    // running the programs that gets one register of one program wrong on
    // one set, and yes to the plain way itself.
    #[test]
    fn a_way_that_gives_another_answer_is_found_out() {
        let programs = programs_of(Maker::AsGo, KEYS[0]).expect("programs");
        assert!(agrees(&programs, |which, r| programs[which].execute(r)));
        for wrong_program in 0..programs.len() {
            let mut calls = 0u64;
            assert!(!agrees(&programs, |which, r| {
                programs[which].execute(r);
                if which == wrong_program {
                    calls += 1;
                    if calls == SETS_TRIED {
                        r[3] ^= 1;
                    }
                }
            }));
        }
        // A way that does nothing at all is found out too.
        assert!(!agrees(&programs, |_, _| {}));
    }

    // Where the system gives no memory to run, or the memory refuses the
    // code, there is no code, and nothing is run.
    #[test]
    fn there_is_no_code_where_memory_is_not_given_or_refuses() {
        struct Refusing;
        // SAFETY: `hold` never says yes, so nothing is promised of `start`.
        #[allow(unsafe_code)]
        unsafe impl Runnable for Refusing {
            fn hold(&mut self, _code: &[u8]) -> bool {
                false
            }
            fn start(&self) -> *const u8 {
                std::ptr::null()
            }
        }
        let programs = programs_of(Maker::AsGo, KEYS[0]).expect("programs");
        let none: RunnableMemory = Arc::new(|_| None);
        assert!(ItemCode::of(&programs, &none).is_none());
        let refusing: RunnableMemory = Arc::new(|_| Some(Box::new(Refusing) as Box<dyn Runnable>));
        assert!(ItemCode::of(&programs, &refusing).is_none());
    }

    // A key's code is written once and run for as long as it is kept, so
    // it is held for good: memory that could be written at another place
    // than it is run at then keeps no such place (the third round of
    // outside review, part R12, F-03). It is held so once, and never
    // written again.
    #[test]
    fn a_keys_code_is_held_for_good_and_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Counting {
            memory: tried_in::Memory,
            for_good: Arc<AtomicUsize>,
            otherwise: Arc<AtomicUsize>,
        }
        // SAFETY: every call is handed to memory that keeps the promise
        // itself, and `start` is that memory's.
        #[allow(unsafe_code)]
        unsafe impl Runnable for Counting {
            fn hold(&mut self, code: &[u8]) -> bool {
                self.otherwise.fetch_add(1, Ordering::SeqCst);
                self.memory.hold(code)
            }
            fn hold_for_good(&mut self, code: &[u8]) -> bool {
                self.for_good.fetch_add(1, Ordering::SeqCst);
                self.memory.hold(code)
            }
            fn start(&self) -> *const u8 {
                self.memory.start()
            }
        }
        let (for_good, otherwise) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let give: RunnableMemory = {
            let (for_good, otherwise) = (Arc::clone(&for_good), Arc::clone(&otherwise));
            Arc::new(move |bytes| {
                let memory = tried_in::Memory::of(bytes)?;
                Some(Box::new(Counting {
                    memory,
                    for_good: Arc::clone(&for_good),
                    otherwise: Arc::clone(&otherwise),
                }) as Box<dyn Runnable>)
            })
        };
        let programs = programs_of(Maker::AsGo, KEYS[0]).expect("programs");
        let code = ItemCode::of(&programs, &give).expect("code for the programs");
        let mut made = registers_to_try(3);
        let mut plain = made;
        code.run(5, &mut made);
        programs[5].execute(&mut plain);
        assert_eq!(made, plain);
        assert_eq!(for_good.load(Ordering::SeqCst), 1, "held for good");
        assert_eq!(otherwise.load(Ordering::SeqCst), 0, "held otherwise");
    }

    /// Gives memory to run, and counts how often it was asked.
    fn counting() -> (RunnableMemory, Arc<std::sync::atomic::AtomicUsize>) {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let give: RunnableMemory = Arc::new(move |bytes| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tried_in::Memory::of(bytes).map(|memory| Box::new(memory) as Box<dyn Runnable>)
        });
        (give, asked)
    }

    fn asked(count: &std::sync::atomic::AtomicUsize) -> usize {
        count.load(std::sync::atomic::Ordering::SeqCst)
    }

    // A key's memory given memory to run gives the hashes it gives without,
    // one at a time and several together, with the programs made either
    // way. Several together are worked out with the code. One alone is
    // worked out the plain way and asks for no memory to run: that is the
    // hash a new block is judged by.
    #[test]
    fn hashes_worked_out_with_the_code_are_the_hashes_worked_out_without() {
        let settings = crate::Settings::cvn();
        // The second is the key number 25 in `PARITY.md` names: its
        // programs differ between the two makers.
        let keys: [&[u8]; 2] = [KEYS[0], b"CVN search for a key, number 2380390"];
        let inputs: Vec<Vec<u8>> = (0..9u8).map(|i| vec![i; 43 + usize::from(i)]).collect();
        let inputs: Vec<&[u8]> = inputs.iter().map(Vec::as_slice).collect();
        for key in keys {
            let plain = crate::Cache::made_by(Maker::AsGo, key, &settings).expect("a cache");
            for maker in [Maker::AsGo, Maker::Published] {
                let plain = plain.remade_by(maker, key).expect("programs");
                let (give, count) = counting();
                let with = plain
                    .remade_by(maker, key)
                    .expect("programs")
                    .with_runnable_memory(give);
                assert!(with.item_code().is_some());
                let before = asked(&count);
                for input in &inputs[..2] {
                    assert_eq!(with.hash(input), plain.hash(input));
                }
                assert_eq!(asked(&count), before, "a hash alone made code");
                let before = asked(&count);
                assert_eq!(with.hash_each(&inputs), plain.hash_each(&inputs));
                assert_eq!(with.hash_each(&inputs[..3]), plain.hash_each(&inputs[..3]));
                assert!(asked(&count) > before, "hashes together made no code");
                // The programs made the other way keep the memory to run.
                let other = with.remade_by(maker, key).expect("programs");
                assert!(other.item_code().is_some());
            }
        }
    }

    // Where the memory to run is not to be had, or refuses, the hashes
    // are worked out the plain way and are the same.
    #[test]
    fn with_no_memory_to_run_the_hashes_are_worked_out_the_plain_way() {
        let settings = crate::Settings::cvn();
        let plain = crate::Cache::new(KEYS[1], &settings).expect("a cache");
        let none: RunnableMemory = Arc::new(|_| None);
        let with = plain
            .remade_by(Maker::AsGo, KEYS[1])
            .expect("programs")
            .with_runnable_memory(none);
        assert!(with.item_code().is_none());
        assert!(plain.item_code().is_none());
        assert_eq!(with.hash(b"an input"), plain.hash(b"an input"));
        let inputs: [&[u8]; 3] = [b"one", b"two", b"three"];
        assert_eq!(with.hash_each(&inputs), plain.hash_each(&inputs));
    }

    // A verifier given memory to run hands it to every key's memory it
    // makes, at a hash and ahead of one, and gives the hashes of a
    // verifier without. One hash alone makes no code; several do.
    #[test]
    fn a_verifier_given_memory_to_run_gives_the_same_hashes_sooner() {
        let key: &[u8] = b"CVN search for a key, number 2380390";
        let next: &[u8] = b"the key that comes next";
        let plain = crate::Verifier::new(crate::Settings::cvn());
        let (give, count) = counting();
        let with = crate::Verifier::new(crate::Settings::cvn()).with_runnable_memory(give);
        for maker in [Maker::AsGo, Maker::Published] {
            assert_eq!(
                with.hash_as(maker, key, b"a block"),
                plain.hash_as(maker, key, b"a block")
            );
        }
        assert_eq!(asked(&count), 0, "a hash alone made code");
        let inputs: [&[u8]; 2] = [b"a block", b"another"];
        assert_eq!(
            with.hash_each_as(Maker::Published, key, &inputs),
            plain.hash_each_as(Maker::Published, key, &inputs)
        );
        // One by the quick way has the code too, and where no memory is
        // given there is no quick way.
        for maker in [Maker::AsGo, Maker::Published] {
            let before = asked(&count);
            assert_eq!(
                with.hash_quick_as(maker, key, b"a block"),
                plain.hash_as(maker, key, b"a block")
            );
            assert!(asked(&count) > before, "the quick way made no code");
            assert_eq!(plain.hash_quick_as(maker, key, b"a block"), None);
        }
        let after_one_key = asked(&count);
        assert!(after_one_key >= 1, "no code for a key made at a hash");
        assert!(with.make_ready(next));
        assert_eq!(
            with.hash_each_as(Maker::AsGo, next, &inputs),
            plain.hash_each_as(Maker::AsGo, next, &inputs)
        );
        assert!(
            asked(&count) > after_one_key,
            "no code for a key made ahead"
        );
    }

    // A miner's table is filled with the code where the key's memory was
    // given memory to run: each thread makes the code once, and the items
    // are those the plain way works out.
    #[test]
    fn a_stretch_of_the_table_filled_with_the_code_holds_the_plain_items() {
        let settings = crate::Settings::cvn();
        let plain = crate::Cache::new(KEYS[3], &settings).expect("a cache");
        let last = settings.dataset_item_count() - 1;
        for (first, length, threads) in [
            (1000u64, 9001usize, 3usize),
            (last - 99, 100, 8),
            (0, 17, 1),
        ] {
            let (give, count) = counting();
            let with = plain
                .remade_by(Maker::AsGo, KEYS[3])
                .expect("programs")
                .with_runnable_memory(give);
            let mut items = vec![[0u64; 8]; length];
            crate::dataset::fill(&with, first, &mut items, threads);
            for (i, item) in items.iter().enumerate() {
                assert_eq!(
                    *item,
                    plain.dataset_item(first + i as u64),
                    "item {i} from {first}"
                );
            }
            let asked = asked(&count);
            assert!(
                (1..=threads).contains(&asked),
                "{asked} asked for memory to run, of {threads} threads"
            );
        }
        // With no memory to run the table is filled the plain way.
        let none: RunnableMemory = Arc::new(|_| None);
        let without = plain
            .remade_by(Maker::AsGo, KEYS[3])
            .expect("programs")
            .with_runnable_memory(none);
        let mut items = vec![[0u64; 8]; 20];
        crate::dataset::fill(&without, 5, &mut items, 2);
        for (i, item) in items.iter().enumerate() {
            assert_eq!(*item, plain.dataset_item(5 + i as u64));
        }
    }

    // The memory asked for is as long as the code, and the room reckoned
    // for a step is never too little.
    #[test]
    fn the_code_is_no_longer_than_was_reckoned() {
        for key in KEYS {
            let programs = programs_of(Maker::Published, key).expect("programs");
            let (code, starts) = write(&programs);
            assert_eq!(starts.len(), PROGRAMS);
            let room: usize = programs
                .iter()
                .map(|program| ENTRY.len() + EXIT.len() + LONGEST_STEP * program.steps().len())
                .sum();
            assert!(
                code.len() <= room,
                "{} bytes in room for {room}",
                code.len()
            );
            // A key's code is some tens of thousands of bytes at most.
            assert!(code.len() < 64 * 1024, "{} bytes", code.len());
        }
    }
}
