//! How a block travels: the blocks kept ready to hand over, the connections
//! a block goes down, and the blocks that were announced and asked for.
//!
//! A node passes a new block to the nodes it is in touch with, and each of
//! them passes it on. Connections that are already open are used. A large
//! block is announced first, and sent only to those that ask for it: a node
//! asks the first that told it, and asks another if nothing has come after
//! a moment. A block is passed on once.
//!
//! None of this is a rule of the chain: it decides how a block reaches a
//! node, not whether the block is valid. It is held to the Go program all
//! the same (`block_relay.go`), because a network where some nodes ask and
//! wait in one way and others in another behaves in ways nobody planned.
//!
//! The Go program keeps these tables as shared variables and reads the
//! clock itself. Here they are one value a node owns, and the moment is
//! handed in, so every limit can be tried at its very edge.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::chain::Chain;
use crate::line::{Line, LineId};
use crate::room::address_key;
use crate::talk::{
    Announcement, BLOCK_ANNOUNCE, BLOCK_BROADCAST, BLOCK_REQUEST, PLACE_HELD, PLACE_NONE,
};

/// The size above which a block is announced and fetched. Below it the
/// block itself is sent.
pub const ANNOUNCE_BLOCKS_OVER_BYTES: usize = 16 * 1024;
/// How many addresses are remembered as having been sent the winning block
/// (see [`Relay::winner_back_to`]). Past it the memory is begun afresh.
pub const WINNERS_SENT_BACK_KEPT: usize = 1024;
/// How long a node waits for a block it asked for before asking someone
/// else who announced it.
pub const BLOCK_FETCH_PATIENCE: Duration = Duration::from_secs(4);
/// How many blocks last passed on are kept ready to hand to a node that
/// asks.
pub const RECENT_BLOCKS_KEPT: usize = 32;
/// How many nodes with no open connection either way are called up for
/// each block or transfer.
pub const FRESH_CALLS_PER_MESSAGE: usize = 8;
/// How long a node called up afresh is given to say that it understands
/// announcements, before it is sent a large block whole.
pub const FRESH_CALL_FEATURE_WAIT: Duration = Duration::from_secs(1);
/// How many announced blocks are followed at once.
pub const BLOCK_FETCHES_KEPT: usize = 256;
/// How many of those one address may have begun.
pub const BLOCK_FETCHES_PER_ADDRESS: usize = 8;
/// How many nodes are remembered, for one block, as able to supply it.
pub const BLOCK_ANNOUNCERS_KEPT: usize = 16;
/// How long an announced block is followed.
pub const BLOCK_FETCH_KEPT: Duration = Duration::from_secs(30);
/// How long an announced block that has not come is followed at most,
/// counted from when it was first asked for. An honest block never comes
/// near it: sixteen nodes wait to be asked at most, each is given
/// [`BLOCK_FETCH_PATIENCE`], and each address is asked once more at most.
pub const BLOCK_FETCH_LIFE: Duration = Duration::from_secs(180);
/// How long an address whose block came to nothing is given no place in
/// a full table of announced blocks (see [`Relay::follow_announced_block`]).
pub const HELD_BACK_AFTER_A_BLOCK_CAME_TO_NOTHING: Duration = Duration::from_secs(30);
/// How far back in its own chain a node hands a block over when asked for
/// it by its identifier.
pub const MISSING_PARENT_REACH: i64 = 100;
/// How far above its own newest block a node mends a gap by asking for
/// parents one at a time.
pub const MISSING_PARENT_WALK: i64 = 16;
/// How many blocks are kept waiting for one parent to come.
pub const CHILDREN_KEPT_PER_PARENT: usize = 2;
/// How many are kept waiting at once, whatever their parents.
pub const CHILDREN_KEPT_IN_ALL: usize = 64;
/// How many connections may ask to have blocks pushed down them.
pub const MAX_SUBSCRIBERS: usize = 256;
/// How often one address may be given another's place among them.
pub const SUBSCRIBER_PLACE_TAKING_EVERY: Duration = Duration::from_secs(120);
/// The longest name a node may give itself.
pub const LONGEST_IDENTITY: usize = 64;

/// An open connection and the address at its other end.
#[derive(Clone)]
struct Open {
    line: Arc<Line>,
    host: String,
}

/// One node that announced a block, and the connection to ask it down.
#[derive(Clone)]
struct Announcer {
    line: Arc<Line>,
    from: String,
}

/// What is known about one block that was announced and asked for.
struct Fetch {
    /// When it was first asked for.
    began: Instant,
    last_asked: Instant,
    /// When a copy of the block came in.
    arrived: Option<Instant>,
    /// The address whose announcement began it, and whether that address
    /// was a seed or had a good record then.
    first: String,
    first_preferred: bool,
    /// The addresses that have announced it, each with the connection it
    /// last announced it down.
    heard: HashMap<String, LineId>,
    /// The addresses that have been given their one further request, down
    /// another connection.
    again: HashSet<String>,
    waiting: Vec<Announcer>,
    /// Somebody is waiting to ask the next one.
    following: bool,
}

impl Fetch {
    /// Whether it is followed no longer: it was asked for longer ago than
    /// [`BLOCK_FETCH_KEPT`], or it has not come and was first asked for
    /// [`BLOCK_FETCH_LIFE`] ago. Since one node is asked at most every
    /// [`BLOCK_FETCH_PATIENCE`], and only those asked or waiting are noted
    /// as having announced it, its lists hold no more than one for each of
    /// those turns and the sixteen waiting.
    ///
    /// Go: only the first; callers that came one after another could keep
    /// a block followed for ever, and the lists grew by one every four
    /// seconds (the third round of outside review, part R13, N-11).
    fn has_run_out(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last_asked) > BLOCK_FETCH_KEPT
            || (self.arrived.is_none()
                && now.saturating_duration_since(self.began) >= BLOCK_FETCH_LIFE)
    }

    /// Whether it has not come, nobody is left waiting to be asked for it,
    /// and whoever was asked last has had their time.
    fn has_come_to_nothing(&self, now: Instant) -> bool {
        self.arrived.is_none()
            && self.waiting.is_empty()
            && now.saturating_duration_since(self.last_asked) >= BLOCK_FETCH_PATIENCE
    }
}

#[derive(Default)]
struct Tables {
    /// Identifier -> the block as it is sent.
    recent: HashMap<String, String>,
    recent_order: Vec<String>,
    /// Connections whose other end asked to have blocks pushed down them.
    subscribers: BTreeMap<LineId, Open>,
    /// Connections this node opened.
    uplinks: BTreeMap<LineId, Open>,
    /// Connections whose other end understands announcements.
    announces: HashSet<LineId>,
    /// Connections whose other end understands being told whether it
    /// holds a place among the subscribers.
    understands_place: HashSet<LineId>,
    /// Connections whose other end asked to be pushed blocks and was
    /// given no place, and those of them that have been told so.
    without_place: HashSet<LineId>,
    told_no_place: HashSet<LineId>,
    /// When each address was last given another's place among the
    /// subscribers, by the name its limits are kept by.
    took_place_at: HashMap<String, Instant>,
    /// The name the node at the other end gave itself.
    identities: HashMap<LineId, Vec<u8>>,
    fetching: HashMap<String, Fetch>,
    /// Addresses whose announced block came to nothing and gave way in a
    /// full table, and when.
    came_to_nothing: HashMap<String, Instant>,
    /// How many blocks are waiting for each parent to come, and how many
    /// in all.
    kept: HashMap<String, usize>,
    kept_in_all: usize,
    /// Address -> the winning block last sent back to it (see
    /// [`Relay::winner_back_to`]).
    won_against: HashMap<String, String>,
}

/// What became of a connection whose other end asked to have blocks pushed
/// down it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subscription {
    /// It was given a place just now.
    Taken,
    /// It held a place already.
    Held,
    /// Every place is taken: nothing is pushed down it.
    NoPlace,
}

/// What to do about a block that was announced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follow {
    /// Nothing: it is being asked for already, or this address has had its
    /// share, or there is no room for it.
    Nothing,
    /// Ask for it now, down the connection it was announced on.
    AskNow,
    /// Somebody else has been asked. Wait out their time and then ask the
    /// next in turn: the caller starts [`Relay::ask_the_next_in_turn`].
    AskLater,
}

/// What the one who waits to ask the next node finds when the wait is over.
pub enum Next {
    /// The block is followed no longer.
    Gone,
    /// The block is here, or nobody is left to ask. The waiting ends.
    Done,
    /// Whoever was asked last still has time. Wait again.
    NotYet,
    /// Ask this node, at this address.
    Ask(Arc<Line>, String),
}

/// What a node holds of one block that was announced: for tests, and for
/// comparing with the Go program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Followed {
    /// Whether a copy of the block has come.
    pub arrived: bool,
    /// The address whose announcement began it.
    pub first: String,
    /// Who is waiting to be asked, in their order, each with the connection
    /// to ask down.
    pub waiting: Vec<(String, LineId)>,
    /// Who has announced it, each with the connection it last did so down.
    pub heard: Vec<(String, LineId)>,
    /// Who has been given a further request down another connection.
    pub again: Vec<String>,
    /// Whether somebody is waiting to ask the next one.
    pub following: bool,
}

/// A message to go down a connection.
pub struct ToSend {
    pub line: Arc<Line>,
    pub message: String,
}

/// The tables of one node.
#[derive(Default)]
pub struct Relay {
    tables: Mutex<Tables>,
}

impl Relay {
    pub fn new() -> Self {
        Relay::default()
    }

    fn tables(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ----------------------------------------------------------------------
    // Blocks kept ready
    // ----------------------------------------------------------------------

    /// Keeps a block ready for nodes that ask for it, and says whether this
    /// is the first time the block is being passed on.
    pub fn remember_block_passed_on(&self, hash: &str, payload: &str) -> bool {
        let mut tables = self.tables();
        if tables.recent.contains_key(hash) {
            return false;
        }
        tables.recent.insert(hash.to_string(), payload.to_string());
        tables.recent_order.push(hash.to_string());
        if tables.recent_order.len() > RECENT_BLOCKS_KEPT {
            let oldest = tables.recent_order.remove(0);
            tables.recent.remove(&oldest);
        }
        true
    }

    /// A block passed on lately, as it is sent.
    pub fn recent_block_payload(&self, hash: &str) -> Option<String> {
        self.tables().recent.get(hash).cloned()
    }

    // ----------------------------------------------------------------------
    // Open connections
    // ----------------------------------------------------------------------

    /// Notes a connection whose other end asked to have blocks pushed down
    /// it, and says whether that is news: whether the connection was taken
    /// just now. When every place is taken a new one is not noted, and
    /// that is no news.
    ///
    /// Go: `registerRelaySubscriber` writes its line for every connection
    /// it did not hold before, one it did not take included, so the owner
    /// is told that a node "subscribed to live block pushes" when it was
    /// not taken, and again each time it asks. That is mended here: number
    /// 60 in `PARITY.md`.
    pub fn register_subscriber(&self, line: &Arc<Line>, remote_ip: &str) -> bool {
        self.subscribe(line, remote_ip) == Subscription::Taken
    }

    /// What became of a connection whose other end asked to have blocks
    /// pushed down it.
    ///
    /// Go, and this program until 13 December 2026: one that found every
    /// place taken was answered like one that got a place, and was sent
    /// nothing (number 173 in `PARITY.md`).
    pub fn subscribe(&self, line: &Arc<Line>, remote_ip: &str) -> Subscription {
        self.subscribe_or_take_a_place(line, remote_ip, Instant::now(), false, |_| true, |_| 0)
            .0
    }

    /// The same, for a node that knows who has a good record. When every
    /// place is taken, an address with a good record is given the place
    /// of one that `keeps_its_place` does not speak for, chosen by lot
    /// among them, as a connection is given a place among the 600
    /// ([`crate::places::Places::take`]); and the connection that made
    /// way comes back with the answer, for the caller to tell. `draw`
    /// draws the lot: which of so many makes way, counted from nought in
    /// the order their connections were opened. A lot outside that is
    /// taken as nought. One address is given another's place at most once
    /// in [`SUBSCRIBER_PLACE_TAKING_EVERY`].
    pub fn subscribe_or_take_a_place(
        &self,
        line: &Arc<Line>,
        remote_ip: &str,
        now: Instant,
        has_good_record: bool,
        keeps_its_place: impl Fn(&str) -> bool,
        draw: impl FnOnce(usize) -> usize,
    ) -> (Subscription, Option<Arc<Line>>) {
        let mut tables = self.tables();
        if tables.subscribers.contains_key(&line.id()) {
            return (Subscription::Held, None);
        }
        let mut made_way = None;
        if tables.subscribers.len() >= MAX_SUBSCRIBERS {
            // Until 15 December 2026 whoever held the 256 places kept
            // them, and a node with a good record that came after was
            // given none (the third round of outside review, part R11,
            // C-02).
            let who = address_key(remote_ip);
            let took_lately = tables.took_place_at.get(&who).is_some_and(|at| {
                now.saturating_duration_since(*at) < SUBSCRIBER_PLACE_TAKING_EVERY
            });
            // In the order their connections were opened, so that a test
            // can say which one the lot falls on.
            let may_make_way: Vec<LineId> = if has_good_record && !took_lately {
                tables
                    .subscribers
                    .iter()
                    .filter(|(_, open)| !keeps_its_place(&open.host))
                    .map(|(id, _)| *id)
                    .collect()
            } else {
                Vec::new()
            };
            if may_make_way.is_empty() {
                tables.without_place.insert(line.id());
                return (Subscription::NoPlace, None);
            }
            let lot = Some(draw(may_make_way.len()))
                .filter(|lot| *lot < may_make_way.len())
                .unwrap_or(0);
            // The place passes straight to the newcomer. The one that
            // made way is kept as one that asked and has no place: it is
            // told so, if it understands, and it may ask again.
            let makes_way = may_make_way[lot];
            made_way = tables.subscribers.remove(&makes_way).map(|open| open.line);
            tables.without_place.insert(makes_way);
            tables.told_no_place.remove(&makes_way);
            tables
                .took_place_at
                .retain(|_, at| now.saturating_duration_since(*at) < SUBSCRIBER_PLACE_TAKING_EVERY);
            tables.took_place_at.insert(who, now);
        }
        tables.without_place.remove(&line.id());
        tables.subscribers.insert(
            line.id(),
            Open {
                line: line.clone(),
                host: remote_ip.to_string(),
            },
        );
        (Subscription::Taken, made_way)
    }

    /// Notes that the other end of a connection understands being told
    /// whether it holds a place.
    pub fn note_understands_place(&self, line: LineId) {
        self.tables().understands_place.insert(line);
    }

    /// What the other end of a connection is to be told about its place,
    /// if anything: [`PLACE_NONE`] once, to one that asked, found every
    /// place taken and understands; [`PLACE_HELD`] once, when one that was
    /// told so has a place after all. One that does not understand is
    /// told nothing: an older program does not know the message.
    pub fn place_news(&self, line: LineId) -> Option<&'static str> {
        let mut tables = self.tables();
        if !tables.understands_place.contains(&line) {
            return None;
        }
        if tables.without_place.contains(&line) {
            return tables.told_no_place.insert(line).then_some(PLACE_NONE);
        }
        if tables.subscribers.contains_key(&line) && tables.told_no_place.remove(&line) {
            return Some(PLACE_HELD);
        }
        None
    }

    pub fn unregister_subscriber(&self, line: LineId) {
        self.tables().subscribers.remove(&line);
    }

    /// Notes a connection this node opened, and the address it is with.
    pub fn register_uplink(&self, line: &Arc<Line>, host: &str) {
        self.tables().uplinks.insert(
            line.id(),
            Open {
                line: line.clone(),
                host: host.to_string(),
            },
        );
    }

    /// Called when a connection of either kind closes. (The table of
    /// questions is told separately, by its own `forget_connection`.)
    pub fn forget_connection(&self, line: LineId) {
        let mut tables = self.tables();
        tables.uplinks.remove(&line);
        tables.announces.remove(&line);
        tables.understands_place.remove(&line);
        tables.without_place.remove(&line);
        tables.told_no_place.remove(&line);
        tables.identities.remove(&line);
    }

    /// Records that the other end of a connection said it understands
    /// announcements, and says whether that is news.
    pub fn note_connection_announces(&self, line: LineId) -> bool {
        self.tables().announces.insert(line)
    }

    /// Records the name the node at the other end of a connection gave
    /// itself: a random name each node makes up when it starts.
    pub fn note_identity(&self, line: LineId, identity: &[u8]) {
        if identity.is_empty() || identity.len() > LONGEST_IDENTITY {
            return;
        }
        self.tables().identities.insert(line, identity.to_vec());
    }

    /// Works out what goes down every open connection for a block or a
    /// transfer, once to each node. Where `announcement` is not empty, the
    /// ends that understand announcements are sent that and the others the
    /// payload. It returns the addresses reached and what is to be sent.
    ///
    /// Two connections are taken to be with one node only when they are
    /// with the same address and the far end gave the same name on both:
    /// that is this node and another having each opened a connection to
    /// the other. The address alone is not enough, since two nodes in one
    /// house look alike from outside.
    ///
    /// Nothing is sent to an address that is shut out, though it counts as
    /// reached, as in the Go program.
    pub fn over_open_connections(
        &self,
        payload: &str,
        announcement: &str,
        is_refused: impl Fn(&str) -> bool,
    ) -> (HashSet<String>, Vec<ToSend>) {
        let mut reached = HashSet::new();
        let mut chosen: Vec<(Open, &str)> = Vec::new();
        {
            let tables = self.tables();
            let mut sent: HashSet<(String, Vec<u8>)> = HashSet::new();
            for open in tables.subscribers.values().chain(tables.uplinks.values()) {
                if let Some(identity) = tables.identities.get(&open.line.id())
                    && !sent.insert((open.host.clone(), identity.clone()))
                {
                    continue;
                }
                reached.insert(open.host.clone());
                let understands = tables.announces.contains(&open.line.id());
                let message = if !announcement.is_empty() && understands {
                    announcement
                } else {
                    payload
                };
                chosen.push((open.clone(), message));
            }
        }
        let to_send = chosen
            .into_iter()
            .filter(|(open, message)| !message.is_empty() && !is_refused(&open.host))
            .map(|(open, message)| ToSend {
                line: open.line,
                message: message.to_string(),
            })
            .collect();
        (reached, to_send)
    }

    /// What to send to whoever sent this node a block that loses to its
    /// newest block by the rule of rivals: the winner, down the connections
    /// open with that address and nowhere else. `from` is the address as
    /// [`address_key`] gives it.
    ///
    /// The loser is dropped, and until 11 December 2026 nothing more was
    /// said: a block is passed on only once, so a node that held the losing
    /// block went on holding it, and mining on it, until the next block was
    /// found (seen on the development network on 6 December 2026, where a
    /// node sat on the losing block for 50 seconds). Mended in both programs
    /// (Go: `sendWinnerBack`).
    ///
    /// An address is answered once for one winner, so that sending the same
    /// loser over and over earns nothing. A node that sent a block and hung
    /// up is told by the next block.
    pub fn winner_back_to(
        &self,
        from: &str,
        winner: &str,
        payload: &str,
        announcement: &str,
        is_refused: impl Fn(&str) -> bool,
    ) -> Vec<ToSend> {
        if from.is_empty() {
            return Vec::new();
        }
        {
            let mut tables = self.tables();
            if tables.won_against.len() >= WINNERS_SENT_BACK_KEPT {
                tables.won_against.clear();
            }
            if tables
                .won_against
                .get(from)
                .is_some_and(|sent| sent == winner)
            {
                return Vec::new();
            }
            tables
                .won_against
                .insert(from.to_string(), winner.to_string());
        }
        // Everyone else's connections are passed over as those of an
        // address that is shut out are.
        self.over_open_connections(payload, announcement, |host| {
            crate::room::address_key(host) != from || is_refused(host)
        })
        .1
    }

    // ----------------------------------------------------------------------
    // Blocks that were announced
    // ----------------------------------------------------------------------

    /// Decides what to do about a block the other end of a connection says
    /// it has, when this node does not hold it. (Whether it holds it is for
    /// the caller to ask first.) `preferred` is for a seed, and for an
    /// address that has delivered a block to this node in the last day:
    /// they are asked before the others.
    ///
    /// Each address is asked once for a block, and those that announced it
    /// are asked in the order they did.
    pub fn follow_announced_block(
        &self,
        line: &Arc<Line>,
        from: &str,
        announced: &Announcement,
        preferred: bool,
        now: Instant,
    ) -> Follow {
        let mut tables = self.tables();
        // Asked for long ago, and it never came: it is followed no longer,
        // so this is a block nobody has announced.
        if tables
            .fetching
            .get(&announced.hash)
            .is_some_and(|fetch| fetch.arrived.is_none() && fetch.has_run_out(now))
        {
            tables.fetching.remove(&announced.hash);
        }
        if let Some(fetch) = tables.fetching.get_mut(&announced.hash) {
            if fetch.arrived.is_some() {
                return Follow::Nothing;
            }
            let announcer = || Announcer {
                line: line.clone(),
                from: from.to_string(),
            };
            match fetch.heard.get(from).copied() {
                // It goes to the front, and when the list is full the last
                // one on it gives way.
                //
                // Go: the one that gives way stays noted as having
                // announced, so nothing it announces later puts it back on
                // the list. Here it is noted no longer, and its next
                // announcement is taken as a first one, by the same rule
                // (number 49 in `PARITY.md`). It was waiting, so it has not
                // been asked since it was put on the list, and is asked no
                // more often for this than it would have been.
                None if preferred => {
                    fetch.heard.insert(from.to_string(), line.id());
                    fetch.waiting.insert(0, announcer());
                    while fetch.waiting.len() > BLOCK_ANNOUNCERS_KEPT {
                        if let Some(gave_way) = fetch.waiting.pop() {
                            fetch.heard.remove(&gave_way.from);
                        }
                    }
                }
                None if fetch.waiting.len() < BLOCK_ANNOUNCERS_KEPT => {
                    fetch.heard.insert(from.to_string(), line.id());
                    fetch.waiting.push(announcer());
                }
                // The same address, down another connection. The one it was
                // asked on may be closed, so the address is asked once
                // more, down the newer connection, when the wait for the
                // first request has run out. Once, and no more.
                Some(asked_on) if asked_on != line.id() && !fetch.again.contains(from) => {
                    fetch.again.insert(from.to_string());
                    fetch.heard.insert(from.to_string(), line.id());
                    let mut placed = false;
                    for waiting in fetch.waiting.iter_mut().filter(|w| w.from == from) {
                        waiting.line = line.clone();
                        placed = true;
                    }
                    if !placed && fetch.waiting.len() < BLOCK_ANNOUNCERS_KEPT {
                        fetch.waiting.push(announcer());
                    }
                }
                _ => {}
            }
            if !fetch.waiting.is_empty() && !fetch.following {
                fetch.following = true;
                return Follow::AskLater;
            }
            return Follow::Nothing;
        }

        // A block nobody has announced before. Old entries are cleared, and
        // the announcement is let pass if this address has begun its share
        // already. Only blocks that have not come count against an address.
        tables.fetching.retain(|_, other| !other.has_run_out(now));
        let mut begun: HashMap<String, usize> = HashMap::new();
        for other in tables.fetching.values().filter(|o| o.arrived.is_none()) {
            *begun.entry(other.first.clone()).or_default() += 1;
        }
        let begun_by = |address: &str| begun.get(address).copied().unwrap_or(0);
        if begun_by(from) >= BLOCK_FETCHES_PER_ADDRESS {
            return Follow::Nothing;
        }
        if tables.fetching.len() >= BLOCK_FETCHES_KEPT {
            // The table is full. A block that has come needs its place no
            // longer and gives it up first, the one that came longest ago.
            // (Between two that came at the same moment the Go program
            // takes whichever its table gives first; here it is the one
            // whose identifier comes first.)
            let done = tables
                .fetching
                .iter()
                .filter_map(|(hash, other)| other.arrived.map(|at| (at, hash.clone())))
                .min();
            if let Some((_, hash)) = done {
                tables.fetching.remove(&hash);
            }
        }
        if tables.fetching.len() >= BLOCK_FETCHES_KEPT {
            // Still full. A block that everyone who announced it has been
            // asked for, each in their time, has come to nothing: it gives
            // way next, the one asked for longest ago. The address that
            // began it is given no place in a full table for a while, so
            // that it cannot take one back at once; a seed and an address
            // with a good record are given one all the same.
            //
            // Go: there is no such step, and a block that came to nothing
            // holds its place until thirty seconds after it was asked for.
            // The networks of one /56 could each hold one, and nobody was
            // given room (the third round of outside review, part R13,
            // N-01).
            tables.came_to_nothing.retain(|_, at| {
                now.saturating_duration_since(*at) < HELD_BACK_AFTER_A_BLOCK_CAME_TO_NOTHING
            });
            if !preferred && tables.came_to_nothing.contains_key(from) {
                return Follow::Nothing;
            }
            let spent = tables
                .fetching
                .iter()
                .filter(|(_, other)| other.has_come_to_nothing(now))
                .map(|(hash, other)| (other.last_asked, hash.clone()))
                .min();
            if let Some((_, hash)) = spent
                && let Some(gave_way) = tables.fetching.remove(&hash)
            {
                tables.came_to_nothing.insert(gave_way.first, now);
            }
        }
        if tables.fetching.len() >= BLOCK_FETCHES_KEPT {
            // Still full. Room is made at the cost of whoever holds the
            // most places: the oldest block begun by the address with the
            // most gives way, and between two with as many, the address
            // that comes first. For a seed, or an address with a good
            // record, it is among the blocks begun by addresses that are
            // neither, whatever they hold; while there are any, it is
            // always given room.
            //
            // Go: `preferred` is not looked at here, and a seed was given
            // no room in a table where every address held one block (the
            // third round of outside review, part R13, N-01).
            let mut not_preferred: HashMap<String, usize> = HashMap::new();
            for other in tables
                .fetching
                .values()
                .filter(|o| o.arrived.is_none() && !o.first_preferred)
            {
                *not_preferred.entry(other.first.clone()).or_default() += 1;
            }
            let over_the_others = preferred && !not_preferred.is_empty();
            let among = if over_the_others {
                &not_preferred
            } else {
                &begun
            };
            let most = among
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(address, _)| address.clone())
                .unwrap_or_default();
            // Otherwise the address that gives way must still hold at
            // least as many places afterwards as the one announcing now.
            if !over_the_others && begun_by(&most) < begun_by(from) + 2 {
                return Follow::Nothing;
            }
            let oldest = tables
                .fetching
                .iter()
                .filter(|(_, other)| other.first == most && other.arrived.is_none())
                .filter(|(_, other)| !(over_the_others && other.first_preferred))
                .map(|(hash, other)| (other.began, hash.clone()))
                .min();
            if let Some((_, hash)) = oldest {
                tables.fetching.remove(&hash);
            }
        }
        tables.fetching.insert(
            announced.hash.clone(),
            Fetch {
                began: now,
                last_asked: now,
                arrived: None,
                first: from.to_string(),
                first_preferred: preferred,
                heard: HashMap::from([(from.to_string(), line.id())]),
                again: HashSet::new(),
                waiting: Vec::new(),
                following: false,
            },
        );
        Follow::AskNow
    }

    /// Records that a copy of a block has come in. If the block is one this
    /// node asked for after an announcement, it returns how long ago it was
    /// first asked for. From then on nobody else is asked for it, unless
    /// the note is taken back.
    ///
    /// Go: those still waiting to be asked are dropped here
    /// (`fetch.waiting = nil`). They are kept here, for
    /// [`Relay::forget_announced_block_arrived`]: each announced the block
    /// once and will not announce it again, so if this copy proves no
    /// good they are the only ones left to ask (number 90 in `PARITY.md`).
    pub fn note_announced_block_arrived(&self, hash: &str, now: Instant) -> Option<Duration> {
        let mut tables = self.tables();
        let fetch = tables.fetching.get_mut(hash)?;
        if fetch.arrived.is_some() {
            return None;
        }
        fetch.arrived = Some(now);
        Some(now.saturating_duration_since(fetch.began))
    }

    /// Takes back the note that a copy of a block has come in, for a copy
    /// that could be neither placed nor kept. A node that announces the
    /// block from now on may be asked for it. (Not for a copy that is left
    /// to a pass: no other copy could be placed before the pass has run.)
    ///
    /// Go: there is no such step. A block is marked as arrived before it
    /// is known whether it can be placed, and nobody else is asked for it
    /// whatever became of the copy. That is mended here, by whoever placed
    /// the block calling this (number 90 in `PARITY.md`).
    ///
    /// Those that announced the block before the copy came are still
    /// waiting to be asked. If nobody is waiting out the time to ask the
    /// next of them, this returns true, and the caller starts that wait
    /// ([`Relay::ask_the_next_in_turn`]), as for [`Follow::AskLater`].
    #[must_use]
    pub fn forget_announced_block_arrived(&self, hash: &str) -> bool {
        let mut tables = self.tables();
        let Some(fetch) = tables.fetching.get_mut(hash) else {
            return false;
        };
        fetch.arrived = None;
        if fetch.waiting.is_empty() || fetch.following {
            return false;
        }
        fetch.following = true;
        true
    }

    /// How much of its time whoever was asked last for a block still has.
    /// Nothing if the block is followed no longer.
    ///
    /// No more than is left before the block runs out, so that whoever
    /// waits to ask the next node ends with it.
    pub fn patience_left(&self, hash: &str, now: Instant) -> Option<Duration> {
        let tables = self.tables();
        let fetch = tables.fetching.get(hash)?;
        let patience =
            BLOCK_FETCH_PATIENCE.saturating_sub(now.saturating_duration_since(fetch.last_asked));
        if fetch.arrived.is_some() {
            return Some(patience);
        }
        let life = BLOCK_FETCH_LIFE.saturating_sub(now.saturating_duration_since(fetch.began));
        Some(patience.min(life))
    }

    /// What the one who waits finds when the time of whoever was asked last
    /// is over. `held` says whether this node holds the block by now.
    pub fn next_to_ask(&self, hash: &str, held: bool, now: Instant) -> Next {
        let mut tables = self.tables();
        let Some(fetch) = tables.fetching.get_mut(hash) else {
            return Next::Gone;
        };
        if fetch.arrived.is_none() && fetch.has_run_out(now) {
            tables.fetching.remove(hash);
            return Next::Gone;
        }
        if held || fetch.waiting.is_empty() {
            fetch.following = false;
            fetch.waiting.clear();
            return Next::Done;
        }
        // A copy that has come in and is being checked is enough: asking
        // another node now would only bring a second copy of the same block.
        // Those waiting stay on the list, in case the copy proves no good.
        if fetch.arrived.is_some() {
            fetch.following = false;
            return Next::Done;
        }
        if now.saturating_duration_since(fetch.last_asked) < BLOCK_FETCH_PATIENCE {
            return Next::NotYet;
        }
        let next = fetch.waiting.remove(0);
        fetch.last_asked = now;
        Next::Ask(next.line, next.from)
    }

    /// Waits out the patience allowed to whoever was asked last and, if the
    /// block has still not come, asks the next node that announced it. It
    /// ends when the block is here or nobody is left to ask. This is the
    /// work [`Follow::AskLater`] asks the caller to start, on a thread of
    /// its own; it reads the clock itself.
    ///
    /// `asked` is told which node is asked, each time one is: the owner is
    /// shown it.
    pub fn ask_the_next_in_turn(
        &self,
        announced: &Announcement,
        have_block: impl Fn(&Announcement) -> bool,
        asked: impl Fn(&str),
    ) {
        loop {
            let Some(wait) = self.patience_left(&announced.hash, Instant::now()) else {
                return;
            };
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
            let held = have_block(announced);
            match self.next_to_ask(&announced.hash, held, Instant::now()) {
                Next::Gone | Next::Done => return,
                Next::NotYet => continue,
                Next::Ask(line, from) => {
                    asked(&from);
                    ask_for_block(&line, announced);
                }
            }
        }
    }

    /// Decides whether a block that has overtaken its parent is kept until
    /// the parent is in place. It is kept only if the parent is one this
    /// node asked for a moment ago and does not hold yet, and only so many
    /// are kept: two for one parent, and a fixed number in all. If it is
    /// kept, this returns the moment the wait for the parent runs out, and
    /// the caller says [`Relay::done_keeping`] when it has placed the block.
    pub fn keep_until_parent(
        &self,
        parent: &str,
        parent_is_held: impl Fn() -> bool,
        now: Instant,
    ) -> Option<Instant> {
        let asked = self.tables().fetching.get(parent).map(|f| f.last_asked)?;
        let until = asked + 2 * BLOCK_FETCH_PATIENCE;
        if now > until || parent_is_held() {
            return None;
        }
        let mut tables = self.tables();
        if tables.kept.get(parent).copied().unwrap_or(0) >= CHILDREN_KEPT_PER_PARENT
            || tables.kept_in_all >= CHILDREN_KEPT_IN_ALL
        {
            return None;
        }
        *tables.kept.entry(parent.to_string()).or_default() += 1;
        tables.kept_in_all += 1;
        Some(until)
    }

    /// Gives back the place of a block that was kept for its parent.
    pub fn done_keeping(&self, parent: &str) {
        let mut tables = self.tables();
        match tables.kept.get_mut(parent) {
            Some(count) if *count > 1 => *count -= 1,
            _ => {
                tables.kept.remove(parent);
            }
        }
        tables.kept_in_all = tables.kept_in_all.saturating_sub(1);
    }

    // ----------------------------------------------------------------------
    // For tests and for the answer files
    // ----------------------------------------------------------------------

    /// How many announced blocks are followed.
    pub fn fetches(&self) -> usize {
        self.tables().fetching.len()
    }

    /// The identifiers of the blocks that are followed, in order.
    pub fn followed_blocks(&self) -> Vec<String> {
        let mut hashes: Vec<String> = self.tables().fetching.keys().cloned().collect();
        hashes.sort();
        hashes
    }

    /// What is held of one block that was announced, if it is followed.
    pub fn followed(&self, hash: &str) -> Option<Followed> {
        let tables = self.tables();
        let fetch = tables.fetching.get(hash)?;
        let mut heard: Vec<(String, LineId)> = fetch
            .heard
            .iter()
            .map(|(from, line)| (from.clone(), *line))
            .collect();
        heard.sort();
        let mut again: Vec<String> = fetch.again.iter().cloned().collect();
        again.sort();
        Some(Followed {
            arrived: fetch.arrived.is_some(),
            first: fetch.first.clone(),
            waiting: fetch
                .waiting
                .iter()
                .map(|w| (w.from.clone(), w.line.id()))
                .collect(),
            heard,
            again,
            following: fetch.following,
        })
    }

    /// What is noted of one connection: whether its other end asked to have
    /// blocks pushed down it, the name it gave itself, and whether it
    /// understands announcements.
    pub fn noted_of(&self, line: LineId) -> (bool, Vec<u8>, bool) {
        let tables = self.tables();
        (
            tables.subscribers.contains_key(&line),
            tables.identities.get(&line).cloned().unwrap_or_default(),
            tables.announces.contains(&line),
        )
    }

    /// The connections this node opened itself and keeps open.
    pub fn uplink_lines(&self) -> Vec<LineId> {
        let mut lines: Vec<LineId> = self.tables().uplinks.keys().copied().collect();
        lines.sort();
        lines
    }

    /// How many blocks are kept waiting for their parents.
    pub fn kept_in_all(&self) -> usize {
        self.tables().kept_in_all
    }
}

impl Relay {
    /// Whether this node already holds the block announced: it passed it on
    /// lately, or it is the block of its own chain at that height.
    pub fn have_block(&self, announced: &Announcement, chain: &dyn Chain) -> bool {
        self.recent_block_payload(&announced.hash).is_some()
            || chain
                .block_at(announced.height)
                .map(|block| block.hash)
                .unwrap_or_default()
                == announced.hash
    }

    /// Answers "send me block H": the block as it is sent, if it is one of
    /// those this node passed on lately, or one of the newest blocks of its
    /// own chain. The second is for a node that missed a block and has no
    /// other way to get it. What is handed over is one block of the chain
    /// for each request, named by both its height and its identifier.
    ///
    /// Not while this node is changing its own chain: what it holds at that
    /// moment is half one chain and half another. The chain is held still
    /// for the read.
    pub fn block_to_hand_over(&self, body: &[u8], chain: &dyn Chain) -> Option<String> {
        let wanted = Announcement::read(body).filter(Announcement::names_a_block)?;
        if let Some(payload) = self.recent_block_payload(&wanted.hash) {
            return Some(payload);
        }
        if chain.is_changing() {
            return None;
        }
        let mut block = None;
        chain.held_still(&mut || {
            let (height, _) = chain.tip();
            if !chain.is_changing()
                && wanted.height >= 1
                && wanted.height <= height
                && wanted.height >= height.wrapping_sub(MISSING_PARENT_REACH)
            {
                block = chain.block_at(wanted.height);
            }
        });
        let block = block.filter(|block| !block.hash.is_empty() && block.hash == wanted.hash)?;
        Some(format!("{BLOCK_BROADCAST}{}", block.to_json()))
    }
}

/// What tells the other end of a connection which block this node has on
/// top, or nothing if it has none to tell of.
pub fn tip_announcement(chain: &dyn Chain) -> Option<String> {
    let (height, hash) = chain.tip();
    let tip = Announcement { height, hash };
    (height > 0 && tip.names_a_block()).then(|| format!("{BLOCK_ANNOUNCE}{}", tip.to_json()))
}

/// Asks for a block down a connection.
pub fn ask_for_block(line: &Line, announced: &Announcement) -> bool {
    line.send(&format!("{BLOCK_REQUEST}{}", announced.to_json()))
}

/// The parent to ask for when a block came down a connection and this node
/// does not hold the block it stands on. Whoever sent the child has the
/// parent, so the parent is asked for down the same connection, as if it
/// had been announced there.
///
/// Only a parent above this node's own newest block and within
/// `MISSING_PARENT_WALK` of it is asked for. A block from another branch,
/// or from further ahead, is left to the comparison of chains.
pub fn parent_to_ask_for(height: i64, prev_hash: &str, tip_height: i64) -> Option<Announcement> {
    if height < tip_height.wrapping_add(2)
        || height > tip_height.wrapping_add(1 + MISSING_PARENT_WALK)
        || !cvn_core::hash::is_lower_hex(prev_hash, 64)
    {
        return None;
    }
    Some(Announcement {
        height: height.wrapping_sub(1),
        hash: prev_hash.to_string(),
    })
}
