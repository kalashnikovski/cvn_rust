//! Mining at a pool: what is read from the fast miner's output, the line
//! printed now and then, and how the fast miner is kept running.
//!
//! The fast miner is stood in for by this test program itself, started
//! again to run one of the two tests at the end, which are otherwise
//! passed over.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_node::start::fast_miner::{OfTheMachine, Times};
use cvn_node::start::pool_mine::{
    AtThePool, FAILURES_BORNE, Figures, PAGE_AT_MOST, PAGE_WITHIN, PoolAccount, PoolFacts,
    PoolMinerState, REPEAT_AFTER, SAID_KEPT_AT_MOST, SPEED_FRESHNESS, hashes_text, pool_account_at,
    pool_facts_problem, pool_miner_report, pool_page_address_of, pool_says, read_pool_facts,
    run_pool_miner_once, supervise_pool_miner,
};
use cvn_wallet::nodes::{Answer, Web};

const TAKEN: &str = "[2026-12-12 10:00:05.120]  cpu      accepted (1/0) diff 2500 (31 ms)";
const SPEED: &str =
    "[2026-12-12 10:00:10.000]  miner    speed 10s/60s/15m 1234.5 1200.0 n/a H/s max 1300.0 H/s";
const USE_POOL: &str =
    "[2026-12-12 10:00:00.500]  net      use pool pool.example.org:28083  203.0.113.20";

fn figures(state: &PoolMinerState, now: Instant) -> Figures {
    state.figures(now)
}

// Go: `poolMinerState.read`.
#[test]
fn the_first_share_the_pool_takes_is_told_and_the_rest_are_counted() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        state.read(USE_POOL, now),
        Some("Connected to the pool.".to_string())
    );
    assert_eq!(
        state.read(TAKEN, now),
        Some(
            "The pool accepted this machine's first share. From here on it has a part in the blocks the pool finds."
                .to_string()
        )
    );
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  cpu      accepted (2/0) diff 2500 (29 ms)",
            now
        ),
        None
    );
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:07.000]  CPU      ACCEPTED (3/0) diff 2500",
            now
        ),
        None
    );
    // Work handed out is not worth a line.
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  net      new job from pool.example.org:28083 diff 2500 algo rx/0 height 5",
            now
        ),
        None
    );
    let read = figures(&state, now);
    assert_eq!(
        (read.connected, read.taken, read.late, read.refused),
        (true, 3, 0, 0)
    );
    // What only looks like it is no share.
    for line in [
        "unaccepted (4/0)",
        "accepted (/0)",
        "accepted (4/)",
        "accepted 4/0",
        "accepted (4-0)",
    ] {
        state.read(&format!("[2026-12-12 10:00:08.000]  cpu      {line}"), now);
    }
    assert_eq!(figures(&state, now).taken, 3);
}

// Go: `poolMinerState.read`, the `poolMinerRejected` case.
#[test]
fn a_share_that_came_too_late_is_counted_without_a_word_and_a_refused_one_is_told() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  cpu      rejected (0/1) diff 2500 \"Stale share\" (20 ms)",
            now
        ),
        None
    );
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  cpu      rejected (0/2) diff 2500 \"job is STALE\"",
            now
        ),
        None
    );
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  cpu      rejected (0/3) diff 2500 \"Low difficulty share\" (20 ms)",
            now
        ),
        Some("The pool refused a share: Low difficulty share".to_string())
    );
    // The same complaint is not printed twice within two minutes, and is
    // counted each time.
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  cpu      rejected (0/4) diff 2500 \"Low difficulty share\" (20 ms)",
            now + Duration::from_secs(60)
        ),
        None
    );
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:06.000]  cpu      rejected (0/5) diff 2500 \"Low difficulty share\" (20 ms)",
            now + REPEAT_AFTER
        ),
        Some("The pool refused a share: Low difficulty share".to_string())
    );
    // No reason given, and one that would steer the terminal.
    assert_eq!(
        state.read("[2026-12-12 10:00:09.000]  cpu      rejected (0/6)", now),
        Some("The pool refused a share.".to_string())
    );
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:09.000]  cpu      rejected (0/7) \"gone\u{1b}[2J\u{202e}dab\"",
            now
        ),
        Some("The pool refused a share: gone [2J dab".to_string())
    );
    let read = figures(&state, now);
    assert_eq!((read.taken, read.late, read.refused), (0, 2, 5));
}

// The third round of outside review, part R11, M-01 (the Go program has it
// too): the fast miner's lines were searched through for the words, and
// what a pool says is printed in them in quotes. A pool could say a share
// was taken, or that this machine is faster than it is, and hide a share it
// refused. A line is read only as the fast miner writes it: its time
// stamp, the part of the miner that speaks, and then the words, from the
// first to the last.
#[test]
fn what_a_pool_says_in_a_line_of_the_fast_miner_is_not_taken_for_the_line() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    state.read(
        "[2026-12-12 10:00:00.000]  net      pool.example.org:28083 login error: \"accepted (1/0)\"",
        now,
    );
    let read = figures(&state, now);
    assert_eq!((read.connected, read.taken), (false, 0));
    state.read(
        "[2026-12-12 10:00:01.000]  cpu      rejected (0/1) diff 1000 \"speed 10s/60s/15m 99999.0 99999.0 99999.0 H/s\" (20 ms)",
        now,
    );
    let read = figures(&state, now);
    assert_eq!((read.speed, read.refused), (None, 1));
    // Nor a line that is not of the fast miner's form at all.
    for line in [
        "accepted (1/0) diff 2500 (31 ms)",
        "use pool pool.example.org:28083",
        "speed 10s/60s/15m 99999.0 99999.0 99999.0 H/s max 99999.0 H/s",
        "[2026-12-12 10:00:02.000]  cpu      share accepted (1/0) diff 2500",
        "[2026-12-12 10:00:02.000]  cpu      accepted (1/0) diff 2500 (31 ms) \"or so\"",
        "[soon]  cpu      accepted (1/0) diff 2500 (31 ms)",
    ] {
        state.read(line, now);
    }
    let read = figures(&state, now);
    assert_eq!(
        (read.connected, read.taken, read.speed, read.refused),
        (false, 0, None, 1)
    );
    // A pool's word for a share it took that came too late is its own.
    state.read(USE_POOL, now);
    state.read(
        "[2026-12-12 10:00:03.000]  net      pool.example.org:28083 read error: \"stale; connect error\"",
        now,
    );
    assert!(!figures(&state, now).connected);
    state.read(USE_POOL, now);
    state.read(
        "[2026-12-12 10:00:04.000]  cpu      rejected (0/2) diff 1000 \"connect error, end of file\" (20 ms)",
        now,
    );
    assert!(figures(&state, now).connected);
}

// The third round of outside review, part R11, M-02 (the Go program has it
// too): work kept no longer is answered "unknown or expired job", which
// is work the chain moved past as much as a stale one; and what was said
// was remembered for two minutes however much of it there was.
#[test]
fn work_the_pool_no_longer_keeps_is_counted_as_late_and_what_was_said_is_held_to_a_limit() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        state.read(
            "[2026-12-12 10:00:01.000]  cpu      rejected (0/1) diff 2500 \"unknown or expired job\" (20 ms)",
            now
        ),
        None
    );
    let read = figures(&state, now);
    assert_eq!((read.late, read.refused), (1, 0));

    let first = "[2026-12-12 10:00:02.000]  net      pool.example.org:28083 error: \"the first\"";
    assert!(state.read(first, now).is_some());
    for number in 0..SAID_KEPT_AT_MOST {
        let line = format!(
            "[2026-12-12 10:00:03.000]  net      pool.example.org:28083 error: \"number {number}\""
        );
        assert!(state.read(&line, now + Duration::from_secs(1)).is_some());
    }
    // The oldest was let go of to make room, and is said again.
    assert!(state.read(first, now + Duration::from_secs(2)).is_some());
}

// Go: `poolMinerState.read`, the last part, and `figures`.
#[test]
fn a_miner_that_lost_its_pool_is_not_connected_and_its_speed_is_shown_while_fresh() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    state.read(USE_POOL, now);
    assert_eq!(state.read(SPEED, now), None);
    assert_eq!(figures(&state, now).speed, Some(1234.5));
    assert_eq!(
        figures(&state, now + SPEED_FRESHNESS - Duration::from_millis(1)).speed,
        Some(1234.5)
    );
    assert_eq!(figures(&state, now + SPEED_FRESHNESS).speed, None);

    for trouble in [
        "[2026-12-12 10:00:06.000]  net      pool.example.org:28083 connect error: \"connection refused\"",
        "[2026-12-12 10:00:06.000]  net      pool.example.org:28083 read error: \"end of file\"",
        "[2026-12-12 10:00:06.000]  net      no active pools, stop mining",
    ] {
        state.read(USE_POOL, now);
        assert!(figures(&state, now).connected);
        state.read(trouble, now);
        assert!(!figures(&state, now).connected, "{trouble}");
    }
}

// Go: `poolMinerReport` and `hashesText`.
#[test]
fn the_report_gives_the_speed_and_the_shares() {
    assert_eq!(hashes_text(0.0), "0 H/s");
    assert_eq!(hashes_text(9_999.4), "9999 H/s");
    assert_eq!(hashes_text(10_000.0), "10.00 kH/s");
    assert_eq!(hashes_text(12_345.0), "12.35 kH/s");

    let state = PoolMinerState::default();
    let now = Instant::now();
    assert_eq!(
        pool_miner_report(&state, None, now),
        "Not connected to the pool at the moment; the fast miner keeps trying · Accepted Shares 0"
    );
    state.read(USE_POOL, now);
    assert_eq!(
        pool_miner_report(&state, None, now),
        "Connected · Accepted Shares 0"
    );
    state.read(SPEED, now);
    state.read(TAKEN, now);
    assert_eq!(
        pool_miner_report(&state, None, now),
        "1234 H/s · Accepted Shares 1"
    );
    state.read(
        "[2026-12-12 10:00:11.000]  cpu      rejected (1/1) diff 2500 \"stale\" (20 ms)",
        now,
    );
    assert_eq!(
        pool_miner_report(&state, None, now),
        "1234 H/s · Accepted Shares 1, Stale Shares 1"
    );
    state.read(
        "[2026-12-12 10:00:12.000]  cpu      rejected (1/2) diff 2500 \"bad\" (20 ms)",
        now,
    );
    assert_eq!(
        pool_miner_report(&state, None, now),
        "1234 H/s · Accepted Shares 1, Stale Shares 1, Refused Shares 1"
    );
    // A speed no longer fresh is not shown as the speed.
    assert_eq!(
        pool_miner_report(&state, None, now + SPEED_FRESHNESS),
        "Connected · Accepted Shares 1, Stale Shares 1, Refused Shares 1"
    );
}

// ---------------------------------------------------------------------------
// Reading the pool's page
// ---------------------------------------------------------------------------

/// A pool's page that gives one answer, and keeps what it was asked.
struct OnePage {
    status: u16,
    body: String,
    whole: bool,
    asked: Mutex<Vec<String>>,
}

impl OnePage {
    fn saying(body: &str) -> OnePage {
        OnePage {
            status: 200,
            body: body.to_string(),
            whole: true,
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl Web for OnePage {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        assert_eq!((within, at_most), (PAGE_WITHIN, PAGE_AT_MOST + 1));
        self.asked.lock().unwrap().push(url.to_string());
        // No more than was asked for, as the way to a node gives.
        let body: Vec<u8> = self
            .body
            .bytes()
            .take(usize::try_from(at_most).expect("a length"))
            .collect();
        Some(Answer {
            status: self.status,
            body,
            whole: self.whole,
        })
    }

    fn post_json(
        &self,
        _url: &str,
        _body: &[u8],
        _within: Duration,
        _at_most: u64,
    ) -> Result<Answer, String> {
        Err("nothing is handed to a pool's page".to_string())
    }
}

/// Nobody answers.
struct NoPage;

impl Web for NoPage {
    fn get(&self, _url: &str, _within: Duration, _at_most: u64) -> Option<Answer> {
        None
    }

    fn post_json(
        &self,
        _url: &str,
        _body: &[u8],
        _within: Duration,
        _at_most: u64,
    ) -> Result<Answer, String> {
        Err("nobody answers".to_string())
    }
}

const AT: &str = "http://pool.example.org:28081";

/// A Go pool's page, in part: the fields a miner reads and some it does
/// not, with the empty lists as the Go program writes them.
const GO_PAGE: &str = r#"{"network":"devnet","pool_address":"CVN_pool","fee_percent":0,"work_port":28083,"window_blocks":2,"share_seconds":30,"height":812,"network_difficulty":51234,"miners_connected":3,"speed_hashes_per_second":12345.5,"speed":"12.35 kH/s","blocks_found":7,"confirm_blocks":100,"minimum_payment":"1","payment_fee":"0.001","smallest_payment":"0.002","pay_any_amount_after_hours":12,"payments":null,"blocks":null,"addresses":null,"time":1796000000}
"#;

// Go: `poolPageAddressOf`: the page is on the pool's machine, on the port
// every node of the network answers questions on.
#[test]
fn the_pools_page_is_on_the_pools_machine_at_the_nodes_port() {
    for (target, page) in [
        ("pool.example.org:28083", "http://pool.example.org:28081"),
        ("203.0.113.20:4444", "http://203.0.113.20:28081"),
        ("[2001:db8::5]:28083", "http://[2001:db8::5]:28081"),
    ] {
        assert_eq!(pool_page_address_of(target, 28081), page);
    }
}

// Go: `poolPageRead` into `poolFacts`, `poolFactsProblem`, and the lines
// of `RunPoolMiner` that begin "The pool says".
#[test]
fn what_a_pool_says_of_itself_is_read_from_its_page_and_shown() {
    let web = OnePage::saying(GO_PAGE);
    let facts = read_pool_facts(&web, AT).expect("the pool's facts");
    assert_eq!(
        *web.asked.lock().unwrap(),
        ["http://pool.example.org:28081/pool.json"]
    );
    assert_eq!(
        facts,
        PoolFacts {
            network: "devnet".to_string(),
            pool_address: "CVN_pool".to_string(),
            fee_percent: 0,
            miners: 3,
            speed: 12345.5,
            blocks_found: 7,
            minimum_payment: "1".to_string(),
            confirm_blocks: 100,
            smallest_payment: "0.002".to_string(),
            pay_any_amount_after_hours: 12,
        }
    );
    assert_eq!(pool_facts_problem(&facts, "devnet"), None);
    assert_eq!(
        pool_says(&facts, "CVN_mine"),
        [
            " The pool says: 3 miner(s) connected, 12.35 kH/s, 7 block(s) found so far. It takes no fee",
            "                and pays every address it owes 1 CVN or more.",
            "                An address it has not paid for 12 hours is paid whatever it is owed, from 0.002 CVN up.",
        ]
    );

    // A pool of an earlier version says less, and one that keeps a part
    // says so.
    let older = PoolFacts {
        fee_percent: 2,
        smallest_payment: String::new(),
        pay_any_amount_after_hours: 0,
        ..facts.clone()
    };
    let lines = pool_says(&older, "CVN_mine");
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with("It keeps 2% of each block"), "{lines:?}");

    // The pool's own address: a pool run by this program takes no work
    // for it, and the owner is told before the fast miner is.
    let lines = pool_says(&facts, "CVN_pool");
    assert_eq!(lines.len(), 5);
    assert!(lines[3].contains("the pool's own address"), "{lines:?}");
}

// Go: `poolFactsProblem`. What the pool calls its network is shown
// plainly: it comes from somewhere else.
#[test]
fn a_pool_of_another_network_is_refused() {
    let page = GO_PAGE.replace("\"devnet\"", "\"main\\u001b[2Jnet\\u202e\"");
    let facts = read_pool_facts(&OnePage::saying(&page), AT).expect("the pool's facts");
    assert_eq!(
        pool_facts_problem(&facts, "devnet").as_deref(),
        Some(
            "That pool is on the network \"main [2Jnet\" and this program was started for \"devnet\".\n   Start again with --network and the pool's network, and a mining address of that network."
        )
    );
}

// Go: `poolPageRead`: only an answer of 200 that is the whole of a record
// is read.
#[test]
fn a_page_that_is_no_pools_gives_nothing() {
    assert_eq!(
        read_pool_facts(&NoPage, AT),
        Err("it did not answer".to_string())
    );
    let mut not_there = OnePage::saying("{\"error\":\"this node is not a pool\"}\n");
    not_there.status = 404;
    assert_eq!(
        read_pool_facts(&not_there, AT),
        Err("it answered 404".to_string())
    );
    // The third round of outside review, part R11, M-02 (the Go program
    // has it too): an answer cut off on its way was taken for one longer
    // than a pool's, and one longer than that, read to the limit, for a
    // whole page.
    let mut cut_short = OnePage::saying(GO_PAGE);
    cut_short.whole = false;
    assert_eq!(
        read_pool_facts(&cut_short, AT),
        Err("its answer was cut off on its way".to_string())
    );
    let page_of = |length: usize| {
        let mut long = GO_PAGE.to_string();
        long.push_str(&" ".repeat(length - long.len()));
        long
    };
    let longest = usize::try_from(PAGE_AT_MOST).expect("a length");
    read_pool_facts(&OnePage::saying(&page_of(longest)), AT).expect("a page as long as may be");
    assert_eq!(
        read_pool_facts(&OnePage::saying(&page_of(longest + 1)), AT),
        Err("its answer was longer than any pool's".to_string())
    );
    for no_record in [
        "",
        "<html>",
        "[]",
        "null",
        // A field of the wrong kind refuses the whole, as the Go
        // program's reader does.
        r#"{"network":7}"#,
        r#"{"network":"devnet","miners_connected":"3"}"#,
        r#"{"network":"devnet","blocks_found":1.5}"#,
        r#"{"network":"devnet","blocks_found":[1]}"#,
    ] {
        assert_eq!(
            read_pool_facts(&OnePage::saying(no_record), AT),
            Err("its answer is not a pool's page".to_string()),
            "{no_record}"
        );
    }
    // A name is matched whatever its capitals, and what is not said is
    // nought, as the Go program reads a record.
    let sparse = read_pool_facts(
        &OnePage::saying(r#"{"Network":"devnet","extra":{"a":[1]}}"#),
        AT,
    )
    .expect("a sparse record");
    assert_eq!(sparse.network, "devnet");
    assert_eq!((sparse.miners, sparse.speed), (0, 0.0));
}

// The Go program prints whatever figures a page gives.
#[test]
fn figures_no_pool_could_have_are_not_believed() {
    for (name, figure) in [
        ("miners_connected", "-5"),
        ("blocks_found", "-1"),
        ("fee_percent", "250"),
        ("fee_percent", "-1"),
        ("confirm_blocks", "-100"),
        ("pay_any_amount_after_hours", "-12"),
        ("speed_hashes_per_second", "1e300"),
        ("speed_hashes_per_second", "-1"),
    ] {
        let page = format!("{{\"network\":\"devnet\",\"{name}\":{figure}}}");
        assert_eq!(
            read_pool_facts(&OnePage::saying(&page), AT),
            Err("its figures are none a pool could have".to_string()),
            "{page}"
        );
    }
    // A number too large to be one at all is no record.
    assert!(
        read_pool_facts(
            &OnePage::saying(r#"{"network":"devnet","speed_hashes_per_second":1e999}"#),
            AT
        )
        .is_err()
    );
    // What it says in words is shown plainly and cut short.
    let facts = PoolFacts {
        minimum_payment: format!("1\u{1b}[2J{}", "9".repeat(200)),
        ..PoolFacts::default()
    };
    let lines = pool_says(&facts, "CVN_mine");
    assert!(!lines[1].contains('\u{1b}'), "{lines:?}");
    assert!(lines[1].len() < 100, "{lines:?}");
}

// Go: `poolAccountAt`.
#[test]
fn what_a_pool_says_of_one_address_is_read_from_its_page() {
    let answer = |address: &str, owed: &str| {
        format!(
            "{{\"address\":\"{address}\",\"window_work\":100,\"window_percent\":25,\"last_share\":0,\"earned\":\"3\",\"in_block\":\"1\",\"in_block_units\":100000000,\"in_block_waiting\":\"0.5\",\"in_block_waiting_units\":50000000,\"owed\":\"1.5\",\"pending\":\"0.25\",\"paid\":\"0.25\",\"earned_units\":300000000,\"owed_units\":{owed},\"pending_units\":25000000,\"paid_units\":25000000}}\n"
        )
    };
    let web = OnePage::saying(&answer("CVN_mine", "150000000"));
    let account = pool_account_at(&web, AT, "CVN_mine").expect("the account");
    assert_eq!(
        *web.asked.lock().unwrap(),
        ["http://pool.example.org:28081/pool.json?address=CVN_mine"]
    );
    assert_eq!(
        account,
        PoolAccount {
            in_block_units: 100_000_000,
            in_block_waiting_units: 50_000_000,
            owed_units: 150_000_000,
            pending_units: 25_000_000,
            paid_units: 25_000_000,
        }
    );

    // An answer for another address, or with a figure below nought, is
    // none; and so is no answer.
    assert_eq!(pool_account_at(&web, AT, "CVN_other"), None);
    let below = OnePage::saying(&answer("CVN_mine", "-1"));
    assert_eq!(pool_account_at(&below, AT, "CVN_mine"), None);
    assert_eq!(pool_account_at(&NoPage, AT, "CVN_mine"), None);
    let mut refused = OnePage::saying(&answer("CVN_mine", "1"));
    refused.status = 400;
    assert_eq!(pool_account_at(&refused, AT, "CVN_mine"), None);

    // What is no address still makes a question that can be asked.
    let odd = OnePage::saying("{}");
    assert_eq!(pool_account_at(&odd, AT, "not an address&x=1"), None);
    assert_eq!(
        *odd.asked.lock().unwrap(),
        ["http://pool.example.org:28081/pool.json?address=not%20an%20address%26x%3D1"]
    );
}

// Go: `poolMinerReport`, the part about the address.
#[test]
fn the_report_says_what_the_pool_has_for_this_address() {
    let state = PoolMinerState::default();
    let now = Instant::now();
    state.read(USE_POOL, now);
    let mut account = PoolAccount {
        in_block_units: 100_000_000,
        in_block_waiting_units: 50_000_000,
        owed_units: 150_000_000,
        pending_units: 25_000_000,
        paid_units: 0,
    };
    assert_eq!(
        pool_miner_report(&state, Some(&account), now),
        "Connected · Accepted Shares 0 · blocks have paid this address 1.5 CVN (0.5 of it in blocks still waiting to be sure); the pool owes it 1.5 CVN, has 0.25 CVN on its way and has paid 0 CVN"
    );
    account.in_block_waiting_units = 0;
    assert_eq!(
        pool_miner_report(&state, Some(&account), now),
        "Connected · Accepted Shares 0 · blocks have paid this address 1 CVN; the pool owes it 1.5 CVN, has 0.25 CVN on its way and has paid 0 CVN"
    );
    // Two figures that are each as large as a figure can be do not wrap
    // round to a debt.
    account.in_block_units = i64::MAX;
    account.in_block_waiting_units = i64::MAX;
    assert!(!pool_miner_report(&state, Some(&account), now).contains("address -"));
}

// ---------------------------------------------------------------------------
// Keeping the fast miner running
// ---------------------------------------------------------------------------

type Said = Arc<Mutex<Vec<String>>>;

fn around(stop: &Arc<AtomicBool>) -> (Arc<AtThePool>, Said) {
    let said: Said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let mut machine = OfTheMachine::plain();
    machine.times = Times {
        restart_pause: Duration::from_millis(10),
        ..Times::default()
    };
    let around = Arc::new(AtThePool {
        state: Arc::new(PoolMinerState::default()),
        say: Box::new(move |line| heard.lock().unwrap().push(line.to_string())),
        machine,
        stop: Arc::clone(stop),
    });
    (around, said)
}

/// This test program, and what makes it run one test that is otherwise
/// passed over, printing what the test prints.
fn stand_in(test: &str) -> (PathBuf, Vec<String>) {
    let arguments = [
        "--ignored",
        "--exact",
        test,
        "--nocapture",
        "--test-threads",
        "1",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    (std::env::current_exe().expect("this program"), arguments)
}

// Go: `runPoolMinerOnce` and `supervisePoolMiner`: what the miner prints is
// read, a miner that ends is started again, and one that ends three times
// within seconds of starting is given up on.
#[test]
fn a_fast_miner_that_keeps_ending_is_started_again_and_then_given_up_on() {
    let stop = Arc::new(AtomicBool::new(false));
    let (around, said) = around(&stop);
    let (path, arguments) = stand_in("stands_in_for_a_fast_miner_that_ends");
    assert_eq!(run_pool_miner_once(&path, &arguments, &around), Ok(()));
    let read = around.state.figures(Instant::now());
    assert_eq!((read.connected, read.taken, read.refused), (true, 2, 1));
    {
        let said = said.lock().unwrap();
        let lines: Vec<&str> = said.iter().map(String::as_str).collect();
        // The test program's own last line follows these.
        assert!(lines.len() >= 3, "{lines:?}");
        assert!(
            lines[0].ends_with(" [POOL] Connected to the pool."),
            "{lines:?}"
        );
        assert!(
            lines[1].ends_with(" [POOL] The pool accepted this machine's first share. From here on it has a part in the blocks the pool finds."),
            "{lines:?}"
        );
        assert!(
            lines[2].ends_with(" [POOL] The pool refused a share: Low difficulty share"),
            "{lines:?}"
        );
    }
    said.lock().unwrap().clear();

    assert_eq!(
        supervise_pool_miner(&path, &arguments, &around),
        Some("it stopped".to_string())
    );
    // A miner that is not running is not connected.
    assert!(!around.state.figures(Instant::now()).connected);
    let again = said
        .lock()
        .unwrap()
        .iter()
        .filter(|line| {
            line.ends_with(" [POOL] The fast miner is not running (it stopped). Starting it again.")
        })
        .count();
    assert_eq!(again, usize::try_from(FAILURES_BORNE).unwrap() - 1);

    // A program that cannot be started at all.
    let nowhere = path.with_file_name("no such program here");
    let reason = supervise_pool_miner(&nowhere, &arguments, &around).expect("given up on");
    assert_ne!(reason, "it stopped");
}

// Not in the Go program, which mines until it is closed: mining that is
// ended stops the fast miner and does not start it again.
#[test]
fn mining_that_is_ended_stops_the_fast_miner() {
    let stop = Arc::new(AtomicBool::new(false));
    let (around, said) = around(&stop);
    let (path, arguments) = stand_in("stands_in_for_a_fast_miner_that_runs_on");
    let ending = {
        let (around, stop) = (Arc::clone(&around), Arc::clone(&stop));
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(20);
            while !around.state.figures(Instant::now()).connected && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            stop.store(true, Ordering::SeqCst);
        })
    };
    let started = Instant::now();
    assert_eq!(supervise_pool_miner(&path, &arguments, &around), None);
    ending.join().expect("the thread that ends it");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(
        !said
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("Starting it again")),
        "{:?}",
        said.lock().unwrap()
    );
}

#[test]
#[ignore = "run by the tests above, as a stand-in for the fast miner"]
fn stands_in_for_a_fast_miner_that_ends() {
    // The test program writes the name of the test before this, on the
    // same line: the fast miner's lines begin on lines of their own.
    println!();
    println!("{USE_POOL}");
    println!("{TAKEN}");
    println!("[2026-12-12 10:00:06.000]  cpu      accepted (2/0) diff 2500 (30 ms)");
    println!(
        "[2026-12-12 10:00:06.000]  cpu      rejected (2/1) diff 2500 \"Low difficulty share\" (20 ms)"
    );
}

#[test]
#[ignore = "run by the tests above, as a stand-in for the fast miner"]
fn stands_in_for_a_fast_miner_that_runs_on() {
    // The test program writes the name of the test before this, on the
    // same line: the fast miner's lines begin on lines of their own.
    println!();
    println!("{USE_POOL}");
    std::thread::sleep(Duration::from_secs(60));
}

// Not in the Go program, whose patterns are looked for anywhere in a line.
// On Windows the fast miner ends each line it writes into a pipe with
// "\r\r\n", not "\r\n" (seen on Melbourne, 16 December 2026): its shares were
// read as nothing, and the line printed now and then said "Accepted Shares 0"
// for hours while the pool took them all.
#[test]
fn a_share_on_a_line_ended_with_two_carriage_returns_is_counted() {
    let stop = Arc::new(AtomicBool::new(false));
    let (around, said) = around(&stop);
    let (path, arguments) = stand_in("stands_in_for_a_fast_miner_on_windows");
    assert_eq!(run_pool_miner_once(&path, &arguments, &around), Ok(()));
    let read = around.state.figures(Instant::now());
    assert_eq!(
        (read.connected, read.taken, read.refused),
        (true, 2, 0),
        "{:?}",
        said.lock().unwrap()
    );
}

#[test]
#[ignore = "run by the test above, as a stand-in for the fast miner"]
fn stands_in_for_a_fast_miner_on_windows() {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    // The test program writes the name of the test before this, on the
    // same line: the fast miner's lines begin on lines of their own.
    write!(out, "\r\r\n").unwrap();
    write!(out, "{USE_POOL}\r\r\n").unwrap();
    write!(out, "{TAKEN}\r\r\n").unwrap();
    write!(
        out,
        "[2026-12-16 19:34:05.261]  cpu      accepted (2/0) diff 50000 (1573 ms)\r\r\n"
    )
    .unwrap();
    out.flush().unwrap();
}
