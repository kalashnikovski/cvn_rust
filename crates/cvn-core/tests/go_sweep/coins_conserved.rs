//! The Go program's test of the coins that are never created or lost, and the
//! helpers of coins_conserved_test.go that the other tests use
//! (coins_conserved_test.go).
//!
//! The Go helper `everyStoredCoin` reads every coin from the database; here
//! the chain's own `coins()` does that. `every_stored_coin` below takes a copy
//! of them, for the test that compares the coins before and after a block.
//! `storedCoin` is the chain's `Coin`, and its `worth` is `spend_units`.

use std::collections::{BTreeMap, HashMap, HashSet};

use cvn_core::amount::format_units;
use cvn_core::genesis::GENESIS_TRANSACTION_ID;
use cvn_core::network::Economics;
use cvn_core::transfer::{Coin, coin_key};
use cvn_core::wallet::{build_signed_renewal, build_signed_transfer};
use cvn_core::wire::Transaction;

use crate::common::{
    TestChain, TestKey, cvn, generate_key_pair, start_test_chain_with, test_address,
};

/// Adds up every coin in the chain, not just the coins of addresses a test
/// knows about: each coin's amount and the fifth set aside on it, which is
/// still its owner's. It checks that no coin is worth nothing or less, and
/// that nothing set aside is below nought (Go: `coinCount`).
pub fn coin_count(chain: &TestChain) -> i64 {
    let mut total = 0i64;
    for (key, coin) in chain.chain.coins() {
        // The genesis block's output pays nothing and is never spent; it is
        // the one record allowed to hold zero.
        // A coin a sweep has set aside whole has no amount left and is worth
        // what is set aside on it.
        let worth = coin.spend_units();
        assert!(
            coin.amount.units() >= 0 && (worth != 0 || *key == coin_key(GENESIS_TRANSACTION_ID, 0)),
            "coin {key} holds {} units with {} set aside",
            coin.amount.units(),
            coin.held_units
        );
        assert!(
            coin.held_units >= 0,
            "coin {key} has {} units set aside",
            coin.held_units
        );
        total += worth;
    }
    total
}

/// Every coin in the chain, by its key, as a copy (Go: `everyStoredCoin`).
pub fn every_stored_coin(chain: &TestChain) -> BTreeMap<String, Coin> {
    chain
        .chain
        .coins()
        .map(|(key, coin)| (key.clone(), coin.clone()))
        .collect()
}

/// A digest of every coin record, in the chain's key order, and of the vault's
/// balance. Two moments with the same fingerprint have exactly the same coins,
/// with the same amounts, the same fifths set aside, the same owners and the
/// same ages (Go: `coinSetFingerprint`). The chain's own digest of the coins
/// stands in for the hash of the database's bytes.
pub fn coin_set_fingerprint(chain: &TestChain) -> String {
    format!(
        "{}|vault:{}",
        chain.chain.coin_set_digest(),
        chain.vault_units()
    )
}

/// Every new coin the schedule has issued from block 1 to `height` (Go:
/// `issuedUpTo`).
pub fn issued_up_to(chain: &TestChain, height: i64) -> i64 {
    (1..=height)
        .map(|h| chain.network().block_reward_units(h))
        .sum()
}

/// A figure in CVN as a message prints it.
pub fn shown(units: i64) -> String {
    format_units(units)
}

/// Made-up numbers for the run below. The Go test draws them with
/// `math/rand` from a fixed seed; Rust cannot repeat Go's run of numbers, so
/// this is a small generator of its own (splitmix64) with a fixed seed. The
/// numbers, and so the order of everything in the run, differ from the Go
/// test's. The limits of the test are the Go test's.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from 0 up to but not including `n` (Go: `Intn`).
    fn intn(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).expect("a small number"))
            .expect("a small number")
    }

    /// A number from 0 up to but not including `n` (Go: `Int63n`).
    fn int63n(&mut self, n: i64) -> i64 {
        i64::try_from(self.next() % u64::try_from(n).expect("a positive number"))
            .expect("a small number")
    }

    /// The numbers 0 up to but not including `n` in a made-up order (Go:
    /// `Perm`).
    fn perm(&mut self, n: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            let j = self.intn(i + 1);
            order.swap(i, j);
        }
        order
    }
}

/// Checks the sum of the coins, the fifths set aside and the vault against
/// what has been issued (Go: the `conserved` closure).
fn conserved(chain: &TestChain, when: &str) {
    let height = chain.chain.height();
    let vault = chain.vault_units();
    assert!(vault >= 0, "{when}: the vault holds {vault} units");
    let coins = coin_count(chain);
    let issued = issued_up_to(chain, height);
    assert!(
        coins + vault == issued,
        "{when} (height {height}): coins {} (with what is set aside on them) plus vault {} make {}, but {} has been issued",
        shown(coins),
        shown(vault),
        shown(coins + vault),
        shown(issued)
    );
    assert!(
        coins + vault <= chain.network().economics.total_supply_units(),
        "{when}: more than the whole supply exists"
    );
}

/// Runs a small economy through everything that moves coins: transfers with
/// fees (every fee going to the block's miner), coins swept at their date, the
/// fifth a sweep sets aside staying on the coin for its owner, an owner taking
/// it back by spending the coin, a fifth nobody took back going to the vault at
/// the coin's next date, the vault paying out, blocks that claim less than they
/// may, the end of emission, and reorganisations.
///
/// After every block:
///
///   - every coin's amount, plus every fifth set aside, plus the vault, must
///     equal exactly what the schedule has issued;
///   - every coin the block's sweep touched must be worth to its owner what
///     it held before (the fifth is set aside, not taken), and the vault must
///     have received from the sweep exactly the fifths that had been set
///     aside one date earlier, and nothing else;
///   - the coins the sweep touched must be exactly the coins that were due,
///     worked out here from the coins themselves and not from the sweep's own
///     record, each with a fifth rounded down set aside, or all of it if it
///     is too small to lose a fifth; a coin set aside whole one date ago must
///     be gone from the coin set; and every other coin must be exactly as it
///     was;
///   - every transfer that spent a coin with a fifth set aside must have
///     been given the amount and the fifth together;
///   - what the node tells wallets and the explorer (each address's balance,
///     and the sum of all fifths set aside) must agree with the coins.
///
/// Every rollback must give back, byte for byte, the coins that were there
/// at that height, and putting the blocks back must give back the coins that
/// were there before.
///
/// Two things differ from the Go test. The numbers are made up by a generator
/// of this file, not by `math/rand`, so the run differs from the Go run. And
/// the Go node keeps a cache of balances and a running total of what is set
/// aside, which this check reads "as the node left them and without a
/// recount"; the Rust chain has no such cache and counts both afresh from the
/// coins (`balances()` and `set_aside_units()`), so here they are checked
/// against this test's own count of the coins.
///
/// Go: TestCoinsAreNeverCreatedOrLost
#[test]
fn coins_are_never_created_or_lost() {
    // Emission ends after block 30, so the last part of the run lives on fees
    // and the vault. A coin's date is six blocks after it was made or last
    // swept, and the vault pays a seventh of itself each block, so both
    // happen often.
    let mut chain = start_test_chain_with("devnet", |network| {
        network.economics = Economics {
            block_seconds: 45,
            epoch_blocks: 10,
            emission_epochs: 3,
            initial_reward_units: cvn("50"),
            sweep_interval_blocks: 6,
            sweep_divisor: 5,
            vault_payout_blocks: 7,
            min_output_units: 10000,
            reorg_limit_blocks: 100,
        };
    });
    let network = chain.network().clone();

    let wallets: Vec<TestKey> = (0..3).map(|_| generate_key_pair()).collect();
    // The keeper leaves its coins alone until their dates have passed and
    // then, every tenth block, sends them all back to itself: an owner who
    // comes back for what a sweep set aside. The outsider has no key at
    // all: what is set aside on its coins is never taken back, and goes to
    // the vault at their next date.
    let keeper = generate_key_pair();
    let miners = [
        wallets[0].address.clone(),
        wallets[1].address.clone(),
        wallets[2].address.clone(),
        keeper.address.clone(),
        test_address("outsider"),
    ];

    // The order of everything below is fixed by this seed, so a failure can
    // be repeated exactly.
    let mut random = Random(20261125);
    let mut timestamp = network.genesis_timestamp + 100;
    let mut fingerprints: HashMap<i64, String> = HashMap::from([(0, coin_set_fingerprint(&chain))]);

    let (mut transfers_made, mut under_claimed, mut vault_paid_out, mut rollbacks) =
        (0usize, 0usize, false, 0usize);
    // What the run has seen of fifths set aside.
    let (mut set_aside, mut taken_back, mut gone_to_vault) = (0usize, 0usize, 0usize);
    let (mut taken_back_with_a_fee, mut taken_back_by_the_keeper) = (0usize, 0usize);
    let mut set_aside_at: HashSet<i64> = HashSet::new();
    let mut gone_to_vault_at: HashSet<i64> = HashSet::new();
    let mut taken_back_at: HashSet<i64> = HashSet::new();
    let (mut rollbacks_over_setting_aside, mut rollbacks_over_expiry) = (0usize, 0usize);
    let mut rollbacks_over_taking_back = 0usize;
    // What the run has seen of coins too small to lose a fifth.
    let (mut crumbs_paid, mut set_aside_whole, mut taken_whole) = (0usize, 0usize, 0usize);
    let mut rollbacks_over_taking_whole = 0usize;
    let mut taken_whole_at: HashSet<i64> = HashSet::new();
    for step in 1..=80i64 {
        // Up to two transfers between the wallets, each from a different
        // sender so that no coin is spent twice in one block.
        let mut transfers: Vec<Transaction> = Vec::new();
        let order = random.perm(wallets.len());
        let count = random.intn(3);
        for &i in &order[..count] {
            let from = &wallets[i];
            let coins = chain.chain.spendable_coins(&from.address, &HashSet::new());
            let spendable: i64 = coins.iter().map(|coin| coin.amount.units()).sum();
            let fee = cvn("0.01") * i64::try_from(1 + random.intn(50)).unwrap();
            if spendable < fee + cvn("1") {
                continue;
            }
            let amount = cvn("0.5") + random.int63n(spendable - fee - cvn("0.5"));
            let to = &wallets[(i + 1 + random.intn(wallets.len() - 1)) % wallets.len()].address;
            let Ok(transfer) = build_signed_transfer(
                &network,
                &from.private_key,
                &from.public_key,
                to,
                amount,
                fee,
                &coins,
                chain.now,
            ) else {
                continue; // not enough in coins large enough, for instance
            };
            transfers.push(transfer);
        }
        // Every tenth block the keeper renews everything it holds, at no fee.
        if step % 10 == 0 {
            let coins = chain
                .chain
                .spendable_coins(&keeper.address, &HashSet::new());
            if !coins.is_empty() && coins.len() <= cvn_core::economics::TX_MAX_INPUTS {
                let renewal = build_signed_renewal(
                    &network,
                    &keeper.private_key,
                    &keeper.public_key,
                    0,
                    &coins,
                    chain.now,
                )
                .unwrap_or_else(|error| {
                    panic!("step {step}: the keeper's renewal could not be built: {error}")
                });
                transfers.push(renewal);
            }
        }

        // Now and then the keeper pays a crumb to an address nobody holds
        // the key of: a coin too small to lose a fifth (0.00011 CVN), or
        // one that can lose one fifth and not a second (0.00015 CVN).
        // Nobody comes for them, so each is set aside whole at one date
        // and taken off the coin set at the next. This draws nothing from
        // `random`, so the rest of the run is what it was without it.
        if step % 10 == 4 && (14..=54).contains(&step) {
            let mut units = 11000i64;
            if step % 20 == 14 {
                units = 15000;
            }
            let coins = chain
                .chain
                .spendable_coins(&keeper.address, &HashSet::new());
            if !coins.is_empty()
                && let Ok(crumb) = build_signed_transfer(
                    &network,
                    &keeper.private_key,
                    &keeper.public_key,
                    &test_address("nobody's crumbs"),
                    units,
                    0,
                    &coins,
                    chain.now,
                )
            {
                transfers.push(crumb);
                crumbs_paid += 1;
            }
        }

        let before = every_stored_coin(&chain);
        let vault_before = chain.vault_units();
        timestamp += 45;
        let miner = miners[random.intn(miners.len())].clone();
        if random.intn(6) == 0 {
            // A block that claims less than it may: the rest must go to the vault.
            let block = chain.mine_test_block(timestamp, &miner, &transfers, 0);
            let allowance = block.transactions[0]
                .outputs
                .first()
                .map(|o| o.amount.units());
            match allowance {
                Some(units) if units > 2 => {
                    let modest = chain.mine_test_block(timestamp, &miner, &transfers, units / 2);
                    assert!(
                        chain.validates(&modest) && chain.store(modest),
                        "step {step}: a block claiming half its allowance was refused"
                    );
                    under_claimed += 1;
                }
                _ => {
                    chain.extend_test_chain(timestamp, &miner, &transfers);
                }
            }
        } else {
            chain.extend_test_chain(timestamp, &miner, &transfers);
        }
        transfers_made += transfers.len();
        let tip = chain.tip();
        let after = every_stored_coin(&chain);

        // What the node tells a wallet or the explorer after this block: each
        // address's balance is its coins with what is set aside on them, and
        // the figure of all fifths set aside is their sum.
        let mut by_address: HashMap<&str, i64> = HashMap::new();
        let mut held_in_all = 0i64;
        for coin in after.values() {
            *by_address.entry(coin.recipient.as_str()).or_insert(0) += coin.spend_units();
            held_in_all += coin.held_units;
        }
        let balances = chain.chain.balances();
        for (address, want) in &by_address {
            let got = balances.get(*address).copied().unwrap_or(0);
            assert!(
                got == *want,
                "block {}: the node shows {} CVN at {address}; its coins, with what is set aside on them, make {}",
                tip.height,
                shown(got),
                shown(*want)
            );
        }
        for (address, got) in &balances {
            assert!(
                by_address.contains_key(address.as_str()) || *got == 0,
                "block {}: the node shows {} CVN at {address}, which holds no coin",
                tip.height,
                shown(*got)
            );
        }
        let got = chain.chain.set_aside_units();
        assert!(
            got == held_in_all,
            "block {}: the node counts {} set aside on coins; the coins hold {}",
            tip.height,
            shown(got),
            shown(held_in_all)
        );

        // A transfer that spent a coin with a fifth set aside was given
        // the amount and the fifth together.
        let mut fees = 0i64;
        for transfer in &tip.transactions[1..] {
            fees += transfer.fee.units();
            for input in transfer.inputs.iter() {
                let Some(spent) = before.get(&coin_key(&input.source_tx_id, input.index)) else {
                    panic!(
                        "block {} spends a coin that was not there before it",
                        tip.height
                    );
                };
                assert!(
                    input.amount_units == spent.spend_units(),
                    "block {}: a transfer spent a coin of {} with {} set aside and was given {}; want both together",
                    tip.height,
                    shown(spent.amount.units()),
                    shown(spent.held_units),
                    shown(input.amount_units)
                );
                if spent.held_units > 0 {
                    taken_back += 1;
                    taken_back_at.insert(tip.height);
                    if transfer.fee.units() > 0 {
                        taken_back_with_a_fee += 1;
                    }
                    if spent.recipient == keeper.address {
                        taken_back_by_the_keeper += 1;
                    }
                }
            }
        }

        // The sweep of this block: every coin it touched is worth to its
        // owner what it held before, and what went to the vault is what
        // had been set aside on those coins one date earlier.
        let swept = chain
            .chain
            .sweep_records(tip.height)
            .expect("the sweep records of the newest block")
            .to_vec();
        let mut spent_here: HashSet<String> = HashSet::new();
        for transfer in &tip.transactions[1..] {
            for input in transfer.inputs.iter() {
                spent_here.insert(coin_key(&input.source_tx_id, input.index));
            }
        }
        let mut expired = 0i64;
        for record in &swept {
            let Some(was) = before.get(&record.key) else {
                panic!(
                    "block {}: its sweep names coin {}, which was not there before it",
                    tip.height, record.key
                );
            };
            let now = after.get(&record.key);
            assert!(
                now.is_some() == record.kept,
                "block {}: its sweep records coin {} as kept: {}, and the coin is there after it: {}",
                tip.height,
                record.key,
                record.kept,
                now.is_some()
            );
            match now {
                None => {
                    // Taken off the coin set: only a coin with no amount left,
                    // all of it set aside one date earlier.
                    assert!(
                        was.amount.units() == 0 && was.held_units > 0,
                        "block {}: the sweep took coin {} off the coin set, and it held {} with {} set aside; only a coin set aside whole one date ago is taken",
                        tip.height,
                        record.key,
                        shown(was.amount.units()),
                        shown(was.held_units)
                    );
                    taken_whole += 1;
                    taken_whole_at.insert(tip.height);
                }
                Some(now) => {
                    assert!(
                        now.amount.units() + now.held_units == was.amount.units(),
                        "block {}: a coin of {} was swept and now holds {} with {} set aside; the two must make what it held, the part being set aside for its owner and not taken",
                        tip.height,
                        shown(was.amount.units()),
                        shown(now.amount.units()),
                        shown(now.held_units)
                    );
                    assert!(
                        now.age == tip.height && now.recipient == was.recipient,
                        "block {}: a swept coin has age {} and owner {}; want age {} and its owner unchanged",
                        tip.height,
                        now.age,
                        now.recipient,
                        tip.height
                    );
                }
            }
            expired += was.held_units;
            if was.held_units > 0 {
                gone_to_vault += 1;
                gone_to_vault_at.insert(tip.height);
            }
            if let Some(now) = now
                && now.held_units > 0
            {
                set_aside += 1;
                set_aside_at.insert(tip.height);
            }
        }
        // Which coins the sweep must have touched is worked out here from
        // the coins themselves, not from the sweep's own record. A coin that
        // was there before the block, was not spent in it, and was made or
        // last swept one interval ago is due, every one. A due coin with an
        // amount has a fifth of it rounded down set aside, or all of it if
        // less than the smallest coin would be left. A due coin with no
        // amount left is taken off the coin set. Every other coin is exactly
        // as it was.
        let recorded_by_sweep: HashSet<&str> = swept.iter().map(|r| r.key.as_str()).collect();
        let interval = network.economics.sweep_interval_blocks;
        let smallest = network.minimum_output_units();
        for (key, was) in &before {
            if spent_here.contains(key) {
                continue;
            }
            let now = after.get(key);
            let mut new_part = was.amount.units() / 5;
            if was.amount.units() - new_part < smallest {
                new_part = was.amount.units();
            }
            let due = tip.height - interval >= 1 && was.age == tip.height - interval;
            let recorded = recorded_by_sweep.contains(key.as_str());
            assert!(
                due == recorded,
                "block {}: coin {key} ({} with {} set aside, age {}) due: {due}, swept: {recorded}",
                tip.height,
                shown(was.amount.units()),
                shown(was.held_units),
                was.age
            );
            if !due {
                assert!(
                    now == Some(was),
                    "block {}: coin {key} was not due and was not spent, and it changed from {was:?} to {now:?} (still there: {})",
                    tip.height,
                    now.is_some()
                );
                continue;
            }
            if was.amount.units() == 0 {
                assert!(
                    now.is_none(),
                    "block {}: coin {key} had no amount left, all of it set aside one date ago, and it is still in the coin set",
                    tip.height
                );
                continue;
            }
            let left = was.amount.units() - new_part;
            assert!(
                now.is_some_and(|now| now.held_units == new_part && now.amount.units() == left),
                "block {}: a coin of {} units was left {} with {} set aside (still there: {}); want {left} with {new_part} (a fifth rounded down, or all of it if less than the smallest coin would be left)",
                tip.height,
                was.amount.units(),
                now.map_or(0, |now| now.amount.units()),
                now.map_or(0, |now| now.held_units),
                now.is_some()
            );
            if new_part == was.amount.units() {
                set_aside_whole += 1;
            }
        }
        // The vault after the block: what it held, less its payout, plus
        // the fifths whose seven years were up, plus what the block did not
        // claim. Nothing else: no part of a fee goes to it.
        let accounting = network.account_for_block(tip.height, fees, vault_before);
        let claimed: i64 = tip.transactions[0]
            .outputs
            .iter()
            .map(|output| output.amount.units())
            .sum();
        let want =
            accounting.vault_after_units + expired + accounting.miner_allowance_units() - claimed;
        assert!(
            chain.vault_units() == want,
            "block {}: the vault holds {}; want {} ({} set aside one date ago went to it, and no fifth set aside at this block)",
            tip.height,
            shown(chain.vault_units()),
            shown(want),
            shown(expired)
        );
        if accounting.vault_payout_units > 0 {
            vault_paid_out = true;
        }
        conserved(&chain, &format!("after block {}", tip.height));
        fingerprints.insert(tip.height, coin_set_fingerprint(&chain));

        // Now and then, take some blocks off and put them back.
        if step % 9 == 0 {
            let mut depth = i64::try_from(1 + random.intn(8)).unwrap();
            if depth > tip.height {
                depth = tip.height;
            }
            for h in (tip.height - depth + 1)..=tip.height {
                if set_aside_at.contains(&h) {
                    rollbacks_over_setting_aside += 1;
                }
                if gone_to_vault_at.contains(&h) {
                    rollbacks_over_expiry += 1;
                }
                if taken_back_at.contains(&h) {
                    rollbacks_over_taking_back += 1;
                }
                if taken_whole_at.contains(&h) {
                    rollbacks_over_taking_whole += 1;
                }
            }
            let removed = chain.roll_back_to(tip.height - depth);
            let got = chain.chain.height();
            assert!(
                got == tip.height - depth,
                "a rollback of {depth} blocks from {} stopped at {got}",
                tip.height
            );
            conserved(
                &chain,
                &format!("after rolling back {depth} blocks from {}", tip.height),
            );
            assert!(
                coin_set_fingerprint(&chain) == fingerprints[&(tip.height - depth)],
                "rolling back to block {} did not give back the coins that were there at block {}",
                tip.height - depth,
                tip.height - depth
            );
            chain.restore(tip.height - depth, &removed);
            assert!(
                chain.tip().hash == tip.hash,
                "putting {depth} blocks back did not reach the same tip"
            );
            assert!(
                coin_set_fingerprint(&chain) == fingerprints[&tip.height],
                "putting {depth} blocks back did not give back the same coins"
            );
            rollbacks += 1;
        }
    }

    // The run must really have exercised what it claims to.
    let tip = chain.tip();
    let emission_end = network.economics.emission_end_height();
    assert!(
        !(tip.height <= emission_end
            || transfers_made < 10
            || under_claimed == 0
            || !vault_paid_out
            || rollbacks < 5),
        "the run did not cover enough: height {} (emission ends {emission_end}), {transfers_made} transfers, {under_claimed} under-claimed blocks, vault paid out {vault_paid_out}, {rollbacks} rollbacks",
        tip.height
    );
    assert!(
        !(set_aside < 5
            || taken_back < 3
            || gone_to_vault < 3
            || rollbacks_over_setting_aside < 1
            || rollbacks_over_expiry < 1
            || taken_back_with_a_fee < 2
            || taken_back_by_the_keeper < 1
            || rollbacks_over_taking_back < 1),
        "the run did not cover enough of the fifths set aside: {set_aside} set aside, {taken_back} taken back by spending the coin ({taken_back_with_a_fee} of them in a transfer that paid a fee, {taken_back_by_the_keeper} by the keeper's renewals), {gone_to_vault} gone to the vault at the next date, {rollbacks_over_setting_aside} rollbacks over a block that set one aside, {rollbacks_over_expiry} over a block that sent one to the vault, {rollbacks_over_taking_back} over a block that took one back"
    );
    assert!(
        !(crumbs_paid < 3
            || set_aside_whole < 3
            || taken_whole < 3
            || rollbacks_over_taking_whole < 1),
        "the run did not cover enough of the coins too small to lose a fifth: {crumbs_paid} paid, {set_aside_whole} times one was set aside whole, {taken_whole} taken off the coin set at the next date, {rollbacks_over_taking_whole} rollbacks over a block that took one"
    );
    println!(
        "height {}, {transfers_made} transfers, {under_claimed} under-claimed blocks, {rollbacks} rollbacks, vault {}; fifths: {set_aside} set aside, {taken_back} taken back ({taken_back_with_a_fee} with a fee, {taken_back_by_the_keeper} by the keeper), {gone_to_vault} gone to the vault; small coins: {crumbs_paid} paid, {set_aside_whole} set aside whole, {taken_whole} taken off the coin set; rollbacks over setting aside {rollbacks_over_setting_aside}, over expiry {rollbacks_over_expiry}, over taking back {rollbacks_over_taking_back}, over taking a small coin {rollbacks_over_taking_whole}",
        tip.height,
        shown(chain.vault_units())
    );
}
