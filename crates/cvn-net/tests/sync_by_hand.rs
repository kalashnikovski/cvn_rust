//! Whom a node catches up from, at each limit.
//!
//! These are not translated from Go tests, and not held to an answer of the
//! Go program. That program reads the machine's clock, so nothing can be
//! asked of it at an exact moment: its answers in `vectors/sync.json` keep
//! clear of every limit of time. Here the moment is handed in. Every figure
//! and every comparison (`>` or `>=`) below was worked out by hand from the
//! Go code named beside it, in `sync_pass.go`, and not from the Rust.

use std::time::{Duration, Instant};

use cvn_net::sync::{
    AfterMiss, Around, Download, HEARD_LATELY, MISSED_BLOCK_PASS_EVERY, PassRequests, Probed,
    STRANGERS_ASKED_PER_PASS, SYNC_DELIVERED_FOR, SYNC_DELIVERED_KEPT, SYNC_PASS_FROM_BLOCK_EVERY,
    SYNC_SOURCE_COOLDOWN, Sources, height_to_settle_on,
};

fn nanos(count: u64) -> Duration {
    Duration::from_nanos(count)
}

/// A moment an hour from now, so that going back from it never reaches a
/// moment before the machine started.
fn base() -> Instant {
    Instant::now() + Duration::from_secs(48 * 3600)
}

/// Nothing known of any other node.
fn nothing_around<'a>(heard: &'a [(String, Instant)]) -> Around<'a> {
    Around {
        operator: &[],
        seed_urls: &[],
        sync_port: 28081,
        heard,
        wire_sources: &[],
        skip_on_this_machine: &|_| false,
        known_gateways: &|_| Vec::new(),
        has_answered: &|_| false,
        may_call: &|_| true,
        is_refused: &|_| false,
    }
}

// Go: `setSyncSourceAside` notes `time.Now().Add(syncSourceCooldown)` (ten
// minutes), and `syncSourceIsSetAside` lets the source go only when
// `time.Now().After(until)`.
#[test]
fn a_source_is_set_aside_for_ten_minutes_and_a_nanosecond_more_frees_it() {
    let sources = Sources::new();
    let now = base();
    let said = sources.set_aside("http://a:1", "did not deliver", now);
    assert!(
        said.ends_with(" [SYNC] http://a:1 did not deliver. Not asking it again for 10 minutes."),
        "{said}"
    );
    assert_eq!(SYNC_SOURCE_COOLDOWN, Duration::from_secs(600));
    assert!(sources.is_set_aside("http://a:1", now));
    assert!(
        sources.is_set_aside("http://a:1", now + SYNC_SOURCE_COOLDOWN),
        "at ten minutes exactly a source is still set aside"
    );
    assert!(
        !sources.is_set_aside("http://a:1", now + SYNC_SOURCE_COOLDOWN + nanos(1)),
        "a nanosecond past ten minutes it is still set aside"
    );
    // Once let go, it stays let go, whatever moment is asked about next.
    assert!(!sources.is_set_aside("http://a:1", now));
}

// Go: `excuseSyncSourceOnce` first deletes every entry with
// `time.Since(at) > syncSourceCooldown`, then refuses a source that is
// still noted.
#[test]
fn a_source_is_excused_again_a_nanosecond_after_ten_minutes_and_not_before() {
    let sources = Sources::new();
    let now = base();
    assert!(sources.excuse_once("http://a:1", now), "the first time");
    assert!(
        !sources.excuse_once("http://a:1", now),
        "a second time at once"
    );
    assert!(
        !sources.excuse_once("http://a:1", now + SYNC_SOURCE_COOLDOWN),
        "at ten minutes exactly it was excused again"
    );
    assert!(
        sources.excuse_once("http://a:1", now + SYNC_SOURCE_COOLDOWN + nanos(1)),
        "a nanosecond past ten minutes it was not excused again"
    );
    // One that delivered in between is excused afresh.
    sources.note_delivered("http://a:1", now + SYNC_SOURCE_COOLDOWN + nanos(2));
    assert!(sources.excuse_once("http://a:1", now + SYNC_SOURCE_COOLDOWN + nanos(3)));
}

// Go: `provenSyncSources` deletes an entry when
// `time.Since(at) > syncDeliveredFor` (a day), and then the earliest while
// more than `syncDeliveredKept` (8) are left.
#[test]
fn a_source_is_remembered_for_delivering_for_a_day_and_eight_are_kept() {
    let sources = Sources::new();
    let now = base();
    sources.note_delivered("http://a:1", now);
    assert_eq!(SYNC_DELIVERED_FOR, Duration::from_secs(86_400));
    assert_eq!(
        sources.proven(&[], now + SYNC_DELIVERED_FOR),
        ["http://a:1"],
        "a day after it delivered a source is still remembered"
    );
    assert!(
        sources
            .proven(&[], now + SYNC_DELIVERED_FOR + nanos(1))
            .is_empty(),
        "a nanosecond more and it is still remembered"
    );

    // Nine, each a second after the one before: the earliest gives way.
    let sources = Sources::new();
    for number in 0..=SYNC_DELIVERED_KEPT {
        sources.note_delivered(
            &format!("http://n{number}:1"),
            now + Duration::from_secs(number as u64),
        );
    }
    let kept = sources.proven(&[], now + Duration::from_secs(60));
    assert_eq!(kept.len(), 8);
    assert!(!kept.contains(&"http://n0:1".to_string()), "{kept:?}");
    // A seed among them is dropped for good: it is asked first in any case.
    let kept = sources.proven(&["http://n3:1".to_string()], now + Duration::from_secs(60));
    assert_eq!(kept.len(), 7);
    assert_eq!(sources.remembered_for_delivering().len(), 7);
}

// Go: `syncSourceTiers` takes a node heard from when
// `time.Since(lastSeen) <= 30*time.Second`, puts those that answered a call
// before those that did not, and keeps `strangersAskedPerPass` (16).
#[test]
fn a_node_heard_from_thirty_seconds_ago_is_asked_and_a_nanosecond_more_is_not() {
    let sources = Sources::new();
    let now = base();
    let heard = vec![
        ("203.0.113.1:28080".to_string(), now - HEARD_LATELY),
        (
            "203.0.113.2:28080".to_string(),
            now - HEARD_LATELY - nanos(1),
        ),
        ("203.0.113.3:28080".to_string(), now),
    ];
    assert_eq!(HEARD_LATELY, Duration::from_secs(30));
    let tiers = sources.tiers(&nothing_around(&heard), now);
    assert_eq!(
        tiers[2],
        ["http://203.0.113.1:28081", "http://203.0.113.3:28081"]
    );

    // Twenty heard from, of which the last four answered a call: those four
    // first, and sixteen in all.
    let heard: Vec<(String, Instant)> = (1..=20)
        .map(|number| (format!("203.0.113.{number}:28080"), now))
        .collect();
    let around = Around {
        has_answered: &|address| {
            [
                "203.0.113.17:",
                "203.0.113.18:",
                "203.0.113.19:",
                "203.0.113.20:",
            ]
            .iter()
            .any(|start| address.starts_with(start))
        },
        ..nothing_around(&heard)
    };
    let tiers = sources.tiers(&around, now);
    assert_eq!(tiers[2].len(), STRANGERS_ASKED_PER_PASS);
    assert_eq!(
        tiers[2][..5],
        [
            "http://203.0.113.17:28081",
            "http://203.0.113.18:28081",
            "http://203.0.113.19:28081",
            "http://203.0.113.20:28081",
            "http://203.0.113.1:28081"
        ]
    );
    assert_eq!(tiers[2][15], "http://203.0.113.12:28081");
}

// Go: in `chooseSyncSource`, `if peerHeight <= 0 && peerWork == nil {
// forgetSyncDelivery(gateway) }`: a node that does not answer is forgotten
// as one that delivered, and one that answers is not.
#[test]
fn a_source_that_does_not_answer_is_forgotten_as_one_that_delivered() {
    let sources = Sources::new();
    let now = base();
    for source in ["http://a:1", "http://b:1", "http://c:1"] {
        sources.note_delivered(source, now);
    }
    let tiers = sources.tiers(&nothing_around(&[]), now);
    assert_eq!(tiers[1], ["http://a:1", "http://b:1", "http://c:1"]);
    let (source, claimed) = sources.choose(&tiers, 10, 1000, now, |gateway| match gateway {
        // Silent.
        "http://a:1" => Probed {
            height: 0,
            work: None,
            answered_in: Duration::ZERO,
        },
        // Answers, with nothing better.
        "http://b:1" => Probed {
            height: 10,
            work: Some(1000u32.into()),
            answered_in: Duration::ZERO,
        },
        // A height of nought, but it said its work: that is an answer.
        _ => Probed {
            height: 0,
            work: Some(5u32.into()),
            answered_in: Duration::ZERO,
        },
    });
    assert_eq!((source.as_str(), claimed), ("", 10));
    assert_eq!(
        sources.remembered_for_delivering(),
        ["http://b:1", "http://c:1"]
    );
}

// Go: `trySettleInitialDownload` asks about `tip - 2`, or about the tip
// itself `if height <= from`.
/// `chooseSyncSource` asks `syncSourceIsSetAside` at each node, and that
/// reads the clock each time: "if time.Now().After(until)". Asking a node
/// that is not there takes seconds, so a source whose ten minutes run out
/// while the nodes before it are asked is asked in this very pass.
#[test]
fn a_source_whose_ten_minutes_run_out_while_others_are_asked_is_asked_in_the_same_pass() {
    let start = base();
    let silent = Probed {
        height: 0,
        work: None,
        answered_in: Duration::from_secs(2),
    };
    let better = Probed {
        height: 9,
        work: Some(1000u32.into()),
        answered_in: Duration::from_secs(1),
    };
    let tiers = vec![vec!["seed".to_string()], vec!["source".to_string()]];
    let choose = |free_after: Duration, as_time_passes: bool| -> String {
        let sources = Sources::new();
        // Set aside so that it is free again `free_after` after the start.
        sources.set_aside(
            "source",
            "was set aside",
            start + free_after - SYNC_SOURCE_COOLDOWN,
        );
        let mut now = start;
        let probe = |gateway: &str| {
            if gateway == "seed" {
                silent.clone()
            } else {
                better.clone()
            }
        };
        if as_time_passes {
            // The seed is asked first, and takes two seconds not to answer.
            let mut asked = 0;
            sources
                .choose_as_time_passes(
                    &tiers,
                    5,
                    100,
                    || {
                        asked += 1;
                        if asked > 1 {
                            now = start + Duration::from_secs(2);
                        }
                        now
                    },
                    probe,
                )
                .0
        } else {
            sources.choose(&tiers, 5, 100, start, probe).0
        }
    };
    assert_eq!(
        choose(Duration::from_secs(1), true),
        "source",
        "free after one second, and reached after two"
    );
    assert_eq!(
        choose(Duration::from_secs(2), true),
        "",
        "at the very moment its ten minutes end it is still set aside"
    );
    assert_eq!(
        choose(Duration::from_secs(2) - nanos(1), true),
        "source",
        "a nanosecond past its ten minutes"
    );
    assert_eq!(
        choose(Duration::from_secs(1), false),
        "",
        "by one moment for the whole choosing it would be passed over"
    );
}

#[test]
fn an_unsettled_download_is_asked_about_two_below_the_newest_block() {
    assert_eq!(height_to_settle_on(100, 50), 98);
    assert_eq!(height_to_settle_on(53, 50), 51);
    assert_eq!(
        height_to_settle_on(52, 50),
        52,
        "two below is where it began"
    );
    assert_eq!(height_to_settle_on(51, 50), 51);
    assert_eq!(height_to_settle_on(1, 0), 1);
}

// Go: `settleInitialDownload` sets `to` to the newest block and closes the
// download; `noteDownloadReplacedBlocks` notes a replacement only while
// the download is open; `setInitialDownload` clears that note.
#[test]
fn a_download_is_settled_at_the_newest_block_and_notes_replaced_blocks_only_while_open() {
    let download = Download::new();
    assert_eq!(download.begin(50, None), 50);
    assert_eq!(download.standing(), (true, 50, false));
    // Open: nothing above 50 is counted, wherever the newest block is.
    assert_eq!(download.counted_reorg_depth(400, 50), 0);
    assert_eq!(download.counted_reorg_depth(400, 40), 10);
    download.note_replaced_blocks();
    assert_eq!(download.standing(), (true, 50, true));

    assert!(download.settle(120), "it was open");
    assert!(!download.settle(125), "it is settled already");
    assert_eq!(download.standing(), (false, 50, true));
    // Settled at 125: the blocks from 50 to 125 stay uncounted, those
    // above are counted.
    assert_eq!(download.counted_reorg_depth(400, 50), 275);
    assert_eq!(download.counted_reorg_depth(400, 125), 275);
    assert_eq!(download.counted_reorg_depth(400, 130), 270);

    let settled = Download::new();
    settled.set(0, 0, false);
    settled.note_replaced_blocks();
    assert_eq!(
        settled.standing(),
        (false, 0, false),
        "a settled download noted a replacement"
    );
}

// ---------------------------------------------------------------------------
// What faults put in on purpose showed no test tried
// ---------------------------------------------------------------------------

// Go: `syncSourceTiers` leaves a seed out when
// `skipSeedOnThisMachine(endpoint) && strings.HasSuffix(endpoint, ":"+Params.syncPortText())`.
// A download address that is to be left out on this machine, but stands at
// another port, is kept. (The Go program's own answer to "is this to be
// left out" already goes by the port for this node's own address; it does
// not for the one host a Windows machine is told to pass over.)
#[test]
fn a_seed_to_be_left_out_on_this_machine_is_left_out_at_the_download_port_only() {
    let sources = Sources::new();
    let now = base();
    let seed_urls = vec![
        "http://198.51.100.8:28081".to_string(),
        "http://198.51.100.8:4000".to_string(),
        "http://198.51.100.9:28081".to_string(),
    ];
    let around = Around {
        seed_urls: &seed_urls,
        skip_on_this_machine: &|endpoint| endpoint.contains("198.51.100.8"),
        ..nothing_around(&[])
    };
    assert_eq!(
        sources.tiers(&around, now)[0],
        ["http://198.51.100.8:4000", "http://198.51.100.9:28081"]
    );
}

// Go: the first tier is `seeds` as it stands. Only the second and third are
// put through `onlyThoseThisNodeMayCall(notShutOut(...))`.
#[test]
fn the_seeds_and_the_nodes_an_owner_named_are_asked_whoever_is_shut_out() {
    let sources = Sources::new();
    let now = base();
    let operator = vec!["http://203.0.113.9:28081".to_string()];
    let seed_urls = vec!["http://198.51.100.7:28081".to_string()];
    let heard = vec![("203.0.113.40:28080".to_string(), now)];
    sources.note_delivered("http://203.0.113.30:28081", now);
    let around = Around {
        operator: &operator,
        seed_urls: &seed_urls,
        may_call: &|_| false,
        is_refused: &|_| true,
        ..nothing_around(&heard)
    };
    let tiers = sources.tiers(&around, now);
    assert_eq!(
        tiers[0],
        ["http://203.0.113.9:28081", "http://198.51.100.7:28081"]
    );
    assert!(tiers[1].is_empty() && tiers[2].is_empty(), "{tiers:?}");
}

// Go: `findCommonAncestor` takes two blocks for the same only
// `if local != "" && local == remote`. A height this node holds no block
// at is never one where the chains agree, whatever the other node says of
// it: an older node asked the old way may send a block with no identifier.
#[test]
fn a_height_this_node_holds_no_block_at_is_not_one_where_two_chains_agree() {
    let ours = |height: i64| -> String {
        if height <= 5 {
            format!("{height:064x}")
        } else {
            String::new()
        }
    };
    let theirs = |height: i64| -> Option<String> { Some(ours(height)) };
    assert_eq!(
        cvn_net::sync::find_common_ancestor(0, 9, ours, theirs),
        Some(5),
        "the two were found to agree above this node's newest block"
    );
}

// Go: `lowestReplaceableAncestor` returns 0 at once when the network has no
// limit (`ReorgLimitBlocks <= 0`).
#[test]
fn a_network_with_no_limit_lets_the_chains_part_at_any_height() {
    let download = Download::new();
    download.set(0, 0, false);
    assert_eq!(download.lowest_replaceable_ancestor(500, 0), 0);
    assert_eq!(download.lowest_replaceable_ancestor(500, -5), 0);
    assert_eq!(download.lowest_replaceable_ancestor(500, 100), 400);
}

// Go: `seedsThatHold` passes over a seed when `skipSeedOnThisMachine(seed)`:
// a node does not ask itself, and does not count itself.
#[test]
fn a_seed_that_is_this_node_itself_is_not_asked_and_not_counted() {
    let seeds = vec![
        "http://198.51.100.7:28081".to_string(),
        "http://198.51.100.8:28081".to_string(),
    ];
    let mut asked = Vec::new();
    let count = cvn_net::sync::seeds_that_hold(
        &seeds,
        5,
        "the-block",
        |seed| seed.contains("198.51.100.7"),
        |seed, _| {
            asked.push(seed.to_string());
            Some("the-block".to_string())
        },
    );
    assert_eq!(count, 1);
    assert_eq!(asked, ["http://198.51.100.8:28081"]);
}

// Go: `blocksForBatch` goes on while `len(blocks) < syncBatchMaxBlocks`
// (512), and stops at the first height it holds no block at.
#[test]
fn five_hundred_and_twelve_blocks_are_sent_in_one_answer_and_no_more() {
    let block_at = |height: i64| -> Option<cvn_core::wire::Block> {
        (0..600).contains(&height).then(|| cvn_core::wire::Block {
            height,
            hash: format!("{:064x}", height + 1),
            ..cvn_core::wire::Block::default()
        })
    };
    let sent = cvn_net::sync::blocks_for_batch(10, 599, usize::MAX, block_at, |_| 1);
    assert_eq!(sent.len(), 512);
    assert_eq!(
        (sent[0].height, sent[511].height),
        (10, 521),
        "the first 512 from where they were asked for"
    );
    // The newest block is said to be higher than the blocks held: it stops
    // where they do.
    let sent = cvn_net::sync::blocks_for_batch(590, 700, usize::MAX, block_at, |_| 1);
    assert_eq!(sent.len(), 10);
    // A block with no identifier is not one that is held.
    let no_identifier = |height: i64| {
        block_at(height).map(|mut block| {
            if height == 593 {
                block.hash.clear();
            }
            block
        })
    };
    let sent = cvn_net::sync::blocks_for_batch(590, 599, usize::MAX, no_identifier, |_| 1);
    assert_eq!(sent.len(), 3);
}

// Go: `requestSyncPassForBlock` returns when
// `now-last < int64(syncPassFromBlockInterval/time.Second)` (30), in whole
// seconds; and when a pass is running it notes the block as missed, having
// used the request up.
#[test]
fn a_block_that_fits_nowhere_starts_a_pass_once_in_thirty_seconds() {
    let requests = PassRequests::new();
    let now = 1_800_000_000;
    assert_eq!(SYNC_PASS_FROM_BLOCK_EVERY, 30);
    assert!(requests.request_for_block(now), "the first block");
    assert!(!requests.request_for_block(now), "a second at once");
    assert!(
        !requests.request_for_block(now + 29),
        "29 seconds on a pass was started again"
    );
    assert!(
        requests.request_for_block(now + 30),
        "30 seconds on no pass was started"
    );

    // While a pass runs: no pass is started, the block is noted as missed,
    // and the request is used up for the next thirty seconds.
    assert!(requests.begin_pass());
    assert!(!requests.begin_pass(), "two passes at once");
    assert!(!requests.has_missed());
    assert!(!requests.request_for_block(now + 60));
    assert!(requests.has_missed());
    requests.end_pass();
    assert!(!requests.request_for_block(now + 89));
    assert!(requests.request_for_block(now + 90));
}

// Go: `catchUpAfterMissedBlock` does nothing unless a block was missed and
// no pass runs; waits out `lastPassAfterMiss + missedBlockPassInterval`
// (3 seconds) when that is `> 0` away, one waiter at a time; and clears the
// note that a block was missed only when the pass for it starts.
#[test]
fn a_pass_for_a_missed_block_follows_at_once_and_the_next_three_seconds_later() {
    let requests = PassRequests::new();
    let second = 1_000_000_000i64;
    let now = 1_800_000_000 * second;
    let every = MISSED_BLOCK_PASS_EVERY.as_nanos() as i64;
    assert_eq!(every, 3 * second);

    assert_eq!(requests.after_missed_block(now), AfterMiss::Nothing);
    requests.note_missed();
    assert!(requests.begin_pass());
    assert_eq!(
        requests.after_missed_block(now),
        AfterMiss::Nothing,
        "a pass is running"
    );
    requests.end_pass();
    assert_eq!(requests.after_missed_block(now), AfterMiss::Start);
    assert!(
        !requests.has_missed(),
        "the note is cleared when the pass starts"
    );

    // Another block is missed a second later.
    requests.note_missed();
    assert_eq!(
        requests.after_missed_block(now + second),
        AfterMiss::Wait(Duration::from_secs(2))
    );
    assert!(requests.has_missed(), "the note stays while the pass waits");
    assert_eq!(
        requests.after_missed_block(now + second),
        AfterMiss::Nothing,
        "a second waiter was set"
    );
    requests.waited();
    assert_eq!(
        requests.after_missed_block(now + every - 1),
        AfterMiss::Wait(nanos(1)),
        "a nanosecond short of three seconds"
    );
    requests.waited();
    assert_eq!(
        requests.after_missed_block(now + every),
        AfterMiss::Start,
        "at three seconds exactly"
    );
    assert_eq!(requests.after_missed_block(now + every), AfterMiss::Nothing);
}

// ---------------------------------------------------------------------------
// What a reviewer found by reading
// ---------------------------------------------------------------------------

/// A web server on this machine that answers every request with the same
/// bytes and hangs up. It gives its address, and counts the requests.
fn raw_web_server(
    answer: &'static [u8],
) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address");
    let requests = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(count) if count > 2 => {}
                    _ => break,
                }
            }
            let mut stream = stream;
            let _ = stream.write_all(answer);
            let _ = stream.flush();
        }
    });
    (format!("http://{address}"), requests)
}

// An answer that sends the node elsewhere is not followed, and is no
// answer. (The Go program's library follows one; no Go node sends one. The
// library the Rust code uses, when it followed such an answer, could be
// brought to a sudden end by one whose body was cut short: this is that
// answer, as a reviewer worked it out from the library's source.)
#[test]
fn an_answer_that_sends_the_node_elsewhere_is_no_answer_and_ends_nothing() {
    let (url, requests) = raw_web_server(
        b"HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n",
    );
    let asked = std::thread::spawn(move || {
        let asks = cvn_net::asks::Asks::new();
        let asker = cvn_net::sync::Asker { asks: &asks };
        let mut counted = false;
        let status = asker.chain_status(&url, |_| counted = true);
        let hash = asker.block_hash(&url, 5);
        let (batch, answered) = asker.block_batch(&url, 5);
        (status, counted, hash, batch.len(), answered)
    })
    .join();
    let (status, counted, hash, blocks, answered) =
        asked.expect("the thread that asked came to a sudden end");
    assert_eq!(status, (0, None));
    assert!(!counted, "it was counted as an answer");
    assert_eq!(hash, None, "an identifier was made of it");
    assert_eq!((blocks, answered), (0, false));
    assert_eq!(
        requests.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "the node went where it was sent, or asked the older way"
    );
}

// Go: in `fetchBlockHash` the older way (`fetchBlockBatchChecked`) is asked
// whenever the small request did not end in "done" or in a status other
// than "not found": after "not found", as its comment says, and also after
// no answer at all (`err != nil`). That second is number 62 in `PARITY.md`,
// and is mended in the Rust program: a source that took the call and gave
// no answer is not asked the older way as well. One that answers "not
// found" still is.
#[test]
fn a_source_is_asked_for_a_block_the_older_way_only_after_it_answers_not_found() {
    let ask = |answer: &'static [u8]| {
        let (url, requests) = raw_web_server(answer);
        let asks = cvn_net::asks::Asks::new();
        let hash = cvn_net::sync::Asker { asks: &asks }.block_hash(&url, 5);
        (hash, requests.load(std::sync::atomic::Ordering::SeqCst))
    };
    // The far end takes the call, reads the request and hangs up.
    assert_eq!(
        ask(b""),
        (None, 1),
        "a source that gave no answer at all was asked the older way as well"
    );
    // "Not found" to both requests: the older way was asked, and its
    // answer was no answer either.
    assert_eq!(
        ask(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        (None, 2),
        "a source that answered \"not found\" is asked the older way"
    );
    // Any other status ends it, as in the Go program.
    assert_eq!(
        ask(
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
        (None, 1)
    );
}

// Go reads nothing of an answer that is not "done", and stops reading an
// answer about a chain or about one block at the end of its first record.
// A node that sends its record and then holds the line open is not waited
// on for the whole of the time a request may take.
#[test]
fn a_record_is_taken_when_it_has_come_without_waiting_for_the_line_to_close() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let url = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(count) if count > 2 => {}
                        _ => break,
                    }
                }
                let mut stream = stream;
                // No length is given, so the answer ends only when the line
                // is closed, and it is held open for ten seconds.
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\n\r\n{\"current_height\":7,\"total_work\":\"123\",\"hash\":\"abc\"}",
                );
                let _ = stream.flush();
                std::thread::sleep(Duration::from_secs(10));
            });
        }
    });
    let asks = cvn_net::asks::Asks::new();
    let asker = cvn_net::sync::Asker { asks: &asks };
    let began = Instant::now();
    let (height, work) = asker.chain_status(&url, |_| {});
    assert_eq!(
        (height, work.map(|work| work.to_string())),
        (7, Some("123".to_string()))
    );
    assert_eq!(asker.block_hash(&url, 5).as_deref(), Some("abc"));
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "two records that had come were waited on for {:?}",
        began.elapsed()
    );
}
