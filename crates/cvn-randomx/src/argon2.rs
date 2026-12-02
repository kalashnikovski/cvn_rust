//! The memory a key is turned into: Argon2d, version 1.3, one lane.
//!
//! RandomX uses Argon2 for its memory and not for its tag: the 256 MiB that
//! Argon2 fills are kept, and the last step, which would boil them down to a
//! short key, is left out. The length of that key is given as nought, which
//! ordinary Argon2 libraries refuse, so the filling is written out here.

use crate::blake::{blake2b_512, blake2b_512_of};

/// How many 64-bit words one block of memory holds (1,024 bytes).
pub const BLOCK_WORDS: usize = 128;
/// How many lanes the memory is filled in: one.
pub const LANES: u32 = 1;
/// Argon2 works through its memory in four parts on each pass.
const SYNC_POINTS: u32 = 4;
/// The version of Argon2: 1.3.
const VERSION: u32 = 0x13;
/// Argon2d.
const MODE: u32 = 0;

/// Argon2's own way of making a long hash from a short one: 1,024 bytes
/// from the bytes given, 32 at a time, each step the BLAKE2b hash of the
/// step before.
fn long_hash(input: &[u8]) -> [u8; 1024] {
    let mut out = [0u8; 1024];
    let mut step = blake2b_512_of(&[&1024u32.to_le_bytes(), input]);
    out[..32].copy_from_slice(&step[..32]);
    let mut written = 32;
    while out.len() - written > 64 {
        step = blake2b_512(&step);
        out[written..written + 32].copy_from_slice(&step[..32]);
        written += 32;
    }
    step = blake2b_512(&step);
    out[written..].copy_from_slice(&step);
    out
}

/// One quarter-round of Argon2's mixing: BLAKE2b's, with a multiplication
/// added to every sum.
fn mix(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize) {
    let low = |x: u64| x & 0xffff_ffff;
    v[a] = v[a]
        .wrapping_add(v[b])
        .wrapping_add(2u64.wrapping_mul(low(v[a])).wrapping_mul(low(v[b])));
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = v[c]
        .wrapping_add(v[d])
        .wrapping_add(2u64.wrapping_mul(low(v[c])).wrapping_mul(low(v[d])));
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = v[a]
        .wrapping_add(v[b])
        .wrapping_add(2u64.wrapping_mul(low(v[a])).wrapping_mul(low(v[b])));
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = v[c]
        .wrapping_add(v[d])
        .wrapping_add(2u64.wrapping_mul(low(v[c])).wrapping_mul(low(v[d])));
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

/// Mixes sixteen words: down the four columns, then along the diagonals.
fn permute(v: &mut [u64; 16]) {
    mix(v, 0, 4, 8, 12);
    mix(v, 1, 5, 9, 13);
    mix(v, 2, 6, 10, 14);
    mix(v, 3, 7, 11, 15);
    mix(v, 0, 5, 10, 15);
    mix(v, 1, 6, 11, 12);
    mix(v, 2, 7, 8, 13);
    mix(v, 3, 4, 9, 14);
}

/// Works two blocks into a third: the two are combined, mixed row by row
/// and then column by column, and the result is added (by exclusive-or) to
/// what the third block held.
fn compress(out: &mut [u64], first: &[u64; BLOCK_WORDS], second: &[u64; BLOCK_WORDS]) {
    let mut t = [0u64; BLOCK_WORDS];
    for i in 0..BLOCK_WORDS {
        t[i] = first[i] ^ second[i];
    }
    for row in 0..8 {
        let mut v: [u64; 16] = std::array::from_fn(|i| t[16 * row + i]);
        permute(&mut v);
        t[16 * row..16 * row + 16].copy_from_slice(&v);
    }
    for column in 0..8 {
        let place = |i: usize| 16 * (i / 2) + 2 * column + i % 2;
        let mut v: [u64; 16] = std::array::from_fn(|i| t[place(i)]);
        permute(&mut v);
        for (i, word) in v.iter().enumerate() {
            t[place(i)] = *word;
        }
    }
    for i in 0..BLOCK_WORDS {
        out[i] ^= first[i] ^ second[i] ^ t[i];
    }
}

/// Fills `memory_kib` blocks of 1,024 bytes from a key and a salt, in
/// `passes` passes, and returns them as 64-bit words: 128 to a block.
pub fn fill(key: &[u8], salt: &[u8], passes: u32, memory_kib: u32) -> Vec<u64> {
    let lanes = LANES;
    let length = |bytes: &[u8]| (bytes.len() as u32).to_le_bytes();
    let start = blake2b_512_of(&[
        &lanes.to_le_bytes(),
        &0u32.to_le_bytes(), // the length of the key that is never made
        &memory_kib.to_le_bytes(),
        &passes.to_le_bytes(),
        &VERSION.to_le_bytes(),
        &MODE.to_le_bytes(),
        &length(key),
        key,
        &length(salt),
        salt,
        &0u32.to_le_bytes(), // no secret
        &0u32.to_le_bytes(), // nothing else
    ]);

    let blocks = (memory_kib / SYNC_POINTS * SYNC_POINTS).max(2 * SYNC_POINTS);
    let lane_length = blocks;
    let segment = lane_length / SYNC_POINTS;
    let mut memory = vec![0u64; blocks as usize * BLOCK_WORDS];

    // The first two blocks come straight from the starting hash.
    for first in 0..2u32 {
        let mut seed = [0u8; 72];
        seed[..64].copy_from_slice(&start);
        seed[64..68].copy_from_slice(&first.to_le_bytes());
        // Bytes 68 to 71 name the lane, which is nought.
        let bytes = long_hash(&seed);
        let block = &mut memory[first as usize * BLOCK_WORDS..][..BLOCK_WORDS];
        for (word, raw) in block.iter_mut().zip(bytes.as_chunks::<8>().0) {
            *word = u64::from_le_bytes(*raw);
        }
    }

    let block_at = |memory: &[u64], index: u32| -> [u64; BLOCK_WORDS] {
        memory[index as usize * BLOCK_WORDS..][..BLOCK_WORDS]
            .try_into()
            .expect("a whole block")
    };
    for pass in 0..passes {
        for slice in 0..SYNC_POINTS {
            let mut index = if pass == 0 && slice == 0 { 2 } else { 0 };
            while index < segment {
                let offset = slice * segment + index;
                let previous = if offset == 0 {
                    lane_length - 1
                } else {
                    offset - 1
                };
                let earlier = block_at(&memory, previous);
                // Argon2d: where to look is read from the memory itself.
                let random = earlier[0];
                let (mut reach, start_at) = if pass == 0 {
                    (slice * segment + index, 0)
                } else {
                    (3 * segment + index, ((slice + 1) % SYNC_POINTS) * segment)
                };
                // The block just before is never the one looked back at.
                reach -= 1;
                let mut p = random & 0xffff_ffff;
                p = (p * p) >> 32;
                p = (p * u64::from(reach)) >> 32;
                let looked_at = ((u64::from(start_at) + u64::from(reach) - (p + 1))
                    % u64::from(lane_length)) as u32;
                let reference = block_at(&memory, looked_at);
                let out = &mut memory[offset as usize * BLOCK_WORDS..][..BLOCK_WORDS];
                compress(out, &earlier, &reference);
                index += 1;
            }
        }
    }
    memory
}
