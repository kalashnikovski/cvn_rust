//! Paying out: what is owed is set aside in payments, a payment that is
//! signed is sent and settled once it is deep in the chain, and one that is
//! never signed gives its amounts back.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cvn_core::address::{ADDRESS_PREFIX, complete_older_address};
use cvn_core::amount::Amount;
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::transfer::transaction_id;
use cvn_core::wire::{Input, Output, Transaction};
use cvn_pool::chain::{Chain, SeenBlock, SeenTransfer, read_chain};
use cvn_pool::pay::{
    Node, Paying, Settings, Told, no_coin_in_two_payments, payment_looks_right, payment_matches,
};
use cvn_pool::payments::{Payment, PaymentPlan, PaymentState, Pays, Spent};
use cvn_pool::{Account, Coin, Found, Part, PoolRecord};

const CVN: i64 = 100_000_000;
const FEE: i64 = 100_000;
const SMALLEST: i64 = 200_000;
const SMALLEST_COIN: i64 = 10_000;
/// How many blocks must stand on a block before it counts, in these tests.
const DEPTH: i64 = 3;

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("a folder for the test")
}

fn record_in(folder: &Path) -> PathBuf {
    folder.join("pool_devnet.db")
}

/// An address of the network, the `number`th of the test's.
fn address(number: u32) -> String {
    complete_older_address(&format!("{ADDRESS_PREFIX}{number:040x}")).expect("an address")
}

fn pool() -> String {
    address(999_999)
}

/// The pool found a block at `height` that has come to count. It owes each
/// address its part, and `extra` units more to an address of its own, too
/// little ever to be paid.
fn owed_from(record: &PoolRecord, height: i64, parts: &[(String, i64)], extra: i64) {
    let mut parts = parts.to_vec();
    if extra > 0 {
        parts.push((address(777_777), extra));
    }
    let units: i64 = parts.iter().map(|(_, units)| units).sum();
    let extra = 0;
    record
        .add_block(Found {
            height,
            hash: format!("h{height}"),
            at: 100,
            finder: parts[0].0.clone(),
            difficulty: 50,
            reward_units: units + extra,
            window_work: 100,
            parts: parts
                .iter()
                .map(|(address, units)| Part {
                    address: address.clone(),
                    units: *units,
                    work: *units,
                    in_block: false,
                })
                .collect(),
            pool_output: 0,
            pool_units: units + extra,
        })
        .expect("the block is recorded");
    record
        .decide(
            height,
            &format!("h{height}"),
            true,
            height + DEPTH,
            &format!("reward-of-{height}"),
        )
        .expect("the block is counted")
        .expect("it was waiting");
}

fn plan<'a>(pool: &'a str, now: i64, usable: &'a dyn Fn(&Coin) -> bool) -> PaymentPlan<'a> {
    PaymentPlan {
        now,
        pool_address: pool,
        minimum_units: CVN,
        fee_units: FEE,
        smallest_units: SMALLEST,
        not_paid_since: now - 12 * 3_600,
        min_output_units: SMALLEST_COIN,
        usable,
    }
}

fn any(_: &Coin) -> bool {
    true
}

fn account(record: &PoolRecord, address: &str) -> Account {
    record.account(address, 50).0
}

fn adds_up(record: &PoolRecord, folder: &Path) {
    record
        .write_backup(&folder.join("backups"), 3, 1_000_000)
        .expect("the record adds up");
}

#[test]
fn what_is_owed_is_set_aside_sent_and_settled() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let (ann, ben, cat, pool) = (address(1), address(2), address(3), pool());
    owed_from(
        &record,
        7,
        &[
            (ann.clone(), 3 * CVN),
            (ben.clone(), CVN),
            (cat.clone(), 150_000),
        ],
        50_000,
    );

    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &any))
        .expect("a run");
    assert_eq!(reason, "");
    assert_eq!(prepared.len(), 1);
    let payment = &prepared[0];
    assert_eq!((payment.serial, payment.state), (1, PaymentState::Prepared));
    // The most owed first; the fee is shared; CAT is owed less than the
    // least the pool pays.
    let lines: Vec<(&str, i64, i64)> = payment
        .lines
        .iter()
        .map(|line| (line.address.as_str(), line.debit, line.receives))
        .collect();
    assert_eq!(
        lines,
        vec![
            (ann.as_str(), 3 * CVN, 3 * CVN - FEE / 2),
            (ben.as_str(), CVN, CVN - FEE / 2)
        ]
    );
    assert_eq!(payment.change_units, 200_000);
    assert_eq!(
        payment.outputs,
        vec![
            Pays {
                recipient: ann.clone(),
                units: 3 * CVN - FEE / 2
            },
            Pays {
                recipient: ben.clone(),
                units: CVN - FEE / 2
            },
            Pays {
                recipient: pool.clone(),
                units: 200_000
            },
        ]
    );
    assert_eq!(
        payment.inputs,
        vec![Spent {
            txid: "reward-of-7".to_string(),
            index: 0,
            units: 4 * CVN + 200_000
        }]
    );
    let on_its_way = account(&record, &ann);
    assert_eq!((on_its_way.owed, on_its_way.pending), (0, 3 * CVN));
    assert_eq!(record.coins()[0].held_by, 1);
    assert_eq!(record.coins_held(), (0, 1, 0, 4 * CVN + 200_000));
    adds_up(&record, folder.path());

    // A second run finds nothing more to pay and no coin free.
    let (again, _) = record
        .prepare_payments(&plan(&pool, 1_001, &any))
        .expect("a run");
    assert!(again.is_empty());

    // The transfer as it was signed: the check of the record reads it.
    let signed = really_signed_for(&prepared[0], &pool, 1);
    let sent = record
        .mark_sent(1, &signed.id, signed.to_json(), 1_010, 12)
        .expect("written")
        .expect("it was waiting to be signed");
    assert_eq!(
        (sent.state, sent.sent_at, sent.sent_at_height),
        (PaymentState::Sent, 1_010, 12)
    );
    assert!(record.knows_transfer(&signed.id));
    // Sent is sent: it is not given back, and not marked sent again.
    assert!(!record.return_payment(1, 12).expect("written"));
    assert!(
        record
            .mark_sent(1, "another", "{}".to_string(), 1_011, 12)
            .expect("written")
            .is_none()
    );
    // Not settled before it is known to be mined.
    assert!(record.settle_payment(1, 20).expect("written").is_none());
    record.note_mined(1, 13, "h13").expect("written");
    adds_up(&record, folder.path());
    let settled = record
        .settle_payment(1, 16)
        .expect("written")
        .expect("it settles");
    assert_eq!(
        (settled.state, settled.decided_at_height, settled.transfer),
        (PaymentState::Settled, 16, None)
    );
    let paid = account(&record, &ann);
    assert_eq!(
        (paid.owed, paid.pending, paid.paid, paid.earned),
        (0, 0, 3 * CVN, 3 * CVN)
    );
    // The coin it spent is gone, and its change is the pool's to spend.
    assert_eq!(
        record.coins(),
        vec![Coin {
            txid: signed.id.clone(),
            index: 2,
            units: 200_000,
            held_by: 0
        }]
    );
    adds_up(&record, folder.path());
    drop(record);

    // All of it is in the file.
    let record = PoolRecord::open(record_in(folder.path()), 2_000).expect("opened again");
    assert_eq!(account(&record, &ben).paid, CVN);
    assert_eq!(
        record.payment(1).expect("kept").state,
        PaymentState::Settled
    );
    assert!(record.knows_transfer(&signed.id));
}

#[test]
fn a_payment_never_signed_gives_its_amounts_and_coins_back() {
    let folder = folder();
    let path = record_in(folder.path());
    let record = PoolRecord::open(&path, 100).expect("a new record");
    let (ann, pool) = (address(1), pool());
    owed_from(&record, 7, &[(ann.clone(), 2 * CVN)], 0);
    record
        .prepare_payments(&plan(&pool, 1_000, &any))
        .expect("a run");

    // Ten minutes have not passed.
    assert!(record.return_stale_payments(900, 600, 7_200, 12).is_empty());
    assert_eq!(record.return_stale_payments(1_001, 600, 7_200, 12), vec![1]);
    let back = account(&record, &ann);
    assert_eq!((back.owed, back.pending), (2 * CVN, 0));
    assert_eq!(record.coins()[0].held_by, 0);
    let returned = record.payment(1).expect("kept");
    assert_eq!(
        (returned.state, returned.decided_at_height),
        (PaymentState::Returned, 12)
    );
    adds_up(&record, folder.path());

    // The command gives one back before its time.
    let (prepared, _) = record
        .prepare_payments(&plan(&pool, 1_100, &any))
        .expect("a run");
    assert_eq!(prepared[0].serial, 2);
    assert!(record.return_payment(2, 13).expect("written"));
    assert!(!record.return_payment(2, 13).expect("written"));
    assert_eq!(account(&record, &ann).owed, 2 * CVN);

    // A payment prepared before the record was opened may have been signed
    // and sent by the program that ran before. It is kept until a transfer
    // signed for it has had time to be mined and found.
    record
        .prepare_payments(&plan(&pool, 1_200, &any))
        .expect("a run");
    drop(record);
    let record = PoolRecord::open(&path, 5_000).expect("opened again");
    assert!(
        record
            .return_stale_payments(6_000, 600, 7_200, 14)
            .is_empty()
    );
    assert_eq!(account(&record, &ann).pending, 2 * CVN);
    assert_eq!(
        record.return_stale_payments(5_000 + 7_200, 600, 7_200, 14),
        vec![3]
    );
    assert_eq!(account(&record, &ann).owed, 2 * CVN);
}

#[test]
fn payments_are_built_in_transfers_of_forty_nine() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let parts: Vec<(String, i64)> = (1..=60).map(|number| (address(number), CVN)).collect();
    owed_from(&record, 7, &parts, 0);
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &any))
        .expect("a run");
    // The one coin pays the first transfer; the eleven left wait for its
    // change to settle.
    assert!(reason.starts_with("the pool's address does not hold enough settled coins"));
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].lines.len(), 49);
    assert_eq!(prepared[0].outputs.len(), 50);
    assert_eq!(prepared[0].change_units, 11 * CVN);
    // 100,000 over 49: 2,040 each and 40 left, one each to the first 40.
    let fees: Vec<i64> = prepared[0]
        .lines
        .iter()
        .map(|line| line.debit - line.receives)
        .collect();
    assert_eq!(fees.iter().sum::<i64>(), FEE);
    assert!(fees[..40].iter().all(|fee| *fee == 2_041));
    assert!(fees[40..].iter().all(|fee| *fee == 2_040));
    adds_up(&record, folder.path());
}

#[test]
fn what_the_coins_do_not_reach_waits_and_the_others_are_tried() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let (ann, ben, cat) = (address(1), address(2), address(3));
    owed_from(&record, 7, &[(ann.clone(), 5 * CVN)], 0);
    owed_from(&record, 8, &[(ben.clone(), 2 * CVN), (cat.clone(), CVN)], 0);
    // The coin of block 8 is not there to be spent.
    let not_block_8 = |coin: &Coin| coin.txid != "reward-of-8";
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &not_block_8))
        .expect("a run");
    // All three together do not fit the coin, nor ANN with BEN; ANN alone
    // does.
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].lines[0].address, ann);
    assert_eq!(prepared[0].change_units, 0);
    assert_eq!(prepared[0].outputs.len(), 1);
    assert_eq!(
        reason,
        "the pool's address does not hold enough settled coins for everything that is owed; the rest is paid on a later run"
    );
    assert_eq!(account(&record, &ben).owed, 2 * CVN);

    // The address owed most cannot be paid from the coins there are: it
    // waits, and the others are tried.
    let folder = self::folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    owed_from(&record, 7, &[(ann.clone(), 5 * CVN)], 0);
    owed_from(&record, 8, &[(ben.clone(), 2 * CVN)], 0);
    let only_block_8 = |coin: &Coin| coin.txid == "reward-of-8";
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &only_block_8))
        .expect("a run");
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].lines[0].address, ben);
    assert!(reason.starts_with("the pool's address does not hold enough settled coins"));
}

#[test]
fn a_small_amount_is_paid_when_its_address_has_gone_half_a_day_without() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let (ann, ben) = (address(1), address(2));
    let day = 86_400;
    owed_from(
        &record,
        7,
        &[(ann.clone(), CVN / 2), (ben.clone(), 150_000)],
        0,
    );
    let (prepared, _) = record
        .prepare_payments(&plan(&pool, day, &any))
        .expect("a run");
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].lines.len(), 1);
    assert_eq!(prepared[0].lines[0].address, ann);
    assert_eq!(prepared[0].lines[0].receives, CVN / 2 - FEE);

    // Owed a little more an hour later, it waits: it was paid too lately.
    owed_from(&record, 8, &[(ann.clone(), CVN / 4)], 0);
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, day + 3_600, &any))
        .expect("a run");
    assert!(prepared.is_empty());
    assert_eq!(
        reason,
        "nobody is owed 1 CVN or more; 1 address(es) owed less were paid too lately to be paid again yet, and are paid on a later run"
    );
    // Thirteen hours on it is paid again.
    let (prepared, _) = record
        .prepare_payments(&plan(&pool, day + 13 * 3_600, &any))
        .expect("a run");
    assert_eq!(prepared[0].lines[0].debit, CVN / 4);
    // BEN is owed less than the least the pool pays, and nothing else is
    // owed now.
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 3 * day, &any))
        .expect("a run");
    assert!(prepared.is_empty());
    assert_eq!(
        reason,
        "nobody is owed 0.002 CVN or more, the least the pool pays"
    );

    // The figures of a run must hang together.
    let mut wrong = plan(&pool, day, &any);
    wrong.minimum_units = FEE + SMALLEST_COIN;
    assert!(record.prepare_payments(&wrong).is_err());
    let mut wrong = plan(&pool, day, &any);
    wrong.smallest_units = CVN + 1;
    assert!(record.prepare_payments(&wrong).is_err());
}

#[test]
fn coins_too_many_and_too_small_are_combined_first() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let ann = address(1);
    for height in 1..=201 {
        owed_from(&record, height, &[(ann.clone(), CVN)], 0);
    }
    // 201 CVN is owed in 201 coins, and a transfer may spend 200.
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &any))
        .expect("a run");
    assert_eq!(
        reason,
        "the pool's coins are too small to pay with; this run combines them, and the payments follow on a later run"
    );
    assert_eq!(prepared.len(), 1);
    let combine = &prepared[0];
    assert!(combine.lines.is_empty());
    assert_eq!(
        (
            combine.inputs.len(),
            combine.fee_units,
            combine.change_units
        ),
        (200, 0, 200 * CVN)
    );
    assert_eq!(
        combine.outputs,
        vec![Pays {
            recipient: pool.clone(),
            units: 200 * CVN
        }]
    );
    assert_eq!(account(&record, &ann).owed, 201 * CVN);
    payment_looks_right(combine, &pool, FEE, FEE, SMALLEST_COIN).expect("it hangs together");
    adds_up(&record, folder.path());

    // Settled, its one output is a coin, and the payment follows.
    record
        .mark_sent(1, "combined", "{}".to_string(), 1_010, 300)
        .expect("written")
        .expect("sent");
    record.note_mined(1, 301, "h301").expect("written");
    record
        .settle_payment(1, 304)
        .expect("written")
        .expect("settled");
    let (prepared, _) = record
        .prepare_payments(&plan(&pool, 2_000, &any))
        .expect("a run");
    assert_eq!(prepared[0].lines[0].debit, 201 * CVN);
    assert_eq!(prepared[0].inputs.len(), 2);
}

#[test]
fn coins_are_not_combined_when_combining_them_would_not_help() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let ann = address(1);
    // 1 CVN owed, and two coins that together hold 5,000 units more: too
    // little to come back as a coin, and not nothing.
    owed_from(&record, 7, &[(ann.clone(), 60_000_000)], 3_000);
    owed_from(&record, 8, &[(ann.clone(), 40_000_000)], 2_000);
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &any))
        .expect("a run");
    assert!(prepared.is_empty(), "{prepared:?}");
    assert!(reason.starts_with("the pool's address does not hold enough settled coins"));
    assert_eq!(record.coins_held(), (2, 0, CVN + 5_000, 0));
}

#[test]
fn an_address_that_cannot_be_paid_does_not_hold_up_the_others() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let ann = address(1);
    owed_from(
        &record,
        7,
        &[
            ("no address at all".to_string(), 5 * CVN),
            (pool.clone(), 3 * CVN),
            (ann.clone(), 2 * CVN),
        ],
        0,
    );
    let (prepared, reason) = record
        .prepare_payments(&plan(&pool, 1_000, &any))
        .expect("a run");
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].lines.len(), 1);
    assert_eq!(prepared[0].lines[0].address, ann);
    assert_eq!(
        reason,
        "2 address(es) in the pool's record are owed and are not paid: one that is no address of this network, or the pool's own"
    );
    payment_looks_right(&prepared[0], &pool, FEE, FEE, SMALLEST_COIN).expect("it hangs together");
    assert_eq!(account(&record, "no address at all").owed, 5 * CVN);
    assert_eq!(account(&record, &pool).owed, 3 * CVN);
}

// ---------------------------------------------------------------------------
// The signed transfer, and the paying command's own look at a payment
// ---------------------------------------------------------------------------

/// The transfer a payment prepares, as the paying command signs it.
fn signed_for(payment: &Payment, pool: &str, id: &str) -> Transaction {
    Transaction {
        version: 1,
        id: id.to_string(),
        inputs: GoList::from(
            payment
                .inputs
                .iter()
                .map(|input| Input {
                    source_tx_id: input.txid.clone(),
                    index: input.index,
                    signature: String::new(),
                    amount_units: input.units,
                })
                .collect::<Vec<_>>(),
        ),
        outputs: GoList::from(
            payment
                .outputs
                .iter()
                .map(|output| Output {
                    recipient: output.recipient.clone(),
                    amount: Amount::from_units(output.units),
                })
                .collect::<Vec<_>>(),
        ),
        fee: Amount::from_units(payment.fee_units),
        witness: pool.to_string(),
        ..Transaction::default()
    }
}

/// The same under the identifier its contents give it on the development
/// network, as a transfer that was really signed bears. `timestamp` tells
/// two transfers of one payment apart.
fn really_signed_for(payment: &Payment, pool: &str, timestamp: i64) -> Transaction {
    let mut signed = signed_for(payment, pool, "");
    signed.timestamp = timestamp;
    signed.id = transaction_id(&Network::devnet(), &signed);
    signed
}

fn one_payment(record: &PoolRecord, pool: &str) -> Payment {
    owed_from(
        record,
        7,
        &[(address(1), 3 * CVN), (address(2), CVN)],
        50_000,
    );
    record
        .prepare_payments(&plan(pool, 1_000, &any))
        .expect("a run")
        .0
        .remove(0)
}

#[test]
fn a_signed_transfer_must_be_exactly_the_payment_that_was_prepared() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let payment = one_payment(&record, &pool);
    let good = signed_for(&payment, &pool, "t1");
    payment_matches(&payment, &good, &pool).expect("it is the payment");

    let refused = |change: &dyn Fn(&mut Transaction)| {
        let mut other = good.clone();
        change(&mut other);
        payment_matches(&payment, &other, &pool).expect_err("it is not the payment")
    };
    assert_eq!(
        refused(&|other| other.witness = address(1)),
        "the transfer is not from the pool's address"
    );
    assert_eq!(
        refused(&|other| other.fee = Amount::from_units(FEE + 1)),
        "the transfer's fee is 0.00100001 CVN; the payment was prepared with 0.001"
    );
    assert_eq!(
        refused(&|other| other.extra = GoList::from(vec![1u8])),
        "the transfer carries something the payment did not"
    );
    assert_eq!(
        refused(&|other| {
            let mut outputs = other.outputs.to_vec();
            outputs.pop();
            other.outputs = GoList::from(outputs);
        }),
        "the transfer spends 1 coins into 2 outputs; the payment was prepared with 1 and 3"
    );
    assert_eq!(
        refused(&|other| {
            let mut inputs = other.inputs.to_vec();
            inputs[0].amount_units += 1;
            other.inputs = GoList::from(inputs);
        }),
        "coin 1 of the transfer is not the coin the payment was prepared with"
    );
    assert_eq!(
        refused(&|other| {
            let mut outputs = other.outputs.to_vec();
            outputs[1].recipient = address(9);
            other.outputs = GoList::from(outputs);
        }),
        "output 2 of the transfer is not what the payment was prepared with"
    );
}

#[test]
fn the_paying_command_refuses_a_payment_that_does_not_hang_together() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let payment = one_payment(&record, &pool);
    let looks = |payment: &Payment| payment_looks_right(payment, &pool, FEE, FEE, SMALLEST_COIN);
    looks(&payment).expect("it hangs together");

    let mut other = payment.clone();
    other.fee_units = 2 * FEE;
    assert_eq!(looks(&other).unwrap_err(), "its fee is 0.002 CVN");
    // The fee is the one the command knows, whatever the node says.
    assert!(payment_looks_right(&payment, &pool, 2 * FEE, FEE, SMALLEST_COIN).is_err());
    let mut other = payment.clone();
    other.lines[1].address = other.lines[0].address.clone();
    assert_eq!(looks(&other).unwrap_err(), "it pays one address twice");
    let mut other = payment.clone();
    other.outputs[0].units += 1;
    assert_eq!(
        looks(&other).unwrap_err(),
        "its output 1 does not match the address it is for"
    );
    let mut other = payment.clone();
    other.outputs[2].recipient = address(9);
    assert_eq!(
        looks(&other).unwrap_err(),
        "its change does not come back to the pool's address"
    );
    let mut other = payment.clone();
    other.inputs[0].units += 5;
    assert!(
        looks(&other)
            .unwrap_err()
            .starts_with("its figures do not add up: ")
    );
    let mut other = payment.clone();
    other.inputs.push(other.inputs[0].clone());
    assert_eq!(looks(&other).unwrap_err(), "it spends one coin twice");

    // A combining of the pool's own coins pays nobody and carries no fee.
    let coin = |txid: &str, units: i64| Spent {
        txid: txid.to_string(),
        index: 0,
        units,
    };
    let combine = Payment {
        lines: Vec::new(),
        fee_units: 0,
        change_units: 3 * SMALLEST_COIN,
        inputs: vec![coin("a", SMALLEST_COIN), coin("b", 2 * SMALLEST_COIN)],
        outputs: vec![Pays {
            recipient: pool.clone(),
            units: 3 * SMALLEST_COIN,
        }],
        ..payment.clone()
    };
    looks(&combine).expect("a combining");
    let mut other = combine.clone();
    other.outputs[0].recipient = address(9);
    assert_eq!(
        looks(&other).unwrap_err(),
        "it pays nobody and is not a combining of the pool's own coins"
    );
    // One coin named twice is one coin, and the transfer would hold half
    // of what it says.
    let mut other = combine.clone();
    other.inputs = vec![
        coin("a", 3 * SMALLEST_COIN / 2),
        coin("a", 3 * SMALLEST_COIN / 2),
    ];
    assert_eq!(looks(&other).unwrap_err(), "it spends one coin twice");
    // Two coins whose sum no number holds.
    let mut other = combine.clone();
    other.inputs = vec![coin("a", i64::MAX), coin("b", i64::MAX)];
    other.change_units = -2;
    other.outputs[0].units = -2;
    assert!(looks(&other).is_err());
}

// The third round of outside review, part R11, P-06 (the Go program has
// it too): change below nought was taken away from what a transfer spends,
// so a payment that paid out more than its coins hold hung together; so
// did change too small to be a coin, which no node takes, and a coin
// spent in two payments of the same run.
#[test]
fn the_paying_command_refuses_change_below_nought_or_too_small_to_be_a_coin() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let payment = one_payment(&record, &pool);
    let looks = |payment: &Payment| payment_looks_right(payment, &pool, FEE, FEE, SMALLEST_COIN);
    looks(&payment).expect("it hangs together");
    assert!(payment.change_units > 0, "{payment:?}");

    // The reviewer's figures: one coin of 5,000,000 units pays 9,900,000,
    // with a fee of 100,000 and change of -5,000,000 that is no output.
    let mut more_than_spent = payment.clone();
    more_than_spent.inputs.truncate(1);
    more_than_spent.inputs[0].units = 5_000_000;
    more_than_spent.lines.truncate(1);
    more_than_spent.lines[0].receives = 9_900_000;
    more_than_spent.lines[0].debit = 10_000_000;
    more_than_spent.outputs = vec![Pays {
        recipient: more_than_spent.lines[0].address.clone(),
        units: 9_900_000,
    }];
    more_than_spent.change_units = -5_000_000;
    assert_eq!(
        looks(&more_than_spent).unwrap_err(),
        "its change is -0.05 CVN"
    );

    // Change of one unit less than the smallest coin, and the coins less
    // by as much: it adds up, and no node would take it.
    let mut dust = payment.clone();
    let less = dust.change_units - (SMALLEST_COIN - 1);
    dust.inputs[0].units -= less;
    dust.change_units -= less;
    let last = dust.outputs.len() - 1;
    dust.outputs[last].units = dust.change_units;
    assert_eq!(looks(&dust).unwrap_err(), "its change is 0.00009999 CVN");
    // At the smallest coin it is a coin.
    dust.inputs[0].units += 1;
    dust.change_units += 1;
    dust.outputs[last].units += 1;
    looks(&dust).expect("change of the smallest coin");

    // A combining that makes a coin too small to be one.
    let coin = |txid: &str, units: i64| Spent {
        txid: txid.to_string(),
        index: 0,
        units,
    };
    let combine = Payment {
        lines: Vec::new(),
        fee_units: 0,
        change_units: SMALLEST_COIN - 1,
        inputs: vec![coin("a", 1), coin("b", SMALLEST_COIN - 2)],
        outputs: vec![Pays {
            recipient: pool.clone(),
            units: SMALLEST_COIN - 1,
        }],
        ..payment.clone()
    };
    assert_eq!(
        looks(&combine).unwrap_err(),
        "it makes one coin of 0.00009999 CVN, which is too small to be one"
    );
}

#[test]
fn the_paying_command_refuses_a_run_that_spends_a_coin_in_two_payments() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    let pool = pool();
    let payment = one_payment(&record, &pool);
    let mut another = payment.clone();
    another.serial += 1;
    no_coin_in_two_payments(std::slice::from_ref(&payment)).expect("one payment");
    another.inputs[0].txid = "another coin".to_string();
    no_coin_in_two_payments(&[payment.clone(), another.clone()]).expect("other coins");
    another.inputs.push(payment.inputs[0].clone());
    assert_eq!(
        no_coin_in_two_payments(&[payment.clone(), another]).unwrap_err(),
        format!(
            "payments {} and {} spend the same coin",
            payment.serial,
            payment.serial + 1
        )
    );
}

// The third round of outside review, part R11, R-01: the check of a record
// reads the transfer a sent payment holds, as the Go program's does
// (`checkPoolRecordFile`). A record whose transfer is damaged would warn
// every five minutes and never send it again, with its coins set aside; no
// copy of such a record is kept, and none is put back.
#[test]
fn a_record_whose_sent_transfer_is_damaged_or_not_the_payments_fails_its_check() {
    let pool = pool();
    let checked_with = |transfer: &dyn Fn(&Payment) -> (String, String)| {
        let folder = folder();
        let path = record_in(folder.path());
        let record = PoolRecord::open(&path, 100).expect("a new record");
        let payment = one_payment(&record, &pool);
        let (id, text) = transfer(&payment);
        record
            .mark_sent(1, &id, text, 1_010, 12)
            .expect("written")
            .expect("it was prepared");
        drop(record);
        cvn_pool::check::check_record_file(&path)
            .map(|_| ())
            .map_err(|problem| {
                problem
                    .split_once(": ")
                    .map(|(_, what)| what.to_string())
                    .unwrap_or(problem)
            })
    };
    let good = |payment: &Payment| really_signed_for(payment, &pool, 1);
    assert_eq!(
        checked_with(&|payment| {
            let signed = good(payment);
            (signed.id.clone(), signed.to_json())
        }),
        Ok(())
    );
    assert_eq!(
        checked_with(&|payment| (good(payment).id, "{CORRUPTED_NOT_A_TRANSFER".to_string())),
        Err("payment 1 holds a transfer that cannot be read".to_string())
    );
    // Another transfer than the one the payment names.
    assert_eq!(
        checked_with(&|payment| (
            good(payment).id,
            really_signed_for(payment, &pool, 2).to_json()
        )),
        Err("payment 1 was sent, and the record no longer holds its transfer".to_string())
    );
    // One whose contents were changed under its identifier.
    assert_eq!(
        checked_with(&|payment| {
            let mut signed = good(payment);
            signed.fee = Amount::from_units(FEE + 1);
            (signed.id.clone(), signed.to_json())
        }),
        Err("payment 1 holds a transfer that has been altered".to_string())
    );
    // And one that is whole, and pays somebody else.
    assert_eq!(
        checked_with(&|payment| {
            let mut other = payment.clone();
            other.outputs[0].recipient = address(9);
            let signed = really_signed_for(&other, &pool, 1);
            (signed.id.clone(), signed.to_json())
        }),
        Err("payment 1 holds a transfer that pays something else".to_string())
    );
    assert_eq!(
        checked_with(&|payment| {
            let mut other = payment.clone();
            other.inputs[0].txid = "another-coin".to_string();
            let signed = really_signed_for(&other, &pool, 1);
            (signed.id.clone(), signed.to_json())
        }),
        Err("payment 1 holds a transfer that spends other coins".to_string())
    );
}

// ---------------------------------------------------------------------------
// The node's side
// ---------------------------------------------------------------------------

/// A node a test builds by hand: a chain, and what the node says of a
/// transfer.
#[derive(Default)]
struct Built {
    blocks: Mutex<Vec<SeenBlock>>,
    catching_up: Mutex<bool>,
    /// The address every transfer is taken to be signed by.
    signer: Mutex<String>,
    /// Why the node would not take a transfer, if it would not.
    would_not_take: Mutex<Option<String>>,
    /// The transfers handed to the network, by their identifiers.
    handed: Mutex<Vec<String>>,
}

impl Built {
    fn to(tip: i64, signer: &str) -> Self {
        let node = Built::default();
        *node.signer.lock().unwrap() = signer.to_string();
        node.grow_to(tip);
        node
    }

    fn grow_to(&self, tip: i64) {
        let mut blocks = self.blocks.lock().unwrap();
        while (blocks.len() as i64) < tip {
            let height = blocks.len() as i64 + 1;
            let prev_hash = blocks
                .last()
                .map(|block| block.hash.clone())
                .unwrap_or_else(|| "h0".to_string());
            blocks.push(SeenBlock {
                height,
                hash: format!("h{height}"),
                prev_hash,
                reward_tx: format!("reward-of-{height}"),
                transfers: Vec::new(),
            });
        }
    }

    /// Adds a block that carries a transfer.
    fn grow_with(&self, transfer: SeenTransfer) -> i64 {
        let tip = self.blocks.lock().unwrap().len() as i64 + 1;
        self.grow_to(tip);
        self.blocks.lock().unwrap()[tip as usize - 1]
            .transfers
            .push(transfer);
        tip
    }

    /// Takes off every block from `height` up and puts others in their
    /// place, up to `tip`.
    fn replace_from(&self, height: i64, tip: i64) {
        let mut blocks = self.blocks.lock().unwrap();
        blocks.truncate(height as usize - 1);
        while (blocks.len() as i64) < tip {
            let height = blocks.len() as i64 + 1;
            let prev_hash = blocks.last().unwrap().hash.clone();
            blocks.push(SeenBlock {
                height,
                hash: format!("other{height}"),
                prev_hash,
                reward_tx: format!("other-reward-of-{height}"),
                transfers: Vec::new(),
            });
        }
    }

    fn handed(&self) -> Vec<String> {
        self.handed.lock().unwrap().clone()
    }
}

impl Chain for Built {
    fn tip_height(&self) -> i64 {
        self.blocks.lock().unwrap().len() as i64
    }

    fn block_at(&self, height: i64) -> Option<SeenBlock> {
        let blocks = self.blocks.lock().unwrap();
        usize::try_from(height - 1)
            .ok()
            .and_then(|place| blocks.get(place).cloned())
    }

    fn changing(&self) -> bool {
        *self.catching_up.lock().unwrap()
    }
}

impl Node for Built {
    fn catching_up(&self) -> bool {
        *self.catching_up.lock().unwrap()
    }

    fn min_output_units(&self) -> i64 {
        SMALLEST_COIN
    }

    fn coin_usable(&self, _: &Coin) -> bool {
        true
    }

    fn signer_of(&self, _: &Transaction) -> Result<String, String> {
        Ok(self.signer.lock().unwrap().clone())
    }

    fn would_take(&self, _: &Transaction) -> Result<(), String> {
        match self.would_not_take.lock().unwrap().clone() {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    fn hand_to_network(&self, signed: &Transaction) -> Result<(), String> {
        self.handed.lock().unwrap().push(signed.id.clone());
        Ok(())
    }
}

fn seen(signed: &Transaction) -> SeenTransfer {
    SeenTransfer {
        id: signed.id.clone(),
        sender: signed.witness.clone(),
        fee_units: signed.fee.units(),
        inputs: signed
            .inputs
            .iter()
            .map(|input| Spent {
                txid: input.source_tx_id.clone(),
                index: input.index,
                units: input.amount_units,
            })
            .collect(),
        outputs: signed
            .outputs
            .iter()
            .map(|output| Pays {
                recipient: output.recipient.clone(),
                units: output.amount.units(),
            })
            .collect(),
    }
}

/// A pool that owes ANN 3 CVN and BEN 1, from block 7, on a chain of ten
/// blocks.
fn paying_pool(folder: &Path) -> (PoolRecord, Built, Paying) {
    let record = PoolRecord::open(record_in(folder), 100).expect("a new record");
    let pool = pool();
    owed_from(
        &record,
        7,
        &[(address(1), 3 * CVN), (address(2), CVN)],
        50_000,
    );
    let node = Built::to(10, &pool);
    let paying = Paying::new(Settings::default(), &pool, DEPTH);
    (record, node, paying)
}

#[test]
fn a_run_is_prepared_signed_sent_and_settled() {
    let folder = folder();
    let (record, node, paying) = paying_pool(folder.path());
    let pool = pool();
    let mut told = Told::default();
    let run = paying
        .prepare(&record, &node, 1_000, &mut told)
        .expect("a run");
    assert_eq!(run.payments.len(), 1);
    let payment = &run.payments[0];
    let signed = signed_for(payment, &pool, "t1");
    let id = paying
        .accept_signed(&record, &node, 1, &signed, 1_010, &mut told)
        .expect("taken");
    assert_eq!(id, "t1");
    assert_eq!(node.handed(), vec!["t1"]);
    assert!(told.backup_soon);
    assert_eq!(
        told.said.last().unwrap(),
        "💸 [POOL] Payment 1 sent: 4 CVN to 2 address(es). Transfer t1"
    );
    let sent = record.payment(1).expect("kept");
    assert_eq!((sent.state, sent.sent_at_height), (PaymentState::Sent, 10));
    // Handed in twice: once is enough.
    assert_eq!(
        paying
            .accept_signed(&record, &node, 1, &signed, 1_011, &mut told)
            .expect("known"),
        "t1"
    );
    assert_eq!(node.handed().len(), 1);
    let other = signed_for(payment, &pool, "t2");
    assert_eq!(
        paying
            .accept_signed(&record, &node, 1, &other, 1_012, &mut told)
            .unwrap_err(),
        "payment number 1 is not waiting to be signed: it is sent"
    );
    assert_eq!(
        paying
            .accept_signed(&record, &node, 5, &other, 1_012, &mut told)
            .unwrap_err(),
        "the pool has no payment number 5"
    );

    // Not mined yet: it is handed over again, every five minutes and no
    // oftener.
    assert_eq!(paying.settle_payments(&record, &node, 1_100, &mut told), 0);
    assert_eq!(node.handed().len(), 1);
    assert_eq!(paying.settle_payments(&record, &node, 1_310, &mut told), 0);
    assert_eq!(node.handed().len(), 2);

    // Mined in block 11, and three blocks must stand on it.
    assert_eq!(node.grow_with(seen(&signed)), 11);
    node.grow_to(13);
    assert_eq!(paying.settle_payments(&record, &node, 1_320, &mut told), 0);
    let mined = record.payment(1).expect("kept");
    assert_eq!(
        (mined.mined_at_height, mined.mined_in_block.as_str()),
        (11, "h11")
    );
    node.grow_to(14);
    assert_eq!(paying.settle_payments(&record, &node, 1_330, &mut told), 1);
    assert_eq!(
        told.said.last().unwrap(),
        "✅ [POOL] Payment 1 is settled: 4 CVN paid to 2 address(es), in block #11."
    );
    assert_eq!(account(&record, &address(1)).paid, 3 * CVN);
    assert_eq!(record.coins()[0].txid, "t1");
    // The reading of the chain knows the transfer for the pool's own.
    let reading = read_chain(&record, &node, &pool, DEPTH, 1_340);
    assert_eq!(reading.taken_in, 0);
    assert!(record.unknown_transfers().is_empty());
    adds_up(&record, folder.path());
}

#[test]
fn a_transfer_whose_block_was_replaced_is_looked_for_again() {
    let folder = folder();
    let (record, node, paying) = paying_pool(folder.path());
    let pool = pool();
    let mut told = Told::default();
    let run = paying
        .prepare(&record, &node, 1_000, &mut told)
        .expect("a run");
    let signed = signed_for(&run.payments[0], &pool, "t1");
    paying
        .accept_signed(&record, &node, 1, &signed, 1_010, &mut told)
        .expect("taken");
    node.grow_with(seen(&signed));
    node.grow_to(13);
    paying.settle_payments(&record, &node, 1_020, &mut told);
    assert_eq!(record.payment(1).unwrap().mined_at_height, 11);

    // Other blocks take the place of 11 and up, without the transfer.
    node.replace_from(11, 14);
    assert_eq!(paying.settle_payments(&record, &node, 1_030, &mut told), 0);
    assert_eq!(record.payment(1).unwrap().mined_at_height, 0);
    assert_eq!(record.payment(1).unwrap().state, PaymentState::Sent);
    // Then one that carries it, in a block that replaces one already
    // looked at.
    node.replace_from(13, 12);
    assert_eq!(node.grow_with(seen(&signed)), 13);
    node.grow_to(16);
    assert_eq!(paying.settle_payments(&record, &node, 1_040, &mut told), 1);
    assert_eq!(record.payment(1).unwrap().mined_at_height, 13);
}

#[test]
fn a_transfer_the_node_would_not_take_is_never_recorded_as_sent() {
    let folder = folder();
    let (record, node, paying) = paying_pool(folder.path());
    let pool = pool();
    let mut told = Told::default();
    let run = paying
        .prepare(&record, &node, 1_000, &mut told)
        .expect("a run");
    let signed = signed_for(&run.payments[0], &pool, "t1");

    // Signed by another key.
    *node.signer.lock().unwrap() = address(1);
    assert_eq!(
        paying
            .accept_signed(&record, &node, 1, &signed, 1_010, &mut told)
            .unwrap_err(),
        format!(
            "the transfer is signed by {}; the pool pays from {pool}",
            address(1)
        )
    );
    *node.signer.lock().unwrap() = pool.clone();
    // Not the payment.
    let mut other = signed.clone();
    other.fee = Amount::from_units(0);
    assert!(
        paying
            .accept_signed(&record, &node, 1, &other, 1_010, &mut told)
            .is_err()
    );
    assert_eq!(record.payment(1).unwrap().state, PaymentState::Prepared);

    *node.would_not_take.lock().unwrap() = Some("a coin is spent".to_string());
    assert_eq!(
        paying
            .accept_signed(&record, &node, 1, &signed, 1_010, &mut told)
            .unwrap_err(),
        "this node would not take the transfer (a coin is spent). Nothing was sent, and the amounts are owed again"
    );
    assert_eq!(record.payment(1).unwrap().state, PaymentState::Returned);
    assert_eq!(account(&record, &address(1)).owed, 3 * CVN);
    assert!(node.handed().is_empty());
    assert!(!record.knows_transfer("t1"));
}

#[test]
fn nothing_is_prepared_while_the_record_does_not_know_what_the_pool_has_sent() {
    let folder = folder();
    let (record, node, paying) = paying_pool(folder.path());
    let pool = pool();
    let mut told = Told::default();

    *node.catching_up.lock().unwrap() = true;
    assert_eq!(
        paying
            .prepare(&record, &node, 1_000, &mut told)
            .unwrap_err(),
        "the pool is catching up with the network; try again when it has"
    );
    *node.catching_up.lock().unwrap() = false;

    // A run is prepared, and then a transfer by hand spends its coin.
    let run = paying
        .prepare(&record, &node, 1_000, &mut told)
        .expect("a run");
    let by_hand = SeenTransfer {
        id: "by-hand".to_string(),
        sender: pool.clone(),
        fee_units: FEE,
        inputs: run.payments[0].inputs.clone(),
        outputs: vec![Pays {
            recipient: address(1),
            units: 4 * CVN + 50_000 - FEE,
        }],
    };
    assert_eq!(node.grow_with(by_hand), 11);
    let refusal = paying
        .prepare(&record, &node, 1_100, &mut told)
        .unwrap_err();
    assert!(
        refusal.starts_with(
            "the pool's address has sent 1 transfer(s) that the pool's record does not know of (the first is by-hand, in block #11)."
        ),
        "{refusal}"
    );
    assert!(refusal.ends_with(
        "Nothing is paid until each is 3 blocks deep and the pool has taken it into its record, so that nobody is paid twice"
    ));

    // Deep enough, it is taken in: the payment that was prepared gives its
    // amounts and its coin back, and the transfer's own amounts come off.
    node.grow_to(14);
    let run = paying
        .prepare(&record, &node, 1_200, &mut told)
        .expect("a run");
    assert!(told.backup_soon);
    assert_eq!(record.payment(1).unwrap().state, PaymentState::Returned);
    let taken = record.payment(2).unwrap();
    assert!(taken.from_chain);
    let ann = account(&record, &address(1));
    // ANN was owed 3 and was sent 4.0005 with the fee: the rest is beyond.
    assert_eq!((ann.owed, ann.pending, ann.paid), (0, 0, 4 * CVN + 50_000));
    assert_eq!(taken.lines[0].beyond, CVN + 50_000);
    // BEN is still owed, and no coin is left to pay with.
    assert!(run.payments.is_empty());
    assert_eq!(account(&record, &address(2)).owed, CVN);
    assert!(record.coins().is_empty());
}

#[test]
fn a_payment_that_was_sent_gives_back_only_when_its_coin_was_spent_by_hand() {
    let folder = folder();
    let (record, node, paying) = paying_pool(folder.path());
    let pool = pool();
    let mut told = Told::default();
    let run = paying
        .prepare(&record, &node, 1_000, &mut told)
        .expect("a run");
    let signed = signed_for(&run.payments[0], &pool, "t1");
    paying
        .accept_signed(&record, &node, 1, &signed, 1_010, &mut told)
        .expect("taken");
    // A transfer by hand that spends another coin leaves the payment be.
    let elsewhere = SeenTransfer {
        id: "elsewhere".to_string(),
        sender: pool.clone(),
        fee_units: 0,
        inputs: vec![Spent {
            txid: "not-the-records".to_string(),
            index: 0,
            units: 500,
        }],
        outputs: vec![Pays {
            recipient: address(8),
            units: 500,
        }],
    };
    node.grow_with(elsewhere);
    node.grow_to(14);
    assert_eq!(read_chain(&record, &node, &pool, DEPTH, 1_100).taken_in, 1);
    assert_eq!(record.payment(1).unwrap().state, PaymentState::Sent);
    // One that spends the payment's coin means the payment can never be
    // mined.
    let same_coin = SeenTransfer {
        id: "same-coin".to_string(),
        sender: pool.clone(),
        fee_units: 0,
        inputs: run.payments[0].inputs.clone(),
        outputs: vec![Pays {
            recipient: pool.clone(),
            units: 4 * CVN + 50_000,
        }],
    };
    node.grow_with(same_coin);
    node.grow_to(18);
    assert_eq!(read_chain(&record, &node, &pool, DEPTH, 1_200).taken_in, 1);
    let undone = record.payment(1).unwrap();
    assert_eq!(
        (undone.state, undone.transfer),
        (PaymentState::Returned, None)
    );
    let ann = account(&record, &address(1));
    assert_eq!((ann.owed, ann.pending), (3 * CVN, 0));
    // What the transfer sent back to the pool is the pool's coin now.
    assert_eq!(
        record.coins(),
        vec![Coin {
            txid: "same-coin".to_string(),
            index: 0,
            units: 4 * CVN + 50_000,
            held_by: 0
        }]
    );
    adds_up(&record, folder.path());
}

#[test]
fn the_command_gives_back_what_it_will_not_sign() {
    let folder = folder();
    let (record, node, paying) = paying_pool(folder.path());
    let mut told = Told::default();
    paying
        .prepare(&record, &node, 1_000, &mut told)
        .expect("a run");
    assert_eq!(paying.release(&record, &node, &[1, 2, 1]), 1);
    assert_eq!(account(&record, &address(1)).owed, 3 * CVN);
}
