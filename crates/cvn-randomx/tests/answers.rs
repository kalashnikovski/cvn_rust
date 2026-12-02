//! The engine is put to the answers the Go program's engine wrote down.
//!
//! `vectors/randomx_cvn.json` and `vectors/randomx_reference.json` hold what
//! the Go engine works out at each stage of a hash, with CVN's settings and
//! with RandomX's published ones. Every stage is compared here, so that a
//! difference shows where it arises and not only in the final hash.

use std::path::PathBuf;

use cvn_randomx::float::{self, Rounding};
use cvn_randomx::{Cache, Settings, Vm, aes};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn answers(file: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vectors")
        .join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("{name} is not a text in {value}"))
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name]
        .as_array()
        .unwrap_or_else(|| panic!("{name} is not a list in {value}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "an odd number of hex digits: {text}"
    );
    (0..text.len())
        .step_by(2)
        .map(|at| {
            u8::from_str_radix(&text[at..at + 2], 16).unwrap_or_else(|_| panic!("not hex: {text}"))
        })
        .collect()
}

/// A 64-bit word as the answer files write it: sixteen hex digits, highest
/// first.
fn word(value: u64) -> String {
    format!("{value:016x}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Every answer that differs, gathered so that one run shows them all.
#[derive(Default)]
struct Differences {
    compared: usize,
    found: Vec<String>,
}

impl Differences {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, at: &str, what: &str, rust: T, go: T) {
        self.compared += 1;
        if rust != go && self.found.len() < 25 {
            self.found.push(format!(
                "{at}: {what}\n      rust: {rust:?}\n        go: {go:?}"
            ));
        }
    }

    fn finish(self, what: &str) {
        println!(
            "{what}: {} answers compared, {} differ",
            self.compared,
            self.found.len()
        );
        assert!(self.compared > 0, "{what}: there was nothing to compare");
        assert!(
            self.found.is_empty(),
            "{what}: answers differ (the first {} are shown)\n  {}",
            self.found.len(),
            self.found.join("\n  ")
        );
    }
}

#[test]
fn the_aes_routines_give_the_go_engines_bytes() {
    let file = answers("randomx_cvn.json");
    let go = &file["aes"];
    let mut differences = Differences::default();
    let start: [u8; 64] = unhex(text(go, "state")).try_into().expect("64 bytes");

    let mut state = start;
    let mut filled = vec![0u8; 128];
    aes::fill_1r(&mut state, &mut filled);
    differences.check(
        "aes",
        "one round for every 64 bytes",
        hex(&filled),
        text(go, "fill_1r_128_bytes").to_string(),
    );
    differences.check(
        "aes",
        "the state left behind",
        hex(&state),
        text(go, "state_after_fill_1r").to_string(),
    );

    let mut state = start;
    aes::fill_4r(&mut state, &mut filled);
    differences.check(
        "aes",
        "four rounds for every 64 bytes",
        hex(&filled),
        text(go, "fill_4r_128_bytes").to_string(),
    );

    differences.check(
        "aes",
        "the fingerprint of a run of bytes",
        hex(&aes::hash_1r(&unhex(text(go, "hash_input")))),
        text(go, "hash_1r").to_string(),
    );
    differences.finish("the AES routines");
}

/// The Go program worked these out with the processor itself set to each
/// rounding mode. Here they are worked out without that switch.
#[test]
fn arithmetic_rounds_as_a_processor_set_to_each_mode_does() {
    let file = answers("randomx_cvn.json");
    let go = file["arithmetic"]
        .as_object()
        .expect("the arithmetic answers");
    let mut differences = Differences::default();
    let bits = |value: &Value| {
        u64::from_str_radix(value.as_str().expect("a word"), 16).expect("sixteen hex digits")
    };
    for (name, cases) in go {
        let (operation, mode) = name.split_once('_').expect("an operation and a mode");
        let mode = Rounding::from_bits(mode.parse().expect("a mode"));
        for case in cases.as_array().expect("a list of cases") {
            let a = f64::from_bits(bits(&case[0]));
            let (result, want) = if operation == "sqrt" {
                (float::sqrt(a, mode), bits(&case[1]))
            } else {
                let b = f64::from_bits(bits(&case[1]));
                let result = match operation {
                    "add" => float::add(a, b, mode),
                    "sub" => float::sub(a, b, mode),
                    "mul" => float::mul(a, b, mode),
                    "div" => float::div(a, b, mode),
                    other => panic!("{other} is not an operation"),
                };
                (result, bits(&case[2]))
            };
            differences.check(
                &format!("{name} of {case}"),
                "the result",
                word(result.to_bits()),
                word(want),
            );
        }
    }
    differences.finish("arithmetic in the four rounding modes");
}

/// Goes through one answer file: for each key the memory, the programs and
/// items of the dataset, and for each input every step of its hash.
fn go_through(file: &str, settings: Settings, what: &str) {
    let file = answers(file);
    assert_eq!(
        hex(&settings.argon_salt),
        text(&file, "argon_salt_hex"),
        "the file was made with another salt"
    );
    assert_eq!(
        settings.dataset_extra_size,
        file["dataset_extra_size"].as_u64().expect("a size"),
        "the file was made with another dataset size"
    );
    assert_eq!(
        settings.dataset_item_count().to_string(),
        text(&file, "dataset_item_count"),
        "the dataset holds another number of items"
    );
    let mut differences = Differences::default();
    for go in list(&file, "caches") {
        let key = unhex(text(go, "key_hex"));
        let at = format!("key {}", text(go, "key_hex"));
        let cache = Cache::new(&key, &settings).expect("the cache can be made");

        let mut hasher = Sha256::new();
        for value in cache.memory() {
            hasher.update(value.to_le_bytes());
        }
        differences.check(
            &at,
            "a digest of the whole memory",
            hex(&hasher.finalize()),
            text(go, "memory_sha256").to_string(),
        );
        let words =
            |values: &[u64]| -> Vec<String> { values.iter().map(|value| word(*value)).collect() };
        let go_words = |value: &Value, name: &str| -> Vec<String> {
            list(value, name)
                .iter()
                .map(|word| word.as_str().expect("a word").to_string())
                .collect()
        };
        differences.check(
            &at,
            "the first words of the memory",
            words(&cache.memory()[..4]),
            go_words(go, "first_words"),
        );
        differences.check(
            &at,
            "the first words of the second block",
            words(&cache.memory()[128..132]),
            go_words(go, "second_block_first_words"),
        );
        differences.check(
            &at,
            "the last word of the memory",
            word(*cache.memory().last().expect("the memory is not empty")),
            text(go, "last_word").to_string(),
        );

        let go_programs = list(go, "programs");
        differences.check(
            &at,
            "how many programs",
            cache.programs().len(),
            go_programs.len(),
        );
        for (number, (program, go_program)) in cache.programs().iter().zip(go_programs).enumerate()
        {
            let at = format!("{at}, program {number}");
            differences.check(
                &at,
                "the register that says where to look",
                u64::from(program.address_register),
                go_program["address_register"].as_u64().expect("a register"),
            );
            let go_instructions = list(go_program, "instructions");
            differences.check(
                &at,
                "how many instructions",
                program.instructions.len(),
                go_instructions.len(),
            );
            for (place, (ins, go_ins)) in
                program.instructions.iter().zip(go_instructions).enumerate()
            {
                let number = |name: &str| go_ins[name].as_u64().expect("a number");
                differences.check(
                    &format!("{at}, instruction {place}"),
                    "the instruction",
                    (
                        u64::from(ins.opcode as u8),
                        u64::from(ins.dst),
                        u64::from(ins.src),
                        u64::from(ins.imm32),
                        word(ins.imm64),
                    ),
                    (
                        number("opcode"),
                        number("dst"),
                        number("src"),
                        number("imm32"),
                        text(go_ins, "imm64").to_string(),
                    ),
                );
            }
        }

        for item in list(go, "items") {
            let number: u64 = text(item, "number").parse().expect("an item's number");
            differences.check(
                &at,
                &format!("item {number} of the dataset"),
                words(&cache.dataset_item(number)),
                go_words(item, "words"),
            );
        }

        for go_hash in list(&file, "hashes")
            .iter()
            .filter(|hash| text(hash, "key_hex") == text(go, "key_hex"))
        {
            let input = unhex(text(go_hash, "input_hex"));
            let at = format!("{at}, input {}", text(go_hash, "input_hex"));
            let mut vm = Vm::new(&cache);
            vm.begin(&input);
            differences.check(
                &at,
                "the scratchpad as first filled",
                sha256_hex(vm.scratchpad()),
                text(go_hash, "scratchpad_sha256_at_start").to_string(),
            );
            differences.check(
                &at,
                "the seed after the scratchpad is filled",
                hex(vm.seed()),
                text(go_hash, "seed_after_scratchpad").to_string(),
            );
            for (number, after) in list(go_hash, "after_program").iter().enumerate() {
                let at = format!("{at}, after program {number}");
                vm.run_program();
                differences.check(
                    &at,
                    "the bytes the program was made from",
                    sha256_hex(vm.program_bytes()),
                    text(after, "program_bytes_sha256").to_string(),
                );
                differences.check(
                    &at,
                    "the registers",
                    hex(&vm.register_bytes()),
                    text(after, "registers").to_string(),
                );
                differences.check(
                    &at,
                    "the rounding mode",
                    u64::from(vm.rounding_mode()),
                    after["rounding_mode"].as_u64().expect("a mode"),
                );
                differences.check(
                    &at,
                    "the scratchpad",
                    sha256_hex(vm.scratchpad()),
                    text(after, "scratchpad_sha256").to_string(),
                );
            }
            let hash = vm.finish();
            differences.check(
                &at,
                "the fingerprint of the scratchpad",
                hex(vm.seed()),
                text(go_hash, "scratchpad_hash").to_string(),
            );
            differences.check(
                &at,
                "the hash",
                hex(&hash),
                text(go_hash, "hash").to_string(),
            );
            differences.check(
                &at,
                "the hash worked out in one go",
                hex(&cache.hash(&input)),
                text(go_hash, "hash").to_string(),
            );
        }
    }
    differences.finish(what);
}

#[test]
fn every_stage_of_a_hash_is_the_go_engines_with_cvns_settings() {
    go_through(
        "randomx_cvn.json",
        Settings::cvn(),
        "RandomX with CVN's settings",
    );
}

#[test]
fn every_stage_of_a_hash_is_the_go_engines_with_the_published_settings() {
    go_through(
        "randomx_reference.json",
        Settings::published(),
        "RandomX with the published settings",
    );
}

/// A search, not a test: it looks for a key whose programs show the two
/// places where the Go program's RandomX is not published RandomX (numbers
/// 25 and 26 in `PARITY.md`). It makes the eight programs for one key after
/// another, without the memory, and prints every key that draws nought or a
/// power of two as the divisor of a reciprocal, and the longest program met.
///
/// It runs only when asked for. How many keys it tries is set by
/// `CVN_RANDOMX_SEARCH_KEYS` (20,000 if not set):
///
///     cargo test -p cvn-randomx --test answers a_search -- --ignored --nocapture
#[test]
#[ignore = "a search for a key that shows a difference from published RandomX"]
fn a_search_for_a_key_where_the_go_engine_is_not_published_randomx() {
    use cvn_randomx::blake::Generator;
    use cvn_randomx::superscalar::{Opcode, Program, ProgramError};

    let keys: u64 = std::env::var("CVN_RANDOMX_SEARCH_KEYS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(20_000);
    let threads = std::thread::available_parallelism()
        .map_or(1, |cores| (cores.get() / 2).clamp(1, 8)) as u64;
    let started = std::time::Instant::now();
    let found: Vec<(Vec<String>, usize)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                scope.spawn(move || {
                    let mut lines = Vec::new();
                    let mut longest = 0usize;
                    for number in (worker..keys).step_by(threads as usize) {
                        let key = format!("CVN search for a key, number {number}");
                        let mut generator = Generator::new(key.as_bytes(), 0);
                        for program in 0..8 {
                            match Program::generate(&mut generator) {
                                Ok(made) => {
                                    longest = longest.max(made.instructions.len());
                                    if made.instructions.len() >= 512 {
                                        lines.push(format!(
                                            "key {key:?}: program {program} has {} instructions, where published RandomX stops at 512",
                                            made.instructions.len()
                                        ));
                                    }
                                    for (place, ins) in made.instructions.iter().enumerate() {
                                        if ins.opcode == Opcode::ImulRcp && ins.imm32.is_power_of_two() {
                                            lines.push(format!(
                                                "key {key:?}: program {program}, instruction {place} multiplies by the reciprocal of {}",
                                                ins.imm32
                                            ));
                                        }
                                    }
                                }
                                Err(ProgramError::DivisorOfNought) => {
                                    lines.push(format!("key {key:?}: program {program} draws a divisor of nought"));
                                    break;
                                }
                            }
                        }
                    }
                    (lines, longest)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().expect("a searching thread"))
            .collect()
    });
    let longest = found.iter().map(|(_, longest)| *longest).max().unwrap_or(0);
    let mut lines: Vec<String> = found.into_iter().flat_map(|(lines, _)| lines).collect();
    lines.sort();
    println!(
        "{keys} keys tried in {:.0?}; the longest program has {longest} instructions; {} keys found",
        started.elapsed(),
        lines.len()
    );
    for line in &lines {
        println!("{line}");
    }
}

/// RandomX's official test values, from the test suite of the reference
/// implementation. Passing these shows this engine is RandomX.
#[test]
fn the_official_randomx_test_values_come_out() {
    let cases: [(&str, &[u8], &str); 5] = [
        (
            "test key 000",
            b"This is a test",
            "639183aae1bf4c9a35884cb46b09cad9175f04efd7684e7262a0ac1c2f0b4e3f",
        ),
        (
            "test key 000",
            b"Lorem ipsum dolor sit amet",
            "300a0adb47603dedb42228ccb2b211104f4da45af709cd7547cd049e9489c969",
        ),
        (
            "test key 000",
            b"sed do eiusmod tempor incididunt ut labore et dolore magna aliqua",
            "c36d4ed4191e617309867ed66a443be4075014e2b061bcdaf9ce7b721d2b77a8",
        ),
        (
            "test key 001",
            b"sed do eiusmod tempor incididunt ut labore et dolore magna aliqua",
            "e9ff4503201c0c2cca26d285c93ae883f9b1d30c9eb240b820756f2d5a7905fc",
        ),
        (
            "test key 001",
            &[],
            "c56414121acda1713c2f2a819d8ae38aed7c80c35c2a769298d34f03833cd5f1",
        ),
    ];
    // The fifth input is the bytes of a block header, given as hex.
    let header = unhex(
        "0b0b98bea7e805e0010a2126d287a2a0cc833d312cb786385a7c2f9de69d25537f584a9bc9977b00000000666fd8753bf61a8631f12984e3fd44f4014eca629276817b56f32e9b68bd82f416",
    );
    let mut cache: Option<(&str, Cache)> = None;
    for (number, (key, input, want)) in cases.into_iter().enumerate() {
        if cache.as_ref().is_none_or(|(held, _)| *held != key) {
            let made =
                Cache::new(key.as_bytes(), &Settings::published()).expect("the cache can be made");
            cache = Some((key, made));
        }
        let (_, cache) = cache.as_ref().expect("a cache was just made");
        let input = if number == 4 {
            header.as_slice()
        } else {
            input
        };
        assert_eq!(
            hex(&cache.hash(input)),
            want,
            "key {key:?}, input {}: the hash is not RandomX's",
            hex(input)
        );
    }
}
