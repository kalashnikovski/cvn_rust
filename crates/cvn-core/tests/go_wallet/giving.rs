//! From `giving_test.go`: what may be typed as a gift, and the transfers with
//! a gift that are built or refused.

use std::collections::HashSet;

use cvn_core::amount::{MAX_AMOUNT_UNITS, format_units, parse_cvn};
use cvn_core::giving::{build_signed_transfer_with_gift, gift_from_what_was_typed, parse_gift};

use crate::common::{cvn, network, test_address};
use crate::helpers::{every_unit_is_there, giving_chain, mine};

/// Go: TestWhatASenderMayTypeAsAGift
#[test]
fn what_a_sender_may_type_as_a_gift() {
    let network = network("devnet");
    // (what was typed, the amount being sent in CVN, the gift in units; 0
    // means it must be refused)
    let cases: [(&str, &str, i64); 31] = [
        // An amount in CVN.
        ("0.5", "20", 50_000_000),
        (" 1 ", "20", 100_000_000),
        ("0.0001", "20", 10_000), // the smallest coin
        ("0.00009999", "20", 0),  // one unit less
        ("0", "20", 0),
        ("-1", "20", 0),
        ("1.000000001", "20", 0), // nine decimal places
        ("a tenth", "20", 0),
        ("", "20", 0),
        ("   ", "20", 0),
        // A share of the amount being sent.
        ("10%", "20", 200_000_000),
        ("10 %", "20", 200_000_000),
        ("2.5%", "20", 50_000_000),
        ("0.01%", "20", 200_000),
        ("100%", "20", 2_000_000_000),
        ("33.33%", "0.00030001", 0), // 9999 units and a bit: under the smallest coin
        ("33.34%", "0.00030001", 10_002), // rounded down from 10002.33
        ("50%", "0.0002", 10_000),
        ("50%", "0.00019999", 0), // 9999 units
        ("0%", "20", 0),
        ("0.001%", "20", 0),  // three decimal places
        ("10.005%", "20", 0), // three decimal places, and not to be read as 10%
        ("2.505%", "20", 0),
        ("10.000%", "20", 200_000_000), // noughts after the second place change nothing
        ("100.01%", "20", 0),
        ("101%", "20", 0),
        ("-5%", "20", 0),
        ("%", "20", 0),
        ("ten%", "20", 0),
        ("10%%", "20", 0),
        ("1e1%", "20", 0),
    ];
    for (typed, amount, want) in cases {
        let amount_units =
            parse_cvn(amount).unwrap_or_else(|_| panic!("set-up: {amount:?} is not an amount"));
        let got = parse_gift(&network, typed, amount_units);
        if want == 0 {
            assert!(
                got.is_err(),
                "{typed:?}, sending {amount} CVN, was taken as a gift of {got:?} units; want it refused"
            );
            continue;
        }
        assert!(
            got == Ok(want),
            "{typed:?}, sending {amount} CVN: a gift of {got:?} units; want {want}"
        );
    }
    // A share of nothing, or of more than can exist, is refused.
    for amount in [0, -1, MAX_AMOUNT_UNITS + 1] {
        let got = parse_gift(&network, "10%", amount);
        assert!(
            got.is_err(),
            "10% of {amount} units was taken as a gift of {got:?}"
        );
    }
}

/// Made-up numbers for the test below. The Go test draws them with
/// `math/rand` from a fixed seed; Rust cannot repeat Go's run of numbers, so
/// this is a small generator of its own (splitmix64) with a fixed seed. The
/// numbers, and so the order of everything in the run, differ from the Go
/// test's. The limits of the test are the Go test's.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from nought up to but not including `n` (Go: `Int63n`).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// A share is worked out without ever multiplying two large numbers. This
// compares it, for amounts of every size up to all the coins there can be
// and for every kind of share, with the same sum done in numbers that have
// no limit.
/// Go: TestAShareIsRoundedDownExactlyAtEverySize
#[test]
fn a_share_is_rounded_down_exactly_at_every_size() {
    let network = network("devnet");
    let mut random = Random(20_261_126);
    let mut amounts: Vec<i64> = vec![
        1,
        9999,
        10000,
        10001,
        123_456_789,
        MAX_AMOUNT_UNITS - 1,
        MAX_AMOUNT_UNITS,
    ];
    for _ in 0..3000 {
        amounts.push(1 + random.below(MAX_AMOUNT_UNITS as u64) as i64);
        let bits = random.below(58);
        amounts.push(1 + random.below(1 + (1u64 << bits)) as i64);
    }
    let mut checked = 0;
    for amount in amounts {
        let steps = 1 + random.below(10000) as i64; // 0.01% to 100%
        let typed = format!("{}.{:02}%", steps / 100, steps % 100);
        // The same sum in numbers that have no limit (Go: `big.Int`).
        let want = (amount as i128 * steps as i128 / 10000) as i64;
        let got = parse_gift(&network, &typed, amount);
        if want < network.minimum_output_units() {
            assert!(
                got.is_err(),
                "{typed} of {amount} units is {want} units, under the smallest coin, and was taken as {got:?}"
            );
            continue;
        }
        assert!(
            got == Ok(want),
            "{typed} of {amount} units: {got:?}; want {want}"
        );
        assert!(
            want <= amount,
            "{typed} of {amount} units is {want}, more than the amount"
        );
        checked += 1;
    }
    assert!(
        checked >= 3000,
        "only {checked} shares were large enough to check"
    );
}

// Change too small to be a coin goes to the miner with the fee, with a gift
// as without one, so that the wallet never builds a transfer a node refuses.
/// Go: TestChangeTooSmallToBeACoinGoesToTheFeeWithAGiftToo
#[test]
fn change_too_small_to_be_a_coin_goes_to_the_fee_with_a_gift_too() {
    let (mut chain, key, mut timestamp) = giving_chain(1);
    let network = chain.network().clone();
    let owner = key.address.clone();
    // 50 CVN: 49.9998 sent, 0.00015 given, leaving 0.00005, which is no coin.
    let tx = build_signed_transfer_with_gift(
        &network,
        &key.private_key,
        &key.public_key,
        &test_address("shop"),
        cvn("49.9998"),
        &test_address("church"),
        cvn("0.00015"),
        0,
        &chain.chain.spendable_coins(&owner, &HashSet::new()),
        chain.now,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        tx.outputs.len() == 2 && tx.fee.units() == cvn("0.00005"),
        "the transfer has {} outputs and a fee of {} units; want two outputs and the 5000 units left over as fee",
        tx.outputs.len(),
        tx.fee.units()
    );
    mine(&mut chain, &mut timestamp, std::slice::from_ref(&tx));
    assert!(
        chain.balance_of(&test_address("shop")) == cvn("49.9998")
            && chain.balance_of(&test_address("church")) == cvn("0.00015")
            && chain.balance_of(&owner) == 0,
        "after it was mined: recipient {}, given {}, sender {}",
        format_units(chain.balance_of(&test_address("shop"))),
        format_units(chain.balance_of(&test_address("church"))),
        format_units(chain.balance_of(&owner))
    );
    every_unit_is_there(&chain, "after the transfer");
}

/// Go: TestAGiftThatCannotBeMadeIsRefused
#[test]
fn a_gift_that_cannot_be_made_is_refused() {
    let (chain, key, _) = giving_chain(1);
    let network = chain.network().clone();
    let owner = key.address.clone();
    let (shop, church) = (test_address("shop"), test_address("church"));
    let coins = chain.chain.spendable_coins(&owner, &HashSet::new());
    // (what, the address to give to, amount, gift, fee, what the reason speaks of)
    let cases: [(&str, &str, i64, i64, i64, &str); 10] = [
        (
            "a gift to the address the transfer goes to",
            &shop,
            cvn("10"),
            cvn("1"),
            0,
            "same address",
        ),
        (
            "a gift to the address it comes from",
            &owner,
            cvn("10"),
            cvn("1"),
            0,
            "sent from",
        ),
        (
            "a gift to something that is not an address",
            "the church down the road",
            cvn("10"),
            cvn("1"),
            0,
            "not a CVN wallet address",
        ),
        (
            "a gift to no address",
            "",
            cvn("10"),
            cvn("1"),
            0,
            "not a CVN wallet address",
        ),
        (
            "a gift under the smallest coin",
            &church,
            cvn("10"),
            9999,
            0,
            "smallest amount",
        ),
        (
            "a gift of nothing",
            &church,
            cvn("10"),
            0,
            0,
            "smallest amount",
        ),
        (
            "a gift of less than nothing",
            &church,
            cvn("10"),
            -cvn("1"),
            0,
            "smallest amount",
        ),
        (
            "an amount, gift and fee of more than the wallet holds",
            &church,
            cvn("45"),
            cvn("5"),
            1,
            "not enough coins",
        ),
        (
            "a gift larger than everything that can exist",
            &church,
            cvn("10"),
            MAX_AMOUNT_UNITS,
            0,
            "more than can exist",
        ),
        (
            "a fee of less than nothing",
            &church,
            cvn("10"),
            cvn("1"),
            -1,
            "negative",
        ),
    ];
    for (what, gift_to, amount, gift, fee, want_in_the_reason) in cases {
        // Go also checks that a refused transfer built nothing (`tx.ID`,
        // `tx.Outputs`); a refusal here carries no transfer at all.
        let got = build_signed_transfer_with_gift(
            &network,
            &key.private_key,
            &key.public_key,
            &shop,
            amount,
            gift_to,
            gift,
            fee,
            &coins,
            chain.now,
        );
        match got {
            Err(error) => assert!(
                error.to_string().contains(want_in_the_reason),
                "{what}: {error}; want it refused, the reason speaking of {want_in_the_reason:?}"
            ),
            Ok(_) => panic!(
                "{what}: built; want it refused, the reason speaking of {want_in_the_reason:?}"
            ),
        }
    }
    // Exactly what the wallet holds is taken.
    if let Err(error) = build_signed_transfer_with_gift(
        &network,
        &key.private_key,
        &key.public_key,
        &shop,
        cvn("45"),
        &church,
        cvn("5"),
        0,
        &coins,
        chain.now,
    ) {
        panic!("an amount and a gift of exactly what the wallet holds: {error}");
    }
}

// What the two gift fields of a wallet come to. Both empty: no gift. One
// filled and the other empty: an error, never a guess.
/// Go: TestBothGiftFieldsOrNeither
#[test]
fn both_gift_fields_or_neither() {
    let network = network("devnet");
    let church = test_address("church");
    let shop = test_address("shop");
    match gift_from_what_was_typed(&network, "", "  ", &shop, cvn("10")) {
        Ok((to, 0)) if to.is_empty() => {}
        got => panic!("with both fields empty: {got:?}; want no gift and no error"),
    }
    let got = gift_from_what_was_typed(&network, &format!(" {church} "), " 10% ", &shop, cvn("10"));
    assert!(
        got == Ok((church.clone(), cvn("1"))),
        "with both fields filled: {got:?}; want 1 CVN to the address"
    );
    // (the address, the amount typed, what the reason speaks of)
    let cases: [(String, &str, &str); 8] = [
        (church.clone(), "", "no amount"),
        (String::new(), "1", "no address"),
        (String::new(), "10%", "no address"),
        ("somebody".to_string(), "1", "not a CVN wallet address"),
        (church.clone(), "lots", "must be a number"),
        (church.clone(), "0.00001", "smallest amount"),
        (shop.clone(), "1", "same address"),
        (format!(" {shop} "), "10%", "same address"),
    ];
    for (to, amount, want_in_the_reason) in cases {
        let got = gift_from_what_was_typed(&network, &to, amount, &shop, cvn("10"));
        match got {
            Err(error) => assert!(
                error.to_string().contains(want_in_the_reason),
                "address {to:?} and amount {amount:?}: {error}; want an error speaking of {want_in_the_reason:?} and no gift"
            ),
            Ok(gift) => panic!(
                "address {to:?} and amount {amount:?}: {gift:?}; want an error speaking of {want_in_the_reason:?} and no gift"
            ),
        }
    }
}

// FuzzWhatIsTypedAsAGift gives ParseGift anything at all. It must never
// panic; a gift it accepts is at least the smallest coin and no more than
// can exist; a share is never more than the amount it is a share of; and
// what it refuses gives nothing.
//
// `go test` runs a fuzz test on its seeds alone, and so does this test: the
// seeds the Go test adds, each with an amount of 20 CVN, and the two it adds
// with other amounts. What a refused gift "gives" is nothing here, since a
// refusal carries no figure.
/// Go: FuzzWhatIsTypedAsAGift
#[test]
fn fuzz_what_is_typed_as_a_gift() {
    let network = network("devnet");
    let mut seeds: Vec<(&str, i64)> = [
        "0.5",
        "10%",
        "2.5%",
        "100%",
        "0.01%",
        "%",
        "",
        " ",
        "1e9",
        "-1%",
        "99999999999999999999%",
        "0.00009999",
        "21000000000",
        "10%%",
        "\0%",
        "１０%",
        "1_0%",
        "+5%",
        "0x10",
        "NaN",
        "Inf%",
    ]
    .into_iter()
    .map(|seed| (seed, 2_000_000_000))
    .collect();
    seeds.push(("50%", MAX_AMOUNT_UNITS));
    seeds.push(("100%", -1));
    for (typed, amount_units) in seeds {
        let Ok(gift) = parse_gift(&network, typed, amount_units) else {
            continue;
        };
        assert!(
            gift >= network.minimum_output_units() && gift <= MAX_AMOUNT_UNITS,
            "{typed:?}, sending {amount_units} units, was taken as a gift of {gift} units"
        );
        assert!(
            !(typed.trim().ends_with('%') && (amount_units <= 0 || gift > amount_units)),
            "{typed:?} of {amount_units} units was taken as {gift} units, more than the amount"
        );
    }
}
