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
