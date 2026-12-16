//! Turns at work that takes a whole core: checking the proofs miners hand
//! in to a pool.
//!
//! Not in the Go program, which checks every answer on the thread of its
//! connection, as many at once as come. A few addresses with 32 connections
//! each could so have a machine of one core work on a hundred proofs
//! together (the fifth round of outside review, part R17, F-4).

use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// Gives out so many turns at once and no more. Of those that wait, the
/// address that had a turn longest ago goes first, so that one with many
/// connections cannot keep the others waiting behind all of them.
pub struct Turns {
    at_once: usize,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    running: usize,
    /// Numbers given to those that come, in their order.
    came: u64,
    /// The waiting, in the order they came: the number and the address.
    waiting: Vec<(u64, String)>,
    /// Those whose turn it is and who have not yet seen it.
    called: HashSet<u64>,
    /// How many turns were given, and for each address that waits now,
    /// which was its last.
    given: u64,
    last: HashMap<String, u64>,
}

/// One turn, over when it is dropped.
pub struct Turn<'a>(&'a Turns);

impl Turns {
    /// `at_once` turns at a time, and one where that is nought.
    pub fn new(at_once: usize) -> Self {
        Turns {
            at_once: at_once.max(1),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a turn for an address.
    pub fn wait(&self, host: &str) -> Turn<'_> {
        let mut state = self.state();
        state.came += 1;
        let number = state.came;
        state.waiting.push((number, host.to_string()));
        self.call_next(&mut state);
        while !state.called.remove(&number) {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        Turn(self)
    }

    /// How many wait now.
    pub fn waiting(&self) -> usize {
        self.state().waiting.len()
    }

    /// Calls as many of the waiting as there are turns free.
    fn call_next(&self, state: &mut State) {
        while state.running < self.at_once {
            let next = state
                .waiting
                .iter()
                .enumerate()
                .min_by_key(|(_, (number, host))| (state.last.get(host).copied(), *number))
                .map(|(place, _)| place);
            let Some(place) = next else {
                break;
            };
            let (number, host) = state.waiting.remove(place);
            state.running += 1;
            state.given += 1;
            state.called.insert(number);
            // Only an address with more of its connections waiting is
            // remembered, so the list is never longer than the waiting.
            if state.waiting.iter().any(|(_, other)| *other == host) {
                let given = state.given;
                state.last.insert(host, given);
            } else {
                state.last.remove(&host);
            }
        }
        self.changed.notify_all();
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.running -= 1;
        self.0.call_next(&mut state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    /// Has each address wait in this order behind a turn that is taken, and
    /// gives the order their turns came in.
    fn order_of(hosts: &[&str]) -> Vec<String> {
        let turns = Arc::new(Turns::new(1));
        let order = Arc::new(Mutex::new(Vec::new()));
        let held = turns.wait("whoever is first");
        let threads: Vec<_> = hosts
            .iter()
            .enumerate()
            .map(|(before, host)| {
                let (turns_too, order, host) =
                    (Arc::clone(&turns), Arc::clone(&order), host.to_string());
                let thread = std::thread::spawn(move || {
                    let _turn = turns_too.wait(&host);
                    order.lock().unwrap().push(host);
                });
                while turns.waiting() <= before {
                    std::thread::sleep(Duration::from_millis(1));
                }
                thread
            })
            .collect();
        drop(held);
        for thread in threads {
            thread.join().expect("a turn");
        }
        let state = turns.state();
        assert_eq!((state.running, state.waiting.len()), (0, 0));
        assert!(state.last.is_empty() && state.called.is_empty());
        drop(state);
        Arc::try_unwrap(order).unwrap().into_inner().unwrap()
    }

    #[test]
    fn an_address_with_many_waiting_does_not_go_before_the_others_each_time() {
        assert_eq!(
            order_of(&["many", "many", "many", "many", "one", "two"]),
            ["many", "one", "two", "many", "many", "many"]
        );
        assert_eq!(order_of(&["c", "a", "b"]), ["c", "a", "b"], "as they came");
    }

    #[test]
    fn so_many_turns_are_given_at_once_and_no_more() {
        let turns = Arc::new(Turns::new(2));
        let (first, _second) = (turns.wait("a"), turns.wait("a"));
        let waits = Arc::clone(&turns);
        let third = std::thread::spawn(move || drop(waits.wait("b")));
        while turns.waiting() == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(turns.waiting(), 1, "two are at work");
        drop(first);
        third.join().expect("a turn");
        // Nought would be nobody's turn ever.
        drop(Turns::new(0).wait("a"));
    }

    #[test]
    fn a_turn_that_ends_in_a_fault_is_given_back() {
        let turns = Arc::new(Turns::new(1));
        let faulty = Arc::clone(&turns);
        let ended = std::thread::spawn(move || {
            let _turn = faulty.wait("a");
            panic!("a fault in the check");
        })
        .join();
        assert!(ended.is_err());
        drop(turns.wait("b"));
    }
}
