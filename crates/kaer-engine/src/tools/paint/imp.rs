//! The `paint` handler: resolve the layer and cel, paint on a copy of its
//! decoded pixels outside the scene lock, store only the changed tiles, then
//! commit one `Op::Tiles` (plus the new layer / cel when one is made).

use super::cache::LayerKey;
use super::request::{plural, ClearReq, PaintRequest, Step};
use super::tiles;
use crate::args::Args;
use crate::commit::{frame_focus, rev_prefix, stale_rev, Change};
use crate::engine::Ctx;
use crate::output::ToolOutput;
use crate::projects::ProjectState;
use kaer_core::anim;
use kaer_core::edit::build_subtree;
use kaer_core::geom::{fmt_num, world_transform, Affine};
use kaer_core::model::{AssetHash, Cel, Key, Node, NodeKind, Scene, SceneKind};
use kaer_core::ops::{apply_all, Op};
use kaer_core::props::suggest;
use kaer_core::resolve::{resolve, resolve_parent};
use kaer_core::{ErrorCode, KaerError, Result};
use kaer_render::paint::{self, tileset_hash, DirtyRect, LayerPixels};
use kaer_render::raster::{MAX_PIXELS, MAX_SIDE};
use kaer_render::{RenderOptions, RgbaImage};
use serde_json::{json, Map};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

const KEYS: &[&str] = &[
    "project",
    "scene",
    "expect_rev",
    "message",
    "layer",
    "parent",
    "above",
    "below",
    "new_layer",
    "cel",
    "frame",
    "key",
    "strokes",
    "fills",
    "polygons",
    "gradient",
    "clear",
    "order",
];

/// Name of a layer `paint` creates when none is named.
const DEFAULT_LAYER: &str = "paint";

/// `paint {…}` — see docs/TOOLS.md (paint).
pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(KEYS)?;
    let req = PaintRequest::parse(args)?;
    let project = ctx.project(args)?;
    let (_slot, doc) = ctx.scene(&project, args)?;
    let expect = args.expect_rev()?;
    if let Some(e) = expect {
        if e != doc.rev {
            return Err(stale_rev(&doc.id, doc.rev, e));
        }
    }
    let frame = args.u32("frame")?.unwrap_or(0);
    let keying = args.flag("key", false)?;
    let eval = evaluated(&doc, frame);
    let plan = Plan::resolve(&doc, &eval, args)?;
    if req.is_empty() && plan.create.is_none() && !plan.new_cel && !keying {
        return Err(
            KaerError::invalid("nothing to paint").with_hint("pass strokes, fills, polygons, gradient or clear (or new_layer: true to only add a layer)")
        );
    }

    // Paint on a copy of the cel's pixels, outside the scene lock.
    let key = plan.key(&project.slug, &doc.id, &plan.old);
    let (base, cached) = load_base(ctx, &project, &plan, &key)?;
    let mut work = match &base {
        Some(b) => (**b).clone(),
        None => LayerPixels::new(plan.w, plan.h),
    };
    let painted = apply(ctx, &project, &eval, &plan, &req, &mut work)?;
    ctx.check_cancelled()?;
    let touched = tiles::touched_tiles(&work, &painted.rects);
    let changed = tiles::changed_tiles(base.as_deref(), &work, &touched);
    let encoded = tiles::encode(&work, &changed);
    tiles::normalize(&mut work, &changed);
    let tile_map = store_tiles(&project, &plan.old, encoded)?;

    let bounds = (!tile_map.is_empty()).then(|| world_rect(&plan.to_world, tiles::union(&painted.rects)));
    let what = req.describe();
    let summary = summary_line(&plan, &what);
    let centre = bounds.map(|b| [b[0] + b[2] / 2.0, b[1] + b[3] / 2.0]);
    let message = args.message()?;
    let (committed, keyed) = ctx.engine.commit(ctx.caller, &project, &doc.id, expect, message.as_deref(), |scene| {
        let (now, keyed) = {
            let now_eval = evaluated(scene, frame);
            let now = Plan::resolve(scene, &now_eval, args)?;
            // From the scene before the ops: what `frame` shows now.
            let keyed = keying.then(|| KeyCel::plan(scene, &now_eval, &now, frame));
            (now, keyed)
        };
        plan.same_as(&now)?;
        let mut ops = plan.ops(scene, &tile_map)?;
        ops.extend(keyed.as_ref().and_then(|k| k.op.clone()));
        let inverse = apply_all(scene, &ops)?;
        // After the ops, so a new layer's parent chain is in place; at `frame`,
        // like the layer transform the bounds came from.
        let focus = centre.map(|c| frame_focus(&evaluated(scene, frame), &plan.id, c));
        let summary = match &keyed {
            // key only (nothing painted, no layer or cel made): not "painted nothing"
            Some(k) if k.op.is_some() && what.is_empty() && plan.create.is_none() && !plan.new_cel => {
                format!("{}: {}", plan.id, k.describe(plan.cel, frame))
            }
            Some(k) if k.op.is_some() => format!("{summary} · {}", k.describe(plan.cel, frame)),
            _ => summary.clone(),
        };
        Ok((Change::new(ops, inverse, summary).focus(focus).nodes(vec![plan.id.clone()]), keyed))
    })?;

    if !committed.noop {
        let mut cel = plan.old.clone();
        for (k, v) in &tile_map {
            match v {
                Some(h) => cel.tiles.insert(k.clone(), h.clone()),
                None => cel.tiles.remove(k),
            };
        }
        ctx.engine.paint.put(plan.key(&project.slug, &doc.id, &cel), Arc::new(work));
    }

    let mut warnings = plan.warnings.clone();
    warnings.extend(painted.warnings(&plan));
    warnings.extend(keyed.as_ref().and_then(|k| k.past_end(&doc.id, frame)));
    let text = result_text(&committed, &plan, &what, tile_map.len(), bounds, keyed.as_ref().map(|k| k.describe(plan.cel, frame)));
    let made = keyed.as_ref().is_some_and(|k| k.op.is_some());
    let data = json!({
        "rev": committed.rev,
        "layer": plan.id,
        "cel": plan.cel,
        "tiles_changed": tile_map.len(),
        "bounds": bounds,
        "created": plan.create.is_some(),
        "new_cel": plan.new_cel,
        "size": [plan.w, plan.h],
        "cached": cached,
        "keyed": made.then(|| json!({ "frame": frame, "cel": plan.cel })),
        "warnings": warnings,
    });
    Ok(ToolOutput::json(text, data).with_warnings(&warnings))
}

/// The scene with tracks applied at `frame` (borrowed when it has no tracks).
fn evaluated(scene: &Scene, frame: u32) -> Cow<'_, Scene> {
    if scene.tracks.is_empty() {
        Cow::Borrowed(scene)
    } else {
        Cow::Owned(anim::evaluate(scene, frame as f64))
    }
}

/// A new paint layer to insert before painting.
#[derive(Clone, Debug)]
struct NewLayer {
    nodes: Vec<Node>,
    parent: Option<String>,
    index: usize,
}

/// `key: true`: the op that shows the painted cel from `frame` on, like the
/// app's new-cel shortcut. A `cel` track gets a key at `frame` (plus a key at
/// 0 holding the drawing shown until now when its first key comes later);
/// without one, a shot keys {0: shown now, frame: cel} past frame 0, else
/// the layer's own `cel` is set. Nothing when the cel already shows there.
#[derive(Clone, Debug)]
struct KeyCel {
    op: Option<Op>,
    /// Keyed (not set): `Some(cel)` when a key at 0 holds the old drawing.
    hold: Option<u32>,
    /// A key (`Op::Track`), not the layer's own `cel`.
    track: bool,
    /// Shot length, for the past-the-end warning.
    duration: Option<u32>,
}

impl KeyCel {
    /// Plan against `scene` before this call's ops (`eval` = it at `frame`).
    fn plan(scene: &Scene, eval: &Scene, plan: &Plan, frame: u32) -> KeyCel {
        let duration = (scene.kind == SceneKind::Shot).then_some(scene.duration);
        let none = KeyCel { op: None, hold: None, track: false, duration };
        // A new layer shows cel 0 everywhere and has no track.
        let shown = match eval.nodes.get(&plan.id).map(|n| &n.kind) {
            Some(NodeKind::Paint { cel, .. }) => *cel,
            _ => 0,
        };
        if shown == plan.cel {
            return none;
        }
        let key = |frame: u32, cel: u32, ease| Key { frame, value: json!(cel), ease };
        let track = scene.track(&plan.id, "cel").filter(|t| !t.keys.is_empty());
        let (keys, hold) = match track {
            Some(t) => {
                let mut keys = t.keys.clone();
                // Before its first key a track holds that key's value.
                let first = keys.iter().map(|k| k.frame).min().unwrap_or(0);
                let hold = (frame > 0 && first > frame).then_some(shown);
                if let Some(s) = hold {
                    anim::upsert_key(&mut keys, key(0, s, Default::default()));
                }
                let ease = keys.iter().find(|k| k.frame == frame).map(|k| k.ease).unwrap_or_default();
                anim::upsert_key(&mut keys, key(frame, plan.cel, ease));
                (keys, hold)
            }
            None if frame > 0 && scene.kind == SceneKind::Shot => {
                (vec![key(0, shown, Default::default()), key(frame, plan.cel, Default::default())], Some(shown))
            }
            None => {
                let mut values = Map::new();
                values.insert("cel".into(), json!(plan.cel));
                return KeyCel { op: Some(Op::Set { id: plan.id.clone(), values }), ..none };
            }
        };
        KeyCel { op: Some(Op::Track { target: plan.id.clone(), prop: "cel".into(), keys }), hold, track: true, duration }
    }

    /// `keyed cel 3 at frame 4` / `set layer cel to 3` / `cel 3 already shown at frame 4`.
    fn describe(&self, cel: u32, frame: u32) -> String {
        match (&self.op, self.hold) {
            (None, _) => format!("cel {cel} already shown at frame {frame}"),
            (Some(_), _) if !self.track => format!("set layer cel to {cel}"),
            (Some(_), Some(s)) => format!("keyed cel {cel} at frame {frame} (frame 0 holds cel {s})"),
            (Some(_), None) => format!("keyed cel {cel} at frame {frame}"),
        }
    }

    /// A warning naming the call that lengthens shot `scene` when the key
    /// lands past its end.
    fn past_end(&self, scene: &str, frame: u32) -> Option<String> {
        match self.duration {
            Some(d) if self.track && frame >= d => Some(format!(
                "cel key at frame {frame} is past the end of the shot (frames 0-{}); lengthen it with scene {{\"action\":\"update\",\"id\":\"{scene}\",\"duration\":{}}}",
                d.saturating_sub(1),
                frame.saturating_add(1)
            )),
            _ => None,
        }
    }
}

/// Where one call paints: the layer, its cel and how scene px map onto it.
#[derive(Clone, Debug)]
struct Plan {
    id: String,
    w: u32,
    h: u32,
    cel: u32,
    create: Option<NewLayer>,
    new_cel: bool,
    /// The cel's tiles before the call (empty for a new layer or cel).
    old: Cel,
    /// Layer px → scene px.
    to_world: Affine,
    warnings: Vec<String>,
}

impl Plan {
    /// Resolve `layer` / `new_layer` / `cel` / `frame` against `scene`
    /// (`eval` = the scene evaluated at `frame`, for transforms and the shown cel).
    fn resolve(scene: &Scene, eval: &Scene, args: &Args) -> Result<Plan> {
        let layer = args.nonempty("layer")?;
        let new_layer = args.flag("new_layer", false)?;
        let mut warnings = Vec::new();
        let existing = match layer {
            Some(name) => match resolve(scene, name) {
                Ok(id) => {
                    if new_layer {
                        return Err(KaerError::invalid(format!("layer \"{name}\" already exists"))
                            .with_hint("drop new_layer to paint on it, or pass a new name")
                            .at("new_layer"));
                    }
                    Some(id)
                }
                Err(e) if e.code == ErrorCode::NotFound => {
                    // new_layer or a placement already says a new layer is meant
                    let placed = new_layer || ["parent", "above", "below"].iter().any(|k| args.has(k));
                    if !placed {
                        if let Some(s) = similar_paint_layer(scene, name) {
                            warnings.push(format!("created a new layer \"{name}\"; did you mean the existing \"{s}\"?"));
                        }
                    }
                    None
                }
                Err(e) => return Err(e.at("layer")),
            },
            None if new_layer => None,
            None => topmost_paint(scene),
        };
        match existing {
            Some(id) => Plan::existing(scene, eval, args, id, warnings),
            None => Plan::created(scene, eval, args, layer.unwrap_or(DEFAULT_LAYER), warnings),
        }
    }

    fn existing(scene: &Scene, eval: &Scene, args: &Args, id: String, mut warnings: Vec<String>) -> Result<Plan> {
        let node = &scene.nodes[&id];
        let NodeKind::Paint { w, h, cels, .. } = &node.kind else {
            return Err(KaerError::invalid(format!("\"{id}\" is a {}, not a paint layer", node.type_name()))
                .with_hint(match paint_layer_ids(scene) {
                    ids if ids.is_empty() => "pass a new name to create a paint layer".to_string(),
                    ids => format!("paint layers: {}; or pass a new name to create one", ids.join(", ")),
                })
                .at("layer"));
        };
        check_size(*w, *h).map_err(|e| e.at("layer"))?;
        for k in ["parent", "above", "below"] {
            if args.has(k) {
                warnings.push(format!("\"{k}\" only places new layers; ignored"));
            }
        }
        if !node.visible {
            warnings.push(format!("layer \"{id}\" is hidden"));
        }
        let shown = match eval.nodes.get(&id).map(|n| &n.kind) {
            Some(NodeKind::Paint { cel, .. }) => *cel,
            _ => 0,
        };
        let count = cels.len() as u32;
        let cel = match args.u32("cel")? {
            Some(c) if c > count => {
                let hint = if count == 0 {
                    "the layer has no cels yet: use cel 0".to_string()
                } else {
                    format!("layer \"{id}\" has cels 0–{}; cel {count} adds a new one", count - 1)
                };
                return Err(KaerError::not_found(format!("no cel {c} in layer \"{id}\"")).with_hint(hint).at("cel"));
            }
            Some(c) => c,
            None if shown < count => shown,
            None => 0,
        };
        let new_cel = cel == count;
        let old = cels.get(cel as usize).cloned().unwrap_or_else(|| Cel { id: String::new(), tiles: BTreeMap::new() });
        let to_world = world_transform(eval, &id);
        Ok(Plan { id, w: *w, h: *h, cel, create: None, new_cel, old, to_world, warnings })
    }

    fn created(scene: &Scene, eval: &Scene, args: &Args, name: &str, warnings: Vec<String>) -> Result<Plan> {
        if let Some(c) = args.u32("cel")? {
            if c > 0 {
                return Err(KaerError::invalid(format!("a new layer starts with one cel; got cel {c}"))
                    .with_hint("use cel 0 (or omit it)")
                    .at("cel"));
            }
        }
        let (parent, index) = placement(scene, args)?;
        let (nodes, _) = build_subtree(scene, &json!({ "type": "paint", "name": name }), parent.as_deref()).map_err(|e| e.at("layer"))?;
        let root = nodes.first().ok_or_else(|| KaerError::internal("paint layer was not built"))?;
        let NodeKind::Paint { w, h, cels, .. } = &root.kind else {
            return Err(KaerError::internal("built layer is not a paint node"));
        };
        check_size(*w, *h).map_err(|e| e.at("scene"))?;
        let old = cels.first().cloned().unwrap_or_else(|| Cel { id: "c1".into(), tiles: BTreeMap::new() });
        let to_world = match &parent {
            Some(p) => world_transform(eval, p),
            None => Affine::IDENTITY,
        };
        let (id, w, h) = (root.id.clone(), *w, *h);
        Ok(Plan { id, w, h, cel: 0, create: Some(NewLayer { nodes, parent, index }), new_cel: false, old, to_world, warnings })
    }

    /// Cache key of this layer's cel in state `cel`.
    fn key(&self, project: &str, scene: &str, cel: &Cel) -> LayerKey {
        LayerKey {
            project: project.to_string(),
            scene: scene.to_string(),
            node: self.id.clone(),
            cel: self.cel,
            w: self.w,
            h: self.h,
            tiles: tileset_hash(cel),
        }
    }

    /// `conflict` unless `now` (resolved again under the scene lock) paints the
    /// same pixels this plan painted on.
    fn same_as(&self, now: &Plan) -> Result<()> {
        let same = self.id == now.id
            && self.w == now.w
            && self.h == now.h
            && self.cel == now.cel
            && self.create.is_some() == now.create.is_some()
            && self.new_cel == now.new_cel
            && self.old.tiles == now.old.tiles
            && same_affine(&self.to_world, &now.to_world)
            && self.create.as_ref().map(|c| (&c.parent, c.index)) == now.create.as_ref().map(|c| (&c.parent, c.index));
        if same {
            Ok(())
        } else {
            Err(KaerError::conflict(format!("layer \"{}\" changed while this call was painting", self.id))
                .with_hint("someone else painted or edited it at the same time; call paint again"))
        }
    }

    /// Ops for this plan: insert the layer, add the cel, swap the tiles.
    fn ops(&self, scene: &Scene, tile_map: &BTreeMap<String, Option<AssetHash>>) -> Result<Vec<Op>> {
        let mut ops = Vec::new();
        if let Some(c) = &self.create {
            ops.push(Op::Insert { nodes: c.nodes.clone(), parent: c.parent.clone(), index: c.index, tracks: Vec::new() });
        }
        if self.new_cel {
            let cels = match scene.nodes.get(&self.id).map(|n| &n.kind) {
                Some(NodeKind::Paint { cels, .. }) => cels.clone(),
                _ => return Err(KaerError::conflict(format!("layer \"{}\" is gone", self.id)).with_hint("call paint again")),
            };
            let mut next = cels.clone();
            next.push(Cel { id: new_cel_id(&cels), tiles: BTreeMap::new() });
            let mut values = Map::new();
            values.insert("cels".into(), serde_json::to_value(&next)?);
            ops.push(Op::Set { id: self.id.clone(), values });
        }
        if !tile_map.is_empty() {
            ops.push(Op::Tiles { id: self.id.clone(), cel: self.cel, tiles: tile_map.clone() });
        }
        Ok(ops)
    }
}

/// Where a new layer goes: `above`/`below` a sibling (its parent wins), else
/// on top of `parent` (default: the top level).
fn placement(scene: &Scene, args: &Args) -> Result<(Option<String>, usize)> {
    for (key, offset) in [("above", 1usize), ("below", 0usize)] {
        if let Some(t) = args.nonempty(key)? {
            let id = resolve(scene, t).map_err(|e| e.at(key))?;
            let parent = scene.nodes[&id].parent.clone();
            let siblings = match &parent {
                Some(p) => &scene.nodes[p].children,
                None => &scene.roots,
            };
            let pos = siblings.iter().position(|s| *s == id).unwrap_or(siblings.len());
            return Ok((parent, pos + offset));
        }
    }
    let parent = resolve_parent(scene, args.nonempty("parent")?).map_err(|e| e.at("parent"))?;
    let index = match &parent {
        Some(p) => scene.nodes[p].children.len(),
        None => scene.roots.len(),
    };
    Ok((parent, index))
}

/// The topmost paint layer in draw order.
fn topmost_paint(scene: &Scene) -> Option<String> {
    fn walk(scene: &Scene, ids: &[String], found: &mut Option<String>) {
        for id in ids {
            if let Some(n) = scene.nodes.get(id) {
                if matches!(n.kind, NodeKind::Paint { .. }) {
                    *found = Some(id.clone());
                }
                walk(scene, &n.children, found);
            }
        }
    }
    let mut found = None;
    walk(scene, &scene.roots, &mut found);
    found
}

/// Ids of every paint layer, sorted.
fn paint_layer_ids(scene: &Scene) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for (id, n) in &scene.nodes {
        if matches!(n.kind, NodeKind::Paint { .. }) {
            ids.push(id.clone());
        }
    }
    ids.sort();
    ids
}

/// An existing paint layer whose id or name is close to `name`.
fn similar_paint_layer(scene: &Scene, name: &str) -> Option<String> {
    let mut cands: Vec<&str> = Vec::new();
    for (id, n) in &scene.nodes {
        if matches!(n.kind, NodeKind::Paint { .. }) {
            cands.push(id.as_str());
            cands.push(n.name.as_str());
        }
    }
    suggest(name, &cands).map(str::to_string)
}

/// `c2`, `c3`, … — the first unused cel id after the existing ones.
fn new_cel_id(cels: &[Cel]) -> String {
    let mut n = cels.len() + 1;
    loop {
        let id = format!("c{n}");
        if !cels.iter().any(|c| c.id == id) {
            return id;
        }
        n += 1;
    }
}

fn check_size(w: u32, h: u32) -> Result<()> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || (w as u64) * (h as u64) > MAX_PIXELS {
        return Err(KaerError::invalid(format!("paint layer size {w}×{h} is not paintable"))
            .with_hint(format!("each side must be 1–{MAX_SIDE} px and the area at most {} Mpx; resize it with edit", MAX_PIXELS / 1_048_576)));
    }
    Ok(())
}

/// The cel's decoded pixels (`None` for a new layer or cel) and whether they
/// came from the cache.
fn load_base(ctx: &Ctx, project: &ProjectState, plan: &Plan, key: &LayerKey) -> Result<(Option<Arc<LayerPixels>>, bool)> {
    if plan.create.is_some() || plan.new_cel || plan.old.tiles.is_empty() {
        return Ok((None, false));
    }
    if let Some(px) = ctx.engine.paint.get(key) {
        return Ok((Some(px), true));
    }
    let px = Arc::new(LayerPixels::load(plan.w, plan.h, &plan.old, &*project.assets).map_err(|e| e.at("layer"))?);
    ctx.engine.paint.put(key.clone(), px.clone());
    Ok((Some(px), false))
}

/// What the work items changed (layer px), and the items that missed.
#[derive(Default)]
struct Painted {
    rects: Vec<DirtyRect>,
    missed_strokes: Vec<usize>,
    missed_fills: Vec<usize>,
    missed_polygons: Vec<usize>,
}

impl Painted {
    fn warnings(&self, plan: &Plan) -> Vec<String> {
        let mut out = Vec::new();
        let size = format!("{}×{}", plan.w, plan.h);
        if !self.missed_strokes.is_empty() {
            out.push(format!("strokes {} missed the layer ({size} px); check the coordinates", list(&self.missed_strokes)));
        }
        if !self.missed_fills.is_empty() {
            out.push(format!("fills {} changed nothing (seed outside the layer or region already that colour)", list(&self.missed_fills)));
        }
        if !self.missed_polygons.is_empty() {
            out.push(format!("polygons {} changed nothing (off the layer ({size} px), no area or a clear colour)", list(&self.missed_polygons)));
        }
        out
    }
}

fn list(items: &[usize]) -> String {
    let shown: Vec<String> = items.iter().take(12).map(usize::to_string).collect();
    if items.len() > 12 {
        format!("{} … (+{})", shown.join(", "), items.len() - 12)
    } else {
        shown.join(", ")
    }
}

/// Scene px ↔ layer px.
struct Mapping {
    to_layer: Affine,
    /// Layer px per scene px (brush sizes).
    scale: f64,
}

impl Mapping {
    fn new(plan: &Plan) -> Result<Mapping> {
        let to_layer = plan.to_world.invert().ok_or_else(|| {
            KaerError::invalid(format!("layer \"{}\" is scaled to nothing", plan.id)).with_hint("set its scale back to 1 with edit").at("layer")
        })?;
        let scale = to_layer.scale_factor();
        Ok(Mapping { to_layer, scale })
    }

    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        self.to_layer.apply(x, y)
    }

    /// Scene-px rect → the layer-px pixel box around it.
    fn rect(&self, r: [f64; 4]) -> [i32; 4] {
        let b = self.to_layer.apply_rect(&kaer_core::geom::Rect::new(r[0], r[1], r[2], r[3]));
        let x0 = b.x.floor().clamp(-1e9, 1e9) as i32;
        let y0 = b.y.floor().clamp(-1e9, 1e9) as i32;
        let x1 = (b.x + b.w).ceil().clamp(-1e9, 1e9) as i32;
        let y1 = (b.y + b.h).ceil().clamp(-1e9, 1e9) as i32;
        [x0, y0, (x1 - x0).max(0), (y1 - y0).max(0)]
    }
}

/// Run the call's steps on `layer` in order (default clear → gradient → fills
/// → polygons → strokes, or the call's `order`).
fn apply(ctx: &Ctx, project: &ProjectState, eval: &Scene, plan: &Plan, req: &PaintRequest, layer: &mut LayerPixels) -> Result<Painted> {
    let map = Mapping::new(plan)?;
    let mut out = Painted::default();
    let total = req.steps.len().max(1) as f64;
    let mut merged: Option<RgbaImage> = None;
    let mut points: Vec<[f32; 3]> = Vec::new();
    for (n, step) in req.steps.iter().enumerate() {
        ctx.check_cancelled()?;
        let doing = match *step {
            Step::Clear => {
                match req.clear {
                    ClearReq::None => {}
                    ClearReq::All => out.rects.push(paint::clear(layer, None)),
                    ClearReq::Rect(r) => out.rects.push(paint::clear(layer, Some(map.rect(r)))),
                }
                "clearing"
            }
            Step::Gradient => {
                if let Some(g) = &req.gradient {
                    let rect = g.rect.map(|r| map.rect(r));
                    out.rects.push(paint::try_gradient(layer, &g.gradient, rect).map_err(|e| e.at("gradient"))?);
                }
                "painting the gradient"
            }
            Step::Fill(i) => {
                let f = &req.fills[i];
                let sample = if f.merged {
                    if merged.is_none() {
                        merged = Some(merged_sample(ctx, project, eval, plan).map_err(|e| e.at(format!("fills[{i}].sample")))?);
                    }
                    merged.as_ref()
                } else {
                    None
                };
                let (x, y) = map.point(f.x, f.y);
                let r = paint::flood_fill(layer, sample, px(x), px(y), f.color, f.tolerance, f.expand);
                if r.is_empty() {
                    out.missed_fills.push(i);
                } else {
                    out.rects.push(r);
                }
                "filling"
            }
            Step::Polygon(i) => {
                let g = &req.polygons[i];
                let pts: Vec<[f64; 2]> = g
                    .points
                    .iter()
                    .map(|p| {
                        let (x, y) = map.point(p[0], p[1]);
                        [x, y]
                    })
                    .collect();
                let feather = (g.feather * map.scale).min(paint::MAX_FEATHER as f64) as f32;
                let r = paint::fill_polygon(layer, &pts, g.color, g.opacity, feather);
                if r.is_empty() {
                    out.missed_polygons.push(i);
                } else {
                    out.rects.push(r);
                }
                "filling polygons"
            }
            Step::Stroke(i) => {
                let s = &req.strokes[i];
                points.clear();
                points.extend(s.points.iter().map(|p| {
                    let (x, y) = map.point(p[0], p[1]);
                    [x as f32, y as f32, p[2] as f32]
                }));
                let mut brush = s.brush.clone();
                brush.size = ((brush.size as f64) * map.scale).clamp(0.1, 4096.0) as f32;
                let r = paint::stroke(layer, &points, &brush);
                if r.is_empty() {
                    out.missed_strokes.push(i);
                } else {
                    out.rects.push(r);
                }
                "painting strokes"
            }
        };
        ctx.progress((n + 1) as f64 / total, doing);
    }
    Ok(out)
}

/// A pixel index from a layer-px coordinate (clamped far outside on junk).
fn px(v: f64) -> i32 {
    v.floor().clamp(-1e9, 1e9) as i32
}

/// The scene rendered without this layer, one pixel per layer pixel (the
/// region the layer covers), for `sample: "merged"` fills.
fn merged_sample(ctx: &Ctx, project: &ProjectState, eval: &Scene, plan: &Plan) -> Result<RgbaImage> {
    let m = plan.to_world;
    let axis_aligned = m.b.abs() < 1e-9 && m.c.abs() < 1e-9 && m.a > 0.0 && m.d > 0.0;
    if !axis_aligned || (m.a - m.d).abs() > 1e-6 * m.a.max(1.0) {
        return Err(KaerError::unsupported("merged fills need a layer that is not rotated, flipped or stretched")
            .with_hint("use sample: \"layer\", or reset the layer's rotate/scale with edit"));
    }
    let mut scene = eval.clone();
    if let Some(n) = scene.nodes.get_mut(&plan.id) {
        n.visible = false;
    }
    let region = [m.e, m.f, m.a * plan.w as f64, m.d * plan.h as f64];
    let opts = RenderOptions { width: Some(plan.w), region: Some(region), camera: false, ..RenderOptions::default() };
    let img = ctx.engine.renderer().render(&scene, &*project.assets, &opts)?;
    Ok(img)
}

/// Store encoded tiles in one batch; returns the tile changes for `Op::Tiles`
/// (tiles whose hash did not change are left out).
fn store_tiles(project: &ProjectState, old: &Cel, encoded: Vec<(String, Option<Vec<u8>>)>) -> Result<BTreeMap<String, Option<AssetHash>>> {
    let mut keys_some: Vec<String> = Vec::new();
    let mut bytes: Vec<Vec<u8>> = Vec::new();
    let mut out: BTreeMap<String, Option<AssetHash>> = BTreeMap::new();
    for (key, png) in encoded {
        match png {
            Some(b) => {
                keys_some.push(key);
                bytes.push(b);
            }
            None => {
                if old.tiles.contains_key(&key) {
                    out.insert(key, None);
                }
            }
        }
    }
    if !bytes.is_empty() {
        // one batch, no DB records, no fsync (kaer_store::AssetStore::put_many)
        let hashes = project.assets.put_many(&bytes)?;
        for (key, hash) in keys_some.into_iter().zip(hashes) {
            if old.tiles.get(&key) != Some(&hash) {
                out.insert(key, Some(hash));
            }
        }
    }
    Ok(out)
}

/// History line: "painted 3 strokes on paint".
fn summary_line(plan: &Plan, what: &str) -> String {
    let what = if what.is_empty() { "nothing".to_string() } else { what.to_string() };
    match &plan.create {
        Some(_) => format!("new paint layer {} · painted {what}", plan.id),
        None => format!("painted {what} on {}", plan.id),
    }
}

/// `rev 31 · painted 12 strokes, 1 fill on paint (cel 0) · 9 tiles · bounds [40,12 300×96]`
/// (with `key`: `… (new cel 3) · keyed cel 3 at frame 4 · …`).
fn result_text(c: &crate::commit::Committed, plan: &Plan, what: &str, tiles: usize, bounds: Option<[f64; 4]>, keyed: Option<String>) -> String {
    let mut parts = vec![rev_prefix(c)];
    if plan.create.is_some() {
        parts.push(format!("new paint layer {} ({}×{})", plan.id, plan.w, plan.h));
    }
    let cel = if plan.new_cel { format!("new cel {}", plan.cel) } else { format!("cel {}", plan.cel) };
    if !what.is_empty() {
        let verb = if tiles == 0 { "" } else { "painted " };
        parts.push(format!("{verb}{what} on {} ({cel})", plan.id));
    } else if plan.new_cel {
        parts.push(format!("added {cel} to {}", plan.id));
    }
    parts.extend(keyed);
    if tiles > 0 {
        parts.push(plural(tiles, "tile", "tiles"));
    } else if !what.is_empty() {
        parts.push("no pixels changed".to_string());
    }
    if let Some(b) = bounds {
        // the format read uses for node bounds
        parts.push(format!("bounds [{},{} {}×{}]", fmt_num(b[0]), fmt_num(b[1]), fmt_num(b[2]), fmt_num(b[3])));
    }
    parts.join(" · ")
}

/// Whether two layer → scene mappings agree (to ~1e-9), so pixels painted
/// with one land where the other puts them.
fn same_affine(p: &Affine, q: &Affine) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-9;
    close(p.a, q.a) && close(p.b, q.b) && close(p.c, q.c) && close(p.d, q.d) && close(p.e, q.e) && close(p.f, q.f)
}

/// Layer-px rect → scene-px `[x, y, w, h]` box, rounded to 0.1 px.
fn world_rect(to_world: &Affine, r: DirtyRect) -> [f64; 4] {
    let b = to_world.apply_rect(&kaer_core::geom::Rect::new(r.x as f64, r.y as f64, r.w as f64, r.h as f64));
    let round = |v: f64| (v * 10.0).round() / 10.0;
    [round(b.x), round(b.y), round(b.w), round(b.h)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cel_ids_skip_used_ones() {
        let cels = vec![Cel { id: "c1".into(), tiles: BTreeMap::new() }, Cel { id: "c3".into(), tiles: BTreeMap::new() }];
        assert_eq!(new_cel_id(&cels), "c4");
        assert_eq!(new_cel_id(&cels[..1]), "c2");
    }

    fn plan(to_world: Affine) -> Plan {
        Plan {
            id: "paint".into(),
            w: 64,
            h: 64,
            cel: 0,
            create: None,
            new_cel: false,
            old: Cel { id: "c1".into(), tiles: BTreeMap::new() },
            to_world,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn a_moved_layer_is_a_conflict() {
        let before = plan(Affine::translate(10.0, 20.0));
        assert!(before.same_as(&plan(Affine::translate(10.0, 20.0 + 1e-12))).is_ok());
        let moved = before.same_as(&plan(Affine::translate(12.0, 20.0))).unwrap_err();
        assert_eq!(moved.code, kaer_core::ErrorCode::Conflict);
        let scaled = plan(Affine::translate(10.0, 20.0).mul(&Affine::scale(2.0, 2.0)));
        assert!(before.same_as(&scaled).is_err());
    }

    #[test]
    fn rects_round_outward() {
        let plan_to_world = Affine::translate(10.0, 20.0);
        let map = Mapping { to_layer: plan_to_world.invert().unwrap(), scale: 1.0 };
        assert_eq!(map.rect([10.5, 20.5, 4.0, 4.0]), [0, 0, 5, 5]);
        assert_eq!(world_rect(&plan_to_world, DirtyRect::new(0, 0, 5, 5)), [10.0, 20.0, 5.0, 5.0]);
    }
}
