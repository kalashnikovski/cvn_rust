//! Telling the owner that a newer release of the program is out.
//!
//! The Go program never does (`PORTING.md`, "After the change-over",
//! number 8, the first half). A node asks GitHub's list of this program's
//! releases now and then and says one line when one is newer than itself.
//! It downloads nothing and tells other nodes nothing.

use std::sync::Mutex;
use std::time::Duration;

use cvn_node::start::newer_release::{
    ANSWER_AT_MOST, ASKED_EVERY, ASKED_WITHIN, FIRST_ASKED_AFTER, RELEASES_ASKED_AT, Release,
    SWITCHED_OFF_BY, THIS_RELEASE, Watch, ask, is_wanted, keep_asking, newest_listed,
};
use cvn_wallet::nodes::{Answer, Web};

fn release(tag: &str) -> Release {
    Release::parse(tag).unwrap_or_else(|| panic!("{tag} is a release's name"))
}

#[test]
fn a_releases_name_is_read_and_written_back_as_it_was() {
    for tag in [
        "v5.0.0-rc16",
        "v5.0.0-rc1",
        "v5.0.0",
        "v0.0.1",
        "v12.34.56-rc789",
    ] {
        assert_eq!(release(tag).to_string(), tag);
    }
}

#[test]
fn releases_are_put_in_the_order_they_come_out() {
    let in_order = [
        "v4.9.9",
        "v5.0.0-rc2",
        "v5.0.0-rc9",
        "v5.0.0-rc10",
        "v5.0.0-rc16",
        "v5.0.0-rc17",
        // The release itself comes after every candidate for it.
        "v5.0.0",
        "v5.0.1-rc1",
        "v5.0.1",
        "v5.1.0-rc1",
        "v5.1.0",
        "v5.10.0",
        "v6.0.0-rc1",
    ];
    for pair in in_order.windows(2) {
        assert!(release(pair[0]) < release(pair[1]), "{pair:?}");
    }
}

// What is read ends up in a line on the owner's screen, so nothing is
// taken for a release's name but the plain form.
#[test]
fn anything_but_the_plain_form_is_no_releases_name() {
    for tag in [
        "",
        "v",
        "5.0.0",
        "V5.0.0",
        "v5.0",
        "v5.0.0.0",
        "v5.0.0-rc",
        "v5.0.0-rc0",
        "v5.0.0-rc17x",
        "v5.0.0-RC17",
        "v5.0.0-beta1",
        "v5.0.0-rc1-rc2",
        "v05.0.0",
        "v5.00.0",
        "v5.0.0-rc017",
        "v5.-1.0",
        "v5.0.0 ",
        " v5.0.0",
        "v5.0.0\n",
        "v5.0.0\u{1b}[2J",
        "v1234567.0.0",
        "v5.0.0-rc1234567",
        "v٥.0.0",
        "cvn-6.26.0-2",
    ] {
        assert_eq!(Release::parse(tag), None, "{tag:?}");
    }
}

/// GitHub's answer as it gives it, cut down to what matters and a little
/// of what does not: each release with its author and its files as
/// objects of their own.
fn githubs_answer(tags: &[(&str, bool)]) -> Vec<u8> {
    let entries: Vec<String> = tags
        .iter()
        .map(|(tag, draft)| {
            format!(
                "{{\"url\":\"https://api.github.com/repos/o/r/releases/1\",\"id\":1,\"author\":{{\"login\":\"somebody\",\"id\":2}},\"tag_name\":\"{tag}\",\"name\":\"{tag}\",\"draft\":{draft},\"prerelease\":true,\"assets\":[{{\"name\":\"cvn_rust_windows.zip\",\"size\":3}}],\"body\":\"Release notes. \\\"tag_name\\\":\\\"v99.0.0\\\" is only said here.\"}}"
            )
        })
        .collect();
    format!("[{}]", entries.join(",")).into_bytes()
}

#[test]
fn the_newest_release_of_githubs_list_is_found_whatever_its_place() {
    let body = githubs_answer(&[
        ("v5.0.0-rc16", false),
        ("v5.0.0-rc18", false),
        ("v5.0.0-rc17", false),
        ("v5.0.0-rc15", false),
    ]);
    assert_eq!(newest_listed(&body, true), Some(release("v5.0.0-rc18")));
    // A release still being drafted is not out, and a name of another
    // form is passed over.
    let body = githubs_answer(&[
        ("v5.0.0-rc19", true),
        ("nightly", false),
        ("v5.0.0-rc17", false),
    ]);
    assert_eq!(newest_listed(&body, true), Some(release("v5.0.0-rc17")));
    // Of full releases only, where candidates are not wanted.
    let body = githubs_answer(&[
        ("v5.0.1-rc2", false),
        ("v5.0.0", false),
        ("v5.0.0-rc17", false),
    ]);
    assert_eq!(newest_listed(&body, true), Some(release("v5.0.1-rc2")));
    assert_eq!(newest_listed(&body, false), Some(release("v5.0.0")));
}

#[test]
fn an_answer_that_is_no_list_of_releases_names_none() {
    for body in [
        &b""[..],
        b"[]",
        b"null",
        b"{}",
        b"{\"message\":\"API rate limit exceeded\"}",
        b"[1,2,3]",
        b"[{\"tag_name\":5}]",
        b"[{\"name\":\"v5.0.0\"}]",
        b"<html>Not Found</html>",
        // Cut off in the middle, as an answer longer than is read would be.
        b"[{\"tag_name\":\"v5.0.0-rc17\",\"draft\":fal",
        b"[{\"tag_name\":\"v5.0.0-rc17\"}",
    ] {
        assert_eq!(
            newest_listed(body, true),
            None,
            "{}",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn the_owner_is_told_once_of_each_newer_release_and_never_of_an_older_one() {
    let mut watch = Watch::new(release("v5.0.0-rc16"));
    let same = githubs_answer(&[("v5.0.0-rc16", false), ("v5.0.0-rc15", false)]);
    assert_eq!(watch.look(&same), None);
    let newer = githubs_answer(&[("v5.0.0-rc17", false), ("v5.0.0-rc16", false)]);
    assert_eq!(
        watch.look(&newer).as_deref(),
        Some(
            "📦 [RELEASE] A newer release of this program is out: v5.0.0-rc17 (this one is v5.0.0-rc16). What it changes, and its packages: https://github.com/kalashnikovski/cvn_rust/releases"
        )
    );
    // Asked again the next day, with nothing new out.
    assert_eq!(watch.look(&newer), None);
    assert_eq!(watch.look(&same), None);
    assert_eq!(watch.look(b"not an answer"), None);
    // And told again when one newer still is out.
    let newer_still = githubs_answer(&[("v5.0.0", false), ("v5.0.0-rc17", false)]);
    let line = watch.look(&newer_still).expect("a line");
    assert!(
        line.contains("is out: v5.0.0 (this one is v5.0.0-rc16)"),
        "{line}"
    );
    assert_eq!(watch.look(&newer_still), None);
}

// Somebody who runs a full release did not ask to try the next one out.
#[test]
fn one_who_runs_a_full_release_is_told_of_full_releases_only() {
    let mut watch = Watch::new(release("v5.0.0"));
    let candidate = githubs_answer(&[("v5.0.1-rc1", false), ("v5.0.0", false)]);
    assert_eq!(watch.look(&candidate), None);
    let full = githubs_answer(&[("v5.0.1", false), ("v5.0.1-rc1", false)]);
    assert!(watch.look(&full).is_some());
}

/// Answers every question the same way, and keeps what was asked.
struct GitHub {
    answer: Option<Answer>,
    asked: Mutex<Vec<(String, Duration, u64)>>,
}

impl GitHub {
    fn answering(status: u16, body: &[u8], whole: bool) -> Self {
        GitHub {
            answer: Some(Answer {
                status,
                body: body.to_vec(),
                whole,
            }),
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl Web for GitHub {
    fn get(&self, _url: &str, _within: Duration, _at_most: u64) -> Option<Answer> {
        panic!("the list is asked for where it is and nowhere it points to")
    }

    fn get_where_asked(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        self.asked
            .lock()
            .unwrap()
            .push((url.to_string(), within, at_most));
        self.answer.as_ref().map(|answer| Answer {
            status: answer.status,
            body: answer.body.clone(),
            whole: answer.whole,
        })
    }

    fn post_json(
        &self,
        _url: &str,
        _body: &[u8],
        _within: Duration,
        _at_most: u64,
    ) -> Result<Answer, String> {
        panic!("nothing is handed to GitHub")
    }
}

#[test]
fn the_list_is_asked_for_at_githubs_own_address_and_only_a_whole_answer_is_taken() {
    let body = githubs_answer(&[("v5.0.0-rc17", false)]);
    let github = GitHub::answering(200, &body, true);
    assert_eq!(ask(&github), Some(body.clone()));
    assert_eq!(
        *github.asked.lock().unwrap(),
        [(
            "https://api.github.com/repos/kalashnikovski/cvn_rust/releases?per_page=10".to_string(),
            ASKED_WITHIN,
            // One byte more than is taken, so that a longer answer shows.
            ANSWER_AT_MOST + 1
        )]
    );
    assert_eq!(RELEASES_ASKED_AT, github.asked.lock().unwrap()[0].0);
    // Asked too often, not found, read with a fault, or not answered.
    assert_eq!(ask(&GitHub::answering(403, &body, true)), None);
    assert_eq!(ask(&GitHub::answering(404, &body, true)), None);
    assert_eq!(ask(&GitHub::answering(200, &body, false)), None);
    let nobody = GitHub {
        answer: None,
        asked: Mutex::new(Vec::new()),
    };
    assert_eq!(ask(&nobody), None);
}

// An answer longer than is read comes back cut off at the limit, and the
// reader that cut it says it read it whole. One byte more than the limit
// is asked for, and an answer that long is no answer (the third round of
// outside review, part R13, N-13). The wallet holds its answers so
// (`cvn-wallet`, `nodes.rs`).
#[test]
fn an_answer_cut_off_at_the_limit_is_not_taken_for_the_whole_list() {
    let limit = usize::try_from(ANSWER_AT_MOST).unwrap();
    // A list that would be read as it stands, with blanks after it.
    let mut body = githubs_answer(&[("v5.0.0-rc17", false)]);
    body.resize(limit, b' ');
    // (Not compared with `assert_eq!`, which would print four million
    // bytes where it fails.)
    assert!(
        ask(&GitHub::answering(200, &body, true)).is_some_and(|taken| taken == body),
        "an answer of the most that is taken"
    );
    body.push(b' ');
    assert!(
        ask(&GitHub::answering(200, &body, true)).is_none(),
        "an answer one byte longer"
    );
}

// The program's own name for itself is written in one place, and a release
// is cut with its notes: the two say the same release, so that neither is
// changed without the other. The workflow that builds a release holds the
// name to the tag in the same way.
#[test]
fn the_program_knows_itself_by_the_release_its_notes_are_for() {
    // The rehearsal build: its name is no release's name, so that no
    // program takes it for a release newer than its own, and it never asks
    // whether a newer one is out.
    assert_eq!(THIS_RELEASE, "v5.0.0-rc25a");
    assert_eq!(Release::parse(THIS_RELEASE), None);
    let notes = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../RELEASE_NOTES.md"
    ))
    .expect("the release notes");
    let first_line = notes.lines().next().unwrap_or_default();
    let said = match THIS_RELEASE.split_once("-rc") {
        Some((_, candidate)) => format!("Release candidate {candidate}. "),
        None => format!("Release {}. ", THIS_RELEASE.trim_start_matches('v')),
    };
    assert!(
        first_line.starts_with(&said),
        "the notes begin {:?}, and the program calls itself {THIS_RELEASE}",
        first_line.chars().take(40).collect::<String>()
    );
}

// The asking itself: a few minutes after the start, then once a day, and
// the owner hears of a release once. The wait is handed in, and ends the
// asking when it says so.
#[test]
fn the_list_is_asked_for_a_while_after_the_start_and_then_once_a_day() {
    let body = githubs_answer(&[("v5.0.0-rc17", false)]);
    let github = GitHub::answering(200, &body, true);
    let waited = Mutex::new(Vec::new());
    let said = Mutex::new(Vec::new());
    keep_asking(
        &github,
        release("v5.0.0-rc16"),
        &|line: &str| said.lock().unwrap().push(line.to_string()),
        &|long: Duration| {
            let mut waited = waited.lock().unwrap();
            waited.push(long);
            waited.len() <= 3
        },
    );
    assert_eq!(
        *waited.lock().unwrap(),
        [FIRST_ASKED_AFTER, ASKED_EVERY, ASKED_EVERY, ASKED_EVERY]
    );
    assert_eq!(github.asked.lock().unwrap().len(), 3);
    let said = said.lock().unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("v5.0.0-rc17"), "{said:?}");
}

// Nothing is asked of anybody by a program whose owner switched it off.
// A setting that says no, in any of the usual words, switches nothing
// off: `CVN_NO_RELEASE_CHECK=0` used to (the third round of outside
// review, part R13, N-14).
#[test]
fn the_asking_is_switched_off_by_a_setting_that_does_not_say_no() {
    assert_eq!(SWITCHED_OFF_BY, "CVN_NO_RELEASE_CHECK");
    for left_on in [
        "", "0", "false", "no", "off", "False", "FALSE", "No", "OFF", " 0 ", "  ",
    ] {
        assert!(is_wanted(left_on), "{left_on:?}");
    }
    for switched_off in [
        "1", "true", "yes", "on", "anything", "00", "0.0", "none", "-",
    ] {
        assert!(!is_wanted(switched_off), "{switched_off:?}");
    }
}
