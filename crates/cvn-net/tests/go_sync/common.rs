//! What the tests share: a web server that plays another node, the places a
//! pass asks, and a count of what a piece of work allocated.
//!
//! The Go tests replace `probeChain` and read the node's tables
//! (`ActivePeerMap`, `syncDelivered`, `syncSetAside`) as shared variables.
//! Here a test makes its own `Sources` and says in a `Where` what the rest of
//! the node would tell the choosing of sources (the `Around` of
//! `Sources::tiers`).

#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Instant;

use cvn_net::known::sync_url;
use cvn_net::params::NetParams;
use cvn_net::sync::{Around, Probed, Sources};
use cvn_net::wire::MessageKey;
use num_bigint::BigUint;

/// The key every message of these tests is signed with: the development
/// network's.
pub fn key() -> MessageKey {
    MessageKey::of(&NetParams::devnet())
}

/// The address blocks are downloaded from on a host of the development
/// network (Go: `Params.syncURL(host)`).
pub fn sync_url_of(host: &str) -> String {
    sync_url(host, NetParams::devnet().sync_port)
}

/// Two ends of a real connection on this machine. Go: `connectedPair`.
pub fn connected_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address");
    let near = TcpStream::connect(address).expect("a connection to this machine");
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
}

// ---------------------------------------------------------------------------
// What a pass is told of the rest of the node
// ---------------------------------------------------------------------------

/// Which remembered nodes to ask for blocks, leaving out those already listed.
pub type KnownGateways<'a> = Box<dyn Fn(&[String]) -> Vec<String> + 'a>;

/// What `Sources::tiers` reads from the rest of the node, each as the Go
/// function reads it. The defaults are a node that knows nobody, may call
/// anyone, shuts out nobody and has no node that answered a call.
pub struct Where<'a> {
    pub operator: Vec<String>,
    pub seed_urls: Vec<String>,
    pub sync_port: u16,
    pub heard: Vec<(String, Instant)>,
    pub wire_sources: Vec<String>,
    pub skip_on_this_machine: Box<dyn Fn(&str) -> bool + 'a>,
    pub known_gateways: KnownGateways<'a>,
    pub has_answered: Box<dyn Fn(&str) -> bool + 'a>,
    pub may_call: Box<dyn Fn(&str) -> bool + 'a>,
    pub is_refused: Box<dyn Fn(&str) -> bool + 'a>,
}

impl<'a> Where<'a> {
    pub fn new() -> Self {
        Where {
            operator: Vec::new(),
            seed_urls: Vec::new(),
            sync_port: NetParams::devnet().sync_port,
            heard: Vec::new(),
            wire_sources: Vec::new(),
            skip_on_this_machine: Box::new(|_| false),
            known_gateways: Box::new(|_| Vec::new()),
            has_answered: Box::new(|_| false),
            may_call: Box::new(|_| true),
            is_refused: Box::new(|_| false),
        }
    }

    /// The kinds of source, most trusted first (Go: `syncSourceTiers()`).
    pub fn tiers(&self, sources: &Sources, now: Instant) -> Vec<Vec<String>> {
        sources.tiers(
            &Around {
                operator: &self.operator,
                seed_urls: &self.seed_urls,
                sync_port: self.sync_port,
                heard: &self.heard,
                wire_sources: &self.wire_sources,
                skip_on_this_machine: &*self.skip_on_this_machine,
                known_gateways: &*self.known_gateways,
                has_answered: &*self.has_answered,
                may_call: &*self.may_call,
                is_refused: &*self.is_refused,
            },
            now,
        )
    }
}

/// What a node that claims `height` with `height * 1000` of work, and answers
/// at once, says when probed. A height of nought is a node that did not
/// answer (Go: `return 0, nil`).
pub fn claim(height: i64, answered_in: std::time::Duration) -> Probed {
    Probed {
        height,
        work: (height > 0).then(|| BigUint::from(height as u64 * 1000)),
        answered_in,
    }
}

// ---------------------------------------------------------------------------
// Another node, played by a web server
// ---------------------------------------------------------------------------

/// A web server that answers every request with one body, however it is
/// asked (Go: `httptest.NewServer` with a handler that writes a body). It
/// gives its address. A request that is not read to its end, or an answer the
/// asker stops reading, is no fault of the server.
pub fn serve_body(body: Arc<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let body = Arc::clone(&body);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(count) if count > 2 => {}
                        _ => break,
                    }
                }
                let mut stream = stream;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

// ---------------------------------------------------------------------------
// What a piece of work allocated
// ---------------------------------------------------------------------------

thread_local! {
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

/// The system's allocator, counting the bytes each thread asks of it.
pub struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get() + layout.size() as u64));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get() + layout.size() as u64));
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get() + new_size as u64));
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

/// The bytes this thread allocated while `work` ran (Go: `allocatedWhile`,
/// which counts every thread; the asking here is done on the calling thread,
/// and the server that answers allocates what it sends, which is not what
/// the test is about).
pub fn allocated_while(work: impl FnOnce()) -> u64 {
    let before = ALLOCATED.with(Cell::get);
    work();
    ALLOCATED.with(Cell::get) - before
}

/// n list items of the given text, separated by commas (Go: `emptyItems`).
pub fn empty_items(item: &str, count: usize) -> String {
    vec![item; count].join(",")
}
