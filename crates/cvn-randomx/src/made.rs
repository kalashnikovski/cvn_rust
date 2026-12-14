//! Programs made into the processor's own code.
//!
//! The plain machine ([`crate::vm`]) looks at each of a program's 256
//! instructions and carries it out, 2,048 times over. Here the program is
//! written out once as the instructions of the processor itself, with the
//! machine's registers in the processor's own, and the processor runs that
//! 2,048 times. Rounding is the processor's too: where the plain machine
//! works out which way each result is to go, the processor is told the
//! direction and does it. A hash takes a small part of the time, and is the
//! same hash.
//!
//! This is the Go program's `generateCode` with its `vm_run_full`
//! (`vm_bytecode_jit_amd64.go` and `.s`), for a machine over a table only,
//! and it follows them instruction for instruction. Three things are not as
//! there, and none changes a hash:
//!
//! - What Go's entry code does in assembly, loading the registers and
//!   putting them back, is written out before and after the program, so the
//!   whole is one function the Rust code calls, and there is no assembly.
//! - The processor's rounding setting is the caller's again when the code
//!   returns. Go leaves it as the program left it and puts it right after
//!   the hash.
//! - Stores of two floats do not ask that the place be on a boundary of 16
//!   bytes, since the memory a hash works in is not promised to be.
//!
//! Only a miner's machine does this. The checking engine carries every
//! instruction out with plain arithmetic, and a node checks so every hash
//! its own miner finds before a block is made of it.
//!
//! The code runs with no checks of its own, so everything it may touch is
//! settled when it is written: an address in the working memory is cut to
//! the memory's size by a constant written here, an item of the table is
//! read within a stretch whose length was looked at first, and a jump goes
//! only to the start of an instruction written before it. The one `unsafe`
//! block is the call into the code, in `Made::call`.

use std::sync::Arc;

use crate::float::Rounding;
use crate::vm::{Instruction, Op, PROGRAM_ITERATIONS, PROGRAM_SIZE, SCRATCHPAD_SIZE};

/// How many bytes of memory a program's code is asked room for. The longest
/// instruction is 32 bytes of code, and what goes before and after the 256
/// of them is under a thousand.
pub const CODE_BYTES: usize = 16 * 1024;

/// How many items of a table the code may read, from the first it is given:
/// the 2 GiB the dataset has without its extra part.
const ITEMS_IN_REACH: usize = (crate::DATASET_BASE_SIZE / crate::DATASET_ITEM_SIZE) as usize;

/// Keeps an address inside the working memory, on a boundary of 8 bytes.
const WITHIN: u32 = (SCRATCHPAD_SIZE as u32 / 8 - 1) * 8;

/// Memory the processor may run what is written in.
///
/// # Safety
///
/// After `hold` or `hold_for_good` has said yes, and until either is called
/// again or the memory is let go, `start` must be where memory begins that
/// the processor may run and that holds exactly the bytes it was given,
/// changed by nobody. The engine calls into it on that promise alone.
// The crate refuses `unsafe`; this is no unsafe code but the word that
// makes whoever gives such memory say they have read the promise.
#[allow(unsafe_code)]
pub unsafe trait Runnable {
    /// Writes `code` at the start of the memory and has the system let the
    /// processor run it. It says no if there is no room or the system
    /// refuses, and then nothing may be run.
    fn hold(&mut self, code: &[u8]) -> bool;

    /// Holds `code` as `hold` does, for code that is run for as long as the
    /// memory is kept and is never written again: a key's programs
    /// ([`crate::made_items`]). Memory that keeps a place where it can be
    /// written besides the place where it is run should then keep none, so
    /// that nothing can write the code once it is held. Memory that is
    /// changed over between the two keeps none already, and holds it as
    /// `hold` does.
    fn hold_for_good(&mut self, code: &[u8]) -> bool {
        self.hold(code)
    }

    /// Where the code that is held starts.
    fn start(&self) -> *const u8;
}

/// Gives memory of so many bytes that the processor may run, or nothing
/// where the system has none to give.
pub type RunnableMemory = Arc<dyn Fn(usize) -> Option<Box<dyn Runnable>> + Send + Sync>;

/// What the code is handed and hands back. The code reads and writes it by
/// the distances written out below, which are checked against it there.
#[repr(C, align(64))]
struct State {
    r: [u64; 8],
    f: [[f64; 2]; 4],
    e: [[f64; 2]; 4],
    a: [[f64; 2]; 4],
    e_mask: [u64; 2],
    scratchpad: *mut u8,
    items: *const [u64; 8],
    runs: u64,
    /// `ma` in the upper half and `mx` in the lower.
    ma_mx: u64,
    /// The processor's setting for floats while the program runs, and at
    /// the end what the program left it.
    setting: u32,
    /// The caller's setting, kept while the program runs.
    callers_setting: u32,
}

const _: () = {
    use std::mem::offset_of;
    assert!(offset_of!(State, r) == 0);
    assert!(offset_of!(State, f) == 64);
    assert!(offset_of!(State, e) == 128);
    assert!(offset_of!(State, a) == 192);
    assert!(offset_of!(State, e_mask) == 256);
    assert!(offset_of!(State, scratchpad) == 272);
    assert!(offset_of!(State, items) == 280);
    assert!(offset_of!(State, runs) == 288);
    assert!(offset_of!(State, ma_mx) == 296);
    assert!(offset_of!(State, setting) == 304);
    assert!(offset_of!(State, callers_setting) == 308);
};

/// The processor's setting for floats with every exception kept quiet, the
/// smallest numbers taken for nought (a program never makes one), and
/// rounding to the nearest. The two bits of the rounding mode go in at bit
/// 13 (Go: `AND_OR_MOV_LDMXCSR`).
const SETTING: u32 = 0x9fc0;

// The registers (Go: `jit_amd64.go`):
//
//   rax, rcx, rdx   for the moment's use
//   rbx             how many runs are left
//   rbp             `ma` and `mx`, a half each
//   rsi             the working memory
//   rdi             the table, from the first item in reach
//   r8 to r15       r0 to r7
//   xmm0 to xmm3    f0 to f3
//   xmm4 to xmm7    e0 to e3
//   xmm8 to xmm11   a0 to a3
//   xmm12           for the moment's use
//   xmm13           keeps the mantissa and four bits of exponent of an E value
//   xmm14           the bits forced into every E value of the program
//   xmm15           what FSCAL_R stirs with
//
// The code is a function of the System V kind whatever the system, taking
// the state's address in rdi: every xmm register is then the callee's to
// use, and Rust saves around the call what it needs.

/// What goes before a program: the caller's registers are kept, the state
/// is loaded into the processor's, and the processor's setting for floats
/// is the program's (Go: the first half of `vm_run_full`).
#[rustfmt::skip]
const ENTRY: &[u8] = &[
    0x53, // push rbx
    0x55, // push rbp
    0x41, 0x54, // push r12
    0x41, 0x55, // push r13
    0x41, 0x56, // push r14
    0x41, 0x57, // push r15
    0x57, // push rdi
    0x48, 0x89, 0xf8, // mov rax, rdi
    0x0f, 0xae, 0x98, 0x34, 0x01, 0x00, 0x00, // stmxcsr [rax+308]
    0x0f, 0xae, 0x90, 0x30, 0x01, 0x00, 0x00, // ldmxcsr [rax+304]
    0x4c, 0x8b, 0x00, // mov r8, [rax]
    0x4c, 0x8b, 0x48, 0x08, // mov r9, [rax+8]
    0x4c, 0x8b, 0x50, 0x10, // mov r10, [rax+16]
    0x4c, 0x8b, 0x58, 0x18, // mov r11, [rax+24]
    0x4c, 0x8b, 0x60, 0x20, // mov r12, [rax+32]
    0x4c, 0x8b, 0x68, 0x28, // mov r13, [rax+40]
    0x4c, 0x8b, 0x70, 0x30, // mov r14, [rax+48]
    0x4c, 0x8b, 0x78, 0x38, // mov r15, [rax+56]
    0x66, 0x0f, 0x10, 0x40, 0x40, // movupd xmm0, [rax+64]
    0x66, 0x0f, 0x10, 0x48, 0x50, // movupd xmm1, [rax+80]
    0x66, 0x0f, 0x10, 0x50, 0x60, // movupd xmm2, [rax+96]
    0x66, 0x0f, 0x10, 0x58, 0x70, // movupd xmm3, [rax+112]
    0x66, 0x0f, 0x10, 0xa0, 0x80, 0x00, 0x00, 0x00, // movupd xmm4, [rax+128]
    0x66, 0x0f, 0x10, 0xa8, 0x90, 0x00, 0x00, 0x00, // movupd xmm5, [rax+144]
    0x66, 0x0f, 0x10, 0xb0, 0xa0, 0x00, 0x00, 0x00, // movupd xmm6, [rax+160]
    0x66, 0x0f, 0x10, 0xb8, 0xb0, 0x00, 0x00, 0x00, // movupd xmm7, [rax+176]
    0x66, 0x44, 0x0f, 0x10, 0x80, 0xc0, 0x00, 0x00, 0x00, // movupd xmm8, [rax+192]
    0x66, 0x44, 0x0f, 0x10, 0x88, 0xd0, 0x00, 0x00, 0x00, // movupd xmm9, [rax+208]
    0x66, 0x44, 0x0f, 0x10, 0x90, 0xe0, 0x00, 0x00, 0x00, // movupd xmm10, [rax+224]
    0x66, 0x44, 0x0f, 0x10, 0x98, 0xf0, 0x00, 0x00, 0x00, // movupd xmm11, [rax+240]
    0x48, 0xb9, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, // mov rcx, 0x00ffffffffffffff
    0x66, 0x4c, 0x0f, 0x6e, 0xe9, // movq xmm13, rcx
    0x66, 0x45, 0x0f, 0x6c, 0xed, // punpcklqdq xmm13, xmm13
    0x66, 0x44, 0x0f, 0x10, 0xb0, 0x00, 0x01, 0x00, 0x00, // movupd xmm14, [rax+256]
    0x48, 0xb9, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf0, 0x80, // mov rcx, 0x80f0000000000000
    0x66, 0x4c, 0x0f, 0x6e, 0xf9, // movq xmm15, rcx
    0x66, 0x45, 0x0f, 0x6c, 0xff, // punpcklqdq xmm15, xmm15
    0x48, 0x8b, 0xb0, 0x10, 0x01, 0x00, 0x00, // mov rsi, [rax+272]
    0x48, 0x8b, 0xb8, 0x18, 0x01, 0x00, 0x00, // mov rdi, [rax+280]
    0x48, 0x8b, 0x98, 0x20, 0x01, 0x00, 0x00, // mov rbx, [rax+288]
    0x48, 0x8b, 0xa8, 0x28, 0x01, 0x00, 0x00, // mov rbp, [rax+296]
    0x48, 0x89, 0xe8, // mov rax, rbp
    0x48, 0xc1, 0xcd, 0x20, // ror rbp, 32
];

/// What goes after a program: the registers go back into the state, with
/// what the program left the processor's setting for floats, and the
/// caller's setting and registers are put back (Go: the second half of
/// `vm_run_full`).
#[rustfmt::skip]
const EXIT: &[u8] = &[
    0x58, // pop rax
    0x4c, 0x89, 0x00, // mov [rax], r8
    0x4c, 0x89, 0x48, 0x08, // mov [rax+8], r9
    0x4c, 0x89, 0x50, 0x10, // mov [rax+16], r10
    0x4c, 0x89, 0x58, 0x18, // mov [rax+24], r11
    0x4c, 0x89, 0x60, 0x20, // mov [rax+32], r12
    0x4c, 0x89, 0x68, 0x28, // mov [rax+40], r13
    0x4c, 0x89, 0x70, 0x30, // mov [rax+48], r14
    0x4c, 0x89, 0x78, 0x38, // mov [rax+56], r15
    0x66, 0x0f, 0x11, 0x40, 0x40, // movupd [rax+64], xmm0
    0x66, 0x0f, 0x11, 0x48, 0x50, // movupd [rax+80], xmm1
    0x66, 0x0f, 0x11, 0x50, 0x60, // movupd [rax+96], xmm2
    0x66, 0x0f, 0x11, 0x58, 0x70, // movupd [rax+112], xmm3
    0x66, 0x0f, 0x11, 0xa0, 0x80, 0x00, 0x00, 0x00, // movupd [rax+128], xmm4
    0x66, 0x0f, 0x11, 0xa8, 0x90, 0x00, 0x00, 0x00, // movupd [rax+144], xmm5
    0x66, 0x0f, 0x11, 0xb0, 0xa0, 0x00, 0x00, 0x00, // movupd [rax+160], xmm6
    0x66, 0x0f, 0x11, 0xb8, 0xb0, 0x00, 0x00, 0x00, // movupd [rax+176], xmm7
    0x0f, 0xae, 0x98, 0x30, 0x01, 0x00, 0x00, // stmxcsr [rax+304]
    0x0f, 0xae, 0x90, 0x34, 0x01, 0x00, 0x00, // ldmxcsr [rax+308]
    0x41, 0x5f, // pop r15
    0x41, 0x5e, // pop r14
    0x41, 0x5d, // pop r13
    0x41, 0x5c, // pop r12
    0x5d, // pop rbp
    0x5b, // pop rbx
    0xc3, // ret
];

/// Where in the working memory a run reads and writes: two addresses on
/// boundaries of 64 bytes, from the halves of rax (Go:
/// `programCalculateSpAddrs`).
#[rustfmt::skip]
const ADDRESSES: &[u8] = &[
    0x48, 0x89, 0xc2, // mov rdx, rax
    0x25, 0xc0, 0xff, 0x1f, 0x00, // and eax, 2097088
    0x48, 0xc1, 0xca, 0x20, // ror rdx, 32
    0x81, 0xe2, 0xc0, 0xff, 0x1f, 0x00, // and edx, 2097088
];

/// A run's beginning: the whole registers are stirred with the working
/// memory at the first address, the floats are read from the second, and
/// the E values have their bits forced. Both places are kept on the stack
/// for the run's end (Go: `programLoopLoad`).
#[rustfmt::skip]
const LOAD: &[u8] = &[
    0x48, 0x8d, 0x0c, 0x06, // lea rcx, [rsi+rax]
    0x51, // push rcx
    0x4c, 0x33, 0x01, // xor r8, [rcx]
    0x4c, 0x33, 0x49, 0x08, // xor r9, [rcx+8]
    0x4c, 0x33, 0x51, 0x10, // xor r10, [rcx+16]
    0x4c, 0x33, 0x59, 0x18, // xor r11, [rcx+24]
    0x4c, 0x33, 0x61, 0x20, // xor r12, [rcx+32]
    0x4c, 0x33, 0x69, 0x28, // xor r13, [rcx+40]
    0x4c, 0x33, 0x71, 0x30, // xor r14, [rcx+48]
    0x4c, 0x33, 0x79, 0x38, // xor r15, [rcx+56]
    0x48, 0x8d, 0x0c, 0x16, // lea rcx, [rsi+rdx]
    0x51, // push rcx
    0xf3, 0x0f, 0xe6, 0x01, // cvtdq2pd xmm0, [rcx]
    0xf3, 0x0f, 0xe6, 0x49, 0x08, // cvtdq2pd xmm1, [rcx+8]
    0xf3, 0x0f, 0xe6, 0x51, 0x10, // cvtdq2pd xmm2, [rcx+16]
    0xf3, 0x0f, 0xe6, 0x59, 0x18, // cvtdq2pd xmm3, [rcx+24]
    0xf3, 0x0f, 0xe6, 0x61, 0x20, // cvtdq2pd xmm4, [rcx+32]
    0xf3, 0x0f, 0xe6, 0x69, 0x28, // cvtdq2pd xmm5, [rcx+40]
    0xf3, 0x0f, 0xe6, 0x71, 0x30, // cvtdq2pd xmm6, [rcx+48]
    0xf3, 0x0f, 0xe6, 0x79, 0x38, // cvtdq2pd xmm7, [rcx+56]
    0x41, 0x0f, 0x54, 0xe5, // andps xmm4, xmm13
    0x41, 0x0f, 0x54, 0xed, // andps xmm5, xmm13
    0x41, 0x0f, 0x54, 0xf5, // andps xmm6, xmm13
    0x41, 0x0f, 0x54, 0xfd, // andps xmm7, xmm13
    0x41, 0x0f, 0x56, 0xe6, // orps xmm4, xmm14
    0x41, 0x0f, 0x56, 0xee, // orps xmm5, xmm14
    0x41, 0x0f, 0x56, 0xf6, // orps xmm6, xmm14
    0x41, 0x0f, 0x56, 0xfe, // orps xmm7, xmm14
];

/// The item of the table a run reads, at `ma`, is worked into the whole
/// registers; `ma` and `mx` change places, `mx` first stirred with what is
/// in eax; and the processor is told where the next run will read (Go:
/// `programReadDataset`).
#[rustfmt::skip]
const READ_ITEM: &[u8] = &[
    0x89, 0xe9, // mov ecx, ebp
    0x81, 0xe1, 0xc0, 0xff, 0xff, 0x7f, // and ecx, 2147483584
    0x4c, 0x33, 0x04, 0x0f, // xor r8, [rdi+rcx]
    0x48, 0xc1, 0xcd, 0x20, // ror rbp, 32
    0x48, 0x31, 0xc5, // xor rbp, rax
    0x89, 0xea, // mov edx, ebp
    0x81, 0xe2, 0xc0, 0xff, 0xff, 0x7f, // and edx, 2147483584
    0x0f, 0x18, 0x04, 0x17, // prefetchnta [rdi+rdx]
    0x4c, 0x33, 0x4c, 0x0f, 0x08, // xor r9, [rdi+rcx+8]
    0x4c, 0x33, 0x54, 0x0f, 0x10, // xor r10, [rdi+rcx+16]
    0x4c, 0x33, 0x5c, 0x0f, 0x18, // xor r11, [rdi+rcx+24]
    0x4c, 0x33, 0x64, 0x0f, 0x20, // xor r12, [rdi+rcx+32]
    0x4c, 0x33, 0x6c, 0x0f, 0x28, // xor r13, [rdi+rcx+40]
    0x4c, 0x33, 0x74, 0x0f, 0x30, // xor r14, [rdi+rcx+48]
    0x4c, 0x33, 0x7c, 0x0f, 0x38, // xor r15, [rdi+rcx+56]
];

/// A run's end: the whole registers are written to the working memory at
/// the second address, and the F values, stirred with the E values, at the
/// first (Go: `programLoopStoreAligned`, but with stores that do not ask
/// for a boundary of 16 bytes).
#[rustfmt::skip]
const STORE: &[u8] = &[
    0x59, // pop rcx
    0x4c, 0x89, 0x01, // mov [rcx], r8
    0x4c, 0x89, 0x49, 0x08, // mov [rcx+8], r9
    0x4c, 0x89, 0x51, 0x10, // mov [rcx+16], r10
    0x4c, 0x89, 0x59, 0x18, // mov [rcx+24], r11
    0x4c, 0x89, 0x61, 0x20, // mov [rcx+32], r12
    0x4c, 0x89, 0x69, 0x28, // mov [rcx+40], r13
    0x4c, 0x89, 0x71, 0x30, // mov [rcx+48], r14
    0x4c, 0x89, 0x79, 0x38, // mov [rcx+56], r15
    0x59, // pop rcx
    0x66, 0x0f, 0x57, 0xc4, // xorpd xmm0, xmm4
    0x66, 0x0f, 0x57, 0xcd, // xorpd xmm1, xmm5
    0x66, 0x0f, 0x57, 0xd6, // xorpd xmm2, xmm6
    0x66, 0x0f, 0x57, 0xdf, // xorpd xmm3, xmm7
    0x66, 0x0f, 0x11, 0x01, // movupd [rcx], xmm0
    0x66, 0x0f, 0x11, 0x49, 0x10, // movupd [rcx+16], xmm1
    0x66, 0x0f, 0x11, 0x51, 0x20, // movupd [rcx+32], xmm2
    0x66, 0x0f, 0x11, 0x59, 0x30, // movupd [rcx+48], xmm3
];

/// The code being written.
struct Code<'a>(&'a mut Vec<u8>);

impl Code<'_> {
    fn put(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn put32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn put64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn written(&self) -> usize {
        self.0.len()
    }

    /// The address a whole register and a constant give, cut to a level of
    /// the working memory, in eax or in ecx (Go: `genAddressReg`).
    fn address(&mut self, register: u8, i: &Instruction, in_eax: bool) {
        // lea eax or ecx, [register + constant]
        self.put(&[0x41, 0x8d, 0x80 + register + if in_eax { 0 } else { 8 }]);
        if register == 4 {
            // r12 cannot be named without one byte more.
            self.put(&[0x24]);
        }
        self.put32(i.imm as u32);
        if in_eax {
            self.put(&[0x25]); // and eax, mask
        } else {
            self.put(&[0x81, 0xe1]); // and ecx, mask
        }
        self.put32(i.mem_mask & WITHIN);
    }
}

/// Writes a program out as the processor's code: a function that takes the
/// address of a [`State`] and runs the program as many times as the state
/// says (Go: `generateCode` with registers to read by, between the two
/// halves of `vm_run_full`).
fn write(code: &mut Vec<u8>, program: &[Instruction], read_reg: [usize; 4]) {
    code.clear();
    let mut code = Code(code);
    code.put(ENTRY);
    let top = code.written();
    code.put(ADDRESSES);
    code.put(LOAD);

    // Where each instruction's code starts, for the jumps back.
    let mut starts = [0usize; PROGRAM_SIZE];
    for (at, i) in program.iter().take(PROGRAM_SIZE).enumerate() {
        starts[at] = code.written();
        // A whole register is one of eight and a float register one of
        // four, whatever an instruction says.
        let (dst, src) = ((i.dst & 7) as u8, (i.src & 7) as u8);
        let (fdst, fsrc) = ((i.dst & 3) as u8, (i.src & 3) as u8);
        // A fixed address in the working memory.
        let fixed = (i.imm as u32) & WITHIN;
        match i.op {
            Op::Nop => code.put(&[0x90]),
            Op::IaddRs => {
                // lea dst, [dst + src * 1, 2, 4 or 8 (+ constant)]
                let scaled = (((i.shift & 3) as u8) << 6) | (src << 3) | dst;
                if dst == 5 {
                    // r13 cannot be added to without a constant.
                    code.put(&[0x4f, 0x8d, 0xac, scaled]);
                    code.put32(i.imm as u32);
                } else {
                    code.put(&[0x4f, 0x8d, 0x04 + 8 * dst, scaled]);
                }
            }
            Op::IaddM => {
                code.address(src, i, true);
                code.put(&[0x4c, 0x03, 0x04 + 8 * dst, 0x06]); // add dst, [rsi+rax]
            }
            Op::IaddMz => {
                code.put(&[0x4c, 0x03, 0x86 + 8 * dst]); // add dst, [rsi+fixed]
                code.put32(fixed);
            }
            Op::IsubR => code.put(&[0x4d, 0x2b, 0xc0 + 8 * dst + src]),
            Op::IsubI => {
                code.put(&[0x49, 0x81, 0xe8 + dst]);
                code.put32(i.imm as u32);
            }
            Op::IsubM => {
                code.address(src, i, true);
                code.put(&[0x4c, 0x2b, 0x04 + 8 * dst, 0x06]);
            }
            Op::IsubMz => {
                code.put(&[0x4c, 0x2b, 0x86 + 8 * dst]);
                code.put32(fixed);
            }
            Op::ImulR => code.put(&[0x4d, 0x0f, 0xaf, 0xc0 + 8 * dst + src]),
            Op::ImulI => {
                // A constant the instruction can carry is one of 32 bits
                // with its sign spread upwards; any other goes by rax.
                if i64::from(i.imm as i32) as u64 == i.imm {
                    code.put(&[0x4d, 0x69, 0xc0 + 9 * dst]); // imul dst, dst, constant
                    code.put32(i.imm as u32);
                } else {
                    code.put(&[0x48, 0xb8]); // mov rax, constant
                    code.put64(i.imm);
                    code.put(&[0x4c, 0x0f, 0xaf, 0xc0 + 8 * dst]); // imul dst, rax
                }
            }
            Op::ImulM => {
                code.address(src, i, true);
                code.put(&[0x4c, 0x0f, 0xaf, 0x04 + 8 * dst, 0x06]);
            }
            Op::ImulMz => {
                code.put(&[0x4c, 0x0f, 0xaf, 0x86 + 8 * dst]);
                code.put32(fixed);
            }
            Op::ImulhR | Op::IsmulhR => {
                let multiply = if i.op == Op::ImulhR { 0xe0 } else { 0xe8 };
                code.put(&[0x49, 0x8b, 0xc0 + dst]); // mov rax, dst
                code.put(&[0x49, 0xf7, multiply + src]); // mul or imul src
                code.put(&[0x4c, 0x8b, 0xc2 + 8 * dst]); // mov dst, rdx
            }
            Op::ImulhM | Op::IsmulhM => {
                let multiply = if i.op == Op::ImulhM { 0x24 } else { 0x2c };
                code.address(src, i, false);
                code.put(&[0x49, 0x8b, 0xc0 + dst]);
                code.put(&[0x48, 0xf7, multiply, 0x0e]); // mul or imul [rsi+rcx]
                code.put(&[0x4c, 0x8b, 0xc2 + 8 * dst]);
            }
            Op::ImulhMz | Op::IsmulhMz => {
                let multiply = if i.op == Op::ImulhMz { 0xa6 } else { 0xae };
                code.put(&[0x49, 0x8b, 0xc0 + dst]);
                code.put(&[0x48, 0xf7, multiply]); // mul or imul [rsi+fixed]
                code.put32(fixed);
                code.put(&[0x4c, 0x8b, 0xc2 + 8 * dst]);
            }
            Op::InegR => code.put(&[0x49, 0xf7, 0xd8 + dst]),
            Op::IxorR => code.put(&[0x4d, 0x33, 0xc0 + 8 * dst + src]),
            Op::IxorI => {
                code.put(&[0x49, 0x81, 0xf0 + dst]);
                code.put32(i.imm as u32);
            }
            Op::IxorM => {
                code.address(src, i, true);
                code.put(&[0x4c, 0x33, 0x04 + 8 * dst, 0x06]);
            }
            Op::IxorMz => {
                code.put(&[0x4c, 0x33, 0x86 + 8 * dst]);
                code.put32(fixed);
            }
            Op::IrorR | Op::IrolR => {
                let turn = if i.op == Op::IrorR { 0xc8 } else { 0xc0 };
                code.put(&[0x41, 0x8b, 0xc8 + src]); // mov ecx, src
                code.put(&[0x49, 0xd3, turn + dst]); // ror or rol dst, cl
            }
            Op::IrorI | Op::IrolI => {
                let turn = if i.op == Op::IrorI { 0xc8 } else { 0xc0 };
                code.put(&[0x49, 0xc1, turn + dst, (i.imm & 63) as u8]);
            }
            Op::IswapR => code.put(&[0x4d, 0x87, 0xc0 + src + 8 * dst]),
            Op::FswapRf => code.put(&[0x66, 0x0f, 0xc6, 0xc0 + 9 * fdst, 1]),
            Op::FswapRe => code.put(&[0x66, 0x0f, 0xc6, 0xc0 + 9 * (fdst + 4), 1]),
            Op::FaddR => code.put(&[0x66, 0x41, 0x0f, 0x58, 0xc0 + fsrc + 8 * fdst]),
            Op::FsubR => code.put(&[0x66, 0x41, 0x0f, 0x5c, 0xc0 + fsrc + 8 * fdst]),
            Op::FaddM | Op::FsubM => {
                let reckon = if i.op == Op::FaddM { 0x58 } else { 0x5c };
                code.address(src, i, true);
                code.put(&[0xf3, 0x44, 0x0f, 0xe6, 0x24, 0x06]); // cvtdq2pd xmm12, [rsi+rax]
                code.put(&[0x66, 0x41, 0x0f, reckon, 0xc4 + 8 * fdst]); // addpd or subpd f, xmm12
            }
            Op::FscalR => code.put(&[0x41, 0x0f, 0x57, 0xc7 + 8 * fdst]), // xorps f, xmm15
            Op::FmulR => code.put(&[0x66, 0x41, 0x0f, 0x59, 0xe0 + fsrc + 8 * fdst]),
            Op::FdivM => {
                code.address(src, i, true);
                code.put(&[0xf3, 0x44, 0x0f, 0xe6, 0x24, 0x06]); // cvtdq2pd xmm12, [rsi+rax]
                code.put(&[0x45, 0x0f, 0x54, 0xe5]); // andps xmm12, xmm13
                code.put(&[0x45, 0x0f, 0x56, 0xe6]); // orps xmm12, xmm14
                code.put(&[0x66, 0x41, 0x0f, 0x5e, 0xe4 + 8 * fdst]); // divpd e, xmm12
            }
            Op::FsqrtR => code.put(&[0x66, 0x0f, 0x51, 0xe4 + 9 * fdst]),
            Op::Cfround => {
                code.put(&[0x49, 0x8b, 0xc0 + src]); // mov rax, src
                // The two bits that say the mode are turned to where the
                // processor's setting has them.
                let turn = (13u64.wrapping_sub(i.imm) & 63) as u8;
                if turn != 0 {
                    code.put(&[0x48, 0xc1, 0xc0, turn]); // rol rax, turn
                }
                code.put(&[0x25, 0x00, 0x60, 0x00, 0x00]); // and eax, 0x6000
                code.put(&[0x0d]); // or eax, the setting
                code.put32(SETTING);
                code.put(&[0x50, 0x0f, 0xae, 0x14, 0x24, 0x58]); // push rax; ldmxcsr [rsp]; pop rax
            }
            Op::Cbranch => {
                // Where it goes back to: an instruction no later than this.
                let back = starts[(i.target + 1) as usize];
                code.put(&[0x49, 0x81, 0xc0 + dst]); // add dst, constant
                code.put32(i.imm as u32);
                code.put(&[0x49, 0xf7, 0xc0 + dst]); // test dst, mask
                code.put32(i.mem_mask);
                // How far back, from the end of a jump of two bytes.
                let near = back as i64 - (code.written() as i64 + 2);
                if near >= -128 {
                    code.put(&[0x74, near as i8 as u8]); // jz
                } else {
                    code.put(&[0x0f, 0x84]); // jz, from the end of six bytes
                    code.put32((near - 4) as i32 as u32);
                }
            }
            Op::Istore => {
                code.address(dst, i, true);
                code.put(&[0x4c, 0x89, 0x04 + 8 * src, 0x06]); // mov [rsi+rax], src
            }
        }
    }

    let [first, second, third, fourth] = read_reg.map(|register| (register & 7) as u8);
    code.put(&[0x41, 0x8b, 0xc0 + third]); // mov eax, third
    code.put(&[0x41, 0x33, 0xc0 + fourth]); // xor eax, fourth
    code.put(READ_ITEM);
    code.put(&[0x49, 0x8b, 0xc0 + first]); // mov rax, first
    code.put(&[0x49, 0x33, 0xc0 + second]); // xor rax, second
    code.put(STORE);
    code.put(&[0x83, 0xeb, 0x01]); // sub ebx, 1
    code.put(&[0x0f, 0x85]); // jnz, to the top
    let back = top as i64 - (code.written() as i64 + 4);
    code.put32(back as i32 as u32);
    code.put(EXIT);
}

/// What a program is run on: the machine's registers and memory, and the
/// stretch of the table it reads.
pub(crate) struct Run<'a> {
    pub(crate) program: &'a [Instruction],
    pub(crate) read_reg: [usize; 4],
    pub(crate) r: &'a mut [u64; 8],
    pub(crate) f: &'a mut [[f64; 2]; 4],
    pub(crate) e: &'a mut [[f64; 2]; 4],
    pub(crate) a: &'a [[f64; 2]; 4],
    pub(crate) e_mask: [u64; 2],
    pub(crate) scratchpad: &'a mut [u8],
    /// The table's items from the first this program may read.
    pub(crate) items: &'a [[u64; 8]],
    pub(crate) ma: u32,
    pub(crate) mx: u32,
    pub(crate) rounding: &'a mut Rounding,
}

/// Memory to run programs in, and the bytes of the last one written.
pub struct Made {
    memory: Box<dyn Runnable>,
    code: Vec<u8>,
}

impl Made {
    /// Programs will be run in this memory.
    pub fn in_memory(memory: Box<dyn Runnable>) -> Self {
        Made {
            memory,
            code: Vec::with_capacity(CODE_BYTES),
        }
    }

    /// Writes the program out as the processor's code and has the
    /// processor run it all its 2,048 times, which leaves the registers,
    /// the working memory and the rounding mode as the plain machine's
    /// 2,048 runs leave them. It says no, having changed nothing, where
    /// that cannot be: on a processor of another kind, where the memory
    /// handed in is not what the code reaches into, or where the system
    /// would not have the code run.
    pub(crate) fn run(&mut self, run: Run<'_>) -> bool {
        self.run_so_often(run, PROGRAM_ITERATIONS as u64)
    }

    /// The same, with the program run `runs` times, at least once: a test
    /// has it run once, to hold one run against the plain machine's.
    fn run_so_often(&mut self, run: Run<'_>, runs: u64) -> bool {
        // The code counts the runs down to nought after each.
        if runs == 0 || !cfg!(target_arch = "x86_64") {
            return false;
        }
        // The code reaches anywhere in 2 MiB of working memory and in
        // 2 GiB of items, so there must be that much of both.
        if run.scratchpad.len() != SCRATCHPAD_SIZE || run.items.len() < ITEMS_IN_REACH {
            return false;
        }
        write(&mut self.code, run.program, run.read_reg);
        if !self.memory.hold(&self.code) {
            return false;
        }
        let mut state = State {
            r: *run.r,
            f: *run.f,
            e: *run.e,
            a: *run.a,
            e_mask: run.e_mask,
            scratchpad: run.scratchpad.as_mut_ptr(),
            items: run.items.as_ptr(),
            runs,
            ma_mx: (u64::from(run.ma) << 32) | u64::from(run.mx),
            setting: SETTING | ((*run.rounding as u32) << 13),
            callers_setting: 0,
        };
        self.call(&mut state);
        *run.r = state.r;
        *run.f = state.f;
        *run.e = state.e;
        *run.rounding = Rounding::from_bits(u64::from(state.setting >> 13));
        true
    }

    #[cfg(target_arch = "x86_64")]
    fn call(&self, state: &mut State) {
        let start = self.memory.start();
        // SAFETY: `hold` has just said yes to `self.code`, so by the
        // promise of `Runnable` `start` is where memory begins that the
        // processor may run and that holds those bytes. They are what
        // `write` wrote: a function of the System V kind taking one
        // address, which is how it is called here. It keeps the registers
        // that kind of function must keep and puts the processor's
        // setting for floats back, and its stack is as it found it. What
        // it reads and writes is the state, whose layout is checked above
        // against the distances in the code; the working memory, at
        // addresses cut by constants to within the 2 MiB `run_so_often`
        // saw there is; and the table, at no more than 2 GiB from an item
        // that `run_so_often` saw has that many items after it. All three
        // are borrowed by `run_so_often` for as long as the call lasts, the
        // first two to be written. The code runs as many times as the
        // state says, which is at least once.
        #[allow(unsafe_code)]
        unsafe {
            let made: extern "sysv64" fn(*mut State) = std::mem::transmute(start);
            made(state);
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    fn call(&self, _state: &mut State) {}
}

/// Memory the processor may run, asked of the system, for the tests of
/// this crate. A miner's is its own (`cvn-miner`, `machine.rs`). This is
/// the plainer of the two forms there: memory the system changes over, so
/// that it can be written or run, never both at once.
#[cfg(all(test, target_arch = "x86_64", any(windows, target_os = "linux")))]
#[allow(unsafe_code)]
pub(crate) mod tried_in {
    use super::Runnable;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(crate) struct Memory {
        at: std::ptr::NonNull<u8>,
        bytes: usize,
        /// How many programs were held, and the longest of them.
        pub(crate) held: Arc<AtomicUsize>,
        pub(crate) longest: Arc<AtomicUsize>,
    }

    impl Memory {
        pub(crate) fn of(bytes: usize) -> Option<Memory> {
            // SAFETY: the system is asked for new memory anywhere it
            // likes; no memory of the program's is named.
            #[cfg(windows)]
            let at = unsafe {
                use windows_sys::Win32::System::Memory::{
                    MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc,
                };
                VirtualAlloc(
                    std::ptr::null(),
                    bytes,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_READWRITE,
                )
            };
            #[cfg(target_os = "linux")]
            let at = unsafe {
                let at = libc::mmap(
                    std::ptr::null_mut(),
                    bytes,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                if at == libc::MAP_FAILED {
                    std::ptr::null_mut()
                } else {
                    at
                }
            };
            Some(Memory {
                at: std::ptr::NonNull::new(at.cast::<u8>())?,
                bytes,
                held: Arc::default(),
                longest: Arc::default(),
            })
        }

        /// Has the system let the memory be written, or be run.
        fn let_it_be(&self, run: bool) -> bool {
            // SAFETY: the memory named is this value's own, all of it.
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Memory::{
                    PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualProtect,
                };
                let mut before = 0;
                let as_asked = if run {
                    PAGE_EXECUTE_READ
                } else {
                    PAGE_READWRITE
                };
                VirtualProtect(self.at.as_ptr().cast(), self.bytes, as_asked, &mut before) != 0
            }
            #[cfg(target_os = "linux")]
            unsafe {
                let as_asked = if run {
                    libc::PROT_READ | libc::PROT_EXEC
                } else {
                    libc::PROT_READ | libc::PROT_WRITE
                };
                libc::mprotect(self.at.as_ptr().cast(), self.bytes, as_asked) == 0
            }
        }
    }

    // SAFETY: `hold` says yes only when the bytes were written at `at` and
    // the system then let the memory be run; nothing else writes there.
    unsafe impl Runnable for Memory {
        fn hold(&mut self, code: &[u8]) -> bool {
            if code.len() > self.bytes || !self.let_it_be(false) {
                return false;
            }
            // SAFETY: the memory is this value's own, can be written now,
            // and is at least as long as the code.
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), self.at.as_ptr(), code.len());
            }
            self.held.fetch_add(1, Ordering::Relaxed);
            self.longest.fetch_max(code.len(), Ordering::Relaxed);
            self.let_it_be(true)
        }

        fn start(&self) -> *const u8 {
            self.at.as_ptr()
        }
    }

    impl Drop for Memory {
        fn drop(&mut self) {
            // SAFETY: the memory is given back once, to the system that
            // gave it, by the address it gave.
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
                VirtualFree(self.at.as_ptr().cast(), 0, MEM_RELEASE);
            }
            #[cfg(target_os = "linux")]
            unsafe {
                libc::munmap(self.at.as_ptr().cast(), self.bytes);
            }
        }
    }
}

#[cfg(all(test, target_arch = "x86_64", any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use crate::Settings;
    use crate::cache::Cache;
    use crate::dataset::Dataset;
    use crate::vm::{PROGRAM_COUNT, Vm, hash_and_items_read};
    use std::sync::atomic::Ordering;

    /// Memory that never holds anything.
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

    // The whole of the matter: after every one of a hash's eight programs,
    // a machine that had the processor run the program as code of its own
    // has the registers, the rounding mode and all 2 MiB of working memory
    // that the plain machine has, and the hash is the checking engine's.
    // The programs are many enough to hold every kind of instruction there
    // is, which is looked at too.
    #[test]
    fn made_code_leaves_what_the_plain_machine_leaves_after_every_program() {
        let cache = Cache::new(b"a key for made programs", &Settings::cvn()).expect("a cache");
        let inputs: [&[u8]; 6] = [
            b"",
            b"a block",
            &[7u8; 43],
            &[0xffu8; 200],
            b"CVN mining table, tried before it is used",
            b"another block yet",
        ];
        let mut right = Vec::new();
        let mut read = Vec::new();
        for input in inputs {
            let (hash, numbers) = hash_and_items_read(&cache, input);
            right.push(hash);
            read.extend(numbers);
        }
        let table = Dataset::with_only(&cache, &read);

        let memory = tried_in::Memory::of(CODE_BYTES).expect("memory to run code in");
        let (held, longest) = (Arc::clone(&memory.held), Arc::clone(&memory.longest));
        let mut made = Some(Made::in_memory(Box::new(memory)));
        let mut kinds = std::collections::BTreeSet::new();
        let mut modes = std::collections::BTreeSet::new();
        for (input, right) in inputs.iter().zip(&right) {
            let mut plain = Vm::over(&table);
            let mut quick = Vm::over(&table).with_made(made.take());
            plain.begin(input);
            quick.begin(input);
            for program in 0..PROGRAM_COUNT {
                plain.run_program();
                quick.run_program();
                assert_eq!(plain.program_bytes(), quick.program_bytes());
                assert_eq!(
                    plain.register_bytes(),
                    quick.register_bytes(),
                    "the registers after program {program}"
                );
                assert_eq!(
                    plain.rounding_mode(),
                    quick.rounding_mode(),
                    "the rounding mode after program {program}"
                );
                assert!(
                    plain.scratchpad() == quick.scratchpad(),
                    "the working memory after program {program}"
                );
                modes.insert(plain.rounding_mode());
                kinds.extend(
                    crate::vm::compile(&plain.program_bytes()[128..])
                        .iter()
                        .map(|i| i.op as u8),
                );
            }
            assert_eq!(plain.finish(), *right);
            assert_eq!(quick.finish(), *right);
            made = quick.into_made();
            assert!(made.is_some(), "the code was run, not given up");
        }
        // Every program of every hash was held and run as code.
        assert_eq!(held.load(Ordering::Relaxed), inputs.len() * PROGRAM_COUNT);
        assert!(longest.load(Ordering::Relaxed) <= CODE_BYTES);
        // All 40 kinds of instruction that do anything were among them (the
        // forty-first does nothing), and all four ways of rounding.
        assert_eq!(kinds.len(), 41, "{kinds:?}");
        assert_eq!(modes.len(), 4, "{modes:?}");
    }

    // The processor's own setting for floats is the caller's again after a
    // program, whatever the program set: arithmetic outside the machine
    // rounds to the nearest as before.
    #[test]
    fn the_callers_rounding_is_as_it_was_after_made_code() {
        let cache = Cache::new(b"a key for made programs", &Settings::cvn()).expect("a cache");
        let input = b"a block".as_slice();
        let (right, read) = hash_and_items_read(&cache, input);
        let table = Dataset::with_only(&cache, &read);
        let memory = tried_in::Memory::of(CODE_BYTES).expect("memory to run code in");
        let mut quick = Vm::over(&table).with_made(Some(Made::in_memory(Box::new(memory))));
        quick.begin(input);
        let mut left_otherwise = false;
        for _ in 0..PROGRAM_COUNT {
            quick.run_program();
            left_otherwise |= quick.rounding_mode() != 0;
            // One third is not exact, and its last bit says which way it
            // was rounded.
            let third = std::hint::black_box(1.0f64) / std::hint::black_box(3.0f64);
            assert_eq!(third.to_bits(), 0x3fd5_5555_5555_5555);
        }
        assert!(
            left_otherwise,
            "no program of this hash changed the rounding"
        );
        assert_eq!(quick.finish(), right);
    }

    // Where the system will not have the code run, the machine carries the
    // program out an instruction at a time, gives the same hash, and does
    // not ask again.
    #[test]
    fn a_machine_whose_code_is_refused_gives_the_hash_the_plain_way() {
        let cache = Cache::new(b"a key for made programs", &Settings::cvn()).expect("a cache");
        let input = b"a block".as_slice();
        let (right, read) = hash_and_items_read(&cache, input);
        let table = Dataset::with_only(&cache, &read);
        let mut machine = Vm::over(&table).with_made(Some(Made::in_memory(Box::new(Refusing))));
        assert_eq!(machine.hash(input), right);
        assert!(machine.into_made().is_none());
        // A machine that checks is given no such memory and has none.
        assert!(Vm::new(&cache).into_made().is_none());
    }

    // The code is run without a look at what it touches, so what it is
    // handed is looked at first: working memory of another size, or a
    // stretch of the table shorter than the code reaches, and nothing is
    // run.
    #[test]
    fn nothing_is_run_on_memory_the_code_would_reach_out_of() {
        let memory = tried_in::Memory::of(CODE_BYTES).expect("memory to run code in");
        let held = Arc::clone(&memory.held);
        let mut made = Made::in_memory(Box::new(memory));
        let program = crate::vm::compile(&[0u8; PROGRAM_SIZE * 8]);
        let items = vec![[0u64; 8]; ITEMS_IN_REACH];
        for (bytes, reach) in [
            (SCRATCHPAD_SIZE - 64, ITEMS_IN_REACH),
            (SCRATCHPAD_SIZE + 64, ITEMS_IN_REACH),
            (SCRATCHPAD_SIZE, ITEMS_IN_REACH - 1),
            (SCRATCHPAD_SIZE, 0),
        ] {
            let mut scratchpad = vec![0u8; bytes];
            let (mut r, mut f, mut e) = ([1u64; 8], [[1.0; 2]; 4], [[1.0; 2]; 4]);
            let mut rounding = Rounding::Nearest;
            let ran = made.run(Run {
                program: &program,
                read_reg: [0, 2, 4, 6],
                r: &mut r,
                f: &mut f,
                e: &mut e,
                a: &[[1.0; 2]; 4],
                e_mask: [0; 2],
                scratchpad: &mut scratchpad,
                items: &items[..reach],
                ma: 0,
                mx: 0,
                rounding: &mut rounding,
            });
            assert!(!ran, "{bytes} bytes, {reach} items");
            assert_eq!(r, [1u64; 8]);
            assert!(scratchpad.iter().all(|byte| *byte == 0));
        }
        assert_eq!(held.load(Ordering::Relaxed), 0);
    }

    /// What one run left: the whole registers, the F and E values as bits,
    /// and the rounding mode.
    type Left = ([u64; 8], [u64; 8], [u64; 8], Rounding);

    /// A plain machine and memory to run code in, side by side, each with
    /// working memory of its own that is the same in both, and a table
    /// whose first items are not nought.
    struct SideBySide {
        cache: Cache,
        items: Vec<[u64; 8]>,
        plain: Vec<u8>,
        quick: Vec<u8>,
        made: Made,
    }

    /// How many items of the table hold something.
    const ITEMS_FILLED: usize = 16;

    impl SideBySide {
        fn new() -> SideBySide {
            let cache = Cache::new(b"a key for one run", &Settings::cvn()).expect("a cache");
            // Working memory as a hash fills it.
            let mut machine = Vm::new(&cache);
            machine.begin(b"working memory for one run alone");
            let plain = machine.scratchpad().to_vec();
            drop(machine);
            let mut items = vec![[0u64; 8]; ITEMS_IN_REACH];
            for (number, item) in items.iter_mut().take(ITEMS_FILLED).enumerate() {
                *item = std::array::from_fn(|word| {
                    (number as u64 * 8 + word as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                });
            }
            let memory = tried_in::Memory::of(CODE_BYTES).expect("memory to run code in");
            SideBySide {
                cache,
                items,
                quick: plain.clone(),
                plain,
                made: Made::in_memory(Box::new(memory)),
            }
        }

        /// One run of a program, by the code made of it and by the plain
        /// machine, from the same registers and working memory: what each
        /// left, the code's first. The working memory each left is the
        /// same, or this says so.
        #[allow(clippy::too_many_arguments)]
        fn one_run(
            &mut self,
            program: &[Instruction],
            read_reg: [usize; 4],
            a: [[f64; 2]; 4],
            e_mask: [u64; 2],
            ma: u32,
            mx: u32,
            rounding: Rounding,
        ) -> (Left, Left) {
            let mut left = |quick: bool| {
                let (mut r, mut f, mut e) = ([0u64; 8], [[0.0; 2]; 4], [[0.0; 2]; 4]);
                let mut rounding = rounding;
                let run = Run {
                    program,
                    read_reg,
                    r: &mut r,
                    f: &mut f,
                    e: &mut e,
                    a: &a,
                    e_mask,
                    scratchpad: if quick {
                        &mut self.quick
                    } else {
                        &mut self.plain
                    },
                    items: &self.items,
                    ma,
                    mx,
                    rounding: &mut rounding,
                };
                if quick {
                    assert!(self.made.run_so_often(run, 1), "the code was run");
                } else {
                    crate::vm::one_plain_run(&self.cache, run);
                }
                let bits = |values: [[f64; 2]; 4]| -> [u64; 8] {
                    std::array::from_fn(|i| values[i / 2][i % 2].to_bits())
                };
                (r, bits(f), bits(e), rounding)
            };
            let made = left(true);
            let plain = left(false);
            assert!(
                self.quick == self.plain,
                "the working memory after {program:?}"
            );
            (made, plain)
        }
    }

    /// Bits forced into E values as a program's settings force them: the
    /// exponent from 0x300 up, and 22 bits of mantissa.
    const E_MASK: [u64; 2] = [0x3500_0000_0001_2345, 0x3a00_0000_002a_bcde];

    // Every kind of instruction, with every pair of registers and the
    // numbers that change what code is written for it, is carried out by
    // the code made of it as the plain machine carries it out: one run of a
    // program of that instruction alone, from the same registers and
    // working memory, in each of the four ways of rounding in turn. No
    // pairing then rests on a hash happening to have it: r12 named with one
    // byte more and r13 with a constant, in every instruction that reads or
    // writes memory, above all (the third round of outside review, part
    // R12, F-04).
    #[test]
    fn every_kind_of_instruction_is_right_for_every_pair_of_registers() {
        // An instruction's first byte, for each kind or pair of kinds, with
        // the fourth bytes and constants that change what is written.
        let kinds: [(u8, &[u8], &[u32]); 29] = [
            (0, &[0, 4, 8, 12], &[0x7654_3210, 0x8000_0001]),
            (16, &[0, 1], &[0, 0x1234_5678, 0xffff_fff8]),
            (23, &[0], &[1, 0x8000_0000]),
            (39, &[0, 1], &[0, 0x1234_5678]),
            (46, &[0], &[3, 0xffff_ffff]),
            (62, &[0, 1], &[0x10, 0x8765_4320]),
            (66, &[0], &[0]),
            (70, &[0, 1], &[0x40, 0xdead_beef]),
            (71, &[0], &[0]),
            (75, &[0, 1], &[0x40, 0xdead_beef]),
            // A reciprocal of 64 bits, and a power of two, which has none.
            (76, &[0], &[3, 0xffff_ffff, 0x10]),
            (84, &[0], &[0]),
            (86, &[0], &[0x8000_0000, 0x0f0f_0f0f]),
            (101, &[0, 1], &[0, 0x7fff_fff0]),
            (106, &[0], &[0, 1, 63, 0x8000_003f]),
            (114, &[0], &[0, 1, 63]),
            (116, &[0], &[0]),
            (120, &[0], &[0]),
            (124, &[0], &[0]),
            (140, &[0, 1], &[0, 0x1234_5678]),
            (145, &[0], &[0]),
            (161, &[0, 1], &[0, 0x1234_5678]),
            (166, &[0], &[0]),
            (172, &[0], &[0]),
            (204, &[0, 1], &[0, 0x1234_5678]),
            (208, &[0], &[0]),
            (214, &[0x00, 0x70, 0xf0], &[0, 0x1234_5678, 0xffff_ffff]),
            (239, &[0], &[0, 1, 13, 63]),
            (240, &[0, 1, 0xe0], &[0, 0x1234_5678]),
        ];
        // As a program's settings make them: from one to 2^32.
        let a = [
            [1.5, 3.25],
            [17.000_001, 1_000.5],
            [2.5e9, 7.75],
            [65_537.125, 4_097.0],
        ];
        let mut both = SideBySide::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut tried = 0u32;
        for (first, fourths, constants) in kinds {
            for &fourth in fourths {
                for &constant in constants {
                    for dst in 0..8u8 {
                        for src in 0..8u8 {
                            let mut bytes = vec![first, dst, src, fourth];
                            bytes.extend_from_slice(&constant.to_le_bytes());
                            let program = crate::vm::compile(&bytes);
                            seen.insert(program[0].op as u8);
                            let read_reg = if tried.is_multiple_of(2) {
                                [0, 2, 4, 6]
                            } else {
                                [1, 3, 5, 7]
                            };
                            // The run reads its registers from all over the
                            // working memory, and one of the filled items.
                            let ma = (tried as usize % ITEMS_FILLED * 64) as u32;
                            let mx = tried.wrapping_mul(0x0001_0440) & 0x001f_ffc0;
                            let rounding = Rounding::from_bits(u64::from(tried));
                            let (made, plain) =
                                both.one_run(&program, read_reg, a, E_MASK, ma, mx, rounding);
                            assert_eq!(made, plain, "{:?}, rounding {rounding:?}", program[0]);
                            tried += 1;
                        }
                    }
                }
            }
        }
        // All 41 kinds, the one that does nothing among them.
        assert_eq!(seen.len(), 41, "{seen:?}");
        assert_eq!(tried, 91 * 64);
    }

    // The code made of a program takes a number too small to hold in full
    // for nought, as a result and as a number it is handed, as the plain
    // machine does (`float.rs`) and as RandomX has the processor do: the
    // setting has flush-to-zero (bit 15) and denormals-are-zero (bit 6).
    // No program of a hash makes such a number, so the hashes would not
    // show either bit gone (the third round of outside review, part R12,
    // F-04).
    #[test]
    fn numbers_too_small_to_hold_in_full_are_taken_for_nought_by_the_made_code() {
        let mut both = SideBySide::new();
        // The run reads its F and E values at nought, where F is to be one
        // and E the forced bits alone: two to the power of -255.
        let ready = |both: &mut SideBySide| {
            for memory in [&mut both.plain, &mut both.quick] {
                for word in memory[..32].as_chunks_mut::<4>().0 {
                    *word = 1i32.to_le_bytes();
                }
                memory[32..64].fill(0);
            }
        };
        ready(&mut both);
        let e_mask = [0x3000_0000_0000_0000; 2];
        let smallest = f64::from_bits(1);
        // Just under two to the power of -799, so that the product is not
        // only too small but cannot be held in full either.
        let tiny = f64::from_bits(((1023 - 800) << 52) | ((1 << 52) - 1));
        let a = [
            [tiny, tiny],
            [smallest, smallest],
            [-smallest, -smallest],
            [1.0, 1.0],
        ];
        // A product too small to hold in full: E0 times A0, just under two
        // to the power of -1054, is nought.
        let product = crate::vm::compile(&[172, 0, 0, 0, 0, 0, 0, 0]);
        let (made, plain) = both.one_run(
            &product,
            [0, 2, 4, 6],
            a,
            e_mask,
            0,
            0x1000,
            Rounding::Nearest,
        );
        assert_eq!(&made.2[..2], &[0, 0], "the product is nought");
        assert_eq!(made, plain, "a product too small");
        // A number handed in too small to hold in full: F1 plus A1, or plus
        // A2, rounded away from one, is one, as one plus nought is.
        for (src, rounding) in [(1, Rounding::Up), (2, Rounding::Down)] {
            ready(&mut both);
            let sum = crate::vm::compile(&[124, 1, src, 0, 0, 0, 0, 0]);
            let (made, plain) = both.one_run(&sum, [0, 2, 4, 6], a, e_mask, 0, 0x1000, rounding);
            // What is written back is F stirred with E.
            let one_stirred = 1f64.to_bits() ^ f64::from_bits(e_mask[0]).to_bits();
            assert_eq!(&made.1[2..4], &[one_stirred; 2], "{rounding:?}");
            assert_eq!(made, plain, "a number handed in too small, {rounding:?}");
        }
    }

    // The longest code a program can come to fits the memory asked for,
    // and every jump back lands on the start of an instruction's code.
    #[test]
    fn the_longest_program_fits_the_memory_asked_for() {
        let longest_of = |op: Op, imm: u64| Instruction {
            op,
            dst: 4,
            src: 4,
            shift: 3,
            mem_mask: WITHIN,
            imm,
            target: -1,
        };
        let mut code = Vec::new();
        let mut most = 0;
        for op in [
            Op::FdivM,
            Op::ImulhM,
            Op::Cfround,
            Op::ImulI,
            Op::Cbranch,
            Op::Istore,
        ] {
            let program = vec![longest_of(op, u64::MAX / 3); PROGRAM_SIZE];
            write(&mut code, &program, [1, 3, 5, 7]);
            most = most.max(code.len());
        }
        assert!(most <= CODE_BYTES, "{most}");
        // No instruction's code is longer than Go's count of 32 bytes.
        let around = {
            write(&mut code, &[], [0, 2, 4, 6]);
            code.len()
        };
        assert!(most - around <= 32 * PROGRAM_SIZE, "{}", most - around);
    }
}
