//! The edit compiler: turns each [`EditOp`] into primitive [`Op`]s and applies them
//! to a working copy, so later ops in a batch see earlier results.

use super::build::{self, IdPool};
use super::{bake, keys, EditOp, EditOutcome, ZOrder};
use crate::error::{KaerError, Result};
use crate::geom;
use crate::model::{Node, NodeId, Scene, CAMERA_TARGET};
use crate::ops::{self, Op};
use crate::props;
use crate::resolve;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// Working state of one batch.
pub(crate) struct Ctx {
    /// The working copy every op is applied to.
    pub(crate) scene: Scene,
    ops: Vec<Op>,
    inverse: Vec<Op>,
    created: Vec<NodeId>,
    changed: Vec<NodeId>,
    changed_set: HashSet<NodeId>,
    deleted: Vec<NodeId>,
    warnings: Vec<String>,
    /// Created/changed ids in touch order (focus candidates).
    recent: Vec<NodeId>,
}

impl Ctx {
    fn new(scene: Scene) -> Self {
        Ctx {
            scene,
            ops: Vec::new(),
            inverse: Vec::new(),
            created: Vec::new(),
            changed: Vec::new(),
            changed_set: HashSet::new(),
            deleted: Vec::new(),
            warnings: Vec::new(),
            recent: Vec::new(),
        }
    }

    /// Apply one primitive op to the working copy and record it with its inverse.
    pub(crate) fn apply(&mut self, op: Op) -> Result<()> {
        let inv = ops::apply(&mut self.scene, &op)?;
        self.ops.push(op);
        self.inverse.push(inv);
        Ok(())
    }

    /// Note that `id`'s props, place or keys changed.
    pub(crate) fn touch(&mut self, id: &str) {
        if self.changed_set.insert(id.to_string()) {
            self.changed.push(id.to_string());
        }
        self.remember(id);
    }

    /// Note a root created by this batch.
    pub(crate) fn created(&mut self, id: &str) {
        self.created.push(id.to_string());
        self.remember(id);
    }

    /// Note a node removed by this batch.
    pub(crate) fn deleted(&mut self, id: &str) {
        self.deleted.push(id.to_string());
    }

    /// Add a non-fatal note for the agent.
    pub(crate) fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }

    fn remember(&mut self, id: &str) {
        if self.recent.last().map(String::as_str) != Some(id) {
            self.recent.push(id.to_string());
        }
    }

    /// Swap the working copy into `original` and report what happened.
    fn finish(self, original: &mut Scene) -> EditOutcome {
        let Ctx { scene, ops, mut inverse, created: made, changed, deleted, warnings, recent, .. } = self;
        inverse.reverse();
        let made_set: HashSet<&str> = made.iter().map(String::as_str).collect();
        let created: Vec<NodeId> = made.iter().filter(|id| scene.nodes.contains_key(*id)).cloned().collect();
        let changed: Vec<NodeId> =
            changed.into_iter().filter(|id| scene.nodes.contains_key(id) && !made_set.contains(id.as_str())).collect();
        let mut seen = HashSet::new();
        let deleted: Vec<NodeId> =
            deleted.into_iter().filter(|id| original.nodes.contains_key(id) && !scene.nodes.contains_key(id) && seen.insert(id.clone())).collect();
        let focus = recent.iter().rev().find_map(|id| geom::frame_bounds(&scene, id)).map(|r| {
            let (x, y) = r.center();
            [cursor_px(x), cursor_px(y)]
        });
        *original = scene;
        EditOutcome { ops, inverse, created, changed, deleted, warnings, focus }
    }
}

/// See [`super::apply_edits`].
pub(crate) fn apply_edits(scene: &mut Scene, edits: &[EditOp]) -> Result<EditOutcome> {
    if edits.is_empty() {
        return Ok(EditOutcome::default());
    }
    let mut ctx = Ctx::new(scene.clone());
    for (i, e) in edits.iter().enumerate() {
        compile(&mut ctx, e).map_err(|err| err.at(format!("ops[{i}]")))?;
    }
    Ok(ctx.finish(scene))
}

fn compile(ctx: &mut Ctx, e: &EditOp) -> Result<()> {
    match e {
        EditOp::Create { node, parent, index, above, below } => {
            create(ctx, node, Place { parent: parent.as_deref(), index: *index, above: above.as_deref(), below: below.as_deref() })
        }
        EditOp::Update { target, targets, set } => update(ctx, target.as_deref(), targets, set),
        EditOp::Delete { target, targets } => delete(ctx, target.as_deref(), targets),
        EditOp::Move { target, parent, index, above, below, to } => {
            move_node(ctx, target, Place { parent: parent.as_deref(), index: *index, above: above.as_deref(), below: below.as_deref() }, *to)
        }
        EditOp::Group { targets, name, id } => group(ctx, targets, name.as_deref(), id.as_deref()),
        EditOp::Ungroup { target } => bake::ungroup(ctx, target),
        EditOp::Duplicate { target, name, id, dx, dy, parent } => {
            duplicate(ctx, target, name.as_deref(), id.as_deref(), (*dx, *dy), parent.as_deref())
        }
        EditOp::Key { target, prop, frame, value, ease } => keys::key(ctx, target, prop, *frame, value.as_ref(), *ease),
        EditOp::Keys { target, prop, keys: list, replace } => keys::keys(ctx, target, prop, list, *replace),
        EditOp::Unkey { target, prop, frame } => keys::unkey(ctx, target, prop.as_deref(), *frame),
        EditOp::MoveKey { target, prop, from, to } => keys::move_key(ctx, target, prop, *from, *to),
        EditOp::Scene { set } => scene_op(ctx, set),
        EditOp::Align { targets, to, relative } => bake::align(ctx, targets, *to, relative.as_deref()),
    }
}

// ───────────────────────────── helpers ─────────────────────────────

/// Resolve a target, locating errors at `at`.
pub(crate) fn resolve_at(scene: &Scene, target: &str, at: &str) -> Result<NodeId> {
    resolve::resolve(scene, target).map_err(|e| e.at(at))
}

/// `target` and/or `targets`, resolved and deduplicated in order.
pub(crate) fn targets_of(scene: &Scene, target: Option<&str>, targets: &[String]) -> Result<Vec<NodeId>> {
    if target.is_none() && targets.is_empty() {
        return Err(KaerError::invalid("no target given").with_hint("pass \"target\": \"<id>\" or \"targets\": [\"<id>\", …]").at("target"));
    }
    let mut out: Vec<NodeId> = Vec::with_capacity(targets.len() + 1);
    let mut seen = HashSet::new();
    if let Some(t) = target {
        let id = resolve_at(scene, t, "target")?;
        seen.insert(id.clone());
        out.push(id);
    }
    for (i, t) in targets.iter().enumerate() {
        let id = resolve_at(scene, t, &format!("targets[{i}]"))?;
        if seen.insert(id.clone()) {
            out.push(id);
        }
    }
    Ok(out)
}

/// Replace an error's location (for errors whose inner `at` is not a request path).
pub(crate) fn relocate(mut e: KaerError, at: &str) -> KaerError {
    e.at = None;
    e.at(at)
}

/// Round to 1e-9 so baked numbers stay readable (and `-0` becomes `0`).
pub(crate) fn snap(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// An agent-cursor coordinate: rounded to 0.01 px, like the engine's other cursors.
fn cursor_px(v: f64) -> f64 {
    snap((v * 100.0).round() / 100.0)
}

/// Final index for `index` (0 = bottom, -1 = top, -2 = just under the top…) among `len` siblings.
fn index_from(i: i64, len: usize) -> usize {
    if i >= 0 {
        (i as u64).min(len as u64) as usize
    } else {
        let from_top = len as i64 + 1 + i;
        from_top.max(0) as usize
    }
}

/// Placement fields shared by create and move.
#[derive(Clone, Copy)]
struct Place<'a> {
    parent: Option<&'a str>,
    index: Option<i64>,
    above: Option<&'a str>,
    below: Option<&'a str>,
}

/// Resolve placement to (parent, final index among siblings after `moving` is taken out).
fn placement(scene: &Scene, p: Place<'_>, moving: Option<&str>, default_parent: Option<NodeId>) -> Result<(Option<NodeId>, usize)> {
    if p.above.is_some() && p.below.is_some() {
        return Err(KaerError::invalid("give above or below, not both").at("below"));
    }
    if p.index.is_some() && (p.above.is_some() || p.below.is_some()) {
        return Err(KaerError::invalid("give index or above/below, not both").at("index"));
    }
    let explicit = match p.parent {
        Some(t) => Some(resolve::resolve_parent(scene, Some(t)).map_err(|e| e.at("parent"))?),
        None => None,
    };
    let rel = p.above.map(|t| (t, "above", true)).or(p.below.map(|t| (t, "below", false)));
    if let Some((t, key, above)) = rel {
        let sib = resolve_at(scene, t, key)?;
        if Some(sib.as_str()) == moving {
            return Err(KaerError::invalid(format!("cannot place \"{sib}\" relative to itself")).at(key));
        }
        let sib_parent = scene.nodes.get(&sib).and_then(|n| n.parent.clone());
        if let Some(ep) = &explicit {
            if *ep != sib_parent {
                return Err(KaerError::invalid(format!("\"{sib}\" is not a child of {}", ep.as_deref().unwrap_or("the top level")))
                    .with_hint("drop \"parent\" (the sibling decides it) or pick a sibling inside that parent")
                    .at(key));
            }
        }
        let list = scene.children_of(sib_parent.as_deref());
        let mut pos = list.iter().position(|c| *c == sib).unwrap_or(list.len());
        if let Some(m) = moving {
            if list.iter().position(|c| c == m).is_some_and(|mp| mp < pos) {
                pos -= 1;
            }
        }
        return Ok((sib_parent, if above { pos + 1 } else { pos }));
    }
    let parent = explicit.unwrap_or(default_parent);
    let len = siblings_len(scene, parent.as_deref(), moving);
    Ok((parent.clone(), p.index.map_or(len, |i| index_from(i, len))))
}

/// Number of children of `parent`, not counting `moving`.
fn siblings_len(scene: &Scene, parent: Option<&str>, moving: Option<&str>) -> usize {
    let list = scene.children_of(parent);
    let inside = moving.is_some_and(|m| list.iter().any(|c| c == m));
    list.len() - usize::from(inside)
}

/// Warn when a switch group's `switch` names no child.
pub(crate) fn check_switch(ctx: &mut Ctx, id: &str) {
    let Some(n) = ctx.scene.nodes.get(id) else { return };
    let crate::model::NodeKind::Group { switch: Some(s), .. } = &n.kind else { return };
    let names: Vec<&str> = n.children.iter().filter_map(|c| ctx.scene.nodes.get(c)).map(|c| c.name.as_str()).collect();
    if !names.contains(&s.as_str()) {
        let msg = format!("{id}: switch \"{s}\" matches no child name (children: {})", if names.is_empty() { "none".into() } else { names.join("|") });
        ctx.warn(msg);
    }
}

/// Warn when the switch group holding `id` (if any) no longer shows a child.
pub(crate) fn check_parent_switch(ctx: &mut Ctx, id: &str) {
    if let Some(p) = ctx.scene.nodes.get(id).and_then(|n| n.parent.clone()) {
        check_switch(ctx, &p);
    }
}

/// Warn when a static value is set on a prop that has keys (the keys win at render time).
fn check_animated(ctx: &mut Ctx, id: &str, keys: impl Iterator<Item = String>) {
    for k in keys {
        let animated = match k.as_str() {
            "scale" => ["scale", "scale_x", "scale_y"].iter().any(|p| ctx.scene.track(id, p).is_some()),
            _ => ctx.scene.track(id, &k).is_some(),
        };
        if animated {
            ctx.warn(format!("{id}.{k} is animated; its keys override the static value"));
        }
    }
}

// ───────────────────────────── node ops ─────────────────────────────

fn create(ctx: &mut Ctx, node: &Value, place: Place<'_>) -> Result<()> {
    let (parent, index) = placement(&ctx.scene, place, None, None)?;
    let (nodes, warnings) = {
        let mut pool = IdPool::new(&ctx.scene);
        build::build(&ctx.scene, node, parent.as_deref(), &mut pool).map_err(|e| e.at("node"))?
    };
    for w in warnings {
        ctx.warn(w);
    }
    let root = nodes.first().map(|n| n.id.clone()).ok_or_else(|| KaerError::internal("built no nodes"))?;
    let groups: Vec<NodeId> = nodes.iter().filter(|n| n.is_group()).map(|n| n.id.clone()).collect();
    if parent.is_some() && nodes[0].parallax.is_some() {
        ctx.warn(format!("{root}: parallax only applies to top-level nodes"));
    }
    ctx.apply(Op::Insert { nodes, parent, index, tracks: Vec::new() })?;
    for g in &groups {
        check_switch(ctx, g);
    }
    ctx.created(&root);
    Ok(())
}

fn update(ctx: &mut Ctx, target: Option<&str>, targets: &[String], set: &Map<String, Value>) -> Result<()> {
    if set.is_empty() {
        return Err(KaerError::invalid("\"set\" is empty").with_hint(r##"e.g. "set": {"fill": "#ffcf70", "opacity": 0.8}"##).at("set"));
    }
    let ids = targets_of(&ctx.scene, target, targets)?;
    for id in ids {
        let values = match ctx.scene.nodes.get(&id) {
            Some(n) => fold_objects(n, expand_meta(n, set)?).map_err(|e| e.at("set"))?,
            None => continue,
        };
        ctx.apply(Op::Set { id: id.clone(), values }).map_err(|e| e.at("set"))?;
        if set.contains_key("switch") {
            check_switch(ctx, &id);
        }
        if set.contains_key("name") {
            check_parent_switch(ctx, &id);
        }
        check_animated(ctx, &id, set.keys().cloned());
        ctx.touch(&id);
    }
    Ok(())
}

/// Fold `meta.<field>` keys into one `meta` object (null removes a field).
fn expand_meta(node: &Node, set: &Map<String, Value>) -> Result<Map<String, Value>> {
    if !set.keys().any(|k| k.starts_with("meta.")) {
        return Ok(set.clone());
    }
    let mut meta = node.meta.clone();
    let mut out = Map::new();
    for (k, v) in set {
        if k == "meta" {
            match v {
                Value::Object(m) => meta = m.clone(),
                Value::Null => meta.clear(),
                _ => return Err(KaerError::invalid("\"meta\" must be an object").at("set.meta")),
            }
        } else if let Some(field) = k.strip_prefix("meta.") {
            if v.is_null() {
                meta.remove(field);
            } else {
                meta.insert(field.to_string(), v.clone());
            }
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    out.insert("meta".into(), Value::Object(meta));
    Ok(out)
}

/// Fold `stroke.*` / `shadow.*` keys into one whole-object value when the node has no
/// such object yet (or the set also replaces it), so the recorded inverse restores
/// "no stroke" exactly instead of a default stroke.
fn fold_objects(node: &Node, set: Map<String, Value>) -> Result<Map<String, Value>> {
    let mut set = set;
    for outer in ["stroke", "shadow"] {
        let prefix = format!("{outer}.");
        if !set.keys().any(|k| k.starts_with(&prefix)) {
            continue;
        }
        let has_object = if outer == "stroke" { node.stroke.is_some() } else { node.shadow.is_some() };
        if has_object && !set.contains_key(outer) {
            continue;
        }
        let mut obj = match set.get(outer) {
            Some(v) => {
                let spec = props::node_spec(node.type_name(), outer).map_err(|e| e.at(outer))?;
                let v = props::check_value(spec, v).map_err(|e| if e.at.is_none() { e.at(outer) } else { e })?;
                object_base(outer, &v)
            }
            None => object_base(outer, &Value::Null),
        };
        let mut folded = Map::new();
        for (k, v) in set {
            match k.strip_prefix(&prefix) {
                Some(inner) => {
                    let spec = props::node_spec(node.type_name(), &k).map_err(|e| e.at(k.as_str()))?;
                    let v = props::check_value(spec, &v).map_err(|e| if e.at.is_none() { e.at(k.as_str()) } else { e })?;
                    obj.insert(inner.to_string(), v);
                }
                None if k == outer => {}
                None => {
                    folded.insert(k, v);
                }
            }
        }
        folded.insert(outer.to_string(), Value::Object(obj));
        set = folded;
    }
    Ok(set)
}

/// Starting object for a folded stroke/shadow: the given value, or the defaults.
fn object_base(outer: &str, v: &Value) -> Map<String, Value> {
    let base = match v {
        Value::Object(m) => return m.clone(),
        Value::String(c) if outer == "stroke" && !build::is_none_value(v) => json!({"color": c, "width": 2}),
        _ if outer == "stroke" => json!({"color": "#000000", "width": 2}),
        _ => json!({"dx": 0, "dy": 4, "blur": 8, "color": "#00000066"}),
    };
    match base {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn delete(ctx: &mut Ctx, target: Option<&str>, targets: &[String]) -> Result<()> {
    let ids = targets_of(&ctx.scene, target, targets)?;
    let all: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut roots = Vec::with_capacity(ids.len());
    for id in &ids {
        let mut cur = ctx.scene.nodes.get(id).and_then(|n| n.parent.as_deref());
        let mut covered = false;
        while let Some(p) = cur {
            if all.contains(p) {
                covered = true;
                break;
            }
            cur = ctx.scene.nodes.get(p).and_then(|n| n.parent.as_deref());
        }
        if !covered {
            roots.push(id.clone());
        }
    }
    for id in roots {
        let switch_parent = ctx.scene.nodes.get(&id).and_then(|n| {
            let p = ctx.scene.nodes.get(n.parent.as_deref()?)?;
            match &p.kind {
                crate::model::NodeKind::Group { switch: Some(s), .. } if *s == n.name => Some(p.id.clone()),
                _ => None,
            }
        });
        ctx.apply(Op::Remove { id: id.clone() })?;
        ctx.deleted(&id);
        if let Some(p) = switch_parent {
            check_switch(ctx, &p);
        }
    }
    Ok(())
}

fn move_node(ctx: &mut Ctx, target: &str, place: Place<'_>, to: Option<ZOrder>) -> Result<()> {
    let id = resolve_at(&ctx.scene, target, "target")?;
    if place.parent.is_none() && place.index.is_none() && place.above.is_none() && place.below.is_none() && to.is_none() {
        return Err(KaerError::invalid("move needs parent, index, above, below or to")
            .with_hint(r#"e.g. {"op":"move","target":"hana","above":"street"} or {"op":"move","target":"hana","to":"front"}"#)
            .at("to"));
    }
    if to.is_some() && (place.index.is_some() || place.above.is_some() || place.below.is_some()) {
        return Err(KaerError::invalid("give to, or index/above/below, not both").at("to"));
    }
    let cur_parent = ctx.scene.nodes.get(&id).and_then(|n| n.parent.clone());
    let cur_index = ctx.scene.index_in_parent(&id).unwrap_or(0);
    let (dest, mut index) = placement(&ctx.scene, place, Some(&id), cur_parent.clone())?;
    if let Some(d) = &dest {
        if *d == id || ctx.scene.is_ancestor(&id, d) {
            let key = if place.above.is_some() {
                "above"
            } else if place.below.is_some() {
                "below"
            } else {
                "parent"
            };
            return Err(KaerError::invalid(format!("cannot move \"{id}\" into itself or one of its own children"))
                .with_hint("pick a parent outside its subtree")
                .at(key));
        }
    }
    if let Some(z) = to {
        let len = siblings_len(&ctx.scene, dest.as_deref(), Some(&id));
        index = match z {
            ZOrder::Front => len,
            ZOrder::Back => 0,
            ZOrder::Forward | ZOrder::Backward if dest != cur_parent => {
                return Err(KaerError::invalid("forward/backward reorder within the current parent")
                    .with_hint("use \"to\": \"front\" or \"back\" together with \"parent\"")
                    .at("to"))
            }
            ZOrder::Forward => (cur_index + 1).min(len),
            ZOrder::Backward => cur_index.saturating_sub(1),
        };
    }
    if dest == cur_parent && index == cur_index {
        return Ok(());
    }
    if dest.is_some() && ctx.scene.nodes.get(&id).is_some_and(|n| n.parallax.is_some()) {
        ctx.warn(format!("{id}: parallax only applies to top-level nodes"));
    }
    let left = cur_parent.filter(|p| dest.as_deref() != Some(p.as_str()));
    ctx.apply(Op::Move { id: id.clone(), parent: dest, index })?;
    ctx.touch(&id);
    if let Some(p) = left {
        check_switch(ctx, &p);
    }
    Ok(())
}

fn group(ctx: &mut Ctx, targets: &[String], name: Option<&str>, id: Option<&str>) -> Result<()> {
    if targets.is_empty() {
        return Err(KaerError::invalid("group needs targets").with_hint(r#"e.g. {"op":"group","targets":["arm-l","hand-l"],"name":"left arm"}"#).at("targets"));
    }
    let ids = targets_of(&ctx.scene, None, targets)?;
    let parent = ctx.scene.nodes.get(&ids[0]).and_then(|n| n.parent.clone());
    for (i, t) in ids.iter().enumerate().skip(1) {
        let p = ctx.scene.nodes.get(t).and_then(|n| n.parent.clone());
        if p != parent {
            return Err(KaerError::invalid(format!("\"{t}\" is not a sibling of \"{}\"", ids[0]))
                .with_hint("group only nodes with the same parent; move them under one parent first")
                .at(format!("targets[{i}]")));
        }
    }
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let siblings = ctx.scene.children_of(parent.as_deref());
    let ordered: Vec<NodeId> = siblings.iter().filter(|c| wanted.contains(c.as_str())).cloned().collect();
    let top = siblings.iter().rposition(|c| wanted.contains(c.as_str())).unwrap_or(0);
    let gid = {
        let mut pool = IdPool::new(&ctx.scene);
        match id {
            Some(given) => pool.claim_given(given)?,
            None => pool.claim_derived_under(name.filter(|n| !n.trim().is_empty()).unwrap_or("group"), parent.as_deref()),
        }
    };
    let mut g = Node::group(gid.clone(), name.filter(|n| !n.trim().is_empty()).unwrap_or(&gid));
    let bounds = ordered.iter().filter_map(|t| geom::subtree_bounds(&ctx.scene, t)).reduce(|a, b| a.union(&b));
    g.pivot = bounds.map(|b| {
        let (cx, cy) = b.center();
        [snap(cx), snap(cy)]
    });
    let shared_parallax = group_parallax(ctx, parent.is_none(), &ordered);
    g.parallax = shared_parallax;
    ctx.apply(Op::Insert { nodes: vec![g], parent: parent.clone(), index: top + 1, tracks: Vec::new() })?;
    for (k, t) in ordered.iter().enumerate() {
        if shared_parallax.is_some() {
            ctx.apply(Op::Set { id: t.clone(), values: one("parallax", Value::Null) })?;
        }
        ctx.apply(Op::Move { id: t.clone(), parent: Some(gid.clone()), index: k })?;
        ctx.touch(t);
    }
    if let Some(p) = &parent {
        check_switch(ctx, p);
    }
    ctx.created(&gid);
    Ok(())
}

/// Top-level nodes being grouped: their shared parallax moves to the group.
fn group_parallax(ctx: &mut Ctx, top_level: bool, ids: &[NodeId]) -> Option<f64> {
    if !top_level {
        return None;
    }
    let values: Vec<Option<f64>> = ids.iter().map(|t| ctx.scene.nodes.get(t).and_then(|n| n.parallax)).collect();
    if values.iter().all(Option::is_none) {
        return None;
    }
    let first = values[0];
    if first.is_some() && values.iter().all(|v| *v == first) {
        return first;
    }
    ctx.warn("grouped nodes had different parallax; the group moves them together, so only the group's parallax applies");
    None
}

/// A one-entry map.
pub(crate) fn one(key: &str, v: Value) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(key.to_string(), v);
    m
}

fn duplicate(ctx: &mut Ctx, target: &str, name: Option<&str>, id: Option<&str>, offset: (f64, f64), parent: Option<&str>) -> Result<()> {
    let src = resolve_at(&ctx.scene, target, "target")?;
    let src_parent = ctx.scene.nodes.get(&src).and_then(|n| n.parent.clone());
    let dest = match parent {
        Some(p) => resolve::resolve_parent(&ctx.scene, Some(p)).map_err(|e| e.at("parent"))?,
        None => src_parent.clone(),
    };
    let name = name.filter(|n| !n.trim().is_empty());
    let (mut nodes, mut tracks, _) = {
        let mut pool = IdPool::new(&ctx.scene);
        let root_id = match (id, name) {
            (Some(given), _) => Some(pool.claim_given(given)?),
            (None, Some(n)) => Some(pool.claim_derived_under(n, dest.as_deref())),
            (None, None) => None,
        };
        build::clone_into(&ctx.scene, &src, &mut pool, root_id)?
    };
    let (dx, dy) = offset;
    if !dx.is_finite() || !dy.is_finite() {
        return Err(KaerError::invalid("dx/dy must be finite numbers").at("dx"));
    }
    let root = &mut nodes[0];
    if let Some(n) = name {
        root.name = n.to_string();
    }
    root.x = snap(root.x + dx);
    root.y = snap(root.y + dy);
    let root_id = root.id.clone();
    for t in tracks.iter_mut().filter(|t| t.target == root_id) {
        let d = match t.prop.as_str() {
            "x" => dx,
            "y" => dy,
            _ => continue,
        };
        shift_keys(&mut t.keys, d);
    }
    let index = if dest == src_parent {
        ctx.scene.index_in_parent(&src).map_or(0, |i| i + 1)
    } else {
        ctx.scene.children_of(dest.as_deref()).len()
    };
    ctx.apply(Op::Insert { nodes, parent: dest, index, tracks })?;
    ctx.created(&root_id);
    Ok(())
}

/// Add `d` to every numeric key value.
pub(crate) fn shift_keys(keys: &mut [crate::model::Key], d: f64) {
    if d == 0.0 {
        return;
    }
    for k in keys {
        if let Some(v) = k.value.as_f64() {
            k.value = json!(snap(v + d));
        }
    }
}

// ───────────────────────────── scene op ─────────────────────────────

fn scene_op(ctx: &mut Ctx, set: &Map<String, Value>) -> Result<()> {
    if set.is_empty() {
        return Err(KaerError::invalid("\"set\" is empty").with_hint(r#"e.g. "set": {"duration": 96, "shot.dialogue": "HANA: Now!"}"#).at("set"));
    }
    let mut values = Map::new();
    for (k, v) in set {
        let k = k.trim();
        if matches!(k, "camera" | "shot") {
            let Value::Object(inner) = v else {
                let hint = if k == "camera" { r#"{"camera":{"x":960,"y":540,"zoom":1.2}}"# } else { r#"{"shot":{"action":"…","dialogue":"NAME: line"}}"# };
                return Err(KaerError::invalid(format!("\"{k}\" expects an object")).with_hint(hint).at(format!("set.{k}")));
            };
            for (ik, iv) in inner {
                let path = format!("{k}.{ik}");
                check_scene_value(&path, iv).map_err(|e| relocate(e, &format!("set.{path}")))?;
                values.insert(path, iv.clone());
            }
            continue;
        }
        check_scene_value(k, v).map_err(|e| relocate(e, &format!("set.{k}")))?;
        values.insert(k.to_string(), v.clone());
    }
    recentre_camera(&ctx.scene, &mut values);
    ctx.apply(Op::Scene { values: values.clone() }).map_err(|e| e.at("set"))?;
    for k in values.keys() {
        if let Some(p) = k.strip_prefix("camera.") {
            if ctx.scene.tracks.iter().any(|t| t.target == CAMERA_TARGET && t.prop.trim_start_matches("camera.") == p) {
                ctx.warn(format!("camera.{p} is animated; its keys override the static value"));
            }
        }
    }
    Ok(())
}

fn check_scene_value(path: &str, v: &Value) -> Result<()> {
    if matches!(path, "id" | "rev" | "roots" | "nodes" | "tracks") {
        return Err(KaerError::invalid(format!("scene \"{path}\" cannot be set")));
    }
    let spec = props::scene_spec(path)?;
    if path == "background" && v.is_object() {
        return Err(KaerError::invalid("\"background\" expects a colour or \"none\"")
            .with_hint("for a gradient sky, create a full-frame rect with a gradient fill at index 0"));
    }
    props::check_value(spec, v)?;
    Ok(())
}

/// When the frame size changes and the camera sat at the old centre (and is not
/// set or animated), keep it centred on the new frame.
fn recentre_camera(scene: &Scene, values: &mut Map<String, Value>) {
    let size = |k: &str, cur: u32| values.get(k).and_then(Value::as_f64).map_or(cur as f64, f64::round);
    let (w, h) = (size("width", scene.width), size("height", scene.height));
    let resized = w != scene.width as f64 || h != scene.height as f64;
    let cam_given = values.keys().any(|k| k == "camera.x" || k == "camera.y");
    let cam_animated = scene.tracks.iter().any(|t| t.target == CAMERA_TARGET && matches!(t.prop.trim_start_matches("camera."), "x" | "y"));
    if resized && !cam_given && !cam_animated && scene.camera.is_identity_for(scene.width, scene.height) {
        values.insert("camera.x".into(), props::num_value(w / 2.0));
        values.insert("camera.y".into(), props::num_value(h / 2.0));
    }
}
