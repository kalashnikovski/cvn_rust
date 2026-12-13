//! The signing program, asked as a person or a script asks it: by the
//! words after its name, with files it is pointed at.
//!
//! The transfers it must build are the ones the Go repository's
//! `exchange_example.py` builds (commit e451ed9 of that repository) from
//! the same coins, payments, fee and date, to the letter. They were made
//! by that script on 13 December 2026 with the published test key, whose
//! private key is the SHA-256 of a sentence and which must never hold
//! coins.

use std::path::{Path, PathBuf};

use cvn_core::hash::{hex_lower, sha256};
use cvn_sign::{Outside, run};

/// The sentence the published test key is made from.
const SENTENCE: &[u8] = b"CVN answer key, never to hold coins: alice";
const ADDRESS: &str = "CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc";
const OTHER: &str = "CVN_96ecce3d989a93f3507b61ce8247a2cc4a8807245a26f85b";
const COIN_NAME: &str =
    "TX_COINBASE_H1_36d74c56ca351e5626be3b7506c2aa2abf2341395b836e8f90e6ade10a11c324";
const COIN: &str = r#"[{"tx_id":"TX_COINBASE_H1_36d74c56ca351e5626be3b7506c2aa2abf2341395b836e8f90e6ade10a11c324","output_index":0,"amount":5000000000}]"#;
/// The date the Go repository's guide gives its worked example.
const DATE: i64 = 1_794_615_756;

/// The guide's worked example, as `exchange_example.py` builds it.
const WORKED: &str = concat!(
    r#"{"version":1,"tx_id":"TX_652286d7986d03ec8fc87b21ffdacc71ffc8319d1bbc6a4455dd482339355aa5","#,
    r#""inputs":[{"source_tx_id":"TX_COINBASE_H1_36d74c56ca351e5626be3b7506c2aa2abf2341395b836e8f90e6ade10a11c324","output_index":0,"signature":"","amount_units":5000000000}],"#,
    r#""outputs":[{"recipient":"CVN_96ecce3d989a93f3507b61ce8247a2cc4a8807245a26f85b","amount":2000000000},{"recipient":"CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc","amount":2999900000}],"#,
    r#""signature":"3737616671c4697d6e13f145cc60519c0a5a8ea5d78933f2de3ae9229062d47b|31c4153dea9252b2ac09bc7a2ce064f78ce97b6cbf7f4505f1c2afb7045a06b3","#,
    r#""public_key":"4d28d4e3447fbaae8e0f9316a4db67a04984061ae4925c45454bf65f0fd567d36147bc1e1bb3f0e78295caad8db3a49c5d20f054b3098cfbf5ffe994b1a1f88e","#,
    r#""timestamp":1794615756,"free_will_offering":100000,"data_size_kb":0,"witness":"CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc"}"#,
);

/// Four coins given out of order, two payments, and change too small to
/// be a coin, on the other network; as `exchange_example.py` builds it.
const TWO_PAYMENTS: &str = concat!(
    r#"{"version":1,"tx_id":"TX_6905f4abe49ded9024d81774bb6888cfbc9692367901142b023cb6d111e7487e","#,
    r#""inputs":[{"source_tx_id":"TX_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","output_index":1,"signature":"","amount_units":700000000},{"source_tx_id":"TX_cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","output_index":2,"signature":"","amount_units":700000000}],"#,
    r#""outputs":[{"recipient":"CVN_96ecce3d989a93f3507b61ce8247a2cc4a8807245a26f85b","amount":900000000},{"recipient":"CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc","amount":499990000}],"#,
    r#""signature":"679a4c4e644e2deb8ba2c63235640307f4bfa5dff8fef5c773a5730ae255b4fd|1d7c3dd024cadf8c46590863f21f499ecfc93b7d91a8306110cffea02368be2e","#,
    r#""public_key":"4d28d4e3447fbaae8e0f9316a4db67a04984061ae4925c45454bf65f0fd567d36147bc1e1bb3f0e78295caad8db3a49c5d20f054b3098cfbf5ffe994b1a1f88e","#,
    r#""timestamp":1800000000,"free_will_offering":10000,"data_size_kb":0,"witness":"CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc"}"#,
);

/// A transfer as the Go node wrote it (its answer key, commit beae5f9).
const NODE_WROTE: &str = concat!(
    r#"{"version":1,"tx_id":"TX_eea5943c3b3a5d2c4639c7d82bf6d92b7ad33b4f23cf07421d14f860f2d1ea55","inputs":[{"source_tx_id":"TX_COINBASE_H1_36d74c56ca351e5626be3b7506c2aa2abf2341395b836e8f90e6ade10a11c324","output_index":0,"signature":"","amount_units":5000000000}],"#,
    r#""outputs":[{"recipient":"CVN_96ecce3d989a93f3507b61ce8247a2cc4a8807245a26f85b","amount":5000000000}],"signature":"0cf3e3f048fe8856e431a6e55c21294c594f1870d8b128a70e0e0b38d2765c25|6ac676f4b2046471fff83389e21af3f4ea683ad007dd622c3b461346c76fc2e0","#,
    r#""public_key":"4d28d4e3447fbaae8e0f9316a4db67a04984061ae4925c45454bf65f0fd567d36147bc1e1bb3f0e78295caad8db3a49c5d20f054b3098cfbf5ffe994b1a1f88e","timestamp":1794614500,"free_will_offering":0,"data_size_kb":0,"witness":"CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc"}"#,
);

fn test_key() -> String {
    hex_lower(&sha256(SENTENCE))
}

/// What the program answered: how it ended, its output, and what it said
/// beside it.
struct Answer {
    ended: i32,
    out: String,
    said: String,
}

impl Answer {
    /// Whether a text is anywhere in what the program gave.
    fn shows(&self, text: &str) -> bool {
        self.out.contains(text) || self.said.contains(text)
    }
}

fn ask_at(date: i64, words: &[&str]) -> Answer {
    let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    let now = move || date;
    // "Random" bytes for a test: the same each time, and a key of the curve.
    let random_bytes = || Some(sha256(b"cvn-sign tests: a key nobody should use"));
    let outside = Outside {
        now: &now,
        random_bytes: &random_bytes,
    };
    let (mut out, mut said) = (Vec::new(), Vec::new());
    let ended = run(&words, &outside, &mut out, &mut said);
    Answer {
        ended,
        out: String::from_utf8(out).expect("the output is text"),
        said: String::from_utf8(said).expect("what is said is text"),
    }
}

fn ask(words: &[&str]) -> Answer {
    ask_at(DATE, words)
}

/// A folder with the test key and a list of coins in it.
fn folder_with(coins: &str) -> (tempfile::TempDir, String, String) {
    let folder = tempfile::tempdir().expect("a folder");
    let key = write(folder.path(), "key.txt", &(test_key() + "\n"));
    let coins = write(folder.path(), "coins.json", coins);
    (folder, key, coins)
}

fn write(folder: &Path, name: &str, text: &str) -> String {
    let path: PathBuf = folder.join(name);
    std::fs::write(&path, text).expect("a file");
    path.display().to_string()
}

/// The words that ask for a transfer on a network, with a fee where one
/// is given, paying each of `pays`.
fn build_words<'a>(
    network: &'a str,
    key: &'a str,
    coins: &'a str,
    fee: Option<&'a str>,
    pays: &'a [String],
) -> Vec<&'a str> {
    let mut words = vec![
        "build",
        "--network",
        network,
        "--key",
        key,
        "--coins",
        coins,
    ];
    if let Some(fee) = fee {
        words.extend(["--fee", fee]);
    }
    for pay in pays {
        words.extend(["--pay", pay.as_str()]);
    }
    words
}

#[test]
fn the_guides_worked_example_is_built_as_the_go_repositorys_script_builds_it() {
    let (_folder, key, coins) = folder_with(COIN);
    let pays = [format!("{OTHER}=20")];
    let answer = ask(&build_words("devnet", &key, &coins, Some("0.001"), &pays));
    assert_eq!(answer.ended, 0, "{}", answer.said);
    // The transfer alone is the output, so that it can go to a file.
    assert_eq!(answer.out, format!("{WORKED}\n"));
    assert_eq!(
        answer.said,
        "Spends 1 coin worth 50 CVN: pays 20 CVN to 1 address, returns 29.999 CVN to the sender, and leaves a fee of 0.001 CVN.\n"
    );
}

#[test]
fn the_largest_coins_are_spent_and_change_too_small_for_a_coin_joins_the_fee() {
    let coins = format!(
        r#"[{{"tx_id":"TX_{a}","output_index":0,"amount":300000000}},{{"tx_id":"TX_{c}","output_index":2,"amount":700000000}},{{"tx_id":"TX_{b}","output_index":1,"amount":700000000,"sweep_at":5000}},{{"tx_id":"TX_{d}","output_index":0,"amount":50000}}]"#,
        a = "a".repeat(64),
        b = "b".repeat(64),
        c = "c".repeat(64),
        d = "d".repeat(64),
    );
    let (_folder, key, coins) = folder_with(&coins);
    let (first, second) = (format!("{OTHER}=9"), format!("{ADDRESS}=4.9999"));
    // The options in another order than the one above.
    let answer = ask_at(
        1_800_000_000,
        &[
            "build",
            "--pay",
            &first,
            "--coins",
            &coins,
            "--pay",
            &second,
            "--key",
            &key,
            "--network",
            "cvn_testnet",
            "--fee",
            "0.00005",
        ],
    );
    assert_eq!(answer.ended, 0, "{}", answer.said);
    assert_eq!(answer.out, format!("{TWO_PAYMENTS}\n"));
    assert_eq!(
        answer.said,
        "Spends 2 coins worth 14 CVN: pays 13.9999 CVN to 2 addresses, returns 0 CVN to the sender, and leaves a fee of 0.0001 CVN.\n"
    );
}

#[test]
fn a_transfer_built_here_is_found_sound_on_its_network_and_on_no_other() {
    let folder = tempfile::tempdir().expect("a folder");
    for (text, network, other) in [
        (WORKED, "devnet", "cvn_testnet"),
        (TWO_PAYMENTS, "cvn_testnet", "devnet"),
        (NODE_WROTE, "devnet", "cvn_testnet"),
    ] {
        let transfer = write(folder.path(), "transfer.json", text);
        let answer = ask(&["verify", "--network", network, &transfer]);
        assert_eq!(answer.ended, 0, "{}{}", answer.out, answer.said);
        assert_eq!(
            answer.out,
            "The transfer is sound, as far as can be told without the chain.\n"
        );
        let answer = ask(&["verify", "--network", other, &transfer]);
        assert_eq!(answer.ended, 1);
        assert!(
            answer.out.starts_with("The transfer is NOT sound: "),
            "{}",
            answer.out
        );
    }
    // One digit of an amount changed after signing.
    let changed = WORKED.replace("\"amount\":2000000000", "\"amount\":2000000001");
    let transfer = write(folder.path(), "changed.json", &changed);
    let answer = ask(&["verify", "--network", "devnet", &transfer]);
    assert_eq!(answer.ended, 1);
    assert!(answer.out.starts_with("The transfer is NOT sound: "));
    // What is no transfer at all.
    let transfer = write(folder.path(), "none.json", "[1, 2");
    let answer = ask(&["verify", "--network", "devnet", &transfer]);
    assert_eq!(answer.ended, 1);
    assert!(answer.out.starts_with("The transfer is NOT sound: "));
}

#[test]
fn the_key_is_never_shown_whatever_is_asked() {
    let key_text = test_key();
    let (folder, key, coins) = folder_with(COIN);
    let pays = [format!("{OTHER}=20")];
    let too_much = [format!("{OTHER}=51")];
    let bad_coins = write(folder.path(), "bad.json", "{not a list");
    // A key file with something after the key, and one that is no key:
    // what such a file holds is not shown either.
    let long = write(folder.path(), "long.txt", &format!("{key_text}ab\n"));
    let no_key = write(
        folder.path(),
        "words.txt",
        "these words are in a file given as a key",
    );
    let asked: Vec<Vec<&str>> = vec![
        vec!["address", &key],
        build_words("devnet", &key, &coins, None, &pays),
        build_words("devnet", &key, &coins, None, &too_much),
        build_words("devnet", &key, &bad_coins, None, &pays),
        build_words("nowhere", &key, &coins, None, &pays),
        // The key's file given where the coins belong, and the other way.
        build_words("devnet", &key, &key, None, &pays),
        build_words("devnet", &coins, &coins, None, &pays),
        vec!["address", &long],
        vec!["address", &no_key],
        vec!["verify", "--network", "devnet", &key],
        vec!["check", &key_text],
    ];
    for words in &asked {
        let answer = ask(words);
        assert!(!answer.shows(&key_text), "{words:?} showed the key");
        assert!(
            !answer.shows(&key_text[..16]),
            "{words:?} showed part of the key"
        );
        assert!(
            !answer.shows("these words"),
            "{words:?} showed a file's words"
        );
    }
    assert_eq!(ask(&["address", &key]).out, format!("{ADDRESS}\n"));
    for file in [&long, &no_key, &coins] {
        let answer = ask(&["address", file]);
        assert_eq!(answer.ended, 2);
        assert!(
            answer
                .said
                .contains("does not hold a private key (64 characters of 0-9 and a-f on one line)"),
            "{}",
            answer.said
        );
    }
}

#[test]
fn a_new_key_goes_to_a_new_file_unseen_and_never_over_one_that_is_there() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("new.txt").display().to_string();
    let answer = ask(&["new-key", &path]);
    assert_eq!(answer.ended, 0, "{}", answer.said);
    let kept = std::fs::read_to_string(&path).expect("the key's file");
    // The form the Go repository's script writes and reads: one line of
    // 64 characters.
    let key = kept.trim_end_matches('\n');
    assert_eq!(key.len(), 64);
    assert!(
        key.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    assert!(kept.ends_with('\n'));
    assert!(!answer.shows(key) && !answer.shows(&key[..16]));
    assert!(answer.out.contains("was not shown"), "{}", answer.out);
    // The address it tells is the one the file's key gives.
    let address = ask(&["address", &path]);
    assert_eq!(address.ended, 0);
    assert!(
        answer
            .out
            .contains(&format!("Its address: {}", address.out))
    );
    assert_eq!(ask(&["check", address.out.trim()]).ended, 0);
    // A second key is not written over the first.
    let again = ask(&["new-key", &path]);
    assert_eq!(again.ended, 2);
    assert_eq!(
        std::fs::read_to_string(&path).expect("the key's file"),
        kept
    );
}

#[test]
fn an_address_is_told_from_what_is_none() {
    let good = ask(&["check", ADDRESS]);
    assert_eq!(
        (good.ended, good.out.as_str()),
        (0, "That is a CVN address.\n")
    );
    let changed = format!("{}d", &ADDRESS[..ADDRESS.len() - 1]);
    let capitals = format!("CVN_{}", ADDRESS[4..].to_uppercase());
    for bad in [changed.as_str(), capitals.as_str(), "CVN_", "hello"] {
        let answer = ask(&["check", bad]);
        assert_eq!(
            (answer.ended, answer.out.as_str()),
            (1, "That is NOT a CVN address.\n"),
            "{bad}"
        );
    }
}

/// Asks for a transfer with these coins and payments and gives what was
/// said when it was refused.
fn refused(coins: &str, network: &str, fee: &str, pays: &[String]) -> String {
    let (_folder, key, coins) = folder_with(coins);
    let answer = ask(&build_words(network, &key, &coins, Some(fee), pays));
    assert_eq!(answer.ended, 2, "{}", answer.out);
    assert_eq!(answer.out, "", "nothing is given where nothing was built");
    assert!(answer.said.starts_with("Not done: "), "{}", answer.said);
    answer.said
}

#[test]
fn what_cannot_be_built_rightly_is_refused_and_nothing_is_given() {
    let one = |pay: &str| vec![pay.to_string()];
    let a_coin = one(&format!("{OTHER}=1"));
    // More than the coins hold.
    let said = refused(COIN, "devnet", "0", &one(&format!("{OTHER}=50.00000001")));
    assert!(
        said.contains("this needs 50.00000001 CVN and the coins given add up to 50 CVN"),
        "{said}"
    );
    // No coins at all.
    for none in ["[]", "null"] {
        let said = refused(none, "devnet", "0", &a_coin);
        assert!(said.contains("the coins given add up to 0 CVN"), "{said}");
    }
    // A payment smaller than the smallest coin, one to no address, one
    // with no amount, and none at all.
    let said = refused(COIN, "devnet", "0", &one(&format!("{OTHER}=0.00009999")));
    assert!(
        said.contains("a payment must be at least 0.0001 CVN"),
        "{said}"
    );
    let said = refused(COIN, "devnet", "0", &one("CVN_nobody=1"));
    assert!(said.contains("CVN_nobody is not a CVN address"), "{said}");
    let said = refused(COIN, "devnet", "0", &one(OTHER));
    assert!(
        said.contains("--pay is written ADDRESS=AMOUNT, the amount in CVN"),
        "{said}"
    );
    let said = refused(COIN, "devnet", "0", &[]);
    assert!(
        said.contains("build needs at least one --pay ADDRESS=AMOUNT"),
        "{said}"
    );
    // A fee below nought, and an amount that is no number.
    refused(COIN, "devnet", "-1", &a_coin);
    refused(COIN, "devnet", "0", &one(&format!("{OTHER}=1e3")));
    // A network there is none of.
    let said = refused(COIN, "nowhere", "0", &a_coin);
    assert!(said.contains("nowhere"), "{said}");
    // A coin named twice, one whose amount has a decimal point or is
    // text or nought, one with a place below nought, one with no name,
    // and a list that is no list.
    let twice = COIN.replace("}]", "},") + &COIN[1..];
    let said = refused(&twice, "devnet", "0", &a_coin);
    assert!(said.contains("is in the list twice"), "{said}");
    for bad in [
        COIN.replace("5000000000", "50.0"),
        COIN.replace("5000000000", "\"5000000000\""),
        COIN.replace("5000000000", "0"),
        COIN.replace("\"output_index\":0", "\"output_index\":-1"),
        COIN.replace(COIN_NAME, ""),
    ] {
        let said = refused(&bad, "devnet", "0", &a_coin);
        assert!(
            said.contains("a coin in the list is not as a node's /utxos writes it"),
            "{bad}: {said}"
        );
    }
    let said = refused("{\"coins\":1}", "devnet", "0", &a_coin);
    assert!(
        said.contains("the coins must be a list, as a node's /utxos answers"),
        "{said}"
    );
}

#[test]
fn fifty_payments_with_change_left_over_are_refused_and_not_paid_to_the_miner() {
    let coin = COIN.replace("5000000000", "10000000000");
    let fifty: Vec<String> = (0..50).map(|_| format!("{ADDRESS}=1")).collect();
    let said = refused(&coin, "devnet", "0", &fifty);
    assert!(
        said.contains(
            "50 CVN would be left over and a transfer with 50 payments has no room for change"
        ),
        "{said}"
    );
    // Forty-nine leave room for it, and fifty that add up exactly need none.
    let (_folder, key, coins) = folder_with(&coin);
    let answer = ask(&build_words("devnet", &key, &coins, None, &fifty[..49]));
    assert_eq!(answer.ended, 0, "{}", answer.said);
    assert!(
        answer.said.contains("returns 51 CVN to the sender"),
        "{}",
        answer.said
    );
    let exact: Vec<String> = (0..50).map(|_| format!("{ADDRESS}=2")).collect();
    let answer = ask(&build_words("devnet", &key, &coins, None, &exact));
    assert_eq!(answer.ended, 0, "{}", answer.said);
    assert!(
        answer.said.contains("leaves a fee of 0 CVN"),
        "{}",
        answer.said
    );
    // Fifty-one payments are more than a transfer makes.
    let mut more = fifty.clone();
    more.push(format!("{ADDRESS}=1"));
    let said = refused(&coin, "devnet", "0", &more);
    assert!(said.contains("a transfer makes 1 to 50 coins"), "{said}");
}

#[test]
fn words_the_program_does_not_know_are_refused_in_words() {
    let (_folder, key, coins) = folder_with(COIN);
    let pay = format!("{OTHER}=1");
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (vec!["sign"], "sign is not a command this program knows"),
        (
            vec![
                "build",
                "--network",
                "devnet",
                "--coins",
                &coins,
                "--pay",
                &pay,
            ],
            "build needs --key",
        ),
        (
            vec![
                "build",
                "--network",
                "devnet",
                "--network",
                "devnet",
                "--key",
                &key,
                "--coins",
                &coins,
                "--pay",
                &pay,
            ],
            "--network was given twice",
        ),
        (
            vec!["build", "--speed", "9"],
            "--speed is not an option of build",
        ),
        (
            vec!["build", "--network"],
            "--network needs a value after it",
        ),
        (
            vec!["verify", "--network", "devnet"],
            "verify takes 1 name after it",
        ),
        (vec!["check"], "check takes 1 name after it"),
        (vec!["selftest", "now"], "selftest takes 0 names after it"),
        (vec!["address", "no such file anywhere.txt"], "Not done: "),
    ];
    for (words, wanted) in cases {
        let answer = ask(&words);
        assert_eq!(answer.ended, 2, "{words:?}");
        assert_eq!(answer.out, "", "{words:?}");
        assert!(answer.said.contains(wanted), "{words:?}: {}", answer.said);
    }
    // Asked nothing, or for help, it says what it takes.
    for words in [vec![], vec!["--help"], vec!["help"], vec!["-h"]] {
        let answer = ask(&words);
        assert_eq!(answer.ended, 0);
        for command in ["selftest", "new-key", "address", "check", "build", "verify"] {
            assert!(answer.out.contains(command), "{command}");
        }
    }
}

#[test]
fn the_program_checks_itself_against_the_go_nodes_answers() {
    let answer = ask(&["selftest"]);
    assert_eq!(answer.ended, 0, "{}", answer.out);
    assert!(
        answer.out.ends_with("\nEvery step agrees.\n"),
        "{}",
        answer.out
    );
    assert!(!answer.out.contains("FAIL"));
    assert!(
        answer
            .out
            .lines()
            .filter(|line| line.starts_with("PASS  "))
            .count()
            >= 15
    );
    assert!(!answer.shows(&test_key()));
}
