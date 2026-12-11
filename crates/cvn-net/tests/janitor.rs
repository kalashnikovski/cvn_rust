//! What a node forgets every ten minutes, so that its tables do not grow
//! for as long as it runs (Go: `pruneNetworkTables`).
//!
//! The Go program goes through four tables in one function. Here the three
//! that are networking's are gone through by `Mesh::prune_tables`, and the
//! fourth, the nodes set aside as places to catch up from, by
//! `Sources::forget_what_ran_out`, which the node's own part calls.

use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::line::Line;
use cvn_net::mesh::Mesh;
use cvn_net::moment::{HOUR, MINUTE, Moment, SECOND};
use cvn_net::params::NetParams;
use cvn_net::room::LIMITER_FORGOTTEN_AFTER;
use cvn_net::standing::{GOOD_RECORD_LASTS, Standing};
use cvn_net::sync::{SYNC_SOURCE_COOLDOWN, Sources};
use cvn_net::wire::{read_frame, send_frame};

struct TestNode;

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        (0, String::new())
    }
    fn block_at(&self, _height: i64) -> Option<Block> {
        None
    }
    fn is_changing(&self) -> bool {
        false
    }
    fn work_through(&self, _height: i64) -> String {
        "1".to_string()
    }
    fn held_still(&self, read: &mut dyn FnMut()) {
        read()
    }
}

impl Node for TestNode {
    fn block_carries_bad_work(&self, _block: &Block) -> bool {
        false
    }
    fn block_arrived(&self, _block: Block, _from: &str) {}
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {}
    fn is_private(&self) -> bool {
        false
    }
    fn may_call(&self, _address: &str) -> bool {
        true
    }
    fn hello(&self) -> String {
        "PEER_PING:DISCOVERY_REQUEST".to_string()
    }
    fn consider_calling_back(&self, _address: &str) {}
    fn peers_to_pass_on(&self, _heard_from: Vec<String>) -> Vec<String> {
        Vec::new()
    }
    fn note_answer_from(&self, _address: &str) {}
    fn note_peer_answered(&self, _address: &str, _listed: &[String]) {}
    fn is_trusted_address(&self, _address: &str) -> bool {
        false
    }
    fn remember_reachable_peer(&self, _address: &str) {}
    fn forget_cached_peer(&self, _address: &str) {}
}

fn a_mesh() -> Arc<Mesh<TestNode>> {
    Arc::new(Mesh::new(
        NetParams::devnet(),
        Network::named_as_go("devnet").expect("the development network"),
        Arc::new(TestNode),
        Standing::new(|_| false),
    ))
}

#[test]
fn refusals_that_ran_out_old_good_records_and_every_count_of_points_are_forgotten() {
    let mesh = a_mesh();
    let now = Moment::from_unix(2_000_000_000);
    {
        let mut standing = mesh.standing.lock().unwrap();
        standing.set_refused_until("203.0.113.1", now.plus(-SECOND));
        standing.set_refused_until("203.0.113.2", now.plus(MINUTE));
        standing.set_good_record_at("203.0.113.3", now.plus(-GOOD_RECORD_LASTS));
        standing.set_good_record_at("203.0.113.4", now.plus(-GOOD_RECORD_LASTS + SECOND));
        standing.set_faults("203.0.113.5", 9);
        standing.set_to_write(false, false);
    }
    mesh.prune_tables(now, Instant::now());
    let standing = mesh.standing.lock().unwrap();
    let mut refused: Vec<&String> = standing.refusals().keys().collect();
    refused.sort();
    assert_eq!(refused, vec!["203.0.113.2"]);
    let mut good: Vec<&String> = standing.good_records().keys().collect();
    good.sort();
    assert_eq!(good, vec!["203.0.113.4"]);
    assert!(standing.faults().is_empty());
    // Both files are written again without what was forgotten.
    assert!(standing.refusals_to_write());
    assert!(standing.good_records_to_write());
    // A day is longer than an hour: the figures are the Go program's.
    assert_eq!(GOOD_RECORD_LASTS, 24 * HOUR);
}

#[test]
fn an_allowance_of_messages_not_used_for_half_an_hour_is_forgotten() {
    let mesh = a_mesh();
    // A connection that sends one message has an allowance kept for its
    // address.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let mut far = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (near, remote) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    {
        let mesh = mesh.clone();
        std::thread::spawn(move || mesh.serve_inbound(line, remote, false));
    }
    assert!(send_frame(&far, &mesh.key, b"PEER_PING:DISCOVERY_REQUEST"));
    far.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a limit on the wait");
    read_frame(&mut far).expect("the hello is answered");
    assert_eq!(mesh.limiters_kept(), 1);

    let now = Moment::now();
    let used = Instant::now();
    mesh.prune_tables(
        now,
        used + LIMITER_FORGOTTEN_AFTER - Duration::from_secs(60),
    );
    assert_eq!(mesh.limiters_kept(), 1, "it was used within the half hour");
    mesh.prune_tables(
        now,
        used + LIMITER_FORGOTTEN_AFTER + Duration::from_secs(60),
    );
    assert_eq!(mesh.limiters_kept(), 0);
}

#[test]
fn a_node_set_aside_is_forgotten_once_its_time_is_over() {
    let sources = Sources::new();
    let began = Instant::now();
    sources.set_aside("http://203.0.113.1:28081", "sent no blocks", began);
    sources.set_aside(
        "http://203.0.113.2:28081",
        "sent no blocks",
        began + Duration::from_secs(60),
    );
    assert_eq!(sources.set_aside_kept(), 2);
    // At the moment its time ends a node is still set aside, as the Go
    // program has it (`now.After(until)`).
    sources.forget_what_ran_out(began + SYNC_SOURCE_COOLDOWN);
    assert_eq!(sources.set_aside_kept(), 2);
    sources.forget_what_ran_out(began + SYNC_SOURCE_COOLDOWN + Duration::from_nanos(1));
    assert_eq!(sources.set_aside_kept(), 1);
    assert!(!sources.is_set_aside(
        "http://203.0.113.1:28081",
        began + SYNC_SOURCE_COOLDOWN + Duration::from_nanos(1)
    ));
    assert!(sources.is_set_aside(
        "http://203.0.113.2:28081",
        began + SYNC_SOURCE_COOLDOWN + Duration::from_nanos(1)
    ));
    sources.forget_what_ran_out(began + SYNC_SOURCE_COOLDOWN + Duration::from_secs(61));
    assert_eq!(sources.set_aside_kept(), 0);
}
