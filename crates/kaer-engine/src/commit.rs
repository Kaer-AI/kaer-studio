//! The commit pipeline every mutating tool ends in, plus undo/redo.
//! See docs/ENGINE.md (The commit pipeline).

use crate::caller::Caller;
use crate::engine::Engine;
use crate::events::Event;
use crate::projects::ProjectState;
use kaer_core::geom::{camera_matrix, frame_bounds, top_parallax};
use kaer_core::model::{NodeId, Scene};
use kaer_core::ops::{apply_all, Op};
use kaer_core::{KaerError, Result};
use kaer_store::{NewTxn, TxnId, TxnSummary, UndoScope};
use std::sync::Arc;

/// What a build step produced (the ops it applied to the working copy).
#[derive(Clone, Debug, Default)]
pub struct Change {
    /// Primitive ops applied, in order.
    pub ops: Vec<Op>,
    /// Their inverses in undo order (as returned by `apply_all` / `apply_edits`).
    pub inverse: Vec<Op>,
    /// History line when the caller gave no `message` ("created sky, sun").
    pub summary: String,
    /// Frame-space point for agent cursors.
    pub focus: Option<[f64; 2]>,
    /// Node ids created or changed (the UI flashes them).
    pub nodes: Vec<NodeId>,
}

impl Change {
    /// A change from ops already applied to the working copy.
    pub fn new(ops: Vec<Op>, inverse: Vec<Op>, summary: impl Into<String>) -> Change {
        Change { ops, inverse, summary: summary.into(), focus: None, nodes: Vec::new() }
    }

    /// Set the cursor focus.
    pub fn focus(mut self, focus: Option<[f64; 2]>) -> Change {
        self.focus = focus;
        self
    }

    /// Set the flashed nodes.
    pub fn nodes(mut self, nodes: Vec<NodeId>) -> Change {
        self.nodes = nodes;
        self
    }
}

/// The agent cursor for `world`, a world-space (pre-camera) point on node
/// `id`: frame px through the scene's camera with the parallax of `id`'s
/// top-level ancestor, rounded to 0.01 px. This is the space of
/// [`Change::focus`]; pass a scene evaluated at a frame for that frame's camera.
pub fn frame_focus(scene: &Scene, id: &str, world: [f64; 2]) -> [f64; 2] {
    let (x, y) = camera_matrix(scene, top_parallax(scene, id)).apply(world[0], world[1]);
    [round2(x), round2(y)]
}

/// The agent cursor for whole nodes: the centre of their frame-space bounds,
/// rounded to 0.01 px (`None` when none of them has bounds).
pub fn nodes_focus(scene: &Scene, ids: &[NodeId]) -> Option<[f64; 2]> {
    let b = ids.iter().filter_map(|id| frame_bounds(scene, id)).reduce(|a, b| a.union(&b))?;
    let (x, y) = b.center();
    Some([round2(x), round2(y)])
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The result of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Committed {
    /// The scene's revision after the call.
    pub rev: u64,
    /// History id (None for a no-op).
    pub txn: Option<TxnId>,
    /// True when nothing changed (nothing was written).
    pub noop: bool,
}

/// `rev 42 · …` / `rev 41 (no change) · …` prefix for tool text.
pub fn rev_prefix(c: &Committed) -> String {
    if c.noop {
        format!("rev {} (no change)", c.rev)
    } else {
        format!("rev {}", c.rev)
    }
}

/// The conflict error for a stale `expect_rev`.
pub fn stale_rev(scene: &str, current: u64, expected: u64) -> KaerError {
    KaerError::conflict(format!("scene \"{scene}\" is at rev {current}, not {expected}"))
        .with_hint("someone changed it since you read it: read it again and retry with the new expect_rev")
}

impl Engine {
    /// Run `build` on a working copy of the scene and commit what it applied as
    /// one history entry and one new revision.
    ///
    /// 1. Lock the scene's writer; check `expect_rev` (→ `conflict`).
    /// 2. Clone the doc and run `build`. Errors leave the scene untouched.
    /// 3. A change with no ops commits nothing (`noop`).
    /// 4. `rev + 1`; doc + txn in one SQLite transaction; swap the cache.
    /// 5. Emit `scene.changed` (after the lock is released).
    ///
    /// `message` (the caller's note) wins over `Change::summary`.
    pub fn commit<R>(
        &self,
        caller: &Caller,
        project: &ProjectState,
        scene_id: &str,
        expect_rev: Option<u64>,
        message: Option<&str>,
        build: impl FnOnce(&mut Scene) -> Result<(Change, R)>,
    ) -> Result<(Committed, R)> {
        self.commit_inner(caller, project, scene_id, expect_rev, message, None, build)
    }

    /// Commit primitive ops (applied atomically with `apply_all`).
    #[allow(clippy::too_many_arguments)]
    pub fn commit_ops(
        &self,
        caller: &Caller,
        project: &ProjectState,
        scene_id: &str,
        expect_rev: Option<u64>,
        message: Option<&str>,
        ops: Vec<Op>,
        summary: &str,
    ) -> Result<Committed> {
        let (c, ()) = self.commit(caller, project, scene_id, expect_rev, message, |scene| {
            let inverse = apply_all(scene, &ops)?;
            let mut nodes: Vec<NodeId> = Vec::new();
            for op in &ops {
                for id in op.touched() {
                    if !nodes.contains(&id) {
                        nodes.push(id);
                    }
                }
            }
            Ok((Change::new(ops, inverse, summary).nodes(nodes), ()))
        })?;
        Ok(c)
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_inner<R>(
        &self,
        caller: &Caller,
        project: &ProjectState,
        scene_id: &str,
        expect_rev: Option<u64>,
        message: Option<&str>,
        undo_of: Option<TxnId>,
        build: impl FnOnce(&mut Scene) -> Result<(Change, R)>,
    ) -> Result<(Committed, R)> {
        let slot = project.slot(scene_id)?;
        let (committed, change, summary, r) = {
            let _w = slot.write.lock();
            let cur = slot.get();
            if let Some(exp) = expect_rev {
                if exp != cur.rev {
                    return Err(stale_rev(&cur.id, cur.rev, exp));
                }
            }
            let mut work = (*cur).clone();
            let (change, r) = build(&mut work)?;
            if change.ops.is_empty() {
                return Ok((Committed { rev: cur.rev, txn: None, noop: true }, r));
            }
            work.rev = cur.rev + 1;
            let summary = message.map(str::to_string).filter(|m| !m.is_empty()).unwrap_or_else(|| change.summary.clone());
            let txn = NewTxn {
                author: caller.name.clone(),
                author_kind: caller.kind.as_str().to_string(),
                session: Some(caller.session.clone()),
                summary: summary.clone(),
                ops: change.ops.clone(),
                inverse: change.inverse.clone(),
                focus: change.focus,
                undo_of,
            };
            let id = project.store.commit(&work, cur.rev, &txn)?;
            let rev = work.rev;
            slot.swap(Arc::new(work));
            (Committed { rev, txn: Some(id), noop: false }, change, summary, r)
        };
        self.announce_change(caller, project, scene_id, &committed, &change, &summary);
        Ok((committed, r))
    }

    fn announce_change(&self, caller: &Caller, project: &ProjectState, scene_id: &str, c: &Committed, change: &Change, summary: &str) {
        let color = self.sessions().get(&caller.session).and_then(|s| s.color);
        self.emit(Event::SceneChanged {
            project: project.slug.clone(),
            scene: scene_id.to_string(),
            rev: c.rev,
            author: caller.name.clone(),
            kind: caller.kind.as_str().to_string(),
            session: caller.session.clone(),
            color,
            summary: summary.to_string(),
            focus: change.focus,
            nodes: change.nodes.clone(),
            txn: c.txn,
        });
        crate::views::scene_changed(self, &project.slug, scene_id, c.rev);
    }

    /// Undo a change: the caller's own last change in the scene (`id: None`), or
    /// a specific history entry (anyone's). Applies its inverse as a new entry.
    /// Fails with `conflict` when later changes make the inverse inapplicable.
    /// Returns the commit and the undone entry.
    pub fn undo(&self, caller: &Caller, project: &ProjectState, scene_id: &str, id: Option<TxnId>) -> Result<(Committed, TxnSummary)> {
        let target = match id {
            Some(id) => project.store.txn(id)?,
            None => {
                let last = project.store.last_undoable(scene_id, UndoScope::Author(&caller.name))?;
                let last = last.ok_or_else(|| {
                    KaerError::not_found(format!("you have no change to undo in \"{scene_id}\""))
                        .with_hint("history {\"action\":\"list\"} shows every change; undo a specific one with its id")
                })?;
                project.store.txn(last.id)?
            }
        };
        if target.info.scene != scene_id {
            return Err(KaerError::invalid(format!("change {} belongs to scene \"{}\"", target.info.id, target.info.scene))
                .with_hint(format!("pass \"scene\": \"{}\"", target.info.scene)));
        }
        if let Some(by) = target.info.undone_by {
            return Err(KaerError::conflict(format!("change {} was already undone (by change {by})", target.info.id))
                .with_hint("use history {\"action\":\"redo\"} to bring it back"));
        }
        let info = target.info.clone();
        let ops = target.inverse.clone();
        let summary = format!("undo: {}", info.summary);
        let (c, ()) = self.commit_inner(caller, project, scene_id, None, None, Some(info.id), |scene| {
            let inverse = apply_all(scene, &ops).map_err(|e| {
                KaerError::conflict(format!("change {} can't be undone: later changes touched the same things ({})", info.id, e.message))
                    .with_hint("undo the later changes first (history {\"action\":\"list\"})")
            })?;
            let nodes = ops.iter().flat_map(|o| o.touched()).collect();
            Ok((Change::new(ops.clone(), inverse, summary.clone()).nodes(nodes), ()))
        })?;
        Ok((c, info))
    }

    /// Redo the caller's most recently undone change in the scene.
    pub fn redo(&self, caller: &Caller, project: &ProjectState, scene_id: &str) -> Result<(Committed, TxnSummary)> {
        let undo = project.store.last_redoable(scene_id, UndoScope::Author(&caller.name))?.ok_or_else(|| {
            KaerError::not_found(format!("nothing to redo in \"{scene_id}\"")).with_hint("redo works right after an undo, before new changes")
        })?;
        let rec = project.store.txn(undo.id)?;
        let ops = rec.inverse.clone();
        let original = rec.info.undo_of;
        let summary = match original {
            Some(o) => match project.store.txn(o) {
                Ok(t) => format!("redo: {}", t.info.summary),
                Err(_) => format!("redo of change {o}"),
            },
            None => "redo".to_string(),
        };
        let (c, ()) = self.commit_inner(caller, project, scene_id, None, None, Some(undo.id), |scene| {
            let inverse = apply_all(scene, &ops).map_err(|e| {
                KaerError::conflict(format!("can't redo: later changes touched the same things ({})", e.message))
            })?;
            let nodes = ops.iter().flat_map(|o| o.touched()).collect();
            Ok((Change::new(ops.clone(), inverse, summary.clone()).nodes(nodes), ()))
        })?;
        Ok((c, rec.info))
    }
}
