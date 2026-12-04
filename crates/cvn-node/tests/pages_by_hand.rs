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
    Body, BodyInMemory, Limits, Request, Response, Site, http_date, request_from_bytes, serve,
};
use cvn_store::Table;

use common::{cvn, generate_key_pair, signed_test_transfer, test_address};
use node::{Mined, start_test_node};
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
    // `http.Error` puts its own kind of content in place of the page's.
    assert_eq!(
        header(&refused, "Content-Type"),
        "text/plain; charset=utf-8"
    );
    assert_eq!(header(&refused, "X-Content-Type-Options"), "nosniff");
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
        assert_eq!(header(&busy, "Content-Type"), "text/plain; charset=utf-8");
        assert_eq!(header(&busy, "X-Content-Type-Options"), "nosniff");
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

/// The one limit the Go program does not have: so many connections are
/// served at once, and one more waits to be let in until another ends.
/// (A connection costs the Go program a few kilobytes, and this one a
/// thread.)
#[test]
fn no_more_connections_are_served_at_once_than_the_limit_and_one_more_waits() {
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
    let mut third = connect(serving.address());
    third.write_all(ASK).unwrap();
    third
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let mut byte = [0u8; 1];
    assert!(
        third.read(&mut byte).is_err(),
        "a third connection was served beside two"
    );
    // One of the two ends: the third is let in and answered.
    first.shutdown(Shutdown::Both).unwrap();
    drop(first);
    third
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    assert_eq!(one_answer(&mut third), "here");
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
