//! Geometry-aware edits: `ungroup` (bake the group transform into its children)
//! and `align` (move nodes so their frame bounds line up).

use super::compile::{check_switch, relocate, resolve_at, shift_keys, snap, targets_of, Ctx};
use super::AlignTo;
use crate::error::{KaerError, Result};
use crate::geom::{self, Affine, Rect};
use crate::model::{Node, NodeId, NodeKind, CAMERA_TARGET};
use crate::ops::Op;
use serde_json::{json, Map, Value};

/// A child's transform props after baking its group's transform into it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Baked {
    pub x: f64,
    pub y: f64,
    pub rotate: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    /// True when the combined matrix has a skew that rotate + scale cannot express.
    pub skewed: bool,
}

/// Decompose `group · child` into the child's own x, y, rotate, scale_x, scale_y about
/// the child's pivot. Exact unless the product is skewed (then the pivot lands exactly,
/// the first axis keeps its direction and length, and the area is preserved).
pub(crate) fn bake(group: &Affine, parent_group: &Node, child: &Node) -> Baked {
    let m = group.mul(&geom::node_transform(child));
    let [px, py] = geom::pivot_of(child);
    let (a, b, c, d) = (m.a, m.b, m.c, m.d);
    let det = a * d - b * c;
    let col1 = (a * a + b * b).sqrt();
    let col2 = (c * c + d * d).sqrt();
    let (mut theta, mut sx, mut sy) = if col1 > 1e-12 {
        (b.atan2(a).to_degrees(), col1, det / col1)
    } else if col2 > 1e-12 {
        ((-c).atan2(d).to_degrees(), 0.0, col2)
    } else {
        (0.0, 0.0, 0.0)
    };
    let skewed = (a * c + b * d).abs() > 1e-9 * (col1 * col2).max(1e-12);
    // keep flips on the axis the author flipped: R(θ)·S(sx,sy) == R(θ+180)·S(-sx,-sy)
    if parent_group.scale_x * child.scale_x < 0.0 && sx > 0.0 {
        theta += 180.0;
        sx = -sx;
        sy = -sy;
    }
    // choose the turn nearest the naive sum so 370° children stay 370°
    let reference = child.rotate + parent_group.rotate;
    theta += 360.0 * ((reference - theta) / 360.0).round();
    let (wx, wy) = m.apply(px, py);
    Baked { x: snap(wx - px), y: snap(wy - py), rotate: snap(theta), scale_x: snap(sx), scale_y: snap(sy), skewed }
}

/// Props that move a node (tracks on these cannot be baked through a rotated/scaled group).
const TRANSFORM_PROPS: &[&str] = &["x", "y", "rotate", "scale", "scale_x", "scale_y", "pivot"];

pub(crate) fn ungroup(ctx: &mut Ctx, target: &str) -> Result<()> {
    let gid = resolve_at(&ctx.scene, target, "target")?;
    let g = ctx.scene.nodes.get(&gid).cloned().ok_or_else(|| KaerError::internal("resolved node vanished"))?;
    if !g.is_group() {
        return Err(KaerError::invalid(format!("\"{gid}\" is a {}, not a group", g.type_name())).at("target"));
    }
    let parent = g.parent.clone();
    let index = ctx.scene.index_in_parent(&gid).unwrap_or(0);
    let gm = geom::node_transform(&g);
    let translate_only = g.rotate == 0.0 && g.scale_x == 1.0 && g.scale_y == 1.0;
    group_effect_warnings(ctx, &g);
    let mut skewed = Vec::new();
    let mut untransformable = Vec::new();
    for cid in &g.children {
        let Some(child) = ctx.scene.nodes.get(cid) else { continue };
        let mut vals = Map::new();
        if !gm.is_identity() {
            let baked = bake(&gm, &g, child);
            if baked.skewed {
                skewed.push(cid.clone());
            }
            set_if(&mut vals, "x", child.x, baked.x);
            set_if(&mut vals, "y", child.y, baked.y);
            set_if(&mut vals, "rotate", child.rotate, baked.rotate);
            set_if(&mut vals, "scale_x", child.scale_x, baked.scale_x);
            set_if(&mut vals, "scale_y", child.scale_y, baked.scale_y);
        }
        inherit_look(&mut vals, &g, child, parent.is_none());
        let animated: Vec<String> =
            ctx.scene.tracks_of(cid).filter(|t| TRANSFORM_PROPS.contains(&t.prop.as_str())).map(|t| t.prop.clone()).collect();
        if !vals.is_empty() {
            ctx.apply(Op::Set { id: cid.clone(), values: vals })?;
        }
        if !animated.is_empty() {
            if translate_only {
                shift_child_tracks(ctx, cid, g.x, g.y)?;
            } else {
                untransformable.push(cid.clone());
            }
        }
    }
    for (k, cid) in g.children.iter().enumerate() {
        ctx.apply(Op::Move { id: cid.clone(), parent: parent.clone(), index: index + k })?;
        ctx.touch(cid);
    }
    let dropped: Vec<String> = ctx.scene.tracks_of(&gid).map(|t| t.prop.clone()).collect();
    ctx.apply(Op::Remove { id: gid.clone() })?;
    ctx.deleted(&gid);
    if let Some(p) = &parent {
        check_switch(ctx, p);
    }
    if !dropped.is_empty() {
        ctx.warn(format!("{gid}: dropped {} group track(s): {}", dropped.len(), dropped.join(", ")));
    }
    if !skewed.is_empty() {
        ctx.warn(format!(
            "{gid}: its scale and rotation make a skew that rotate/scale cannot express; approximated for {}",
            skewed.join(", ")
        ));
    }
    if !untransformable.is_empty() {
        ctx.warn(format!(
            "{gid}: transform keys on {} stay in the old group space (the group was rotated or scaled); check the animation",
            untransformable.join(", ")
        ));
    }
    Ok(())
}

fn set_if(vals: &mut Map<String, Value>, key: &str, old: f64, new: f64) {
    if old != new {
        vals.insert(key.to_string(), json!(new));
    }
}

/// Carry the group's opacity, visibility, switch and parallax onto a child.
fn inherit_look(vals: &mut Map<String, Value>, g: &Node, child: &Node, to_top: bool) {
    if g.opacity != 1.0 {
        vals.insert("opacity".into(), json!(snap(child.opacity * g.opacity)));
    }
    let switched_off = matches!(&g.kind, NodeKind::Group { switch: Some(s), .. } if *s != child.name);
    if child.visible && (!g.visible || switched_off) {
        vals.insert("visible".into(), json!(false));
    }
    if to_top && child.parallax.is_none() {
        if let Some(p) = g.parallax {
            vals.insert("parallax".into(), json!(p));
        }
    }
}

fn group_effect_warnings(ctx: &mut Ctx, g: &Node) {
    let mut lost = Vec::new();
    if !g.blend.is_normal() {
        lost.push(format!("blend {}", g.blend.css()));
    }
    if g.blur != 0.0 {
        lost.push("blur".to_string());
    }
    if g.shadow.is_some() {
        lost.push("shadow".to_string());
    }
    if matches!(g.kind, NodeKind::Group { mask: true, .. }) {
        lost.push("mask".to_string());
    }
    if !lost.is_empty() {
        ctx.warn(format!("{}: group {} cannot be baked into children and was dropped", g.id, lost.join(", ")));
    }
    if g.opacity != 1.0 && g.children.len() > 1 {
        ctx.warn(format!("{}: group opacity was multiplied into each child (overlaps now show through)", g.id));
    }
    if matches!(&g.kind, NodeKind::Group { switch: Some(_), .. }) {
        ctx.warn(format!("{}: switch group ungrouped; children it hid are now visible=false", g.id));
    }
}

/// Offset a child's x/y keys by the (pure translation) group offset.
fn shift_child_tracks(ctx: &mut Ctx, id: &str, dx: f64, dy: f64) -> Result<()> {
    for (prop, d) in [("x", dx), ("y", dy)] {
        if d == 0.0 {
            continue;
        }
        let Some(track) = ctx.scene.track(id, prop) else { continue };
        let mut keys = track.keys.clone();
        shift_keys(&mut keys, d);
        ctx.apply(Op::Track { target: id.to_string(), prop: prop.to_string(), keys })?;
    }
    Ok(())
}

// ───────────────────────────── align ─────────────────────────────

fn reference(ctx: &Ctx, ids: &[NodeId], relative: Option<&str>) -> Result<Rect> {
    let scene = &ctx.scene;
    match relative.map(str::trim) {
        None | Some("") | Some("frame") | Some("scene") => Ok(Rect::new(0.0, 0.0, scene.width as f64, scene.height as f64)),
        Some("selection") | Some("targets") => ids
            .iter()
            .filter_map(|id| geom::frame_bounds(scene, id))
            .reduce(|a, b| a.union(&b))
            .ok_or_else(|| KaerError::invalid("the targets have no bounds (empty groups)").at("relative")),
        Some(t) => {
            let rid = resolve_at(scene, t, "relative")?;
            geom::frame_bounds(scene, &rid)
                .ok_or_else(|| KaerError::invalid(format!("\"{rid}\" has no bounds (an empty group)")).at("relative"))
        }
    }
}

/// Frame-space shift that lines `b` up with `r`.
fn align_delta(to: AlignTo, b: &Rect, r: &Rect) -> (f64, f64) {
    match to {
        AlignTo::Left => (r.x - b.x, 0.0),
        AlignTo::Center => (r.center().0 - b.center().0, 0.0),
        AlignTo::Right => ((r.x + r.w) - (b.x + b.w), 0.0),
        AlignTo::Top => (0.0, r.y - b.y),
        AlignTo::Middle => (0.0, r.center().1 - b.center().1),
        AlignTo::Bottom => (0.0, (r.y + r.h) - (b.y + b.h)),
    }
}

pub(crate) fn align(ctx: &mut Ctx, targets: &[String], to: AlignTo, relative: Option<&str>) -> Result<()> {
    if targets.is_empty() {
        return Err(KaerError::invalid("align needs targets").with_hint(r#"e.g. {"op":"align","targets":["title"],"to":"center"}"#).at("targets"));
    }
    let ids = targets_of(&ctx.scene, None, targets)?;
    let r = reference(ctx, &ids, relative)?;
    let to_frame = matches!(relative.map(str::trim), None | Some("") | Some("frame") | Some("scene"));
    if to_frame && ctx.scene.tracks.iter().any(|t| t.target == CAMERA_TARGET && !t.keys.is_empty()) {
        ctx.warn("the camera is animated; aligned to the frame as seen by the static camera (scene camera.*)");
    }
    for id in &ids {
        let Some(b) = geom::frame_bounds(&ctx.scene, id) else {
            ctx.warn(format!("{id} has no bounds (an empty group); not aligned"));
            continue;
        };
        let (dx, dy) = align_delta(to, &b, &r);
        if dx.abs() < 1e-9 && dy.abs() < 1e-9 {
            continue;
        }
        let Some(node) = ctx.scene.nodes.get(id) else { continue };
        let parent_m = match node.parent.as_deref() {
            Some(p) => geom::frame_transform(&ctx.scene, p),
            None => geom::camera_matrix(&ctx.scene, node.parallax.unwrap_or(1.0)),
        };
        let Some(inv) = parent_m.invert() else {
            ctx.warn(format!("{id}: its parent is scaled to zero; not aligned"));
            continue;
        };
        let (lx, ly) = inv.apply_vec(dx, dy);
        let mut vals = Map::new();
        if lx.abs() > 1e-12 {
            vals.insert("x".into(), json!(snap(node.x + lx)));
        }
        if ly.abs() > 1e-12 {
            vals.insert("y".into(), json!(snap(node.y + ly)));
        }
        if vals.is_empty() {
            continue;
        }
        for k in ["x", "y"] {
            if vals.contains_key(k) && ctx.scene.track(id, k).is_some() {
                ctx.warn(format!("{id}.{k} is animated; its keys override the aligned value"));
            }
        }
        ctx.apply(Op::Set { id: id.clone(), values: vals }).map_err(|e| relocate(e, "targets"))?;
        ctx.touch(id);
    }
    Ok(())
}
