//! A node joined to its networking.
//!
//! The Go program keeps everything in tables any part of it can reach. The
//! Rust code keeps the chain in one crate and networking in another, and
//! each asks the other through a short list of questions: networking asks
//! the node about its chain and what to make of a block (`cvn_net::chain`),
//! and the node asks about the other nodes (`Others` in `keeper.rs`). This
//! is where both lists are answered, by one type that holds the chain's
//! keeper, the mesh, what arrives, and what is known of the nodes around.
//!
//! Each answer says which Go function it stands for. Nothing is decided
//! here: every answer is one call to the part that knows.

use std::sync::{Arc, OnceLock, PoisonError, Weak};
use std::time::Instant;

use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::known::{KnownNodes, sync_url};
use cvn_net::mesh::Mesh;
use cvn_net::moment::Moment;
use cvn_net::own::OwnHosts;
use cvn_net::params::NetParams;
use cvn_net::private::{Neighbours, Privacy};
use cvn_net::standing::{Standing, never_refused_keys};
use cvn_net::sync::{Around, Asker, operator_sources_from};
use cvn_store::StoredChain;
use num_bigint::BigUint;

use crate::arrivals::{Arrivals, MeshSide, Networking};
use crate::keeper::{Clock, Keeper, Others};
use crate::races::Races;

/// What an owner chose for a node, as far as joining it to the network
/// needs to know.
#[derive(Debug, Clone, Default)]
pub struct Chosen {
    /// The one address of this machine the node listens at and calls
    /// from, when its network names one. Empty on every published network.
    pub listen_host: String,
    /// Private or public (Go: `setNodePrivate`).
    pub private: bool,
    /// Whether the node serves the network: a seed or a pool (Go:
    /// `setNodeServes`).
    pub serves: bool,
    /// What was given with `--connect`: one host or several, with commas
    /// between.
    pub connect: String,
    /// The nodes listed in the settings file to ask and keep connections
    /// to, in place of the seeds.
    pub in_settings_file: Vec<String>,
    /// The network's further download addresses (Go:
    /// `Params.ExtraSyncURLs`). No network has any.
    pub extra_sync_urls: Vec<String>,
}

/// The one that answers: networking's questions about the node, and the
/// node's questions about the other nodes.
pub struct Joined {
    keeper: OnceLock<Arc<Keeper>>,
    mesh: OnceLock<Weak<Mesh<Joined>>>,
    arrivals: OnceLock<Arc<Arrivals>>,
    /// What is known of the nodes around, and the rules of a private node.
    pub near: Neighbours,
    /// The nodes named with `--connect`, as download addresses (Go:
    /// `operatorSyncSources`).
    operator: Vec<String>,
    /// The seeds' download addresses, and then the network's further ones.
    seed_urls: Vec<String>,
    sync_port: u16,
}

/// A node with its parts joined.
pub struct JoinedNode {
    pub keeper: Arc<Keeper>,
    pub mesh: Arc<Mesh<Joined>>,
    pub arrivals: Arc<Arrivals>,
    pub races: Arc<Races>,
    pub joined: Arc<Joined>,
}

/// Joins a chain file to the networking of its network. Nothing is started:
/// no port is opened and nobody is called. `known` is what the node
/// remembers of other nodes from earlier runs.
///
/// What is left to whoever starts the node, because it is done when things
/// are started and not before: the count of how long the seeds have been
/// quiet begins here, and is begun again just before the first question
/// goes out (`near.privacy.count_seed_silence_from`; Go:
/// `countSeedSilenceFromNow`); the files of refusals and of good records
/// are read; the router's outside address is noted as this node's own; and
/// the list in the settings file is read again when it changes
/// (`near.set_owner_lists`).
#[allow(clippy::too_many_arguments)]
pub fn join(
    chain: StoredChain,
    engine: Box<dyn RandomX + Send + Sync>,
    threads: usize,
    clock: Arc<dyn Clock>,
    database_file: &str,
    net: NetParams,
    chosen: &Chosen,
    known: KnownNodes,
) -> JoinedNode {
    let network: Network = chain.network().clone();
    let operator = operator_sources_from(&chosen.connect, net.sync_port);
    let mut seed_urls: Vec<String> = net
        .seed_hosts
        .iter()
        .map(|host| sync_url(host, net.sync_port))
        .collect();
    seed_urls.extend(chosen.extra_sync_urls.iter().cloned());

    let privacy = Privacy::new(net.clone(), &chosen.listen_host, Vec::new());
    let now = Moment::now();
    privacy.set_private(chosen.private, now);
    privacy.set_serves(chosen.serves);
    let near = Neighbours::new(privacy, known);
    near.set_owner_lists(
        chosen.in_settings_file.clone(),
        &operator,
        &chosen.extra_sync_urls,
    );
    let joined = Arc::new(Joined {
        keeper: OnceLock::new(),
        mesh: OnceLock::new(),
        arrivals: OnceLock::new(),
        near,
        operator,
        seed_urls,
        sync_port: net.sync_port,
    });
    // A seed, and a node the owner named, is never refused. Whom the owner
    // named is asked each time, as the Go program asks it (`isNeverRefused`
    // reads `ownerNamedNodes`): the list in the settings file may change
    // while the node runs.
    //
    // Go: the list holds a node as its owner wrote it, so one named by
    // name, and not by number, is refused like a stranger. That is mended
    // here: the numbers such a name stands for count too, as they were last
    // looked up (number 37 in `PARITY.md`). Nothing is looked up here.
    let standing = {
        let (seeds, joined) = (net.seed_hosts.clone(), Arc::clone(&joined));
        Standing::new(move |key| {
            let privacy = &joined.near.privacy;
            never_refused_keys(&seeds, &privacy.owner_named()).contains(key)
                || privacy.is_number_of_a_named_node(key)
        })
    };
    let keeper = Arc::new(Keeper::new(
        chain,
        engine,
        threads,
        clock,
        Arc::clone(&joined) as Arc<dyn Others>,
        database_file,
    ));
    let mut mesh = Mesh::new(net, network, Arc::clone(&joined), standing);
    mesh.listen_host = chosen.listen_host.clone();
    // The addresses that are this machine's own: the one the node was given
    // to live at, and those of its network interfaces (Go: `isOwnHost`,
    // which reads the interfaces the first time it is asked).
    let mut own = OwnHosts::new(&chosen.listen_host);
    own.note_interface_addresses();
    mesh.own = std::sync::Mutex::new(own);
    let mesh = Arc::new(mesh);
    let races = Arc::new(Races::new());
    let arrivals = Arc::new(Arrivals::new(
        Arc::clone(&keeper),
        Arc::clone(&races),
        Arc::new(MeshSide(Arc::downgrade(&mesh))) as Arc<dyn Networking>,
    ));
    // Set once, here, before anything is started.
    let _ = joined.keeper.set(Arc::clone(&keeper));
    let _ = joined.mesh.set(Arc::downgrade(&mesh));
    let _ = joined.arrivals.set(Arc::clone(&arrivals));
    joined.near.join(&mesh);
    JoinedNode {
        keeper,
        mesh,
        arrivals,
        races,
        joined,
    }
}

impl Joined {
    fn keeper(&self) -> &Arc<Keeper> {
        self.keeper
            .get()
            .expect("the node is joined before it is asked")
    }

    fn arrivals(&self) -> &Arc<Arrivals> {
        self.arrivals
            .get()
            .expect("the node is joined before it is asked")
    }

    /// The mesh, unless the program is ending and it is gone.
    fn mesh(&self) -> Option<Arc<Mesh<Joined>>> {
        self.mesh.get().and_then(Weak::upgrade)
    }
}

// ---------------------------------------------------------------------------
// What networking asks of the node
// ---------------------------------------------------------------------------

impl Chain for Joined {
    fn tip(&self) -> (i64, String) {
        Chain::tip(&**self.keeper())
    }

    fn block_at(&self, height: i64) -> Option<Block> {
        Chain::block_at(&**self.keeper(), height)
    }

    fn is_changing(&self) -> bool {
        Chain::is_changing(&**self.keeper())
    }

    fn work_through(&self, height: i64) -> String {
        Chain::work_through(&**self.keeper(), height)
    }

    fn held_still(&self, read: &mut dyn FnMut()) {
        Chain::held_still(&**self.keeper(), read);
    }
}

impl Node for Joined {
    /// Go: `blockCarriesBadWork`.
    fn block_carries_bad_work(&self, block: &Block) -> bool {
        self.arrivals().block_carries_bad_work(block)
    }

    /// Go: `processWireBlockFrom`.
    fn block_arrived(&self, block: Block, from: &str) {
        self.arrivals().block_arrived(block, from);
    }

    /// Go: the checker of `queueIncomingTransfer`.
    fn transfer_arrived(&self, transfer: Transaction, from: &str) {
        self.arrivals().transfer_arrived(transfer, from);
    }

    fn is_private(&self) -> bool {
        self.near.is_private()
    }

    fn may_call(&self, address: &str) -> bool {
        self.near.may_call(address)
    }

    fn hello(&self) -> String {
        self.near.hello()
    }

    fn consider_calling_back(&self, address: &str) {
        self.near.consider_calling_back(address);
    }

    fn peers_to_pass_on(&self, heard_from: Vec<String>) -> Vec<String> {
        self.near.peers_to_pass_on(heard_from)
    }

    fn note_answer_from(&self, address: &str) {
        self.near.note_answer_from(address);
    }

    fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.near.note_peer_answered(address, listed);
    }

    fn is_trusted_address(&self, address: &str) -> bool {
        self.near.is_trusted_address(address)
    }

    fn remember_reachable_peer(&self, address: &str) {
        self.near.remember_reachable_peer(address);
    }

    fn forget_cached_peer(&self, address: &str) {
        self.near.forget_cached_peer(address);
    }
}

// ---------------------------------------------------------------------------
// What the node asks about the other nodes
// ---------------------------------------------------------------------------

impl Others for Joined {
    /// Go: `syncSourceTiers`. The choosing is `Sources::tiers`; this says
    /// what the rest of the node knows.
    fn tiers(&self) -> Vec<Vec<String>> {
        let keeper = self.keeper();
        let Some(mesh) = self.mesh() else {
            return Vec::new();
        };
        let heard = mesh.heard_with_when();
        let wire_sources = mesh.asks.wire_sources(|host| mesh.has_good_record(host));
        keeper.sources.tiers(
            &Around {
                operator: &self.operator,
                seed_urls: &self.seed_urls,
                sync_port: self.sync_port,
                heard: &heard,
                wire_sources: &wire_sources,
                skip_on_this_machine: &|endpoint| self.skip_seed_on_this_machine(endpoint),
                known_gateways: &|listed| {
                    self.near
                        .known
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .http_gateways(listed, self.sync_port, |address| {
                            self.near.may_call(address)
                        })
                },
                has_answered: &|address| {
                    self.near.privacy.peer_has_answered(address, Moment::now())
                },
                may_call: &|address| self.near.may_call(address),
                is_refused: &|host| mesh.is_refused(host),
            },
            keeper.clock.instant(),
        )
    }

    /// Go: `peerChainStatus`. An answer from a seed, or from a node the
    /// owner named, is word that the nodes a private node keeps to are
    /// there (`noteAnswerFrom`).
    fn chain_status(&self, source: &str) -> (i64, Option<BigUint>) {
        let Some(mesh) = self.mesh() else {
            return (0, None);
        };
        Asker { asks: &mesh.asks }
            .chain_status(source, |gateway| self.near.note_answer_from(gateway))
    }

    fn block_hash(&self, source: &str, height: i64) -> Option<String> {
        let mesh = self.mesh()?;
        Asker { asks: &mesh.asks }.block_hash(source, height)
    }

    fn block_batch(&self, source: &str, start: i64) -> (Vec<Block>, bool) {
        let Some(mesh) = self.mesh() else {
            return (Vec::new(), false);
        };
        Asker { asks: &mesh.asks }.block_batch(source, start)
    }

    /// Go: `noteWireSourceChosen`.
    fn note_wire_source_chosen(&self, source: &str) {
        if let Some(mesh) = self.mesh() {
            mesh.asks.note_wire_source_chosen(source, Instant::now());
        }
    }

    fn wire_source_gave_no_answer(&self, source: &str) -> bool {
        self.mesh()
            .is_some_and(|mesh| mesh.asks.wire_source_gave_no_answer(source))
    }

    /// Go: `noteGoodBlockFrom`.
    fn note_good_block_from(&self, host: &str) {
        if let Some(mesh) = self.mesh() {
            mesh.standing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .note_good_block_from(host, Moment::now());
        }
    }

    /// Go: the end of `SaveBlockToStorageInternal`: a block that was stored
    /// is passed on.
    fn block_stored(&self, block: &Block) {
        self.arrivals().block_stored(block);
    }

    /// Go: `peerIsBanned`.
    fn refuses(&self, host: &str) -> bool {
        self.mesh().is_some_and(|mesh| mesh.is_refused(host))
    }

    /// Go: `BroadcastNewTransaction`, for a transfer handed in over HTTP.
    fn transfer_taken(&self, transfer: &Transaction) {
        if let Some(mesh) = self.mesh() {
            mesh.broadcast_transfer(transfer);
        }
    }

    fn operator_sources(&self) -> Vec<String> {
        self.operator.clone()
    }

    fn seed_urls(&self) -> Vec<String> {
        self.seed_urls.clone()
    }

    /// Go: `skipSeedOnThisMachine`. A seed is given the list of all the
    /// seeds, itself among them, and does not download blocks from itself.
    /// (The Go program can also leave out one named seed on Windows; no
    /// network names one.)
    fn skip_seed_on_this_machine(&self, seed: &str) -> bool {
        self.mesh().is_some_and(|mesh| {
            mesh.own
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_own_sync_url(seed, self.sync_port)
        })
    }

    fn is_private(&self) -> bool {
        self.near.is_private()
    }
}
