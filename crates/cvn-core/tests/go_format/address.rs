//! The Go program's test of the check an address carries (address_test.go),
//! translated.

use crate::common::generate_key_pair;
use cvn_core::address::{address_of_public_key, looks_like_address};

/// On the launch rules an address carries a check on itself, so that a slip
/// of the hand gives something that is not an address at all.
///
/// Go: TestAddressesCarryACheckOnTheLaunchRules
#[test]
fn addresses_carry_a_check_on_the_launch_rules() {
    let key = generate_key_pair();
    let address = key.address.clone();
    assert!(
        address.len() == "CVN_".len() + 48 && looks_like_address(&address),
        "a new address should be CVN_ and 48 characters and be accepted: {address}"
    );
    assert_eq!(
        address_of_public_key(&key.public_key).as_deref(),
        Ok(address.as_str()),
        "the same key gave two different addresses"
    );

    // Every single-character slip, in every position, is caught.
    let letters: Vec<char> = address.chars().collect();
    let mut missed = 0;
    for i in "CVN_".len()..letters.len() {
        for wrong in "0123456789abcdef".chars() {
            if wrong == letters[i] {
                continue;
            }
            let mut slipped = letters.clone();
            slipped[i] = wrong;
            if looks_like_address(&slipped.iter().collect::<String>()) {
                missed += 1;
            }
        }
    }
    assert_eq!(
        missed, 0,
        "{missed} single-character mistakes were accepted as addresses"
    );
    // So are two neighbouring characters swapped, the commonest copying slip.
    for i in "CVN_".len()..letters.len() - 1 {
        if letters[i] == letters[i + 1] {
            continue;
        }
        let mut swapped = letters.clone();
        swapped.swap(i, i + 1);
        assert!(
            !looks_like_address(&swapped.iter().collect::<String>()),
            "swapping characters {i} and {} was not caught",
            i + 1
        );
    }
    let cases = [
        (
            "an address cut short",
            address[..address.len() - 1].to_string(),
        ),
        ("an address with a character added", format!("{address}0")),
        ("an address in capitals", address.to_uppercase()),
        (
            "an address without its check",
            address[.."CVN_".len() + 40].to_string(),
        ),
        ("another prefix", format!("cvn_{}", &address[4..])),
        ("words", "CVN_my_wallet".to_string()),
        ("nothing", String::new()),
    ];
    for (name, text) in cases {
        assert!(
            !looks_like_address(&text),
            "{name} was accepted as an address: {text:?}"
        );
    }
}
