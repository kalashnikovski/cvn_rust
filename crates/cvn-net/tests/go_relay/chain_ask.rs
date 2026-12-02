//! Translated from `chain_ask_test.go`.
//!
//! A NODE THAT CANNOT BE CALLED IS ASKED DOWN ITS OWN CONNECTION
//!
//! A private miner opens no port, so nobody can download from it. What it
//! holds and the seeds do not can only come down the connection it opened.

use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_core::wire::{Block, decode_block_batch_from_peer};
use cvn_net::asks::{Asks, WIRE_BLOCKS_EVERY, WIRE_BUSY, WIRE_SOURCES_KEPT};
use cvn_net::chain::Chain;
use cvn_net::line::Line;
use cvn_net::relay::tip_announcement;
use cvn_net::talk::{
    BLOCK_ANNOUNCE, FEATURE_ANNOUNCE, FEATURE_ASK, FEATURES_SAID, holds, says_feature,
};
use cvn_net::wire::read_frame;
use serde_json::Value;

use crate::common::{
    TestNode, connect_to, key, made_up_chain, mesh_of, read_and_never_answer, read_relay_frame,
    write_frame,
};

/// A stand-in for the far end of a connection whose frames the test reads:
/// a connection this node opened, with the far end kept.
fn a_connection() -> (Arc<Line>, TcpStream) {
    let (near, far) = crate::common::connected_pair();
    (Line::open(near, &key()), far)
}

/// A connection whose other end reads and never answers. Go: `pipe`.
fn a_pipe() -> Arc<Line> {
    let (line, far) = a_connection();
    read_and_never_answer(far);
    line
}

/// Reads messages until one begins as asked, and gives what follows the
/// beginning. Go: `next`.
fn next(far: &TcpStream, prefix: &str) -> String {
    loop {
        let Some(text) = read_relay_frame(far, Duration::from_secs(5)) else {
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
/// Go: `TestANodeTellsWhatItHoldsAndAnswersDownAConnectionItOpened`. In
/// part. A node opens a connection and serves the questions on it in
/// `runRelayUplink`, which is not ported yet. Left out: the messages the
/// node says on opening (what `RELAY_FEATURES` it sends, and that it
/// announces its newest block after the other end says it understands
/// announcements): only the words of those (`FEATURES_SAID`) and the
/// announcement (`tip_announcement`) are checked. The questions are put to
/// `Asks::answer_chain_question`, which is what the uplink calls for each
/// question, and what comes down the connection is read as the Go test reads
/// it. The chain is the first block and three made-up ones.
#[test]
fn a_node_tells_what_it_holds_and_answers_down_a_connection_it_opened() {
    let node = TestNode::with_chain(4);
    let chain = made_up_chain(4);
    let tip = chain.last().expect("the newest block");
    let asks = Asks::new();
    let (line, far) = a_connection();
    let ask = |body: &str| asks.answer_chain_question(&line, body.as_bytes(), &node);

    // The words the node says it understands.
    assert!(
        holds(FEATURES_SAID.as_bytes(), FEATURE_ANNOUNCE)
            && holds(FEATURES_SAID.as_bytes(), FEATURE_ASK),
        "the node says it understands {FEATURES_SAID:?}; want both {FEATURE_ANNOUNCE:?} and {FEATURE_ASK:?}"
    );
    let told = tip_announcement(&node).expect("a node with blocks has a newest one to tell of");
    let announced = cvn_net::talk::Announcement::read(
        told.strip_prefix(BLOCK_ANNOUNCE)
            .expect("an announcement of a block")
            .as_bytes(),
    )
    .unwrap_or_default();
    assert!(
        announced.height == tip.height && announced.hash == tip.hash,
        "the node announced block {} {:.12}; want its newest, block {} {:.12}",
        announced.height,
        announced.hash,
        tip.height,
        tip.hash
    );

    ask("7:tip");
    let status: Value = serde_json::from_str(&next(&far, "CHAIN_ANSWER:7:")).unwrap_or(Value::Null);
    assert!(
        status["current_height"] == tip.height
            && status["total_work"] == node.work_through(tip.height).as_str(),
        "asked how high its chain is the node answered {status} ; want block {} and work {}",
        tip.height,
        node.work_through(tip.height)
    );
    ask("8:hash:2");
    let got = next(&far, "CHAIN_ANSWER:8:");
    assert_eq!(
        got, chain[2].hash,
        "asked for its block 2 the node answered {got:?}, want {}",
        chain[2].hash
    );
    ask("9:hash:44");
    let got = next(&far, "CHAIN_ANSWER:9:");
    assert_eq!(
        got, "none",
        "asked for a block above its own the node answered {got:?}, want none"
    );
    ask("10:blocks:2");
    let batch = decode_block_batch_from_peer(next(&far, "CHAIN_ANSWER:10:").as_bytes());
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
    ask("abc:tip");
    ask(&format!("20:hash:{}2", "0".repeat(200)));
    ask("21:hash:2");
    loop {
        let Some(text) = read_relay_frame(&far, Duration::from_secs(5)) else {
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
    ask("22:blocks:1");
    next(&far, "CHAIN_ANSWER:22:");
    let began = Instant::now();
    ask("23:blocks:1");
    next(&far, "CHAIN_ANSWER:23:");
    let gap = began.elapsed();
    assert!(
        gap >= WIRE_BLOCKS_EVERY / 2,
        "two answers full of blocks came {gap:?} apart; want about {WIRE_BLOCKS_EVERY:?} between them"
    );

    // While it is changing its own chain it says how high it is, and says
    // "busy" to which block it holds at a height and to a request for blocks.
    node.is_changing_its_chain(true);
    ask("11:hash:2");
    let got = next(&far, "CHAIN_ANSWER:11:");
    assert_eq!(
        got, WIRE_BUSY,
        "while changing its chain the node answered {got:.40?} to which block it holds, want {WIRE_BUSY:?}"
    );
    ask("12:blocks:2");
    let got = next(&far, "CHAIN_ANSWER:12:");
    assert_eq!(
        got, WIRE_BUSY,
        "while changing its chain the node answered {got:.40?} to a request for blocks, want {WIRE_BUSY:?}"
    );
    ask("13:tip");
    let got = next(&far, "CHAIN_ANSWER:13:");
    assert!(
        got.contains("current_height"),
        "while changing its chain the node answered {got:.40?} to how high it is"
    );
}

/// Only so many nodes are remembered as ones to ask down a connection, the
/// one heard from last first. A seed is not among them, nor a node that did
/// not say it answers, nor one that sent a block this node already held. A
/// node whose connection closes, and one that does not answer, are asked no
/// more.
///
/// Go: `TestWhoMayBeAskedDownAConnection`. The chain is the first block and
/// one made-up one, which is the block "already held". The wait for the
/// node that does not answer is `WIRE_ANSWER_WAIT`, in real time.
#[test]
fn who_may_be_asked_down_a_connection() {
    const SEED: &str = "203.0.113.5";
    let node = TestNode::with_chain(2);
    let held = node.block_at(1).expect("a block that is held");
    let asks = Asks::new();
    let unknown = |i: usize| Block {
        height: 9,
        hash: format!("{:x}", i % 16).repeat(64),
        ..Block::default()
    };
    // Go: `noteBlockSender`, which asks whether the sender is a seed and
    // whether the block is held.
    let note_block_sender = |line: &Arc<Line>, host: &str, block: &Block| {
        asks.note_block_sender(
            line,
            host,
            host == SEED,
            || {
                node.block_at(block.height)
                    .map(|held| held.hash)
                    .unwrap_or_default()
                    == block.hash
            },
            |_| false,
        );
    };

    let (silent, seed, known) = (a_pipe(), a_pipe(), a_pipe());
    note_block_sender(&silent, "198.51.100.1", &unknown(1)); // never said it answers
    asks.note_connection_answers_questions(seed.id());
    note_block_sender(&seed, SEED, &unknown(2));
    asks.note_connection_answers_questions(known.id());
    note_block_sender(&known, "198.51.100.2", &held);
    let got = asks.wire_sources(|_| false);
    assert!(
        got.is_empty(),
        "a node that did not say it answers, a seed, and a node that sent a block already held are to be asked: {got:?}"
    );

    let mut conns = Vec::new();
    for i in 0..WIRE_SOURCES_KEPT + 2 {
        let conn = a_pipe();
        asks.note_connection_answers_questions(conn.id());
        note_block_sender(&conn, &format!("198.51.100.{}", 10 + i), &unknown(3 + i));
        conns.push(conn);
    }
    let newest_name = format!("wire://198.51.100.{}", 10 + WIRE_SOURCES_KEPT + 1);
    let mut got = asks.wire_sources(|_| false);
    assert!(
        got.len() == WIRE_SOURCES_KEPT && got[0] == newest_name,
        "of {} nodes that sent a new block the ones to ask are {got:?}; want the last {WIRE_SOURCES_KEPT}, newest first",
        WIRE_SOURCES_KEPT + 2
    );
    // Two IPv6 addresses that share their first 64 bits are one name.
    let six = a_pipe();
    asks.note_connection_answers_questions(six.id());
    note_block_sender(&six, "2001:db8:1:2::7", &unknown(14));
    note_block_sender(&six, "2001:db8:1:2:ffff::9", &unknown(15));
    got = asks.wire_sources(|_| false);
    assert!(
        got[0] == "wire://[2001:db8:1:2::/64]" && got[1] == newest_name,
        "two addresses that share their first 64 bits are known as {:?}; want one name for both",
        &got[..2]
    );

    // Its connection closes.
    asks.forget_connection(conns[conns.len() - 1].id());
    for name in asks.wire_sources(|_| false) {
        assert!(
            name != newest_name,
            "a node whose connection closed is still to be asked: {:?}",
            asks.wire_sources(|_| false)
        );
    }
    // One that does not answer is asked once, and then no more.
    let quiet = asks.wire_sources(|_| false)[1].clone();
    let (height, _) = asks.wire_chain_status(&quiet);
    assert_eq!(
        height, 0,
        "a node that does not answer reported block {height}"
    );
    for name in asks.wire_sources(|_| false) {
        assert!(
            name != quiet,
            "a node that did not answer is still to be asked: {:?}",
            asks.wire_sources(|_| false)
        );
    }
    assert!(
        asks.ask_down_connection("wire://198.51.100.99", "tip", Duration::from_secs(1))
            .is_none(),
        "a node this one has no connection to answered"
    );
}

/// An answer that comes down another connection than the question went, or
/// under a number nobody is waiting on, is let go.
///
/// Go: `TestAnAnswerIsTakenOnlyFromTheConnectionThatWasAsked`. Go writes the
/// source into its table by hand; here the source is made as it is made in
/// a node, by a block that came down the connection (`note_block_sender`),
/// from the address 198.51.100.7, which is the source `wire://198.51.100.7`.
#[test]
fn an_answer_is_taken_only_from_the_connection_that_was_asked() {
    let asks = Arc::new(Asks::new());
    let (near, far) = a_connection();
    let (other, _other_far) = a_connection();
    asks.note_connection_answers_questions(near.id());
    asks.note_block_sender(&near, "198.51.100.7", false, || false, |_| false);
    assert_eq!(
        asks.sources_in_order(),
        vec!["wire://198.51.100.7".to_string()],
        "set-up: the source was not made"
    );

    {
        let (asks, near, other) = (asks.clone(), near.id(), other.id());
        std::thread::spawn(move || {
            let _ = far.set_read_timeout(Some(Duration::from_secs(5)));
            let mut reader = &far;
            let Ok(frame) = read_frame(&mut reader) else {
                return;
            };
            let text = String::from_utf8_lossy(&frame.payload).into_owned();
            let number = text
                .strip_prefix("CHAIN_ASK:")
                .and_then(|rest| rest.split(':').next())
                .unwrap_or_default()
                .to_string();
            asks.deliver_chain_answer(
                other,
                format!("{number}:from another connection").as_bytes(),
            );
            asks.deliver_chain_answer(near, b"999999:nobody asked this");
            asks.deliver_chain_answer(near, b"not a number:x");
            std::thread::sleep(Duration::from_millis(50));
            asks.deliver_chain_answer(near, format!("{number}:the answer").as_bytes());
        });
    }
    let answer = asks.ask_down_connection("wire://198.51.100.7", "hash:3", Duration::from_secs(5));
    let answer = answer.map(|answer| String::from_utf8_lossy(&answer).into_owned());
    assert_eq!(
        answer.as_deref(),
        Some("the answer"),
        "the question was answered {} with {answer:?}; want the answer from the connection it went down",
        answer.is_some()
    );
}

/// A node answers questions about its chain only down a connection it opened
/// itself. One that merely connects to it is not answered: it could otherwise
/// have the node read its chain out, half a megabyte at a time, and not even
/// read the answers (review of the round 12 mends). Its other messages are
/// answered as before.
///
/// Go: `TestAQuestionFromANodeThatMerelyConnectedIsNotAnswered`. The node
/// has no seeds and no other node to call.
#[test]
fn a_question_from_a_node_that_merely_connected_is_not_answered() {
    // The first block and two made-up ones.
    let mesh = mesh_of(TestNode::with_chain(3), &[]);
    let stranger = connect_to(&mesh);
    write_frame(&stranger.far, "CHAIN_ASK:1:blocks:0");
    write_frame(&stranger.far, "CHAIN_ASK:2:hash:1");
    write_frame(&stranger.far, "CHAIN_ASK:3:tip");
    write_frame(&stranger.far, "PEER_PING:DISCOVERY_REQUEST");
    loop {
        let Some(text) = read_relay_frame(&stranger.far, Duration::from_secs(5)) else {
            panic!("waiting for the answer to the hello: nothing came");
        };
        assert!(
            !text.starts_with("CHAIN_ANSWER:"),
            "a node that merely connected was answered: {:.60?}",
            text
        );
        if text.starts_with("PEER_LIST:") {
            return;
        }
    }
}

/// A feature is named as a whole word. A node that names some other feature
/// with "ask" inside it has not said that it answers questions.
///
/// Go: `TestAFeatureIsNamedAsAWholeWord`.
#[test]
fn a_feature_is_named_as_a_whole_word() {
    for (message, want) in [
        ("RELAY_FEATURES:announce,ask", true),
        ("RELAY_FEATURES:ask", true),
        ("RELAY_FEATURES:announce, ask", true),
        ("RELAY_FEATURES:announce", false),
        ("RELAY_FEATURES:announce,task", false),
        ("RELAY_FEATURES:asking", false),
        ("RELAY_FEATURES:", false),
    ] {
        let got = says_feature(message.as_bytes(), FEATURE_ASK);
        assert_eq!(
            got, want,
            "{message:?} names the feature {FEATURE_ASK:?}: {got}, want {want}"
        );
    }
}

/// Makes the far end of a connection a source this node may ask, and has it
/// answer each question with what `answers` gives for it (nothing, when that
/// is empty). Go: `aSourceAnsweredBy`. Go writes the source into its table
/// by hand; here it is made by a block that came down the connection, so
/// the name is the one made from the address (`wire://` and the address).
fn a_source_answered_by(
    asks: &Arc<Asks>,
    name: &str,
    answers: impl Fn(&str) -> String + Send + 'static,
) -> Arc<Line> {
    let (near, far) = a_connection();
    asks.note_connection_answers_questions(near.id());
    let host = name.strip_prefix("wire://").expect("a source's name");
    asks.note_block_sender(&near, host, false, || false, |_| false);
    assert!(
        asks.sources_in_order().iter().any(|other| other == name),
        "set-up: {name} was not made a source"
    );
    let (asks, line) = (asks.clone(), near.id());
    std::thread::spawn(move || {
        let mut reader = &far;
        loop {
            let _ = far.set_read_timeout(Some(Duration::from_secs(30)));
            let Ok(frame) = read_frame(&mut reader) else {
                return;
            };
            let text = String::from_utf8_lossy(&frame.payload).into_owned();
            let rest = text.strip_prefix("CHAIN_ASK:").unwrap_or(&text);
            if let Some((number, question)) = rest.split_once(':') {
                let answer = answers(question);
                if !answer.is_empty() {
                    asks.deliver_chain_answer(line, format!("{number}:{answer}").as_bytes());
                }
            }
        }
    });
    near
}

/// The nodes that may be asked down a connection take turns. Saying "my chain
/// is better" costs nothing, so the best claim does not win among them: each
/// stands by itself among the kinds of source, the one a pass chose longest
/// ago first. A node that is busy, or whose answer is no answer, has given no
/// answer; it is not set aside for that, and it has had its turn (review of
/// the round 12 mends).
///
/// Go: `TestNodesAskedDownAConnectionTakeTurns`. In part. Left out: the
/// check that the sources come as six kinds, three that are called and then
/// each of the three by itself (`syncSourceTiers`), and that a source that
/// gave no answer is not set aside (`syncSourceIsSetAside`): both are the
/// sync pass, which is not ported. The two moments the Go test is 5
/// milliseconds apart are handed in.
#[test]
fn nodes_asked_down_a_connection_take_turns() {
    let asks = Arc::new(Asks::new());
    const FIRST: &str = "wire://198.51.100.7";
    const SECOND: &str = "wire://198.51.100.8";
    const THIRD: &str = "wire://198.51.100.9";
    let _first = a_source_answered_by(&asks, FIRST, |_| WIRE_BUSY.to_string());
    let _second = a_source_answered_by(&asks, SECOND, |_| "not an identifier".to_string());
    let _third = a_source_answered_by(&asks, THIRD, |_| "a".repeat(64));

    // None has been chosen yet: the one heard from last comes first.
    let got = asks.wire_sources(|_| false);
    assert!(
        got.len() == 3 && got[0] == THIRD && got[2] == FIRST,
        "before any pass the turns are {got:?}; want the one heard from last first"
    );
    // A pass chooses one, and it goes to the back.
    let began = Instant::now();
    asks.note_wire_source_chosen(THIRD, began);
    let got = asks.wire_sources(|_| false);
    assert!(
        got[2] == THIRD && got[0] == SECOND,
        "after a pass chose {THIRD} the turns are {got:?}; want it last"
    );
    asks.note_wire_source_chosen(SECOND, began + Duration::from_millis(5));
    let got = asks.wire_sources(|_| false);
    assert!(
        got[0] == FIRST && got[1] == THIRD && got[2] == SECOND,
        "after two passes the turns are {got:?}"
    );

    // Busy, and an answer that is no answer: no answer, and nobody set aside.
    for source in [FIRST, SECOND] {
        asks.note_wire_source_chosen(source, Instant::now());
        assert!(
            !asks.wire_source_gave_no_answer(source),
            "{source} is noted as having given no answer before it was asked"
        );
        let hash = asks.wire_block_hash(source, 3);
        assert!(
            hash.is_none(),
            "{source} was taken to have answered with {hash:?}"
        );
        assert!(
            asks.wire_source_gave_no_answer(source),
            "{source}: noted as having given no answer false; want true"
        );
    }
    asks.note_wire_source_chosen(THIRD, Instant::now());
    let hash = asks.wire_block_hash(THIRD, 3);
    assert!(
        hash.as_deref() == Some("a".repeat(64).as_str()) && !asks.wire_source_gave_no_answer(THIRD),
        "a source that answered: answered {} with {hash:?}, noted as having given no answer {}",
        hash.is_some(),
        asks.wire_source_gave_no_answer(THIRD)
    );
}

/// A question is let go at once when its connection closes, and when its
/// answer came and found no room: it does not wait its whole time out, and
/// nobody is set aside for it.
///
/// Go: `TestAQuestionIsLetGoWhenItsConnectionClosesOrItsAnswerFindsNoRoom`.
/// In part. Left out: that a source whose answer found no room here is not
/// set aside (`syncSourceIsSetAside`), which is the sync pass.
#[test]
fn a_question_is_let_go_when_its_connection_closes_or_its_answer_finds_no_room() {
    let asks = Arc::new(Asks::new());
    const CLOSING: &str = "wire://198.51.100.7";
    const CROWDED: &str = "wire://198.51.100.8";
    let closes = a_source_answered_by(&asks, CLOSING, |_| String::new());
    let no_room = a_source_answered_by(&asks, CROWDED, |_| String::new());

    {
        let (asks, closes) = (asks.clone(), closes.id());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            asks.forget_connection(closes);
        });
    }
    let began = Instant::now();
    let answer = asks.ask_down_connection(CLOSING, "hash:3", Duration::from_secs(20));
    assert!(
        answer.is_none() && began.elapsed() <= Duration::from_secs(5),
        "a question down a connection that closed: answered {} after {:?}; want it let go at once",
        answer.is_some(),
        began.elapsed()
    );
    let still_waiting = asks.waiting();
    assert_eq!(
        still_waiting, 0,
        "{still_waiting} question(s) are still noted as waiting"
    );

    {
        let (asks, no_room) = (asks.clone(), no_room.id());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            asks.fail_asks_on(no_room);
        });
    }
    let began = Instant::now();
    let answer = asks.wire_block_hash(CROWDED, 3);
    assert!(
        answer.is_none() && began.elapsed() <= Duration::from_secs(3),
        "a question whose answer found no room: answered {} after {:?}; want it let go at once",
        answer.is_some(),
        began.elapsed()
    );
}
