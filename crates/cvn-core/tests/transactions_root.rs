//! The root of a block's transactions, which a network switches on at a
//! height it names (`Network::transactions_root_from`).
//!
//! The Go program has no such rule, so there are no answers of its to hold
//! this to. The answers here were worked out apart, by another way of
//! building the same tree (`tools/root_answers.py`: row by row from the
//! bottom, where the Rust code splits a list from the top). No published
//! network names a height, and until one does the Rust program gives every
//! block the identifier the Go program gives it.

mod common;

use std::collections::HashSet;

use common::{TestChain, cvn, generate_key_pair, start_test_chain_with, test_address};
use cvn_core::block::{
    block_hash, block_hash_with_digest, pow_commitment, transaction_path, transactions_digest,
};
use cvn_core::chain::Verdict;
use cvn_core::hash::sha256_hex;
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::transactions_root::{
    digest, digest_of, holds, leaf, path_to, root_from_path, root_of,
};
use cvn_core::transfer::content_digest;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::{Block, Transaction};

/// The content digest the answers were worked out for.
fn content(number: usize) -> String {
    sha256_hex(format!("transaction {number}").as_bytes())
}

fn contents(count: usize) -> Vec<String> {
    (0..count).map(content).collect()
}

fn leaves(count: usize) -> Vec<String> {
    contents(count).iter().map(|one| leaf(one)).collect()
}

fn texts(hashes: &[&str]) -> Vec<String> {
    hashes.iter().map(|hash| hash.to_string()).collect()
}

// ---------------------------------------------------------------------------
// The answers worked out apart
// ---------------------------------------------------------------------------

#[test]
fn the_digest_is_the_one_worked_out_apart_for_each_count() {
    let answers = [
        (
            0,
            "0260b82395a1332875e7561ac21a7e9590ad6f39c47d688e4564922ef0b829d5",
        ),
        (
            1,
            "1b3955593144954a78196ce58d2a1bcdd6a81175be6b5b0bcf28ff901079a79e",
        ),
        (
            2,
            "7efe7609cd02810c1cf8b58ccc63193d2232c292573b536c37b7be9ac3deba39",
        ),
        (
            3,
            "9cf0ba85a5153c77c404bb649052803e0e6568b7b05ec8ed354414cb321fe5dd",
        ),
        (
            4,
            "0b6b71ad4254ec2a86c2c9949106d905ae845db98ec0ce0157eb1b50106009c5",
        ),
        (
            5,
            "a0f2c2fd28316335193d7e4ce65ecb8c4b49cddd69a59041d7c5144958e855ba",
        ),
        (
            6,
            "8891ffe629924f7aa791ed08b4dd39d4ea5e16e9dc0ff71cc11b563e424ffd48",
        ),
        (
            7,
            "43ef8289ca03474fd89b6c8b461607f099c59790016b8831093f2f522bb2374d",
        ),
        (
            8,
            "708da5421ba74ee30c90997cd7d783d83baa0efeb22802af1bcd0b53d0cf8897",
        ),
        (
            9,
            "bebc33c3334d0434b6d5ea0d005f18bed4a353e927224e2ab12446ca14982efa",
        ),
        (
            500,
            "b4683d7866a7ede1bc695cb648d871326b84184604d9f45109778e3fc0b095ce",
        ),
        (
            501,
            "29941dacc5a3930ce3dd9559ba80503c0841eb94f4955152ca277dbe2e543c41",
        ),
    ];
    for (count, answer) in answers {
        assert_eq!(digest(&contents(count)), answer, "{count} transactions");
    }
}

#[test]
fn the_path_is_the_one_worked_out_apart() {
    let answers: [(usize, usize, Vec<String>); 8] = [
        (1, 0, Vec::new()),
        (
            2,
            1,
            texts(&["13e524a57db9cc88b2f56af8028222f89a3f61974b43967ae8a1155f45767339"]),
        ),
        // The fifth of five stands alone at the end of two rows: one hash.
        (
            5,
            4,
            texts(&["226c1d0a6f2ac58af22fbc345849af1c2c795ea804361a26b2acc73706f4854c"]),
        ),
        (
            7,
            2,
            texts(&[
                "abc64b002bc49cf7a8a559dbad878a465b1f7dc4b5b66b47c7239abd85cc4b5b",
                "c8682dfb9160ab02297c19212497a1d9416d694982488052e09078f6dd46085f",
                "f3278c9853f0dcad9d2e18acf27dcf60c5e7a346610af5bf42b619645ae50205",
            ]),
        ),
        // The last of a full block (500, the reward among them): it stands
        // alone at the end of two rows, so seven hashes.
        (
            500,
            499,
            texts(&[
                "87d331415bbb25fd222bc55e092c9a8efd329013804429c698203cf690e7880d",
                "30a455dc186d6751d60a3d72dcb5c598165f7e194ec2595d1fb61b4f20b37b0f",
                "c09939baa3aaa710d571a0ff6e6b30ff110b7bb382bb7fc7e26cc91d4fdbcdf4",
                "783ebedc6bc6633d60f6669a13ae29a7ec6913f160c4847d5903596b0c820d8a",
                "12c3dab3e7c58a197161f8ac4935aef821cf2a0eadd9d9c85f8d2a36f327271a",
                "2ad807e3f1236cdbc70a8bccaaab209bd3ff727b6a8910035680ec24ffa5134f",
                "399e5253c412b8bfa75402e2ff57bb1da631227191998b514037b82b88e5a99c",
            ]),
        ),
        // One in the middle of a full block: nine hashes, the most a block
        // can ask for.
        (
            500,
            255,
            texts(&[
                "e5d87e2d4d83f5b045a1b26397254bfcd7ee6c51d0fc819ed8972405f7494607",
                "4765015e0aab36cf5854cac4e25945eb87b739fbcb2c71a589a8479dd2ddce29",
                "45b427b615889a013792a6b0770bd108a73ce4fbf2df9b15b12e45c5fb3ba52e",
                "8df51f90bbb03e52f3bbf0dede7c6ed2ba9c3b4f0509ab35b957656b742f0eb5",
                "6f402722a3a7df632b1fa8d06b29fef6b6b537f4371b85315c059b42476a66d2",
                "c74dc97af649bf5a06757488e9d01783849e970e86a6c0ff7c1697dff2a406b1",
                "d5f0e2567e347b4be12e59a63409af608ad27260f7ea57aa24558757e1f4ca8b",
                "8ffc9acab069450dcdc2752b5f3275791d9730b7be4b41c76bb13c0b4fa4c829",
                "03d625bf391cfb6862850dbd81c228f655841c0036076c05dee43290676bfad6",
            ]),
        ),
        // One more than a block may hold. The tree has no limit of its own;
        // the rule that a block holds no more than 500 is elsewhere.
        (
            501,
            500,
            texts(&[
                "a11cadef20c8adfed975e346a86d85251c31a985fc6750a0520bbe3a605cfd16",
                "c09939baa3aaa710d571a0ff6e6b30ff110b7bb382bb7fc7e26cc91d4fdbcdf4",
                "783ebedc6bc6633d60f6669a13ae29a7ec6913f160c4847d5903596b0c820d8a",
                "12c3dab3e7c58a197161f8ac4935aef821cf2a0eadd9d9c85f8d2a36f327271a",
                "2ad807e3f1236cdbc70a8bccaaab209bd3ff727b6a8910035680ec24ffa5134f",
                "399e5253c412b8bfa75402e2ff57bb1da631227191998b514037b82b88e5a99c",
            ]),
        ),
        (
            501,
            255,
            texts(&[
                "e5d87e2d4d83f5b045a1b26397254bfcd7ee6c51d0fc819ed8972405f7494607",
                "4765015e0aab36cf5854cac4e25945eb87b739fbcb2c71a589a8479dd2ddce29",
                "45b427b615889a013792a6b0770bd108a73ce4fbf2df9b15b12e45c5fb3ba52e",
                "8df51f90bbb03e52f3bbf0dede7c6ed2ba9c3b4f0509ab35b957656b742f0eb5",
                "6f402722a3a7df632b1fa8d06b29fef6b6b537f4371b85315c059b42476a66d2",
                "c74dc97af649bf5a06757488e9d01783849e970e86a6c0ff7c1697dff2a406b1",
                "d5f0e2567e347b4be12e59a63409af608ad27260f7ea57aa24558757e1f4ca8b",
                "8ffc9acab069450dcdc2752b5f3275791d9730b7be4b41c76bb13c0b4fa4c829",
                "5a6526699c7d09f380e681c7fa04bc0d5ec9c2442e31d053195789ac205a06ee",
            ]),
        ),
    ];
    for (count, place, answer) in answers {
        assert_eq!(
            path_to(&leaves(count), place),
            Some(answer),
            "place {place} of {count}"
        );
    }
}

// ---------------------------------------------------------------------------
// What the tree must not allow
// ---------------------------------------------------------------------------

#[test]
fn the_known_ways_to_pass_one_list_off_as_another_give_another_digest() {
    // Bitcoin's fault (CVE-2012-2459): a list with its last one doubled.
    let three = contents(3);
    let mut doubled = three.clone();
    doubled.push(three[2].clone());
    assert_ne!(digest(&three), digest(&doubled));
    assert_ne!(
        root_of(&leaves(3)),
        root_of(&doubled.iter().map(|one| leaf(one)).collect::<Vec<_>>())
    );

    // The order counts.
    let mut swapped = three.clone();
    swapped.swap(0, 1);
    assert_ne!(digest(&three), digest(&swapped));

    // Two hashes of a row above cannot be passed off as two transactions:
    // the tree of four, and the list of its two halves' roots.
    let four = leaves(4);
    let halves = vec![root_of(&four[..2]), root_of(&four[2..])];
    // Set under a root as they are, the two give the root of the four:
    // that is how the tree is made. Two things keep it from being passed
    // off. A transaction never stands as it is: its leaf is a hash that
    // begins with the leaf's mark. And the count is under the digest.
    assert_eq!(root_of(&four), root_of(&halves));
    let as_transactions: Vec<String> = halves.iter().map(|half| leaf(half)).collect();
    assert_ne!(root_of(&four), root_of(&as_transactions));
    assert_ne!(digest(&contents(4)), digest(&halves));
    assert_ne!(
        digest_of(4, &root_of(&four)),
        digest_of(2, &root_of(&halves))
    );

    // Every count from none to 70 has a digest of its own, and so does
    // every list that differs in one transaction.
    let mut seen = HashSet::new();
    for count in 0..=70 {
        assert!(seen.insert(digest(&contents(count))), "{count}");
        for place in 0..count {
            let mut changed = contents(count);
            changed[place] = content(1000 + place);
            assert!(seen.insert(digest(&changed)), "{count}, {place} changed");
        }
    }

    // The count is under the digest too.
    let root = root_of(&leaves(5));
    assert_ne!(digest_of(5, &root), digest_of(6, &root));
    assert_eq!(digest(&contents(5)), digest_of(5, &root));
}

// ---------------------------------------------------------------------------
// The proof that one transaction is under the root
// ---------------------------------------------------------------------------

#[test]
fn every_place_of_every_count_is_shown_by_its_path_and_by_no_other() {
    for count in 1..=70usize {
        let all = contents(count);
        let all_leaves = leaves(count);
        let header = digest(&all);
        let root = root_of(&all_leaves);
        for place in 0..count {
            let path = path_to(&all_leaves, place).expect("the place is in the list");
            // A level for each doubling of the count, at most.
            assert!(path.len() <= count.next_power_of_two().ilog2() as usize);
            assert_eq!(
                root_from_path(&all_leaves[place], place, count, &path),
                Some(root.clone()),
                "place {place} of {count}"
            );
            assert!(holds(&header, &all[place], place, count, &path));

            // Another transaction, another place, another count.
            assert!(!holds(&header, &content(9999), place, count, &path));
            for other in 0..count {
                if other != place {
                    assert!(
                        !holds(&header, &all[place], other, count, &path),
                        "place {place} of {count} passed as place {other}"
                    );
                }
            }
            for other_count in [count - 1, count + 1, count * 2, usize::MAX] {
                assert!(
                    !holds(&header, &all[place], place, other_count, &path),
                    "place {place} of {count} passed as of {other_count}"
                );
            }
            // A hash too many, a hash too few, a hash changed.
            let mut longer = path.clone();
            longer.push(content(7));
            assert!(!holds(&header, &all[place], place, count, &longer));
            // A path of the wrong length leads to no root at all.
            let leaf_here = &all_leaves[place];
            assert_eq!(root_from_path(leaf_here, place, count, &longer), None);
            if !path.is_empty() {
                let shorter = &path[..path.len() - 1];
                assert_eq!(root_from_path(leaf_here, place, count, shorter), None);
                assert_eq!(root_from_path(leaf_here, place, count, &path[1..]), None);
                assert!(!holds(&header, &all[place], place, count, &path[1..]));
                assert!(!holds(
                    &header,
                    &all[place],
                    place,
                    count,
                    &path[..path.len() - 1]
                ));
            }
            for step in 0..path.len() {
                let mut changed = path.clone();
                changed[step] = content(step);
                assert!(!holds(&header, &all[place], place, count, &changed));
            }
            // Another block's header.
            assert!(!holds(
                &digest(&contents(count + 1)),
                &all[place],
                place,
                count,
                &path
            ));
        }
        assert_eq!(path_to(&all_leaves, count), None);
    }
    assert_eq!(path_to(&[], 0), None);
}

#[test]
fn a_proof_from_a_stranger_is_refused_without_harm_whatever_it_holds() {
    let all = contents(8);
    let all_leaves = leaves(8);
    let header = digest(&all);
    let path = path_to(&all_leaves, 3).expect("the place is in the list");
    assert!(holds(&header, &all[3], 3, 8, &path));

    // No count, and a place past the count.
    assert_eq!(root_from_path(&all_leaves[3], 0, 0, &[]), None);
    assert_eq!(root_from_path(&all_leaves[3], 8, 8, &path), None);
    assert_eq!(
        root_from_path(&all_leaves[3], usize::MAX, usize::MAX, &path),
        None
    );
    assert!(!holds(&header, &all[3], usize::MAX, usize::MAX, &path));

    // A hash written any other way than 64 lower-case hex digits.
    for odd in [
        String::new(),
        "0".repeat(63),
        "0".repeat(65),
        path[0].to_uppercase(),
        format!("{}|", &path[0][..63]),
        "g".repeat(64),
    ] {
        let mut changed = path.clone();
        changed[0] = odd.clone();
        assert!(!holds(&header, &all[3], 3, 8, &changed), "{odd:?}");
        assert_eq!(
            root_from_path(&all_leaves[3], 3, 8, &changed),
            None,
            "{odd:?}"
        );
        assert_eq!(root_from_path(&odd, 3, 8, &path), None, "{odd:?}");
        assert!(!holds(&header, &odd, 3, 8, &path), "{odd:?}");
    }

    // A path of a million hashes is refused after the few its count allows.
    let endless = vec![content(1); 1_000_000];
    assert!(!holds(&header, &all[3], 3, 8, &endless));
    assert_eq!(
        root_from_path(&all_leaves[0], 0, usize::MAX, &endless),
        None
    );
    // The longest path there can be: the largest count a machine can write
    // has a level for each of its bits. That many hashes lead to a root,
    // and one fewer or one more lead to none.
    let levels = usize::BITS as usize;
    let longest = vec![content(1); levels + 1];
    let first = &all_leaves[0];
    assert!(root_from_path(first, 0, usize::MAX, &longest[..levels]).is_some());
    assert_eq!(
        root_from_path(first, 0, usize::MAX, &longest[..levels - 1]),
        None
    );
    assert_eq!(root_from_path(first, 0, usize::MAX, &longest), None);

    // What `holds` is asked cannot be given in another order and pass: the
    // header's digest and the content digest changed about, a leaf given
    // for a content digest, a root given for the header's digest.
    assert!(!holds(&all[3], &header, 3, 8, &path));
    assert!(!holds(&header, &all_leaves[3], 3, 8, &path));
    assert!(!holds(&root_of(&all_leaves), &all[3], 3, 8, &path));

    // A content digest is 64 lower-case hex digits. A text that is not is
    // refused even against a header's digest that was made from it.
    let no_digest = "not a digest".to_string();
    let made_from_it = digest(std::slice::from_ref(&no_digest));
    assert!(!holds(&made_from_it, &no_digest, 0, 1, &[]));

    // One transaction alone is its own root, and has an empty path.
    let one = contents(1);
    assert!(holds(&digest(&one), &one[0], 0, 1, &[]));
    assert!(!holds(&digest(&one), &one[0], 0, 1, &path));
}

// ---------------------------------------------------------------------------
// The rule, from its height
// ---------------------------------------------------------------------------

/// A block of `count` made-up transactions at a height.
fn block_at(height: i64, count: usize) -> Block {
    let transactions: Vec<Transaction> = (0..count)
        .map(|number| Transaction {
            version: 1,
            id: format!("TX_{number}"),
            ..Transaction::default()
        })
        .collect();
    Block {
        version: 1,
        height,
        timestamp: 1_800_000_000,
        transactions: GoList::from(transactions),
        ..Block::default()
    }
}

/// The digest as the Go program makes it (`BlockTransactionsDigest`).
fn digest_as_go(network: &Network, block: &Block) -> String {
    let mut text = "CVN_BLOCK_TXS_V2|".to_string();
    for tx in block.transactions.iter() {
        text.push_str(&content_digest(network, tx));
        text.push('-');
    }
    sha256_hex(text.as_bytes())
}

#[test]
fn the_development_network_names_height_one_for_the_root() {
    let network = Network::devnet();
    assert_eq!(network.transactions_root_from, Some(1));
    assert!(!network.transactions_have_a_root_at(0));
    for height in [1, 2, 1_000_000, i64::MAX] {
        assert!(network.transactions_have_a_root_at(height));
    }
}

// The CVN Testnet names its first block for the root, as the development
// network does (15 December 2026: the third round of outside review, part
// R13; without it the Testnet has no `/proof` and the root is first tried
// on a network that counts).
#[test]
fn the_test_network_names_height_one_for_the_root() {
    let network = Network::cvn_testnet();
    assert_eq!(network.transactions_root_from, Some(1));
    assert!(!network.transactions_have_a_root_at(0));
    for height in [1, 2, 1_000_000, i64::MAX] {
        assert!(network.transactions_have_a_root_at(height));
    }
}

#[test]
fn no_network_the_go_program_knows_names_a_height_for_the_root() {
    for network in [Network::devnet_as_go(), Network::cvn_testnet_as_go()] {
        assert_eq!(network.transactions_root_from, None, "{}", network.name);
        for height in [0, 1, 2, 1_000_000, i64::MAX] {
            assert!(!network.transactions_have_a_root_at(height));
            let block = block_at(height, 3);
            if height >= 1 {
                assert_eq!(
                    transactions_digest(&network, height, &block.transactions),
                    digest_as_go(&network, &block),
                    "{} at {height}",
                    network.name
                );
            }
            assert_eq!(transaction_path(&network, &block, 0), None);
        }
    }
}

#[test]
fn the_digest_is_made_from_the_root_only_from_the_height_named() {
    for count in [1usize, 2, 3, 8, 13] {
        let block = block_at(10, count);
        let with = |from: Option<i64>| Network {
            transactions_root_from: from,
            ..Network::devnet_as_go()
        };
        let plain = Network::devnet_as_go();
        let as_go = digest_as_go(&plain, &block);
        let contents: Vec<String> = block
            .transactions
            .iter()
            .map(|tx| content_digest(&plain, tx))
            .collect();
        let from_the_root = digest(&contents);
        assert_ne!(as_go, from_the_root);

        // No height named, or a later one: the Go program's digest.
        for from in [None, Some(11), Some(i64::MAX)] {
            let network = with(from);
            assert_eq!(
                transactions_digest(&network, 10, &block.transactions),
                as_go,
                "{from:?}"
            );
            assert_eq!(block_hash(&network, &block), block_hash(&plain, &block));
            assert_eq!(transaction_path(&network, &block, 0), None, "{from:?}");
        }
        // From the height: the root's.
        for from in [Some(10), Some(9), Some(1), Some(0), Some(i64::MIN)] {
            let network = with(from);
            assert_eq!(
                transactions_digest(&network, 10, &block.transactions),
                from_the_root,
                "{from:?}"
            );
            assert_eq!(
                block_hash(&network, &block),
                block_hash_with_digest(&block, &from_the_root)
            );
            assert_ne!(block_hash(&network, &block), block_hash(&plain, &block));
            // Every transaction of the block is shown to be in it, against
            // the digest its identifier is made from.
            for (place, content) in contents.iter().enumerate() {
                let path = transaction_path(&network, &block, place).expect("the place is there");
                assert!(holds(&from_the_root, content, place, count, &path));
            }
            assert_eq!(transaction_path(&network, &block, count), None);
        }
    }
}

#[test]
fn the_first_block_keeps_its_digest_whatever_height_is_named() {
    let first = block_at(0, 1);
    let plain = Network::devnet_as_go();
    for from in [Some(0), Some(-5), Some(i64::MIN)] {
        let network = Network {
            transactions_root_from: from,
            ..Network::devnet_as_go()
        };
        assert_eq!(
            transactions_digest(&network, 0, &first.transactions),
            transactions_digest(&plain, 0, &first.transactions),
            "{from:?}"
        );
        assert_eq!(block_hash(&network, &first), block_hash(&plain, &first));
        assert_eq!(transaction_path(&network, &first, 0), None);
    }
}

// The four tests below were asked for by the second outside review (part
// 1, section 8): each is of a change to the program that no test noticed.

#[test]
fn a_hash_written_oddly_at_any_step_of_the_path_leads_to_no_root() {
    let all = contents(8);
    let all_leaves = leaves(8);
    let header = digest(&all);
    let path = path_to(&all_leaves, 3).expect("the place is in the list");
    assert_eq!(path.len(), 3);
    for step in 0..path.len() {
        for odd in [
            String::new(),
            "0".repeat(63),
            "0".repeat(65),
            path[step].to_uppercase(),
            format!("{}|", &path[step][..63]),
            "g".repeat(64),
        ] {
            let mut changed = path.clone();
            changed[step] = odd.clone();
            assert_eq!(
                root_from_path(&all_leaves[3], 3, 8, &changed),
                None,
                "step {step}: {odd:?}"
            );
            assert!(
                !holds(&header, &all[3], 3, 8, &changed),
                "step {step}: {odd:?}"
            );
        }
    }
}

#[test]
fn a_place_past_the_hundred_and_twenty_eighth_is_shown_by_its_path() {
    for count in [129usize, 200, 256, 257, 300] {
        let all = contents(count);
        let all_leaves = leaves(count);
        let header = digest(&all);
        let root = root_of(&all_leaves);
        for place in [0, 1, 127, 128, count / 2 + 64, count - 2, count - 1] {
            let path = path_to(&all_leaves, place).expect("the place is in the list");
            assert_eq!(
                root_from_path(&all_leaves[place], place, count, &path),
                Some(root.clone()),
                "place {place} of {count}"
            );
            assert!(
                holds(&header, &all[place], place, count, &path),
                "place {place} of {count}"
            );
            // The place with its eighth bit dropped is another place.
            if place >= 128 {
                assert!(
                    !holds(&header, &all[place], place - 128, count, &path),
                    "place {place} of {count} passed as place {}",
                    place - 128
                );
            }
        }
    }
}

#[test]
fn the_work_of_a_block_is_done_on_the_identifier_its_root_gives() {
    let plain = Network::devnet_as_go();
    let network = Network {
        transactions_root_from: Some(10),
        ..Network::devnet_as_go()
    };
    for count in [1usize, 2, 5] {
        let block = Block {
            nonce: 77,
            ..block_at(10, count)
        };
        let before_any_nonce = Block {
            nonce: 0,
            ..block.clone()
        };
        // What a miner works on is the block's identifier before a nonce
        // is tried, and from the height named that is the root's.
        assert_eq!(
            pow_commitment(&network, &block),
            block_hash(&network, &before_any_nonce)
        );
        assert_ne!(
            pow_commitment(&network, &block),
            pow_commitment(&plain, &block)
        );
        // Below the height it is as the Go program makes it.
        let below = Block {
            height: 9,
            ..block.clone()
        };
        assert_eq!(
            pow_commitment(&network, &below),
            pow_commitment(&plain, &below)
        );
    }
}

#[test]
fn a_height_below_the_first_block_has_no_root_whatever_height_is_named() {
    let plain = Network::devnet_as_go();
    for height in [-1, -5, i64::MIN] {
        let block = block_at(height, 3);
        for from in [Some(0), Some(-5), Some(i64::MIN)] {
            let network = Network {
                transactions_root_from: from,
                ..Network::devnet_as_go()
            };
            assert_eq!(
                transactions_digest(&network, height, &block.transactions),
                transactions_digest(&plain, height, &block.transactions),
                "{height} with {from:?}"
            );
            assert_eq!(block_hash(&network, &block), block_hash(&plain, &block));
            assert_eq!(transaction_path(&network, &block, 0), None);
        }
    }
}

/// Two chains that differ in nothing but the height named for the root.
fn two_chains(from: i64) -> (TestChain, TestChain) {
    let with = start_test_chain_with("devnet", |network| {
        network.transactions_root_from = Some(from);
    });
    let without = start_test_chain_with("devnet", |_| {});
    assert_eq!(with.tip(), without.tip(), "the first block is the same");
    (with, without)
}

#[test]
fn on_a_chain_blocks_below_the_height_are_as_the_go_program_makes_them_and_from_it_carry_the_root()
{
    let (mut with, mut without) = two_chains(3);
    let key = generate_key_pair();
    let miner = key.address.clone();
    let mut date = with.network().genesis_timestamp + 100;

    // Blocks 1 and 2: below the height. The two chains make the very same
    // blocks, and each takes the other's.
    for height in 1..=2 {
        date += 45;
        with.now = date;
        without.now = date;
        let block = with.mine_test_block(date, &miner, &[], 0);
        let other = without.mine_test_block(date, &miner, &[], 0);
        assert_eq!(block.height, height);
        assert_eq!(block, other, "block {height}");
        assert_eq!(with.judge(&other), Verdict::Sound);
        assert_eq!(without.judge(&block), Verdict::Sound);
        assert!(with.store(other));
        assert!(without.store(block));
    }

    // Block 3: at the height, with the reward and a transfer in it.
    date += 45;
    with.now = date;
    without.now = date;
    let transfer = build_signed_transfer(
        with.network(),
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("10"),
        cvn("0.3"),
        &with.chain.spendable_coins(&miner, &HashSet::new()),
        date,
    )
    .expect("the wallet builds the transfer");
    let rooted = with.mine_test_block(date, &miner, std::slice::from_ref(&transfer), 0);
    let as_go = without.mine_test_block(date, &miner, &[transfer], 0);
    assert_eq!(rooted.height, 3);
    assert_eq!(rooted.transactions, as_go.transactions);
    assert_ne!(rooted.hash, as_go.hash);
    assert_eq!(rooted.hash, block_hash(with.network(), &rooted));
    assert_eq!(as_go.hash, block_hash(without.network(), &as_go));

    // Each chain takes its own block 3 and not the other's.
    assert_eq!(with.judge(&rooted), Verdict::Sound);
    assert_eq!(with.judge(&as_go), Verdict::BreaksARule);
    assert!(
        !with.store(as_go.clone()),
        "the chain with the root stored the Go block"
    );
    assert_eq!(without.judge(&as_go), Verdict::Sound);
    assert_eq!(without.judge(&rooted), Verdict::BreaksARule);
    assert!(
        !without.store(rooted.clone()),
        "the chain without stored the rooted block"
    );
    assert!(with.store(rooted.clone()));
    assert!(without.store(as_go));

    // Both transactions of the stored block are shown to be in it, against
    // the digest the block's identifier is made from.
    let network = with.network().clone();
    let header = transactions_digest(&network, 3, &rooted.transactions);
    assert_eq!(rooted.hash, block_hash_with_digest(&rooted, &header));
    assert_eq!(rooted.transactions.len(), 2);
    for (place, tx) in rooted.transactions.iter().enumerate() {
        let path = transaction_path(&network, &rooted, place).expect("the place is there");
        assert_eq!(path.len(), 1);
        assert!(holds(
            &header,
            &content_digest(&network, tx),
            place,
            2,
            &path
        ));
        assert!(!holds(
            &header,
            &content_digest(&network, tx),
            1 - place,
            2,
            &path
        ));
    }

    // Block 4 stands on the rooted block and holds an odd number: the
    // reward and two transfers. The third stands alone at the end of its
    // row and goes up unpaired, so its path is one hash and the others'
    // are two.
    date += 45;
    with.now = date;
    let coins = with.chain.spendable_coins(&miner, &HashSet::new());
    assert!(coins.len() >= 2, "two coins to spend apart");
    let (one, rest) = coins.split_at(1);
    let transfers: Vec<Transaction> = [one, rest]
        .into_iter()
        .map(|own| {
            build_signed_transfer(
                &network,
                &key.private_key,
                &key.public_key,
                &test_address("someone"),
                cvn("1"),
                cvn("0.3"),
                own,
                date,
            )
            .expect("the wallet builds the transfer")
        })
        .collect();
    let fourth = with.mine_test_block(date, &miner, &transfers, 0);
    assert_eq!(fourth.height, 4);
    assert_eq!(fourth.transactions.len(), 3);
    assert_eq!(with.judge(&fourth), Verdict::Sound);
    let header = transactions_digest(&network, 4, &fourth.transactions);
    assert_eq!(fourth.hash, block_hash_with_digest(&fourth, &header));
    for (place, hashes) in [(0, 2), (1, 2), (2, 1)] {
        let path = transaction_path(&network, &fourth, place).expect("the place is there");
        assert_eq!(path.len(), hashes, "place {place}");
        let content = content_digest(&network, &fourth.transactions[place]);
        assert!(holds(&header, &content, place, 3, &path), "place {place}");
        assert!(!holds(&header, &content, place, 2, &path), "place {place}");
    }
    assert!(with.store(fourth));
}
