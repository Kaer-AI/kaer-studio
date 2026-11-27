//! `history restore`: bring scenes back to a checkpoint. Each live scene gets
//! one commit whose ops turn the current document into the snapshot, so a
//! restore is attributed and undoable like any other change; deleted scenes
//! are restored first, purged ones are recreated.

use super::imp::missing_checkpoint;
use crate::args::Args;
use crate::commit::Change;
use crate::engine::Ctx;
use crate::events::Event;
use crate::output::ToolOutput;
use crate::tools::scene::shared::{list_text, ops_touch_listing, plural};
use kaer_core::model::{Node, NodeId, Scene, Track, CAMERA_TARGET};
use kaer_core::ops::{apply_all, Op};
use kaer_core::props::scene_get;
use kaer_core::Result;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// Scene props a restore puts back (storyboard `order` stays as it is now).
const SCENE_PROPS: &[&str] = &["name", "kind", "width", "height", "fps", "duration", "background", "camera", "shot", "meta"];

/// How one scene came back.
struct Restored {
    id: String,
    rev: u64,
    txn: Option<i64>,
    noop: bool,
    undeleted: bool,
    recreated: bool,
}

pub(crate) fn restore(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let (id, at) = match (args.i64("checkpoint")?, args.i64("id")?) {
        (Some(c), _) => (c, "checkpoint"),
        (None, Some(c)) => (c, "id"),
        (None, None) => return Err(missing_checkpoint()),
    };
    let cp = p.store.checkpoint(id).map_err(|err| err.at(at))?;
    let summary = format!("restore checkpoint #{id} \"{}\"", cp.info.name);
    let live: Vec<String> = p.store.scenes()?.into_iter().map(|s| s.id).collect();
    let deleted: HashSet<String> = p.store.deleted_scenes()?.into_iter().map(|s| s.id).collect();
    let mut done: Vec<Restored> = Vec::with_capacity(cp.scenes.len());
    let mut list_changed = false;
    let total = cp.scenes.len().max(1);
    for (i, snap) in cp.scenes.iter().enumerate() {
        ctx.check_cancelled()?;
        ctx.progress(i as f64 / total as f64, &format!("restoring {}", snap.id));
        if !live.contains(&snap.id) && !deleted.contains(&snap.id) {
            let mut s = snap.clone();
            s.order = p.store.next_order()?;
            p.store.create_scene(&s)?;
            p.insert_scene(s);
            crate::views::forget_scene(e, &p.slug, &snap.id);
            list_changed = true;
            done.push(Restored { id: snap.id.clone(), rev: snap.rev, txn: None, noop: false, undeleted: false, recreated: true });
            continue;
        }
        let undeleted = deleted.contains(&snap.id);
        if undeleted {
            p.store.restore_scene(&snap.id)?;
            p.forget_scene(&snap.id);
            crate::views::forget_scene(e, &p.slug, &snap.id);
            list_changed = true;
        }
        let (c, listed) = e.commit(ctx.caller, &p, &snap.id, None, None, |scene| {
            let ops = diff_ops(scene, snap);
            if ops.is_empty() {
                return Ok((Change::default(), false));
            }
            let listed = ops_touch_listing(&ops);
            let inverse = apply_all(scene, &ops)?;
            let nodes: Vec<NodeId> = snap.roots.clone();
            Ok((Change::new(ops, inverse, summary.clone()).nodes(nodes), listed))
        })?;
        if !c.noop && listed {
            list_changed = true;
        }
        done.push(Restored { id: snap.id.clone(), rev: c.rev, txn: c.txn, noop: c.noop, undeleted, recreated: false });
    }
    if list_changed {
        e.emit(Event::SceneList { project: p.slug.clone() });
    }
    let mut parts: Vec<String> = Vec::new();
    for r in &done {
        parts.push(if r.recreated {
            format!("{} recreated", r.id)
        } else if r.noop {
            format!("{} (no change{})", r.id, if r.undeleted { ", undeleted" } else { "" })
        } else {
            format!("{} rev {}{}", r.id, r.rev, if r.undeleted { " (undeleted)" } else { "" })
        });
    }
    let mut text = format!("restored checkpoint #{id} \"{}\" · {}", cp.info.name, parts.join(" · "));
    if cp.info.scene.is_none() {
        let snap_ids: HashSet<&str> = cp.scenes.iter().map(|s| s.id.as_str()).collect();
        let newer: Vec<String> = live.iter().filter(|s| !snap_ids.contains(s.as_str())).cloned().collect();
        if !newer.is_empty() {
            text.push_str(&format!("\nkept {} not in the checkpoint: {}", plural(newer.len(), "newer scene"), list_text(&newer, 12)));
        }
    }
    text.push_str("\nundo it per scene with history {\"action\":\"undo\",\"scene\":\"…\"}");
    let rows: Vec<Value> = done
        .iter()
        .map(|r| json!({ "id": r.id, "rev": r.rev, "txn": r.txn, "noop": r.noop, "undeleted": r.undeleted, "recreated": r.recreated }))
        .collect();
    Ok(ToolOutput::json(text, json!({ "checkpoint": id, "name": cp.info.name, "scenes": rows })))
}

/// Ops that turn `cur` into `snap`: scene props first, then (when the node
/// tree or its tracks differ) remove every root and insert the snapshot's
/// subtrees with their tracks, then camera tracks.
pub(crate) fn diff_ops(cur: &Scene, snap: &Scene) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut values = Map::new();
    for key in SCENE_PROPS {
        let want = scene_get(snap, key);
        if let Some(w) = want {
            if scene_get(cur, key).as_ref() != Some(&w) {
                values.insert((*key).to_string(), w);
            }
        }
    }
    if !values.is_empty() {
        ops.push(Op::Scene { values });
    }
    if !same_tree(cur, snap) {
        for r in cur.roots.iter().rev() {
            ops.push(Op::Remove { id: r.clone() });
        }
        for (i, r) in snap.roots.iter().enumerate() {
            let ids = snap.subtree_ids(r);
            let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
            let nodes: Vec<Node> = ids.iter().filter_map(|id| snap.nodes.get(id).cloned()).collect();
            let tracks: Vec<Track> = snap.tracks.iter().filter(|t| set.contains(t.target.as_str())).cloned().collect();
            ops.push(Op::Insert { nodes, parent: None, index: i, tracks });
        }
    }
    for t in snap.tracks.iter().filter(|t| t.target == CAMERA_TARGET) {
        if cur.track(CAMERA_TARGET, &t.prop).map(|x| &x.keys) != Some(&t.keys) {
            ops.push(Op::Track { target: t.target.clone(), prop: t.prop.clone(), keys: t.keys.clone() });
        }
    }
    for t in cur.tracks.iter().filter(|t| t.target == CAMERA_TARGET && !t.keys.is_empty()) {
        if snap.track(CAMERA_TARGET, &t.prop).is_none() {
            ops.push(Op::Track { target: t.target.clone(), prop: t.prop.clone(), keys: Vec::new() });
        }
    }
    ops
}

/// Same roots, nodes and node tracks (track order ignored).
fn same_tree(a: &Scene, b: &Scene) -> bool {
    if a.roots != b.roots || a.nodes != b.nodes {
        return false;
    }
    let key = |t: &&Track| (t.target.clone(), t.prop.clone());
    let mut ta: Vec<&Track> = a.tracks.iter().filter(|t| t.target != CAMERA_TARGET && !t.keys.is_empty()).collect();
    let mut tb: Vec<&Track> = b.tracks.iter().filter(|t| t.target != CAMERA_TARGET && !t.keys.is_empty()).collect();
    ta.sort_by_key(key);
    tb.sort_by_key(key);
    ta == tb
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaer_core::model::{Ease, Key, NodeKind, SceneKind};

    fn base() -> Scene {
        let mut s = Scene::new("s", "S", SceneKind::Shot, 200, 100, 24);
        let mut g = Node::group("g", "g");
        let mut a = Node::new("a", "a", NodeKind::Rect { w: 10.0, h: 10.0, r: 0.0 });
        a.parent = Some("g".into());
        g.children.push("a".into());
        s.roots.push("g".into());
        s.nodes.insert("g".into(), g);
        s.nodes.insert("a".into(), a);
        s
    }

    #[test]
    fn diff_round_trips() {
        let snap = base();
        let mut cur = base();
        cur.name = "Renamed".into();
        cur.duration = 96;
        cur.nodes.get_mut("a").unwrap().x = 40.0;
        cur.roots.push("b".into());
        cur.nodes.insert("b".into(), Node::new("b", "b", NodeKind::Ellipse { rx: 3.0, ry: 3.0 }));
        cur.tracks.push(Track { target: "camera".into(), prop: "zoom".into(), keys: vec![Key { frame: 0, value: json!(1.2), ease: Ease::Linear }] });
        let before = cur.clone();
        let ops = diff_ops(&cur, &snap);
        let inv = apply_all(&mut cur, &ops).unwrap();
        assert_eq!(cur, snap);
        assert!(diff_ops(&cur, &snap).is_empty());
        apply_all(&mut cur, &inv).unwrap();
        assert_eq!(cur.name, before.name);
        assert_eq!(cur.nodes, before.nodes);
        assert_eq!(cur.track("camera", "zoom").map(|t| t.keys.len()), Some(1));
    }
}
