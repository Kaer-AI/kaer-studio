//! View caches: stage views, playback frames, node geometry and thumbnails.
//! Every key carries the scene revision, so a commit can never serve stale
//! data; [`ViewState::scene_changed`] just frees what the new revision made
//! unreachable.

use kaer_core::model::NodeId;
use kaer_render::NodeGeom;
use lru::LruCache;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::hash::Hash;
use std::num::NonZeroUsize;
use std::sync::Arc;

/// Stage views kept (scene JSON + SVG + geometry each).
const VIEWS: usize = 48;
/// Playback frame SVGs kept.
const FRAMES: usize = 720;
/// Geometry maps kept (shared by `read` and the stage view).
const GEOMETRY: usize = 96;
/// Thumbnails kept.
const THUMBS: usize = 256;

/// `(project, scene, rev, frame)`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FrameKey {
    pub project: String,
    pub scene: String,
    pub rev: u64,
    pub frame: u32,
}

impl FrameKey {
    /// A key for one frame of one revision.
    pub(crate) fn new(project: &str, scene: &str, rev: u64, frame: u32) -> FrameKey {
        FrameKey { project: project.to_string(), scene: scene.to_string(), rev, frame }
    }
}

/// A thumbnail: a frame at a size.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ThumbKey {
    pub frame: FrameKey,
    pub size: u32,
}

/// Node geometry of an evaluated scene.
pub(crate) type Geometry = Arc<HashMap<NodeId, NodeGeom>>;

/// Something a cache entry is keyed by.
pub(crate) trait Keyed {
    fn frame_key(&self) -> &FrameKey;
}

impl Keyed for FrameKey {
    fn frame_key(&self) -> &FrameKey {
        self
    }
}

impl Keyed for ThumbKey {
    fn frame_key(&self) -> &FrameKey {
        &self.frame
    }
}

/// A small thread-safe LRU.
pub(crate) struct Lru<K: Hash + Eq, V: Clone> {
    inner: Mutex<LruCache<K, V>>,
}

impl<K: Hash + Eq + Keyed + Clone, V: Clone> Lru<K, V> {
    fn new(cap: usize) -> Self {
        Lru { inner: Mutex::new(LruCache::new(NonZeroUsize::new(cap.max(1)).unwrap_or(NonZeroUsize::MIN))) }
    }

    /// A cached value (marks it recently used).
    pub(crate) fn get(&self, k: &K) -> Option<V> {
        self.inner.lock().get(k).cloned()
    }

    /// Store a value.
    pub(crate) fn put(&self, k: K, v: V) {
        self.inner.lock().put(k, v);
    }

    /// Number of entries.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.inner.lock().len()
    }

    /// Drop every entry whose key matches.
    fn drop_where(&self, f: impl Fn(&FrameKey) -> bool) {
        let mut g = self.inner.lock();
        let doomed: Vec<K> = g.iter().filter(|(k, _)| f(k.frame_key())).map(|(k, _)| k.clone()).collect();
        for k in doomed {
            g.pop(&k);
        }
    }
}

/// View caches held by the engine.
pub(crate) struct ViewState {
    /// `GET /api/scene` bodies.
    pub(crate) views: Lru<FrameKey, Arc<Value>>,
    /// Playback SVGs (`GET /api/frames`).
    pub(crate) frames: Lru<FrameKey, Arc<String>>,
    /// `Renderer::geometry` of evaluated scenes.
    pub(crate) geometry: Lru<FrameKey, Geometry>,
    /// Thumbnail PNGs.
    pub(crate) thumbs: Lru<ThumbKey, Arc<Vec<u8>>>,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState { views: Lru::new(VIEWS), frames: Lru::new(FRAMES), geometry: Lru::new(GEOMETRY), thumbs: Lru::new(THUMBS) }
    }
}

impl ViewState {
    fn drop_where(&self, f: impl Fn(&FrameKey) -> bool + Copy) {
        self.views.drop_where(f);
        self.frames.drop_where(f);
        self.geometry.drop_where(f);
        self.thumbs.drop_where(f);
    }

    /// A scene reached `rev`: drop its older entries.
    pub(crate) fn scene_changed(&self, project: &str, scene: &str, rev: u64) {
        self.drop_where(|k| k.project == project && k.scene == scene && k.rev < rev);
    }

    /// A scene was created, deleted, restored or recreated: drop all of its entries.
    pub(crate) fn forget_scene(&self, project: &str, scene: &str) {
        self.drop_where(|k| k.project == project && k.scene == scene);
    }

    /// A project was created, deleted or restored: drop all of its entries.
    pub(crate) fn forget_project(&self, project: &str) {
        self.drop_where(|k| k.project == project);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_by_scene_and_rev() {
        let v = ViewState::default();
        v.frames.put(FrameKey::new("p", "a", 1, 0), Arc::new("a1".into()));
        v.frames.put(FrameKey::new("p", "a", 2, 0), Arc::new("a2".into()));
        v.frames.put(FrameKey::new("p", "b", 1, 0), Arc::new("b1".into()));
        v.thumbs.put(ThumbKey { frame: FrameKey::new("q", "a", 1, 0), size: 64 }, Arc::new(vec![1]));
        v.scene_changed("p", "a", 2);
        assert!(v.frames.get(&FrameKey::new("p", "a", 1, 0)).is_none());
        assert!(v.frames.get(&FrameKey::new("p", "a", 2, 0)).is_some());
        v.forget_scene("p", "b");
        assert_eq!(v.frames.len(), 1);
        v.forget_project("q");
        assert_eq!(v.thumbs.len(), 0);
    }
}
