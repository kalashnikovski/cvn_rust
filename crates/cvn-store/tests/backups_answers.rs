//! Backups put to the answers the Go program wrote (`vectors\backups.json`,
//! made by `answer_key_backup_test.go`): what the report of a checked file
//! says of itself, what a backup is called, and which files in a folder are
//! a network's backups, in what order, and when another is due.
//!
//! Nothing here depends on how a chain file is laid out inside: the Rust
//! program keeps its chain in another kind of file than the Go program does.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use cvn_store::backup::{
    backup_directory, backup_file_name, backup_is_due, backup_name_prefix, list_backups,
};
use cvn_store::check::FileReport;
use serde_json::Value;

fn answers() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vectors/backups.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let file: Value = serde_json::from_str(&text).expect("the answer file is JSON");
    file["answers"].clone()
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a text in the answer file")
}

fn number(value: &Value) -> i64 {
    value.as_i64().expect("a number in the answer file")
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn the_sentence_of_a_report_is_the_go_programs() {
    let answers = answers();
    let cases = answers["reports"].as_array().unwrap();
    assert!(cases.len() >= 12, "the answer file holds too few reports");
    for case in cases {
        let report = FileReport {
            height: number(&case["height"]),
            tip_hash: String::new(),
            tip_time: number(&case["tip_time"]),
            coins_units: number(&case["coins_units"]),
            set_aside_units: number(&case["set_aside_units"]),
            vault_units: number(&case["vault_units"]),
        };
        assert_eq!(
            report.sentence(number(&case["east_of_utc"])),
            text(&case["sentence"]),
            "{}",
            text(&case["note"])
        );
    }
}

#[test]
fn a_backup_is_called_what_the_go_program_calls_it() {
    let answers = answers();
    let cases = answers["names"].as_array().unwrap();
    assert!(cases.len() >= 20, "the answer file holds too few names");
    for case in cases {
        let file = Path::new(text(&case["chain_file"]));
        let note = text(&case["chain_file"]);
        assert_eq!(backup_name_prefix(file), text(&case["prefix"]), "{note}");
        assert_eq!(
            slashes(&backup_directory(file)),
            text(&case["directory"]),
            "{note}"
        );
        assert_eq!(
            backup_file_name(file, number(&case["height"]), number(&case["made"])),
            text(&case["name"]),
            "{note}"
        );
    }
}

#[test]
fn the_backups_of_a_folder_come_in_the_go_programs_order_and_are_due_when_it_says() {
    let answers = answers();
    let cases = answers["folders"].as_array().unwrap();
    assert!(cases.len() >= 5, "the answer file holds too few folders");
    let mut due_answers = 0;
    for case in cases {
        let note = text(&case["note"]);
        let place = tempfile::tempdir().expect("a folder");
        let directory = place.path().join("backups");
        if !case["no_folder"].as_bool().unwrap() {
            std::fs::create_dir(&directory).expect("the folder");
        }
        // Go writes an empty list as null.
        for file in case["files"].as_array().into_iter().flatten() {
            let path = directory.join(text(&file["name"]));
            if file["is_dir"].as_bool().unwrap() {
                std::fs::create_dir(&path).expect("a folder");
                continue;
            }
            std::fs::write(&path, "x").expect("a file");
            std::fs::File::options()
                .write(true)
                .open(&path)
                .expect("the file opens")
                .set_modified(UNIX_EPOCH + Duration::from_secs(number(&file["changed"]) as u64))
                .expect("the time is set");
        }
        let chain_file = Path::new(text(&case["chain_file"]));
        let listed: Vec<String> = list_backups(&directory, chain_file)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let want: Vec<String> = case["listed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| text(name).to_string())
            .collect();
        assert_eq!(listed, want, "{note}: the backups listed");
        for due in case["due"].as_array().unwrap() {
            let (every, now) = (number(&due["every_seconds"]), number(&due["now"]));
            assert_eq!(
                backup_is_due(
                    &directory,
                    chain_file,
                    Duration::from_secs(every as u64),
                    UNIX_EPOCH + Duration::from_secs(now as u64)
                ),
                due["due"].as_bool().unwrap(),
                "{note}: every {every} seconds, at {now}"
            );
            due_answers += 1;
        }
    }
    assert!(
        due_answers >= 27,
        "only {due_answers} answers of when one is due"
    );
}
