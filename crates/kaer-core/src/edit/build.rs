//! Node construction from agent JSON ([`super::build_subtree`]) and deep copies
//! of existing subtrees ([`super::clone_subtree`], `duplicate`).

use crate::error::{KaerError, Result};
use crate::geom;
use crate::ids;
use crate::model::{Cel, Node, NodeId, NodeKind, Scene, SceneKind, Track, CAMERA_TARGET};
use crate::props;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

/// Hands out node ids that are unique in a scene and within one batch of new nodes.
pub(crate) struct IdPool<'a> {
    scene: &'a Scene,
    taken: HashSet<String>,
    /// Parent of each node built in this batch (`None`: top level).
    parents: HashMap<String, Option<NodeId>>,
}

impl<'a> IdPool<'a> {
    /// A pool that avoids every id already in `scene`.
    pub(crate) fn new(scene: &'a Scene) -> Self {
        IdPool { scene, taken: HashSet::new(), parents: HashMap::new() }
    }

    fn is_free(&self, id: &str) -> bool {
        id != CAMERA_TARGET && !self.scene.nodes.contains_key(id) && !self.taken.contains(id)
    }

    /// True when the node holding `id` (in the scene or this batch) sits under `parent`.
    fn held_under(&self, id: &str, parent: Option<&str>) -> bool {
        match self.scene.nodes.get(id) {
            Some(n) => n.parent.as_deref() == parent,
            None => self.parents.get(id).is_some_and(|p| p.as_deref() == parent),
        }
    }

    /// Validate and reserve a caller-chosen id. Errors are located at `id`.
    pub(crate) fn claim_given(&mut self, id: &str) -> Result<NodeId> {
        if !ids::valid_id(id) {
            return Err(KaerError::invalid(format!("\"{id}\" is not a valid id"))
                .with_hint("ids are 1-64 letters, digits, - or _ (not \"camera\"); or omit id to derive one from name")
                .at("id"));
        }
        if !self.is_free(id) {
            let alt = ids::unique_id(id, |c| !self.is_free(c));
            return Err(KaerError::conflict(format!("id \"{id}\" is already used"))
                .with_hint(format!("pick another id such as \"{alt}\", or omit id to derive one from name"))
                .at("id"));
        }
        self.taken.insert(id.to_string());
        Ok(id.to_string())
    }

    /// Reserve an id derived from a name (or a type) for a node going under
    /// `parent`, by [`ids::child_id`]: the slug; on a clash with a sibling (or at
    /// the top level) `-2`, `-3`…; on a clash elsewhere `{parent}-{slug}`.
    pub(crate) fn claim_derived_under(&mut self, base: &str, parent: Option<&str>) -> NodeId {
        let slug = ids::slugify(base);
        let id = ids::child_id(&slug, parent, |c| !self.is_free(c), |c| self.held_under(c, parent));
        self.taken.insert(id.clone());
        self.parents.insert(id.clone(), parent.map(str::to_string));
        id
    }

    /// Reserve an id for a copy of `orig`: `orig` itself when free, else `stem-2`, `stem-3`…
    /// where `stem` is `orig` without a trailing `-<number>` (`tree-1` → `tree-2`).
    pub(crate) fn claim_copy(&mut self, orig: &str) -> NodeId {
        let id = if self.is_free(orig) {
            orig.to_string()
        } else {
            let stem = copy_stem(orig);
            let mut i = 2u64;
            loop {
                let cand = format!("{stem}-{i}");
                if self.is_free(&cand) {
                    break cand;
                }
                i += 1;
            }
        };
        self.taken.insert(id.clone());
        id
    }
}

fn copy_stem(id: &str) -> &str {
    match id.rsplit_once('-') {
        Some((stem, n)) if !stem.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => stem,
        _ => id,
    }
}

// ───────────────────────────── build ─────────────────────────────

/// Mutable state while building one subtree.
struct Builder<'s, 'p, 'a> {
    scene: &'s Scene,
    pool: &'p mut IdPool<'a>,
    /// Scratch scene holding the new nodes in pre-order (for group pivots).
    tmp: Scene,
    warnings: Vec<String>,
}

/// Build nodes from one agent node object (possibly with nested `children`).
/// Returns the nodes root-first in pre-order plus warnings.
pub(crate) fn build(scene: &Scene, json: &Value, parent: Option<&str>, pool: &mut IdPool<'_>) -> Result<(Vec<Node>, Vec<String>)> {
    let tmp = Scene::new(String::new(), String::new(), SceneKind::Still, scene.width, scene.height, scene.fps);
    let mut b = Builder { scene, pool, tmp, warnings: Vec::new() };
    let root = build_node(&mut b, json, parent)?;
    set_group_pivots(&mut b.tmp, &root);
    let nodes: Vec<Node> = b.tmp.nodes.into_values().collect();
    Ok((nodes, b.warnings))
}

fn build_node(b: &mut Builder<'_, '_, '_>, json: &Value, parent: Option<&str>) -> Result<NodeId> {
    let obj = json.as_object().ok_or_else(|| {
        KaerError::invalid(format!("a node must be a JSON object, got {}", short(json))).with_hint(r##"e.g. {"type":"rect","w":200,"h":100,"fill":"#f80"}"##)
    })?;
    let ty = node_type(obj)?;
    let name = node_name(obj)?;
    let id = match obj.get("id") {
        None | Some(Value::Null) => b.pool.claim_derived_under(name.as_deref().unwrap_or(ty), parent),
        Some(Value::String(s)) => b.pool.claim_given(s)?,
        Some(other) => return Err(KaerError::invalid(format!("\"id\" must be a string, got {}", short(other))).at("id")),
    };
    b.pool.parents.insert(id.clone(), parent.map(str::to_string));
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    out.insert("name".into(), json!(name.unwrap_or_else(|| id.clone())));
    out.insert("type".into(), json!(ty));
    for (k, v) in obj {
        match k.as_str() {
            "id" | "type" | "name" | "children" => {}
            "parent" => {
                return Err(KaerError::invalid("\"parent\" is not a node prop")
                    .with_hint("use the op's \"parent\" field, or nest the node in a group's \"children\"")
                    .at("parent"))
            }
            _ => put_prop(&mut out, ty, k, v).map_err(|e| if e.at.is_none() { e.at(k.as_str()) } else { e })?,
        }
    }
    apply_defaults(b.scene, ty, &id, &mut out, &mut b.warnings)?;
    let mut node: Node =
        serde_json::from_value(Value::Object(out)).map_err(|e| KaerError::invalid(format!("bad {ty} node: {e}")).with_hint(example(ty)))?;
    node.parent = parent.map(str::to_string);
    b.tmp.nodes.insert(id.clone(), node);
    let kids = children_of_json(obj, ty)?;
    if !kids.is_empty() {
        let mut child_ids = Vec::with_capacity(kids.len());
        for (i, c) in kids.iter().enumerate() {
            child_ids.push(build_node(b, c, Some(&id)).map_err(|e| e.at(format!("children[{i}]")))?);
        }
        if let Some(n) = b.tmp.nodes.get_mut(&id) {
            n.children = child_ids;
        }
    }
    Ok(id)
}

fn node_type(obj: &Map<String, Value>) -> Result<&str> {
    match obj.get("type") {
        Some(Value::String(t)) => {
            props::check_type(t).map_err(|e| e.at("type"))?;
            Ok(t.as_str())
        }
        Some(other) => Err(KaerError::invalid(format!("\"type\" must be a string, got {}", short(other))).at("type")),
        None => Err(KaerError::invalid("a node needs a \"type\"").with_hint(format!("one of: {}", NodeKind::TYPES.join(", "))).at("type")),
    }
}

fn node_name(obj: &Map<String, Value>) -> Result<Option<String>> {
    match obj.get("name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(Value::Number(n)) => Ok(Some(n.to_string())),
        Some(other) => Err(KaerError::invalid(format!("\"name\" must be a string, got {}", short(other))).at("name")),
    }
}

fn children_of_json<'v>(obj: &'v Map<String, Value>, ty: &str) -> Result<&'v [Value]> {
    let kids: &[Value] = match obj.get("children") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a.as_slice(),
        Some(other) => {
            return Err(KaerError::invalid(format!("\"children\" must be an array of node objects, got {}", short(other))).at("children"))
        }
    };
    if !kids.is_empty() && ty != "group" {
        return Err(KaerError::invalid(format!("{ty} nodes cannot have children"))
            .with_hint(r#"wrap them in a group: {"type":"group","children":[…]}"#)
            .at("children"));
    }
    Ok(kids)
}

/// Validate one prop and write it into the node object being built.
fn put_prop(out: &mut Map<String, Value>, ty: &str, key: &str, v: &Value) -> Result<()> {
    if let Some(field) = key.strip_prefix("meta.") {
        if field.is_empty() {
            return Err(KaerError::invalid("\"meta.\" needs a field name"));
        }
        with_meta(out, |m| {
            m.insert(field.to_string(), v.clone());
        });
        return Ok(());
    }
    let spec = props::node_spec(ty, key)?;
    let val = props::check_value(spec, v)?;
    match key {
        "scale" => {
            out.insert("scale_x".into(), val.clone());
            out.insert("scale_y".into(), val);
        }
        "pivot" | "parallax" | "switch" | "shadow" | "reveal" if val.is_null() => {
            out.remove(key);
        }
        "meta" => match val {
            Value::Object(m) => with_meta(out, |meta| meta.extend(m)),
            _ => return Err(KaerError::invalid("\"meta\" must be an object").with_hint(r#"e.g. {"role":"mouth"}"#)),
        },
        "cels" => {
            serde_json::from_value::<Vec<Cel>>(val.clone())
                .map_err(|e| KaerError::invalid(format!("bad cels: {e}")).with_hint(r#"[{"id":"c1"}]; usually leave cels to the paint tool"#))?;
            out.insert(key.into(), val);
        }
        "w" | "h" if ty == "paint" => {
            let n = val.as_f64().unwrap_or(0.0);
            if n < 1.0 {
                return Err(KaerError::invalid(format!("paint layer \"{key}\" must be at least 1 px")));
            }
            out.insert(key.into(), json!(n.round() as u64));
        }
        "stroke.dash" => {
            let ok = val.as_array().is_some_and(|a| a.iter().all(|x| x.as_f64().is_some_and(|f| f.is_finite() && f >= 0.0)));
            if !ok {
                return Err(KaerError::invalid("\"stroke.dash\" expects an array of lengths ≥ 0").with_hint("e.g. [8, 4]"));
            }
            nested(out, "stroke", "dash", val);
        }
        _ => match key.split_once('.') {
            Some((outer, inner)) => nested(out, outer, inner, val),
            None => {
                out.insert(key.to_string(), val);
            }
        },
    }
    Ok(())
}

fn with_meta(out: &mut Map<String, Value>, f: impl FnOnce(&mut Map<String, Value>)) {
    let entry = out.entry("meta".to_string()).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Value::Object(m) = entry {
        f(m);
    }
}

/// Write `outer.inner`, starting `outer` from its defaults when absent or "none".
fn nested(out: &mut Map<String, Value>, outer: &str, inner: &str, val: Value) {
    let entry = out.entry(outer.to_string()).or_insert(Value::Null);
    if !entry.is_object() {
        *entry = match &*entry {
            Value::String(s) if outer == "stroke" && !is_none_str(s) => json!({"color": s, "width": 2}),
            _ => default_object(outer),
        };
    }
    if let Value::Object(m) = entry {
        m.insert(inner.to_string(), val);
    }
}

fn default_object(outer: &str) -> Value {
    match outer {
        "stroke" => json!({"color": "#000000", "width": 2}),
        "shadow" => json!({"dx": 0, "dy": 4, "blur": 8, "color": "#00000066"}),
        _ => json!({}),
    }
}

fn is_none_str(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t.eq_ignore_ascii_case("none")
}

/// True for `null`, `"none"` and `""`.
pub(crate) fn is_none_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => is_none_str(s),
        _ => false,
    }
}

fn missing(ty: &str, field: &str) -> KaerError {
    KaerError::invalid(format!("{ty} nodes need \"{field}\"")).with_hint(example(ty)).at(field)
}

fn example(ty: &str) -> &'static str {
    match ty {
        "rect" => r##"{"type":"rect","w":200,"h":100,"fill":"#4a90d9"}"##,
        "ellipse" => r##"{"type":"ellipse","rx":50,"ry":50,"fill":"#ffd27a"}"##,
        "path" => r##"{"type":"path","d":"M0 0 L100 0 L50 80 Z","fill":"#333"}"##,
        "text" => r#"{"type":"text","text":"Hello","size":48}"#,
        "image" => r#"{"type":"image","asset":"<hash from library>","w":800,"h":600}"#,
        "paint" => r#"{"type":"paint","name":"underpaint"}"#,
        _ => r#"{"type":"group","name":"hana","children":[…]}"#,
    }
}

fn require(out: &Map<String, Value>, ty: &str, fields: &[&str]) -> Result<()> {
    match fields.iter().find(|f| !out.contains_key(**f)) {
        Some(f) => Err(missing(ty, f)),
        None => Ok(()),
    }
}

/// Required kind props, paint defaults and the fill default rule.
fn apply_defaults(scene: &Scene, ty: &str, id: &str, out: &mut Map<String, Value>, warnings: &mut Vec<String>) -> Result<()> {
    match ty {
        "rect" => require(out, ty, &["w", "h"])?,
        "image" => require(out, ty, &["asset", "w", "h"])?,
        "path" => require(out, ty, &["d"])?,
        "text" => require(out, ty, &["text"])?,
        "ellipse" => match (out.get("rx").cloned(), out.get("ry").cloned()) {
            (Some(rx), None) => {
                out.insert("ry".into(), rx);
            }
            (None, Some(ry)) => {
                out.insert("rx".into(), ry);
            }
            (None, None) => return Err(missing(ty, "rx")),
            _ => {}
        },
        "paint" => paint_defaults(scene, out)?,
        _ => {}
    }
    if matches!(ty, "rect" | "ellipse" | "path" | "text") && !out.contains_key("fill") {
        let stroked = out.get("stroke").is_some_and(|s| !is_none_value(s));
        if stroked && ty != "text" {
            warnings.push(format!("{id}: fill defaulted to none because a stroke was given (set \"fill\" to fill it)"));
        } else {
            out.insert("fill".into(), json!("#000000"));
        }
    }
    Ok(())
}

fn paint_defaults(scene: &Scene, out: &mut Map<String, Value>) -> Result<()> {
    out.entry("w".to_string()).or_insert_with(|| json!(scene.width.max(1)));
    out.entry("h".to_string()).or_insert_with(|| json!(scene.height.max(1)));
    let count = out.get("cels").and_then(Value::as_array).map_or(0, Vec::len);
    let count = if count == 0 {
        out.insert("cels".into(), json!([{ "id": "c1" }]));
        1
    } else {
        count
    };
    let cel = out.get("cel").and_then(Value::as_u64).unwrap_or(0);
    if cel >= count as u64 {
        return Err(KaerError::invalid(format!("cel {cel} does not exist; the layer has {count} cel(s)"))
            .with_hint("cels are numbered from 0")
            .at("cel"));
    }
    Ok(())
}

/// Give every group that has children (and no explicit pivot) a pivot at the centre
/// of its content, innermost groups first.
fn set_group_pivots(tmp: &mut Scene, id: &str) {
    let kids = match tmp.nodes.get(id) {
        Some(n) if n.is_group() && !n.children.is_empty() => n.children.clone(),
        _ => return,
    };
    for k in &kids {
        set_group_pivots(tmp, k);
    }
    let centre = match tmp.nodes.get(id) {
        Some(n) if n.pivot.is_none() => geom::content_bounds(tmp, n).map(|b| b.center()),
        _ => None,
    };
    if let (Some((cx, cy)), Some(n)) = (centre, tmp.nodes.get_mut(id)) {
        n.pivot = Some([cx, cy]);
    }
}

// ───────────────────────────── clone ─────────────────────────────

/// Deep-copy the subtree at `root` (an id in `src`) with ids reserved from `pool`.
/// `root_id` overrides the copy's root id. Returns nodes root-first (root has no
/// parent), the retargeted tracks and the old→new id pairs in pre-order.
pub(crate) fn clone_into(
    src: &Scene,
    root: &str,
    pool: &mut IdPool<'_>,
    root_id: Option<NodeId>,
) -> Result<super::ClonedSubtree> {
    if !src.nodes.contains_key(root) {
        return Err(KaerError::not_found(format!("no node \"{root}\" in scene \"{}\"", src.name)));
    }
    let old_ids = src.subtree_ids(root);
    let mut map: HashMap<&str, NodeId> = HashMap::with_capacity(old_ids.len());
    let mut pairs = Vec::with_capacity(old_ids.len());
    let mut root_id = root_id;
    for old in &old_ids {
        let new = match root_id.take() {
            Some(r) => r,
            None => pool.claim_copy(old),
        };
        map.insert(old.as_str(), new.clone());
        pairs.push((old.clone(), new));
    }
    let mut nodes = Vec::with_capacity(old_ids.len());
    for (i, (old, new)) in pairs.iter().enumerate() {
        let Some(orig) = src.nodes.get(old) else { continue };
        let mut n = orig.clone();
        n.id = new.clone();
        n.parent = if i == 0 { None } else { orig.parent.as_deref().and_then(|p| map.get(p)).cloned() };
        n.children = orig.children.iter().filter_map(|c| map.get(c.as_str()).cloned()).collect();
        // Names are kept as they are (only ids must be unique): a copy of "Tree" is "Tree".
        nodes.push(n);
    }
    let tracks = src
        .tracks
        .iter()
        .filter_map(|t| map.get(t.target.as_str()).map(|new| Track { target: new.clone(), prop: t.prop.clone(), keys: t.keys.clone() }))
        .collect();
    Ok((nodes, tracks, pairs))
}

/// Short JSON preview for error messages.
pub(crate) fn short(v: &Value) -> String {
    let s = v.to_string();
    match s.char_indices().nth(60) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}
