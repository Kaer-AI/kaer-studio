//! Primitive, invertible document operations. Every change to a scene is a list
//! of these; applying one returns its inverse, which is what undo replays.
//! High-level agent edits (`edit.rs`) compile down to these.

use crate::error::{KaerError, Result};
use crate::model::{AssetHash, Key, Node, NodeId, NodeKind, Scene, Track, CAMERA_TARGET};
use crate::props;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Insert a subtree. `nodes[0]` is its root; the rest are descendants with
    /// `parent`/`children` already wired. `tracks` are restored with it.
    Insert {
        nodes: Vec<Node>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<NodeId>,
        index: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tracks: Vec<Track>,
    },
    /// Remove a subtree and every track that targets a node in it.
    Remove { id: NodeId },
    /// Set props by path (see `props.rs`).
    Set { id: NodeId, values: Map<String, Value> },
    /// Reparent and/or reorder. `index` is the final position among the new siblings.
    Move {
        id: NodeId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<NodeId>,
        index: usize,
    },
    /// Replace all keys of a track; empty `keys` deletes the track.
    Track { target: String, prop: String, keys: Vec<Key> },
    /// Set scene props by path.
    Scene { values: Map<String, Value> },
    /// Replace tiles of one cel of a paint layer; `None` clears a tile.
    Tiles { id: NodeId, cel: u32, tiles: BTreeMap<String, Option<AssetHash>> },
}

impl Op {
    /// Node ids this op touches (for change events and agent cursors).
    pub fn touched(&self) -> Vec<NodeId> {
        match self {
            Op::Insert { nodes, .. } => nodes.first().map(|n| vec![n.id.clone()]).unwrap_or_default(),
            Op::Remove { id } | Op::Set { id, .. } | Op::Move { id, .. } | Op::Tiles { id, .. } => vec![id.clone()],
            Op::Track { target, .. } if target != CAMERA_TARGET => vec![target.clone()],
            _ => vec![],
        }
    }
}

/// Apply one op. Returns the inverse. On error the scene is unchanged.
pub fn apply(scene: &mut Scene, op: &Op) -> Result<Op> {
    match op {
        Op::Insert { nodes, parent, index, tracks } => insert(scene, nodes, parent.as_deref(), *index, tracks),
        Op::Remove { id } => remove(scene, id),
        Op::Set { id, values } => set(scene, id, values),
        Op::Move { id, parent, index } => move_node(scene, id, parent.as_deref(), *index),
        Op::Track { target, prop, keys } => track(scene, target, prop, keys),
        Op::Scene { values } => scene_props(scene, values),
        Op::Tiles { id, cel, tiles } => set_tiles(scene, id, *cel, tiles),
    }
}

/// Apply ops in order. Returns the inverses in UNDO order (last op's inverse first).
/// Atomic: on error the scene is left as it was.
pub fn apply_all(scene: &mut Scene, ops: &[Op]) -> Result<Vec<Op>> {
    let mut work = scene.clone();
    let mut inv = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        inv.push(apply(&mut work, op).map_err(|e| e.at(format!("op[{i}]")))?);
    }
    inv.reverse();
    *scene = work;
    Ok(inv)
}

fn insert(scene: &mut Scene, nodes: &[Node], parent: Option<&str>, index: usize, tracks: &[Track]) -> Result<Op> {
    let root = nodes.first().ok_or_else(|| KaerError::invalid("insert needs at least one node"))?;
    for n in nodes {
        if scene.nodes.contains_key(&n.id) {
            return Err(KaerError::conflict(format!("id \"{}\" already exists", n.id)));
        }
    }
    if let Some(p) = parent {
        match scene.nodes.get(p) {
            None => return Err(KaerError::not_found(format!("parent \"{p}\" not found"))),
            Some(pn) if !pn.is_group() => return Err(KaerError::invalid(format!("parent \"{p}\" is not a group"))),
            _ => {}
        }
    }
    let root_id = root.id.clone();
    for (i, n) in nodes.iter().enumerate() {
        let mut n = n.clone();
        if i == 0 {
            n.parent = parent.map(str::to_string);
        }
        scene.nodes.insert(n.id.clone(), n);
    }
    let siblings = scene.children_of_mut(parent).ok_or_else(|| KaerError::internal("parent vanished"))?;
    let at = index.min(siblings.len());
    siblings.insert(at, root_id.clone());
    for t in tracks {
        scene.tracks.retain(|x| !(x.target == t.target && x.prop == t.prop));
        scene.tracks.push(t.clone());
    }
    Ok(Op::Remove { id: root_id })
}

fn remove(scene: &mut Scene, id: &str) -> Result<Op> {
    if !scene.nodes.contains_key(id) {
        return Err(KaerError::not_found(format!("node \"{id}\" not found")));
    }
    let parent = scene.nodes[id].parent.clone();
    let index = scene.index_in_parent(id).unwrap_or(0);
    let ids = scene.subtree_ids(id);
    let mut nodes = Vec::with_capacity(ids.len());
    for nid in &ids {
        if let Some(n) = scene.nodes.shift_remove(nid) {
            nodes.push(n);
        }
    }
    if let Some(sib) = scene.children_of_mut(parent.as_deref()) {
        sib.retain(|c| c != id);
    }
    let mut tracks = Vec::new();
    scene.tracks.retain(|t| {
        if ids.contains(&t.target) {
            tracks.push(t.clone());
            false
        } else {
            true
        }
    });
    Ok(Op::Insert { nodes, parent, index, tracks })
}

fn set(scene: &mut Scene, id: &str, values: &Map<String, Value>) -> Result<Op> {
    let node = scene.nodes.get_mut(id).ok_or_else(|| KaerError::not_found(format!("node \"{id}\" not found")))?;
    // expand the virtual "scale" so the inverse restores both axes exactly
    let mut expanded = Map::new();
    for (k, v) in values {
        if k == "scale" {
            expanded.insert("scale_x".into(), v.clone());
            expanded.insert("scale_y".into(), v.clone());
        } else {
            expanded.insert(k.clone(), v.clone());
        }
    }
    let old = props::set_many(node, &expanded)?;
    Ok(Op::Set { id: id.to_string(), values: old })
}

fn move_node(scene: &mut Scene, id: &str, parent: Option<&str>, index: usize) -> Result<Op> {
    if !scene.nodes.contains_key(id) {
        return Err(KaerError::not_found(format!("node \"{id}\" not found")));
    }
    if let Some(p) = parent {
        if p == id || scene.is_ancestor(id, p) {
            return Err(KaerError::invalid(format!("cannot move \"{id}\" into itself")));
        }
        match scene.nodes.get(p) {
            None => return Err(KaerError::not_found(format!("parent \"{p}\" not found"))),
            Some(pn) if !pn.is_group() => return Err(KaerError::invalid(format!("parent \"{p}\" is not a group"))),
            _ => {}
        }
    }
    let old_parent = scene.nodes[id].parent.clone();
    let old_index = scene.index_in_parent(id).unwrap_or(0);
    if let Some(sib) = scene.children_of_mut(old_parent.as_deref()) {
        sib.retain(|c| c != id);
    }
    let sib = scene.children_of_mut(parent).ok_or_else(|| KaerError::internal("parent vanished"))?;
    let at = index.min(sib.len());
    sib.insert(at, id.to_string());
    scene.nodes.get_mut(id).expect("checked").parent = parent.map(str::to_string);
    Ok(Op::Move { id: id.to_string(), parent: old_parent, index: old_index })
}

fn track(scene: &mut Scene, target: &str, prop: &str, keys: &[Key]) -> Result<Op> {
    if target != CAMERA_TARGET && !scene.nodes.contains_key(target) {
        return Err(KaerError::not_found(format!("track target \"{target}\" not found")));
    }
    let pos = scene.tracks.iter().position(|t| t.target == target && t.prop == prop);
    let old = pos.map(|i| scene.tracks[i].keys.clone()).unwrap_or_default();
    let mut sorted: Vec<Key> = Vec::with_capacity(keys.len());
    for k in keys {
        crate::anim::upsert_key(&mut sorted, k.clone());
    }
    match (pos, sorted.is_empty()) {
        (Some(i), true) => {
            scene.tracks.remove(i);
        }
        (Some(i), false) => scene.tracks[i].keys = sorted,
        (None, true) => {}
        (None, false) => scene.tracks.push(Track { target: target.to_string(), prop: prop.to_string(), keys: sorted }),
    }
    Ok(Op::Track { target: target.to_string(), prop: prop.to_string(), keys: old })
}

fn scene_props(scene: &mut Scene, values: &Map<String, Value>) -> Result<Op> {
    let mut work = scene.clone();
    let mut old = Map::new();
    for (k, v) in values {
        let prev = props::scene_set(&mut work, k, v.clone()).map_err(|e| e.at(k.as_str()))?;
        old.entry(k.clone()).or_insert(prev);
    }
    // keep nodes/tracks/rev from the live scene (scene_set may round-trip the struct)
    *scene = work;
    Ok(Op::Scene { values: old })
}

fn set_tiles(scene: &mut Scene, id: &str, cel: u32, tiles: &BTreeMap<String, Option<AssetHash>>) -> Result<Op> {
    let node = scene.nodes.get_mut(id).ok_or_else(|| KaerError::not_found(format!("node \"{id}\" not found")))?;
    let NodeKind::Paint { cels, .. } = &mut node.kind else {
        return Err(KaerError::invalid(format!("\"{id}\" is not a paint layer")));
    };
    let c = cels.get_mut(cel as usize).ok_or_else(|| KaerError::invalid(format!("paint layer \"{id}\" has no cel {cel}")))?;
    let mut old = BTreeMap::new();
    for (k, v) in tiles {
        let prev = match v {
            Some(h) => c.tiles.insert(k.clone(), h.clone()),
            None => c.tiles.remove(k),
        };
        old.insert(k.clone(), prev);
    }
    Ok(Op::Tiles { id: id.to_string(), cel, tiles: old })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Cel, Ease, SceneKind};
    use serde_json::json;

    fn base() -> Scene {
        let mut s = Scene::new("s", "s", SceneKind::Shot, 200, 100, 24);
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
    fn remove_and_undo_restores_everything() {
        let mut s = base();
        s.tracks.push(Track { target: "a".into(), prop: "x".into(), keys: vec![Key { frame: 0, value: json!(1), ease: Ease::Linear }] });
        let before = s.clone();
        let inv = apply_all(&mut s, &[Op::Remove { id: "g".into() }]).unwrap();
        assert!(s.nodes.is_empty() && s.tracks.is_empty() && s.roots.is_empty());
        apply_all(&mut s, &inv).unwrap();
        assert_eq!(s, before);
    }

    #[test]
    fn set_move_track_roundtrip() {
        let mut s = base();
        let before = s.clone();
        let ops = vec![
            Op::Set { id: "a".into(), values: serde_json::from_value(json!({"x": 5, "fill": "#f00", "scale": 2})).unwrap() },
            Op::Move { id: "a".into(), parent: None, index: 1 },
            Op::Track { target: "a".into(), prop: "x".into(), keys: vec![Key { frame: 3, value: json!(9), ease: Ease::Linear }] },
            Op::Scene { values: serde_json::from_value(json!({"duration": 48, "camera.zoom": 2})).unwrap() },
        ];
        let inv = apply_all(&mut s, &ops).unwrap();
        assert_eq!(s.roots, vec!["g".to_string(), "a".to_string()]);
        assert_eq!(s.nodes["a"].scale_y, 2.0);
        assert_eq!(s.duration, 48);
        apply_all(&mut s, &inv).unwrap();
        assert_eq!(s, before);
    }

    #[test]
    fn tiles_roundtrip() {
        let mut s = base();
        let mut p = Node::new("p", "p", NodeKind::Paint { w: 10, h: 10, cels: vec![Cel { id: "c1".into(), tiles: BTreeMap::new() }], cel: 0 });
        p.parent = None;
        s.roots.push("p".into());
        s.nodes.insert("p".into(), p);
        let before = s.clone();
        let mut t = BTreeMap::new();
        t.insert("0,0".to_string(), Some("abc".to_string()));
        let inv = apply_all(&mut s, &[Op::Tiles { id: "p".into(), cel: 0, tiles: t }]).unwrap();
        apply_all(&mut s, &inv).unwrap();
        assert_eq!(s, before);
    }

    #[test]
    fn atomic_on_error() {
        let mut s = base();
        let before = s.clone();
        let r = apply_all(&mut s, &[Op::Set { id: "a".into(), values: serde_json::from_value(json!({"x": 5})).unwrap() }, Op::Remove { id: "nope".into() }]);
        assert!(r.is_err());
        assert_eq!(s, before);
    }
}
