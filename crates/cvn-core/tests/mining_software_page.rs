//! `MINING_SOFTWARE.md` tells authors of mining software how CVN's proof of
//! work is put together and gives them values to test against. The tests
//! here work those values out again with the Rust program's own functions.
//! If the page and the program disagreed, an author who followed the page
//! would build a miner whose every answer the network refuses.
//!
//! Translated from `node/mining_software_page_test.go` of the Go program,
//! which holds the same page to the Go program. Until 16 December 2026 the
//! page was the Go repository's and a copy of it was read from
//! `vectors/pages/`; since then the page is this repository's own, at its
//! top, and it is the page itself that is read.
//!
//! Five of that file's seven tests are here. The other two are about the
//! work server (the job a miner is sent, and the server's ports and limits),
//! which is not ported yet; they come with it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use cvn_core::difficulty::target_hex;
use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::network::Network;
use cvn_core::pow::{
    POW_BLOB_NONCE_OFFSET, POW_BLOB_SIZE, POW_NONCE_LIMIT, RandomX, checked_work_value,
    job_target_hex, pow_blob,
};

/// RandomX as the Rust program itself works it out, with the settings of CVN.
struct OwnRandomX(cvn_randomx::Verifier);

impl RandomX for OwnRandomX {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_published(key, input)
    }
}

fn own_random_x() -> OwnRandomX {
    OwnRandomX(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()))
}

fn mining_page() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../MINING_SOFTWARE.md");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace('\r', "")
}

/// The fenced block of the page that follows the marker
/// `<!-- values: NAME -->` (Go: `miningPageBlock`).
fn mining_page_block(name: &str) -> String {
    let page = mining_page();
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

/// Such a block as groups of lines, the groups set apart by empty lines. A
/// line is a name and a value, `per_line` times over (Go:
/// `miningPageValues`).
fn mining_page_values(name: &str, per_line: usize) -> Vec<HashMap<String, String>> {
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
            fields.len() == 2 * per_line,
            "block {name:?}: the line {line:?} does not hold {per_line} name and value pairs"
        );
        for pair in fields.chunks(2) {
            group.insert(pair[0].to_string(), pair[1].to_string());
        }
        if per_line > 1 {
            // One line is one group.
            groups.push(std::mem::take(&mut group));
        }
    }
    if !group.is_empty() {
        groups.push(group);
    }
    assert!(
        !groups.is_empty(),
        "block {name:?} of MINING_SOFTWARE.md is empty"
    );
    groups
}

fn page_number(text: &str) -> i64 {
    text.parse()
        .unwrap_or_else(|_| panic!("MINING_SOFTWARE.md: {text:?} is not a number"))
}

/// The work value of a blob under a key, both as hex, and the RandomX hash
/// it stands for: the same bytes in the opposite order (Go: `pageWork`).
fn page_work(engine: &OwnRandomX, key_hex: &str, blob_hex: &str) -> (String, String) {
    let key = decode_hex(key_hex).filter(|key| key.len() == 32);
    let blob = decode_hex(blob_hex).filter(|blob| blob.len() == POW_BLOB_SIZE);
    let (Some(key), Some(blob)) = (key, blob) else {
        panic!("MINING_SOFTWARE.md: a key must be 32 bytes of hex and a blob {POW_BLOB_SIZE}");
    };
    let work = checked_work_value(engine, &key, &blob).expect("no RandomX engine could be made");
    let mut raw = decode_hex(&work).expect("a work value is hex");
    raw.reverse();
    (work, hex_lower(&raw))
}

/// Go: `TestTheMiningSoftwarePageGivesTheKeyBlockTheProgramUses`.
#[test]
fn the_mining_software_page_gives_the_key_block_the_program_uses() {
    for network in [Network::devnet_as_go(), Network::cvn_testnet()] {
        let groups = mining_page_values("key heights", 2);
        assert!(
            groups.len() >= 6,
            "the page gives {} heights, expected at least 6",
            groups.len()
        );
        for group in &groups {
            let (height, want) = (
                page_number(&group["height"]),
                page_number(&group["key_block"]),
            );
            let got = network.pow_key_height(height);
            assert!(
                got == want,
                "{}: the page says the key for block {height} is block {want}; the program uses block {got}",
                network.name
            );
        }
        // The rule in words: 1,920 blocks between changes, and a key block
        // more than 100 blocks old.
        assert!(
            network.key_epoch_blocks == 1920 && network.key_lag_blocks == 100,
            "{}: the key changes every {} blocks and trails by {}; MINING_SOFTWARE.md says 1,920 and 100",
            network.name,
            network.key_epoch_blocks,
            network.key_lag_blocks
        );
    }
}

/// Go: `TestTheMiningSoftwarePageBuildsTheBlobTheProgramHashes`.
#[test]
fn the_mining_software_page_builds_the_blob_the_program_hashes() {
    assert_eq!(
        (POW_BLOB_SIZE, POW_BLOB_NONCE_OFFSET),
        (43, 39),
        "the size of the blob and the place of its nonce; MINING_SOFTWARE.md says 43 and 39"
    );
    let groups = mining_page_values("blobs", 1);
    assert!(
        groups.len() >= 4,
        "the page gives {} blobs, expected at least 4",
        groups.len()
    );
    for group in &groups {
        let nonce = page_number(&group["nonce"]);
        assert!(
            (0..POW_NONCE_LIMIT).contains(&nonce),
            "the page gives a nonce outside four bytes: {nonce}"
        );
        let blob = pow_blob(&group["identifier"], nonce as u32);
        let made = blob.map(|blob| hex_lower(&blob)).unwrap_or_default();
        assert!(
            made == group["blob"],
            "identifier {}, nonce {nonce}: the page says the blob is {}; the program makes {made}",
            group["identifier"],
            group["blob"]
        );
    }
}

/// Go: `TestTheMiningSoftwarePageGivesTheTargetsTheProgramUses`.
#[test]
fn the_mining_software_page_gives_the_targets_the_program_uses() {
    let groups = mining_page_values("targets", 1);
    assert!(
        groups.len() >= 4,
        "the page gives {} targets, expected at least 4",
        groups.len()
    );
    for group in &groups {
        let difficulty = page_number(&group["difficulty"]);
        let got = target_hex(difficulty);
        assert!(
            got == group["target"],
            "difficulty {difficulty}: the page says the target is {}; the program uses {got}",
            group["target"]
        );
        let got = job_target_hex(difficulty);
        assert!(
            got == group["job_target"],
            "difficulty {difficulty}: the page says a job's target is {}; the work server sends {got}",
            group["job_target"]
        );
    }
}

/// Go: `TestTheMiningSoftwarePageGivesTheHashesTheProgramWorksOut`.
#[test]
fn the_mining_software_page_gives_the_hashes_the_program_works_out() {
    let engine = own_random_x();
    let groups = mining_page_values("proofs", 1);
    assert!(
        groups.len() >= 4,
        "the page gives {} hashes of blobs, expected at least 4",
        groups.len()
    );
    let mut keys = HashSet::new();
    for group in &groups {
        keys.insert(group["key"].clone());
        let (work, hash) = page_work(&engine, &group["key"], &group["blob"]);
        assert!(
            work == group["work"] && hash == group["hash"],
            "key {}, blob {}:\n  the page says hash {}, work {}\n  the program gives hash {hash}, work {work}",
            group["key"],
            group["blob"],
            group["hash"],
            group["work"]
        );
    }
    assert!(
        keys.len() >= 2,
        "the page should give hashes under at least two keys, so that a miner that ignores the key is caught"
    );
}

/// Go: `TestTheWorkedJobOnTheMiningSoftwarePageIsJudgedAsThePageSays`.
#[test]
fn the_worked_job_on_the_mining_software_page_is_judged_as_the_page_says() {
    let engine = own_random_x();
    let groups = mining_page_values("worked", 1);
    let (mut saw_good, mut saw_bad) = (false, false);
    for group in &groups {
        let difficulty = page_number(&group["difficulty"]);
        let nonce = page_number(&group["nonce"]);
        let blob = pow_blob(&group["identifier"], nonce as u32)
            .filter(|blob| hex_lower(blob) == group["blob"])
            .unwrap_or_else(|| {
                panic!("nonce {nonce}: the page's blob is not the one the program makes")
            });
        // What a miner hands in: the four nonce bytes as they sit in the blob.
        let handed_in = hex_lower(&blob[POW_BLOB_NONCE_OFFSET..]);
        assert!(
            handed_in == group["submitted"],
            "nonce {nonce} is handed in as {handed_in}; the page says {}",
            group["submitted"]
        );
        let (work, hash) = page_work(&engine, &group["key"], &group["blob"]);
        assert!(
            work == group["work"] && hash == group["hash"],
            "nonce {nonce}: the page says hash {}, work {}; the program gives hash {hash}, work {work}",
            group["hash"],
            group["work"]
        );
        let target = target_hex(difficulty);
        assert!(
            target == group["target"],
            "difficulty {difficulty}: the page says the target is {}; the program uses {target}",
            group["target"]
        );
        // The comparison the node makes.
        let good = work <= target;
        let said = group["good"].as_str();
        assert!(
            (said == "yes" || said == "no") && (said == "yes") == good,
            "nonce {nonce}: the page says good={said}; the program's check says {good}"
        );
        if good {
            saw_good = true;
            // The page says this is the first nonce that meets the target.
            for earlier in 0..nonce {
                let earlier_blob = pow_blob(&group["identifier"], earlier as u32).expect("a blob");
                let (earlier_work, _) =
                    page_work(&engine, &group["key"], &hex_lower(&earlier_blob));
                assert!(
                    earlier_work > target,
                    "the page says nonce {nonce} is the first that meets the target; nonce {earlier} does"
                );
            }
        } else {
            saw_bad = true;
        }
    }
    assert!(
        saw_good && saw_bad,
        "the page should show one nonce that meets the target and one that does not"
    );
}
