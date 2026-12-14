//! Blocks that came from other nodes and are being placed, or wait to be.
//!
//! A block that comes whole down a connection is placed away from that
//! connection, so that reading goes on. The Go program starts a goroutine
//! for each (`go processWireBlockFrom`), however many come. Here so many are
//! in hand at once, so many of them from one address, and so many bytes in
//! all; and the blocks from one address are placed one after another, by
//! one thread for that address, in the order they came. A block that finds
//! no room is let go: whoever sent it still has it, and an honest one comes
//! again with the next block, or in a pass.
//!
//! Found by the third round of outside review, part R13, N-12: one address
//! sending blocks far above the newest block, which no work is checked of
//! there, had a thread started for each and held their bytes for as long
//! as those threads took.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cvn_core::wire::Block;

/// How many blocks from other nodes are in hand at once.
pub const BLOCKS_IN_HAND: usize = 32;
/// How many of them may be from one address.
pub const BLOCKS_IN_HAND_PER_ADDRESS: usize = 4;
/// How many bytes they may come to between them, as they were sent.
pub const BLOCK_BYTES_IN_HAND: usize = 32 << 20;

/// What is held of the blocks from one address.
#[derive(Default)]
struct FromOne {
    /// Those not begun, in the order they came, each with its size.
    waiting: VecDeque<(Block, usize)>,
    /// How many are in hand: waiting, and the one being placed.
    held: usize,
    /// Whether a thread is placing them.
    placing: bool,
}

#[derive(Default)]
struct Tables {
    from: HashMap<String, FromOne>,
    blocks: usize,
    bytes: usize,
}

/// The blocks in hand, by the name the limits of their senders' addresses
/// are kept by.
#[derive(Default)]
pub struct BlocksInHand {
    tables: Mutex<Tables>,
}

/// Whatever places a block, and the address it came from.
pub type Placer = Arc<dyn Fn(Block, &str) + Send + Sync>;

impl BlocksInHand {
    pub fn new() -> Self {
        BlocksInHand::default()
    }

    fn tables(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a block in, `bytes` long as it was sent, to be placed by
    /// `place` once those that came from the same address before it have
    /// been. It says whether there was room for it.
    pub fn take(self: &Arc<Self>, who: &str, block: Block, bytes: usize, place: Placer) -> bool {
        {
            let mut tables = self.tables();
            let held = tables.from.get(who).map_or(0, |from| from.held);
            if held >= BLOCKS_IN_HAND_PER_ADDRESS
                || tables.blocks >= BLOCKS_IN_HAND
                || tables.bytes.saturating_add(bytes) > BLOCK_BYTES_IN_HAND
            {
                return false;
            }
            tables.blocks += 1;
            tables.bytes += bytes;
            let from = tables.from.entry(who.to_string()).or_default();
            from.held += 1;
            from.waiting.push_back((block, bytes));
            if from.placing {
                return true;
            }
            from.placing = true;
        }
        let (in_hand, who) = (Arc::clone(self), who.to_string());
        let place_all = move || in_hand.place_all_from(&who, &place);
        // A machine that will not start one more thread refuses here; the
        // blocks are then placed by whoever handed this one in.
        let kept = Arc::new(Mutex::new(Some(place_all)));
        let for_thread = Arc::clone(&kept);
        let started = std::thread::Builder::new().spawn(move || {
            let work = for_thread
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(work) = work {
                work();
            }
        });
        if started.is_err() {
            let work = kept.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(work) = work {
                work();
            }
        }
        true
    }

    /// Places the blocks from one address one after another, until none
    /// is left.
    fn place_all_from(&self, who: &str, place: &Placer) {
        loop {
            let next = {
                let mut tables = self.tables();
                let Some(from) = tables.from.get_mut(who) else {
                    return;
                };
                match from.waiting.pop_front() {
                    Some(next) => next,
                    None => {
                        from.placing = false;
                        if from.held == 0 {
                            tables.from.remove(who);
                        }
                        return;
                    }
                }
            };
            let (block, bytes) = next;
            // Given back whatever becomes of the placing.
            struct GivenBack<'a>(&'a BlocksInHand, &'a str, usize);
            impl Drop for GivenBack<'_> {
                fn drop(&mut self) {
                    let mut tables = self.0.tables();
                    tables.blocks = tables.blocks.saturating_sub(1);
                    tables.bytes = tables.bytes.saturating_sub(self.2);
                    let Some(from) = tables.from.get_mut(self.1) else {
                        return;
                    };
                    from.held = from.held.saturating_sub(1);
                    // A placing that failed half-way ends this thread:
                    // what waited behind it is let go, so that the address
                    // is not left with room it can never use.
                    if std::thread::panicking() {
                        let let_go: Vec<usize> =
                            from.waiting.drain(..).map(|(_, bytes)| bytes).collect();
                        from.held = from.held.saturating_sub(let_go.len());
                        from.placing = false;
                        if from.held == 0 {
                            tables.from.remove(self.1);
                        }
                        tables.blocks = tables.blocks.saturating_sub(let_go.len());
                        tables.bytes = tables.bytes.saturating_sub(let_go.iter().sum());
                    }
                }
            }
            let _given_back = GivenBack(self, who, bytes);
            place(block, who);
        }
    }

    /// How many blocks are in hand, and how many bytes they came to.
    pub fn in_all(&self) -> (usize, usize) {
        let tables = self.tables();
        (tables.blocks, tables.bytes)
    }

    /// How many blocks from one address are in hand.
    pub fn of(&self, who: &str) -> usize {
        self.tables().from.get(who).map_or(0, |from| from.held)
    }
}
