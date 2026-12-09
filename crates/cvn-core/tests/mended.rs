//! Odd things the Go program does that the Rust program no longer does.
//!
//! `PARITY.md` lists, under "Odd things the Go program does", what the port
//! kept on purpose. Some of it has since been mended in the Rust program
//! alone, on Nikola's word. None of it changes which blocks or transfers a
//! node with a sound file takes. Each test here was worked out by hand and
//! fails without its mend; each names the number the mend has in
//! `PARITY.md`. The tests that replay the Go program's answers say, at the
//! one step where the two programs now differ, what the Go program answered.
//!
//! The mends that show only on a damaged file (numbers 27 and 28, and the
//! unreadable half of number 24) are held by the tests of `cvn-store`.

mod common;

use common::{
    NoRandomX, TestChain, generate_key_pair, mined, start_test_chain, sum_block_work, test_address,
};
use cvn_core::amount::{AmountError, parse_cvn};
use cvn_core::block::{block_hash, block_work};
use cvn_core::chain::{StoreError, Verdict, no_chain_could_hold};
use cvn_core::signature::{sign, verify_signature};
use cvn_core::wire::Block;

// ---------------------------------------------------------------------------
// Number 9: a point alone is not an amount
// ---------------------------------------------------------------------------

#[test]
fn a_point_with_no_digit_on_either_side_is_not_an_amount() {
    // Go: `ParseCVN(".")` is nought, with no error.
    for typed in [".", " . ", "\t."] {
        assert_eq!(
            parse_cvn(typed),
            Err(AmountError::NotANumber(".".to_string())),
            "{typed:?}"
        );
    }
    // A point with a digit on one side is read as it always was.
    assert_eq!(parse_cvn(".5"), Ok(50_000_000));
    assert_eq!(parse_cvn("5."), Ok(500_000_000));
    assert_eq!(parse_cvn("0."), Ok(0));
    assert_eq!(parse_cvn(".0"), Ok(0));
    assert_eq!(parse_cvn("0.0"), Ok(0));
    // Nothing at all was never an amount, and is still told apart.
    assert_eq!(parse_cvn(""), Err(AmountError::Missing));
}

// ---------------------------------------------------------------------------
// Number 11: the signature check takes one form of a key and a number
// ---------------------------------------------------------------------------

#[test]
fn the_signature_check_takes_only_the_form_the_transfer_format_takes() {
    let key = generate_key_pair();
    let message = "a message to sign";
    let (r, s) = sign(&key.private_key, message).expect("a test key signs");
    assert!(
        verify_signature(&key.public_key, message, &r, &s),
        "set-up: the signature as it was made"
    );
    let (x, y) = key.public_key.split_at(64);
    let capitals = |text: &str| text.to_ascii_uppercase();
    assert_ne!(capitals(&r), r, "set-up: the first number has a letter");
    assert_ne!(capitals(&s), s, "set-up: the second number has a letter");
    assert_ne!(capitals(x), x, "set-up: the key has a letter");

    // Each of these is the same key and the same two numbers, written
    // another way. Go: `VerifyTransactionSignature` takes every one of them.
    let odd_forms: [(&str, String, String, String); 9] = [
        (
            "the first number in capital letters",
            key.public_key.clone(),
            capitals(&r),
            s.clone(),
        ),
        (
            "the second number in capital letters",
            key.public_key.clone(),
            r.clone(),
            capitals(&s),
        ),
        (
            "the key in capital letters",
            capitals(&key.public_key),
            r.clone(),
            s.clone(),
        ),
        (
            "a plus sign before the first number",
            key.public_key.clone(),
            format!("+{r}"),
            s.clone(),
        ),
        (
            "a plus sign before the second number",
            key.public_key.clone(),
            r.clone(),
            format!("+{s}"),
        ),
        (
            "noughts before the first number",
            key.public_key.clone(),
            format!("00{r}"),
            s.clone(),
        ),
        (
            "noughts before the second number",
            key.public_key.clone(),
            r.clone(),
            format!("00{s}"),
        ),
        (
            "a key of 130 digits, with two noughts before its second number",
            format!("{x}00{y}"),
            r.clone(),
            s.clone(),
        ),
        (
            "a key of 129 digits, with a plus sign before its second number",
            format!("{x}+{y}"),
            r.clone(),
            s.clone(),
        ),
    ];
    for (what, public_key, r, s) in &odd_forms {
        assert!(
            !verify_signature(public_key, message, r, s),
            "{what}: the check took it"
        );
    }
    // The mirror image of a signature is another signature, in the one
    // form. The check still takes it; the transfer format refuses it.
    let mirror = {
        let order = cvn_core::signature::curve_order();
        let s = num_bigint::BigUint::parse_bytes(s.as_bytes(), 16).expect("hex");
        format!("{:064x}", order - s)
    };
    assert!(verify_signature(&key.public_key, message, &r, &mirror));
}

// ---------------------------------------------------------------------------
// Number 20: the store holds a block to its date and its difficulty
// ---------------------------------------------------------------------------

/// A chain of three blocks, 45 seconds apart, and the date of the third.
fn three_blocks() -> (TestChain, i64) {
    let mut chain = start_test_chain("devnet");
    let mut timestamp = chain.network().genesis_timestamp + 100;
    for _ in 0..3 {
        timestamp += 45;
        chain.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    (chain, timestamp)
}

/// The same block claiming twice the difficulty, with that work done.
fn claiming_twice_the_difficulty(chain: &TestChain, block: &Block) -> Block {
    let mut harder = block.clone();
    harder.difficulty = block.difficulty * 2;
    let harder = mined(chain.network(), harder);
    assert!(chain.proof_valid(&harder), "set-up: the work was done");
    harder
}

#[test]
fn the_store_refuses_a_block_that_claims_more_difficulty_than_the_rule_gives() {
    let (mut chain, timestamp) = three_blocks();
    let newest = chain.tip();
    let total_before = chain.chain.total_work();

    // On the newest block. The right block for the place is sound; the same
    // block claiming twice the difficulty has done twice the work.
    let right = chain.mine_test_block(timestamp + 45, &test_address("miner"), &[], 0);
    assert_eq!(chain.judge(&right), Verdict::Sound, "set-up");
    let harder = claiming_twice_the_difficulty(&chain, &right);
    assert_eq!(chain.judge(&harder), Verdict::BreaksARule);
    // Go: `SaveBlockToStorageInternal` stores it.
    assert_eq!(
        chain.chain.store(harder.clone(), &NoRandomX),
        Err(StoreError::WrongDifficulty {
            height: 4,
            claimed: right.difficulty * 2,
            expected: right.difficulty,
        })
    );
    assert_eq!(chain.tip(), newest, "the chain changed");

    // In the newest block's own place, on the same parent and with the same
    // date. It has more work than the newest block, which is what the store
    // of the Go program goes by.
    chain.roll_back_to(2);
    let rival = chain.mine_test_block(newest.timestamp, &test_address("rival"), &[], 0);
    assert!(chain.store(newest.clone()), "set-up: block 3 is put back");
    assert_eq!(rival.difficulty, newest.difficulty, "set-up");
    let harder_rival = claiming_twice_the_difficulty(&chain, &rival);
    assert!(
        block_work(&harder_rival) > block_work(&newest),
        "set-up: the rival claims more work than the newest block"
    );
    assert_eq!(chain.judge(&harder_rival), Verdict::BreaksARule);
    assert_eq!(
        chain.chain.store(harder_rival, &NoRandomX),
        Err(StoreError::WrongDifficulty {
            height: 3,
            claimed: newest.difficulty * 2,
            expected: newest.difficulty,
        })
    );
    assert_eq!(chain.tip(), newest, "the chain changed");
    assert_eq!(chain.chain.total_work(), total_before);

    // The chain goes on from the block it kept: a block that stands on the
    // refused one has no place, and the right block is stored.
    let on_the_refused = {
        let mut block = right.clone();
        block.height = 5;
        block.prev_hash = harder.hash.clone();
        mined(chain.network(), block)
    };
    assert_eq!(chain.judge(&on_the_refused), Verdict::NotJudged);
    assert!(!chain.store(on_the_refused));
    assert!(chain.store(right.clone()), "the right block was refused");
    assert_eq!(chain.tip(), right);
}

#[test]
fn the_store_refuses_a_block_that_is_not_dated_after_its_parent() {
    let (mut chain, timestamp) = three_blocks();
    let newest = chain.tip();
    // Each block claims the difficulty the rule gives for its own date, and
    // has done that work. Only the date is wrong.
    for (what, date) in [
        ("dated as its parent is", timestamp),
        ("dated before its parent", timestamp - 1),
    ] {
        let block = chain.mine_test_block(date, &test_address("miner"), &[], 0);
        assert_eq!(chain.judge(&block), Verdict::BreaksARule, "{what}");
        // Go: `SaveBlockToStorageInternal` stores it.
        assert_eq!(
            chain.chain.store(block, &NoRandomX),
            Err(StoreError::NotDatedAfterParent(4)),
            "{what}"
        );
        assert_eq!(chain.tip(), newest, "{what}: the chain changed");
    }
    // One second after its parent is after its parent.
    let block = chain.mine_test_block(timestamp + 1, &test_address("miner"), &[], 0);
    assert_eq!(chain.judge(&block), Verdict::Sound);
    assert!(chain.store(block));
}

// ---------------------------------------------------------------------------
// Number 24: a branch is measured only from a block this node holds
// ---------------------------------------------------------------------------

#[test]
fn a_branch_measured_from_a_block_the_chain_does_not_hold_proves_nothing() {
    let (mut chain, timestamp) = three_blocks();
    let shared = chain.tip();
    // Another node's blocks 4, 5 and 6, on block 3.
    let mut date = timestamp;
    for _ in 0..3 {
        date += 45;
        chain.extend_test_chain(date, &test_address("theirs"), &[]);
    }
    let theirs = chain.roll_back_to(3);
    assert_eq!(theirs.len(), 3, "set-up");
    // This node's own block 4.
    let ours = chain.extend_test_chain(timestamp + 50, &test_address("ours"), &[]);
    assert_ne!(ours.hash, theirs[0].hash, "set-up");
    let all = u128::MAX;

    // An honest caller names the block both chains hold, and every block of
    // the branch is counted, as before.
    assert_eq!(
        chain.measure_candidate_branch(&theirs, 3, &shared.hash, 6, all),
        (sum_block_work(&theirs), false)
    );
    assert_eq!(
        chain.measure_candidate_branch(&theirs, 3, &shared.hash, 6, 0),
        (block_work(&theirs[0]), true)
    );

    // A caller that says their block 4 is shared, where this chain holds
    // another block 4. Go: `measureCandidateBranch` counts blocks 5 and 6.
    assert_eq!(
        chain.measure_candidate_branch(&theirs[1..], 4, &theirs[0].hash, 6, all),
        (0, false)
    );
    assert_eq!(
        chain.measure_candidate_branch(&theirs[1..], 4, &theirs[0].hash, 6, 0),
        (0, false)
    );
    // A caller that names a height this chain does not reach.
    assert_eq!(
        chain.measure_candidate_branch(&theirs[2..], 5, &theirs[1].hash, 6, 0),
        (0, false)
    );
    // A caller that names no block at all, and serves a block that names no
    // parent and has done its work.
    let orphan = {
        let mut block = theirs[0].clone();
        block.prev_hash = String::new();
        mined(chain.network(), block)
    };
    assert_eq!(
        chain.measure_candidate_branch(&[orphan], 3, "", 4, 0),
        (0, false)
    );
}

// ---------------------------------------------------------------------------
// Number 115: a branch's work is not counted from a block no chain could hold
// ---------------------------------------------------------------------------

/// Their blocks 4, 5 and 6 on block 3, this node's own block 4 put back in
/// their place, and the block both chains hold.
fn their_branch_of_three() -> (TestChain, Vec<Block>, Block) {
    let (mut chain, timestamp) = three_blocks();
    let shared = chain.tip();
    let mut date = timestamp;
    for _ in 0..3 {
        date += 45;
        chain.extend_test_chain(date, &test_address("theirs"), &[]);
    }
    let theirs = chain.roll_back_to(3);
    assert_eq!(theirs.len(), 3, "set-up");
    chain.extend_test_chain(timestamp + 50, &test_address("ours"), &[]);
    (chain, theirs, shared)
}

/// What is changed in a copy of a block, in words, and the changing of it.
type Change = (&'static str, fn(&mut Block));

#[test]
fn a_copy_changed_where_its_identifier_does_not_look_adds_nothing_to_a_branch() {
    let (chain, theirs, shared) = their_branch_of_three();
    let all = u128::MAX;
    assert_eq!(
        chain.measure_candidate_branch(&theirs, 3, &shared.hash, 6, all),
        (sum_block_work(&theirs), false),
        "set-up: the branch as it was mined is counted whole"
    );

    // Each of these is block 5 with something changed that its identifier
    // does not cover. The identifier and the proof of work are still those
    // of the block as it was mined, and no node stores the copy.
    let changes: [Change; 4] = [
        ("the reward carries extra bytes", |block| {
            block.transactions.as_mut_slice()[0].extra = vec![b'A'; 16].into();
        }),
        ("the reward states a size", |block| {
            block.transactions.as_mut_slice()[0].data_size_kb = 1.0;
        }),
        ("the reward states another version", |block| {
            block.transactions.as_mut_slice()[0].version = 2;
        }),
        ("the header carries text", |block| {
            block.guard_matrix = "text".to_string();
        }),
    ];
    let mut outside_the_identifier = Vec::new();
    for (what, change) in changes {
        let mut copy = theirs[1].clone();
        change(&mut copy);
        if block_hash(chain.network(), &copy) == theirs[1].hash {
            outside_the_identifier.push(what);
        }
        let served = [theirs[0].clone(), copy.clone(), theirs[2].clone()];
        // Go: `measureCandidateBranch` counts the copy's work, and the
        // work of block 6 on top of it.
        assert_eq!(
            chain.measure_candidate_branch(&served, 3, &shared.hash, 6, all),
            (block_work(&theirs[0]), false),
            "{what}: the copy's work was counted"
        );
        // Told to beat the work of blocks 4 and 5 less one, the branch as
        // mined does it, and the branch with the copy in it does not.
        let nearly_two = block_work(&theirs[0]) + block_work(&theirs[1]) - 1;
        assert!(
            chain
                .measure_candidate_branch(&theirs, 3, &shared.hash, 6, nearly_two)
                .1,
            "{what}: set-up"
        );
        assert!(
            !chain
                .measure_candidate_branch(&served, 3, &shared.hash, 6, nearly_two)
                .1,
            "{what}: the branch won with the copy's work"
        );
    }
    println!("outside the identifier: {outside_the_identifier:?}");
    assert!(
        outside_the_identifier.contains(&"the reward carries extra bytes")
            && outside_the_identifier.contains(&"the reward states a size"),
        "set-up: {outside_the_identifier:?}"
    );
}

#[test]
fn what_no_parent_could_take_is_what_the_rules_refuse_whatever_stands_below() {
    let (mut chain, theirs, _) = their_branch_of_three();
    let network = chain.network().clone();
    // The blocks as they were mined could be stored, and are.
    for block in &theirs {
        assert!(!no_chain_could_hold(&network, block), "as mined");
    }
    chain.restore(3, &theirs);
    assert_eq!(
        chain.tip().hash,
        theirs[2].hash,
        "set-up: the branch is stored"
    );

    let mut extra = theirs[1].clone();
    extra.transactions.as_mut_slice()[0].extra = vec![b'A'; 16].into();
    assert_eq!(extra.hash, block_hash(&network, &extra), "set-up");
    assert!(no_chain_could_hold(&network, &extra));

    let mut none = theirs[1].clone();
    none.transactions = Vec::new().into();
    assert!(no_chain_could_hold(&network, &none));

    // A size written oddly is refused from the height a network names, and
    // nowhere else.
    let mut odd = theirs[1].clone();
    odd.transactions.as_mut_slice()[0].size_oddly_written = true;
    assert_eq!(odd.hash, block_hash(&network, &odd), "set-up");
    assert!(!no_chain_could_hold(&network, &odd), "no height is named");
    let mut named = network.clone();
    named.plain_sizes_from = Some(odd.height);
    assert!(no_chain_could_hold(&named, &odd), "at the height named");
    named.plain_sizes_from = Some(odd.height + 1);
    assert!(!no_chain_could_hold(&named, &odd), "below the height named");
}
