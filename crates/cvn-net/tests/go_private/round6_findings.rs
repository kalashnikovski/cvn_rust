//! Translated from `round6_findings_test.go`, the test that goes through an
//! uplink. ROUND 6 FINDINGS: these tests were written by a reviewer in the
//! sixth review. Each failed on commit ed1c62f because of the fault it
//! names, and passes now.

use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use cvn_net::talk::Announcement;
use cvn_net::wire::read_frame;

use crate::common::{a_mesh, write_frame};

/// FINDING 2. Messages that arrive on a connection this node opened (an
/// uplink) have no allowance at all. On a connection opened to this node each
/// address may send 50 messages at once and 20 a second. A node gets an uplink
/// opened to it by sending one PEER_PING, and may then send announcements as
/// fast as the line carries them: each one reads a block from the database,
/// adds an entry to a table that is not pruned for a minute, writes a log
/// line and sends a request.
///
/// Go: `TestRound6AnUplinkHasNoMessageAllowance`. In full. The chain is the
/// first block and three made-up ones.
#[test]
fn round6_an_uplink_has_no_message_allowance() {
    let mesh = a_mesh(&[], &[], false, 4);

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();

    const SENT: usize = 5000;
    let requests = Arc::new(AtomicUsize::new(0));
    let (finished, has_finished) = channel::<Duration>();
    {
        let requests = requests.clone();
        std::thread::spawn(move || {
            let Ok((far, _)) = listener.accept() else {
                return;
            };
            // Count what the node sends back.
            {
                let reading = far.try_clone().expect("a second handle");
                std::thread::spawn(move || {
                    let mut reader = &reading;
                    loop {
                        let _ = reading.set_read_timeout(Some(Duration::from_secs(20)));
                        let Ok(frame) = read_frame(&mut reader) else {
                            return;
                        };
                        if frame.payload.starts_with(b"BLOCK_REQUEST:") {
                            requests.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
            let began = Instant::now();
            for i in 0..SENT {
                let announcement = Announcement {
                    height: 3,
                    hash: format!("{:064x}", i + 1),
                }
                .to_json();
                write_frame(&far, &format!("BLOCK_ANNOUNCE:{announcement}"));
            }
            let _ = finished.send(began.elapsed());
            std::thread::sleep(Duration::from_secs(15));
        });
    }

    {
        let (mesh, address) = (mesh.clone(), address.clone());
        std::thread::spawn(move || mesh.run_uplink(&address, "this-node"));
    }

    let took = has_finished
        .recv_timeout(Duration::from_secs(60))
        .expect("the announcements could not be sent");
    // Give the node a moment to finish answering.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && requests.load(Ordering::SeqCst) < SENT {
        std::thread::sleep(Duration::from_millis(50));
    }
    let elapsed = took + Duration::from_secs(10);
    let allowed = (50.0 + 20.0 * elapsed.as_secs_f64()) as usize;
    let held = mesh.relay.followed_blocks().len();
    let got = requests.load(Ordering::SeqCst);
    eprintln!(
        "{SENT} announcements sent in {took:?}; the node asked for {got} blocks and holds {held} entries in its table of blocks asked for"
    );
    assert!(
        got <= allowed,
        "the node acted on {got} announcements from one address in under {:?}; on a connection opened to it the allowance would have let through at most {allowed}",
        Duration::from_secs(elapsed.as_secs_f64().round() as u64)
    );
}
