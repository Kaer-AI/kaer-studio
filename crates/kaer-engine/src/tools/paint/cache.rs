//! [`PaintState`]: decoded paint layers kept warm between `paint` calls.
//!
//! Entries are keyed by (project, scene, node, cel, size, tile-set hash), so a
//! key always names exactly one pixel state: a cel that changed (by anyone, or
//! by undo) simply misses and is decoded again, and the state before a change
//! stays cached so undoing it hits again. A byte budget bounds the memory.

use kaer_render::paint::LayerPixels;
use lru::LruCache;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Default memory budget for decoded layers.
pub(crate) const DEFAULT_BUDGET: usize = 256 * 1024 * 1024;

/// Identifies one pixel state of one cel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LayerKey {
    pub project: String,
    pub scene: String,
    pub node: String,
    pub cel: u32,
    pub w: u32,
    pub h: u32,
    /// `kaer_render::paint::tileset_hash` of the cel.
    pub tiles: String,
}

struct Inner {
    lru: LruCache<LayerKey, Arc<LayerPixels>>,
    bytes: usize,
}

/// Paint caches held by the engine (the `paint` field).
pub(crate) struct PaintState {
    inner: Mutex<Inner>,
    budget: usize,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl Default for PaintState {
    fn default() -> Self {
        PaintState::with_budget(DEFAULT_BUDGET)
    }
}

impl PaintState {
    /// A cache holding at most `budget` bytes of pixels (the most recent entry
    /// is always kept, even when it alone is larger).
    pub(crate) fn with_budget(budget: usize) -> Self {
        PaintState { inner: Mutex::new(Inner { lru: LruCache::unbounded(), bytes: 0 }), budget, hits: AtomicU64::new(0), misses: AtomicU64::new(0) }
    }

    /// The decoded pixels for `key`, marking them recently used.
    pub(crate) fn get(&self, key: &LayerKey) -> Option<Arc<LayerPixels>> {
        let found = self.inner.lock().lru.get(key).cloned();
        let counter = if found.is_some() { &self.hits } else { &self.misses };
        counter.fetch_add(1, Ordering::Relaxed);
        found
    }

    /// Remember `pixels` as the state named by `key`, evicting the least
    /// recently used entries beyond the budget.
    pub(crate) fn put(&self, key: LayerKey, pixels: Arc<LayerPixels>) {
        let size = pixels.data.len();
        let mut g = self.inner.lock();
        if let Some(old) = g.lru.put(key, pixels) {
            g.bytes = g.bytes.saturating_sub(old.data.len());
        }
        g.bytes += size;
        while g.bytes > self.budget && g.lru.len() > 1 {
            match g.lru.pop_lru() {
                Some((_, evicted)) => g.bytes = g.bytes.saturating_sub(evicted.data.len()),
                None => break,
            }
        }
    }

    /// (entries, bytes, hits, misses).
    #[allow(dead_code)]
    pub(crate) fn stats(&self) -> (usize, usize, u64, u64) {
        let g = self.inner.lock();
        (g.lru.len(), g.bytes, self.hits.load(Ordering::Relaxed), self.misses.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(tiles: &str) -> LayerKey {
        LayerKey { project: "p".into(), scene: "s".into(), node: "paint".into(), cel: 0, w: 16, h: 16, tiles: tiles.into() }
    }

    #[test]
    fn budget_evicts_least_recent() {
        let one = 16 * 16 * 4;
        let cache = PaintState::with_budget(one * 2);
        cache.put(key("a"), Arc::new(LayerPixels::new(16, 16)));
        cache.put(key("b"), Arc::new(LayerPixels::new(16, 16)));
        assert!(cache.get(&key("a")).is_some()); // a is now most recent
        cache.put(key("c"), Arc::new(LayerPixels::new(16, 16)));
        assert!(cache.get(&key("b")).is_none());
        assert!(cache.get(&key("a")).is_some());
        assert!(cache.get(&key("c")).is_some());
        let (entries, bytes, hits, misses) = cache.stats();
        assert_eq!((entries, bytes), (2, one * 2));
        assert_eq!((hits, misses), (3, 1));
    }

    #[test]
    fn oversized_entry_is_kept_alone() {
        let cache = PaintState::with_budget(10);
        cache.put(key("a"), Arc::new(LayerPixels::new(16, 16)));
        cache.put(key("b"), Arc::new(LayerPixels::new(16, 16)));
        assert!(cache.get(&key("a")).is_none());
        assert!(cache.get(&key("b")).is_some());
    }
}
