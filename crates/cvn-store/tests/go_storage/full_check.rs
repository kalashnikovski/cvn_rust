//! Translated from backup_replay_test.go, and from the tests of
//! damaged_file_test.go that make the full check of a file (Go:
//! `replayChainFile`): the chain worked out again from the file's own
//! blocks, and the file held to the result.
//!
//! These tests build one chain that has a block that claims less than it may,
//! an ordinary transfer, and sweeps, close it, and alter copies of its file
//! in ways the quick check (`check_chain_file`) cannot see.
//!
//! Two things differ from the Go tests, and neither changes what is tested.
//! Go runs the full check in a program that has no chain open, and takes
//! the node's settings (the file name, the height, the catching-up mark)
//! and gives them back; there are no such settings here, so the checks of
//! that are left out. The Go test that a chain open in the program refuses
//! the check is left out for the same reason. And where a Go test raises a
//! total of work to a number of forty-one digits, the same number is
//! written into the record here: the full check compares the totals as
//! numbers of any size, as Go does.

use std::path::Path;

use cvn_core::amount::Amount;
use cvn_core::block::block_hash;
use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
use cvn_core::records::{
    coin_from_json, coin_json, height_key, spent_from_json, spent_json, swept_from_json,
    swept_json, vault_from_json, vault_json, work_hash_from_json, work_text_from_json,
};
use cvn_core::transfer::{Coin, coin_key};
use cvn_core::wire::decode_stored_block;
use cvn_store::StoredChain;
use cvn_store::backup::{file_sha256, restore_backup};
use cvn_store::check::{FileReport, check_chain_file};
use cvn_store::replay::{REPLAY_PROGRESS_EVERY, replay_chain_file};
use redb::ReadableTable;

use crate::backups::{MADE_AT, backup_of, file_digest};
use crate::common::{NoRandomX, test_address};
use crate::damaged_file::{FullCheckChain, build_chain_for_full_check};

use crate::file_check::{
    BLOCKS, COINS, META, SPENT, SWEEPS, VAULT, WORK, altered_copy_of, delete, get, put,
};
use crate::node::{TestNode, start_test_node_with};

/// The full check of a file, as a node of this chain would make it, by the
/// chain's own clock.
pub(crate) fn full_check(node: &TestNode, path: &Path) -> Result<FileReport, String> {
    let network = node.network();
    replay_chain_file(
        path,
        &node.path,
        network,
        Some(&network.genesis_block().hash),
        &NoRandomX,
        None,
        &|| node.shadow.now,
        &mut |_| {},
    )
}

/// The keys of the coins that hold an amount, in the order the file keeps
/// them (Go: `coinsWorthSomething`, inside a change to a copy).
fn coins_worth_something(txn: &redb::WriteTransaction) -> Vec<String> {
    let table = txn.open_table(COINS).expect("the coins");
    table
        .iter()
        .expect("the coins can be read")
        .map(|entry| entry.expect("a coin"))
        .filter(|(_, raw)| coin_from_json(raw.value()).is_ok_and(|coin| coin.amount.units() > 1))
        .map(|(key, _)| String::from_utf8_lossy(key.value()).into_owned())
        .collect()
}

fn read_coin_record(txn: &redb::WriteTransaction, key: &str) -> Coin {
    let raw = get(txn, COINS, key.as_bytes()).unwrap_or_else(|| panic!("coin {key} is not there"));
    coin_from_json(&raw).unwrap_or_else(|_| panic!("coin {key} cannot be read"))
}

fn write_coin_record(txn: &redb::WriteTransaction, key: &str, coin: &Coin) {
    put(txn, COINS, key.as_bytes(), coin_json(coin).as_bytes());
}

/// The first height at which a sweep took something.
fn first_sweep_height(node: &TestNode) -> i64 {
    (1..=node.tip().height)
        .find(|at| {
            node.node()
                .sweep_records(*at)
                .is_ok_and(|records| !records.is_empty())
        })
        .expect("set-up: no block swept anything")
}

/// Fails the test unless the closed chain file passes the full check. It is
/// the guard that makes a failure after an alteration mean something (Go:
/// `theFileAsTheNodeWroteItPasses`).
fn the_file_passes_the_full_check(chain: &FullCheckChain) {
    if let Err(error) = full_check(&chain.node, &chain.node.path) {
        panic!("set-up: the chain file as the node wrote it fails its full check: {error}");
    }
}

fn leftovers_of_a_check(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .expect("the folder can be read")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.contains(".fullcheck-"))
        .collect()
}

/// Go: `TestAChainFileAsTheNodeWroteItPassesTheFullCheck`. What Go checks of
/// the settings it borrows is left out: there are none to borrow.
#[test]
fn a_chain_file_as_the_node_wrote_it_passes_the_full_check() {
    let mut chain = build_chain_for_full_check();
    let tip = chain.node.tip();
    let fingerprint = chain.node.node().coin_set_digest().expect("the coins");
    chain.node.stop();

    let report = full_check(&chain.node, &chain.node.path).unwrap_or_else(|error| {
        panic!("the chain file as the node wrote it failed its full check: {error}")
    });
    assert!(
        report.height == tip.height && report.tip_hash == tip.hash,
        "the report says block #{} ({:.12}), the chain is at #{} ({:.12})",
        report.height,
        report.tip_hash,
        tip.height,
        tip.hash
    );
    let left = leftovers_of_a_check(chain.node.path.parent().unwrap());
    assert!(
        left.is_empty(),
        "the check left its scratch file behind: {left:?}"
    );

    // The node's own chain is as it was.
    chain.node.start_again().expect("the node starts again");
    assert_eq!(
        chain.node.tip().hash,
        tip.hash,
        "after the check the node is at block #{}, want #{}",
        chain.node.tip().height,
        tip.height
    );
    assert_eq!(
        chain.node.node().coin_set_digest().expect("the coins"),
        fingerprint,
        "the coins are not what they were before the check"
    );
}

/// The quick check holds the records of a file to each other, and every
/// record here is still held to the others. The coin is what it was in
/// total, and only whose it is has changed.
///
/// Go: `TestAChainFileWithACoinGivenToAnotherAddressPassesTheQuickCheckAndFailsTheFullOne`.
#[test]
fn a_chain_file_with_a_coin_given_to_another_address_passes_the_quick_check_and_fails_the_full_one()
{
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    the_file_passes_the_full_check(&chain);

    let mut key = String::new();
    let path = altered_copy_of(&chain.node.path, "given-away.db", |txn| {
        key = coins_worth_something(txn)[0].clone();
        let mut coin = read_coin_record(txn, &key);
        coin.recipient = test_address("a thief");
        write_coin_record(txn, &key, &coin);
    });
    let network = chain.node.network();
    if let Err(error) = check_chain_file(&path, network, Some(&chain.genesis)) {
        panic!(
            "the quick check refused the file: {error}. This test is about what the quick check cannot see"
        );
    }
    match full_check(&chain.node, &path) {
        Err(error) if error.contains(&key) => {}
        other => panic!(
            "a file with coin {key} given to another address passed the full check, or failed without naming it: {other:?}"
        ),
    }
}

type Change = Box<dyn FnOnce(&redb::WriteTransaction)>;

/// Records written for a number of forty-one digits of total work, for the
/// block with this identifier.
fn work_raised(hash: &str) -> String {
    format!(r#"{{"h":"{hash}","w":"{}"}}"#, "9".repeat(41))
}

/// Go: `TestAChainFileWithRecordsAlteredButTheTotalsKeptFailsTheFullCheck`.
#[test]
fn a_chain_file_with_records_altered_but_the_totals_kept_fails_the_full_check() {
    let mut chain = build_chain_for_full_check();
    let sweep_height = first_sweep_height(&chain.node);
    let tip = chain.node.tip();
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    let transfer_height = 2i64;

    // A middle block, and the newest one, for the total work recorded.
    let (middle, newest) = (tip.height / 2, tip.height);
    // A height with a record of spent coins and a height with a record of a
    // sweep, and the same records copied to a height no block has.
    let beyond = tip.height + 5;
    // Keeps the entry's block and makes its total work far larger.
    let raise_work = move |txn: &redb::WriteTransaction, height: i64| {
        let key = height_key(height).into_bytes();
        let raw = get(txn, WORK, &key).expect("a record of work");
        let hash = work_hash_from_json(&raw).expect("a record that can be read");
        put(txn, WORK, &key, work_raised(&hash).as_bytes());
    };

    let cases: Vec<(&str, String, Change)> = vec![
        (
            "the total work recorded for a middle block raised",
            format!("total work recorded through block #{middle}"),
            Box::new(move |txn| raise_work(txn, middle)),
        ),
        (
            "the total work recorded for the newest block raised",
            format!("total work recorded through block #{newest}"),
            Box::new(move |txn| raise_work(txn, newest)),
        ),
        (
            "a record of spent coins copied to a height above the newest block",
            "that none of its blocks makes".to_string(),
            Box::new(move |txn| {
                let raw =
                    get(txn, SPENT, height_key(transfer_height).as_bytes()).unwrap_or_else(|| {
                        panic!("set-up: no record of the coins block {transfer_height} spent")
                    });
                put(txn, SPENT, height_key(beyond).as_bytes(), &raw);
            }),
        ),
        (
            "a record of a sweep copied to a height above the newest block",
            "that none of its blocks makes".to_string(),
            Box::new(move |txn| {
                let raw = get(txn, SWEEPS, height_key(sweep_height).as_bytes())
                    .unwrap_or_else(|| panic!("set-up: no sweep record at block {sweep_height}"));
                put(txn, SWEEPS, height_key(beyond).as_bytes(), &raw);
            }),
        ),
        (
            "one coin lowered and another raised by the same amount",
            "is not recorded as its blocks make it".to_string(),
            Box::new(|txn| {
                let keys = coins_worth_something(txn);
                let (mut a, mut b) = (
                    read_coin_record(txn, &keys[0]),
                    read_coin_record(txn, &keys[1]),
                );
                a.amount = Amount::from_units(a.amount.units() - 12345);
                b.amount = Amount::from_units(b.amount.units() + 12345);
                write_coin_record(txn, &keys[0], &a);
                write_coin_record(txn, &keys[1], &b);
            }),
        ),
        (
            "one coin deleted and its amount added to another",
            "is not recorded as its blocks make it".to_string(),
            Box::new(|txn| {
                let keys = coins_worth_something(txn);
                let (gone, mut other) = (
                    read_coin_record(txn, &keys[0]),
                    read_coin_record(txn, &keys[1]),
                );
                other.amount = Amount::from_units(other.amount.units() + gone.spend_units());
                write_coin_record(txn, &keys[1], &other);
                delete(txn, COINS, keys[0].as_bytes());
            }),
        ),
        (
            "an extra coin added and the same amount taken off another",
            "altered or damaged".to_string(),
            Box::new(|txn| {
                let keys = coins_worth_something(txn);
                let mut other = read_coin_record(txn, &keys[0]);
                other.amount = Amount::from_units(other.amount.units() - 5000);
                write_coin_record(txn, &keys[0], &other);
                write_coin_record(
                    txn,
                    &coin_key("TX_made_up", 0),
                    &Coin {
                        amount: Amount::from_units(5000),
                        recipient: test_address("nobody"),
                        age: 3,
                        held_units: 0,
                    },
                );
            }),
        ),
        (
            "the record of the coins a block spent altered",
            "the record of the coins block #2 spent".to_string(),
            Box::new(move |txn| {
                let key = height_key(transfer_height).into_bytes();
                let raw = get(txn, SPENT, &key).expect("a record of spent coins");
                let mut records = spent_from_json(&raw).expect("the record can be read");
                assert!(
                    !records.is_empty(),
                    "set-up: no record of the coins block {transfer_height} spent"
                );
                records[0].coin.recipient = test_address("somebody else");
                put(txn, SPENT, &key, spent_json(&records).as_bytes());
            }),
        ),
        (
            "the record of a sweep altered",
            "the record of the sweep of block".to_string(),
            Box::new(move |txn| {
                let key = height_key(sweep_height).into_bytes();
                let raw = get(txn, SWEEPS, &key).expect("a record of a sweep");
                let mut records = swept_from_json(&raw).expect("the record can be read");
                assert!(
                    !records.is_empty(),
                    "set-up: no sweep record at block {sweep_height}"
                );
                // What is set aside on the coin is left alone, so the vault's
                // figure, which is worked out from it, still agrees.
                records[0].before.recipient = test_address("somebody else");
                put(txn, SWEEPS, &key, swept_json(&records).as_bytes());
            }),
        ),
    ];
    let network = chain.node.network();
    for (name, says, change) in cases {
        let path = altered_copy_of(&chain.node.path, "altered.db", change);
        if let Err(quick) = check_chain_file(&path, network, Some(&chain.genesis)) {
            panic!(
                "{name}: the quick check refused the file: {quick}. This test is about what the quick check cannot see"
            );
        }
        match full_check(&chain.node, &path) {
            Ok(_) => panic!("{name}: the full check passed a file whose records were altered"),
            Err(error) => assert!(
                error.contains(&says),
                "{name}: the full check refused the file with: {error}; want it to say {says:?}"
            ),
        }
    }
}

/// A file can hold a block the rules refuse and still have every record agree
/// with every other, if the one who altered it fixed the block's identifier
/// and the vault's record for it. Only working the chain out again finds it.
///
/// Go: `TestAChainFileHoldingABlockTheRulesRefuseFailsTheFullCheck`.
#[test]
fn a_chain_file_holding_a_block_the_rules_refuse_fails_the_full_check() {
    let mut chain = build_chain_for_full_check();
    let tip = chain.node.tip();
    let network = chain.node.network().clone();
    let mut block = tip.clone();
    // First a different nonce, so that the proof of work no longer holds.
    let mut found = false;
    for _ in 0..100_000 {
        if found {
            break;
        }
        block.nonce += 1;
        block.hash = block_hash(&network, &block);
        found = !chain.node.shadow.proof_valid(&block);
    }
    // If the nonce is never wrong, the difficulty is raised.
    for _ in 0..100_000 {
        if found {
            break;
        }
        block.difficulty += 1;
        block.hash = block_hash(&network, &block);
        found = !chain.node.shadow.proof_valid(&block);
    }
    assert!(
        found,
        "set-up: no change to the newest block broke its proof of work"
    );
    let old_vault = chain
        .node
        .raw_at(cvn_store::Table::Vault, tip.height)
        .expect("a vault record");
    let units = vault_from_json(&old_vault, &tip.hash).expect("a vault record that can be read");
    chain.node.stop();
    the_file_passes_the_full_check(&chain);

    let path = altered_copy_of(&chain.node.path, "refused-block.db", |txn| {
        let key = height_key(tip.height).into_bytes();
        put(txn, BLOCKS, &key, block.to_json().as_bytes());
        put(txn, VAULT, &key, vault_json(&block.hash, units).as_bytes());
    });
    if let Err(error) = check_chain_file(&path, &network, Some(&chain.genesis)) {
        panic!(
            "the quick check refused the file: {error}. This test is about what the quick check cannot see"
        );
    }
    let want = format!("block #{}", tip.height);
    match full_check(&chain.node, &path) {
        Err(error) if error.contains(&want) => {}
        other => panic!(
            "a file holding a block that breaks the rules gave: {other:?}; want it refused, naming {want}"
        ),
    }
}

/// With the first block not known, there is nothing to hold the file's first
/// block to, and the check is refused. (Go's test also refuses the check
/// while a chain is open in the program; there is no such thing here.)
///
/// Go: `TestTheFullCheckNeedsAProgramOfItsOwnAndAKnownFirstBlock`.
#[test]
fn the_full_check_needs_a_known_first_block() {
    let mut chain = build_chain_for_full_check();
    let folder = tempfile::tempdir().expect("a folder");
    let (copy_of_file, _) = backup_of(&chain.node, folder.path(), 7).expect("a backup");
    chain.node.stop();
    let network = chain.node.network();
    let error = replay_chain_file(
        &copy_of_file,
        &chain.node.path,
        network,
        None,
        &NoRandomX,
        None,
        &|| chain.node.shadow.now,
        &mut |_| {},
    )
    .expect_err("with no first block known the full check passed");
    assert!(
        error.contains("first block is not known"),
        "with no first block known the full check gave: {error}; want it refused for that reason"
    );
    assert_eq!(
        error,
        format!(
            "{}: this network's first block is not known on this machine yet, so the file cannot be worked out again from its blocks. Start the node once so that it learns the first block, stop it, and try again",
            copy_of_file.display()
        )
    );
    let left = leftovers_of_a_check(chain.node.path.parent().unwrap());
    assert!(
        left.is_empty(),
        "the refused check left a scratch file behind: {left:?}"
    );
}

/// Go: `TestRestoringABackupWhoseCoinsWereAlteredChangesNothing`.
#[test]
fn restoring_a_backup_whose_coins_were_altered_changes_nothing() {
    let mut node = crate::file_check::build_chain_for_backup();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 7).expect("a backup");
    let timestamp = node.tip().timestamp + 45;
    node.extend_test_chain(timestamp, &test_address("later"), &[]);
    node.stop();

    // A coin in the backup is given to another address. The quick check
    // would let the file in.
    let altered = altered_copy_of(&backup, "altered-backup.db", |txn| {
        let key = coins_worth_something(txn)[0].clone();
        let mut coin = read_coin_record(txn, &key);
        coin.recipient = test_address("a thief");
        write_coin_record(txn, &key, &coin);
    });
    if let Err(error) = check_chain_file(&altered, &network, Some(&genesis)) {
        panic!(
            "the quick check refused the altered backup: {error}. This test is about what the quick check cannot see"
        );
    }
    let before = file_digest(&node.path);

    match restore_backup(
        &altered,
        &node.path,
        "chain.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    ) {
        Ok(_) => panic!("a backup whose coins were altered was restored"),
        Err(error) => assert!(
            error.contains("nothing was changed"),
            "the refused restore said: {error}; want it to say nothing was changed"
        ),
    }
    assert_eq!(
        file_digest(&node.path),
        before,
        "a refused restore changed the chain file"
    );
    for mark in [".replaced-", ".restoring", ".fullcheck-"] {
        let left: Vec<String> = std::fs::read_dir(node.path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(mark))
            .collect();
        assert!(
            left.is_empty(),
            "a refused restore left {left:?} beside the chain file"
        );
    }
}

/// A node works a missing total of work out again, and reads an entry only
/// for the block it names. So neither of these files is damaged, and the
/// full check lets them through.
///
/// Go: `TestAChainFileWithATotalOfWorkMissingOrNamingAnotherBlockStillPassesTheFullCheck`.
#[test]
fn a_chain_file_with_a_total_of_work_missing_or_naming_another_block_still_passes_the_full_check() {
    let mut chain = build_chain_for_full_check();
    let middle = chain.node.tip().height / 2;
    chain.node.stop();
    the_file_passes_the_full_check(&chain);

    let cases: Vec<(&str, Change)> = vec![
        (
            "the total work for a middle block is missing",
            Box::new(move |txn| delete(txn, WORK, height_key(middle).as_bytes())),
        ),
        (
            "the total work for a middle block names another block",
            Box::new(move |txn| {
                put(
                    txn,
                    WORK,
                    height_key(middle).as_bytes(),
                    work_raised(&"0".repeat(64)).as_bytes(),
                );
            }),
        ),
    ];
    for (name, change) in cases {
        let path = altered_copy_of(&chain.node.path, "work.db", change);
        if let Err(error) = full_check(&chain.node, &path) {
            panic!("the full check refused a file where {name}: {error}; want it passed");
        }
    }
}

/// Go: `TestTheFingerprintOfAFileIsItsSHA256`.
#[test]
fn the_fingerprint_of_a_file_is_its_sha256() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("small.bin");
    std::fs::write(&path, "a small file with known content\n").expect("a file");
    let want = cvn_core::hash::sha256_hex(b"a small file with known content\n");
    assert_eq!(file_sha256(&path).expect("a fingerprint"), want);
    // The answer of the SHA-256 standard for "abc".
    std::fs::write(&path, "abc").expect("a file");
    assert_eq!(
        file_sha256(&path).expect("a fingerprint"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // A file bigger than what is read at a time.
    let big = folder.path().join("big.bin");
    let bytes: Vec<u8> = (0..300_000u32).map(|n| (n % 253) as u8).collect();
    std::fs::write(&big, &bytes).expect("a file");
    assert_eq!(
        file_sha256(&big).expect("a fingerprint"),
        cvn_core::hash::sha256_hex(&bytes)
    );
    assert!(
        file_sha256(&folder.path().join("missing.bin")).is_err(),
        "the fingerprint of a missing file is an answer"
    );
}

/// The full check clears away the scratch files of an earlier check that was
/// cut off. A file that is itself named like one must not be cleared away
/// before it is read: the check refuses it and leaves it alone.
///
/// Go: `TestTheFullCheckRefusesAFileNamedLikeItsOwnScratchFileAndLeavesItAlone`.
#[test]
fn the_full_check_refuses_a_file_named_like_its_own_scratch_file_and_leaves_it_alone() {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    let named = chain
        .node
        .path
        .with_file_name("chain.db.fullcheck-old-backup");
    std::fs::copy(&chain.node.path, &named).expect("a copy");
    let before = file_digest(&named);
    match full_check(&chain.node, &named) {
        Err(error) if error.contains("Nothing was done to it") => {}
        other => panic!(
            "the full check of a file named like its scratch file gave: {other:?}; want it refused, saying nothing was done"
        ),
    }
    assert!(named.exists(), "the file was cleared away");
    assert_eq!(file_digest(&named), before, "the file's bytes changed");
}

/// The same when the file is one of the scratch files under a second name (a
/// hard link): it is told by the file itself, as Go tells it (`os.SameFile`).
/// Before the mend the two names were made whole and compared, so the
/// scratch name was cleared away (the second outside review, part 3, F-04).
#[test]
fn the_full_check_refuses_a_scratch_file_given_under_a_second_name() {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    let named = chain
        .node
        .path
        .with_file_name("chain.db.fullcheck-old-backup");
    std::fs::copy(&chain.node.path, &named).expect("a copy");
    let folder = tempfile::tempdir_in(chain.node.path.parent().expect("a folder"))
        .expect("a folder on the same disk");
    let second_name = folder.path().join("backup.db");
    std::fs::hard_link(&named, &second_name).expect("a second name");
    match full_check(&chain.node, &second_name) {
        Err(error) if error.contains("Nothing was done to it") => {}
        other => panic!(
            "the full check of a scratch file under a second name gave: {other:?}; want it refused, saying nothing was done"
        ),
    }
    assert!(named.exists(), "the scratch name was cleared away");
    assert!(second_name.exists());
}

/// A real leftover scratch file, with another name than the file checked, is
/// still cleared away.
///
/// Go: `TestALeftoverScratchFileIsClearedAwayWhenAnotherFileIsChecked`.
#[test]
fn a_leftover_scratch_file_is_cleared_away_when_another_file_is_checked() {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    let leftover = chain.node.path.with_file_name("chain.db.fullcheck-99999");
    std::fs::write(&leftover, "left by a check that was cut off").expect("a file");
    let folder = tempfile::tempdir().expect("a folder");
    let copy_of_file = folder.path().join("backup.db");
    std::fs::copy(&chain.node.path, &copy_of_file).expect("a copy");
    if let Err(error) = full_check(&chain.node, &copy_of_file) {
        panic!("the full check of a normally named file gave: {error}");
    }
    assert!(
        !leftover.exists(),
        "the leftover scratch file is still there"
    );
}

/// Go: `TestAChainFileWhoseFirstBlockHasAnAlteredDateIsRefusedAndNeverRestored`.
#[test]
fn a_chain_file_whose_first_block_has_an_altered_date_is_refused_and_never_restored() {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    let network = chain.node.network().clone();

    let altered = altered_copy_of(&chain.node.path, "altered-first-block.db", |txn| {
        let raw = get(txn, BLOCKS, height_key(0).as_bytes()).expect("the first block");
        let mut first = decode_stored_block(&raw).expect("the first block can be read");
        first.timestamp += 1000; // the identifier is left as it was
        put(
            txn,
            BLOCKS,
            height_key(0).as_bytes(),
            first.to_json().as_bytes(),
        );
    });
    assert!(
        check_chain_file(&altered, &network, Some(&chain.genesis)).is_err(),
        "the quick check let in a file whose first block has an altered date"
    );
    assert!(
        full_check(&chain.node, &altered).is_err(),
        "the full check let in a file whose first block has an altered date"
    );
    let before = file_digest(&chain.node.path);
    match restore_backup(
        &altered,
        &chain.node.path,
        "chain.db",
        &network,
        Some(&chain.genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    ) {
        Ok((_, kept)) => {
            panic!("a backup whose first block has an altered date was restored (kept {kept:?})")
        }
        Err(error) => assert!(
            error.contains("nothing was changed"),
            "the refused restore said: {error}"
        ),
    }
    assert_eq!(
        file_digest(&chain.node.path),
        before,
        "a refused restore changed the chain file"
    );
}

/// The identifier of a block does not cover everything in it. The first
/// block's identifier is made from its one transaction's ID alone, so a
/// change to that transaction's date leaves the identifier as it was and
/// passes the quick check. The full check compares the whole block.
///
/// Go: `TestAChainFileWhoseFirstBlockIsAlteredWhereItsIdentifierDoesNotReachFailsTheFullCheck`.
#[test]
fn a_chain_file_whose_first_block_is_altered_where_its_identifier_does_not_reach_fails_the_full_check()
 {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    let network = chain.node.network().clone();

    let altered = altered_copy_of(&chain.node.path, "altered-first-payment.db", |txn| {
        let raw = get(txn, BLOCKS, height_key(0).as_bytes()).expect("the first block");
        let mut first = decode_stored_block(&raw).expect("the first block can be read");
        first.transactions.as_mut_slice()[0].timestamp += 1000; // not part of the identifier
        assert_eq!(
            block_hash(&network, &first),
            first.hash,
            "set-up: the change reached the identifier; this test needs one that does not"
        );
        put(
            txn,
            BLOCKS,
            height_key(0).as_bytes(),
            first.to_json().as_bytes(),
        );
    });
    // Go only logs what the quick check says of this file.
    let _quick = check_chain_file(&altered, &network, Some(&chain.genesis));
    assert!(
        full_check(&chain.node, &altered).is_err(),
        "the full check let in a file whose first block is not this network's in every part"
    );
}

/// The note of an unfinished download is kept on purpose (see the top of
/// `replay.rs`). A backup that carries it passes, and a restore keeps it.
///
/// Go: `TestABackupThatCarriesTheNoteOfAnUnfinishedDownloadPassesAndKeepsItWhenRestored`.
#[test]
fn a_backup_that_carries_the_note_of_an_unfinished_download_passes_and_keeps_it_when_restored() {
    let mut node = crate::damaged_file::a_chain_of_three();
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 0).expect("a backup");
    node.stop();

    let with_note = altered_copy_of(&backup, "with-note.db", |txn| {
        put(txn, META, b"unsettled_download_from", b"0");
    });
    if let Err(error) = full_check(&node, &with_note) {
        panic!("the full check refused a backup for carrying the note: {error}");
    }
    if let Err(error) = restore_backup(
        &with_note,
        &node.path,
        "chain.db",
        &network,
        Some(&genesis),
        &NoRandomX,
        None,
        &|| MADE_AT,
        &mut |_| {},
    ) {
        panic!("the restore refused a backup for carrying the note: {error}");
    }
    let restored = StoredChain::open(&node.path, network).expect("the restored file opens");
    assert_eq!(
        restored.unsettled_download_from().as_deref(),
        Some(&b"0"[..]),
        "the restored file does not carry the note as it was, \"0\""
    );
}

/// A backup with a reorg, a sweep and blocks past the end of emission passes
/// the full check.
///
/// Go: `TestAFullCheckOfAChainWithAReorgASweepAndBlocksPastTheEndOfEmissionPasses`.
#[test]
fn a_full_check_of_a_chain_with_a_reorg_a_sweep_and_blocks_past_the_end_of_emission_passes() {
    let mut node = start_test_node_with("devnet", |network| {
        network.economics.epoch_blocks = 2;
        network.economics.emission_epochs = 2; // emission ends after height 4
        network.economics.sweep_interval_blocks = 3;
        network.economics.vault_payout_blocks = 10;
    });
    let alice = crate::common::generate_key_pair();
    let mut timestamp = node.network().genesis_timestamp + 100;
    node.extend_test_chain(timestamp, &alice.address, &[]);
    timestamp += 45;
    node.extend_test_chain(timestamp, &test_address("b"), &[]);
    timestamp += 45;
    node.extend_test_chain(timestamp, &test_address("c"), &[]);

    let removed = node.roll_back_to(2);
    assert_eq!(
        removed.len(),
        1,
        "expected 1 block removed, got {}",
        removed.len()
    );
    for _ in 3..=8 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }

    let folder = tempfile::tempdir().expect("a folder");
    let (backup, _) = backup_of(&node, folder.path(), 0)
        .unwrap_or_else(|error| panic!("writeBackup failed: {error}"));
    node.stop();
    let report = full_check(&node, &backup).unwrap_or_else(|error| {
        panic!("the full check failed after a reorg, a sweep and blocks past emission: {error}")
    });
    assert_eq!(
        report.height, 8,
        "the report says block #{}, want #8",
        report.height
    );
}

/// A record of spending or of a sweep that no block makes is refused, also
/// when it sits above the newest block or under a key that is no height.
///
/// Go: `TestAFullCheckRefusesARecordOfSpendingOrOfASweepThatNoBlockMakes`.
#[test]
fn a_full_check_refuses_a_record_of_spending_or_of_a_sweep_that_no_block_makes() {
    let mut chain = build_chain_for_full_check();
    let above = chain.node.tip().height + 1;
    chain.node.stop();
    the_file_passes_the_full_check(&chain);

    let cases: Vec<(&str, Change)> = vec![
        (
            "extra undo record above newest block",
            Box::new(move |txn| put(txn, SPENT, height_key(above).as_bytes(), b"[]")),
        ),
        (
            "extra sweep record above newest block",
            Box::new(move |txn| put(txn, SWEEPS, height_key(above).as_bytes(), b"[]")),
        ),
        (
            "extra sweep record under a non-height key",
            Box::new(|txn| put(txn, SWEEPS, b"not-a-height", b"[]")),
        ),
    ];
    for (name, change) in cases {
        let path = altered_copy_of(&chain.node.path, "extra-record.db", change);
        match full_check(&chain.node, &path) {
            Ok(_) => panic!("replayChainFile passed a file with {name}"),
            Err(error) => assert!(
                error.contains("that none of its blocks makes. It has been altered or damaged"),
                "{name}: {error}"
            ),
        }
    }
    // The name of the record is written as Go's %q writes it.
    let path = altered_copy_of(&chain.node.path, "quoted.db", |txn| {
        put(txn, SWEEPS, b"not-a-height", b"[]");
    });
    let error =
        full_check(&chain.node, &path).expect_err("a record under a name that is no height");
    assert!(
        error.contains(r#"the file holds a record of a sweep, under "not-a-height", that none of its blocks makes."#),
        "{error}"
    );
}

/// What the Go program says while it works: how far it has got, every
/// thirty seconds of the clock it is given.
#[test]
fn a_long_check_says_how_far_it_has_got_every_thirty_seconds() {
    assert_eq!(REPLAY_PROGRESS_EVERY, 30);
    let mut chain = build_chain_for_full_check();
    let tip = chain.node.tip().height;
    chain.node.stop();
    let network = chain.node.network();
    // The clock goes on ten seconds at each look at it.
    let ticks = std::cell::Cell::new(chain.node.shadow.now);
    let now = || {
        ticks.set(ticks.get() + 10);
        ticks.get()
    };
    let said = std::cell::RefCell::new(Vec::new());
    replay_chain_file(
        &chain.node.path,
        &chain.node.path,
        network,
        Some(&chain.genesis),
        &NoRandomX,
        None,
        &now,
        &mut |line| said.borrow_mut().push(line.to_string()),
    )
    .expect("the file passes");
    let said = said.into_inner();
    assert!(
        said.len() >= 2,
        "a clock that goes on said {said:?}, want a line now and then"
    );
    for line in &said {
        assert!(
            line.starts_with("   ...block #") && line.ends_with(&format!(" of #{tip} checked.")),
            "{line:?}"
        );
    }
    // A clock that stands still says nothing.
    let stands = chain.node.shadow.now;
    let said = std::cell::RefCell::new(Vec::new());
    replay_chain_file(
        &chain.node.path,
        &chain.node.path,
        network,
        Some(&chain.genesis),
        &NoRandomX,
        None,
        &|| stands,
        &mut |line| said.borrow_mut().push(line.to_string()),
    )
    .expect("the file passes");
    assert!(said.borrow().is_empty(), "{:?}", said.borrow());
}

// ---------------------------------------------------------------------------
// Tests the Go program does not have. A run of deliberate faults put into
// `replay_chain_file` showed lines that no test held, and the Go tests leave
// the same lines unheld.
// ---------------------------------------------------------------------------

/// A record of the total work through a block, written with the total as the
/// text given.
fn work_written(hash: &str, text: &str) -> String {
    format!(r#"{{"h":"{hash}","w":"{text}"}}"#)
}

/// A copy of the chain file in which the total work recorded through a middle
/// block is written by `write` from the true total's digits. Returns the copy
/// and the height changed.
fn copy_with_the_total_written_as(
    chain: &FullCheckChain,
    middle: i64,
    name: &str,
    write: impl Fn(&str) -> String,
) -> (std::path::PathBuf, i64) {
    let path = altered_copy_of(&chain.node.path, name, |txn| {
        let key = height_key(middle).into_bytes();
        let raw = get(txn, WORK, &key).expect("a record of work");
        let hash = work_hash_from_json(&raw).expect("a record that can be read");
        let text = work_text_from_json(&raw, &hash).expect("a total that can be read");
        put(
            txn,
            WORK,
            &key,
            work_written(&hash, &write(&text)).as_bytes(),
        );
    });
    (path, middle)
}

/// Not in Go's tests. A total of work recorded as the right digits with a
/// minus sign in front is not the right total. Go reads a total with
/// `big.Int.SetString(text, 10)` and compares it with `Cmp` in
/// `compareFileWithItsBlocks` (`backup_replay.go`), which tells a number from
/// its opposite. The quick check does not look at totals of work (Go's
/// `checkChainFile` does not either), so the file reaches the full check.
#[test]
fn a_total_of_work_with_a_minus_sign_in_front_is_not_the_right_total() {
    let mut chain = build_chain_for_full_check();
    let middle = chain.node.tip().height / 2;
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    let (path, _) =
        copy_with_the_total_written_as(&chain, middle, "minus.db", |text| format!("-{text}"));
    let network = chain.node.network().clone();
    if let Err(error) = check_chain_file(&path, &network, Some(&chain.genesis)) {
        panic!(
            "set-up: the quick check refused the file, so the full check was not reached: {error}"
        );
    }
    let error = full_check(&chain.node, &path)
        .expect_err("the full check passed a total of work with a minus sign in front");
    assert!(
        error.contains(&format!(
            "the total work recorded through block #{middle} is not what the blocks make it"
        )),
        "the full check refused the file, but not for the total of work: {error}"
    );
}

/// Not in Go's tests. A total of work written with noughts in front, or with a
/// plus sign, is the same number, and the file passes the full check. Go reads
/// the total with `big.Int.SetString(text, 10)`, which takes both, and
/// compares numbers with `Cmp`, not texts. The quick check does not look at
/// totals of work.
#[test]
fn a_total_of_work_written_with_noughts_or_a_plus_sign_is_the_same_number() {
    let mut chain = build_chain_for_full_check();
    let middle = chain.node.tip().height / 2;
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    type Writing = (&'static str, fn(&str) -> String);
    let writings: [Writing; 3] = [
        ("noughts in front", |text| format!("000{text}")),
        ("a plus sign in front", |text| format!("+{text}")),
        ("a plus sign and noughts in front", |text| {
            format!("+000{text}")
        }),
    ];
    for (name, write) in writings {
        let (path, _) = copy_with_the_total_written_as(&chain, middle, "written.db", write);
        if let Err(error) = full_check(&chain.node, &path) {
            panic!(
                "the full check refused a total of work written with {name}: {error}; want it passed"
            );
        }
    }
}

/// Not in Go's tests. Something in the way under the exact name of the scratch
/// file (`<chain file>.fullcheck-<process id>`) that cannot be removed as a
/// file stops the check, and is left alone. Go's `replayChainFile` removes
/// what is under that name and stops if it is still there ("is in the way and
/// cannot be removed"). A folder of that name cannot be removed as a file.
#[test]
fn a_folder_in_the_way_of_the_scratch_file_stops_the_full_check() {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    let mut name = chain.node.path.as_os_str().to_owned();
    name.push(format!(".fullcheck-{}", std::process::id()));
    let in_the_way = std::path::PathBuf::from(name);
    std::fs::create_dir(&in_the_way).expect("a folder can be made");
    let refused = full_check(&chain.node, &chain.node.path)
        .expect_err("the full check went on with a folder where its scratch file goes");
    assert!(
        refused.contains("the full check could not be run")
            && refused.contains(&format!(
                "{} is in the way and cannot be removed",
                in_the_way.display()
            )),
        "the answer is not the one wanted: {refused}"
    );
    assert!(
        in_the_way.is_dir(),
        "the folder in the way was removed or changed"
    );
}

/// Not in Go's tests. Every block of the file is judged by the clock handed
/// to the check: a file whose newest blocks are dated further ahead of it
/// than the rules allow is refused, though storing those blocks is not
/// refused. Go's `placeReplayedBlock` calls `ValidateBlockSignatures`, which
/// reads the clock.
#[test]
fn a_block_dated_too_far_ahead_of_the_clock_is_refused_by_the_full_check() {
    let mut chain = build_chain_for_full_check();
    let tip = chain.node.tip();
    let dates: Vec<(i64, i64)> = (1..=tip.height)
        .map(|at| {
            (
                at,
                chain.node.node().block_at(at).expect("a block").timestamp,
            )
        })
        .collect();
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    let network = chain.node.network().clone();
    // A clock well before the newest block's date: blocks dated more than the
    // allowed drift after it are not allowed yet.
    let clock = tip.timestamp - HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS - 100;
    let (first_ahead, _) = *dates
        .iter()
        .find(|(_, date)| *date > clock + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS)
        .expect("set-up: no block is dated ahead of the clock");
    let refused = replay_chain_file(
        &chain.node.path,
        &chain.node.path,
        &network,
        Some(&chain.genesis),
        &NoRandomX,
        None,
        &|| clock,
        &mut |_| {},
    )
    .expect_err("the full check took blocks dated ahead of its clock");
    assert!(
        refused.contains(&format!(
            "block #{first_ahead} is not a block this network's rules allow on top of the blocks before it"
        )),
        "the full check refused the file, but not for block #{first_ahead}: {refused}"
    );
}

/// Not in Go's tests. A coin missing from the file is found by the count of
/// coins, which Go's `compareFileWithItsBlocks` makes after it has held each
/// coin of the file to the coin its blocks made ("coins are missing from
/// it"). The one coin that can go missing without the quick check noticing is
/// the coin of nought that the first block makes: the quick check adds up
/// what the coins hold, and that coin holds nothing.
#[test]
fn a_coin_missing_from_the_file_is_found_by_the_full_check() {
    let mut chain = build_chain_for_full_check();
    chain.node.stop();
    the_file_passes_the_full_check(&chain);
    let first_coin = coin_key(cvn_core::genesis::GENESIS_TRANSACTION_ID, 0);
    let path = altered_copy_of(&chain.node.path, "no-first-coin.db", |txn| {
        delete(txn, COINS, first_coin.as_bytes());
    });
    let network = chain.node.network().clone();
    if let Err(error) = check_chain_file(&path, &network, Some(&chain.genesis)) {
        panic!(
            "set-up: the quick check refused the file, so the full check was not reached: {error}"
        );
    }
    let error = full_check(&chain.node, &path)
        .expect_err("the full check passed a file with a coin missing");
    assert!(
        error.contains("coins are missing from it"),
        "the full check refused the file, but not for the missing coin: {error}"
    );
}

// ---------------------------------------------------------------------------
// Not in Go's tests. The Go program's full check works every proof of work
// out on one core. The Rust program's may be handed something that works
// the proofs of the next few blocks out together first (`ProofsAhead`).
// ---------------------------------------------------------------------------

/// Notes what the full check hands over: the height of the scratch chain's
/// newest block at that moment, and the heights of the blocks handed over.
struct Handed {
    at_once: usize,
    seen: std::sync::Mutex<Vec<(i64, Vec<i64>)>>,
}

impl cvn_store::replay::ProofsAhead for Handed {
    fn at_once(&self, _network: &cvn_core::network::Network) -> usize {
        self.at_once
    }

    fn work_out_ahead(&self, chain: &StoredChain, blocks: &[cvn_core::wire::Block], now: i64) {
        assert_eq!(now, MADE_AT, "the clock handed over is not the check's");
        self.seen.lock().unwrap().push((
            chain.height(),
            blocks.iter().map(|block| block.height).collect(),
        ));
    }
}

/// The blocks of a file are handed over a few at a time, each few before
/// the first of them is judged and after the last of the few before, each
/// block once, in order; and the check says of the file what it says when
/// nothing is handed over. Fewer than two at a time means none are.
#[test]
fn the_full_check_hands_the_next_few_blocks_over_before_it_judges_them() {
    let node = crate::file_check::build_chain_for_backup();
    let folder = tempfile::tempdir().expect("a folder");
    let (backup, report) = backup_of(&node, folder.path(), 0).expect("a backup");
    assert_eq!(report.height, 7);
    let network = node.network().clone();
    let genesis = network.genesis_block().hash;
    let check = |at_once: usize| {
        let handed = Handed {
            at_once,
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let found = replay_chain_file(
            &backup,
            &node.path,
            &network,
            Some(&genesis),
            &NoRandomX,
            Some(&handed),
            &|| MADE_AT,
            &mut |_| {},
        );
        assert_eq!(found, Ok(report.clone()), "{at_once} at a time");
        handed.seen.into_inner().unwrap()
    };
    assert_eq!(
        check(3),
        vec![(0, vec![1, 2, 3]), (3, vec![4, 5, 6]), (6, vec![7])]
    );
    assert_eq!(
        check(2),
        vec![
            (0, vec![1, 2]),
            (2, vec![3, 4]),
            (4, vec![5, 6]),
            (6, vec![7])
        ]
    );
    assert_eq!(check(7), vec![(0, vec![1, 2, 3, 4, 5, 6, 7])]);
    assert_eq!(check(100), vec![(0, vec![1, 2, 3, 4, 5, 6, 7])]);
    assert_eq!(check(1), vec![]);
    assert_eq!(check(0), vec![]);
}
