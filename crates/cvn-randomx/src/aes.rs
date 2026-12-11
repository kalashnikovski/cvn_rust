//! The three AES routines of RandomX.
//!
//! RandomX uses single rounds of AES, not the cipher: a round that
//! encrypts and a round that decrypts, as the processor instructions AESENC
//! and AESDEC do them. Each routine works on four states of 16 bytes at
//! once, held here as four 32-bit words each, lowest byte first.
//!
//! - `fill_1r` makes a long run of bytes from 64 bytes of state, one round
//!   for every 64 bytes. It fills the scratchpad.
//! - `fill_4r` does the same with four rounds. It makes the programs.
//! - `hash_1r` takes a long run of bytes down to 64. It is the fingerprint
//!   of the scratchpad at the end.

use std::sync::LazyLock;

use crate::blake::{blake2b_256, blake2b_512};
use crate::processor::Help;

/// One AES state: four columns, each a word with its first byte lowest.
pub type State = [u32; 4];

/// The AES S-box and its inverse.
fn s_boxes() -> ([u8; 256], [u8; 256]) {
    let mut forward = [0u8; 256];
    let mut inverse = [0u8; 256];
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        // Multiply p by 3.
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1b } else { 0 };
        // Divide q by 3, which is multiplying by 0xf6.
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let x = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        forward[usize::from(p)] = x ^ 0x63;
        if p == 1 {
            break;
        }
    }
    forward[0] = 0x63;
    for (value, substitute) in forward.iter().enumerate() {
        inverse[usize::from(*substitute)] = value as u8;
    }
    (forward, inverse)
}

/// Multiplies two bytes as AES does (polynomials over two elements, modulo
/// x^8 + x^4 + x^3 + x + 1).
fn multiply(a: u8, b: u8) -> u8 {
    let (mut a, mut b, mut product) = (a, b, 0u8);
    while b != 0 {
        if b & 1 != 0 {
            product ^= a;
        }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 };
        b >>= 1;
    }
    product
}

/// The tables a round is looked up in: for each byte, what it adds to its
/// column after substitution and mixing.
struct Tables {
    encrypt: [[u32; 256]; 4],
    decrypt: [[u32; 256]; 4],
}

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let (forward, inverse) = s_boxes();
    let mut tables = Tables {
        encrypt: [[0; 256]; 4],
        decrypt: [[0; 256]; 4],
    };
    for value in 0..256 {
        let s = forward[value];
        let column = u32::from_le_bytes([multiply(s, 2), s, s, multiply(s, 3)]);
        let s = inverse[value];
        let back = u32::from_le_bytes([
            multiply(s, 0x0e),
            multiply(s, 0x09),
            multiply(s, 0x0d),
            multiply(s, 0x0b),
        ]);
        for turn in 0..4 {
            tables.encrypt[turn][value] = column.rotate_left(8 * turn as u32);
            tables.decrypt[turn][value] = back.rotate_left(8 * turn as u32);
        }
    }
    tables
});

fn byte(word: u32, place: u32) -> usize {
    ((word >> (8 * place)) & 0xff) as usize
}

/// One round that encrypts, as AESENC does it.
pub fn encrypt_round(state: &mut State, key: &State) {
    let t = &TABLES.encrypt;
    let [s0, s1, s2, s3] = *state;
    state[0] =
        key[0] ^ t[0][byte(s0, 0)] ^ t[1][byte(s1, 1)] ^ t[2][byte(s2, 2)] ^ t[3][byte(s3, 3)];
    state[1] =
        key[1] ^ t[0][byte(s1, 0)] ^ t[1][byte(s2, 1)] ^ t[2][byte(s3, 2)] ^ t[3][byte(s0, 3)];
    state[2] =
        key[2] ^ t[0][byte(s2, 0)] ^ t[1][byte(s3, 1)] ^ t[2][byte(s0, 2)] ^ t[3][byte(s1, 3)];
    state[3] =
        key[3] ^ t[0][byte(s3, 0)] ^ t[1][byte(s0, 1)] ^ t[2][byte(s1, 2)] ^ t[3][byte(s2, 3)];
}

/// One round that decrypts, as AESDEC does it.
pub fn decrypt_round(state: &mut State, key: &State) {
    let t = &TABLES.decrypt;
    let [s0, s1, s2, s3] = *state;
    state[0] =
        key[0] ^ t[0][byte(s0, 0)] ^ t[1][byte(s3, 1)] ^ t[2][byte(s2, 2)] ^ t[3][byte(s1, 3)];
    state[1] =
        key[1] ^ t[0][byte(s1, 0)] ^ t[1][byte(s0, 1)] ^ t[2][byte(s3, 2)] ^ t[3][byte(s2, 3)];
    state[2] =
        key[2] ^ t[0][byte(s2, 0)] ^ t[1][byte(s1, 1)] ^ t[2][byte(s0, 2)] ^ t[3][byte(s3, 3)];
    state[3] =
        key[3] ^ t[0][byte(s3, 0)] ^ t[1][byte(s2, 1)] ^ t[2][byte(s1, 2)] ^ t[3][byte(s0, 3)];
}

/// Sixteen bytes as one state.
fn state_from(bytes: &[u8]) -> State {
    std::array::from_fn(|i| {
        u32::from_le_bytes([
            bytes[4 * i],
            bytes[4 * i + 1],
            bytes[4 * i + 2],
            bytes[4 * i + 3],
        ])
    })
}

/// Sixty-four bytes as four states.
fn states_from(bytes: &[u8]) -> [State; 4] {
    std::array::from_fn(|i| state_from(&bytes[16 * i..16 * i + 16]))
}

fn write_states(states: &[State; 4], out: &mut [u8]) {
    for (i, word) in states.iter().flatten().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// The fixed keys and starting state of the routines. Each is the BLAKE2b
/// hash of a phrase.
struct Keys {
    generator_1r: [State; 4],
    generator_4r: [State; 8],
    hash_state: [State; 4],
    hash_keys: [State; 2],
}

static KEYS: LazyLock<Keys> = LazyLock::new(|| {
    let first = blake2b_512(b"RandomX AesGenerator4R keys 0-3");
    let second = blake2b_512(b"RandomX AesGenerator4R keys 4-7");
    let (low, high) = (states_from(&first), states_from(&second));
    let last = blake2b_256(b"RandomX AesHash1R xkeys");
    Keys {
        generator_1r: states_from(&blake2b_512(b"RandomX AesGenerator1R keys")),
        generator_4r: [
            low[0], low[1], low[2], low[3], high[0], high[1], high[2], high[3],
        ],
        hash_state: states_from(&blake2b_512(b"RandomX AesHash1R state")),
        hash_keys: [state_from(&last[..16]), state_from(&last[16..])],
    }
});

/// Fills `output` from 64 bytes of state, one round for every 64 bytes. The
/// state is left as the last 64 bytes written. The length of `output` must
/// divide by 64.
pub fn fill_1r(state: &mut [u8; 64], output: &mut [u8]) {
    assert!(
        output.len().is_multiple_of(64),
        "the output must be whole runs of 64 bytes"
    );
    let keys = &KEYS.generator_1r;
    let mut states = states_from(state);
    for chunk in output.as_chunks_mut::<64>().0 {
        decrypt_round(&mut states[0], &keys[0]);
        encrypt_round(&mut states[1], &keys[1]);
        decrypt_round(&mut states[2], &keys[2]);
        encrypt_round(&mut states[3], &keys[3]);
        write_states(&states, chunk);
    }
    write_states(&states, state);
}

/// Fills `output` from 64 bytes of state, four rounds for every 64 bytes.
/// The state is left as the last 64 bytes written. The length of `output`
/// must divide by 64.
pub fn fill_4r(state: &mut [u8; 64], output: &mut [u8]) {
    assert!(
        output.len().is_multiple_of(64),
        "the output must be whole runs of 64 bytes"
    );
    let keys = &KEYS.generator_4r;
    let mut states = states_from(state);
    for chunk in output.as_chunks_mut::<64>().0 {
        for round in 0..4 {
            decrypt_round(&mut states[0], &keys[round]);
            encrypt_round(&mut states[1], &keys[round]);
            decrypt_round(&mut states[2], &keys[4 + round]);
            encrypt_round(&mut states[3], &keys[4 + round]);
        }
        write_states(&states, chunk);
    }
    write_states(&states, state);
}

/// Takes a run of bytes down to 64. The length of `input` must divide by 64.
pub fn hash_1r(input: &[u8]) -> [u8; 64] {
    assert!(
        input.len().is_multiple_of(64),
        "the input must be whole runs of 64 bytes"
    );
    let mut states = KEYS.hash_state;
    for chunk in input.as_chunks::<64>().0 {
        let keys = states_from(chunk);
        encrypt_round(&mut states[0], &keys[0]);
        decrypt_round(&mut states[1], &keys[1]);
        encrypt_round(&mut states[2], &keys[2]);
        decrypt_round(&mut states[3], &keys[3]);
    }
    for key in &KEYS.hash_keys {
        encrypt_round(&mut states[0], key);
        decrypt_round(&mut states[1], key);
        encrypt_round(&mut states[2], key);
        decrypt_round(&mut states[3], key);
    }
    let mut out = [0u8; 64];
    write_states(&states, &mut out);
    out
}

/// One of the three routines, with what it works on.
enum Job<'a> {
    Fill1R(&'a mut [u8; 64], &'a mut [u8]),
    Fill4R(&'a mut [u8; 64], &'a mut [u8]),
    Hash1R(&'a [u8], &'a mut [u8; 64]),
}

/// Carries out a routine: by the processor's own rounds of AES where
/// `help` says it has them, and by the tables above where not. The bytes
/// are the same.
fn carry_out(help: Help, job: Job<'_>) {
    let length = match &job {
        Job::Fill1R(_, output) | Job::Fill4R(_, output) => output.len(),
        Job::Hash1R(input, _) => input.len(),
    };
    assert!(
        length.is_multiple_of(64),
        "the bytes must be whole runs of 64"
    );
    #[cfg(target_arch = "x86_64")]
    if help.aes() {
        // SAFETY: `by_the_processor` is built for a processor that has the
        // AES instructions. A `Help` says it has them only when the
        // processor was asked and said so (`Help::found`); it cannot be
        // made otherwise.
        #[allow(unsafe_code)]
        unsafe {
            by_the_processor::carry_out(job);
        }
        return;
    }
    let _ = help;
    match job {
        Job::Fill1R(state, output) => fill_1r(state, output),
        Job::Fill4R(state, output) => fill_4r(state, output),
        Job::Hash1R(input, out) => *out = hash_1r(input),
    }
}

/// [`fill_1r`], by the processor's own AES where `help` says it has it.
pub fn fill_1r_with(help: Help, state: &mut [u8; 64], output: &mut [u8]) {
    carry_out(help, Job::Fill1R(state, output));
}

/// [`fill_4r`], by the processor's own AES where `help` says it has it.
pub fn fill_4r_with(help: Help, state: &mut [u8; 64], output: &mut [u8]) {
    carry_out(help, Job::Fill4R(state, output));
}

/// [`hash_1r`], by the processor's own AES where `help` says it has it.
pub fn hash_1r_with(help: Help, input: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    carry_out(help, Job::Hash1R(input, &mut out));
    out
}

/// The three routines with the rounds done by the processor's AESENC and
/// AESDEC, which are what the tables above work out.
#[cfg(target_arch = "x86_64")]
mod by_the_processor {
    use std::arch::x86_64::{
        __m128i, _mm_aesdec_si128, _mm_aesenc_si128, _mm_cvtsi128_si64, _mm_set_epi32,
        _mm_set_epi64x, _mm_unpackhi_epi64,
    };

    use super::{Job, KEYS, State};

    /// Sixteen bytes in one of the processor's wide registers.
    type Lane = __m128i;

    #[target_feature(enable = "aes")]
    fn lane_of(state: &State) -> Lane {
        _mm_set_epi32(
            state[3].cast_signed(),
            state[2].cast_signed(),
            state[1].cast_signed(),
            state[0].cast_signed(),
        )
    }

    #[target_feature(enable = "aes")]
    fn lanes_from(bytes: &[u8; 64]) -> [Lane; 4] {
        let (halves, _) = bytes.as_chunks::<8>();
        std::array::from_fn(|i| {
            _mm_set_epi64x(
                i64::from_le_bytes(halves[2 * i + 1]),
                i64::from_le_bytes(halves[2 * i]),
            )
        })
    }

    #[target_feature(enable = "aes")]
    fn write_lanes(lanes: &[Lane; 4], out: &mut [u8; 64]) {
        let (halves, _) = out.as_chunks_mut::<8>();
        for (i, lane) in lanes.iter().enumerate() {
            halves[2 * i] = _mm_cvtsi128_si64(*lane).to_le_bytes();
            halves[2 * i + 1] = _mm_cvtsi128_si64(_mm_unpackhi_epi64(*lane, *lane)).to_le_bytes();
        }
    }

    #[target_feature(enable = "aes")]
    pub(super) fn carry_out(job: Job<'_>) {
        match job {
            Job::Fill1R(state, output) => fill_1r(state, output),
            Job::Fill4R(state, output) => fill_4r(state, output),
            Job::Hash1R(input, out) => hash_1r(input, out),
        }
    }

    #[target_feature(enable = "aes")]
    fn fill_1r(state: &mut [u8; 64], output: &mut [u8]) {
        let keys = KEYS.generator_1r.each_ref().map(|state| lane_of(state));
        let mut lanes = lanes_from(state);
        for chunk in output.as_chunks_mut::<64>().0 {
            lanes[0] = _mm_aesdec_si128(lanes[0], keys[0]);
            lanes[1] = _mm_aesenc_si128(lanes[1], keys[1]);
            lanes[2] = _mm_aesdec_si128(lanes[2], keys[2]);
            lanes[3] = _mm_aesenc_si128(lanes[3], keys[3]);
            write_lanes(&lanes, chunk);
        }
        write_lanes(&lanes, state);
    }

    #[target_feature(enable = "aes")]
    fn fill_4r(state: &mut [u8; 64], output: &mut [u8]) {
        let keys = KEYS.generator_4r.each_ref().map(|state| lane_of(state));
        let mut lanes = lanes_from(state);
        for chunk in output.as_chunks_mut::<64>().0 {
            for round in 0..4 {
                lanes[0] = _mm_aesdec_si128(lanes[0], keys[round]);
                lanes[1] = _mm_aesenc_si128(lanes[1], keys[round]);
                lanes[2] = _mm_aesdec_si128(lanes[2], keys[4 + round]);
                lanes[3] = _mm_aesenc_si128(lanes[3], keys[4 + round]);
            }
            write_lanes(&lanes, chunk);
        }
        write_lanes(&lanes, state);
    }

    #[target_feature(enable = "aes")]
    fn hash_1r(input: &[u8], out: &mut [u8; 64]) {
        let mut lanes = KEYS.hash_state.each_ref().map(|state| lane_of(state));
        for chunk in input.as_chunks::<64>().0 {
            let keys = lanes_from(chunk);
            lanes[0] = _mm_aesenc_si128(lanes[0], keys[0]);
            lanes[1] = _mm_aesdec_si128(lanes[1], keys[1]);
            lanes[2] = _mm_aesenc_si128(lanes[2], keys[2]);
            lanes[3] = _mm_aesdec_si128(lanes[3], keys[3]);
        }
        for key in KEYS.hash_keys.each_ref().map(|state| lane_of(state)) {
            lanes[0] = _mm_aesenc_si128(lanes[0], key);
            lanes[1] = _mm_aesdec_si128(lanes[1], key);
            lanes[2] = _mm_aesenc_si128(lanes[2], key);
            lanes[3] = _mm_aesdec_si128(lanes[3], key);
        }
        write_lanes(&lanes, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes that look like chance, the same every time.
    fn made_up(count: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..count)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect()
    }

    // The processor's rounds of AES give the bytes the tables give. On a
    // processor without them both ways are the tables, and the test says
    // nothing.
    #[test]
    fn the_processors_aes_gives_the_bytes_the_tables_give() {
        let help = Help::found();
        for seed in 1..40u64 {
            let start: [u8; 64] = made_up(64, seed).try_into().expect("64 bytes");
            for length in [0usize, 64, 128, 64 * 37, 2176] {
                let (mut plain_state, mut state) = (start, start);
                let (mut plain, mut filled) = (vec![0u8; length], vec![0u8; length]);
                fill_1r(&mut plain_state, &mut plain);
                fill_1r_with(help, &mut state, &mut filled);
                assert_eq!(filled, plain, "fill_1r, {length} bytes");
                assert_eq!(state, plain_state, "the state after fill_1r");

                fill_4r(&mut plain_state, &mut plain);
                fill_4r_with(help, &mut state, &mut filled);
                assert_eq!(filled, plain, "fill_4r, {length} bytes");
                assert_eq!(state, plain_state, "the state after fill_4r");

                let input = made_up(length, seed + 1000);
                assert_eq!(hash_1r_with(help, &input), hash_1r(&input), "hash_1r");
            }
        }
        // With no help the tables are used, whatever the processor has.
        let mut state = [7u8; 64];
        let mut plain_state = state;
        let (mut plain, mut filled) = ([0u8; 128], [0u8; 128]);
        fill_1r(&mut plain_state, &mut plain);
        fill_1r_with(Help::none(), &mut state, &mut filled);
        assert_eq!(filled, plain);
    }

    #[test]
    #[should_panic(expected = "whole runs of 64")]
    fn bytes_that_are_not_whole_runs_of_64_are_refused_with_help_too() {
        let mut state = [0u8; 64];
        fill_1r_with(Help::found(), &mut state, &mut [0u8; 65]);
    }
}
