//! What stands in for networking: the tables of blocks asked for and kept
//! (`cvn_net::relay::Relay`), the standing of addresses
//! (`cvn_net::standing::Standing`), and sending on.
//!
//! Both tables are the real ones. What is faked is only the sending: where
//! `Mesh::broadcast_block` would send a block down the connections, this
//! keeps it in a list, after the same step the mesh makes first
//! (`Relay::remember_block_passed_on`, so that a block is passed on once).
//! A node's standing is held to what came of a block as `Mesh` does, with
//! the moment the machine's clock shows.

#![allow(dead_code)]

use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::chain::Verdict;
use cvn_core::wire::{Block, Transaction};
use cvn_net::line::Line;
use cvn_net::moment::Moment;
use cvn_net::params::NetParams;
use cvn_net::relay::Relay;
use cvn_net::standing::{Standing, never_refused_keys};
use cvn_net::talk::BLOCK_BROADCAST;
use cvn_net::wire::MessageKey;
use cvn_node::Keeper;
use cvn_node::arrivals::{Arrivals, Networking};
use cvn_node::races::Races;

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A node that has nothing against or for anyone, on the development
/// network, which has no seeds of its own.
fn a_fresh_standing() -> Standing {
    let seeds = NetParams::devnet().seed_hosts;
    let never_refused = never_refused_keys(&seeds, &[]);
    Standing::new(move |key| never_refused.contains(key))
}

/// Networking as a test has it.
pub struct RealNeighbours {
    pub relay: Relay,
    pub standing: Mutex<Standing>,
    /// The blocks passed on, in order, each once.
    pub blocks_passed_on: Mutex<Vec<Block>>,
    pub transfers_passed_on: Mutex<Vec<Transaction>>,
    /// What the owner would be told of the standing of addresses.
    pub said: Mutex<Vec<String>>,
    /// Each time the winner of two rivals was to be sent back: to whom,
    /// and the winner's identifier.
    pub winners_sent_back: Mutex<Vec<(String, String)>>,
}

impl RealNeighbours {
    pub fn new() -> Self {
        RealNeighbours {
            relay: Relay::new(),
            standing: Mutex::new(a_fresh_standing()),
            blocks_passed_on: Mutex::new(Vec::new()),
            transfers_passed_on: Mutex::new(Vec::new()),
            said: Mutex::new(Vec::new()),
            winners_sent_back: Mutex::new(Vec::new()),
        }
    }

    /// Go: `peerIsBanned`.
    pub fn is_banned(&self, address: &str) -> bool {
        locked(&self.standing).is_refused(address, Moment::now())
    }

    /// Go: `peerHasGoodRecord`.
    pub fn has_good_record(&self, address: &str) -> bool {
        locked(&self.standing).has_good_record(address, Moment::now())
    }

    /// Go: `banPeer`.
    pub fn ban(&self, address: &str, reason: &str) {
        let said = locked(&self.standing).ban(address, reason, Moment::now());
        if let Some(said) = said {
            locked(&self.said).push(said.to_string());
        }
    }

    /// Go: `noteGoodBlockFrom`.
    pub fn note_good_block_from(&self, address: &str) {
        locked(&self.standing).note_good_block_from(address, Moment::now());
    }

    /// Clears everything held against or for every address, which is what
    /// Go's `forgetSenderStanding` does for one (the tests use one).
    pub fn forget_standing(&self) {
        *locked(&self.standing) = a_fresh_standing();
    }
}

impl Networking for RealNeighbours {
    fn note_announced_block_arrived(&self, hash: &str) -> Option<Duration> {
        self.relay
            .note_announced_block_arrived(hash, Instant::now())
    }

    fn forget_announced_block_arrived(&self, _height: i64, hash: &str) {
        // These tests have no thread that asks the next node in its turn.
        let _ = self.relay.forget_announced_block_arrived(hash);
    }

    fn keep_until_parent(
        &self,
        parent: &str,
        parent_is_held: &dyn Fn() -> bool,
    ) -> Option<Instant> {
        self.relay
            .keep_until_parent(parent, parent_is_held, Instant::now())
    }

    fn done_keeping(&self, parent: &str) {
        self.relay.done_keeping(parent);
    }

    fn hold_sender_to_block(&self, from: &str, height: i64, placed: bool, verdict: Verdict) {
        let said = locked(&self.standing).hold_sender_to_block(
            from,
            height,
            placed,
            verdict,
            Moment::now(),
        );
        if let Some(said) = said {
            locked(&self.said).push(said.to_string());
        }
    }

    fn hold_sender_to_transfer(
        &self,
        from: &str,
        refusal: &str,
        sound_in_itself: &dyn Fn() -> bool,
    ) {
        let said = locked(&self.standing).hold_sender_to_transfer(
            from,
            Some(refusal),
            sound_in_itself,
            Moment::now(),
        );
        if let Some(said) = said {
            locked(&self.said).push(said.to_string());
        }
    }

    /// As `Mesh::broadcast_block` begins: a block is passed on once.
    fn broadcast_block(&self, block: &Block) {
        let payload = format!("{BLOCK_BROADCAST}{}", block.to_json());
        if !self.relay.remember_block_passed_on(&block.hash, &payload) {
            return;
        }
        locked(&self.blocks_passed_on).push(block.clone());
    }

    fn broadcast_transfer(&self, transfer: &Transaction) {
        locked(&self.transfers_passed_on).push(transfer.clone());
    }

    fn send_winner_back(&self, from: &str, winner: &Block) {
        locked(&self.winners_sent_back).push((from.to_string(), winner.hash.clone()));
    }
}

/// A node's arriving blocks, and the networking behind them.
pub struct Arriving {
    pub arrivals: Arc<Arrivals>,
    pub near: Arc<RealNeighbours>,
}

/// The part of a node that takes in what other nodes send, for a keeper.
pub fn arriving(keeper: &Arc<Keeper>) -> Arriving {
    let near = Arc::new(RealNeighbours::new());
    let arrivals = Arc::new(Arrivals::new(
        Arc::clone(keeper),
        Arc::new(Races::new()),
        Arc::clone(&near) as Arc<dyn Networking>,
    ));
    Arriving { arrivals, near }
}

/// A connection this node has open, and its far end, which the test keeps.
/// Go: `connectedPair`, the near end given to the table.
pub fn a_line() -> (Arc<Line>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address");
    let mut tried = 0;
    let near = loop {
        match TcpStream::connect(address) {
            Ok(stream) => break stream,
            Err(error) if tried < 20 => {
                tried += 1;
                let _ = error;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => panic!("the machine would not connect to itself: {error}"),
        }
    };
    let (far, _) = listener.accept().expect("the other end");
    (Line::open(near, &MessageKey::of(&NetParams::devnet())), far)
}
