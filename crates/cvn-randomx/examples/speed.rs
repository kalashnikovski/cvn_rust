//! How long the engine takes, part by part, on this machine.
//!
//!   cargo run --release -p cvn-randomx --example speed
//!
//! It makes the memory for one key with CVN's settings, works out some
//! hashes, and then times the parts a hash is made of by themselves. The
//! last line it prints is a sum of every hash it worked out, so that two
//! builds can be seen to give the same answers.

use std::time::Instant;

use cvn_randomx::vm::{PROGRAM_COUNT, PROGRAM_ITERATIONS, SCRATCHPAD_SIZE};
use cvn_randomx::{Cache, Settings, aes};

/// How many hashes are timed.
const HASHES: usize = 20;

fn main() {
    let settings = Settings::cvn();
    let key = b"a key for measuring";

    let started = Instant::now();
    let cache = Cache::new(key, &settings).expect("the memory for the key");
    println!(
        "the memory for a key:        {:8.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );

    // One hash that is not timed, so that nothing met for the first time
    // is counted against the hashes that are.
    std::hint::black_box(cache.hash(b"not timed"));

    // Hashes, one after another.
    let mut sum = [0u8; 32];
    let started = Instant::now();
    for number in 0..HASHES {
        let input = format!("a block to check, number {number}");
        let hash = cache.hash(input.as_bytes());
        for (kept, byte) in sum.iter_mut().zip(hash) {
            *kept = kept.rotate_left(1) ^ byte;
        }
    }
    let each = started.elapsed().as_secs_f64() * 1000.0 / HASHES as f64;
    println!(
        "one hash:                    {each:8.1} ms   ({:.1} a second)",
        1000.0 / each
    );

    // The same hashes, worked out side by side, as many at once as the
    // engine takes.
    let inputs: Vec<String> = (0..HASHES)
        .map(|number| format!("a block to check, number {number}"))
        .collect();
    let inputs: Vec<&[u8]> = inputs.iter().map(|input| input.as_bytes()).collect();
    let started = Instant::now();
    let together = cache.hash_each(&inputs);
    let each = started.elapsed().as_secs_f64() * 1000.0 / HASHES as f64;
    println!(
        "one hash, eight side by side:{each:8.1} ms   ({:.1} a second)",
        1000.0 / each
    );
    // Four at once, which is how many proofs a node hands a core together.
    let started = Instant::now();
    for some in inputs.chunks(4) {
        std::hint::black_box(cache.hash_each(some));
    }
    let each = started.elapsed().as_secs_f64() * 1000.0 / HASHES as f64;
    println!(
        "one hash, four side by side: {each:8.1} ms   ({:.1} a second)",
        1000.0 / each
    );
    let mut sum_together = [0u8; 32];
    for hash in together {
        for (kept, byte) in sum_together.iter_mut().zip(hash) {
            *kept = kept.rotate_left(1) ^ byte;
        }
    }
    assert_eq!(
        sum, sum_together,
        "side by side the hashes are not the same"
    );

    // As a node downloading a chain works: every core works out hashes at
    // once, first one at a time and then four side by side, which is how
    // many proofs the node hands a core together. Every core has inputs
    // of its own, as every proof a node checks is another.
    let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let for_each_core: Vec<Vec<String>> = (0..threads)
        .map(|core| {
            (0..HASHES)
                .map(|number| format!("core {core}, a block to check, number {number}"))
                .collect()
        })
        .collect();
    for at_once in [1usize, 4] {
        let started = Instant::now();
        std::thread::scope(|scope| {
            for its_own in &for_each_core {
                scope.spawn(|| {
                    let inputs: Vec<&[u8]> = its_own.iter().map(|input| input.as_bytes()).collect();
                    for some in inputs.chunks(at_once) {
                        if at_once == 1 {
                            std::hint::black_box(cache.hash(some[0]));
                        } else {
                            std::hint::black_box(cache.hash_each(some));
                        }
                    }
                });
            }
        });
        let rate = (threads * HASHES) as f64 / started.elapsed().as_secs_f64();
        println!("{threads} cores, {at_once} at a time:        {rate:8.1} hashes a second");
    }

    // The items of the dataset one hash reads.
    let items = PROGRAM_COUNT * PROGRAM_ITERATIONS;
    let started = Instant::now();
    let mut mixed = 0u64;
    for round in 0..3u64 {
        for number in 0..items as u64 {
            let item = cache.dataset_item(number.wrapping_mul(0x9E37_79B9) ^ round);
            mixed ^= item[0];
        }
    }
    println!(
        "  its {items} dataset items:  {:8.1} ms",
        started.elapsed().as_secs_f64() * 1000.0 / 3.0
    );

    // Filling the scratchpad, and its fingerprint at the end.
    let mut scratchpad = vec![0u8; SCRATCHPAD_SIZE];
    let mut seed = [7u8; 64];
    let started = Instant::now();
    for _ in 0..10 {
        aes::fill_1r(&mut seed, &mut scratchpad);
    }
    println!(
        "  filling the scratchpad:    {:8.1} ms",
        started.elapsed().as_secs_f64() * 1000.0 / 10.0
    );
    let started = Instant::now();
    let mut print = [0u8; 64];
    for _ in 0..10 {
        print = aes::hash_1r(&scratchpad);
    }
    println!(
        "  its fingerprint:           {:8.1} ms",
        started.elapsed().as_secs_f64() * 1000.0 / 10.0
    );

    let hex: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    println!("sum of the hashes: {hex} {mixed:016x} {:02x}", print[0]);
}
