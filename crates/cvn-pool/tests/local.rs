//! What a pool's node and the paying command say to each other, and who
//! may say it.

use cvn_pool::local::{
    Prepared, from_this_machine, password_file_too_open, pay_host, pay_port, read_release_request,
    read_signed_reply, read_signed_request, release_request, shown_plainly, signed_reply,
    signed_request,
};
use cvn_pool::payments::{Payment, PaymentLine, PaymentState, Pays, Spent};

fn no_headers(_: &str) -> bool {
    false
}

fn a_payment(serial: u64) -> Payment {
    Payment {
        serial,
        state: PaymentState::Prepared,
        prepared_at: 1_800_000_000,
        sent_at: 0,
        sent_at_height: 0,
        fee_units: 100_000,
        change_units: 7,
        lines: vec![PaymentLine {
            address: "CVN-one \"quoted\" \\ address".to_string(),
            debit: 250_000_000,
            receives: 249_900_000,
            beyond: 0,
        }],
        inputs: vec![Spent {
            txid: "ab".repeat(32),
            index: 3,
            units: 249_900_007 + 100_000,
        }],
        outputs: vec![
            Pays {
                recipient: "CVN-one \"quoted\" \\ address".to_string(),
                units: 249_900_000,
            },
            Pays {
                recipient: "CVN-the-pool".to_string(),
                units: 7,
            },
        ],
        txid: String::new(),
        transfer: None,
        mined_at_height: 0,
        mined_in_block: String::new(),
        decided_at_height: 0,
        from_chain: false,
    }
}

#[test]
fn the_port_is_the_work_port_plus_one_on_this_machines_own_address() {
    assert_eq!(pay_port(3333), 3334);
    assert_eq!(pay_port(i64::MAX), i64::MAX);
    assert_eq!(pay_host("0.0.0.0"), "127.0.0.1");
    assert_eq!(pay_host(""), "127.0.0.1");
    assert_eq!(pay_host("203.0.113.9"), "127.0.0.1");
    assert_eq!(pay_host("a.name"), "127.0.0.1");
    // The local test network gives every node a loopback address of its
    // own.
    assert_eq!(pay_host("127.77.9.3"), "127.77.9.3");
    assert_eq!(pay_host("::1"), "::1");
}

#[test]
fn only_a_caller_on_this_machine_that_came_straight_here_is_answered() {
    assert!(from_this_machine("127.0.0.1:50000", no_headers));
    assert!(from_this_machine("127.77.9.3:1", no_headers));
    assert!(from_this_machine("[::1]:50000", no_headers));
    assert!(!from_this_machine("203.0.113.9:50000", no_headers));
    assert!(!from_this_machine("[2001:db8::1]:50000", no_headers));
    assert!(!from_this_machine("127.0.0.1", no_headers));
    assert!(!from_this_machine("", no_headers));
    assert!(!from_this_machine("localhost:50000", no_headers));
    // A web server in front of the node calls from this machine too, on
    // behalf of anyone. It says so in these headers.
    for said in [
        "X-Forwarded-For",
        "X-Forwarded-Host",
        "X-Real-Ip",
        "Forwarded",
        "Via",
    ] {
        assert!(
            !from_this_machine("127.0.0.1:50000", |name| name == said),
            "{said}"
        );
    }
    assert!(from_this_machine("127.0.0.1:50000", |name| {
        name == "User-Agent"
    }));
}

#[test]
fn a_password_file_others_can_read_or_write_is_too_open() {
    assert!(!password_file_too_open(0o600));
    assert!(!password_file_too_open(0o400));
    assert!(!password_file_too_open(0o700));
    for open in [
        0o640, 0o604, 0o620, 0o602, 0o610, 0o601, 0o644, 0o666, 0o777,
    ] {
        assert!(password_file_too_open(open), "{open:o}");
    }
}

#[test]
fn what_the_node_prepared_is_read_as_it_was_written() {
    let prepared = Prepared {
        pool_address: "CVN-the-pool".to_string(),
        network: "devnet".to_string(),
        payments: vec![a_payment(7), a_payment(u64::MAX)],
        reason: "a \"reason\"\nover two lines".to_string(),
        minimum_units: 100_000_000,
        fee_units: 100_000,
        error: String::new(),
    };
    assert_eq!(
        Prepared::from_json(prepared.to_json().as_bytes()),
        Some(prepared)
    );
    let nothing = Prepared {
        error: "the pool is catching up with the network; try again when it has".to_string(),
        ..Prepared::default()
    };
    assert_eq!(
        Prepared::from_json(nothing.to_json().as_bytes()),
        Some(nothing)
    );
}

#[test]
fn an_answer_half_understood_is_no_answer() {
    let whole = Prepared {
        payments: vec![a_payment(1)],
        ..Prepared::default()
    }
    .to_json();
    assert!(Prepared::from_json(whole.as_bytes()).is_some());
    // A payment cut short, one with a character that is no digit, and one
    // with something after its end.
    let end = whole.find("\",\"reason\"").expect("the payments end there");
    for spoiled in [
        format!("{}{}", &whole[..end - 2], &whole[end..]),
        format!("{}{}", &whole[..end - 1], &whole[end..]),
        format!("{}zz{}", &whole[..end - 2], &whole[end..]),
        format!("{}00{}", &whole[..end], &whole[end..]),
    ] {
        assert_eq!(Prepared::from_json(spoiled.as_bytes()), None, "{spoiled}");
    }
    assert_eq!(Prepared::from_json(b"[]"), None);
    assert_eq!(Prepared::from_json(b"{\"fee_units\":100000}"), None);
    assert_eq!(Prepared::from_json(b"{\"fee_units\":\"a lot\"}"), None);
    assert_eq!(Prepared::from_json(b"not json"), None);
    // A pool that says nothing prepared nothing.
    assert_eq!(Prepared::from_json(b"{}"), Some(Prepared::default()));
}

#[test]
fn a_signed_transfer_is_handed_in_with_the_number_of_its_payment() {
    let transfer = "{\"id\":\"ab\",\"outputs\":[{\"recipient\":\"CVN-x\"}]}";
    let request = signed_request(12, transfer);
    assert_eq!(
        read_signed_request(request.as_bytes()),
        Some((12, transfer.to_string()))
    );
    assert_eq!(read_signed_request(b"{\"serial\":\"12\"}"), None);
    assert_eq!(read_signed_request(b"{\"tx\":\"{}\"}"), None);
    assert_eq!(
        read_signed_request(b"{\"serial\":\"-1\",\"tx\":\"{}\"}"),
        None
    );
    assert_eq!(read_signed_request(b"{\"serial\":12,\"tx\":\"{}\"}"), None);
}

#[test]
fn only_an_answer_that_names_the_transfer_says_it_was_taken() {
    let taken = signed_reply(&Ok("abcd".to_string()));
    assert_eq!(read_signed_reply(taken.as_bytes()), Ok("abcd".to_string()));
    let refused = signed_reply(&Err("the pool has no payment number 9".to_string()));
    assert_eq!(
        read_signed_reply(refused.as_bytes()),
        Err("the pool has no payment number 9".to_string())
    );
    assert!(read_signed_reply(b"{}").is_err());
    assert!(read_signed_reply(b"{\"tx_id\":\"\"}").is_err());
    assert!(read_signed_reply(b"").is_err());
    assert!(read_signed_reply(b"<html>").is_err());
    // Why not counts for more than an identifier beside it.
    assert_eq!(
        read_signed_reply(b"{\"tx_id\":\"abcd\",\"error\":\"no\"}"),
        Err("no".to_string())
    );
}

#[test]
fn payments_are_given_back_by_number() {
    let request = release_request(&[3, 4, u64::MAX]);
    assert_eq!(
        read_release_request(request.as_bytes()),
        Some(vec![3, 4, u64::MAX])
    );
    assert_eq!(
        read_release_request(release_request(&[]).as_bytes()),
        Some(vec![])
    );
    assert_eq!(read_release_request(b"{\"serials\":\"3,x\"}"), None);
    assert_eq!(read_release_request(b"{}"), None);
    assert_eq!(read_release_request(b"{\"serials\":[3]}"), None);
}

#[test]
fn what_another_program_said_is_shown_without_what_hides_or_turns_text() {
    assert_eq!(shown_plainly("  plain words  ", 500), "plain words");
    assert_eq!(
        shown_plainly("one\ntwo\ttab\u{7f}del", 500),
        "one two tab del"
    );
    assert_eq!(shown_plainly("\u{1b}[2Jcleared", 500), "[2Jcleared");
    // The characters that turn text round, and the ones that take no
    // room.
    assert_eq!(
        shown_plainly("a\u{202e}b\u{200b}c\u{feff}d", 500),
        "a b c d"
    );
    assert_eq!(shown_plainly("a\u{2028}b\u{2029}c\u{85}d", 500), "a b c d");
    // Letters of other alphabets are left as they are.
    assert_eq!(shown_plainly("Здраво 你好", 500), "Здраво 你好");
    assert_eq!(shown_plainly("abcdefgh", 4), "abcd...");
    assert_eq!(shown_plainly("abcd", 4), "abcd");
}

// The third round of outside review, part R11, P-02: the port answers to
// this machine's own address and the port, and to nothing else.
#[test]
fn the_paying_commands_port_is_called_by_this_machines_own_address_and_the_port() {
    use cvn_pool::local::{called_by_its_address, pay_port_names};
    let names = pay_port_names("127.0.0.1", 28084);
    assert_eq!(
        names,
        vec!["127.0.0.1:28084", "localhost:28084", "[::1]:28084"]
    );
    for host in ["127.0.0.1:28084", "LOCALHOST:28084", " [::1]:28084 "] {
        assert!(called_by_its_address(host, &names), "{host}");
    }
    for host in [
        "",
        "127.0.0.1",
        "127.0.0.1:28083",
        "pool.example:28084",
        "localhost.pool.example:28084",
        "127.0.0.5:28084",
    ] {
        assert!(!called_by_its_address(host, &names), "{host}");
    }
    // The local test network gives every node an address of its own on
    // this machine, and its paying command calls the port by that.
    let names = pay_port_names("127.0.0.5", 28084);
    assert!(called_by_its_address("127.0.0.5:28084", &names));
    assert_eq!(
        pay_port_names("::1", 28084),
        pay_port_names("127.0.0.1", 28084)
    );
    // An address that is not this machine's own adds no name.
    assert_eq!(pay_port_names("203.0.113.9", 28084).len(), 3);
    assert_eq!(pay_port_names("pool.example", 28084).len(), 3);
}

// The fourth round of outside review, part R14-1: a request is taken within
// a minute of the time it was sent, and once; the numbers kept in mind for
// that are forgotten once their requests could not be taken anyway, and
// there are never more of them than the node keeps.
#[test]
fn a_number_used_once_is_taken_once_and_forgotten_once_its_minute_is_past() {
    use cvn_pool::local::{
        NONCES_KEPT_AT_MOST, NonceRefused, NoncesTaken, TIME_WITHIN, pay_time, sent_lately,
    };
    let now = 3_000_000_000;
    assert!(sent_lately(now - TIME_WITHIN, now));
    assert!(sent_lately(now + TIME_WITHIN, now));
    assert!(!sent_lately(now - TIME_WITHIN - 1, now));
    assert!(!sent_lately(now + TIME_WITHIN + 1, now));
    assert!(!sent_lately(i64::MIN, i64::MAX));

    assert_eq!(pay_time("3000000000"), Some(now));
    assert_eq!(pay_time("0"), Some(0));
    for text in [
        "",
        "+3000000000",
        "-1",
        " 1",
        "1e9",
        "12345678901234567890",
        "٣",
    ] {
        assert_eq!(pay_time(text), None, "{text}");
    }

    let mut taken = NoncesTaken::default();
    let nonce = |n: usize| format!("{n:064x}");
    assert_eq!(taken.take(&nonce(1), now, now), Ok(()));
    assert_eq!(
        taken.take(&nonce(1), now, now + TIME_WITHIN),
        Err(NonceRefused::TakenBefore)
    );
    assert_eq!(taken.take(&nonce(2), now, now), Ok(()));
    assert_eq!(taken.len(), 2);
    // A minute and a second on, both are forgotten.
    assert_eq!(taken.take(&nonce(3), now + 61, now + 61), Ok(()));
    assert_eq!(taken.len(), 1);

    // Full: no more is taken until the minute is past.
    let mut taken = NoncesTaken::default();
    for n in 0..NONCES_KEPT_AT_MOST {
        assert_eq!(taken.take(&nonce(n), now, now), Ok(()));
    }
    assert_eq!(
        taken.take(&nonce(NONCES_KEPT_AT_MOST), now, now),
        Err(NonceRefused::TooMany)
    );
    assert_eq!(taken.len(), NONCES_KEPT_AT_MOST);
    assert_eq!(
        taken.take(&nonce(NONCES_KEPT_AT_MOST), now + 61, now + 61),
        Ok(())
    );
    assert_eq!(taken.len(), 1);
}
