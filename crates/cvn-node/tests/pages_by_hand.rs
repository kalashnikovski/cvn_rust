//! What a node answers over HTTP, at each limit.
//!
//! These are not translated from Go tests, and not held to an answer of
//! the Go program. That program reads the machine's clock, so nothing can
//! be asked of it at an exact moment, and its web server's limits are tens
//! of seconds long. Here the clock is the test's and the limits are short.
//! Every figure and every comparison below was worked out by hand from the
//! Go code named beside it (`http_api.go`, `block_races.go`,
//! `database_core.go`, `sync_pass.go`), or from the Go library's web
//! server (`net/http`, `server.go`) where it says so, and not from the
//! Rust.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cvn_core::transfer::coin_key;
use cvn_node::balances::BALANCE_RECOUNT_INTERVAL_SECONDS;
use cvn_node::pages::{COIN_LISTS_AT_ONCE, Pages, explorer_page};
use cvn_node::races::{NOT_BEGUN_SINCE, RACE_HEIGHTS_REMEMBERED, Races, race_percent};
use cvn_node::web::{
    Body, BodyInMemory, Limits, NoPlace, Places, Request, Response, Site, http_date,
    request_from_bytes, serve,
};
use cvn_store::Table;

use common::{cvn, generate_key_pair, signed_test_transfer, test_address};
use node::{Mined, start_test_node, start_test_node_with};
use support::NOW;

fn pages_of(mined: &Mined) -> Pages {
    Pages::new(
        Arc::clone(&mined.node.keeper),
        Arc::new(Races::new()),
        Vec::new(),
        Box::new(|| None),
    )
}

/// Asks the first set of pages for a path, from an address.
fn get(pages: &Pages, remote: &str, target: &str) -> Response {
    let raw = format!("GET {target} HTTP/1.1\r\nHost: node.example\r\n\r\n");
    let request = request_from_bytes(raw.as_bytes(), remote).expect("a request");
    pages.answer(&request, &mut BodyInMemory(Vec::new()))
}

fn body(response: &Response) -> String {
    String::from_utf8(response.body.clone()).expect("an answer in letters")
}

fn header<'a>(response: &'a Response, name: &str) -> &'a str {
    std::str::from_utf8(response.header(name).unwrap_or_default()).unwrap()
}

const TOO_OFTEN: &str =
    "{\"error\":\"too many requests for coins from this address; try again in a few seconds\"}\n";
const BUSY: &str =
    "{\"error\":\"the node is busy listing coins for others; try again in a moment\"}\n";

/// "limiter = &TokenBucket{tokens: 10, maxTokens: 10, refillRate: 0.5}":
/// a caller may have ten lists of coins at once, and then one every two
/// seconds. The allowance is kept by `limitKey(host)`, under which an
/// IPv4 address is itself however it is written.
#[test]
fn a_caller_has_ten_coin_lists_at_once_and_then_one_every_two_seconds() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    for n in 1..=10 {
        let response = get(&pages, "198.51.100.7:5000", "/utxos?address=x");
        assert_eq!(
            (response.status, body(&response).as_str()),
            (200, "[]\n"),
            "list {n}"
        );
    }
    let refused = get(&pages, "198.51.100.7:5001", "/utxos?address=x");
    assert_eq!(refused.status, 429);
    assert_eq!(body(&refused), TOO_OFTEN);
    // Go: `http.Error` puts its own label, plain text, in place of the
    // page's, and says the label is not to be guessed at (number 73 in
    // `PARITY.md`). That is mended in the Rust program: the refusal is JSON
    // and is labelled JSON, as the page's other answers are.
    assert_eq!(header(&refused, "Content-Type"), "application/json");
    assert_eq!(refused.header("X-Content-Type-Options"), None);
    assert_eq!(header(&refused, "Access-Control-Allow-Origin"), "*");
    // The same address written as an IPv6 address has the same allowance.
    assert_eq!(
        get(&pages, "[::ffff:198.51.100.7]:9", "/utxos?address=x").status,
        429
    );
    // Another address has its own.
    assert_eq!(
        get(&pages, "198.51.100.8:5000", "/utxos?address=x").status,
        200
    );
    // A second and a half later three quarters of a list are allowed, and
    // half a second after that a whole one.
    mined.node.clock.move_on(Duration::from_millis(1500));
    assert_eq!(
        get(&pages, "198.51.100.7:5000", "/utxos?address=x").status,
        429
    );
    mined.node.clock.move_on(Duration::from_millis(600));
    assert_eq!(
        get(&pages, "198.51.100.7:5000", "/utxos?address=x").status,
        200
    );
    assert_eq!(
        get(&pages, "198.51.100.7:5000", "/utxos?address=x").status,
        429
    );
}

/// Go: `pruneNetworkTables` lets go of the allowance of every address not
/// heard from for half an hour, every ten minutes (the janitor's round in
/// the node). One heard from since is kept.
#[test]
fn a_callers_allowance_of_coin_lists_is_forgotten_after_half_an_hour_unused() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    assert_eq!(pages.allowances_kept(), 0);
    assert_eq!(
        get(&pages, "198.51.100.20:5000", "/utxos?address=x").status,
        200
    );
    assert_eq!(pages.allowances_kept(), 1);
    // Fresh: kept through a round of forgetting.
    pages.forget_idle_allowances();
    assert_eq!(pages.allowances_kept(), 1);
    // Another caller comes twenty minutes later.
    mined.node.clock.move_on(Duration::from_secs(20 * 60));
    assert_eq!(
        get(&pages, "198.51.100.21:5000", "/utxos?address=x").status,
        200
    );
    assert_eq!(pages.allowances_kept(), 2);
    // At twenty-nine minutes the first caller is not yet forgotten.
    mined.node.clock.move_on(Duration::from_secs(9 * 60));
    pages.forget_idle_allowances();
    assert_eq!(pages.allowances_kept(), 2);
    // Past half an hour it is, and the one heard from since is kept.
    mined.node.clock.move_on(Duration::from_secs(2 * 60));
    pages.forget_idle_allowances();
    assert_eq!(pages.allowances_kept(), 1);
    // Left alone another half hour, the second goes too.
    mined.node.clock.move_on(Duration::from_secs(31 * 60));
    pages.forget_idle_allowances();
    assert_eq!(pages.allowances_kept(), 0);
}

/// "case coinListsInProgress <- struct{}{}: ... default: http.Error(...,
/// http.StatusServiceUnavailable)": four lists of coins are made at once,
/// and a fifth caller is told the node is busy. The caller's allowance is
/// asked first, so being told the node is busy uses it up all the same.
#[test]
fn four_coin_lists_are_made_at_once_and_a_fifth_caller_is_told_the_node_is_busy() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    assert_eq!(COIN_LISTS_AT_ONCE, 4);
    let mut places: Vec<_> = (0..4)
        .map(|n| {
            pages
                .take_list_place()
                .unwrap_or_else(|| panic!("place {n}"))
        })
        .collect();
    assert!(pages.take_list_place().is_none(), "a fifth place");
    for n in 1..=10 {
        let busy = get(&pages, "198.51.100.7:5000", "/utxos?address=x");
        assert_eq!((busy.status, body(&busy).as_str()), (503, BUSY), "ask {n}");
        // Go: `http.Error` labels this plain text (number 73 in
        // `PARITY.md`). That is mended in the Rust program: it is labelled
        // JSON, which it is.
        assert_eq!(header(&busy, "Content-Type"), "application/json");
        assert_eq!(busy.header("X-Content-Type-Options"), None);
        assert_eq!(header(&busy, "Access-Control-Allow-Origin"), "*");
    }
    // Ten asks were all told the node is busy, and the eleventh that the
    // caller asks too often.
    assert_eq!(
        get(&pages, "198.51.100.7:5000", "/utxos?address=x").status,
        429
    );
    // With a place free again, another caller gets its list, and the
    // place it took is given back.
    places.pop();
    for _ in 0..3 {
        assert_eq!(
            get(&pages, "198.51.100.8:5000", "/utxos?address=x").status,
            200
        );
    }
    drop(places);
    assert!((0..4).all(|_| std::mem::ManuallyDrop::new(pages.take_list_place()).is_some()));
}

/// "if now-last < int64(balanceRecountInterval/time.Second) ... return
/// false": the balances are counted afresh for whoever asks for the page
/// of addresses at most once in ten seconds. Between two fresh counts a
/// block that holds only its reward is added to them
/// (`ApplyIncrementalDeltaCacheUpdate`), and a block that moves coins
/// brings a fresh count of its own (`len(block.Transactions) > 1`).
#[test]
fn the_balances_are_counted_afresh_for_a_caller_at_most_every_ten_seconds() {
    let mut mined = start_test_node("devnet");
    let (ada, ben) = (generate_key_pair(), generate_key_pair());
    let mut at = mined.network().genesis_timestamp + 100;
    let mut mine = |mined: &mut Mined, miner: &str, transfers: &[cvn_core::wire::Transaction]| {
        at += 45;
        mined.extend_test_chain(at, miner, transfers)
    };
    let adas = mine(&mut mined, &ada.address, &[]).transactions[0]
        .id
        .clone();
    let bens = mine(&mut mined, &ben.address, &[]).transactions[0]
        .id
        .clone();
    let pages = pages_of(&mined);
    let keeper = Arc::clone(&mined.node.keeper);
    let clock = Arc::clone(&mined.node.clock);
    assert_eq!(BALANCE_RECOUNT_INTERVAL_SECONDS, 10);
    let listed = |pages: &Pages| body(&get(pages, "203.0.113.5:1", "/addresses"));
    let both = format!("{{\"{}\":50,\"{}\":50}}\n", ada.address, ben.address);
    let both = if ada.address < ben.address {
        both
    } else {
        format!("{{\"{}\":50,\"{}\":50}}\n", ben.address, ada.address)
    };
    assert_eq!(listed(&pages), both, "the first look counts afresh");

    // Ada's coin is written over in the file, as if it were someone
    // else's. Nothing tells the balances.
    keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Coins,
                coin_key(&adas, 0).as_bytes(),
                Some(br#"{"amount":5000000000,"recipient":"someone else"}"#),
            )
        })
        .unwrap();
    assert_eq!(listed(&pages), both, "a second look at the same moment");
    clock.set_unix(NOW + 9);
    assert_eq!(listed(&pages), both, "nine seconds later");

    // A block with only its reward is added to what is counted, and what
    // was written over in the file is still not seen.
    let miner = test_address("miner");
    mine(&mut mined, &miner, &[]);
    let with_reward = listed(&pages);
    assert!(
        with_reward.contains(&format!("\"{miner}\":50")),
        "{with_reward}"
    );
    assert!(
        with_reward.contains(&format!("\"{}\":50", ada.address)),
        "{with_reward}"
    );
    assert!(!with_reward.contains("someone else"), "{with_reward}");

    clock.set_unix(NOW + 10);
    let fresh = listed(&pages);
    assert!(
        fresh.contains("\"someone else\":50"),
        "ten seconds later: {fresh}"
    );
    assert!(!fresh.contains(&ada.address), "{fresh}");

    // Written back, and not seen for ten seconds more, until a block that
    // moves coins is stored.
    keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Coins,
                coin_key(&adas, 0).as_bytes(),
                Some(
                    format!(r#"{{"amount":5000000000,"recipient":"{}"}}"#, ada.address).as_bytes(),
                ),
            )
        })
        .unwrap();
    clock.set_unix(NOW + 19);
    assert!(listed(&pages).contains("someone else"));
    let transfer = signed_test_transfer(mined.network(), &ben, &bens, cvn("49"));
    mine(&mut mined, &miner, &[transfer]);
    let after = listed(&pages);
    assert!(!after.contains("someone else"), "{after}");
    assert!(
        after.contains(&format!("\"{}\":50", ada.address)),
        "{after}"
    );
    assert!(after.contains(&format!("\"{miner}\":101")), "{after}");
}

/// "if balancesCountedThrough >= block.Index { return }": a fresh count
/// notes which block it reaches, and a block it has already counted is not
/// added a second time. Without it, a fresh count made between a block
/// being written and that block being added showed the miner 50 coins too
/// many.
#[test]
fn a_block_a_fresh_count_reached_is_not_added_again() {
    let mut mined = start_test_node("devnet");
    let miner = test_address("miner");
    let at = mined.network().genesis_timestamp + 145;
    let first = mined.extend_test_chain(at, &miner, &[]);
    let keeper = Arc::clone(&mined.node.keeper);
    let balances = &keeper.balances;
    assert_eq!(balances.of(&miner), Some(cvn("50")));
    assert_eq!(balances.counted_through(), 1);
    keeper.with_chain(|chain| balances.recount(chain));
    assert_eq!(balances.counted_through(), 1);
    balances.add_reward_block(&first);
    assert_eq!(
        balances.of(&miner),
        Some(cvn("50")),
        "block 1 was added twice"
    );
    // The block after it is added, though it is in no file: the balances
    // take a block that holds only its reward on trust.
    let mut second = first.clone();
    second.height = 2;
    balances.add_reward_block(&second);
    assert_eq!(balances.of(&miner), Some(cvn("100")));
    assert_eq!(balances.counted_through(), 2);
    // An address is looked up as it is written, and one nothing is
    // counted for is not there at all.
    assert_eq!(balances.of(&format!(" {miner}")), None);
    assert_eq!(balances.of("nobody"), None);
}

/// "if replacedExistingBlock || sweptCoins || len(block.Transactions) > 1
/// { RebuildStateBalanceCacheInternal() }": a block that takes the place of
/// the newest block was preceded by one that is counted in the balances
/// already, so the balances are counted afresh. Adding it would do
/// nothing, for its height is counted, and the block it replaced would
/// stay counted.
#[test]
fn a_block_that_takes_the_place_of_another_brings_a_fresh_count() {
    let mut mined = start_test_node("devnet");
    let at = mined.network().genesis_timestamp + 145;
    let (one, other) = (test_address("one miner"), test_address("another miner"));
    let first = mined.mine_test_block(at, &one, &[], 0);
    let second = mined.mine_test_block(at + 1, &other, &[], 0);
    let keeper = Arc::clone(&mined.node.keeper);
    // Whichever of the two the rules prefer takes the other's place. Both
    // orders are tried, so one of them is a block replaced.
    let mut replaced = 0;
    for (earlier, later) in [(&first, &second), (&second, &first)] {
        let _still = keeper.hold_still();
        keeper.roll_back_to(0);
        assert!(keeper.store(earlier));
        let stored = keeper.store(later);
        let newest = keeper.tip();
        let (kept, dropped) = if stored {
            (later, earlier)
        } else {
            (earlier, later)
        };
        assert_eq!(newest.hash, kept.hash);
        replaced += usize::from(stored);
        let miner_of =
            |block: &cvn_core::wire::Block| block.transactions[0].outputs[0].recipient.clone();
        assert_eq!(keeper.balances.of(&miner_of(kept)), Some(cvn("50")));
        assert_eq!(
            keeper.balances.of(&miner_of(dropped)),
            None,
            "the block that was replaced is still counted"
        );
    }
    assert_eq!(
        replaced, 1,
        "set-up: one order replaces a block and the other does not"
    );
}

/// "RebuildStateBalanceCacheInternal()" where the Go program opens its
/// file (`database_core.go`): a node that starts on a file that holds
/// blocks has its balances counted before anyone asks.
#[test]
fn the_balances_are_counted_when_a_file_is_opened() {
    use cvn_node::{Keeper, Others};
    struct Nobody;
    impl Others for Nobody {
        fn tiers(&self) -> Vec<Vec<String>> {
            Vec::new()
        }
        fn chain_status(&self, _: &str) -> (i64, Option<num_bigint::BigUint>) {
            (0, None)
        }
        fn block_hash(&self, _: &str, _: i64) -> Option<String> {
            None
        }
        fn block_batch(&self, _: &str, _: i64) -> (Vec<cvn_core::wire::Block>, bool) {
            (Vec::new(), false)
        }
    }
    let mut mined = start_test_node("devnet");
    let miner = test_address("miner");
    let at = mined.network().genesis_timestamp + 145;
    let blocks = [
        mined.extend_test_chain(at, &miner, &[]),
        mined.extend_test_chain(at + 45, &miner, &[]),
    ];
    // The same blocks in a file of their own, closed and opened again.
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("chain.redb");
    {
        let chain = cvn_store::StoredChain::open(&path, mined.network().clone()).unwrap();
        for block in &blocks {
            chain.store(block.clone(), &support::NoRandomX).unwrap();
        }
    }
    let chain = cvn_store::StoredChain::open(&path, mined.network().clone()).unwrap();
    let keeper = Keeper::new(
        chain,
        Box::new(support::NoRandomX),
        1,
        Arc::clone(&mined.node.clock) as Arc<dyn cvn_node::Clock>,
        Arc::new(Nobody),
        "cvn_devnet.db",
    );
    assert_eq!(keeper.balances.of(&miner), Some(cvn("100")));
    assert_eq!(keeper.balances.counted_through(), 2);
}

/// `racePercent`: "%.1f%%" of races in a hundred blocks, and "0%" of no
/// blocks.
#[test]
fn how_many_blocks_in_a_hundred_saw_a_race_is_written_to_one_decimal() {
    assert_eq!(race_percent(0, 0), "0%");
    assert_eq!(race_percent(3, 0), "0%");
    assert_eq!(race_percent(1, -4), "0%");
    assert_eq!(race_percent(0, 7), "0.0%");
    assert_eq!(race_percent(1, 3), "33.3%");
    assert_eq!(race_percent(2, 3), "66.7%");
    assert_eq!(race_percent(1, 8), "12.5%");
    assert_eq!(race_percent(1, 1), "100.0%");
    assert_eq!(race_percent(3, 100), "3.0%");
    assert_eq!(race_percent(1, 1000), "0.1%");
    assert_eq!(race_percent(1, 3000), "0.0%");
}

/// `noteBlockRace` and `blockRaceCount`: a race is counted once for a
/// height; the count starts where the node stood when it began, or at the
/// first race if nobody said where; the blocks it is out of are never
/// fewer than the races; and the owner is told the first sixteen letters
/// of each identifier.
#[test]
fn a_race_is_counted_once_for_a_height_out_of_the_blocks_since_the_count_began() {
    let races = Races::new();
    assert_eq!(races.count(500), (0, 0, NOT_BEGUN_SINCE));
    assert_eq!(NOT_BEGUN_SINCE, -62_135_596_800);
    // Nobody said where the count begins: it begins at the first race, at
    // the height the node then stood at.
    let said = races
        .note(
            98,
            100,
            "0123456789abcdefXXXX",
            "fedcba9876543210YYYY",
            7000,
        )
        .expect("the first race is told");
    assert_eq!(
        said,
        "\u{2694}\u{fe0f} [RACE] Height 98: two blocks competed. 0123456789abcdef was kept and fedcba9876543210 dropped. That is 1 of the 1 blocks since this node started (100.0%)."
    );
    assert_eq!(
        races.count(100),
        (1, 1, 7000),
        "no block since, and one race"
    );
    assert_eq!(races.count(104), (1, 4, 7000));
    assert_eq!(
        races.count(90),
        (1, 1, 7000),
        "a newest block below the start"
    );
    assert_eq!(
        races.note(98, 105, "a", "b", 7001),
        None,
        "the same height again"
    );
    let said = races
        .note(105, 108, "short", "", 7002)
        .expect("a second race");
    assert_eq!(
        said,
        "\u{2694}\u{fe0f} [RACE] Height 105: two blocks competed. short was kept and  dropped. That is 2 of the 8 blocks since this node started (25.0%)."
    );
    // Sixteen letters, not sixteen bytes.
    let said = races
        .note(106, 108, "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}", "x", 0)
        .unwrap();
    assert!(
        said.contains(". \u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9} was kept and x dropped."),
        "{said}"
    );
    // Beginning again forgets what was counted.
    races.begin(200, 9000);
    assert_eq!(races.count(200), (0, 0, 9000));
    assert_eq!(races.count(230), (0, 30, 9000));
    assert!(
        races.note(98, 230, "a", "b", 9001).is_some(),
        "forgotten with the rest"
    );
    assert_eq!(
        races.count(230),
        (1, 30, 9000),
        "counted from where it began"
    );
}

/// "if len(blockRaces.heights) >= raceHeightsRemembered { blockRaces.
/// heights = make(map[int64]bool) }": 4,096 heights are remembered. The
/// race after that empties the memory, and a height from before it is
/// then counted as new.
#[test]
fn the_heights_of_races_are_remembered_up_to_4096_and_then_forgotten() {
    let races = Races::new();
    races.begin(0, 1);
    assert_eq!(RACE_HEIGHTS_REMEMBERED, 4096);
    for height in 1..=4096 {
        assert!(races.note(height, 5000, "a", "b", 2).is_some());
    }
    assert!(
        races.note(1, 5000, "a", "b", 2).is_none(),
        "still remembered"
    );
    assert!(
        races.note(4096, 5000, "a", "b", 2).is_none(),
        "still remembered"
    );
    assert_eq!(races.count(5000).0, 4096);
    // The 4,097th height: the memory is emptied before it is noted.
    assert!(races.note(4097, 5000, "a", "b", 2).is_some());
    assert!(races.note(4097, 5000, "a", "b", 2).is_none());
    assert!(
        races.note(1, 5000, "a", "b", 2).is_some(),
        "height 1 is new again"
    );
    assert_eq!(races.count(5000).0, 4098);
}

/// The block explorer's page is looked for in the folder the node was
/// started in and then beside the program (`explorerPage`). A test's
/// program is in a folder of its own, and the folder it is started in
/// holds no such page.
#[test]
fn the_explorer_page_is_read_from_beside_the_program() {
    assert!(
        !std::path::Path::new("explorer.html").exists(),
        "set-up: the folder the tests run in holds a page of its own"
    );
    let beside = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("explorer.html");
    let _ = std::fs::remove_file(&beside);
    assert_eq!(explorer_page(), None);
    std::fs::write(&beside, b"<p>the page</p>").unwrap();
    let read = explorer_page();
    std::fs::remove_file(&beside).unwrap();
    assert_eq!(read.as_deref(), Some(&b"<p>the page</p>"[..]));
}

/// A file of the repository, from its top folder.
fn of_the_repository(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} is not in the repository: {error}", path.display()));
    // A working copy on Windows may hold the lines as Windows ends them.
    text.replace("\r\n", "\n")
}

/// The paths the explorer's page asks its node for.
fn asked_by_the_explorer(page: &str) -> Vec<String> {
    let mut paths: Vec<String> = page
        .split("getJSON(\"")
        .skip(1)
        .map(|rest| {
            let end = rest.find(['"', '?']).expect("the end of a path");
            rest[..end].to_string()
        })
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// The explorer's page is in the repository, so that a package can hold it
/// beside the program. It is the Go program's page as its repository holds
/// it and as the seeds served it on 12 December 2026, and it is changed
/// here on purpose or not at all.
#[test]
fn the_explorers_page_is_in_the_repository_and_is_the_go_programs() {
    let page = of_the_repository("explorer.html");
    assert_eq!(page.len(), 9922);
    assert_eq!(
        cvn_core::hash::sha256_hex(page.as_bytes()),
        "d42398296adff0c2109fad93b82eba88fa35d0a3fe9917c643797eb0e1ffddff"
    );
    // It loads nothing from anywhere but the node that serves it.
    assert!(!page.contains("src=\"http"));
    assert!(!page.contains("href=\"http"));
}

/// Everything the page shows it asks of the node that serves it, and the
/// node answers each of those paths.
#[test]
fn every_page_the_explorer_asks_for_is_one_the_node_answers() {
    let asked = asked_by_the_explorer(&of_the_repository("explorer.html"));
    assert_eq!(
        asked,
        ["/addresses", "/audit", "/block", "/blocks/batch", "/utxos"]
    );
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    let nowhere = get(&pages, "203.0.113.9:4000", "/no/such/page").status;
    assert_eq!(nowhere, 404);
    let address = test_address("someone");
    for path in asked {
        let target = match path.as_str() {
            "/audit" | "/utxos" => format!("{path}?address={address}"),
            "/blocks/batch" => format!("{path}?start=0"),
            _ => path.clone(),
        };
        assert_eq!(
            get(&pages, "203.0.113.9:4000", &target).status,
            200,
            "{target}"
        );
    }
}

/// Every line of the release's workflow that puts the program into a
/// package puts the explorer's page beside it: the node looks for the page
/// there. (A seed moved to release candidate 16 showed one line with its
/// height, because the package did not hold the page.)
#[test]
fn every_package_of_a_release_holds_the_explorers_page_beside_the_program() {
    let workflow = of_the_repository(".github/workflows/release.yml");
    let into_a_package: Vec<&str> = workflow
        .lines()
        .filter(|line| line.contains("target/release/cvn_miner") && line.contains("package/"))
        .collect();
    // One line for Windows, and one for the two Linux packages.
    assert_eq!(into_a_package.len(), 2, "{into_a_package:?}");
    for line in into_a_package {
        assert!(line.contains(" explorer.html"), "{line}");
    }
}

// ---------------------------------------------------------------------------
// The web server's limits
// ---------------------------------------------------------------------------

/// A page that gives back what it was handed, or says that nothing could
/// be read.
struct GivesBack;

impl Site for GivesBack {
    fn answer(&self, request: &Request, body: &mut dyn Body) -> Response {
        let mut response = Response::new(200);
        if request.method == "POST" {
            match body.read_all(1 << 20) {
                Some(bytes) => response.body = bytes,
                None => {
                    response.status = 400;
                    response.body = b"unread".to_vec();
                }
            }
        } else {
            response.body = b"here".to_vec();
        }
        response
    }
}

fn short_limits() -> Limits {
    Limits {
        header_time: Duration::from_millis(400),
        request_time: Duration::from_millis(900),
        write_time: Duration::from_secs(5),
        idle_time: Duration::from_millis(600),
        ..Limits::default()
    }
}

fn connect(address: SocketAddr) -> TcpStream {
    let stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(5)).expect("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
}

/// Reads until the server hangs up, and says what came and how long it
/// took.
fn until_hung_up(stream: &mut TcpStream) -> (String, Duration) {
    let began = Instant::now();
    let mut came = Vec::new();
    stream
        .read_to_end(&mut came)
        .expect("the server hangs up before the test gives up");
    (String::from_utf8_lossy(&came).into_owned(), began.elapsed())
}

/// Reads one answer whose length is said, and gives its body.
fn one_answer(stream: &mut TcpStream) -> String {
    let mut came = Vec::new();
    let mut byte = [0u8; 1];
    while !came.ends_with(b"\r\n\r\n") {
        assert_eq!(
            stream.read(&mut byte).expect("an answer"),
            1,
            "the server hung up"
        );
        came.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&came).into_owned();
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .expect("a length")
        .parse()
        .unwrap();
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).unwrap();
    String::from_utf8_lossy(&body).into_owned()
}

const ASK: &[u8] = b"GET /x HTTP/1.1\r\nHost: node.example\r\n\r\n";

/// `ReadHeaderTimeout`: a caller that begins a request and does not finish
/// its lines in time is hung up on, and nothing is said to it (the Go
/// server's `isCommonNetReadError`: a read that ran out of time gets no
/// reply).
#[test]
fn a_caller_that_does_not_finish_its_request_in_time_is_hung_up_on_without_a_word() {
    // The time for the lines is the shorter by far here, so that a server
    // which gave them as long as a whole request would be seen to.
    let limits = Limits {
        request_time: Duration::from_secs(8),
        ..short_limits()
    };
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), limits).unwrap();
    for begun in [
        &b""[..],
        b"GET /x HT",
        b"GET /x HTTP/1.1\r\nHost: node.example\r\n",
    ] {
        let mut stream = connect(serving.address());
        stream.write_all(begun).unwrap();
        let (came, took) = until_hung_up(&mut stream);
        assert_eq!(came, "", "after {:?}", String::from_utf8_lossy(begun));
        assert!(
            took >= Duration::from_millis(350) && took < Duration::from_millis(3000),
            "hung up after {took:?}"
        );
    }
}

/// `ReadTimeout`: the whole request must arrive in time, body and all. A
/// page that waits for a body that stops coming is told it could not be
/// read, says so, and the connection ends ("Some other kind of error
/// occurred, like a read timeout ... whatever remains on the wire must not
/// be parsed as another HTTP request": `closeAfterReply`).
#[test]
fn a_body_that_stops_coming_ends_the_request_and_the_connection() {
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), short_limits()).unwrap();
    let mut stream = connect(serving.address());
    stream
        .write_all(b"POST /x HTTP/1.1\r\nHost: node.example\r\nContent-Length: 10\r\n\r\nhalf")
        .unwrap();
    let (came, took) = until_hung_up(&mut stream);
    assert!(came.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{came}");
    assert!(came.contains("\r\nConnection: close\r\n"), "{came}");
    assert!(came.ends_with("\r\n\r\nunread"), "{came}");
    assert!(
        took >= Duration::from_millis(800) && took < Duration::from_millis(4000),
        "answered after {took:?}"
    );
    // A body that comes whole is given back, and the connection is kept.
    let mut stream = connect(serving.address());
    stream
        .write_all(b"POST /x HTTP/1.1\r\nHost: node.example\r\nContent-Length: 5\r\n\r\nwhole")
        .unwrap();
    assert_eq!(one_answer(&mut stream), "whole");
    stream.write_all(ASK).unwrap();
    assert_eq!(one_answer(&mut stream), "here");
}

/// `IdleTimeout`, and "if _, err := c.bufr.Peek(4); err != nil { return }":
/// a connection that is kept may stay idle so long and no longer; a
/// request that begins in that time is answered; and the wait for the
/// next request ends only when four bytes of it have come, so that three
/// bytes and silence are hung up on at the same moment, without a word.
#[test]
fn a_kept_connection_is_hung_up_on_when_nothing_is_asked_for_too_long() {
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), short_limits()).unwrap();
    for then in [&b""[..], b"GET"] {
        let mut stream = connect(serving.address());
        stream.write_all(ASK).unwrap();
        assert_eq!(one_answer(&mut stream), "here");
        // Asked again within the time.
        std::thread::sleep(Duration::from_millis(300));
        stream.write_all(ASK).unwrap();
        assert_eq!(one_answer(&mut stream), "here");
        stream.write_all(then).unwrap();
        let (came, took) = until_hung_up(&mut stream);
        assert_eq!(came, "", "after {:?}", String::from_utf8_lossy(then));
        assert!(
            took >= Duration::from_millis(550) && took < Duration::from_millis(3000),
            "hung up after {took:?}"
        );
    }
    // Four bytes end the wait: the time for the lines of a request runs
    // from then, and is the shorter of the two.
    let mut stream = connect(serving.address());
    stream.write_all(ASK).unwrap();
    assert_eq!(one_answer(&mut stream), "here");
    std::thread::sleep(Duration::from_millis(400));
    stream.write_all(b"GET ").unwrap();
    let (came, took) = until_hung_up(&mut stream);
    assert_eq!(came, "");
    assert!(
        took >= Duration::from_millis(350) && took < Duration::from_millis(3000),
        "hung up after {took:?}"
    );
}

/// The `Date` header: the moment of the answer, in the one form the Go
/// library writes ("Mon, 02 Jan 2006 15:04:05 GMT").
#[test]
fn the_date_of_an_answer_is_written_as_the_go_library_writes_it() {
    let at = |seconds: u64| http_date(UNIX_EPOCH + Duration::from_secs(seconds));
    assert_eq!(at(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(at(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    assert_eq!(at(951_868_799), "Tue, 29 Feb 2000 23:59:59 GMT");
    assert_eq!(at(951_868_800), "Wed, 01 Mar 2000 00:00:00 GMT");
    assert_eq!(at(1_794_614_400), "Sat, 14 Nov 2026 00:00:00 GMT");
    assert_eq!(at(4_102_444_799), "Thu, 31 Dec 2099 23:59:59 GMT");
    assert_eq!(at(4_107_542_400), "Mon, 01 Mar 2100 00:00:00 GMT");
    assert_eq!(at(1_709_251_199), "Thu, 29 Feb 2024 23:59:59 GMT");

    // And an answer bears the moment it was given.
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), Limits::default()).unwrap();
    let before = SystemTime::now();
    let mut stream = connect(serving.address());
    stream
        .write_all(b"GET /x HTTP/1.1\r\nHost: node.example\r\nConnection: close\r\n\r\n")
        .unwrap();
    let (came, _) = until_hung_up(&mut stream);
    let date = came
        .lines()
        .find_map(|line| line.strip_prefix("Date: "))
        .expect("a date");
    let near: Vec<String> = (0..=5)
        .map(|later| http_date(before + Duration::from_secs(later)))
        .collect();
    assert!(
        near.iter().any(|moment| moment == date),
        "{date} is not near {near:?}"
    );
}

/// A body sent in pieces need not arrive with the lines before it, nor
/// all at once. (A reader of this code found that it brought the
/// connection down when a piece's size came in a later packet than the
/// head: the server looked for the line where it had been before more
/// was read.)
#[test]
fn a_body_in_pieces_that_arrives_after_its_head_is_read() {
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), Limits::default()).unwrap();
    let pause = || std::thread::sleep(Duration::from_millis(120));
    let mut stream = connect(serving.address());
    stream
        .write_all(b"POST /x HTTP/1.1\r\nHost: node.example\r\nTransfer-Encoding: chunked\r\n\r\n")
        .unwrap();
    pause();
    stream.write_all(b"5\r\nwho").unwrap();
    pause();
    stream.write_all(b"le\r\n3").unwrap();
    pause();
    stream.write_all(b"\r\n as\r\n0\r\n").unwrap();
    pause();
    stream.write_all(b"\r\n").unwrap();
    assert_eq!(one_answer(&mut stream), "whole as");
    // The connection is kept, and a second body in pieces is read as well.
    stream
        .write_all(b"POST /x HTTP/1.1\r\nHost: node.example\r\nTransfer-Encoding: chunked\r\n\r\n")
        .unwrap();
    pause();
    stream.write_all(b"2\r\nok\r\n0\r\n\r\n").unwrap();
    assert_eq!(one_answer(&mut stream), "ok");

    // A caller that asks whether to go on sends nothing until it is told.
    stream
        .write_all(
            b"POST /x HTTP/1.1\r\nHost: node.example\r\nExpect: 100-continue\r\nTransfer-Encoding: chunked\r\n\r\n",
        )
        .unwrap();
    let mut told = [0u8; 25];
    stream.read_exact(&mut told).unwrap();
    assert_eq!(&told, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream.write_all(b"4\r\nsent\r\n0\r\n\r\n").unwrap();
    assert_eq!(one_answer(&mut stream), "sent");
}

/// The Go library reads a request a line at a time and says what is wrong
/// with a line when it has read it. A caller that sent a bad first line
/// and is still on the line is told at once, not when it has sent the
/// rest or run out of time.
#[test]
fn what_is_wrong_with_a_request_is_said_as_soon_as_it_is_met() {
    let limits = Limits {
        header_time: Duration::from_secs(8),
        ..Limits::default()
    };
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), limits).unwrap();
    for begun in [
        &b"GET /x\r\n"[..],
        b"G(T /x HTTP/1.1\r\n",
        b"GET /x HTTP/1.x\r\n",
        b"GET /%zz HTTP/1.1\r\n",
        b"GET /x HTTP/1.1\r\nHost: node.example\r\nno colon here\r\n",
        b"GET /x HTTP/1.1\r\n leading: blank\r\n",
    ] {
        let mut stream = connect(serving.address());
        stream.write_all(begun).unwrap();
        let (came, took) = until_hung_up(&mut stream);
        assert!(
            came.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "after {:?}: {came:?}",
            String::from_utf8_lossy(begun)
        );
        assert!(
            took < Duration::from_secs(4),
            "after {:?} the caller was told only after {took:?}",
            String::from_utf8_lossy(begun)
        );
    }
}

/// A page whose answer is ninety-six megabytes long: more than a
/// connection will hold on its way to a caller that is not taking it.
struct Long;

const LONG: usize = 96 << 20;

impl Site for Long {
    fn answer(&self, _request: &Request, _body: &mut dyn Body) -> Response {
        let mut response = Response::new(200);
        response.body = vec![b'x'; LONG];
        response
    }
}

/// `WriteTimeout`: an answer may take so long to be sent and no longer,
/// all of it together. A caller that does not take its answer in that
/// time is hung up on. (The Go library sets one moment by which the whole
/// answer must be gone, "c.rwc.SetWriteDeadline(time.Now().Add(d))". A
/// limit on each write by itself would let a caller hold a connection for
/// as long as it kept taking a few bytes.)
#[test]
fn a_caller_that_does_not_take_its_answer_in_time_is_hung_up_on() {
    let limits = Limits {
        write_time: Duration::from_millis(500),
        ..Limits::default()
    };
    let serving = serve("127.0.0.1:0", Arc::new(Long), limits).unwrap();
    let mut stream = connect(serving.address());
    stream.write_all(ASK).unwrap();
    // The caller takes nothing for three times as long as an answer may
    // take, and then a little at a time, which a limit on each write by
    // itself would let it do for ever.
    std::thread::sleep(Duration::from_millis(1500));
    let mut taken = 0usize;
    let mut piece = [0u8; 64 * 1024];
    loop {
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => break,
            Ok(got) => taken += got,
        }
    }
    assert!(taken < LONG, "the whole answer was sent: {taken} bytes");
}

// ---------------------------------------------------------------------------
// What the tests above let through
//
// Small faults were put into the code one at a time, and each of the tests
// below was written for one that nothing noticed.
// ---------------------------------------------------------------------------

/// A page whose answer is longer than is sent with its length (2,048 bytes),
/// and which reads no body.
struct LongerThanItsLength;

impl Site for LongerThanItsLength {
    fn answer(&self, _request: &Request, _body: &mut dyn Body) -> Response {
        let mut response = Response::new(200);
        response.body = vec![b'x'; 3000];
        response
    }
}

/// Reads one answer whose length is said, and gives its head and its body.
fn head_and_body(stream: &mut TcpStream) -> (String, String) {
    let mut came = Vec::new();
    let mut byte = [0u8; 1];
    while !came.ends_with(b"\r\n\r\n") {
        assert_eq!(
            stream.read(&mut byte).expect("an answer"),
            1,
            "the server hung up"
        );
        came.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&came).into_owned();
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .expect("a length")
        .parse()
        .unwrap();
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).unwrap();
    (head, String::from_utf8_lossy(&body).into_owned())
}

/// `chunkWriter.writeHeader` (`net/http`, `server.go`): "if w.wants10KeepAlive
/// && (isHEAD || hasCL || !bodyAllowedForStatus(w.status)) { ...keep-alive
/// } else if !w.req.ProtoAtLeast(1, 1) || w.wantsClose { w.closeAfterReply =
/// true }", and then "if w.req.ContentLength != 0 && w.reqBody != nil &&
/// !w.closeAfterReply" the rest of the request's body is read off. An old
/// caller that asked to be kept on the line is kept only if the answer says
/// its length. One whose answer does not (and an old caller knows no pieces)
/// is hung up on, and so the body it sent and nobody read is not waited
/// for: the answer comes at once, though the caller said it would send ten
/// bytes and sent four.
#[test]
fn an_old_caller_that_asked_to_be_kept_is_not_kept_for_an_answer_with_no_length() {
    let limits = Limits {
        request_time: Duration::from_secs(4),
        ..short_limits()
    };
    let serving = serve("127.0.0.1:0", Arc::new(LongerThanItsLength), limits).unwrap();
    let mut stream = connect(serving.address());
    stream
        .write_all(b"POST /x HTTP/1.0\r\nConnection: keep-alive\r\nContent-Length: 10\r\n\r\nhalf")
        .unwrap();
    let began = Instant::now();
    let mut first = [0u8; 1];
    stream.read_exact(&mut first).unwrap();
    let after = began.elapsed();
    assert!(
        after < Duration::from_millis(2000),
        "the answer came after {after:?}: the server waited for a body nobody wanted"
    );
    let (rest, _) = until_hung_up(&mut stream);
    let came = format!("{}{rest}", char::from(first[0]));
    assert!(came.starts_with("HTTP/1.0 200 OK\r\n"), "{came:.80}");
    assert!(!came.contains("Connection:"), "{came:.200}");
    assert!(!came.contains("Content-Length:"), "{came:.200}");
    assert!(came.ends_with(&"x".repeat(3000)));
}

/// The same caller, with an answer that says its length, is kept on the line:
/// the answer says so ("Connection: keep-alive") and the next request on the
/// connection is answered. One that did not ask to be kept is not, and is
/// told nothing of it.
#[test]
fn an_old_caller_that_asked_to_be_kept_is_kept_for_an_answer_with_its_length() {
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), short_limits()).unwrap();
    let mut stream = connect(serving.address());
    let ask = b"GET /x HTTP/1.0\r\nConnection: keep-alive\r\n\r\n";
    stream.write_all(ask).unwrap();
    let (head, body) = head_and_body(&mut stream);
    assert!(head.starts_with("HTTP/1.0 200 OK\r\n"), "{head}");
    assert!(head.contains("\r\nConnection: keep-alive\r\n"), "{head}");
    assert_eq!(body, "here");
    stream.write_all(ask).unwrap();
    assert_eq!(head_and_body(&mut stream).1, "here");

    let mut stream = connect(serving.address());
    stream.write_all(b"GET /x HTTP/1.0\r\n\r\n").unwrap();
    let (came, _) = until_hung_up(&mut stream);
    assert!(came.starts_with("HTTP/1.0 200 OK\r\n"), "{came}");
    assert!(!came.contains("Connection:"), "{came}");
    assert!(came.ends_with("\r\n\r\nhere"), "{came}");
}

/// `net/url`, `unescape`: "case '+': hasPlus = mode == encodeQueryComponent".
/// A plus is a space only in a question. In a path, and in the host of a
/// whole address, it is a plus, however it came; a plus written as `%2B` is
/// a plus anywhere.
#[test]
fn a_plus_is_a_space_only_in_a_question() {
    use cvn_node::urls::parse_request_address;
    let address = parse_request_address(b"/a+b%2Bc?q=d+e&f%2Bg=h+i%2Bj").expect("an address");
    assert_eq!(address.path, b"/a+b+c");
    assert_eq!(address.query_value(b"q"), b"d e");
    assert_eq!(address.query_value(b"f+g"), b"h i+j");
    let address = parse_request_address(b"http://a+b/x+y").expect("an address");
    assert_eq!(address.host, "a+b");
    assert_eq!(address.path, b"/x+y");
    // The path a request is asked for is the path as it is, so that a plus
    // does not open the page that a space would.
    let request = request_from_bytes(
        b"GET /tip+ HTTP/1.1\r\nHost: node.example\r\n\r\n",
        "203.0.113.5:1",
    )
    .expect("a request");
    assert_eq!(request.address.path, b"/tip+");
}

/// `readRequest` (`net/http`, `server.go`): only a read that ended with "EOF"
/// itself, or ran out of time, is hung up on in silence
/// (`isCommonNetReadError`). A caller that hangs up in the middle of the
/// lines of its request, after some lines and before the empty one, ends
/// them with "unexpected EOF", and is told it asked badly.
#[test]
fn a_caller_that_ends_its_request_among_the_header_lines_is_told_it_asked_badly() {
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), short_limits()).unwrap();
    let mut stream = connect(serving.address());
    stream
        .write_all(b"GET /x HTTP/1.1\r\nHost: node.example\r\n")
        .unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let (came, _) = until_hung_up(&mut stream);
    assert!(came.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{came:?}");
}

// ---------------------------------------------------------------------------
// The Go program's oddities that are mended here
// ---------------------------------------------------------------------------
//
// The numbers are those of `PARITY.md`. What the Go program does is worked
// out from the Go code named, and what the Rust program does from the mend.

/// Asks the first set of pages for a path in a way of the caller's
/// choosing.
fn ask(pages: &Pages, remote: &str, method: &str, target: &str) -> Response {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: node.example\r\n\r\n");
    let request = request_from_bytes(raw.as_bytes(), remote).expect("a request");
    pages.answer(&request, &mut BodyInMemory(Vec::new()))
}

/// Writes a coin straight into the file, as no block could make it.
fn write_coin(mined: &Mined, key: &str, record: &str) {
    mined
        .node
        .keeper
        .with_file(|chain| chain.raw_set(Table::Coins, key.as_bytes(), Some(record.as_bytes())))
        .expect("a coin written into the file");
}

fn count_afresh(mined: &Mined) {
    let keeper = &mined.node.keeper;
    keeper.with_chain(|chain| keeper.balances.recount(chain));
}

fn balance_page(units: i64, shown: &str, address: &str, there: bool) -> String {
    format!(
        "{{\"account_status\":\"VALIDATED_ON_CHAIN\",\"address\":\"{address}\",\"balance\":{shown},\"balance_units\":{units},\"exists\":{there}}}\n"
    )
}

/// Number 70. Go: `UnitsAmount.UnmarshalJSON` reads an amount that is not
/// plain digits within range without an error, as nought, so
/// `RebuildStateBalanceCacheInternal` adds nought to the address's balance
/// and the address is in `StateBalanceCache`: "there", holding nothing. The
/// Rust program passes such a coin over, as both pass over a record that
/// is no record at all.
#[test]
fn a_coin_whose_amount_no_node_writes_is_passed_over_for_the_balances() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    // The most there can be is 2,100,000,000 CVN of 100,000,000 units.
    write_coin(
        &mined,
        "TXA_0",
        r#"{"amount":-5,"recipient":"below nought"}"#,
    );
    write_coin(
        &mined,
        "TXB_0",
        r#"{"amount":1.5,"recipient":"a fraction"}"#,
    );
    write_coin(
        &mined,
        "TXC_0",
        r#"{"amount":"20000","recipient":"in quotes"}"#,
    );
    write_coin(
        &mined,
        "TXD_0",
        r#"{"amount":210000000000000001,"recipient":"past the most"}"#,
    );
    write_coin(
        &mined,
        "TXE_0",
        r#"{"amount":210000000000000000,"recipient":"the most"}"#,
    );
    // One address with a coin of 700 units, and a coin that is passed over
    // with 40 units set aside on it.
    write_coin(
        &mined,
        "TXF_0",
        r#"{"amount":700,"recipient":"one good coin"}"#,
    );
    write_coin(
        &mined,
        "TXF_1",
        r#"{"amount":-1,"held":40,"recipient":"one good coin"}"#,
    );
    // A coin of nought with 50 units set aside is what a sweep leaves of a
    // small coin: a node writes it so, and it is counted.
    write_coin(
        &mined,
        "TXG_0",
        r#"{"amount":0,"held":50,"recipient":"all set aside"}"#,
    );
    write_coin(&mined, "TXH_0", "not a record");
    count_afresh(&mined);
    let balances = &mined.node.keeper.balances;
    for nobody in ["below nought", "a fraction", "in quotes", "past the most"] {
        assert_eq!(balances.of(nobody), None, "{nobody}");
        let page = get(
            &pages,
            "203.0.113.5:1",
            &format!("/audit?address={}", nobody.replace(' ', "+")),
        );
        assert_eq!(body(&page), balance_page(0, "0", nobody, false));
    }
    assert_eq!(balances.of("the most"), Some(210_000_000_000_000_000));
    assert_eq!(balances.of("one good coin"), Some(700));
    assert_eq!(balances.of("all set aside"), Some(50));
    // What is set aside is counted on the coins that are counted: 50, and
    // not the 40 on the coin passed over.
    assert_eq!(balances.set_aside(), 50);
    assert_eq!(
        body(&get(
            &pages,
            "203.0.113.5:1",
            "/audit?address=one+good+coin"
        )),
        balance_page(700, "0.000007", "one good coin", true)
    );
    // None of the four is listed as holding something either, which was so
    // before the mend too: a balance of nought is not listed.
    let listed = body(&get(&pages, "203.0.113.5:1", "/addresses"));
    assert_eq!(
        listed,
        "{\"all set aside\":5e-7,\"one good coin\":0.000007,\"the most\":2100000000}\n"
    );
}

/// Number 71. Go: `/audit` reads `StateBalanceCache[targetAddress]` with
/// the address as it was asked, while `RebuildStateBalanceCacheInternal`
/// keeps every balance under `strings.TrimSpace(utxo.Recipient)` and
/// `ListSpendableCoins` compares with `strings.TrimSpace(address)`. So an
/// address asked with a space after it is "not there", though its coins are
/// listed. The Rust program takes the spaces off for the balance too.
#[test]
fn the_balance_of_an_address_is_found_with_spaces_round_it_as_its_coins_are() {
    let mut mined = start_test_node("devnet");
    let miner = test_address("miner");
    let at = mined.network().genesis_timestamp + 145;
    mined.extend_test_chain(at, &miner, &[]);
    let pages = pages_of(&mined);
    // A space before the address and one after it, each written its own
    // way. The answer names the address as it was asked.
    let asked = format!("%20{miner}+");
    assert_eq!(
        body(&get(
            &pages,
            "203.0.113.5:1",
            &format!("/audit?address={asked}")
        )),
        balance_page(5_000_000_000, "50", &format!(" {miner} "), true)
    );
    // The same address written so has its coin listed, before and after
    // the mend.
    let coins = body(&get(
        &pages,
        "203.0.113.5:1",
        &format!("/utxos?address={asked}"),
    ));
    assert!(coins.contains("\"amount\":5000000000"), "{coins}");
    // Written without spaces it is found as it always was, and an address
    // that holds nothing is not there with or without them.
    assert_eq!(
        body(&get(
            &pages,
            "203.0.113.5:1",
            &format!("/audit?address={miner}")
        )),
        balance_page(5_000_000_000, "50", &miner, true)
    );
    assert_eq!(
        body(&get(&pages, "203.0.113.5:1", "/audit?address=+nobody+")),
        balance_page(0, "0", " nobody ", false)
    );
}

/// Number 75. Go: `RebuildStateBalanceCacheInternal` keeps the balance of a
/// coin whose recipient is empty under the empty name, and `/addresses`
/// lists every name that holds more than nought. The Rust program passes
/// such a coin over: it is nobody's.
#[test]
fn a_coin_with_no_address_is_nobodys_and_is_not_listed() {
    let mut mined = start_test_node("devnet");
    let miner = test_address("miner");
    let at = mined.network().genesis_timestamp + 145;
    mined.extend_test_chain(at, &miner, &[]);
    let pages = pages_of(&mined);
    write_coin(&mined, "TXA_0", r#"{"amount":7,"recipient":""}"#);
    // Spaces alone are no address either, once they are taken off.
    write_coin(
        &mined,
        "TXB_0",
        r#"{"amount":9,"held":3,"recipient":"   "}"#,
    );
    assert_eq!(
        body(&get(&pages, "203.0.113.5:1", "/addresses")),
        format!("{{\"{miner}\":50}}\n"),
        "the first look counts afresh"
    );
    let balances = &mined.node.keeper.balances;
    assert_eq!(balances.of(""), None);
    assert_eq!(balances.set_aside(), 0);
    // Asked about with spaces alone, which are taken off (number 71), no
    // address is "there": the coins are not found under an empty name.
    assert_eq!(
        body(&get(&pages, "203.0.113.5:1", "/audit?address=+")),
        balance_page(0, "0", " ", false)
    );
    // And an empty address is still asked badly.
    assert_eq!(get(&pages, "203.0.113.5:1", "/audit?address=").status, 400);
}

/// Number 74. Go: only `/transaction` looks at `r.Method` (and the first
/// page, for `OPTIONS`); every other handler in `syncAPI` and `statusAPI`
/// answers whatever the method. The Rust program answers a page that only
/// reads to `GET` and `HEAD`, and anything else with 405 and the ways the
/// page may be asked.
#[test]
fn a_page_that_only_reads_is_answered_to_get_and_head_and_to_nothing_else() {
    let mut mined = start_test_node("devnet");
    let miner = test_address("miner");
    let at = mined.network().genesis_timestamp + 145;
    mined.extend_test_chain(at, &miner, &[]);
    let pages = pages_of(&mined);
    let caller = "203.0.113.5:1";
    for target in [
        "/tip",
        "/block",
        "/blockhash?height=1",
        "/blocks/batch?start=0",
        "/utxos?address=x",
        "/audit?address=x",
    ] {
        for method in [
            "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "CONNECT", "get", "FETCH",
        ] {
            let refused = ask(&pages, caller, method, target);
            assert_eq!(refused.status, 405, "{method} {target}");
            assert_eq!(header(&refused, "Allow"), "GET, HEAD", "{method} {target}");
            assert_eq!(body(&refused), "", "{method} {target}");
            assert_eq!(header(&refused, "Content-Type"), "application/json");
        }
        for method in ["GET", "HEAD"] {
            let answered = ask(&pages, caller, method, target);
            assert_eq!(answered.status, 200, "{method} {target}");
            assert_eq!(answered.header("Allow"), None, "{method} {target}");
            assert!(!answered.body.is_empty(), "{method} {target}");
        }
    }

    // The first page and the pages beside it also say what may be asked of
    // them, as they did: `if r.Method == "OPTIONS"`.
    for target in ["/", "/index.html", "/addresses", "/peers"] {
        for method in ["POST", "PUT", "DELETE", "CONNECT"] {
            let refused = ask(&pages, caller, method, target);
            assert_eq!(refused.status, 405, "{method} {target}");
            assert_eq!(header(&refused, "Allow"), "GET, HEAD, OPTIONS");
            assert_eq!(header(&refused, "Access-Control-Allow-Origin"), "*");
            assert_eq!(body(&refused), "", "{method} {target}");
        }
        let what_may_be_asked = ask(&pages, caller, "OPTIONS", target);
        assert_eq!(what_may_be_asked.status, 200, "{target}");
        assert_eq!(what_may_be_asked.header("Allow"), None, "{target}");
        for method in ["GET", "HEAD"] {
            let answered = ask(&pages, caller, method, target);
            assert_eq!(answered.status, 200, "{method} {target}");
            assert!(!answered.body.is_empty(), "{method} {target}");
        }
    }
    // A page that is not there is not there, however it is asked.
    assert_eq!(ask(&pages, caller, "POST", "/nothing").status, 404);
    assert_eq!(ask(&pages, caller, "POST", "/pool.json").status, 404);

    // The small page, of the second set.
    let small = |method: &str| {
        let raw = format!("{method} /status HTTP/1.1\r\nHost: node.example\r\n\r\n");
        pages.status(&request_from_bytes(raw.as_bytes(), caller).expect("a request"))
    };
    for method in ["POST", "DELETE", "OPTIONS"] {
        let refused = small(method);
        assert_eq!(refused.status, 405, "{method}");
        assert_eq!(header(&refused, "Allow"), "GET, HEAD", "{method}");
        assert_eq!(body(&refused), "", "{method}");
    }
    assert_eq!(small("GET").status, 200);
    assert_eq!(small("HEAD").status, 200);

    // The page that takes a transfer is asked with `POST` on purpose, and
    // is as it was: `if r.Method != http.MethodPost {
    // w.WriteHeader(http.StatusMethodNotAllowed) }`, with no `Allow`.
    let handed_in = ask(&pages, caller, "POST", "/transaction");
    assert_eq!(handed_in.status, 400);
    assert_eq!(
        body(&handed_in),
        "{\"error\":\"transaction is not valid JSON\"}\n"
    );
    assert_eq!(ask(&pages, caller, "OPTIONS", "/transaction").status, 200);
    let read = ask(&pages, caller, "GET", "/transaction");
    assert_eq!((read.status, read.header("Allow")), (405, None));

    // A list of coins asked for in a way the page refuses costs the caller
    // nothing of its allowance: after twenty such, its ten lists are still
    // to be had, and the eleventh is not.
    let another = "198.51.100.30:1";
    for _ in 0..20 {
        assert_eq!(ask(&pages, another, "POST", "/utxos?address=x").status, 405);
    }
    for n in 1..=10 {
        assert_eq!(
            ask(&pages, another, "GET", "/utxos?address=x").status,
            200,
            "list {n}"
        );
    }
    assert_eq!(ask(&pages, another, "GET", "/utxos?address=x").status, 429);
}

// ---------------------------------------------------------------------------
// What the second outside review found of the web server (part 5, F-01 to
// F-03). None of this is held to the Go program, whose library serves a
// connection for a few kilobytes and writes an answer out as it is made.
// ---------------------------------------------------------------------------

/// A caller that finds every place taken is hung up on at once, and is not
/// left waiting to be let in: while one waited, nobody else was let in
/// either, the owner's own wallet included. When a place is free again the
/// next caller is served.
#[test]
fn a_caller_that_finds_no_place_is_hung_up_on_at_once_and_the_next_is_let_in() {
    let limits = Limits {
        header_time: Duration::from_secs(8),
        connections: 2,
        ..Limits::default()
    };
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), limits).unwrap();
    let first = connect(serving.address());
    let _second = connect(serving.address());
    // Both are let in and say nothing.
    std::thread::sleep(Duration::from_millis(200));
    for _ in 0..3 {
        let mut third = connect(serving.address());
        let _ = third.write_all(ASK);
        third
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut came = Vec::new();
        // Hung up on with nothing said. (A connection cut short may be
        // told as an error instead of an end: either is a hanging up.)
        match third.read_to_end(&mut came) {
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                panic!("a third caller was left waiting beside two")
            }
            _ => assert!(came.is_empty(), "a third connection was served beside two"),
        }
    }
    // One of the two ends: the next caller is let in and answered.
    first.shutdown(Shutdown::Both).unwrap();
    drop(first);
    std::thread::sleep(Duration::from_millis(300));
    let mut fourth = connect(serving.address());
    fourth.write_all(ASK).unwrap();
    assert_eq!(one_answer(&mut fourth), "here");
}

/// The lines before a body may take so many bytes, and the blanks at the
/// start of a line that carries a header on count among them. A caller
/// that sends blanks without end is told its headers are too large as
/// soon as it is past the limit, and not when the time for them runs out.
#[test]
fn blanks_without_end_on_a_line_that_carries_a_header_on_are_stopped_at_the_limit() {
    let limits = Limits {
        header_time: Duration::from_secs(8),
        header_bytes: 4096,
        ..Limits::default()
    };
    let serving = serve("127.0.0.1:0", Arc::new(GivesBack), limits).unwrap();
    for blank in *b" \t" {
        let mut stream = connect(serving.address());
        stream
            .write_all(b"GET /x HTTP/1.1\r\nHost: node.example\r\nX-Long: a\r\n")
            .unwrap();
        // Four times the limit, and no end of the line.
        let began = Instant::now();
        let _ = stream.write_all(&vec![blank; 4 * 4096]);
        let (came, _) = until_hung_up(&mut stream);
        assert!(
            came.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"),
            "the caller was told {came:?}"
        );
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "it was told only after {:?}",
            began.elapsed()
        );
    }
    // Blanks that stay within the limit carry the header on as before.
    let mut stream = connect(serving.address());
    stream
        .write_all(b"GET /x HTTP/1.1\r\nHost: node.example\r\nX-Long: a\r\n")
        .unwrap();
    stream.write_all(&vec![b' '; 3000]).unwrap();
    stream.write_all(b"b\r\n\r\n").unwrap();
    assert_eq!(one_answer(&mut stream), "here");
}

const BATCHES_TOO_MANY: &str = "{\"error\":\"too many pages of blocks are being sent to this address; try again in a moment\"}\n";
const BATCHES_BUSY: &str =
    "{\"error\":\"the node is busy sending blocks to others; try again in a moment\"}\n";

/// A page of blocks is up to four megabytes, held until its caller has
/// taken it, and a caller may take two minutes. So only so many are held
/// at once, and only a few of them for one address: the rest are told to
/// come back. A place is given back when its answer has been sent.
#[test]
fn only_so_many_pages_of_blocks_are_held_at_once_and_few_for_one_address() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    let ask = |remote: &str| get(&pages, remote, "/blocks/batch?start=0");

    // One address has four.
    let mut held: Vec<Response> = (0..4).map(|_| ask("198.51.100.7:5000")).collect();
    assert!(held.iter().all(|answer| answer.status == 200));
    let fifth = ask("198.51.100.7:5001");
    assert_eq!(
        (fifth.status, body(&fifth).as_str()),
        (429, BATCHES_TOO_MANY)
    );
    assert_eq!(header(&fifth, "Content-Type"), "application/json");
    // Another address is not held to what the first one took.
    let other = ask("198.51.100.8:5000");
    assert_eq!(other.status, 200);
    // One given back is one to be had again.
    held.pop();
    assert_eq!(ask("198.51.100.7:5000").status, 200);
    drop(other);
    drop(held);

    // Thirty-two in all, whoever asks.
    let held: Vec<Response> = (0..32)
        .map(|n| ask(&format!("198.51.{n}.9:5000")))
        .collect();
    assert!(held.iter().all(|answer| answer.status == 200));
    let busy = ask("203.0.113.1:5000");
    assert_eq!((busy.status, body(&busy).as_str()), (503, BATCHES_BUSY));
    // This machine's own callers are counted with the rest in all, and
    // are not held to four.
    drop(held);
    let own: Vec<Response> = (0..32).map(|_| ask("127.0.0.1:5000")).collect();
    assert!(own.iter().all(|answer| answer.status == 200));
    assert_eq!(ask("[::1]:5000").status, 503);
    // A request that is refused for what it asks takes no place.
    drop(own);
    for _ in 0..40 {
        assert_eq!(
            get(&pages, "198.51.100.7:5000", "/blocks/batch").status,
            400
        );
    }
    assert_eq!(ask("198.51.100.7:5000").status, 200);
}

/// One address may hold only so many of the places, another address is
/// not held to what the first took, and a place given back is one to be
/// had again. An IPv6 address is counted under its first 64 bits, and an
/// IPv4 address is itself however it is written.
#[test]
fn one_address_holds_only_so_many_places() {
    let places = Places::new(10, 2, 0);
    let first = places.take("198.51.100.7").expect("a first place");
    let _second = places.take("198.51.100.7").expect("a second place");
    assert_eq!(
        places.take("198.51.100.7").unwrap_err(),
        NoPlace::TooManyForItsAddress
    );
    assert_eq!(
        places.take("::ffff:198.51.100.7").unwrap_err(),
        NoPlace::TooManyForItsAddress,
        "the same address written inside an IPv6 address had places of its own"
    );
    let _other = places.take("198.51.100.8").expect("another address");
    assert_eq!(places.taken(), (3, 2));
    drop(first);
    assert_eq!(places.taken(), (2, 2));
    let _again = places.take("198.51.100.7").expect("the place given back");

    let _a = places.take("2001:db8:1:2::1").expect("a place");
    let _b = places.take("2001:db8:1:2:ffff::9").expect("a place");
    assert_eq!(
        places.take("2001:db8:1:2:3:4:5:6").unwrap_err(),
        NoPlace::TooManyForItsAddress,
        "one network of IPv6 addresses had more than one address may"
    );
    let _c = places
        .take("2001:db8:1:3::1")
        .expect("the network beside it");

    // A caller whose address cannot be read is one from outside, counted
    // under what it is called.
    let _d = places.take("").expect("a place");
    let _e = places.take("").expect("a place");
    assert_eq!(places.take("").unwrap_err(), NoPlace::TooManyForItsAddress);
    // Ten are taken: nobody has another.
    let _f = places.take("203.0.113.1").expect("the ninth");
    let _g = places.take("203.0.113.1").expect("the tenth");
    assert_eq!(places.taken().0, 10);
    assert_eq!(places.take("203.0.113.2").unwrap_err(), NoPlace::AllTaken);
    assert_eq!(places.take("127.0.0.1").unwrap_err(), NoPlace::AllTaken);

    // When every place has been given back nothing is still counted.
    let emptied = Places::new(4, 2, 0);
    drop(
        (0..2)
            .map(|_| emptied.take("198.51.100.7"))
            .collect::<Vec<_>>(),
    );
    assert_eq!(emptied.taken(), (0, 0));
}

/// Some places are kept for this machine's own callers: callers from
/// outside can take the rest and no more, and this machine's own are not
/// held to what one address may have. (A reviewer showed that one caller
/// from outside could hold every connection and lock the owner's own
/// wallet out.)
#[test]
fn places_are_kept_for_this_machines_own_callers() {
    let places = Places::new(6, 100, 2);
    let outside: Vec<_> = (0..4)
        .map(|n| places.take(&format!("198.51.100.{n}")).expect("a place"))
        .collect();
    assert_eq!(
        places.take("198.51.100.99").unwrap_err(),
        NoPlace::AllTaken,
        "a caller from outside took a place kept for this machine"
    );
    let _own = places.take("127.0.0.1").expect("a place kept for it");
    let _own_too = places.take("::1").expect("a place kept for it");
    assert_eq!(places.take("127.9.9.9").unwrap_err(), NoPlace::AllTaken);
    drop(outside);
    // Its own callers may have any place, and as many as there are.
    let own: Vec<_> = (0..4).map(|_| places.take("127.0.0.1")).collect();
    assert!(own.iter().all(Result::is_ok));
    assert_eq!(places.taken(), (6, 0));

    // The limits a node runs with: 1,024 in all, 32 for one address, 64
    // kept for this machine.
    let limits = Limits::default();
    assert_eq!(
        (
            limits.connections,
            limits.connections_per_address,
            limits.connections_kept_for_this_machine
        ),
        (1024, 32, 64)
    );
    // More kept than there are: nobody from outside is let in.
    let none = Places::new(2, 2, 5);
    assert_eq!(none.take("198.51.100.7").unwrap_err(), NoPlace::AllTaken);
    assert!(none.take("127.0.0.1").is_ok());
}

/// A page that answers with so many bytes of one letter.
struct OfOneLetter(usize);

impl Site for OfOneLetter {
    fn answer(&self, _request: &Request, _body: &mut dyn Body) -> Response {
        let mut response = Response::new(200);
        response.body = vec![b'x'; self.0];
        response
    }
}

/// A long answer is sent without being copied whole a second time, and
/// is the same bytes as before: in one piece with its size before it and
/// the piece of no bytes after it, or, for a caller that knows no pieces,
/// as it is until the connection ends.
#[test]
fn a_long_answer_arrives_whole_however_it_is_framed() {
    const BYTES: usize = 300_000;
    let serving = serve(
        "127.0.0.1:0",
        Arc::new(OfOneLetter(BYTES)),
        Limits::default(),
    )
    .unwrap();
    let body = "x".repeat(BYTES);

    let mut stream = connect(serving.address());
    stream
        .write_all(b"GET /x HTTP/1.1\r\nHost: node.example\r\nConnection: close\r\n\r\n")
        .unwrap();
    let (came, _) = until_hung_up(&mut stream);
    let (head, rest) = came.split_once("\r\n\r\n").expect("an end of the head");
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("\r\nTransfer-Encoding: chunked"), "{head}");
    assert!(!head.contains("Content-Length"), "{head}");
    assert!(
        rest == format!("{BYTES:x}\r\n{body}\r\n0\r\n\r\n"),
        "the answer in pieces is not one piece of {BYTES} bytes and the piece that ends it ({} bytes came)",
        rest.len()
    );

    let mut stream = connect(serving.address());
    stream
        .write_all(b"GET /x HTTP/1.0\r\nHost: node.example\r\n\r\n")
        .unwrap();
    let (came, _) = until_hung_up(&mut stream);
    let (head, rest) = came.split_once("\r\n\r\n").expect("an end of the head");
    assert!(head.starts_with("HTTP/1.0 200 OK\r\n"), "{head}");
    assert!(!head.contains("Transfer-Encoding"), "{head}");
    assert!(rest == body, "{} bytes came", rest.len());

    // Asked for its head alone, it sends no body.
    let mut stream = connect(serving.address());
    stream
        .write_all(b"HEAD /x HTTP/1.1\r\nHost: node.example\r\nConnection: close\r\n\r\n")
        .unwrap();
    let (came, _) = until_hung_up(&mut stream);
    assert!(came.ends_with("\r\n\r\n") && !came.contains("xx"), "{came}");
}

// ---------------------------------------------------------------------------
// The second outside review, part 5: F-06, F-07, F-05 and F-04. None of
// these is held to the Go program, which reads its chain in pieces on the
// same pages, counts its balances under the one lock, and takes transfers
// without an allowance.
// ---------------------------------------------------------------------------

/// Whether a page is answered while the chain is held still by another.
fn answered_while_held(mined: &Mined, pages: &Pages, target: &str) -> (bool, u16) {
    let keeper = Arc::clone(&mined.node.keeper);
    std::thread::scope(|scope| {
        let still = keeper.hold_still();
        let asked = scope.spawn(|| get(pages, "203.0.113.9:1", target).status);
        std::thread::sleep(Duration::from_millis(150));
        let meanwhile = asked.is_finished();
        drop(still);
        (meanwhile, asked.join().expect("an answer"))
    })
}

/// Part 5, F-06 and F-07: a page that tells of the chain reads all it
/// tells while nothing adds or removes a block, so that no answer is of
/// two chains. Whoever changes the chain holds it still, and brings the
/// balances and the waiting transfers up to it before letting go; a page
/// that waits for that sees one chain, with its balances.
#[test]
fn a_page_that_tells_of_the_chain_waits_while_the_chain_is_being_changed() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(3);
    let pages = pages_of(&mined);
    for target in [
        "/tip",
        "/block",
        "/blocks/batch?start=1",
        "/utxos?address=x",
        "/audit?address=x",
        "/addresses",
    ] {
        let (meanwhile, status) = answered_while_held(&mined, &pages, target);
        assert!(
            !meanwhile,
            "{target} was answered while the chain was being changed"
        );
        assert_eq!(status, 200, "{target}");
    }
}

/// Part 5, F-07: the page of an address's coins and the page of its
/// balance say which block they read, in two headers, so that whoever asks
/// can tell a block that came between two of its questions. The bodies are
/// the Go program's and are not changed.
#[test]
fn the_pages_of_coins_and_of_a_balance_say_which_block_they_read() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(3);
    let pages = pages_of(&mined);
    let tip = mined.node.keeper.tip();
    assert_eq!(tip.height, 3, "set-up");
    for target in ["/utxos?address=x", "/audit?address=x"] {
        let response = get(&pages, "203.0.113.9:1", target);
        assert_eq!(response.status, 200, "{target}");
        assert_eq!(header(&response, "X-CVN-Height"), "3", "{target}");
        assert_eq!(header(&response, "X-CVN-Block-Hash"), tip.hash, "{target}");
        assert_eq!(
            header(&response, "Access-Control-Expose-Headers"),
            "X-CVN-Height, X-CVN-Block-Hash",
            "{target}"
        );
    }
}

/// Part 5, F-07: the transfers of blocks taken off the chain are waiting
/// again before the chain is let go of. Until then the coins they spend
/// were shown as free on the page of coins, to a wallet that asked in that
/// moment, though the node was about to hold them as spent again.
#[test]
fn the_transfers_of_blocks_taken_off_wait_again_before_the_chain_is_let_go_of() {
    let mut mined = start_test_node("devnet");
    let ben = generate_key_pair();
    let at = mined.network().genesis_timestamp + 145;
    let bens = mined.extend_test_chain(at, &ben.address, &[]).transactions[0]
        .id
        .clone();
    let transfer = signed_test_transfer(mined.network(), &ben, &bens, cvn("49"));
    mined.extend_test_chain(
        at + 45,
        &test_address("miner"),
        std::slice::from_ref(&transfer),
    );
    let keeper = Arc::clone(&mined.node.keeper);
    assert!(!keeper.waiting.holds(&transfer.id), "set-up");
    {
        let _still = keeper.hold_still();
        assert_eq!(keeper.roll_back_to(1).len(), 1);
        assert!(
            keeper.waiting.holds(&transfer.id),
            "the transfer taken off with its block is not waiting yet"
        );
        assert!(
            keeper
                .waiting
                .pending_spends()
                .contains(&coin_key(&bens, 0)),
            "its coin is not held as being spent"
        );
    }
    keeper.wait_for_background();
}

fn a_coin(units: i64, recipient: &str) -> cvn_core::transfer::Coin {
    cvn_core::transfer::Coin {
        amount: cvn_core::amount::Amount::from_units(units),
        recipient: recipient.to_string(),
        age: 0,
        held_units: 0,
    }
}

/// Part 5, F-05: while the balances are counted afresh the ones counted
/// before are still told, and a count that cannot be finished changes
/// nothing. Before, the balances were emptied first and locked for the
/// whole count, and after a count that failed every address read nought.
#[test]
fn the_balances_counted_before_are_told_while_they_are_counted_afresh() {
    let balances = Arc::new(cvn_node::balances::Balances::new());
    balances.recount_from(|visit| {
        visit("a:0", &a_coin(7, "ada"));
        Ok::<_, ()>(Some(4))
    });
    assert_eq!(
        (balances.of("ada"), balances.counted_through()),
        (Some(7), 4)
    );

    // Asked for in the middle of a count, on another thread.
    let (tell, told) = std::sync::mpsc::channel();
    balances.recount_from(|visit| {
        visit("a:0", &a_coin(9, "ada"));
        let asking = Arc::clone(&balances);
        std::thread::spawn(move || {
            let _ = tell.send((asking.of("ada"), asking.set_aside()));
        });
        let meanwhile = told.recv_timeout(Duration::from_secs(2));
        assert_eq!(
            meanwhile,
            Ok((Some(7), 0)),
            "what was told in the middle of a count"
        );
        Ok::<_, ()>(Some(5))
    });
    assert_eq!(
        (balances.of("ada"), balances.counted_through()),
        (Some(9), 5)
    );

    // A count that cannot be finished.
    balances.recount_from(|visit| {
        visit("a:0", &a_coin(1, "ada"));
        Err::<Option<i64>, ()>(())
    });
    assert_eq!(
        (balances.of("ada"), balances.counted_through()),
        (Some(9), 5)
    );
}

// A count of whoever changed the chain that cannot be finished leaves the
// balances as they were, and what sweeps set aside is no longer known:
// `/supply` gives it as nothing known (`null`) until a count is finished.
// It used to give the figure of the last count as if it were of the
// newest block (the third round of outside review, part R13, N-24).
#[test]
fn what_sweeps_set_aside_is_said_to_be_unknown_after_a_count_that_could_not_be_finished() {
    let mut held = a_coin(cvn("40"), "ada");
    held.held_units = cvn("10");
    let counted = |balances: &cvn_node::balances::Balances, finished: bool| {
        balances.recount_of_the_chain_from(|visit| {
            visit("a:0", &held);
            if finished { Ok(Some(4)) } else { Err(()) }
        });
    };
    let balances = cvn_node::balances::Balances::new();
    counted(&balances, true);
    assert_eq!(balances.set_aside_if_known(), Some(cvn("10")));
    counted(&balances, false);
    assert_eq!(balances.set_aside_if_known(), None);
    assert_eq!(balances.of("ada"), Some(cvn("50")), "the balances stay");
    // A caller's count that cannot be finished changes nothing either way.
    balances.recount_from(|_| Err::<Option<i64>, ()>(()));
    assert_eq!(balances.set_aside_if_known(), None);
    counted(&balances, true);
    assert_eq!(balances.set_aside_if_known(), Some(cvn("10")));
    counted(&balances, false);
    balances.recount_from(|visit| {
        visit("a:0", &held);
        Ok::<_, ()>(Some(4))
    });
    assert_eq!(balances.set_aside_if_known(), Some(cvn("10")));

    // On the page.
    let mined = three_blocks();
    mined
        .node
        .keeper
        .balances
        .recount_of_the_chain_from(|_| Err::<Option<i64>, ()>(()));
    let supply = body(&get(&pages_of(&mined), "203.0.113.5:1", "/supply"));
    assert!(
        supply.contains("\"vault\":\"0\",\"set_aside_units\":null,\"set_aside\":null,\"circulating_units\":15000000000,"),
        "{supply}"
    );
}

/// Part 5, F-05: a block added while the balances were being counted is
/// not lost. The count looked at the file before the block was there, so
/// what it counted is let go of, and the balances with the block stand.
#[test]
fn a_count_begun_before_a_block_was_added_does_not_take_the_block_away() {
    let mut mined = start_test_node("devnet");
    let miner = test_address("miner");
    let at = mined.network().genesis_timestamp + 145;
    let first = mined.extend_test_chain(at, &miner, &[]);
    let mut second = first.clone();
    second.height = 2;
    let balances = Arc::new(cvn_node::balances::Balances::new());
    let adding = Arc::clone(&balances);
    let (done, was_done) = std::sync::mpsc::channel();
    balances.recount_from(|visit| {
        visit("a:0", &a_coin(cvn("50"), &miner));
        std::thread::spawn(move || {
            adding.add_reward_block(&second);
            let _ = done.send(());
        });
        assert_eq!(
            was_done.recv_timeout(Duration::from_secs(2)),
            Ok(()),
            "a block could not be added while the balances were counted"
        );
        Ok::<_, ()>(Some(1))
    });
    assert_eq!(balances.counted_through(), 2);
    assert_eq!(balances.of(&miner), Some(cvn("50")));
}

const TRANSFERS_TOO_OFTEN: &str =
    "{\"error\":\"too many transfers handed in from this address; try again in a few seconds\"}\n";

/// Part 5, F-04: an address from outside may hand in twenty transfers at
/// once and then one a second, whether they are taken or not; a program on
/// this machine may hand in as many as it likes, as the wallet beside the
/// node does. Before, anyone could have the node read and check transfers
/// without end.
#[test]
fn an_address_hands_in_twenty_transfers_at_once_and_then_one_a_second() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    let caller = "198.51.100.30:4000";
    for n in 1..=20 {
        let response = ask(&pages, caller, "POST", "/transaction");
        assert_eq!(response.status, 400, "transfer {n}");
    }
    let refused = ask(&pages, caller, "POST", "/transaction");
    assert_eq!(refused.status, 429);
    assert_eq!(body(&refused), TRANSFERS_TOO_OFTEN);
    assert_eq!(header(&refused, "Content-Type"), "application/json");
    // Asking what may be asked costs nothing, and reading is no handing in.
    assert_eq!(ask(&pages, caller, "OPTIONS", "/transaction").status, 200);
    assert_eq!(ask(&pages, caller, "GET", "/transaction").status, 405);
    // Another address has its own allowance, and this machine has no limit.
    assert_eq!(
        ask(&pages, "198.51.100.31:4000", "POST", "/transaction").status,
        400
    );
    for n in 1..=40 {
        assert_eq!(
            ask(&pages, "127.0.0.1:4000", "POST", "/transaction").status,
            400,
            "from this machine, transfer {n}"
        );
    }
    // A second later one more is read.
    mined.node.clock.move_on(Duration::from_millis(1000));
    assert_eq!(ask(&pages, caller, "POST", "/transaction").status, 400);
    assert_eq!(ask(&pages, caller, "POST", "/transaction").status, 429);
    // The allowance is forgotten with the others, half an hour unused.
    let kept = pages.allowances_kept();
    mined.node.clock.move_on(Duration::from_secs(31 * 60));
    pages.forget_idle_allowances();
    assert!(pages.allowances_kept() < kept);
}

/// A node with three blocks mined 45 seconds apart, each by another
/// address taking all a block may pay.
fn three_blocks() -> Mined {
    let mut mined = start_test_node("devnet");
    let mut at = mined.network().genesis_timestamp + 100;
    for _ in 0..3 {
        at += 45;
        mined.extend_test_chain(at, &generate_key_pair().address, &[]);
    }
    mined
}

// `/supply`: what trackers ask a coin for (`endpoint_spec.md` of
// 2 December 2026, part A1; number 7 of "After the change-over" in
// `PORTING.md`). Three blocks of 50 CVN have issued 150. Circulating is
// issued less the vault, by Nikola's decision of that day. The Go program
// has no such page.
#[test]
fn the_supply_is_what_was_issued_and_circulating_is_that_less_the_vault() {
    let mined = three_blocks();
    let pages = pages_of(&mined);
    let newest = mined.node.keeper.tip();
    assert_eq!(newest.height, 3);
    let answer = get(&pages, "203.0.113.5:1", "/supply");
    assert_eq!(answer.status, 200);
    assert_eq!(header(&answer, "Content-Type"), "application/json");
    assert_eq!(header(&answer, "Access-Control-Allow-Origin"), "*");
    assert_eq!(
        body(&answer),
        format!(
            "{{\"height\":3,\"time\":{},\"issued_units\":15000000000,\"issued\":\"150\",\"vault_units\":0,\"vault\":\"0\",\"set_aside_units\":0,\"set_aside\":\"0\",\"circulating_units\":15000000000,\"circulating\":\"150\",\"max_units\":48672750000000000,\"max\":\"486727500\"}}\n",
            newest.timestamp
        )
    );
    // The plain forms: one number and nothing else.
    for (path, number) in [
        ("/supply/circulating", "150\n"),
        ("/supply/total", "150\n"),
        ("/supply/max", "486727500\n"),
    ] {
        let answer = get(&pages, "203.0.113.5:1", path);
        assert_eq!(answer.status, 200, "{path}");
        assert_eq!(
            header(&answer, "Content-Type"),
            "application/json",
            "{path}"
        );
        assert_eq!(body(&answer), number, "{path}");
    }
}

// `/network`: what mining calculators ask for (part A2). The speed is the
// difficulties of the newest blocks added up, at most 120 of them and
// never the first block of all, but the oldest's of them, over the seconds
// from the oldest of them to the newest: the work of two blocks over the
// two gaps between three (the third round of outside review, part R13,
// N-06). The reward is the next block's, new coins only.
#[test]
fn the_networks_figures_are_those_of_its_newest_blocks() {
    let mined = three_blocks();
    let pages = pages_of(&mined);
    let keeper = &mined.node.keeper;
    let newest = keeper.tip();
    let difficulties: i64 = (2..=3)
        .map(|height| keeper.block_at(height).expect("a block").difficulty)
        .sum();
    assert!(newest.difficulty > 0);
    let halving = mined.network().economics.epoch_blocks + 1;
    let answer = get(&pages, "203.0.113.5:1", "/network");
    assert_eq!(answer.status, 200);
    assert_eq!(header(&answer, "Content-Type"), "application/json");
    assert_eq!(header(&answer, "Access-Control-Allow-Origin"), "*");
    assert_eq!(
        body(&answer),
        format!(
            "{{\"network\":\"devnet\",\"algorithm\":\"RandomX (CVN settings)\",\"height\":3,\"block_hash\":\"{}\",\"time\":{},\"difficulty\":{},\"hashrate\":{},\"hashrate_blocks\":3,\"target_block_seconds\":45,\"average_block_seconds\":45.0,\"reward_units\":5000000000,\"reward\":\"50\",\"vault_payout_units\":0,\"next_halving_height\":{halving},\"blocks_per_day\":1920}}\n",
            newest.hash,
            newest.timestamp,
            newest.difficulty,
            difficulties / 90
        )
    );
}

// The next halving is the first height after the newest block whose reward
// is less than the one before it, by the reward's own arithmetic, where
// epochs count from block 1. The newest block being the last of an epoch,
// the next block halves; it used to be passed over for the halving after
// it, and the last halving was given as none from the block before it (the
// third round of outside review, part R13, N-15).
#[test]
fn the_next_halving_is_the_first_block_the_reward_halves_at() {
    use cvn_node::pages::next_halving_height;

    let network = start_test_node("devnet").network().clone();
    let economics = &network.economics;
    let (per_epoch, end) = (economics.epoch_blocks, economics.emission_end_height());
    assert!(per_epoch > 2 && economics.emission_epochs > 2, "set-up");
    let last_halving = end - per_epoch + 1;
    for (newest, halving) in [
        (0, per_epoch + 1),
        (1, per_epoch + 1),
        (per_epoch - 1, per_epoch + 1),
        (per_epoch, per_epoch + 1),
        (per_epoch + 1, 2 * per_epoch + 1),
        (2 * per_epoch, 2 * per_epoch + 1),
        (last_halving - 2, last_halving),
        (last_halving - 1, last_halving),
        (last_halving, 0),
        (end - 1, 0),
        (end, 0),
        (end + 1, 0),
    ] {
        assert_eq!(
            next_halving_height(&network, newest),
            halving,
            "newest block {newest}"
        );
        if halving > 0 {
            // The reward halves there, and not before.
            let reward = |height| economics.reward_units_at(height);
            assert_eq!(reward(halving), reward(halving - 1) / 2, "{newest}");
            assert!((newest + 1..halving).all(|h| h < 2 || reward(h) == reward(h - 1)));
        }
    }

    // On the page, with a schedule short enough to mine through: the
    // newest block the last of the first epoch.
    let mut mined = start_test_node_with("devnet", |network| {
        network.economics.epoch_blocks = 3;
        network.economics.emission_epochs = 3;
    });
    let pages = pages_of(&mined);
    let mut at = mined.network().genesis_timestamp + 100;
    for (newest, halving) in [(1, 4), (2, 4), (3, 4), (4, 7), (5, 7), (6, 7), (7, 0)] {
        at += 45;
        mined.extend_test_chain(at, &generate_key_pair().address, &[]);
        let network = body(&get(&pages, "203.0.113.5:1", "/network"));
        assert!(
            network.contains(&format!("\"height\":{newest},"))
                && network.contains(&format!("\"next_halving_height\":{halving},")),
            "{network}"
        );
    }
}

// A network of one block has no speed to tell.
#[test]
fn a_network_of_its_first_block_alone_has_no_speed_and_nothing_issued() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined);
    let network = body(&get(&pages, "203.0.113.5:1", "/network"));
    assert!(
        network.contains("\"height\":0,") && network.contains("\"hashrate\":0,\"hashrate_blocks\":0,\"target_block_seconds\":45,\"average_block_seconds\":0.0,\"reward_units\":5000000000,"),
        "{network}"
    );
    let supply = body(&get(&pages, "203.0.113.5:1", "/supply"));
    assert!(
        supply.contains("\"height\":0,")
            && supply.contains("\"issued_units\":0,\"issued\":\"0\",")
            && supply.contains("\"circulating_units\":0,\"circulating\":\"0\","),
        "{supply}"
    );
    assert_eq!(body(&get(&pages, "203.0.113.5:1", "/supply/total")), "0\n");
}

// The figures follow the chain, and the pages only read.
#[test]
fn the_supply_and_the_network_follow_the_chain_and_only_read() {
    let mut mined = three_blocks();
    let pages = pages_of(&mined);
    let before = body(&get(&pages, "203.0.113.5:1", "/supply"));
    assert_eq!(body(&get(&pages, "203.0.113.5:1", "/supply")), before);
    let at = mined.node.keeper.tip().timestamp + 45;
    mined.extend_test_chain(at, &generate_key_pair().address, &[]);
    let after = body(&get(&pages, "203.0.113.5:1", "/supply"));
    assert!(
        after.contains("\"height\":4,") && after.contains("\"issued\":\"200\""),
        "{after}"
    );
    assert_eq!(
        body(&get(&pages, "203.0.113.5:1", "/supply/circulating")),
        "200\n"
    );
    let network = body(&get(&pages, "203.0.113.5:1", "/network"));
    assert!(
        network.contains("\"height\":4,") && network.contains("\"hashrate_blocks\":4,"),
        "{network}"
    );
    for path in [
        "/supply",
        "/supply/circulating",
        "/supply/total",
        "/supply/max",
        "/network",
    ] {
        let raw =
            format!("POST {path} HTTP/1.1\r\nHost: node.example\r\nContent-Length: 0\r\n\r\n");
        let request = request_from_bytes(raw.as_bytes(), "203.0.113.5:1").expect("a request");
        let answer = pages.answer(&request, &mut BodyInMemory(Vec::new()));
        assert_eq!(answer.status, 405, "{path}");
        assert_eq!(header(&answer, "Allow"), "GET, HEAD", "{path}");
    }
}

/// Asks for a page on a thread of its own, and gives its answer if it came
/// within five seconds.
fn answered_soon(pages: &Arc<Pages>, target: &'static str) -> Option<Response> {
    let (give, take) = std::sync::mpsc::channel();
    let pages = Arc::clone(pages);
    std::thread::spawn(move || {
        let _ = give.send(get(&pages, "203.0.113.5:1", target));
    });
    take.recv_timeout(Duration::from_secs(5)).ok()
}

// The figures kept for the newest block are found by its identifier, read
// from the small record of work, before anything else is read: a page that
// finds them reads no block and waits for nobody who holds the chain still,
// and `/supply/max`, which is the same at every block, looks at neither.
// Every request used to read and decode the whole newest block under the
// chain's hold, kept answers too, and wait for any write (the third round
// of outside review, part R13, N-02).
#[test]
fn the_figures_kept_for_the_newest_block_are_given_without_reading_a_block() {
    use cvn_core::records::height_key;

    let mined = three_blocks();
    let pages = Arc::new(pages_of(&mined));
    let keeper = Arc::clone(&mined.node.keeper);
    let paths = [
        "/supply",
        "/supply/circulating",
        "/supply/total",
        "/supply/max",
        "/network",
    ];
    let before: Vec<String> = paths
        .iter()
        .map(|path| body(&get(&pages, "203.0.113.5:1", path)))
        .collect();
    assert!(before[0].contains("\"height\":3,"), "{}", before[0]);

    // While a block is being written.
    {
        let _still = keeper.hold_still();
        for (path, said) in paths.iter().zip(&before) {
            let answer = answered_soon(&pages, path)
                .unwrap_or_else(|| panic!("{path} waited for the chain's hold"));
            assert_eq!(&body(&answer), said, "{path}");
        }
    }

    // With the newest block itself unreadable: it is not read.
    keeper
        .with_file(|chain| {
            chain.raw_set(
                cvn_store::Table::Blocks,
                height_key(3).as_bytes(),
                Some(b"{damaged"),
            )
        })
        .expect("the file can be written");
    assert!(keeper.block_at(3).is_none(), "set-up");
    for (path, said) in paths.iter().zip(&before) {
        assert_eq!(&body(&get(&pages, "203.0.113.5:1", path)), said, "{path}");
    }
}

// The figures kept are let go of when the newest block is another, the
// chain having been replaced below it too: the newest blocks read for the
// network's speed are those of the chain that replaced it.
#[test]
fn the_figures_are_of_the_chain_that_replaced_the_one_before() {
    let mut mined = three_blocks();
    let pages = pages_of(&mined);
    let before = body(&get(&pages, "203.0.113.5:1", "/network"));
    // Two blocks taken back and three others put in their place.
    let keeper = Arc::clone(&mined.node.keeper);
    assert_eq!(mined.roll_back_to(1).len(), 2, "set-up");
    let mut at = keeper.tip().timestamp;
    for _ in 0..3 {
        at += 30;
        mined.extend_test_chain(at, &generate_key_pair().address, &[]);
    }
    let newest = keeper.tip();
    let after = body(&get(&pages, "203.0.113.5:1", "/network"));
    assert_ne!(after, before);
    let difficulties: i64 = (2..=4)
        .map(|height| keeper.block_at(height).expect("a block").difficulty)
        .sum();
    let seconds = newest.timestamp - keeper.block_at(1).expect("a block").timestamp;
    assert!(
        after.contains(&format!("\"height\":4,\"block_hash\":\"{}\",", newest.hash))
            && after.contains(&format!(
                "\"hashrate\":{},\"hashrate_blocks\":4,",
                i128::from(difficulties) / i128::from(seconds)
            )),
        "{after}"
    );
}

// An address from outside has an allowance of the figures' pages: twenty
// at once, then one a second. A program on this machine has no limit, and
// `/supply/max` asks nothing of the node. There was no allowance of its
// own (the third round of outside review, part R13, N-02).
#[test]
fn an_address_from_outside_has_an_allowance_of_the_figures() {
    let mined = three_blocks();
    let pages = pages_of(&mined);
    let caller = "203.0.113.40:1";
    for n in 1..=20 {
        let path = if n % 2 == 0 { "/supply" } else { "/network" };
        assert_eq!(get(&pages, caller, path).status, 200, "request {n}");
    }
    for path in [
        "/supply",
        "/supply/circulating",
        "/supply/total",
        "/network",
    ] {
        let refused = get(&pages, caller, path);
        assert_eq!(refused.status, 429, "{path}");
        assert_eq!(header(&refused, "Content-Type"), "application/json");
        assert_eq!(
            body(&refused),
            "{\"error\":\"too many requests for the network's figures from this address; try again in a few seconds\"}\n"
        );
    }
    assert_eq!(get(&pages, caller, "/supply/max").status, 200);
    assert_eq!(get(&pages, "198.51.100.41:1", "/supply").status, 200);
    for n in 1..=40 {
        assert_eq!(
            get(&pages, "127.0.0.1:4000", "/network").status,
            200,
            "from this machine, request {n}"
        );
    }
    mined.node.clock.move_on(Duration::from_millis(1000));
    assert_eq!(get(&pages, caller, "/supply").status, 200);
    assert_eq!(get(&pages, caller, "/supply").status, 429);
    // The allowance is forgotten with the others, half an hour unused.
    let kept = pages.allowances_kept();
    mined.node.clock.move_on(Duration::from_secs(31 * 60));
    pages.forget_idle_allowances();
    assert!(pages.allowances_kept() < kept);
}

// What has been issued through a height is worked out from the schedule
// without going through every block, and is what going through every
// block gives.
#[test]
fn what_was_issued_is_reckoned_by_the_schedule_as_block_by_block() {
    use cvn_core::records::issued_through;
    use cvn_node::pages::issued_by_schedule;

    let mut network = start_test_node("devnet").network().clone();
    // A schedule short enough to go through: three halvings of ten blocks.
    network.economics.epoch_blocks = 10;
    network.economics.emission_epochs = 3;
    for height in [-1, 0, 1, 2, 9, 10, 11, 19, 20, 21, 29, 30, 31, 32, 1000] {
        assert_eq!(
            issued_by_schedule(&network, height),
            issued_through(&network, height),
            "{height}"
        );
    }
    assert_eq!(
        issued_by_schedule(&network, 30),
        network.economics.total_supply_units()
    );
}

/// A node whose third block holds its reward and two transfers, on a
/// network that makes a header's digest from the root of a tree from
/// height 1, as the development network does since it was begun afresh.
/// (The networks of the tests name no such height, so that their blocks
/// are the Go program's.)
fn a_block_of_three() -> (Mined, Vec<String>) {
    let mut mined = start_test_node_with("devnet", |network| {
        network.transactions_root_from = Some(1);
    });
    let (ada, ben) = (generate_key_pair(), generate_key_pair());
    let at = mined.network().genesis_timestamp + 100;
    let adas = mined
        .extend_test_chain(at + 45, &ada.address, &[])
        .transactions[0]
        .id
        .clone();
    let bens = mined
        .extend_test_chain(at + 90, &ben.address, &[])
        .transactions[0]
        .id
        .clone();
    let transfers = [
        signed_test_transfer(mined.network(), &ada, &adas, cvn("49")),
        signed_test_transfer(mined.network(), &ben, &bens, cvn("48")),
    ];
    let block = mined.extend_test_chain(at + 135, &test_address("miner"), &transfers);
    let ids = block.transactions.iter().map(|tx| tx.id.clone()).collect();
    (mined, ids)
}

// `/proof?height=H&tx=ID`: a node shows that a transaction is in one of
// its blocks, to somebody who does not hold the block. The answer is
// checked here as that somebody would check it, with nothing of the node:
// the header's text hashed to the block's identifier, the transaction's
// digest worked out from the transaction as sent, and the path held to
// the digest in the header (`transactions_root::holds`). It is a piece of
// a light client (`PARITY.md`, "The root of a block's transactions"). The
// Go program has no such page and no such tree.
#[test]
fn a_node_shows_that_a_transaction_is_in_a_block_to_one_who_does_not_hold_it() {
    use cvn_core::block::{block_hash_with_digest, header_encoding};
    use cvn_core::hash::sha256_hex;
    use cvn_core::transactions_root::holds;
    use cvn_core::transfer::content_digest;
    use cvn_core::wire::{Block, decode_transfer_from_peer};

    let (mined, ids) = a_block_of_three();
    let pages = pages_of(&mined);
    let network = mined.network().clone();
    let held = mined.node.keeper.block_at(3).expect("the block");
    assert_eq!(ids.len(), 3);
    for (place, id) in ids.iter().enumerate() {
        let answer = get(&pages, "203.0.113.5:1", &format!("/proof?height=3&tx={id}"));
        assert_eq!(answer.status, 200, "{}", body(&answer));
        assert_eq!(header(&answer, "Content-Type"), "application/json");
        assert_eq!(header(&answer, "Access-Control-Allow-Origin"), "*");
        let said: serde_json::Value = serde_json::from_str(&body(&answer)).expect("JSON");
        assert_eq!(said["height"], 3);
        assert_eq!(said["tip_height"], 3);
        assert_eq!(said["tx_id"], id.as_str());
        assert_eq!(said["place"], place);
        assert_eq!(said["count"], 3);
        // The header, hashed by the asker, is the block's identifier.
        let h = &said["header"];
        let text_of = |name: &str| h[name].as_str().expect(name).to_string();
        let number_of = |name: &str| h[name].as_i64().expect(name);
        let header_only = Block {
            version: u32::try_from(number_of("version")).expect("a version"),
            height: number_of("height"),
            timestamp: number_of("timestamp"),
            prev_hash: text_of("prev_hash"),
            difficulty: number_of("difficulty"),
            guard_matrix: text_of("guard_matrix"),
            nonce: number_of("nonce"),
            uncle_hash: text_of("uncle_hash"),
            uncle_miner: text_of("uncle_miner"),
            ..Block::default()
        };
        let digest = text_of("transactions_digest");
        let block_hash = said["block_hash"].as_str().unwrap();
        assert_eq!(block_hash_with_digest(&header_only, &digest), block_hash);
        assert_eq!(
            sha256_hex(header_encoding(&header_only, &digest).as_bytes()),
            block_hash
        );
        assert_eq!(block_hash, held.hash);
        // The transaction as sent, and its digest worked out from it.
        let sent = serde_json::to_vec(&said["transaction"]).unwrap();
        let transaction = decode_transfer_from_peer(&sent).expect("the transaction");
        assert_eq!(transaction.id, *id);
        let content = content_digest(&network, &transaction);
        assert_eq!(said["content_digest"], content.as_str());
        // And the path, from that digest to the digest in the header.
        let path: Vec<String> = said["path"]
            .as_array()
            .expect("a path")
            .iter()
            .map(|hash| hash.as_str().unwrap().to_string())
            .collect();
        assert_eq!(path.len(), 2 - usize::from(place == 2), "place {place}");
        assert!(holds(&digest, &content, place, 3, &path), "place {place}");
        // At no other place, and with no other transaction.
        assert!(!holds(&digest, &content, (place + 1) % 3, 3, &path));
        assert!(!holds(&digest, &sha256_hex(b"another"), place, 3, &path));
    }
    // A block of its reward alone: the path is empty and holds.
    let reward = &mined.node.keeper.block_at(1).unwrap().transactions[0]
        .id
        .clone();
    let answer = get(
        &pages,
        "203.0.113.5:1",
        &format!("/proof?height=1&tx={reward}"),
    );
    let said: serde_json::Value = serde_json::from_str(&body(&answer)).expect("JSON");
    assert_eq!(said["count"], 1);
    assert_eq!(said["tip_height"], 3);
    assert_eq!(said["path"].as_array().map(Vec::len), Some(0));
    assert!(holds(
        said["header"]["transactions_digest"].as_str().unwrap(),
        said["content_digest"].as_str().unwrap(),
        0,
        1,
        &[]
    ));
}

#[test]
fn a_proof_that_cannot_be_given_is_refused_in_words() {
    let (mined, ids) = a_block_of_three();
    let pages = pages_of(&mined);
    let asked = |target: &str| {
        let answer = get(&pages, "203.0.113.5:1", target);
        (answer.status, body(&answer))
    };
    let said = |words: &str| format!("{{\"error\":\"{words}\"}}\n");
    let how = "give height, the block's height as a whole number from nought up, and tx, the transaction's name";
    for target in [
        "/proof".to_string(),
        "/proof?height=3".to_string(),
        format!("/proof?tx={}", ids[1]),
        format!("/proof?height=-1&tx={}", ids[1]),
        format!("/proof?height=three&tx={}", ids[1]),
        "/proof?height=3&tx=".to_string(),
        format!("/proof?height=3&tx={}", "a".repeat(257)),
    ] {
        assert_eq!(asked(&target), (400, said(how)), "{target}");
    }
    assert_eq!(
        asked(&format!("/proof?height=4&tx={}", ids[1])),
        (404, said("this node has no block at that height"))
    );
    // In another block, or in none.
    assert_eq!(
        asked(&format!("/proof?height=2&tx={}", ids[1])),
        (
            404,
            said("the block at that height holds no transaction of that name")
        )
    );
    assert_eq!(
        asked("/proof?height=3&tx=no-such-transaction"),
        (
            404,
            said("the block at that height holds no transaction of that name")
        )
    );
    // The first block of all has no tree of its transactions.
    let first = mined.node.keeper.block_at(0).unwrap().transactions[0]
        .id
        .clone();
    assert_eq!(
        asked(&format!("/proof?height=0&tx={first}")),
        (
            404,
            said(
                "blocks at that height have no root of their transactions on this network, so there is no proof to give"
            )
        )
    );
    // The page only reads.
    let raw =
        "POST /proof?height=3&tx=x HTTP/1.1\r\nHost: node.example\r\nContent-Length: 0\r\n\r\n";
    let request = request_from_bytes(raw.as_bytes(), "203.0.113.5:1").expect("a request");
    let answer = pages.answer(&request, &mut BodyInMemory(Vec::new()));
    assert_eq!(answer.status, 405);
    assert_eq!(header(&answer, "Allow"), "GET, HEAD");
}

// The CVN Testnet names no height for the root, so its blocks have none.
#[test]
fn a_network_without_the_root_gives_no_proof() {
    let mut mined = start_test_node("cvn_testnet");
    let at = mined.network().genesis_timestamp + 100;
    let reward = mined
        .extend_test_chain(at + 45, &test_address("miner"), &[])
        .transactions[0]
        .id
        .clone();
    let pages = pages_of(&mined);
    let answer = get(
        &pages,
        "203.0.113.5:1",
        &format!("/proof?height=1&tx={reward}"),
    );
    assert_eq!(answer.status, 404);
    assert_eq!(
        body(&answer),
        "{\"error\":\"blocks at that height have no root of their transactions on this network, so there is no proof to give\"}\n"
    );
}
