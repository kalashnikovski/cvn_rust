//! Every answer file is put to the Rust code, case by case.
//!
//! The answer files in `vectors/` hold questions and the Go program's own
//! answers to them. Each test here asks the Rust code the same questions and
//! lists every answer that differs. A test prints how many answers it
//! compared, so that "nothing differs" is never said of an empty file.

use std::fmt::Debug;
use std::path::PathBuf;

use cvn_core::address::{
    address_checksum, address_of_public_key, address_with_body, complete_older_address,
    looks_like_address,
};
use cvn_core::amount::{
    AmountError, MAX_AMOUNT_UNITS, UNITS_PER_CVN, add_units, format_units, parse_cvn,
};
use cvn_core::block::{
    block_hash, block_size_bytes, block_work, check_block_format, check_reward_format,
    header_encoding, pow_commitment, reward_transaction_id, transactions_digest,
};
use cvn_core::difficulty::{
    self, exp_step_factor, hash_meets_difficulty, launch_ramp_gap, retarget_anchored, target_hex,
};
use cvn_core::economics;
use cvn_core::hash::{decode_hex, hex_lower, sha256};
use cvn_core::network::Network;
use cvn_core::signature::{curve_order, half_order, public_key_of, sign, verify_signature};
use cvn_core::transfer::{check_transfer_standalone, content_digest, signing_body, transaction_id};
use cvn_core::wire::{Block, decode_block_from_peer, decode_transfer_from_peer};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Reading an answer file
// ---------------------------------------------------------------------------

fn answers(file: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vectors")
        .join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut whole: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    whole["answers"].take()
}

fn text<'a>(case: &'a Value, name: &str) -> &'a str {
    case[name]
        .as_str()
        .unwrap_or_else(|| panic!("{name} is not a text in {case}"))
}

fn whole(case: &Value, name: &str) -> i64 {
    case[name]
        .as_i64()
        .unwrap_or_else(|| panic!("{name} is not a whole number in {case}"))
}

fn flag(case: &Value, name: &str) -> bool {
    case[name]
        .as_bool()
        .unwrap_or_else(|| panic!("{name} is not true or false in {case}"))
}

fn cases<'a>(answers: &'a Value, name: &str) -> &'a [Value] {
    answers[name]
        .as_array()
        .unwrap_or_else(|| panic!("{name} is not a list"))
}

/// A message from an answer file: as text, or as hex where its bytes are not
/// valid text.
fn wire(case: &Value) -> Vec<u8> {
    let hex = text(case, "wire_hex");
    if hex.is_empty() {
        text(case, "wire").as_bytes().to_vec()
    } else {
        decode_hex(hex).expect("wire_hex is hex")
    }
}

/// Every answer that differs, gathered so that one run shows them all.
#[derive(Default)]
struct Differences {
    compared: usize,
    found: Vec<String>,
}

impl Differences {
    fn check<T: PartialEq + Debug>(&mut self, case: &str, what: &str, rust: T, go: T) {
        self.compared += 1;
        if rust != go {
            self.found.push(format!(
                "{case}: {what}\n      rust: {rust:?}\n        go: {go:?}"
            ));
        }
    }

    fn finish(self, what: &str) {
        println!(
            "{what}: {} answers compared, {} differ",
            self.compared,
            self.found.len()
        );
        assert!(
            self.compared > 0,
            "{what}: the answer file held nothing to compare"
        );
        assert!(
            self.found.is_empty(),
            "{what}: {} of {} answers differ\n  {}",
            self.found.len(),
            self.compared,
            self.found.join("\n  ")
        );
    }
}

/// The text of a refusal, or nothing where there was none.
fn refusal<T, E: ToString>(result: &Result<T, E>) -> String {
    result
        .as_ref()
        .err()
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// The made-up addresses the tests pay to: the same one every time for the
/// same name. Nobody holds a key for them.
fn test_address(name: &str) -> String {
    address_with_body(&hex_lower(
        &sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

// ---------------------------------------------------------------------------
// Amounts
// ---------------------------------------------------------------------------

#[test]
fn amounts_are_read_shown_and_added_as_the_go_program_does() {
    let answers = answers("amounts.json");
    let mut differences = Differences::default();
    differences.check(
        "constants",
        "units in one CVN",
        UNITS_PER_CVN,
        whole(&answers, "units_per_cvn"),
    );
    differences.check(
        "constants",
        "the most that can exist",
        MAX_AMOUNT_UNITS,
        whole(&answers, "max_amount_units"),
    );

    for case in cases(&answers, "typed_by_a_person") {
        let typed = text(case, "text");
        let read = parse_cvn(typed);
        // A point with no digit on either side of it. The Go program's
        // answer there, nought and no refusal, is number 9 in `PARITY.md`;
        // the Rust program is mended and says it is not a number.
        if typed.trim() == "." {
            assert_eq!(
                (whole(case, "units"), text(case, "error")),
                (0, ""),
                "{typed:?}: the Go program's answer is no longer the one that was mended"
            );
            differences.check(
                typed,
                "refusal of a point alone",
                read,
                Err(AmountError::NotANumber(".".to_string())),
            );
            continue;
        }
        differences.check(
            typed,
            "units",
            *read.as_ref().unwrap_or(&0),
            whole(case, "units"),
        );
        differences.check(
            typed,
            "refusal",
            refusal(&read),
            text(case, "error").to_string(),
        );
    }
    for case in cases(&answers, "shown_to_a_person") {
        let units = whole(case, "units");
        differences.check(
            &units.to_string(),
            "shown",
            format_units(units),
            text(case, "text").to_string(),
        );
    }
    for case in cases(&answers, "read_from_a_message") {
        // The Go program read each of these as the one field of a small
        // object. An output of a transfer has such a field.
        let document = text(case, "document");
        let message = format!("{{\"outputs\":[{document}]}}");
        let read = decode_transfer_from_peer(message.as_bytes());
        differences.check(
            document,
            "whether it is read at all",
            read.is_ok(),
            text(case, "decode_error").is_empty(),
        );
        let amount = read
            .map(|transfer| transfer.outputs[0].amount)
            .unwrap_or_default();
        differences.check(document, "units", amount.units(), whole(case, "units"));
        differences.check(
            document,
            "may be a coin",
            amount.is_spendable(),
            flag(case, "spendable"),
        );
        differences.check(
            document,
            "may be a fee",
            amount.is_valid_fee(),
            flag(case, "valid_fee"),
        );
    }
    for case in cases(&answers, "added") {
        let (a, b) = (whole(case, "a"), whole(case, "b"));
        let sum = add_units(a, b);
        differences.check(
            &format!("{a} + {b}"),
            "sum",
            *sum.as_ref().unwrap_or(&0),
            whole(case, "sum"),
        );
        differences.check(
            &format!("{a} + {b}"),
            "refusal",
            refusal(&sum),
            text(case, "error").to_string(),
        );
    }
    differences.finish("amounts");
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

#[test]
fn addresses_are_made_and_judged_as_the_go_program_does() {
    let answers = answers("addresses.json");
    let mut differences = Differences::default();
    for case in cases(&answers, "address_of_a_public_key") {
        let key = text(case, "public_key");
        let address = address_of_public_key(key);
        differences.check(
            key,
            "address",
            address.clone().unwrap_or_default(),
            text(case, "address").to_string(),
        );
        differences.check(
            key,
            "refusal",
            refusal(&address),
            text(case, "error").to_string(),
        );
    }
    for case in cases(&answers, "checksum_of_a_body") {
        let body = text(case, "body");
        differences.check(
            body,
            "checksum",
            address_checksum(body),
            text(case, "checksum").to_string(),
        );
    }
    for case in cases(&answers, "is_it_an_address") {
        let candidate = text(case, "text");
        differences.check(
            candidate,
            "is an address",
            looks_like_address(candidate),
            flag(case, "is_an_address"),
        );
    }
    for case in cases(&answers, "older_address_completed") {
        let older = text(case, "text");
        let completed = complete_older_address(older);
        differences.check(
            older,
            "was completed",
            completed.is_some(),
            flag(case, "changed"),
        );
        differences.check(
            older,
            "completed",
            completed.unwrap_or_else(|| older.to_string()),
            text(case, "completed").to_string(),
        );
    }
    for case in cases(&answers, "test_addresses") {
        let name = text(case, "name");
        differences.check(
            name,
            "test address",
            test_address(name),
            text(case, "address").to_string(),
        );
    }
    differences.finish("addresses");
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------

/// The cases of the signature check where the Rust program no longer
/// answers as the Go program does: forms of a key or a number that the
/// transfer format refuses, which the Go program's check by itself takes
/// (number 11 in `PARITY.md`, mended in the Rust program on Nikola's word).
const ODD_FORMS_NO_LONGER_TAKEN: [&str; 4] = [
    "odd form: the key in capital letters",
    "odd form: the numbers in capital letters",
    "odd form: a plus sign before the first number",
    "odd form: noughts before the first number",
];

#[test]
fn signatures_are_checked_and_made_as_the_go_program_does() {
    let answers = answers("signatures.json");
    let mut differences = Differences::default();
    differences.check(
        "constants",
        "order of the curve",
        format!("{:064x}", curve_order()),
        text(&answers, "order_of_the_curve").to_string(),
    );
    differences.check(
        "constants",
        "half the order",
        format!("{:064x}", half_order()),
        text(&answers, "half_the_order").to_string(),
    );

    let keys = cases(&answers, "keys");
    for key in keys {
        let name = text(key, "name");
        let private = text(key, "private_key");
        let from_phrase = hex_lower(&sha256(
            format!("CVN answer key, never to hold coins: {name}").as_bytes(),
        ));
        differences.check(
            name,
            "private key from its phrase",
            from_phrase,
            private.to_string(),
        );
        differences.check(
            name,
            "public key",
            public_key_of(private).unwrap_or_default(),
            text(key, "public_key").to_string(),
        );
        differences.check(
            name,
            "address",
            address_of_public_key(text(key, "public_key")).unwrap_or_default(),
            text(key, "address").to_string(),
        );
    }
    let mut odd_forms_refused = 0;
    for case in cases(&answers, "checked") {
        let valid = verify_signature(
            text(case, "public_key"),
            text(case, "message"),
            text(case, "r"),
            text(case, "s"),
        );
        // The four forms the Go program's check takes and the transfer
        // format refuses before the check is reached. The Go program's
        // answer to each, "valid", is number 11 in `PARITY.md`; the Rust
        // program's check is mended and takes none of them.
        if ODD_FORMS_NO_LONGER_TAKEN.contains(&text(case, "name")) {
            assert!(
                flag(case, "valid"),
                "{}: the Go program's answer is no longer the one that was mended",
                text(case, "name")
            );
            odd_forms_refused += 1;
            differences.check(text(case, "name"), "refused, as mended", valid, false);
            continue;
        }
        differences.check(text(case, "name"), "valid", valid, flag(case, "valid"));
    }
    assert_eq!(
        odd_forms_refused,
        ODD_FORMS_NO_LONGER_TAKEN.len(),
        "the answer file no longer holds every odd form that was mended"
    );
    for case in cases(&answers, "fixed_signatures") {
        let key = keys
            .iter()
            .find(|key| key["name"] == case["key"])
            .expect("the key is among the keys");
        let message = text(case, "message");
        let made = sign(text(key, "private_key"), message).expect("a test key signs");
        let name = format!("{} signs {message:?}", text(key, "name"));
        differences.check(
            &name,
            "signature",
            made.clone(),
            (text(case, "r").to_string(), text(case, "s").to_string()),
        );
        differences.check(
            &name,
            "its own check",
            verify_signature(text(key, "public_key"), message, &made.0, &made.1),
            true,
        );
    }
    differences.finish("signatures");
}

// ---------------------------------------------------------------------------
// Transfers
// ---------------------------------------------------------------------------

#[test]
fn transfers_are_read_and_judged_as_the_go_program_does() {
    let answers = answers("transfers.json");
    let network = Network::devnet_as_go();
    let mut differences = Differences::default();
    differences.check(
        "constants",
        "smallest output",
        network.minimum_output_units(),
        whole(&answers, "smallest_output_units"),
    );
    let (mut read, mut unread) = (0, 0);
    for case in cases(&answers, "cases") {
        let name = text(case, "name");
        let decoded = decode_transfer_from_peer(&wire(case));
        differences.check(
            name,
            "whether it is read at all",
            decoded.is_ok(),
            text(case, "decode_error").is_empty(),
        );
        let Ok(transfer) = decoded else {
            unread += 1;
            continue;
        };
        read += 1;
        differences.check(
            name,
            "what is signed",
            signing_body(&network, &transfer),
            text(case, "signing_body").to_string(),
        );
        differences.check(
            name,
            "identifier",
            transaction_id(&network, &transfer),
            text(case, "computed_id").to_string(),
        );
        differences.check(
            name,
            "content digest",
            content_digest(&network, &transfer),
            text(case, "content_digest").to_string(),
        );
        let size = cvn_core::block::transaction_size_bytes(&network, &transfer);
        differences.check(
            name,
            "size",
            i64::try_from(size).unwrap_or(-1),
            whole(case, "size_bytes"),
        );
        let verdict = check_transfer_standalone(&network, &transfer);
        differences.check(
            name,
            "sender",
            verdict.clone().unwrap_or_default(),
            text(case, "sender").to_string(),
        );
        differences.check(
            name,
            "refusal",
            refusal(&verdict),
            text(case, "error").to_string(),
        );
        differences.check(
            name,
            "written again",
            transfer.to_json(),
            text(case, "written_again").to_string(),
        );
    }
    assert!(
        read > 50 && unread > 20,
        "the file should hold many messages of both kinds; it held {read} read and {unread} unread"
    );
    differences.finish("transfers");
}

// ---------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------

#[test]
fn blocks_are_read_and_measured_as_the_go_program_does() {
    let answers = answers("blocks.json");
    let network = Network::devnet_as_go();
    let mut differences = Differences::default();
    for case in cases(&answers, "cases") {
        let name = text(case, "name");
        let decoded = decode_block_from_peer(&wire(case), &network);
        differences.check(
            name,
            "whether it is read at all",
            decoded.is_ok(),
            text(case, "decode_error").is_empty(),
        );
        let Ok(block) = decoded else { continue };
        let digest = transactions_digest(&network, block.height, &block.transactions);
        differences.check(
            name,
            "header text",
            header_encoding(&block, &digest),
            text(case, "header_encoding").to_string(),
        );
        differences.check(
            name,
            "digest of the transactions",
            digest,
            text(case, "transactions_digest").to_string(),
        );
        let hash = block_hash(&network, &block);
        differences.check(
            name,
            "identifier is its own",
            block.hash == hash,
            flag(case, "hash_is_its_own"),
        );
        differences.check(
            name,
            "identifier",
            hash,
            text(case, "computed_hash").to_string(),
        );
        differences.check(
            name,
            "what mining commits to",
            pow_commitment(&network, &block),
            text(case, "pow_commitment").to_string(),
        );
        differences.check(
            name,
            "size",
            i64::try_from(block_size_bytes(&network, &block)).unwrap_or(-1),
            whole(case, "size_bytes"),
        );
        differences.check(
            name,
            "work",
            block_work(&block).to_string(),
            text(case, "work").to_string(),
        );
        differences.check(
            name,
            "shape",
            refusal(&check_block_format(&block)),
            text(case, "format_error").to_string(),
        );
        differences.check(
            name,
            "written again",
            block.to_json(),
            text(case, "written_again").to_string(),
        );
    }
    for case in cases(&answers, "reward_names") {
        let (height, uniqueness) = (whole(case, "height"), text(case, "uniqueness"));
        differences.check(
            &format!("{height} {uniqueness:?}"),
            "reward name",
            reward_transaction_id(height, uniqueness),
            text(case, "id").to_string(),
        );
    }
    for case in cases(&answers, "reward_format") {
        let name = text(case, "name");
        let reward = decode_transfer_from_peer(case["reward"].to_string().as_bytes())
            .expect("the reward is well-formed");
        let block = Block {
            height: whole(case, "block_height"),
            timestamp: whole(case, "block_timestamp"),
            ..Block::default()
        };
        differences.check(
            name,
            "reward shape",
            refusal(&check_reward_format(&reward, &block)),
            text(case, "error").to_string(),
        );
    }
    differences.finish("blocks");
}

// ---------------------------------------------------------------------------
// Difficulty
// ---------------------------------------------------------------------------

#[test]
fn the_difficulty_rule_gives_the_go_programs_figures() {
    let answers = answers("difficulty.json");
    let network = Network::devnet_as_go();
    let mut differences = Differences::default();
    for (name, rust) in [
        ("target_seconds", difficulty::HEARTBEAT_TARGET_SECONDS),
        ("window", difficulty::HEARTBEAT_WINDOW),
        ("max_solve_seconds", difficulty::HEARTBEAT_MAX_SOLVE_SECONDS),
        (
            "min_difficulty_where_none_is_named",
            difficulty::HEARTBEAT_MIN_DIFFICULTY,
        ),
        ("max_difficulty", difficulty::HEARTBEAT_MAX_DIFFICULTY),
        (
            "stall_after_seconds",
            difficulty::HEARTBEAT_STALL_AFTER_SECONDS,
        ),
        (
            "stall_step_seconds",
            difficulty::HEARTBEAT_STALL_STEP_SECONDS,
        ),
        (
            "max_future_drift_seconds",
            difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS,
        ),
        ("launch_blocks", difficulty::HEARTBEAT_LAUNCH_BLOCKS),
        ("ramp_blocks", difficulty::HEARTBEAT_RAMP_BLOCKS),
        ("drift_damping", difficulty::HEARTBEAT_DRIFT_DAMPING),
        (
            "drift_limit_percent",
            difficulty::HEARTBEAT_DRIFT_LIMIT_PERCENT,
        ),
        ("fraction_bits", i64::from(difficulty::EXP_FRACTION_BITS)),
        (
            "min_difficulty_on_this_network",
            network.min_difficulty_at(5),
        ),
    ] {
        differences.check("constants", name, rust, whole(&answers, name));
    }
    for case in cases(&answers, "targets") {
        let level = whole(case, "difficulty");
        differences.check(
            &level.to_string(),
            "target",
            target_hex(level),
            text(case, "target").to_string(),
        );
    }
    for case in cases(&answers, "hash_meets_difficulty") {
        let meets = hash_meets_difficulty(
            &network,
            text(case, "hash"),
            whole(case, "height"),
            whole(case, "difficulty"),
        );
        differences.check(text(case, "name"), "meets", meets, flag(case, "meets"));
    }
    for case in cases(&answers, "e_to_a_power") {
        let (numerator, denominator) = (whole(case, "numerator"), whole(case, "denominator"));
        let factor = exp_step_factor(numerator, denominator).to_string();
        differences.check(
            &format!("e^({numerator}/{denominator})"),
            "factor",
            factor,
            text(case, "factor").to_string(),
        );
    }
    for case in cases(&answers, "retarget") {
        let rust = retarget_anchored(
            flag(case, "exponential_steps"),
            whole(case, "parent_difficulty"),
            whole(case, "parent_solve_seconds"),
            whole(case, "gap_seconds"),
            whole(case, "drift_seconds"),
            whole(case, "minimum_difficulty"),
        );
        differences.check(
            &case.to_string(),
            "difficulty",
            rust,
            whole(case, "difficulty"),
        );
    }
    for case in cases(&answers, "launch_ramp") {
        let (height, gap) = (whole(case, "height"), whole(case, "gap_seconds"));
        differences.check(
            &format!("height {height}, gap {gap}"),
            "counted as",
            launch_ramp_gap(height, gap),
            whole(case, "counted_as"),
        );
    }
    differences.finish("difficulty");
}

// ---------------------------------------------------------------------------
// Rewards, the vault, the sweep and the limits
// ---------------------------------------------------------------------------

#[test]
fn rewards_sweeps_and_accounting_give_the_go_programs_figures() {
    let answers = answers("economics.json");
    let network = Network::devnet_as_go();
    let figures = &network.economics;
    let mut differences = Differences::default();
    for (name, rust) in [
        ("block_seconds", figures.block_seconds),
        ("epoch_blocks", figures.epoch_blocks),
        ("emission_epochs", figures.emission_epochs),
        ("initial_reward_units", figures.initial_reward_units),
        ("sweep_interval_blocks", figures.sweep_interval_blocks),
        ("sweep_divisor", figures.sweep_divisor),
        ("vault_payout_blocks", figures.vault_payout_blocks),
        ("min_output_units", figures.min_output_units),
        ("reorg_limit_blocks", figures.reorg_limit_blocks),
    ] {
        differences.check(
            "the network's figures",
            name,
            rust,
            whole(&answers["economics"], name),
        );
    }
    let (paid_count, paid_bytes) = network.paid_transfer_limits();
    for (name, rust) in [
        ("emission_end_height", figures.emission_end_height()),
        ("total_supply_units", figures.total_supply_units()),
        ("max_block_bytes", network.max_block_bytes),
        (
            "block_reward_reserve_bytes",
            economics::BLOCK_REWARD_RESERVE_BYTES,
        ),
        (
            "block_transfer_budget_bytes",
            network.block_transfer_budget_bytes(),
        ),
        (
            "max_transactions_in_a_block",
            economics::TX_MAX_PER_BLOCK as i64,
        ),
        ("max_inputs", economics::TX_MAX_INPUTS as i64),
        ("max_outputs", economics::TX_MAX_OUTPUTS as i64),
        (
            "max_address_length",
            economics::TX_MAX_ADDRESS_LENGTH as i64,
        ),
        ("max_reward_outputs", economics::REWARD_MAX_OUTPUTS as i64),
        (
            "max_reward_name_suffix",
            economics::REWARD_ID_SUFFIX_MAX as i64,
        ),
        (
            "free_share_of_a_block_one_in",
            economics::FREE_SHARE_OF_BLOCK,
        ),
        ("paid_transfers_at_most", paid_count as i64),
        ("paid_bytes_at_most", paid_bytes),
        ("smallest_output_units", network.minimum_output_units()),
    ] {
        differences.check("limits", name, rust, whole(&answers, name));
    }
    differences.check(
        "limits",
        "a reorg of 100",
        network.reorg_depth_allowed(100),
        flag(&answers, "reorg_of_100_allowed"),
    );
    differences.check(
        "limits",
        "a reorg of 101",
        network.reorg_depth_allowed(101),
        flag(&answers, "reorg_of_101_allowed"),
    );
    for (name, rust) in [
        (
            "reward_public_key_marker",
            economics::REWARD_PUBLIC_KEY_MARKER,
        ),
        (
            "reward_signature_marker",
            economics::REWARD_SIGNATURE_MARKER,
        ),
        (
            "genesis_transaction_id",
            cvn_core::genesis::GENESIS_TRANSACTION_ID,
        ),
        ("genesis_recipient", cvn_core::genesis::GENESIS_RECIPIENT),
        ("empty_uncle_hash", cvn_core::block::EMPTY_UNCLE_HASH),
        ("empty_uncle_miner", cvn_core::block::EMPTY_UNCLE_MINER),
    ] {
        differences.check("fixed texts", name, rust, text(&answers, name));
    }
    for case in cases(&answers, "reward_at_height") {
        let height = whole(case, "height");
        differences.check(
            &format!("height {height}"),
            "reward",
            network.block_reward_units(height),
            whole(case, "units"),
        );
    }
    for case in cases(&answers, "sweep_amounts") {
        let units = whole(case, "units");
        differences.check(
            &format!("a coin of {units}"),
            "set aside and stays",
            network.sweep_amounts(units),
            (whole(case, "set_aside"), whole(case, "stays")),
        );
    }
    for case in cases(&answers, "account_for_block") {
        let account = network.account_for_block(
            whole(case, "height"),
            whole(case, "fee_units"),
            whole(case, "vault_before_units"),
        );
        let rust = [
            account.reward_units,
            account.vault_payout_units,
            account.miner_fee_units,
            account.vault_after_units,
            account.miner_allowance_units(),
        ];
        let go = [
            "reward_units",
            "vault_payout_units",
            "miner_fee_units",
            "vault_after_units",
            "miner_allowance_units",
        ]
        .map(|name| whole(case, name));
        differences.check(&case.to_string(), "accounting", rust, go);
    }
    differences.finish("economics");
}

// ---------------------------------------------------------------------------
// Proof of work
// ---------------------------------------------------------------------------

/// Answers with the RandomX hashes the Go program wrote down, and has no
/// answer for anything else. The Rust program has no RandomX of its own yet;
/// with this, everything around the hash is still held to the Go program:
/// which key, which bytes are hashed, and how the result is compared.
struct WrittenDownHashes(Vec<(Vec<u8>, Vec<u8>, [u8; 32])>);

impl cvn_core::pow::RandomX for WrittenDownHashes {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0
            .iter()
            .find(|(known_key, known_input, _)| known_key == key && known_input == input)
            .map(|(_, _, hash)| *hash)
    }
}

#[test]
fn proof_of_work_is_put_together_and_judged_as_the_go_program_does() {
    use cvn_core::pow::{self, checked_work_value, judge_proof, pow_blob, work_value};
    let answers = answers("proof_of_work.json");
    let network = Network::devnet_as_go();
    let mut differences = Differences::default();
    for (name, rust) in [
        ("key_epoch_blocks", network.key_epoch_blocks),
        ("key_lag_blocks", network.key_lag_blocks),
        ("blob_size", pow::POW_BLOB_SIZE as i64),
        ("blob_nonce_offset", pow::POW_BLOB_NONCE_OFFSET as i64),
        ("nonce_limit", pow::POW_NONCE_LIMIT),
    ] {
        differences.check("constants", name, rust, whole(&answers, name));
    }
    for case in cases(&answers, "key_height") {
        let height = whole(case, "height");
        differences.check(
            &format!("height {height}"),
            "key height",
            network.pow_key_height(height),
            whole(case, "key_height"),
        );
    }
    for case in cases(&answers, "at_height") {
        let height = whole(case, "height");
        let algorithm = match network.pow_algorithm_at(height) {
            cvn_core::network::PowAlgorithm::Sha256 => "sha256",
            cvn_core::network::PowAlgorithm::RandomX => "randomx",
        };
        differences.check(
            &format!("height {height}"),
            "algorithm",
            algorithm,
            text(case, "algorithm"),
        );
        differences.check(
            &format!("height {height}"),
            "lowest difficulty",
            network.min_difficulty_at(height),
            whole(case, "min_difficulty"),
        );
    }
    for case in cases(&answers, "blobs") {
        let commitment = text(case, "commitment");
        let nonce = u32::try_from(whole(case, "nonce")).expect("a nonce fits in four bytes");
        let blob = pow_blob(commitment, nonce);
        differences.check(
            &format!("{commitment:?} nonce {nonce}"),
            "was made",
            blob.is_some(),
            flag(case, "made"),
        );
        differences.check(
            &format!("{commitment:?} nonce {nonce}"),
            "blob",
            blob.map(|blob| hex_lower(&blob)).unwrap_or_default(),
            text(case, "blob").to_string(),
        );
    }

    let mut written_down = Vec::new();
    for case in cases(&answers, "randomx") {
        let hash: [u8; 32] = decode_hex(text(case, "hash"))
            .expect("hex")
            .try_into()
            .expect("32 bytes");
        differences.check(
            text(case, "input"),
            "the number a hash stands for",
            work_value(&hash),
            text(case, "work_value").to_string(),
        );
        written_down.push((
            decode_hex(text(case, "key")).expect("hex"),
            decode_hex(text(case, "input")).expect("hex"),
            hash,
        ));
    }
    for case in cases(&answers, "block_proofs") {
        if let (Some(key), Some(blob)) = (
            decode_hex(text(case, "key_block_hash")),
            decode_hex(text(case, "blob")).filter(|blob| !blob.is_empty()),
        ) {
            let mut hash: [u8; 32] = decode_hex(text(case, "work_value"))
                .expect("hex")
                .try_into()
                .expect("32 bytes");
            hash.reverse();
            written_down.push((key, blob, hash));
        }
    }
    let engine = WrittenDownHashes(written_down);
    for case in cases(&answers, "node_check_gives_no_answer") {
        let (key, input) = (
            decode_hex(text(case, "key")).expect("hex"),
            decode_hex(text(case, "input")).expect("hex"),
        );
        // An engine that would answer anything shows that it is the check,
        // not the engine, that gives no answer.
        struct AnswersAnything;
        impl cvn_core::pow::RandomX for AnswersAnything {
            fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
                Some([7; 32])
            }
        }
        differences.check(
            &case.to_string(),
            "answered",
            checked_work_value(&AnswersAnything, &key, &input).is_some(),
            flag(case, "answered"),
        );
    }
    for case in cases(&answers, "block_proofs") {
        let block = decode_block_from_peer(case["block"].to_string().as_bytes(), &network)
            .expect("the block is well-formed");
        let name = format!("a block with nonce {}", block.nonce);
        let difficulty = whole(case, "difficulty");
        differences.check(
            &name,
            "target",
            target_hex(difficulty),
            text(case, "target").to_string(),
        );
        let nonce = u32::try_from(block.nonce).ok();
        let blob = nonce
            .and_then(|nonce| pow_blob(&pow_commitment(&network, &block), nonce))
            .map(|blob| hex_lower(&blob))
            .unwrap_or_default();
        differences.check(&name, "blob", blob, text(case, "blob").to_string());
        let verdict = judge_proof(
            &network,
            &block,
            difficulty,
            text(case, "key_block_hash"),
            &engine,
        );
        differences.check(
            &name,
            "valid and checked",
            (verdict.valid, verdict.checked),
            (flag(case, "valid"), flag(case, "checked")),
        );
    }
    differences.finish("proof of work");
}

// ---------------------------------------------------------------------------
// Bitcoin headers
// ---------------------------------------------------------------------------

#[test]
fn bitcoin_headers_and_targets_are_read_as_the_go_program_reads_them() {
    use cvn_core::bitcoin::{
        self, BitcoinHeader, compact_from_target, compact_target, next_bitcoin_bits,
        parse_bitcoin_header,
    };
    let answers = answers("bitcoin.json");
    let mut differences = Differences::default();
    for (name, rust) in [
        ("period_blocks", bitcoin::BITCOIN_PERIOD_BLOCKS),
        ("period_seconds", bitcoin::BITCOIN_PERIOD_SECONDS),
        ("easiest_bits", i64::from(bitcoin::BITCOIN_EASIEST_BITS)),
        (
            "anchor_easiest_bits",
            i64::from(bitcoin::BITCOIN_ANCHOR_EASIEST_BITS),
        ),
        (
            "clock_allowance_seconds",
            difficulty::BITCOIN_CLOCK_ALLOWANCE,
        ),
        ("followed_from_height", bitcoin::BITCOIN_START_HEIGHT),
    ] {
        differences.check("constants", name, rust, whole(&answers, name));
    }
    let bits_of = |case: &Value, name: &str| {
        u32::try_from(whole(case, name)).expect("a compact target fits in four bytes")
    };
    for case in cases(&answers, "compact_to_target") {
        let bits = bits_of(case, "bits");
        let target = compact_target(bits);
        let name = format!("{bits:#010x}");
        differences.check(&name, "usable", target.is_some(), flag(case, "usable"));
        differences.check(
            &name,
            "target",
            target
                .as_ref()
                .map(|target| format!("{target:x}"))
                .unwrap_or_default(),
            text(case, "target").to_string(),
        );
        differences.check(
            &name,
            "written back",
            target.as_ref().map(compact_from_target).unwrap_or(0),
            bits_of(case, "written_back"),
        );
    }
    for case in cases(&answers, "target_to_compact") {
        let target = num_bigint_from_hex(text(case, "target"));
        differences.check(
            text(case, "target"),
            "compact form",
            compact_from_target(&target),
            bits_of(case, "bits"),
        );
    }
    for case in cases(&answers, "next_bits") {
        let next = next_bitcoin_bits(
            bits_of(case, "last_bits"),
            whole(case, "first_time"),
            whole(case, "last_time"),
        );
        differences.check(
            &case.to_string(),
            "next target",
            next,
            bits_of(case, "bits"),
        );
    }
    for case in cases(&answers, "offered_as_an_anchor") {
        let name = text(case, "name");
        let parsed = parse_bitcoin_header(text(case, "header"));
        let (hash, timestamp) = parsed.clone().unwrap_or_default();
        differences.check(name, "hash", hash, text(case, "hash").to_string());
        differences.check(name, "date", timestamp, whole(case, "timestamp"));
        differences.check(
            name,
            "refusal",
            refusal(&parsed),
            text(case, "error").to_string(),
        );
    }
    for case in cases(&answers, "followed") {
        let header = BitcoinHeader::decode(&decode_hex(text(case, "header")).expect("hex"))
            .expect("80 bytes");
        let name = text(case, "hash");
        differences.check(
            name,
            "hash",
            header.hash_hex(),
            text(case, "hash").to_string(),
        );
        differences.check(
            name,
            "block before",
            header.prev_hex(),
            text(case, "prev").to_string(),
        );
        differences.check(name, "date", header.time, whole(case, "time"));
        differences.check(name, "compact target", header.bits, bits_of(case, "bits"));
        differences.check(
            name,
            "meets its target",
            header.meets_its_target(),
            flag(case, "meets_its_target"),
        );
        differences.check(
            name,
            "work",
            header.work().to_string(),
            text(case, "work").to_string(),
        );
    }
    differences.finish("bitcoin");
}

/// A number written in hex, read with the test's own few lines so that the
/// library's reading is not what checks itself.
fn num_bigint_from_hex(hex: &str) -> cvn_core::bitcoin::Target {
    let padded = if hex.len() % 2 == 1 {
        format!("0{hex}")
    } else {
        hex.to_string()
    };
    cvn_core::bitcoin::Target::from_bytes_be(&decode_hex(&padded).expect("hex"))
}

// ---------------------------------------------------------------------------
// The first block
// ---------------------------------------------------------------------------

#[test]
fn a_networks_first_block_is_built_as_the_go_program_builds_it() {
    let answers = answers("genesis.json");
    let mut differences = Differences::default();
    let all = answers.as_array().expect("a list of cases");
    for case in all {
        let name = text(case, "name");
        let mut network = Network::devnet_as_go();
        differences.check(
            name,
            "network",
            network.name.as_str(),
            text(case, "network_name"),
        );
        let mut refused = String::new();
        if whole(case, "bitcoin_height") > 0 {
            network.anchor = cvn_core::network::Anchor {
                bitcoin_height: whole(case, "bitcoin_height"),
                not_before: whole(case, "not_before"),
                ..Default::default()
            };
            network.genesis_timestamp = 0;
            refused = refusal(&network.use_anchor_header(text(case, "bitcoin_header")));
        }
        differences.check(
            name,
            "refusal",
            refused.clone(),
            text(case, "error").to_string(),
        );
        if !refused.is_empty() {
            continue;
        }
        differences.check(
            name,
            "Bitcoin block",
            network.anchor.bitcoin_hash.as_str(),
            text(case, "bitcoin_hash"),
        );
        differences.check(
            name,
            "date of the first block",
            network.genesis_timestamp,
            whole(case, "genesis_timestamp"),
        );
        differences.check(
            name,
            "where the difficulty rule's clock starts",
            network.difficulty_clock_start(),
            whole(case, "difficulty_clock_start"),
        );
        differences.check(
            name,
            "header text",
            network.genesis_statement(),
            text(case, "statement").to_string(),
        );
        let go_block = decode_block_from_peer(case["block"].to_string().as_bytes(), &network)
            .expect("the block is well-formed");
        differences.check(name, "first block", network.genesis_block(), go_block);
    }
    differences.finish("genesis");
}
