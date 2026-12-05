//! Where what the program says goes.
//!
//! The Go program speaks in three ways. `fmt.Println` writes a line to the
//! screen as it stands. `log.Println` writes it to the log (the standard
//! error stream) with the date and time before it. `announceNetworkStatus`
//! writes it to the log and also puts it in the list the miner's window
//! shows, with the time of day before it, where it survives the next
//! redrawing of the window. The parts ported so far hand what they have to
//! say to whoever started them; this is where it is said.

use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::keeper::Clock;

/// Something lines are written to.
pub type Stream = Box<dyn Write + Send>;

/// The program's voice.
pub struct Voice {
    clock: Arc<dyn Clock>,
    /// How many seconds the time shown is ahead of UTC.
    east_of_utc: i64,
    screen: Mutex<Stream>,
    log: Mutex<Stream>,
    /// The lines under "recent activity" in the miner's window, oldest
    /// first (Go: `liveTerminalEventLogs`).
    list: Mutex<Vec<String>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The year, month and day of a count of days since 1 January 1970.
fn date_of(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A moment as Go's `15:04:05` writes it. `seconds` is seconds since 1970
/// with the distance from UTC already added.
pub fn time_of_day_at(seconds: i64) -> String {
    let in_day = seconds.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        in_day / 3600,
        in_day / 60 % 60,
        in_day % 60
    )
}

/// A moment as Go's log writes it before a line: `2006/01/02 15:04:05`.
pub fn log_stamp_at(seconds: i64) -> String {
    let (year, month, day) = date_of(seconds.div_euclid(86_400));
    format!("{year:04}/{month:02}/{day:02} {}", time_of_day_at(seconds))
}

/// A moment as it is written in the name of a file kept beside another:
/// `20060102-150405`. (The Go program keeps no such file: number 98 in
/// `PARITY.md`.)
pub fn file_stamp_at(seconds: i64) -> String {
    let (year, month, day) = date_of(seconds.div_euclid(86_400));
    let time: String = time_of_day_at(seconds)
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    format!("{year:04}{month:02}{day:02}-{time}")
}

impl Voice {
    /// `east_of_utc` is how many seconds the machine's own time is ahead of
    /// UTC. `screen` is where the Go program's `fmt` writes (the standard
    /// output) and `log` where its log writes (the standard error stream).
    pub fn new(clock: Arc<dyn Clock>, east_of_utc: i64, screen: Stream, log: Stream) -> Self {
        Voice {
            clock,
            east_of_utc,
            screen: Mutex::new(screen),
            log: Mutex::new(log),
            list: Mutex::new(Vec::new()),
        }
    }

    /// How many seconds the time shown is ahead of UTC.
    pub fn east_of_utc(&self) -> i64 {
        self.east_of_utc
    }

    fn shown_seconds(&self) -> i64 {
        self.clock.unix().wrapping_add(self.east_of_utc)
    }

    /// The time of day, as the window's list writes it.
    pub fn time_of_day(&self) -> String {
        time_of_day_at(self.shown_seconds())
    }

    /// A line on the screen, as it stands (Go: `fmt.Println`).
    pub fn print(&self, line: &str) {
        let mut screen = locked(&self.screen);
        let _ = writeln!(screen, "{line}");
        let _ = screen.flush();
    }

    /// Bytes on the screen as they stand, with no line ended for them: a
    /// question that is answered on its own line (Go: `fmt.Print`).
    pub fn write_on_screen(&self, bytes: &[u8]) {
        let mut screen = locked(&self.screen);
        let _ = screen.write_all(bytes);
        let _ = screen.flush();
    }

    /// Several lines on the screen, together.
    pub fn print_lines(&self, lines: &[String]) {
        let mut screen = locked(&self.screen);
        for line in lines {
            let _ = writeln!(screen, "{line}");
        }
        let _ = screen.flush();
    }

    /// A line in the log, with the date and time before it (Go:
    /// `log.Println`, and `noteNetworkEvent`). On a person's screen the
    /// next redrawing of the window wipes it away.
    pub fn log(&self, line: &str) {
        let stamp = log_stamp_at(self.shown_seconds());
        let mut log = locked(&self.log);
        let _ = writeln!(log, "{stamp} {line}");
        let _ = log.flush();
    }

    /// A line in the log and in the window's list, where it survives the
    /// next redrawing (Go: `announceNetworkStatus`). It is for things the
    /// person at the screen needs to know and that happen rarely.
    pub fn announce(&self, line: &str) {
        self.log(line);
        let listed = format!("[{}] {line}", self.time_of_day());
        locked(&self.list).push(listed);
    }

    /// A line put in the window's list as it stands.
    pub fn list(&self, line: String) {
        locked(&self.list).push(line);
    }

    /// The window's list, held while it is read or shortened.
    pub fn with_list<A>(&self, work: impl FnOnce(&mut Vec<String>) -> A) -> A {
        work(&mut locked(&self.list))
    }
}

/// A place lines are kept in, for tests and for whoever wants to read what
/// was said: every clone writes to the same text.
#[derive(Debug, Clone, Default)]
pub struct Kept(Arc<Mutex<Vec<u8>>>);

impl Kept {
    pub fn new() -> Self {
        Kept::default()
    }

    /// Everything written so far.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&locked(&self.0)).into_owned()
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        locked(&self.0).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
