//! The word to end, and what a program still does once it has it.
//!
//! The Go program does nothing when it is told to end: the system ends it
//! in the middle of whatever it is doing. This program has one thing to do
//! first, which is to ask its router to forward its ports no longer
//! (`PORTING.md`, follow-up 19). The part that does it waits here for the
//! word, and the end waits here a moment for that part.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    /// The program was told to end.
    told: bool,
    /// How many things are still to be done before it ends.
    work: usize,
}

/// Where the word to end is passed on. The machine tells it (Ctrl-C, a
/// closed window, a service that is stopped); the parts of the program that
/// have something to do first wait on it.
#[derive(Default)]
pub struct Ending {
    state: Mutex<State>,
    changed: Condvar,
}

/// One thing that is to be done before the program ends. It is done when
/// this is let go.
pub struct Work(Arc<Ending>);

impl Drop for Work {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.work = state.work.saturating_sub(1);
        self.0.changed.notify_all();
    }
}

impl Ending {
    pub fn new() -> Arc<Self> {
        Arc::new(Ending::default())
    }

    /// What is held is two plain values, right whatever a thread that
    /// stopped with a fault was doing.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `done` says so of the state, and no longer than
    /// `at_most`. It says whether it came to that.
    fn wait_until(&self, at_most: Duration, done: impl Fn(&State) -> bool) -> bool {
        let until = Instant::now() + at_most;
        let mut state = self.state();
        loop {
            if done(&state) {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Waits so long, or until the program is told to end, and says whether
    /// to go on: no, once the word has come.
    pub fn sleep(&self, long: Duration) -> bool {
        !self.wait_until(long, |state| state.told)
    }

    /// The program was told to end.
    pub fn tell(&self) {
        self.state().told = true;
        self.changed.notify_all();
    }

    pub fn is_told(&self) -> bool {
        self.state().told
    }

    /// Says that something is to be done before the program ends.
    pub fn work(self: &Arc<Self>) -> Work {
        self.state().work += 1;
        Work(Arc::clone(self))
    }

    /// Waits until everything that was to be done first is done, and no
    /// longer than `at_most`. It says whether everything was done.
    pub fn wait_for_the_work(&self, at_most: Duration) -> bool {
        self.wait_until(at_most, |state| state.work == 0)
    }
}
