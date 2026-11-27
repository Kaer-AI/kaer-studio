//! Transactions (append-only history with undo/redo linkage) and checkpoints.

use super::{kind_str, scene_not_found, Project, SceneInfo};
use crate::util::DbResult;
use crate::TxnId;
use kaer_core::ops::Op;
use kaer_core::{now_ms, KaerError, Result, Scene, SceneId, Txn};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};

/// Default and maximum page size for [`Project::history`].
const DEFAULT_PAGE: usize = 50;
const MAX_PAGE: usize = 500;
/// How far back [`Project::last_redoable`] looks.
const REDO_SCAN: i64 = 500;

/// What a transaction is relative to the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxnKind {
    /// An ordinary forward change.
    Do,
    /// Reverts a `do` or `redo` txn (`undo_of`).
    Undo,
    /// Reverts an `undo` txn (`undo_of`), i.e. re-applies the original change.
    Redo,
}

impl TxnKind {
    fn as_str(self) -> &'static str {
        match self {
            TxnKind::Do => "do",
            TxnKind::Undo => "undo",
            TxnKind::Redo => "redo",
        }
    }
    fn parse(s: &str) -> TxnKind {
        match s {
            "undo" => TxnKind::Undo,
            "redo" => TxnKind::Redo,
            _ => TxnKind::Do,
        }
    }
}

/// A change to commit with [`Project::commit`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewTxn {
    /// Display name of who did it ("You", "Claude Code", "Assistant").
    pub author: String,
    /// Caller kind, e.g. `person`, `agent`, `assistant`.
    pub author_kind: String,
    /// Session id of the caller, for per-session undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// One-line description.
    pub summary: String,
    /// Ops applied, in order.
    pub ops: Vec<Op>,
    /// Inverse ops in undo order (as returned by `ops::apply_all`).
    pub inverse: Vec<Op>,
    /// Where on the frame the change happened, scene px.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<[f64; 2]>,
    /// When this txn reverts another one (undo or redo), its id. The target is
    /// marked `undone_by` this txn in the same database transaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<TxnId>,
}

/// A history row without op payloads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxnSummary {
    /// Store-assigned id, increasing.
    pub id: TxnId,
    /// Scene changed.
    pub scene: SceneId,
    /// do / undo / redo.
    pub kind: TxnKind,
    /// Display name of the author.
    pub author: String,
    /// Caller kind of the author.
    pub author_kind: String,
    /// Session id of the author.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// One-line description.
    pub summary: String,
    /// Scene revision before the change.
    pub rev_before: u64,
    /// Scene revision after the change.
    pub rev: u64,
    /// Unix ms.
    pub created_ms: i64,
    /// Focus point, scene px.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<[f64; 2]>,
    /// The txn this one reverts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<TxnId>,
    /// The txn that reverted this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_by: Option<TxnId>,
    /// Number of ops.
    pub op_count: usize,
}

/// A history row with its ops and inverse.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxnRecord {
    /// The summary fields.
    #[serde(flatten)]
    pub info: TxnSummary,
    /// Ops applied, in order.
    pub ops: Vec<Op>,
    /// Inverse ops in undo order.
    pub inverse: Vec<Op>,
}

impl TxnRecord {
    /// As a `kaer_core::Txn` (`undone` = has `undone_by`).
    pub fn to_txn(&self) -> Txn {
        Txn {
            id: self.info.id,
            scene: self.info.scene.clone(),
            author: self.info.author.clone(),
            session: self.info.session.clone(),
            summary: self.info.summary.clone(),
            ts: self.info.created_ms,
            ops: self.ops.clone(),
            inverse: self.inverse.clone(),
            rev_before: self.info.rev_before,
            rev_after: self.info.rev,
            undone: self.info.undone_by.is_some(),
            focus: self.info.focus,
        }
    }
}

/// Filter and paging for [`Project::history`]. Results are newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryQuery {
    /// Only this scene.
    pub scene: Option<SceneId>,
    /// Only this author (display name).
    pub author: Option<String>,
    /// Only this session.
    pub session: Option<String>,
    /// Only txns with id < this (paging cursor: pass the last id of the previous page).
    pub before: Option<TxnId>,
    /// Page size; 0 = 50, capped at 500.
    pub limit: usize,
}

/// Whose changes per-author undo looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoScope<'a> {
    /// Changes by this author display name.
    Author(&'a str),
    /// Changes made in this session.
    Session(&'a str),
}

impl UndoScope<'_> {
    fn column(&self) -> &'static str {
        match self {
            UndoScope::Author(_) => "author",
            UndoScope::Session(_) => "session",
        }
    }
    fn value(&self) -> &str {
        match self {
            UndoScope::Author(v) | UndoScope::Session(v) => v,
        }
    }
}

/// A checkpoint row without its snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckpointInfo {
    /// Store-assigned id.
    pub id: i64,
    /// The scene it covers; `None` = every live scene at the time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<SceneId>,
    /// Display name.
    pub name: String,
    /// Number of scenes in the snapshot.
    pub scenes: usize,
    /// Unix ms.
    pub created_ms: i64,
}

/// A checkpoint with the scene documents it saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// The row.
    pub info: CheckpointInfo,
    /// Scene documents as they were (with their revs at the time).
    pub scenes: Vec<Scene>,
}

const SUMMARY_COLS: &str =
    "id, scene, kind, author, author_kind, session, summary, rev_before, rev, created_ms, focus, undo_of, undone_by, op_count";

fn summary_from_row(r: &Row<'_>) -> rusqlite::Result<TxnSummary> {
    let kind: String = r.get(2)?;
    let focus: Option<String> = r.get(10)?;
    Ok(TxnSummary {
        id: r.get(0)?,
        scene: r.get(1)?,
        kind: TxnKind::parse(&kind),
        author: r.get(3)?,
        author_kind: r.get(4)?,
        session: r.get(5)?,
        summary: r.get(6)?,
        rev_before: r.get::<_, i64>(7)? as u64,
        rev: r.get::<_, i64>(8)? as u64,
        created_ms: r.get(9)?,
        focus: focus.and_then(|f| serde_json::from_str(&f).ok()),
        undo_of: r.get(11)?,
        undone_by: r.get(12)?,
        op_count: r.get::<_, i64>(13)? as usize,
    })
}

impl Project {
    /// Write the new scene document (with its bumped `rev`) and the txn row in
    /// one database transaction. Fails with `conflict` when the stored rev is not
    /// `expected_rev`, and when `undo_of` names a txn that is already undone.
    /// Returns the new txn id.
    pub fn commit(&self, scene: &Scene, expected_rev: u64, txn: &NewTxn) -> Result<TxnId> {
        if scene.rev <= expected_rev {
            return Err(KaerError::invalid(format!("new rev {} must be greater than expected rev {expected_rev}", scene.rev))
                .with_hint("bump scene.rev before committing"));
        }
        let doc = serde_json::to_string(scene)?;
        let info = serde_json::to_string(&SceneInfo::of(scene))?;
        let ops = serde_json::to_string(&txn.ops)?;
        let inverse = serde_json::to_string(&txn.inverse)?;
        let focus = txn.focus.map(|f| serde_json::to_string(&f)).transpose()?;
        let now = now_ms();

        let mut conn = self.conn.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).db()?;
        let stored: Option<(i64, Option<i64>)> =
            tx.prepare_cached("SELECT rev, deleted_ms FROM scenes WHERE id = ?1").db()?.query_row([&scene.id], |r| Ok((r.get(0)?, r.get(1)?))).optional().db()?;
        match stored {
            None | Some((_, Some(_))) => return Err(scene_not_found(&tx, &scene.id)),
            Some((rev, None)) if rev as u64 != expected_rev => {
                return Err(KaerError::conflict(format!("scene \"{}\" is at rev {rev}, not {expected_rev}", scene.id))
                    .with_hint("someone else changed it; re-read the scene and retry"));
            }
            Some(_) => {}
        }
        let kind = match txn.undo_of {
            None => TxnKind::Do,
            Some(target) => undo_kind(&tx, target, &scene.id)?,
        };
        tx.prepare_cached("UPDATE scenes SET doc = ?2, info = ?3, rev = ?4, ord = ?5, kind = ?6 WHERE id = ?1")
            .db()?
            .execute(params![scene.id, doc, info, scene.rev as i64, scene.order, kind_str(scene.kind)])
            .db()?;
        tx.prepare_cached(
            "INSERT INTO txns (scene, kind, rev_before, rev, author, author_kind, session, summary, op_count, ops, inverse, focus, created_ms, undo_of)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )
        .db()?
        .execute(params![
            scene.id,
            kind.as_str(),
            expected_rev as i64,
            scene.rev as i64,
            txn.author,
            txn.author_kind,
            txn.session,
            txn.summary,
            txn.ops.len() as i64,
            ops,
            inverse,
            focus,
            now,
            txn.undo_of
        ])
        .db()?;
        let id = tx.last_insert_rowid();
        if let Some(target) = txn.undo_of {
            tx.prepare_cached("UPDATE txns SET undone_by = ?2 WHERE id = ?1").db()?.execute(params![target, id]).db()?;
        }
        tx.prepare_cached("UPDATE meta SET updated_ms = MAX(updated_ms, ?1) WHERE id = 1").db()?.execute([now]).db()?;
        tx.commit().db()?;
        Ok(id)
    }

    /// History rows, newest first, without op payloads.
    pub fn history(&self, q: &HistoryQuery) -> Result<Vec<TxnSummary>> {
        let mut sql = format!("SELECT {SUMMARY_COLS} FROM txns WHERE 1 = 1");
        let mut args: Vec<SqlValue> = Vec::new();
        let filters = [("scene", &q.scene), ("author", &q.author), ("session", &q.session)];
        for (col, val) in filters {
            if let Some(v) = val {
                args.push(SqlValue::Text(v.clone()));
                sql.push_str(&format!(" AND {col} = ?{}", args.len()));
            }
        }
        if let Some(before) = q.before {
            args.push(SqlValue::Integer(before));
            sql.push_str(&format!(" AND id < ?{}", args.len()));
        }
        let limit = if q.limit == 0 { DEFAULT_PAGE } else { q.limit.min(MAX_PAGE) };
        sql.push_str(&format!(" ORDER BY id DESC LIMIT {limit}"));
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(&sql).db()?;
        let rows = stmt.query_map(params_from_iter(args), summary_from_row).db()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().db()
    }

    /// One txn with its ops and inverse.
    pub fn txn(&self, id: TxnId) -> Result<TxnRecord> {
        let conn = self.conn.lock();
        let sql = format!("SELECT {SUMMARY_COLS}, ops, inverse FROM txns WHERE id = ?1");
        let row = conn
            .prepare_cached(&sql)
            .db()?
            .query_row([id], |r| Ok((summary_from_row(r)?, r.get::<_, String>(14)?, r.get::<_, String>(15)?)))
            .optional()
            .db()?;
        drop(conn);
        let (info, ops, inverse) = row.ok_or_else(|| KaerError::not_found(format!("no change #{id}")).with_hint("list history to see change ids"))?;
        let ops = serde_json::from_str(&ops).map_err(|e| KaerError::io(format!("change #{id} ops are unreadable: {e}")))?;
        let inverse = serde_json::from_str(&inverse).map_err(|e| KaerError::io(format!("change #{id} inverse is unreadable: {e}")))?;
        Ok(TxnRecord { info, ops, inverse })
    }

    /// Txns in `scene` newer than `after`, oldest first, with their ops: what an
    /// undo of `after` would land on top of. At most `limit` rows (0 = 500); a
    /// full page means there may be more.
    pub fn txns_after(&self, scene: &str, after: TxnId, limit: usize) -> Result<Vec<TxnRecord>> {
        let limit = if limit == 0 { MAX_PAGE } else { limit };
        let sql = format!("SELECT {SUMMARY_COLS}, ops, inverse FROM txns WHERE scene = ?1 AND id > ?2 ORDER BY id LIMIT {limit}");
        let raw = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare_cached(&sql).db()?;
            let rows = stmt.query_map(params![scene, after], |r| Ok((summary_from_row(r)?, r.get::<_, String>(14)?, r.get::<_, String>(15)?))).db()?;
            rows.collect::<rusqlite::Result<Vec<_>>>().db()?
        };
        raw.into_iter()
            .map(|(info, ops, inverse)| {
                let id = info.id;
                let ops = serde_json::from_str(&ops).map_err(|e| KaerError::io(format!("change #{id} ops are unreadable: {e}")))?;
                let inverse = serde_json::from_str(&inverse).map_err(|e| KaerError::io(format!("change #{id} inverse is unreadable: {e}")))?;
                Ok(TxnRecord { info, ops, inverse })
            })
            .collect()
    }

    /// The newest `do`/`redo` txn in `scene` by `scope` that is not undone yet:
    /// what per-author undo reverts next.
    pub fn last_undoable(&self, scene: &str, scope: UndoScope<'_>) -> Result<Option<TxnSummary>> {
        let sql = format!(
            "SELECT {SUMMARY_COLS} FROM txns WHERE scene = ?1 AND {} = ?2 AND kind IN ('do', 'redo') AND undone_by IS NULL ORDER BY id DESC LIMIT 1",
            scope.column()
        );
        let conn = self.conn.lock();
        let row = conn.prepare_cached(&sql).db()?.query_row(params![scene, scope.value()], summary_from_row).optional().db()?;
        Ok(row)
    }

    /// The `undo` txn that per-author redo reverts next: the newest not-yet-undone
    /// undo by `scope` in `scene` with no newer forward (`do`) change by `scope`.
    pub fn last_redoable(&self, scene: &str, scope: UndoScope<'_>) -> Result<Option<TxnSummary>> {
        let sql = format!("SELECT {SUMMARY_COLS} FROM txns WHERE scene = ?1 AND {} = ?2 ORDER BY id DESC LIMIT {REDO_SCAN}", scope.column());
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(&sql).db()?;
        let rows = stmt.query_map(params![scene, scope.value()], summary_from_row).db()?;
        for row in rows {
            let t = row.db()?;
            match t.kind {
                TxnKind::Do => return Ok(None),
                TxnKind::Undo if t.undone_by.is_none() => return Ok(Some(t)),
                _ => {}
            }
        }
        Ok(None)
    }

    // ─────────────────────────── checkpoints ───────────────────────────

    /// Snapshot one live scene (`Some`) or every live scene (`None`).
    pub fn create_checkpoint(&self, scene: Option<&str>, name: &str) -> Result<CheckpointInfo> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().db()?;
        let docs: Vec<String> = match scene {
            Some(id) => {
                let doc: Option<String> =
                    tx.query_row("SELECT doc FROM scenes WHERE id = ?1 AND deleted_ms IS NULL", [id], |r| r.get(0)).optional().db()?;
                vec![doc.ok_or_else(|| scene_not_found(&tx, id))?]
            }
            None => {
                let mut stmt = tx.prepare("SELECT doc FROM scenes WHERE deleted_ms IS NULL ORDER BY ord, id").db()?;
                let rows = stmt.query_map([], |r| r.get(0)).db()?;
                rows.collect::<rusqlite::Result<Vec<String>>>().db()?
            }
        };
        let mut snapshot = String::with_capacity(docs.iter().map(|d| d.len() + 1).sum::<usize>() + 2);
        snapshot.push('[');
        snapshot.push_str(&docs.join(","));
        snapshot.push(']');
        let now = now_ms();
        tx.execute(
            "INSERT INTO checkpoints (scene, name, scene_count, snapshot, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![scene, name, docs.len() as i64, snapshot, now],
        )
        .db()?;
        let id = tx.last_insert_rowid();
        tx.commit().db()?;
        Ok(CheckpointInfo { id, scene: scene.map(str::to_string), name: name.to_string(), scenes: docs.len(), created_ms: now })
    }

    /// Checkpoints, newest first; `scene` limits to that scene's own checkpoints
    /// plus whole-project ones.
    pub fn checkpoints(&self, scene: Option<&str>) -> Result<Vec<CheckpointInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, scene, name, scene_count, created_ms FROM checkpoints
                 WHERE ?1 IS NULL OR scene IS NULL OR scene = ?1 ORDER BY id DESC",
            )
            .db()?;
        let rows = stmt
            .query_map([scene], |r| {
                Ok(CheckpointInfo { id: r.get(0)?, scene: r.get(1)?, name: r.get(2)?, scenes: r.get::<_, i64>(3)? as usize, created_ms: r.get(4)? })
            })
            .db()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().db()
    }

    /// A checkpoint with its scene documents. Restoring is the caller's job:
    /// write each returned scene back (e.g. commit it as a new txn on top of the
    /// current rev, or re-create it when it was purged).
    pub fn checkpoint(&self, id: i64) -> Result<Checkpoint> {
        let conn = self.conn.lock();
        let row = conn
            .prepare_cached("SELECT id, scene, name, scene_count, created_ms, snapshot FROM checkpoints WHERE id = ?1")
            .db()?
            .query_row([id], |r| {
                let info = CheckpointInfo { id: r.get(0)?, scene: r.get(1)?, name: r.get(2)?, scenes: r.get::<_, i64>(3)? as usize, created_ms: r.get(4)? };
                Ok((info, r.get::<_, String>(5)?))
            })
            .optional()
            .db()?;
        drop(conn);
        let (info, snapshot) = row.ok_or_else(|| KaerError::not_found(format!("no checkpoint {id}")).with_hint("list checkpoints to see their ids"))?;
        let scenes = serde_json::from_str(&snapshot).map_err(|e| KaerError::io(format!("checkpoint {id} is unreadable: {e}")))?;
        Ok(Checkpoint { info, scenes })
    }

    /// Delete a checkpoint.
    pub fn delete_checkpoint(&self, id: i64) -> Result<()> {
        let n = self.conn.lock().prepare_cached("DELETE FROM checkpoints WHERE id = ?1").db()?.execute([id]).db()?;
        if n == 0 {
            return Err(KaerError::not_found(format!("no checkpoint {id}")));
        }
        Ok(())
    }
}

/// Validate an undo/redo target and classify the new txn.
fn undo_kind(tx: &rusqlite::Transaction<'_>, target: TxnId, scene: &str) -> Result<TxnKind> {
    let row: Option<(String, String, Option<i64>)> = tx
        .prepare_cached("SELECT scene, kind, undone_by FROM txns WHERE id = ?1")
        .db()?
        .query_row([target], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .db()?;
    let (target_scene, kind, undone_by) = row.ok_or_else(|| KaerError::not_found(format!("no change #{target} to undo")))?;
    if target_scene != scene {
        return Err(KaerError::invalid(format!("change #{target} belongs to scene \"{target_scene}\", not \"{scene}\"")));
    }
    if let Some(by) = undone_by {
        return Err(KaerError::conflict(format!("change #{target} was already undone by #{by}")).with_hint("list history to pick another change"));
    }
    Ok(if TxnKind::parse(&kind) == TxnKind::Undo { TxnKind::Redo } else { TxnKind::Undo })
}
