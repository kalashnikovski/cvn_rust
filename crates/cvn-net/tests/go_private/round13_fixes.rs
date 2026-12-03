//! Translated from `round13_fixes_test.go`, the test that goes through an
//! uplink.

use std::net::TcpListener;
use std::time::Instant;

use crate::common::a_mesh;

/// A far end that takes the call and says nothing has not shown that it is a
/// node. It used to count as one that had connected, and was called again
/// every ten seconds for good (finding 10).
///
/// Go: `TestAFarEndThatTakesTheCallAndSaysNothingIsNotCalledAgainAtOnce`. In
/// full. Go clears the note of the address first; here the node is new and
/// holds none.
#[test]
fn a_far_end_that_takes_the_call_and_says_nothing_is_not_called_again_at_once() {
    let mesh = a_mesh(&[], &[], false, 1);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        while let Ok((conn, _)) = listener.accept() {
            drop(conn);
        }
    });
    assert_eq!(
        mesh.uplinks.retry_not_until(&address),
        None,
        "set-up: the address is already left alone"
    );

    mesh.run_uplink(&address, "a-node-for-the-test");
    let not_until = mesh.uplinks.retry_not_until(&address);
    assert!(
        not_until.is_some_and(|until| until > Instant::now()),
        "a far end that took the call and said nothing may be called again at once; want it left a while"
    );
}
