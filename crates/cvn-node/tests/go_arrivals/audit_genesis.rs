//! From `audit_genesis_test.go`: the one test that hands a block to
//! `ProcessIncomingWireBlockWithDelay`.

use cvn_core::amount::Amount;
use cvn_core::block::block_hash;
use cvn_core::chain::Verdict;
use cvn_core::genesis::GENESIS_TRANSACTION_ID;
use cvn_core::json::GoList;
use cvn_core::wire::{Block, Output, Transaction};
use cvn_net::mesh::wire_block_passes_the_first_look;

use crate::common::{cvn, test_address};
use crate::neighbours::arriving;
use crate::node::start_test_node;

/// Audit finding: a peer could replace the genesis block. A block at height 0
/// passed the old leading-zeros check, was treated as a sibling of the genesis
/// block, won on a lower identifier, and was stored with every output of every
/// transaction in it, unchecked. That creates coins from nothing.
///
/// Go: TestGenesisBlockCannotBeReplaced
#[test]
fn genesis_block_cannot_be_replaced() {
    // Go: `for _, network := range []string{"devnet"}`.
    let mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let arriving = arriving(&keeper);
    let genesis = keeper.block_at(0).expect("the first block");

    // A rival "genesis" that pays its maker a fortune in a second
    // transaction, ground until its identifier is lower than the
    // real one and starts with the two zeros the old check wanted.
    let mut rival = Block {
        version: 1,
        height: 0,
        timestamp: genesis.timestamp - 1_000_000,
        prev_hash: "0".repeat(64),
        difficulty: 2,
        uncle_hash: "0".repeat(64),
        uncle_miner: "NONE".to_string(),
        transactions: GoList::from(vec![
            Transaction {
                version: 1,
                id: GENESIS_TRANSACTION_ID.to_string(),
                inputs: GoList::from(Vec::new()),
                outputs: GoList::from(Vec::new()),
                ..Transaction::default()
            },
            Transaction {
                version: 1,
                id: "TX_FORGED".to_string(),
                inputs: GoList::from(Vec::new()),
                outputs: GoList::from(vec![Output {
                    recipient: test_address("thief"),
                    amount: Amount::from_units(cvn("1000000")),
                }]),
                ..Transaction::default()
            },
        ]),
        ..Block::default()
    };
    let mut nonce = 0;
    loop {
        rival.nonce = nonce;
        rival.hash = block_hash(mined.network(), &rival);
        if rival.hash.starts_with("00") && rival.hash < genesis.hash {
            break;
        }
        nonce += 1;
    }

    // Go: `VerifyIncomingWireBlock(rival)`, the first look networking
    // takes at a block from another node.
    assert!(
        !wire_block_passes_the_first_look(mined.network(), &rival),
        "a block at height 0 passed the check on arriving blocks"
    );
    assert!(
        keeper.judge(&rival) != Verdict::Sound,
        "a second genesis block was judged valid"
    );
    // Go: `ProcessIncomingWireBlockWithDelay(rival)`.
    arriving.arrivals.block_arrived(rival.clone(), "");
    let stored = {
        let _still = keeper.hold_still();
        keeper.store(&rival)
    };
    assert!(!stored, "a second genesis block was stored");
    let now = keeper.block_at(0).expect("the first block");
    assert!(
        now.hash == genesis.hash,
        "the genesis block was replaced: {:.16} became {:.16}",
        genesis.hash,
        now.hash
    );
    let got = mined.balance_of(&test_address("thief"));
    assert!(got == 0, "{got} units were created from nothing");
    // The real genesis block is still accepted as itself.
    assert!(
        keeper.judge(&genesis) == Verdict::Sound,
        "the real genesis block is no longer judged valid"
    );
}
