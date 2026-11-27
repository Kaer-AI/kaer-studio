//! Read-modify-write of a project's meta (palettes, film) without lost
//! updates between concurrent calls, plus the `project.changed` event.

use crate::engine::Engine;
use crate::events::Event;
use crate::projects::ProjectState;
use kaer_core::model::ProjectMeta;
use kaer_core::Result;
use std::sync::Mutex;

/// Serialises meta updates made by the media tools.
static META_LOCK: Mutex<()> = Mutex::new(());

/// Load the meta, let `f` change it, save it and emit `project.changed`.
/// When `f` fails nothing is written.
pub(crate) fn update<R>(engine: &Engine, project: &ProjectState, f: impl FnOnce(&mut ProjectMeta) -> Result<R>) -> Result<R> {
    let r = {
        let _g = META_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut meta = project.store.meta()?;
        let r = f(&mut meta)?;
        project.store.put_meta(&meta)?;
        r
    };
    changed(engine, project);
    Ok(r)
}

/// Emit `project.changed` for `project`.
pub(crate) fn changed(engine: &Engine, project: &ProjectState) {
    engine.emit(Event::ProjectChanged { project: project.slug.clone() });
}
