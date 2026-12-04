//! Opening a port to listen on, as Go's library opens one.
//!
//! The Go program listens at `net.JoinHostPort(Params.ListenHost, port)`.
//! Every published network names no host, so that is `":18080"`, which
//! Go's library takes to mean every address of the machine, of both
//! kinds: one socket that takes callers over IPv6 and over IPv4. Rust's
//! own library has no such reading of an empty host (it looks the empty
//! name up, which gives nothing, or the machine's first address), so it is
//! done here by hand.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};

use socket2::{Domain, Protocol, Socket, Type};

/// How many callers may wait to be let in (Rust's own library asks for as
/// many).
const WAITING_AT_MOST: i32 = 128;

/// One socket on every address of the machine, IPv6 and IPv4 alike.
fn on_every_address(port: u16) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_only_v6(false)?;
    // As Rust's own library and Go's both set it where it means "a port
    // just let go may be taken again", which on Windows it does not mean.
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
    socket.listen(WAITING_AT_MOST)?;
    Ok(socket.into())
}

/// Opens a port to listen on (Go: `net.Listen("tcp", listenAddress(port))`).
/// With a host named, the port is opened at that address alone. With none,
/// it is opened on every address of the machine: over IPv6 and IPv4 with
/// one socket where the machine has IPv6, and over IPv4 where it has not.
pub fn listen_on(listen_host: &str, port: u16) -> io::Result<TcpListener> {
    if !listen_host.is_empty() {
        return TcpListener::bind((listen_host, port));
    }
    match on_every_address(port) {
        Ok(listener) => Ok(listener),
        // A port that is taken is taken: the fault is the caller's to
        // tell. Any other fault is taken to mean a machine without IPv6.
        Err(fault) if fault.kind() == io::ErrorKind::AddrInUse => Err(fault),
        Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)),
    }
}

/// Why a port could not be opened, as Go's library writes it:
/// `listen tcp ADDRESS: bind: WHAT THE SYSTEM SAID`. `address` is the
/// address as the program writes it (`:18080` for every address). The
/// system's own sentence is taken as Rust's library gives it, without the
/// number Rust adds after it; on systems where that sentence begins with a
/// capital and Go's does not, the capital is made small.
pub fn listen_fault(address: &str, fault: &io::Error) -> String {
    let said = fault.to_string();
    let said = match said.rfind(" (os error ") {
        Some(at) if said.ends_with(')') => &said[..at],
        _ => said.as_str(),
    };
    let mut said = said.to_string();
    if !cfg!(windows)
        && let Some(first) = said.chars().next()
        && first.is_ascii_uppercase()
    {
        said.replace_range(..1, &first.to_ascii_lowercase().to_string());
    }
    format!("listen tcp {address}: bind: {said}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

    /// A port nothing listens on, as the system hands one out.
    fn a_free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .map(|address| address.port())
            .expect("a port on this machine")
    }

    #[test]
    fn with_no_host_named_every_address_listens() {
        let port = a_free_port();
        let listener = listen_on("", port).expect("the port is opened");
        assert!(listener.local_addr().unwrap().ip().is_unspecified());
        // This machine's own address of each kind reaches it. (A machine
        // without IPv6 listens over IPv4 alone.)
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok(),
            "nothing listens over IPv4"
        );
        if listener.local_addr().unwrap().is_ipv6() {
            assert!(
                TcpStream::connect((Ipv6Addr::LOCALHOST, port)).is_ok(),
                "nothing listens over IPv6"
            );
        }
    }

    #[test]
    fn with_a_host_named_that_address_alone_listens() {
        let port = a_free_port();
        let listener = listen_on("127.0.0.1", port).expect("the port is opened");
        assert_eq!(
            listener.local_addr().unwrap(),
            SocketAddr::from((Ipv4Addr::LOCALHOST, port))
        );
        let other = listen_on("127.77.0.9", port).expect("another address has the port free");
        assert_eq!(other.local_addr().unwrap().ip().to_string(), "127.77.0.9");
        assert!(listen_on("::1", a_free_port()).is_ok_and(|l| l.local_addr().unwrap().is_ipv6()));
    }

    #[test]
    fn a_port_that_is_taken_is_not_opened_a_second_time() {
        let port = a_free_port();
        let _held = listen_on("", port).expect("the port is opened");
        let fault = listen_on("", port).expect_err("the port is taken");
        assert_eq!(fault.kind(), io::ErrorKind::AddrInUse);
        let said = listen_fault(&format!(":{port}"), &fault);
        assert!(
            said.starts_with(&format!("listen tcp :{port}: bind: ")),
            "{said}"
        );
        assert!(!said.contains("os error"), "{said}");
        // (Whether one address of the machine may still take the port is
        // the system's to say: Windows lets it, for Go as for Rust.)
    }

    #[test]
    fn a_fault_is_worded_as_go_words_it() {
        let fault = io::Error::from_raw_os_error(if cfg!(windows) { 10048 } else { 98 });
        let said = listen_fault(":28080", &fault);
        if cfg!(windows) {
            assert_eq!(
                said,
                "listen tcp :28080: bind: Only one usage of each socket address (protocol/network address/port) is normally permitted."
            );
        } else if cfg!(target_os = "linux") {
            assert_eq!(said, "listen tcp :28080: bind: address already in use");
        }
        // A fault with no number after it is given as it stands.
        let plain = io::Error::other("no such thing");
        assert_eq!(
            listen_fault("127.0.0.1:1", &plain),
            "listen tcp 127.0.0.1:1: bind: no such thing"
        );
    }
}
