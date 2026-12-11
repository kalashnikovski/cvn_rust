//! The small chain and the copied development chain are gone through block by block.
//!
//! `vectors/small_chain.json` holds a hundred blocks the Go program judged
//! sound and stored, with everything the rules keep after each one, and
//! blocks it refused. `vectors/devnet_chain/` holds the development
//! network's own blocks and the Go program's account of them. Here the Rust
//! code goes through the same blocks and must reach the same figures.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use cvn_core::block::pow_commitment;
use cvn_core::chain::{Chain, StoreError, Verdict, no_chain_could_hold, peer_chain_is_better};
use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::network::{Anchor, Economics, Network, PowAlgorithm, PowEra};
use cvn_core::pow::{RandomX, pow_blob};
use cvn_core::transfer::Coin;
use cvn_core::wire::{Block, decode_block_batch_from_peer, decode_block_from_peer};
use num_bigint::BigUint;
use serde_json::Value;

fn vectors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors")
}

fn read_json(path: &PathBuf) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("{name} is not a text in {value}"))
}

fn whole(value: &Value, name: &str) -> i64 {
    value[name]
        .as_i64()
        .unwrap_or_else(|| panic!("{name} is not a whole number in {value}"))
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name]
        .as_array()
        .unwrap_or_else(|| panic!("{name} is not a list in {value}"))
}

fn economics(figures: &Value) -> Economics {
    Economics {
        block_seconds: whole(figures, "block_seconds"),
        epoch_blocks: whole(figures, "epoch_blocks"),
        emission_epochs: whole(figures, "emission_epochs"),
        initial_reward_units: whole(figures, "initial_reward_units"),
        sweep_interval_blocks: whole(figures, "sweep_interval_blocks"),
        sweep_divisor: whole(figures, "sweep_divisor"),
        vault_payout_blocks: whole(figures, "vault_payout_blocks"),
        min_output_units: whole(figures, "min_output_units"),
        reorg_limit_blocks: whole(figures, "reorg_limit_blocks"),
    }
}

/// No RandomX at all. A chain mined with SHA-256 never asks for one.
struct NoRandomX;

impl RandomX for NoRandomX {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        None
    }
}

/// RandomX as the Rust program itself works it out, with the settings of CVN.
struct OwnRandomX(cvn_randomx::Verifier);

impl OwnRandomX {
    fn new() -> Self {
        OwnRandomX(cvn_randomx::Verifier::new(cvn_randomx::Settings::cvn()))
    }
}

impl RandomX for OwnRandomX {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_published(key, input)
    }
}

/// Works out, with the RandomX of the Rust program itself, the hash every
/// one of these blocks is checked by, and returns them as a list to answer
/// from. The blocks are shared out among several threads, since one hash
/// takes tens of milliseconds; what is worked out is the same as one at a
/// time.
fn work_out_proofs(
    network: &Network,
    genesis_hash: &str,
    blocks: &[Block],
    other_blocks: &[Block],
) -> WrittenDownHashes {
    // Where to find the identifier of a key block: among the blocks to
    // hash, or among the others given.
    let hash_at: HashMap<i64, &str> = blocks
        .iter()
        .chain(other_blocks)
        .map(|block| (block.height, block.hash.as_str()))
        .chain([(0, genesis_hash)])
        .collect();
    // The blobs to hash, under the key each block is mined with.
    let mut by_key: BTreeMap<Vec<u8>, Vec<Vec<u8>>> = BTreeMap::new();
    for block in blocks {
        if network.pow_algorithm_at(block.height) != PowAlgorithm::RandomX {
            continue;
        }
        let key_block = hash_at
            .get(&network.pow_key_height(block.height))
            .expect("the key block is among the blocks");
        let key = decode_hex(key_block).expect("an identifier is hex");
        let blob = u32::try_from(block.nonce)
            .ok()
            .and_then(|nonce| pow_blob(&pow_commitment(network, block), nonce))
            .expect("a stored block has a nonce of four bytes");
        by_key.entry(key).or_default().push(blob.to_vec());
    }
    let threads =
        std::thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).clamp(1, 8));
    let mut worked_out = HashMap::new();
    for (key, blobs) in by_key {
        let cache = cvn_randomx::Cache::new(&key, &cvn_randomx::Settings::cvn())
            .expect("the memory for a key");
        let share = blobs.len().div_ceil(threads).max(1);
        let hashed: Vec<(Vec<u8>, [u8; 32])> = std::thread::scope(|scope| {
            let workers: Vec<_> = blobs
                .chunks(share)
                .map(|chunk| {
                    let cache = &cache;
                    scope.spawn(move || {
                        let mut vm = cvn_randomx::Vm::new(cache);
                        chunk
                            .iter()
                            .map(|blob| (blob.clone(), vm.hash(blob)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().expect("a hashing thread"))
                .collect()
        });
        for (blob, hash) in hashed {
            worked_out.insert((key.clone(), blob), hash);
        }
    }
    WrittenDownHashes(worked_out)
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
        if rust != go && self.found.len() < 40 {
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

/// Compares everything the rules keep with what the Go program wrote down.
fn check_totals(differences: &mut Differences, at: &str, chain: &Chain, go: &Value) {
    differences.check(at, "height", chain.height(), whole(go, "height"));
    differences.check(
        at,
        "newest block",
        chain.tip().hash.as_str(),
        text(go, "tip_hash"),
    );
    differences.check(
        at,
        "total work",
        chain.total_work().to_string(),
        text(go, "total_work").to_string(),
    );
    differences.check(at, "vault", chain.vault_units(), whole(go, "vault_units"));
    differences.check(
        at,
        "set aside",
        chain.set_aside_units(),
        whole(go, "set_aside_units"),
    );
    let balances: BTreeMap<String, i64> = go["balances"]
        .as_object()
        .expect("balances")
        .iter()
        .map(|(address, units)| (address.clone(), units.as_i64().expect("units")))
        .collect();
    differences.check(at, "balances", chain.balances(), balances);
    differences.check(
        at,
        "number of coins",
        chain.coins().count() as i64,
        whole(go, "coin_count"),
    );
    differences.check(
        at,
        "digest of the coins",
        chain.coin_set_digest(),
        text(go, "coin_set_digest").to_string(),
    );
    for probe in list(go, "next_difficulty") {
        let seconds = whole(probe, "seconds_after");
        let next = chain.next_difficulty(chain.tip().timestamp + seconds);
        differences.check(
            at,
            &format!("difficulty of a block {seconds} s later"),
            next,
            whole(probe, "difficulty"),
        );
    }
}

fn coin_from(go: &Value) -> (String, Coin) {
    let coin = Coin {
        amount: cvn_core::amount::Amount::from_units(whole(go, "amount_units")),
        recipient: text(go, "recipient").to_string(),
        age: whole(go, "age"),
        held_units: whole(go, "held_units"),
    };
    (text(go, "key").to_string(), coin)
}

/// Compares what one block did to the coins with what the Go program wrote
/// down: the coins it made or changed, and the ones it took away.
fn check_coin_changes(
    differences: &mut Differences,
    at: &str,
    before: &BTreeMap<String, Coin>,
    chain: &Chain,
    go: &Value,
) {
    let after: BTreeMap<String, Coin> = chain
        .coins()
        .map(|(key, coin)| (key.clone(), coin.clone()))
        .collect();
    let written: BTreeMap<String, Coin> = after
        .iter()
        .filter(|(key, coin)| before.get(*key) != Some(coin))
        .map(|(key, coin)| (key.clone(), coin.clone()))
        .collect();
    let removed: Vec<String> = before
        .keys()
        .filter(|key| !after.contains_key(*key))
        .cloned()
        .collect();
    differences.check(
        at,
        "coins made or changed",
        written,
        list(go, "coins_written").iter().map(coin_from).collect(),
    );
    let go_removed: Vec<String> = list(go, "coins_removed")
        .iter()
        .map(|key| key.as_str().expect("a key").to_string())
        .collect();
    differences.check(at, "coins taken away", removed, go_removed);
}

fn verdict_name(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Sound => "sound",
        Verdict::BreaksARule => "breaks_a_rule",
        Verdict::OwnDamage => "own_damage",
        Verdict::NotJudged => "not_judged",
    }
}

/// The network a written-down chain was made on, from the settings the Go
/// program wrote beside it.
fn network_from(settings: &Value) -> Network {
    let algorithm = match text(settings, "proof_of_work") {
        "sha256" => PowAlgorithm::Sha256,
        "randomx" => PowAlgorithm::RandomX,
        other => panic!("{other} is not a mining algorithm"),
    };
    let devnet = Network::devnet_as_go();
    let setting_or =
        |name: &str, usual: i64| settings.get(name).and_then(Value::as_i64).unwrap_or(usual);
    let mut network = Network {
        key_epoch_blocks: setting_or("key_epoch_blocks", devnet.key_epoch_blocks),
        key_lag_blocks: setting_or("key_lag_blocks", devnet.key_lag_blocks),
        name: text(settings, "name").to_string(),
        genesis_timestamp: whole(settings, "genesis_timestamp"),
        max_block_bytes: whole(settings, "max_block_bytes"),
        initial_difficulty: whole(settings, "initial_difficulty"),
        relief_not_inherited: settings["relief_not_inherited"].as_bool().expect("a flag"),
        exponential_steps: settings["exponential_steps"].as_bool().expect("a flag"),
        economics: economics(&settings["economics"]),
        pow_schedule: vec![PowEra {
            from_height: 1,
            algorithm,
            min_difficulty: whole(settings, "min_difficulty"),
            start_difficulty: 0,
        }],
        ..devnet
    };
    if let Some(height) = settings
        .get("bitcoin_anchor_height")
        .and_then(Value::as_i64)
    {
        // The date of the first block is not taken from the file: it must
        // come out of the Bitcoin block's header, and is compared below.
        network.anchor = Anchor {
            bitcoin_height: height,
            ..Anchor::default()
        };
        network.genesis_timestamp = 0;
        network
            .use_anchor_header(text(settings, "bitcoin_anchor_header"))
            .expect("the anchor is a Bitcoin block header");
    }
    network
}

/// Goes through a chain the Go program wrote down, block by block, and
/// returns the chain and how many blocks that must be refused were offered.
fn go_through_a_written_chain(file: &str, what: &str) -> (Chain, usize) {
    let file = read_json(&vectors().join(file));
    let answers = &file["answers"];
    let settings = &answers["settings"];
    let network = network_from(settings);
    let mut differences = Differences::default();
    let mut chain = Chain::new(network.clone());
    let block_from = |value: &Value| {
        decode_block_from_peer(value.to_string().as_bytes(), &network)
            .expect("the block is well-formed")
    };

    differences.check(
        "genesis",
        "date of the first block",
        network.genesis_timestamp,
        whole(settings, "genesis_timestamp"),
    );
    if let Some(start) = settings
        .get("difficulty_clock_start")
        .and_then(Value::as_i64)
    {
        differences.check(
            "genesis",
            "where the difficulty rule's clock starts",
            network.difficulty_clock_start(),
            start,
        );
    }
    differences.check(
        "genesis",
        "header text",
        network.genesis_statement(),
        text(settings, "genesis_statement").to_string(),
    );
    differences.check(
        "genesis",
        "first block",
        chain.tip().clone(),
        block_from(&answers["genesis"]),
    );
    check_totals(
        &mut differences,
        "genesis",
        &chain,
        &answers["after_genesis"],
    );
    check_coin_changes(
        &mut differences,
        "genesis",
        &BTreeMap::new(),
        &chain,
        &answers["after_genesis"],
    );

    let refused: &[Value] = answers
        .get("refused")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let mut refused_tried = 0;
    for entry in list(answers, "blocks") {
        let block = block_from(&entry["block"]);
        let at = format!("block #{} ({})", block.height, text(entry, "note"));
        let before: BTreeMap<String, Coin> = chain
            .coins()
            .map(|(key, coin)| (key.clone(), coin.clone()))
            .collect();
        // The node's clock stands at the block's own date, so the block is
        // never ahead of it.
        let verdict = chain.judge(&block, block.timestamp, &NoRandomX);
        differences.check(&at, "verdict", verdict_name(verdict), "sound");
        let stored = chain.store(block, &NoRandomX);
        differences.check(
            &at,
            "stored",
            stored.map_err(|error| error.to_string()),
            Ok(()),
        );
        check_totals(&mut differences, &at, &chain, &entry["after"]);
        check_coin_changes(&mut differences, &at, &before, &chain, &entry["after"]);

        // The blocks that must be refused, each offered on the block the Go
        // program offered it on.
        for offer in refused
            .iter()
            .filter(|offer| whole(offer, "on_height") == chain.height())
        {
            let name = format!("the block that {}", text(offer, "name"));
            differences.check(
                &name,
                "offered on",
                chain.tip().hash.as_str(),
                text(offer, "on_hash"),
            );
            let block = block_from(&offer["block"]);
            differences.check(
                &name,
                "verdict",
                verdict_name(chain.judge(
                    &block,
                    block.timestamp.max(chain.tip().timestamp),
                    &NoRandomX,
                )),
                text(offer, "verdict"),
            );
            if block.height == chain.height() + 1 && block.prev_hash == chain.tip().hash {
                let complaint = chain
                    .check_transactions(&block)
                    .err()
                    .map(|error| error.to_string())
                    .unwrap_or_default();
                differences.check(
                    &name,
                    "what the transaction rules say",
                    complaint,
                    text(offer, "transactions_error").to_string(),
                );
            }
            refused_tried += 1;
        }
    }
    assert_eq!(
        refused_tried,
        refused.len(),
        "every block that must be refused should have been offered"
    );
    differences.finish(what);
    (chain, refused_tried)
}

#[test]
fn the_small_chain_is_judged_and_stored_as_the_go_program_did() {
    let (chain, refused) = go_through_a_written_chain("small_chain.json", "the small chain");
    assert_eq!(
        chain.height(),
        100,
        "the chain should be a hundred blocks high"
    );
    assert!(
        refused > 20,
        "the chain should come with many blocks that must be refused; it came with {refused}"
    );
}

/// A network that starts from a Bitcoin block dates its first block two
/// hours before that Bitcoin block. Blocks dated inside those two hours all
/// count, for the difficulty rule, as dated at the Bitcoin block's own time.
#[test]
fn a_chain_that_starts_from_a_bitcoin_block_is_judged_and_stored_as_the_go_program_did() {
    let (chain, _) = go_through_a_written_chain("anchored_chain.json", "the anchored chain");
    assert_eq!(chain.height(), 30, "the chain should be thirty blocks high");
    let start = chain.network().difficulty_clock_start();
    assert!(
        start > 0
            && chain
                .block_at(11)
                .is_some_and(|block| block.timestamp < start)
            && chain.tip().timestamp > start,
        "the chain should cross the Bitcoin block's own time after block 11"
    );
}

/// Answers from a list of hashes worked out beforehand, and for a block that
/// is not in the list gives a hash of nought, which meets any target: the
/// proof of that block is taken on trust.
struct SomeProofsChecked(WrittenDownHashes);

impl RandomX for SomeProofsChecked {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        Some(self.0.hash(key, input).unwrap_or([0; 32]))
    }
}

/// Every block of the chain of the development network is judged against
/// every rule: the header format, the dates, the difficulty, the identifier,
/// the proof of work by RandomX, every transfer and signature, the reward,
/// the coins and the vault. The RandomX hashes are worked out by the Rust
/// program itself.
///
/// It takes several minutes, at about a third of a second for each hash, so
/// it runs only when asked for:
///
///     cargo test -p cvn-core --test chains -- --ignored
#[test]
#[ignore = "works out 9,231 RandomX hashes, which takes several minutes"]
fn the_development_chain_is_gone_through_with_every_proof_of_work_checked() {
    go_through_the_development_chain(true);
}

/// The same, with the proof of work worked out for a part of the blocks and
/// taken on trust for the rest, so that it takes seconds: the first thirty
/// blocks, every 97th, the blocks around each change of key, and the last
/// ten. Every other rule is applied to every block.
#[test]
fn the_development_chain_is_gone_through_with_some_proofs_of_work_checked() {
    go_through_the_development_chain(false);
}

fn go_through_the_development_chain(every_proof: bool) {
    let folder = vectors().join("devnet_chain");
    let manifest = read_json(&folder.join("manifest.json"));
    let state = read_json(&folder.join("state.json"));
    let state = &state["answers"];

    let mut network = Network::devnet_as_go();
    network.anchor = Anchor {
        bitcoin_height: whole(&manifest, "bitcoin_anchor_height"),
        ..Anchor::default()
    };
    network.genesis_timestamp = 0;
    network
        .use_anchor_header(text(&manifest, "bitcoin_anchor_header"))
        .expect("the anchor is a Bitcoin block header");

    let mut differences = Differences::default();
    let settings = &state["settings"];
    differences.check(
        "settings",
        "date of the first block",
        network.genesis_timestamp,
        whole(settings, "genesis_timestamp"),
    );
    differences.check(
        "settings",
        "header text",
        network.genesis_statement(),
        text(settings, "genesis_statement").to_string(),
    );
    differences.check(
        "settings",
        "lowest difficulty",
        network.min_difficulty_at(1),
        whole(settings, "min_difficulty"),
    );
    differences.check(
        "settings",
        "starting difficulty",
        network.launch_difficulty(),
        whole(settings, "initial_difficulty"),
    );
    differences.check(
        "settings",
        "figures",
        network.economics.clone(),
        economics(&settings["economics"]),
    );

    let mut chain = Chain::new(network);
    differences.check(
        "genesis",
        "first block",
        chain.tip().hash.as_str(),
        text(&manifest, "genesis_hash"),
    );

    let last_height = whole(&manifest, "last_height");
    let checkpoints: BTreeMap<i64, &Value> = list(state, "checkpoints")
        .iter()
        .map(|checkpoint| (whole(checkpoint, "height"), checkpoint))
        .collect();
    let (mut transfers, mut checked) = (0usize, 0usize);
    let mut blocks: Vec<Block> = Vec::new();
    for file in list(&manifest, "files") {
        let raw = std::fs::read(folder.join(text(file, "file"))).expect("a file of blocks");
        let batch: Vec<Block> = decode_block_batch_from_peer(&raw).expect("a list of blocks");
        blocks.extend(
            batch
                .into_iter()
                .filter(|block| block.height >= 1 && block.height <= last_height),
        );
    }
    let started = std::time::Instant::now();
    let genesis_hash = chain.tip().hash.clone();
    let network = chain.network().clone();
    let key_changes_near = |height: i64| {
        (height - 3..=height + 3)
            .any(|near| network.pow_key_height(near) != network.pow_key_height(near - 1))
    };
    let chosen: Vec<Block> = blocks
        .iter()
        .filter(|block| {
            let height = block.height;
            every_proof
                || height <= 30
                || height % 97 == 0
                || height > last_height - 10
                || key_changes_near(height)
        })
        .cloned()
        .collect();
    // The key block of every chosen block must be findable by its height.
    let all_hashes: Vec<Block> = if every_proof {
        Vec::new()
    } else {
        blocks.clone()
    };
    let worked_out = work_out_proofs(&network, &genesis_hash, &chosen, &all_hashes);
    println!(
        "the development chain: {} RandomX hashes worked out in {:.0?}",
        worked_out.0.len(),
        started.elapsed()
    );
    differences.check(
        "proof of work",
        "a hash worked out for every block chosen",
        worked_out.0.len(),
        chosen.len(),
    );
    assert!(
        worked_out.0.len() > 100,
        "too few proofs were worked out to say anything: {}",
        worked_out.0.len()
    );
    let proofs = SomeProofsChecked(worked_out);
    for block in blocks {
        let height = block.height;
        let verdict = chain.judge(&block, block.timestamp, &proofs);
        assert_eq!(
            verdict,
            Verdict::Sound,
            "block #{height} of the development chain is judged {}",
            verdict_name(verdict)
        );
        transfers += block.transactions.len() - 1;
        if let Err(error) = chain.store(block, &proofs) {
            panic!("block #{height} of the development chain was not stored: {error}");
        }
        if let Some(checkpoint) = checkpoints.get(&height) {
            check_totals(
                &mut differences,
                &format!("block #{height}"),
                &chain,
                checkpoint,
            );
            checked += 1;
        }
    }
    differences.check("the end", "height", chain.height(), last_height);
    differences.check(
        "the end",
        "newest block",
        chain.tip().hash.as_str(),
        text(&manifest, "last_hash"),
    );
    differences.check(
        "the end",
        "transfers in all",
        transfers as i64,
        whole(state, "transfers_in_all"),
    );
    differences.check("the end", "checkpoints met", checked, checkpoints.len());
    differences.finish("the development chain");
}

/// Answers from a list of RandomX hashes and has no answer for anything
/// else. The list is either what the Go program wrote down beside a chain,
/// or what the RandomX of the Rust program itself worked out beforehand. A
/// proof asked for under a key that is not in the list gets no answer, so the
/// block does not prove its work and the figures differ.
#[derive(Default)]
struct WrittenDownHashes(HashMap<(Vec<u8>, Vec<u8>), [u8; 32]>);

impl WrittenDownHashes {
    fn from(written: Option<&Value>) -> Self {
        let bytes = |entry: &Value, name: &str| {
            decode_hex(text(entry, name)).unwrap_or_else(|| panic!("{name} is not hex in {entry}"))
        };
        let entries = written
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        WrittenDownHashes(
            entries
                .iter()
                .map(|entry| {
                    let hash: [u8; 32] = bytes(entry, "hash")
                        .try_into()
                        .expect("a RandomX hash is 32 bytes");
                    ((bytes(entry, "key"), bytes(entry, "input")), hash)
                })
                .collect(),
        )
    }
}

impl RandomX for WrittenDownHashes {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.get(&(key.to_vec(), input.to_vec())).copied()
    }
}

/// How many events of each kind a written-down script held.
#[derive(Debug, Default)]
struct EventsDone {
    offers: usize,
    stored: usize,
    refused_by_the_store: usize,
    roll_backs: usize,
    blocks_taken_off: usize,
    put_backs: usize,
    measures: usize,
    comparisons: usize,
    /// Branches measured from a block the chain does not hold, where the
    /// Rust program no longer answers as the Go program did (number 24).
    measured_from_a_block_not_held: usize,
    /// Branches measured that hold a block no chain could hold, whose work
    /// the Go program counted and the Rust program does not (number 115).
    measured_over_a_block_no_chain_holds: usize,
    /// Blocks the Go program's store took for claiming more difficulty than
    /// the rule gives, which the Rust program's store refuses (number 20).
    refused_for_their_difficulty: usize,
    /// Blocks offered that stand on such a block, which the Go program's
    /// chain holds and the Rust program's does not (number 20 again).
    offered_on_a_block_the_store_refused: usize,
    /// Events played after such a block was refused, whose answers are
    /// compared and whose totals cannot be.
    played_after_the_store_refused: usize,
}

/// How the note begins of the one event where a branch is measured from a
/// block the chain does not hold. The Go program trusts whoever asks to
/// have found the shared block, and counts the branch's work (number 24 in
/// `PARITY.md`); the Rust program is mended, on Nikola's word, and measures
/// such a branch as proving nothing.
const MEASURED_FROM_A_BLOCK_NOT_HELD: &str =
    "the last two blocks, measured from the second block of the other branch";

/// How the note begins of the one event where the store is handed a block
/// that claims twice the difficulty the rule gives. The Go program's store
/// takes it (number 20 in `PARITY.md`); the Rust program's store is mended,
/// on Nikola's word, and refuses it. The events after it are played all the
/// same. A block offered on the block the Go program took is held to what
/// the Rust program answers; any other answer is compared as it was
/// written; and the totals after each, which in the Go program's file count
/// the block the Rust store refused, are left out.
const CLAIMS_TWICE_THE_DIFFICULTY: &str =
    "a block for the place of block 26 that claims twice the difficulty the rule gives";

/// Goes through a script the Go program wrote down: blocks offered for the
/// place after the newest block or for its own place, blocks taken off and
/// put back, and other branches measured. After every event everything the
/// rules keep must be what the Go program had.
fn go_through_written_events(file: &str, what: &str) -> (Chain, EventsDone) {
    let file = read_json(&vectors().join(file));
    let answers = &file["answers"];
    let settings = &answers["settings"];
    let network = network_from(settings);
    let hashes = WrittenDownHashes::from(answers.get("randomx"));
    let engine: &dyn RandomX = &hashes;
    let mut differences = Differences::default();
    let mut done = EventsDone::default();
    let mut chain = Chain::new(network.clone());
    // The identifier of a block the Go program's store took and the Rust
    // program's store refuses (number 20 in `PARITY.md`), once the script
    // has come to it.
    let mut refused_by_the_rust_store: Option<String> = None;
    let block_from = |value: &Value| {
        decode_block_from_peer(value.to_string().as_bytes(), &network)
            .expect("the block is well-formed")
    };
    let blocks_from = |value: &Value, name: &str| -> Vec<Block> {
        list(value, name).iter().map(block_from).collect()
    };
    let flag = |value: &Value, name: &str| {
        value[name]
            .as_bool()
            .unwrap_or_else(|| panic!("{name} is not a yes or no in {value}"))
    };
    let work = |value: &Value, name: &str| -> u128 {
        text(value, name)
            .parse()
            .unwrap_or_else(|_| panic!("{name} is not an amount of work in {value}"))
    };

    differences.check(
        "genesis",
        "header text",
        network.genesis_statement(),
        text(settings, "genesis_statement").to_string(),
    );
    differences.check(
        "genesis",
        "first block",
        chain.tip().clone(),
        block_from(&answers["genesis"]),
    );
    check_totals(
        &mut differences,
        "genesis",
        &chain,
        &answers["after_genesis"],
    );

    for (number, event) in list(answers, "events").iter().enumerate() {
        let note = text(event, "note");
        let at = format!("event {} ({note})", number + 1);
        let before: BTreeMap<String, Coin> = chain
            .coins()
            .map(|(key, coin)| (key.clone(), coin.clone()))
            .collect();
        let (tip_before, work_before) = (chain.tip().clone(), chain.total_work());
        // Whether this event comes after the one at which the Rust store
        // refused a block the Go program's store took.
        let after_the_refusal = refused_by_the_rust_store.is_some();
        let kinds = ["offer", "roll_back", "put_back", "measure"];
        let (kind, details) = kinds
            .iter()
            .map(|kind| (*kind, &event[*kind]))
            .find(|(_, details)| !details.is_null())
            .unwrap_or_else(|| panic!("{at}: the event says nothing of what was done"));
        match kind {
            "offer" => {
                done.offers += 1;
                let block = block_from(&details["block"]);
                // The node's clock is never behind the block's date.
                let now = block.timestamp.max(chain.tip().timestamp);
                // A block that stands on the block the Rust store refused.
                // The Go program's chain holds that block, so its answers
                // are: sound, the transaction rules asked, stored. Those
                // answers follow from number 20 in `PARITY.md`. The Rust
                // program's chain does not hold the block's parent, so the
                // block is not judged, the transaction rules cannot be
                // asked, and the store refuses it as a block that does not
                // attach.
                let on_the_refused_block = refused_by_the_rust_store
                    .as_ref()
                    .is_some_and(|refused| *refused == block.prev_hash);
                if on_the_refused_block {
                    assert!(
                        text(details, "verdict") == "sound"
                            && flag(details, "rules_asked")
                            && flag(details, "store_tried")
                            && flag(details, "stored"),
                        "{at}: the Go program's answer is no longer the one that follows from the mend"
                    );
                    done.offered_on_a_block_the_store_refused += 1;
                }
                let (go_verdict, go_rules_asked) = if on_the_refused_block {
                    ("not_judged", false)
                } else {
                    (text(details, "verdict"), flag(details, "rules_asked"))
                };
                differences.check(
                    &at,
                    "verdict",
                    verdict_name(chain.judge(&block, now, engine)),
                    go_verdict,
                );
                let tip = chain.tip();
                let rules = if block.height == tip.height + 1 && block.prev_hash == tip.hash {
                    Some(chain.check_transactions(&block))
                } else if block.height >= 1
                    && block.height == tip.height
                    && block.prev_hash == tip.prev_hash
                {
                    Some(chain.check_transactions_in_place_of_newest(&block))
                } else {
                    None
                };
                differences.check(
                    &at,
                    "whether the transaction rules could be asked",
                    rules.is_some(),
                    go_rules_asked,
                );
                differences.check(
                    &at,
                    "what the transaction rules say",
                    rules
                        .and_then(Result::err)
                        .map(|error| error.to_string())
                        .unwrap_or_default(),
                    text(details, "transactions_error").to_string(),
                );
                differences.check(
                    &at,
                    "whether the block proves its work by itself",
                    chain.candidate_block_proof_valid(&block, engine),
                    flag(details, "proof_alone"),
                );
                if flag(details, "store_tried") && note.starts_with(CLAIMS_TWICE_THE_DIFFICULTY) {
                    // The Go program's store took this block. That answer
                    // is number 20 in `PARITY.md`. The Rust program's store
                    // refuses the block for its difficulty, and the chain
                    // stays as it was.
                    assert!(
                        flag(details, "stored"),
                        "{at}: the Go program's answer is no longer the one that was mended"
                    );
                    let claimed = block.difficulty;
                    refused_by_the_rust_store = Some(block.hash.clone());
                    differences.check(
                        &at,
                        "what the store says, as mended",
                        chain
                            .store(block, engine)
                            .map_err(|error| error.to_string()),
                        Err(StoreError::WrongDifficulty {
                            height: tip_before.height,
                            claimed,
                            expected: tip_before.difficulty,
                        }
                        .to_string()),
                    );
                    differences.check(&at, "newest block, as mended", chain.tip(), &tip_before);
                    differences.check(
                        &at,
                        "total work, as mended",
                        chain.total_work(),
                        work_before,
                    );
                    differences.check(
                        &at,
                        "coins, as mended",
                        chain
                            .coins()
                            .map(|(key, coin)| (key.clone(), coin.clone()))
                            .collect(),
                        before.clone(),
                    );
                    done.refused_by_the_store += 1;
                    done.refused_for_their_difficulty += 1;
                } else if on_the_refused_block {
                    let height = block.height;
                    differences.check(
                        &at,
                        "what the store says, as follows from the mend",
                        chain
                            .store(block, engine)
                            .map_err(|error| error.to_string()),
                        Err(StoreError::DoesNotAttach(height).to_string()),
                    );
                    done.refused_by_the_store += 1;
                } else if flag(details, "store_tried") {
                    let stored = chain.store(block, engine).is_ok();
                    differences.check(&at, "stored", stored, flag(details, "stored"));
                    if stored {
                        done.stored += 1;
                    } else {
                        done.refused_by_the_store += 1;
                    }
                }
            }
            _ if after_the_refusal => panic!(
                "{at}: after the block the Rust store refused the script only offers blocks; this replay does not know what to hold a {kind} to there"
            ),
            "roll_back" => {
                done.roll_backs += 1;
                let removed: Vec<String> = chain
                    .roll_back_to(whole(details, "to_height"))
                    .into_iter()
                    .map(|block| block.hash)
                    .collect();
                done.blocks_taken_off += removed.len();
                let go_removed: Vec<String> = list(details, "removed")
                    .iter()
                    .map(|hash| hash.as_str().expect("an identifier").to_string())
                    .collect();
                differences.check(&at, "blocks taken off", removed, go_removed);
            }
            "put_back" => {
                done.put_backs += 1;
                // How far the blocks were kept shows in the state compared below.
                let _ = chain.restore(
                    whole(details, "ancestor_height"),
                    blocks_from(details, "blocks"),
                    engine,
                );
            }
            _ => {
                done.measures += 1;
                let served = blocks_from(details, "served");
                let batch_size = usize::try_from(whole(details, "batch_size")).expect("a size");
                let mut fetch = |start: i64| -> Vec<Block> {
                    let wanted = served.iter().filter(|block| block.height >= start);
                    if batch_size == 0 {
                        wanted.cloned().collect()
                    } else {
                        wanted.take(batch_size).cloned().collect()
                    }
                };
                let (found, beats) = chain.measure_candidate_branch(
                    &mut fetch,
                    whole(details, "ancestor_height"),
                    text(details, "ancestor_hash"),
                    whole(details, "peer_tip_height"),
                    work(details, "work_to_beat"),
                    engine,
                );
                if note.starts_with(MEASURED_FROM_A_BLOCK_NOT_HELD) {
                    // The chain holds another block at the height the
                    // branch is measured from. The Go program counted the
                    // branch's work all the same; that answer is number 24
                    // in `PARITY.md`. The Rust program counts nothing.
                    let held = chain.block_at(whole(details, "ancestor_height"));
                    assert!(
                        held.is_some_and(|held| held.hash != text(details, "ancestor_hash"))
                            && work(details, "work") > 0,
                        "{at}: the Go program's answer is no longer the one that was mended"
                    );
                    done.measured_from_a_block_not_held += 1;
                    differences.check(&at, "work found, as mended", found, 0);
                    differences.check(&at, "whether it beats ours, as mended", beats, false);
                } else if let Some(first) = served
                    .iter()
                    .find(|block| no_chain_could_hold(chain.network(), block))
                    .filter(|_| found != work(details, "work"))
                {
                    // The branch holds a block that breaks a rule which
                    // looks at nothing but the block, and that no store
                    // takes. The Go program counted its work; that answer
                    // is number 115 in `PARITY.md`. The Rust program
                    // counts what stands below that block and no more.
                    assert!(
                        chain.judge(first, i64::MAX / 2, engine) != Verdict::Sound
                            && found < work(details, "work"),
                        "{at}: the Go program's answer is no longer the one that was mended"
                    );
                    let below: Vec<Block> = served
                        .iter()
                        .filter(|block| block.height < first.height)
                        .cloned()
                        .collect();
                    let mut fetch_below = |start: i64| -> Vec<Block> {
                        below
                            .iter()
                            .filter(|block| block.height >= start)
                            .cloned()
                            .collect()
                    };
                    let (found_below, beats_below) = chain.measure_candidate_branch(
                        &mut fetch_below,
                        whole(details, "ancestor_height"),
                        text(details, "ancestor_hash"),
                        whole(details, "peer_tip_height"),
                        work(details, "work_to_beat"),
                        engine,
                    );
                    done.measured_over_a_block_no_chain_holds += 1;
                    differences.check(&at, "work found, as mended", found, found_below);
                    differences.check(&at, "whether it beats ours, as mended", beats, beats_below);
                } else {
                    differences.check(&at, "work found", found, work(details, "work"));
                    differences.check(&at, "whether it beats ours", beats, flag(details, "beats"));
                }
            }
        }
        if refused_by_the_rust_store.is_some() {
            // From the event at which the Rust store refused a block, the
            // Go program's chain has that block and the Rust program's has
            // not. The totals the Go program wrote down after each event
            // count it (the newest block, the work, the coins, the
            // difficulty asked next), so they cannot hold here and are not
            // compared. What the store does with such a block, and that the
            // chain goes on from the block it kept, is held by `mended.rs`.
            //
            // Nothing that is offered after it is taken, in either
            // program's script or by the Rust chain: the chain stays as it
            // was before the event.
            if after_the_refusal {
                done.played_after_the_store_refused += 1;
                differences.check(&at, "newest block, unchanged", chain.tip(), &tip_before);
                differences.check(
                    &at,
                    "total work, unchanged",
                    chain.total_work(),
                    work_before,
                );
                differences.check(
                    &at,
                    "coins, unchanged",
                    chain
                        .coins()
                        .map(|(key, coin)| (key.clone(), coin.clone()))
                        .collect(),
                    before,
                );
            }
            continue;
        }
        check_totals(&mut differences, &at, &chain, &event["after"]);
        check_coin_changes(&mut differences, &at, &before, &chain, &event["after"]);
    }

    let comparisons = answers
        .get("peer_comparison")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for case in comparisons {
        done.comparisons += 1;
        let peer_work: Option<BigUint> = case["peer_work"]
            .as_str()
            .map(|work| work.parse().expect("an amount of work"));
        differences.check(
            &format!("comparison {case}"),
            "whether the other chain is to be preferred",
            peer_chain_is_better(
                whole(case, "peer_height"),
                peer_work.as_ref(),
                whole(case, "local_height"),
                work(case, "local_work"),
            ),
            flag(case, "better"),
        );
    }
    differences.finish(what);
    (chain, done)
}

/// A second block for the newest block's place, blocks taken off and put
/// back across sweeps, a switch to another branch that fails part-way, and
/// another node's branch measured.
#[test]
fn blocks_are_replaced_taken_off_and_put_back_as_the_go_program_did() {
    let (chain, done) = go_through_written_events("replaced_chain.json", "the replaced chain");
    // The Go program's chain ends 27 blocks high. Its last block stands on
    // the block that claims twice the difficulty the rule gives, which the
    // Rust program's store refuses (number 20 in `PARITY.md`).
    assert_eq!(chain.height(), 26, "the chain should end 26 blocks high");
    assert_eq!(
        (
            done.measured_from_a_block_not_held,
            done.refused_for_their_difficulty,
            done.measured_over_a_block_no_chain_holds
        ),
        (1, 1, 1),
        "the script no longer holds each of the three events that were mended"
    );
    // The two events after the refused block are played: a block that
    // stands on it, and a block for a place below the newest.
    assert_eq!(
        (
            done.played_after_the_store_refused,
            done.offered_on_a_block_the_store_refused
        ),
        (2, 1),
        "the script no longer ends with the two events after the block the store refuses"
    );
    assert!(
        done.offers > 40
            && done.stored > 30
            && done.refused_by_the_store > 10
            && done.roll_backs >= 7
            && done.blocks_taken_off >= 15
            && done.put_backs >= 5
            && done.measures >= 16
            && done.comparisons >= 14,
        "the script should try every kind of event many times; it held {done:?}"
    );
}

/// Another branch parts from the chain below a block whose identifier is a
/// RandomX key. Its blocks above that block must be checked with the
/// branch's own key block, and blocks whose key block is at or below the
/// shared block with the one the chain holds.
#[test]
fn a_branch_that_parts_below_a_key_block_is_measured_as_the_go_program_did() {
    let (chain, done) =
        go_through_written_events("branch_keys.json", "the branch with its own key blocks");
    assert_eq!(chain.height(), 12, "the chain should end 12 blocks high");
    assert_eq!(
        (
            done.measured_from_a_block_not_held,
            done.refused_for_their_difficulty,
            done.played_after_the_store_refused,
            done.measured_over_a_block_no_chain_holds
        ),
        (0, 0, 0, 0),
        "nothing in this script is answered otherwise than the Go program answered"
    );
    assert_eq!(
        chain.network().pow_algorithm_at(7),
        PowAlgorithm::RandomX,
        "this chain should be mined with RandomX"
    );
    assert!(
        chain.network().pow_key_height(7) == 4 && chain.network().pow_key_height(11) == 8,
        "the key blocks should be blocks 4 and 8"
    );
    assert!(
        done.measures >= 5 && done.put_backs >= 3 && done.blocks_taken_off >= 16,
        "the script should measure and replace branches; it held {done:?}"
    );
}

/// Found untried by an outside review (review R1, break 21). The rule says
/// a block's key block is one both chains share when it is at or below the
/// block where the branch parts (`keyHeight <= ancestorHeight` in the Go
/// program's `measureCandidateBranch`). The written-down script parts below
/// a key block only, so "at" was never tried, and a rule that said "below"
/// passed every test.
///
/// Here the chain's own blocks 9 to 12 are served as another node's branch
/// that parts at block 8. Blocks 9 and 10 have block 4 for their key block,
/// below where the branch parts. Blocks 11 and 12 have block 8 itself: the
/// very block where it parts. They were mined under that key, so they prove
/// their work and are counted. Were their key block looked for among the
/// branch's own blocks, it would not be found, and the count would stop
/// after block 10.
#[test]
fn a_branch_that_parts_exactly_at_a_key_block_is_measured_with_the_key_block_both_chains_share() {
    let (chain, _) =
        go_through_written_events("branch_keys.json", "the branch with its own key blocks");
    let file = read_json(&vectors().join("branch_keys.json"));
    let hashes = WrittenDownHashes::from(file["answers"].get("randomx"));
    let network = chain.network().clone();
    let keys: Vec<i64> = (9..=12)
        .map(|height| network.pow_key_height(height))
        .collect();
    assert_eq!(
        keys,
        [4, 4, 8, 8],
        "the key blocks of blocks 9 to 12 should be blocks 4, 4, 8 and 8"
    );
    assert_eq!(network.pow_algorithm_at(11), PowAlgorithm::RandomX);
    let block = |height: i64| {
        chain
            .block_at(height)
            .expect("a block of the chain")
            .clone()
    };
    let parts_at = block(8);
    let above: Vec<Block> = (9..=12).map(block).collect();
    let work: Vec<u128> = above.iter().map(cvn_core::block::block_work).collect();
    let mut serve = |start: i64| -> Vec<Block> {
        above
            .iter()
            .filter(|block| block.height >= start)
            .cloned()
            .collect()
    };

    // The work of blocks 9 and 10 is not enough, so block 11 must be
    // counted to beat it.
    let (found, beats) = chain.measure_candidate_branch(
        &mut serve,
        8,
        &parts_at.hash,
        12,
        work[0] + work[1],
        &hashes,
    );
    assert_eq!(
        (found, beats),
        (work[0] + work[1] + work[2], true),
        "block 11, whose key block is the block where the branch parts, was not counted"
    );

    // And all four are counted when nothing less than everything will do.
    let all: u128 = work.iter().sum();
    let (found, beats) =
        chain.measure_candidate_branch(&mut serve, 8, &parts_at.hash, 12, all, &hashes);
    assert_eq!(
        (found, beats),
        (all, false),
        "the four blocks above block 8 should all be counted"
    );
}

/// The tests above that answer from hashes the Go program wrote down stand
/// on those hashes being right. Here each of them is worked out again by the
/// RandomX of the Rust program itself.
#[test]
fn the_hashes_the_go_program_wrote_down_are_what_the_rust_engine_works_out() {
    let mut written: Vec<(Vec<u8>, Vec<u8>, String)> = Vec::new();
    for file in ["branch_keys.json", "proof_of_work.json"] {
        let file = read_json(&vectors().join(file));
        for entry in list(&file["answers"], "randomx") {
            let bytes = |name: &str| decode_hex(text(entry, name)).expect("hex");
            written.push((
                bytes("key"),
                bytes("input"),
                text(entry, "hash").to_string(),
            ));
        }
    }
    // One key after another, so that the memory for a key is made once.
    written.sort();
    let engine = OwnRandomX::new();
    let mut differences = Differences::default();
    for (key, input, hash) in &written {
        let worked_out = engine.hash(key, input).expect("the memory for a key");
        differences.check(
            &format!("key {}, input {}", hex_lower(key), hex_lower(input)),
            "the hash",
            hex_lower(&worked_out),
            hash.clone(),
        );
    }
    assert!(
        written.len() >= 40,
        "there should be forty hashes and more; there are {}",
        written.len()
    );
    differences.finish("the RandomX hashes the Go program wrote down");
}
