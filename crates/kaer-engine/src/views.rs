//! Read-only views the app UI and the HTTP server need besides tool calls:
//! the stage view (SVG + geometry), playback frames, thumbnails, the
//! eyedropper, activity, asset/layer bytes, workspace files and uploads.
//! docs/ARCHITECTURE.md (HTTP API), docs/ENGINE.md (Rendering paths).
//!
//! - `stage`: [`Engine::scene_view`] / [`Engine::scene_view_with`] and
//!   [`Engine::frames`] / [`Engine::frames_with`] (`camera: false` is the
//!   Layout view: world px, no camera), [`Engine::thumb`],
//!   [`Engine::sample_color`], [`Engine::asset_bytes`], [`Engine::layer_png`].
//! - `files`: [`Engine::workspace_file`], [`Engine::upload`], [`Engine::reveal`].
//! - `activity`: [`Engine::activity`].
//! - `cache`: the LRU caches behind them, keyed by scene revision.

use crate::engine::Engine;

mod activity;
mod cache;
mod files;
mod stage;

pub(crate) use cache::ViewState;
pub(crate) use stage::{evaluated, geometry, view_frame};

/// Called after every commit: drop the scene's cache entries of older revisions.
pub(crate) fn scene_changed(engine: &Engine, project: &str, scene: &str, rev: u64) {
    engine.views.scene_changed(project, scene, rev);
}

/// A scene appeared, disappeared or was recreated: drop all its cache entries.
pub(crate) fn forget_scene(engine: &Engine, project: &str, scene: &str) {
    engine.views.forget_scene(project, scene);
}

/// A project was created, deleted or restored: drop all its cache entries.
pub(crate) fn forget_project(engine: &Engine, project: &str) {
    engine.views.forget_project(project);
}
