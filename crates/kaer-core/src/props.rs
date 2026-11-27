//! Property table and get/set by path. This is the single place that knows which
//! properties exist, which kinds they apply to, and how they animate.
//!
//! Paths are flat names (`x`, `fill`, `rx`) or one level of nesting
//! (`stroke.width`, `shadow.color`). `scale` is a virtual prop that reads
//! `scale_x` and writes both axes.

use crate::color;
use crate::error::{KaerError, Result};
use crate::model::{Node, NodeKind, Scene};
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Number,
    /// `[x, y]`
    Point,
    Bool,
    Str,
    /// A CSS colour string.
    Color,
    /// Colour string, gradient object or "none".
    Paint,
    /// Stroke object, colour shorthand or "none".
    Stroke,
    /// Shadow object or null.
    Shadow,
    /// SVG path data.
    PathData,
    Enum(&'static [&'static str]),
    /// Any JSON (meta, dash arrays, cels).
    Json,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anim {
    /// Interpolates between keys.
    Lerp,
    /// Holds each key until the next one.
    Step,
    /// Cannot be keyed.
    No,
}

#[derive(Clone, Copy, Debug)]
pub struct PropSpec {
    pub name: &'static str,
    pub kind: PropKind,
    pub anim: Anim,
    /// Node types it applies to; `&["*"]` = every node, `&["shape"]` = rect/ellipse/path/text.
    pub applies: &'static [&'static str],
    pub doc: &'static str,
}

pub const BLENDS: &[&str] = &[
    "normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference",
    "exclusion", "hue", "saturation", "color", "luminosity",
];
pub const CAPS: &[&str] = &["butt", "round", "square"];
pub const JOINS: &[&str] = &["miter", "round", "bevel"];
pub const ALIGNS: &[&str] = &["start", "middle", "end"];
pub const FILL_RULES: &[&str] = &["nonzero", "evenodd"];

const ALL: &[&str] = &["*"];
const SHAPE: &[&str] = &["shape"];

use Anim::*;
use PropKind::*;

pub static NODE_PROPS: &[PropSpec] = &[
    PropSpec { name: "name", kind: Str, anim: No, applies: ALL, doc: "Display name; also usable as an address" },
    PropSpec { name: "x", kind: Number, anim: Lerp, applies: ALL, doc: "Position of the local origin in the parent, px" },
    PropSpec { name: "y", kind: Number, anim: Lerp, applies: ALL, doc: "Position of the local origin in the parent, px" },
    PropSpec { name: "rotate", kind: Number, anim: Lerp, applies: ALL, doc: "Degrees clockwise around the pivot" },
    PropSpec { name: "scale", kind: Number, anim: Lerp, applies: ALL, doc: "Sets scale_x and scale_y together" },
    PropSpec { name: "scale_x", kind: Number, anim: Lerp, applies: ALL, doc: "Horizontal scale around the pivot (negative flips)" },
    PropSpec { name: "scale_y", kind: Number, anim: Lerp, applies: ALL, doc: "Vertical scale around the pivot" },
    PropSpec { name: "pivot", kind: Point, anim: Lerp, applies: ALL, doc: "[x, y] rotation/scale origin in local px; default geometry centre" },
    PropSpec { name: "opacity", kind: Number, anim: Lerp, applies: ALL, doc: "0..1" },
    PropSpec { name: "blend", kind: Enum(BLENDS), anim: Step, applies: ALL, doc: "Blend mode with what is below" },
    PropSpec { name: "visible", kind: Bool, anim: Step, applies: ALL, doc: "Hidden nodes are not drawn" },
    PropSpec { name: "locked", kind: Bool, anim: No, applies: ALL, doc: "Locked nodes ignore canvas clicks (agents can still edit)" },
    PropSpec { name: "parallax", kind: Number, anim: Lerp, applies: ALL, doc: "Top-level only: share of camera motion (1 world, 0 screen-fixed)" },
    PropSpec { name: "fill", kind: Paint, anim: Lerp, applies: SHAPE, doc: "Colour, gradient object or \"none\"" },
    PropSpec { name: "stroke", kind: Stroke, anim: Lerp, applies: SHAPE, doc: "{color,width,cap,join,dash} or colour shorthand or \"none\"" },
    PropSpec { name: "stroke.color", kind: Paint, anim: Lerp, applies: SHAPE, doc: "Stroke colour" },
    PropSpec { name: "stroke.width", kind: Number, anim: Lerp, applies: SHAPE, doc: "Stroke width, px" },
    PropSpec { name: "stroke.cap", kind: Enum(CAPS), anim: Step, applies: SHAPE, doc: "Line cap" },
    PropSpec { name: "stroke.join", kind: Enum(JOINS), anim: Step, applies: SHAPE, doc: "Line join" },
    PropSpec { name: "stroke.dash", kind: Json, anim: Step, applies: SHAPE, doc: "Dash pattern, e.g. [8, 4]" },
    PropSpec { name: "stroke.dash_offset", kind: Number, anim: Lerp, applies: SHAPE, doc: "Animate for marching ants / line draw-on" },
    PropSpec { name: "blur", kind: Number, anim: Lerp, applies: ALL, doc: "Gaussian blur, px" },
    PropSpec { name: "shadow", kind: Shadow, anim: Lerp, applies: ALL, doc: "{dx,dy,blur,color} or null" },
    PropSpec { name: "shadow.dx", kind: Number, anim: Lerp, applies: ALL, doc: "Shadow offset x" },
    PropSpec { name: "shadow.dy", kind: Number, anim: Lerp, applies: ALL, doc: "Shadow offset y" },
    PropSpec { name: "shadow.blur", kind: Number, anim: Lerp, applies: ALL, doc: "Shadow blur" },
    PropSpec { name: "shadow.color", kind: Color, anim: Lerp, applies: ALL, doc: "Shadow colour (alpha allowed)" },
    PropSpec { name: "meta", kind: Json, anim: No, applies: ALL, doc: "Free-form object for notes and tags" },
    // group
    PropSpec { name: "mask", kind: Bool, anim: Step, applies: &["group"], doc: "First child masks the rest by its alpha" },
    PropSpec { name: "switch", kind: Str, anim: Step, applies: &["group"], doc: "Show only the child with this name (null = all)" },
    // rect
    PropSpec { name: "w", kind: Number, anim: Lerp, applies: &["rect", "image", "paint"], doc: "Width, px" },
    PropSpec { name: "h", kind: Number, anim: Lerp, applies: &["rect", "image", "paint"], doc: "Height, px" },
    PropSpec { name: "r", kind: Number, anim: Lerp, applies: &["rect"], doc: "Corner radius" },
    // ellipse
    PropSpec { name: "rx", kind: Number, anim: Lerp, applies: &["ellipse"], doc: "Horizontal radius" },
    PropSpec { name: "ry", kind: Number, anim: Lerp, applies: &["ellipse"], doc: "Vertical radius" },
    // path
    PropSpec { name: "d", kind: PathData, anim: Lerp, applies: &["path"], doc: "SVG path data; morphs when command structure matches" },
    PropSpec { name: "fill_rule", kind: Enum(FILL_RULES), anim: Step, applies: &["path"], doc: "nonzero or evenodd" },
    // text
    PropSpec { name: "text", kind: Str, anim: Step, applies: &["text"], doc: "Content; \\n for new lines" },
    PropSpec { name: "font", kind: Str, anim: Step, applies: &["text"], doc: "CSS font-family list" },
    PropSpec { name: "size", kind: Number, anim: Lerp, applies: &["text"], doc: "Font size, px" },
    PropSpec { name: "weight", kind: Number, anim: Step, applies: &["text"], doc: "100..900" },
    PropSpec { name: "italic", kind: Bool, anim: Step, applies: &["text"], doc: "Italic" },
    PropSpec { name: "align", kind: Enum(ALIGNS), anim: Step, applies: &["text"], doc: "start | middle | end (x is left / centre / right)" },
    PropSpec { name: "line_height", kind: Number, anim: Lerp, applies: &["text"], doc: "Multiple of size" },
    PropSpec { name: "letter_spacing", kind: Number, anim: Lerp, applies: &["text"], doc: "Extra px between letters" },
    PropSpec { name: "reveal", kind: Number, anim: Lerp, applies: &["text"], doc: "Characters shown, for typing on (null = all)" },
    // image
    PropSpec { name: "asset", kind: Str, anim: Step, applies: &["image"], doc: "Asset hash" },
    // paint
    PropSpec { name: "cel", kind: Number, anim: Step, applies: &["paint"], doc: "Index of the cel (drawing) shown" },
    PropSpec { name: "cels", kind: Json, anim: No, applies: &["paint"], doc: "Managed by the paint tool" },
];

pub static SCENE_PROPS: &[PropSpec] = &[
    PropSpec { name: "name", kind: Str, anim: No, applies: ALL, doc: "Scene name" },
    PropSpec { name: "kind", kind: Enum(&["still", "shot"]), anim: No, applies: ALL, doc: "still or shot" },
    PropSpec { name: "width", kind: Number, anim: No, applies: ALL, doc: "Frame width, px" },
    PropSpec { name: "height", kind: Number, anim: No, applies: ALL, doc: "Frame height, px" },
    PropSpec { name: "fps", kind: Number, anim: No, applies: ALL, doc: "Frames per second" },
    PropSpec { name: "duration", kind: Number, anim: No, applies: ALL, doc: "Length in frames" },
    PropSpec { name: "background", kind: Paint, anim: No, applies: ALL, doc: "Frame colour or \"none\" (transparent)" },
    PropSpec { name: "order", kind: Number, anim: No, applies: ALL, doc: "Storyboard sort key" },
    PropSpec { name: "camera", kind: Json, anim: No, applies: ALL, doc: "{x,y,zoom,rotate}" },
    PropSpec { name: "camera.x", kind: Number, anim: Lerp, applies: ALL, doc: "World x at frame centre" },
    PropSpec { name: "camera.y", kind: Number, anim: Lerp, applies: ALL, doc: "World y at frame centre" },
    PropSpec { name: "camera.zoom", kind: Number, anim: Lerp, applies: ALL, doc: "1 = 100%" },
    PropSpec { name: "camera.rotate", kind: Number, anim: Lerp, applies: ALL, doc: "Degrees" },
    PropSpec { name: "shot", kind: Json, anim: No, applies: ALL, doc: "{number,action,dialogue,camera,notes,status}" },
    PropSpec { name: "shot.number", kind: Str, anim: No, applies: ALL, doc: "Display number" },
    PropSpec { name: "shot.action", kind: Str, anim: No, applies: ALL, doc: "What happens" },
    PropSpec { name: "shot.dialogue", kind: Str, anim: No, applies: ALL, doc: "NAME: line, one per line" },
    PropSpec { name: "shot.camera", kind: Str, anim: No, applies: ALL, doc: "Camera direction" },
    PropSpec { name: "shot.notes", kind: Str, anim: No, applies: ALL, doc: "Notes" },
    PropSpec { name: "shot.status", kind: Enum(&["todo", "wip", "review", "done"]), anim: No, applies: ALL, doc: "Production status" },
    PropSpec { name: "meta", kind: Json, anim: No, applies: ALL, doc: "Free-form object" },
];

fn applies_to(spec: &PropSpec, type_name: &str) -> bool {
    spec.applies.iter().any(|a| *a == "*" || *a == type_name || (*a == "shape" && matches!(type_name, "rect" | "ellipse" | "path" | "text")))
}

/// Props valid for a node type, in table order.
pub fn props_for(type_name: &str) -> Vec<&'static PropSpec> {
    NODE_PROPS.iter().filter(|s| applies_to(s, type_name)).collect()
}

/// Look up a node prop and check it applies to `type_name`. Errors suggest the closest name.
pub fn node_spec(type_name: &str, path: &str) -> Result<&'static PropSpec> {
    if let Some(s) = NODE_PROPS.iter().find(|s| s.name == path) {
        if applies_to(s, type_name) {
            return Ok(s);
        }
        let valid: Vec<&str> = props_for(type_name).iter().map(|s| s.name).collect();
        return Err(KaerError::invalid(format!("\"{path}\" does not apply to {type_name} nodes"))
            .with_hint(format!("{type_name} props: {}", valid.join(", "))));
    }
    let names: Vec<&str> = props_for(type_name).iter().map(|s| s.name).collect();
    Err(unknown("property", path, &names))
}

pub fn scene_spec(path: &str) -> Result<&'static PropSpec> {
    SCENE_PROPS.iter().find(|s| s.name == path).ok_or_else(|| {
        let names: Vec<&str> = SCENE_PROPS.iter().map(|s| s.name).collect();
        unknown("scene property", path, &names)
    })
}

/// Build an "unknown X" error with a did-you-mean hint.
pub fn unknown(what: &str, got: &str, candidates: &[&str]) -> KaerError {
    let hint = match suggest(got, candidates) {
        Some(s) => format!("did you mean \"{s}\"? valid: {}", candidates.join(", ")),
        None => format!("valid: {}", candidates.join(", ")),
    };
    KaerError::invalid(format!("unknown {what} \"{got}\"")).with_hint(hint)
}

/// Closest candidate by edit distance (≤ 3 edits or a prefix match).
pub fn suggest<'a>(got: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let g = got.to_ascii_lowercase();
    let mut best: Option<(&str, usize)> = None;
    for c in candidates {
        let cl = c.to_ascii_lowercase();
        let d = if cl.starts_with(&g) || g.starts_with(&cl) { 1 } else { levenshtein(&g, &cl) };
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((c, d));
        }
    }
    best.filter(|(_, d)| *d <= 3.max(got.len() / 3)).map(|(c, _)| c)
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Validate a value against a prop kind. Returns the value normalised (e.g. numbers clamped).
pub fn check_value(spec: &PropSpec, value: &Value) -> Result<Value> {
    let bad = |expected: &str| KaerError::invalid(format!("\"{}\" expects {expected}, got {}", spec.name, short(value)));
    Ok(match spec.kind {
        Number => {
            if matches!(spec.name, "parallax" | "reveal") && value.is_null() {
                // null = unset (follow the camera fully / show every character); also what undo writes back
                return Ok(Value::Null);
            }
            let n = value.as_f64().ok_or_else(|| bad("a number"))?;
            if !n.is_finite() {
                return Err(bad("a finite number"));
            }
            let n = match spec.name {
                "opacity" => n.clamp(0.0, 1.0),
                "duration" | "fps" | "width" | "height" => {
                    if n < 1.0 {
                        return Err(bad("a whole number ≥ 1"));
                    }
                    n.round()
                }
                "cel" => {
                    if n < 0.0 {
                        return Err(bad("an index ≥ 0"));
                    }
                    n.round()
                }
                "weight" => n.clamp(100.0, 900.0).round(),
                _ => n,
            };
            num_value(n)
        }
        Point => {
            let arr = value.as_array().filter(|a| a.len() == 2 && a.iter().all(|v| v.is_number()));
            if arr.is_none() && !value.is_null() {
                return Err(bad("[x, y] or null"));
            }
            value.clone()
        }
        Bool => {
            if !value.is_boolean() {
                return Err(bad("true or false"));
            }
            value.clone()
        }
        Str => {
            if spec.name == "switch" && value.is_null() {
                return Ok(Value::Null);
            }
            match value {
                Value::String(_) => value.clone(),
                Value::Number(n) => Value::String(n.to_string()),
                _ => return Err(bad("a string")),
            }
        }
        Color => {
            let s = value.as_str().ok_or_else(|| bad("a colour string"))?;
            color::parse_color(s).map_err(|e| e.at(spec.name))?;
            value.clone()
        }
        Paint => match value {
            Value::Null => json!("none"),
            Value::String(s) => {
                if !s.trim().eq_ignore_ascii_case("none") {
                    color::parse_color(s).map_err(|e| e.at(spec.name))?;
                }
                value.clone()
            }
            Value::Object(_) => {
                let g: crate::model::Gradient = serde_json::from_value(value.clone()).map_err(|e| {
                    KaerError::invalid(format!("bad gradient for \"{}\": {e}", spec.name))
                        .with_hint("{\"type\":\"linear\",\"x1\":0,\"y1\":0,\"x2\":0,\"y2\":1,\"stops\":[[0,\"#fff\"],[1,\"#000\"]]}")
                })?;
                for s in &g.stops {
                    color::parse_color(&s.color).map_err(|e| e.at(spec.name))?;
                }
                value.clone()
            }
            _ => return Err(bad("a colour, gradient object or \"none\"")),
        },
        Stroke => match value {
            Value::Null => json!("none"),
            Value::String(s) => {
                if !s.trim().eq_ignore_ascii_case("none") {
                    color::parse_color(s).map_err(|e| e.at(spec.name))?;
                }
                value.clone()
            }
            Value::Object(_) => {
                serde_json::from_value::<crate::model::Stroke>(value.clone())
                    .map_err(|e| KaerError::invalid(format!("bad stroke: {e}")).with_hint("{\"color\":\"#000\",\"width\":4,\"cap\":\"round\"}"))?;
                value.clone()
            }
            _ => return Err(bad("a stroke object, colour or \"none\"")),
        },
        Shadow => match value {
            Value::Null => Value::Null,
            Value::Object(_) => {
                serde_json::from_value::<crate::model::Shadow>(value.clone())
                    .map_err(|e| KaerError::invalid(format!("bad shadow: {e}")).with_hint("{\"dx\":0,\"dy\":6,\"blur\":10,\"color\":\"#0006\"}"))?;
                value.clone()
            }
            _ => return Err(bad("a shadow object or null")),
        },
        PathData => {
            let s = value.as_str().ok_or_else(|| bad("SVG path data"))?;
            for seg in svgtypes::PathParser::from(s) {
                seg.map_err(|e| KaerError::invalid(format!("bad path data: {e}")).with_hint("e.g. \"M0 0 L100 0 Q150 50 100 100 Z\""))?;
            }
            value.clone()
        }
        Enum(opts) => {
            let s = value.as_str().ok_or_else(|| bad(&format!("one of {}", opts.join(", "))))?;
            if !opts.contains(&s) {
                return Err(unknown(spec.name, s, opts));
            }
            value.clone()
        }
        Json => value.clone(),
    })
}

/// JSON number that stays an integer when whole (so u32 fields deserialize).
pub fn num_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 60 {
        format!("{}…", &s[..60])
    } else {
        s
    }
}

// ───────────────────────── node get/set ─────────────────────────

/// Read a prop by path. `None` when the node has no such prop.
pub fn get(node: &Node, path: &str) -> Option<Value> {
    match path {
        "x" => return Some(json!(node.x)),
        "y" => return Some(json!(node.y)),
        "rotate" => return Some(json!(node.rotate)),
        "scale" | "scale_x" => return Some(json!(node.scale_x)),
        "scale_y" => return Some(json!(node.scale_y)),
        "opacity" => return Some(json!(node.opacity)),
        "visible" => return Some(json!(node.visible)),
        "name" => return Some(json!(node.name)),
        _ => {}
    }
    let v = serde_json::to_value(node).ok()?;
    if let Some(found) = lookup(&v, path) {
        return Some(found.clone());
    }
    // absent optional props read as their defaults (only when the prop applies)
    let spec = node_spec(node.type_name(), path).ok()?;
    Some(match spec.name {
        "fill" | "stroke" => json!("none"),
        "shadow" | "switch" | "pivot" | "parallax" | "reveal" => Value::Null,
        "blend" => json!("normal"),
        "locked" | "mask" | "italic" => json!(false),
        "meta" => json!({}),
        "stroke.dash" => json!([]),
        _ if spec.kind == PropKind::Number => json!(0.0),
        _ => Value::Null,
    })
}

fn lookup<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

/// Write a prop by path (validated). Returns the previous value (for undo).
/// Refuses structural fields (`id`, `type`, `parent`, `children`).
pub fn set(node: &mut Node, path: &str, value: Value) -> Result<Value> {
    if matches!(path, "id" | "type" | "parent" | "children") {
        return Err(KaerError::invalid(format!("\"{path}\" cannot be set")).with_hint(match path {
            "parent" | "children" => "use a move op to reparent or reorder",
            "type" => "delete the node and create a new one",
            _ => "ids are permanent; change \"name\" instead",
        }));
    }
    let spec = node_spec(node.type_name(), path)?;
    let value = check_value(spec, &value)?;
    set_unchecked(node, path, value)
}

/// Write without validation (used by animation evaluation with values already checked).
pub fn set_unchecked(node: &mut Node, path: &str, value: Value) -> Result<Value> {
    // fast paths for hot animated props
    macro_rules! num {
        ($field:expr) => {{
            let old = json!($field);
            $field = value.as_f64().ok_or_else(|| KaerError::invalid(format!("\"{path}\" expects a number")))?;
            return Ok(old);
        }};
    }
    match path {
        "x" => num!(node.x),
        "y" => num!(node.y),
        "rotate" => num!(node.rotate),
        "scale_x" => num!(node.scale_x),
        "scale_y" => num!(node.scale_y),
        "opacity" => num!(node.opacity),
        "blur" => num!(node.blur),
        "scale" => {
            let old = json!(node.scale_x);
            let n = value.as_f64().ok_or_else(|| KaerError::invalid("\"scale\" expects a number"))?;
            node.scale_x = n;
            node.scale_y = n;
            return Ok(old);
        }
        "reveal" => {
            if let NodeKind::Text { reveal, .. } = &mut node.kind {
                let old = reveal.map_or(Value::Null, |r| json!(r));
                *reveal = match &value {
                    Value::Null => None,
                    v => Some(v.as_f64().ok_or_else(|| KaerError::invalid("\"reveal\" expects a number or null"))?),
                };
                return Ok(old);
            }
        }
        "visible" => {
            let old = json!(node.visible);
            node.visible = value.as_bool().ok_or_else(|| KaerError::invalid("\"visible\" expects true or false"))?;
            return Ok(old);
        }
        "name" => {
            let old = json!(node.name);
            node.name = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
            return Ok(old);
        }
        _ => {}
    }
    // general path: JSON round trip
    let old = get(node, path).unwrap_or(Value::Null);
    let mut v = serde_json::to_value(&*node).map_err(|e| KaerError::internal(e.to_string()))?;
    let obj = v.as_object_mut().ok_or_else(|| KaerError::internal("node is not an object"))?;
    let parts: Vec<&str> = path.split('.').collect();
    match parts.as_slice() {
        [one] => {
            obj.insert(one.to_string(), value);
        }
        [outer, inner] => {
            let entry = obj.entry(outer.to_string()).or_insert_with(|| default_object(outer));
            if entry.is_string() || entry.is_null() {
                // "none" stroke/shadow being given a sub-prop: start from defaults
                *entry = default_object(outer);
            }
            entry.as_object_mut().ok_or_else(|| KaerError::invalid(format!("\"{outer}\" is not an object")))?.insert(inner.to_string(), value);
        }
        _ => return Err(KaerError::invalid(format!("path \"{path}\" is too deep"))),
    }
    let mut updated: Node = serde_json::from_value(v).map_err(|e| KaerError::invalid(format!("invalid value for \"{path}\": {e}")))?;
    // keep structure exactly as it was
    updated.id = std::mem::take(&mut node.id);
    updated.parent = node.parent.take();
    updated.children = std::mem::take(&mut node.children);
    *node = updated;
    Ok(old)
}

fn default_object(name: &str) -> Value {
    match name {
        "stroke" => json!({"color": "#000000", "width": 2}),
        "shadow" => json!({"dx": 0, "dy": 4, "blur": 8, "color": "#00000066"}),
        _ => json!({}),
    }
}

/// Apply several props; returns old values for the ones that changed. Atomic: on error the node is untouched.
pub fn set_many(node: &mut Node, values: &Map<String, Value>) -> Result<Map<String, Value>> {
    let mut work = node.clone();
    let mut old = Map::new();
    for (k, v) in values {
        let prev = set(&mut work, k, v.clone()).map_err(|e| if e.at.is_none() { e.at(k.as_str()) } else { e })?;
        old.entry(k.clone()).or_insert(prev);
    }
    *node = work;
    Ok(old)
}

// ───────────────────────── scene get/set ─────────────────────────

pub fn scene_get(scene: &Scene, path: &str) -> Option<Value> {
    match path {
        "camera.x" => return Some(json!(scene.camera.x)),
        "camera.y" => return Some(json!(scene.camera.y)),
        "camera.zoom" => return Some(json!(scene.camera.zoom)),
        "camera.rotate" => return Some(json!(scene.camera.rotate)),
        "background" => return Some(scene.background.clone().map(Value::String).unwrap_or(json!("none"))),
        _ => {}
    }
    let v = serde_json::to_value(scene).ok()?;
    if let Some(found) = lookup(&v, path) {
        return Some(found.clone());
    }
    // absent optional fields (empty shot text, empty meta) read as their defaults,
    // so the inverse of a scene op can always be written back
    let spec = scene_spec(path).ok()?;
    match spec.kind {
        PropKind::Str => Some(json!("")),
        PropKind::Json => Some(json!({})),
        _ => None,
    }
}

/// Validated scene prop write; returns the previous value.
pub fn scene_set(scene: &mut Scene, path: &str, value: Value) -> Result<Value> {
    if matches!(path, "id" | "rev" | "roots" | "nodes" | "tracks") {
        return Err(KaerError::invalid(format!("scene \"{path}\" cannot be set")));
    }
    let spec = scene_spec(path)?;
    let value = check_value(spec, &value)?;
    scene_set_unchecked(scene, path, value)
}

pub fn scene_set_unchecked(scene: &mut Scene, path: &str, value: Value) -> Result<Value> {
    let old = scene_get(scene, path).unwrap_or(Value::Null);
    let num = |v: &Value| v.as_f64().ok_or_else(|| KaerError::invalid(format!("\"{path}\" expects a number")));
    match path {
        "camera.x" => scene.camera.x = num(&value)?,
        "camera.y" => scene.camera.y = num(&value)?,
        "camera.zoom" => scene.camera.zoom = num(&value)?,
        "camera.rotate" => scene.camera.rotate = num(&value)?,
        "background" => {
            scene.background = match &value {
                Value::String(s) if !s.trim().eq_ignore_ascii_case("none") => Some(s.clone()),
                _ => None,
            }
        }
        _ => {
            let mut v = serde_json::to_value(&*scene).map_err(|e| KaerError::internal(e.to_string()))?;
            let obj = v.as_object_mut().ok_or_else(|| KaerError::internal("scene is not an object"))?;
            let parts: Vec<&str> = path.split('.').collect();
            match parts.as_slice() {
                [one] => {
                    obj.insert(one.to_string(), value);
                }
                [outer, inner] => {
                    let e = obj.entry(outer.to_string()).or_insert_with(|| json!({}));
                    e.as_object_mut().ok_or_else(|| KaerError::invalid(format!("\"{outer}\" is not an object")))?.insert(inner.to_string(), value);
                }
                _ => return Err(KaerError::invalid(format!("path \"{path}\" is too deep"))),
            }
            let updated: Scene = serde_json::from_value(v).map_err(|e| KaerError::invalid(format!("invalid value for \"{path}\": {e}")))?;
            *scene = updated;
        }
    }
    Ok(old)
}

/// Is this prop keyable on this node type? Returns the spec when it is.
pub fn animatable(type_name: &str, path: &str) -> Result<&'static PropSpec> {
    let spec = node_spec(type_name, path)?;
    if spec.anim == Anim::No {
        return Err(KaerError::invalid(format!("\"{path}\" cannot be animated")));
    }
    Ok(spec)
}

/// Is this camera prop keyable? (`x`, `y`, `zoom`, `rotate`; with or without `camera.`).
pub fn camera_prop(path: &str) -> Result<&'static str> {
    match path.trim_start_matches("camera.") {
        "x" => Ok("camera.x"),
        "y" => Ok("camera.y"),
        "zoom" => Ok("camera.zoom"),
        "rotate" => Ok("camera.rotate"),
        other => Err(unknown("camera property", other, &["x", "y", "zoom", "rotate"])),
    }
}

/// Node kind helper so callers can check without a node: is `name` a known node type?
pub fn check_type(name: &str) -> Result<()> {
    if NodeKind::TYPES.contains(&name) {
        Ok(())
    } else {
        Err(unknown("node type", name, NodeKind::TYPES))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NodeKind;

    fn rect() -> Node {
        Node::new("r", "box", NodeKind::Rect { w: 10.0, h: 10.0, r: 0.0 })
    }

    #[test]
    fn set_and_get_nested() {
        let mut n = rect();
        set(&mut n, "stroke.width", json!(6)).unwrap();
        assert_eq!(n.stroke.as_ref().unwrap().width, 6.0);
        assert_eq!(get(&n, "stroke.width"), Some(json!(6.0)));
        set(&mut n, "fill", json!("tomato")).unwrap();
        assert_eq!(get(&n, "fill"), Some(json!("tomato")));
        set(&mut n, "fill", json!("none")).unwrap();
        assert!(n.fill.is_none());
    }

    #[test]
    fn unknown_prop_suggests() {
        let mut n = rect();
        let e = set(&mut n, "colour", json!("red")).unwrap_err();
        assert!(e.message.contains("colour"));
        let e = set(&mut n, "wdth", json!(4)).unwrap_err();
        assert!(e.hint.unwrap().contains("\"w\""));
        let e = set(&mut n, "rx", json!(4)).unwrap_err();
        assert!(e.message.contains("does not apply"));
    }

    #[test]
    fn scale_sets_both() {
        let mut n = rect();
        set(&mut n, "scale", json!(2)).unwrap();
        assert_eq!((n.scale_x, n.scale_y), (2.0, 2.0));
    }

    #[test]
    fn bad_values() {
        let mut n = rect();
        assert!(set(&mut n, "w", json!("wide")).is_err());
        assert!(set(&mut n, "fill", json!("blurple")).is_err());
        assert!(set(&mut n, "blend", json!("add")).is_err());
        assert_eq!(set(&mut n, "opacity", json!(3)).map(|_| n.opacity).unwrap(), 1.0);
    }

    #[test]
    fn reveal_round_trips_clears_and_refuses_non_numbers() {
        let mut t: Node = serde_json::from_value(json!({"id":"t","name":"t","type":"text","text":"Hi there"})).unwrap();
        let plain = serde_json::to_value(&t).unwrap();
        assert!(plain.get("reveal").is_none(), "unset reveal is not written");
        assert_eq!(get(&t, "reveal"), Some(Value::Null));
        assert_eq!(set(&mut t, "reveal", json!(3.5)).unwrap(), Value::Null);
        assert_eq!(get(&t, "reveal"), Some(json!(3.5)));
        let v = serde_json::to_value(&t).unwrap();
        assert_eq!(v["reveal"], json!(3.5));
        assert_eq!(serde_json::from_value::<Node>(v).unwrap(), t);
        // animation writes go through the fast path
        assert_eq!(set_unchecked(&mut t, "reveal", json!(-1)).unwrap(), json!(3.5));
        assert_eq!(get(&t, "reveal"), Some(json!(-1.0)));
        assert_eq!(set(&mut t, "reveal", Value::Null).unwrap(), json!(-1.0));
        assert_eq!(serde_json::to_value(&t).unwrap(), plain, "null clears it");
        for bad in [json!("3"), json!(true), json!([3])] {
            assert!(set(&mut t, "reveal", bad.clone()).unwrap_err().message.contains("expects a number"), "{bad}");
        }
        assert!(set(&mut rect(), "reveal", json!(2)).unwrap_err().message.contains("does not apply"));
    }

    #[test]
    fn reveal_counts_characters_without_line_breaks() {
        use crate::model::{reveal_cut, reveal_len};
        assert_eq!(reveal_len("Hi\r\nyou"), 5);
        assert_eq!(reveal_cut("Hi\nyou", None), None);
        assert_eq!(reveal_cut("Hi\nyou", Some(5.0)), None, "every character shows");
        assert_eq!(reveal_cut("Hi\nyou", Some(99.0)), None);
        assert_eq!(reveal_cut("Hi\nyou", Some(4.99)), Some(4));
        assert_eq!(reveal_cut("Hi\nyou", Some(0.5)), Some(0));
        assert_eq!(reveal_cut("Hi\nyou", Some(-3.0)), Some(0));
    }

    #[test]
    fn scene_camera() {
        let mut s = Scene::new("s", "s", crate::model::SceneKind::Shot, 100, 100, 24);
        scene_set(&mut s, "camera.zoom", json!(2)).unwrap();
        assert_eq!(s.camera.zoom, 2.0);
        scene_set(&mut s, "shot.status", json!("done")).unwrap();
        assert_eq!(s.shot.status, crate::model::ShotStatus::Done);
        assert!(scene_set(&mut s, "shot.status", json!("finished")).is_err());
    }
}
