//! Telling the owner that a newer release of the program is out.
//!
//! The Go program never does, and neither did this one (`PORTING.md`,
//! "After the change-over", number 8). A node, and a machine mining at a
//! pool, asks GitHub's list of this program's releases a few minutes after
//! it starts and once a day after that, and says one line when a release
//! is newer than itself. That is all it does: it downloads nothing,
//! changes nothing, and tells other nodes nothing. Which release a node
//! runs is still not said to other nodes; that is the second half of
//! number 8 and waits, since it changes what nodes say to each other.
//!
//! Asking is switched off by setting `CVN_NO_RELEASE_CHECK` to anything
//! but a word for no (`0`, `false`, `no`, `off`), and a node started
//! `--private` never asks. The question goes the way the wallet's
//! questions go, through a proxy where one is set.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use cvn_core::go_json::{Value, read_map};
use cvn_wallet::nodes::Web;

use super::run::Program;

/// The release this program is. It is changed when a release is cut, with
/// `RELEASE_NOTES.md`: a test holds the two together, and the workflow
/// that builds a release holds this name to the tag. Between two releases
/// the program calls itself by the last one.
pub const THIS_RELEASE: &str = "v5.0.0-rc25a";

/// Where GitHub lists this program's releases for a program to read: the
/// ten newest, candidates among them.
pub const RELEASES_ASKED_AT: &str =
    "https://api.github.com/repos/kalashnikovski/cvn_rust/releases?per_page=10";
/// Where a person reads them.
pub const RELEASES_SHOWN_AT: &str = "https://github.com/kalashnikovski/cvn_rust/releases";
/// How long the answer may take, and how much of it is read. Ten releases
/// with their notes and their files are a few hundred thousand bytes.
pub const ASKED_WITHIN: Duration = Duration::from_secs(20);
pub const ANSWER_AT_MOST: u64 = 4 * 1024 * 1024;
/// How long after it starts the program first asks, and how often after
/// that. GitHub answers sixty such questions an hour from one address.
pub const FIRST_ASKED_AFTER: Duration = Duration::from_secs(3 * 60);
pub const ASKED_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// The setting that switches the asking off.
pub const SWITCHED_OFF_BY: &str = "CVN_NO_RELEASE_CHECK";

/// A full release, where a candidate has its number.
const FULL: u32 = u32::MAX;

/// A release by its name, `v5.0.0-rc17` or `v5.0.0`. They are in the order
/// they come out: by their three numbers, and a release itself after every
/// candidate for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Release {
    major: u32,
    minor: u32,
    patch: u32,
    /// Which candidate it is, or `FULL`.
    candidate: u32,
}

/// A number as a release's name writes one: up to six digits, the plain
/// way.
fn number(text: &str) -> Option<u32> {
    let plain = !text.is_empty()
        && text.len() <= 6
        && text.bytes().all(|digit| digit.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if plain { text.parse().ok() } else { None }
}

impl Release {
    /// Reads a release's name. Nothing but the plain form is one: what is
    /// read here ends up in a line on the owner's screen.
    pub fn parse(tag: &str) -> Option<Release> {
        let rest = tag.strip_prefix('v')?;
        let (numbers, candidate) = match rest.split_once("-rc") {
            Some((numbers, candidate)) => (numbers, number(candidate).filter(|it| *it >= 1)?),
            None => (rest, FULL),
        };
        let mut parts = numbers.split('.');
        let major = number(parts.next()?)?;
        let minor = number(parts.next()?)?;
        let patch = number(parts.next()?)?;
        parts.next().is_none().then_some(Release {
            major,
            minor,
            patch,
            candidate,
        })
    }

    /// Whether it is a release itself and no candidate for one.
    pub fn is_full(&self) -> bool {
        self.candidate == FULL
    }
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.is_full() {
            write!(f, "-rc{}", self.candidate)?;
        }
        Ok(())
    }
}

/// The newest release in GitHub's answer, wherever in the list it stands:
/// of all of them, or of the full releases alone. A release still being
/// drafted is not out, and a name of another form is passed over. Nothing
/// if the answer is no list of releases or names none.
pub fn newest_listed(body: &[u8], candidates_too: bool) -> Option<Release> {
    // The reader at hand reads an object, so the list is put in one.
    let mut held = Vec::with_capacity(body.len() + 16);
    held.extend_from_slice(b"{\"releases\":");
    held.extend_from_slice(body);
    held.push(b'}');
    let read = read_map(&held).ok()?;
    let Some(Value::List(listed)) = read.get("releases") else {
        return None;
    };
    listed
        .iter()
        .filter_map(|entry| {
            let Value::Object(said) = entry else {
                return None;
            };
            if matches!(said.get("draft"), Some(Value::Bool(true))) {
                return None;
            }
            match said.get("tag_name") {
                Some(Value::Text(tag)) => Release::parse(tag),
                _ => None,
            }
        })
        .filter(|release| candidates_too || release.is_full())
        .max()
}

/// What is kept from one asking to the next.
pub struct Watch {
    own: Release,
    /// The newest release the owner was told of.
    told_of: Option<Release>,
}

impl Watch {
    pub fn new(own: Release) -> Self {
        Watch { own, told_of: None }
    }

    /// Looks at GitHub's answer and gives the line for the owner, once
    /// for each release newer than this program. One who runs a candidate
    /// is told of every newer release; one who runs a full release, of
    /// full releases only.
    pub fn look(&mut self, body: &[u8]) -> Option<String> {
        let newest = newest_listed(body, !self.own.is_full())?;
        if newest <= self.own || self.told_of.is_some_and(|told| newest <= told) {
            return None;
        }
        self.told_of = Some(newest);
        Some(format!(
            "📦 [RELEASE] A newer release of this program is out: {newest} (this one is {}). What it changes, and its packages: {RELEASES_SHOWN_AT}",
            self.own
        ))
    }
}

/// Asks GitHub for the list, where it is and nowhere it points to. Nothing
/// unless it answered with the list, whole.
///
/// One byte more than [`ANSWER_AT_MOST`] is asked for, and an answer that
/// long is none: the reader stops at what it was asked for and calls what
/// it has whole, so an answer cut off at the limit itself could not be
/// told from one that ended there (the third round of outside review, part
/// R13, N-13).
pub fn ask(web: &dyn Web) -> Option<Vec<u8>> {
    let answer = web.get_where_asked(
        RELEASES_ASKED_AT,
        ASKED_WITHIN,
        ANSWER_AT_MOST.saturating_add(1),
    )?;
    let within = u64::try_from(answer.body.len()).is_ok_and(|long| long <= ANSWER_AT_MOST);
    (answer.status == 200 && answer.whole && within).then_some(answer.body)
}

/// Whether the owner left the asking on, by what the setting holds. It is
/// left on by a setting that is empty or says no: `0`, `false`, `no` or
/// `off`, in capitals or not, with or without blanks round it. Anything
/// else switches it off.
///
/// Anything at all used to switch it off, `0` and `false` among them, as
/// the program's other settings of this kind still do; one who wrote
/// `CVN_NO_RELEASE_CHECK=0` meant the asking to go on (the third round of
/// outside review, part R13, N-14).
pub fn is_wanted(setting: &str) -> bool {
    let setting = setting.trim();
    setting.is_empty()
        || ["0", "false", "no", "off"]
            .iter()
            .any(|no| setting.eq_ignore_ascii_case(no))
}

/// What a node started `--private` says once at its start, in place of
/// asking.
pub const NOT_ASKED_WHEN_PRIVATE: &str = "🔒 [PRIVATE] This node is private, so it does not ask GitHub whether a newer release of this program is out: GitHub would see its address. The releases are listed at https://github.com/kalashnikovski/cvn_rust/releases";

/// Whether a node asks, by whether it was started `--private` and by what
/// the setting holds. A private node keeps its address to the seeds, and
/// GitHub would see it: such a node never asks (the third round of outside
/// review, part R13, N-05).
pub fn is_asked(private: bool, setting: &str) -> bool {
    !private && is_wanted(setting)
}

/// Asks a while after the start and then once a day, and hands each line
/// for the owner to `say`. `wait` waits as long as it is told, and ends
/// the asking by answering no.
pub fn keep_asking(
    web: &dyn Web,
    own: Release,
    say: &dyn Fn(&str),
    wait: &dyn Fn(Duration) -> bool,
) {
    let mut watch = Watch::new(own);
    let mut next = FIRST_ASKED_AFTER;
    while wait(next) {
        if let Some(line) = ask(web).and_then(|body| watch.look(&body)) {
            say(&line);
        }
        next = ASKED_EVERY;
    }
}

/// Where the owner reads the line: a node keeps it in its window's list,
/// and a machine mining at a pool, which has no window, in its log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    InTheWindow,
    InTheLog,
}

/// For a node: has it ask as [`watch_for_newer_releases`] does, unless it
/// was started `--private`, which asks nothing and says so once.
pub fn watch_for_newer_releases_of_a_node(program: &Program, private: bool) {
    if private {
        program.voice.announce(NOT_ASKED_WHEN_PRIVATE);
        return;
    }
    watch_for_newer_releases(program, Told::InTheWindow);
}

/// Has the program ask now and then for as long as it runs, and tell its
/// owner of a newer release. Nothing is asked where the owner switched it
/// off.
pub fn watch_for_newer_releases(program: &Program, told: Told) {
    if !is_wanted(&program.env(SWITCHED_OFF_BY)) {
        return;
    }
    let Some(own) = Release::parse(THIS_RELEASE) else {
        return;
    };
    let (web, voice) = (
        Arc::clone(&program.wallet_world.web),
        Arc::clone(&program.voice),
    );
    let _ = std::thread::Builder::new()
        .name("newer release".to_string())
        .spawn(move || {
            keep_asking(
                &*web,
                own,
                &|line| match told {
                    Told::InTheWindow => voice.announce(line),
                    Told::InTheLog => voice.log(line),
                },
                &|long| {
                    std::thread::sleep(long);
                    true
                },
            );
        });
}
