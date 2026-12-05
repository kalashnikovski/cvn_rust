//! What the answers recorded from the Go program do not reach, in
//! `cvn_net::bitcoin_peers`: waits, the number of connections kept, the order
//! of addresses, the real fetch from an explorer, and the exact bytes of the
//! two messages this program makes up.
//!
//! These are not translated from Go tests, and not held to a recording.
//! Each figure was worked out by hand from the Go code named beside the test
//! (`node/bitcoin_peers.go` and `node/anchor_wait.go`), and not from the Rust.
//! Every wait is shortened with `Patience`, and nothing here reaches past
//! 127.0.0.1.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::bitcoin::BITCOIN_ANCHOR_EASIEST_BITS;
use cvn_net::bitcoin_peers::{
    ANCHOR_SOURCES, BITCOIN_LOOKUP_NAMES, BitcoinFollower, BitcoinPeer, BitcoinSetting,
    BitcoinSources, Patience, PeerError, Reached, TheInternet, anchor_from_source, bitcoin_message,
    get_from_explorer, get_through, greeting, headers_of_reply, headers_request, look_up_anchor,
    read_bitcoin_message, read_count, write_count,
};

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// An address on this machine where nothing listens.
fn nothing_listens() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    drop(listener);
    address
}

// ---------------------------------------------------------------------------
// Computers on the Bitcoin network, played on this machine
// ---------------------------------------------------------------------------

/// A computer that accepts every call and says nothing, ever.
fn accepts_and_stays_silent() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            held.push(stream);
        }
    });
    address
}

/// A computer that sends a small unrelated message every `period` and never
/// greets.
fn chatters_every(period: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                for _ in 0..100 {
                    std::thread::sleep(period);
                    if stream
                        .write_all(&bitcoin_message("sendheaders", &[]))
                        .is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
    address
}

/// A computer that greets after `delay`, and then either answers each
/// question for headers with "no more" or says nothing.
fn computer(delay: Duration, answers_headers: bool, connections: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            connections.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let Ok(mut reading) = stream.try_clone() else {
                    return;
                };
                while let Ok((command, _)) = read_bitcoin_message(&mut reading) {
                    match command.as_slice() {
                        b"version" => {
                            std::thread::sleep(delay);
                            let mut said = bitcoin_message("version", &[0u8; 86]);
                            said.extend(bitcoin_message("verack", &[]));
                            let _ = stream.write_all(&said);
                        }
                        b"getheaders" if answers_headers => {
                            let _ = stream.write_all(&bitcoin_message("headers", &[0]));
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    address
}

/// A look-up of computers that gives the same list each time and counts how
/// often it is asked. It knows no explorer.
struct Listing {
    peers: Vec<String>,
    finds: AtomicUsize,
}

impl Listing {
    fn of(peers: Vec<String>) -> Self {
        Listing {
            peers,
            finds: AtomicUsize::new(0),
        }
    }
}

impl BitcoinSources for Listing {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        self.finds.fetch_add(1, Ordering::SeqCst);
        self.peers.clone()
    }

    fn explorers(&self) -> Vec<String> {
        Vec::new()
    }

    fn get(&self, _url: &str, _at_most: u64) -> Option<Vec<u8>> {
        None
    }
}

/// A follower of the real Bitcoin's starting block, for a height far ahead.
fn follower_with(patience: Patience) -> BitcoinFollower {
    BitcoinFollower::with_patience(1_000_000, &BitcoinSetting::default(), patience)
        .expect("a follower")
}

fn is_a_fault_of_the_connection(outcome: &Result<BitcoinPeer, PeerError>) -> bool {
    matches!(outcome, Err(PeerError::Line(_)))
}

// ---------------------------------------------------------------------------
// The waits
// ---------------------------------------------------------------------------

// Go: `conn.SetDeadline(time.Now().Add(10 * time.Second))` in
// `connectBitcoinPeer`, after the call is made.
#[test]
fn a_computer_that_never_answers_the_greeting_is_given_up_on_when_the_greeting_time_is_over() {
    let address = accepts_and_stays_silent();
    let patience = Patience {
        greeting: Duration::from_millis(500),
        ..Patience::default()
    };
    let started = Instant::now();
    let outcome = BitcoinPeer::connect(&address, &patience, now());
    let took = started.elapsed();
    assert!(
        is_a_fault_of_the_connection(&outcome),
        "a computer that never greeted was kept"
    );
    assert!(
        took >= Duration::from_millis(450),
        "given up on after only {took:?}"
    );
    assert!(
        took < Duration::from_millis(1500),
        "given up on only after {took:?}"
    );
}

// Go: `headersAfter` begins with
// `p.conn.SetDeadline(time.Now().Add(20 * time.Second))`.
#[test]
fn a_computer_that_never_answers_the_question_for_headers_is_given_up_on_when_the_time_for_headers_is_over()
 {
    let address = computer(Duration::ZERO, false, Arc::new(AtomicUsize::new(0)));
    let patience = Patience {
        headers: Duration::from_millis(500),
        ..Patience::default()
    };
    let mut peer =
        BitcoinPeer::connect(&address, &patience, now()).expect("the greeting is answered at once");
    let started = Instant::now();
    let outcome = peer.headers_after(&[]);
    let took = started.elapsed();
    assert!(
        matches!(outcome, Err(PeerError::Line(_))),
        "an answer was made up out of nothing"
    );
    assert!(
        took >= Duration::from_millis(450),
        "given up on after only {took:?}"
    );
    assert!(
        took < Duration::from_millis(1500),
        "given up on only after {took:?}"
    );
    peer.close();
}

// Go: `fromBitcoinNetwork` closes a computer whose `headersAfter` fails and
// does not keep it in `f.peers`.
#[test]
fn a_follower_that_asked_a_computer_that_stayed_silent_has_no_connection_left() {
    let address = computer(Duration::ZERO, false, Arc::new(AtomicUsize::new(0)));
    let follower = follower_with(Patience {
        headers: Duration::from_millis(400),
        ..Patience::default()
    });
    let sources = Listing::of(vec![address]);
    let started = Instant::now();
    let tip = follower.advance(&sources);
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "the round took {:?}",
        started.elapsed()
    );
    assert_eq!(follower.connected(), 0, "a silent computer was kept");
    assert_eq!(
        tip,
        BitcoinSetting::default().start_height,
        "headers came from nowhere"
    );
}

// Go: `conn.SetDeadline` is set once in `connectBitcoinPeer`, so every
// message of the greeting shares it.
#[test]
fn the_time_for_the_greeting_is_one_span_for_the_whole_greeting_and_not_one_for_each_message() {
    // 7 messages arrive in the 700 ms. Had each message its own time, the
    // loop would run on to its limit of 20 messages, two seconds, and fail
    // with "the greeting was not completed" and not with a timed-out line.
    let address = chatters_every(Duration::from_millis(100));
    let patience = Patience {
        greeting: Duration::from_millis(700),
        ..Patience::default()
    };
    let started = Instant::now();
    let outcome = BitcoinPeer::connect(&address, &patience, now());
    let took = started.elapsed();
    assert!(
        is_a_fault_of_the_connection(&outcome),
        "given up on, but not for want of time"
    );
    assert!(
        took >= Duration::from_millis(650),
        "given up on after only {took:?}"
    );
    assert!(
        took < Duration::from_millis(1400),
        "given up on only after {took:?}"
    );
}

#[test]
fn calling_an_address_where_nothing_listens_fails() {
    let patience = Patience {
        dial: Duration::from_secs(2),
        ..Patience::default()
    };
    let started = Instant::now();
    let outcome = BitcoinPeer::connect(&nothing_listens(), &patience, now());
    assert!(
        is_a_fault_of_the_connection(&outcome),
        "a computer that is not there was reached"
    );
    assert!(
        started.elapsed() < Duration::from_millis(3000),
        "the call took {:?}",
        started.elapsed()
    );
}

// ---------------------------------------------------------------------------
// The connections a follower keeps
// ---------------------------------------------------------------------------

// Go: `connectMore` (bitcoin_peers.go, lines 291 to 328). `missing` is
// 3 - 0, so `attempts` is 6 (line 302); the first six listed addresses are
// tried and removed from `f.addresses` (lines 306 and 307), leaving two; the
// first three to answer are kept (lines 321 and 322) and the other three are
// closed (line 324).
#[test]
fn a_follower_keeps_three_connections_when_eight_computers_answer() {
    let connections = Arc::new(AtomicUsize::new(0));
    let addresses: Vec<String> = (0..8)
        .map(|_| computer(Duration::ZERO, true, Arc::clone(&connections)))
        .collect();
    let follower = follower_with(Patience::default());
    let sources = Listing::of(addresses.clone());
    follower.advance(&sources);
    assert_eq!(follower.connected(), 3, "three are kept");
    let left = follower.addresses_to_try();
    assert_eq!(left.len(), 2, "eight listed, six tried: two are left");
    assert!(
        left.iter().all(|address| addresses.contains(address)),
        "{left:?}"
    );
    assert_eq!(
        connections.load(Ordering::SeqCst),
        6,
        "six were called and no more"
    );
    assert_eq!(sources.finds.load(Ordering::SeqCst), 1, "one look-up");

    // And what is tried first after `done` leaves the two in place after the
    // three that were connected.
    follower.done();
    let after = follower.addresses_to_try();
    assert_eq!(after.len(), 5);
    assert_eq!(after[3..], left[..]);
    assert_eq!(follower.connected(), 0);
}

// Go: `done` (bitcoin_peers.go, lines 488 to 497).
#[test]
fn after_done_the_address_of_the_one_computer_connected_is_tried_first() {
    let address = computer(Duration::ZERO, true, Arc::new(AtomicUsize::new(0)));
    let follower = follower_with(Patience::default());
    let sources = Listing::of(vec![address.clone()]);
    follower.advance(&sources);
    assert_eq!(follower.connected(), 1);
    assert!(follower.addresses_to_try().is_empty(), "it was taken off");
    follower.done();
    assert_eq!(follower.connected(), 0);
    assert_eq!(follower.addresses_to_try(), [address]);
}

// Go: `done` runs `f.addresses = append([]string{peer.address}, f.addresses...)`
// once for each peer in `f.peers`, so the last in the list ends up first.
// `f.peers` is in the order the computers answered; the first computer here
// greets 400 ms late, so it is the last in the list.
#[test]
fn after_done_the_address_of_the_computer_last_in_the_list_is_tried_first() {
    let late = computer(
        Duration::from_millis(400),
        true,
        Arc::new(AtomicUsize::new(0)),
    );
    let quick = computer(Duration::ZERO, true, Arc::new(AtomicUsize::new(0)));
    let follower = follower_with(Patience::default());
    let sources = Listing::of(vec![late.clone(), quick.clone()]);
    follower.advance(&sources);
    assert_eq!(follower.connected(), 2);
    follower.done();
    let tried = follower.addresses_to_try();
    let mut as_a_set = tried.clone();
    as_a_set.sort();
    let mut both = vec![late.clone(), quick.clone()];
    both.sort();
    assert_eq!(as_a_set, both, "both are to be tried, each once");
    assert_eq!(tried, [late, quick], "the last to answer comes first");
}

// Go: `connectMore`, line 296: `time.Since(f.lastFound) > time.Minute`.
#[test]
fn the_names_are_looked_up_again_only_when_the_time_to_find_again_has_passed() {
    let follower = follower_with(Patience {
        find_again: Duration::from_millis(300),
        ..Patience::default()
    });
    let sources = Listing::of(Vec::new());
    follower.advance(&sources);
    follower.advance(&sources);
    assert_eq!(
        sources.finds.load(Ordering::SeqCst),
        1,
        "two rounds at once make one look-up"
    );
    std::thread::sleep(Duration::from_millis(400));
    follower.advance(&sources);
    assert_eq!(
        sources.finds.load(Ordering::SeqCst),
        2,
        "after the time, a second look-up"
    );
}

// ---------------------------------------------------------------------------
// The real fetch from an explorer
// ---------------------------------------------------------------------------

/// Plays a web server on this machine. `answer` is given each connection
/// after the request has been read up to its blank line.
fn serve_http(answer: impl Fn(&mut TcpStream) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let answer = Arc::clone(&answer);
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => return,
                    }
                }
                answer(&mut stream);
            });
        }
    });
    format!("http://{address}/blocks/tip/height")
}

/// A server that answers every request with this status and body.
fn serve_answer(status: &'static str, body: &[u8]) -> String {
    let mut whole = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    whole.extend_from_slice(body);
    serve_http(move |stream| {
        let _ = stream.write_all(&whole);
    })
}

const IN_TIME: Duration = Duration::from_secs(2);

#[test]
fn an_answer_with_blank_space_round_it_comes_back_without_it() {
    let url = serve_answer("200 OK", b" \r\n\t 800000 \n");
    assert_eq!(
        get_from_explorer(&url, 4096, IN_TIME),
        Some(b"800000".to_vec())
    );
}

#[test]
fn an_answer_that_is_all_blank_space_comes_back_empty_and_not_as_nothing() {
    let url = serve_answer("200 OK", b" \n ");
    assert_eq!(get_from_explorer(&url, 4096, IN_TIME), Some(Vec::new()));
}

#[test]
fn a_not_found_answer_gives_nothing_though_it_has_a_body() {
    let url = serve_answer("404 Not Found", b"Block height out of range");
    assert_eq!(get_from_explorer(&url, 4096, IN_TIME), None);
}

#[test]
fn a_server_error_gives_nothing() {
    let url = serve_answer("500 Internal Server Error", b"try later");
    assert_eq!(get_from_explorer(&url, 4096, IN_TIME), None);
}

#[test]
fn an_answer_longer_than_asked_for_is_cut_to_what_was_asked_and_then_trimmed() {
    // Ten bytes are kept: three blanks and "hello w".
    let url = serve_answer("200 OK", b"   hello world and a good deal more");
    assert_eq!(
        get_from_explorer(&url, 10, IN_TIME),
        Some(b"hello w".to_vec())
    );
    let url = serve_answer("200 OK", &[b'a'; 5000]);
    assert_eq!(
        get_from_explorer(&url, 4096, IN_TIME),
        Some(vec![b'a'; 4096])
    );
}

#[test]
fn an_answer_sent_in_pieces_comes_back_whole() {
    let url = serve_http(|stream| {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        );
        for piece in [
            "5\r\n hell\r\n",
            "6\r\no worl\r\n",
            "3\r\nd \n\r\n",
            "0\r\n\r\n",
        ] {
            let _ = stream.write_all(piece.as_bytes());
            let _ = stream.flush();
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    assert_eq!(
        get_from_explorer(&url, 4096, IN_TIME),
        Some(b"hello world".to_vec())
    );
}

// Go: `io.ReadAll` of a body that ends before its `Content-Length` returns
// `io.ErrUnexpectedEOF`, and `anchorGetUpTo` then gives `"", false`.
#[test]
fn an_answer_cut_off_before_its_stated_length_gives_nothing() {
    let url = serve_http(|stream| {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\nConnection: close\r\n\r\nhello");
    });
    assert_eq!(get_from_explorer(&url, 4096, IN_TIME), None);
}

#[test]
fn a_server_that_accepts_and_never_answers_gives_nothing_once_the_time_is_over() {
    let url = serve_http(|_stream| std::thread::sleep(Duration::from_secs(6)));
    let started = Instant::now();
    let got = get_from_explorer(&url, 4096, Duration::from_millis(700));
    let took = started.elapsed();
    assert_eq!(got, None);
    assert!(
        took >= Duration::from_millis(600),
        "given up on after only {took:?}"
    );
    assert!(
        took < Duration::from_millis(2000),
        "given up on only after {took:?}"
    );
}

#[test]
fn an_address_where_nothing_listens_gives_nothing() {
    let url = format!("http://{}/blocks/tip/height", nothing_listens());
    let started = Instant::now();
    assert_eq!(get_from_explorer(&url, 4096, IN_TIME), None);
    assert!(started.elapsed() < Duration::from_millis(3000));
}

// ---------------------------------------------------------------------------
// Asking the explorers for the anchor
// ---------------------------------------------------------------------------

const HEADER_A: &str = "00601d3455bb9fbd966b3ea2dc42d0c22722e4c0c1729fad17210100000000000000000055087fab0c8f3f89f8bcfd4df26c504d81b0a88e04907161838c0c53001af09135edbd64943805175e955e06";
const HASH_A: &str = "00000000000000000002a7c4c1e48d76c5a37902165a270156b7a8d72728a054";

/// Three explorers that all know block 800,000, of which the last takes two
/// seconds over every answer.
struct OneSlow {
    asked_slow: Mutex<usize>,
}

impl BitcoinSources for OneSlow {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        (0..3).map(|n| format!("http://explorer{n}.test")).collect()
    }

    fn get(&self, url: &str, _at_most: u64) -> Option<Vec<u8>> {
        if url.starts_with("http://explorer2.test") {
            *self.asked_slow.lock().unwrap() += 1;
            std::thread::sleep(Duration::from_secs(2));
        }
        let (_, path) = url.split_once(".test")?;
        match path {
            "/blocks/tip/height" => Some(b"800000".to_vec()),
            "/block-height/800000" => Some(HASH_A.as_bytes().to_vec()),
            _ if path == format!("/block/{HASH_A}/header") => Some(HEADER_A.as_bytes().to_vec()),
            _ => None,
        }
    }
}

// Go: `lookUpAnchor` breaks out of its loop when one header has its votes and
// no rival could still reach them (anchor_wait.go, lines 183 to 185).
#[test]
fn looking_up_the_anchor_does_not_wait_for_a_slow_explorer_once_two_have_agreed() {
    let sources: Arc<dyn BitcoinSources> = Arc::new(OneSlow {
        asked_slow: Mutex::new(0),
    });
    let started = Instant::now();
    let (header, tip) = look_up_anchor(&sources, 800_000, BITCOIN_ANCHOR_EASIEST_BITS);
    let took = started.elapsed();
    assert_eq!(header.as_deref(), Some(HEADER_A));
    assert_eq!(tip, 800_000);
    assert!(
        took < Duration::from_millis(900),
        "waited {took:?} for a slow explorer"
    );
}

// ---------------------------------------------------------------------------
// The two messages this program makes up
// ---------------------------------------------------------------------------

// Go: `connectBitcoinPeer` (bitcoin_peers.go, lines 151 to 164).
#[test]
fn the_greeting_is_101_bytes_laid_out_as_the_go_program_lays_it_out() {
    let nonce = [1, 2, 3, 4, 5, 6, 7, 8];
    // 1,700,000,000 is 0x6553F100.
    let sent = greeting(1_700_000_000, nonce);
    assert_eq!(sent.len(), 101);
    // The version, 70015 = 0x0001117F, as int32, little-endian (line 153).
    assert_eq!(sent[0..4], [0x7f, 0x11, 0x01, 0x00]);
    // No services, as uint64 (line 154).
    assert_eq!(sent[4..12], [0u8; 8]);
    // The time, as int64, little-endian (line 155).
    assert_eq!(sent[12..20], [0x00, 0xf1, 0x53, 0x65, 0, 0, 0, 0]);
    // The other side's address and this side's: 26 noughts each (156, 157).
    assert_eq!(sent[20..46], [0u8; 26]);
    assert_eq!(sent[46..72], [0u8; 26]);
    // The nonce (lines 158 to 160).
    assert_eq!(sent[72..80], nonce);
    // The length of the name, 15, and the name (lines 151, 161, 162).
    assert_eq!(sent[80], 15);
    assert_eq!(&sent[81..96], b"/cvn-headers:1/");
    // The height, int32 nought (line 163), and the last byte, nought (164).
    assert_eq!(sent[96..100], [0u8; 4]);
    assert_eq!(sent[100], 0);

    // A time that does not read the same in either order of bytes.
    let sent = greeting(0x0102_0304_0506_0708, [0xaa; 8]);
    assert_eq!(sent[12..20], [8, 7, 6, 5, 4, 3, 2, 1]);
    assert_eq!(sent[72..80], [0xaa; 8]);
}

// Go: `headersAfter` (bitcoin_peers.go, lines 226 to 232): the version as
// uint32, the count, each hash, and 32 noughts.
#[test]
fn the_question_for_headers_with_an_empty_locator_is_the_version_a_nought_and_32_noughts() {
    let sent = headers_request(&[]);
    let mut by_hand = vec![0x7f, 0x11, 0x01, 0x00, 0x00];
    by_hand.extend_from_slice(&[0u8; 32]);
    assert_eq!(sent, by_hand);
    assert_eq!(sent.len(), 37);
}

#[test]
fn the_question_for_headers_with_one_hash_is_the_version_a_one_that_hash_and_32_noughts() {
    let hash: [u8; 32] = std::array::from_fn(|place| place as u8 + 1);
    let sent = headers_request(&[hash]);
    let mut by_hand = vec![0x7f, 0x11, 0x01, 0x00, 0x01];
    by_hand.extend_from_slice(&hash);
    by_hand.extend_from_slice(&[0u8; 32]);
    assert_eq!(sent, by_hand);
    assert_eq!(sent.len(), 69);
}

// Go: `writeCount` writes 0xfd and two bytes for 253 and more (lines 212 to
// 219).
#[test]
fn the_question_for_headers_with_253_hashes_writes_its_count_in_three_bytes() {
    let hashes = vec![[7u8; 32]; 253];
    let sent = headers_request(&hashes);
    assert_eq!(sent[4..7], [0xfd, 0xfd, 0x00]);
    assert_eq!(sent.len(), 4 + 3 + 253 * 32 + 32);
    assert_eq!(sent[7..39], [7u8; 32]);
    assert_eq!(sent[sent.len() - 32..], [0u8; 32]);
}

// ---------------------------------------------------------------------------
// What is fixed in the program
// ---------------------------------------------------------------------------

// Go: `anchorSources` (anchor_wait.go, lines 53 to 59).
#[test]
fn the_explorers_asked_are_the_five_the_go_program_asks_in_its_order() {
    assert_eq!(
        TheInternet::default().explorers(),
        [
            "https://mempool.space/api",
            "https://blockstream.info/api",
            "https://mempool.emzy.de/api",
            "https://btcscan.org/api",
            "https://mempool.ninja/api",
        ]
    );
}

// Go: `bitcoinLookupNames` (bitcoin_peers.go, lines 41 to 50).
#[test]
fn the_names_looked_up_are_the_eight_the_go_program_looks_up_in_its_order() {
    assert_eq!(
        BITCOIN_LOOKUP_NAMES,
        [
            "seed.bitcoin.sipa.be",
            "dnsseed.bluematt.me",
            "seed.bitcoin.jonasschnelli.ch",
            "seed.btc.petertodd.net",
            "seed.bitcoin.sprovoost.nl",
            "dnsseed.emzy.de",
            "seed.bitcoin.wiz.biz",
            "seed.mainnet.achownodes.xyz",
        ]
    );
}

// ---------------------------------------------------------------------------
// Figures an outside reviewer found no test held
// ---------------------------------------------------------------------------

/// A computer that hangs up as soon as it is called.
fn hangs_up_at_once() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
        }
    });
    address
}

// Go: `if len(f.addresses) < missing*2 && time.Since(f.lastFound) >
// time.Minute` in `connectMore`. With three connections missing, six
// addresses left are not fewer than twice as many, so the names are not
// looked up; none left are.
#[test]
fn the_names_are_not_looked_up_while_twice_as_many_addresses_are_left_as_are_missing() {
    let listing = Listing::of((0..12).map(|_| hangs_up_at_once()).collect());
    // No wait before the names may be looked up again, so that only the
    // number of addresses left decides.
    let follower = follower_with(Patience {
        find_again: Duration::ZERO,
        ..Patience::default()
    });
    follower.advance(&listing);
    assert_eq!(listing.finds.load(Ordering::SeqCst), 1, "none were left");
    assert_eq!(
        follower.addresses_to_try().len(),
        6,
        "twelve found, six tried"
    );
    assert_eq!(follower.connected(), 0);
    follower.advance(&listing);
    assert_eq!(listing.finds.load(Ordering::SeqCst), 1, "six were left");
    assert_eq!(follower.addresses_to_try().len(), 0);
    follower.advance(&listing);
    assert_eq!(listing.finds.load(Ordering::SeqCst), 2, "none were left");
    assert_eq!(follower.addresses_to_try().len(), 6);
}

/// An explorer that writes down how much of each answer it was asked for.
struct Measuring {
    asked: Mutex<Vec<(String, u64)>>,
    answers: Vec<(&'static str, Vec<u8>)>,
}

impl BitcoinSources for Measuring {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        vec!["http://explorer.test".to_string()]
    }

    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        let path = url.strip_prefix("http://explorer.test")?;
        self.asked.lock().unwrap().push((path.to_string(), at_most));
        self.answers
            .iter()
            .find(|(known, _)| *known == path)
            .map(|(_, answer)| answer.clone())
    }
}

// Go: `anchorGet` reads at most 4096 bytes, and `fromExplorers` asks for a
// page of blocks with `anchorGetUpTo(..., 256*1024)`. A real page of ten
// blocks is longer than 4096 bytes, so a page asked for with the small
// limit would never be read.
#[test]
fn a_small_answer_is_asked_for_up_to_4096_bytes_and_a_page_of_blocks_up_to_256_kib() {
    // A follower's round: the height, and then the page that ends there.
    let start = BitcoinSetting::default().start_height;
    let explorer = Measuring {
        asked: Mutex::new(Vec::new()),
        answers: vec![("/blocks/tip/height", (start + 1).to_string().into_bytes())],
    };
    follower_with(Patience::default()).advance(&explorer);
    assert_eq!(
        *explorer.asked.lock().unwrap(),
        vec![
            ("/blocks/tip/height".to_string(), 4096),
            (format!("/blocks/{}", start + 1), 256 * 1024),
        ]
    );
    // One block asked of an explorer: the height, the hash, the header.
    let hash = "00000000000000000002a7c4c1e48d76c5a37902165a270156b7a8d72728a054";
    let explorer = Arc::new(Measuring {
        asked: Mutex::new(Vec::new()),
        answers: vec![
            ("/blocks/tip/height", b"800000".to_vec()),
            ("/block-height/800000", hash.as_bytes().to_vec()),
        ],
    });
    let asked: Arc<dyn BitcoinSources> = explorer.clone();
    assert_eq!(
        look_up_anchor(&asked, 800_000, BITCOIN_ANCHOR_EASIEST_BITS),
        (None, 800_000)
    );
    assert_eq!(
        *explorer.asked.lock().unwrap(),
        vec![
            ("/blocks/tip/height".to_string(), 4096),
            ("/block-height/800000".to_string(), 4096),
            (format!("/block/{hash}/header"), 4096),
        ]
    );
}

// Go: the waits written out in `bitcoin_peers.go` and `anchor_wait.go`
// (`net.DialTimeout(..., 5*time.Second)`, `SetDeadline` of 10 and of 20
// seconds, the look-up's `context.WithTimeout(..., 5*time.Second)`,
// `anchorHTTPClient` with `Timeout: 10 * time.Second`, `time.Minute` in
// `connectMore`), and the constants at the head of `bitcoin_peers.go`.
#[test]
fn the_waits_and_the_figures_are_the_go_programs() {
    use cvn_net::bitcoin_peers::{
        ANCHOR_SOURCES_NEEDED, BITCOIN_AGENT_NAME, BITCOIN_HEADERS_PER_REPLY,
        BITCOIN_LARGEST_MESSAGE, BITCOIN_MAGIC, BITCOIN_PEERS_WANTED, BITCOIN_PORT,
        BITCOIN_PROTOCOL_VERSION, EXPLORER_PAGE_BYTES, EXPLORER_PAGES_PER_ROUND,
        EXPLORER_SMALL_ANSWER,
    };
    assert_eq!(
        Patience::default(),
        Patience {
            dial: Duration::from_secs(5),
            greeting: Duration::from_secs(10),
            headers: Duration::from_secs(20),
            lookup: Duration::from_secs(5),
            page: Duration::from_secs(10),
            find_again: Duration::from_secs(60),
        }
    );
    assert_eq!(BITCOIN_PORT, 8333);
    assert_eq!(BITCOIN_PROTOCOL_VERSION, 70015);
    assert_eq!(BITCOIN_HEADERS_PER_REPLY, 2000);
    assert_eq!(BITCOIN_LARGEST_MESSAGE, 1_048_576);
    assert_eq!(BITCOIN_PEERS_WANTED, 3);
    assert_eq!(BITCOIN_MAGIC, [0xf9, 0xbe, 0xb4, 0xd9]);
    assert_eq!(BITCOIN_AGENT_NAME, "/cvn-headers:1/");
    assert_eq!(ANCHOR_SOURCES_NEEDED, 2);
    assert_eq!(EXPLORER_PAGES_PER_ROUND, 60);
    assert_eq!(EXPLORER_SMALL_ANSWER, 4096);
    assert_eq!(EXPLORER_PAGE_BYTES, 262_144);
    let bitcoin = BitcoinSetting::default();
    assert_eq!(bitcoin.start_height, 975_744);
    assert_eq!(bitcoin.anchor_easiest_bits, 0x1708_59cc);
    assert_eq!(bitcoin.figures.period_blocks, 2016);
    assert_eq!(bitcoin.figures.period_seconds, 1_209_600);
    assert_eq!(bitcoin.figures.easiest_bits, 0x1d00_ffff);
    assert!(bitcoin.start_header.starts_with("00800820d8d0cab2"));
    assert!(bitcoin.start_header.ends_with("7316021700d87f1c"));
    assert_eq!(bitcoin.start_header.len(), 160);
}

// Go: `if len(f.addresses) < missing*2` in `connectMore`: with three
// connections missing and four addresses left, four is fewer than six, so
// the names are looked up again (the minute between look-ups is set to
// nothing here, so that only the number of addresses decides).
#[test]
fn the_names_are_looked_up_when_fewer_addresses_are_left_than_twice_those_missing() {
    let listing = Listing::of((0..10).map(|_| hangs_up_at_once()).collect());
    let follower = follower_with(Patience {
        find_again: Duration::ZERO,
        ..Patience::default()
    });
    follower.advance(&listing);
    assert_eq!(listing.finds.load(Ordering::SeqCst), 1);
    assert_eq!(follower.addresses_to_try().len(), 4, "ten found, six tried");
    follower.advance(&listing);
    assert_eq!(listing.finds.load(Ordering::SeqCst), 2, "four were left");
    assert_eq!(
        follower.addresses_to_try().len(),
        8,
        "four left and ten found, six tried"
    );
}

// Go: `if height <= bitcoinStart.Height { return nil }` in
// `newBitcoinFollower`: a height can be counted up to only if it is after
// the starting block.
#[test]
fn only_a_height_after_the_starting_block_can_be_followed_to() {
    let bitcoin = BitcoinSetting::default();
    assert!(BitcoinFollower::new(bitcoin.start_height - 1, &bitcoin).is_none());
    assert!(BitcoinFollower::new(bitcoin.start_height, &bitcoin).is_none());
    assert!(BitcoinFollower::new(bitcoin.start_height + 1, &bitcoin).is_some());
    assert!(BitcoinFollower::new(0, &bitcoin).is_none());
    assert!(BitcoinFollower::new(-5, &bitcoin).is_none());
}

// Go: `if !ok || !isLowerHex(hash, 64) { return "", tip, false }` in
// `anchorFromSource`: an explorer whose hash for the height is not 64
// small hex digits is not asked for a header at all.
#[test]
fn an_explorer_whose_hash_is_no_hash_is_not_asked_for_the_header() {
    let lower = "00000000000000000002a7c4c1e48d76c5a37902165a270156b7a8d72728a054";
    for hash in [
        lower.to_uppercase(),
        lower[..63].to_string(),
        format!("{lower}0"),
    ] {
        let explorer = Arc::new(Measuring {
            asked: Mutex::new(Vec::new()),
            answers: vec![
                ("/blocks/tip/height", b"800000".to_vec()),
                ("/block-height/800000", hash.clone().into_bytes()),
            ],
        });
        let asked: Arc<dyn BitcoinSources> = explorer.clone();
        assert_eq!(
            look_up_anchor(&asked, 800_000, BITCOIN_ANCHOR_EASIEST_BITS),
            (None, 800_000)
        );
        let paths: Vec<String> = explorer
            .asked
            .lock()
            .unwrap()
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        assert_eq!(
            paths,
            vec!["/blocks/tip/height", "/block-height/800000"],
            "after the hash {hash}"
        );
    }
}

/// Two explorers that both say Bitcoin is at one height, and write down
/// which of them was asked.
struct TwoExplorers {
    tip: i64,
    asked: Mutex<Vec<String>>,
}

impl BitcoinSources for TwoExplorers {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        vec![
            "http://first.test".to_string(),
            "http://second.test".to_string(),
        ]
    }

    fn get(&self, url: &str, _at_most: u64) -> Option<Vec<u8>> {
        self.asked.lock().unwrap().push(url.to_string());
        url.ends_with("/blocks/tip/height")
            .then(|| self.tip.to_string().into_bytes())
    }

    fn shuffled(&self, list: Vec<String>) -> Vec<String> {
        list
    }
}

// Go: `if f.chain.tipHeight() >= theirTip { break }` at the foot of the loop
// over the explorers in `fromExplorers`: once one explorer has shown this
// node to be as far as Bitcoin, the others are not asked. An explorer that
// is behind does not end the round.
#[test]
fn the_next_explorer_is_not_asked_once_one_has_nothing_more() {
    let start = BitcoinSetting::default().start_height;
    let explorers = TwoExplorers {
        tip: start,
        asked: Mutex::new(Vec::new()),
    };
    follower_with(Patience::default()).advance(&explorers);
    assert_eq!(
        *explorers.asked.lock().unwrap(),
        vec!["http://first.test/blocks/tip/height"]
    );
}

// Go: `if response.StatusCode != http.StatusOK { return "", false }` in
// `anchorGetUpTo`: only the plain "done" counts. An answer that says the
// thing was made, taken, or is given in part is no fault of the web, and
// still gives nothing.
#[test]
fn an_answer_that_is_not_plainly_done_gives_nothing_though_it_is_no_fault() {
    for status in [
        "201 Created",
        "202 Accepted",
        "203 Non-Authoritative Information",
        "206 Partial Content",
        "299 Whatever",
    ] {
        let url = serve_answer(status, b"845");
        assert_eq!(get_from_explorer(&url, 4096, IN_TIME), None, "{status}");
    }
    let url = serve_answer("200 OK", b"845");
    assert_eq!(
        get_from_explorer(&url, 4096, IN_TIME),
        Some(b"845".to_vec())
    );
}

// ---------------------------------------------------------------------------
// Explorers over HTTPS
// ---------------------------------------------------------------------------

/// A server on this machine that answers every caller in the clear with
/// "done" and one number, and its port.
fn a_server_in_the_clear() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
            let mut asked = [0u8; 2048];
            let _ = stream.read(&mut asked);
            let end = String::from_utf8(vec![13, 10]).expect("a line end");
            let answer = format!(
                "HTTP/1.1 200 OK{end}Content-Length: 6{end}Connection: close{end}{end}846123"
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    port
}

// Go: `anchorGetUpTo` asks with Go's own HTTP client, which speaks TLS to an
// `https://` address and holds the far end to a certificate. A server that
// answers in the clear at such an address has given no certificate at all,
// and nothing it says is taken. The same server asked at `http://` is
// answered as before.
#[test]
fn an_explorer_at_an_https_address_that_answers_in_the_clear_gives_no_answer() {
    let port = a_server_in_the_clear();
    assert_eq!(
        get_from_explorer(
            &format!("http://127.0.0.1:{port}/api/blocks/tip/height"),
            64,
            IN_TIME
        ),
        Some(b"846123".to_vec()),
        "set-up: the server answers in the clear"
    );
    assert_eq!(
        get_from_explorer(
            &format!("https://127.0.0.1:{port}/api/blocks/tip/height"),
            64,
            IN_TIME
        ),
        None,
        "an answer in the clear was taken at an https address"
    );
}

// Every explorer the program names, asked for Bitcoin's height as a waiting
// node asks it (Go: `anchorTipHeight`), over HTTPS with the system's list
// of certificate authorities. A node needs two of them to agree, so two
// must answer. It reaches real explorers over the internet, so it is not
// run unasked.
#[test]
#[ignore = "asks real block explorers over the internet"]
fn the_explorers_the_program_names_answer_over_https() {
    let mut answered = Vec::new();
    for source in ANCHOR_SOURCES {
        let url = format!("{source}/blocks/tip/height");
        let height = get_from_explorer(&url, 64, Duration::from_secs(20))
            .and_then(|answer| String::from_utf8(answer).ok())
            .and_then(|text| text.parse::<i64>().ok());
        println!("{source}: {height:?}");
        if let Some(height) = height {
            assert!(
                height > 900_000,
                "{source} says Bitcoin is at block {height}"
            );
            answered.push(source);
        }
    }
    assert!(
        answered.len() >= 2,
        "only {answered:?} answered, and a node needs two explorers to agree"
    );
}

// ---------------------------------------------------------------------------
// Proxies, and being sent elsewhere
// ---------------------------------------------------------------------------

fn line_end() -> String {
    String::from_utf8(vec![13, 10]).expect("a line end")
}

/// Plays a proxy on this machine: it keeps the first line of whatever each
/// caller sends, and answers "done" with one number to a caller that asks
/// as a web proxy is asked. It gives its address and what it was sent.
fn a_proxy() -> (String, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&sent);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            // What a caller sends may come in pieces: it is read until a
            // blank line, or until nothing more comes for a moment.
            let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
            let blank_line = [13u8, 10, 13, 10];
            let mut asked = Vec::new();
            let mut piece = [0u8; 2048];
            while !asked.ends_with(&blank_line) {
                match stream.read(&mut piece) {
                    Ok(count) if count > 0 => asked.extend_from_slice(&piece[..count]),
                    _ => break,
                }
            }
            kept.lock().unwrap().push(asked.clone());
            if asked.starts_with(b"GET ") {
                let end = line_end();
                let answer = format!(
                    "HTTP/1.1 200 OK{end}Content-Length: 6{end}Connection: close{end}{end}846123"
                );
                let _ = stream.write_all(answer.as_bytes());
            }
        }
    });
    (address, sent)
}

// An address asked through a web proxy is asked of the proxy and never
// called straight. The proxy is asked for a tunnel to the address
// (`CONNECT host:port`), which is how Go's client asks for an `https://`
// address, and every explorer is one. (For a plain `http://` address Go's
// client asks the proxy for the page itself; this library asks for a tunnel
// there too. Nothing in the program asks an `http://` address through a
// proxy.) The address here is one set aside for examples: it is only named
// to the proxy, which gives no tunnel, so there is no answer.
#[test]
fn an_address_asked_through_a_web_proxy_is_asked_of_the_proxy_and_not_called_straight() {
    let (proxy, sent) = a_proxy();
    let answer = get_through(
        "https://203.0.113.9/api/blocks/tip/height",
        64,
        IN_TIME,
        Some(&format!("http://{proxy}")),
    );
    assert_eq!(
        answer, None,
        "an answer came though the proxy gave no tunnel"
    );
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "the proxy was asked {} times", sent.len());
    let first = String::from_utf8_lossy(&sent[0]);
    assert!(
        first.starts_with("CONNECT 203.0.113.9:443 HTTP/1.1"),
        "the proxy was sent {first:?}"
    );
}

// Go: a proxy written `socks5://` is spoken to as a SOCKS proxy. Its first
// byte is 5, the version, and the address asked for is never called
// straight. The proxy here hangs up after the greeting, so there is no
// answer: the point is that the caller went to the proxy and nowhere else.
#[test]
fn an_address_asked_through_a_socks_proxy_is_never_called_straight() {
    let (proxy, sent) = a_proxy();
    // What would answer if it were called straight.
    let straight = serve_answer("200 OK", b"846123");
    assert_eq!(
        get_through(&straight, 64, IN_TIME, None),
        Some(b"846123".to_vec()),
        "set-up: the server answers when called straight"
    );
    let answer = get_through(&straight, 64, IN_TIME, Some(&format!("socks5://{proxy}")));
    assert_eq!(answer, None, "an answer came though the proxy gave none");
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "the proxy was called {} times", sent.len());
    assert_eq!(
        sent[0].first(),
        Some(&5),
        "the proxy was sent {:?}",
        sent[0]
    );
}

// A proxy the program cannot speak to gives no answer, and the address is
// not called straight: an owner who named a proxy would rather have no
// answer than be asked for without it.
#[test]
fn a_proxy_that_cannot_be_used_gives_no_answer_and_nothing_is_called_straight() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let url = serve_http(move |stream| {
        counted.fetch_add(1, Ordering::SeqCst);
        let end = line_end();
        let _ = stream.write_all(
            format!("HTTP/1.1 200 OK{end}Content-Length: 1{end}Connection: close{end}{end}7")
                .as_bytes(),
        );
    });
    assert_eq!(
        get_through(&url, 64, IN_TIME, Some("ftp://proxy.example:21")),
        None
    );
    assert_eq!(asked.load(Ordering::SeqCst), 0, "the address was called");
    assert_eq!(get_through(&url, 64, IN_TIME, None), Some(b"7".to_vec()));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

// Go: `http.Client` with no `CheckRedirect` stops after ten requests: the
// address and nine it was sent on to. A server that always sends the caller
// on is asked ten times, and there is no answer.
#[test]
fn a_server_that_always_sends_the_caller_on_is_asked_ten_times_and_gives_no_answer() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let url = serve_http(move |stream| {
        let nth = counted.fetch_add(1, Ordering::SeqCst);
        let end = line_end();
        let _ = stream.write_all(
            format!(
                "HTTP/1.1 302 Found{end}Location: /again/{nth}{end}Content-Length: 0{end}Connection: close{end}{end}"
            )
            .as_bytes(),
        );
    });
    assert_eq!(get_through(&url, 64, Duration::from_secs(5), None), None);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        10,
        "how often the server was asked"
    );
}

// And one that sends the caller on once is followed, as Go's client
// follows it.
#[test]
fn a_server_that_sends_the_caller_on_once_is_followed() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let url = serve_http(move |stream| {
        let nth = counted.fetch_add(1, Ordering::SeqCst);
        let end = line_end();
        let answer = if nth == 0 {
            format!(
                "HTTP/1.1 301 Moved Permanently{end}Location: /elsewhere{end}Content-Length: 0{end}Connection: close{end}{end}"
            )
        } else {
            format!("HTTP/1.1 200 OK{end}Content-Length: 6{end}Connection: close{end}{end}846123")
        };
        let _ = stream.write_all(answer.as_bytes());
    });
    assert_eq!(
        get_through(&url, 64, IN_TIME, None),
        Some(b"846123".to_vec())
    );
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

// ---------------------------------------------------------------------------
// Where the Rust program reads a computer on the Bitcoin network, and an
// explorer's height, more strictly than the Go program, on purpose
// (numbers 80 and 81 in `PARITY.md`). Worked out by hand from how Bitcoin
// writes a count and a reply of headers.
// ---------------------------------------------------------------------------

// Number 80. Go: `writeCount` writes 0xfd and the lowest two bytes whatever
// the count's size, so 65,536 comes out as fd 00 00, which reads as nought.
// Bitcoin writes a count in one byte below 253, in two after 0xfd up to
// 65,535, in four after 0xfe up to 4,294,967,295, and in eight after 0xff.
#[test]
fn a_count_is_written_as_bitcoin_writes_a_count_of_any_size() {
    for (count, by_hand) in [
        (0usize, vec![0x00]),
        (252, vec![0xfc]),
        (253, vec![0xfd, 0xfd, 0x00]),
        (65_535, vec![0xfd, 0xff, 0xff]),
        // 65,536 is 0x00010000 and 70,000 is 0x00011170.
        (65_536, vec![0xfe, 0x00, 0x00, 0x01, 0x00]),
        (70_000, vec![0xfe, 0x70, 0x11, 0x01, 0x00]),
        (4_294_967_295, vec![0xfe, 0xff, 0xff, 0xff, 0xff]),
        // 4,294,967,296 is 0x0000000100000000.
        (
            4_294_967_296,
            vec![0xff, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00],
        ),
    ] {
        let mut written = Vec::new();
        write_count(&mut written, count);
        assert_eq!(written, by_hand, "{count}");
        // And it is read back as the count it was, with nothing left over.
        assert_eq!(
            read_count(&written),
            Some((count as u64, &[][..])),
            "{count} read back"
        );
    }
}

// Number 80, in the question itself. Go: `headersAfter` writes the count of
// blocks named with `writeCount`.
#[test]
fn the_question_for_headers_with_65536_hashes_writes_its_count_in_five_bytes() {
    let hashes = vec![[7u8; 32]; 65_536];
    let sent = headers_request(&hashes);
    assert_eq!(sent[4..9], [0xfe, 0x00, 0x00, 0x01, 0x00]);
    assert_eq!(sent.len(), 4 + 5 + 65_536 * 32 + 32);
    assert_eq!(sent[9..41], [7u8; 32]);
    assert_eq!(sent[sent.len() - 32..], [0u8; 32]);
}

/// A reply of headers: the count given, and after each header the byte
/// given for it.
fn reply_of(count: u8, headers: &[([u8; 80], u8)]) -> Vec<u8> {
    let mut reply = vec![count];
    for (header, after) in headers {
        reply.extend_from_slice(header);
        reply.push(*after);
    }
    reply
}

// Number 80. Go: `headersAfter` takes 80 bytes for each header the count
// says there is and steps over the byte after it, whatever that byte is,
// and does not ask whether anything is left. In Bitcoin that byte is a
// count of transactions that is always nought, and the reply ends with it.
#[test]
fn a_reply_of_headers_is_taken_only_if_it_is_laid_out_as_bitcoin_lays_one_out() {
    let (first, second) = ([0x11u8; 80], [0x22u8; 80]);
    let cannot_be_read =
        |reply: &[u8]| matches!(headers_of_reply(reply), Err(PeerError::HeadersCannotBeRead));
    // As Bitcoin's own nodes send it.
    assert_eq!(
        headers_of_reply(&reply_of(2, &[(first, 0), (second, 0)])).expect("a reply as Bitcoin's"),
        [first.to_vec(), second.to_vec()]
    );
    assert_eq!(
        headers_of_reply(&[0]).expect("a reply of no headers"),
        Vec::<Vec<u8>>::new()
    );
    // The count after a header is not nought: after the first, after the
    // last, and the largest a byte holds.
    assert!(cannot_be_read(&reply_of(2, &[(first, 1), (second, 0)])));
    assert!(cannot_be_read(&reply_of(2, &[(first, 0), (second, 1)])));
    assert!(cannot_be_read(&reply_of(1, &[(first, 0xff)])));
    // Bytes after the last header: one byte, and a whole header more than
    // the count says.
    let mut one_more = reply_of(2, &[(first, 0), (second, 0)]);
    one_more.push(0);
    assert!(cannot_be_read(&one_more));
    assert!(cannot_be_read(&reply_of(1, &[(first, 0), (second, 0)])));
    assert!(cannot_be_read(&[0, 0]));
    // Too short was never taken, by either program.
    assert!(cannot_be_read(&reply_of(2, &[(first, 0)])));
    assert!(cannot_be_read(&[]));
}

/// A computer that greets, and answers each question for headers with the
/// reply given.
fn computer_that_replies(reply: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let reply = reply.clone();
            std::thread::spawn(move || {
                let Ok(mut reading) = stream.try_clone() else {
                    return;
                };
                while let Ok((command, _)) = read_bitcoin_message(&mut reading) {
                    match command.as_slice() {
                        b"version" => {
                            let mut said = bitcoin_message("version", &[0u8; 86]);
                            said.extend(bitcoin_message("verack", &[]));
                            let _ = stream.write_all(&said);
                        }
                        b"getheaders" => {
                            let _ = stream.write_all(&bitcoin_message("headers", &reply));
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    address
}

// Number 80. A reply that is not taken is no answer from that computer, as
// any other reply that cannot be read is: Go's `fromBitcoinNetwork` closes
// the computer and does not count it as one that answered. The Go program
// reads "no headers, and one byte more" as no headers, keeps the computer,
// and says the Bitcoin network answered.
#[test]
fn a_computer_whose_reply_is_not_taken_has_not_answered_and_is_not_kept() {
    let follower = follower_with(Patience::default());
    let listing = Listing::of(vec![computer_that_replies(vec![0, 0])]);
    follower.advance(&listing);
    assert_eq!(follower.source(), Reached::Nobody);
    assert_eq!(follower.connected(), 0, "the computer was kept");
    follower.done();

    // Set-up: the same computer with a reply as Bitcoin's own nodes send it
    // has answered, and is kept.
    let follower = follower_with(Patience::default());
    let listing = Listing::of(vec![computer_that_replies(vec![0])]);
    follower.advance(&listing);
    assert_eq!(follower.source(), Reached::BitcoinNetwork);
    assert_eq!(follower.connected(), 1);
    follower.done();
}

// Number 80. Go: `connectBitcoinPeer` sends an acknowledgement each time a
// greeting arrives. A computer that greets twice and then acknowledges is
// sent this program's greeting and, by the Go program, two acknowledgements.
#[test]
fn a_second_greeting_is_not_acknowledged_again() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address").to_string();
    let (heard, hears) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let Ok(mut reading) = stream.try_clone() else {
            return;
        };
        let mut commands = Vec::new();
        while let Ok((command, _)) = read_bitcoin_message(&mut reading) {
            if command == b"version" {
                let mut said = bitcoin_message("version", &[0u8; 86]);
                said.extend(bitcoin_message("version", &[0u8; 86]));
                said.extend(bitcoin_message("verack", &[]));
                let _ = stream.write_all(&said);
            }
            commands.push(String::from_utf8_lossy(&command).into_owned());
        }
        let _ = heard.send(commands);
    });
    let peer = BitcoinPeer::connect(&address, &Patience::default(), now())
        .expect("the greeting is completed");
    // What was sent is given time to arrive before the line is cut.
    std::thread::sleep(Duration::from_millis(50));
    peer.close();
    let commands = hears
        .recv_timeout(Duration::from_secs(10))
        .expect("the computer's account of what it heard");
    assert_eq!(commands, ["version", "verack"]);
}

/// Two explorers that both know block 800,000, each saying Bitcoin has
/// reached the height given for it.
struct Saying {
    heights: [&'static str; 2],
}

impl BitcoinSources for Saying {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        (0..2).map(|n| format!("http://explorer{n}.test")).collect()
    }

    fn get(&self, url: &str, _at_most: u64) -> Option<Vec<u8>> {
        let (place, path) = url.strip_prefix("http://explorer")?.split_once(".test")?;
        match path {
            "/blocks/tip/height" => Some(
                self.heights[place.parse::<usize>().ok()?]
                    .as_bytes()
                    .to_vec(),
            ),
            "/block-height/800000" => Some(HASH_A.as_bytes().to_vec()),
            _ if path == format!("/block/{HASH_A}/header") => Some(HEADER_A.as_bytes().to_vec()),
            _ => None,
        }
    }
}

// Number 81. Go: `anchorFromSource` keeps what `strconv.ParseInt` gives back
// with a fault: 9,223,372,036,854,775,807 for a number too large for 64
// bits, also with other bytes after the digits, since Go's reader stops
// where the number grows too large. `lookUpAnchor` then gives that as the
// height Bitcoin has reached. Both explorers must answer before two can
// agree, so the height is the higher of the two they give.
#[test]
fn a_height_too_large_for_64_bits_is_no_height_when_one_block_is_asked_of_several_explorers() {
    const LARGEST: &str = "9223372036854775807";
    for (heights, reached) in [
        // The other explorer's height is the one that counts.
        (["99999999999999999999", "800000"], 800_000),
        (["800000", "99999999999999999999x"], 800_000),
        // One more than the largest number there is, and with a sign.
        (["9223372036854775808", "799990"], 799_990),
        (["+9223372036854775808", "799990"], 799_990),
        // Neither says a height that can be read: nought, as when neither
        // says anything.
        (["99999999999999999999", "99999999999999999999 1"], 0),
        (["18446744073709551616.5", "-99999999999999999999"], 0),
        // The largest number there is fits, and is taken as before.
        ([LARGEST, "800000"], i64::MAX),
    ] {
        let sources: Arc<dyn BitcoinSources> = Arc::new(Saying { heights });
        let (header, tip) = look_up_anchor(&sources, 800_000, BITCOIN_ANCHOR_EASIEST_BITS);
        assert_eq!(tip, reached, "{heights:?}");
        // The block itself is taken all the same: both explorers hold it.
        assert_eq!(header.as_deref(), Some(HEADER_A), "{heights:?}");
        for (place, said) in heights.iter().enumerate() {
            let (_, its_height) = anchor_from_source(
                sources.as_ref(),
                &format!("http://explorer{place}.test"),
                800_000,
                BITCOIN_ANCHOR_EASIEST_BITS,
            );
            // By hand: a height is taken only if it is a whole number that
            // fits 64 bits.
            let by_hand = match *said {
                "800000" => 800_000,
                "799990" => 799_990,
                LARGEST => i64::MAX,
                _ => 0,
            };
            assert_eq!(its_height, by_hand, "{said}");
        }
    }
}
