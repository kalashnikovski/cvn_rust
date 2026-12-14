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
fn no_network_names_a_height_for_shared_addresses() {
    for network in [
        Network::devnet(),
        Network::devnet_as_go(),
        Network::cvn_testnet(),
    ] {
        assert_eq!(network.shared_addresses_from, None, "{}", network.name);
        for height in [0, 1, 2, 1_000_000, i64::MAX] {
            assert!(!network.shared_addresses_at(height));
        }
    }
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
    for network in [Network::devnet_as_go(), Network::devnet()] {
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
    let third = chain.extend_test_chain(date, &miner, &[transfer.clone()]);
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
