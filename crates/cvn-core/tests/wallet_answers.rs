//! Giving, and choosing which coins a wallet moves, put to the answers the Go
//! program wrote (`vectors\wallet.json`, made by `answer_key_wallet_test.go`).
//!
//! Each test asks the Rust code every question of one section of the file and
//! lists every answer that differs, with the question. A test prints how many
//! answers it compared, so that "nothing differs" is never said of an empty
//! section. An error is compared as the text it is shown as.
//!
//! One difference is on purpose (number 9 in `PARITY.md`): Rust reads a point
//! alone (".") as no number, where Go reads it as nought. A gift typed as "."
//! is therefore refused for another reason: Go says the smallest amount that
//! can be given is so much, Rust says the amount must be a number of CVN. The
//! tests below expect exactly that for exactly that text and nothing else.

use std::path::PathBuf;

use cvn_core::amount::{Amount, MAX_AMOUNT_UNITS};
use cvn_core::choosing::{
    COMBINE_MAX_TRANSFERS, RENEW_HORIZON_BLOCKS, RENEW_URGENT_BLOCKS, describe_blocks_away,
    describe_coin_dates, earliest_sweep_block, plan_combine, plan_renewal,
};
use cvn_core::economics::TX_MAX_INPUTS;
use cvn_core::giving::{
    GIFT_SHARE_STEPS, GiftError, build_signed_transfer_with_gift, gift_from_what_was_typed,
    gift_in_words, parse_gift,
};
use cvn_core::network::Network;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::SpendableCoin;
use serde_json::Value;

// ---------------------------------------------------------------------------
// Reading the answer file
// ---------------------------------------------------------------------------

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/wallet.json");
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

/// The settings a profile names: the network, with the three figures of its
/// economics that a profile changes. What the profile says the program reads
/// from them is held to what the Rust program reads.
fn network_of(profiles: &[Value], name: &str) -> Network {
    let profile = profiles
        .iter()
        .find(|profile| text(profile, "name") == name)
        .unwrap_or_else(|| panic!("no profile called {name:?}"));
    let mut network = Network::named_as_go(text(profile, "base")).expect("a known network");
    network.economics.min_output_units = whole(profile, "min_output_units");
    network.economics.sweep_interval_blocks = whole(profile, "sweep_interval_blocks");
    network.economics.sweep_divisor = whole(profile, "sweep_divisor");
    assert_eq!(
        network.minimum_output_units(),
        whole(profile, "smallest_coin_units"),
        "{name}: the smallest coin"
    );
    assert_eq!(
        network.sweeps(),
        flag(profile, "sweeps"),
        "{name}: whether it sweeps"
    );
    network
}

/// A coin as the answer file writes it.
fn coin_of(coin: &Value) -> SpendableCoin {
    SpendableCoin {
        tx_id: text(coin, "tx_id").to_string(),
        index: whole(coin, "index"),
        amount: if flag(coin, "unusable") {
            Amount::unusable()
        } else {
            Amount::from_units(whole(coin, "units"))
        },
        held_units: whole(coin, "held_units"),
        sweep_at: whole(coin, "sweep_at"),
    }
}

/// The coins a rule of the answer file makes (`walletRule` in
/// `answer_key_wallet_test.go`). Coin i, from nought, has the number
/// (i * tx_multiplier) % count in five digits after the prefix; index
/// i % index_modulus; units units_base + (i * units_step) % units_modulus; a
/// date sweep_base + (i * sweep_step) % sweep_modulus when sweep_modulus is
/// above nought; held_units on every held_every'th coin when that is above
/// nought; and, on every unusable_every'th coin when that is above nought, an
/// amount that cannot be used.
fn coins_of_rule(rule: &Value) -> Vec<SpendableCoin> {
    let count = whole(rule, "count");
    let mut coins = Vec::new();
    for i in 0..count {
        let number = (i * whole(rule, "tx_multiplier")) % count;
        let mut coin = SpendableCoin {
            tx_id: format!("{}{:05}", text(rule, "tx_prefix"), number),
            index: i % whole(rule, "index_modulus"),
            amount: Amount::from_units(
                whole(rule, "units_base")
                    + (i * whole(rule, "units_step")) % whole(rule, "units_modulus"),
            ),
            held_units: 0,
            sweep_at: 0,
        };
        if whole(rule, "sweep_modulus") > 0 {
            coin.sweep_at = whole(rule, "sweep_base")
                + (i * whole(rule, "sweep_step")) % whole(rule, "sweep_modulus");
        }
        if whole(rule, "held_every") > 0 && i % whole(rule, "held_every") == 0 {
            coin.held_units = whole(rule, "held_units");
        }
        if whole(rule, "unusable_every") > 0 && i % whole(rule, "unusable_every") == 0 {
            coin.amount = Amount::unusable();
        }
        coins.push(coin);
    }
    coins
}

/// The coins of a case: those written out, and those a rule makes.
fn coins_of_case(case: &Value) -> Vec<SpendableCoin> {
    let mut coins: Vec<SpendableCoin> = cases(case, "coins").iter().map(coin_of).collect();
    if case["rule"].is_object() {
        coins.extend(coins_of_rule(&case["rule"]));
    }
    coins
}

/// The coins of a transfer's case: those written out, and a number of coins
/// of one amount named BULK_ and the number in five digits.
fn coins_of_transfer(case: &Value) -> Vec<SpendableCoin> {
    let mut coins: Vec<SpendableCoin> = cases(case, "coins").iter().map(coin_of).collect();
    if case["bulk"].is_object() {
        let bulk = &case["bulk"];
        for i in 0..whole(bulk, "count") {
            coins.push(SpendableCoin {
                tx_id: format!("BULK_{i:05}"),
                index: 0,
                amount: Amount::from_units(whole(bulk, "units")),
                held_units: 0,
                sweep_at: 0,
            });
        }
    }
    coins
}

fn names(groups: &[Vec<SpendableCoin>]) -> Vec<Vec<String>> {
    groups
        .iter()
        .map(|group| {
            group
                .iter()
                .map(|coin| coin_key(&coin.tx_id, coin.index))
                .collect()
        })
        .collect()
}

fn names_in_answer(groups: &Value) -> Vec<Vec<String>> {
    groups
        .as_array()
        .expect("groups are a list")
        .iter()
        .map(|group| {
            group
                .as_array()
                .expect("a group is a list")
                .iter()
                .map(|name| name.as_str().expect("a name is a text").to_string())
                .collect()
        })
        .collect()
}

/// What Rust says where the Go program says "the smallest amount that can be
/// given is ...", for a gift typed as a point alone (number 9 in
/// `PARITY.md`).
fn rust_sentence_for_a_point_alone() -> String {
    GiftError::NotAnAmount.to_string()
}

/// The answer to expect from the Rust code where the Go program gave
/// `go_error` for the gift `typed`. Everything is the Go program's but the
/// one input that number 9 of `PARITY.md` changes.
fn expected_error(typed: &str, go_error: &str, smallest: i64) -> String {
    if typed.trim() == "." {
        // Held to exactly the Go answer that number 9 changes, so that the
        // exception covers no other sentence.
        assert_eq!(
            go_error,
            format!(
                "the smallest amount that can be given is {} CVN",
                cvn_core::amount::format_units(smallest)
            ),
            "the Go answer for a point alone is not the one number 9 of PARITY.md names"
        );
        return rust_sentence_for_a_point_alone();
    }
    go_error.to_string()
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

#[test]
fn the_constants_and_profiles_are_the_go_programs() {
    let answers = answers();
    let constants = &answers["constants"];
    assert_eq!(
        COMBINE_MAX_TRANSFERS as i64,
        whole(constants, "combine_max_transfers")
    );
    assert_eq!(
        RENEW_HORIZON_BLOCKS,
        whole(constants, "renew_horizon_blocks")
    );
    assert_eq!(RENEW_URGENT_BLOCKS, whole(constants, "renew_urgent_blocks"));
    assert_eq!(GIFT_SHARE_STEPS, whole(constants, "gift_share_steps"));
    assert_eq!(TX_MAX_INPUTS as i64, whole(constants, "tx_max_inputs"));
    assert_eq!(MAX_AMOUNT_UNITS, whole(constants, "max_amount_units"));
    let profiles = cases(&answers, "profiles");
    assert!(
        profiles.len() >= 7,
        "the answer file holds too few profiles"
    );
    for profile in profiles {
        // Builds the network and holds it to what the file says it reads.
        network_of(profiles, text(profile, "name"));
    }
    println!("compared {} profiles and 6 constants", profiles.len());
}

#[test]
fn what_a_sender_may_type_as_a_gift_is_what_the_go_program_says() {
    let answers = answers();
    let profiles = cases(&answers, "profiles");
    let cases = cases(&answers, "gifts");
    assert!(cases.len() >= 60, "the answer file holds too few gifts");
    let mut differ = Vec::new();
    for case in cases {
        let network = network_of(profiles, text(case, "profile"));
        let typed = text(case, "text");
        let amount = whole(case, "amount_units");
        let got = parse_gift(&network, typed, amount);
        let (want_units, want_error) = (whole(case, "gift_units"), text(case, "error"));
        let (got_units, got_error) = match &got {
            Ok(units) => (*units, String::new()),
            Err(error) => (0, error.to_string()),
        };
        let want_error = if want_error.is_empty() {
            String::new()
        } else {
            expected_error(typed, want_error, network.minimum_output_units())
        };
        if got_units != want_units || got_error != want_error {
            differ.push(format!(
                "{}: parse_gift({typed:?}, {amount}): Rust {got_units} units, {got_error:?}; Go {want_units} units, {want_error:?}",
                text(case, "profile")
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} answers differ:\n{}",
        differ.len(),
        cases.len(),
        differ.join("\n")
    );
    println!("compared {} gifts", cases.len());
}

#[test]
fn what_the_two_gift_fields_come_to_is_what_the_go_program_says() {
    let answers = answers();
    let profiles = cases(&answers, "profiles");
    let cases = cases(&answers, "typed");
    assert!(cases.len() >= 40, "the answer file holds too few cases");
    let mut differ = Vec::new();
    for case in cases {
        let network = network_of(profiles, text(case, "profile"));
        let (gift_to, gift_text) = (text(case, "gift_to"), text(case, "gift_text"));
        let (recipient, amount) = (text(case, "recipient"), whole(case, "amount_units"));
        let got = gift_from_what_was_typed(&network, gift_to, gift_text, recipient, amount);
        let (got_to, got_units, got_error) = match &got {
            Ok((to, units)) => (to.clone(), *units, String::new()),
            Err(error) => (String::new(), 0, error.to_string()),
        };
        let go_error = text(case, "error");
        let want_error = if go_error.is_empty() {
            String::new()
        } else if go_error.starts_with("the smallest amount that can be given is ")
            && gift_text.trim() == "."
        {
            expected_error(gift_text, go_error, network.minimum_output_units())
        } else {
            go_error.to_string()
        };
        if got_to != text(case, "to")
            || got_units != whole(case, "units")
            || got_error != want_error
        {
            differ.push(format!(
                "{}: gift_from_what_was_typed({gift_to:?}, {gift_text:?}, {recipient:?}, {amount}): Rust {got_to:?}, {got_units}, {got_error:?}; Go {:?}, {}, {want_error:?}",
                text(case, "profile"),
                text(case, "to"),
                whole(case, "units")
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} answers differ:\n{}",
        differ.len(),
        cases.len(),
        differ.join("\n")
    );
    println!("compared {} cases", cases.len());
}

#[test]
fn what_the_wallet_says_before_a_gift_is_sent_is_what_the_go_program_says() {
    let answers = answers();
    let profiles = cases(&answers, "profiles");
    let cases = cases(&answers, "words");
    assert!(cases.len() >= 6, "the answer file holds too few sentences");
    for case in cases {
        let network = network_of(profiles, text(case, "profile"));
        assert_eq!(
            gift_in_words(
                &network,
                whole(case, "amount_units"),
                whole(case, "gift_units"),
                whole(case, "fee_units"),
                text(case, "gift_to"),
            ),
            text(case, "text"),
            "{}: amount {}, gift {}, fee {}",
            text(case, "profile"),
            whole(case, "amount_units"),
            whole(case, "gift_units"),
            whole(case, "fee_units")
        );
    }
    println!("compared {} sentences", cases.len());
}

#[test]
fn a_transfer_with_a_gift_is_what_the_go_program_builds() {
    let answers = answers();
    let profiles = cases(&answers, "profiles");
    let key = &answers["key"];
    let private_key = text(key, "private_key");
    let cases = cases(&answers, "gift_transfers");
    assert!(
        cases.len() >= 100,
        "the answer file holds too few transfers"
    );
    let (mut built, mut refused) = (0, 0);
    let mut differ = Vec::new();
    for case in cases {
        let network = network_of(profiles, text(case, "profile"));
        let coins = coins_of_transfer(case);
        let timestamp = whole(case, "timestamp");
        let got = build_signed_transfer_with_gift(
            &network,
            private_key,
            text(case, "public_key"),
            text(case, "recipient"),
            whole(case, "amount_units"),
            text(case, "gift_to"),
            whole(case, "gift_units"),
            whole(case, "fee_units"),
            &coins,
            timestamp,
        );
        let label = format!("{}: {}", text(case, "profile"), text(case, "note"));
        let want_error = text(case, "error");
        match got {
            Err(error) => {
                refused += 1;
                if error.to_string() != want_error {
                    differ.push(format!(
                        "{label}: Rust refused with {:?}; Go {}",
                        error.to_string(),
                        if want_error.is_empty() {
                            "built the transfer".to_string()
                        } else {
                            format!("refused with {want_error:?}")
                        }
                    ));
                }
            }
            Ok(tx) => {
                built += 1;
                if !want_error.is_empty() {
                    differ.push(format!(
                        "{label}: Rust built a transfer; Go refused with {want_error:?}"
                    ));
                    continue;
                }
                let inputs: Vec<(String, i64, i64)> = tx
                    .inputs
                    .iter()
                    .map(|input| (input.source_tx_id.clone(), input.index, input.amount_units))
                    .collect();
                let want_inputs: Vec<(String, i64, i64)> = cases_of(case, "inputs")
                    .iter()
                    .map(|input| {
                        (
                            text(input, "source_tx_id").to_string(),
                            whole(input, "index"),
                            whole(input, "amount_units"),
                        )
                    })
                    .collect();
                let outputs: Vec<(String, i64)> = tx
                    .outputs
                    .iter()
                    .map(|output| (output.recipient.clone(), output.amount.units()))
                    .collect();
                let want_outputs: Vec<(String, i64)> = cases_of(case, "outputs")
                    .iter()
                    .map(|output| {
                        (
                            text(output, "recipient").to_string(),
                            whole(output, "units"),
                        )
                    })
                    .collect();
                if tx.id != text(case, "id") {
                    differ.push(format!(
                        "{label}: the identifier is {}; Go {}",
                        tx.id,
                        text(case, "id")
                    ));
                }
                if tx.timestamp != timestamp {
                    differ.push(format!(
                        "{label}: the date is {}; given {timestamp}",
                        tx.timestamp
                    ));
                }
                if inputs != want_inputs {
                    differ.push(format!(
                        "{label}: the coins in are {inputs:?}; Go {want_inputs:?}"
                    ));
                }
                if outputs != want_outputs {
                    differ.push(format!(
                        "{label}: the outputs are {outputs:?}; Go {want_outputs:?}"
                    ));
                }
                if tx.fee.units() != whole(case, "fee_units_in_transfer") {
                    differ.push(format!(
                        "{label}: the fee is {}; Go {}",
                        tx.fee.units(),
                        whole(case, "fee_units_in_transfer")
                    ));
                }
            }
        }
    }
    assert!(
        differ.is_empty(),
        "{} answers differ:\n{}",
        differ.len(),
        differ.join("\n")
    );
    assert!(built >= 30, "only {built} transfers were built");
    assert!(refused >= 30, "only {refused} transfers were refused");
    println!(
        "compared {} transfers: {built} built, {refused} refused",
        cases.len()
    );
}

fn cases_of<'a>(case: &'a Value, name: &str) -> &'a [Value] {
    cases(case, name)
}

#[test]
fn the_groups_of_coins_to_combine_are_the_go_programs() {
    let answers = answers();
    let cases = cases(&answers, "combine_plans");
    assert!(cases.len() >= 20, "the answer file holds too few plans");
    let mut differ = Vec::new();
    for case in cases {
        let coins = coins_of_case(case);
        let got = names(&plan_combine(&coins));
        let want = names_in_answer(&case["groups"]);
        if got != want {
            differ.push(format!(
                "{}: Rust {} groups of {:?} coins; Go {} groups of {:?} coins{}",
                text(case, "note"),
                got.len(),
                got.iter().map(Vec::len).collect::<Vec<_>>(),
                want.len(),
                want.iter().map(Vec::len).collect::<Vec<_>>(),
                first_difference(&got, &want)
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} answers differ:\n{}",
        differ.len(),
        cases.len(),
        differ.join("\n")
    );
    println!("compared {} plans", cases.len());
}

/// Where two lists of groups first differ, in words.
fn first_difference(got: &[Vec<String>], want: &[Vec<String>]) -> String {
    for (g, (a, b)) in got.iter().zip(want).enumerate() {
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            if x != y {
                return format!(": first difference at group {g}, place {i}: Rust {x}, Go {y}");
            }
        }
    }
    String::new()
}

#[test]
fn the_groups_of_coins_to_renew_are_the_go_programs() {
    let answers = answers();
    let cases = cases(&answers, "renewal_plans");
    assert!(cases.len() >= 30, "the answer file holds too few plans");
    let mut differ = Vec::new();
    for case in cases {
        let coins = coins_of_case(case);
        let got = names(&plan_renewal(
            &coins,
            whole(case, "tip_height"),
            whole(case, "horizon_blocks"),
        ));
        let want = names_in_answer(&case["groups"]);
        if got != want {
            differ.push(format!(
                "{}: Rust {} groups of {:?} coins; Go {} groups of {:?} coins{}",
                text(case, "note"),
                got.len(),
                got.iter().map(Vec::len).collect::<Vec<_>>(),
                want.len(),
                want.iter().map(Vec::len).collect::<Vec<_>>(),
                first_difference(&got, &want)
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} answers differ:\n{}",
        differ.len(),
        cases.len(),
        differ.join("\n")
    );
    println!("compared {} plans", cases.len());
}

#[test]
fn the_soonest_date_among_coins_is_the_go_programs() {
    let answers = answers();
    let cases = cases(&answers, "earliest");
    assert!(cases.len() >= 10, "the answer file holds too few cases");
    for case in cases {
        let coins = coins_of_case(case);
        assert_eq!(
            earliest_sweep_block(&coins),
            whole(case, "earliest"),
            "{}",
            text(case, "note")
        );
    }
    println!("compared {} cases", cases.len());
}

#[test]
fn how_many_blocks_away_is_said_as_the_go_program_says_it() {
    let answers = answers();
    let cases = cases(&answers, "away");
    assert!(cases.len() >= 60, "the answer file holds too few cases");
    let mut differ = Vec::new();
    for case in cases {
        let blocks = whole(case, "blocks");
        let got = describe_blocks_away(blocks);
        if got != text(case, "text") {
            differ.push(format!(
                "describe_blocks_away({blocks}): Rust {got:?}; Go {:?}",
                text(case, "text")
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} answers differ:\n{}",
        differ.len(),
        cases.len(),
        differ.join("\n")
    );
    println!("compared {} values", cases.len());
}

#[test]
fn what_a_wallet_says_of_its_coins_dates_is_what_the_go_program_says() {
    let answers = answers();
    let profiles = cases(&answers, "profiles");
    let cases = cases(&answers, "dates");
    assert!(cases.len() >= 25, "the answer file holds too few cases");
    let mut differ = Vec::new();
    for case in cases {
        let network = network_of(profiles, text(case, "profile"));
        let coins = coins_of_case(&serde_json::json!({ "coins": case["coins"] }));
        let got = describe_coin_dates(
            &network,
            &coins,
            whole(case, "height"),
            flag(case, "height_known"),
        );
        let want: Vec<String> = cases_of(case, "lines")
            .iter()
            .map(|line| line.as_str().expect("a line is a text").to_string())
            .collect();
        if got != want {
            differ.push(format!(
                "{}: {} (height {}, known {}):\nRust {got:#?}\nGo   {want:#?}",
                text(case, "profile"),
                text(case, "note"),
                whole(case, "height"),
                flag(case, "height_known")
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} answers differ:\n{}",
        differ.len(),
        cases.len(),
        differ.join("\n")
    );
    println!("compared {} cases", cases.len());
}
