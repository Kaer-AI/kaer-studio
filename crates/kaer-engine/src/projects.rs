//! Open projects and their scenes in memory. Reads take an `Arc<Scene>`
//! snapshot (no lock held while rendering); writes go through
//! [`crate::commit`], which holds the scene's write mutex only for
//! compile → commit → swap. See docs/ENGINE.md (Projects and scenes in memory).

use kaer_core::model::{AssetHash, Scene, SceneId};
use kaer_core::{KaerError, Result};
use kaer_render::AssetSource;
use kaer_store::Project;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// One scene's cached document plus its writer lock.
pub struct SceneSlot {
    doc: RwLock<Arc<Scene>>,
    /// Held by the commit pipeline for compile → commit → swap.
    pub(crate) write: Mutex<()>,
}

impl SceneSlot {
    fn new(scene: Scene) -> SceneSlot {
        SceneSlot { doc: RwLock::new(Arc::new(scene)), write: Mutex::new(()) }
    }

    /// The current document (cheap snapshot).
    pub fn get(&self) -> Arc<Scene> {
        self.doc.read().clone()
    }

    /// Replace the cached document (commit pipeline; call with `write` held).
    pub(crate) fn swap(&self, scene: Arc<Scene>) {
        *self.doc.write() = scene;
    }
}

/// An open project: its store, cached scenes and asset source.
pub struct ProjectState {
    /// Folder slug (the project's id in tool calls).
    pub slug: String,
    /// The project database + assets.
    pub store: Arc<Project>,
    /// `kaer_render::AssetSource` over the store.
    pub assets: Arc<ProjectAssets>,
    scenes: RwLock<HashMap<SceneId, Arc<SceneSlot>>>,
}

impl ProjectState {
    /// Wrap an opened store.
    pub fn new(slug: impl Into<String>, store: Arc<Project>) -> ProjectState {
        let assets = Arc::new(ProjectAssets { store: store.clone() });
        ProjectState { slug: slug.into(), store, assets, scenes: RwLock::new(HashMap::new()) }
    }

    /// Project folder.
    pub fn dir(&self) -> PathBuf {
        self.store.dir().to_path_buf()
    }

    /// The scene's slot, loading it from the store on first use. `not_found`
    /// (with the store's hint) when the scene does not exist or is deleted.
    pub fn slot(&self, id: &str) -> Result<Arc<SceneSlot>> {
        if let Some(s) = self.scenes.read().get(id) {
            return Ok(s.clone());
        }
        let scene = self.store.scene(id)?;
        let mut w = self.scenes.write();
        // Another thread may have loaded it meanwhile: keep the first.
        let slot = w.entry(id.to_string()).or_insert_with(|| Arc::new(SceneSlot::new(scene)));
        Ok(slot.clone())
    }

    /// Current document of a scene.
    pub fn scene(&self, id: &str) -> Result<Arc<Scene>> {
        Ok(self.slot(id)?.get())
    }

    /// Put a freshly created/restored scene into the cache (after the store has it).
    pub fn insert_scene(&self, scene: Scene) -> Arc<SceneSlot> {
        let id = scene.id.clone();
        let slot = Arc::new(SceneSlot::new(scene));
        self.scenes.write().insert(id, slot.clone());
        slot
    }

    /// Drop a scene from the cache (deleted, or changed behind the cache's back,
    /// e.g. `reorder` patching `order`). The next read reloads it.
    pub fn forget_scene(&self, id: &str) {
        self.scenes.write().remove(id);
    }

    /// Drop every cached scene.
    pub fn forget_all(&self) {
        self.scenes.write().clear();
    }

    /// Ids of scenes currently cached.
    pub fn cached_scene_ids(&self) -> Vec<SceneId> {
        let mut ids: Vec<SceneId> = self.scenes.read().keys().cloned().collect();
        ids.sort();
        ids
    }
}

/// Asset bytes for rendering, from the project's content-addressed store.
pub struct ProjectAssets {
    store: Arc<Project>,
}

impl ProjectAssets {
    /// The store behind it.
    pub fn store(&self) -> &Arc<Project> {
        &self.store
    }

    /// Bytes of an asset or `not_found`.
    pub fn bytes(&self, hash: &str) -> Result<Arc<Vec<u8>>> {
        self.store
            .assets()
            .get_bytes(hash)?
            .ok_or_else(|| KaerError::not_found(format!("no asset {hash}")).with_hint("list assets with library {\"action\":\"list\",\"kind\":\"assets\"}"))
    }

    /// Store encoded bytes (paint tiles); returns their hashes in order.
    pub fn put_many(&self, items: &[Vec<u8>]) -> Result<Vec<AssetHash>> {
        self.store.assets().put_many(items)
    }
}

impl AssetSource for ProjectAssets {
    fn asset_bytes(&self, hash: &str) -> Option<Arc<Vec<u8>>> {
        match self.store.assets().get_bytes(hash) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(hash, error = %e, "asset read failed");
                None
            }
        }
    }
}
