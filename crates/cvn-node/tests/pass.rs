//! The pass that changes the chain, held to the Go program's answers.
//!
//! `vectors/pass.json` holds what the Go program did in each of a number of
//! cases, with everything needed to play the case again: the blocks the
//! node held, each other node's blocks and how it answered, the blocks that
//! reached the node from a neighbour meanwhile, and what was spoilt in the
//! node's own file. The answers were written by a Go tool
//! (`node\answer_key_pass_test.go` of the Go repository).
//!
//! Each case is played here against the Rust node. The other nodes are web
//! servers on this machine, asked over HTTP as a node asks them. After each
//! step the node must stand exactly as the Go node stood: its newest block,
//! its work, what it told its owner, which nodes it set aside, excused and
//! remembers, its bookkeeping, and how often it asked each node for what.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cvn_core::wire::{Block, decode_stored_block};
use cvn_node::{Clock, Said};
use cvn_store::Table;
use serde_json::Value;

use support::{Batch, Claim, StandIn, TestNode, start_node, test_network};

fn cases() -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/pass.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file["answers"]["cases"]
        .as_array()
        .expect("the cases")
        .clone()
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

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
}

fn block_of(text: &str) -> Block {
    decode_stored_block(text.as_bytes()).expect("a block of the case")
}

fn table_named(name: &str) -> Table {
    match name {
        "blocks" => Table::Blocks,
        "meta" => Table::Meta,
        "utxo" => Table::Coins,
        "undo" => Table::Spent,
        "sweeps" => Table::Sweeps,
        "vault" => Table::Vault,
        "chainwork" => Table::Work,
        other => panic!("no table called {other}"),
    }
}

/// Every answer that differs, and how many were compared.
#[derive(Default)]
struct Compared {
    differing: Vec<String>,
    count: usize,
}

impl Compared {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, what: String, rust: T, go: T) {
        self.count += 1;
        if rust != go {
            self.differing
                .push(format!("{what}:\n   Rust {rust:?}\n   Go   {go:?}"));
        }
    }
}

/// A sentence with what the two programs word in their own way cut off: the
/// reason a file gives for not being readable.
fn without_the_files_own_words(line: &str) -> String {
    for (start, end) in [
        ("[CHAIN WORK] Not comparing our chain with any other:", None),
        (
            "[CHAIN WORK] Could not roll the chain back to block #",
            Some(":"),
        ),
        (
            "[CHAIN WORK] Keeping our chain and not comparing it with the branch from",
            Some(":"),
        ),
    ] {
        if let Some(at) = line.find(start) {
            let fixed = at + start.len();
            let cut = match end {
                Some(end) => line[fixed..]
                    .find(end)
                    .map_or(line.len(), |more| fixed + more),
                None => fixed,
            };
            return line[..cut].to_string();
        }
    }
    line.to_string()
}

/// One case, set up: the node, the other nodes, and whether each block
/// that was to arrive was placed.
struct Played {
    node: TestNode,
    peers: Vec<Arc<StandIn>>,
    placed: Arc<Mutex<Vec<Option<bool>>>>,
}

fn now_of(node: &TestNode) -> Instant {
    node.clock.instant()
}

fn set_up(case: &Value) -> Played {
    let reorg_limit = whole(case, "reorg_limit");
    let network = test_network("devnet", |network| {
        network.economics.reorg_limit_blocks = reorg_limit;
    });
    let node = start_node(network, text(case, "database_file"));
    for block in texts(case, "ours") {
        node.hold(&block_of(&block));
    }

    let mut peers = Vec::new();
    for peer in list(case, "peers") {
        let blocks = texts(peer, "blocks");
        let hashes = blocks.iter().map(|block| block_of(block).hash).collect();
        let claims = list(peer, "claims")
            .iter()
            .map(|claim| Claim {
                height: whole(claim, "height"),
                work: text(claim, "work").to_string(),
            })
            .collect();
        let stand_in = StandIn::of_texts(text(peer, "name"), blocks, hashes, claims);
        stand_in
            .no_block_hash
            .store(flag(peer, "no_block_hash"), Ordering::SeqCst);
        stand_in
            .no_tip
            .store(flag(peer, "no_tip"), Ordering::SeqCst);
        stand_in
            .silent
            .store(flag(peer, "silent"), Ordering::SeqCst);
        stand_in
            .claims_go_round
            .store(flag(peer, "claims_go_round"), Ordering::SeqCst);
        *stand_in.batches.lock().unwrap() = texts(peer, "batches")
            .iter()
            .map(|does| match does.as_str() {
                "blocks" => Batch::Blocks,
                "none" => Batch::None,
                "refuse" => Batch::Refuse,
                other => panic!("no such answer: {other}"),
            })
            .collect();
        *stand_in.batch_size.lock().unwrap() = whole(peer, "batch_size") as usize;
        if flag(peer, "at_localhost") {
            stand_in.serve_at("localhost");
        } else {
            stand_in.serve();
        }
        peers.push(stand_in);
    }

    // The blocks a neighbour hands the node while a pass runs.
    let arrivals = list(case, "arrivals");
    let placed = Arc::new(Mutex::new(vec![None; arrivals.len()]));
    for peer in &peers {
        let mine: Vec<(usize, String, i64, Block)> = arrivals
            .iter()
            .enumerate()
            .filter(|(_, arrival)| text(arrival, "peer") == peer.name)
            .map(|(at, arrival)| {
                (
                    at,
                    text(arrival, "path").to_string(),
                    whole(arrival, "nth"),
                    block_of(text(arrival, "block")),
                )
            })
            .collect();
        if mine.is_empty() {
            continue;
        }
        let keeper = Arc::downgrade(&node.keeper);
        let placed = Arc::clone(&placed);
        peer.on_request(move |path, nth| {
            for (at, on_path, on_nth, block) in &mine {
                if on_path == path && *on_nth == nth {
                    let keeper = keeper.upgrade().expect("the node is running");
                    placed.lock().unwrap()[*at] = Some(keeper.place_on_tip(block));
                }
            }
        });
    }

    let url_of = |name: &String| -> String {
        peers
            .iter()
            .find(|peer| &peer.name == name)
            .unwrap_or_else(|| panic!("no node called {name}"))
            .url()
    };
    *node.world.seeds.lock().unwrap() = texts(case, "trusted").iter().map(url_of).collect();
    *node.world.operator.lock().unwrap() = texts(case, "operator").iter().map(url_of).collect();
    node.world
        .private
        .store(flag(case, "private"), Ordering::SeqCst);
    for name in texts(case, "remembered") {
        node.keeper
            .sources
            .note_delivered(&url_of(&name), now_of(&node));
    }
    let download = &case["download"];
    node.keeper.download.set(
        whole(download, "from"),
        whole(download, "to"),
        flag(download, "open"),
    );
    for damage in list(case, "damage") {
        let value = damage.get("value").and_then(Value::as_str).map(unhex);
        node.keeper.with_file(|chain| {
            chain
                .raw_set(
                    table_named(text(damage, "table")),
                    text(damage, "key").as_bytes(),
                    value.as_deref(),
                )
                .expect("the file can be written")
        });
    }
    Played {
        node,
        peers,
        placed,
    }
}

/// The case and the step at which a source sends a block that is not
/// valid after one that is sound. The chain grew, so the Go program
/// remembers the source "for delivering" and does not set it aside until
/// the next pass (number 64 in `PARITY.md`). The Rust program sets it aside
/// in this pass, and does not remember it.
const FOUND_OUT_AND_SET_ASIDE: (&str, usize) = (
    "a block that breaks a rule after sound ones leaves the sound ones in place",
    1,
);

/// The cases and the steps at which the chain grew by a block a neighbour
/// handed over, while the source sent nothing that was stored. The Go
/// program remembers the source "for delivering" all the same (number 63 in
/// `PARITY.md`). The Rust program does not.
const NOTHING_CAME_FROM_THE_SOURCE: [(&str, usize); 3] = [
    ("a pass gives up comparing when blocks keep arriving", 1),
    (
        "a block that arrives while another branch is measured ends the pass, and nobody is blamed",
        1,
    ),
    (
        "a block that arrives while blocks are on their way, and is not one of them, ends the pass",
        1,
    ),
];

#[test]
fn a_pass_ends_as_the_go_programs_does() {
    let cases = cases();
    let mut compared = Compared::default();
    let mut steps = 0;
    let mut mended_steps = 0;
    for case in &cases {
        let name = text(case, "name");
        let played = set_up(case);
        let keeper = &played.node.keeper;
        let named = |line: &str| -> String {
            let mut line = line.to_string();
            for peer in &played.peers {
                line = line.replace(&peer.url(), &format!("<{}>", peer.name));
            }
            line
        };
        let names_of = |held: &dyn Fn(&str) -> bool| -> Vec<String> {
            let mut names: Vec<String> = played
                .peers
                .iter()
                .filter(|peer| held(&peer.url()))
                .map(|peer| peer.name.clone())
                .collect();
            names.sort();
            names
        };

        for (at, (step, after)) in texts(case, "run")
            .iter()
            .zip(list(case, "after"))
            .enumerate()
        {
            steps += 1;
            let what = |of: &str| format!("{name}, step {} ({step}): {of}", at + 1);
            match step.as_str() {
                "pass" => {
                    assert!(keeper.run_one_pass(), "{}", what("no pass ran"));
                }
                "download" => keeper.run_initial_download(),
                "settle" => keeper.try_settle_initial_download(),
                other => panic!("no step called {other}"),
            }
            keeper.wait_for_background();
            let now = now_of(&played.node);
            let tip = keeper.tip();
            compared.check(what("the height"), tip.height, whole(after, "tip_height"));
            compared.check(
                what("the newest block"),
                tip.hash.clone(),
                text(after, "tip_hash").to_string(),
            );
            compared.check(
                what("the total work"),
                keeper.total_work().to_string(),
                text(after, "total_work").to_string(),
            );
            // What the owner was told. The Go program prints three kinds of
            // line where it does not log them, and they are not in its
            // answers: a block that was not stored, and the start, the
            // progress and the end of a download.
            let lines: Vec<String> = keeper
                .take_said()
                .iter()
                .filter(|said| {
                    !matches!(
                        said,
                        Said::StorageRefusal { .. }
                            | Said::CatchingUp
                            | Said::Progress { .. }
                            | Said::StartingAt { .. }
                    )
                })
                .map(|said| without_the_files_own_words(&named(&said.to_string())))
                .collect();
            let go_lines: Vec<String> = texts(after, "lines")
                .iter()
                .map(|line| without_the_files_own_words(line))
                .collect();
            // Where the Go program's answer is one of two odd things, the
            // Rust program does otherwise, on Nikola's word. Everything
            // else of the step is compared as recorded.
            let found_out = FOUND_OUT_AND_SET_ASIDE == (name, at + 1);
            let nothing_came = NOTHING_CAME_FROM_THE_SOURCE.contains(&(name, at + 1));
            if found_out || nothing_came {
                mended_steps += 1;
                assert_eq!(
                    (texts(after, "delivered"), texts(after, "set_aside")),
                    (vec!["A".to_string()], Vec::new()),
                    "{}",
                    what(
                        "the Go program is recorded as remembering the source, and not setting it aside"
                    )
                );
            }
            let mut lines = lines;
            if found_out {
                // Number 64: the source is set aside in the pass that
                // finds the bad block, and the owner is told so last.
                let last = lines.pop().unwrap_or_default();
                assert!(
                    last.ends_with(
                        "[SYNC] <A> claimed a better chain and did not deliver one. Not asking it again for 10 minutes."
                    ),
                    "{}: {last:?}",
                    what("the last thing the owner was told")
                );
            }
            compared.check(what("what the owner was told"), lines, go_lines);
            let go_set_aside = if found_out {
                vec!["A".to_string()]
            } else {
                texts(after, "set_aside")
            };
            compared.check(
                what("set aside"),
                names_of(&|url| keeper.sources.is_set_aside(url, now)),
                go_set_aside,
            );
            let excused = keeper.sources.excused();
            compared.check(
                what("excused"),
                names_of(&|url| excused.iter().any(|held| held == url)),
                texts(after, "excused"),
            );
            let remembered = keeper.sources.remembered_for_delivering();
            // Numbers 63 and 64: a source nothing was fetched from and
            // stored, and one that was found out, are not remembered.
            let go_remembered = if found_out || nothing_came {
                Vec::new()
            } else {
                texts(after, "delivered")
            };
            compared.check(
                what("remembered for delivering"),
                names_of(&|url| remembered.iter().any(|held| held == url)),
                go_remembered,
            );
            compared.check(
                what("changing"),
                keeper.is_changing(),
                flag(after, "changing"),
            );
            compared.check(what("pauses"), keeper.pauses(), whole(after, "pauses"));
            compared.check(
                what("a block was missed"),
                keeper.requests.has_missed(),
                flag(after, "missed"),
            );
            compared.check(
                what("blocks on the newest block are held off"),
                keeper.own_damage.block_check_held_off(&tip.hash, now),
                flag(after, "block_held_off"),
            );
            let rollback_held_off_to = (0..=tip.height)
                .rev()
                .find(|height| keeper.own_damage.rollback_held_off(*height, now))
                .unwrap_or(-1);
            compared.check(
                what("going back is held off to"),
                rollback_held_off_to,
                whole(after, "rollback_held_off_to"),
            );
            let download = &after["download"];
            let (open, _, replaced) = keeper.download.standing();
            compared.check(
                what("the download"),
                (keeper.download.bounds(), open, replaced),
                (
                    (whole(download, "from"), whole(download, "to")),
                    flag(download, "open"),
                    flag(download, "replaced"),
                ),
            );
            let kept = keeper
                .with_chain(|chain| chain.unsettled_download_from())
                .map(|kept| String::from_utf8_lossy(&kept).into_owned())
                .unwrap_or_default();
            compared.check(
                what("the height kept in the file"),
                kept,
                text(after, "kept_download_from").to_string(),
            );
            compared.check(
                what("the height heard"),
                keeper.height_heard(),
                whole(after, "height_heard"),
            );
            for peer in &played.peers {
                let asked: BTreeMap<String, i64> = peer
                    .asked
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(path, count)| (path.clone(), *count))
                    .collect();
                let go_asked: BTreeMap<String, i64> = after["asked"][&peer.name]
                    .as_object()
                    .expect("how often it was asked")
                    .iter()
                    .map(|(path, count)| (path.clone(), count.as_i64().expect("a count")))
                    .collect();
                compared.check(
                    what(&format!("how often {} was asked", peer.name)),
                    asked,
                    go_asked,
                );
            }
            // The Go tool cleared the note of a missed block before each
            // step, and started every pass itself. Here the note is cleared
            // the only way the table allows: by asking it, at the end of
            // time, whether the pass for the missed block may start.
            if keeper.requests.has_missed() {
                let _ = keeper.requests.after_missed_block(i64::MAX);
                assert!(!keeper.requests.has_missed());
            }
        }
        let placed: Vec<Option<bool>> = played.placed.lock().unwrap().clone();
        let go_placed: Vec<Option<bool>> = list(case, "arrivals")
            .iter()
            .map(|arrival| Some(flag(arrival, "placed")))
            .collect();
        compared.check(
            format!("{name}: the blocks that arrived were placed"),
            placed,
            go_placed,
        );
    }
    assert!(
        compared.differing.is_empty(),
        "{} of {} answers differ:\n{}",
        compared.differing.len(),
        compared.count,
        compared.differing.join("\n")
    );
    assert_eq!(compared.count, 983, "how many answers were compared");
    assert_eq!(
        mended_steps,
        1 + NOTHING_CAME_FROM_THE_SOURCE.len(),
        "the steps of numbers 63 and 64"
    );
    assert_eq!(cases.len(), 48, "how many cases were played");
    assert_eq!(steps, 58, "how many steps were played");
}
