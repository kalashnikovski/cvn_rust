//! The pool's reading of the chain: the blocks it found are counted when
//! they are deep enough, and a transfer its address sent that its record
//! does not know is taken in as a payment, so that nobody is paid twice.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cvn_pool::backup::restore_backup;
use cvn_pool::chain::{Chain, SeenBlock, SeenTransfer, read_chain, settle};
use cvn_pool::check::check_record_file;
use cvn_pool::payments::{PaymentState, Pays, Spent};
use cvn_pool::{Account, BlockState, Found, Part, PoolRecord};

/// How many blocks must stand on a block before it counts, in these tests.
const DEPTH: i64 = 3;

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("a folder for the test")
}

fn record_in(folder: &Path) -> PathBuf {
    folder.join("pool_devnet.db")
}

/// A chain a test builds by hand.
#[derive(Default)]
struct Built {
    blocks: Mutex<Vec<SeenBlock>>,
    changing: Mutex<bool>,
}

impl Built {
    /// A chain of plain blocks from 1 to `tip`, called `h1`, `h2` and so on.
    fn to(tip: i64) -> Self {
        let chain = Built::default();
        chain.grow_to(tip);
        chain
    }

    fn grow_to(&self, tip: i64) {
        let mut blocks = self.blocks.lock().unwrap();
        while (blocks.len() as i64) < tip {
            let height = blocks.len() as i64 + 1;
            let prev_hash = blocks
                .last()
                .map(|block| block.hash.clone())
                .unwrap_or_else(|| "h0".to_string());
            blocks.push(SeenBlock {
                height,
                hash: format!("h{height}"),
                prev_hash,
                reward_tx: format!("reward-of-{height}"),
                transfers: Vec::new(),
            });
        }
    }

    /// Adds a block that carries a transfer.
    fn grow_with(&self, transfer: SeenTransfer) -> i64 {
        let tip = self.blocks.lock().unwrap().len() as i64 + 1;
        self.grow_to(tip);
        self.blocks.lock().unwrap()[tip as usize - 1]
            .transfers
            .push(transfer);
        tip
    }

    /// Takes off every block from `height` up and puts others in their
    /// place, up to `tip`.
    fn replace_from(&self, height: i64, tip: i64) {
        let mut blocks = self.blocks.lock().unwrap();
        blocks.truncate(height as usize - 1);
        while (blocks.len() as i64) < tip {
            let height = blocks.len() as i64 + 1;
            let prev_hash = blocks.last().unwrap().hash.clone();
            blocks.push(SeenBlock {
                height,
                hash: format!("other{height}"),
                prev_hash,
                reward_tx: format!("other-reward-of-{height}"),
                transfers: Vec::new(),
            });
        }
    }
}

impl Chain for Built {
    fn tip_height(&self) -> i64 {
        self.blocks.lock().unwrap().len() as i64
    }

    fn block_at(&self, height: i64) -> Option<SeenBlock> {
        let blocks = self.blocks.lock().unwrap();
        usize::try_from(height - 1)
            .ok()
            .and_then(|place| blocks.get(place).cloned())
    }

    fn changing(&self) -> bool {
        *self.changing.lock().unwrap()
    }
}

/// The pool found block 7: 60 to ANN, paid by the block itself, and 40 to
/// BEN, which went to the pool's output, the second of the reward.
fn found_at_7(record: &PoolRecord) {
    let part = |address: &str, units: i64, in_block: bool| Part {
        address: address.to_string(),
        units,
        work: units,
        in_block,
    };
    record
        .add_block(Found {
            height: 7,
            hash: "h7".to_string(),
            at: 100,
            finder: "ANN".to_string(),
            difficulty: 50,
            reward_units: 100,
            window_work: 100,
            parts: vec![part("ANN", 60, true), part("BEN", 40, false)],
            pool_output: 1,
            pool_units: 40,
        })
        .expect("the block is recorded");
}

/// A transfer the pool's address sent by hand: the coin block 7 paid the
/// pool, 25 of it to BEN and 9 to CAT, 3 back to the pool, and a fee of 3.
fn by_hand() -> SeenTransfer {
    let pays = |recipient: &str, units: i64| Pays {
        recipient: recipient.to_string(),
        units,
    };
    SeenTransfer {
        id: "by-hand".to_string(),
        sender: "POOL".to_string(),
        fee_units: 3,
        inputs: vec![Spent {
            txid: "reward-of-7".to_string(),
            index: 1,
            units: 40,
        }],
        outputs: vec![pays("BEN", 25), pays("CAT", 9), pays("POOL", 3)],
    }
}

#[test]
fn a_block_the_pool_found_counts_when_enough_blocks_stand_on_it_and_not_before() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(9);

    let settled = settle(&record, &chain, DEPTH);
    assert_eq!((settled.confirmed, settled.lost), (0, 0));
    assert!(settled.said.is_empty());
    assert_eq!(record.waiting_blocks().len(), 1);

    // Not while the chain is being changed under it.
    chain.grow_to(10);
    *chain.changing.lock().unwrap() = true;
    assert_eq!(settle(&record, &chain, DEPTH).confirmed, 0);
    *chain.changing.lock().unwrap() = false;

    let settled = settle(&record, &chain, DEPTH);
    assert_eq!((settled.confirmed, settled.lost), (1, 0));
    assert_eq!(
        settled.said,
        vec![
            "✅ [POOL] Block #7 counts: 3 blocks stand on it. It paid 0.0000006 CVN to 1 address(es) itself, and 0.0000004 CVN is now owed to 1 more."
        ]
    );
    assert_eq!(record.account("BEN", 50).0.owed, 40);
    // The coin is the one the chain's block made for the pool.
    assert_eq!(record.coins()[0].txid, "reward-of-7");
    // Counted once.
    assert_eq!(settle(&record, &chain, DEPTH).confirmed, 0);
}

#[test]
fn a_block_whose_place_another_took_is_lost_and_nothing_is_owed_for_it() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(8);
    chain.replace_from(7, 10);

    let settled = settle(&record, &chain, DEPTH);
    assert_eq!((settled.confirmed, settled.lost), (0, 1));
    assert_eq!(
        settled.said,
        vec!["⚠️ [POOL] Block #7 was replaced by another block. Nothing is owed for it."]
    );
    assert_eq!(record.account("BEN", 50).0, Account::default());
    assert!(record.coins().is_empty());
    assert_eq!(record.view(50, 100, 10).blocks[0].state, BlockState::Lost);
}

#[test]
fn a_block_is_not_counted_while_the_chain_shows_no_reward_for_it() {
    // The Go program counts it with no coin, and its record owes more
    // than it holds from then on.
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(10);
    chain.blocks.lock().unwrap()[6].reward_tx = String::new();

    let settled = settle(&record, &chain, DEPTH);
    assert_eq!((settled.confirmed, settled.lost), (0, 0));
    assert_eq!(
        settled.said,
        vec![
            "⚠️ [POOL] Block #7 could not be settled in the pool's record: the chain's block at its height shows no reward"
        ]
    );
    assert_eq!(record.waiting_blocks().len(), 1);
}

#[test]
fn a_transfer_the_record_does_not_know_is_taken_in_once_it_is_deep_enough() {
    let folder = folder();
    let path = record_in(folder.path());
    let record = PoolRecord::open(&path, 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(10);
    assert_eq!(settle(&record, &chain, DEPTH).confirmed, 1);

    // The first reading goes back to the record's first block.
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 200);
    assert_eq!((reading.taken_in, reading.read_to_tip), (0, true));
    assert!(reading.said.is_empty());
    assert_eq!(record.read_to(), 10);

    // Somebody with the pool's key sends a transfer by hand.
    assert_eq!(chain.grow_with(by_hand()), 11);
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 201);
    assert_eq!((reading.taken_in, reading.read_to_tip), (0, true));
    assert_eq!(
        reading.said,
        vec![
            "⚠️ [POOL] The pool's address has sent 1 transfer(s) that the pool's record does not know of, the first in block #11. No payment is prepared until each is 3 blocks deep and has been taken into the record, so that nobody is paid twice."
        ]
    );
    assert_eq!(record.unknown_transfers().len(), 1);
    // The file never says more than is safe to start again from.
    assert_eq!(record.read_to(), 10);

    // Two blocks on it: it waits, and nothing is said a second time.
    chain.grow_to(13);
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 202);
    assert_eq!(reading.taken_in, 0);
    assert!(reading.said.is_empty());
    assert_eq!(record.read_to(), 10);
    assert_eq!(record.account("BEN", 50).0.owed, 40);

    // Three: it is taken in.
    chain.grow_to(14);
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 203);
    assert_eq!((reading.taken_in, reading.read_to_tip), (1, true));
    assert_eq!(
        reading.said,
        vec![
            "📒 [POOL] Transfer by-hand, sent from the pool's address in block #11, was not in the pool's record and has been taken into it as payment 1: 0.00000037 CVN to 2 address(es). 0.0000001 CVN of it was more than the record said those addresses were owed."
        ]
    );
    assert!(record.unknown_transfers().is_empty());
    assert!(record.knows_transfer("by-hand"));
    assert_eq!(record.read_to(), 14);

    // The fee of 3 falls on the two addresses paid, the odd unit on the
    // first. BEN was owed 40 and 27 comes off it. CAT was owed nothing: the
    // 10 is beyond what the record knew, and nobody is asked for it back.
    assert_eq!(
        record.account("BEN", 50).0,
        Account {
            earned: 40,
            owed: 13,
            paid: 27,
            ..Account::default()
        }
    );
    assert_eq!(
        record.account("CAT", 50).0,
        Account {
            earned: 10,
            paid: 10,
            ..Account::default()
        }
    );
    let payment = record.payments(10).remove(0);
    assert_eq!(payment.serial, 1);
    assert_eq!(payment.state, PaymentState::Settled);
    assert!(payment.from_chain);
    assert_eq!((payment.fee_units, payment.change_units), (3, 3));
    assert_eq!(
        (payment.mined_at_height, payment.mined_in_block.as_str()),
        (11, "h11")
    );
    let lines: Vec<(&str, i64, i64, i64)> = payment
        .lines
        .iter()
        .map(|line| {
            (
                line.address.as_str(),
                line.debit,
                line.receives,
                line.beyond,
            )
        })
        .collect();
    assert_eq!(lines, vec![("BEN", 27, 25, 0), ("CAT", 10, 9, 10)]);
    // The coin it spent is gone, and what it sent back to the pool is the
    // pool's again.
    let coins = record.coins();
    assert_eq!(coins.len(), 1);
    assert_eq!(
        (coins[0].txid.as_str(), coins[0].index, coins[0].units),
        ("by-hand", 2, 3)
    );

    // Read again from the start, it is not taken in twice; and the record
    // adds up.
    drop(record);
    let report = check_record_file(&path).expect("the record adds up");
    assert_eq!((report.payments, report.payments_under_way), (1, 0));
    assert_eq!((report.owed_units, report.paid_units), (13, 37));
    assert_eq!(report.read_to, 14);
    let record = PoolRecord::open(&path, 300).expect("the record again");
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 301);
    assert_eq!(reading.taken_in, 0);
    assert!(reading.said.is_empty());
    assert_eq!(record.payments(10).len(), 1);
    assert_eq!(record.account("BEN", 50).0.owed, 13);
}

#[test]
fn a_transfer_that_waited_in_a_block_that_was_replaced_is_forgotten() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(10);
    settle(&record, &chain, DEPTH);
    read_chain(&record, &chain, "POOL", DEPTH, 200);
    chain.grow_with(by_hand());
    read_chain(&record, &chain, "POOL", DEPTH, 201);
    assert_eq!(record.unknown_transfers().len(), 1);

    // Other blocks take the place of 11 and what stood on it.
    chain.replace_from(11, 15);
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 202);
    assert_eq!((reading.taken_in, reading.read_to_tip), (0, true));
    assert!(record.unknown_transfers().is_empty());
    assert_eq!(record.read_to(), 15);
    assert_eq!(record.account("BEN", 50).0.owed, 40);
}

#[test]
fn a_reading_of_a_chain_that_does_not_hang_together_is_thrown_away() {
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(10);
    settle(&record, &chain, DEPTH);
    read_chain(&record, &chain, "POOL", DEPTH, 200);
    chain.grow_with(by_hand());
    chain.grow_to(12);

    // Block 12 does not follow from block 11: the chain changed while it
    // was being read.
    chain.blocks.lock().unwrap()[11].prev_hash = "something else".to_string();
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 201);
    assert_eq!((reading.taken_in, reading.read_to_tip), (0, false));
    assert!(record.unknown_transfers().is_empty());
    assert_eq!(record.read_to(), 10);

    // Nor is anything read while a download changes the chain.
    chain.blocks.lock().unwrap()[11].prev_hash = "h11".to_string();
    *chain.changing.lock().unwrap() = true;
    assert!(!read_chain(&record, &chain, "POOL", DEPTH, 202).read_to_tip);
    *chain.changing.lock().unwrap() = false;
    assert!(read_chain(&record, &chain, "POOL", DEPTH, 203).read_to_tip);
    assert_eq!(record.unknown_transfers().len(), 1);
}

#[test]
fn a_block_that_has_come_to_count_is_counted_before_a_transfer_is_taken_in() {
    // A payment found in the chain may have paid for the block; counted
    // afterwards, its parts would be owed a second time.
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(10);
    chain.grow_with(by_hand());
    chain.grow_to(14);

    // The block was not settled first.
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 200);
    assert_eq!((reading.taken_in, reading.read_to_tip), (0, true));
    assert_eq!(record.unknown_transfers().len(), 1);

    assert_eq!(settle(&record, &chain, DEPTH).confirmed, 1);
    assert_eq!(read_chain(&record, &chain, "POOL", DEPTH, 201).taken_in, 1);
    assert_eq!(record.account("BEN", 50).0.owed, 13);
}

#[test]
fn a_new_record_reads_from_now_and_one_opened_again_goes_back_a_little() {
    let folder = folder();
    let path = record_in(folder.path());
    let chain = Built::to(10);
    // An older transfer of the pool's address is no business of a record
    // that owes nobody anything.
    chain.blocks.lock().unwrap()[4].transfers.push(by_hand());
    {
        let record = PoolRecord::open(&path, 100).expect("a new record");
        let reading = read_chain(&record, &chain, "POOL", DEPTH, 200);
        assert!(reading.read_to_tip);
        assert!(record.unknown_transfers().is_empty());
        assert_eq!(record.read_to(), 10);
    }
    // A transfer in a block that was read, in a pool stopped since: the
    // record goes back as many blocks as may have been replaced.
    chain.blocks.lock().unwrap()[8]
        .transfers
        .push(SeenTransfer {
            id: "while-stopped".to_string(),
            ..by_hand()
        });
    let record = PoolRecord::open(&path, 300).expect("the record again");
    read_chain(&record, &chain, "POOL", DEPTH, 301);
    let waiting = record.unknown_transfers();
    assert_eq!(waiting.len(), 1);
    assert_eq!(
        (waiting[0].transfer.id.as_str(), waiting[0].height),
        ("while-stopped", 9)
    );
    assert_eq!(record.read_to(), 8);
}

#[test]
fn a_record_that_says_it_read_further_than_the_chain_goes_reads_from_its_first_block() {
    let folder = folder();
    let path = record_in(folder.path());
    let chain = Built::to(20);
    {
        let record = PoolRecord::open(&path, 100).expect("a new record");
        found_at_7(&record);
        settle(&record, &chain, DEPTH);
        read_chain(&record, &chain, "POOL", DEPTH, 200);
        assert_eq!(record.read_to(), 20);
    }
    // The chain it is started on next is shorter, and holds a transfer.
    let chain = Built::to(8);
    chain.grow_with(by_hand());
    chain.grow_to(12);
    let record = PoolRecord::open(&path, 300).expect("the record again");
    assert_eq!(read_chain(&record, &chain, "POOL", DEPTH, 301).taken_in, 1);
    assert_eq!(record.read_to(), 12);
}

#[test]
fn a_copy_does_not_say_how_far_the_chain_was_read_and_neither_does_a_record_put_back() {
    let folder = folder();
    let path = record_in(folder.path());
    let copies = folder.path().join("backups");
    let chain = Built::to(10);
    let record = PoolRecord::open(&path, 100).expect("a new record");
    found_at_7(&record);
    settle(&record, &chain, DEPTH);
    read_chain(&record, &chain, "POOL", DEPTH, 200);
    assert_eq!(record.read_to(), 10);
    let (copy, report) = record
        .write_backup(&copies, 2, 1_795_515_300)
        .expect("a copy is made");
    assert_eq!(report.read_to, 0);

    // The payment is made after the copy, and the copy is put back.
    chain.grow_with(by_hand());
    chain.grow_to(14);
    assert_eq!(read_chain(&record, &chain, "POOL", DEPTH, 201).taken_in, 1);
    drop(record);
    // A record's own file put back, which does say: it is not believed.
    let own = folder.path().join("kept-by-hand.db");
    std::fs::copy(&path, &own).expect("copied");
    assert_eq!(check_record_file(&own).expect("a record").read_to, 14);
    restore_backup(&own, &path, 1_795_515_400).expect("put back");
    assert_eq!(check_record_file(&path).expect("a record").read_to, 0);

    restore_backup(&copy, &path, 1_795_515_500).expect("put back");
    let record = PoolRecord::open(&path, 300).expect("the record again");
    assert_eq!(record.read_to(), 0);
    assert_eq!(record.account("BEN", 50).0.owed, 40);
    // It reads the chain again from its first block and finds the payment.
    assert_eq!(read_chain(&record, &chain, "POOL", DEPTH, 301).taken_in, 1);
    assert_eq!(record.account("BEN", 50).0.owed, 13);
}

#[test]
fn the_owner_is_told_of_a_new_transfer_also_when_another_went_at_the_same_reading() {
    // The Go program counts those waiting before and after, and says
    // nothing when one went and one came.
    let folder = folder();
    let record = PoolRecord::open(record_in(folder.path()), 100).expect("a new record");
    found_at_7(&record);
    let chain = Built::to(10);
    settle(&record, &chain, DEPTH);
    read_chain(&record, &chain, "POOL", DEPTH, 200);
    chain.grow_with(by_hand());
    assert_eq!(
        read_chain(&record, &chain, "POOL", DEPTH, 201).said.len(),
        1
    );

    chain.replace_from(11, 11);
    chain.blocks.lock().unwrap()[10]
        .transfers
        .push(SeenTransfer {
            id: "another".to_string(),
            ..by_hand()
        });
    let reading = read_chain(&record, &chain, "POOL", DEPTH, 202);
    assert_eq!(reading.said.len(), 1, "{:?}", reading.said);
    assert_eq!(record.unknown_transfers()[0].transfer.id, "another");
}

#[test]
fn a_record_made_before_payments_were_kept_is_opened_and_given_their_table() {
    let folder = folder();
    let path = record_in(folder.path());
    {
        let database = redb::Database::create(&path).expect("the file");
        let writing = database.begin_write().expect("a writing");
        for name in ["shares", "blocks", "accounts", "coins", "meta"] {
            let table: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new(name);
            writing.open_table(table).expect("the table");
        }
        let meta: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new("meta");
        writing
            .open_table(meta)
            .expect("the table")
            .insert(b"kind".as_slice(), b"cvn pool record 1".as_slice())
            .expect("written");
        writing.commit().expect("kept");
    }
    drop(PoolRecord::open(&path, 100).expect("the record"));
    assert!(check_record_file(&path).is_ok());
}
