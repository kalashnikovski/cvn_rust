//! Two rules that a network switches on at a height it names.
//!
//! Both mend something the Go program does (`PARITY.md`, numbers 6, 46 and
//! 47; and 25, 26, 44 and 45). Each changes which blocks are taken, so
//! every node of a network must change at the same height, and the Go
//! program has neither rule yet. So no network names a height, and until
//! one does the Rust program judges every block as the Go program does.
//! These tests name heights of their own.
//!
//! - From `plain_sizes_from`, a block is refused if a transfer in it came
//!   with its size written as anything but `0`.
//! - From `published_randomx_from`, a block's proof of work is worked out
//!   with the key's programs made as published RandomX makes them.

mod common;

use common::{start_test_chain_with, test_address};
use cvn_core::chain::Verdict;
use cvn_core::network::{Network, PowAlgorithm, PowEra};
use cvn_core::pow::{RandomX, checked_work_value_at, judge_proof};
use cvn_core::transfer::{BlockRuleError, size_is_refused_at, validate_block_transactions};
use cvn_core::wire::{
    Block, Transaction, decode_block_batch_from_peer, decode_block_from_peer,
    decode_transfer_from_peer,
};

fn read_with_size(size: &str) -> Transaction {
    let message = format!("{{\"data_size_kb\":{size}}}");
    decode_transfer_from_peer(message.as_bytes()).expect("the message is read")
}

// ---------------------------------------------------------------------------
// How a size was written
// ---------------------------------------------------------------------------

#[test]
fn a_size_written_as_a_node_writes_it_is_not_noted() {
    for plain in ["0", " 0", "0 "] {
        let read = read_with_size(plain);
        assert!(!read.size_oddly_written, "{plain:?}");
        assert_eq!(read.data_size_kb.to_bits(), 0);
    }
    // A transfer that gives no size at all has the size a node writes.
    let read = decode_transfer_from_peer(b"{}").expect("the message is read");
    assert!(!read.size_oddly_written);
    assert!(!Transaction::default().size_oddly_written);
}

#[test]
fn a_size_that_reads_as_nought_and_was_written_otherwise_is_noted() {
    // Number 6: these read as nought.
    for odd in ["-0", "0.0", "0e0", "0E5", "1e-400", "-0.0", "null"] {
        let read = read_with_size(odd);
        assert!(read.size_oddly_written, "{odd:?}");
        assert_eq!(read.data_size_kb, 0.0, "{odd:?}");
    }
    // Number 46: the number one, written as nought, a point, 99,999
    // noughts, a one and an exponent of 100,000, is read as nought.
    let one_as_nought = format!("0.{}1e100000", "0".repeat(99_999));
    let read = read_with_size(&one_as_nought);
    assert_eq!(read.data_size_kb, 0.0);
    assert!(read.size_oddly_written);
    // Number 47 is about whole numbers of thousands of digits. Any such
    // number is noted, whatever it is read as.
    let long = format!("92{}e-5000", "0".repeat(4_998));
    assert!(read_with_size(&long).size_oddly_written);
}

#[test]
fn a_size_once_noted_stays_noted_however_often_the_field_is_given() {
    let twice = |first: &str, second: &str| {
        let message = format!("{{\"data_size_kb\":{first},\"data_size_kb\":{second}}}");
        decode_transfer_from_peer(message.as_bytes()).expect("the message is read")
    };
    assert!(twice("0.0", "0").size_oddly_written);
    assert!(twice("0", "-0").size_oddly_written);
    assert!(!twice("0", "0").size_oddly_written);
}

// ---------------------------------------------------------------------------
// The rule about sizes, from its height
// ---------------------------------------------------------------------------

// The development network was begun afresh in December 2026 with Rust nodes
// alone, and names height 1 for every rule a network switches on at a
// height but shared addresses, which it takes from block 4,000: each block
// it ever has follows them.
#[test]
fn the_development_network_names_height_one_for_both_rules() {
    let network = Network::devnet();
    assert_eq!(network.plain_sizes_from, Some(1));
    assert_eq!(network.published_randomx_from, Some(1));
    assert!(!network.sizes_must_be_plain_at(0));
    assert!(!network.randomx_is_published_at(0));
    for height in [1, 2, 1_000_000, i64::MAX] {
        assert!(network.sizes_must_be_plain_at(height));
        assert!(network.randomx_is_published_at(height));
    }
    // In everything else it is the network the Go program ran.
    let as_go = Network::devnet_as_go();
    let as_go_again = as_go.clone();
    assert_eq!(
        Network {
            plain_sizes_from: None,
            published_randomx_from: None,
            transactions_root_from: None,
            shared_addresses_from: None,
            ..network
        },
        as_go
    );
    assert_eq!(Network::named("devnet"), Ok(Network::devnet()));
    assert_eq!(Network::named_as_go("devnet"), Ok(as_go_again));
}

// The two development networks begin with the same first block and part at
// the block after it: a block mined on one is no block of the other. So a
// Go node, or a release from before the network was begun afresh, takes
// nothing the new network mines, and the other way about.
#[test]
fn a_block_of_the_new_development_network_is_none_of_the_go_programs_and_the_other_way() {
    let released = Network::devnet();
    let mut new = start_test_chain_with("devnet", |network| {
        network.plain_sizes_from = released.plain_sizes_from;
        network.published_randomx_from = released.published_randomx_from;
        network.transactions_root_from = released.transactions_root_from;
    });
    let mut as_go = start_test_chain_with("devnet", |_| {});
    assert_eq!(as_go.network().transactions_root_from, None, "set-up");
    assert_eq!(new.tip().hash, as_go.tip().hash, "the first block");

    let timestamp = new.network().genesis_timestamp + 145;
    let theirs = as_go.extend_test_chain(timestamp, &test_address("early"), &[]);
    let ours = new.extend_test_chain(timestamp, &test_address("early"), &[]);
    assert_eq!((ours.height, theirs.height), (1, 1));
    assert_ne!(ours.hash, theirs.hash);

    // Each is a sound block where it was mined; taken off, the other
    // network's block is not let on in its place.
    new.roll_back_to(0);
    as_go.roll_back_to(0);
    assert_ne!(new.judge(&theirs), Verdict::Sound);
    assert_ne!(as_go.judge(&ours), Verdict::Sound);
    assert_eq!(new.judge(&ours), Verdict::Sound);
    assert_eq!(as_go.judge(&theirs), Verdict::Sound);
}

// The development network as the Go program ran it, and the CVN Testnet
// as the Go program has it.
#[test]
fn no_network_the_go_program_knows_names_a_height_for_either_rule() {
    for network in [Network::devnet_as_go(), Network::cvn_testnet_as_go()] {
        assert_eq!(network.plain_sizes_from, None, "{}", network.name);
        assert_eq!(network.published_randomx_from, None, "{}", network.name);
        for height in [0, 1, 1_000_000, i64::MAX] {
            assert!(!network.sizes_must_be_plain_at(height));
            assert!(!network.randomx_is_published_at(height));
        }
    }
}

// The CVN Testnet, which has not started, wants a size written plainly
// from its first block (14 December 2026, with shared addresses: see
// `shared_addresses.rs`), and works out its proofs with the published
// RandomX from its first block too (15 December 2026: the third round of
// outside review, part R13, found that the RandomX the Go program made
// can leave a key nobody can make programs for, which stops a chain for
// good, and that it shuts outside miners out for a day on some keys; and
// the Testnet is held to the Go program's blocks by nothing any more).
#[test]
fn the_test_network_names_its_first_block_for_plain_sizes_and_for_the_published_randomx() {
    let network = Network::cvn_testnet();
    assert_eq!(network.plain_sizes_from, Some(1));
    assert_eq!(network.published_randomx_from, Some(1));
    assert!(!network.sizes_must_be_plain_at(0));
    assert!(!network.randomx_is_published_at(0));
    for height in [1, 2, 1_000_000, i64::MAX] {
        assert!(network.sizes_must_be_plain_at(height));
        assert!(network.randomx_is_published_at(height));
    }
    // Every rule the development network has been run with, the test
    // network has: nothing is first tried on the network that counts.
    let devnet = Network::devnet();
    assert_eq!(network.plain_sizes_from, devnet.plain_sizes_from);
    assert_eq!(
        network.published_randomx_from,
        devnet.published_randomx_from
    );
    assert_eq!(
        network.transactions_root_from,
        devnet.transactions_root_from
    );
}

#[test]
fn a_block_is_refused_for_a_size_oddly_written_only_from_the_height_named() {
    let odd = Transaction {
        id: "an odd one".to_string(),
        size_oddly_written: true,
        ..Transaction::default()
    };
    let mut block = Block {
        height: 10,
        ..Block::default()
    };
    block.transactions.push(odd.clone());
    let judged = |from: Option<i64>| {
        let network = Network {
            plain_sizes_from: from,
            ..Network::devnet_as_go()
        };
        validate_block_transactions(&network, &block, &|_| None, 0).map(|_| ())
    };
    let for_its_size = Err(BlockRuleError::SizeOddlyWritten("an odd one".to_string()));
    assert_eq!(judged(Some(10)), for_its_size);
    assert_eq!(judged(Some(0)), for_its_size);
    // Before the height, and with no height named, the block is refused
    // for whatever else is wrong with it (this one has no proper reward),
    // and not for the size.
    for from in [None, Some(11), Some(i64::MAX)] {
        let refused = judged(from).expect_err("the block has no proper reward");
        assert!(
            !matches!(refused, BlockRuleError::SizeOddlyWritten(_)),
            "{from:?}: {refused}"
        );
    }

    // A transfer that waits is asked about the block it would go in.
    let network = Network {
        plain_sizes_from: Some(10),
        ..Network::devnet_as_go()
    };
    assert!(size_is_refused_at(&network, 10, &odd));
    assert!(!size_is_refused_at(&network, 9, &odd));
    assert!(!size_is_refused_at(&network, 10, &Transaction::default()));
    assert!(!size_is_refused_at(&Network::devnet_as_go(), 10, &odd));
}

#[test]
fn on_a_chain_a_sound_block_with_a_size_oddly_written_is_taken_below_the_height_and_not_from_it() {
    let mut chain = start_test_chain_with("devnet", |network| {
        network.plain_sizes_from = Some(2);
    });
    let miner = test_address("miner");
    let mut date = chain.network().genesis_timestamp + 100;

    // Block 1: below the height. However its reward's size was written,
    // it is sound, as in the Go program.
    let mut first = chain.mine_test_block(date, &miner, &[], 0);
    assert_eq!(first.height, 1);
    first.transactions.as_mut_slice()[0].size_oddly_written = true;
    chain.now = date;
    assert_eq!(chain.judge(&first), Verdict::Sound);
    assert!(chain.store(first));

    // Block 2: at the height. The same block is sound as a node writes
    // it, and breaks a rule if its reward's size came written otherwise.
    date += 100;
    let second = chain.mine_test_block(date, &miner, &[], 0);
    assert_eq!(second.height, 2);
    chain.now = date;
    let mut oddly = second.clone();
    oddly.transactions.as_mut_slice()[0].size_oddly_written = true;
    assert_eq!(chain.judge(&oddly), Verdict::BreaksARule);
    assert_eq!(chain.judge(&second), Verdict::Sound);
    assert!(chain.store(second));
}

/// A block as it is read from the bytes a node sends, with the reward's
/// size written as `size` in place of the `0` the node wrote.
fn read_with_the_rewards_size_written(block: &Block, network: &Network, size: &str) -> Block {
    let written = block.to_json();
    let as_a_node_writes_it = "\"data_size_kb\":0,";
    assert_eq!(
        written.matches(as_a_node_writes_it).count(),
        1,
        "set-up: the block holds its reward alone, with its size written 0: {written}"
    );
    let changed = written.replace(as_a_node_writes_it, &format!("\"data_size_kb\":{size},"));
    decode_block_from_peer(changed.as_bytes(), network).expect("the block is read")
}

// The two tests above put the note on by hand. Here it comes from the
// reader, as it does in a node: a sound block of the test chain is written
// as a node sends it (`Block::to_json`), the size of its reward is changed
// in those bytes, and the block is read back as one another node sent
// (`decode_block_from_peer`). Nothing else in the bytes differs, and
// neither the block's identifier nor the reward's covers the size.
#[test]
fn a_block_read_from_bytes_with_a_size_oddly_written_is_sound_below_the_height_and_not_from_it() {
    for odd in ["0.0", "-0"] {
        let mut chain = start_test_chain_with("devnet", |network| {
            network.plain_sizes_from = Some(2);
        });
        let network = chain.network().clone();
        let miner = test_address("miner");
        let mut date = network.genesis_timestamp + 100;

        // Block 1: below the height.
        let first = chain.mine_test_block(date, &miner, &[], 0);
        assert_eq!(first.height, 1);
        chain.now = date;
        let as_written = read_with_the_rewards_size_written(&first, &network, "0");
        assert_eq!(as_written, first, "{odd}: the bytes as they were written");
        assert!(!as_written.transactions[0].size_oddly_written);
        let oddly = read_with_the_rewards_size_written(&first, &network, odd);
        assert!(oddly.transactions[0].size_oddly_written, "{odd}");
        assert_eq!(oddly.transactions[0].data_size_kb, 0.0, "{odd}");
        assert_eq!(oddly.hash, first.hash, "{odd}");
        // Sound however the size was written, as in the Go program.
        assert_eq!(chain.judge(&as_written), Verdict::Sound, "{odd}");
        assert_eq!(chain.judge(&oddly), Verdict::Sound, "{odd}");
        assert!(chain.store(oddly), "{odd}: block 1 is stored");

        // Block 2: at the height.
        date += 100;
        let second = chain.mine_test_block(date, &miner, &[], 0);
        assert_eq!(second.height, 2);
        chain.now = date;
        let as_written = read_with_the_rewards_size_written(&second, &network, "0");
        assert_eq!(as_written, second, "{odd}: the bytes as they were written");
        let oddly = read_with_the_rewards_size_written(&second, &network, odd);
        assert!(oddly.transactions[0].size_oddly_written, "{odd}");
        // The very same block, but for how one size is written.
        let mut but_for_the_note = oddly.clone();
        but_for_the_note.transactions.as_mut_slice()[0].size_oddly_written = false;
        but_for_the_note.transactions.as_mut_slice()[0].data_size_kb = 0.0;
        assert_eq!(but_for_the_note, second, "{odd}");
        assert_eq!(chain.judge(&oddly), Verdict::BreaksARule, "{odd}");
        assert_eq!(
            validate_block_transactions(&network, &oddly, &|_| None, 0).map(|_| ()),
            Err(BlockRuleError::SizeOddlyWritten(
                oddly.transactions[0].id.clone()
            )),
            "{odd}"
        );
        assert!(!chain.store(oddly), "{odd}: block 2 was stored");
        assert_eq!(chain.judge(&as_written), Verdict::Sound, "{odd}");
        assert!(chain.store(as_written), "{odd}: block 2 is stored");
    }
}

// The second outside review (part 1, section 8) took the rule from every
// transfer of a block but the first, and no test noticed: every test above
// puts the note on the reward. Here it is on a transfer after it.
#[test]
fn a_block_is_refused_for_a_size_oddly_written_wherever_in_it_the_transfer_stands() {
    let network = Network {
        plain_sizes_from: Some(10),
        ..Network::devnet_as_go()
    };
    for place in [1usize, 2, 5] {
        let mut block = Block {
            height: 10,
            ..Block::default()
        };
        for number in 0..=5 {
            block.transactions.push(Transaction {
                id: format!("transfer {number}"),
                size_oddly_written: number == place,
                ..Transaction::default()
            });
        }
        assert_eq!(
            validate_block_transactions(&network, &block, &|_| None, 0).map(|_| ()),
            Err(BlockRuleError::SizeOddlyWritten(format!(
                "transfer {place}"
            ))),
            "place {place}"
        );
        // Below the height it is refused for something else.
        block.height = 9;
        let refused = validate_block_transactions(&network, &block, &|_| None, 0)
            .map(|_| ())
            .expect_err("the block has no proper reward");
        assert!(
            !matches!(refused, BlockRuleError::SizeOddlyWritten(_)),
            "place {place}: {refused}"
        );
    }
}

// The same review took the note off every block read from a reply of
// blocks (`decode_block_batch_from_peer`), which is how a node that is
// catching up reads them, and no test noticed.
#[test]
fn a_block_read_from_a_reply_of_blocks_keeps_the_note_of_a_size_oddly_written() {
    let mut chain = start_test_chain_with("devnet", |network| {
        network.plain_sizes_from = Some(2);
    });
    let miner = test_address("miner");
    let mut date = chain.network().genesis_timestamp + 100;
    let first = chain.mine_test_block(date, &miner, &[], 0);
    chain.now = date;
    assert!(chain.store(first.clone()));
    date += 100;
    let second = chain.mine_test_block(date, &miner, &[], 0);
    chain.now = date;

    let written = format!("[{},{}]", first.to_json(), second.to_json());
    let as_a_node_writes_it = "\"data_size_kb\":0,";
    assert_eq!(written.matches(as_a_node_writes_it).count(), 2, "{written}");
    let read = decode_block_batch_from_peer(written.as_bytes()).expect("the blocks are read");
    assert_eq!(read, vec![first.clone(), second.clone()]);
    assert_eq!(chain.judge(&read[1]), Verdict::Sound);

    for odd in ["0.0", "-0"] {
        let changed = written.replace(as_a_node_writes_it, &format!("\"data_size_kb\":{odd},"));
        let read = decode_block_batch_from_peer(changed.as_bytes()).expect("the blocks are read");
        assert_eq!(read.len(), 2);
        for block in &read {
            assert!(block.transactions[0].size_oddly_written, "{odd}");
            assert_eq!(block.transactions[0].data_size_kb, 0.0, "{odd}");
        }
        assert_eq!(read[1].hash, second.hash, "{odd}");
        // At the height the network names, the block is not taken.
        assert_eq!(chain.judge(&read[1]), Verdict::BreaksARule, "{odd}");
    }
}

// ---------------------------------------------------------------------------
// The way a key's programs are made, from its height
// ---------------------------------------------------------------------------

/// An engine whose two hashes differ: the Go program's way has all the
/// work there can be, published RandomX's way has none.
struct TwoHashes;

impl RandomX for TwoHashes {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0x00; 32])
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0xff; 32])
    }
}

/// An engine that makes no programs, and so says its one hash once.
struct OneHash;

impl RandomX for OneHash {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0x00; 32])
    }
}

#[test]
fn a_proof_is_worked_out_the_published_way_only_from_the_height_named() {
    let key = "ab".repeat(32);
    let block = Block {
        height: 7,
        difficulty: 5000,
        nonce: 1,
        ..Block::default()
    };
    let proof = |from: Option<i64>, engine: &dyn RandomX| {
        let network = Network {
            published_randomx_from: from,
            ..Network::devnet_as_go()
        };
        judge_proof(&network, &block, 5000, &key, engine)
    };
    // No height named, or a later one: the Go program's way.
    for from in [None, Some(8), Some(i64::MAX)] {
        let judged = proof(from, &TwoHashes);
        assert!(judged.valid && judged.checked, "{from:?}");
    }
    // From the height: published RandomX's way.
    for from in [Some(7), Some(1), Some(0)] {
        let judged = proof(from, &TwoHashes);
        assert!(!judged.valid && judged.checked, "{from:?}");
    }
    // An engine with one hash gives it either way.
    assert!(proof(Some(7), &OneHash).valid);
    assert!(proof(None, &OneHash).valid);

    let network = Network {
        published_randomx_from: Some(7),
        ..Network::devnet_as_go()
    };
    let work = |height| checked_work_value_at(&network, height, &TwoHashes, b"a key", b"a blob");
    assert_eq!(work(6), Some("00".repeat(32)));
    assert_eq!(work(7), Some("ff".repeat(32)));
    assert_eq!(
        network.randomx_hash(&TwoHashes, 8, b"a key", b"a blob"),
        Some([0xff; 32])
    );
    assert_eq!(
        network.randomx_hash(&TwoHashes, 6, b"a key", b"a blob"),
        Some([0x00; 32])
    );
    // An empty key or input is given no answer, as before.
    assert_eq!(
        checked_work_value_at(&network, 7, &TwoHashes, b"", b"a blob"),
        None
    );
    assert_eq!(
        checked_work_value_at(&network, 7, &TwoHashes, b"a key", b""),
        None
    );
}

/// An engine whose two hashes differ the other way about: published
/// RandomX's way has all the work there can be, the Go program's has none.
struct OnlyThePublishedWayHasTheWork;

impl RandomX for OnlyThePublishedWayHasTheWork {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0xff; 32])
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        Some([0x00; 32])
    }
}

// The second outside review (part 1, section 8) had the check made of a
// block of another branch, and of a block a miner hands in, always ask the
// Go program's way, and no test noticed.
#[test]
fn a_block_of_another_branch_has_its_proof_checked_the_way_its_height_names() {
    let mut chain = start_test_chain_with("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 1,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 0,
            start_difficulty: 0,
        }];
        network.published_randomx_from = Some(1);
    });
    chain.use_engine(Box::new(OnlyThePublishedWayHasTheWork));
    let first = chain.tip();
    let date = chain.network().genesis_timestamp + 100;
    let block = chain.mine_test_block(date, &test_address("miner"), &[], 0);
    chain.now = date;
    assert_eq!(block.height, 1);
    assert!(chain.proof_valid(&block));
    assert!(chain.candidate_block_proof_valid(&block));
    let served = std::slice::from_ref(&block);
    let (work, beats) = chain.measure_candidate_branch(served, 0, &first.hash, 1, 0);
    assert!(work > 0 && beats, "the branch's work: {work}");

    // With an engine whose work is all the Go program's way, the block has
    // no proof.
    chain.use_engine(Box::new(TwoHashes));
    assert!(!chain.proof_valid(&block));
    assert!(!chain.candidate_block_proof_valid(&block));
    assert_eq!(
        chain.measure_candidate_branch(served, 0, &first.hash, 1, 0),
        (0, false)
    );
}

// ---------------------------------------------------------------------------
// Several hashes at once: the default `hash_each`
// ---------------------------------------------------------------------------

/// An engine whose two ways give hashes that tell the way, the key and the
/// input, and that cannot hash an input that begins with `!`.
struct ByHand;

impl RandomX for ByHand {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if input.first() == Some(&b'!') {
            return None;
        }
        Some(by_hand(0x01, key, input))
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        if input.first() == Some(&b'!') {
            return None;
        }
        Some(by_hand(0x02, key, input))
    }
}

fn by_hand(way: u8, key: &[u8], input: &[u8]) -> [u8; 32] {
    let mut hash = [way; 32];
    hash[1] = key.len() as u8;
    hash[2] = input.len() as u8;
    hash[3] = input.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    hash
}

#[test]
fn hash_each_gives_what_hash_gives_for_each_input_in_their_order() {
    let inputs: [&[u8]; 4] = [b"first", b"", b"third one", b"first"];
    let each = ByHand.hash_each(false, b"key", &inputs).expect("hashes");
    let alone: Vec<[u8; 32]> = inputs
        .iter()
        .map(|input| ByHand.hash(b"key", input).unwrap())
        .collect();
    assert_eq!(each, alone);
    assert_eq!(each[0], each[3], "the same input, the same hash");
    assert_ne!(each[0], each[1]);
}

#[test]
fn hash_each_goes_to_hash_published_when_published_and_to_hash_when_not() {
    let inputs: [&[u8]; 2] = [b"one", b"two"];
    let plain = ByHand.hash_each(false, b"key", &inputs).unwrap();
    let published = ByHand.hash_each(true, b"key", &inputs).unwrap();
    assert_eq!(
        plain,
        vec![by_hand(0x01, b"key", b"one"), by_hand(0x01, b"key", b"two")]
    );
    assert_eq!(
        published,
        vec![by_hand(0x02, b"key", b"one"), by_hand(0x02, b"key", b"two")]
    );
}

#[test]
fn hash_each_gives_nothing_when_any_input_cannot_be_hashed() {
    for published in [false, true] {
        for inputs in [
            vec![b"!bad".as_slice()],
            vec![b"good".as_slice(), b"!bad".as_slice(), b"good".as_slice()],
            vec![
                b"good".as_slice(),
                b"also good".as_slice(),
                b"!bad".as_slice(),
            ],
        ] {
            assert_eq!(
                ByHand.hash_each(published, b"key", &inputs),
                None,
                "published={published}, {} inputs",
                inputs.len()
            );
        }
    }
}

#[test]
fn hash_each_of_no_inputs_is_an_empty_list_not_nothing() {
    for published in [false, true] {
        assert_eq!(ByHand.hash_each(published, b"key", &[]), Some(Vec::new()));
    }
}

/// An engine with only `hash`, as most are: `hash_published` gives the same
/// and so does `hash_each` for either way.
#[test]
fn hash_each_of_an_engine_with_one_hash_gives_it_for_either_way() {
    let inputs: [&[u8]; 2] = [b"a", b"b"];
    assert_eq!(
        OneHash.hash_each(true, b"k", &inputs),
        Some(vec![[0x00; 32], [0x00; 32]])
    );
    assert_eq!(
        OneHash.hash_each(false, b"k", &inputs),
        Some(vec![[0x00; 32], [0x00; 32]])
    );
}
