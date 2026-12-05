//! Proofs worked out ahead, on a network that has named the height from
//! which a RandomX key's programs are made as published RandomX makes them
//! (`Network::published_randomx_from`; numbers 25, 26, 44 and 45 in
//! `PARITY.md`). No network names one yet.
//!
//! What keeps proofs hands the work to an engine. It must hand on which
//! way was asked for, and must never give a hash kept for one way when
//! the other is asked for.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::RandomX;
use cvn_node::proofs::{Proofs, Wanted};

use common::{start_test_chain_with, test_address};
use support::{NOW, start_node_with};

const AS_GO: [u8; 32] = [0x00; 32];
const PUBLISHED: [u8; 32] = [0xee; 32];

/// An engine whose two hashes differ, and that counts how often each was
/// asked for.
#[derive(Default)]
struct TwoHashes {
    as_go: Arc<AtomicUsize>,
    published: Arc<AtomicUsize>,
}

impl RandomX for TwoHashes {
    fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.as_go.fetch_add(1, Ordering::SeqCst);
        Some(AS_GO)
    }

    fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
        self.published.fetch_add(1, Ordering::SeqCst);
        Some(PUBLISHED)
    }
}

/// Proofs over such an engine, with its two counts.
fn proofs() -> (Proofs, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let engine = TwoHashes::default();
    let (as_go, published) = (Arc::clone(&engine.as_go), Arc::clone(&engine.published));
    (Proofs::new(Box::new(engine), 4), as_go, published)
}

#[test]
fn a_hash_kept_for_one_way_is_not_given_for_the_other() {
    let (proofs, as_go, published) = proofs();
    assert_eq!(proofs.hash(b"a key", b"a blob"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"a blob"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    // Asked again, each comes from what is kept, and is still its own.
    assert_eq!(proofs.hash(b"a key", b"a blob"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"a blob"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
}

#[test]
fn a_proof_worked_out_ahead_is_worked_out_the_way_its_height_asks() {
    let (proofs, as_go, published) = proofs();
    let wanted = |blob: &[u8], published: bool| Wanted {
        key: b"a key".to_vec(),
        blob: blob.to_vec(),
        // Every hash meets it: only the way matters here.
        target: "f".repeat(64),
        published,
    };
    // Three blocks under one key: the height the network named falls
    // between the first and the second.
    let ahead = [
        wanted(b"below", false),
        wanted(b"at", true),
        wanted(b"above", true),
    ];
    assert_eq!(proofs.work_out(&ahead), 3);
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 2)
    );
    // Each is found ready when its block is checked, the way it was asked.
    assert_eq!(proofs.hash(b"a key", b"below"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"at"), Some(PUBLISHED));
    assert_eq!(proofs.hash_published(b"a key", b"above"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (1, 2)
    );
    // Asked the other way, nothing was worked out ahead: the engine is
    // asked, and gives that way's hash.
    assert_eq!(proofs.hash(b"a key", b"at"), Some(AS_GO));
    assert_eq!(proofs.hash_published(b"a key", b"below"), Some(PUBLISHED));
    assert_eq!(
        (
            as_go.load(Ordering::SeqCst),
            published.load(Ordering::SeqCst)
        ),
        (2, 3)
    );
}

// The real path: a node on a network that names a height for published
// RandomX works its proofs out ahead from the blocks it is given. The network
// is mined with RandomX from its first block and names height 5. Worked out
// by hand: a batch of blocks 3 to 12 follows the node's newest block (2).
// Block 4 is below 5 and block 5 is at it, so `Proofs::wanted` must mark the
// proof of block 4 "not published" and the proof of block 5 "published". Then
// the engine is handed the list: blocks 3 and 4 are asked the Go way (two
// questions) and blocks 5 to 12 the published way (eight questions).
#[test]
fn the_proofs_wanted_are_marked_published_from_the_height_the_network_names() {
    #[derive(Clone, Default)]
    struct Counting {
        as_go: Arc<AtomicUsize>,
        published: Arc<AtomicUsize>,
    }
    impl RandomX for Counting {
        fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            self.as_go.fetch_add(1, Ordering::SeqCst);
            Some([0x00; 32])
        }
        fn hash_published(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            self.published.fetch_add(1, Ordering::SeqCst);
            Some([0x00; 32])
        }
    }

    let mut shadow = start_test_chain_with("devnet", |network| {
        network.pow_schedule = vec![PowEra {
            from_height: 0,
            algorithm: PowAlgorithm::RandomX,
            min_difficulty: 1,
            start_difficulty: 0,
        }];
        network.initial_difficulty = 4;
        network.key_epoch_blocks = 4;
        network.key_lag_blocks = 2;
        network.published_randomx_from = Some(5);
    });
    // The blocks are made by an engine that answers at once.
    shadow.use_engine(Box::new(Counting::default()));
    let mut timestamp = shadow.network().genesis_timestamp + 100;
    let mut chain = vec![shadow.tip()];
    for _ in 0..12 {
        timestamp += 45;
        chain.push(shadow.extend_test_chain(timestamp, &test_address("miner"), &[]));
    }
    let engine = Counting::default();
    let node = start_node_with(
        shadow.network().clone(),
        "cvn_devnet.db",
        Box::new(engine.clone()),
        4,
    );
    node.hold(&chain[1]);
    node.hold(&chain[2]);

    let batch = &chain[3..13];
    let keeper = &node.keeper;
    let list = keeper
        .with_chain(|held| keeper.proofs.wanted(held, batch, NOW))
        .expect("the blocks follow the newest");
    assert_eq!(list.len(), 10);
    let marks: Vec<bool> = list.iter().map(|wanted| wanted.published).collect();
    assert_eq!(
        marks,
        [false, false, true, true, true, true, true, true, true, true],
        "blocks 3 and 4 are below height 5, blocks 5 to 12 are at or above it"
    );

    // The engine is asked the way each block's height asks for.
    // (Holding the first two blocks asked it too, so what it was asked
    // before is taken away.)
    let (go_before, published_before) = (
        engine.as_go.load(Ordering::SeqCst),
        engine.published.load(Ordering::SeqCst),
    );
    assert_eq!(keeper.proofs.work_out(&list), 10);
    assert_eq!(engine.as_go.load(Ordering::SeqCst) - go_before, 2);
    assert_eq!(
        engine.published.load(Ordering::SeqCst) - published_before,
        8
    );
}
