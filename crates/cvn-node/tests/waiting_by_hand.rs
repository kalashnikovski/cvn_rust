//! The transfers a node keeps waiting, at each limit.
//!
//! These are not translated from Go tests, and not held to an answer of the
//! Go program. That program reads the machine's clock, so nothing can be
//! asked of it at an exact moment, and two transfers never reach it at the
//! very same one. Here the moment is handed in. Every figure and every
//! comparison below was worked out by hand from the Go code named beside
//! it, in `tx_rules.go`, and not from the Rust.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::cell::Cell;
use std::time::{Duration, Instant};

use cvn_core::amount::Amount;
use cvn_core::block::transaction_size_bytes;
use cvn_core::economics::BLOCK_REWARD_RESERVE_BYTES;
use cvn_core::json::GoList;
use cvn_core::network::Network;
use cvn_core::records::height_key;
use cvn_core::transfer::{TransferError, coin_key};
use cvn_core::wire::{Block, Input, Output, Transaction, decode_transfer_from_peer};
use cvn_node::waiting::{
    Candidate, CoinView, FREE_LANE_MIN_AGE_BLOCKS, Lookup, NotAdmitted, Refused, SELECTION_LIFE,
    WAITING_FREE_SHARE, WAITING_MAX_AGE, WAITING_MAX_TRANSACTIONS, Waiting,
    fill_block_from_candidates,
};
use cvn_store::Table;

use common::{
    TestChain, TestKey, cvn, generate_key_pair, signed, signed_test_transfer, start_test_chain,
    start_test_chain_with, test_address,
};
use node::start_test_node;

const NANOSECOND: Duration = Duration::from_nanos(1);

/// The table beside a chain of so many blocks, each of which paid a key of
/// its own one coin of 50 CVN. The coins of the last two blocks are under
/// three blocks old when the next block comes; the others are settled.
struct Beside {
    chain: TestChain,
    waiting: Waiting,
    now: Instant,
    keys: Vec<TestKey>,
    /// The transaction that made each key's coin.
    coins: Vec<String>,
}

fn beside(coins: usize, max: usize) -> Beside {
    beside_on(coins, max, |_| {})
}

/// The same, on a development network that `prepare` has changed.
fn beside_on(coins: usize, max: usize, prepare: impl FnOnce(&mut Network)) -> Beside {
    let mut chain = start_test_chain_with("devnet", prepare);
    let mut timestamp = chain.network().genesis_timestamp + 100;
    let (mut keys, mut made) = (Vec::new(), Vec::new());
    for _ in 0..coins {
        timestamp += 45;
        let key = generate_key_pair();
        let block = chain.extend_test_chain(timestamp, &key.address, &[]);
        made.push(block.transactions[0].id.clone());
        keys.push(key);
    }
    let waiting = Waiting::new();
    waiting.set_max(max);
    waiting.set_free_lane_min_age(3);
    Beside {
        chain,
        waiting,
        // A moment well after the machine started.
        now: Instant::now() + Duration::from_secs(48 * 3600),
        keys,
        coins: made,
    }
}

impl Beside {
    /// A transfer of the nth key's coin that pays so many units as its fee.
    fn spend(&self, n: usize, fee_units: i64) -> Transaction {
        signed_test_transfer(
            self.chain.network(),
            &self.keys[n],
            &self.coins[n],
            cvn("50") - fee_units,
        )
    }

    fn admit(&self, tx: Transaction) -> Result<(), NotAdmitted> {
        let lookup = |key: &str| self.chain.chain.coin(key).cloned();
        self.waiting.admit(
            self.chain.network(),
            tx,
            self.chain.tip().height + 1,
            &lookup,
            self.now,
        )
    }

    fn taken(&self, tx: Transaction) -> String {
        let id = tx.id.clone();
        self.admit(tx)
            .unwrap_or_else(|error| panic!("set-up: the transfer was refused: {error}"));
        id
    }

    fn select(&self, limit: usize) -> Vec<String> {
        let lookup = |key: &str| self.chain.chain.coin(key).cloned();
        self.waiting
            .select_for_block(
                self.chain.network(),
                limit,
                self.chain.tip().height + 1,
                &lookup,
                self.now,
            )
            .0
            .into_iter()
            .map(|tx| tx.id)
            .collect()
    }
}

/// `MempoolMaxAge`, and "if time.Since(arrived) > MempoolMaxAge" in
/// `makeRoomInMempool`: a transfer that has waited two hours exactly keeps
/// its place; a nanosecond more and it makes way for anything, even for a
/// transfer with no claim on a place.
#[test]
fn a_transfer_keeps_its_place_for_two_hours_and_not_a_nanosecond_more() {
    assert_eq!(WAITING_MAX_AGE, Duration::from_secs(7200));
    let mut table = beside(5, 2);
    let first = table.taken(table.spend(0, cvn("1")));
    let second = table.taken(table.spend(1, cvn("1")));
    // A transfer without a fee that spends a young coin.
    let no_claim = table.spend(4, 0);

    table.now += WAITING_MAX_AGE;
    assert_eq!(table.admit(no_claim.clone()), Err(NotAdmitted::Full));
    table.now += NANOSECOND;
    assert_eq!(table.admit(no_claim.clone()), Ok(()));
    // Of the two that have waited too long, the one whose identifier comes
    // first makes way. (The Go program takes whichever its table gives.)
    let (gone, kept) = if first < second {
        (first, second)
    } else {
        (second, first)
    };
    assert!(!table.waiting.holds(&gone));
    assert!(table.waiting.holds(&kept));
    assert!(table.waiting.holds(&no_claim.id));
}

/// The same line in `SelectMempoolTransactionsForBlock`: a transfer that
/// has waited two hours exactly is still put in a block; a nanosecond more
/// and it is dropped.
#[test]
fn a_transfer_is_chosen_for_two_hours_and_dropped_a_nanosecond_later() {
    let mut table = beside(3, 5000);
    let id = table.taken(table.spend(0, cvn("1")));
    table.now += WAITING_MAX_AGE;
    assert_eq!(table.select(10), vec![id.clone()]);
    assert!(table.waiting.holds(&id));
    table.now += NANOSECOND;
    assert_eq!(table.select(10), Vec::<String>::new());
    assert!(!table.waiting.holds(&id), "it is dropped, not passed over");
}

/// `reserved := MempoolMaxTransactions / mempoolFreeShare`: the places kept
/// for transfers without a fee that spend settled coins are a fifth of the
/// table, rounded down. A table of four keeps none; a table of ten keeps
/// two.
#[test]
fn a_fifth_of_the_table_rounded_down_is_kept_for_transfers_without_a_fee() {
    assert_eq!(WAITING_FREE_SHARE, 5);
    assert_eq!(WAITING_MAX_TRANSACTIONS, 5000);
    assert_eq!(FREE_LANE_MIN_AGE_BLOCKS, 1920);

    let table = beside(8, 4);
    for n in 0..4 {
        table.taken(table.spend(n, cvn("1")));
    }
    assert_eq!(
        table.admit(table.spend(4, 0)),
        Err(NotAdmitted::Full),
        "a table of four keeps no place for a transfer without a fee"
    );

    let table = beside(16, 10);
    for n in 0..10 {
        table.taken(table.spend(n, cvn("1") + n as i64));
    }
    assert_eq!(table.admit(table.spend(10, 0)), Ok(()), "the first of two");
    assert_eq!(table.admit(table.spend(11, 0)), Ok(()), "the second of two");
    assert_eq!(
        table.admit(table.spend(12, 0)),
        Err(NotAdmitted::Full),
        "the fifth is taken"
    );
    // The two cheapest paying transfers made way for them.
    let fees: Vec<i64> = table
        .waiting
        .remembered()
        .into_iter()
        .map(|(_, fee, _)| fee)
        .filter(|fee| *fee > 0)
        .collect();
    assert_eq!(fees.len(), 8);
    assert_eq!(*fees.iter().min().unwrap(), cvn("1") + 2);
    // A paying transfer does not take the place of one of them while they
    // hold no more than the fifth ("settledCount > reserved"); it takes
    // the place of a cheaper paying one.
    assert_eq!(table.admit(table.spend(13, cvn("2"))), Ok(()));
    let settled = table
        .waiting
        .remembered()
        .into_iter()
        .filter(|(_, _, settled)| *settled)
        .count();
    assert_eq!(settled, 2);
}

/// `later := func(p pick) bool { return !p.found || arrived.After(p.arrived)
/// || (arrived.Equal(p.arrived) && id > p.id) }`: of two that arrived at the
/// very same moment, the one whose identifier comes last counts as the
/// later. It is the later of the cheapest paying transfers that makes way,
/// the later of the settled ones, and the later of the young ones.
#[test]
fn of_two_that_came_at_the_same_moment_the_later_identifier_makes_way() {
    // Two that pay the same.
    let table = beside(5, 2);
    let a = table.taken(table.spend(0, cvn("1")));
    let b = table.taken(table.spend(1, cvn("1")));
    let (first, last) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(table.admit(table.spend(2, cvn("2"))), Ok(()));
    assert!(table.waiting.holds(&first) && !table.waiting.holds(&last));

    // Two without a fee that spend settled coins, in a table that keeps no
    // place for such: a paying transfer takes the place of the later.
    let table = beside(5, 2);
    let a = table.taken(table.spend(0, 0));
    let b = table.taken(table.spend(1, 0));
    let (first, last) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(table.admit(table.spend(2, cvn("1"))), Ok(()));
    assert!(table.waiting.holds(&first) && !table.waiting.holds(&last));

    // Two without a fee that spend young coins: anything with a claim
    // takes the place of the later.
    let table = beside(5, 2);
    let a = table.taken(table.spend(3, 0));
    let b = table.taken(table.spend(4, 0));
    let (first, last) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(table.admit(table.spend(0, 0)), Ok(()));
    assert!(table.waiting.holds(&first) && !table.waiting.holds(&last));
}

/// The same line, the other way: of two that came a nanosecond apart, the
/// one that came later makes way, whatever their identifiers.
#[test]
fn of_two_that_pay_the_same_the_one_that_came_later_makes_way() {
    for later_one in [0usize, 1] {
        let mut table = beside(5, 2);
        let mut ids = [String::new(), String::new()];
        ids[1 - later_one] = table.taken(table.spend(1 - later_one, cvn("1")));
        table.now += NANOSECOND;
        ids[later_one] = table.taken(table.spend(later_one, cvn("1")));
        assert_eq!(table.admit(table.spend(2, cvn("2"))), Ok(()));
        assert!(table.waiting.holds(&ids[1 - later_one]));
        assert!(!table.waiting.holds(&ids[later_one]));
    }
}

/// `AdmitTransactionToMempool`: the waiting transfers that spend the same
/// coins are taken out before the table is asked whether it is full. An
/// owner who pays more gets the place of their own transfer, even in a
/// table with no room.
#[test]
fn an_owner_who_pays_more_takes_the_place_of_their_own_transfer_in_a_full_table() {
    let table = beside(3, 1);
    let cheap = table.taken(table.spend(0, cvn("1")));
    let dear = table.spend(0, cvn("1") + 1);
    assert_eq!(table.admit(dear.clone()), Ok(()));
    assert!(!table.waiting.holds(&cheap) && table.waiting.holds(&dear.id));
    assert_eq!(table.waiting.len(), 1);
    assert_eq!(table.waiting.fee_of(&dear.id), Some(cvn("1") + 1));
}

/// "if budget := blockTransferBudgetBytes(); budget > 0 &&
/// transactionSizeBytes(tx) > budget": a transfer exactly as large as the
/// room a block has for transfers is taken; one byte less room and it is
/// refused. A network with no limit on its blocks takes any.
#[test]
fn a_transfer_as_large_as_a_blocks_room_is_taken_and_a_byte_less_room_refuses_it() {
    let table = beside(3, 5000);
    let tx = table.spend(0, cvn("1"));
    let size = transaction_size_bytes(table.chain.network(), &tx);
    let lookup = |key: &str| table.chain.chain.coin(key).cloned();
    let admit_with_room = |room: i64| {
        let mut network = table.chain.network().clone();
        network.max_block_bytes = if room == 0 {
            0
        } else {
            room + BLOCK_REWARD_RESERVE_BYTES
        };
        assert_eq!(network.block_transfer_budget_bytes(), room);
        Waiting::new().admit(&network, tx.clone(), 4, &lookup, table.now)
    };
    assert_eq!(admit_with_room(size as i64), Ok(()));
    let refused = admit_with_room(size as i64 - 1);
    assert_eq!(
        refused,
        Err(NotAdmitted::TooLargeForABlock {
            size,
            budget: size as i64 - 1
        })
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        format!(
            "transfer is {size} bytes, more than a block can hold ({})",
            size - 1
        )
    );
    assert_eq!(admit_with_room(0), Ok(()), "no limit on a block");
}

/// The words a wallet is shown.
#[test]
fn the_words_a_transfer_is_refused_with_are_the_go_programs() {
    assert_eq!(NotAdmitted::AlreadyKnown.to_string(), "already known");
    assert_eq!(
        NotAdmitted::PaysNoMoreThanTheOneWaiting {
            waiting_fee_units: 150_000_000
        }
        .to_string(),
        "these coins are already being spent by a waiting transfer; to replace it, pay a higher fee than its 1.5 CVN"
    );
    assert_eq!(
        NotAdmitted::Full.to_string(),
        "mempool is full; a transfer paying a higher fee than the lowest one waiting would be taken"
    );
    assert_eq!(
        NotAdmitted::Transfer(TransferError::NoInputs).to_string(),
        "transfer spends no coins"
    );
}

/// `selectionLife`, and "time.Since(selectionCache.made) > selectionLife":
/// one choice of transfers is used again for five seconds exactly, for the
/// same newest block and the same number of places.
#[test]
fn one_choice_is_used_again_for_five_seconds_and_not_a_nanosecond_more() {
    assert_eq!(SELECTION_LIFE, Duration::from_secs(5));
    let table = beside(3, 5000);
    let made = Cell::new(0);
    let choose = |tip: &str, limit: usize, now: Instant| {
        table.waiting.selection_for_tip(tip, limit, &|| now, || {
            made.set(made.get() + 1);
            (vec![table.spend(0, made.get())], made.get())
        })
    };
    let start = table.now;
    let (first, fee) = choose("aa", 5, start);
    assert_eq!((made.get(), fee), (1, 1));
    assert_eq!(choose("aa", 5, start + SELECTION_LIFE).0, first);
    assert_eq!(made.get(), 1, "at five seconds exactly it is used again");
    assert_eq!(choose("aa", 5, start + SELECTION_LIFE + NANOSECOND).1, 2);
    assert_eq!(made.get(), 2, "a nanosecond more and a new one is made");
    // The five seconds are counted from when a choice was made.
    let again = start + SELECTION_LIFE + NANOSECOND;
    assert_eq!(choose("aa", 5, again + SELECTION_LIFE).1, 2);
    assert_eq!(choose("bb", 5, again).1, 3, "another newest block");
    assert_eq!(choose("bb", 6, again).1, 4, "another number of places");
    assert_eq!(choose("bb", 6, again).1, 4);
    assert_eq!(made.get(), 4);
}

/// `RemoveConfirmedFromMempool`: "for _, tx := range block.Transactions[1:]".
/// A block's first transaction is its reward, and is not looked at; a
/// block with nothing but its reward takes nothing out.
#[test]
fn a_stored_block_takes_its_transfers_out_and_not_its_first_transaction() {
    let table = beside(4, 5000);
    let ids: Vec<String> = (0..3)
        .map(|n| table.taken(table.spend(n, cvn("1"))))
        .collect();
    let waiting_as_made = table.waiting.transactions();
    let transfer = |id: &String| {
        waiting_as_made
            .iter()
            .find(|tx| &tx.id == id)
            .unwrap()
            .clone()
    };
    table.waiting.remove_confirmed(&Block {
        transactions: vec![transfer(&ids[0])].into(),
        ..Block::default()
    });
    assert_eq!(table.waiting.len(), 3, "a block of one transaction");
    table.waiting.remove_confirmed(&Block {
        transactions: vec![transfer(&ids[0]), transfer(&ids[1])].into(),
        ..Block::default()
    });
    assert!(
        table.waiting.holds(&ids[0]),
        "the first is the reward's place"
    );
    assert!(!table.waiting.holds(&ids[1]));
    assert!(table.waiting.holds(&ids[2]));
    // The coins about to be spent are those of what is left.
    let mut pending: Vec<String> = table.waiting.pending_spends().into_iter().collect();
    pending.sort();
    let mut want = vec![coin_key(&table.coins[0], 0), coin_key(&table.coins[2], 0)];
    want.sort();
    assert_eq!(pending, want);
    table.waiting.clear();
    assert!(table.waiting.is_empty());
}

/// `AdmitTransactionToMempool` reads the coins with `bucketLookup`, which
/// takes a coin it cannot read for no coin. So a node whose file is damaged
/// there refuses the transfer as spending a coin that is not there.
#[test]
fn a_coin_that_cannot_be_read_is_no_coin_to_a_transfer_that_waits() {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let timestamp = mined.network().genesis_timestamp + 145;
    let block = mined.extend_test_chain(timestamp, &key.address, &[]);
    let coin = block.transactions[0].id.clone();
    let tx = signed_test_transfer(mined.network(), &key, &coin, cvn("49"));
    let keeper = &mined.node.keeper;
    assert_eq!(keeper.admit_transfer(tx.clone()), Ok(()));
    keeper.waiting.clear();
    keeper
        .with_file(|chain| chain.raw_set(Table::Coins, coin_key(&coin, 0).as_bytes(), Some(b"{")))
        .unwrap();
    let refused = keeper.admit_transfer(tx).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "coin {} does not exist or is already spent",
            coin_key(&coin, 0)
        )
    );
}

/// "for id := range replaced { replacedFees += mempoolEntries[id].fee }" and
/// "if feeUnits <= replacedFees": a transfer that spends the coins of two
/// waiting transfers must pay more than both together. More than the dearer
/// of the two is not enough, and neither is exactly their sum.
#[test]
fn a_transfer_takes_the_place_of_two_only_if_it_pays_more_than_both_together() {
    let mut chain = start_test_chain("devnet");
    let key = generate_key_pair();
    let mut timestamp = chain.network().genesis_timestamp + 100;
    let mut coins = Vec::new();
    for _ in 0..2 {
        timestamp += 45;
        let block = chain.extend_test_chain(timestamp, &key.address, &[]);
        coins.push(block.transactions[0].id.clone());
    }
    let waiting = Waiting::new();
    let now = Instant::now();
    let admit = |tx: Transaction| {
        let lookup = |key: &str| chain.chain.coin(key).cloned();
        waiting.admit(chain.network(), tx, chain.tip().height + 1, &lookup, now)
    };
    let first = signed_test_transfer(chain.network(), &key, &coins[0], cvn("49"));
    let second = signed_test_transfer(chain.network(), &key, &coins[1], cvn("49"));
    let (first_id, second_id) = (first.id.clone(), second.id.clone());
    assert_eq!(admit(first), Ok(()));
    assert_eq!(admit(second), Ok(()));
    // One transfer of both coins, paying so many units.
    let both = |fee_units: i64| {
        let tx = Transaction {
            version: 1,
            public_key: key.public_key.clone(),
            timestamp: 1,
            witness: key.address.clone(),
            inputs: GoList::from(
                coins
                    .iter()
                    .map(|coin| Input {
                        source_tx_id: coin.clone(),
                        index: 0,
                        signature: String::new(),
                        amount_units: cvn("50"),
                    })
                    .collect::<Vec<_>>(),
            ),
            outputs: GoList::from(vec![Output {
                recipient: test_address("recipient"),
                amount: Amount::from_units(cvn("100") - fee_units),
            }]),
            fee: Amount::from_units(fee_units),
            ..Transaction::default()
        };
        signed(chain.network(), tx, &key.private_key)
    };
    for fee_units in [cvn("1") + 1, cvn("1.5"), cvn("2")] {
        assert_eq!(
            admit(both(fee_units)),
            Err(NotAdmitted::PaysNoMoreThanTheOneWaiting {
                waiting_fee_units: cvn("2")
            }),
            "paying {fee_units} units"
        );
        assert_eq!(waiting.len(), 2);
    }
    let dearer = both(cvn("2") + 1);
    let dearer_id = dearer.id.clone();
    assert_eq!(admit(dearer), Ok(()));
    assert!(!waiting.holds(&first_id) && !waiting.holds(&second_id));
    assert!(waiting.holds(&dearer_id));
    assert_eq!(waiting.len(), 1);
}

/// "nextHeight := GetLatestBlockInternal().Index + 1" in
/// `AdmitTransactionToMempool`: whether a transfer without a fee spends
/// settled coins is counted from the height of the block it would go into,
/// which is one above the newest. With three blocks asked for, a coin made
/// in block 1 is settled once the newest block is 3, and not while it is 2.
#[test]
fn a_node_counts_a_coins_age_from_the_height_of_the_next_block_when_it_lets_one_in() {
    for (newest, settled) in [(2i64, false), (3, true)] {
        let mut mined = start_test_node("devnet");
        let key = generate_key_pair();
        let mut timestamp = mined.network().genesis_timestamp + 145;
        let block = mined.extend_test_chain(timestamp, &key.address, &[]);
        assert_eq!(block.height, 1);
        let coin = block.transactions[0].id.clone();
        while mined.tip().height < newest {
            timestamp += 45;
            mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
        }
        let tx = signed_test_transfer(mined.network(), &key, &coin, cvn("50"));
        let id = tx.id.clone();
        let keeper = &mined.node.keeper;
        keeper.waiting.set_free_lane_min_age(3);
        assert_eq!(keeper.admit_transfer(tx), Ok(()));
        assert_eq!(
            keeper.waiting.remembered(),
            vec![(id, 0, settled)],
            "with block {newest} the newest"
        );
    }
}

/// "nextHeight := GetLatestBlockInternal().Index + 1" in
/// `SelectMempoolTransactionsForBlock`: a miner counts the same way. Two
/// transfers without a fee wait, of coins made in blocks 1 and 2, and the
/// one of the younger coin came first. With block 4 the newest both coins
/// are three blocks old for block 5, both are settled, and the one that
/// has waited longest is taken. With block 3 the newest only the older coin
/// is settled, and its transfer is taken before the other.
#[test]
fn a_miner_counts_a_coins_age_from_the_height_of_the_next_block() {
    for (newest, takes_the_younger_coins) in [(3i64, false), (4, true)] {
        let mut mined = start_test_node("devnet");
        let (older, younger) = (generate_key_pair(), generate_key_pair());
        let mut timestamp = mined.network().genesis_timestamp + 145;
        let older_coin = mined
            .extend_test_chain(timestamp, &older.address, &[])
            .transactions[0]
            .id
            .clone();
        timestamp += 45;
        let younger_coin = mined
            .extend_test_chain(timestamp, &younger.address, &[])
            .transactions[0]
            .id
            .clone();
        while mined.tip().height < newest {
            timestamp += 45;
            mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
        }
        let of_younger = signed_test_transfer(mined.network(), &younger, &younger_coin, cvn("50"));
        let of_older = signed_test_transfer(mined.network(), &older, &older_coin, cvn("50"));
        let keeper = &mined.node.keeper;
        keeper.waiting.set_free_lane_min_age(3);
        assert_eq!(keeper.admit_transfer(of_younger.clone()), Ok(()));
        mined.node.clock.move_on(Duration::from_secs(1));
        assert_eq!(keeper.admit_transfer(of_older.clone()), Ok(()));
        let (chosen, fee) = keeper.transfers_for_block(1);
        let want = if takes_the_younger_coins {
            &of_younger.id
        } else {
            &of_older.id
        };
        assert_eq!(
            chosen.iter().map(|tx| &tx.id).collect::<Vec<_>>(),
            vec![want],
            "with block {newest} the newest"
        );
        assert_eq!(fee, 0);
    }
}

/// A file whose coins cannot be looked at at all.
struct NoCoins;

impl CoinView for NoCoins {
    fn look(&self, _read: &mut dyn FnMut(Lookup<'_>)) -> bool {
        false
    }
}

/// "if bUTXO == nil { checkErr = fmt.Errorf("coin database missing") }" in
/// `AdmitTransactionToMempool`, and "if bUTXO == nil { return nil }" in
/// `SelectMempoolTransactionsForBlock`. Where the coins cannot be looked at,
/// a transfer is refused with those words, after it has been asked whether
/// it is held already. A miner is given nothing, and nothing is dropped:
/// not a transfer whose coins could not be found, and not one that has
/// waited too long either, since the Go program drops both inside the look.
#[test]
fn where_the_coins_cannot_be_looked_at_nothing_is_let_in_and_nothing_is_dropped() {
    let mut table = beside(4, 5000);
    let held = table.spend(0, cvn("1"));
    table.taken(held.clone());
    let admit = |tx: Transaction, now: Instant| {
        table.waiting.admit(
            table.chain.network(),
            tx,
            table.chain.tip().height + 1,
            &NoCoins,
            now,
        )
    };
    assert_eq!(admit(held, table.now), Err(NotAdmitted::AlreadyKnown));
    let refused = admit(table.spend(1, cvn("1")), table.now).unwrap_err();
    assert_eq!(refused, NotAdmitted::CoinDatabaseMissing);
    assert_eq!(refused.to_string(), "coin database missing");
    assert_eq!(table.waiting.len(), 1);

    let late = table.now + WAITING_MAX_AGE + NANOSECOND;
    let (chosen, fee) = table.waiting.select_for_block(
        table.chain.network(),
        10,
        table.chain.tip().height + 1,
        &NoCoins,
        late,
    );
    assert!(chosen.is_empty());
    assert_eq!(fee, 0);
    assert_eq!(table.waiting.len(), 1, "nothing is dropped without a look");
    // With the coins to look at, the same moment drops it.
    table.now = late;
    assert!(table.select(10).is_empty());
    assert_eq!(table.waiting.len(), 0);
}

/// "nextHeight := GetLatestBlockInternal().Index + 1": the height comes
/// from the newest block as it is read, and a newest block that cannot be
/// read is an empty block of height nought. A transfer without a fee is
/// then judged for block 1, where no coin is old enough, though the node's
/// chain is four blocks high.
#[test]
fn with_a_newest_block_that_cannot_be_read_the_next_block_is_taken_for_the_first() {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let mut timestamp = mined.network().genesis_timestamp + 145;
    let coin = mined
        .extend_test_chain(timestamp, &key.address, &[])
        .transactions[0]
        .id
        .clone();
    while mined.tip().height < 4 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let tx = signed_test_transfer(mined.network(), &key, &coin, cvn("50"));
    let keeper = &mined.node.keeper;
    keeper.waiting.set_free_lane_min_age(3);
    assert_eq!(keeper.admit_transfer(tx.clone()), Ok(()));
    assert_eq!(
        keeper.waiting.remembered(),
        vec![(tx.id.clone(), 0, true)],
        "set-up: with the newest block readable the coin is settled"
    );
    keeper.waiting.clear();
    keeper
        .with_file(|chain| chain.raw_set(Table::Blocks, height_key(4).as_bytes(), Some(b"{")))
        .unwrap();
    assert_eq!(keeper.admit_transfer(tx.clone()), Ok(()));
    assert_eq!(keeper.waiting.remembered(), vec![(tx.id.clone(), 0, false)]);
}

/// "selectionCache.chosen, selectionCache.fee =
/// SelectMempoolTransactionsForBlock(limit)" and only then
/// "selectionCache.made = time.Now()": the five seconds of a choice begin
/// when it has been made, not when it was asked for. Here choosing takes
/// three seconds. Eight seconds after it was asked for the choice is five
/// seconds old and is used again; a nanosecond later it is made afresh.
#[test]
fn the_five_seconds_of_a_choice_begin_once_it_has_been_made() {
    let table = beside(1, 5000);
    let start = table.now;
    let clock = Cell::new(start);
    let made = Cell::new(0);
    let choose = || {
        table
            .waiting
            .selection_for_tip("the newest block", 10, &|| clock.get(), || {
                made.set(made.get() + 1);
                clock.set(clock.get() + Duration::from_secs(3));
                (Vec::new(), 0)
            });
    };
    choose();
    assert_eq!(made.get(), 1);
    clock.set(start + Duration::from_secs(3) + SELECTION_LIFE);
    choose();
    assert_eq!(made.get(), 1, "five seconds after it was made");
    clock.set(start + Duration::from_secs(3) + SELECTION_LIFE + NANOSECOND);
    choose();
    assert_eq!(made.get(), 2, "a nanosecond more");
}

// ---------------------------------------------------------------------------
// Mended in the Rust program
// ---------------------------------------------------------------------------
//
// The tests below are not worked out from the Go code. Each holds a place
// where the Rust program does otherwise than the Go program, on purpose,
// and names the number the Go program's way has in `PARITY.md`.

impl Beside {
    /// One more block on the chain, which pays somebody else.
    fn one_more_block(&mut self) {
        let timestamp = self.chain.tip().timestamp + 45;
        self.chain
            .extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
}

/// Number 67. A table of five keeps one place for a transfer without a fee
/// that spends settled coins. It holds four paying transfers and one
/// without a fee, whose coin was made in block 6: for block 8 that coin is
/// two blocks old, and three are asked, so the transfer was let in as one
/// that spends young coins. A paying transfer that offers less than every
/// paying one then arrives.
///
/// While the next block is still block 8 the coin is young, and the
/// transfer without a fee makes way for anything with a claim, in both
/// programs. Once block 8 is stored the coin is three blocks old for block
/// 9. The Go program still goes by what it decided when the transfer
/// arrived, and has it make way. The Rust program asks afresh: the transfer
/// now holds the one place kept for such, keeps it, and the newcomer, which
/// pays less than the cheapest paying transfer, finds the table full.
#[test]
fn a_transfer_whose_coins_have_settled_while_it_waited_no_longer_makes_way_first() {
    let set_up = || {
        let table = beside(7, 5);
        let without_fee = table.taken(table.spend(5, 0));
        for n in 0..4 {
            table.taken(table.spend(n, cvn("1") * (n as i64 + 1)));
        }
        assert_eq!(table.chain.tip().height, 7, "set-up");
        assert_eq!(
            table
                .waiting
                .remembered()
                .into_iter()
                .find(|(id, _, _)| *id == without_fee),
            Some((without_fee.clone(), 0, false)),
            "set-up: the coin is young when the transfer arrives"
        );
        (table, without_fee)
    };

    // The next block is still block 8: the coin is young.
    let (table, without_fee) = set_up();
    let newcomer = table.spend(4, cvn("0.5"));
    assert_eq!(table.admit(newcomer.clone()), Ok(()));
    assert!(!table.waiting.holds(&without_fee));
    assert!(table.waiting.holds(&newcomer.id));

    // Block 8 is stored: for block 9 the coin is settled.
    let (mut table, without_fee) = set_up();
    table.one_more_block();
    assert_eq!(table.chain.tip().height, 8, "set-up");
    let newcomer = table.spend(4, cvn("0.5"));
    assert_eq!(table.admit(newcomer.clone()), Err(NotAdmitted::Full));
    assert!(
        table.waiting.holds(&without_fee),
        "the transfer made way though its coin has settled"
    );
    assert!(!table.waiting.holds(&newcomer.id));
    assert_eq!(table.waiting.len(), 5);
    // What was found is remembered.
    assert_eq!(
        table
            .waiting
            .remembered()
            .into_iter()
            .find(|(id, _, _)| *id == without_fee),
        Some((without_fee.clone(), 0, true))
    );
    // One that pays more than the cheapest paying transfer still gets a
    // place, and it is the cheapest paying one that makes way.
    let dearer = table.spend(4, cvn("1") + 1);
    assert_eq!(table.admit(dearer.clone()), Ok(()));
    assert!(table.waiting.holds(&without_fee) && table.waiting.holds(&dearer.id));
    let lowest_fee = table
        .waiting
        .remembered()
        .into_iter()
        .map(|(_, fee, _)| fee)
        .filter(|fee| *fee > 0)
        .min();
    assert_eq!(lowest_fee, Some(cvn("1") + 1));
}

/// Number 67 again: the question is asked afresh only of a transfer that
/// pays no fee. A coin that has gone meanwhile is not old enough, so its
/// transfer still makes way first.
#[test]
fn a_transfer_whose_coin_has_gone_while_it_waited_still_makes_way_first() {
    let mut table = beside(7, 5);
    let without_fee = table.taken(table.spend(5, 0));
    for n in 0..4 {
        table.taken(table.spend(n, cvn("1") * (n as i64 + 1)));
    }
    // Block 8 carries another transfer of the same coin.
    let rival = signed_test_transfer(
        table.chain.network(),
        &table.keys[5],
        &table.coins[5],
        cvn("49"),
    );
    let timestamp = table.chain.tip().timestamp + 45;
    table
        .chain
        .extend_test_chain(timestamp, &test_address("miner"), &[rival]);
    let newcomer = table.spend(4, cvn("0.5"));
    assert_eq!(table.admit(newcomer.clone()), Ok(()));
    assert!(!table.waiting.holds(&without_fee));
    assert!(table.waiting.holds(&newcomer.id));
}

/// Number 67 once more: a full table asks afresh about a waiting transfer
/// at most once for a height, not at every arrival. By hand: the free lane
/// is made so long (20 blocks) that no coin settles within this test, so the
/// transfer without a fee, whose coin was made in the newest block, stays
/// young throughout. It waits beside four paying transfers in a table of
/// five. Newcomers that pay nothing and spend young coins have no claim, so
/// each finds the table full and nothing makes way. The coin of the waiting
/// transfer is looked at only when the question is asked afresh:
/// - it arrived for block 10, so for block 10 it was asked already: two
///   arrivals at that height ask nothing about it;
/// - at block 11 the first arrival asks about it once and the second does
///   not;
/// - at block 12 the same again, so two in all.
#[test]
fn a_full_table_asks_afresh_about_a_waiting_transfer_once_for_a_height() {
    let mut table = beside(9, 5);
    table.waiting.set_free_lane_min_age(20);
    assert_eq!(table.chain.tip().height, 9, "set-up");
    let without_fee = table.taken(table.spend(8, 0));
    for n in 0..4 {
        table.taken(table.spend(n, cvn("1") * (n as i64 + 1)));
    }
    let its_coin = coin_key(&table.coins[8], 0);
    let asked_about_it = Cell::new(0);
    let newcomer = table.spend(4, 0);
    let arrive = |table: &Beside| {
        let lookup = |key: &str| {
            if key == its_coin {
                asked_about_it.set(asked_about_it.get() + 1);
            }
            table.chain.chain.coin(key).cloned()
        };
        let answer = table.waiting.admit(
            table.chain.network(),
            newcomer.clone(),
            table.chain.tip().height + 1,
            &lookup,
            table.now,
        );
        assert_eq!(answer, Err(NotAdmitted::Full));
        assert!(table.waiting.holds(&without_fee), "it made way");
    };

    // For block 10 it was asked when it arrived.
    arrive(&table);
    arrive(&table);
    assert_eq!(asked_about_it.get(), 0, "two arrivals for block 10");
    table.one_more_block();
    arrive(&table);
    assert_eq!(asked_about_it.get(), 1, "the first arrival for block 11");
    arrive(&table);
    assert_eq!(asked_about_it.get(), 1, "the second arrival for block 11");
    table.one_more_block();
    arrive(&table);
    arrive(&table);
    assert_eq!(asked_about_it.get(), 2, "two arrivals for block 12");
}

/// Number 68. The Go program hands the check of a new transfer a list of
/// the coins that waiting transfers are about to spend, without those of
/// any waiting transfer that shares a coin with the new one. The Rust
/// program hands it no list. This holds what must be the same either way:
/// a transfer that spends a coin a waiting transfer spends is told apart
/// by its fee and never refused as spending a coin that is "already being
/// spent", whatever else waits, and a transfer of other coins is let in.
/// (It passes with the list and without it: the list could refuse
/// nothing.)
#[test]
fn nothing_that_waits_refuses_a_new_transfer_as_spending_a_coin_already_being_spent() {
    let table = beside(6, 5000);
    let waiting_one = table.taken(table.spend(0, cvn("1")));
    table.taken(table.spend(1, cvn("2")));
    table.taken(table.spend(2, 0));
    for fee in [0, 1, cvn("1") - 1] {
        assert_eq!(
            table.admit(table.spend(0, fee)),
            Err(NotAdmitted::PaysNoMoreThanTheOneWaiting {
                waiting_fee_units: cvn("1")
            }),
            "paying {fee} units"
        );
    }
    assert_eq!(table.waiting.len(), 3);
    let dearer = table.spend(0, cvn("1") + 1);
    assert_eq!(table.admit(dearer.clone()), Ok(()));
    assert!(!table.waiting.holds(&waiting_one) && table.waiting.holds(&dearer.id));
    // The coins of the others are still about to be spent, and a transfer
    // of yet another coin is let in beside them.
    assert_eq!(table.admit(table.spend(3, 0)), Ok(()));
    assert_eq!(table.waiting.len(), 4);
    let mut pending: Vec<String> = table.waiting.pending_spends().into_iter().collect();
    pending.sort();
    let mut want: Vec<String> = (0..4).map(|n| coin_key(&table.coins[n], 0)).collect();
    want.sort();
    assert_eq!(pending, want);
}

/// A waiting transfer that is nothing but its name, its fee and when it
/// arrived, so many seconds after `start`.
fn made_up(id: &str, fee: i64, start: Instant, arrived_after: u64) -> Candidate {
    Candidate {
        tx: Transaction {
            id: id.to_string(),
            ..Transaction::default()
        },
        fee,
        spent: Vec::new(),
        arrived: start + Duration::from_secs(arrived_after),
        size: 100,
    }
}

/// Number 69. Without lanes (a network that does not sweep) every waiting
/// transfer stands in one list, highest fee first. Of those that pay the
/// same the Go program takes the lowest identifier first; the Rust program
/// takes the one that waited longest, and goes by the identifier only
/// between two that arrived at the same moment. That holds for those that
/// pay nothing too.
///
/// Seven wait. "e" pays 9. "a", "b", "c" and "d" pay 5 and arrived after
/// 30, 20, 10 and 10 seconds. "f" and "g" pay nothing and arrived after 5
/// seconds and 1. So: "e"; then "c" and "d" (the same moment, so by
/// identifier), "b", "a"; then "g", "f".
#[test]
fn without_lanes_of_those_that_pay_the_same_the_one_that_waited_longest_goes_first() {
    let network = common::network("devnet");
    let start = Instant::now() + Duration::from_secs(48 * 3600);
    let waiting = || {
        vec![
            made_up("a", 5, start, 30),
            made_up("b", 5, start, 20),
            made_up("c", 5, start, 10),
            made_up("d", 5, start, 10),
            made_up("e", 9, start, 40),
            made_up("f", 0, start, 5),
            made_up("g", 0, start, 1),
        ]
    };
    let chosen = |limit: usize, lanes: bool| -> Vec<String> {
        fill_block_from_candidates(&network, waiting(), limit, 0, 100, lanes, 3)
            .0
            .into_iter()
            .map(|tx| tx.id)
            .collect()
    };
    // The Go program's answer here is e, a, b, c, d, f, g.
    assert_eq!(chosen(10, false), ["e", "c", "d", "b", "a", "g", "f"]);
    // With room for three, the two that arrived first of those that pay 5
    // are the ones that get in.
    assert_eq!(chosen(3, false), ["e", "c", "d"]);
    // With lanes the paid lane is as in the Go program, by identifier, and
    // those that pay nothing go longest waiting first, as they always did.
    assert_eq!(chosen(10, true), ["e", "a", "b", "c", "d", "g", "f"]);
}

/// Number 93. A transfer that is not taken comes back with the answer of
/// the check of the transfer itself, which was made once, at the door: not
/// sound in itself, or sound and refused for something else. The Go
/// program makes that check a second time when it holds the sender to the
/// transfer.
#[test]
fn a_transfer_that_is_not_taken_comes_back_with_whether_it_was_sound_in_itself() {
    let table = beside(4, 5000);
    let judged = |tx: Transaction| {
        let lookup = |key: &str| table.chain.chain.coin(key).cloned();
        table.waiting.admit_judged(
            table.chain.network(),
            tx,
            table.chain.tip().height + 1,
            &lookup,
            table.now,
        )
    };
    // Sound, and taken.
    let held = table.spend(0, cvn("1"));
    assert_eq!(judged(held.clone()), Ok(()));
    // Sound, and held already.
    assert_eq!(
        judged(held.clone()),
        Err(Refused {
            why: NotAdmitted::AlreadyKnown,
            sound_in_itself: true
        })
    );
    // Sound, and of a coin that is not there.
    let of_no_coin = signed_test_transfer(
        table.chain.network(),
        &table.keys[1],
        "TX_no_such_transaction",
        cvn("49"),
    );
    let refused = judged(of_no_coin).unwrap_err();
    assert!(refused.sound_in_itself);
    assert_eq!(
        refused.why,
        NotAdmitted::Transfer(TransferError::NoSuchCoin(coin_key(
            "TX_no_such_transaction",
            0
        )))
    );
    // Not sound in itself: the amount was changed after it was signed.
    let mut spoilt = table.spend(1, cvn("1"));
    spoilt.outputs.as_mut_slice()[0].amount = Amount::from_units(cvn("48"));
    assert_eq!(
        judged(spoilt.clone()),
        Err(Refused {
            why: NotAdmitted::Transfer(TransferError::IdMismatch),
            sound_in_itself: false
        })
    );
    // And one with nothing in it.
    assert_eq!(
        judged(Transaction::default()),
        Err(Refused {
            why: NotAdmitted::Transfer(TransferError::NoInputs),
            sound_in_itself: false
        })
    );
    // The plain door says the same words and leaves the answer out.
    let lookup = |key: &str| table.chain.chain.coin(key).cloned();
    assert_eq!(
        table.waiting.admit(
            table.chain.network(),
            spoilt,
            table.chain.tip().height + 1,
            &lookup,
            table.now
        ),
        Err(NotAdmitted::Transfer(TransferError::IdMismatch))
    );

    // A node hands the same answer on.
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let timestamp = mined.network().genesis_timestamp + 145;
    let coin = mined
        .extend_test_chain(timestamp, &key.address, &[])
        .transactions[0]
        .id
        .clone();
    let keeper = &mined.node.keeper;
    let sound = signed_test_transfer(mined.network(), &key, &coin, cvn("49"));
    assert_eq!(keeper.admit_transfer_judged(sound.clone()), Ok(()));
    assert_eq!(
        keeper.admit_transfer_judged(sound),
        Err(Refused {
            why: NotAdmitted::AlreadyKnown,
            sound_in_itself: true
        })
    );
    assert_eq!(
        keeper.admit_transfer_judged(Transaction::default()),
        Err(Refused {
            why: NotAdmitted::Transfer(TransferError::NoInputs),
            sound_in_itself: false
        })
    );
}

/// A transfer as it is read from a message in which its size is written as
/// `size` and not as the `0` a node writes.
fn with_its_size_written(tx: &Transaction, size: &str) -> Transaction {
    let written = tx.to_json();
    assert!(written.contains("\"data_size_kb\":0,"), "set-up: {written}");
    let changed = written.replace("\"data_size_kb\":0,", &format!("\"data_size_kb\":{size},"));
    let read = decode_transfer_from_peer(changed.as_bytes()).expect("the message is read");
    assert!(read.size_oddly_written, "set-up: {size} is not noted");
    assert_eq!(read.id, tx.id, "set-up");
    read
}

/// The outside review, round 2, part 1, F-06. A node that had a transfer
/// with its size written `0.0` a block below the height held it plain and
/// put it in the block at the height, while a node that was sent the very
/// same message a block later refused it. Now both take it, and both hold
/// it as they write it. Only what a node cannot write plainly is refused.
#[test]
fn two_nodes_treat_a_size_oddly_written_alike_whichever_side_of_the_height_it_came() {
    let mut early = beside_on(4, 5000, |network| network.plain_sizes_from = Some(6));
    let odd = with_its_size_written(&early.spend(0, cvn("1")), "0.0");
    // One node has it while the next block is block 5.
    assert_eq!(early.admit(odd.clone()), Ok(()));
    early.one_more_block();
    assert_eq!(early.chain.tip().height, 5, "set-up");
    // Another is sent the same message when the next block is block 6.
    let late = Waiting::new();
    let lookup = |key: &str| early.chain.chain.coin(key).cloned();
    assert_eq!(
        late.admit(early.chain.network(), odd.clone(), 6, &lookup, early.now),
        Ok(())
    );
    for waiting in [&early.waiting, &late] {
        let held = waiting.transactions();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].id, odd.id);
        assert!(!held[0].size_oddly_written);
        assert!(held[0].to_json().contains("\"data_size_kb\":0,"));
    }
    // The first puts it in block 6.
    assert_eq!(early.select(10), vec![odd.id.clone()]);

    // Every form this node writes back as `0` is taken at the height, and
    // every form it writes back otherwise is refused there and taken a
    // block lower.
    let other = early.spend(1, cvn("1"));
    for plain_here in ["0.0", "0.00", "1e-400"] {
        let read = with_its_size_written(&other, plain_here);
        assert_eq!(
            Waiting::new().admit(early.chain.network(), read, 6, &lookup, early.now),
            Ok(()),
            "{plain_here}"
        );
    }
    for odd_here in ["-0", "-0.0"] {
        let read = with_its_size_written(&other, odd_here);
        assert_eq!(
            Waiting::new().admit(early.chain.network(), read.clone(), 6, &lookup, early.now),
            Err(NotAdmitted::SizeOddlyWritten),
            "{odd_here}"
        );
        assert_eq!(
            Waiting::new().admit(early.chain.network(), read, 5, &lookup, early.now),
            Ok(()),
            "{odd_here}"
        );
    }
}

/// A rule the Go program does not have yet: from the height a network
/// names (`Network::plain_sizes_from`) no block may carry a transfer whose
/// size was written in a form no node writes. A transfer that arrives is
/// asked about the next block, the one above the newest.
///
/// The network here names block 6. With block 4 the newest, the next block
/// is block 5: a transfer with its size oddly written is let in. With
/// block 5 the newest, the next block is block 6: such a transfer is
/// refused, with words of its own, and is not at fault for it. A transfer
/// with its size plainly written is let in either way.
///
/// What counts is how this node writes the transfer, at any height. A size
/// that came as `0.0` is written back and passed on as `0`: the copy that
/// waits is a plain one, it is let in below the height and at it, it is put
/// in block 6, and the same transfer sent again plainly written is already
/// known. A size that came as `-0` is written back as `-0`: no block can
/// carry it from block 6 on, so it is refused when the next block is block
/// 6, and one let in earlier is dropped when a miner chooses.
#[test]
fn a_transfer_with_its_size_oddly_written_is_let_in_only_below_the_height_a_network_names() {
    let mut table = beside_on(4, 5000, |network| network.plain_sizes_from = Some(6));
    assert_eq!(table.chain.tip().height, 4, "set-up");
    let odd_early = with_its_size_written(&table.spend(0, cvn("1")), "0.0");
    let odd_late = with_its_size_written(&table.spend(1, cvn("1")), "0.0");
    // The same transfer as `odd_late`, written with minus nought.
    let minus_late = with_its_size_written(&table.spend(1, cvn("1")), "-0");
    assert_eq!(minus_late.id, odd_late.id, "set-up");
    let minus_early = with_its_size_written(&table.spend(3, cvn("1")), "-0");
    let plain_early = table.spend(2, cvn("1"));
    assert!(!plain_early.size_oddly_written, "set-up");
    // How this node writes each of them back.
    assert!(odd_early.to_json().contains("\"data_size_kb\":0,"));
    assert!(minus_early.to_json().contains("\"data_size_kb\":-0,"));
    assert!(odd_early.size_is_written_plain() && !minus_early.size_is_written_plain());

    // The next block is block 5.
    assert_eq!(table.admit(odd_early.clone()), Ok(()));
    assert_eq!(table.admit(minus_early.clone()), Ok(()));
    assert_eq!(table.admit(plain_early.clone()), Ok(()));
    // The copies that wait: the one written back as `0` has lost its
    // note, the one written back as `-0` keeps it.
    let noted: Vec<(String, bool)> = table
        .waiting
        .transactions()
        .into_iter()
        .filter(|tx| tx.id != plain_early.id)
        .map(|tx| (tx.id, tx.size_oddly_written))
        .collect();
    let mut want = vec![
        (odd_early.id.clone(), false),
        (minus_early.id.clone(), true),
    ];
    want.sort();
    assert_eq!(noted, want);

    // The next block is block 6.
    table.one_more_block();
    assert_eq!(table.chain.tip().height, 5, "set-up");
    let refused = table.admit(minus_late.clone()).unwrap_err();
    assert_eq!(refused, NotAdmitted::SizeOddlyWritten);
    assert_eq!(
        refused.to_string(),
        "transfer gives its size in a form no node writes, and the next block may not carry such a transfer"
    );
    assert!(!table.waiting.holds(&odd_late.id));
    // The same transfer with its size written `0.0` is let in, and waits
    // as this node writes it: plain. Sent again plainly written, it is
    // the one that waits here.
    assert_eq!(table.admit(odd_late.clone()), Ok(()));
    let waits = table.waiting.transactions();
    let waits = waits.iter().find(|tx| tx.id == odd_late.id).unwrap();
    assert!(!waits.size_oddly_written);
    let mut plain_late = odd_late.clone();
    plain_late.size_oddly_written = false;
    assert_eq!(
        table.admit(plain_late.clone()),
        Err(NotAdmitted::AlreadyKnown)
    );
    // It is refused though it is sound in itself: its sender is held to
    // nothing.
    let lookup = |key: &str| table.chain.chain.coin(key).cloned();
    assert_eq!(
        Waiting::new().admit_judged(
            table.chain.network(),
            minus_late.clone(),
            6,
            &lookup,
            table.now
        ),
        Err(Refused {
            why: NotAdmitted::SizeOddlyWritten,
            sound_in_itself: true
        })
    );
    // One block lower the same table takes it.
    assert_eq!(
        Waiting::new().admit(
            table.chain.network(),
            minus_late.clone(),
            5,
            &lookup,
            table.now
        ),
        Ok(())
    );
    // A neighbour sends back, plainly written, the transfer this node
    // passed on to it as `0`. It is the one that waits here.
    let mut sent_back = odd_early.clone();
    sent_back.size_oddly_written = false;
    assert_eq!(table.admit(sent_back), Err(NotAdmitted::AlreadyKnown));

    // Both that were let in below the height still wait. A miner that
    // fills block 6 takes the one this node holds plain, with the two that
    // came plain, and leaves out and drops the one of minus nought.
    assert!(table.waiting.holds(&odd_early.id), "set-up");
    assert!(table.waiting.holds(&minus_early.id), "set-up");
    let mut chosen = table.select(10);
    chosen.sort();
    let mut want = vec![
        odd_early.id.clone(),
        plain_early.id.clone(),
        plain_late.id.clone(),
    ];
    want.sort();
    assert_eq!(chosen, want);
    assert!(
        table.waiting.holds(&odd_early.id),
        "a transfer this node writes plainly was dropped at the height"
    );
    assert!(
        !table.waiting.holds(&minus_early.id),
        "a transfer no block can carry any more was kept waiting"
    );

    // On a network that names no height nothing changes: such a transfer
    // is let in and chosen, whatever the height.
    let table = beside(8, 5000);
    let mut odd = table.spend(0, cvn("1"));
    odd.size_oddly_written = true;
    assert_eq!(table.chain.network().plain_sizes_from, None);
    assert_eq!(table.admit(odd.clone()), Ok(()));
    assert_eq!(table.select(10), vec![odd.id.clone()]);
    assert!(table.waiting.holds(&odd.id));
}

/// A rule the Go program does not have: from the height a network names
/// (`Network::shared_addresses_from`) two of the three keys of a shared
/// address spend its coins. A transfer that arrives is asked about the
/// next block, as one with its size oddly written is.
///
/// The network here names block 4. While the next block is block 3 such a
/// transfer is refused with words of its own, and its sender is held to
/// nothing, for it is sound in itself. When the next block is block 4 it
/// is let in and chosen. Were the chain taken back below the height while
/// it waited, a miner would leave it out and drop it: no block there can
/// hold it.
#[test]
fn a_transfer_from_a_shared_address_is_let_in_only_from_the_height_a_network_names() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::wallet::{build_shared_transfer, sign_shared_transfer};

    let mut chain = start_test_chain_with("devnet", |network| {
        network.shared_addresses_from = Some(4);
    });
    let keys = [
        generate_key_pair(),
        generate_key_pair(),
        generate_key_pair(),
    ];
    let text = shared_keys_text([
        &keys[0].public_key,
        &keys[1].public_key,
        &keys[2].public_key,
    ])
    .expect("three keys");
    let address = address_of_shared_keys(&text).expect("three keys have an address");
    let mut timestamp = chain.network().genesis_timestamp + 100;
    chain.extend_test_chain(timestamp, &address, &[]);
    timestamp += 45;
    chain.extend_test_chain(timestamp, &test_address("miner"), &[]);
    assert_eq!(chain.tip().height, 2, "set-up");

    let network = chain.network().clone();
    let coins = chain
        .chain
        .spendable_coins(&address, &std::collections::HashSet::new());
    assert_eq!(coins.len(), 1, "set-up");
    let started = build_shared_transfer(
        &network,
        &text,
        &test_address("recipient"),
        cvn("20"),
        cvn("1"),
        &coins,
        1,
    )
    .expect("the transfer is put together");
    let once = sign_shared_transfer(&network, &started, &keys[0].private_key).expect("one signs");
    let tx = sign_shared_transfer(&network, &once, &keys[1].private_key).expect("another signs");

    let lookup = |key: &str| chain.chain.coin(key).cloned();
    let now = Instant::now() + Duration::from_secs(48 * 3600);
    let chosen = |waiting: &Waiting, next_height: i64| -> Vec<String> {
        waiting
            .select_for_block(&network, 10, next_height, &lookup, now)
            .0
            .into_iter()
            .map(|tx| tx.id)
            .collect()
    };

    // The next block is block 3.
    let waiting = Waiting::new();
    let refused = waiting
        .admit_judged(&network, tx.clone(), 3, &lookup, now)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            why: NotAdmitted::SharedAddressesNotYet { from: 4 },
            sound_in_itself: true
        }
    );
    assert_eq!(
        refused.why.to_string(),
        "transfers from a shared address are taken from block 4 on, and the next block is below it; send it again then"
    );
    assert!(!waiting.holds(&tx.id));
    // A transfer with one signature is no transfer at any height.
    assert_eq!(
        waiting.admit_judged(&network, once.clone(), 4, &lookup, now),
        Err(Refused {
            why: NotAdmitted::Transfer(TransferError::SharedSignatureCount(1)),
            sound_in_itself: false
        })
    );

    // The next block is block 4.
    assert_eq!(waiting.admit(&network, tx.clone(), 4, &lookup, now), Ok(()));
    assert_eq!(chosen(&waiting, 4), vec![tx.id.clone()]);

    // Another table took it in the same way, and then the chain went back.
    let taken_back = Waiting::new();
    assert_eq!(
        taken_back.admit(&network, tx.clone(), 4, &lookup, now),
        Ok(())
    );
    assert_eq!(chosen(&taken_back, 3), Vec::<String>::new());
    assert!(!taken_back.holds(&tx.id));

    // The same transfer signed by another two of the three has the same
    // identifier: what is signed is the same, and the identifier is of
    // that. A node holds a waiting transfer by its identifier, so it
    // keeps the signing it was given first and takes the other for one
    // it knows. Whichever a miner holds goes into the block, and then
    // the coin is spent (the third round of outside review, part R9).
    let other = sign_shared_transfer(&network, &once, &keys[2].private_key).expect("a third signs");
    assert_eq!(other.id, tx.id);
    assert_ne!(other.signature, tx.signature);
    assert_eq!(
        waiting.admit_judged(&network, other.clone(), 4, &lookup, now),
        Err(Refused {
            why: NotAdmitted::AlreadyKnown,
            sound_in_itself: true
        })
    );
    assert_eq!(chosen(&waiting, 4), vec![tx.id.clone()]);
    // A table that was given the other signing first keeps that one.
    let elsewhere = Waiting::new();
    assert_eq!(elsewhere.admit(&network, other, 4, &lookup, now), Ok(()));
    assert_eq!(
        elsewhere.admit(&network, tx.clone(), 4, &lookup, now),
        Err(NotAdmitted::AlreadyKnown)
    );

    // One that is sound in itself and spends a coin that is not there is
    // refused for the coin, and its sender is held to nothing: the check
    // of the transfer itself is made once, at the door.
    let nowhere = |_: &str| None;
    let fresh = Waiting::new();
    assert!(matches!(
        fresh.admit_judged(&network, tx.clone(), 4, &nowhere, now),
        Err(Refused {
            why: NotAdmitted::Transfer(TransferError::NoSuchCoin(_)),
            sound_in_itself: true
        })
    ));
}
