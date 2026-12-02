//! Go: fees_test.go
//!
//! WHO RECEIVES THE FEES
//!
//! Every fee in a block is its miner's. No part of a fee goes to the vault by
//! rule. (Decided 25 November 2026. Before that a fifth of every fee went to
//! the vault while new coins were still being issued.) A miner may still
//! claim less than a block allows, and what it leaves goes to the vault: that
//! is the miner's choice, not the rule's.
//!
//! The amounts in these tests are written out as figures. A test that asked
//! account_for_block what a block may pay would agree with whatever it said.

use std::cmp::Ordering;
use std::collections::HashSet;

use cvn_core::amount::format_units;
use cvn_core::block::sibling_wins;
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_core::wire::{Block, Transaction};

use crate::common::{TestChain, TestKey, cvn, generate_key_pair, network, test_address};
use crate::vault::start_vault_chain;

/// The date a wallet gives a transfer. The Go wallet reads the clock; the date
/// is not what these tests check.
const DATED: i64 = 1_794_614_500;

/// Reads the vault's balance after the newest block straight from its
/// record, and fails the test if the record cannot be read.
/// (Go's VaultBalanceUnits answers nought when a read fails, so a test that
/// expects nought must not lean on it.)
pub fn vault_now(chain: &TestChain) -> i64 {
    let tip = chain.tip();
    assert!(!tip.hash.is_empty(), "the newest block could not be read");
    chain
        .chain
        .vault_units_after(tip.height)
        .unwrap_or_else(|| {
            panic!(
                "the vault's record for block #{} could not be read",
                tip.height
            )
        })
}

/// Whether a block passes the check a neighbour's block gets and is then
/// stored.
pub fn accepted(chain: &mut TestChain, block: Block) -> bool {
    chain.validates(&block) && chain.store(block)
}

/// Fails unless the block is refused by the check and, separately, by
/// storing. Storing checks again by itself: it is how blocks are put back
/// after a change of chain that failed.
pub fn refused_both_ways(chain: &mut TestChain, block: Block, what: &str) {
    assert!(!chain.validates(&block), "{what} passed the check");
    assert!(!chain.store(block), "{what} was stored");
}

/// A chain with a vault that pays a tenth of itself each block and no sweep,
/// and one wallet holding four blocks' rewards as four coins of 50 CVN. Each
/// call of `pay_with_fee` spends the next of those coins: 20 CVN to a
/// recipient, the fee named, and the rest back to the wallet.
pub struct FeeChain {
    pub chain: TestChain,
    /// The date of the newest block the test has mined; the test moves it on.
    pub timestamp: i64,
    key: TestKey,
    coins: Vec<SpendableCoin>,
    next: usize,
}

/// Go: feeChain
pub fn fee_chain() -> FeeChain {
    let mut chain = start_vault_chain();
    let key = generate_key_pair();
    let mut at = chain.network().genesis_timestamp + 100;
    for _ in 0..4 {
        at += 45;
        chain.extend_test_chain(at, &key.address, &[]);
    }
    let coins = chain.chain.spendable_coins(&key.address, &HashSet::new());
    assert_eq!(
        coins.len(),
        4,
        "the wallet holds {} coins, want 4",
        coins.len()
    );
    FeeChain {
        chain,
        timestamp: at,
        key,
        coins,
        next: 0,
    }
}

impl FeeChain {
    pub fn pay_with_fee(&mut self, fee_units: i64) -> Transaction {
        assert!(
            self.next < self.coins.len(),
            "the test wallet has no coin left"
        );
        let transfer = build_signed_transfer(
            self.chain.network(),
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

    /// Mines an empty block whose miner claims `units` less than the 50 CVN it
    /// may, which puts that much in the vault. The vault must be empty before
    /// it.
    pub fn leave_in_vault(&mut self, units: i64) {
        let before = vault_now(&self.chain);
        assert_eq!(
            before,
            0,
            "the vault already holds {} CVN",
            format_units(before)
        );
        self.timestamp += 45;
        let block = self.chain.mine_test_block(
            self.timestamp,
            &test_address("a modest miner"),
            &[],
            cvn("50") - units,
        );
        assert!(
            accepted(&mut self.chain, block),
            "a block that claimed less than it may was refused"
        );
        let got = vault_now(&self.chain);
        assert_eq!(
            got,
            units,
            "the vault holds {} CVN, want the {} a miner left",
            format_units(got),
            format_units(units)
        );
    }
}

/// Go: TestEveryFeeGoesToTheMiner
#[test]
fn every_fee_goes_to_the_miner() {
    let mut fc = fee_chain();
    let transfer = fc.pay_with_fee(cvn("5"));

    // The miner takes the 50 CVN reward and the whole 5 CVN fee.
    fc.timestamp += 45;
    let block =
        fc.chain
            .mine_test_block(fc.timestamp, &test_address("miner"), &[transfer], cvn("55"));
    assert!(
        fc.chain.validates(&block),
        "a block whose miner took the reward and the whole of the fee was refused"
    );
    assert!(
        fc.chain.store(block),
        "a block whose miner took the reward and the whole of the fee was not stored"
    );
    let got = fc.chain.balance_of(&test_address("miner"));
    assert_eq!(
        got,
        cvn("55"),
        "the miner has {} CVN, want 55",
        format_units(got)
    );
    let got = vault_now(&fc.chain);
    assert_eq!(
        got,
        0,
        "the vault holds {} CVN after a block with a fee; no part of a fee goes to it",
        format_units(got)
    );
    // With nothing in the vault there is nothing for it to pay out later.
    fc.timestamp += 45;
    let next = fc
        .chain
        .extend_test_chain(fc.timestamp, &test_address("miner"), &[]);
    let got = next.transactions[0].outputs[0].amount.units();
    assert_eq!(
        got,
        cvn("50"),
        "the block after pays {} CVN, want the reward of 50 and nothing from the vault",
        format_units(got)
    );
}

/// Go: TestABlockMayNotClaimMoreThanItsRewardAndItsFees
#[test]
fn a_block_may_not_claim_more_than_its_reward_and_its_fees() {
    let mut fc = fee_chain();
    let transfer = fc.pay_with_fee(cvn("5"));
    fc.timestamp += 45;

    let greedy = fc.chain.mine_test_block(
        fc.timestamp,
        &test_address("miner"),
        std::slice::from_ref(&transfer),
        cvn("55") + 1,
    );
    refused_both_ways(
        &mut fc.chain,
        greedy,
        "a block that paid one unit more than the reward and the fees",
    );
    let exact =
        fc.chain
            .mine_test_block(fc.timestamp, &test_address("miner"), &[transfer], cvn("55"));
    assert!(
        accepted(&mut fc.chain, exact),
        "a block that paid exactly the reward and the fees was refused"
    );
}

/// Fees are added up over every transfer in the block, each once.
///
/// Go: TestSeveralFeesInOneBlockAreAllTheMiners
#[test]
fn several_fees_in_one_block_are_all_the_miners() {
    let mut fc = fee_chain();
    let transfers = vec![
        fc.pay_with_fee(cvn("3")),
        fc.pay_with_fee(cvn("2")),
        fc.pay_with_fee(7),
    ];
    fc.timestamp += 45;

    let greedy = fc.chain.mine_test_block(
        fc.timestamp,
        &test_address("miner"),
        &transfers,
        cvn("55") + 8,
    );
    refused_both_ways(
        &mut fc.chain,
        greedy,
        "a block with fees of 3 CVN, 2 CVN and 7 units that paid 50 CVN, 5 CVN and 8 units",
    );
    let exact = fc.chain.mine_test_block(
        fc.timestamp,
        &test_address("miner"),
        &transfers,
        cvn("55") + 7,
    );
    assert!(
        accepted(&mut fc.chain, exact),
        "a block with fees of 3 CVN, 2 CVN and 7 units that paid 50 CVN, 5 CVN and 7 units was refused"
    );
    let got = fc.chain.balance_of(&test_address("miner"));
    assert_eq!(
        got,
        cvn("55") + 7,
        "the miner has {} CVN, want 55.00000007",
        format_units(got)
    );
    let got = vault_now(&fc.chain);
    assert_eq!(
        got,
        0,
        "the vault holds {} CVN, want nothing",
        format_units(got)
    );
}

/// A block may pay the new reward, what the vault pays out, and the fees: all
/// three together, and the fees take nothing from the vault and add nothing
/// to it.
///
/// Go: TestFeesAndTheVaultsPayoutTogether
#[test]
fn fees_and_the_vaults_payout_together() {
    let mut fc = fee_chain();
    fc.leave_in_vault(cvn("3")); // the next block's payout is a tenth: 0.3 CVN
    let transfer = fc.pay_with_fee(cvn("5"));
    fc.timestamp += 45;

    let greedy = fc.chain.mine_test_block(
        fc.timestamp,
        &test_address("miner"),
        std::slice::from_ref(&transfer),
        cvn("55.3") + 1,
    );
    refused_both_ways(
        &mut fc.chain,
        greedy,
        "a block that paid one unit more than the reward, the vault's payout and the fee",
    );
    let exact = fc.chain.mine_test_block(
        fc.timestamp,
        &test_address("miner"),
        &[transfer],
        cvn("55.3"),
    );
    assert!(
        accepted(&mut fc.chain, exact),
        "a block that paid exactly the reward, the vault's payout and the fee was refused"
    );
    let got = vault_now(&fc.chain);
    assert_eq!(
        got,
        cvn("2.7"),
        "the vault holds {} CVN, want 2.7: what it held less its payout, and no part of the fee",
        format_units(got)
    );
    let got = fc.chain.balance_of(&test_address("miner"));
    assert_eq!(
        got,
        cvn("55.3"),
        "the miner has {} CVN, want 55.3",
        format_units(got)
    );
}

/// A miner who leaves part of a fee unclaimed gives it to the vault. Nothing
/// is destroyed.
///
/// Go: TestAnUnclaimedFeeGoesToTheVault
#[test]
fn an_unclaimed_fee_goes_to_the_vault() {
    let mut fc = fee_chain();
    let transfer = fc.pay_with_fee(cvn("5"));
    fc.timestamp += 45;
    let modest =
        fc.chain
            .mine_test_block(fc.timestamp, &test_address("miner"), &[transfer], cvn("52"));
    assert!(
        accepted(&mut fc.chain, modest),
        "a block that claimed less than it may was refused"
    );
    let got = vault_now(&fc.chain);
    assert_eq!(
        got,
        cvn("3"),
        "the vault holds {} CVN, want the 3 the miner left",
        format_units(got)
    );
    let got = fc.chain.balance_of(&test_address("miner"));
    assert_eq!(
        got,
        cvn("52"),
        "the miner has {} CVN, want 52",
        format_units(got)
    );
}

/// Blocks on the same parent, all carrying the same paying transfer. When one
/// replaces another, the replaced one's miner keeps nothing and the vault
/// holds what the new one left, not what the old one did.
///
/// Go: TestARivalBlockWithAFeeLeavesNothingOfTheBlockItReplaces
#[test]
fn a_rival_block_with_a_fee_leaves_nothing_of_the_block_it_replaces() {
    let mut fc = fee_chain();
    let transfer = fc.pay_with_fee(cvn("5"));
    fc.timestamp += 45;

    // Three rivals, mined before any is stored, while the transfer's coin is
    // still there to be checked. Each may pay 55 CVN and each claims a
    // different amount, so each would leave the vault a different figure.
    // Which of them wins is settled by their identifiers, so the test sorts
    // them by the rule itself and does not depend on luck: the middle one is
    // stored first, the best replaces it, and the worst is then refused.
    let mut rivals = vec![
        fc.chain.mine_test_block(
            fc.timestamp,
            &test_address("miner who claims 55"),
            std::slice::from_ref(&transfer),
            cvn("55"),
        ),
        fc.chain.mine_test_block(
            fc.timestamp,
            &test_address("miner who claims 52"),
            std::slice::from_ref(&transfer),
            cvn("52"),
        ),
        fc.chain.mine_test_block(
            fc.timestamp,
            &test_address("miner who claims 54"),
            std::slice::from_ref(&transfer),
            cvn("54"),
        ),
    ];
    rivals.sort_by(|a, b| {
        if sibling_wins(a, b) {
            Ordering::Less
        } else if sibling_wins(b, a) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    let mut sorted = rivals.into_iter();
    let (winner, first, loser) = (
        sorted.next().expect("three rivals"),
        sorted.next().expect("three rivals"),
        sorted.next().expect("three rivals"),
    );
    let miner_of = |b: &Block| b.transactions[0].witness.clone();
    let claim_of = |b: &Block| b.transactions[0].outputs[0].amount.units();

    assert!(
        accepted(&mut fc.chain, first.clone()),
        "the first block was refused"
    );
    assert!(
        fc.chain.balance_of(&miner_of(&first)) == claim_of(&first)
            && vault_now(&fc.chain) == cvn("55") - claim_of(&first),
        "after the first block: its miner has {} CVN and the vault {}; want {} and {}",
        format_units(fc.chain.balance_of(&miner_of(&first))),
        format_units(vault_now(&fc.chain)),
        format_units(claim_of(&first)),
        format_units(cvn("55") - claim_of(&first))
    );
    assert!(
        accepted(&mut fc.chain, winner.clone()),
        "the rival block that wins was refused"
    );
    assert!(
        fc.chain.tip().hash == winner.hash,
        "the rival block that wins did not become the newest block"
    );
    let check = |chain: &TestChain, when: &str| {
        let got = chain.balance_of(&miner_of(&first));
        assert_eq!(
            got,
            0,
            "{when}: the miner of the replaced block still has {} CVN",
            format_units(got)
        );
        let got = chain.balance_of(&miner_of(&winner));
        assert_eq!(
            got,
            claim_of(&winner),
            "{when}: the winner's miner has {} CVN, want {}",
            format_units(got),
            format_units(claim_of(&winner))
        );
        let got = chain.balance_of(&miner_of(&loser));
        assert_eq!(
            got,
            0,
            "{when}: the miner of the block that lost has {} CVN",
            format_units(got)
        );
        let (got, want) = (vault_now(chain), cvn("55") - claim_of(&winner));
        assert_eq!(
            got,
            want,
            "{when}: the vault holds {} CVN, want the {} the winner left",
            format_units(got),
            format_units(want)
        );
        let got = chain.balance_of(&test_address("recipient"));
        assert_eq!(
            got,
            cvn("20"),
            "{when}: the recipient has {} CVN, want 20, paid once",
            format_units(got)
        );
    };
    check(&fc.chain, "after the rival took its place");
    // A rival that loses changes nothing.
    assert!(
        !fc.chain.store(loser.clone()),
        "a rival block that loses was stored"
    );
    assert!(
        fc.chain.tip().hash == winner.hash,
        "a rival block that loses replaced the newest block"
    );
    check(&fc.chain, "after a rival that loses was offered");
}

/// The same holds at every height, for small fees and the largest there
/// could be, with the vault empty and with it paying out.
///
/// Go: TestFeesAreTheMinersAtEveryHeight
#[test]
fn fees_are_the_miners_at_every_height() {
    let network = network("devnet");
    let last = 34_339_200; // the last block with a reward
    assert_eq!(
        network.economics.emission_end_height(),
        last,
        "emission ends at {}, and this test was written for {last}",
        network.economics.emission_end_height()
    );
    let per_block = 9_811_200; // the vault pays this fraction of itself
    assert_eq!(
        network.economics.vault_payout_blocks, per_block,
        "the vault pays one part in {}, and this test was written for {per_block}",
        network.economics.vault_payout_blocks
    );
    let rewards: [(i64, i64); 8] = [
        (1, cvn("50")),
        (1000, cvn("50")),
        (4905600, cvn("50")),
        (4905601, cvn("25")),
        (last - 1, cvn("0.78125")),
        (last, cvn("0.78125")),
        (last + 1, 0),
        (last + 1000000, 0),
    ];
    let all_fees = [
        0,
        1,
        4,
        5,
        9,
        cvn("10"),
        cvn("10") + 1,
        cvn("1000"),
        network.economics.total_supply_units(),
    ];
    let vaults = [0, per_block - 1, 7 * per_block, 7 * per_block + 3];
    for (height, reward) in rewards {
        for fees in all_fees {
            for vault in vaults {
                let payout = vault / per_block; // 0, 0, 7 and 7
                let a = network.account_for_block(height, fees, vault);
                assert_eq!(
                    a.miner_fee_units, fees,
                    "height {height}, fees {fees}, vault {vault}: the miner may take {} of the fees, want all",
                    a.miner_fee_units
                );
                assert!(
                    a.vault_payout_units == payout && a.vault_after_units == vault - payout,
                    "height {height}, fees {fees}, vault {vault}: the vault pays {} and keeps {}, want {payout} and {}",
                    a.vault_payout_units,
                    a.vault_after_units,
                    vault - payout
                );
                assert_eq!(
                    a.miner_allowance_units(),
                    reward + payout + fees,
                    "height {height}, fees {fees}, vault {vault}: the miner may claim {}, want {} (reward {reward}, payout {payout}, fees {fees})",
                    a.miner_allowance_units(),
                    reward + payout + fees
                );
            }
        }
    }
}
