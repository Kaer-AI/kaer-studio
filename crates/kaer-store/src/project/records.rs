//! Library items, asset metadata, reviews, comments, assistant threads and kv.

use super::Project;
use crate::util::{db_err, DbResult};
use kaer_core::ids::random_id;
use kaer_core::{now_ms, AssetHash, AssetKind, AssetMeta, KaerError, LibraryItem, Result, SceneId};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// Decision state of a review request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    /// Waiting for the person.
    #[default]
    Pending,
    /// The person approved.
    Approved,
    /// The person asked for changes.
    Changes,
}

impl ReviewStatus {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            ReviewStatus::Pending => "pending",
            ReviewStatus::Approved => "approved",
            ReviewStatus::Changes => "changes",
        }
    }
    fn parse(s: &str) -> ReviewStatus {
        match s {
            "approved" => ReviewStatus::Approved,
            "changes" => ReviewStatus::Changes,
            _ => ReviewStatus::Pending,
        }
    }
}

/// A request for the person to review a frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    /// `rv_…`
    pub id: String,
    /// Scene reviewed.
    pub scene: SceneId,
    /// Frame reviewed.
    pub frame: u32,
    /// The question asked.
    pub message: String,
    /// Decision state.
    pub status: ReviewStatus,
    /// The person's note with the decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who asked.
    pub author: String,
    /// Unix ms.
    pub created_ms: i64,
    /// When decided, Unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_ms: Option<i64>,
    /// Asset hash of the rendered frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<AssetHash>,
}

/// Input for [`Project::create_review`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewReview {
    /// Scene to review.
    pub scene: SceneId,
    /// Frame to review.
    pub frame: u32,
    /// Question for the person.
    pub message: String,
    /// Who asks.
    pub author: String,
    /// Asset hash of the rendered frame.
    #[serde(default)]
    pub image: Option<AssetHash>,
}

/// A note the person pinned on a scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    /// `cm_…`
    pub id: String,
    /// Scene it is pinned on.
    pub scene: SceneId,
    /// Frame, if pinned to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    /// Scene px.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    /// Scene px.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    /// The note.
    pub text: String,
    /// Who wrote it.
    pub author: String,
    /// Unix ms.
    pub created_ms: i64,
    /// Marked done.
    pub resolved: bool,
}

/// Input for [`Project::add_comment`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewComment {
    /// Scene to pin on.
    pub scene: SceneId,
    /// Frame, if any.
    #[serde(default)]
    pub frame: Option<u32>,
    /// Scene px.
    #[serde(default)]
    pub x: Option<f64>,
    /// Scene px.
    #[serde(default)]
    pub y: Option<f64>,
    /// The note.
    pub text: String,
    /// Who writes it.
    pub author: String,
}

/// An assistant thread without its body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadInfo {
    /// Thread id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Unix ms.
    pub updated_ms: i64,
}

fn kind_name(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Image => "image",
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
        AssetKind::Tile => "tile",
        AssetKind::File => "file",
    }
}

fn parse_kind(s: &str) -> AssetKind {
    match s {
        "image" => AssetKind::Image,
        "audio" => AssetKind::Audio,
        "video" => AssetKind::Video,
        "tile" => AssetKind::Tile,
        _ => AssetKind::File,
    }
}

const ASSET_COLS: &str = "hash, kind, mime, name, bytes, w, h, duration_ms, source, created_ms";

fn asset_from_row(r: &Row<'_>) -> rusqlite::Result<AssetMeta> {
    Ok(AssetMeta {
        hash: r.get(0)?,
        kind: parse_kind(&r.get::<_, String>(1)?),
        mime: r.get(2)?,
        name: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64,
        width: r.get::<_, Option<i64>>(5)?.map(|v| v as u32),
        height: r.get::<_, Option<i64>>(6)?.map(|v| v as u32),
        duration_ms: r.get::<_, Option<i64>>(7)?.map(|v| v as u64),
        source: r.get(8)?,
        created: r.get(9)?,
    })
}

const REVIEW_COLS: &str = "id, scene, frame, message, status, note, author, created_ms, decided_ms, image";

fn review_from_row(r: &Row<'_>) -> rusqlite::Result<Review> {
    Ok(Review {
        id: r.get(0)?,
        scene: r.get(1)?,
        frame: r.get::<_, i64>(2)? as u32,
        message: r.get(3)?,
        status: ReviewStatus::parse(&r.get::<_, String>(4)?),
        note: r.get(5)?,
        author: r.get(6)?,
        created_ms: r.get(7)?,
        decided_ms: r.get(8)?,
        image: r.get(9)?,
    })
}

const COMMENT_COLS: &str = "id, scene, frame, x, y, text, author, created_ms, resolved";

fn comment_from_row(r: &Row<'_>) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: r.get(0)?,
        scene: r.get(1)?,
        frame: r.get::<_, Option<i64>>(2)?.map(|v| v as u32),
        x: r.get(3)?,
        y: r.get(4)?,
        text: r.get(5)?,
        author: r.get(6)?,
        created_ms: r.get(7)?,
        resolved: r.get(8)?,
    })
}

fn unreadable(what: &str, e: serde_json::Error) -> KaerError {
    KaerError::io(format!("{what} is unreadable: {e}"))
}

impl Project {
    // ───────────────────────────── library ─────────────────────────────

    /// Saved pieces, by name then id.
    pub fn library(&self) -> Result<Vec<LibraryItem>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT doc FROM library ORDER BY name, id").db()?;
        let docs = stmt.query_map([], |r| r.get::<_, String>(0)).db()?.collect::<rusqlite::Result<Vec<_>>>().db()?;
        drop(stmt);
        drop(conn);
        docs.iter().map(|d| serde_json::from_str(d).map_err(|e| unreadable("library item", e))).collect()
    }

    /// One saved piece.
    pub fn library_item(&self, id: &str) -> Result<LibraryItem> {
        let conn = self.conn.lock();
        let doc: Option<String> = conn.prepare_cached("SELECT doc FROM library WHERE id = ?1").db()?.query_row([id], |r| r.get(0)).optional().db()?;
        drop(conn);
        let doc = doc.ok_or_else(|| KaerError::not_found(format!("no library item \"{id}\"")).with_hint("list library items to see their ids"))?;
        serde_json::from_str(&doc).map_err(|e| unreadable("library item", e))
    }

    /// Insert or replace a saved piece (by id).
    pub fn put_library_item(&self, item: &LibraryItem) -> Result<()> {
        let doc = serde_json::to_string(item)?;
        self.conn
            .lock()
            .prepare_cached("INSERT INTO library (id, name, doc, created_ms) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET name = ?2, doc = ?3")
            .db()?
            .execute(params![item.id, item.name, doc, item.created])
            .db()?;
        Ok(())
    }

    /// Delete a saved piece.
    pub fn delete_library_item(&self, id: &str) -> Result<()> {
        let n = self.conn.lock().prepare_cached("DELETE FROM library WHERE id = ?1").db()?.execute([id]).db()?;
        if n == 0 {
            return Err(KaerError::not_found(format!("no library item \"{id}\"")));
        }
        Ok(())
    }

    // ───────────────────────────── assets ─────────────────────────────

    /// Record asset metadata. The first record of a hash wins (content is
    /// immutable); returns the stored record.
    pub fn record_asset(&self, meta: &AssetMeta) -> Result<AssetMeta> {
        let conn = self.conn.lock();
        conn.prepare_cached(&format!("INSERT INTO assets ({ASSET_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT(hash) DO NOTHING"))
            .db()?
            .execute(params![
                meta.hash,
                kind_name(meta.kind),
                meta.mime,
                meta.name,
                meta.size as i64,
                meta.width.map(i64::from),
                meta.height.map(i64::from),
                meta.duration_ms.map(|d| d as i64),
                meta.source,
                meta.created
            ])
            .db()?;
        let stored = conn.prepare_cached(&format!("SELECT {ASSET_COLS} FROM assets WHERE hash = ?1")).db()?.query_row([&meta.hash], asset_from_row).db()?;
        Ok(stored)
    }

    /// Store bytes as an asset file and record its metadata (`source` e.g.
    /// `url:https://…`, `render`, `ext:server/tool`).
    pub fn import_bytes(&self, bytes: &[u8], name: &str, mime_hint: Option<&str>, source: Option<&str>) -> Result<AssetMeta> {
        let mut meta = self.assets.put_bytes(bytes, name, mime_hint)?;
        meta.source = source.map(str::to_string);
        self.record_asset(&meta)
    }

    /// Import a regular file from disk (size-capped) and record it. Files in
    /// Kaer's private folders are refused before anything is read or recorded
    /// (see [`crate::assets::AssetStore::import_path`]).
    pub fn import_path(&self, path: &Path, name: Option<&str>) -> Result<AssetMeta> {
        let meta = self.assets.import_path(path, name)?;
        self.record_asset(&meta)
    }

    /// Recorded metadata of one asset.
    pub fn asset_meta(&self, hash: &str) -> Result<Option<AssetMeta>> {
        let conn = self.conn.lock();
        let meta = conn.prepare_cached(&format!("SELECT {ASSET_COLS} FROM assets WHERE hash = ?1")).db()?.query_row([hash], asset_from_row).optional().db()?;
        Ok(meta)
    }

    /// Recorded assets, newest first, optionally of one kind.
    pub fn list_assets(&self, kind: Option<AssetKind>) -> Result<Vec<AssetMeta>> {
        let conn = self.conn.lock();
        let mut stmt =
            conn.prepare_cached(&format!("SELECT {ASSET_COLS} FROM assets WHERE ?1 IS NULL OR kind = ?1 ORDER BY created_ms DESC, hash")).db()?;
        let rows = stmt.query_map([kind.map(kind_name)], asset_from_row).db()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().db()
    }

    /// Forget an asset's metadata (the immutable file stays; it may be shared).
    pub fn delete_asset_meta(&self, hash: &str) -> Result<bool> {
        let n = self.conn.lock().prepare_cached("DELETE FROM assets WHERE hash = ?1").db()?.execute([hash]).db()?;
        Ok(n > 0)
    }

    // ───────────────────────────── reviews ─────────────────────────────

    /// Open a pending review request on an existing scene.
    pub fn create_review(&self, req: &NewReview) -> Result<Review> {
        let review = Review {
            id: random_id("rv"),
            scene: req.scene.clone(),
            frame: req.frame,
            message: req.message.clone(),
            status: ReviewStatus::Pending,
            note: None,
            author: req.author.clone(),
            created_ms: now_ms(),
            decided_ms: None,
            image: req.image.clone(),
        };
        let conn = self.conn.lock();
        conn.prepare_cached(&format!("INSERT INTO reviews ({REVIEW_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"))
            .db()?
            .execute(params![
                review.id,
                review.scene,
                review.frame as i64,
                review.message,
                review.status.as_str(),
                review.note,
                review.author,
                review.created_ms,
                review.decided_ms,
                review.image
            ])
            .map_err(|e| scene_ref_err(e, &req.scene))?;
        Ok(review)
    }

    /// One review.
    pub fn review(&self, id: &str) -> Result<Review> {
        let conn = self.conn.lock();
        let row = conn.prepare_cached(&format!("SELECT {REVIEW_COLS} FROM reviews WHERE id = ?1")).db()?.query_row([id], review_from_row).optional().db()?;
        row.ok_or_else(|| KaerError::not_found(format!("no review \"{id}\"")).with_hint("list reviews to see their ids"))
    }

    /// Reviews newest first, optionally only those in `status` / on `scene`.
    pub fn reviews(&self, status: Option<ReviewStatus>, scene: Option<&str>) -> Result<Vec<Review>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare_cached(&format!(
                "SELECT {REVIEW_COLS} FROM reviews WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR scene = ?2) ORDER BY created_ms DESC, id"
            ))
            .db()?;
        let rows = stmt.query_map(params![status.map(ReviewStatus::as_str), scene], review_from_row).db()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().db()
    }

    /// Record the person's decision (`approved` or `changes`) and note.
    pub fn decide_review(&self, id: &str, status: ReviewStatus, note: Option<&str>) -> Result<Review> {
        if status == ReviewStatus::Pending {
            return Err(KaerError::invalid("a decision must be approved or changes"));
        }
        let n = self
            .conn
            .lock()
            .prepare_cached("UPDATE reviews SET status = ?2, note = ?3, decided_ms = ?4 WHERE id = ?1")
            .db()?
            .execute(params![id, status.as_str(), note, now_ms()])
            .db()?;
        if n == 0 {
            return Err(KaerError::not_found(format!("no review \"{id}\"")));
        }
        self.review(id)
    }

    // ───────────────────────────── comments ─────────────────────────────

    /// Pin a note on an existing scene.
    pub fn add_comment(&self, c: &NewComment) -> Result<Comment> {
        let comment = Comment {
            id: random_id("cm"),
            scene: c.scene.clone(),
            frame: c.frame,
            x: c.x,
            y: c.y,
            text: c.text.clone(),
            author: c.author.clone(),
            created_ms: now_ms(),
            resolved: false,
        };
        let conn = self.conn.lock();
        conn.prepare_cached(&format!("INSERT INTO comments ({COMMENT_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)"))
            .db()?
            .execute(params![
                comment.id,
                comment.scene,
                comment.frame.map(i64::from),
                comment.x,
                comment.y,
                comment.text,
                comment.author,
                comment.created_ms
            ])
            .map_err(|e| scene_ref_err(e, &c.scene))?;
        Ok(comment)
    }

    /// Comments oldest first, optionally on one scene and/or only unresolved ones.
    pub fn comments(&self, scene: Option<&str>, unresolved_only: bool) -> Result<Vec<Comment>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare_cached(&format!(
                "SELECT {COMMENT_COLS} FROM comments WHERE (?1 IS NULL OR scene = ?1) AND (?2 = 0 OR resolved = 0) ORDER BY created_ms, id"
            ))
            .db()?;
        let rows = stmt.query_map(params![scene, unresolved_only], comment_from_row).db()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().db()
    }

    /// Mark a comment resolved (or reopen it).
    pub fn resolve_comment(&self, id: &str, resolved: bool) -> Result<()> {
        let n = self.conn.lock().prepare_cached("UPDATE comments SET resolved = ?2 WHERE id = ?1").db()?.execute(params![id, resolved]).db()?;
        if n == 0 {
            return Err(KaerError::not_found(format!("no comment \"{id}\"")));
        }
        Ok(())
    }

    /// Delete a comment.
    pub fn delete_comment(&self, id: &str) -> Result<()> {
        let n = self.conn.lock().prepare_cached("DELETE FROM comments WHERE id = ?1").db()?.execute([id]).db()?;
        if n == 0 {
            return Err(KaerError::not_found(format!("no comment \"{id}\"")));
        }
        Ok(())
    }

    // ───────────────────────────── threads ─────────────────────────────

    /// Assistant threads, most recently updated first.
    pub fn threads(&self) -> Result<Vec<ThreadInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT id, title, updated_ms FROM threads ORDER BY updated_ms DESC, id").db()?;
        let rows = stmt.query_map([], |r| Ok(ThreadInfo { id: r.get(0)?, title: r.get(1)?, updated_ms: r.get(2)? })).db()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().db()
    }

    /// One thread's row and JSON body; `None` when absent.
    pub fn thread(&self, id: &str) -> Result<Option<(ThreadInfo, Value)>> {
        let conn = self.conn.lock();
        let row = conn
            .prepare_cached("SELECT id, title, updated_ms, doc FROM threads WHERE id = ?1")
            .db()?
            .query_row([id], |r| Ok((ThreadInfo { id: r.get(0)?, title: r.get(1)?, updated_ms: r.get(2)? }, r.get::<_, String>(3)?)))
            .optional()
            .db()?;
        drop(conn);
        match row {
            None => Ok(None),
            Some((info, doc)) => Ok(Some((info, serde_json::from_str(&doc).map_err(|e| unreadable("thread", e))?))),
        }
    }

    /// Insert or replace a thread; stamps `updated_ms` with now.
    pub fn put_thread(&self, id: &str, title: &str, body: &Value) -> Result<ThreadInfo> {
        let doc = serde_json::to_string(body)?;
        let now = now_ms();
        self.conn
            .lock()
            .prepare_cached("INSERT INTO threads (id, title, doc, updated_ms) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET title = ?2, doc = ?3, updated_ms = ?4")
            .db()?
            .execute(params![id, title, doc, now])
            .db()?;
        Ok(ThreadInfo { id: id.to_string(), title: title.to_string(), updated_ms: now })
    }

    /// Delete a thread; `false` when it did not exist.
    pub fn delete_thread(&self, id: &str) -> Result<bool> {
        let n = self.conn.lock().prepare_cached("DELETE FROM threads WHERE id = ?1").db()?.execute([id]).db()?;
        Ok(n > 0)
    }

    // ───────────────────────────── kv ─────────────────────────────

    /// Misc JSON by key; `None` when absent.
    pub fn kv_get(&self, key: &str) -> Result<Option<Value>> {
        let conn = self.conn.lock();
        let v: Option<String> = conn.prepare_cached("SELECT value FROM kv WHERE key = ?1").db()?.query_row([key], |r| r.get(0)).optional().db()?;
        drop(conn);
        v.map(|s| serde_json::from_str(&s).map_err(|e| unreadable("kv value", e))).transpose()
    }

    /// Set a key.
    pub fn kv_put(&self, key: &str, value: &Value) -> Result<()> {
        let s = serde_json::to_string(value)?;
        self.conn
            .lock()
            .prepare_cached("INSERT INTO kv (key, value, updated_ms) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value = ?2, updated_ms = ?3")
            .db()?
            .execute(params![key, s, now_ms()])
            .db()?;
        Ok(())
    }

    /// Remove a key; `false` when it did not exist.
    pub fn kv_delete(&self, key: &str) -> Result<bool> {
        let n = self.conn.lock().prepare_cached("DELETE FROM kv WHERE key = ?1").db()?.execute([key]).db()?;
        Ok(n > 0)
    }
}

/// Foreign-key failures on scene references become a scene `not_found`.
fn scene_ref_err(e: rusqlite::Error, scene: &str) -> KaerError {
    let err = db_err(e);
    if err.code == kaer_core::ErrorCode::NotFound {
        KaerError::not_found(format!("no scene \"{scene}\"")).with_hint("list scenes to see their ids")
    } else {
        err
    }
}
