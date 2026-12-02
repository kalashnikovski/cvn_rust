//! What a node asks for a RandomX hash: a key, an input, an answer.
//!
//! Making the memory for a key takes a second and 256 MiB, so the memory is
//! kept for the keys asked about most lately: two of them, the newest key
//! and the one before it, which is what a node needs when the key changes.

use std::sync::{Arc, Mutex};

use crate::{Cache, Settings};

/// How many keys' memory is kept at once.
const KEYS_KEPT: usize = 2;

/// Works out RandomX hashes under whatever key is asked for.
pub struct Verifier {
    settings: Settings,
    /// The keys kept, most lately used first.
    kept: Mutex<Vec<(Vec<u8>, Arc<Cache>)>>,
}

impl Verifier {
    pub fn new(settings: Settings) -> Self {
        Verifier {
            settings,
            kept: Mutex::new(Vec::new()),
        }
    }

    /// The memory for a key, made now if it is not kept.
    fn cache_for(&self, key: &[u8]) -> Option<Arc<Cache>> {
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(place) = kept.iter().position(|(held, _)| held == key) {
            let entry = kept.remove(place);
            let cache = Arc::clone(&entry.1);
            kept.insert(0, entry);
            return Some(cache);
        }
        // Room is made first, so that no more than two are ever held.
        kept.truncate(KEYS_KEPT - 1);
        let cache = Arc::new(Cache::new(key, &self.settings).ok()?);
        kept.insert(0, (key.to_vec(), Arc::clone(&cache)));
        Some(cache)
    }

    /// The RandomX hash of `input` under `key`: 32 bytes in the order
    /// RandomX gives them. Nothing is returned when no memory could be made
    /// for the key.
    pub fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        let cache = self.cache_for(key)?;
        Some(cache.hash(input))
    }
}
