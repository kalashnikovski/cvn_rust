//! Translated from `chain_ask_test.go`, the test of the miner's side: a node
//! that opens a connection answers down it.
//!
//! A NODE THAT CANNOT BE CALLED IS ASKED DOWN ITS OWN CONNECTION
//!
//! A private miner opens no port, so nobody can download from it. What it
//! holds and the seeds do not can only come down the connection it opened.

use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use cvn_core::wire::{Block, decode_block_batch_from_peer};
use cvn_net::asks::{WIRE_BLOCKS_EVERY, WIRE_BUSY};
use cvn_net::chain::Chain;
use cvn_net::talk::{
    Announcement, BLOCK_ANNOUNCE, FEATURE_ANNOUNCE, FEATURE_ASK, RELAY_FEATURES, holds,
};
use serde_json::Value;

use crate::common::{a_mesh, listen_here, made_up_chain, read_relay_frame, write_frame};

/// Reads messages until one begins as asked, and gives what follows the
/// beginning. Go: `next`.
fn next(seed: &TcpStream, prefix: &str) -> String {
    loop {
        let Some(text) = read_relay_frame(seed, Duration::from_secs(5)) else {
            panic!("waiting for a message that begins {prefix:?}: nothing came");
        };
        if let Some(rest) = text.strip_prefix(prefix) {
            return rest.to_string();
        }
    }
}

/// A node that opens a connection tells the other end which block it has on
/// top, and answers the other end's questions about its chain down that
/// connection: how high it is, which block it holds at a height, and the
/// blocks themselves. This is the miner's side of the three tests above.
///
/// Go: `TestANodeTellsWhatItHoldsAndAnswersDownAConnectionItOpened`. In full:
/// the node opens the connection itself, with `Mesh::run_uplink`, and says
/// and answers what it does there. The chain is the first block and three
/// made-up ones, and the node holds it as a node holds one (the work of a
/// block is what `TestNode` says).
#[test]
fn a_node_tells_what_it_holds_and_answers_down_a_connection_it_opened() {
    let mesh = a_mesh(&[], &[], false, 4);
    let chain = made_up_chain(4);
    let tip = chain.last().expect("the newest block");

    let (address, calls) = listen_here();
    let (closed, has_closed) = channel();
    {
        let (mesh, address) = (mesh.clone(), address.clone());
        std::thread::spawn(move || {
            mesh.run_uplink(&address, "this-node-for-the-test");
            let _ = closed.send(());
        });
    }
    let seed = calls
        .recv_timeout(Duration::from_secs(5))
        .expect("the node did not open a connection");

    let said = next(&seed, RELAY_FEATURES);
    assert!(
        holds(said.as_bytes(), FEATURE_ANNOUNCE) && holds(said.as_bytes(), FEATURE_ASK),
        "the node says it understands {said:?}; want both {FEATURE_ANNOUNCE:?} and {FEATURE_ASK:?}"
    );
    write_frame(&seed, &format!("{RELAY_FEATURES}{FEATURE_ANNOUNCE}"));
    let body = next(&seed, BLOCK_ANNOUNCE);
    let announced = Announcement::read(body.as_bytes());
    assert!(
        announced
            .as_ref()
            .is_some_and(|a| a.height == tip.height && a.hash == tip.hash),
        "on opening the connection the node announced {announced:?}; want its newest, block {} {:.12}",
        tip.height,
        tip.hash
    );

    write_frame(&seed, "CHAIN_ASK:7:tip");
    let status: Value =
        serde_json::from_str(&next(&seed, "CHAIN_ANSWER:7:")).unwrap_or(Value::Null);
    let work = mesh.node.work_through(tip.height);
    assert!(
        status["current_height"] == tip.height && status["total_work"] == work.as_str(),
        "asked how high its chain is the node answered {status} ; want block {} and work {work}",
        tip.height
    );
    write_frame(&seed, "CHAIN_ASK:8:hash:2");
    let got = next(&seed, "CHAIN_ANSWER:8:");
    assert_eq!(
        got, chain[2].hash,
        "asked for its block 2 the node answered {got:?}, want {}",
        chain[2].hash
    );
    write_frame(&seed, "CHAIN_ASK:9:hash:44");
    let got = next(&seed, "CHAIN_ANSWER:9:");
    assert_eq!(
        got, "none",
        "asked for a block above its own the node answered {got:?}, want none"
    );
    write_frame(&seed, "CHAIN_ASK:10:blocks:2");
    let batch = decode_block_batch_from_peer(next(&seed, "CHAIN_ANSWER:10:").as_bytes());
    let blocks: Vec<Block> = batch.clone().unwrap_or_default();
    assert!(
        batch.is_ok()
            && blocks.len() == 2
            && blocks[0].hash == chain[2].hash
            && blocks[1].hash == chain[3].hash,
        "asked for its blocks from 2 on the node sent {} block(s) ({:?}); want blocks 2 and 3",
        blocks.len(),
        batch.err()
    );

    // A question that is not one, or is far too long, is not answered. The
    // next one is.
    write_frame(&seed, "CHAIN_ASK:abc:tip");
    write_frame(&seed, &format!("CHAIN_ASK:20:hash:{}2", "0".repeat(200)));
    write_frame(&seed, "CHAIN_ASK:21:hash:2");
    loop {
        let Some(text) = read_relay_frame(&seed, Duration::from_secs(5)) else {
            panic!("waiting for the answer to the question after two bad ones: nothing came");
        };
        assert!(
            !(text.starts_with("CHAIN_ANSWER:abc:") || text.starts_with("CHAIN_ANSWER:20:")),
            "a question that is not one was answered: {:.50?}",
            text
        );
        if text.starts_with("CHAIN_ANSWER:21:") {
            break;
        }
    }

    // Answers full of blocks do not follow one straight after another.
    write_frame(&seed, "CHAIN_ASK:22:blocks:1");
    write_frame(&seed, "CHAIN_ASK:23:blocks:1");
    next(&seed, "CHAIN_ANSWER:22:");
    let began = Instant::now();
    next(&seed, "CHAIN_ANSWER:23:");
    let gap = began.elapsed();
    assert!(
        gap >= WIRE_BLOCKS_EVERY / 2,
        "two answers full of blocks came {gap:?} apart; want about {WIRE_BLOCKS_EVERY:?} between them"
    );

    // While it is changing its own chain it says how high it is, and says
    // "busy" to which block it holds at a height and to a request for blocks.
    mesh.node.is_changing_its_chain(true);
    write_frame(&seed, "CHAIN_ASK:11:hash:2");
    let got = next(&seed, "CHAIN_ANSWER:11:");
    assert_eq!(
        got, WIRE_BUSY,
        "while changing its chain the node answered {got:.40?} to which block it holds, want {WIRE_BUSY:?}"
    );
    write_frame(&seed, "CHAIN_ASK:12:blocks:2");
    let got = next(&seed, "CHAIN_ANSWER:12:");
    assert_eq!(
        got, WIRE_BUSY,
        "while changing its chain the node answered {got:.40?} to a request for blocks, want {WIRE_BUSY:?}"
    );
    write_frame(&seed, "CHAIN_ASK:13:tip");
    let got = next(&seed, "CHAIN_ANSWER:13:");
    assert!(
        got.contains("current_height"),
        "while changing its chain the node answered {got:.40?} to how high it is"
    );

    let _ = seed.shutdown(Shutdown::Both);
    let _ = has_closed.recv_timeout(Duration::from_secs(10));
}
