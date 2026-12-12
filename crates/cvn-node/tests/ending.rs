//! The word to end, and what a program still does once it has it.
//!
//! The Go program does nothing when it is told to end. This program asks its
//! router to forward its ports no longer (`PORTING.md`, follow-up 19), and
//! for that a part of it must hear the word and the end must wait for it a
//! moment.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_node::start::ending::Ending;

const LONG: Duration = Duration::from_secs(30);
const SHORT: Duration = Duration::from_millis(30);

#[test]
fn a_wait_that_runs_out_says_to_go_on() {
    let ending = Ending::new();
    let began = Instant::now();
    assert!(ending.sleep(SHORT));
    assert!(began.elapsed() >= SHORT);
    assert!(!ending.is_told());
}

#[test]
fn a_wait_ends_at_the_word_and_says_not_to_go_on() {
    let ending = Ending::new();
    let waiting = {
        let ending = Arc::clone(&ending);
        std::thread::spawn(move || {
            let began = Instant::now();
            (ending.sleep(LONG), began.elapsed())
        })
    };
    std::thread::sleep(SHORT);
    ending.tell();
    let (goes_on, waited) = waiting.join().expect("the wait ends");
    assert!(!goes_on);
    assert!(waited < LONG / 2, "it waited {waited:?}");
    assert!(ending.is_told());
    // And no wait begins after the word.
    let began = Instant::now();
    assert!(!ending.sleep(LONG));
    assert!(began.elapsed() < LONG / 2);
}

#[test]
fn the_end_waits_for_work_that_is_still_to_be_done() {
    let ending = Ending::new();
    let work = ending.work();
    let worker = {
        let ending = Arc::clone(&ending);
        std::thread::spawn(move || {
            while ending.sleep(LONG) {}
            // What is done at the end takes a moment.
            std::thread::sleep(SHORT * 3);
            drop(work);
        })
    };
    ending.tell();
    let began = Instant::now();
    assert!(
        ending.wait_for_the_work(LONG),
        "the work was not waited for"
    );
    let waited = began.elapsed();
    assert!(waited >= SHORT * 2, "it waited {waited:?}");
    assert!(waited < LONG / 2, "it waited {waited:?}");
    worker.join().expect("the worker ends");
}

#[test]
fn the_end_waits_no_longer_than_it_is_given() {
    let ending = Ending::new();
    let _never_done = ending.work();
    ending.tell();
    let began = Instant::now();
    assert!(!ending.wait_for_the_work(SHORT));
    let waited = began.elapsed();
    assert!(waited >= SHORT && waited < LONG / 2, "it waited {waited:?}");
}

#[test]
fn an_end_with_no_work_to_wait_for_does_not_wait() {
    let ending = Ending::new();
    ending.tell();
    let began = Instant::now();
    assert!(ending.wait_for_the_work(LONG));
    assert!(began.elapsed() < LONG / 2);
    // Nor for work that was done before the word came.
    let ending = Ending::new();
    drop(ending.work());
    drop(ending.work());
    ending.tell();
    assert!(ending.wait_for_the_work(LONG));
}

// The word is listened for from the first time the router forwards the
// ports, and not before: a node with nothing to give back ends as the Go
// program does.
#[test]
fn only_a_router_that_forwards_the_ports_has_the_end_wait() {
    use cvn_net::router::Said;
    use cvn_node::start::run::forwards_the_ports;
    let (ports, external_ip) = ("18080-18081".to_string(), "203.0.113.7".to_string());
    assert!(forwards_the_ports(&Said::Mapped {
        ports: ports.clone(),
        external_ip: external_ip.clone()
    }));
    assert!(forwards_the_ports(&Said::CarrierGradeNat {
        ports: ports.clone(),
        external_ip
    }));
    assert!(!forwards_the_ports(&Said::Disabled));
    assert!(!forwards_the_ports(&Said::PublicAddress(
        "203.0.113.7".parse().expect("an address")
    )));
    assert!(!forwards_the_ports(&Said::Unavailable {
        ports: ports.clone(),
        reason: String::new()
    }));
    assert!(!forwards_the_ports(&Said::GivenBack { ports }));
}
