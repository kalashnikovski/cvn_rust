//! An address that three keys share, and a transfer that two of them sign.
//!
//! From a height a network names (`Network::shared_addresses_from`), a
//! transfer of version 2 may spend the coins of such an address. The Go
//! program has no such rule, and no network names a height yet. These
//! tests name heights of their own.
//!
//! Everything a transfer of version 2 is made of is put together here by
//! hand, from the recipe and not from the program's own functions, so that
//! the tests say what the format is:
//!
//! - The keys: three public keys, each 128 lower-case hex digits, in
//!   rising order, with a bar between.
//! - The address: `CVN_`, then the first 20 bytes of the SHA-256 hash of
//!   `CVN shared address v1|` and the keys as written above, then the
//!   checksum every address has.
//! - The signature: three places with a comma between, one for each key
//!   in its order. Two of them hold a signature of the transfer's
//!   identifier by that place's key, as an ordinary transfer writes one;
//!   the third is empty.

mod common;

use std::collections::HashSet;

use common::{TestKey, cvn, generate_key_pair, start_test_chain_with, test_address};
use cvn_core::address::{address_with_body, looks_like_address};
use cvn_core::amount::Amount;
use cvn_core::chain::Verdict;
use cvn_core::hash::{hex_lower, sha256};
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::signature::sign;
use cvn_core::transfer::{
    TransferError, check_transfer_against_coins, check_transfer_standalone, coin_key,
    transaction_id,
};
use cvn_core::wire::{Input, Output, Transaction};

/// Three keys in the rising order of their public keys.
fn three_keys() -> [TestKey; 3] {
    let mut keys = [
        generate_key_pair(),
        generate_key_pair(),
        generate_key_pair(),
    ];
    keys.sort_by(|a, b| a.public_key.cmp(&b.public_key));
    keys
}

fn keys_text(keys: &[TestKey; 3]) -> String {
    let public: Vec<&str> = keys.iter().map(|key| key.public_key.as_str()).collect();
    public.join("|")
}

fn shared_address(keys_text: &str) -> String {
    let hash = sha256(format!("CVN shared address v1|{keys_text}").as_bytes());
    address_with_body(&hex_lower(&hash[..20]))
}

/// A transfer of version 2 that spends one coin of `units` whole and pays
/// it to the address of "recipient", with its identifier and no signature.
fn unsigned(network: &Network, keys: &[TestKey; 3], source_tx: &str, units: i64) -> Transaction {
    let keys_text = keys_text(keys);
    let mut tx = Transaction {
        version: 2,
        witness: shared_address(&keys_text),
        public_key: keys_text,
        timestamp: 1,
        inputs: GoList::from(vec![Input {
            source_tx_id: source_tx.to_string(),
            index: 0,
            signature: String::new(),
            amount_units: units,
        }]),
        outputs: GoList::from(vec![Output {
            recipient: test_address("recipient"),
            amount: Amount::from_units(units),
        }]),
        ..Transaction::default()
    };
    tx.id = transaction_id(network, &tx);
    tx
}

/// The transfer signed by the keys in the places named.
fn signed_by(mut tx: Transaction, keys: &[TestKey; 3], places: &[usize]) -> Transaction {
    let mut written = [String::new(), String::new(), String::new()];
    for place in places {
        let (r, s) = sign(&keys[*place].private_key, &tx.id).expect("a test key signs");
        written[*place] = format!("{r}|{s}");
    }
    tx.signature = written.join(",");
    tx
}

fn with_the_rule_from(height: i64) -> Network {
    Network {
        shared_addresses_from: Some(height),
        ..Network::devnet_as_go()
    }
}

#[test]
fn the_test_network_takes_shared_addresses_from_its_first_block_and_the_development_network_from_block_4000()
 {
    // Nikola's decision of 16 December 2026: the development network,
    // which runs at block 3,815 without the rule, takes it from block
    // 4,000, so it is rehearsed there before the CVN Testnet, with no
    // restart.
    let devnet = Network::devnet();
    assert_eq!(devnet.shared_addresses_from, Some(4000));
    for height in [0, 1, 3815, 3999] {
        assert!(!devnet.shared_addresses_at(height), "{height}");
    }
    for height in [4000, 4001, 1_000_000, i64::MAX] {
        assert!(devnet.shared_addresses_at(height), "{height}");
    }
    // The Go program has no shared addresses on any network.
    for network in [
        Network::devnet_as_go(),
        Network::named_as_go("devnet").expect("the development network"),
    ] {
        assert_eq!(network.shared_addresses_from, None, "{}", network.name);
        for height in [0, 1, 4000, i64::MAX] {
            assert!(!network.shared_addresses_at(height));
        }
    }
    // Nikola's decision of 14 December 2026: on the CVN Testnet the rule
    // is in force "from the beginning", so no block it ever has is
    // without it. Block 0 holds no transfer.
    let testnet = Network::cvn_testnet();
    assert_eq!(testnet.shared_addresses_from, Some(1));
    assert!(!testnet.shared_addresses_at(0));
    for height in [1, 2, 1_000_000, i64::MAX] {
        assert!(testnet.shared_addresses_at(height));
    }
    assert_eq!(
        Network::named("")
            .expect("the test network")
            .shared_addresses_from,
        Some(1)
    );
    let named = with_the_rule_from(10);
    assert!(!named.shared_addresses_at(9));
    assert!(named.shared_addresses_at(10));
    assert!(named.shared_addresses_at(i64::MAX));
}

#[test]
fn a_shared_address_looks_like_any_other() {
    let keys = three_keys();
    let address = shared_address(&keys_text(&keys));
    assert!(looks_like_address(&address));
    // It is the address of none of its keys.
    for key in keys.iter() {
        assert_ne!(address, key.address);
    }
}

#[test]
fn a_transfer_signed_by_any_two_of_the_three_keys_is_sound_in_itself() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let address = shared_address(&keys_text(&keys));
    let tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));
    for places in [[0, 1], [0, 2], [1, 2]] {
        let signed = signed_by(tx.clone(), &keys, &places);
        assert!(signed.signature.len() <= 300, "{}", signed.signature.len());
        assert_eq!(
            check_transfer_standalone(&network, &signed),
            Ok(address.clone()),
            "{places:?}"
        );
    }
}

// On a network that names no height the transfer is of a version nobody
// knows, as it is to the Go program.
#[test]
fn a_network_that_names_no_height_does_not_know_the_version() {
    let keys = three_keys();
    for network in [Network::devnet_as_go(), Network::cvn_testnet_as_go()] {
        let tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));
        let signed = signed_by(tx, &keys, &[0, 1]);
        assert_eq!(
            check_transfer_standalone(&network, &signed),
            Err(TransferError::UnknownVersion(2)),
            "{}",
            network.name
        );
    }
}

#[test]
fn the_coins_of_a_shared_address_are_spent_by_two_of_its_keys_and_by_no_one_of_them() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let address = shared_address(&keys_text(&keys));
    let coin = cvn_core::transfer::Coin {
        amount: Amount::from_units(cvn("50")),
        recipient: address.clone(),
        ..Default::default()
    };
    let name = coin_key("TX_some_coin", 0);
    let lookup = |key: &str| (key == name).then(|| coin.clone());

    let two = signed_by(
        unsigned(&network, &keys, "TX_some_coin", cvn("50")),
        &keys,
        &[0, 2],
    );
    let (fee, spent) = check_transfer_against_coins(&network, &two, &lookup, &HashSet::new())
        .expect("two of the three keys spend the coin");
    assert_eq!(fee, 0);
    assert_eq!(spent.len(), 1);
    assert_eq!(spent[0].key, name);

    // One key alone, signing as the owner of an ordinary address, spends
    // nothing of it: the coin is not made out to that key's address.
    for key in keys.iter() {
        let alone = common::signed_test_transfer(&network, key, "TX_some_coin", cvn("50"));
        assert_eq!(
            check_transfer_against_coins(&network, &alone, &lookup, &HashSet::new()),
            Err(TransferError::NotTheSigners(name.clone()))
        );
    }

    // And two keys spend nothing of an address that is not the one their
    // three keys make.
    let another = cvn_core::transfer::Coin {
        recipient: keys[0].address.clone(),
        ..coin.clone()
    };
    let lookup = |key: &str| (key == name).then(|| another.clone());
    assert_eq!(
        check_transfer_against_coins(&network, &two, &lookup, &HashSet::new()),
        Err(TransferError::NotTheSigners(name.clone()))
    );
}

#[test]
fn on_a_chain_a_block_holds_such_a_transfer_from_the_height_named_and_not_below_it() {
    let mut chain = start_test_chain_with("devnet", |network| {
        network.shared_addresses_from = Some(3);
    });
    let keys = three_keys();
    let address = shared_address(&keys_text(&keys));
    let miner = test_address("miner");
    let mut date = chain.network().genesis_timestamp + 100;

    // Block 1 pays its reward to the shared address: paying one needs no
    // rule, for it is an address like any other.
    let first = chain.extend_test_chain(date, &address, &[]);
    let reward = &first.transactions[0];
    let units = reward.outputs[0].amount.units();
    assert_eq!(chain.balance_of(&address), units);
    let network = chain.network().clone();
    let transfer = signed_by(unsigned(&network, &keys, &reward.id, units), &keys, &[1, 2]);

    // Block 2 is below the height. A block that is sound in all else and
    // holds the transfer breaks a rule.
    date += 100;
    chain.now = date;
    let empty = chain.mine_test_block(date, &miner, &[], 0);
    assert_eq!(empty.height, 2);
    let mut early = empty.clone();
    early.transactions.push(transfer.clone());
    let early = chain.mined(early);
    assert_eq!(chain.judge(&early), Verdict::BreaksARule);
    assert_eq!(chain.judge(&empty), Verdict::Sound);
    assert!(chain.store(empty));

    // Block 3 is at the height, and holds it.
    date += 100;
    chain.now = date;
    let third = chain.extend_test_chain(date, &miner, std::slice::from_ref(&transfer));
    assert_eq!(third.height, 3);
    assert_eq!(chain.balance_of(&address), 0);
    assert_eq!(chain.balance_of(&test_address("recipient")), units);

    // The coin is spent: a block that holds the transfer again is refused.
    date += 100;
    chain.now = date;
    let mut again = chain.mine_test_block(date, &miner, &[], 0);
    again.transactions.push(transfer);
    let again = chain.mined(again);
    assert_eq!(chain.judge(&again), Verdict::BreaksARule);
}

// ---------------------------------------------------------------------------
// What is refused
// ---------------------------------------------------------------------------

/// The transfer with something changed, its identifier worked out again,
/// and signed by the keys in the places named.
fn changed(
    network: &Network,
    keys: &[TestKey; 3],
    places: &[usize],
    change: impl FnOnce(&mut Transaction),
) -> Transaction {
    let mut tx = unsigned(network, keys, "TX_some_coin", cvn("50"));
    change(&mut tx);
    tx.id = transaction_id(network, &tx);
    signed_by(tx, keys, places)
}

#[test]
fn one_signature_is_too_few_and_three_are_too_many() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));
    for (places, count) in [
        (&[][..], 0),
        (&[0][..], 1),
        (&[1][..], 1),
        (&[2][..], 1),
        (&[0, 1, 2][..], 3),
    ] {
        assert_eq!(
            check_transfer_standalone(&network, &signed_by(tx.clone(), &keys, places)),
            Err(TransferError::SharedSignatureCount(count)),
            "{places:?}"
        );
    }
}

#[test]
fn a_signature_counts_only_in_the_place_of_the_key_that_made_it() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));
    let good = signed_by(tx.clone(), &keys, &[0, 1]);
    let places: Vec<&str> = good.signature.split(',').collect();

    // The two signatures the other way round.
    let mut swapped = good.clone();
    swapped.signature = format!("{},{},", places[1], places[0]);
    assert_eq!(
        check_transfer_standalone(&network, &swapped),
        Err(TransferError::BadSharedSignature(1))
    );
    // The second key's signature moved to the third key's place.
    let mut moved = good.clone();
    moved.signature = format!("{},,{}", places[0], places[1]);
    assert_eq!(
        check_transfer_standalone(&network, &moved),
        Err(TransferError::BadSharedSignature(3))
    );
    // One key's signature written twice is not two keys' signatures.
    let mut twice = good.clone();
    twice.signature = format!("{},{},", places[0], places[0]);
    assert_eq!(
        check_transfer_standalone(&network, &twice),
        Err(TransferError::BadSharedSignature(2))
    );
    // A signature by a key that is none of the three.
    let stranger = generate_key_pair();
    let (r, s) = sign(&stranger.private_key, &tx.id).expect("a test key signs");
    let mut strange = good.clone();
    strange.signature = format!("{},{r}|{s},", places[0]);
    assert_eq!(
        check_transfer_standalone(&network, &strange),
        Err(TransferError::BadSharedSignature(2))
    );
    // A signature of another transfer.
    let other = signed_by(
        unsigned(&network, &keys, "TX_another_coin", cvn("50")),
        &keys,
        &[0, 1],
    );
    let mut borrowed = good.clone();
    borrowed.signature = other.signature;
    assert_eq!(
        check_transfer_standalone(&network, &borrowed),
        Err(TransferError::BadSharedSignature(1))
    );
}

#[test]
fn signatures_are_written_one_way() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let good = signed_by(
        unsigned(&network, &keys, "TX_some_coin", cvn("50")),
        &keys,
        &[0, 1],
    );
    let places: Vec<&str> = good.signature.split(',').collect();
    let with = |signature: String| {
        let mut tx = good.clone();
        tx.signature = signature;
        check_transfer_standalone(&network, &tx)
    };
    let form = Err(TransferError::SharedSignatureForm);
    // Two places, four places, an ordinary transfer's signature.
    assert_eq!(with(format!("{},{}", places[0], places[1])), form);
    assert_eq!(with(format!("{},{},,", places[0], places[1])), form);
    assert_eq!(with(places[0].to_string()), form);
    assert_eq!(with(String::new()), form);
    // Capital letters, a space, a number a digit short.
    assert_eq!(
        with(format!("{},{},", places[0].to_uppercase(), places[1])),
        form
    );
    assert_eq!(with(format!("{}, {},", places[0], places[1])), form);
    assert_eq!(with(format!("{},{},", &places[0][1..], places[1])), form);
    // The mirror image of a signature, which the curve takes as well.
    let (r, s) = places[1].split_once('|').expect("two numbers");
    let s = num_bigint::BigUint::parse_bytes(s.as_bytes(), 16).expect("hex");
    let mirror = cvn_core::signature::curve_order() - s;
    assert_eq!(
        with(format!("{},{r}|{mirror:064x},", places[0])),
        Err(TransferError::SignatureNotLower)
    );
}

#[test]
fn the_three_keys_are_written_one_way() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let [a, b, c] = [
        keys[0].public_key.as_str(),
        keys[1].public_key.as_str(),
        keys[2].public_key.as_str(),
    ];
    let form = Err(TransferError::SharedKeysForm);
    for written in [
        // Out of order, and a key twice.
        format!("{b}|{a}|{c}"),
        format!("{a}|{c}|{b}"),
        format!("{a}|{a}|{c}"),
        format!("{a}|{b}|{b}"),
        // Two keys, four keys, one key.
        format!("{a}|{b}"),
        format!("{a}|{b}|{c}|{c}"),
        a.to_string(),
        // Capital letters, another mark between, a bar at the end.
        format!("{}|{b}|{c}", a.to_uppercase()),
        format!("{a},{b},{c}"),
        format!("{a}|{b}|{c}|"),
        String::new(),
    ] {
        // The sender is left as it was: the keys are refused for how they
        // are written before anybody asks whose address they make.
        let tx = changed(&network, &keys, &[0, 1], |tx| {
            tx.public_key = written.clone()
        });
        assert_eq!(check_transfer_standalone(&network, &tx), form, "{written}");
    }
}

#[test]
fn the_sender_must_be_the_address_the_three_keys_make() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    // The address of one of the keys alone, and that of other three keys.
    let others = three_keys();
    for sender in [
        keys[0].address.clone(),
        shared_address(&keys_text(&others)),
        String::new(),
    ] {
        let tx = changed(&network, &keys, &[0, 1], |tx| tx.witness = sender.clone());
        assert_eq!(
            check_transfer_standalone(&network, &tx),
            Err(TransferError::SenderField),
            "{sender}"
        );
    }
}

#[test]
fn neither_version_is_taken_for_the_other() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    // What two keys signed, called an ordinary transfer.
    let good = signed_by(
        unsigned(&network, &keys, "TX_some_coin", cvn("50")),
        &keys,
        &[0, 1],
    );
    let mut as_ordinary = good.clone();
    as_ordinary.version = 1;
    assert_eq!(
        check_transfer_standalone(&network, &as_ordinary),
        Err(TransferError::PublicKeyForm)
    );
    // An ordinary transfer, called one from a shared address.
    let ordinary = common::signed_test_transfer(&network, &keys[0], "TX_some_coin", cvn("50"));
    assert_eq!(
        check_transfer_standalone(&network, &ordinary),
        Ok(keys[0].address.clone()),
        "set-up"
    );
    let mut as_shared = ordinary.clone();
    as_shared.version = 2;
    assert_eq!(
        check_transfer_standalone(&network, &as_shared),
        Err(TransferError::SharedKeysForm)
    );
    // The version is part of what is signed: changed, the identifier is
    // no longer the transfer's own.
    let mut renumbered = good.clone();
    renumbered.version = 3;
    assert_eq!(
        check_transfer_standalone(&network, &renumbered),
        Err(TransferError::UnknownVersion(3))
    );
    // Nothing else may ride along, as on an ordinary transfer.
    let mut with_extra = good.clone();
    with_extra.extra = GoList::from(vec![1u8]);
    assert_eq!(
        check_transfer_standalone(&network, &with_extra),
        Err(TransferError::ExtraFields)
    );
    let mut changed_after = good;
    changed_after.timestamp += 1;
    assert_eq!(
        check_transfer_standalone(&network, &changed_after),
        Err(TransferError::IdMismatch)
    );
}

#[test]
fn a_transfer_that_waits_is_asked_about_the_block_it_would_go_in() {
    use cvn_core::transfer::version_is_refused_at;
    let network = with_the_rule_from(10);
    let keys = three_keys();
    let shared = signed_by(
        unsigned(&network, &keys, "TX_some_coin", cvn("50")),
        &keys,
        &[0, 1],
    );
    let ordinary = common::signed_test_transfer(&network, &keys[0], "TX_some_coin", cvn("50"));
    assert!(version_is_refused_at(&network, 9, &shared));
    assert!(!version_is_refused_at(&network, 10, &shared));
    assert!(!version_is_refused_at(&network, 9, &ordinary));
    assert!(version_is_refused_at(&Network::devnet_as_go(), 10, &shared));
    assert!(!version_is_refused_at(
        &Network::devnet_as_go(),
        10,
        &ordinary
    ));
    // The development network as released: not in a block below 4,000,
    // and from it on.
    let devnet = Network::devnet();
    let on_devnet = signed_by(
        unsigned(&devnet, &keys, "TX_some_coin", cvn("50")),
        &keys,
        &[0, 1],
    );
    assert!(version_is_refused_at(&devnet, 3999, &on_devnet));
    assert!(!version_is_refused_at(&devnet, 4000, &on_devnet));
}

#[test]
fn the_programs_own_functions_make_the_address_the_recipe_makes() {
    use cvn_core::address::{
        SharedKeysError, address_of_shared_keys, shared_keys, shared_keys_text,
    };
    let keys = three_keys();
    let text = keys_text(&keys);
    let [a, b, c] = [
        keys[0].public_key.as_str(),
        keys[1].public_key.as_str(),
        keys[2].public_key.as_str(),
    ];
    assert_eq!(shared_keys(&text), Some([a, b, c]));
    assert_eq!(address_of_shared_keys(&text), Some(shared_address(&text)));
    // Three keys have one text, in whatever order they are given.
    for given in [[a, b, c], [c, b, a], [b, c, a], [b, a, c]] {
        assert_eq!(shared_keys_text(given), Ok(text.clone()));
    }
    assert_eq!(shared_keys_text([a, a, c]), Err(SharedKeysError::KeyTwice));
    assert_eq!(
        shared_keys_text([a, b, &c[1..]]),
        Err(SharedKeysError::KeyForm)
    );
    assert_eq!(address_of_shared_keys(&format!("{b}|{a}|{c}")), None);
    assert_eq!(address_of_shared_keys(a), None);
}

// ---------------------------------------------------------------------------
// The wallet's side
// ---------------------------------------------------------------------------

mod the_wallet {
    use super::*;
    use cvn_core::wallet::{
        SpendableCoin, WalletError, build_shared_transfer, shared_signatures_made,
        sign_shared_transfer,
    };

    fn one_coin(units: i64) -> Vec<SpendableCoin> {
        vec![SpendableCoin {
            tx_id: "TX_some_coin".to_string(),
            index: 0,
            amount: Amount::from_units(units),
            ..SpendableCoin::default()
        }]
    }

    fn started(network: &Network, keys: &[TestKey; 3]) -> Transaction {
        build_shared_transfer(
            network,
            &keys_text(keys),
            &test_address("recipient"),
            cvn("20"),
            cvn("1"),
            &one_coin(cvn("50")),
            1,
        )
        .expect("the transfer is put together")
    }

    #[test]
    fn one_key_starts_a_transfer_and_a_second_completes_it_in_either_order() {
        let network = with_the_rule_from(1);
        let keys = three_keys();
        let address = shared_address(&keys_text(&keys));
        let tx = started(&network, &keys);
        assert_eq!(tx.version, 2);
        assert_eq!(tx.witness, address);
        assert_eq!(tx.signature, ",,");
        assert_eq!(shared_signatures_made(&tx), Some(0));
        assert_eq!(tx.id, transaction_id(&network, &tx));
        // 20 to the recipient, 29 back to the shared address, 1 as the fee.
        assert_eq!(tx.outputs.len(), 2);
        assert_eq!(tx.outputs[0].recipient, test_address("recipient"));
        assert_eq!(tx.outputs[0].amount.units(), cvn("20"));
        assert_eq!(tx.outputs[1].recipient, address);
        assert_eq!(tx.outputs[1].amount.units(), cvn("29"));
        assert_eq!(tx.fee.units(), cvn("1"));

        let once = sign_shared_transfer(&network, &tx, &keys[2].private_key).expect("one signs");
        assert_eq!(shared_signatures_made(&once), Some(1));
        assert_eq!(once.id, tx.id);
        // With one signature it is no transfer yet.
        assert_eq!(
            check_transfer_standalone(&network, &once),
            Err(TransferError::SharedSignatureCount(1))
        );
        let twice =
            sign_shared_transfer(&network, &once, &keys[0].private_key).expect("another signs");
        assert_eq!(shared_signatures_made(&twice), Some(2));
        assert_eq!(check_transfer_standalone(&network, &twice), Ok(address));
        // It is the transfer the recipe makes, whoever signed first.
        assert_eq!(twice, signed_by(tx.clone(), &keys, &[0, 2]));
        let other_way = sign_shared_transfer(
            &network,
            &sign_shared_transfer(&network, &tx, &keys[0].private_key).expect("one signs"),
            &keys[2].private_key,
        )
        .expect("another signs");
        assert_eq!(other_way, twice);
    }

    #[test]
    fn a_key_signs_once_and_only_a_key_of_the_address_signs() {
        let network = with_the_rule_from(1);
        let keys = three_keys();
        let tx = started(&network, &keys);
        let stranger = generate_key_pair();
        assert_eq!(
            sign_shared_transfer(&network, &tx, &stranger.private_key),
            Err(WalletError::NotOneOfTheKeys)
        );
        let once = sign_shared_transfer(&network, &tx, &keys[1].private_key).expect("one signs");
        assert_eq!(
            sign_shared_transfer(&network, &once, &keys[1].private_key),
            Err(WalletError::AlreadySigned)
        );
        let twice =
            sign_shared_transfer(&network, &once, &keys[2].private_key).expect("another signs");
        assert_eq!(
            sign_shared_transfer(&network, &twice, &keys[0].private_key),
            Err(WalletError::AlreadyHasTwo)
        );
        // An ordinary transfer is not one to add a signature to.
        let ordinary = common::signed_test_transfer(&network, &keys[0], "TX_some_coin", cvn("50"));
        assert_eq!(
            sign_shared_transfer(&network, &ordinary, &keys[0].private_key),
            Err(WalletError::NotASharedTransfer)
        );
    }

    // The second holder is shown who is paid and how much, and signs the
    // identifier. A transfer whose contents no longer make its identifier
    // is not signed; and one remade to pay somebody else leaves the first
    // signature a signature of something else.
    #[test]
    fn a_transfer_changed_between_the_two_signatures_does_not_go_through() {
        let network = with_the_rule_from(1);
        let keys = three_keys();
        let once = sign_shared_transfer(&network, &started(&network, &keys), &keys[0].private_key)
            .expect("one signs");

        let mut repaid = once.clone();
        repaid.outputs.as_mut_slice()[0].recipient = test_address("a thief");
        assert_eq!(
            sign_shared_transfer(&network, &repaid, &keys[1].private_key),
            Err(WalletError::SharedTransferChanged(
                TransferError::IdMismatch
            ))
        );
        repaid.id = transaction_id(&network, &repaid);
        assert_eq!(
            sign_shared_transfer(&network, &repaid, &keys[1].private_key),
            Err(WalletError::KeysDoNotSign(
                TransferError::BadSharedSignature(1)
            ))
        );

        // The third round of outside review, part R10, F-06: what no
        // node would take is not given a first signature either, so a
        // holder's key signs nothing that is not a transfer.
        let mut to_no_address = started(&network, &keys);
        to_no_address.outputs.as_mut_slice()[0].recipient = "CVN_nobody".to_string();
        to_no_address.id = transaction_id(&network, &to_no_address);
        assert_eq!(
            sign_shared_transfer(&network, &to_no_address, &keys[0].private_key),
            Err(WalletError::KeysDoNotSign(TransferError::InvalidRecipient))
        );
        let mut pays_the_miner_more = started(&network, &keys);
        pays_the_miner_more.inputs.as_mut_slice()[0].amount_units += 1;
        pays_the_miner_more.id = transaction_id(&network, &pays_the_miner_more);
        assert!(matches!(
            sign_shared_transfer(&network, &pays_the_miner_more, &keys[0].private_key),
            Err(WalletError::KeysDoNotSign(
                TransferError::FeeMismatch { .. }
            ))
        ));

        let mut resent = once.clone();
        resent.witness = keys[0].address.clone();
        assert_eq!(
            sign_shared_transfer(&network, &resent, &keys[1].private_key),
            Err(WalletError::SharedTransferChanged(
                TransferError::SenderField
            ))
        );
    }

    #[test]
    fn a_wallet_makes_no_such_transfer_on_a_network_without_shared_addresses() {
        let keys = three_keys();
        let with_rule = with_the_rule_from(1);
        let tx = started(&with_rule, &keys);
        for network in [Network::devnet_as_go(), Network::cvn_testnet_as_go()] {
            assert_eq!(
                build_shared_transfer(
                    &network,
                    &keys_text(&keys),
                    &test_address("recipient"),
                    cvn("20"),
                    cvn("1"),
                    &one_coin(cvn("50")),
                    1,
                ),
                Err(WalletError::NoSharedAddressesHere)
            );
            assert_eq!(
                sign_shared_transfer(&network, &tx, &keys[0].private_key),
                Err(WalletError::NoSharedAddressesHere)
            );
        }
        // Keys not written as the keys of a shared address.
        let unordered = format!(
            "{}|{}|{}",
            keys[1].public_key, keys[0].public_key, keys[2].public_key
        );
        assert_eq!(
            build_shared_transfer(
                &with_rule,
                &unordered,
                &test_address("recipient"),
                cvn("20"),
                cvn("1"),
                &one_coin(cvn("50")),
                1,
            ),
            Err(WalletError::NotSharedKeys)
        );
    }
}

// ---------------------------------------------------------------------------
// Found by a reviewer on 14 December 2026
// ---------------------------------------------------------------------------

/// 128 hex digits that are the coordinates of no point of the curve.
fn no_point() -> String {
    let made_up = "1".repeat(128);
    assert!(
        !cvn_core::signature::verify_signature(&made_up, "x", &"1".repeat(64), &"1".repeat(64)),
        "set-up"
    );
    made_up
}

// Each of the three must be a key somebody could hold. Coins paid to an
// address made with two that are not could never be spent, and a mistyped
// key is, half the time, no point of the curve.
#[test]
fn a_key_that_is_no_point_of_the_curve_is_no_key_of_a_shared_address() {
    use cvn_core::address::{SharedKeysError, address_of_shared_keys, shared_keys_text};
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let junk = no_point();
    let (a, b) = (keys[0].public_key.as_str(), keys[1].public_key.as_str());
    assert_eq!(
        shared_keys_text([a, b, &junk]),
        Err(SharedKeysError::NotAKey)
    );
    let mut written = [a, b, junk.as_str()];
    written.sort_unstable();
    let written = written.join("|");
    assert_eq!(address_of_shared_keys(&written), None);

    // Two true keys sign beside it, and the sender is the address the
    // recipe would make of the three: refused for the keys all the same.
    let mut tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));
    tx.public_key = written.clone();
    tx.witness = shared_address(&written);
    tx.id = transaction_id(&network, &tx);
    let mut places = vec![String::new(); 3];
    for key in &keys[..2] {
        let place = written
            .split('|')
            .position(|k| k == key.public_key)
            .expect("the key is among the three");
        let (r, s) = sign(&key.private_key, &tx.id).expect("a test key signs");
        places[place] = format!("{r}|{s}");
    }
    tx.signature = places.join(",");
    assert_eq!(
        check_transfer_standalone(&network, &tx),
        Err(TransferError::SharedKeysForm)
    );
}

// ---------------------------------------------------------------------------
// What the third round's first reviewer found no test held (14 December
// 2026). Each of these fails when the line it names is taken out.
// ---------------------------------------------------------------------------

/// A sound transfer from a shared address, signed by the first two keys.
fn sound(network: &Network, keys: &[TestKey; 3]) -> Transaction {
    let tx = signed_by(
        unsigned(network, keys, "TX_some_coin", cvn("50")),
        keys,
        &[0, 1],
    );
    assert!(check_transfer_standalone(network, &tx).is_ok(), "set-up");
    tx
}

#[test]
fn a_shared_transfer_states_no_size_and_carries_no_signature_on_a_coin() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let tx = sound(&network, &keys);

    // Neither is in what is signed, so neither may be there at all.
    let mut sized = tx.clone();
    sized.data_size_kb = 1.0;
    assert_eq!(
        check_transfer_standalone(&network, &sized),
        Err(TransferError::ExtraFields)
    );
    let mut on_a_coin = tx;
    on_a_coin.inputs.as_mut_slice()[0].signature = "anything".to_string();
    assert_eq!(
        check_transfer_standalone(&network, &on_a_coin),
        Err(TransferError::ExtraFields)
    );
}

#[test]
fn a_shared_transfer_signed_for_one_network_is_none_on_another() {
    let network = with_the_rule_from(1);
    let other = Network {
        name: "another network".to_string(),
        ..with_the_rule_from(1)
    };
    let keys = three_keys();
    let tx = sound(&network, &keys);

    // The network's name is in what is signed: on another network the
    // identifier is another, and the signatures are of the first.
    assert_ne!(transaction_id(&other, &tx), tx.id);
    assert_eq!(
        check_transfer_standalone(&other, &tx),
        Err(TransferError::IdMismatch)
    );
    let mut renamed = tx;
    renamed.id = transaction_id(&other, &renamed);
    assert_eq!(
        check_transfer_standalone(&other, &renamed),
        Err(TransferError::BadSharedSignature(1))
    );
}

/// Everything that says where the coins go is in what both keys signed.
/// A holder who has the first signature, or anyone who sees the signed
/// transfer, changes one thing: the identifier is then another, and with
/// the new identifier written in the signatures are of the old one.
#[test]
fn nothing_that_was_signed_can_be_changed_afterwards() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let tx = sound(&network, &keys);
    type Change = Box<dyn Fn(&mut Transaction)>;
    fn a(change: impl Fn(&mut Transaction) + 'static) -> Change {
        Box::new(change)
    }
    let changes: Vec<(&str, Change)> = vec![
        ("the fee", a(|tx| tx.fee = Amount::from_units(1))),
        (
            "what a coin is said to be worth",
            a(|tx| tx.inputs.as_mut_slice()[0].amount_units += 1),
        ),
        (
            "which coin is spent",
            a(|tx| tx.inputs.as_mut_slice()[0].source_tx_id = "TX_another_coin".to_string()),
        ),
        (
            "which output of it",
            a(|tx| tx.inputs.as_mut_slice()[0].index = 1),
        ),
        (
            "a second coin",
            a(|tx| {
                tx.inputs.push(Input {
                    source_tx_id: "TX_another_coin".to_string(),
                    index: 0,
                    signature: String::new(),
                    amount_units: 1,
                })
            }),
        ),
        (
            "who is paid",
            a(|tx| tx.outputs.as_mut_slice()[0].recipient = test_address("a thief")),
        ),
        (
            "how much",
            a(|tx| tx.outputs.as_mut_slice()[0].amount = Amount::from_units(cvn("49"))),
        ),
        (
            "a second payment",
            a(|tx| {
                tx.outputs.push(Output {
                    recipient: test_address("a thief"),
                    amount: Amount::from_units(cvn("1")),
                })
            }),
        ),
        ("the date", a(|tx| tx.timestamp += 1)),
    ];
    for (what, change) in changes {
        let mut altered = tx.clone();
        change(&mut altered);
        assert_ne!(transaction_id(&network, &altered), tx.id, "{what}");
        assert_eq!(
            check_transfer_standalone(&network, &altered),
            Err(TransferError::IdMismatch),
            "{what}"
        );
        altered.id = transaction_id(&network, &altered);
        assert_eq!(
            check_transfer_standalone(&network, &altered),
            Err(TransferError::BadSharedSignature(1)),
            "{what}"
        );
    }
}

/// A block of a branch is asked, before its work is counted, whether any
/// chain could hold it. One below the height that holds such a transfer
/// could be in none.
#[test]
fn no_chain_could_hold_a_block_below_the_height_with_such_a_transfer() {
    use cvn_core::chain::no_chain_could_hold;
    let mut chain = start_test_chain_with("devnet", |network| {
        network.shared_addresses_from = Some(3);
    });
    let keys = three_keys();
    let address = shared_address(&keys_text(&keys));
    let miner = test_address("miner");
    let mut date = chain.network().genesis_timestamp + 100;
    let first = chain.extend_test_chain(date, &address, &[]);
    let reward = &first.transactions[0];
    let units = reward.outputs[0].amount.units();
    let network = chain.network().clone();
    let transfer = signed_by(unsigned(&network, &keys, &reward.id, units), &keys, &[0, 2]);

    date += 100;
    chain.now = date;
    let empty = chain.mine_test_block(date, &miner, &[], 0);
    let mut early = empty.clone();
    early.transactions.push(transfer.clone());
    let early = chain.mined(early);
    assert_eq!(early.height, 2);
    assert!(no_chain_could_hold(&network, &early));
    assert!(!no_chain_could_hold(&network, &empty));
    assert!(chain.store(empty));

    date += 100;
    chain.now = date;
    let third = chain.extend_test_chain(date, &miner, std::slice::from_ref(&transfer));
    assert_eq!(third.height, 3);
    assert!(!no_chain_could_hold(&network, &third));
}

/// Such a block is refused for its height before anything is worked out
/// of its transfer: no signature is checked and no coin is looked for.
#[test]
fn a_block_below_the_height_is_refused_for_the_version_before_its_coins_are_looked_at() {
    use cvn_core::transfer::{BlockRuleError, validate_block_transactions};
    let mut chain = start_test_chain_with("devnet", |network| {
        network.shared_addresses_from = Some(3);
    });
    let keys = three_keys();
    let miner = test_address("miner");
    let date = chain.network().genesis_timestamp + 100;
    let network = chain.network().clone();
    // It spends a coin that is nowhere, and one of its signatures is by
    // no key of the three.
    let mut transfer = signed_by(
        unsigned(&network, &keys, "TX_no_such_coin", cvn("50")),
        &keys,
        &[0, 2],
    );
    let stranger = generate_key_pair();
    let (r, s) = sign(&stranger.private_key, &transfer.id).expect("a test key signs");
    let first = transfer
        .signature
        .split(',')
        .next()
        .expect("a place")
        .to_string();
    transfer.signature = format!("{first},,{r}|{s}");

    let mut early = chain.mine_test_block(date, &miner, &[], 0);
    early.transactions.push(transfer.clone());
    let early = chain.mined(early);
    assert_eq!(early.height, 1);
    let looked = std::cell::Cell::new(0);
    let lookup = |_: &str| {
        looked.set(looked.get() + 1);
        None
    };
    let refused = validate_block_transactions(&network, &early, &lookup, 0).unwrap_err();
    assert_eq!(
        refused,
        BlockRuleError::Transfer {
            id: transfer.id.clone(),
            source: TransferError::UnknownVersion(2),
        }
    );
    // One look, for the reward's own name; none for the transfer.
    assert_eq!(looked.get(), 1);
}

#[test]
fn a_key_of_noughts_and_a_key_with_a_space_are_no_keys_of_a_shared_address() {
    use cvn_core::address::{SharedKeysError, address_of_shared_keys, shared_keys_text};
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let (a, b) = (keys[0].public_key.as_str(), keys[1].public_key.as_str());

    // 128 noughts are the coordinates of no point: not of the point at
    // infinity either, which has none.
    let noughts = "0".repeat(128);
    assert_eq!(
        shared_keys_text([a, b, &noughts]),
        Err(SharedKeysError::NotAKey)
    );
    let written = format!("{noughts}|{a}|{b}");
    assert_eq!(address_of_shared_keys(&written), None);

    // A space before a key, after one, or in place of a digit.
    let spaced = [
        format!("{a}|{b}| {}", keys[2].public_key),
        format!("{a}|{b}|{} ", keys[2].public_key),
        format!("{a}|{b}|{} ", &keys[2].public_key[..127]),
        format!(" {}|{b}|{}", &a[1..], keys[2].public_key),
    ];
    for text in spaced {
        assert_eq!(address_of_shared_keys(&text), None, "{text:?}");
        let mut tx = sound(&network, &keys);
        tx.public_key = text.clone();
        tx.id = transaction_id(&network, &tx);
        assert_eq!(
            check_transfer_standalone(&network, &tx),
            Err(TransferError::SharedKeysForm),
            "{text:?}"
        );
    }
    let with_space = format!("{} ", &keys[2].public_key[..127]);
    assert_eq!(
        shared_keys_text([a, b, &with_space]),
        Err(SharedKeysError::KeyForm)
    );
}

/// A transfer from a shared address is longer than an ordinary one, by its
/// two more keys and its second signature, and is measured at its length:
/// the room of a block and the fifth kept for transfers that pay nothing
/// are counted in these bytes.
#[test]
fn a_shared_transfer_is_measured_at_its_own_length() {
    use cvn_core::block::transaction_size_bytes;
    use cvn_core::transfer::signing_body;
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let shared = sound(&network, &keys);
    assert_eq!(shared.public_key.len(), 3 * 128 + 2);
    assert_eq!(shared.signature.len(), 2 * 129 + 2);
    assert_eq!(
        transaction_size_bytes(&network, &shared),
        shared.id.len() + signing_body(&network, &shared).len() + shared.signature.len()
    );
    let ordinary = common::signed_test_transfer(&network, &keys[0], "TX_some_coin", cvn("50"));
    assert!(
        transaction_size_bytes(&network, &shared)
            >= transaction_size_bytes(&network, &ordinary) + 2 * 129 + 131
    );
}

/// The same transfer can be signed by another two of the three, and a
/// key may sign it more than once with another number of its own: the
/// identifier is of what is signed and not of the signatures, as an
/// ordinary transfer's is. Every such signing is sound, they all have the
/// one identifier, and the chain holds one of them: once the coin is
/// spent the others spend nothing.
#[test]
fn one_identifier_has_three_pairs_of_signers_and_the_chain_holds_one() {
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let address = shared_address(&keys_text(&keys));
    let coin = cvn_core::transfer::Coin {
        amount: Amount::from_units(cvn("50")),
        recipient: address,
        ..Default::default()
    };
    let name = coin_key("TX_some_coin", 0);
    let lookup = |key: &str| (key == name).then(|| coin.clone());
    let tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));
    let pairs = [[0usize, 1], [0, 2], [1, 2]];
    let mut written = HashSet::new();
    for pair in pairs {
        let signed = signed_by(tx.clone(), &keys, &pair);
        assert_eq!(signed.id, tx.id);
        assert!(check_transfer_against_coins(&network, &signed, &lookup, &HashSet::new()).is_ok());
        written.insert(signed.signature.clone());
    }
    assert_eq!(written.len(), 3);

    // One of them is in a block: its first output is a coin of that name.
    let made = coin_key(&tx.id, 0);
    let after = |key: &str| (key == made).then(|| coin.clone());
    for pair in pairs {
        let signed = signed_by(tx.clone(), &keys, &pair);
        assert_eq!(
            check_transfer_against_coins(&network, &signed, &after, &HashSet::new()),
            Err(TransferError::AlreadyOnChain(tx.id.clone()))
        );
    }
}

/// The CVN Testnet has shared addresses from its first block, and from
/// the same block a size must be written as a node writes it: a size of
/// minus nought reads as nought, and without that rule the one transfer
/// could be kept and passed on in two writings (the third round's first
/// reviewer, 14 December 2026). The Go program has none of the rules the
/// test network names a height for (these two, the published RandomX and
/// the root of a block's transactions, the last two since 15 December
/// 2026), and the network as the Go program has it names none of them.
#[test]
fn the_test_network_wants_sizes_written_plainly_too_and_its_go_form_has_none_of_its_rules() {
    use cvn_core::transfer::size_is_refused_at;
    let testnet = Network::cvn_testnet();
    assert_eq!(testnet.plain_sizes_from, Some(1));
    let keys = three_keys();
    let mut tx = sound(&testnet, &keys);
    tx.data_size_kb = -0.0;
    tx.size_oddly_written = true;
    assert!(check_transfer_standalone(&testnet, &tx).is_ok());
    assert!(size_is_refused_at(&testnet, 1, &tx));

    let as_go = Network::named_as_go("cvn_testnet").expect("the test network");
    assert_eq!(as_go.name, "cvn_testnet");
    assert_eq!(as_go.shared_addresses_from, None);
    assert_eq!(as_go.plain_sizes_from, None);
    assert_eq!(as_go.published_randomx_from, None);
    assert_eq!(as_go.transactions_root_from, None);
    // Nor did the Go program ever name the network's start (20 December
    // 2026). Those four rules and the start are all that differs.
    assert!(as_go.anchor.unscheduled);
    assert_eq!(
        Network {
            anchor: testnet.anchor.clone(),
            shared_addresses_from: Some(1),
            plain_sizes_from: Some(1),
            published_randomx_from: Some(1),
            transactions_root_from: Some(1),
            ..as_go
        },
        testnet
    );
    assert_eq!(
        check_transfer_standalone(&Network::named_as_go("").expect("the test network"), &tx),
        Err(TransferError::UnknownVersion(2))
    );
}

/// What a holder is handed to sign second is asked how many signatures
/// it has that stand: each one written is checked against the key of its
/// place, before anybody is asked for a key of their own.
#[test]
fn the_signatures_a_begun_transfer_has_are_counted_only_if_they_stand() {
    use cvn_core::transfer::shared_signatures_that_stand;
    use cvn_core::wallet::shared_signatures_made;
    let network = with_the_rule_from(1);
    let keys = three_keys();
    let tx = unsigned(&network, &keys, "TX_some_coin", cvn("50"));

    let mut none = tx.clone();
    none.signature = ",,".to_string();
    assert_eq!(shared_signatures_that_stand(&none), Ok(0));
    for place in 0..3 {
        let one = signed_by(tx.clone(), &keys, &[place]);
        assert_eq!(shared_signatures_that_stand(&one), Ok(1));
    }
    assert_eq!(
        shared_signatures_that_stand(&signed_by(tx.clone(), &keys, &[0, 2])),
        Ok(2)
    );

    // A signature by a stranger, or by another of the three, in the
    // second place.
    let stranger = generate_key_pair();
    for signer in [&stranger, &keys[0]] {
        let (r, s) = sign(&signer.private_key, &tx.id).expect("a test key signs");
        let mut forged = tx.clone();
        forged.signature = format!(",{r}|{s},");
        assert_eq!(shared_signatures_made(&forged), Some(1));
        assert_eq!(
            shared_signatures_that_stand(&forged),
            Err(TransferError::BadSharedSignature(2))
        );
    }
    // Something that is no signature at all.
    let mut junk = tx.clone();
    junk.signature = ",not a signature,".to_string();
    assert_eq!(shared_signatures_made(&junk), Some(1));
    assert_eq!(
        shared_signatures_that_stand(&junk),
        Err(TransferError::SharedSignatureForm)
    );

    // Places are counted without a list of them being made: a text of
    // nothing but commas, as long as a begun transfer may be, is no
    // three places.
    let mut commas = tx;
    commas.signature = ",".repeat(256 * 1024);
    assert_eq!(shared_signatures_made(&commas), None);
    assert_eq!(
        shared_signatures_that_stand(&commas),
        Err(TransferError::SharedSignatureForm)
    );
}
