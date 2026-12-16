//! What a node asks for a RandomX hash: a key, an input, an answer.
//!
//! Making the memory for a key takes a second and 256 MiB, so the memory is
//! kept for the keys asked about most lately: two of them, the newest key
//! and the one before it, which is what a node needs when the key changes.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::made::RunnableMemory;
use crate::superscalar::Maker;
use crate::{Cache, Settings};

/// How many keys' memory is held at once, counting any being made.
const KEYS_KEPT: usize = 2;

/// The keys whose memory is kept, and how many more are being made.
struct Kept<C> {
    /// The keys kept, most lately used first.
    caches: Vec<(Vec<u8>, C)>,
    /// How many are being made at this moment with this list let go (see
    /// [`Verifier::make_ready`]). They count toward the two.
    building: usize,
}

impl<C: Clone> Kept<C> {
    fn new() -> Self {
        Kept {
            caches: Vec::new(),
            building: 0,
        }
    }

    fn holds(&self, key: &[u8]) -> bool {
        self.caches.iter().any(|(held, _)| held == key)
    }

    /// The memory kept for a key, which becomes the one most lately used.
    fn in_use(&mut self, key: &[u8]) -> Option<C> {
        let place = self.caches.iter().position(|(held, _)| held == key)?;
        let entry = self.caches.remove(place);
        let cache = entry.1.clone();
        self.caches.insert(0, entry);
        Some(cache)
    }

    /// Puts another memory in the place of the one most lately used: the
    /// same key's, with its programs made another way.
    fn replace_in_use(&mut self, cache: C) {
        if let Some(entry) = self.caches.first_mut() {
            entry.1 = cache;
        }
    }

    /// Lets the least lately used go until one more can be made without
    /// more than two being held, counting any that is being made at this
    /// moment (Go: `makeRoomForAnEngineLocked`). The room is made before
    /// the new one, not after.
    fn make_room(&mut self) {
        while !self.caches.is_empty() && self.caches.len() + self.building >= KEYS_KEPT {
            self.caches.pop();
        }
    }

    /// Keeps the memory just made for a key a hash was asked under, as the
    /// one most lately used.
    fn keep(&mut self, key: &[u8], cache: C) {
        self.caches.insert(0, (key.to_vec(), cache));
        self.caches.truncate(KEYS_KEPT);
    }

    /// Whether the memory for a key is to be made ahead now. It is not
    /// when it is kept already, nor while another is being made ahead: one
    /// at a time, or a third key asked for in the same second would bring
    /// the node to three. If it is, room is made and the one about to be
    /// made is counted.
    fn begin_making(&mut self, key: &[u8]) -> bool {
        if self.holds(key) || self.building > 0 {
            return false;
        }
        self.make_room();
        self.building += 1;
        true
    }

    /// The end of what [`Kept::begin_making`] began: the count is put
    /// back, and the memory, if it was made and is not kept by now, goes
    /// behind the one in use, so that the one in use is not the one let go
    /// to make room. Says whether it was kept.
    fn done_making(&mut self, key: &[u8], made: Option<C>) -> bool {
        self.building -= 1;
        let Some(cache) = made else {
            return false;
        };
        if self.holds(key) {
            return false;
        }
        self.caches.truncate(KEYS_KEPT - 1);
        self.caches.push((key.to_vec(), cache));
        true
    }
}

/// Works out RandomX hashes under whatever key is asked for.
pub struct Verifier {
    settings: Settings,
    /// Gives memory the processor may run, if the verifier was given any
    /// to give: every key's memory is then made with it.
    runnable_memory: Option<RunnableMemory>,
    kept: Mutex<Kept<Arc<Cache>>>,
}

/// Puts the count of memories being made back if the making ends in a
/// fault: left at one, it would have the node let one go before every one
/// it made, for as long as it ran.
struct BeingMade<'a> {
    verifier: &'a Verifier,
    counted: bool,
}

impl Drop for BeingMade<'_> {
    fn drop(&mut self) {
        if self.counted {
            self.verifier.kept().building -= 1;
        }
    }
}

impl Verifier {
    pub fn new(settings: Settings) -> Self {
        Verifier {
            settings,
            runnable_memory: None,
            kept: Mutex::new(Kept::new()),
        }
    }

    /// The same verifier, given memory the processor may run. Its hashes
    /// are the same. Several asked for together
    /// ([`Verifier::hash_each_as`], as a node asks for a download's
    /// proofs) are worked out sooner where a key's programs can be made
    /// into the processor's own code ([`crate::made_items`]). One asked
    /// for alone, as a new block's is, is worked out the plain way.
    pub fn with_runnable_memory(mut self, give: RunnableMemory) -> Self {
        self.runnable_memory = Some(give);
        self
    }

    /// Makes the memory and programs for a key.
    fn make(&self, maker: Maker, key: &[u8]) -> Option<Cache> {
        let cache = Cache::made_by(maker, key, &self.settings).ok()?;
        Some(match &self.runnable_memory {
            Some(give) => cache.with_runnable_memory(Arc::clone(give)),
            None => cache,
        })
    }

    fn kept(&self) -> MutexGuard<'_, Kept<Arc<Cache>>> {
        self.kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The memory for a key, made now if it is not kept, with its programs
    /// made the way of one maker.
    fn cache_for(&self, maker: Maker, key: &[u8]) -> Option<Arc<Cache>> {
        let mut kept = self.kept();
        if let Some(cache) = kept.in_use(key) {
            if cache.maker() == maker {
                return Some(cache);
            }
            // The key's memory is kept, with its programs made the other
            // way. The memory is the same whoever makes the programs, so
            // only they are made again, and the one entry for the key is
            // kept: a key never counts twice toward the two.
            let remade = Arc::new(cache.remade_by(maker, key).ok()?);
            kept.replace_in_use(Arc::clone(&remade));
            return Some(remade);
        }
        // Room is made first, so that no more than two are ever held.
        kept.make_room();
        let cache = Arc::new(self.make(maker, key)?);
        kept.keep(key, Arc::clone(&cache));
        Some(cache)
    }

    /// Whether the memory for a key is kept.
    pub fn holds(&self, key: &[u8]) -> bool {
        self.kept().holds(key)
    }

    /// Whose way the programs of a key's kept memory were made, or nothing
    /// if no memory is kept for the key.
    pub fn programs_made_for(&self, key: &[u8]) -> Option<Maker> {
        self.kept()
            .caches
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, cache)| cache.maker())
    }

    /// Whether the programs of a key's kept memory can be had as the
    /// processor's own code on this machine, or nothing if no memory is
    /// kept for the key. The code is made and tried to find out.
    pub fn makes_code_for(&self, key: &[u8]) -> Option<bool> {
        let cache = self
            .kept()
            .caches
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, cache)| Arc::clone(cache))?;
        Some(cache.item_code().is_some())
    }

    /// Makes the memory for a key that is not kept, behind the key in use,
    /// and says whether there was one to make. A node does this for the
    /// key that is about to come into use, so that the first block after
    /// the change does not wait a second for it (Go: `warmNextVerifyKey`).
    ///
    /// The memory is made without the others being held, so that hashes
    /// under the key in use go on being worked out meanwhile. Room is made
    /// first, and the one being made is counted while it is made, so that
    /// a third key asked for in that second cannot bring the node to three
    /// either.
    pub fn make_ready(&self, key: &[u8]) -> bool {
        self.make_ready_as(Maker::AsGo, key)
    }

    /// The same, with the key's programs made the way of one maker: the
    /// way the hashes under that key will be asked for. Made the other
    /// way, the programs are made again at the first hash, while every
    /// other hash waits, and a key whose programs the Go program cannot
    /// make is not made ready at all.
    pub fn make_ready_as(&self, maker: Maker, key: &[u8]) -> bool {
        if !self.kept().begin_making(key) {
            return false;
        }
        let mut being_made = BeingMade {
            verifier: self,
            counted: true,
        };
        let made = self.make(maker, key).map(Arc::new);
        let mut kept = self.kept();
        being_made.counted = false;
        kept.done_making(key, made)
    }

    /// The RandomX hash of `input` under `key`, with the key's programs
    /// made as the Go program makes them: 32 bytes in the order RandomX
    /// gives them. Nothing is returned when no memory could be made for
    /// the key, or its programs cannot be made (a divisor of nought, where
    /// the Go program stops dead).
    pub fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.hash_as(Maker::AsGo, key, input)
    }

    /// The same, with the key's programs made as published RandomX makes
    /// them. For all but about one key in 530,000 it is the same hash.
    pub fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.hash_as(Maker::Published, key, input)
    }

    /// The hash with the key's programs made the way of one maker.
    pub fn hash_as(&self, maker: Maker, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let cache = self.cache_for(maker, key)?;
        Some(cache.hash(input))
    }

    /// The same hash as [`Verifier::hash_as`] by the quicker way, where
    /// there is one ([`Cache::hash_quick`]).
    pub fn hash_quick_as(&self, maker: Maker, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.cache_for(maker, key)?.hash_quick(input)
    }

    /// The hashes of several inputs under one key, in their order, with the
    /// key's programs made the way of one maker: what [`Verifier::hash_as`]
    /// gives for each. They are worked out side by side, which takes far
    /// less time than one after another (see [`Cache::hash_each`]).
    pub fn hash_each_as(
        &self,
        maker: Maker,
        key: &[u8],
        inputs: &[&[u8]],
    ) -> Option<Vec<[u8; 32]>> {
        let cache = self.cache_for(maker, key)?;
        Some(cache.hash_each(inputs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many are held, counting any being made.
    fn held(kept: &Kept<u32>) -> usize {
        kept.caches.len() + kept.building
    }

    fn keys(kept: &Kept<u32>) -> Vec<&[u8]> {
        kept.caches.iter().map(|(key, _)| key.as_slice()).collect()
    }

    /// A hash under a key not kept: room first, then the memory.
    fn asked_under(kept: &mut Kept<u32>, key: &[u8]) {
        if kept.in_use(key).is_none() {
            kept.make_room();
            assert!(held(kept) < KEYS_KEPT, "no room was made");
            kept.keep(key, 0);
        }
    }

    #[test]
    fn a_third_key_asked_for_while_one_is_made_ahead_does_not_make_three() {
        let mut kept: Kept<u32> = Kept::new();
        asked_under(&mut kept, b"in use");
        asked_under(&mut kept, b"before");
        assert_eq!(keys(&kept), [b"before".as_slice(), b"in use"]);
        asked_under(&mut kept, b"in use");
        assert_eq!(keys(&kept), [b"in use".as_slice(), b"before"]);

        // The next key is made ahead: the oldest goes first, and the one
        // being made is counted.
        assert!(kept.begin_making(b"next"));
        assert_eq!(keys(&kept), [b"in use".as_slice()]);
        assert_eq!(held(&kept), 2);
        // One at a time.
        assert!(!kept.begin_making(b"another"));
        assert_eq!(held(&kept), 2);

        // A third key is asked for in that second: the one in use makes
        // way, as in the Go program, and there are never three.
        asked_under(&mut kept, b"third");
        assert_eq!(keys(&kept), [b"third".as_slice()]);
        assert_eq!(held(&kept), 2);

        // What was made ahead goes behind the one in use.
        assert!(kept.done_making(b"next", Some(1)));
        assert_eq!(keys(&kept), [b"third".as_slice(), b"next"]);
        assert_eq!(kept.building, 0);
    }

    #[test]
    fn what_was_made_ahead_is_let_go_if_it_is_kept_by_then_or_could_not_be_made() {
        let mut kept: Kept<u32> = Kept::new();
        // With nothing kept, what is made ahead is the only one.
        assert!(kept.begin_making(b"next"));
        assert_eq!(held(&kept), 1);
        // A hash under the same key is asked for meanwhile.
        asked_under(&mut kept, b"next");
        assert!(!kept.done_making(b"next", Some(1)));
        assert_eq!(kept.caches, [(b"next".to_vec(), 0)]);
        assert_eq!(kept.building, 0);
        // A key that is kept is not made ahead.
        assert!(!kept.begin_making(b"next"));
        assert_eq!(kept.building, 0);

        // One that could not be made leaves the rest as it stood, and the
        // count is put back.
        assert!(kept.begin_making(b"other"));
        assert!(!kept.done_making(b"other", None));
        assert_eq!(kept.caches, [(b"next".to_vec(), 0)]);
        assert_eq!(kept.building, 0);
        assert!(kept.begin_making(b"other"));
    }
}
