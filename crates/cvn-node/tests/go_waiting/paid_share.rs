//! From `paid_share_test.go`: six of its tests, the ones of what this
//! program's own miner chooses. The others are of the rule itself and are in
//! `cvn-core\tests\go_sweep\paid_share.rs` (so is
//! `TestARivalBlockThatBreaksTheRuleChangesNothing`, which the Go file puts
//! among them). The fuzz test (`FuzzABlockFilledFromAnyMempoolKeepsTheRule`)
//! is not a test of the Go suite's `go test` run and is left out.
//!
//! TRANSFERS THAT PAY A FEE MAY FILL AT MOST FOUR FIFTHS OF A BLOCK
//!
//! A rule of the chain since the restart of November 2026. In any block at
//! most 400 transfers may pay a fee (four fifths of the 500 transaction
//! slots), and the transfers that pay may together measure at most four
//! fifths of the block size limit (240,000 of 300,000 bytes). The last fifth
//! can hold only transfers that pay nothing, or stay empty, so a miner gains
//! nothing in fees by leaving free transfers out.
//!
//! The figures in these tests are written out. They are not asked of the
//! code, which would agree with whatever it said.
//!
//! The Go tests of the miner's own block ask `buildBlockContents`, the miner
//! (`selectionForTip(tip.Hash, TxMaxPerBlock-1)` and the reward). Here the
//! choice is `Keeper::transfers_for_block_on(&tip.hash, TX_MAX_PER_BLOCK - 1)`
//! and the block is mined with `mine_test_block`, which pays the reward and
//! the fees of the transfers as the rules allow.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use cvn_core::amount::Amount;
use cvn_core::block::{block_size_bytes, transaction_size_bytes};
use cvn_core::economics::{TX_MAX_OUTPUTS, TX_MAX_PER_BLOCK};
use cvn_core::network::Network;
use cvn_core::transfer::{BlockRuleError, validate_block_transactions};
use cvn_core::wallet::{SpendableCoin, sign_transfer, wallet_input};
use cvn_core::wire::{Block, Output, Transaction};
use cvn_node::waiting::{Candidate, FREE_LANE_MIN_AGE_BLOCKS, fill_block_from_candidates};

use crate::common::{NoRandomX, TestKey, generate_key_pair, network, test_address};
use crate::helpers::{DATED, count_by_prefix, no_fee, of, spendable, waiting};
use crate::node::{Mined, start_test_node_with};

const TEST_PAYING_TRANSFERS_LIMIT: usize = 400;
const TEST_PAYING_BYTES_LIMIT: usize = 240_000;

/// Builds a transfer of one whole coin back to the wallet as `pieces` equal
/// coins, paying exactly `fee_units`. What does not divide goes into the last
/// piece (Go: the `spend` of `shareWallet`).
pub(crate) fn spend(
    mined: &Mined,
    wallet: &TestKey,
    coin: &SpendableCoin,
    pieces: usize,
    fee_units: i64,
) -> Transaction {
    let count = i64::try_from(pieces).expect("a small count");
    let each = (coin.amount.units() - fee_units) / count;
    let mut outputs: Vec<Output> = (0..pieces)
        .map(|_| Output {
            recipient: wallet.address.clone(),
            amount: Amount::from_units(each),
        })
        .collect();
    outputs[pieces - 1].amount =
        Amount::from_units(coin.amount.units() - fee_units - each * (count - 1));
    let tx = sign_transfer(
        mined.network(),
        &wallet.private_key,
        &wallet.public_key,
        &wallet.address,
        vec![wallet_input(coin)],
        outputs,
        fee_units,
        DATED,
    )
    .expect("the transfer is signed");
    assert!(
        tx.fee.units() == fee_units,
        "a transfer built to pay {fee_units} units states a fee of {}",
        tx.fee.units()
    );
    tx
}

/// Starts a devnet node and mines `rewards` blocks to a new wallet, which
/// then holds that many coins of 50 CVN (Go: `chainWithCoins`). `max_block_bytes`
/// is the size limit of a block the network starts with, when given.
fn chain_with_coins(rewards: usize, max_block_bytes: Option<i64>) -> (Mined, TestKey, i64) {
    let mut mined = start_test_node_with("devnet", |network| {
        if let Some(limit) = max_block_bytes {
            network.max_block_bytes = limit;
        }
    });
    let wallet = generate_key_pair();
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..rewards {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &wallet.address, &[]);
    }
    (mined, wallet, timestamp)
}

/// Gives a wallet ten coins of 50 CVN and cuts each into fifty, in one block,
/// so that it holds 500 coins of 1 CVN: enough for a block with every
/// transfer slot used (Go: `chainWithSmallCoins`).
fn chain_with_small_coins(
    max_block_bytes: Option<i64>,
) -> (Mined, TestKey, i64, Vec<SpendableCoin>) {
    let (mut mined, wallet, mut timestamp) = chain_with_coins(10, max_block_bytes);
    let coins = spendable(&mut mined, &wallet.address);
    let cuts: Vec<Transaction> = coins
        .iter()
        .map(|coin| spend(&mined, &wallet, coin, TX_MAX_OUTPUTS, 0))
        .collect();
    timestamp += 45;
    mined.extend_test_chain(timestamp, &test_address("a miner"), &cuts);
    let pieces = spendable(&mut mined, &wallet.address);
    assert!(
        pieces.len() == 500,
        "the wallet holds {} small coins, want 500",
        pieces.len()
    );
    (mined, wallet, timestamp, pieces)
}

/// What the rules say of a block that would follow the newest block: Ok if
/// its transactions are valid, and the reason if they are not (Go:
/// `rulesVerdict`).
fn rules_verdict(mined: &Mined, block: &Block) -> Result<(), BlockRuleError> {
    let keeper = &mined.node.keeper;
    let tip = keeper.tip();
    let vault_before = keeper.with_chain(|chain| chain.vault_units_after(&tip));
    let lookup = |key: &str| keeper.with_chain(|chain| chain.coin(key).ok().flatten());
    validate_block_transactions(mined.network(), block, &lookup, vault_before).map(|_| ())
}

/// Whether a block passes the check and is stored (Go:
/// `ValidateBlockSignatures(block) && SaveBlockToStorageInternal(block)`).
fn checked_and_stored(mined: &Mined, block: &Block) -> bool {
    let keeper = &mined.node.keeper;
    keeper.judge(block) == cvn_core::chain::Verdict::Sound
        && keeper
            .with_file(|chain| chain.store(block.clone(), &NoRandomX))
            .is_ok()
}

/// Fails the test unless the block is refused, for the reason that too much
/// of it pays a fee, by the check a neighbour's block gets and separately by
/// storing (Go: `refusedForPayingTooMuch`).
fn refused_for_paying_too_much(mined: &Mined, block: &Block, what: &str) {
    match rules_verdict(mined, block) {
        Ok(()) => panic!("{what}: the rules found nothing wrong with it"),
        Err(verdict) => assert!(
            verdict.to_string().contains("pay a fee"),
            "{what}: refused, but for another reason: {verdict}"
        ),
    }
    let keeper = &mined.node.keeper;
    assert!(
        keeper.judge(block) != cvn_core::chain::Verdict::Sound,
        "{what}: it passed the check"
    );
    assert!(
        keeper
            .with_file(|chain| chain.store(block.clone(), &NoRandomX))
            .is_err(),
        "{what}: it was stored"
    );
}

/// Counts the transfers in a block's contents that pay a fee, and measures
/// them (Go: `payingPart`).
fn paying_part(network: &Network, transfers: &[Transaction]) -> (usize, usize) {
    transfers
        .iter()
        .filter(|tx| tx.fee.units() > 0)
        .fold((0, 0), |(count, size), tx| {
            (count + 1, size + transaction_size_bytes(network, tx))
        })
}

/// What this program's miner puts in the block that follows the newest block
/// (Go: the transfers of `buildBlockContents`).
fn miners_choice(mined: &Mined) -> Vec<Transaction> {
    let keeper = &mined.node.keeper;
    keeper
        .transfers_for_block_on(&keeper.tip().hash, TX_MAX_PER_BLOCK - 1)
        .0
}

/// What the miner chose is fed to the filling here as candidates would be, so
/// that the rule can be asked of it (Go: `checkFilledBlock`).
fn check_filled_block(
    candidates: &[Candidate],
    chosen: &[Transaction],
    fees: i64,
    limit: usize,
    budget_bytes: i64,
) {
    let by_id: HashMap<&str, &Candidate> = candidates
        .iter()
        .map(|entry| (entry.tx.id.as_str(), entry))
        .collect();
    let (mut paying, mut paying_bytes, mut total_bytes) = (0usize, 0usize, 0usize);
    let mut total_fees = 0i64;
    let mut spent: HashSet<&str> = HashSet::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for tx in chosen {
        let entry = by_id
            .get(tx.id.as_str())
            .filter(|_| !seen.contains(tx.id.as_str()));
        let Some(entry) = entry else {
            panic!(
                "the block holds {}, which was not waiting or is there twice",
                tx.id
            );
        };
        seen.insert(&tx.id);
        for record in &entry.spent {
            assert!(
                spent.insert(&record.key),
                "the block spends coin {} twice",
                record.key
            );
        }
        total_bytes += entry.size;
        total_fees += entry.fee;
        if entry.fee > 0 {
            paying += 1;
            paying_bytes += entry.size;
        }
    }
    assert!(
        paying <= TEST_PAYING_TRANSFERS_LIMIT && paying_bytes <= TEST_PAYING_BYTES_LIMIT,
        "the block holds {paying} paying transfers measuring {paying_bytes} bytes; the rule allows {TEST_PAYING_TRANSFERS_LIMIT} and {TEST_PAYING_BYTES_LIMIT}"
    );
    assert!(
        !(chosen.len() > limit || (budget_bytes > 0 && total_bytes as i64 > budget_bytes)),
        "the block holds {} transfers of {total_bytes} bytes; it was given room for {limit} and {budget_bytes}",
        chosen.len()
    );
    assert_eq!(
        fees, total_fees,
        "the fees were added up as {fees}; the transfers chosen pay {total_fees}"
    );
}

fn fill(
    candidates: Vec<Candidate>,
    limit: usize,
    budget_bytes: i64,
    height: i64,
    lanes: bool,
) -> (Vec<Transaction>, i64) {
    fill_block_from_candidates(
        &network("devnet"),
        candidates,
        limit,
        budget_bytes,
        height,
        lanes,
        FREE_LANE_MIN_AGE_BLOCKS,
    )
}

/// What this program's own miner puts in a block when far more transfers are
/// waiting than fit: never more paying ones than the rule allows, and the
/// block it builds is taken.
///
/// Go: `TestTheMinersOwnCrowdedBlockKeepsTheRuleAndIsTaken`.
#[test]
fn the_miners_own_crowded_block_keeps_the_rule_and_is_taken() {
    let (mut mined, wallet, mut timestamp, pieces) = chain_with_small_coins(None);
    let keeper = mined.node.keeper.clone();
    for (i, piece) in pieces.iter().enumerate() {
        let mut fee = 1 + i as i64; // 450 that pay, each a different fee
        if i >= 450 {
            fee = 0; // and 50 that do not
        }
        if let Err(error) = keeper.admit_transfer(spend(&mined, &wallet, piece, 1, fee)) {
            panic!("a transfer was not taken: {error}");
        }
    }
    timestamp += 45;
    let transfers = miners_choice(&mined);
    let (paying, _) = paying_part(mined.network(), &transfers);
    assert!(
        paying == TEST_PAYING_TRANSFERS_LIMIT && transfers.len() - paying == 50,
        "with 450 paying and 50 free transfers waiting the miner's block holds {paying} paying and {} free; want 400 and 50",
        transfers.len() - paying
    );
    // The 400 that pay the most.
    for tx in &transfers {
        let fee = tx.fee.units();
        assert!(
            !(fee > 0 && fee <= 50),
            "a transfer paying {fee} units was taken ahead of ones paying more"
        );
    }
    let block = mined.mine_test_block(timestamp, &test_address("miner"), &transfers, 0);
    assert!(
        checked_and_stored(&mined, &block),
        "the block this program's miner built was refused: {:?}",
        rules_verdict(&mined, &block)
    );
}

/// The same by bytes: with more large paying transfers waiting than four
/// fifths of a block, the miner takes as many as the rule allows, fills the
/// rest with free ones, and the block is taken.
///
/// Go: `TestTheMinersOwnFullBlockKeepsTheRuleByBytes`.
#[test]
fn the_miners_own_full_block_keeps_the_rule_by_bytes() {
    let (mut mined, wallet, mut timestamp) = chain_with_coins(90, None);
    let keeper = mined.node.keeper.clone();
    let coins = spendable(&mut mined, &wallet.address);
    let mut smallest_paying = 0usize;
    for (i, coin) in coins[..85].iter().enumerate() {
        let mut fee = 1000 + i as i64; // 70 large transfers that pay
        if i >= 70 {
            fee = 0; // and 15 large ones that do not
        }
        let tx = spend(&mined, &wallet, coin, TX_MAX_OUTPUTS, fee);
        let size = transaction_size_bytes(mined.network(), &tx);
        if fee > 0 && (smallest_paying == 0 || size < smallest_paying) {
            smallest_paying = size;
        }
        if let Err(error) = keeper.admit_transfer(tx) {
            panic!("a transfer was not taken: {error}");
        }
    }
    timestamp += 45;
    let transfers = miners_choice(&mined);
    let (paying, paying_bytes) = paying_part(mined.network(), &transfers);
    assert!(
        paying_bytes <= TEST_PAYING_BYTES_LIMIT,
        "the miner's block holds {paying_bytes} bytes of paying transfers, over the limit of {TEST_PAYING_BYTES_LIMIT}"
    );
    assert!(
        paying_bytes + smallest_paying > TEST_PAYING_BYTES_LIMIT,
        "the miner's block holds {paying} paying transfers ({paying_bytes} bytes) and one more would have fitted under the limit of {TEST_PAYING_BYTES_LIMIT}"
    );
    assert!(
        transfers.len() - paying != 0,
        "the miner's block holds no free transfer, though the last fifth had room and free ones were waiting"
    );
    let block = mined.mine_test_block(timestamp, &test_address("miner"), &transfers, 0);
    let size = block_size_bytes(mined.network(), &block);
    assert!(
        size > TEST_PAYING_BYTES_LIMIT,
        "the miner's block is only {size} bytes; with free transfers waiting it should be larger than the paying part may be"
    );
    assert!(
        checked_and_stored(&mined, &block),
        "the block this program's miner built was refused: {:?}",
        rules_verdict(&mined, &block)
    );
}

/// Where a transfer stands in a block makes no difference: free transfers
/// ahead of the paying ones are not counted with them.
///
/// The Go test sets `Params.MaxBlockBytes = 0` after the chain is made. The
/// network of a node is fixed when it starts, so here it starts with no size
/// limit (the blocks made before are far under any limit).
///
/// Go: `TestWithNoSizeLimitTheCountOfPayingTransfersStillHolds`.
#[test]
fn with_no_size_limit_the_count_of_paying_transfers_still_holds() {
    let (mut mined, wallet, mut timestamp, pieces) = chain_with_small_coins(Some(0));
    let paying: Vec<Transaction> = pieces[..401]
        .iter()
        .map(|piece| spend(&mined, &wallet, piece, 1, 1))
        .collect();
    timestamp += 45;
    let over = mined.mine_test_block(timestamp, &test_address("miner"), &paying, 0);
    let at_limit = mined.mine_test_block(timestamp, &test_address("miner"), &paying[..400], 0);
    if let Err(verdict) = rules_verdict(&mined, &at_limit) {
        panic!("with no size limit, a block of 400 paying transfers was refused: {verdict}");
    }
    refused_for_paying_too_much(
        &mined,
        &over,
        "with no size limit, a block of 401 paying transfers",
    );

    // This program's own filling, with no size limit: 400 of 600 small
    // paying transfers, and every one of 300 large ones, which together
    // measure far more than 240,000 bytes.
    const HEIGHT: i64 = 100000;
    let net = mined.network().clone();
    for lanes in [true, false] {
        let small = waiting("P", 600, |i| 1000 + i, HEIGHT, 400);
        let (chosen, _) = fill_block_from_candidates(
            &net,
            small,
            TX_MAX_PER_BLOCK - 1,
            0,
            HEIGHT,
            lanes,
            FREE_LANE_MIN_AGE_BLOCKS,
        );
        assert_eq!(
            chosen.len(),
            400,
            "lanes {lanes}, no size limit: of 600 paying transfers the block holds {}; want 400",
            chosen.len()
        );
        let large = waiting("L", 300, |i| 1000 + i, HEIGHT, 2000);
        let (chosen, _) = fill_block_from_candidates(
            &net,
            large,
            TX_MAX_PER_BLOCK - 1,
            0,
            HEIGHT,
            lanes,
            FREE_LANE_MIN_AGE_BLOCKS,
        );
        assert_eq!(
            chosen.len(),
            300,
            "lanes {lanes}, no size limit: of 300 large paying transfers the block holds {}; want all 300",
            chosen.len()
        );
    }
}

/// A paying transfer too large for what is left of the paying part is passed
/// over, and the smaller paying ones and the free ones behind it still go
/// in, up to the limit exactly.
///
/// Go: `TestAPayingTransferTooLargeForWhatIsLeftIsPassedOver`.
#[test]
fn a_paying_transfer_too_large_for_what_is_left_is_passed_over() {
    const HEIGHT: i64 = 100000;
    let net = network("devnet");
    let budget = net.block_transfer_budget_bytes();
    // By fee, highest first: nine of 29,000 bytes, then twenty of 1,000.
    // Eight large ones are 232,000 bytes; the ninth would pass 240,000;
    // eight small ones then bring the paying part to 240,000 exactly.
    let mut candidates = waiting("L", 9, |i| 5000 + i, HEIGHT, 29000);
    candidates.extend(waiting("S", 20, |i| 1000 + i, HEIGHT, 1000));
    candidates.extend(waiting("F", 30, no_fee, HEIGHT, 1000));
    for lanes in [true, false] {
        let (chosen, fees) = fill(
            candidates.clone(),
            TX_MAX_PER_BLOCK - 1,
            budget,
            HEIGHT,
            lanes,
        );
        check_filled_block(&candidates, &chosen, fees, TX_MAX_PER_BLOCK - 1, budget);
        let counts = count_by_prefix(&chosen);
        assert!(
            of(&counts, "L") == 8 && of(&counts, "S") == 8 && of(&counts, "F") == 30,
            "lanes {lanes}: the block holds {} large paying, {} small paying and {} free; want 8, 8 (240,000 bytes of paying transfers exactly) and all 30 free",
            of(&counts, "L"),
            of(&counts, "S"),
            of(&counts, "F")
        );
    }
}

/// Room the free lane does not use goes to paying transfers, as far as the
/// rule allows and no further.
///
/// Go: `TestPayingTransfersTakeWhatTheFreeLaneLeavesUpToTheRule`.
#[test]
fn paying_transfers_take_what_the_free_lane_leaves_up_to_the_rule() {
    const HEIGHT: i64 = 100000;
    let budget = network("devnet").block_transfer_budget_bytes();
    let rising = |i: i64| 1000 + i;
    // By bytes: 600 paying transfers of 1,200 bytes and nothing free. The
    // paying lane is four fifths of the 294,000 bytes a miner has for
    // transfers, 235,200, which is 196 of them; the rule allows 240,000,
    // which is 200.
    let crowd = waiting("P", 600, rising, HEIGHT, 1200);
    let (chosen, _) = fill(crowd, TX_MAX_PER_BLOCK - 1, budget, HEIGHT, true);
    assert_eq!(
        chosen.len(),
        200,
        "600 paying transfers of 1,200 bytes: the block holds {}; want 200, which is 240,000 bytes",
        chosen.len()
    );
    // By count, in a block with room for ten: the paying lane is eight,
    // and with nothing free waiting the other two go to paying transfers,
    // since ten is far under what the rule allows.
    let (chosen, _) = fill(waiting("P", 600, rising, HEIGHT, 400), 10, 0, HEIGHT, true);
    assert_eq!(
        chosen.len(),
        10,
        "room for ten and only paying transfers waiting: the block holds {}; want 10",
        chosen.len()
    );
}

/// A small generator of numbers, for the made-up pools. Go draws them from
/// `math/rand` with a fixed seed; Rust cannot repeat that run, so the numbers
/// differ from the Go test's and its limits are kept.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
    }

    fn intn(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Made-up mempools of every mixture, with the lanes on and off, small and
/// large limits: what this program chooses for a block never has more paying
/// transfers, or more bytes of them, than the rule allows.
///
/// The numbers differ from the Go test's (see `Random`).
///
/// Go: `TestThisProgramNeverFillsABlockTheRuleRefuses`.
#[test]
fn this_program_never_fills_a_block_the_rule_refuses() {
    const HEIGHT: i64 = 100000;
    let net = network("devnet");
    let budget_full = net.block_transfer_budget_bytes();
    let arrived = Instant::now();
    let mut random = Random(0x2026_1126_2026_1126);
    for round in 0..400usize {
        let count = random.intn(1200) as usize;
        let mostly_paying = random.intn(3) > 0;
        let mostly_large = random.intn(3) == 0;
        let mut candidates: Vec<Candidate> = Vec::with_capacity(count);
        for i in 0..count {
            let id = format!("T{round}-{i:04}");
            let mut fee = 0i64;
            if (mostly_paying && random.intn(10) > 0) || (!mostly_paying && random.intn(3) == 0) {
                fee = 1 + random.intn(100000) as i64;
            }
            let mut size = 300 + random.intn(400) as usize;
            if mostly_large || random.intn(8) == 0 {
                size = 2000 + random.intn(28000) as usize;
            }
            // some settled, some young
            let age = HEIGHT - FREE_LANE_MIN_AGE_BLOCKS - 5 + random.intn(10) as i64;
            let mut coin = format!("coin-of-{id}");
            if i > 0 && random.intn(50) == 0 {
                // now and then two transfers spend the same coin
                coin = candidates[i - 1].spent[0].key.clone();
            }
            candidates.push(Candidate {
                tx: Transaction {
                    id,
                    ..Transaction::default()
                },
                fee,
                size,
                spent: vec![cvn_core::transfer::SpentCoin {
                    key: coin,
                    coin: cvn_core::transfer::Coin {
                        age,
                        ..cvn_core::transfer::Coin::default()
                    },
                }],
                arrived: arrived + Duration::from_secs(random.intn(1000)),
            });
        }
        let limit = [4, 60, TX_MAX_PER_BLOCK - 1][random.intn(3) as usize];
        let budget = [0, 10000, budget_full][random.intn(3) as usize];
        let lanes = round % 2 == 0;
        let (chosen, fees) = fill(candidates.clone(), limit, budget, HEIGHT, lanes);
        check_filled_block(&candidates, &chosen, fees, limit, budget);
    }

    // The plainest case: 600 small transfers that all pay and nothing else
    // waiting. 400 go in and the rest of the block stays empty.
    for lanes in [true, false] {
        let crowd = waiting("P", 600, |i| 1000 + i, HEIGHT, 400);
        let (chosen, fees) = fill(
            crowd.clone(),
            TX_MAX_PER_BLOCK - 1,
            budget_full,
            HEIGHT,
            lanes,
        );
        check_filled_block(&crowd, &chosen, fees, TX_MAX_PER_BLOCK - 1, budget_full);
        assert_eq!(
            chosen.len(),
            TEST_PAYING_TRANSFERS_LIMIT,
            "lanes {lanes}: with 600 paying transfers waiting the block holds {}; want 400, the most that may pay",
            chosen.len()
        );
    }
    // And with free transfers behind them in the same list, as when lanes
    // are off: the paying ones that do not fit are passed over, and the
    // free ones are still reached.
    let mut mixed = waiting("P", 600, |i| 1000 + i, HEIGHT, 400);
    mixed.extend(waiting("F", 200, no_fee, HEIGHT, 400));
    let (chosen, fees) = fill(
        mixed.clone(),
        TX_MAX_PER_BLOCK - 1,
        budget_full,
        HEIGHT,
        false,
    );
    check_filled_block(&mixed, &chosen, fees, TX_MAX_PER_BLOCK - 1, budget_full);
    let counts = count_by_prefix(&chosen);
    assert!(
        of(&counts, "P") == 400 && of(&counts, "F") == 99,
        "without lanes, 600 paying and 200 free waiting: the block holds {} paying and {} free; want 400 and 99",
        of(&counts, "P"),
        of(&counts, "F")
    );
}
