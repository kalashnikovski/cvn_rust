//! Pages served on a port that listens on every address of the machine.
//!
//! Every published network names no address to listen at, so the Go
//! program listens at `:PORT`, which Go's library takes to mean every
//! address, IPv4 and IPv6 alike, with one socket (`listen_on` in
//! `cvn-net`). Two things follow that a port at one named address never
//! meets: a caller over IPv4 arrives with its address written inside an
//! IPv6 one, and the server cannot wake itself by calling the address it
//! listens at.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use cvn_net::listen::listen_on;
use cvn_node::web::{Body, Limits, Request, Response, Serving, Site, serve_on};

/// Answers every caller with the address the caller was taken to have.
struct SaysWhoCalled;

impl Site for SaysWhoCalled {
    fn answer(&self, request: &Request, _body: &mut dyn Body) -> Response {
        let mut response = Response::new(200);
        response.body = request.remote.clone().into_bytes();
        response
    }
}

fn on_every_address() -> Serving {
    let listener = listen_on("", 0).expect("a port on every address");
    let serving =
        serve_on(listener, Arc::new(SaysWhoCalled), Limits::default()).expect("pages are served");
    assert!(
        serving.address().ip().is_unspecified(),
        "it listens at {}",
        serving.address()
    );
    serving
}

/// Asks for a page, and gives what came back after the headers and the
/// address the call was made from.
fn asked_from(address: SocketAddr) -> (String, SocketAddr) {
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(5)).expect("the port is reached");
    let own = stream.local_addr().expect("this end's address");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a limit on the wait");
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: a.test\r\nConnection: close\r\n\r\n")
        .expect("the request is sent");
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .expect("an answer to the end");
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
    let body = answer
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .expect("headers and then a body");
    (body, own)
}

// Go: `r.RemoteAddr` of a caller over IPv4 is "203.0.113.9:PORT" on a
// socket that takes both kinds too: Go's library writes an IPv4 address
// as IPv4 however it arrived. A caller's allowance and whether it is this
// machine itself are worked out from that text.
#[test]
fn a_caller_over_ipv4_is_taken_for_its_ipv4_address() {
    let serving = on_every_address();
    let port = serving.address().port();
    let (who, own) = asked_from((Ipv4Addr::LOCALHOST, port).into());
    assert_eq!(who, format!("127.0.0.1:{}", own.port()));
    // A caller over IPv6 is written in brackets, as Go writes it. (A
    // machine without IPv6 listens over IPv4 alone.)
    if serving.address().is_ipv6() {
        let (who, own) = asked_from((Ipv6Addr::LOCALHOST, port).into());
        assert_eq!(who, format!("[::1]:{}", own.port()));
    }
}

#[test]
fn pages_on_every_address_stop_being_served_when_told() {
    let serving = on_every_address();
    let at: SocketAddr = (Ipv4Addr::LOCALHOST, serving.address().port()).into();
    let (who, _) = asked_from(at);
    assert!(who.starts_with("127.0.0.1:"), "{who}");
    serving.stop();
    // The server woke itself to see that it is to stop: the very next
    // caller is not let in. (It cannot call the address it listens at,
    // which is no address of any machine; it calls this machine's own.)
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        TcpStream::connect_timeout(&at, Duration::from_secs(3)).is_err(),
        "a caller was let in after the pages were stopped"
    );
}
