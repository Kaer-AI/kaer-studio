//! One project: a folder holding `project.kaer` (SQLite, WAL) and `assets/`.
//!
//! [`Project`] is thread-safe (one connection behind a mutex, prepared-statement
//! cache) and meant to be shared as `Arc<Project>`. Documents are stored as JSON
//! text so the schema survives model growth.

mod history;
mod records;
mod schema;

pub use history::{Checkpoint, CheckpointInfo, HistoryQuery, NewTxn, TxnKind, TxnRecord, TxnSummary, UndoScope};
pub use records::{Comment, NewComment, NewReview, Review, ReviewStatus, ThreadInfo};
pub use schema::SCHEMA_VERSION;

use crate::assets::{AssetLimits, AssetStore};
use crate::util::{db_err, io_err, DbResult};
use kaer_core::{now_ms, KaerError, ProjectMeta, Result, Scene, SceneId, SceneKind, ShotStatus};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// File name of the project database inside the project folder.
pub const DB_FILE: &str = "project.kaer";
/// Sub-folder holding content-addressed asset files.
pub const ASSETS_DIR: &str = "assets";

/// Options for opening a project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProjectOptions {
    /// Asset cache budget and import cap.
    pub assets: AssetLimits,
}

/// Summary of one scene for lists (no node payload).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneInfo {
    /// Scene id.
    pub id: SceneId,
    /// Display name.
    pub name: String,
    /// `still` or `shot`.
    pub kind: SceneKind,
    /// Frame width in px.
    pub width: u32,
    /// Frame height in px.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Length in frames.
    pub duration: u32,
    /// Storyboard status (`shot.status`).
    pub status: ShotStatus,
    /// Current revision.
    pub rev: u64,
    /// Number of nodes.
    pub nodes: usize,
    /// Storyboard sort key.
    pub order: i64,
    /// Set when the scene is in the project's trash (soft-deleted), Unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_ms: Option<i64>,
}

impl SceneInfo {
    /// Summarise `scene`.
    pub fn of(scene: &Scene) -> Self {
        SceneInfo {
            id: scene.id.clone(),
            name: scene.name.clone(),
            kind: scene.kind,
            width: scene.width,
            height: scene.height,
            fps: scene.fps,
            duration: scene.duration,
            status: scene.shot.status,
            rev: scene.rev,
            nodes: scene.nodes.len(),
            order: scene.order,
            deleted_ms: None,
        }
    }
}

/// An open project. Share it as `Arc<Project>`.
pub struct Project {
    dir: PathBuf,
    conn: Mutex<Connection>,
    assets: AssetStore,
}

impl std::fmt::Debug for Project {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Project").field("dir", &self.dir).finish()
    }
}

fn kind_str(kind: SceneKind) -> &'static str {
    match kind {
        SceneKind::Still => "still",
        SceneKind::Shot => "shot",
    }
}

impl Project {
    /// Create a new project in `dir` (created if missing) with `meta`.
    /// Fails with `conflict` when the folder already holds a project.
    pub fn create(dir: &Path, meta: &ProjectMeta) -> Result<Arc<Project>> {
        Self::create_with(dir, meta, ProjectOptions::default())
    }

    /// [`Project::create`] with explicit options.
    pub fn create_with(dir: &Path, meta: &ProjectMeta, opts: ProjectOptions) -> Result<Arc<Project>> {
        std::fs::create_dir_all(dir).map_err(|e| io_err(e, dir))?;
        if dir.join(DB_FILE).exists() {
            return Err(KaerError::conflict(format!("{} already holds a project", dir.display())));
        }
        let doc = serde_json::to_string(meta)?;
        let project = Self::open_inner(dir, opts, true)?;
        project.conn.lock().execute("INSERT INTO meta (id, doc, updated_ms) VALUES (1, ?1, ?2)", params![doc, meta.updated]).db()?;
        Ok(Arc::new(project))
    }

    /// Open the existing project in `dir`.
    pub fn open(dir: &Path) -> Result<Arc<Project>> {
        Self::open_with(dir, ProjectOptions::default())
    }

    /// [`Project::open`] with explicit options.
    pub fn open_with(dir: &Path, opts: ProjectOptions) -> Result<Arc<Project>> {
        if !dir.join(DB_FILE).is_file() {
            return Err(KaerError::not_found(format!("no project at {}", dir.display())).with_hint("list projects to see what exists"));
        }
        let project = Self::open_inner(dir, opts, false)?;
        let has_meta: bool = project.conn.lock().query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE id = 1)", [], |r| r.get(0)).db()?;
        if !has_meta {
            return Err(KaerError::io(format!("project at {} has no metadata", dir.display())));
        }
        Ok(Arc::new(project))
    }

    fn open_inner(dir: &Path, opts: ProjectOptions, create: bool) -> Result<Project> {
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut conn = Connection::open_with_flags(dir.join(DB_FILE), flags).db()?;
        schema::configure(&conn)?;
        schema::migrate(&mut conn)?;
        let assets = AssetStore::new(dir.join(ASSETS_DIR), opts.assets)?;
        Ok(Project { dir: dir.to_path_buf(), conn: Mutex::new(conn), assets })
    }

    /// The project folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Path of `project.kaer`.
    pub fn db_path(&self) -> PathBuf {
        self.dir.join(DB_FILE)
    }

    /// The project's content-addressed asset files.
    pub fn assets(&self) -> &AssetStore {
        &self.assets
    }

    // ───────────────────────────── meta ─────────────────────────────

    /// Project metadata (settings, brief, palettes, film). `updated` is the
    /// later of the stored value and the last commit.
    pub fn meta(&self) -> Result<ProjectMeta> {
        let conn = self.conn.lock();
        let (doc, updated): (String, i64) =
            conn.prepare_cached("SELECT doc, updated_ms FROM meta WHERE id = 1").db()?.query_row([], |r| Ok((r.get(0)?, r.get(1)?))).db()?;
        drop(conn);
        let mut meta: ProjectMeta = serde_json::from_str(&doc).map_err(|e| KaerError::io(format!("project metadata is unreadable: {e}")))?;
        meta.updated = meta.updated.max(updated);
        Ok(meta)
    }

    /// Replace project metadata.
    pub fn put_meta(&self, meta: &ProjectMeta) -> Result<()> {
        let doc = serde_json::to_string(meta)?;
        let updated = meta.updated.max(now_ms());
        self.conn.lock().prepare_cached("UPDATE meta SET doc = ?1, updated_ms = ?2 WHERE id = 1").db()?.execute(params![doc, updated]).db()?;
        Ok(())
    }

    // ───────────────────────────── scenes ─────────────────────────────

    /// Live scenes in storyboard order (`order`, then id).
    pub fn scenes(&self) -> Result<Vec<SceneInfo>> {
        self.scene_infos("SELECT info, rev, ord, deleted_ms FROM scenes WHERE deleted_ms IS NULL ORDER BY ord, id")
    }

    /// Soft-deleted scenes, most recently deleted first.
    pub fn deleted_scenes(&self) -> Result<Vec<SceneInfo>> {
        self.scene_infos("SELECT info, rev, ord, deleted_ms FROM scenes WHERE deleted_ms IS NOT NULL ORDER BY deleted_ms DESC, id")
    }

    fn scene_infos(&self, sql: &str) -> Result<Vec<SceneInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(sql).db()?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?)))
            .db()?;
        let mut out = Vec::new();
        for row in rows {
            let (info, rev, ord, deleted) = row.db()?;
            let mut info: SceneInfo = serde_json::from_str(&info).map_err(|e| KaerError::io(format!("scene summary is unreadable: {e}")))?;
            info.rev = rev as u64;
            info.order = ord;
            info.deleted_ms = deleted;
            out.push(info);
        }
        Ok(out)
    }

    /// Number of live scenes.
    pub fn scene_count(&self) -> Result<usize> {
        let conn = self.conn.lock();
        let n: i64 = conn.prepare_cached("SELECT COUNT(*) FROM scenes WHERE deleted_ms IS NULL").db()?.query_row([], |r| r.get(0)).db()?;
        Ok(n as usize)
    }

    /// Full document of a live scene.
    pub fn scene(&self, id: &str) -> Result<Scene> {
        let conn = self.conn.lock();
        let doc: Option<String> =
            conn.prepare_cached("SELECT doc FROM scenes WHERE id = ?1 AND deleted_ms IS NULL").db()?.query_row([id], |r| r.get(0)).optional().db()?;
        let doc = match doc {
            Some(d) => d,
            None => return Err(scene_not_found(&conn, id)),
        };
        drop(conn);
        serde_json::from_str(&doc).map_err(|e| KaerError::io(format!("scene \"{id}\" is unreadable: {e}")))
    }

    /// Current revision of a live scene.
    pub fn scene_rev(&self, id: &str) -> Result<u64> {
        let conn = self.conn.lock();
        let rev: Option<i64> =
            conn.prepare_cached("SELECT rev FROM scenes WHERE id = ?1 AND deleted_ms IS NULL").db()?.query_row([id], |r| r.get(0)).optional().db()?;
        rev.map(|r| r as u64).ok_or_else(|| scene_not_found(&conn, id))
    }

    /// True when a scene with this id exists (live or soft-deleted).
    pub fn scene_exists(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let found: bool = conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM scenes WHERE id = ?1)").db()?.query_row([id], |r| r.get(0)).db()?;
        Ok(found)
    }

    /// One more than the largest `order` in use (0 for an empty project).
    pub fn next_order(&self) -> Result<i64> {
        let conn = self.conn.lock();
        let max: Option<i64> = conn.prepare_cached("SELECT MAX(ord) FROM scenes").db()?.query_row([], |r| r.get(0)).db()?;
        Ok(max.map(|m| m + 1).unwrap_or(0))
    }

    /// Insert a new scene as given (its `order` and `rev` are kept).
    /// `conflict` when the id is taken (also by a soft-deleted scene).
    pub fn create_scene(&self, scene: &Scene) -> Result<SceneInfo> {
        if !kaer_core::ids::valid_id(&scene.id) {
            return Err(KaerError::invalid(format!("\"{}\" is not a valid scene id", scene.id)).with_hint("use 1-64 chars of letters, digits, - or _"));
        }
        let doc = serde_json::to_string(scene)?;
        let info = SceneInfo::of(scene);
        let info_json = serde_json::to_string(&info)?;
        let conn = self.conn.lock();
        let res = conn
            .prepare_cached("INSERT INTO scenes (id, ord, kind, doc, info, rev, deleted_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)")
            .db()?
            .execute(params![scene.id, scene.order, kind_str(scene.kind), doc, info_json, scene.rev as i64]);
        match res {
            Ok(_) => Ok(info),
            Err(rusqlite::Error::SqliteFailure(f, _)) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                Err(KaerError::conflict(format!("a scene with id \"{}\" already exists", scene.id)).with_hint("pick another id or restore the deleted scene"))
            }
            Err(e) => Err(db_err(e)),
        }
    }

    /// Put the listed live scenes first, in the given order, followed by the
    /// rest in their current order; renumbers `order` 0..n and patches each
    /// changed scene document's `order` field (rev unchanged). Returns the new list.
    pub fn reorder<S: AsRef<str>>(&self, ids: &[S]) -> Result<Vec<SceneInfo>> {
        let current = self.scenes()?;
        let wanted: Vec<&str> = ids.iter().map(|s| s.as_ref()).collect();
        let mut seen = std::collections::HashSet::new();
        for (i, id) in wanted.iter().enumerate() {
            if !seen.insert(*id) {
                return Err(KaerError::invalid(format!("scene \"{id}\" is listed twice")).at(format!("ids[{i}]")));
            }
            if !current.iter().any(|s| s.id == *id) {
                let conn = self.conn.lock();
                return Err(scene_not_found(&conn, id).at(format!("ids[{i}]")));
            }
        }
        let mut order: Vec<&str> = wanted.clone();
        order.extend(current.iter().map(|s| s.id.as_str()).filter(|id| !seen.contains(id)));
        let old: std::collections::HashMap<&str, i64> = current.iter().map(|s| (s.id.as_str(), s.order)).collect();

        let mut conn = self.conn.lock();
        let tx = conn.transaction().db()?;
        for (pos, id) in order.iter().enumerate() {
            let pos = pos as i64;
            if old.get(id) == Some(&pos) {
                continue;
            }
            let (doc, info): (String, String) = tx.query_row("SELECT doc, info FROM scenes WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).db()?;
            let doc = patch_order(&doc, pos)?;
            let info = patch_order(&info, pos)?;
            tx.execute("UPDATE scenes SET ord = ?2, doc = ?3, info = ?4 WHERE id = ?1", params![id, pos, doc, info]).db()?;
        }
        tx.commit().db()?;
        drop(conn);
        self.scenes()
    }

    /// Move a live scene to the project's trash (recoverable with [`Project::restore_scene`]).
    pub fn delete_scene(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock();
        let n = conn.prepare_cached("UPDATE scenes SET deleted_ms = ?2 WHERE id = ?1 AND deleted_ms IS NULL").db()?.execute(params![id, now_ms()]).db()?;
        if n == 0 {
            return Err(scene_not_found(&conn, id));
        }
        Ok(())
    }

    /// Bring back a soft-deleted scene.
    pub fn restore_scene(&self, id: &str) -> Result<SceneInfo> {
        let conn = self.conn.lock();
        let n = conn.prepare_cached("UPDATE scenes SET deleted_ms = NULL WHERE id = ?1 AND deleted_ms IS NOT NULL").db()?.execute([id]).db()?;
        drop(conn);
        if n == 0 {
            return Err(KaerError::not_found(format!("no deleted scene \"{id}\"")).with_hint("list deleted scenes to see what can be restored"));
        }
        self.scenes()?.into_iter().find(|s| s.id == id).ok_or_else(|| KaerError::internal("restored scene vanished"))
    }

    /// Permanently remove a scene with its history, checkpoints, reviews and comments.
    pub fn purge_scene(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock();
        let n = conn.prepare_cached("DELETE FROM scenes WHERE id = ?1").db()?.execute([id]).db()?;
        if n == 0 {
            return Err(KaerError::not_found(format!("no scene \"{id}\"")));
        }
        Ok(())
    }

    /// The scene to use as the project's cover: `meta.meta.cover` when it names a
    /// live scene, else the first scene in storyboard order.
    pub fn cover_scene(&self) -> Result<Option<SceneId>> {
        let meta = self.meta()?;
        let conn = self.conn.lock();
        if let Some(cover) = meta.meta.get("cover").and_then(|v| v.as_str()) {
            let live: bool =
                conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM scenes WHERE id = ?1 AND deleted_ms IS NULL)").db()?.query_row([cover], |r| r.get(0)).db()?;
            if live {
                return Ok(Some(cover.to_string()));
            }
        }
        let first = conn.prepare_cached("SELECT id FROM scenes WHERE deleted_ms IS NULL ORDER BY ord, id LIMIT 1").db()?.query_row([], |r| r.get(0)).optional().db()?;
        Ok(first)
    }
}

/// Set the top-level `order` field of a JSON object document.
fn patch_order(doc: &str, order: i64) -> Result<String> {
    let mut v: serde_json::Value = serde_json::from_str(doc).map_err(|e| KaerError::io(format!("scene document is unreadable: {e}")))?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("order".into(), order.into());
    }
    Ok(serde_json::to_string(&v)?)
}

/// `not_found` for a scene with a hint naming some live scenes.
pub(crate) fn scene_not_found(conn: &Connection, id: &str) -> KaerError {
    let deleted: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM scenes WHERE id = ?1 AND deleted_ms IS NOT NULL)", [id], |r| r.get(0))
        .unwrap_or(false);
    if deleted {
        return KaerError::not_found(format!("scene \"{id}\" is deleted")).with_hint("restore it first");
    }
    let ids: Vec<String> = conn
        .prepare_cached("SELECT id FROM scenes WHERE deleted_ms IS NULL ORDER BY ord, id LIMIT 12")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default();
    let err = KaerError::not_found(format!("no scene \"{id}\""));
    if ids.is_empty() {
        err.with_hint("the project has no scenes yet; create one")
    } else {
        err.with_hint(format!("use one of: {}", ids.join(", ")))
    }
}

#[cfg(test)]
mod tests;
