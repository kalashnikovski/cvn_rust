//! Places for nodes that connect.
//!
//! A node has so many places for nodes that connect to it. While there are
//! places free, whoever comes gets one. When all are taken, an address with
//! a good record is given the place of one without, chosen by lot among
//! them, and that connection is closed. An address without a good record is
//! turned away, and so cannot push anybody out.
//!
//! By lot, because nothing tells an idle connection that is there to fill a
//! place from an honest node that has not delivered a block yet. If the one
//! opened last made way, whoever filled the places first was never touched,
//! and each node that joined afterwards was put out again and again.
//!
//! One address is given another's place at most once in two minutes.
//! Without that, an address with a good record could come and go and push
//! out whoever connected last each time it came back.
//!
//! This is a port of `takePooledPlace` and `givePooledPlaceBack` in
//! `peer_standing.go`. The Go program keys its list by the connection
//! itself and closes the one that makes way. Here a connection is whatever
//! the caller names it by, and the caller is told which one to close.

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;

use crate::moment::{MINUTE, Moment, Span};

/// How many places a node has for nodes that connect.
pub const PLACES: usize = 600;
/// How often one address may be given another's place.
pub const PLACE_TAKING_EVERY: Span = 2 * MINUTE;

/// What came of asking for a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken<C> {
    /// There was a place free.
    Free,
    /// Every place was taken, and this address has a good record: it has
    /// the place of a connection without one, which the caller now closes.
    InPlaceOf {
        connection: C,
        who: String,
        newcomer: String,
    },
    /// Every place was taken, and nobody makes way.
    TurnedAway,
}

impl<C> Taken<C> {
    /// Whether the connection that asked now holds a place.
    pub fn given(&self) -> bool {
        !matches!(self, Taken::TurnedAway)
    }
}

impl<C> fmt::Display for Taken<C> {
    /// What goes into the log when one makes way for another. The sentence
    /// is the Go program's. The other outcomes say nothing.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Taken::InPlaceOf { who, newcomer, .. } => write!(
                f,
                "🔁 [PEERS] Every place for a node that connects was taken. {newcomer} has delivered a block in the last day and is given the place of {who}, which has not."
            ),
            Taken::Free | Taken::TurnedAway => Ok(()),
        }
    }
}

struct Place {
    who: String,
    since: Moment,
    /// The order they came in, for two that came at the same moment.
    came: u64,
}

/// The places, and who holds them.
pub struct Places<C> {
    /// How many places there are.
    most: usize,
    /// How many are taken. It is counted apart from the list of holders, as
    /// in the Go program, and the two are changed together.
    taken: usize,
    held: HashMap<C, Place>,
    /// When each address was last given another's place.
    took_at: HashMap<String, Moment>,
    came: u64,
}

impl<C: Eq + Hash + Clone> Places<C> {
    /// So many places, none taken.
    pub fn new(most: usize) -> Self {
        Places {
            most,
            taken: 0,
            held: HashMap::new(),
            took_at: HashMap::new(),
            came: 0,
        }
    }

    /// The places a node has.
    pub fn of_a_node() -> Self {
        Places::new(PLACES)
    }

    /// How many places are not taken.
    pub fn free(&self) -> usize {
        self.most - self.taken
    }

    /// Who holds a place, in the order they came.
    pub fn holders(&self) -> Vec<(C, String)> {
        let mut holders: Vec<(&C, &Place)> = self.held.iter().collect();
        holders.sort_by_key(|(_, place)| place.came);
        holders
            .into_iter()
            .map(|(connection, place)| (connection.clone(), place.who.clone()))
            .collect()
    }

    /// The addresses written down as having been given another's place.
    pub fn took_lately(&self) -> Vec<String> {
        let mut took: Vec<String> = self.took_at.keys().cloned().collect();
        took.sort();
        took
    }

    /// Writes down when an address was last given another's place. For a
    /// test.
    pub fn set_took_at(&mut self, who: &str, at: Moment) {
        self.took_at.insert(who.to_string(), at);
    }

    fn hold(&mut self, connection: C, who: &str, now: Moment) {
        self.came += 1;
        self.held.insert(
            connection,
            Place {
                who: who.to_string(),
                since: now,
                came: self.came,
            },
        );
    }

    /// Gives a connection one of the places, or says why not.
    /// `has_good_record` says whether an address delivered a block this
    /// node placed in the last day. `draw` draws the lot: which of so many
    /// holders without a good record makes way, counted from nought in the
    /// order they came. A lot outside that is taken as nought.
    pub fn take(
        &mut self,
        connection: C,
        who: &str,
        now: Moment,
        has_good_record: impl Fn(&str) -> bool,
        draw: impl FnOnce(usize) -> i64,
    ) -> Taken<C> {
        let has_record = has_good_record(who);
        if self.taken < self.most {
            self.taken += 1;
            self.hold(connection, who, now);
            return Taken::Free;
        }
        let took_at = self.took_at.get(who).copied().unwrap_or(Moment::NEVER);
        if !has_record || now.since(took_at) < PLACE_TAKING_EVERY {
            return Taken::TurnedAway;
        }
        // In the order they came, so that a test can say which one the lot
        // falls on.
        let mut without: Vec<(&C, &Place)> = self
            .held
            .iter()
            .filter(|(_, place)| !has_good_record(&place.who))
            .collect();
        if without.is_empty() {
            return Taken::TurnedAway;
        }
        without.sort_by(|a, b| {
            let (a, b) = (a.1, b.1);
            if a.since.before(b.since) {
                std::cmp::Ordering::Less
            } else if b.since.before(a.since) {
                std::cmp::Ordering::Greater
            } else {
                a.came.cmp(&b.came)
            }
        });
        let lot = usize::try_from(draw(without.len()))
            .ok()
            .filter(|lot| *lot < without.len())
            .unwrap_or(0);
        let makes_way = without[lot].0.clone();
        let makes_way_who = without[lot].1.who.clone();
        // The place passes straight to the newcomer: the connection that
        // made way no longer holds one, and gives none back when it ends.
        self.held.remove(&makes_way);
        self.hold(connection, who, now);
        self.took_at
            .retain(|_, at| now.since(*at) < PLACE_TAKING_EVERY);
        self.took_at.insert(who.to_string(), now);
        Taken::InPlaceOf {
            connection: makes_way,
            who: makes_way_who,
            newcomer: who.to_string(),
        }
    }

    /// Called when a connection that was given a place ends. If its place
    /// was passed to another meanwhile, there is nothing to give back.
    pub fn give_back(&mut self, connection: &C) {
        if self.held.remove(connection).is_some() {
            self.taken = self.taken.saturating_sub(1);
        }
    }
}
