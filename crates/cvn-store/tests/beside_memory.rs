//! The chain kept in a file, held beside the chain held in memory.
//!
//! The chain in memory is held to the Go program's answers, event by event,
//! in the tests of `cvn-core`. Here the same events, from the same answer
//! files, are done to a chain in memory and to a chain in a file at once,
//! and after every event the two must agree in everything: what was said of
//! the block, whether it was stored and why not, the newest block, every
//! coin, the vault and the total of work. So the chain in a file answers as
//! the Go program does wherever the chain in memory does.
//!
//! Now and then the file is closed and opened again, which runs every check
//! a node makes when it starts, and the whole file is compared with what the
//! chain in memory holds: every block and every record beside it, byte for
//! byte as the file would be written from memory, and nothing besides.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use cvn_core::chain::{Chain, StoreError, Verdict};
use cvn_core::hash::decode_hex;
use cvn_core::network::{Anchor, Economics, Network, PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_core::records::{
    Records, coin_json, height_key, spent_json, swept_json, vault_json, work_json,
};
use cvn_core::transfer::Coin;
use cvn_core::wire::{Block, decode_block_batch_from_peer, decode_block_from_peer};
use cvn_store::check::check_chain_file;
use cvn_store::{StoredChain, Table};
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

/// The network a written-down chain was made on, from the settings the Go
/// program wrote beside it.
fn network_from(settings: &Value) -> Network {
    let algorithm = match text(settings, "proof_of_work") {
        "sha256" => PowAlgorithm::Sha256,
        "randomx" => PowAlgorithm::RandomX,
        other => panic!("{other} is not a mining algorithm"),
    };
    let figures = &settings["economics"];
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
        economics: Economics {
            block_seconds: whole(figures, "block_seconds"),
            epoch_blocks: whole(figures, "epoch_blocks"),
            emission_epochs: whole(figures, "emission_epochs"),
            initial_reward_units: whole(figures, "initial_reward_units"),
            sweep_interval_blocks: whole(figures, "sweep_interval_blocks"),
            sweep_divisor: whole(figures, "sweep_divisor"),
            vault_payout_blocks: whole(figures, "vault_payout_blocks"),
            min_output_units: whole(figures, "min_output_units"),
            reorg_limit_blocks: whole(figures, "reorg_limit_blocks"),
        },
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

/// Answers from the RandomX hashes the Go program wrote down beside a chain,
/// and has no answer for anything else.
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

/// Takes every proof of work on trust: a hash of nought meets any target.
/// Whether the proofs hold is checked where the chain in memory is held to
/// the Go program; here only the two chains are compared.
struct EveryProofTrusted;

impl RandomX for EveryProofTrusted {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0; 32])
    }
}

/// A chain in memory and a chain in a file that are given the same events.
struct Pair {
    memory: Chain,
    stored: Option<StoredChain>,
    // Removed with everything in it when the pair is dropped.
    _folder: tempfile::TempDir,
    path: PathBuf,
    /// How many things were compared.
    compared: usize,
    reopened: usize,
}

impl Pair {
    fn new(network: Network) -> Self {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let path = folder.path().join("chain.redb");
        let stored = StoredChain::open(&path, network.clone()).expect("a new chain file");
        Pair {
            memory: Chain::new(network),
            stored: Some(stored),
            _folder: folder,
            path,
            compared: 0,
            reopened: 0,
        }
    }

    fn stored(&self) -> &StoredChain {
        self.stored.as_ref().expect("the file is open")
    }

    fn same<T: PartialEq + std::fmt::Debug>(&mut self, at: &str, what: &str, stored: T, memory: T) {
        self.compared += 1;
        assert_eq!(
            stored, memory,
            "{at}: {what} differs: the chain in the file is on the left, the chain in memory on the right"
        );
    }

    /// Everything a node asks of its chain from one block to the next.
    fn compare(&mut self, at: &str) {
        let stored = self.stored.take().expect("the file is open");
        let memory_coins: BTreeMap<String, Coin> = self
            .memory
            .coins()
            .map(|(key, coin)| (key.clone(), coin.clone()))
            .collect();
        self.same(at, "the height", stored.height(), self.memory.height());
        self.same(
            at,
            "the newest block",
            stored.tip(),
            Some(self.memory.tip().clone()),
        );
        self.same(at, "the coins", stored.coins(), Ok(memory_coins));
        self.same(
            at,
            "the vault",
            stored.vault_units(),
            self.memory.vault_units(),
        );
        self.same(
            at,
            "the total of work",
            stored.total_work(),
            Ok(self.memory.total_work()),
        );
        self.same(
            at,
            "what was set aside",
            stored.set_aside_units(),
            Ok(self.memory.set_aside_units()),
        );
        self.same(
            at,
            "the balances",
            stored.balances(),
            Ok(self.memory.balances()),
        );
        self.same(
            at,
            "the digest of the coins",
            stored.coin_set_digest(),
            Ok(self.memory.coin_set_digest()),
        );
        let later = self.memory.tip().timestamp + 45;
        self.same(
            at,
            "the difficulty of the next block",
            stored.next_difficulty(later),
            Some(self.memory.next_difficulty(later)),
        );
        self.stored = Some(stored);
    }

    /// The whole file, table by table, against what the chain in memory
    /// would write: every block and every record beside it, and nothing
    /// that the chain in memory does not hold.
    fn compare_the_whole_file(&mut self, at: &str) {
        let stored = self.stored.take().expect("the file is open");
        let sweeps = self.memory.network().sweeps();
        let mut expected: HashMap<&str, BTreeMap<Vec<u8>, String>> = HashMap::new();
        for height in 0..=self.memory.height() {
            let key = height_key(height).into_bytes();
            let block = self.memory.block_at(height).expect("a block of the chain");
            let mut put = |table: &'static str, value: String| {
                expected
                    .entry(table)
                    .or_default()
                    .insert(key.clone(), value);
            };
            put("blocks", block.to_json());
            let spent = Records::spent(&self.memory, height).expect("memory can be read");
            if !spent.is_empty() {
                put("spent", spent_json(&spent));
            }
            // The first block is made with the file and has no records: a
            // total of work is all it is given, when the node starts.
            if height > 0 {
                if sweeps {
                    put(
                        "sweeps",
                        swept_json(self.memory.sweep_records(height).expect("a block")),
                    );
                }
                put(
                    "vault",
                    vault_json(
                        &block.hash,
                        self.memory.vault_units_after(height).expect("a block"),
                    ),
                );
            }
            put(
                "work",
                work_json(
                    &block.hash,
                    self.memory.work_through(height).expect("a block"),
                ),
            );
        }
        for (key, coin) in self.memory.coins() {
            expected
                .entry("coins")
                .or_default()
                .insert(key.clone().into_bytes(), coin_json(coin));
        }
        expected
            .entry("meta")
            .or_default()
            .insert(b"height".to_vec(), height_key(self.memory.height()));
        for (name, table) in [
            ("blocks", Table::Blocks),
            ("meta", Table::Meta),
            ("coins", Table::Coins),
            ("spent", Table::Spent),
            ("sweeps", Table::Sweeps),
            ("vault", Table::Vault),
            ("work", Table::Work),
        ] {
            let mut in_file: BTreeMap<Vec<u8>, String> = BTreeMap::new();
            for key in stored.raw_keys(table).expect("the table can be read") {
                let value = stored
                    .raw(table, &key)
                    .expect("the table can be read")
                    .expect("a name the table just gave");
                in_file.insert(key, String::from_utf8(value).expect("a record is text"));
            }
            let expected = expected.remove(name).unwrap_or_default();
            self.compared += expected.len().max(in_file.len());
            // Compared name by name first, so that a difference says where.
            for (key, value) in &expected {
                assert_eq!(
                    in_file.get(key),
                    Some(value),
                    "{at}: table {name}, under {}: the file is on the left, what memory would write on the right",
                    String::from_utf8_lossy(key)
                );
            }
            assert_eq!(
                in_file.keys().collect::<Vec<_>>(),
                expected.keys().collect::<Vec<_>>(),
                "{at}: table {name} holds names the chain in memory has nothing for"
            );
        }
        self.stored = Some(stored);
    }

    /// Stops the node and starts it again on the same file. In between, the
    /// file is checked as a copy of the chain would be.
    fn reopen(&mut self, at: &str) {
        self.compare_the_whole_file(at);
        let network = self.memory.network().clone();
        let first = self
            .memory
            .block_at(0)
            .expect("the first block")
            .hash
            .clone();
        let in_use = check_chain_file(&self.path, &network, Some(&first))
            .expect_err("a file a node has open is not checked");
        assert!(
            in_use.reason.contains("in use by a running node"),
            "{at}: the check of an open file said: {in_use}"
        );
        self.stored = None;
        let report = check_chain_file(&self.path, &network, Some(&first))
            .unwrap_or_else(|error| panic!("{at}: the file fails the check of a copy: {error}"));
        self.same(
            at,
            "the height in the report",
            report.height,
            self.memory.height(),
        );
        self.same(
            at,
            "the newest block in the report",
            report.tip_hash,
            self.memory.tip().hash.clone(),
        );
        self.same(
            at,
            "the vault in the report",
            report.vault_units,
            self.memory.vault_units(),
        );
        self.same(
            at,
            "what was set aside in the report",
            report.set_aside_units,
            self.memory.set_aside_units(),
        );
        self.same(
            at,
            "the coins in the report",
            report.coins_units,
            self.memory.balances().values().sum::<i64>(),
        );
        self.stored = Some(
            StoredChain::open(&self.path, network)
                .unwrap_or_else(|error| panic!("{at}: the node does not start again: {error}")),
        );
        self.reopened += 1;
        self.compare(at);
        self.compare_the_whole_file(at);
    }

    /// Offers a block to both chains: the verdict, whether the block proves
    /// its work by itself, and (if `store`) whether it is stored and why not.
    fn offer(&mut self, at: &str, block: &Block, engine: &dyn RandomX, store: bool) -> bool {
        let now = block.timestamp.max(self.memory.tip().timestamp);
        let stored_verdict = self.stored().judge(block, now, engine);
        let memory_verdict = self.memory.judge(block, now, engine);
        self.same(at, "the verdict", stored_verdict, memory_verdict);
        let stored_alone = self.stored().candidate_block_proof_valid(block, engine);
        let memory_alone = self.memory.candidate_block_proof_valid(block, engine);
        self.same(
            at,
            "whether the block proves its work by itself",
            stored_alone,
            memory_alone,
        );
        let stored_holds = self.stored().holds(block);
        let memory_holds = self.memory.holds(block);
        self.same(
            at,
            "whether the chain holds the block",
            stored_holds,
            memory_holds,
        );
        if !store {
            return false;
        }
        let in_file: Result<(), StoreError> = self
            .stored
            .as_mut()
            .expect("the file is open")
            .store(block.clone(), engine);
        let in_memory = self.memory.store(block.clone(), engine);
        let kept = in_memory.is_ok();
        self.same(
            at,
            "whether the block was stored, and why not",
            in_file,
            in_memory,
        );
        kept
    }

    fn roll_back(&mut self, at: &str, target: i64) -> usize {
        let in_file = self
            .stored
            .as_mut()
            .expect("the file is open")
            .roll_back_to(target);
        let in_memory = self.memory.roll_back_to(target);
        let taken_off = in_memory.len();
        self.same(at, "the blocks taken off", in_file, Ok(in_memory));
        taken_off
    }

    fn put_back(
        &mut self,
        at: &str,
        ancestor_height: i64,
        blocks: Vec<Block>,
        engine: &dyn RandomX,
    ) {
        let in_file = self.stored.as_mut().expect("the file is open").restore(
            ancestor_height,
            blocks.clone(),
            engine,
        );
        let in_memory = self.memory.restore(ancestor_height, blocks, engine);
        self.same(at, "how the putting back ended", in_file, in_memory);
    }
}

/// Goes through a chain the Go program wrote down block by block, with the
/// blocks that must be refused offered where the Go program offered them.
fn go_through_a_written_chain(file: &str) -> Pair {
    let file = read_json(&vectors().join(file));
    let answers = &file["answers"];
    let network = network_from(&answers["settings"]);
    let engine = WrittenDownHashes::default();
    let block_from = |value: &Value| {
        decode_block_from_peer(value.to_string().as_bytes(), &network)
            .expect("the block is well-formed")
    };
    let mut pair = Pair::new(network.clone());
    pair.compare("the first block");
    let refused: &[Value] = answers
        .get("refused")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let mut refused_tried = 0;
    for entry in list(answers, "blocks") {
        let block = block_from(&entry["block"]);
        let at = format!("block #{} ({})", block.height, text(entry, "note"));
        assert!(
            pair.offer(&at, &block, &engine, true),
            "{at}: a block of the chain was not stored"
        );
        pair.compare(&at);
        let on_height = pair.memory.height();
        for offer in refused
            .iter()
            .filter(|offer| whole(offer, "on_height") == on_height)
        {
            let at = format!("the block that {}", text(offer, "name"));
            // Offered to the store as well, which the Go tool did not do:
            // both chains must refuse it, or keep it, alike.
            let block = block_from(&offer["block"]);
            let mut scratch = pair.memory.clone();
            let would_be_kept = scratch.store(block.clone(), &engine).is_ok();
            pair.offer(&at, &block, &engine, !would_be_kept);
            pair.compare(&at);
            refused_tried += 1;
        }
        if block.height % 25 == 0 {
            pair.reopen(&at);
        }
    }
    assert_eq!(
        refused_tried,
        refused.len(),
        "every block that must be refused should have been offered"
    );
    pair.reopen("the end");
    pair
}

/// Goes through a script the Go program wrote down: blocks offered for the
/// place after the newest block or for its own place, blocks taken off and
/// put back, and other branches measured.
fn go_through_written_events(file: &str) -> Pair {
    let file = read_json(&vectors().join(file));
    let answers = &file["answers"];
    let network = network_from(&answers["settings"]);
    let engine = WrittenDownHashes::from(answers.get("randomx"));
    let block_from = |value: &Value| {
        decode_block_from_peer(value.to_string().as_bytes(), &network)
            .expect("the block is well-formed")
    };
    let blocks_from = |value: &Value, name: &str| -> Vec<Block> {
        list(value, name).iter().map(block_from).collect()
    };
    let mut pair = Pair::new(network.clone());
    pair.compare("the first block");
    for (number, event) in list(answers, "events").iter().enumerate() {
        let at = format!("event {} ({})", number + 1, text(event, "note"));
        if let Some(details) = event.get("offer").filter(|details| !details.is_null()) {
            let store = details["store_tried"].as_bool().expect("a yes or no");
            pair.offer(&at, &block_from(&details["block"]), &engine, store);
        } else if let Some(details) = event.get("roll_back").filter(|details| !details.is_null()) {
            pair.roll_back(&at, whole(details, "to_height"));
        } else if let Some(details) = event.get("put_back").filter(|details| !details.is_null()) {
            pair.put_back(
                &at,
                whole(details, "ancestor_height"),
                blocks_from(details, "blocks"),
                &engine,
            );
        } else if let Some(details) = event.get("measure").filter(|details| !details.is_null()) {
            let served = blocks_from(details, "served");
            let batch_size = usize::try_from(whole(details, "batch_size")).expect("a size");
            let fetch = |start: i64| -> Vec<Block> {
                let wanted = served.iter().filter(|block| block.height >= start);
                if batch_size == 0 {
                    wanted.cloned().collect()
                } else {
                    wanted.take(batch_size).cloned().collect()
                }
            };
            let to_beat: u128 = text(details, "work_to_beat").parse().expect("work");
            let measured_in_file = pair.stored().measure_candidate_branch(
                &mut fetch.clone(),
                whole(details, "ancestor_height"),
                text(details, "ancestor_hash"),
                whole(details, "peer_tip_height"),
                to_beat,
                &engine,
            );
            let measured_in_memory = pair.memory.measure_candidate_branch(
                &mut fetch.clone(),
                whole(details, "ancestor_height"),
                text(details, "ancestor_hash"),
                whole(details, "peer_tip_height"),
                to_beat,
                &engine,
            );
            pair.same(
                &at,
                "the work found in the branch",
                measured_in_file,
                measured_in_memory,
            );
        } else {
            panic!("{at}: the event says nothing of what was done");
        }
        pair.compare(&at);
        // The node is stopped and started after every seventh event, so
        // that it starts on a chain in every kind of state the script
        // reaches: just after a block was replaced, after blocks were taken
        // off, after a switch that failed part-way.
        if number % 7 == 6 {
            pair.reopen(&at);
        }
    }
    pair.reopen("the end");
    pair
}

#[test]
fn the_small_chain_ends_the_same_in_a_file_as_in_memory() {
    let pair = go_through_a_written_chain("small_chain.json");
    assert_eq!(pair.memory.height(), 100);
    println!(
        "the small chain: {} things compared, the node stopped and started {} times",
        pair.compared, pair.reopened
    );
    assert!(
        pair.compared > 2_000,
        "too little was compared: {}",
        pair.compared
    );
}

#[test]
fn a_chain_that_starts_from_a_bitcoin_block_ends_the_same_in_a_file_as_in_memory() {
    let pair = go_through_a_written_chain("anchored_chain.json");
    assert_eq!(pair.memory.height(), 30);
    println!(
        "the anchored chain: {} things compared, the node stopped and started {} times",
        pair.compared, pair.reopened
    );
}

#[test]
fn blocks_replaced_taken_off_and_put_back_end_the_same_in_a_file_as_in_memory() {
    let pair = go_through_written_events("replaced_chain.json");
    println!(
        "the replaced chain: {} things compared, the node stopped and started {} times",
        pair.compared, pair.reopened
    );
    assert!(pair.reopened >= 10);
    assert!(
        pair.compared > 1_500,
        "too little was compared: {}",
        pair.compared
    );
}

#[test]
fn a_branch_with_its_own_key_blocks_is_measured_the_same_from_a_file_as_from_memory() {
    let pair = go_through_written_events("branch_keys.json");
    println!(
        "the branch with its own key blocks: {} things compared, the node stopped and started {} times",
        pair.compared, pair.reopened
    );
}

/// The chain of the development network, 9,231 blocks with 17 transfers,
/// stored in a file and in memory at once. The proofs of work are taken on
/// trust here; they are checked where the chain in memory is held to the Go
/// program.
#[test]
fn the_development_chain_ends_the_same_in_a_file_as_in_memory() {
    let folder = vectors().join("devnet_chain");
    let manifest = read_json(&folder.join("manifest.json"));
    let mut network = Network::devnet_as_go();
    network.anchor = Anchor {
        bitcoin_height: whole(&manifest, "bitcoin_anchor_height"),
        ..Anchor::default()
    };
    network.genesis_timestamp = 0;
    network
        .use_anchor_header(text(&manifest, "bitcoin_anchor_header"))
        .expect("the anchor is a Bitcoin block header");
    let last_height = whole(&manifest, "last_height");
    let mut pair = Pair::new(network);
    let started = std::time::Instant::now();
    for file in list(&manifest, "files") {
        let raw = std::fs::read(folder.join(text(file, "file"))).expect("a file of blocks");
        let batch: Vec<Block> = decode_block_batch_from_peer(&raw).expect("a list of blocks");
        for block in batch
            .into_iter()
            .filter(|block| block.height >= 1 && block.height <= last_height)
        {
            let at = format!("block #{}", block.height);
            let now = block.timestamp;
            let verdict = pair.stored().judge(&block, now, &EveryProofTrusted);
            assert_eq!(verdict, Verdict::Sound, "{at}: judged from the file");
            let transfers = block.transactions.len() > 1;
            let height = block.height;
            pair.stored
                .as_mut()
                .expect("the file is open")
                .store(block.clone(), &EveryProofTrusted)
                .unwrap_or_else(|error| panic!("{at}: not stored in the file: {error}"));
            pair.memory
                .store(block, &EveryProofTrusted)
                .unwrap_or_else(|error| panic!("{at}: not stored in memory: {error}"));
            // Everything is compared around every block that moves coins,
            // and now and then besides.
            if transfers || height % 500 == 0 {
                pair.compare(&at);
            }
            if height % 3_000 == 0 {
                pair.reopen(&at);
            }
        }
    }
    assert_eq!(pair.memory.height(), last_height);
    assert_eq!(pair.memory.tip().hash, text(&manifest, "last_hash"));
    pair.reopen("the end");
    println!(
        "the development chain: {} blocks stored in a file in {:.0?}, {} things compared, the node stopped and started {} times",
        last_height,
        started.elapsed(),
        pair.compared,
        pair.reopened
    );
}
