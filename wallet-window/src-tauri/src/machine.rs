//! What the window's wallet needs of the machine: the network that was
//! asked for, the nodes to ask, the folder the program was started in and
//! the clock.
//!
//! Nothing here knows of a window. The wallet itself is in the `cvn-wallet`
//! crate (`window.rs`), and which network, which seeds and which ports is
//! the node's own code, called here so that it is written once.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cvn_core::recovery::PasswordLock;
use cvn_node::Clock;
use cvn_node::start::chosen::{
    Getenv, SETTINGS_FILE, network_named_twice, read_settings_file, requested_network_name,
    seeds_given, seeds_not_used_line, settings_problem, unreadable_seeds_lines,
};
use cvn_node::start::places::{Chosen, select_network};
use cvn_node::start::wallet::{local_status_url, wallet_gateways};
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::{Nodes, Web};
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::window::{AskedAgainKept, WindowWallet};

const LONG_DASH: char = char::from_u32(0x2014).unwrap();

/// Reads what the owner chose, in the order the Go program reads it before
/// its window opens (`Run` in `main.go`): the network, then the seeds, then
/// the settings file. It gives the lines the program says, and the network
/// to work on. With no network, the last line says why and the program
/// ends without opening a window.
///
/// Only what the wallet needs is read. The node program's other commands
/// (a new wallet, the genesis block, backups, the pool, the text wallet)
/// are the node program's, and are not in this one.
pub fn start(args: &[String], getenv: Getenv, folder: &Path) -> (Vec<String>, Option<Chosen>) {
    let refused = |mut said: Vec<String>, why: String| {
        said.push(format!("🚨 {why}"));
        (said, None)
    };
    // As the node program: a wallet never opens on a network its owner did
    // not mean (number 95 in `PARITY.md`).
    if let Some(twice) = network_named_twice(args) {
        return refused(Vec::new(), twice);
    }
    let mut chosen = match select_network(&requested_network_name(args, getenv), getenv) {
        Ok(chosen) => chosen,
        Err(why) => return refused(Vec::new(), why),
    };
    let mut seeds_not_used = None;
    if chosen.net.seed_hosts.is_empty() {
        let (hosts, unreadable) = seeds_given(args, getenv);
        chosen.net.seed_hosts = hosts;
        if !unreadable.is_empty() {
            return (unreadable_seeds_lines(&unreadable), None);
        }
    } else {
        seeds_not_used = seeds_not_used_line(args, getenv, &chosen.network.name);
    }
    let mut said = vec![format!(
        "🌐 NETWORK: {} {LONG_DASH} {}",
        chosen.network.name, chosen.places.description
    )];
    said.extend(seeds_not_used);
    if chosen.net.seed_hosts.is_empty() {
        said.push("🌐 This network has no seeds. To join other machines, start every one with --seeds HOST,HOST,...".to_string());
    }
    // A settings file that cannot be read is refused, not passed over: its
    // owner wrote it to be used.
    let raw = read_settings_file(&folder.join(SETTINGS_FILE))
        .ok()
        .flatten();
    if let Some(problem) = settings_problem(raw.as_deref()) {
        return refused(said, problem);
    }
    (said, Some(chosen))
}

/// The machine the window's wallet works on.
pub struct Machine {
    /// The command line the program was started with.
    pub args: Vec<String>,
    pub chosen: Chosen,
    /// The folder the program was started in: the settings file, the saved
    /// key and the record of renewals are looked for there.
    pub folder: PathBuf,
    /// The way to a node.
    pub web: Arc<dyn Web + Send + Sync>,
    pub clock: Arc<dyn Clock>,
    /// How many seconds the machine's own time is east of UTC, asked each
    /// time a day is told (see [`machine_east_of_utc`]).
    pub east_of_utc: Arc<dyn Fn() -> i64 + Send + Sync>,
    /// What the owner was last asked about sending a renewal again, kept
    /// from the question to its answer.
    pub asked_again: AskedAgainKept,
    /// Whether an asking for the newest block is going, and one for a
    /// balance. The screen sends both every second and a half without
    /// waiting for the last answer (see [`Machine::ask_if_none_is_going`]).
    pub newest_block_asked: OneAtATime,
    pub balance_asked: OneAtATime,
}

/// What the screen is told of an asking that came while the last of its
/// kind was still going. The screen keeps the figures it has.
pub const STILL_ASKING: &str =
    "the node is still being asked, and this asking was not begun beside that one";

/// Whether something of one kind is going now.
#[derive(Debug, Default)]
pub struct OneAtATime(AtomicBool);

/// Something that is going. When this goes, it is over.
pub struct Going<'a>(&'a AtomicBool);

impl OneAtATime {
    /// Begins, unless one is going already.
    pub fn begin(&self) -> Option<Going<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Going(&self.0))
    }
}

impl Drop for Going<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// How many seconds the machine's own time is east of UTC at this moment.
/// The day a renewal was sent is told by the machine's time, as the Go
/// window tells it (Nikola's word of 6 December 2026). The crate that
/// says so, `chrono`, is in the window's lock file already, under Tauri;
/// the node program takes in no such crate and tells its times in UTC.
///
/// The Go window uses the distance that held on the day it tells. This
/// uses today's, so for a renewal sent before the clocks changed, within
/// an hour of midnight, the day told can be the neighbouring one.
pub fn machine_east_of_utc() -> i64 {
    use chrono::Offset;
    i64::from(chrono::Local::now().offset().fix().local_minus_utc())
}

impl Machine {
    /// Puts a question to the wallet unless one of its kind is being
    /// answered now, and gives nothing if one is.
    ///
    /// The screen asks for the newest block and the balance every second
    /// and a half, and does not wait for the last answer. With no node to
    /// be reached an answer takes many seconds, since every node is tried
    /// in turn, so the askings piled up, each on a thread of its own, for
    /// as long as the machine was offline (the second outside review, part
    /// 4, F-09). The Go window's screen is the same file, and what its
    /// program does with the askings was not measured.
    pub fn ask_if_none_is_going<T>(
        &self,
        kind: &OneAtATime,
        question: impl FnOnce(&WindowWallet) -> T,
    ) -> Option<T> {
        let _going = kind.begin()?;
        Some(self.ask(question))
    }

    /// Puts one question to the wallet. The wallet is made for the
    /// question and holds nothing afterwards: a key typed for a transfer is
    /// let go of when the answer is given. It is not wiped from memory, in
    /// this program or in the Go one, and the screen holds its own copy
    /// until it clears the field.
    pub fn ask<T>(&self, question: impl FnOnce(&WindowWallet) -> T) -> T {
        let now = || self.clock.unix();
        question(&WindowWallet {
            wallet: Wallet {
                network: &self.chosen.network,
                nodes: Nodes {
                    web: self.web.as_ref(),
                    gateways: wallet_gateways(&self.chosen),
                },
                record: RenewalRecord::in_folder(&self.folder),
                now: &now,
            },
            keys: KeyFile::in_folder(&self.folder, &PasswordLock),
            args: &self.args,
            status_url: local_status_url(&self.chosen),
            settings_file: self.folder.join(SETTINGS_FILE),
            east_of_utc: (self.east_of_utc)(),
            asked_again: &self.asked_again,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    /// How far the machine's time is from UTC is in seconds, is no
    /// further than any place on earth is (14 hours east, 12 west), falls
    /// on a quarter of an hour as every place's time does, and is what
    /// the machine's time and UTC differ by when both are read as clock
    /// times, east counted above nought.
    #[test]
    fn the_machines_distance_from_utc_is_in_seconds_and_east_is_above_nought() {
        use chrono::{Local, Utc};
        let before = Local::now().naive_local() - Utc::now().naive_utc();
        let east = super::machine_east_of_utc();
        assert!((-12 * 3600..=14 * 3600).contains(&east), "{east}");
        assert_eq!(east % 900, 0, "{east}");
        // The two clocks are read a moment apart, so to the nearest
        // quarter of an hour.
        let by_the_clocks = (before.num_seconds() as f64 / 900.0).round() as i64 * 900;
        assert_eq!(east, by_the_clocks);
    }

    use cvn_node::MachineClock;
    use cvn_wallet::nodes::Answer;

    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        std::iter::once("cvn_wallet")
            .chain(args.iter().copied())
            .map(str::to_string)
            .collect()
    }

    fn nothing_set(_: &str) -> String {
        String::new()
    }

    /// A node that answers every page asked with the same bytes, and keeps
    /// the addresses it was asked at.
    struct OneAnswer {
        body: &'static str,
        asked: Mutex<Vec<String>>,
    }

    impl Web for OneAnswer {
        fn get(&self, url: &str, _: Duration, _: u64) -> Option<Answer> {
            self.asked.lock().expect("the list").push(url.to_string());
            Some(Answer {
                status: 200,
                body: self.body.as_bytes().to_vec(),
                whole: true,
            })
        }

        fn post_json(&self, _: &str, _: &[u8], _: Duration, _: u64) -> Result<Answer, String> {
            Err("nothing is sent in this test".to_string())
        }
    }

    /// The crates a lock file names: each with its version and the crates
    /// it is built from, as the file lists them (a name alone, or a name
    /// and a version where the file holds two versions of one crate).
    fn locked(lock: &str) -> Vec<(String, String, Vec<String>)> {
        let unquoted = |text: &str| text.trim().trim_matches(['"', ',']).to_string();
        let mut crates: Vec<(String, String, Vec<String>)> = Vec::new();
        let mut in_the_list = false;
        for line in lock.lines() {
            if line == "[[package]]" {
                crates.push((String::new(), String::new(), Vec::new()));
                in_the_list = false;
            } else if let Some(one) = crates.last_mut() {
                if let Some(name) = line.strip_prefix("name = ") {
                    one.0 = unquoted(name);
                } else if let Some(version) = line.strip_prefix("version = ") {
                    one.1 = unquoted(version);
                } else if line == "dependencies = [" {
                    in_the_list = true;
                } else if line == "]" {
                    in_the_list = false;
                } else if in_the_list {
                    one.2.push(unquoted(line));
                }
            }
        }
        crates
    }

    /// The wallet was tried with the versions in the node's lock file: what
    /// a web library sends, and how it reads an answer, is held to the Go
    /// program at exactly those. The window has a lock file of its own, and
    /// left to itself it would take newer ones. So everything the node's
    /// library is built from must stand in the window's lock file at the
    /// version the node's lock file gives it. (A crate the node's lock file
    /// does not name at all is one a window's crates switch on inside a
    /// shared crate; it is at no other version, and is let be.)
    #[test]
    fn the_window_is_built_from_the_crates_the_node_was_tried_with() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |path: PathBuf| {
            std::fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
        };
        let window = locked(&read(here.join("Cargo.lock")));
        let node = locked(&read(here.join("../../Cargo.lock")));
        let find = |listed: &str| {
            let mut words = listed.split(' ');
            let (name, version) = (words.next().unwrap_or_default(), words.next());
            let found: Vec<_> = window
                .iter()
                .filter(|one| one.0 == name && version.is_none_or(|version| one.1 == version))
                .collect();
            assert_eq!(found.len(), 1, "{listed} in the window's lock file");
            found[0]
        };
        // Everything the node's library is built from, in the window.
        let mut reached = vec![find("cvn-node")];
        let mut at = 0;
        while at < reached.len() {
            for listed in &reached[at].2 {
                let one = find(listed);
                if !reached.iter().any(|seen| std::ptr::eq(*seen, one)) {
                    reached.push(one);
                }
            }
            at += 1;
        }
        assert!(reached.len() > 40, "only {} crates", reached.len());
        assert!(reached.iter().any(|one| one.0 == "ureq"));
        let other: Vec<String> = reached
            .iter()
            .filter(|one| {
                let mut theirs = node.iter().filter(|theirs| theirs.0 == one.0).peekable();
                theirs.peek().is_some() && !theirs.any(|theirs| theirs.1 == one.1)
            })
            .map(|one| format!("{} {}", one.0, one.1))
            .collect();
        assert!(
            other.is_empty(),
            "not at the version the node's lock file gives: {other:?}"
        );
    }

    #[test]
    fn with_nothing_asked_the_wallet_opens_on_the_testnet_and_its_seeds() {
        let folder = tempfile::tempdir().expect("a folder");
        let (said, chosen) = start(&words(&[]), &nothing_set, folder.path());
        let chosen = chosen.expect("a network");
        assert_eq!(
            said,
            [format!(
                "🌐 NETWORK: cvn_testnet {LONG_DASH} CVN Testnet: the public test network of the launch rules. Its coins have no value"
            )]
        );
        assert_eq!(chosen.network.name, "cvn_testnet");
        assert!(!chosen.net.seed_hosts.is_empty());
        // The node on this machine is asked first, at both its ports, and
        // the seeds after it.
        let gateways = wallet_gateways(&chosen);
        assert_eq!(gateways.len(), 2 + chosen.net.seed_hosts.len());
        assert!(gateways[0].starts_with("http://localhost:"));
        assert!(gateways[1].starts_with("http://localhost:"));
        assert!(!gateways[2].contains("localhost"));
    }

    #[test]
    fn the_development_network_has_no_seeds_until_some_are_given() {
        let folder = tempfile::tempdir().expect("a folder");
        let (said, chosen) = start(
            &words(&["--network", "devnet"]),
            &nothing_set,
            folder.path(),
        );
        let chosen = chosen.expect("a network");
        assert_eq!(chosen.network.name, "devnet");
        // The two lines of the Go program (`Run` in `main.go`), to the
        // letter.
        assert_eq!(
            said,
            [
                format!(
                    "🌐 NETWORK: devnet {LONG_DASH} Development network, for building and rehearsing the launch rules; may be wiped at any time"
                ),
                "🌐 This network has no seeds. To join other machines, start every one with --seeds HOST,HOST,...".to_string(),
            ]
        );
        assert_eq!(wallet_gateways(&chosen).len(), 2);

        let (said, chosen) = start(
            &words(&["--network", "devnet", "--seeds", "203.0.113.5,203.0.113.9"]),
            &nothing_set,
            folder.path(),
        );
        let chosen = chosen.expect("a network");
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(chosen.net.seed_hosts, ["203.0.113.5", "203.0.113.9"]);
        assert_eq!(wallet_gateways(&chosen).len(), 4);
    }

    #[test]
    fn the_network_and_the_seeds_are_read_from_the_environment_too() {
        let folder = tempfile::tempdir().expect("a folder");
        let set = |name: &str| match name {
            "CVN_NETWORK" => "devnet".to_string(),
            "CVN_SEEDS" => "203.0.113.5".to_string(),
            _ => String::new(),
        };
        let (_, chosen) = start(&words(&[]), &set, folder.path());
        let chosen = chosen.expect("a network");
        assert_eq!(chosen.network.name, "devnet");
        assert_eq!(chosen.net.seed_hosts, ["203.0.113.5"]);
    }

    #[test]
    fn no_window_opens_on_a_network_that_is_not_one() {
        let folder = tempfile::tempdir().expect("a folder");
        let (said, chosen) = start(
            &words(&["--network", "nowhere"]),
            &nothing_set,
            folder.path(),
        );
        assert!(chosen.is_none());
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("🚨 "), "{said:?}");
    }

    #[test]
    fn no_window_opens_when_two_networks_are_named() {
        let folder = tempfile::tempdir().expect("a folder");
        let (said, chosen) = start(
            &words(&["--network", "devnet", "--network", "testnet"]),
            &nothing_set,
            folder.path(),
        );
        assert!(chosen.is_none());
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("🚨 "), "{said:?}");
    }

    #[test]
    fn no_window_opens_on_seeds_that_cannot_be_read() {
        let folder = tempfile::tempdir().expect("a folder");
        let (said, chosen) = start(
            &words(&["--network", "devnet", "--seeds", "http://203.0.113.5"]),
            &nothing_set,
            folder.path(),
        );
        assert!(chosen.is_none());
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[0].contains("could not be read: http://203.0.113.5"));
    }

    #[test]
    fn no_window_opens_on_a_settings_file_with_a_mistake_in_it() {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::write(
            folder.path().join(SETTINGS_FILE),
            "{\"miner_address\": \"CVN_x\" \"miner\": \"xmrig\"}",
        )
        .expect("the file");
        let (said, chosen) = start(&words(&[]), &nothing_set, folder.path());
        assert!(chosen.is_none());
        // The network was already said, as the Go program says it first.
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].starts_with("🌐 NETWORK: "));
        assert!(said[1].starts_with("🚨 miner_config.json is not written correctly"));

        // An empty file is no mistake, and a file that is right is read.
        std::fs::write(folder.path().join(SETTINGS_FILE), "  \n").expect("the file");
        assert!(start(&words(&[]), &nothing_set, folder.path()).1.is_some());
        std::fs::write(
            folder.path().join(SETTINGS_FILE),
            "{\"miner_address\": \"CVN_x\"}",
        )
        .expect("the file");
        assert!(start(&words(&[]), &nothing_set, folder.path()).1.is_some());
    }

    #[test]
    fn a_question_goes_to_the_node_on_this_machine_first_and_reads_this_folders_files() {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::write(
            folder.path().join(SETTINGS_FILE),
            "{\"miner_address\": \"CVN_from_the_settings_file\"}",
        )
        .expect("the file");
        let (_, chosen) = start(
            &words(&["--network", "devnet"]),
            &nothing_set,
            folder.path(),
        );
        let web = Arc::new(OneAnswer {
            body: "{\"current_height\": 7, \"block_hash\": \"abc\"}",
            asked: Mutex::new(Vec::new()),
        });
        let machine = Machine {
            args: words(&["--network", "devnet"]),
            chosen: chosen.expect("a network"),
            folder: folder.path().to_path_buf(),
            web: Arc::clone(&web) as Arc<dyn Web + Send + Sync>,
            clock: Arc::new(MachineClock),
            east_of_utc: Arc::new(|| 0),
            asked_again: AskedAgainKept::default(),
            newest_block_asked: OneAtATime::default(),
            balance_asked: OneAtATime::default(),
        };
        let told = machine.ask(|wallet| wallet.telemetry());
        assert_eq!(
            told,
            "{\"block_hash\":\"abc\",\"current_height\":7,\"difficulty\":0,\"is_synced\":true,\"miner_address\":\"CVN_from_the_settings_file\"}"
        );
        let asked = web.asked.lock().expect("the list");
        // The page of the node's own state is asked for the address it
        // mines to, and has none here; then the newest block is asked of
        // the node on this machine.
        assert_eq!(
            *asked,
            [
                "http://localhost:28082/status",
                "http://localhost:28081/block"
            ]
        );
    }

    #[test]
    fn an_address_on_the_command_line_is_the_one_told_and_the_status_page_is_not_asked() {
        let folder = tempfile::tempdir().expect("a folder");
        let args = words(&[
            "--network",
            "devnet",
            "--miner-address",
            "CVN_from_the_command_line",
        ]);
        let (_, chosen) = start(&args, &nothing_set, folder.path());
        let web = Arc::new(OneAnswer {
            body: "{\"current_height\": 7, \"block_hash\": \"abc\"}",
            asked: Mutex::new(Vec::new()),
        });
        let machine = Machine {
            args,
            chosen: chosen.expect("a network"),
            folder: folder.path().to_path_buf(),
            web: Arc::clone(&web) as Arc<dyn Web + Send + Sync>,
            clock: Arc::new(MachineClock),
            east_of_utc: Arc::new(|| 0),
            asked_again: AskedAgainKept::default(),
            newest_block_asked: OneAtATime::default(),
            balance_asked: OneAtATime::default(),
        };
        let told = machine.ask(|wallet| wallet.telemetry());
        assert!(
            told.contains("\"miner_address\":\"CVN_from_the_command_line\""),
            "{told}"
        );
        let asked = web.asked.lock().expect("the list");
        assert_eq!(*asked, ["http://localhost:28081/block"]);
    }

    #[test]
    fn the_wallets_files_are_in_the_machines_folder() {
        let folder = tempfile::tempdir().expect("a folder");
        let (_, chosen) = start(
            &words(&["--network", "devnet"]),
            &nothing_set,
            folder.path(),
        );
        let machine = Machine {
            args: words(&["--network", "devnet"]),
            chosen: chosen.expect("a network"),
            folder: folder.path().to_path_buf(),
            web: Arc::new(OneAnswer {
                body: "",
                asked: Mutex::new(Vec::new()),
            }),
            clock: Arc::new(MachineClock),
            east_of_utc: Arc::new(|| 0),
            asked_again: AskedAgainKept::default(),
            newest_block_asked: OneAtATime::default(),
            balance_asked: OneAtATime::default(),
        };
        let (record, keys, settings) = machine.ask(|wallet| {
            (
                wallet.wallet.record.path.clone(),
                wallet.keys.path.clone(),
                wallet.settings_file.clone(),
            )
        });
        assert_eq!(record, folder.path().join("wallet_renewals.json"));
        assert_eq!(keys, folder.path().join("wallet_key.json"));
        assert_eq!(settings, folder.path().join("miner_config.json"));
    }
}
