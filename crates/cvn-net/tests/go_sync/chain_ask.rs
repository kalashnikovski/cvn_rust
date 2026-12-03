//! From `chain_ask_test.go`: the parts of two tests that go through the
//! sources of a pass. The rest of both is in `tests\go_relay\chain_ask.rs`.

use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_net::asks::{Asks, WIRE_BUSY};
use cvn_net::line::Line;
use cvn_net::sync::Sources;
use cvn_net::wire::read_frame;

use crate::common::{Where, connected_pair, key};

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
    let (near, far): (TcpStream, TcpStream) = connected_pair();
    let near = Line::open(near, &key());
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
/// Go: `TestNodesAskedDownAConnectionTakeTurns`. This is the part about
/// sources: that the sources come as six kinds, three that are called and
/// then each of the three by itself (`syncSourceTiers`), and that a source
/// that gave no answer is not set aside (`syncSourceIsSetAside`). The rest
/// (the turns, and who gave no answer) is in `go_relay\chain_ask.rs`. The
/// asking does not reach the table of sources set aside at all: that table is
/// the pass's, so that check can only show it is not told.
#[test]
fn nodes_asked_down_a_connection_take_turns_the_part_about_sources() {
    let asks = Arc::new(Asks::new());
    let sources = Sources::new();
    const FIRST: &str = "wire://198.51.100.7";
    const SECOND: &str = "wire://198.51.100.8";
    const THIRD: &str = "wire://198.51.100.9";
    let _first = a_source_answered_by(&asks, FIRST, |_| WIRE_BUSY.to_string());
    let _second = a_source_answered_by(&asks, SECOND, |_| "not an identifier".to_string());
    let _third = a_source_answered_by(&asks, THIRD, |_| "a".repeat(64));

    // Each stands by itself among the kinds of source.
    let mut around = Where::new();
    around.wire_sources = asks.wire_sources(|_| false);
    let tiers = around.tiers(&sources, Instant::now());
    assert!(
        tiers.len() == 6 && tiers[3].len() == 1 && tiers[3][0] == THIRD && tiers[5][0] == FIRST,
        "the sources come as {tiers:?}; want three kinds that are called and then each of the three by itself"
    );

    // A pass chooses one, and it goes to the back.
    asks.note_wire_source_chosen(THIRD, Instant::now());
    asks.note_wire_source_chosen(SECOND, Instant::now() + Duration::from_millis(5));

    // Busy, and an answer that is no answer: no answer, and nobody set aside.
    for source in [FIRST, SECOND] {
        asks.note_wire_source_chosen(source, Instant::now());
        let hash = asks.wire_block_hash(source, 3);
        assert!(
            hash.is_none(),
            "{source} was taken to have answered with {hash:?}"
        );
        assert!(
            !sources.is_set_aside(source, Instant::now()),
            "{source}: set aside true; want false"
        );
    }
}

/// A question is let go at once when its connection closes, and when its
/// answer came and found no room: it does not wait its whole time out, and
/// nobody is set aside for it.
///
/// Go: `TestAQuestionIsLetGoWhenItsConnectionClosesOrItsAnswerFindsNoRoom`.
/// This is the part about sources: that a source whose answer found no room
/// here is not set aside (`syncSourceIsSetAside`). The rest is in
/// `go_relay\chain_ask.rs`. The asking does not reach the table of sources
/// set aside, which is the pass's, so the check can only show it is not told.
#[test]
fn a_question_is_let_go_when_its_connection_closes_or_its_answer_finds_no_room_the_part_about_sources()
 {
    let asks = Arc::new(Asks::new());
    let sources = Sources::new();
    const CROWDED: &str = "wire://198.51.100.8";
    let no_room = a_source_answered_by(&asks, CROWDED, |_| String::new());

    {
        let (asks, no_room) = (asks.clone(), no_room.id());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            asks.fail_asks_on(no_room);
        });
    }
    let answer = asks.wire_block_hash(CROWDED, 3);
    assert!(
        answer.is_none(),
        "a question whose answer found no room was answered"
    );
    assert!(
        !sources.is_set_aside(CROWDED, Instant::now()),
        "a source whose answer found no room here was set aside for it"
    );
}
