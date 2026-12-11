//! The transfers a node keeps waiting, held to the Go program's answers.
//!
//! `vectors/waiting.json` holds two kinds of answer, written by a Go tool
//! (`node\answer_key_waiting_test.go` of the Go repository). A "fill" is a
//! list of waiting transfers the tool made up, and what the Go program's
//! miner chose from it. A "script" is a run of events on a small chain:
//! transfers offered to a node, time passing, blocks stored and blocks
//! taken off, with what the Go node said and held after each.
//!
//! Both are played here against the Rust code. The chain of a script is
//! held in memory by the rules themselves (`cvn_core::chain::Chain`), which
//! is where the coins are asked for.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cvn_core::chain::Chain;
use cvn_core::difficulty::HEARTBEAT_MIN_DIFFICULTY;
use cvn_core::network::{Economics, Network};
use cvn_core::transfer::{Coin, SpentCoin};
use cvn_core::wire::{Block, Transaction, decode_stored_block, decode_transfer_from_peer};
use cvn_node::waiting::{Candidate, Waiting, fill_block_from_candidates};
use serde_json::Value;

mod support;

use support::{NoRandomX, TestNode, start_node};

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/waiting.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"].clone()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn whole(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn texts(value: &Value, name: &str) -> Vec<String> {
    list(value, name)
        .iter()
        .map(|item| item.as_str().expect("a text").to_string())
        .collect()
}

/// A moment well after the machine started, so that no moment a test goes
/// back to is before that.
fn base() -> Instant {
    Instant::now() + Duration::from_secs(48 * 3600)
}

/// The network the Go tool's test chains are on: the development network,
/// mined with the fast hash, with the block size the case names.
fn network(max_block_bytes: i64, sweeps: bool) -> Network {
    let mut network = Network::named_as_go("devnet").expect("the development network");
    network.pow_schedule.clear();
    network.initial_difficulty = HEARTBEAT_MIN_DIFFICULTY;
    network.max_block_bytes = max_block_bytes;
    network.economics = Economics {
        block_seconds: 45,
        epoch_blocks: 1_000_000,
        emission_epochs: 7,
        initial_reward_units: 50 * 100_000_000,
        // So far apart that no coin is swept while a script runs.
        sweep_interval_blocks: if sweeps { 1000 } else { 0 },
        sweep_divisor: if sweeps { 5 } else { 0 },
        vault_payout_blocks: 1_000_000_000_000_000,
        min_output_units: 10_000,
        reorg_limit_blocks: 100,
    };
    network
}

/// The waiting transfers of a fill, as the Go tool made them up. With
/// `at_one_moment` every one of them arrived at the same moment.
fn candidates_of(fill: &Value, start: Instant, at_one_moment: bool) -> Vec<Candidate> {
    list(fill, "waiting")
        .iter()
        .map(|made| Candidate {
            tx: Transaction {
                id: text(made, "id").to_string(),
                ..Transaction::default()
            },
            fee: whole(made, "fee"),
            spent: list(made, "spent")
                .iter()
                .map(|coin| SpentCoin {
                    key: text(coin, "key").to_string(),
                    coin: Coin {
                        age: whole(coin, "age"),
                        ..Coin::default()
                    },
                })
                .collect(),
            arrived: if at_one_moment {
                start
            } else {
                start + Duration::from_secs(whole(made, "arrived") as u64)
            },
            size: whole(made, "size") as usize,
        })
        .collect()
}

#[test]
fn a_miner_chooses_from_waiting_transfers_as_the_go_program_does() {
    let answers = answers();
    let fills = list(&answers, "fills");
    let start = base();
    let mut differing = Vec::new();
    let mut chosen_in_all = 0;
    // The fills at which the Rust program chooses otherwise than the Go
    // program, on purpose: number 69 in `PARITY.md`, mended in the Rust
    // program. With lanes off (a network that does not sweep) the Go
    // program puts transfers that pay the same fee in the order of their
    // identifiers, and the Rust program puts first the one that waited
    // longest.
    let (mut without_lanes, mut mended) = (0, 0);
    let (mut chosen_where_mended, mut fees_where_mended) = (0, 0i64);
    for (number, fill) in fills.iter().enumerate() {
        // Only the size of a block is read from the network here: it is
        // what limits the transfers that pay.
        let network = network(whole(fill, "max_block_bytes"), true);
        let lanes = flag(fill, "lanes");
        let choose = |candidates: Vec<Candidate>| {
            let (chosen, fee) = fill_block_from_candidates(
                &network,
                candidates,
                whole(fill, "limit") as usize,
                whole(fill, "budget_bytes"),
                whole(fill, "next_height"),
                lanes,
                whole(fill, "free_lane_min_age"),
            );
            let chosen: Vec<String> = chosen.into_iter().map(|tx| tx.id).collect();
            (chosen, fee)
        };
        let go = (texts(fill, "chosen"), whole(fill, "fee"));
        chosen_in_all += go.0.len();
        let mut check = |rust: &(Vec<String>, i64)| {
            if *rust != go {
                differing.push(format!(
                    "fill {number}: Rust chose {} for {}, Go {} for {}; the first difference is at place {}",
                    rust.0.len(),
                    rust.1,
                    go.0.len(),
                    go.1,
                    rust.0
                        .iter()
                        .zip(&go.0)
                        .position(|(rust, go)| rust != go)
                        .unwrap_or(rust.0.len().min(go.0.len()))
                ));
            }
        };
        let as_made = choose(candidates_of(fill, start, false));
        if lanes {
            check(&as_made);
            continue;
        }
        without_lanes += 1;
        // With lanes off the Go program never looks at when a transfer
        // arrived (`fillBlockFromCandidates`: every transfer goes into the
        // one list, which is put in order by fee and identifier). So its
        // answer is also its answer for the same transfers all arriving at
        // one moment, and for those the mend changes nothing: the whole of
        // the Go program's answer is compared here.
        check(&choose(candidates_of(fill, start, true)));
        // As the transfers were made, with their own moments, the Rust
        // program takes them highest fee first, then longest waiting
        // first, then by identifier: what it chose is in that order.
        let made = candidates_of(fill, start, false);
        let place = |id: &String| {
            let of = made
                .iter()
                .find(|candidate| candidate.tx.id == *id)
                .expect("a transfer of the fill");
            (std::cmp::Reverse(of.fee), of.arrived, of.tx.id.clone())
        };
        assert!(
            as_made
                .0
                .windows(2)
                .all(|two| place(&two[0]) < place(&two[1])),
            "fill {number}: what was chosen is not in the order of fee, then arrival, then identifier: {:?}",
            as_made.0
        );
        if as_made != go {
            // Only where two transfers pay the same and arrived at
            // different moments can the two programs differ.
            assert!(
                made.iter().any(|one| made
                    .iter()
                    .any(|other| one.fee == other.fee && one.arrived != other.arrived)),
                "fill {number}: the Rust program chose otherwise than the Go program, and no two transfers that pay the same arrived at different moments"
            );
            mended += 1;
            chosen_where_mended += as_made.0.len();
            fees_where_mended += as_made.1;
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} fills differ:\n{}",
        differing.len(),
        fills.len(),
        differing.join("\n")
    );
    assert_eq!(fills.len(), 400, "how many fills were compared");
    assert_eq!(chosen_in_all, 3325, "how many transfers were chosen in all");
    assert_eq!(without_lanes, 100, "how many fills have lanes off");
    // These three figures were worked out apart from the Rust program: a
    // small script put each fill's transfers in the mended order and
    // filled a block from them. With the Go program's order the same
    // script gives the Go program's answer at all hundred fills.
    assert_eq!(
        (mended, chosen_where_mended, fees_where_mended),
        (46, 715, 165_149),
        "at how many fills the Rust program chooses otherwise, and how many transfers and what fees it chose there"
    );
}

/// Something a script can be played against.
trait Plays {
    /// Offers a transfer, and gives the words it was refused with, if any.
    fn admit(&mut self, tx: Transaction) -> String;
    fn wait(&mut self, by: Duration);
    fn select(&mut self, limit: usize) -> (Vec<Transaction>, i64);
    fn selection(&mut self, limit: usize) -> (Vec<Transaction>, i64);
    /// Stores a block the way a node does.
    fn block(&mut self, block: Block);
    /// Takes the blocks above a height off the way a node does.
    fn rollback(&mut self, height: i64);
    fn waiting(&self) -> &Waiting;
}

/// The table by itself, beside a chain the rules hold in memory. What a
/// node does around the table is done here by hand.
struct TableAlone {
    network: Network,
    chain: Chain,
    waiting: Waiting,
    now: Instant,
}

impl Plays for TableAlone {
    fn admit(&mut self, tx: Transaction) -> String {
        let lookup = |key: &str| self.chain.coin(key).cloned();
        self.waiting
            .admit(
                &self.network,
                tx,
                self.chain.height() + 1,
                &lookup,
                self.now,
            )
            .map_or_else(|error| error.to_string(), |()| String::new())
    }

    fn wait(&mut self, by: Duration) {
        self.now += by;
    }

    fn select(&mut self, limit: usize) -> (Vec<Transaction>, i64) {
        let lookup = |key: &str| self.chain.coin(key).cloned();
        self.waiting.select_for_block(
            &self.network,
            limit,
            self.chain.height() + 1,
            &lookup,
            self.now,
        )
    }

    fn selection(&mut self, limit: usize) -> (Vec<Transaction>, i64) {
        let lookup = |key: &str| self.chain.coin(key).cloned();
        self.waiting
            .selection_for_tip(&self.chain.tip().hash, limit, &|| self.now, || {
                self.waiting.select_for_block(
                    &self.network,
                    limit,
                    self.chain.height() + 1,
                    &lookup,
                    self.now,
                )
            })
    }

    fn block(&mut self, block: Block) {
        self.chain
            .store(block.clone(), &NoRandomX)
            .unwrap_or_else(|error| panic!("a block of the script: {error}"));
        // What a node does when it has stored a block.
        self.waiting.remove_confirmed(&block);
    }

    fn rollback(&mut self, height: i64) {
        let removed = self.chain.roll_back_to(height);
        assert!(!removed.is_empty(), "no block came off");
        // What a node does with the blocks that came off: their transfers
        // go back to waiting, as far as they are taken.
        for block in &removed {
            for tx in block.transactions.iter().skip(1) {
                self.admit(tx.clone());
            }
        }
    }

    fn waiting(&self) -> &Waiting {
        &self.waiting
    }
}

/// A node on a file of its own, which does all of it itself.
struct WholeNode(TestNode);

impl Plays for WholeNode {
    fn admit(&mut self, tx: Transaction) -> String {
        self.0
            .keeper
            .admit_transfer(tx)
            .map_or_else(|error| error.to_string(), |()| String::new())
    }

    fn wait(&mut self, by: Duration) {
        self.0.clock.move_on(by);
    }

    fn select(&mut self, limit: usize) -> (Vec<Transaction>, i64) {
        self.0.keeper.transfers_for_block(limit)
    }

    fn selection(&mut self, limit: usize) -> (Vec<Transaction>, i64) {
        let tip = self.0.keeper.tip().hash;
        self.0.keeper.transfers_for_block_on(&tip, limit)
    }

    fn block(&mut self, block: Block) {
        assert!(
            self.0.keeper.place_on_tip(&block),
            "a block of the script was not placed"
        );
    }

    fn rollback(&mut self, height: i64) {
        let removed = {
            let _still = self.0.keeper.hold_still();
            self.0.keeper.roll_back_to(height)
        };
        assert!(!removed.is_empty(), "no block came off");
        // The transfers go back to waiting on a thread of their own.
        self.0.keeper.wait_for_background();
    }

    fn waiting(&self) -> &Waiting {
        &self.0.keeper.waiting
    }
}

/// Plays every script against what `start` makes for it, and compares
/// after every event.
fn play_the_scripts(start: impl Fn(&Value, Network, Vec<Block>) -> Box<dyn Plays>) {
    let answers = answers();
    let scripts = list(&answers, "scripts");
    let mut differing = Vec::new();
    let mut compared = 0;
    let mut check = |what: String, rust: String, go: String| {
        compared += 1;
        if rust != go {
            differing.push(format!("{what}:\n   Rust {rust}\n   Go   {go}"));
        }
    };
    let mut events_played = 0;
    for script in scripts {
        let name = text(script, "name");
        let network = network(whole(script, "max_block_bytes"), flag(script, "sweeps"));
        let blocks = texts(script, "blocks")
            .iter()
            .map(|block| decode_stored_block(block.as_bytes()).expect("a block of the script"))
            .collect();
        let mut node = start(script, network, blocks);
        node.waiting()
            .set_max(whole(script, "max_transactions") as usize);
        node.waiting()
            .set_free_lane_min_age(whole(script, "free_lane_min_age"));

        for (at, event) in list(script, "events").iter().enumerate() {
            events_played += 1;
            let what = |of: &str| {
                format!(
                    "{name}, event {} ({} {}): {of}",
                    at + 1,
                    text(event, "do"),
                    text(event, "note")
                )
            };
            let (mut refused, mut chosen, mut fee) = (String::new(), Vec::new(), 0i64);
            let limit = whole(event, "limit") as usize;
            match text(event, "do") {
                "admit" => {
                    let tx = decode_transfer_from_peer(text(event, "tx").as_bytes())
                        .expect("a transfer of the script");
                    refused = node.admit(tx);
                }
                "wait" => node.wait(Duration::from_secs(whole(event, "seconds") as u64)),
                "select" => (chosen, fee) = node.select(limit),
                "selection" => (chosen, fee) = node.selection(limit),
                "block" => node.block(
                    decode_stored_block(text(event, "block").as_bytes())
                        .expect("a block of the script"),
                ),
                "rollback" => node.rollback(whole(event, "height")),
                other => panic!("no event called {other}"),
            }
            let chosen: Vec<String> = chosen.into_iter().map(|tx| tx.id).collect();
            check(
                what("what the node said"),
                refused,
                text(event, "refused").to_string(),
            );
            check(
                what("what was chosen"),
                format!("{chosen:?} for {fee}"),
                format!("{:?} for {}", texts(event, "chosen"), whole(event, "fee")),
            );
            let held: Vec<(String, i64, bool)> = list(event, "held")
                .iter()
                .map(|held| {
                    (
                        text(held, "id").to_string(),
                        whole(held, "fee"),
                        flag(held, "settled"),
                    )
                })
                .collect();
            check(
                what("what the node holds"),
                format!("{:?}", node.waiting().remembered()),
                format!("{held:?}"),
            );
            let mut pending: Vec<String> = node.waiting().pending_spends().into_iter().collect();
            pending.sort();
            check(
                what("the coins about to be spent"),
                format!("{pending:?}"),
                format!("{:?}", texts(event, "pending")),
            );
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {compared} answers differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
    assert_eq!(scripts.len(), 6, "how many scripts were played");
    assert_eq!(events_played, 102, "how many events were played");
    assert_eq!(compared, 408, "how many answers were compared");
}

#[test]
fn the_table_keeps_waiting_what_the_go_program_keeps() {
    play_the_scripts(|_, network, blocks| {
        let mut chain = Chain::new(network.clone());
        for block in blocks {
            chain
                .store(block, &NoRandomX)
                .unwrap_or_else(|error| panic!("a block of the chain: {error}"));
        }
        Box::new(TableAlone {
            network,
            chain,
            waiting: Waiting::new(),
            now: base(),
        })
    });
}

#[test]
fn a_node_keeps_waiting_what_the_go_program_keeps() {
    play_the_scripts(|_, network, blocks| {
        let node = start_node(network, "cvn_devnet.db");
        for block in &blocks {
            node.hold(block);
        }
        Box::new(WholeNode(node))
    });
}
