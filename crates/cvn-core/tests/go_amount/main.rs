//! The Go program's tests of amounts, translated (amount_test.go).
//!
//! Each test names the Go test it was made from. Where the Go test read or
//! wrote one part of a message by itself (an output, an amount), the part is
//! put inside the smallest whole message the Rust code reads and writes, a
//! transfer, because that is the only way such a part ever travels.

#[path = "../common/mod.rs"]
mod common;

use std::collections::{HashMap, HashSet};

use common::{cvn, generate_key_pair, network, signed_test_transfer, test_address};
use cvn_core::amount::{Amount, MAX_AMOUNT_UNITS, add_units, format_units, parse_cvn};
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER};
use cvn_core::json::GoList;
use cvn_core::transfer::{Coin, check_transfer_against_coins, validate_block_transactions};
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_core::wire::{Block, Output, Transaction, decode_transfer_from_peer};

/// A coin of this many units made out to an address, as a test's own small
/// set of coins holds one.
fn coin(units: i64, recipient: &str) -> Coin {
    Coin {
        amount: Amount::from_units(units),
        recipient: recipient.to_string(),
        age: 0,
        held_units: 0,
    }
}

/// An amount as a node reads one that stands in a message as `written`.
/// Nothing is returned when the message cannot be read at all.
fn amount_read_from(written: &str) -> Option<Amount> {
    let message = format!("{{\"outputs\":[{{\"amount\":{written}}}]}}");
    decode_transfer_from_peer(message.as_bytes())
        .ok()
        .map(|transfer| transfer.outputs[0].amount)
}

/// Go: TestParseCVN
#[test]
fn parse_cvn_reads_what_a_person_types() {
    let good = [
        ("50", 5_000_000_000),
        ("0.01", 1_000_000),
        ("0.00000001", 1),
        ("1000.01", 100_001_000_000),
        (" 12.5 ", 1_250_000_000),
        (".5", 50_000_000),
        ("7.", 700_000_000),
        ("1.230000000", 123_000_000),
        ("0", 0),
        ("2100000000", MAX_AMOUNT_UNITS),
    ];
    for (text, want) in good {
        assert_eq!(parse_cvn(text), Ok(want), "parse_cvn({text:?})");
    }
    for text in [
        "",
        "abc",
        "-1",
        "1e5",
        "1,000",
        "0.000000001",
        "1.2.3",
        "2100000000.00000001",
        "99999999999999999999",
        "+5",
        "0x10",
    ] {
        assert!(
            parse_cvn(text).is_err(),
            "parse_cvn({text:?}) was accepted as {:?}",
            parse_cvn(text)
        );
    }
    // What a person types is what is sent: no floating-point surprises.
    assert_eq!(
        cvn("0.1") + cvn("0.2"),
        cvn("0.3"),
        "0.1 + 0.2 is not exactly 0.3 in units"
    );
}

/// Go: TestFormatUnits
#[test]
fn format_units_writes_an_amount_as_a_person_reads_it() {
    let cases = [
        (5_000_000_000, "50"),
        (1_000_000, "0.01"),
        (1, "0.00000001"),
        (150_000_000, "1.5"),
        (0, "0"),
        (-250_000_000, "-2.5"),
    ];
    for (units, want) in cases {
        assert_eq!(format_units(units), want, "format_units({units})");
    }
    for text in ["50", "0.01", "0.00000001", "123456.78901234"] {
        assert_eq!(
            format_units(cvn(text)),
            text,
            "{text:?} does not survive being read and then written"
        );
    }
}

/// On a network that writes units, an amount is a plain whole number in
/// blocks and in what is hashed, and nothing else is accepted.
///
/// Go: TestAmountsAsWholeUnits
#[test]
fn amounts_as_whole_units() {
    let output = Output {
        recipient: test_address("a"),
        amount: Amount::from_units(cvn("50.25")),
    };
    let carrier = Transaction {
        outputs: GoList::from(vec![output]),
        ..Transaction::default()
    };
    let written = carrier.to_json();
    let expected = format!(
        "\"outputs\":[{{\"recipient\":\"{}\",\"amount\":5025000000}}]",
        test_address("a")
    );
    assert!(written.contains(&expected), "written as {written}");
    let read_back = decode_transfer_from_peer(written.as_bytes())
        .expect("what was written is read back")
        .outputs[0]
        .amount;
    assert_eq!(read_back.units(), cvn("50.25"), "read back");
    assert!(
        read_back.is_spendable(),
        "read back as an amount that cannot be a coin"
    );
    assert_eq!(
        Amount::from_units(cvn("50.25")).hash_text(),
        "5025000000",
        "hashed"
    );

    // Amounts far beyond what a decimal number can hold exactly still work.
    let large = MAX_AMOUNT_UNITS - 1;
    // Written out as the program writes it, then read back, as the Go test
    // does with `json.Marshal(UnitsAmount(large))`.
    let large_carrier = Transaction {
        outputs: GoList::from(vec![Output {
            recipient: test_address("a"),
            amount: Amount::from_units(large),
        }]),
        ..Transaction::default()
    };
    let large_written = large_carrier.to_json();
    let large_back = decode_transfer_from_peer(large_written.as_bytes())
        .map(|transfer| transfer.outputs[0].amount.units());
    assert_eq!(
        large_back.as_ref().ok().copied(),
        Some(large),
        "{large} units came back as {large_back:?}"
    );

    for bad in [
        "50.25",
        "-5",
        "1e3",
        "\"100\"",
        "null",
        "true",
        "100.0",
        "99999999999999999999",
        "210000000000000001",
    ] {
        let amount = amount_read_from(bad).expect("the message is well-formed");
        assert!(
            !amount.is_spendable() && !amount.is_valid_fee(),
            "{bad} was accepted as an amount of {} units",
            amount.units()
        );
    }
    let zero = amount_read_from("0").expect("the message is well-formed");
    assert!(
        !zero.is_spendable() && zero.is_valid_fee(),
        "zero must be a valid fee but not a valid output"
    );
}

/// Go: TestAddUnitsRefusesImpossibleTotals
#[test]
fn add_units_refuses_impossible_totals() {
    assert!(
        add_units(MAX_AMOUNT_UNITS, 1).is_err(),
        "a total above everything that can exist was accepted"
    );
    assert!(add_units(-1, 5).is_err(), "a negative amount was accepted");
    assert_eq!(add_units(40, 2), Ok(42));
}

/// Go: TestTransferAmountRules
#[test]
fn transfer_amount_rules() {
    let network = network("devnet");
    let key = generate_key_pair();
    let coins = HashMap::from([("TX_A_0".to_string(), coin(cvn("50"), &key.address))]);
    let lookup = |key: &str| coins.get(key).cloned();
    let none_spent = HashSet::new();

    let exact = signed_test_transfer(&network, &key, "TX_A", cvn("50"));
    let checked = check_transfer_against_coins(&network, &exact, &lookup, &none_spent);
    assert_eq!(
        checked.as_ref().map(|(fee, _)| *fee),
        Ok(0),
        "paying out exactly what is taken in"
    );

    let with_fee = signed_test_transfer(&network, &key, "TX_A", cvn("49.99"));
    let checked = check_transfer_against_coins(&network, &with_fee, &lookup, &none_spent);
    assert_eq!(
        checked.as_ref().map(|(fee, _)| *fee),
        Ok(cvn("0.01")),
        "the fee should be 0.01 CVN"
    );

    let one_unit_over = signed_test_transfer(&network, &key, "TX_A", cvn("50") + 1);
    assert!(
        check_transfer_against_coins(&network, &one_unit_over, &lookup, &none_spent).is_err(),
        "a transfer paying out one unit more than it takes in was accepted"
    );
    let nothing = signed_test_transfer(&network, &key, "TX_A", 0);
    assert!(
        check_transfer_against_coins(&network, &nothing, &lookup, &none_spent).is_err(),
        "an output of zero was accepted"
    );

    let being_spent = HashSet::from(["TX_A_0".to_string()]);
    assert!(
        check_transfer_against_coins(&network, &exact, &lookup, &being_spent).is_err(),
        "a coin already being spent was accepted again"
    );

    // Changing an amount after signing must break the transfer.
    let mut tampered = exact.clone();
    tampered.outputs = GoList::from(vec![Output {
        recipient: test_address("recipient"),
        amount: Amount::from_units(cvn("49")),
    }]);
    assert!(
        check_transfer_against_coins(&network, &tampered, &lookup, &none_spent).is_err(),
        "a transfer whose amount was changed after signing was accepted"
    );
}

/// Go: TestWalletBuildsExactTransfers
#[test]
fn wallet_builds_exact_transfers() {
    let network = network("devnet");
    let key = generate_key_pair();
    let coins = HashMap::from([
        ("TX_A_0".to_string(), coin(cvn("50"), &key.address)),
        ("TX_B_0".to_string(), coin(cvn("0.1"), &key.address)),
        ("TX_C_0".to_string(), coin(cvn("0.2"), &key.address)),
    ]);
    let lookup = |key: &str| coins.get(key).cloned();
    let none_spent = HashSet::new();
    let spendable_coin = |tx_id: &str, amount: &str| SpendableCoin {
        tx_id: tx_id.to_string(),
        amount: Amount::from_units(cvn(amount)),
        ..SpendableCoin::default()
    };
    let spendable = [
        spendable_coin("TX_A", "50"),
        spendable_coin("TX_C", "0.2"),
        spendable_coin("TX_B", "0.1"),
    ];
    // The Go wallet dates a transfer by the clock. The date is not what is
    // tested here; any date will do.
    let dated = 1_794_614_500;
    let build = |amount: i64, fee: i64| {
        build_signed_transfer(
            &network,
            &key.private_key,
            &key.public_key,
            &test_address("recipient"),
            amount,
            fee,
            &spendable,
            dated,
        )
    };

    let tx = build(cvn("50.25"), cvn("0.01")).expect("the wallet builds the transfer");
    assert_eq!(
        (tx.inputs.len(), tx.outputs.len()),
        (3, 2),
        "inputs and outputs"
    );
    assert_eq!(tx.outputs[1].amount.units(), cvn("0.04"), "the change");
    assert_eq!(
        tx.outputs[1].recipient, key.address,
        "the change should go back to the sender"
    );
    let checked = check_transfer_against_coins(&network, &tx, &lookup, &none_spent);
    assert_eq!(
        checked.as_ref().map(|(fee, _)| *fee),
        Ok(cvn("0.01")),
        "the fee should be 0.01 CVN"
    );
    assert!(
        build(cvn("60"), 0).is_err(),
        "a transfer for more than the wallet holds was built"
    );
    assert!(build(0, 0).is_err(), "a transfer of nothing was built");

    // A transfer survives being written out and read back, as it is between nodes.
    let received =
        decode_transfer_from_peer(tx.to_json().as_bytes()).expect("the transfer is read back");
    let checked = check_transfer_against_coins(&network, &received, &lookup, &none_spent);
    assert!(
        checked.is_ok(),
        "the transfer was refused after a round trip: {:?}",
        checked.err()
    );
}

/// Go: TestRewardRules
#[test]
fn reward_rules() {
    let network = network("devnet");
    let block = |rewards: &[i64]| {
        let outputs: Vec<Output> = rewards
            .iter()
            .enumerate()
            .map(|(place, units)| Output {
                recipient: test_address(&format!("paid {place}")),
                amount: Amount::from_units(*units),
            })
            .collect();
        let reward = Transaction {
            version: 1,
            id: "TX_COINBASE_H100_0a".to_string(),
            inputs: GoList::from(Vec::new()),
            witness: test_address("miner"),
            public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
            signature: REWARD_SIGNATURE_MARKER.to_string(),
            // A reward with no outputs was written by the Go test as a list
            // that was never given.
            outputs: if outputs.is_empty() {
                GoList::null()
            } else {
                GoList::from(outputs)
            },
            ..Transaction::default()
        };
        Block {
            height: 100,
            transactions: GoList::from(vec![reward]),
            ..Block::default()
        }
    };
    let no_coins = |_: &str| None;
    let verdict = |block: &Block| validate_block_transactions(&network, block, &no_coins, 0);

    // The same address twice in one reward is refused.
    let mut twice = block(&[cvn("40"), cvn("10")]);
    let first_paid = twice.transactions[0].outputs[0].recipient.clone();
    twice.transactions.as_mut_slice()[0].outputs.as_mut_slice()[1].recipient = first_paid;
    assert!(
        verdict(&twice).is_err(),
        "a reward paying one address twice was accepted"
    );

    // A reward may pay several addresses, as a pool's does, and together
    // they may be paid the reward and not a unit more.
    let accept = [
        ("exactly the reward", block(&[cvn("50")])),
        ("less than the reward", block(&[cvn("49.5")])),
        ("the reward between two", block(&[cvn("40"), cvn("10")])),
        (
            "the reward between three",
            block(&[cvn("20"), cvn("20"), cvn("10")]),
        ),
        (
            "less than the reward, in parts",
            block(&[cvn("20"), cvn("20"), cvn("9")]),
        ),
    ];
    for (name, block) in &accept {
        assert!(
            verdict(block).is_ok(),
            "{name}: refused: {:?}",
            verdict(block).err()
        );
    }
    let refuse = [
        ("one unit too much", block(&[cvn("50") + 1])),
        (
            "two parts, one unit too much",
            block(&[cvn("40"), cvn("10") + 1]),
        ),
        (
            "three parts, one unit too much",
            block(&[cvn("20"), cvn("20"), cvn("10") + 1]),
        ),
        ("a reward output of zero", block(&[cvn("50"), 0])),
        (
            "a part too small to be a coin",
            block(&[cvn("49"), network.minimum_output_units() - 1]),
        ),
    ];
    for (name, block) in &refuse {
        assert!(verdict(block).is_err(), "{name}: accepted");
    }
}

/// Eleven digits of whole coins can be more than the numbers used here hold.
/// Such an amount must be refused as more than can exist. It used to be
/// multiplied first, came out below nought, and was returned as an amount.
///
/// Go: TestAnAmountTooLargeToCountIsRefused
#[test]
fn an_amount_too_large_to_count_is_refused() {
    for text in [
        "99999999999",
        "92233720369",
        "92233720368.54775808",
        "21000000000",
        "2100000000.00000001",
        "2100000001",
    ] {
        assert!(
            parse_cvn(text).is_err(),
            "{text} CVN was read as {:?}; want it refused",
            parse_cvn(text)
        );
    }
    // The largest amount there can be is still read exactly.
    assert_eq!(parse_cvn("2100000000"), Ok(MAX_AMOUNT_UNITS));
    assert_eq!(
        parse_cvn("2099999999.99999999"),
        Ok(MAX_AMOUNT_UNITS - 1),
        "one unit less than everything"
    );
}
