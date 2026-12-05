//! A moment, counted as the Go program counts one.
//!
//! A node writes moments into its files as whole seconds since 1970, and
//! reads them back. A file may hold any number: one written when the clock
//! was wrong, or one somebody altered. What the Go program does with a
//! number at the far ends of what a number can be follows from how it
//! counts time, so a moment is counted the same way here: seconds since the
//! year 1, in 64 bits, and a difference between two moments that stops at
//! the largest it can hold. The Go functions this follows are `time.Unix`,
//! `Time.Add`, `Time.Sub`, `Time.After` and `Time.Before`. In one thing it
//! does not follow them: where Go's count wraps round when a moment is made
//! from a number too large, this one stops at the last moment there can be
//! (see `Moment::from_unix`).
//!
//! The Go program reads the machine's clock where it needs the time. Here
//! the time is handed in, so that a test can say what moment it is.

use std::time::{SystemTime, UNIX_EPOCH};

/// A length of time in nanoseconds, as Go's `time.Duration`.
pub type Span = i64;

/// One second.
pub const SECOND: Span = 1_000_000_000;
/// One minute.
pub const MINUTE: Span = 60 * SECOND;
/// One hour.
pub const HOUR: Span = 60 * MINUTE;

/// The seconds from the year 1, where Go's count begins, to 1970.
const UNIX_TO_INTERNAL: i64 = 62_135_596_800;

/// A moment on the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Moment {
    /// Seconds since the year 1.
    sec: i64,
    /// Nanoseconds into that second.
    nsec: i32,
}

impl Moment {
    /// The moment Go gives a time that was never set: the start of the
    /// year 1.
    pub const NEVER: Moment = Moment { sec: 0, nsec: 0 };

    /// The moment so many whole seconds after the start of 1970, or before
    /// it.
    ///
    /// Go: `time.Unix` wraps round, so a number too large to count from the
    /// year 1 comes out in the far past, and a refusal in a node's file
    /// that ends at such a number is passed over as long ended. That is
    /// mended here: such a number is the last moment there can be, so it is
    /// dated far ahead like any other and cut down the same way (number 35
    /// in `PARITY.md`).
    pub fn from_unix(seconds: i64) -> Self {
        Moment {
            sec: seconds.saturating_add(UNIX_TO_INTERNAL),
            nsec: 0,
        }
    }

    /// The moment so many seconds and nanoseconds after the start of 1970.
    pub fn from_unix_nanos(seconds: i64, nanoseconds: u32) -> Self {
        Moment::from_unix(seconds).plus(Span::from(nanoseconds))
    }

    /// The moment the machine's clock shows.
    pub fn now() -> Self {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(since) => Moment::from_unix_nanos(
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
                since.subsec_nanos(),
            ),
            // A clock set before 1970.
            Err(before) => {
                let before = before.duration();
                Moment::from_unix(-i64::try_from(before.as_secs()).unwrap_or(i64::MAX))
                    .plus(-Span::from(before.subsec_nanos()))
            }
        }
    }

    /// Whole seconds since the start of 1970.
    pub fn unix(self) -> i64 {
        self.sec.wrapping_sub(UNIX_TO_INTERNAL)
    }

    /// Whether this moment is later than the other.
    pub fn after(self, other: Moment) -> bool {
        self.sec > other.sec || self.sec == other.sec && self.nsec > other.nsec
    }

    /// Whether this moment is earlier than the other.
    pub fn before(self, other: Moment) -> bool {
        self.sec < other.sec || self.sec == other.sec && self.nsec < other.nsec
    }

    /// The moment so much later, or earlier for a span below nought. It
    /// stops at the last and the first moment there can be.
    pub fn plus(self, span: Span) -> Self {
        let mut seconds = span / SECOND;
        let mut nsec = self.nsec + (span % SECOND) as i32;
        if nsec >= SECOND as i32 {
            seconds += 1;
            nsec -= SECOND as i32;
        } else if nsec < 0 {
            seconds -= 1;
            nsec += SECOND as i32;
        }
        let sum = self.sec.wrapping_add(seconds);
        let sec = if (sum > self.sec) == (seconds > 0) {
            sum
        } else if seconds > 0 {
            i64::MAX
        } else {
            -i64::MAX
        };
        Moment { sec, nsec }
    }

    /// How much later this moment is than the other. A difference too large
    /// to hold is the largest there can be, either way.
    pub fn since(self, other: Moment) -> Span {
        let span = self
            .sec
            .wrapping_sub(other.sec)
            .wrapping_mul(SECOND)
            .wrapping_add(Span::from(self.nsec - other.nsec));
        if other.plus(span) == self {
            span
        } else if self.before(other) {
            Span::MIN
        } else {
            Span::MAX
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_the_seconds_it_was_made_from() {
        for seconds in [0, 1, -1, 1_796_000_000, 253_402_300_800] {
            assert_eq!(Moment::from_unix(seconds).unix(), seconds);
        }
        let at = Moment::from_unix_nanos(1_796_000_000, 999_999_999);
        assert_eq!(at.unix(), 1_796_000_000);
        assert!(at.after(Moment::from_unix(1_796_000_000)));
        assert!(at.before(Moment::from_unix(1_796_000_001)));
    }

    // Go: `time.Unix(last+1, 0)` wraps round and is before every moment a
    // clock shows (number 35 in `PARITY.md`). Here the count stops: every
    // number past the last that can be counted is that last moment, which
    // is 62,135,596,800 seconds short of the largest number, and none of
    // them is in the past.
    #[test]
    fn a_number_too_large_to_count_from_the_year_one_is_the_last_moment_and_never_the_past() {
        let now = Moment::from_unix(1_796_000_000);
        // The largest number that can be counted from the year 1.
        let last = i64::MAX - UNIX_TO_INTERNAL;
        assert_eq!(last, 9_223_371_974_719_179_007);
        assert!(Moment::from_unix(last).after(now));
        for too_large in [last + 1, last + 2, i64::MAX - 1, i64::MAX] {
            let moment = Moment::from_unix(too_large);
            assert!(moment.after(now), "{too_large} is in the past");
            assert!(!moment.before(now), "{too_large} is in the past");
            assert_eq!(moment, Moment::from_unix(last), "{too_large}");
            assert_eq!(moment.unix(), last, "{too_large}");
            assert_eq!(moment.since(now), Span::MAX, "{too_large}");
        }
        // The smallest number there is does not wrap: it is far in the past.
        assert!(Moment::from_unix(i64::MIN).before(now));
        assert_eq!(Moment::from_unix(i64::MIN).unix(), i64::MIN);
    }

    #[test]
    fn a_difference_is_exact_or_the_largest_there_can_be() {
        let now = Moment::from_unix_nanos(1_796_000_000, 250_000_000);
        assert_eq!(now.since(Moment::from_unix(1_796_000_000)), 250_000_000);
        assert_eq!(Moment::from_unix(1_795_999_990).since(now), -10_250_000_000);
        assert_eq!(now.plus(90 * MINUTE).since(now), 90 * MINUTE);
        assert_eq!(now.plus(-HOUR).since(now), -HOUR);
        // Further apart than a span can hold.
        assert_eq!(now.since(Moment::NEVER), Span::MAX);
        assert_eq!(Moment::NEVER.since(now), Span::MIN);
        assert_eq!(Moment::from_unix(i64::MAX).since(now), Span::MAX);
        assert_eq!(
            Moment::from_unix(i64::MAX - UNIX_TO_INTERNAL).since(now),
            Span::MAX
        );
    }

    #[test]
    fn a_moment_does_not_go_past_the_last_one() {
        let last = Moment::from_unix(i64::MAX - UNIX_TO_INTERNAL);
        assert_eq!(last.plus(10 * SECOND), last);
        assert!(!last.plus(10 * SECOND).before(last));
    }
}
