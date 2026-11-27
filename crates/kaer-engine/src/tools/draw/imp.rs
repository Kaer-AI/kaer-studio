//! The `draw` handler: SVG markup, ink strokes and generated shapes → node
//! JSON with explicit ids → `EditOp::Create` ops → one commit.
//!
//! Ids: a new group takes its id (from `name`) before its content does. Unnamed
//! ink strokes are `{group}-stroke-N`; other content derives its id from its name
//! with [`child_id`] (a sibling clash counts up, a clash elsewhere takes the
//! parent's id as prefix: a bubble's `body` in `bubble-2` is `bubble-2-body`).

use crate::args::Args;
use crate::commit::{nodes_focus, rev_prefix, stale_rev, Change, Committed};
use crate::engine::Ctx;
use crate::output::ToolOutput;
use crate::projects::ProjectState;
use crate::shapes::{self, InkStroke};
use crate::svg_import::{import_svg, set_asset, ImportOptions};
use kaer_core::edit::{apply_edits, build_subtree, EditOp};
use kaer_core::geom::{pivot_of, world_bounds, world_transform, Affine, Rect};
use kaer_core::ids::{child_id, slugify, valid_id};
use kaer_core::model::Scene;
use kaer_core::resolve::{resolve, resolve_parent};
use kaer_core::{ErrorCode, KaerError, Result};
use kaer_render::ink::{ink_path, InkOptions};
use serde_json::{json, Value};
use std::collections::HashMap;

const KEYS: &[&str] = &[
    "project",
    "scene",
    "expect_rev",
    "message",
    "parent",
    "group",
    "name",
    "index",
    "above",
    "below",
    "x",
    "y",
    "scale",
    "svg",
    "text_as_paths",
    "ink",
    "merge",
    "shapes",
];

/// Entries (ids, or `a-1 … a-9` runs) in the text line before "+N more".
const IDS_SHOWN: usize = 8;

/// `draw {…}` — see docs/TOOLS.md (draw).
pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(KEYS)?;
    let svg = args.str("svg")?.filter(|s| !s.trim().is_empty());
    let ink = args.array("ink")?.filter(|a| !a.is_empty());
    let shape_list = args.array("shapes")?.filter(|a| !a.is_empty());
    if svg.is_none() && ink.is_none() && shape_list.is_none() {
        return Err(KaerError::invalid("nothing to draw").with_hint("pass svg markup, ink strokes or shapes"));
    }
    let strokes = match ink {
        Some(list) => shapes::parse_ink(list)?,
        None => Vec::new(),
    };
    let shape_nodes = match shape_list {
        Some(list) => shapes::shape_nodes(list)?,
        None => Vec::new(),
    };
    let project = ctx.project(args)?;
    let (_slot, doc) = ctx.scene(&project, args)?;
    let expect = args.expect_rev()?;
    if let Some(e) = expect {
        if e != doc.rev {
            return Err(stale_rev(&doc.id, doc.rev, e));
        }
    }
    let dest = Dest::resolve(&doc, args)?;
    let mut warnings = dest.warnings.clone();
    if svg.is_none() && ["x", "y", "scale"].iter().any(|k| args.has(k)) {
        warnings.push("x, y and scale place svg only; ink and shapes use their own scene px".to_string());
    }
    let only_svg = svg.is_some() && strokes.is_empty() && shape_nodes.is_empty() && dest.into.is_none();
    let default_name = match (svg.is_some(), !shape_nodes.is_empty(), !strokes.is_empty()) {
        (false, false, true) => "ink",
        (false, true, false) => "shapes",
        _ => "drawing",
    };
    let mut ids = Ids::new(&doc);
    // The new group's id comes first, so its content never takes it.
    let new_group = (dest.into.is_none() && !only_svg).then(|| {
        let name = dest.name.clone().unwrap_or_else(|| default_name.to_string());
        let id = ids.fresh(&name, dest.container.as_deref());
        (id, name)
    });
    // Where the content goes (None: an svg-only import at the destination).
    let home = dest.into.clone().or_else(|| new_group.as_ref().map(|(id, _)| id.clone()));
    let svg_part = match svg {
        Some(markup) => {
            let mut reserved: Vec<String> = doc.nodes.keys().cloned().collect();
            reserved.extend(new_group.as_ref().map(|(id, _)| id.clone()));
            let part = import(ctx, &project, args, markup, &dest, only_svg, reserved, &mut warnings)?;
            ids.add_tree(&part.node, home.as_deref().or(dest.container.as_deref()));
            Some(part)
        }
        None => None,
    };
    let shape_roots = place_shapes(&doc, shape_nodes, &dest, home.as_deref(), &mut ids, &mut warnings)?;
    let merge = args.flag("merge", false)?;
    let ink_roots = ink_nodes(&strokes, &dest, merge, home.as_deref(), &mut ids, &mut warnings)?;
    let counts = Counts {
        svg_nodes: svg_part.as_ref().map(|s| s.nodes),
        images: svg_part.as_ref().map_or(0, |s| s.assets.len()),
        shapes: shape_roots.len(),
        ink: strokes.len(),
        ink_paths: ink_roots.len(),
    };
    let mut content: Vec<Value> = Vec::new();
    let mut assets: Vec<String> = Vec::new();
    if let Some(s) = svg_part {
        assets = s.assets;
        content.push(s.node);
    }
    content.extend(shape_roots);
    content.extend(ink_roots);
    if content.is_empty() {
        return Err(
            KaerError::invalid("nothing was drawn: every ink stroke was empty").with_hint("give each stroke at least one point inside the scene")
        );
    }
    let plan = Plan::build(&dest, content, new_group)?;
    let summary = counts.describe(&plan);
    let message = args.message()?;
    let (committed, bounds) = ctx.engine.commit(ctx.caller, &project, &doc.id, expect, message.as_deref(), |scene| {
        let outcome = apply_edits(scene, &plan.ops)?;
        warnings.extend(outcome.warnings.iter().cloned());
        let bounds = union_bounds(scene, &plan.roots);
        let focus = nodes_focus(scene, &plan.roots);
        let nodes = if plan.created_group { vec![plan.group.clone()] } else { plan.roots.clone() };
        Ok((Change::new(outcome.ops, outcome.inverse, summary.clone()).focus(focus).nodes(nodes), bounds))
    })?;
    let bounds = bounds.map(|b| rounded(&b));
    let text = result_text(&committed, &summary, &plan, bounds);
    let data = json!({
        "rev": committed.rev,
        "group": plan.group,
        "created_group": plan.created_group,
        "ids": plan.content_ids,
        "nodes": plan.node_count,
        "bounds": bounds,
        "assets": assets,
        "warnings": crate::output::condense_warnings(&warnings),
    });
    Ok(ToolOutput::json(text, data).with_warnings(&warnings))
}

// ───────────────────────────── destination ─────────────────────────────

/// Where the drawing goes.
#[derive(Clone, Debug)]
struct Dest {
    /// An existing group the content goes straight into (`group` names one).
    into: Option<String>,
    /// Name of the new group (when `into` is `None`).
    name: Option<String>,
    /// Parent of the new group.
    parent: Option<String>,
    index: Option<i64>,
    above: Option<String>,
    below: Option<String>,
    /// The group the new group (or an svg-only import) goes in, or `into`.
    container: Option<String>,
    /// Scene px → the local space the content lands in.
    to_local: Affine,
    /// The container is rotated, skewed or unevenly scaled.
    warped: bool,
    warnings: Vec<String>,
}

impl Dest {
    fn resolve(scene: &Scene, args: &Args) -> Result<Dest> {
        let mut warnings = Vec::new();
        let mut into = None;
        let mut name = args.nonempty("name")?.map(str::to_string);
        if let Some(g) = args.nonempty("group")? {
            match resolve(scene, g) {
                Ok(id) if scene.nodes[&id].is_group() => into = Some(id),
                Ok(id) => {
                    return Err(KaerError::invalid(format!("\"{g}\" is a {}, not a group", scene.nodes[&id].type_name()))
                        .with_hint("pass a group to draw into, or a new name to create one")
                        .at("group"))
                }
                Err(e) if e.code == ErrorCode::NotFound => {
                    if name.is_some() {
                        warnings.push("\"name\" is ignored when \"group\" names the group to create".to_string());
                    }
                    name = Some(g.to_string());
                }
                Err(e) => return Err(e.at("group")),
            }
        }
        if into.is_some() && name.is_some() {
            warnings.push("\"name\" is ignored when drawing into an existing group".to_string());
            name = None;
        }
        let above = args.nonempty("above")?.map(str::to_string);
        let below = args.nonempty("below")?.map(str::to_string);
        let index = args.i64("index")?;
        let mut parent = resolve_parent(scene, args.nonempty("parent")?).map_err(|e| e.at("parent"))?;
        if into.is_some() && parent.is_some() {
            warnings.push("\"parent\" is ignored when drawing into an existing group".to_string());
            parent = None;
        }
        // The space content lands in: the existing group, a sibling's parent, or the parent.
        let container = match (&into, above.as_deref().or(below.as_deref())) {
            (Some(g), _) => Some(g.clone()),
            (None, Some(sib)) => {
                let key = if above.is_some() { "above" } else { "below" };
                let id = resolve(scene, sib).map_err(|e| e.at(key))?;
                scene.nodes[&id].parent.clone()
            }
            (None, None) => parent.clone(),
        };
        let to_world = container.as_deref().map_or(Affine::IDENTITY, |c| world_transform(scene, c));
        let to_local = to_world.invert().ok_or_else(|| {
            KaerError::invalid(format!("\"{}\" is scaled to nothing", container.as_deref().unwrap_or("parent")))
                .with_hint("set its scale back to 1 with edit, or draw elsewhere")
        })?;
        // a == d < 0 is a half turn: rotated, so placed by position only
        let warped = to_world.b.abs() > 1e-9 || to_world.c.abs() > 1e-9 || (to_world.a - to_world.d).abs() > 1e-9 || to_world.a < 0.0;
        Ok(Dest { into, name, parent, index, above, below, container, to_local, warped, warnings })
    }

    /// Scene px → local px of the container.
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        self.to_local.apply(x, y)
    }

    /// Local px per scene px.
    fn scale(&self) -> f64 {
        self.to_local.scale_factor()
    }
}

// ───────────────────────────── ids ─────────────────────────────

/// Ids already used in the scene or handed out in this call, each with the
/// parent it is under (None = top level), for [`child_id`].
struct Ids {
    taken: HashMap<String, Option<String>>,
    /// Next stroke number per group (`{group}-stroke-N`).
    strokes: HashMap<String, u64>,
}

impl Ids {
    fn new(scene: &Scene) -> Ids {
        Ids { taken: scene.nodes.iter().map(|(id, n)| (id.clone(), n.parent.clone())).collect(), strokes: HashMap::new() }
    }

    fn take(&mut self, id: &str, parent: Option<&str>) -> bool {
        if self.taken.contains_key(id) {
            return false;
        }
        self.taken.insert(id.to_string(), parent.map(str::to_string));
        true
    }

    /// Record a subtree that already has its ids (an svg import) under `parent`.
    fn add_tree(&mut self, node: &Value, parent: Option<&str>) {
        let Some(id) = node.get("id").and_then(Value::as_str) else { return };
        self.take(id, parent);
        for k in node.get("children").and_then(Value::as_array).into_iter().flatten() {
            self.add_tree(k, Some(id));
        }
    }

    /// A fresh readable id from `name` for a node going under `parent`.
    fn fresh(&mut self, name: &str, parent: Option<&str>) -> String {
        let base = slugify(name);
        let taken = &self.taken;
        let id = child_id(&base, parent, |c| taken.contains_key(c), |c| taken.get(c).is_some_and(|p| p.as_deref() == parent));
        self.take(&id, parent);
        id
    }

    /// `{group}-stroke-N` for an unnamed ink stroke: one past the highest N in use
    /// (`stroke`, `stroke-2`… when there is no group or the id would be too long).
    fn stroke(&mut self, group: Option<&str>) -> String {
        if let Some(g) = group {
            let prefix = format!("{g}-stroke-");
            let taken = &mut self.taken;
            let next = self.strokes.entry(g.to_string()).or_insert_with(|| {
                taken.keys().filter_map(|k| k.strip_prefix(&prefix)?.parse::<u64>().ok()).max().unwrap_or(0) + 1
            });
            loop {
                let id = format!("{prefix}{next}");
                *next += 1;
                if id.len() > 64 {
                    break;
                }
                if !taken.contains_key(&id) {
                    taken.insert(id.clone(), Some(g.to_string()));
                    return id;
                }
            }
        }
        self.fresh("stroke", group)
    }

    /// Give `node` (going under `parent`) and its descendants explicit ids;
    /// explicit ones must be free.
    fn assign(&mut self, node: &mut Value, parent: Option<&str>) -> Result<()> {
        let Some(obj) = node.as_object_mut() else { return Ok(()) };
        let id = match obj.get("id") {
            Some(Value::String(id)) => {
                if !valid_id(id) {
                    return Err(KaerError::invalid(format!("invalid id \"{id}\"")).with_hint("1–64 chars of A-Z a-z 0-9 _ -").at("id"));
                }
                let id = id.clone();
                if !self.take(&id, parent) {
                    return Err(KaerError::conflict(format!("id \"{id}\" is already used")).with_hint("pick another id or leave it out").at("id"));
                }
                id
            }
            _ => {
                let name = obj.get("name").and_then(Value::as_str).or_else(|| obj.get("type").and_then(Value::as_str)).unwrap_or("node").to_string();
                let id = self.fresh(&name, parent);
                obj.insert("id".into(), json!(id));
                id
            }
        };
        if let Some(Value::Array(kids)) = obj.get_mut("children") {
            for (i, k) in kids.iter_mut().enumerate() {
                self.assign(k, Some(id.as_str())).map_err(|e| e.at(format!("children[{i}]")))?;
            }
        }
        Ok(())
    }
}

fn count_nodes(node: &Value) -> usize {
    1 + node.get("children").and_then(Value::as_array).map_or(0, |kids| kids.iter().map(count_nodes).sum())
}

fn node_id(node: &Value) -> String {
    node.get("id").and_then(Value::as_str).unwrap_or_default().to_string()
}

// ───────────────────────────── svg ─────────────────────────────

struct SvgPart {
    node: Value,
    nodes: usize,
    assets: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn import(
    ctx: &Ctx,
    project: &ProjectState,
    args: &Args,
    markup: &str,
    dest: &Dest,
    only_svg: bool,
    reserved_ids: Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<SvgPart> {
    let scale = args.f64("scale")?.unwrap_or(1.0);
    if scale <= 0.0 {
        return Err(KaerError::invalid(format!("\"scale\" must be > 0, got {scale}")).at("scale"));
    }
    let (x, y) = dest.point(args.f64("x")?.unwrap_or(0.0), args.f64("y")?.unwrap_or(0.0));
    if dest.warped {
        warnings.push("the svg is placed by position only: its group is rotated or stretched".to_string());
    }
    let wants_paths = args.flag("text_as_paths", false)?;
    // Only text needs fonts: the renderer's database, loaded once per process
    // (markup without text never waits for it).
    let fontdb = markup.contains("<text").then(|| ctx.engine.renderer()).filter(|r| r.font_count() > 0).map(|r| r.fontdb());
    if wants_paths && fontdb.is_none() {
        warnings.push("text_as_paths needs system fonts; text stays editable text nodes".to_string());
    }
    let opts = ImportOptions {
        name: if only_svg { dest.name.clone() } else { None },
        x,
        y,
        scale: scale * dest.scale(),
        reserved_ids,
        text_as_paths: wants_paths && fontdb.is_some(),
        fontdb,
    };
    // import errors are already located (at svg / scale)
    let mut imported = import_svg(markup, &opts)?;
    warnings.extend(imported.warnings.iter().map(|w| format!("svg: {w}")));
    let group_name = imported.node.get("name").and_then(Value::as_str).unwrap_or("svg").to_string();
    let mut assets = Vec::with_capacity(imported.images.len());
    for img in &imported.images {
        let name = format!("{group_name}-{}", img.node_id);
        let meta = project.store.import_bytes(&img.data, &name, Some(&img.mime), Some("svg")).map_err(|e| e.at("svg"))?;
        set_asset(&mut imported.node, &img.node_id, &meta.hash);
        assets.push(meta.hash);
    }
    Ok(SvgPart { node: imported.node, nodes: imported.nodes, assets })
}

// ───────────────────────────── shapes & ink ─────────────────────────────

fn place_shapes(scene: &Scene, nodes: Vec<Value>, dest: &Dest, home: Option<&str>, ids: &mut Ids, warnings: &mut Vec<String>) -> Result<Vec<Value>> {
    if dest.warped && !nodes.is_empty() {
        warnings.push("shapes are placed by position only: their group is rotated or stretched".to_string());
    }
    // a uniformly scaled container: scale each shape by k so its size stays in scene px
    let k = dest.scale();
    let rescale = !dest.warped && (k - 1.0).abs() > 1e-9;
    let mut out = Vec::with_capacity(nodes.len());
    for (i, mut node) in nodes.into_iter().enumerate() {
        let at = || format!("shapes[{i}]");
        let fit = if rescale { Some(local_fit(scene, &node, k).map_err(|e| e.at(at()))?) } else { None };
        if let Some(obj) = node.as_object_mut() {
            let x = obj.get("x").and_then(Value::as_f64).unwrap_or(0.0);
            let y = obj.get("y").and_then(Value::as_f64).unwrap_or(0.0);
            let (mut lx, mut ly) = dest.point(x, y);
            if let Some(fit) = &fit {
                // keep the pivot's image fixed: x' = lx + (k - 1) · pivot
                lx += (k - 1.0) * fit.pivot[0];
                ly += (k - 1.0) * fit.pivot[1];
                obj.remove("scale");
                obj.insert("scale_x".into(), json!(fit.scale[0]));
                obj.insert("scale_y".into(), json!(fit.scale[1]));
            }
            if (lx - x).abs() > 1e-9 || (ly - y).abs() > 1e-9 {
                obj.insert("x".into(), json!(round3(lx)));
                obj.insert("y".into(), json!(round3(ly)));
            }
        }
        ids.assign(&mut node, home).map_err(|e| e.at(at()))?;
        out.push(node);
    }
    Ok(out)
}

/// How a shape is refitted into a container with uniform scale `1/k`.
struct Fit {
    /// The node's rotation/scale origin in its local space.
    pivot: [f64; 2],
    /// The node's own scale times `k`.
    scale: [f64; 2],
}

/// The pivot (explicit, or the default the edit layer would give it) and the
/// node's scale multiplied by `k`, read from a scratch build of the node.
fn local_fit(scene: &Scene, node: &Value, k: f64) -> Result<Fit> {
    let (built, _) = build_subtree(scene, node, None)?;
    let root = built.first().ok_or_else(|| KaerError::invalid("the shape built no nodes"))?;
    Ok(Fit { pivot: pivot_of(root), scale: [root.scale_x * k, root.scale_y * k] })
}

/// Outline each stroke (in the container's space) into a path node; with
/// `merge`, strokes with the same colour and props share one path. Strokes
/// without an id or name get `{home}-stroke-N`.
fn ink_nodes(strokes: &[InkStroke], dest: &Dest, merge: bool, home: Option<&str>, ids: &mut Ids, warnings: &mut Vec<String>) -> Result<Vec<Value>> {
    let k = dest.scale();
    let mut out: Vec<Value> = Vec::new();
    // merge key → index into `out`
    let mut groups: Vec<(String, usize)> = Vec::new();
    for (i, s) in strokes.iter().enumerate() {
        let points: Vec<[f64; 3]> = s
            .points
            .iter()
            .map(|p| {
                let (x, y) = dest.point(p[0], p[1]);
                [x, y, p[2]]
            })
            .collect();
        let opts = InkOptions {
            size: s.size * k,
            thinning: s.thinning,
            smoothing: s.smoothing,
            streamline: s.streamline,
            taper_start: s.taper_start * k,
            taper_end: s.taper_end * k,
            simulate_pressure: s.simulate_pressure,
        };
        let d = ink_path(&points, &opts);
        if d.is_empty() {
            warnings.push(format!("ink[{i}]: the stroke has no outline; skipped"));
            continue;
        }
        if merge && !s.props.contains_key("id") {
            let key = format!("{}|{}", s.color, Value::Object(s.props.clone()));
            if let Some((_, at)) = groups.iter().find(|(g, _)| *g == key) {
                let node = &mut out[*at];
                let joined = format!("{} {d}", node.get("d").and_then(Value::as_str).unwrap_or_default());
                node["d"] = json!(joined);
                continue;
            }
            groups.push((key, out.len()));
        }
        let mut node = s.node(&d);
        if s.props.contains_key("id") || s.props.contains_key("name") {
            ids.assign(&mut node, home).map_err(|e| e.at(format!("ink[{i}]")))?;
        } else {
            node["id"] = json!(ids.stroke(home));
        }
        out.push(node);
    }
    Ok(out)
}

// ───────────────────────────── plan ─────────────────────────────

/// The edit ops for one call and what they create.
struct Plan {
    ops: Vec<EditOp>,
    /// Ids of the inserted roots (the new group, or the content put into `into`).
    roots: Vec<String>,
    /// The group the content is in.
    group: String,
    created_group: bool,
    /// Ids of the content items (children of the new group, or the roots).
    content_ids: Vec<String>,
    node_count: usize,
}

impl Plan {
    /// `new_group`: the (id, name) claimed for the group to create; None when the
    /// content goes into `dest.into` or is a lone svg import (its own group).
    fn build(dest: &Dest, content: Vec<Value>, new_group: Option<(String, String)>) -> Result<Plan> {
        let content_ids: Vec<String> = content.iter().map(node_id).collect();
        let node_count: usize = content.iter().map(count_nodes).sum();
        if let Some(into) = &dest.into {
            let mut ops = Vec::with_capacity(content.len());
            let mut prev: Option<String> = None;
            for node in content {
                let id = node_id(&node);
                let (index, above, below) = match &prev {
                    None => (dest.index, dest.above.clone(), dest.below.clone()),
                    Some(p) => (None, Some(p.clone()), None),
                };
                ops.push(EditOp::Create { node, parent: Some(into.clone()), index, above, below });
                prev = Some(id);
            }
            return Ok(Plan { ops, roots: content_ids.clone(), group: into.clone(), created_group: false, content_ids, node_count });
        }
        let only_svg = new_group.is_none();
        let root = match new_group {
            Some((id, name)) => json!({ "type": "group", "id": id, "name": name, "children": content }),
            None => content.into_iter().next().ok_or_else(|| KaerError::internal("svg import produced no node"))?,
        };
        let group = node_id(&root);
        let count = if only_svg { node_count } else { node_count + 1 };
        let op = EditOp::Create { node: root, parent: dest.parent.clone(), index: dest.index, above: dest.above.clone(), below: dest.below.clone() };
        let content_ids = if only_svg { vec![group.clone()] } else { content_ids };
        Ok(Plan { ops: vec![op], roots: vec![group.clone()], group, created_group: true, content_ids, node_count: count })
    }
}

// ───────────────────────────── text ─────────────────────────────

struct Counts {
    svg_nodes: Option<usize>,
    images: usize,
    shapes: usize,
    ink: usize,
    ink_paths: usize,
}

impl Counts {
    /// History line: "drew 3 ink strokes into hana-lines".
    fn describe(&self, plan: &Plan) -> String {
        if let (Some(n), 0, 0) = (self.svg_nodes, self.shapes, self.ink) {
            if plan.created_group {
                let images = if self.images > 0 { format!(", {}", plural(self.images, "image asset", "image assets")) } else { String::new() };
                return format!("imported svg as {} ({}{images})", plan.group, plural(n, "node", "nodes"));
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(n) = self.svg_nodes {
            parts.push(format!("svg ({})", plural(n, "node", "nodes")));
        }
        if self.shapes > 0 {
            parts.push(plural(self.shapes, "shape", "shapes"));
        }
        if self.ink > 0 {
            let mut s = plural(self.ink, "ink stroke", "ink strokes");
            if self.ink_paths != self.ink {
                s.push_str(&format!(" as {}", plural(self.ink_paths, "path", "paths")));
            }
            parts.push(s);
        }
        let new = if plan.created_group { "new group " } else { "" };
        format!("drew {} into {new}{}", parts.join(", "), plan.group)
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// `rev 12 · drew 3 ink strokes into new group hana-lines (ids hana-lines-stroke-1 … hana-lines-stroke-3) · bounds [x,y,w,h]`.
fn result_text(c: &Committed, summary: &str, plan: &Plan, bounds: Option<[f64; 4]>) -> String {
    let mut line = format!("{} · {summary}", rev_prefix(c));
    let listed: Vec<&str> = plan.content_ids.iter().map(String::as_str).filter(|id| *id != plan.group).collect();
    if !listed.is_empty() {
        line.push_str(&format!(" (ids {})", id_list(&listed)));
    }
    if let Some(b) = bounds {
        line.push_str(&format!(" · bounds [{},{},{},{}]", b[0], b[1], b[2], b[3]));
    }
    line
}

/// Ids for the text line, runs of 3+ numbered ids (`a-1`, `a-2`, `a-3`) as
/// `a-1 … a-3`; after [`IDS_SHOWN`] entries the rest is "+N more".
fn id_list(ids: &[&str]) -> String {
    crate::output::id_runs(ids, IDS_SHOWN)
}

/// Union of the world bounds of `ids`.
fn union_bounds(scene: &Scene, ids: &[String]) -> Option<Rect> {
    ids.iter().filter_map(|id| world_bounds(scene, id)).reduce(|a, b| a.union(&b))
}

fn rounded(r: &Rect) -> [f64; 4] {
    let round = |v: f64| (v * 10.0).round() / 10.0;
    [round(r.x), round(r.y), round(r.w), round(r.h)]
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_explicit_and_unique() {
        let mut scene = Scene::new("s", "s", kaer_core::SceneKind::Still, 100, 100, 24);
        scene.nodes.insert("ink".into(), kaer_core::Node::group("ink", "ink"));
        let mut ids = Ids::new(&scene);
        let mut node = json!({"type": "group", "name": "bubble", "children": [{"type": "path", "name": "ink"}, {"type": "text"}, {"type": "text"}]});
        ids.assign(&mut node, None).unwrap();
        assert_eq!(node["id"], json!("bubble"));
        // "ink" is taken elsewhere: prefixed with the parent, never a sibling-style number
        assert_eq!(node["children"][0]["id"], json!("bubble-ink"));
        assert_eq!(node["children"][1]["id"], json!("text"));
        assert_eq!(node["children"][2]["id"], json!("text-2"));
        let mut dup = json!({"type": "path", "id": "bubble"});
        let e = ids.assign(&mut dup, None).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("id"));
        assert_eq!(count_nodes(&node), 4);
        assert_eq!([ids.stroke(Some("bubble")), ids.stroke(Some("bubble"))], ["bubble-stroke-1".to_string(), "bubble-stroke-2".to_string()]);
        assert_eq!(ids.stroke(None), "stroke");
    }

    #[test]
    fn id_runs_are_listed_as_ranges() {
        assert_eq!(id_list(&["a-1", "a-2", "a-3", "b", "c-2", "c-3"]), "a-1 … a-3, b, c-2, c-3");
        assert_eq!(id_list(&["x-9", "x-10", "x-11", "x-13"]), "x-9 … x-11, x-13");
        let many: Vec<String> = (0..10).map(|i| format!("n{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(id_list(&many), "n0, n1, n2, n3, n4, n5, n6, n7 +2 more");
    }
}
