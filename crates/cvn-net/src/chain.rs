//! What networking asks of the chain a node holds.
//!
//! Nothing in this crate reads a chain file or judges a block. The node
//! that owns the chain answers these few questions, and the tests answer
//! them from a list of blocks.

use cvn_core::wire::{Block, Transaction};

/// The chain of the node, as networking sees it.
pub trait Chain {
    /// The height and identifier of the newest block.
    fn tip(&self) -> (i64, String);
    /// The block of the node's own chain at a height, if it holds one.
    fn block_at(&self, height: i64) -> Option<Block>;
    /// Whether the node is changing its own chain at this moment. What it
    /// holds then is half one chain and half another.
    fn is_changing(&self) -> bool;
    /// The work of the chain up to a height, written as a whole number.
    fn work_through(&self, height: i64) -> String;
    /// Runs `read` with the chain held still, so that nothing changes it
    /// between two readings.
    fn held_still(&self, read: &mut dyn FnMut());
}

/// What networking asks of the rest of the node: the chain, what becomes of
/// a block or a transfer that arrived, and the rules of a private node.
/// Each of these is another part of the program.
pub trait Node: Chain + Send + Sync + 'static {
    /// Whether a block that claims to stand on this node's newest block, or
    /// beside it, is certainly one no honest node could pass on: its
    /// difficulty is not the one asked of it, or its proof of work does not
    /// meet it. Checking that costs real time.
    fn block_carries_bad_work(&self, block: &Block) -> bool;
    /// A block came from another node and passed the first look. The node
    /// places it, keeps it for its parent, or compares chains. This runs
    /// on a thread of its own.
    fn block_arrived(&self, block: Block, from: &str);
    /// A transfer came from another node. The node checks it in full,
    /// keeps it and passes it on, or holds the sender to it.
    fn transfer_arrived(&self, transfer: Transaction, from: &str);
    /// Whether this node is private: it asks not to be passed on, and
    /// calls the seeds and the nodes its owner named.
    fn is_private(&self) -> bool;
    /// Whether this node may open a connection to an address.
    fn may_call(&self, address: &str) -> bool;
    /// This node's hello.
    fn hello(&self) -> String;
    /// A node said hello from this address. Once in a while such a node is
    /// called back, to see whether it accepts connections.
    fn consider_calling_back(&self, address: &str);
    /// The list this node gives a node that asks for others, given the
    /// nodes it has heard from.
    fn peers_to_pass_on(&self, heard_from: Vec<String>) -> Vec<String>;
    /// A node this one called answered with a list signed for this
    /// network.
    fn note_answer_from(&self, address: &str);
    /// That list could be read, and this is what it held: the node accepts
    /// connections, unless the list says it is not to be passed on.
    fn note_peer_answered(&self, address: &str, listed: &[String]);
    /// Whether an address is a seed's or one this node's owner named.
    fn is_trusted_address(&self, address: &str) -> bool;
    /// A node answered down a connection this node keeps open to it: it is
    /// remembered for another day.
    fn remember_reachable_peer(&self, address: &str);
    /// A node is not to be remembered: it is this node itself, or a private
    /// node that happened to be within reach.
    fn forget_cached_peer(&self, address: &str);
}
