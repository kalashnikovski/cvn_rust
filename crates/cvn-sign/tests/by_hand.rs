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

// ---------------------------------------------------------------------------
// An address three keys share
// ---------------------------------------------------------------------------

const SECOND_KEY: &str = "0000000000000000000000000000000000000000000000000000000000000002";
const THIRD_KEY: &str = "0000000000000000000000000000000000000000000000000000000000000003";

/// The Go repository's script has none of this, so nothing here is held
/// to it. A public key is shown and the address made with no network
/// named. Building and signing are done on the test network, which has
/// shared addresses from its first block, and refused on the development
/// network, which names no height for them.
#[test]
fn a_public_key_is_shown_and_a_shared_address_made_and_the_development_network_has_none() {
    use cvn_core::address::{address_of_shared_keys, looks_like_address};
    use cvn_core::signature::public_key_of;

    let (folder, key, coins) = folder_with(COIN);
    let second = write(folder.path(), "second.txt", SECOND_KEY);
    let public: Vec<String> = [test_key().as_str(), SECOND_KEY, THIRD_KEY]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();

    let shown = ask(&["public-key", &key]);
    assert_eq!(
        (shown.ended, shown.out.as_str()),
        (0, &*format!("{}\n", public[0]))
    );
    assert_eq!(shown.said, "");
    assert!(!shown.shows(&test_key()));

    // In whatever order the keys are given, the same two lines.
    let made = ask(&["shared-address", &public[2], &public[0], &public[1]]);
    assert_eq!(made.ended, 0, "{}", made.said);
    let again = ask(&["shared-address", &public[1], &public[2], &public[0]]);
    assert_eq!(made.out, again.out);
    let (address, keys_line) = made.out.trim_end().split_once('\n').expect("two lines");
    assert!(looks_like_address(address));
    assert_eq!(address_of_shared_keys(keys_line).as_deref(), Some(address));

    let twice = ask(&["shared-address", &public[0], &public[0], &public[1]]);
    assert_eq!(twice.ended, 2);
    assert_eq!(twice.out, "");
    assert_eq!(
        twice.said,
        "Not done: the same public key was given twice; a shared address needs three different keys\n"
    );
    let two = ask(&["shared-address", &public[0], &public[1]]);
    assert_eq!(
        two.said,
        "Not done: shared-address takes 3 names after it; see --help\n"
    );

    let pay = format!("{OTHER}=20");
    // The CVN Testnet has shared addresses from its first block (14
    // December 2026): there a transfer from one is begun.
    let on_testnet = ask(&[
        "build-shared",
        "--network",
        "cvn_testnet",
        "--keys",
        keys_line,
        "--key",
        &key,
        "--coins",
        &coins,
        "--pay",
        &pay,
    ]);
    assert_eq!(on_testnet.ended, 0, "{}", on_testnet.said);
    assert!(
        on_testnet.out.contains("\"version\":2"),
        "{}",
        on_testnet.out
    );

    // The development network names no height for them.
    {
        let network = "devnet";
        let begun = ask(&[
            "build-shared",
            "--network",
            network,
            "--keys",
            keys_line,
            "--key",
            &key,
            "--coins",
            &coins,
            "--pay",
            &pay,
        ]);
        assert_eq!(begun.ended, 2, "{network}");
        assert_eq!(begun.out, "", "{network}");
        assert_eq!(
            begun.said, "Not done: this network has no shared addresses\n",
            "{network}"
        );
        let renewal = ask(&[
            "renew-shared",
            "--network",
            network,
            "--keys",
            keys_line,
            "--key",
            &key,
            "--coins",
            &coins,
        ]);
        assert_eq!(
            (renewal.ended, renewal.out.as_str(), renewal.said.as_str()),
            (2, "", "Not done: this network has no shared addresses\n"),
            "{network}"
        );
        let file = write(folder.path(), "begun.json", "{}");
        let signed = ask(&["sign-shared", "--network", network, "--key", &second, &file]);
        assert_eq!((signed.ended, signed.out.as_str()), (2, ""), "{network}");
    }
}

/// On a network given shared addresses: one holder builds and signs, a
/// second is told what it pays and signs, and the transfer is sound. The
/// largest coins are spent and the change goes back to the shared address,
/// as an ordinary transfer's goes back to its sender.
#[test]
fn one_holder_builds_a_shared_transfer_and_a_second_makes_it_sound() {
    use cvn_core::address::shared_keys_text;
    use cvn_core::amount::Amount;
    use cvn_core::network::Network;
    use cvn_core::signature::public_key_of;
    use cvn_core::wallet::{SpendableCoin, shared_signatures_made};
    use cvn_core::wire::transaction_to_json;
    use cvn_sign::{
        build_shared_transfer, shared_address, sign_shared_transfer_begun, what_is_wrong_with,
    };

    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named("devnet").unwrap()
    };
    let keys = [test_key(), SECOND_KEY.to_string(), THIRD_KEY.to_string()];
    let public: Vec<String> = keys.iter().map(|key| public_key_of(key).unwrap()).collect();
    let (address, keys_line) = shared_address(&public[0], &public[1], &public[2]).unwrap();
    assert_eq!(
        keys_line,
        shared_keys_text([&public[0], &public[1], &public[2]]).unwrap()
    );
    let coin = |name: &str, units: i64| SpendableCoin {
        tx_id: name.to_string(),
        index: 0,
        amount: Amount::from_units(units),
        ..SpendableCoin::default()
    };
    let coins = [
        coin("SMALL", 1_000_000_000),
        coin("LARGE", 5_000_000_000),
        coin("MIDDLE", 3_000_000_000),
    ];
    // 60 to one and 15 to another, with a fee of 1: 76 of 80, 4 back.
    let payments = [
        (OTHER.to_string(), 6_000_000_000),
        (ADDRESS.to_string(), 1_500_000_000),
    ];
    let begun = build_shared_transfer(
        &network,
        &keys[0],
        &keys_line,
        &coins,
        &payments,
        100_000_000,
        DATE,
    )
    .unwrap();
    assert_eq!(shared_signatures_made(&begun), Some(1));
    let spent: Vec<&str> = begun
        .inputs
        .iter()
        .map(|input| input.source_tx_id.as_str())
        .collect();
    assert_eq!(spent, ["LARGE", "MIDDLE"]);
    assert_eq!(begun.outputs[2].recipient, address);
    assert_eq!(begun.outputs[2].amount.units(), 400_000_000);
    let written = transaction_to_json(&begun);
    for key in &keys {
        assert!(!written.contains(key.as_str()));
    }
    // With one signature it is not sound, and says why.
    assert_eq!(
        what_is_wrong_with(&network, written.as_bytes()).as_deref(),
        Some("a transfer from a shared address needs the signatures of 2 of its keys, and has 1")
    );

    // The key that began it, and a key that is none of the three.
    assert_eq!(
        sign_shared_transfer_begun(&network, &keys[0], written.as_bytes()).unwrap_err(),
        "this key has already signed the transfer"
    );
    let stranger = hex_lower(&sha256(b"a stranger"));
    assert_eq!(
        sign_shared_transfer_begun(&network, &stranger, written.as_bytes()).unwrap_err(),
        "this key is not one of the three keys of the shared address"
    );
    // One changed on its way is not signed.
    let changed = written.replace(
        OTHER,
        "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda",
    );
    assert!(
        sign_shared_transfer_begun(&network, &keys[2], changed.as_bytes())
            .unwrap_err()
            .contains("it was changed after it was signed. Do not sign it."),
    );

    let (signed, pays) =
        sign_shared_transfer_begun(&network, &keys[2], written.as_bytes()).unwrap();
    assert_eq!(pays[9], "Signed so far: key 1 of 3");
    assert!(pays[10].starts_with("Key 1: ") && pays[12].starts_with("Key 3: "));
    assert_eq!(pays.len(), 13);
    assert_eq!(
        pays[..9],
        [
            format!("From:   {address} (shared)"),
            format!("To:     {OTHER}"),
            "Amount: 60 CVN".to_string(),
            format!("To:     {ADDRESS}"),
            "Amount: 15 CVN".to_string(),
            "Change: 4 CVN back to the shared address".to_string(),
            "Fee:    1 CVN".to_string(),
            "In all: 80 CVN, from 2 coin(s) of the shared address".to_string(),
            format!("Transfer ID: {}", begun.id),
        ]
    );
    let finished = transaction_to_json(&signed);
    assert_eq!(what_is_wrong_with(&network, finished.as_bytes()), None);
    // And on a network without shared addresses it is of no known version.
    assert_eq!(
        what_is_wrong_with(&Network::named("devnet").unwrap(), finished.as_bytes()).as_deref(),
        Some("transfer version 2 is not known")
    );
}

/// Combining and renewing the coins of a shared address are one transfer:
/// every coin given comes back to the address as one new coin, less the
/// fee. One holder builds and signs it, a second is told it pays nobody
/// and signs, and it is sound.
#[test]
fn one_holder_builds_a_transfer_that_pays_a_shared_address_its_own_coins() {
    use cvn_core::amount::Amount;
    use cvn_core::network::Network;
    use cvn_core::signature::public_key_of;
    use cvn_core::wallet::{SpendableCoin, shared_signatures_made};
    use cvn_core::wire::transaction_to_json;
    use cvn_sign::{
        build_shared_to_itself, shared_address, sign_shared_transfer_begun, what_is_wrong_with,
    };

    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named("devnet").unwrap()
    };
    let keys = [test_key(), SECOND_KEY.to_string(), THIRD_KEY.to_string()];
    let public: Vec<String> = keys.iter().map(|key| public_key_of(key).unwrap()).collect();
    let (address, keys_line) = shared_address(&public[0], &public[1], &public[2]).unwrap();
    let coin = |name: &str, units: i64| SpendableCoin {
        tx_id: name.to_string(),
        index: 0,
        amount: Amount::from_units(units),
        ..SpendableCoin::default()
    };
    let coins = [
        coin("SMALL", 1_000_000_000),
        coin("LARGE", 5_000_000_000),
        coin("MIDDLE", 3_000_000_000),
    ];
    let begun =
        build_shared_to_itself(&network, &keys[1], &keys_line, &coins, 100_000_000, DATE).unwrap();
    assert_eq!(shared_signatures_made(&begun), Some(1));
    assert_eq!(begun.inputs.len(), 3);
    assert_eq!(begun.outputs.len(), 1);
    assert_eq!(begun.outputs[0].recipient, address);
    assert_eq!(begun.outputs[0].amount.units(), 8_900_000_000);
    let written = transaction_to_json(&begun);
    for key in &keys {
        assert!(!written.contains(key.as_str()));
    }
    let (signed, pays) =
        sign_shared_transfer_begun(&network, &keys[0], written.as_bytes()).unwrap();
    assert_eq!(pays[5], "Signed so far: key 3 of 3");
    assert_eq!(
        pays[..5],
        [
            format!("From:   {address} (shared)"),
            "Pays nobody: 89 CVN comes back to the shared address as one new coin".to_string(),
            "Fee:    1 CVN".to_string(),
            "In all: 90 CVN, from 3 coin(s) of the shared address".to_string(),
            format!("Transfer ID: {}", begun.id),
        ]
    );
    assert_eq!(
        what_is_wrong_with(&network, transaction_to_json(&signed).as_bytes()),
        None
    );

    // One coin is enough: that is a renewal. No coin, or a fee that
    // leaves no coin, is nothing.
    let one = build_shared_to_itself(&network, &keys[2], &keys_line, &coins[..1], 0, DATE).unwrap();
    assert_eq!(one.outputs[0].amount.units(), 1_000_000_000);
    assert!(build_shared_to_itself(&network, &keys[2], &keys_line, &[], 0, DATE).is_err());
    assert!(
        build_shared_to_itself(
            &network,
            &keys[2],
            &keys_line,
            &coins[..1],
            1_000_000_000,
            DATE
        )
        .is_err()
    );
    assert!(build_shared_to_itself(&network, &keys[2], &keys_line, &coins, -1, DATE).is_err());
    // A key that is none of the three, and a keys line that is none.
    let stranger = hex_lower(&sha256(b"a stranger"));
    assert_eq!(
        build_shared_to_itself(&network, &stranger, &keys_line, &coins, 0, DATE).unwrap_err(),
        "this key is not one of the three keys of the shared address"
    );
    assert!(
        build_shared_to_itself(&network, &keys[0], &public[0], &coins, 0, DATE)
            .unwrap_err()
            .starts_with("--keys is not the keys line of a shared address")
    );
}

/// The third round of outside review, part R10, F-03: a file was read
/// whole whatever its size, so one that never ends (a device, a pipe) or
/// a very large one took the machine's memory before anything was said.
#[test]
fn a_file_larger_than_any_this_program_reads_is_refused_unread() {
    let (folder, key, coins) = folder_with(COIN);
    // A key's file is a line; a long one is not read as far as its end.
    let long_key = write(folder.path(), "long.txt", &" ".repeat(5000));
    let told = ask(&["address", &long_key]);
    assert_eq!(told.ended, 2);
    assert!(told.said.contains("is larger than"), "{}", told.said);
    // A list of coins, or a transfer, of more than 8 MiB.
    let large = write(
        folder.path(),
        "large.json",
        &" ".repeat(8 * 1024 * 1024 + 1),
    );
    let pay = format!("{OTHER}=1");
    let built = ask(&[
        "build",
        "--network",
        "devnet",
        "--key",
        &key,
        "--coins",
        &large,
        "--pay",
        &pay,
    ]);
    assert_eq!(built.ended, 2);
    assert!(built.said.contains("is larger than"), "{}", built.said);
    let checked = ask(&["verify", "--network", "devnet", &large]);
    assert!(checked.said.contains("is larger than"), "{}", checked.said);
    // What fits is read as before.
    let built = ask(&[
        "build",
        "--network",
        "devnet",
        "--key",
        &key,
        "--coins",
        &coins,
        "--pay",
        &pay,
    ]);
    assert_eq!(built.ended, 0, "{}", built.said);
}
