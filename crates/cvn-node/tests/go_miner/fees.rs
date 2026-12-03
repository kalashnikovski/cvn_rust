//! Go: fees_test.go (TestTheMinersOwnBlockClaimsEveryFee,
//! TestTheMinersOwnBlockWithFeesAndAVaultPayoutIsTaken,
//! TestADividedRewardPaysOutTheFeesToo,
//! TestAfterEmissionABlockPaysItsFeesAndNoMore).
//!
//! These four test what the miner writes into its own block. The other
//! tests of the file (the rule about fees, with no miner) are in
//! `cvn-core\tests\go_rewards\fees.rs`.
//!
//! What stands in for the Go helpers:
//!
//! - `buildBlockContents` reads the tip and the waiting transfers itself. The
//!   Rust `build_block_contents` is given them, as the built-in miner gives
//!   them (`built_in_miner.rs`): the transfers `transfers_for_block_on`
//!   chooses on the newest block, and the vault after it. `build` here does
//!   that.
//! - `mineTestBlockPaying` writes its own reward transaction around the
//!   outputs it is given, and `mine_paying` does the same (it is not the
//!   reward transaction the miner built that is mined, but one with its
//!   outputs, as in Go).
//! - `ValidateBlockSignatures` and `SaveBlockToStorageInternal` are
//!   `Keeper::judge` and `Keeper::store`, the second with the chain held still.
//! - The vault and the balances are read from the miner's copy of the chain
//!   (`Mined::shadow`), brought up to the node's first.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use cvn_core::amount::{Amount, format_units};
use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER};
use cvn_core::chain::Verdict;
use cvn_core::economics::{REWARD_PUBLIC_KEY_MARKER, REWARD_SIGNATURE_MARKER, TX_MAX_PER_BLOCK};
use cvn_core::json::GoList;
use cvn_core::network::Economics;
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_core::wire::{Block, Output, Transaction};
use cvn_node::miner::build_block_contents;

use crate::common::{TestKey, cvn, generate_key_pair, mined as mine_to_the_work, test_address};
use crate::node::{Mined, start_test_node_with};

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what these tests check.
const DATED: i64 = 1_794_614_500;

/// Reads the vault's balance after the newest block from its record, and
/// fails the test if the record cannot be read (Go: `vaultNow`).
fn vault_now(mined: &mut Mined) -> i64 {
    mined.follow();
    let tip = mined.tip();
    assert!(!tip.hash.is_empty(), "the newest block could not be read");
    mined
        .shadow
        .chain
        .vault_units_after(tip.height)
        .unwrap_or_else(|| {
            panic!(
                "the vault's record for block #{} could not be read",
                tip.height
            )
        })
}

fn balance_of(mined: &mut Mined, address: &str) -> i64 {
    mined.follow();
    mined.shadow.balance_of(address)
}

/// Whether a block passes the check a neighbour's block gets and is then
/// stored (Go: `accepted`).
fn accepted(mined: &Mined, block: &Block) -> bool {
    let keeper = &mined.node.keeper;
    keeper.judge(block) == Verdict::Sound && {
        let _still = keeper.hold_still();
        keeper.store(block)
    }
}

/// Fails unless the block is refused by the check and, separately, by
/// storing (Go: `refusedBothWays`).
fn refused_both_ways(mined: &Mined, block: &Block, what: &str) {
    let keeper = &mined.node.keeper;
    assert!(
        keeper.judge(block) != Verdict::Sound,
        "{what} passed the check"
    );
    let stored = {
        let _still = keeper.hold_still();
        keeper.store(block)
    };
    assert!(!stored, "{what} was stored");
}

/// A block that pays these outputs as its reward and holds these transfers,
/// mined to the work its difficulty asks (Go: `mineTestBlockPaying`).
fn mine_paying(
    mined: &mut Mined,
    timestamp: i64,
    miner: &str,
    outputs: GoList<Output>,
    transfers: &[Transaction],
) -> Block {
    static NAMED: AtomicU64 = AtomicU64::new(0);
    mined.follow();
    let tip = mined.tip();
    let height = tip.height + 1;
    let named = NAMED.fetch_add(1, Ordering::SeqCst) + 1;
    let reward = Transaction {
        version: 1,
        id: format!("TX_COINBASE_H{height}_{named}"),
        witness: miner.to_string(),
        public_key: REWARD_PUBLIC_KEY_MARKER.to_string(),
        signature: REWARD_SIGNATURE_MARKER.to_string(),
        timestamp,
        inputs: GoList::from(Vec::new()),
        outputs,
        ..Transaction::default()
    };
    let mut transactions = vec![reward];
    transactions.extend_from_slice(transfers);
    let block = Block {
        version: 1,
        height,
        timestamp,
        prev_hash: tip.hash,
        difficulty: mined.shadow.chain.next_difficulty(timestamp),
        transactions: GoList::from(transactions),
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    };
    mine_to_the_work(mined.network(), block)
}

/// What the miner puts in a block on the newest block: the reward and the
/// waiting transfers (Go: `buildBlockContents`, `buildBlockContentsDivided`).
fn build(
    mined: &Mined,
    miner: &str,
    timestamp: i64,
    divide: Option<&dyn Fn(i64) -> GoList<Output>>,
) -> Vec<Transaction> {
    let keeper = &mined.node.keeper;
    let tip = keeper.tip();
    let (transfers, fee_units) = keeper.transfers_for_block_on(&tip.hash, TX_MAX_PER_BLOCK - 1);
    let vault_units = keeper.with_chain(|chain| chain.vault_units_after(&tip));
    build_block_contents(
        keeper.network(),
        tip.height + 1,
        miner,
        timestamp,
        "test",
        transfers,
        fee_units,
        vault_units,
        divide,
    )
}

/// Pays `count` addresses the same amount, and the first of them whatever
/// does not divide, so that the parts are exactly `units` (Go: `equalParts`).
fn equal_parts(units: i64, count: usize) -> GoList<Output> {
    let each = units / count as i64;
    let mut outputs: Vec<Output> = (0..count)
        .map(|place| Output {
            recipient: test_address(&format!("paid by the block {place}")),
            amount: Amount::from_units(each),
        })
        .collect();
    outputs[0].amount = Amount::from_units(each + units % count as i64);
    GoList::from(outputs)
}

/// A chain with a vault that pays a tenth of itself each block and no sweep
/// (Go: `startVaultChain`).
fn vault_economy(network: &mut cvn_core::network::Network) {
    network.economics = Economics {
        block_seconds: 45,
        epoch_blocks: 1000,
        emission_epochs: 7,
        initial_reward_units: cvn("50"),
        sweep_interval_blocks: 0,
        sweep_divisor: 0,
        vault_payout_blocks: 10,
        min_output_units: 10000,
        reorg_limit_blocks: 100,
    };
}

/// A node on a chain with a vault, and one wallet holding four blocks'
/// rewards as four coins of 50 CVN. Each call of `pay_with_fee` spends the
/// next of those coins: 20 CVN to a recipient, the fee named, and the rest
/// back to the wallet (Go: `feeChain`).
struct FeeChain {
    mined: Mined,
    /// The date of the newest block the test has mined; the test moves it on.
    timestamp: i64,
    key: TestKey,
    coins: Vec<SpendableCoin>,
    next: usize,
}

fn fee_chain() -> FeeChain {
    let mut mined = start_test_node_with("devnet", vault_economy);
    let key = generate_key_pair();
    let mut at = mined.network().genesis_timestamp + 100;
    for _ in 0..4 {
        at += 45;
        mined.extend_test_chain(at, &key.address, &[]);
    }
    mined.follow();
    let coins = mined
        .shadow
        .chain
        .spendable_coins(&key.address, &HashSet::new());
    assert_eq!(
        coins.len(),
        4,
        "the wallet holds {} coins, want 4",
        coins.len()
    );
    FeeChain {
        mined,
        timestamp: at,
        key,
        coins,
        next: 0,
    }
}

impl FeeChain {
    fn pay_with_fee(&mut self, fee_units: i64) -> Transaction {
        assert!(
            self.next < self.coins.len(),
            "the test wallet has no coin left"
        );
        let transfer = build_signed_transfer(
            self.mined.network(),
            &self.key.private_key,
            &self.key.public_key,
            &test_address("recipient"),
            cvn("20"),
            fee_units,
            &self.coins[self.next..self.next + 1],
            DATED,
        )
        .expect("the wallet builds the transfer");
        self.next += 1;
        transfer
    }

    /// Takes a transfer in among those that wait.
    fn admit(&self, transfer: Transaction) {
        assert_eq!(
            self.mined.node.keeper.admit_transfer(transfer),
            Ok(()),
            "the transfer was not taken"
        );
    }

    /// Mines an empty block whose miner claims `units` less than the 50 CVN it
    /// may, which puts that much in the vault. The vault must be empty before
    /// it (Go: `leaveInVault`).
    fn leave_in_vault(&mut self, units: i64) {
        let before = vault_now(&mut self.mined);
        assert_eq!(
            before,
            0,
            "the vault already holds {} CVN",
            format_units(before)
        );
        self.timestamp += 45;
        let block = self.mined.mine_test_block(
            self.timestamp,
            &test_address("a modest miner"),
            &[],
            cvn("50") - units,
        );
        assert!(
            accepted(&self.mined, &block),
            "a block that claimed less than it may was refused"
        );
        let got = vault_now(&mut self.mined);
        assert_eq!(
            got,
            units,
            "the vault holds {} CVN, want the {} a miner left",
            format_units(got),
            format_units(units)
        );
    }
}

/// What this program's own miner writes into its block: the reward and every
/// fee of the transfers it carries.
///
/// Go: TestTheMinersOwnBlockClaimsEveryFee
#[test]
fn the_miners_own_block_claims_every_fee() {
    let mut fees = fee_chain();
    let transfer = fees.pay_with_fee(cvn("5"));
    fees.admit(transfer);
    let contents = build(
        &fees.mined,
        &test_address("miner"),
        fees.timestamp + 45,
        None,
    );
    assert_eq!(
        contents.len(),
        2,
        "the miner's block holds {} transactions, want the reward and the transfer",
        contents.len()
    );
    let outputs = &contents[0].outputs;
    assert!(
        outputs.len() == 1 && outputs[0].amount.units() == cvn("55"),
        "the miner's own block pays it {outputs:?}, want one output of 55 CVN (the reward and the whole fee)"
    );
}

/// The same with a vault that is paying out and two transfers waiting, and
/// the block the miner built is then mined and taken by the rules as it is.
///
/// Go: TestTheMinersOwnBlockWithFeesAndAVaultPayoutIsTaken
#[test]
fn the_miners_own_block_with_fees_and_a_vault_payout_is_taken() {
    let mut fees = fee_chain();
    fees.leave_in_vault(cvn("3"));
    for fee in [cvn("3"), cvn("2")] {
        let transfer = fees.pay_with_fee(fee);
        fees.admit(transfer);
    }
    fees.timestamp += 45;
    let contents = build(&fees.mined, &test_address("miner"), fees.timestamp, None);
    assert_eq!(
        contents.len(),
        3,
        "the miner's block holds {} transactions, want the reward and two transfers",
        contents.len()
    );
    let outputs = &contents[0].outputs;
    assert!(
        outputs.len() == 1 && outputs[0].amount.units() == cvn("55.3"),
        "the miner's own block pays it {outputs:?}, want one output of 55.3 CVN (50 new, 0.3 from the vault, 5 in fees)"
    );
    let block = mine_paying(
        &mut fees.mined,
        fees.timestamp,
        &test_address("miner"),
        contents[0].outputs.clone(),
        &contents[1..],
    );
    assert!(
        accepted(&fees.mined, &block),
        "the block this program's miner built was refused"
    );
    let got = vault_now(&mut fees.mined);
    assert_eq!(
        got,
        cvn("2.7"),
        "the vault holds {} CVN, want 2.7",
        format_units(got)
    );
}

/// A reward divided among several addresses, as a pool's is, may pay them the
/// fees too, and every output counts toward what the block claimed.
///
/// Go: TestADividedRewardPaysOutTheFeesToo
#[test]
fn a_divided_reward_pays_out_the_fees_too() {
    let mut fees = fee_chain();
    fees.leave_in_vault(cvn("3"));
    let transfer = fees.pay_with_fee(cvn("5"));
    fees.admit(transfer);
    fees.timestamp += 45;
    let to_divide = Cell::new(0);
    let divide = |total_units: i64| {
        to_divide.set(total_units);
        equal_parts(total_units, 3)
    };
    let contents = build(
        &fees.mined,
        &test_address("pool"),
        fees.timestamp,
        Some(&divide),
    );
    assert_eq!(
        to_divide.get(),
        cvn("55.3"),
        "the reward to divide was {} CVN, want 55.3 (50 new, 0.3 from the vault, 5 in fees)",
        format_units(to_divide.get())
    );
    let block = mine_paying(
        &mut fees.mined,
        fees.timestamp,
        &test_address("pool"),
        contents[0].outputs.clone(),
        &contents[1..],
    );
    assert!(
        accepted(&fees.mined, &block),
        "a block whose reward was divided among three addresses, fees and all, was refused"
    );
    // Had only the first output been counted as claimed, the rest would
    // have been put in the vault as well as paid: coins from nowhere.
    let got = vault_now(&mut fees.mined);
    assert_eq!(
        got,
        cvn("2.7"),
        "the vault holds {} CVN, want 2.7",
        format_units(got)
    );
    let mut paid = 0;
    for output in contents[0].outputs.iter() {
        let got = balance_of(&mut fees.mined, &output.recipient);
        assert_eq!(
            got,
            output.amount.units(),
            "{} has {} CVN, want its part of {}",
            output.recipient,
            format_units(got),
            format_units(output.amount.units())
        );
        paid += output.amount.units();
    }
    assert_eq!(
        paid,
        cvn("55.3"),
        "the three parts add up to {} CVN, want 55.3",
        format_units(paid)
    );
    // One unit more among the three is refused.
    fees.timestamp += 45;
    let over = equal_parts(cvn("50") + cvn("0.27") + 1, 3);
    let block = mine_paying(
        &mut fees.mined,
        fees.timestamp,
        &test_address("pool"),
        over,
        &[],
    );
    refused_both_ways(
        &fees.mined,
        &block,
        "a divided reward one unit over what the block may pay",
    );
}

/// Go: TestAfterEmissionABlockPaysItsFeesAndNoMore
#[test]
fn after_emission_a_block_pays_its_fees_and_no_more() {
    let mut mined = start_test_node_with("devnet", |network| {
        // Two blocks with a reward, then none. The vault here pays out so
        // slowly that its payouts round to nothing, so the sums below are
        // fees alone.
        network.economics = Economics {
            block_seconds: 45,
            epoch_blocks: 2,
            emission_epochs: 1,
            initial_reward_units: cvn("50"),
            sweep_interval_blocks: 0,
            sweep_divisor: 0,
            vault_payout_blocks: 1_000_000_000_000_000,
            min_output_units: 10000,
            reorg_limit_blocks: 100,
        };
    });
    let key = generate_key_pair();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..2 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &key.address, &[]);
    }
    assert_eq!(
        mined.network().block_reward_units(3),
        0,
        "set-up: block 3 should have no reward"
    );
    let pay = |mined: &mut Mined, fee_units: i64| -> Transaction {
        mined.follow();
        let coins = mined
            .shadow
            .chain
            .spendable_coins(&key.address, &HashSet::new());
        build_signed_transfer(
            mined.network(),
            &key.private_key,
            &key.public_key,
            &test_address("recipient"),
            cvn("1"),
            fee_units,
            &coins,
            DATED,
        )
        .expect("the wallet builds the transfer")
    };

    // Block 3: a 5 CVN fee and no reward.
    let transfer = pay(&mut mined, cvn("5"));
    timestamp += 45;
    let greedy = mined.mine_test_block(
        timestamp,
        &test_address("miner"),
        std::slice::from_ref(&transfer),
        cvn("5") + 1,
    );
    refused_both_ways(
        &mined,
        &greedy,
        "a block after emission that paid one unit more than its fee",
    );
    let exact = mined.mine_test_block(timestamp, &test_address("miner"), &[transfer], cvn("5"));
    assert!(
        accepted(&mined, &exact),
        "a block after emission that paid exactly its fee was refused"
    );
    let (balance, vault) = (
        balance_of(&mut mined, &test_address("miner")),
        vault_now(&mut mined),
    );
    assert!(
        balance == cvn("5") && vault == 0,
        "after block 3: the miner has {} CVN and the vault {}; want 5 and 0",
        format_units(balance),
        format_units(vault)
    );

    // Block 4, built by this program's miner: a fee of exactly the smallest
    // coin is paid to the miner as one.
    let minimum = mined.network().minimum_output_units();
    let transfer = pay(&mut mined, minimum);
    assert_eq!(
        mined.node.keeper.admit_transfer(transfer),
        Ok(()),
        "a transfer was not taken"
    );
    timestamp += 45;
    let contents = build(&mined, &test_address("miner"), timestamp, None);
    assert!(
        contents.len() == 2
            && contents[0].outputs.len() == 1
            && contents[0].outputs[0].amount.units() == minimum,
        "with a fee of exactly the smallest coin the miner's block pays {:?}, want that one coin",
        contents[0].outputs
    );
    let block = mine_paying(
        &mut mined,
        timestamp,
        &test_address("miner"),
        contents[0].outputs.clone(),
        &contents[1..],
    );
    assert!(
        accepted(&mined, &block),
        "the miner's block with a fee of the smallest coin was refused"
    );
    let got = vault_now(&mut mined);
    assert_eq!(
        got,
        0,
        "after block 4 the vault holds {} CVN, want nothing",
        format_units(got)
    );

    // Block 5: a fee one unit short of the smallest coin cannot be paid out.
    // The block pays nobody and the fee goes to the vault.
    let transfer = pay(&mut mined, minimum - 1);
    assert_eq!(
        mined.node.keeper.admit_transfer(transfer),
        Ok(()),
        "a transfer was not taken"
    );
    timestamp += 45;
    let contents = build(&mined, &test_address("miner"), timestamp, None);
    assert!(
        contents.len() == 2 && contents[0].outputs.is_empty(),
        "with a fee smaller than the smallest coin the miner's block pays {:?}, want nobody",
        contents[0].outputs
    );
    let block = mine_paying(
        &mut mined,
        timestamp,
        &test_address("miner"),
        GoList::null(),
        &contents[1..],
    );
    assert!(
        accepted(&mined, &block),
        "a block that pays nobody was refused"
    );
    let got = vault_now(&mut mined);
    assert_eq!(
        got,
        minimum - 1,
        "the vault holds {got} units, want the {} of the fee that could not be paid",
        minimum - 1
    );
    let got = balance_of(&mut mined, &test_address("miner"));
    assert_eq!(
        got,
        cvn("5") + minimum,
        "the miner has {} CVN, want 5.0001",
        format_units(got)
    );
}
