//! Whom a node catches up from, and how it asks, held to the Go program's
//! answers.
//!
//! `vectors/sync.json` is what the Go program did before a pass changes
//! anything: which nodes it would catch up from and in what order, which
//! it chose, where it found two chains to part, how much of its own chain
//! it might replace, and what it made of the answers another node gave
//! over HTTP. The other node was the Go tool: small web servers on this
//! machine. Here a web server of the test's own gives the same answers,
//! and the Rust code must make the same of them.
//!
//! The Go program reads the clock. Where time had to pass, its tool moved
//! the moments in its tables back; here the moment is handed in. What
//! happens exactly at a limit of time is not in the answers and is tried
//! by hand in `sync_by_hand.rs`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_core::block::block_size_bytes;
use cvn_core::network::Network;
use cvn_core::wire::{Block, decode_stored_block};
use cvn_net::asks::Asks;
use cvn_net::known::{KnownNodes, sync_url};
use cvn_net::moment::{Moment, SECOND};
use cvn_net::own::OwnHosts;
use cvn_net::params::NetParams;
use cvn_net::private::Privacy;
use cvn_net::standing::{Standing, never_refused_keys};
use cvn_net::sync::{
    Around, Asker, Download, Probed, Sources, blocks_for_batch, find_common_ancestor,
    operator_sources_from, seeds_that_hold, stored_download_height,
};
use num_bigint::BigUint;
use serde_json::Value;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/sync.json");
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

fn wholes(value: &Value, name: &str) -> Vec<i64> {
    list(value, name)
        .iter()
        .map(|item| item.as_i64().expect("a whole number"))
        .collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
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
                .push(format!("{what}: Rust {rust:?}, Go {go:?}"));
        }
    }

    fn end(self, what: &str, expected: usize) {
        assert!(
            self.differing.is_empty(),
            "{} of {} {what} differ:\n{}",
            self.differing.len(),
            self.count,
            self.differing.join("\n")
        );
        assert_eq!(self.count, expected, "how many {what} were compared");
    }
}

/// The chain the Go program held, block by block, with the size the Go
/// program gives each by the rules' measure.
fn chain_of(answers: &Value) -> Vec<(Block, usize)> {
    list(answers, "chain")
        .iter()
        .map(|entry| {
            let block =
                decode_stored_block(text(entry, "block").as_bytes()).expect("a block of the chain");
            assert_eq!(block.hash, text(entry, "hash"));
            (block, whole(entry, "size_by_the_rules") as usize)
        })
        .collect()
}

#[test]
fn the_figures_before_a_pass_are_the_go_programs() {
    let answers = answers();
    let network = Network::named_as_go("devnet").expect("the development network");
    let sync_port = NetParams::devnet().sync_port;
    let chain = chain_of(&answers);
    let mut compared = Compared::default();

    for case in list(&answers, "named") {
        let given = text(case, "given");
        compared.check(
            format!("named with --connect, {given:?}"),
            operator_sources_from(given, sync_port),
            texts(case, "sources"),
        );
    }

    for (block, size) in &chain {
        compared.check(
            format!("the size of block {} by the rules", block.height),
            block_size_bytes(&network, block),
            *size,
        );
    }
    for case in list(&answers, "batches") {
        let (start, tip, max_bytes) = (
            whole(case, "start"),
            whole(case, "tip"),
            whole(case, "max_bytes") as usize,
        );
        let sent = blocks_for_batch(
            start,
            tip,
            max_bytes,
            |height| {
                usize::try_from(height)
                    .ok()
                    .and_then(|at| chain.get(at))
                    .map(|(block, _)| block.clone())
            },
            |block| block_size_bytes(&network, block),
        );
        compared.check(
            format!(
                "the blocks sent from {start} with the newest at {tip} and room for {max_bytes}"
            ),
            sent.iter().map(|block| block.height).collect::<Vec<_>>(),
            wholes(case, "heights"),
        );
    }

    let limit = whole(&answers, "reorg_limit");
    for case in list(&answers, "depths") {
        let download = Download::new();
        download.set(whole(case, "from"), whole(case, "to"), flag(case, "open"));
        let (tip, ancestor) = (whole(case, "tip"), whole(case, "ancestor"));
        let what = format!(
            "a download from {} to {}, open {}, the newest block at {tip}",
            whole(case, "from"),
            whole(case, "to"),
            flag(case, "open")
        );
        compared.check(
            format!("{what}: blocks counted above {ancestor}"),
            download.counted_reorg_depth(tip, ancestor),
            whole(case, "counted_depth"),
        );
        compared.check(
            format!("{what}: the lowest height the chains may part at"),
            download.lowest_replaceable_ancestor(tip, limit),
            whole(case, "lowest_replaceable_ancestor"),
        );
    }

    for case in list(&answers, "begins") {
        let download = Download::new();
        let stored = if flag(case, "nothing_stored") {
            None
        } else {
            stored_download_height(text(case, "stored").as_bytes())
        };
        let from = download.begin(whole(case, "height"), stored);
        let what = format!(
            "a download begun at {} with {:?} kept from an earlier run",
            whole(case, "height"),
            text(case, "stored")
        );
        compared.check(format!("{what}: from"), from, whole(case, "from"));
        compared.check(
            format!("{what}: kept in the file"),
            from.to_string(),
            text(case, "kept_in_the_file").to_string(),
        );
        compared.check(
            format!("{what}: its standing"),
            download.standing(),
            (true, whole(case, "from"), false),
        );
    }
    let depths = list(&answers, "depths").len();
    compared.end("figures", 22 + 13 + 14 + depths * 2 + 16 * 3);
}

#[test]
fn sources_are_set_aside_excused_and_remembered_as_the_go_program_does() {
    let answers = answers();
    let mut compared = Compared::default();
    let sources = Sources::new();
    let mut now = Instant::now();
    for (at, event) in list(&answers, "sources").iter().enumerate() {
        let source = text(event, "source");
        let (mut yes, mut said, mut listed) = (false, Vec::new(), Vec::new());
        match text(event, "do") {
            "aside" => said.push(sources.set_aside(
                source,
                "claimed a better chain and did not deliver one",
                now,
            )),
            "is aside" => yes = sources.is_set_aside(source, now),
            "excuse" => yes = sources.excuse_once(source, now),
            "delivered" => sources.note_delivered(source, now),
            "forget" => sources.forget_delivery(source),
            "minutes" => now += Duration::from_secs(60 * whole(event, "minutes") as u64),
            "proven" => listed = sources.proven(&texts(event, "seeds"), now),
            other => panic!("no such event as {other:?}"),
        }
        let what = format!("step {at} ({} {source})", text(event, "do"));
        compared.check(format!("{what}: yes or no"), yes, flag(event, "yes"));
        compared.check(
            format!("{what}: what the owner is told"),
            said,
            texts(event, "said"),
        );
        compared.check(format!("{what}: the list"), listed, texts(event, "list"));
    }
    compared.end("answers about sources", 51 * 3);
}

#[test]
fn the_nodes_a_pass_may_ask_are_the_go_programs_in_their_order() {
    let answers = answers();
    let mut compared = Compared::default();
    for case in list(&answers, "tiers") {
        let name = text(case, "name");
        let mut net = NetParams::devnet();
        net.seed_hosts = texts(case, "seeds");
        assert_eq!(i64::from(net.sync_port), whole(case, "sync_port"));
        // Counted from an hour on, so that an age is never a moment before
        // the machine started.
        let now = Instant::now() + Duration::from_secs(3600);
        let moment = Moment::now();

        let mut seed_urls: Vec<String> = net
            .seed_hosts
            .iter()
            .map(|host| sync_url(host, net.sync_port))
            .collect();
        seed_urls.extend(texts(case, "further_download_addresses"));
        let operator = texts(case, "named_with_connect");

        let mut own = OwnHosts::new("");
        for host in texts(case, "own_hosts") {
            own.note(&host);
        }
        let privacy = Privacy::new(net.clone(), "", texts(case, "owner_named"));
        let quiet = if flag(case, "the_seeds_are_quiet") {
            200
        } else {
            10
        };
        privacy.set_private(flag(case, "private"), moment.plus(-quiet * SECOND));
        for address in texts(case, "answered_a_call") {
            privacy.note_peer_answered(&address, moment);
        }
        let mut known = KnownNodes::new();
        for (address, ago) in case["remembered_seconds_ago"].as_object().expect("a table") {
            known.set_last_seen(address, moment.unix() - ago.as_i64().expect("seconds"));
        }
        let never_refused = never_refused_keys(&net.seed_hosts, &texts(case, "owner_named"));
        let mut standing = Standing::new(move |key| never_refused.contains(key));
        for host in texts(case, "shut_out") {
            standing.ban(&host, "for the answer key", moment);
        }
        let sources = Sources::new();
        for source in texts(case, "delivered") {
            sources.note_delivered(&source, now);
        }
        let mut heard: Vec<(String, Instant)> = case["heard_from_seconds_ago"]
            .as_object()
            .expect("a table")
            .iter()
            .map(|(address, ago)| {
                let ago = Duration::from_secs(ago.as_u64().expect("seconds"));
                (address.clone(), now - ago)
            })
            .collect();
        heard.sort();
        // The nodes asked down a connection come in the order of whose turn
        // it is: with none chosen yet, the one heard from last first. The
        // Go tool put them in its table in the order given.
        let mut wire = texts(case, "asked_down_a_connection");
        wire.reverse();

        let around = Around {
            operator: &operator,
            seed_urls: &seed_urls,
            sync_port: net.sync_port,
            heard: &heard,
            wire_sources: &wire,
            skip_on_this_machine: &|endpoint| own.is_own_sync_url(endpoint, net.sync_port),
            known_gateways: &|already| {
                known.http_gateways(already, net.sync_port, |address| {
                    privacy.may_call(address, moment)
                })
            },
            has_answered: &|address| privacy.peer_has_answered(address, moment),
            may_call: &|address| privacy.may_call(address, moment),
            is_refused: &|host| standing.is_refused(host, moment),
        };
        let mut tiers = sources.tiers(&around, now);
        // The second and third come out of the Go program in the order of
        // its tables, which changes from run to run; its tool put them in
        // the order of their names.
        for tier in tiers.iter_mut().skip(1).take(2) {
            tier.sort();
        }
        let theirs: Vec<Vec<String>> = list(case, "tiers")
            .iter()
            .map(|tier| {
                tier.as_array()
                    .expect("a tier")
                    .iter()
                    .map(|source| source.as_str().expect("a source").to_string())
                    .collect()
            })
            .collect();
        compared.check(format!("{name}: the tiers"), tiers, theirs);
    }
    compared.end("lists of nodes to ask", 12);
}

#[test]
fn the_node_to_catch_up_from_is_chosen_as_the_go_program_chooses() {
    let answers = answers();
    let mut compared = Compared::default();
    for case in list(&answers, "chosen") {
        let name = text(case, "name");
        let now = Instant::now();
        let sources = Sources::new();
        for source in texts(case, "second_tier")
            .into_iter()
            .chain(texts(case, "remembered_for_delivering"))
        {
            sources.note_delivered(&source, now);
        }
        for source in texts(case, "set_aside") {
            sources.set_aside(&source, "for the answer key", now);
        }
        // The first tier is the nodes named with --connect, and the second
        // the nodes remembered for delivering, as in the Go tool.
        let operator = texts(case, "first_tier");
        let around = Around {
            operator: &operator,
            seed_urls: &[],
            sync_port: 28081,
            heard: &[],
            wire_sources: &[],
            skip_on_this_machine: &|_| false,
            known_gateways: &|_| Vec::new(),
            has_answered: &|_| false,
            may_call: &|_| true,
            is_refused: &|_| false,
        };
        let tiers = sources.tiers(&around, now);
        let claims = case["claims"].as_object().expect("the claims");
        let mut asked = Vec::new();
        let our_work: u128 = text(case, "our_work").parse().expect("our work");
        let (source, claimed) = sources.choose(
            &tiers,
            whole(case, "our_height"),
            our_work,
            now,
            |gateway| {
                asked.push(gateway.to_string());
                match claims.get(gateway) {
                    None => Probed {
                        height: 0,
                        work: None,
                        answered_in: Duration::ZERO,
                    },
                    Some(claim) => Probed {
                        height: whole(claim, "height"),
                        work: BigUint::parse_bytes(text(claim, "work").as_bytes(), 10),
                        answered_in: Duration::from_millis(
                            whole(claim, "answers_after_millis") as u64
                        ),
                    },
                }
            },
        );
        compared.check(
            format!("{name}: the source"),
            source,
            text(case, "source").to_string(),
        );
        compared.check(
            format!("{name}: the height it claims"),
            claimed,
            whole(case, "claimed_height"),
        );
        compared.check(
            format!("{name}: who was asked"),
            asked,
            texts(case, "asked"),
        );
        compared.check(
            format!("{name}: still remembered for delivering"),
            sources.remembered_for_delivering(),
            texts(case, "still_remembered_for_delivering"),
        );
    }
    compared.end("answers about the node chosen", 14 * 4);
}

#[test]
fn two_chains_are_found_to_part_where_the_go_program_finds_it() {
    let answers = answers();
    let chain = chain_of(&answers);
    let ours = |height: i64| -> String {
        usize::try_from(height)
            .ok()
            .and_then(|at| chain.get(at))
            .map(|(block, _)| block.hash.clone())
            .unwrap_or_default()
    };
    let mut compared = Compared::default();
    for case in list(&answers, "ancestors") {
        let name = text(case, "name");
        let (parts_at, top) = (
            whole(case, "the_same_up_to"),
            whole(case, "the_other_node_holds_blocks_up_to"),
        );
        let (once, always) = (
            wholes(case, "silent_the_first_time_about"),
            wholes(case, "always_silent_about"),
        );
        let mut asked: Vec<i64> = Vec::new();
        // What the Go tool's web server said, and what a node makes of it:
        // an identifier that is empty is no answer.
        let theirs = |height: i64, asked: &mut Vec<i64>| -> Option<String> {
            let first = !asked.contains(&height);
            asked.push(height);
            if always.contains(&height) || (first && once.contains(&height)) {
                return None;
            }
            let hash = if height > top {
                "none".to_string()
            } else if height <= parts_at {
                ours(height)
            } else {
                format!("{:064x}", 7000 + height)
            };
            (!hash.is_empty()).then_some(hash)
        };
        let found = find_common_ancestor(
            whole(case, "lowest"),
            whole(case, "highest"),
            ours,
            |height| theirs(height, &mut asked),
        );
        compared.check(
            format!("{name}: answered"),
            found.is_some(),
            flag(case, "answered"),
        );
        compared.check(
            format!("{name}: where they part"),
            found.unwrap_or(0),
            whole(case, "ancestor"),
        );
        compared.check(
            format!("{name}: the heights asked"),
            asked,
            wholes(case, "heights_asked"),
        );
    }
    compared.end("answers about where two chains part", 28 * 3);

    let mut compared = Compared::default();
    for case in list(&answers, "seeds_that_hold") {
        let name = text(case, "name");
        let says = texts(case, "says");
        // Each of the Go tool's web servers had a port of its own.
        let seeds: Vec<String> = texts(case, "seeds")
            .iter()
            .enumerate()
            .map(|(at, seed)| seed.replace("<port>", &(40000 + at).to_string()))
            .collect();
        let mut own = OwnHosts::new("");
        for host in texts(case, "own_hosts") {
            own.note(&host);
        }
        let mut asked: Vec<i64> = Vec::new();
        let count = seeds_that_hold(
            &seeds,
            5,
            "the-block",
            |seed| own.is_own_sync_url(seed, 28081),
            |seed, _| {
                let at = seeds
                    .iter()
                    .position(|other| other == seed)
                    .expect("a seed");
                asked.push(at as i64);
                (!says[at].is_empty()).then(|| says[at].clone())
            },
        );
        compared.check(
            format!("{name}: the count"),
            count as i64,
            whole(case, "count"),
        );
        compared.check(
            format!("{name}: which were asked"),
            asked,
            wholes(case, "asked"),
        );
    }
    compared.end("answers about seeds that hold a block", 9 * 2);
}

// ---------------------------------------------------------------------------
// Another node's answers over HTTP
// ---------------------------------------------------------------------------

/// What the web server says on one path.
#[derive(Clone)]
struct Reply {
    status: u16,
    body: Arc<Vec<u8>>,
}

fn reply_of(reply: &Value) -> Reply {
    let times = whole(reply, "times") as usize;
    let body = if times > 0 {
        let mut body = text(reply, "first").as_bytes().to_vec();
        body.extend_from_slice(text(reply, "repeat").repeat(times).as_bytes());
        body.extend_from_slice(text(reply, "then").as_bytes());
        body
    } else {
        unhex(text(reply, "body"))
    };
    Reply {
        status: whole(reply, "status") as u16,
        body: Arc::new(body),
    }
}

/// A web server on this machine that answers each path as told, and "not
/// found" for any other, as the Go tool's did. It gives its address.
fn web_server(replies: HashMap<String, Reply>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let replies = replies.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(count) if count > 2 => {}
                        _ => break,
                    }
                }
                let path = first.split(' ').nth(1).unwrap_or_default();
                let reply = replies.get(path).cloned().unwrap_or(Reply {
                    status: 404,
                    body: Arc::new(b"404 page not found\n".to_vec()),
                });
                let mut stream = stream;
                let head = format!(
                    "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.status,
                    reply.body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&reply.body);
                let _ = stream.flush();
            });
        }
    });
    format!("http://{address}")
}

#[test]
fn a_node_makes_of_another_nodes_answers_what_the_go_program_makes() {
    let answers = answers();
    let asks = Asks::new();
    let asker = Asker { asks: &asks };
    let mut compared = Compared::default();
    for case in list(&answers, "answers_over_http") {
        let name = format!("{}: {}", text(case, "ask"), text(case, "name"));
        let url = if flag(case, "nobody_listens") {
            // A port nobody listens at: one that was just let go.
            let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
            format!("http://{}", listener.local_addr().expect("its address"))
        } else {
            let replies = case["replies"]
                .as_object()
                .map(|replies| {
                    replies
                        .iter()
                        .map(|(path, reply)| (path.clone(), reply_of(reply)))
                        .collect()
                })
                .unwrap_or_default();
            web_server(replies)
        };
        let url = if flag(case, "a_stroke_after_the_address") {
            format!("{url}/")
        } else {
            url
        };
        let height = whole(case, "height");
        let (mut status_height, mut status_work) = (0i64, String::new());
        let (mut hash, mut answered, mut heights) = (String::new(), false, Vec::new());
        let mut noted = false;
        match text(case, "ask") {
            "status" => {
                let (height, work) = asker.chain_status(&url, |_| noted = true);
                status_height = height;
                status_work = work.map(|work| work.to_string()).unwrap_or_default();
            }
            "hash" => {
                if let Some(found) = asker.block_hash(&url, height) {
                    (hash, answered) = (found, true);
                }
            }
            "batch" => {
                let (batch, did) = asker.block_batch(&url, height);
                answered = did;
                heights = batch.iter().map(|block| block.height).collect();
            }
            other => panic!("no such question as {other:?}"),
        }
        compared.check(
            format!("{name}: the height it reports"),
            status_height,
            whole(case, "status_height"),
        );
        compared.check(
            format!("{name}: the work it reports"),
            status_work,
            text(case, "status_work").to_string(),
        );
        compared.check(
            format!("{name}: the identifier"),
            hash,
            text(case, "hash").to_string(),
        );
        compared.check(
            format!("{name}: answered"),
            answered,
            flag(case, "answered"),
        );
        compared.check(
            format!("{name}: the blocks"),
            heights,
            wholes(case, "heights"),
        );
        compared.check(
            format!("{name}: counted as an answer"),
            noted,
            flag(case, "noted_as_an_answer_from_a_named_node"),
        );
    }
    compared.end("answers about answers over HTTP", 66 * 6);
}
