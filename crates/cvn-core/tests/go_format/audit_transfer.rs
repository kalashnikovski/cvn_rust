//! The Go program's audit tests of a transfer (audit_transfer_test.go),
//! translated.

use std::collections::{HashMap, HashSet};

use crate::common::{TestKey, cvn, generate_key_pair, network, signed, test_address};
use cvn_core::amount::{Amount, format_units};
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::signature::{curve_order, half_order};
use cvn_core::transfer::{Coin, check_transfer_against_coins};
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_core::wire::{Input, Transaction};

/// The Go wallet dates a transfer by the clock. The date is not what is
/// tested here; any date will do.
const DATED: i64 = 1_794_614_500;

/// A named change to a transfer.
type Change = (&'static str, fn(&mut Transaction));

/// A wallet-built transfer on the launch rules, with the wallet's key and the
/// coin set it spends from (Go: `launchTransfer`).
struct Launch {
    network: Network,
    tx: Transaction,
    key: TestKey,
    coins: HashMap<String, Coin>,
}

impl Launch {
    fn new() -> Launch {
        let network = network("devnet");
        let key = generate_key_pair();
        let coins = HashMap::from([(
            "TX_A_0".to_string(),
            Coin {
                amount: Amount::from_units(cvn("50")),
                recipient: key.address.clone(),
                age: 0,
                held_units: 0,
            },
        )]);
        let tx = build_signed_transfer(
            &network,
            &key.private_key,
            &key.public_key,
            &test_address("someone"),
            cvn("10"),
            cvn("0.5"),
            &[SpendableCoin {
                tx_id: "TX_A".to_string(),
                index: 0,
                amount: Amount::from_units(cvn("50")),
                ..SpendableCoin::default()
            }],
            DATED,
        )
        .expect("the wallet builds the transfer");
        let launch = Launch {
            network,
            tx,
            key,
            coins,
        };
        let checked = launch.check(&launch.tx);
        assert_eq!(
            checked.as_ref().map(|(fee, _)| *fee),
            Ok(cvn("0.5")),
            "the wallet's own transfer: {checked:?}"
        );
        launch
    }

    /// What the rules say of a transfer against the coins, with none of them
    /// already being spent. The answer is the fee, or why it is refused.
    fn check(&self, tx: &Transaction) -> Result<(i64, usize), cvn_core::transfer::TransferError> {
        let lookup = |key: &str| self.coins.get(key).cloned();
        check_transfer_against_coins(&self.network, tx, &lookup, &HashSet::new())
            .map(|(fee, spent)| (fee, spent.len()))
    }

    /// Gives a changed transfer its identifier and signature again (Go:
    /// `resign`).
    fn resign(&self, tx: Transaction) -> Transaction {
        signed(&self.network, tx, &self.key.private_key)
    }
}

/// Audit finding: a wallet works out its change from the coin amounts a node
/// reports. A node that understates them makes the wallet sign away the
/// difference as a fee. The sender now signs the amount of every coin spent
/// and the fee, so such a transfer is simply invalid.
///
/// Go: TestALyingNodeCannotTurnChangeIntoAFee
#[test]
fn a_lying_node_cannot_turn_change_into_a_fee() {
    let launch = Launch::new();

    // The node says the 50 CVN coin holds 11. The wallet sends 10, pays the
    // 0.5 fee it was asked for, and believes 0.5 comes back as change.
    let understated = [SpendableCoin {
        tx_id: "TX_A".to_string(),
        index: 0,
        amount: Amount::from_units(cvn("11")),
        ..SpendableCoin::default()
    }];
    let tx = build_signed_transfer(
        &launch.network,
        &launch.key.private_key,
        &launch.key.public_key,
        &test_address("someone"),
        cvn("10"),
        cvn("0.5"),
        &understated,
        DATED,
    )
    .expect("the wallet builds the transfer");
    if let Ok((fee, _)) = launch.check(&tx) {
        panic!(
            "the transfer was accepted, and {} CVN of the sender's money became a fee",
            format_units(fee)
        );
    }
}

/// Go: TestTheFeeASenderSignsIsTheFeeTaken
#[test]
fn the_fee_a_sender_signs_is_the_fee_taken() {
    let launch = Launch::new();
    let changes: [Change; 4] = [
        ("a smaller fee than is really paid", |tx| {
            tx.fee = Amount::from_units(cvn("0.1"))
        }),
        ("a larger fee than is really paid", |tx| {
            tx.fee = Amount::from_units(cvn("5"))
        }),
        ("an input amount that is not the coin's", |tx| {
            tx.inputs = GoList::from(vec![Input {
                source_tx_id: "TX_A".to_string(),
                index: 0,
                signature: String::new(),
                amount_units: cvn("49"),
            }]);
        }),
        ("no input amount", |tx| {
            tx.inputs = GoList::from(vec![Input {
                source_tx_id: "TX_A".to_string(),
                index: 0,
                signature: String::new(),
                amount_units: 0,
            }]);
        }),
    ];
    for (name, change) in changes {
        let mut altered = launch.tx.clone();
        change(&mut altered);
        let altered = launch.resign(altered);
        assert!(
            launch.check(&altered).is_err(),
            "a transfer stating {name} was accepted"
        );
    }
}

/// Audit finding: a signature could be rewritten by anyone into another that
/// is just as valid, so the same transfer could appear in a block in more
/// than one form. On the launch rules there is one form.
///
/// Go: TestATransferHasOneForm
#[test]
fn a_transfer_has_one_form() {
    let launch = Launch::new();
    let tx = &launch.tx;
    let parts: Vec<&str> = tx.signature.split('|').collect();
    assert!(
        parts.len() == 2
            && parts[0].len() == 64
            && parts[1].len() == 64
            && tx.signature == tx.signature.to_lowercase(),
        "the wallet's signature is not in the fixed form: {:?}",
        tx.signature
    );
    let s = num_bigint::BigUint::parse_bytes(parts[1].as_bytes(), 16)
        .expect("the second number of the signature is hex");
    let order = curve_order();
    assert!(
        s <= half_order(),
        "the wallet signed with the high form of the signature"
    );
    let high_s = &order - &s;

    let rewritten: [(&str, String); 3] = [
        (
            "the mirror-image signature",
            format!("{}|{high_s:0>64x}", parts[0]),
        ),
        ("a signature in capitals", tx.signature.to_uppercase()),
        (
            "a signature with a leading zero added",
            format!("0{}|{}", parts[0], parts[1]),
        ),
    ];
    for (name, signature) in rewritten {
        let mut altered = tx.clone();
        altered.signature = signature;
        assert!(launch.check(&altered).is_err(), "{name} was accepted");
    }
    // These change what is signed, so they are signed again; the form is
    // still refused.
    let resigned: [Change; 2] = [
        ("a note in the sender field", |tx| {
            tx.witness = "hello from me".to_string()
        }),
        ("a public key in capitals", |tx| {
            tx.public_key = tx.public_key.to_uppercase()
        }),
    ];
    for (name, change) in resigned {
        let mut altered = tx.clone();
        change(&mut altered);
        let altered = launch.resign(altered);
        assert!(
            launch.check(&altered).is_err(),
            "a transfer with {name} was accepted"
        );
    }
}
