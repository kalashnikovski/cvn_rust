//! `MINING_SOFTWARE.md` gives authors of mining software five hashes to test
//! an engine against, each under CVN's settings and under RandomX's
//! published ones, and states the settings themselves. The tests here work
//! the hashes out again with this engine and look for the settings on the
//! page.
//!
//! Translated from `internal/randomx/mining_software_page_test.go` of the Go
//! program. The Go engine is built with one pair of settings or the other,
//! so its test checks one of the two hashes in each build. This engine takes
//! its settings as a value, so both are checked in one run. The page read
//! here is this repository's own (until 16 December 2026, a copy of the Go
//! repository's in `vectors/pages/`).

use std::collections::HashMap;
use std::path::PathBuf;

use cvn_randomx::{DATASET_BASE_SIZE, Settings, Verifier, argon2, cache, superscalar, vm};

fn mining_page() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../MINING_SOFTWARE.md");
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The fenced block of the page that follows the marker
/// `<!-- values: NAME -->` (Go: `miningPageBlock`).
fn mining_page_block(name: &str) -> String {
    let page = mining_page().replace('\r', "");
    let marker = format!("<!-- values: {name} -->");
    let at = page
        .find(&marker)
        .unwrap_or_else(|| panic!("MINING_SOFTWARE.md has no block marked {marker:?}"));
    let rest = &page[at + marker.len()..];
    let open = rest
        .find("```")
        .unwrap_or_else(|| panic!("no fenced block follows {marker:?}"));
    let rest = &rest[open..];
    let rest = &rest[rest.find('\n').map_or(rest.len(), |line_end| line_end + 1)..];
    let end = rest
        .find("```")
        .unwrap_or_else(|| panic!("the block after {marker:?} is not closed"));
    rest[..end].to_string()
}

/// Such a block as groups of lines, each line a name and a value, the groups
/// set apart by empty lines (Go: `miningPageValues`).
fn mining_page_values(name: &str) -> Vec<HashMap<String, String>> {
    let mut groups = Vec::new();
    let mut group: HashMap<String, String> = HashMap::new();
    for line in mining_page_block(name).split('\n') {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.is_empty() {
            if !group.is_empty() {
                groups.push(std::mem::take(&mut group));
            }
            continue;
        }
        assert!(
            fields.len() == 2,
            "block {name:?}: the line {line:?} is not a name and a value"
        );
        group.insert(fields[0].to_string(), fields[1].to_string());
    }
    if !group.is_empty() {
        groups.push(group);
    }
    groups
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

/// A number with a comma before every three digits (Go: `withCommas`).
fn with_commas(number: u64) -> String {
    let mut digits = number.to_string();
    let mut at = digits.len();
    while at > 3 {
        at -= 3;
        digits.insert(at, ',');
    }
    digits
}

/// Go: `TestTheMiningSoftwarePageGivesTheHashesThisEngineGives`.
#[test]
fn the_mining_software_page_gives_the_hashes_this_engine_gives() {
    let groups = mining_page_values("engine");
    assert!(
        groups.len() >= 5,
        "the page gives {} engine values, expected at least 5",
        groups.len()
    );
    for (column, settings) in [
        ("cvn", Settings::cvn()),
        ("standard", Settings::published()),
    ] {
        let engine = Verifier::new(settings);
        for (place, group) in groups.iter().enumerate() {
            let number = place + 1;
            let key = unhex(&group["key"]).filter(|key| !key.is_empty());
            let input = unhex(&group["input"]).filter(|input| !input.is_empty());
            let (Some(key), Some(input)) = (key, input) else {
                panic!("engine value {number}: the key or the input is not hex");
            };
            assert!(
                group["cvn"].len() == 64 && group["standard"].len() == 64,
                "engine value {number}: it must give both hashes, each 64 hex digits"
            );
            assert!(
                group["cvn"] != group["standard"],
                "engine value {number}: the page gives the same hash for CVN as for published RandomX"
            );
            let got = engine
                .hash(&key, &input)
                .map(|hash| hex(&hash))
                .expect("an engine for the key");
            assert!(
                got == group[column],
                "engine value {number} ({column}): the page says {}, this engine gives {got}",
                group[column]
            );
        }
    }
}

/// Go: `TestTheMiningSoftwarePageStatesTheSettingsThisEngineIsBuiltWith`.
#[test]
fn the_mining_software_page_states_the_settings_this_engine_is_built_with() {
    let page = mining_page();
    let settings = Settings::cvn();
    for (what, text) in [
        (
            "the salt, as hex",
            format!("`{}`", hex(&settings.argon_salt)),
        ),
        (
            "the extra size of the dataset",
            with_commas(settings.dataset_extra_size),
        ),
        (
            "the number of items in a dataset",
            with_commas(settings.dataset_item_count()),
        ),
    ] {
        assert!(
            page.contains(&text),
            "MINING_SOFTWARE.md does not state {what} of this engine: {text}"
        );
    }
    for (name, value) in [
        ("RANDOMX_ARGON_MEMORY", u64::from(cache::MEMORY_KIB)),
        ("RANDOMX_ARGON_ITERATIONS", u64::from(cache::PASSES)),
        ("RANDOMX_ARGON_LANES", u64::from(argon2::LANES)),
        ("RANDOMX_CACHE_ACCESSES", cache::CACHE_ACCESSES as u64),
        ("RANDOMX_SUPERSCALAR_LATENCY", superscalar::LATENCY as u64),
        ("RANDOMX_DATASET_BASE_SIZE", DATASET_BASE_SIZE),
        ("RANDOMX_PROGRAM_SIZE", vm::PROGRAM_SIZE as u64),
        ("RANDOMX_PROGRAM_ITERATIONS", vm::PROGRAM_ITERATIONS as u64),
        ("RANDOMX_PROGRAM_COUNT", vm::PROGRAM_COUNT as u64),
    ] {
        let row = format!("| `{name}` | {} |", with_commas(value));
        assert!(
            page.contains(&row),
            "MINING_SOFTWARE.md does not have the row {row:?}"
        );
    }
}
