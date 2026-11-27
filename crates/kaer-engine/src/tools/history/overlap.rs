//! Safe undo: the later changes an undo or redo would overwrite.
//!
//! Undo applies a change's inverse, which writes back the old value of
//! everything the change wrote: node props, tracks, scene props and whole
//! paint tiles. A later change (by anyone) that wrote the same things would be
//! wiped silently, e.g. tiles restored from before an eraser pass lose the pass
//! and leave seams at the tile edges. [`later_conflicts`] names those changes so
//! `history` can refuse (unless `force`). A later change that a later undo
//! cancelled does not count.

use kaer_core::model::CAMERA_TARGET;
use kaer_core::ops::Op;
use kaer_store::{TxnRecord, TxnSummary};
use std::collections::{BTreeSet, HashMap, HashSet};

/// What one change writes on one node.
#[derive(Debug, Default)]
struct NodeTouch {
    /// Inserted (alone or in an inserted subtree).
    created: bool,
    /// Removed (alone or in a removed subtree).
    removed: bool,
    /// Moved to another parent or position.
    place: bool,
    /// Something was inserted or moved into it.
    kids: bool,
    /// Prop paths set (`x`, `stroke.width`, `cels`).
    props: Vec<String>,
    /// Props whose animation keys were replaced.
    tracks: Vec<String>,
    /// Paint tiles replaced: (cel, `"tx,ty"`).
    tiles: BTreeSet<(u32, String)>,
}

impl NodeTouch {
    /// Gone at the end of the change: removed and not inserted again.
    fn gone(&self) -> bool {
        self.removed && !self.created
    }

    /// Replaces every tile of every cel (`cels` set as a whole).
    fn all_tiles(&self) -> bool {
        self.props.iter().any(|p| paths_overlap(p, "cels"))
    }

    fn touches_tiles(&self) -> bool {
        !self.tiles.is_empty() || self.all_tiles()
    }
}

/// Everything one change writes.
#[derive(Debug, Default)]
pub(crate) struct Footprint {
    nodes: HashMap<String, NodeTouch>,
    /// Scene prop paths.
    scene: Vec<String>,
    /// Camera props whose keys were replaced.
    camera: Vec<String>,
}

impl Footprint {
    /// What `rec` wrote: its ops, with the subtrees its remove ops took read
    /// from its inverse (a remove op names only the root).
    pub(crate) fn of(rec: &TxnRecord) -> Footprint {
        let mut f = Footprint::default();
        for op in &rec.ops {
            f.add(op);
        }
        let removed: HashSet<&str> = rec
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::Remove { id } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        for op in &rec.inverse {
            if let Op::Insert { nodes, .. } = op {
                if nodes.first().is_some_and(|n| removed.contains(n.id.as_str())) {
                    for n in nodes {
                        f.node(&n.id).removed = true;
                    }
                }
            }
        }
        f
    }

    fn node(&mut self, id: &str) -> &mut NodeTouch {
        self.nodes.entry(id.to_string()).or_default()
    }

    fn track(&mut self, target: &str, prop: &str) {
        if target == CAMERA_TARGET {
            self.camera.push(prop.to_string());
        } else {
            self.node(target).tracks.push(prop.to_string());
        }
    }

    fn add(&mut self, op: &Op) {
        match op {
            Op::Insert { nodes, parent, tracks, .. } => {
                for n in nodes {
                    self.node(&n.id).created = true;
                }
                if let Some(p) = parent {
                    self.node(p).kids = true;
                }
                for t in tracks {
                    self.track(&t.target, &t.prop);
                }
            }
            Op::Remove { id } => self.node(id).removed = true,
            Op::Set { id, values } => {
                let t = self.node(id);
                for k in values.keys() {
                    // the virtual "scale" sets both axes
                    if k == "scale" {
                        t.props.extend(["scale_x".to_string(), "scale_y".to_string()]);
                    } else {
                        t.props.push(k.clone());
                    }
                }
            }
            Op::Move { id, parent, .. } => {
                self.node(id).place = true;
                if let Some(p) = parent {
                    self.node(p).kids = true;
                }
            }
            Op::Track { target, prop, .. } => self.track(target, prop),
            Op::Scene { values } => self.scene.extend(values.keys().cloned()),
            Op::Tiles { id, cel, tiles } => self.node(id).tiles.extend(tiles.keys().map(|k| (*cel, k.clone()))),
        }
    }

    /// What undoing the change `self` describes would overwrite of `later`, as
    /// short labels (`reflect: 3 tiles`, `hero.x`, `scene background`); empty
    /// when `later` survives the undo intact.
    pub(crate) fn clashes(&self, later: &Footprint) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (id, a) in &self.nodes {
            if let Some(b) = later.nodes.get(id) {
                node_clashes(id, a, b, &mut out);
            }
        }
        for p in &self.scene {
            if later.scene.iter().any(|q| paths_overlap(p, q)) {
                out.push(format!("scene {p}"));
            }
        }
        for p in &self.camera {
            if later.camera.contains(p) {
                out.push(format!("camera {p} keys"));
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Labels for what undoing `a` would overwrite of `b` on node `id`.
fn node_clashes(id: &str, a: &NodeTouch, b: &NodeTouch, out: &mut Vec<String>) {
    if a.created {
        // Undo deletes the node, and any later work on it with it, unless the
        // later change deleted it too.
        if !b.gone() {
            out.push(id.to_string());
        }
        return;
    }
    if a.removed || b.removed {
        // `a` removed it, so a later change made it again; or a later change
        // removed what undoing `a` would write to.
        out.push(id.to_string());
        return;
    }
    for p in &a.props {
        if b.props.iter().any(|q| paths_overlap(p, q)) {
            out.push(format!("{id}.{p}"));
        }
    }
    let shared = a.tiles.intersection(&b.tiles).count();
    if shared > 0 {
        out.push(format!("{id}: {shared} tile{}", if shared == 1 { "" } else { "s" }));
    } else if (a.all_tiles() && b.touches_tiles()) || (b.all_tiles() && a.touches_tiles()) {
        out.push(format!("{id} cels"));
    }
    for p in &a.tracks {
        if b.tracks.contains(p) {
            out.push(format!("{id}.{p} keys"));
        }
    }
    if a.place && b.place {
        out.push(format!("{id} position"));
    }
}

/// `a` and `b` name the same prop or one contains the other (`stroke`, `stroke.width`).
fn paths_overlap(a: &str, b: &str) -> bool {
    let nested = |outer: &str, inner: &str| inner.len() > outer.len() && inner.starts_with(outer) && inner.as_bytes()[outer.len()] == b'.';
    a == b || nested(a, b) || nested(b, a)
}

/// A later change an undo would overwrite.
#[derive(Debug)]
pub(crate) struct Conflict {
    pub id: i64,
    pub author: String,
    pub summary: String,
    /// What both wrote (labels from [`Footprint::clashes`]).
    pub what: Vec<String>,
}

/// The changes in `later` (every change in the scene after `target`, oldest
/// first) that undoing `target` would overwrite. Only live changes count: a
/// chain of reverts that starts after `target` and has an even length (a
/// change and its undo; an undo and its redo) cancels out. A live chain is
/// reported by its newest entry, the one to undo first.
pub(crate) fn later_conflicts(target: &TxnRecord, later: &[TxnRecord]) -> Vec<Conflict> {
    let mine = Footprint::of(target);
    let by_id: HashMap<i64, &TxnSummary> = later.iter().map(|t| (t.info.id, &t.info)).collect();
    let mut out = Vec::new();
    for rec in later {
        if rec.info.undone_by.is_some() {
            continue;
        }
        let mut len = 1;
        let mut cur = &rec.info;
        while let Some(prev) = cur.undo_of.and_then(|u| by_id.get(&u)) {
            len += 1;
            cur = prev;
        }
        if len % 2 == 0 {
            continue;
        }
        let what = mine.clashes(&Footprint::of(rec));
        if !what.is_empty() {
            out.push(Conflict { id: rec.info.id, author: rec.info.author.clone(), summary: rec.info.summary.clone(), what });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaer_core::model::{Node, NodeKind};
    use kaer_store::TxnKind;
    use serde_json::{json, Map, Value};
    use std::collections::BTreeMap;

    fn rec(id: i64, ops: Vec<Op>, inverse: Vec<Op>) -> TxnRecord {
        TxnRecord {
            info: TxnSummary {
                id,
                scene: "s".into(),
                kind: TxnKind::Do,
                author: "a".into(),
                author_kind: "agent".into(),
                session: None,
                summary: format!("change {id}"),
                rev_before: id as u64 - 1,
                rev: id as u64,
                created_ms: 0,
                focus: None,
                undo_of: None,
                undone_by: None,
                op_count: ops.len(),
            },
            ops,
            inverse,
        }
    }

    fn tiles(id: &str, keys: &[&str]) -> Op {
        let tiles: BTreeMap<String, Option<String>> = keys.iter().map(|k| (k.to_string(), Some(format!("h{k}")))).collect();
        Op::Tiles { id: id.into(), cel: 0, tiles }
    }

    fn set(id: &str, v: Value) -> Op {
        let values: Map<String, Value> = serde_json::from_value(v).unwrap();
        Op::Set { id: id.into(), values }
    }

    fn rect(id: &str) -> Node {
        Node::new(id, id, NodeKind::Rect { w: 1.0, h: 1.0, r: 0.0 })
    }

    #[test]
    fn shared_tiles_clash_and_other_tiles_do_not() {
        let target = rec(1, vec![tiles("city", &["4,0", "5,0"])], vec![]);
        let later = [rec(2, vec![tiles("city", &["5,0", "6,0"])], vec![]), rec(3, vec![tiles("city", &["9,9"])], vec![]), rec(4, vec![tiles("sky", &["5,0"])], vec![])];
        let c = later_conflicts(&target, &later);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].id, c[0].what.clone()), (2, vec!["city: 1 tile".to_string()]));
    }

    #[test]
    fn props_clash_by_path() {
        let target = rec(1, vec![set("hero", json!({"x": 5, "stroke": {"width": 2}}))], vec![]);
        let later = [
            rec(2, vec![set("hero", json!({"y": 1}))], vec![]),
            rec(3, vec![set("hero", json!({"stroke.width": 3}))], vec![]),
            rec(4, vec![set("other", json!({"x": 1}))], vec![]),
        ];
        let c = later_conflicts(&target, &later);
        assert_eq!(c.iter().map(|c| c.id).collect::<Vec<_>>(), vec![3]);
        assert_eq!(c[0].what, vec!["hero.stroke".to_string()]);
        // scale is both axes
        let scaled = rec(1, vec![set("hero", json!({"scale": 2}))], vec![]);
        assert_eq!(later_conflicts(&scaled, &[rec(2, vec![set("hero", json!({"scale_y": 1}))], vec![])]).len(), 1);
    }

    #[test]
    fn a_new_cel_clashes_with_later_paint_on_the_layer() {
        let target = rec(1, vec![set("p", json!({"cels": []})), tiles("p", &["0,0"])], vec![]);
        let c = later_conflicts(&target, &[rec(2, vec![tiles("p", &["3,3"])], vec![])]);
        assert_eq!(c[0].what, vec!["p cels".to_string()]);
    }

    #[test]
    fn created_nodes_clash_unless_the_later_change_removed_them() {
        let target = rec(1, vec![Op::Insert { nodes: vec![rect("g")], parent: None, index: 0, tracks: vec![] }], vec![]);
        let edited = rec(2, vec![set("g", json!({"x": 1}))], vec![]);
        let child = rec(3, vec![Op::Insert { nodes: vec![rect("c")], parent: Some("g".into()), index: 0, tracks: vec![] }], vec![]);
        let removed = rec(4, vec![Op::Remove { id: "g".into() }], vec![Op::Insert { nodes: vec![rect("g")], parent: None, index: 0, tracks: vec![] }]);
        assert_eq!(later_conflicts(&target, &[edited]).len(), 1);
        assert_eq!(later_conflicts(&target, &[child]).len(), 1, "undo would delete the later child too");
        assert!(later_conflicts(&target, &[removed]).is_empty());
        // editing a node that a later change removed (subtree read from the inverse)
        let edit = rec(1, vec![set("c", json!({"x": 1}))], vec![]);
        let drop_parent = rec(2, vec![Op::Remove { id: "g".into() }], vec![Op::Insert { nodes: vec![rect("g"), rect("c")], parent: None, index: 0, tracks: vec![] }]);
        assert_eq!(later_conflicts(&edit, &[drop_parent])[0].what, vec!["c".to_string()]);
    }

    #[test]
    fn cancelled_pairs_do_not_count() {
        let target = rec(1, vec![tiles("city", &["0,0"])], vec![]);
        let mut paint = rec(2, vec![tiles("city", &["0,0"])], vec![]);
        let mut undo = rec(3, vec![tiles("city", &["0,0"])], vec![]);
        paint.info.undone_by = Some(3);
        undo.info.kind = TxnKind::Undo;
        undo.info.undo_of = Some(2);
        assert!(later_conflicts(&target, &[paint, undo]).is_empty(), "a later change and its undo cancel out");
        // ... but a redo brings it back, and it is reported by its newest entry
        let mut paint = rec(2, vec![tiles("city", &["0,0"])], vec![]);
        let mut undo = rec(3, vec![tiles("city", &["0,0"])], vec![]);
        let mut redo = rec(4, vec![tiles("city", &["0,0"])], vec![]);
        paint.info.undone_by = Some(3);
        (undo.info.undo_of, undo.info.undone_by) = (Some(2), Some(4));
        redo.info.undo_of = Some(3);
        let c = later_conflicts(&target, &[paint, undo, redo]);
        assert_eq!(c.iter().map(|c| c.id).collect::<Vec<_>>(), vec![4]);
        // an undo of a change from before the target is live on its own
        let mut old_undo = rec(5, vec![tiles("city", &["0,0"])], vec![]);
        old_undo.info.undo_of = Some(0);
        assert_eq!(later_conflicts(&target, &[old_undo]).len(), 1);
    }

    #[test]
    fn scene_props_and_camera_keys() {
        let target = rec(1, vec![Op::Scene { values: serde_json::from_value(json!({"camera": {"zoom": 2}})).unwrap() }], vec![]);
        let later = rec(2, vec![Op::Scene { values: serde_json::from_value(json!({"camera.zoom": 3})).unwrap() }], vec![]);
        assert_eq!(later_conflicts(&target, &[later])[0].what, vec!["scene camera".to_string()]);
        let keys = |id| rec(id, vec![Op::Track { target: "camera".into(), prop: "zoom".into(), keys: vec![] }], vec![]);
        assert_eq!(later_conflicts(&keys(1), &[keys(2)])[0].what, vec!["camera zoom keys".to_string()]);
    }
}
