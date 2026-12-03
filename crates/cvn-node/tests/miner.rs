//! What a miner decides before it tries a nonce, held to the Go program's
//! answers.
//!
//! `vectors/miner.json` is what the Go program's miner decided: the moment a
//! halving for a late block begins, whether it must wait for its clock,
//! whether it holds back, what it shows of itself, what the owner is told
//! when a hold is set and lifted, and, on four small chains, the blocks it
//! built and the dates it gave them. The Rust code is asked the same and
//! must decide the same.
//!
//! A block the Go miner built is compared as the text the Go program writes
//! for it, character for character.

use std::path::PathBuf;

use cvn_core::economics::TX_MAX_PER_BLOCK;
use cvn_core::json::GoList;
use cvn_core::wire::{
    Output, decode_stored_block, decode_transfer_from_peer, transactions_to_json,
};
use cvn_node::miner::{
    MiningHold, average_of_last, build_block_contents, date_claiming_relief, decide_mining_hold,
    miner_block_date, must_wait_for_clock,
};
use serde_json::Value;

mod support;

use support::{start_node, test_network};

/// A well-formed address for a made-up owner, the same one every time for
/// the same name (Go: `testAddress`).
fn test_address(name: &str) -> String {
    cvn_core::address::address_with_body(&cvn_core::hash::hex_lower(
        &cvn_core::hash::sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/miner.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn number(value: &Value, name: &str) -> i64 {
    value
        .get(name)
        .and_then(Value::as_i64)
        .unwrap_or_else(|| panic!("no number {name} in {value}"))
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

#[test]
fn a_block_is_dated_as_the_go_miner_dates_it() {
    let answers = answers();
    let reliefs = list(&answers, "reliefs");
    assert_eq!(reliefs.len(), 117);
    let mut moved = 0;
    for case in reliefs {
        let (parent, plain, latest) = (
            number(case, "parent"),
            number(case, "plain"),
            number(case, "latest"),
        );
        let date = date_claiming_relief(parent, plain, latest);
        assert_eq!(
            date,
            number(case, "date"),
            "parent {parent}, plain {plain}, latest {latest}"
        );
        moved += usize::from(date != plain);
    }
    assert_eq!(moved, 52);
    let waits = list(&answers, "waits");
    assert_eq!(waits.len(), 11);
    for case in waits {
        assert_eq!(
            must_wait_for_clock(number(case, "date"), number(case, "now")),
            flag(case, "wait"),
            "{case}"
        );
    }
}

#[test]
fn a_miner_holds_back_when_the_go_miner_does() {
    let answers = answers();
    let holds = list(&answers, "holds");
    assert_eq!(holds.len(), 1800);
    let (mut held, mut resyncs) = (0, 0);
    for case in holds {
        let decision = decide_mining_hold(
            number(case, "tip_height"),
            number(case, "tip_age"),
            number(case, "best"),
            flag(case, "answered"),
            number(case, "held"),
        );
        assert_eq!(decision.hold, flag(case, "hold"), "{case}");
        assert_eq!(decision.resync, flag(case, "resync"), "{case}");
        assert_eq!(decision.reason, text(case, "reason"), "{case}");
        held += usize::from(decision.hold);
        resyncs += usize::from(decision.resync);
    }
    assert_eq!((held, resyncs), (189, 180));
}

#[test]
fn a_miner_shows_of_itself_what_the_go_miner_shows() {
    let answers = answers();
    let statuses = list(&answers, "statuses");
    assert_eq!(statuses.len(), 576);
    for case in statuses {
        // The Go program keeps these in four variables. Here a hold is set
        // or lifted, which is the only way the Rust code comes to them.
        let mut hold = MiningHold::default();
        if flag(case, "held") {
            hold.set(true, text(case, "reason"));
        } else {
            // A reason left over from a hold that has ended.
            hold.set(true, text(case, "reason"));
            hold.set(false, "");
        }
        hold.set_network_height_heard(number(case, "heard"));
        let (catching_up, local) = (flag(case, "catching_up"), number(case, "local"));
        let (said, working) = hold.status(catching_up, local);
        assert_eq!(said, text(case, "text"), "{case}");
        assert_eq!(working, flag(case, "working"), "{case}");
        assert_eq!(
            hold.status_short(catching_up, local),
            text(case, "short"),
            "{case}"
        );
    }
    let averages = list(&answers, "averages");
    assert_eq!(averages.len(), 8);
    for case in averages {
        let readings: Vec<f64> = list(case, "readings")
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        let average = average_of_last(&readings, number(case, "count") as usize);
        let wanted = case["average"].as_f64().expect("an average");
        assert_eq!(average.to_bits(), wanted.to_bits(), "{case}");
    }
}

#[test]
fn the_owner_is_told_of_a_hold_as_the_go_program_tells_it() {
    let answers = answers();
    let steps = list(&answers, "hold_steps");
    assert_eq!(steps.len(), 13);
    let mut hold = MiningHold::default();
    let mut told = 0;
    for (place, step) in steps.iter().enumerate() {
        let said: Vec<String> = hold
            .set(flag(step, "hold"), text(step, "reason"))
            .into_iter()
            .collect();
        let wanted: Vec<&str> = list(step, "said")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(said, wanted, "step {place}");
        assert_eq!(hold.is_active(), flag(step, "active"), "step {place}");
        assert_eq!(hold.reason_shown(), text(step, "shown"), "step {place}");
        told += said.len();
    }
    assert_eq!(told, 9);
}

#[test]
fn a_miner_builds_the_block_the_go_miner_builds() {
    let answers = answers();
    let scripts = list(&answers, "scripts");
    assert_eq!(scripts.len(), 4);
    let (mut built, mut dated, mut claimed, mut waited) = (0, 0, 0, 0);
    for script in scripts {
        let name = text(script, "name");
        let network = test_network("devnet", |network| {
            network.economics.block_seconds = 45;
            network.economics.epoch_blocks = number(script, "epoch_blocks");
            network.economics.emission_epochs = number(script, "emission_epochs");
            network.economics.initial_reward_units = 50 * 100_000_000;
            network.economics.vault_payout_blocks = number(script, "vault_payout_blocks");
            network.economics.min_output_units = 10_000;
            network.economics.reorg_limit_blocks = 100;
            network.economics.sweep_interval_blocks = 0;
            network.economics.sweep_divisor = 0;
        });
        let node = start_node(network, "cvn_devnet.db");
        for block in list(script, "blocks") {
            let block = decode_stored_block(block.as_str().expect("a block").as_bytes())
                .expect("a block of the script");
            node.hold(&block);
        }
        let keeper = &node.keeper;
        for (place, event) in list(script, "events").iter().enumerate() {
            let what = format!(
                "{name}, event {} ({} {})",
                place + 1,
                text(event, "do"),
                text(event, "note")
            );
            match text(event, "do") {
                "admit" => {
                    let tx = decode_transfer_from_peer(text(event, "tx").as_bytes())
                        .expect("a transfer of the script");
                    assert_eq!(keeper.admit_transfer(tx), Ok(()), "{what}");
                }
                "block" => {
                    let block = decode_stored_block(text(event, "block").as_bytes())
                        .expect("a block of the script");
                    assert!(keeper.place_on_tip(&block), "{what}: not placed");
                    keeper.wait_for_background();
                }
                "build" => {
                    let tip = keeper.tip();
                    let (transfers, fee) =
                        keeper.transfers_for_block_on(&tip.hash, TX_MAX_PER_BLOCK - 1);
                    let vault = keeper.with_chain(|chain| chain.vault_units_after(&tip));
                    let in_two = |total: i64| {
                        let first = total * 6 / 10;
                        GoList::from(vec![
                            Output {
                                recipient: test_address("first-of-a-pool"),
                                amount: cvn_core::amount::Amount::from_units(first),
                            },
                            Output {
                                recipient: test_address("second-of-a-pool"),
                                amount: cvn_core::amount::Amount::from_units(total - first),
                            },
                        ])
                    };
                    let among_nobody = |_: i64| GoList::null();
                    let divide: Option<&dyn Fn(i64) -> GoList<Output>> = match text(event, "divide")
                    {
                        "" => None,
                        "two" => Some(&in_two),
                        "nobody" => Some(&among_nobody),
                        other => panic!("{what}: no division called {other}"),
                    };
                    let contents = build_block_contents(
                        keeper.network(),
                        tip.height + 1,
                        text(event, "miner"),
                        number(event, "timestamp"),
                        text(event, "uniqueness"),
                        transfers,
                        fee,
                        vault,
                        divide,
                    );
                    assert_eq!(
                        transactions_to_json(&GoList::from(contents)),
                        text(event, "contents"),
                        "{what}"
                    );
                    built += 1;
                }
                "date" => {
                    let tip = keeper.tip();
                    let now = number(event, "now");
                    let difficulty_at = |date: i64| {
                        keeper
                            .with_chain(|chain| chain.next_difficulty(date))
                            .expect("a difficulty")
                    };
                    let date = miner_block_date(tip.timestamp, now, difficulty_at);
                    let what = format!(
                        "{what}, {} seconds after the newest block",
                        now - tip.timestamp
                    );
                    assert_eq!(date, number(event, "date"), "{what}");
                    assert_eq!(
                        must_wait_for_clock(date, now),
                        flag(event, "must_wait"),
                        "{what}"
                    );
                    assert_eq!(difficulty_at(date), number(event, "difficulty"), "{what}");
                    let plain = if now <= tip.timestamp {
                        tip.timestamp + 1
                    } else {
                        now
                    };
                    assert_eq!(
                        difficulty_at(plain),
                        number(event, "plain_difficulty"),
                        "{what}"
                    );
                    dated += 1;
                    claimed += usize::from(date != plain);
                    waited += usize::from(must_wait_for_clock(date, now));
                }
                other => panic!("{what}: no event called {other}"),
            }
        }
    }
    assert_eq!((built, dated, claimed, waited), (20, 238, 4, 14));
}
