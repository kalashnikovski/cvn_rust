//! What the wallet sends to a web proxy, and what it makes of the proxy's
//! answer, held to Go's own web client.
//!
//! `vectors/wallet_proxy.json` was written by
//! `node/answer_key_wallet_proxy_test.go` in the Go project. For each case
//! it holds what Go's client sent, byte for byte, to a stand-in proxy that
//! gave fixed answers, and what the client made of them. The same stand-in
//! is put up here and the Rust wallet's web calls
//! (`cvn_net::wallet_web`) are asked the same.
//!
//! Compared: how many requests the proxy was sent; of each, its first
//! line, its body, and what it says under `Host`, `Authorization`,
//! `Proxy-Authorization`, `Content-Type` and `Content-Length`; and the
//! answer the wallet ends with.
//!
//! Not compared, since the Rust program does these otherwise on purpose
//! (see `web_proxy.rs`): how the program names itself, whether it asks for
//! a compressed answer, and whether it says which page sent it on.
//!
//! One case is not as Go's (`NOT_ASKED`): an address with a space or a
//! letter outside ASCII. Go sends those bytes as they are; the Rust
//! program sends no such first line, to a proxy or to a node. The wallet
//! never has such an address to ask (`address_as_asked` in `cvn-wallet`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_net::proxy::ProxySettings;
use cvn_net::wallet_web::{get_with, post_json_with};
use serde_json::Value;

const NOT_ASKED: [&str; 1] = ["a page whose address has a space and letters outside ASCII"];

/// What Go marks an answer with whose body broke off: this, then Go's
/// words for how, then `]`. The Rust wallet says only that the answer is
/// not whole.
const BROKE_OFF: &str = " [and then: ";

const WITHIN: Duration = Duration::from_secs(6);
const AT_MOST: u64 = 1 << 20;
const SEED: &str = "http://seed.cvn.test:28081/block";

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("no text called {name}"))
}

/// A stand-in on this machine, for a proxy or for a node. It keeps what it
/// is sent, and answers each request in turn with the bytes given, the
/// last for every request after. One request to a connection.
struct StandIn {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl StandIn {
    fn sent(&self) -> Vec<String> {
        self.requests.lock().expect("the requests").clone()
    }
}

fn stand_in(replies: Vec<Vec<u8>>) -> StandIn {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&requests);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let Ok(read_side) = stream.try_clone() else {
                continue;
            };
            let mut reader = BufReader::new(read_side);
            let (mut raw, mut length) = (Vec::new(), 0_usize);
            loop {
                let mut line = Vec::new();
                if reader.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
                    break;
                }
                raw.extend(&line);
                let as_text = String::from_utf8_lossy(&line).into_owned();
                if let Some((name, value)) = as_text.trim_end().split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
                if line == b"\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            if reader.read_exact(&mut body).is_err() {
                continue;
            }
            raw.extend(&body);
            let reply = {
                let mut kept = kept.lock().expect("the requests");
                kept.push(String::from_utf8_lossy(&raw).into_owned());
                replies[(kept.len() - 1).min(replies.len() - 1)].clone()
            };
            let _ = stream.write_all(&reply);
        }
    });
    StandIn { port, requests }
}

/// The settings of a machine whose web proxy is at this port.
fn proxy_at(port: u16) -> ProxySettings {
    ProxySettings {
        http: format!("http://127.0.0.1:{port}"),
        ..ProxySettings::default()
    }
}

/// An answer with a body of a told length, after which the line is closed.
fn answer(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn points_to(place: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {place}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
    .into_bytes()
}

/// What is said under a name in the head of a request, or "(not said)".
fn said(request: &str, name: &str) -> String {
    let head = request.split("\r\n\r\n").next().unwrap_or("");
    head.split("\r\n")
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .find(|(found, _)| found.eq_ignore_ascii_case(name))
        .map_or(String::from("(not said)"), |(_, value)| {
            value.trim().to_string()
        })
}

/// The parts of a request that must be as Go's.
fn compared(request: &str) -> Vec<String> {
    let (head, body) = request.split_once("\r\n\r\n").unwrap_or((request, ""));
    let mut parts = vec![head.split("\r\n").next().unwrap_or("").to_string()];
    for name in [
        "Host",
        "Authorization",
        "Proxy-Authorization",
        "Content-Type",
        "Content-Length",
    ] {
        parts.push(format!("{name}: {}", said(request, name)));
    }
    parts.push(format!("body: {body}"));
    parts
}

#[test]
fn what_a_proxy_is_sent_and_what_is_made_of_its_answer_are_as_go_s() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vectors/wallet_proxy.json"
    );
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("the file"))
        .expect("the answers are JSON");
    let cases = file["answers"].as_array().expect("the cases");
    let (mut differing, mut requests, mut not_asked, mut named) = (Vec::new(), 0, 0, 0);
    for case in cases {
        let name = text(case, "name");
        let replies: Vec<Vec<u8>> = case["replies"]
            .as_array()
            .expect("the replies")
            .iter()
            .map(|reply| reply.as_str().expect("a reply").as_bytes().to_vec())
            .collect();
        let proxy = stand_in(replies);
        let settings = ProxySettings {
            http: text(case, "proxy").replace("PORT", &proxy.port.to_string()),
            ..ProxySettings::default()
        };
        let url = text(case, "url");
        let got = match text(case, "method") {
            "GET" => get_with(&settings, url, WITHIN, AT_MOST),
            "POST" => {
                let body = text(case, "body").as_bytes();
                post_json_with(&settings, url, body, WITHIN, AT_MOST).ok()
            }
            other => panic!("{name}: a method the wallet does not use: {other}"),
        };
        let sent = proxy.sent();

        if NOT_ASKED.contains(&name) {
            assert!(
                got.is_none() && sent.is_empty(),
                "{name}: the Rust wallet was to ask nothing; it sent {sent:?} and got {got:?}"
            );
            not_asked += 1;
            continue;
        }

        let go_sent: Vec<&str> = case["requests"]
            .as_array()
            .expect("the requests")
            .iter()
            .map(|request| request.as_str().expect("a request"))
            .collect();
        if sent.len() != go_sent.len() {
            differing.push(format!(
                "{name}: Go sent {} request(s), Rust {}: {sent:?}",
                go_sent.len(),
                sent.len()
            ));
            continue;
        }
        for (at, (rust, go)) in sent.iter().zip(&go_sent).enumerate() {
            requests += 1;
            named += usize::from(said(rust, "User-Agent") != "(not said)");
            if compared(rust) != compared(go) {
                differing.push(format!(
                    "{name}, request {}: Go {:?}, Rust {:?}",
                    at + 1,
                    compared(go),
                    compared(rust)
                ));
            }
        }

        let go_answer = text(case, "answer");
        let expected = if case["failed"].as_bool().expect("failed") {
            None
        } else {
            Some((
                u16::try_from(case["status"].as_u64().expect("the status")).expect("a status"),
                go_answer
                    .split_once(BROKE_OFF)
                    .map_or(go_answer, |(came, _)| came)
                    .as_bytes()
                    .to_vec(),
                !go_answer.contains(BROKE_OFF),
            ))
        };
        if got != expected {
            differing.push(format!(
                "{name}: Go ended with {expected:?}, Rust with {got:?}"
            ));
        }
    }
    assert!(
        differing.is_empty(),
        "{} differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
    assert_eq!(cases.len(), 37, "how many cases were played");
    assert_eq!(requests, 60, "how many requests were compared");
    assert_eq!(named, requests, "every request names the program");
    assert_eq!(not_asked, NOT_ASKED.len(), "how many cases ask nothing");
}

/// A node must not be able to tell a wallet behind a proxy from one that
/// asks straight by how the request names its sender.
#[test]
fn a_request_written_by_hand_names_the_program_as_the_library_does() {
    let page = answer("200 OK", "{}");
    let node = stand_in(vec![page.clone()]);
    let straight = format!("http://127.0.0.1:{}/block", node.port);
    let no_proxy = ProxySettings::default();
    assert!(get_with(&no_proxy, &straight, WITHIN, AT_MOST).is_some());
    assert!(post_json_with(&no_proxy, &straight, b"{}", WITHIN, AT_MOST).is_ok());

    let proxy = stand_in(vec![page]);
    let settings = proxy_at(proxy.port);
    assert!(get_with(&settings, SEED, WITHIN, AT_MOST).is_some());
    assert!(post_json_with(&settings, SEED, b"{}", WITHIN, AT_MOST).is_ok());

    let (straight, by_hand) = (node.sent(), proxy.sent());
    assert_eq!((straight.len(), by_hand.len()), (2, 2));
    assert!(
        straight[0].starts_with("GET /block HTTP/1.1\r\n"),
        "{straight:?}"
    );
    assert!(
        by_hand[0].starts_with("GET http://seed.cvn.test:28081/block HTTP/1.1\r\n"),
        "{by_hand:?}"
    );
    for (one, other) in straight.iter().zip(&by_hand) {
        for name in ["User-Agent", "Accept", "Accept-Encoding", "Referer"] {
            assert_eq!(said(one, name), said(other, name), "{name}");
        }
        assert_ne!(said(one, "User-Agent"), "(not said)");
    }
    // What is handed in is said to be JSON either way.
    assert_eq!(said(&straight[1], "Content-Type"), "application/json");
    assert_eq!(said(&by_hand[1], "Content-Type"), "application/json");
}

#[test]
fn a_proxy_that_never_answers_is_given_up_on_in_time() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    let held = Arc::new(Mutex::new(Vec::new()));
    let holding = Arc::clone(&held);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // Taken in and never answered.
            holding.lock().expect("the lines").push(stream);
        }
    });
    let settings = proxy_at(port);
    let short = Duration::from_millis(400);

    let begun = Instant::now();
    assert_eq!(get_with(&settings, SEED, short, AT_MOST), None);
    assert!(post_json_with(&settings, SEED, b"{}", short, AT_MOST).is_err());
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(700) && took < Duration::from_secs(5),
        "two questions of 400 ms each took {took:?}"
    );
    assert_eq!(held.lock().expect("the lines").len(), 2);
}

/// An answer that trickles in is not waited for beyond the time either:
/// the time is for the whole answer, not for each piece of it.
#[test]
fn an_answer_that_trickles_in_is_cut_off_at_the_time() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n");
            for _ in 0..200 {
                if stream.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
    let begun = Instant::now();
    let got = get_with(&proxy_at(port), SEED, Duration::from_millis(600), AT_MOST);
    let took = begun.elapsed();
    let (status, body, whole) = got.expect("the head came, so there is an answer");
    assert_eq!((status, whole), (200, false), "the body broke off");
    assert!(!body.is_empty() && body.len() < 20, "{} bytes", body.len());
    assert!(took < Duration::from_secs(3), "it took {took:?}");
}

#[test]
fn no_more_of_an_answer_is_read_than_is_asked_for() {
    let long = "x".repeat(100);
    let told = answer("200 OK", &long);
    let to_the_end = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{long}").into_bytes();
    let in_pieces = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n32\r\n{}\r\n32\r\n{}\r\n0\r\n\r\n",
        &long[..50],
        &long[50..]
    )
    .into_bytes();
    for (kind, reply) in [
        ("a told length", told),
        ("to the end", to_the_end),
        ("in pieces", in_pieces),
    ] {
        for at_most in [0_u64, 1, 49, 50, 51, 99, 100, 101, 5000] {
            let proxy = stand_in(vec![reply.clone()]);
            let settings = proxy_at(proxy.port);
            let read = usize::try_from(at_most.min(100)).expect("a small number");
            let expected = (200, long.as_bytes()[..read].to_vec(), true);
            assert_eq!(
                get_with(&settings, SEED, WITHIN, at_most),
                Some(expected.clone()),
                "{kind}, at most {at_most}"
            );
            assert_eq!(
                post_json_with(&settings, SEED, b"{}", WITHIN, at_most),
                Ok(expected),
                "{kind}, handed in, at most {at_most}"
            );
        }
    }
}

#[test]
fn an_answer_in_pieces_that_is_not_well_made_is_not_whole() {
    let pieces = |body: &str| {
        format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{body}").into_bytes()
    };
    for (what, body, read) in [
        ("it breaks off inside a piece", "5\r\nhel", "hel"),
        ("there is no last piece", "5\r\nhello\r\n", "hello"),
        (
            "a length that is no number",
            "5\r\nhello\r\nzz\r\nab\r\n0\r\n\r\n",
            "hello",
        ),
        (
            "a piece longer than it said",
            "5\r\nhelloo\r\n0\r\n\r\n",
            "hello",
        ),
        ("no length at all", "\r\n", ""),
        (
            "a length too large for a number",
            "1ffffffffffffffff\r\nhello",
            "",
        ),
    ] {
        let proxy = stand_in(vec![pieces(body)]);
        assert_eq!(
            get_with(&proxy_at(proxy.port), SEED, WITHIN, AT_MOST),
            Some((200, read.as_bytes().to_vec(), false)),
            "{what}"
        );
    }
    // Well made, with capitals in the head, a note after a length, and
    // words after the last piece.
    let proxy = stand_in(vec![
        b"HTTP/1.1 200 OK\r\nTRANSFER-ENCODING: Chunked\r\n\r\nA;x=y\r\n0123456789\r\n0\r\nLast: word\r\n\r\n"
            .to_vec(),
    ]);
    assert_eq!(
        get_with(&proxy_at(proxy.port), SEED, WITHIN, AT_MOST),
        Some((200, b"0123456789".to_vec(), true))
    );
}

#[test]
fn a_head_that_is_no_head_gives_no_answer() {
    let coming = "HTTP/1.1 100 Continue\r\n\r\n";
    let six_times_coming = format!("{}HTTP/1.1 200 OK\r\n\r\nab", coming.repeat(6));
    let five_times_coming = format!("{}HTTP/1.1 200 OK\r\n\r\nab", coming.repeat(5));
    for head in [
        "HTTP/1.1 20 OK\r\n\r\n",
        "HTTP/1.1 2000 OK\r\n\r\n",
        "HTTP/1.1 abc OK\r\n\r\n",
        "HTTP/1.1\r\n\r\n",
        "HTTP/x.1 200 OK\r\n\r\n",
        "HTTP/1 200 OK\r\n\r\n",
        "HTTPS/1.1 200 OK\r\n\r\n",
        "200 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nno colon here\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: many\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2",
        six_times_coming.as_str(),
    ] {
        let proxy = stand_in(vec![head.as_bytes().to_vec()]);
        let settings = proxy_at(proxy.port);
        assert_eq!(get_with(&settings, SEED, WITHIN, AT_MOST), None, "{head:?}");
        assert!(
            post_json_with(&settings, SEED, b"{}", WITHIN, AT_MOST).is_err(),
            "{head:?}"
        );
        assert_eq!(proxy.sent().len(), 2, "{head:?}");
    }
    // These are heads, each at the edge of one refused above.
    for (head, body) in [
        ("HTTP/1.1 200\r\n\r\n", ""),
        ("HTTP/1.1 200 \r\n\r\n", ""),
        ("HTTP/1.0 200 OK\r\n\r\nab", "ab"),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nab",
            "ab",
        ),
        ("HTTP/1.1 200 OK\r\nX:\r\ncontent-length:2\r\n\r\nab", "ab"),
        ("HTTP/1.1 200 OK\nContent-Length: 2\n\nab", "ab"),
        (five_times_coming.as_str(), "ab"),
    ] {
        let proxy = stand_in(vec![head.as_bytes().to_vec()]);
        assert_eq!(
            get_with(&proxy_at(proxy.port), SEED, WITHIN, AT_MOST),
            Some((200, body.as_bytes().to_vec(), true)),
            "{head:?}"
        );
    }
}

/// A head without an end is read to a limit and no further.
#[test]
fn a_head_without_end_is_given_up_on() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    let written = Arc::new(Mutex::new(0_usize));
    let count = Arc::clone(&written);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n");
            let line = [b"X-More: ".as_slice(), &[b'x'; 1000], b"\r\n"].concat();
            // Forty megabytes at most: far beyond what is read.
            for _ in 0..40_000 {
                if stream.write_all(&line).is_err() {
                    break;
                }
                *count.lock().expect("the count") += line.len();
            }
        }
    });
    let got = get_with(&proxy_at(port), SEED, Duration::from_secs(20), AT_MOST);
    assert_eq!(got, None);
    // The proxy may have a little more under way than the wallet read.
    std::thread::sleep(Duration::from_millis(300));
    let written = *written.lock().expect("the count");
    assert!(
        written < 8 << 20,
        "the proxy got rid of {written} bytes before the wallet hung up"
    );
}

/// Each address on the way is looked at afresh. One on this machine is
/// never asked through a proxy, so the wallet goes there straight, and the
/// nine times it may be sent on are counted over both ways of asking.
#[test]
fn an_address_on_this_machine_that_a_proxy_points_to_is_asked_straight() {
    let seed = "http://seed.cvn.test:28081/0";
    // Six requests by hand: the first, and five that the proxy sends on.
    // The sixth answer points to this machine. That leaves four requests.
    for (turns_here, expected) in [
        (0, Some((200, b"here".to_vec(), true))),
        (3, Some((200, b"here".to_vec(), true))),
        (4, None),
    ] {
        let mut node_replies = vec![points_to("/turn"); turns_here];
        node_replies.push(answer("200 OK", "here"));
        let node = stand_in(node_replies);
        let mut proxy_replies = vec![points_to("/on"); 5];
        proxy_replies.push(points_to(&format!("http://127.0.0.1:{}/there", node.port)));
        let proxy = stand_in(proxy_replies);

        let got = get_with(&proxy_at(proxy.port), seed, WITHIN, AT_MOST);
        assert_eq!(got, expected, "{turns_here} turn(s) on this machine");
        let (by_hand, straight) = (proxy.sent(), node.sent());
        assert_eq!(by_hand.len(), 6, "{by_hand:?}");
        assert_eq!(straight.len(), (turns_here + 1).min(4), "{straight:?}");
        assert!(
            straight[0].starts_with("GET /there HTTP/1.1\r\n"),
            "{straight:?}"
        );
    }
}

/// The ninth time a wallet is sent on may be to this machine, which is
/// asked straight with none of the nine left. Its page is the answer; if
/// it sends the wallet on once more, that is the tenth time, and there is
/// no answer (Go's client: "stopped after 10 redirects").
#[test]
fn the_tenth_sending_on_is_refused_when_the_ninth_led_to_this_machine() {
    let seed = "http://seed.cvn.test:28081/0";
    for (sends_on, expected) in [(false, Some((200, b"here".to_vec(), true))), (true, None)] {
        let node = stand_in(if sends_on {
            vec![points_to("/turn"), answer("200 OK", "here")]
        } else {
            vec![answer("200 OK", "here")]
        });
        let mut proxy_replies = vec![points_to("/on"); 8];
        proxy_replies.push(points_to(&format!("http://127.0.0.1:{}/there", node.port)));
        let proxy = stand_in(proxy_replies);

        let got = get_with(&proxy_at(proxy.port), seed, WITHIN, AT_MOST);
        assert_eq!(
            got, expected,
            "the node on this machine sends on: {sends_on}"
        );
        let (by_hand, straight) = (proxy.sent(), node.sent());
        assert_eq!(by_hand.len(), 9, "{by_hand:?}");
        assert_eq!(straight.len(), 1, "{straight:?}");
    }
}

/// What an answer points to is an address to ask only if it can be one.
#[test]
fn an_answer_that_points_nowhere_that_can_be_asked_gives_no_answer() {
    let with_an_accent = format!("/caf{}", char::from(0xe9_u8));
    for place in [
        "/a b",
        "ftp://other.cvn.test/there",
        with_an_accent.as_str(),
    ] {
        let proxy = stand_in(vec![points_to(place), answer("200 OK", "there")]);
        assert_eq!(
            get_with(&proxy_at(proxy.port), SEED, WITHIN, AT_MOST),
            None,
            "{place}"
        );
        assert_eq!(proxy.sent().len(), 1, "{place}");
    }
}

/// A transfer handed in is not handed in again elsewhere: an answer that
/// points elsewhere is the answer, as it is without a proxy.
#[test]
fn a_transfer_handed_in_through_a_proxy_is_not_sent_on() {
    let proxy = stand_in(vec![points_to("/there"), answer("200 OK", "there")]);
    let seed = "http://seed.cvn.test:28081/transaction";
    assert_eq!(
        post_json_with(&proxy_at(proxy.port), seed, b"{\"id\":1}", WITHIN, AT_MOST),
        Ok((302, Vec::new(), true))
    );
    let sent = proxy.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].ends_with("\r\n\r\n{\"id\":1}"), "{sent:?}");
}
