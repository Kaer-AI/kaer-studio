//! `animate` presets compiled to ordinary keyframes (docs/TOOLS.md `animate`,
//! `guide animation`).
//!
//! [`compile`] is pure and deterministic: it reads the scene (current values,
//! existing keys, child names) and returns [`EditOp::Keys`] ops — one per touched
//! track, with `replace: true` and the track's full key list (empty = the track
//! goes) — after any [`EditOp::Update`] of static props (`typewriter`'s `text`),
//! for the engine to apply as one batch with `kaer_core::edit::apply_edits`. Keys a preset writes
//! replace that prop's existing keys inside the item's `[start, end]`; keys
//! outside stay. Items apply in order, so a later item sees the keys an earlier
//! one wrote (a `bob` after a `move` bobs along the move).

use crate::pathdata::Rng;
use kaer_core::anim;
use kaer_core::edit::{EditOp, KeyInput};
use kaer_core::error::{KaerError, Result};
use kaer_core::geom::{self, Affine};
use kaer_core::model::{reveal_len, Ease, Key, Node, NodeKind, Scene, SceneKind, Track, CAMERA_TARGET};
use kaer_core::props::{self, PropKind};
use kaer_core::resolve::resolve;
use serde_json::{Map, Value};

/// Every preset, in catalog order.
pub const PRESETS: [&str; 14] =
    ["move", "fade_in", "fade_out", "pop", "bob", "shake", "blink", "lipsync", "pan", "zoom", "cycle", "spin", "typewriter", "tether"];

/// Every field an `animate` item may carry.
pub const FIELDS: [&str; 23] = [
    "preset", "target", "start", "end", "ease", "from", "to", "amplitude", "period", "prop", "values", "every", "hold", "open", "closed",
    "half", "text", "shapes", "turns", "axis", "seed", "sag", "step",
];

/// Largest gap, in the path's own px, that `tether` lets linear keys bridge
/// before it keeps an in-between sample.
const TETHER_TOLERANCE: f64 = 0.05;

/// Peak scale of `pop`, relative to the final scale.
pub const POP_OVERSHOOT: f64 = 1.12;

/// What [`compile`] produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compiled {
    /// `update` ops for static props first (typewriter's `text`), then `keys`
    /// ops, one per touched track (`replace: true`, full key list; empty removes
    /// the track), in first-touch order. Camera tracks use target `"camera"` and
    /// props `x`, `y`, `zoom`, `rotate`.
    pub ops: Vec<EditOp>,
    /// Non-fatal notes for the agent: clamped frames, ignored fields, blinks that
    /// did not fit…
    pub warnings: Vec<String>,
    /// One line per item, e.g. `move hana: x 0–30`.
    pub summary: Vec<String>,
    /// Limits worth a `hint:` line (e.g. tether keys are baked once).
    pub hints: Vec<String>,
    /// `[start, end]` of each item after defaults and clamping, in item order.
    pub spans: Vec<(u32, u32)>,
}

/// Compile `animate` items against `scene`.
///
/// Errors carry `at` paths into the tool arguments (`items[2].end`) and hints.
/// Frames are 0-based; an `end` past the shot is clamped to its last frame with a
/// warning. Stills (one frame) cannot be animated (`unsupported`; the hint turns
/// the still into a shot with `scene update {duration}`).
pub fn compile(scene: &Scene, items: &[Value]) -> Result<Compiled> {
    if scene.kind == SceneKind::Still {
        return Err(KaerError::unsupported(format!("\"{}\" is a still (one frame); animation needs a shot", scene.name))
            .with_hint(format!(
                "make it a shot with a duration: scene {{\"action\":\"update\",\"id\":\"{}\",\"duration\":{}}}",
                scene.id,
                scene.fps.max(1) * 3
            ))
            .at("scene"));
    }
    if items.is_empty() {
        return Err(KaerError::invalid("no items").with_hint("e.g. {\"preset\":\"fade_in\",\"target\":\"title\"}").at("items"));
    }
    let mut w = Work::new(scene);
    let mut summary = Vec::with_capacity(items.len());
    let mut spans = Vec::with_capacity(items.len());
    for (i, value) in items.iter().enumerate() {
        let at = format!("items[{i}]");
        let obj = value.as_object().ok_or_else(|| {
            KaerError::invalid(format!("expects an object, got {}", short(value)))
                .with_hint("e.g. {\"preset\":\"move\",\"target\":\"hana\",\"to\":[900,600]}")
                .at(at.clone())
        })?;
        for k in obj.keys() {
            if !FIELDS.contains(&k.as_str()) {
                return Err(props::unknown("field", k, &FIELDS).at(format!("{at}.{k}")));
            }
        }
        let raw = match obj.get("preset") {
            Some(Value::String(s)) => s.as_str(),
            Some(v) => return Err(KaerError::invalid(format!("\"preset\" expects a string, got {}", short(v))).at(format!("{at}.preset"))),
            None => {
                return Err(KaerError::invalid("missing \"preset\"")
                    .with_hint(format!("presets: {}", PRESETS.join(", ")))
                    .at(format!("{at}.preset")))
            }
        };
        let norm = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        let preset = PRESETS
            .iter()
            .copied()
            .find(|p| *p == norm || p.replace('_', "") == norm)
            .ok_or_else(|| props::unknown("preset", raw, &PRESETS).at(format!("{at}.preset")))?;
        for k in obj.keys() {
            if k != "preset" && !uses(preset).contains(&k.as_str()) {
                w.warn(format!("{at}: \"{k}\" is not used by {preset}; ignored"));
            }
        }
        let item = Item { obj, at, preset };
        summary.push(w.run(&item)?);
        spans.push(w.span.take().unwrap_or_default());
    }
    Ok(w.finish(summary, spans))
}

/// Fields each preset reads (others are reported as ignored).
fn uses(preset: &str) -> &'static [&'static str] {
    match preset {
        "move" | "pan" | "fade_in" | "fade_out" | "zoom" => &["target", "start", "end", "ease", "from", "to"],
        "pop" => &["target", "start", "end", "ease", "to"],
        "bob" => &["target", "start", "end", "amplitude", "period", "prop"],
        "shake" => &["target", "start", "end", "ease", "amplitude", "every", "axis", "seed"],
        "blink" => &["target", "start", "end", "every", "hold", "open", "closed", "half", "seed"],
        "lipsync" => &["target", "start", "end", "text", "shapes"],
        "cycle" => &["target", "start", "end", "prop", "values", "every"],
        "spin" => &["target", "start", "end", "ease", "turns"],
        "typewriter" => &["target", "start", "end", "text"],
        "tether" => &["target", "start", "end", "from", "to", "sag", "step"],
        _ => &[],
    }
}

// ───────────────────────────── items ─────────────────────────────

struct Item<'a> {
    obj: &'a Map<String, Value>,
    /// `items[3]`
    at: String,
    preset: &'static str,
}

#[derive(Clone, Copy)]
enum Span {
    /// Default end = start + n.
    Len(u32),
    /// Default end = the last frame of the shot.
    Rest,
    /// Ends at the last frame by default; start = end − n.
    Tail(u32),
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Camera,
    Node(String),
}

impl Target {
    fn id(&self) -> &str {
        match self {
            Target::Camera => CAMERA_TARGET,
            Target::Node(id) => id,
        }
    }
}

/// One end of a `tether`.
#[derive(Clone, Debug, PartialEq)]
enum End {
    /// A node: `at` in its own space, else its pivot (or box centre).
    Node { id: String, at: Option<[f64; 2]> },
    /// A fixed scene point.
    Point([f64; 2]),
}

const END_HINT: &str = "a node id, {\"node\":\"hand\",\"at\":[4,10]} (a point in the node's own px) or [x, y] in scene px";

impl Item<'_> {
    fn path(&self, key: &str) -> String {
        format!("{}.{key}", self.at)
    }

    fn err(&self, key: &str, msg: impl Into<String>) -> KaerError {
        KaerError::invalid(msg).at(self.path(key))
    }

    fn get(&self, key: &str) -> Option<&Value> {
        self.obj.get(key).filter(|v| !v.is_null())
    }

    fn num(&self, key: &str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => match v.as_f64().filter(|n| n.is_finite()) {
                Some(n) => Ok(Some(n)),
                None => Err(self.err(key, format!("\"{key}\" expects a number, got {}", short(v))).with_hint("a plain JSON number, without quotes or units")),
            },
        }
    }

    /// A whole number ≥ `min` (whole floats such as 3.0 are fine).
    fn whole(&self, key: &str, min: i64) -> Result<Option<i64>> {
        let Some(n) = self.num(key)? else { return Ok(None) };
        let r = n.round();
        if (n - r).abs() > 1e-9 {
            let fix = r.max(min as f64);
            return Err(self.err(key, format!("\"{key}\" expects a whole number, got {n}")).with_hint(format!("e.g. \"{key}\": {fix}")));
        }
        if r < min as f64 {
            return Err(self.err(key, format!("\"{key}\" must be ≥ {min}, got {r}")).with_hint(format!("e.g. \"{key}\": {min}")));
        }
        Ok(Some(r.min(1.0e9) as i64))
    }

    fn frame(&self, key: &str) -> Result<Option<u32>> {
        Ok(self.whole(key, 0)?.map(|n| n.min(u32::MAX as i64 / 2) as u32))
    }

    fn text(&self, key: &str) -> Result<Option<&str>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(v) => Err(self.err(key, format!("\"{key}\" expects a string, got {}", short(v)))),
        }
    }

    fn point(&self, key: &str) -> Result<Option<[f64; 2]>> {
        let Some(v) = self.get(key) else { return Ok(None) };
        let nums: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(|n| n.as_f64().filter(|n| n.is_finite())).collect());
        match nums {
            Some(p) if p.len() == 2 => Ok(Some([p[0], p[1]])),
            _ => Err(self.err(key, format!("\"{key}\" expects [x, y], got {}", short(v))).with_hint("e.g. [960, 540] in scene px")),
        }
    }

    fn ease(&self, default: Ease) -> Result<Ease> {
        match self.text("ease")? {
            None => Ok(default),
            Some(s) => Ease::parse(s).ok_or_else(|| props::unknown("ease", s, Ease::NAMES).at(self.path("ease"))),
        }
    }

    fn seed(&self) -> Result<u64> {
        Ok(match self.num("seed")? {
            Some(n) => n.round() as i64 as u64,
            None => 1,
        })
    }

    fn missing(&self, key: &str, what: &str) -> KaerError {
        KaerError::invalid(format!("{} needs \"{key}\" ({what})", self.preset)).at(self.path(key))
    }

    /// The item's target. `camera_ok`: "camera" is accepted; `default_camera`: no
    /// target means the camera.
    fn target(&self, scene: &Scene, camera_ok: bool, default_camera: bool) -> Result<Target> {
        match self.text("target")?.map(str::trim) {
            None if default_camera => Ok(Target::Camera),
            None => Err(KaerError::invalid(format!("{} needs a target", self.preset))
                .with_hint("a node id, /name/path or unique name")
                .at(self.path("target"))),
            Some(CAMERA_TARGET) if camera_ok => Ok(Target::Camera),
            Some(CAMERA_TARGET) => Err(self
                .err("target", format!("{} animates nodes, not the camera", self.preset))
                .with_hint("the camera takes move, pan, zoom, bob and shake")),
            Some(t) => resolve(scene, t).map(Target::Node).map_err(|e| e.at(self.path("target"))),
        }
    }

    /// A tether end: `"node"`, `{"node": …, "at": [x, y]}` or `[x, y]`.
    fn end(&self, scene: &Scene, key: &str) -> Result<End> {
        let at = self.path(key);
        let node = |v: Option<&Value>, at: String| match v {
            Some(Value::String(s)) => resolve(scene, s).map_err(|e| e.at(at)),
            Some(v) => Err(KaerError::invalid(format!("expects a node id, got {}", short(v))).with_hint(END_HINT).at(at)),
            None => Err(KaerError::invalid(format!("tether \"{key}\" needs \"node\"")).with_hint(END_HINT).at(at)),
        };
        match self.get(key) {
            None => Err(self.missing(key, "a node or [x, y]").with_hint(END_HINT)),
            Some(v @ Value::String(_)) => Ok(End::Node { id: node(Some(v), at)?, at: None }),
            Some(Value::Array(_)) => Ok(End::Point(self.point(key)?.unwrap_or_default())),
            Some(Value::Object(o)) => {
                if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "node" | "at")) {
                    return Err(props::unknown("field", k, &["node", "at"]).at(format!("{at}.{k}")));
                }
                let id = node(o.get("node"), format!("{at}.node"))?;
                let local = match o.get("at").filter(|v| !v.is_null()) {
                    None => None,
                    Some(v) => {
                        let nums: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(|n| n.as_f64().filter(|n| n.is_finite())).collect());
                        match nums {
                            Some(p) if p.len() == 2 => Some([p[0], p[1]]),
                            _ => {
                                return Err(KaerError::invalid(format!("\"at\" expects [x, y], got {}", short(v)))
                                    .with_hint("a point in the node's own px, e.g. [0, 0] for its origin")
                                    .at(format!("{at}.at")))
                            }
                        }
                    }
                };
                Ok(End::Node { id, at: local })
            }
            Some(v) => Err(self.err(key, format!("\"{key}\" expects a node or [x, y], got {}", short(v))).with_hint(END_HINT)),
        }
    }

    /// pan/zoom: the camera, whatever the target says (a node target is an error).
    fn camera_only(&self) -> Result<Target> {
        match self.text("target")?.map(str::trim) {
            None | Some(CAMERA_TARGET) => Ok(Target::Camera),
            Some(_) => Err(self.err("target", format!("{} always animates the camera", self.preset)).with_hint(if self.preset == "pan" {
                "use move to move a node"
            } else {
                "use pop, or keys on scale, to size a node"
            })),
        }
    }
}

// ───────────────────────────── work ─────────────────────────────

struct Work<'a> {
    scene: &'a Scene,
    last: u32,
    fps: f64,
    /// Working copies of every touched track (full key lists), first-touch order.
    tracks: Vec<Track>,
    /// Static props to set per node (written before the keys), first-touch order.
    sets: Vec<(String, Map<String, Value>)>,
    warnings: Vec<String>,
    hints: Vec<String>,
    /// The span the last [`Work::frames`] call resolved.
    span: Option<(u32, u32)>,
}

fn key(frame: u32, value: Value, ease: Ease) -> Key {
    Key { frame, value, ease }
}

/// JSON number rounded to 3 decimals (integers stay integers).
fn n(v: f64) -> Value {
    props::num_value((v * 1000.0).round() / 1000.0)
}

fn text_value(s: &str) -> Value {
    Value::String(s.to_string())
}

impl<'a> Work<'a> {
    fn new(scene: &'a Scene) -> Self {
        Work {
            scene,
            last: scene.duration.max(1) - 1,
            fps: scene.fps.max(1) as f64,
            tracks: Vec::new(),
            sets: Vec::new(),
            warnings: Vec::new(),
            hints: Vec::new(),
            span: None,
        }
    }

    /// Frames in `s` seconds (at least 1).
    fn secs(&self, s: f64) -> u32 {
        (self.fps * s).round().max(1.0) as u32
    }

    fn warn(&mut self, msg: String) {
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }

    fn finish(self, summary: Vec<String>, spans: Vec<(u32, u32)>) -> Compiled {
        let sets = self.sets.into_iter().map(|(id, set)| EditOp::Update { target: Some(id), targets: Vec::new(), set });
        let keys = self.tracks.into_iter().map(|t| EditOp::Keys {
            target: t.target,
            prop: t.prop,
            keys: t.keys.into_iter().map(|k| KeyInput { frame: k.frame, value: k.value, ease: (!k.ease.is_linear()).then_some(k.ease) }).collect(),
            replace: true,
        });
        let ops = sets.chain(keys).collect();
        Compiled { ops, warnings: self.warnings, summary, hints: self.hints, spans }
    }

    fn run(&mut self, it: &Item) -> Result<String> {
        match it.preset {
            "move" => self.motion(it, false),
            "pan" => self.motion(it, true),
            "fade_in" => self.fade(it, true),
            "fade_out" => self.fade(it, false),
            "pop" => self.pop(it),
            "bob" => self.bob(it),
            "shake" => self.shake(it),
            "blink" => self.blink(it),
            "lipsync" => self.lipsync(it),
            "zoom" => self.zoom(it),
            "cycle" => self.cycle(it),
            "spin" => self.spin(it),
            "typewriter" => self.typewriter(it),
            "tether" => self.tether(it),
            other => Err(KaerError::internal(format!("preset {other} has no compiler"))),
        }
    }

    /// Resolve `[start, end]` with the preset's defaults; clamp to the shot.
    fn frames(&mut self, it: &Item, span: Span, min_len: u32) -> Result<(u32, u32)> {
        let last = self.last;
        let (s, e) = match (it.frame("start")?, it.frame("end")?, span) {
            (Some(s), Some(e), _) => (s, e),
            (Some(s), None, Span::Len(n) | Span::Tail(n)) => (s, s.saturating_add(n)),
            (Some(s), None, Span::Rest) => (s, last.max(s)),
            (None, Some(e), Span::Tail(n)) => (e.saturating_sub(n), e),
            (None, Some(e), _) => (0, e),
            (None, None, Span::Len(n)) => (0, n),
            (None, None, Span::Rest) => (0, last),
            (None, None, Span::Tail(n)) => (last.saturating_sub(n), last),
        };
        let scene: &'a Scene = self.scene;
        let id = &scene.id;
        let lengthen = |need: u32| format!("lengthen it with scene {{\"action\":\"update\",\"id\":\"{id}\",\"duration\":{need}}}");
        let duration_hint = |need: u32| format!("frames are 0-based: this shot has frames 0–{last}; {}", lengthen(need));
        if e < s {
            return Err(it.err("end", format!("end ({e}) is before start ({s})")).with_hint("end is the last frame of the motion"));
        }
        if s > last {
            return Err(it.err("start", format!("start {s} is past the end of the shot")).with_hint(duration_hint(e.max(s) + 1)));
        }
        let e = if e > last {
            let msg = format!("{}: end {e} is past the end of the shot (frames 0–{last}); clamped to {last} — {}", it.at, lengthen(e + 1));
            self.warn(msg);
            last
        } else {
            e
        };
        if e - s < min_len {
            return Err(it
                .err("end", format!("{} needs at least {min_len} frames from start to end, got {s}–{e}", it.preset))
                .with_hint(if s + min_len > last { duration_hint(s + min_len + 1) } else { format!("try \"end\": {}", s + min_len) }));
        }
        self.span = Some((s, e));
        Ok((s, e))
    }

    fn node(&self, t: &Target) -> Option<&'a Node> {
        match t {
            Target::Node(id) => self.scene.node(id),
            Target::Camera => None,
        }
    }

    fn scene_track(&self, target: &str, prop: &str) -> Option<&'a Track> {
        let scene: &'a Scene = self.scene;
        if target == CAMERA_TARGET {
            scene.tracks.iter().find(|t| t.target == CAMERA_TARGET && t.prop.trim_start_matches("camera.") == prop)
        } else {
            scene.track(target, prop)
        }
    }

    /// The working track if touched, else the scene's.
    fn track(&self, target: &str, prop: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.target == target && t.prop == prop).or_else(|| self.scene_track(target, prop))
    }

    fn animated(&self, target: &str, prop: &str) -> bool {
        self.track(target, prop).is_some_and(|t| !t.keys.is_empty())
    }

    fn value(&self, target: &str, prop: &str, frame: u32) -> Option<Value> {
        match self.track(target, prop) {
            Some(t) if !t.keys.is_empty() => anim::value_at(t, frame as f64),
            _ if target == CAMERA_TARGET => props::scene_get(self.scene, &format!("camera.{prop}")),
            _ => self.scene.node(target).and_then(|n| props::get(n, prop)),
        }
    }

    fn number(&self, target: &str, prop: &str, frame: u32, default: f64) -> f64 {
        self.value(target, prop, frame).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).unwrap_or(default)
    }

    /// Drop every key of `target.prop` (the track goes).
    fn clear(&mut self, target: &str, prop: &str) {
        match self.tracks.iter_mut().find(|t| t.target == target && t.prop == prop) {
            Some(t) => t.keys.clear(),
            None => self.tracks.push(Track { target: target.to_string(), prop: prop.to_string(), keys: Vec::new() }),
        }
    }

    /// Set a node's static prop (applied before the keys).
    fn set_static(&mut self, id: &str, prop: &str, value: Value) {
        match self.sets.iter_mut().find(|(t, _)| t == id) {
            Some((_, set)) => {
                set.insert(prop.to_string(), value);
            }
            None => {
                let mut set = Map::new();
                set.insert(prop.to_string(), value);
                self.sets.push((id.to_string(), set));
            }
        }
    }

    /// A static prop an earlier item set, else the node's own.
    fn static_value(&self, id: &str, prop: &str) -> Option<Value> {
        let set = self.sets.iter().find(|(t, _)| t == id).and_then(|(_, set)| set.get(prop).cloned());
        set.or_else(|| self.scene.node(id).and_then(|n| props::get(n, prop)))
    }

    /// Replace the keys of `target.prop` inside `[s, e]` with `keys`.
    fn write(&mut self, target: &str, prop: &str, s: u32, e: u32, keys: Vec<Key>) {
        let idx = match self.tracks.iter().position(|t| t.target == target && t.prop == prop) {
            Some(i) => i,
            None => {
                let existing = self.scene_track(target, prop).map(|t| t.keys.clone()).unwrap_or_default();
                self.tracks.push(Track { target: target.to_string(), prop: prop.to_string(), keys: existing });
                self.tracks.len() - 1
            }
        };
        let track = &mut self.tracks[idx];
        track.keys.retain(|k| k.frame < s || k.frame > e);
        for k in keys {
            anim::upsert_key(&mut track.keys, k);
        }
    }

    /// A number prop to key on the target: camera props by short name, node props
    /// by their table name. `given`: the item named the prop (errors point at it).
    fn number_prop(&self, it: &Item, t: &Target, prop: &str, given: bool) -> Result<String> {
        let at = if given { "prop" } else { "target" };
        match self.node(t) {
            None => props::camera_prop(prop).map(|full| full.trim_start_matches("camera.").to_string()).map_err(|e| e.at(it.path(at))),
            Some(node) => {
                let spec = props::animatable(node.type_name(), prop).map_err(|e| e.at(it.path(at)))?;
                if spec.kind != PropKind::Number {
                    return Err(it
                        .err(at, format!("{} needs a number prop; \"{prop}\" is not one", it.preset))
                        .with_hint("e.g. y, x, rotate, scale, opacity"));
                }
                Ok(spec.name.to_string())
            }
        }
    }

    /// The target as a switch group: (id, child names).
    fn switch_group(&self, it: &Item) -> Result<(String, Vec<String>)> {
        let t = it.target(self.scene, false, false)?;
        let node = self.node(&t).ok_or_else(|| KaerError::internal("resolved node vanished"))?;
        let example = if it.preset == "lipsync" { "closed, half and open" } else { "open and closed" };
        if !matches!(node.kind, NodeKind::Group { .. }) {
            return Err(it
                .err("target", format!("{} needs a switch group; \"{}\" is a {} node", it.preset, node.name, node.type_name()))
                .with_hint(format!("make a group whose children are named {example} and key its switch")));
        }
        let names: Vec<String> = node.children.iter().filter_map(|c| self.scene.node(c)).map(|c| c.name.clone()).collect();
        if names.is_empty() {
            return Err(it
                .err("target", format!("\"{}\" has no children to switch between", node.name))
                .with_hint(format!("add children named {example}")));
        }
        Ok((node.id.clone(), names))
    }

    // ─────────────────────────── presets ───────────────────────────

    fn motion(&mut self, it: &Item, pan: bool) -> Result<String> {
        let t = if pan { it.camera_only()? } else { it.target(self.scene, true, false)? };
        let span = if pan { Span::Rest } else { Span::Len(self.secs(0.5)) };
        let (s, e) = self.frames(it, span, 1)?;
        let ease = it.ease(Ease::EaseInOut)?;
        let to = it.point("to")?.ok_or_else(|| it.missing("to", "[x, y]"))?;
        let id = t.id().to_string();
        let from = match it.point("from")? {
            Some(p) => p,
            None => [self.number(&id, "x", s, 0.0), self.number(&id, "y", s, 0.0)],
        };
        let mut written = Vec::new();
        for (axis, a, b) in [("x", from[0], to[0]), ("y", from[1], to[1])] {
            let still = (a - b).abs() < 1e-9 && !self.animated(&id, axis) && (self.number(&id, axis, s, 0.0) - a).abs() < 1e-9;
            if still {
                continue;
            }
            self.write(&id, axis, s, e, vec![key(s, n(a), ease), key(e, n(b), Ease::Linear)]);
            written.push(axis);
        }
        if written.is_empty() {
            self.warn(format!("{}: {id} is already at [{}, {}]; nothing to move", it.at, to[0], to[1]));
        }
        Ok(format!("{} {id}: {} {s}–{e}", it.preset, written.join(", ")))
    }

    fn fade(&mut self, it: &Item, fade_in: bool) -> Result<String> {
        let t = it.target(self.scene, false, false)?;
        let half_second = self.secs(0.5);
        let (s, e) = self.frames(it, if fade_in { Span::Len(half_second) } else { Span::Tail(half_second) }, 1)?;
        let ease = it.ease(if fade_in { Ease::EaseOut } else { Ease::EaseIn })?;
        let id = t.id().to_string();
        let (a, b) = if fade_in {
            let to = match it.num("to")? {
                Some(v) => v,
                None => {
                    let cur = self.number(&id, "opacity", e, 1.0);
                    if cur <= 0.001 {
                        1.0
                    } else {
                        cur
                    }
                }
            };
            (it.num("from")?.unwrap_or(0.0), to)
        } else {
            let from = match it.num("from")? {
                Some(v) => v,
                None => self.number(&id, "opacity", s, 1.0),
            };
            (from, it.num("to")?.unwrap_or(0.0))
        };
        let (a, b) = (a.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
        if (a - b).abs() < 1e-9 {
            self.warn(format!("{}: opacity is {a} at both ends; the fade does nothing", it.at));
        }
        self.write(&id, "opacity", s, e, vec![key(s, n(a), ease), key(e, n(b), Ease::Linear)]);
        Ok(format!("{} {id}: opacity {s}–{e}", it.preset))
    }

    /// Current scale (x, y) at `frame`, honouring a keyed uniform `scale` track.
    fn scale_at(&self, id: &str, frame: u32) -> (f64, f64) {
        if self.animated(id, "scale") {
            let v = self.number(id, "scale", frame, 1.0);
            return (v, v);
        }
        (self.number(id, "scale_x", frame, 1.0), self.number(id, "scale_y", frame, 1.0))
    }

    fn pop(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, false, false)?;
        let (s, e) = self.frames(it, Span::Len(self.secs(1.0 / 3.0)), 2)?;
        let ease = it.ease(Ease::EaseOut)?;
        let id = t.id().to_string();
        let (cx, cy) = self.scale_at(&id, e);
        let nonzero = |v: f64| if v.abs() < 1e-6 { 1.0 } else { v };
        let (sx, sy) = match it.num("to")? {
            Some(v) if v.abs() < 1e-9 => return Err(it.err("to", "pop needs a final scale other than 0")),
            Some(v) => (v * nonzero(cx).signum(), v * nonzero(cy).signum()),
            None => (nonzero(cx), nonzero(cy)),
        };
        let mid = (s + ((e - s) as f64 * 0.6).round() as u32).clamp(s + 1, e - 1);
        let uniform = (sx - sy).abs() < 1e-9 && !self.animated(&id, "scale_x") && !self.animated(&id, "scale_y");
        let axes: Vec<(&str, f64)> = if uniform { vec![("scale", sx)] } else { vec![("scale_x", sx), ("scale_y", sy)] };
        let mut written = Vec::new();
        for (prop, base) in axes {
            let keys = vec![key(s, n(0.0), ease), key(mid, n(base * POP_OVERSHOOT), Ease::EaseInOut), key(e, n(base), Ease::Linear)];
            self.write(&id, prop, s, e, keys);
            written.push(prop);
        }
        Ok(format!("pop {id}: {} {s}–{e}", written.join(", ")))
    }

    fn bob(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, true, false)?;
        let given = it.text("prop")?;
        let prop = self.number_prop(it, &t, given.unwrap_or("y"), given.is_some())?;
        let amp = it.num("amplitude")?.unwrap_or(6.0);
        let period = match it.whole("period", 4)? {
            Some(p) => p as f64,
            None => self.fps.max(4.0),
        };
        let (s, e) = self.frames(it, Span::Rest, 2)?;
        let id = t.id().to_string();
        // quarter-period keys: rest, up (−y), rest, down
        let q = period / 4.0;
        let mut frames: Vec<(u32, usize)> = Vec::new();
        for k in 0usize.. {
            let f = s + (k as f64 * q).round() as u32;
            if f > e {
                break;
            }
            if frames.last().is_none_or(|(lf, _)| *lf < f) {
                frames.push((f, k % 4));
            }
        }
        let mut keys: Vec<Key> = frames
            .iter()
            .map(|&(f, phase)| {
                let off = match phase {
                    1 => -amp,
                    3 => amp,
                    _ => 0.0,
                };
                // rest → extreme decelerates, extreme → rest accelerates: sine-like
                let ease = if phase % 2 == 0 { Ease::EaseOut } else { Ease::EaseIn };
                key(f, n(self.number(&id, &prop, f, 0.0) + off), ease)
            })
            .collect();
        if let Some(&(lf, phase)) = frames.last() {
            if lf < e {
                if phase % 2 == 0 {
                    if let Some(k) = keys.last_mut() {
                        k.ease = Ease::EaseInOut;
                    }
                }
                keys.push(key(e, n(self.number(&id, &prop, e, 0.0)), Ease::Linear));
            } else if let Some(k) = keys.last_mut() {
                k.ease = Ease::Linear;
            }
        }
        self.write(&id, &prop, s, e, keys);
        Ok(format!("bob {id}: {prop} {s}–{e}"))
    }

    fn shake(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, true, true)?;
        let amp = it.num("amplitude")?.unwrap_or(10.0);
        let every = it.whole("every", 1)?.unwrap_or(2) as u32;
        let axis = it.text("axis")?.unwrap_or("both");
        if !matches!(axis, "both" | "x" | "y") {
            return Err(props::unknown("axis", axis, &["both", "x", "y"]).at(it.path("axis")));
        }
        let seed = it.seed()?;
        let (s, e) = self.frames(it, Span::Len(self.secs(0.5)), 2)?;
        let ease = it.ease(Ease::Linear)?;
        let id = t.id().to_string();
        let mut frames: Vec<u32> = (s..=e).step_by(every as usize).collect();
        if frames.last() != Some(&e) {
            frames.push(e);
        }
        let mut rng = Rng::seeded(&id, seed);
        let span = (e - s) as f64;
        let mut offsets = Vec::with_capacity(frames.len());
        for (k, &f) in frames.iter().enumerate() {
            let decay = 1.0 - (f - s) as f64 / span;
            // camera offsets are world units: divide by zoom so the jolt is `amp` screen px
            let zoom = if t == Target::Camera { self.number(&id, "zoom", f, 1.0).abs().max(0.01) } else { 1.0 };
            let a = amp * decay / zoom;
            let sign = if k % 2 == 1 { 1.0 } else { -1.0 };
            let dx = sign * a * (0.55 + 0.45 * rng.unit());
            let dy = rng.signed() * a * 0.8;
            let edge = k == 0 || f == e;
            offsets.push(if edge { (0.0, 0.0) } else { (dx, dy) });
        }
        let mut written = Vec::new();
        for (ax, pick) in [("x", 0usize), ("y", 1usize)] {
            if axis != "both" && axis != ax {
                continue;
            }
            let mut keys: Vec<Key> = frames
                .iter()
                .zip(&offsets)
                .map(|(&f, o)| key(f, n(self.number(&id, ax, f, 0.0) + if pick == 0 { o.0 } else { o.1 }), ease))
                .collect();
            if let Some(k) = keys.last_mut() {
                k.ease = Ease::Linear;
            }
            self.write(&id, ax, s, e, keys);
            written.push(ax);
        }
        Ok(format!("shake {id}: {} {s}–{e}", written.join(", ")))
    }

    /// The child named by `field` (or `default`) of a switch group.
    fn child(&self, it: &Item, field: &str, default: &str, names: &[String]) -> Result<String> {
        match it.text(field)? {
            Some(name) => check_child(it, field, name, names, None),
            None => check_child(it, "target", default, names, Some(&format!("name yours with \"{field}\""))),
        }
    }

    fn blink(&mut self, it: &Item) -> Result<String> {
        let (id, names) = self.switch_group(it)?;
        let open = self.child(it, "open", "open", &names)?;
        let closed = self.child(it, "closed", "closed", &names)?;
        let half = match it.text("half")? {
            Some(h) => Some(check_child(it, "half", h, &names, None)?),
            None => None,
        };
        let every = match it.whole("every", 2)? {
            Some(v) => v as u32,
            None => self.secs(3.0).max(2),
        };
        let hold = it.whole("hold", 1)?.unwrap_or(3) as u32;
        let seed = it.seed()?;
        let pre = u32::from(half.is_some());
        let (s, e) = self.frames(it, Span::Rest, hold + 2 * pre + 2)?;
        let mut rng = Rng::seeded(&id, seed);
        let mut jitter = || (rng.signed() * every as f64 * 0.2).round() as i64;
        let mut keys = vec![key(s, text_value(&open), Ease::Hold)];
        let mut opened = s as i64;
        let mut c = s as i64 + (every as i64 / 2).max(2) + jitter();
        // first frame of each blink (the half-closed frame when there is one)
        let mut starts: Vec<u32> = Vec::new();
        loop {
            // keep the eyes open at least 2 frames between blinks
            c = c.max(opened + 2 + pre as i64);
            let reopen = c + hold as i64 + pre as i64;
            if reopen > e as i64 {
                break;
            }
            if let Some(h) = &half {
                keys.push(key((c - 1) as u32, text_value(h), Ease::Hold));
            }
            keys.push(key(c as u32, text_value(&closed), Ease::Hold));
            if let Some(h) = &half {
                keys.push(key((c + hold as i64) as u32, text_value(h), Ease::Hold));
            }
            keys.push(key(reopen as u32, text_value(&open), Ease::Hold));
            starts.push((c - pre as i64) as u32);
            opened = reopen;
            c += every as i64 + jitter();
        }
        if starts.is_empty() {
            self.warn(format!("{}: no blink fits in frames {s}–{e} (every {every}); lower \"every\"", it.at));
            self.write(&id, "switch", s, e, keys);
            return Ok(format!("blink {id}: no blinks {s}–{e}"));
        }
        self.write(&id, "switch", s, e, keys);
        let count = starts.len();
        Ok(format!("blink {id}: {count} blink{} at {}", if count == 1 { "" } else { "s" }, frame_list(&starts, 6)))
    }

    fn lipsync(&mut self, it: &Item) -> Result<String> {
        let (id, names) = self.switch_group(it)?;
        let text = it
            .text("text")?
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| it.missing("text", "the spoken line").with_hint("e.g. \"text\": \"Wait for me!\""))?;
        let shapes: Vec<String> = match it.get("shapes") {
            Some(Value::Array(list)) => {
                if !(2..=4).contains(&list.len()) {
                    return Err(it.err("shapes", format!("lipsync needs 2–4 shapes, got {}", list.len())).with_hint("[closed, half, open] or [closed, half, open, round]"));
                }
                let mut out = Vec::with_capacity(list.len());
                for (j, v) in list.iter().enumerate() {
                    let at = format!("shapes[{j}]");
                    let name = v.as_str().ok_or_else(|| it.err(&at, format!("expects a child name, got {}", short(v))))?;
                    out.push(check_child(it, &at, name, &names, None)?);
                }
                out
            }
            Some(v) => return Err(it.err("shapes", format!("\"shapes\" expects child names, got {}", short(v)))),
            None => {
                let mut d = Vec::new();
                for want in ["closed", "half", "open"] {
                    d.push(check_child(it, "target", want, &names, Some("name the mouth's children closed, half and open, or pass \"shapes\""))?);
                }
                if names.iter().any(|c| c == "round") {
                    d.push("round".to_string());
                }
                d
            }
        };
        let units = visemes(text);
        if units.is_empty() {
            return Err(it.err("text", format!("nothing to say in \"{text}\"")).with_hint("give the spoken words"));
        }
        let weight: f64 = units.iter().map(|u| u.1).sum();
        let default_len = ((weight * self.fps / 10.0).round() as u32 + 4).max(self.secs(0.5));
        let (s, e) = self.frames(it, Span::Len(default_len), 4)?;
        let mut keys: Vec<Key> = Vec::new();
        for (f, m) in mouth_keys(&units, s, e) {
            let name = shape_name(m, &shapes);
            if keys.last().and_then(|k| k.value.as_str()) != Some(name) {
                keys.push(key(f, text_value(name), Ease::Hold));
            }
        }
        let changes = keys.len();
        self.write(&id, "switch", s, e, keys);
        Ok(format!("lipsync {id}: {changes} mouth keys {s}–{e}"))
    }

    fn zoom(&mut self, it: &Item) -> Result<String> {
        let t = it.camera_only()?;
        let (s, e) = self.frames(it, Span::Rest, 1)?;
        let ease = it.ease(Ease::EaseInOut)?;
        let id = t.id().to_string();
        let to = it.num("to")?.ok_or_else(|| it.missing("to", "the final zoom, 1 = 100%"))?;
        let from = match it.num("from")? {
            Some(v) => v,
            None => self.number(&id, "zoom", s, 1.0),
        };
        for (field, v) in [("to", to), ("from", from)] {
            if v <= 0.0 {
                return Err(it.err(field, format!("zoom must be > 0, got {v}")).with_hint("1 = 100%, 2 = twice as close"));
            }
        }
        self.write(&id, "zoom", s, e, vec![key(s, n(from), ease), key(e, n(to), Ease::Linear)]);
        Ok(format!("zoom camera: zoom {s}–{e}"))
    }

    fn cycle(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, false, false)?;
        let node = self.node(&t).ok_or_else(|| KaerError::internal("resolved node vanished"))?;
        let prop = match it.text("prop")? {
            Some(p) => p.trim().to_string(),
            None => match node.kind {
                NodeKind::Group { .. } => "switch".to_string(),
                NodeKind::Paint { .. } => "cel".to_string(),
                _ => {
                    return Err(it
                        .err("prop", format!("cycle needs \"prop\" for a {} node", node.type_name()))
                        .with_hint("e.g. \"prop\": \"fill\" with colour values; groups cycle switch, paint layers cycle cel"))
                }
            },
        };
        let spec = props::animatable(node.type_name(), &prop).map_err(|e| e.at(it.path("prop")))?;
        let names: Vec<String> = node.children.iter().filter_map(|c| self.scene.node(c)).map(|c| c.name.clone()).collect();
        let cels = match &node.kind {
            NodeKind::Paint { cels, .. } => cels.len(),
            _ => 0,
        };
        let values: Vec<Value> = match it.get("values") {
            Some(Value::Array(list)) if !list.is_empty() => {
                let mut out = Vec::with_capacity(list.len());
                for (j, v) in list.iter().enumerate() {
                    let at = it.path(&format!("values[{j}]"));
                    let mut checked = props::check_value(spec, v).map_err(|mut e| {
                        e.at = Some(at.clone());
                        e
                    })?;
                    if spec.name == "switch" {
                        let name = checked.as_str().unwrap_or_default().to_string();
                        if !names.contains(&name) {
                            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                            let hint = match props::suggest(&name, &refs) {
                                Some(s) => format!("did you mean \"{s}\"? children: {}", refs.join(", ")),
                                None => format!("children: {}", refs.join(", ")),
                            };
                            return Err(KaerError::invalid(format!("no child named \"{name}\"")).with_hint(hint).at(at));
                        }
                    }
                    if spec.name == "cel" {
                        let c = checked.as_f64().unwrap_or(0.0);
                        if c as usize >= cels.max(1) {
                            self.warn(format!("{at}: cel {c} does not exist yet (the layer has {cels})"));
                        }
                        checked = n(c);
                    }
                    out.push(checked);
                }
                out
            }
            Some(Value::Array(_)) => return Err(it.err("values", "\"values\" is empty").with_hint("e.g. [\"a\", \"b\", \"c\"]")),
            Some(v) => return Err(it.err("values", format!("\"values\" expects an array, got {}", short(v)))),
            None => match spec.name {
                "switch" => names.iter().map(|s| text_value(s)).collect(),
                "cel" if cels > 0 => (0..cels).map(|c| n(c as f64)).collect(),
                _ => return Err(it.missing("values", "the values to step through")),
            },
        };
        let every = it.whole("every", 1)?.unwrap_or(2) as u32;
        let (s, e) = self.frames(it, Span::Rest, 0)?;
        let keys: Vec<Key> =
            (s..=e).step_by(every as usize).enumerate().map(|(k, f)| key(f, values[k % values.len()].clone(), Ease::Hold)).collect();
        let id = t.id().to_string();
        let count = keys.len();
        self.write(&id, spec.name, s, e, keys);
        Ok(format!("cycle {id}: {} × {count} {s}–{e}", spec.name))
    }

    fn spin(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, false, false)?;
        let turns = it.num("turns")?.unwrap_or(1.0);
        if turns.abs() < 1e-9 {
            return Err(it.err("turns", "turns must not be 0").with_hint("1 = one full turn clockwise, -1 counter-clockwise"));
        }
        let (s, e) = self.frames(it, Span::Rest, 1)?;
        let ease = it.ease(Ease::Linear)?;
        let id = t.id().to_string();
        let r0 = self.number(&id, "rotate", s, 0.0);
        self.write(&id, "rotate", s, e, vec![key(s, n(r0), ease), key(e, n(r0 + 360.0 * turns), Ease::Linear)]);
        Ok(format!("spin {id}: rotate {s}–{e}"))
    }

    /// `typewriter`: key the text node's `reveal` from 0 to its character count
    /// (linear, 2 keys). The whole text is laid out from the first frame, so a
    /// centred or end-aligned line stays where it ends up while it types on.
    /// `text` (when it differs) becomes the node's text; an old-style typewriter
    /// track (growing prefixes from "") is removed in favour of the reveal keys.
    fn typewriter(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, false, false)?;
        let node = self.node(&t).ok_or_else(|| KaerError::internal("resolved node vanished"))?;
        if !matches!(node.kind, NodeKind::Text { .. }) {
            return Err(it
                .err("target", format!("typewriter needs a text node; \"{}\" is a {} node", node.name, node.type_name()))
                .with_hint("create one with edit {\"op\":\"create\",\"node\":{\"type\":\"text\",…}}"));
        }
        let id = t.id().to_string();
        let base = self.static_value(&id, "text").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let typed = self.track(&id, "text").and_then(typed_text);
        if typed.is_some() {
            self.clear(&id, "text");
        }
        // a text track that is not a typewriter's stays: it decides what shows
        let keyed = self.animated(&id, "text");
        let shown = match typed {
            // the last prefix is the full text (the base may add trailing spaces)
            Some(full) if !base.strip_prefix(full.as_str()).is_some_and(|rest| rest.trim().is_empty()) => full,
            _ if keyed => {
                let at = it.frame("start")?.unwrap_or(0);
                self.value(&id, "text", at).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| base.clone())
            }
            _ => base.clone(),
        };
        let text: String = it.text("text")?.map(str::to_string).unwrap_or_else(|| shown.clone());
        let letters = text.chars().filter(|c| !c.is_whitespace()).count();
        if letters == 0 {
            return Err(it.err("text", "nothing to type: the text is empty").with_hint("pass \"text\" or give the node some text"));
        }
        let per_char = (self.fps / 12.0).max(0.5);
        let default_len = ((letters as f64 * per_char).round() as u32).max(1);
        let (s, e) = self.frames(it, Span::Len(default_len), 1)?;
        if keyed {
            if text != shown {
                self.write(&id, "text", s, e, vec![key(s, text_value(&text), Ease::Hold)]);
            }
        } else if text != base {
            self.set_static(&id, "text", text_value(&text));
        }
        let total = reveal_len(&text);
        self.write(&id, "reveal", s, e, vec![key(s, n(0.0), Ease::Linear), key(e, n(total as f64), Ease::Linear)]);
        Ok(format!("typewriter {id}: reveal 0→{total} over {s}–{e}"))
    }

    /// `tether`: bake a path's `d` so it spans two moving ends — a sampled
    /// `M p0 Q c p2` every `step` frames, where `c` makes the middle hang `sag`
    /// px below the chord (world space). Ends are read through each node's
    /// parents and keys (camera-independent). Keys a later change to the ends
    /// does not follow: the agent re-runs tether (said in a hint).
    fn tether(&mut self, it: &Item) -> Result<String> {
        let t = it.target(self.scene, false, false)?;
        let id = t.id().to_string();
        let node = self.node(&t).ok_or_else(|| KaerError::internal("resolved node vanished"))?;
        if !matches!(node.kind, NodeKind::Path { .. }) {
            return Err(it
                .err("target", format!("tether needs a path node; \"{}\" is a {} node", node.name, node.type_name()))
                .with_hint("create one: edit {\"op\":\"create\",\"node\":{\"type\":\"path\",\"id\":\"rope\",\"d\":\"M0 0 L1 0\",\"stroke\":{\"color\":\"#333\",\"width\":3}}}"));
        }
        let from = it.end(self.scene, "from")?;
        let to = it.end(self.scene, "to")?;
        for (key, end) in [("from", &from), ("to", &to)] {
            if matches!(end, End::Node { id: e, .. } if *e == id) {
                return Err(it.err(key, format!("{id} cannot be its own end")).with_hint("from/to name the nodes (or points) it joins"));
            }
        }
        let sag = it.num("sag")?.unwrap_or(0.0);
        let step = it.whole("step", 1)?.unwrap_or(1) as u32;
        let (s, e) = self.frames(it, Span::Rest, 0)?;

        let parallax = geom::top_parallax(self.scene, &id);
        for (key, end) in [("from", &from), ("to", &to)] {
            if let End::Node { id: other, .. } = end {
                let p = geom::top_parallax(self.scene, other);
                if (p - parallax).abs() > 1e-9 {
                    self.warn(format!(
                        "{}.{key}: {other} has parallax {} but {id} has {}; the tether joins world positions, so it slips when the camera moves",
                        it.at,
                        geom::fmt_num(p),
                        geom::fmt_num(parallax)
                    ));
                }
            }
        }
        if node.fill.is_some() {
            self.warn(format!("{}: {id} has a fill; set fill \"none\" so the tether reads as a line", it.at));
        }
        if node.stroke.is_none() {
            self.warn(format!("{}: {id} has no stroke, so the tether does not show", it.at));
        }
        let turned = ["rotate", "scale", "scale_x", "scale_y"].iter().any(|p| self.animated(&id, p));
        if node.pivot.is_none() && (node.rotate != 0.0 || node.scale_x != 1.0 || node.scale_y != 1.0 || turned) {
            self.warn(format!("{}: {id} is rotated or scaled around its default pivot, which moves with d; set a pivot or reset rotate/scale", it.at));
        }

        let mut frames: Vec<u32> = (s..=e).step_by(step as usize).collect();
        if frames.last() != Some(&e) {
            frames.push(e);
        }
        let mut samples: Vec<(u32, [f64; 6])> = Vec::with_capacity(frames.len());
        let mut flat: Vec<u32> = Vec::new();
        for &f in &frames {
            let (Some(a), Some(b)) = (self.end_at(&from, f), self.end_at(&to, f)) else { continue };
            let Some(inv) = self.world_at(&id, f).and_then(|(m, _)| m.invert()) else {
                flat.push(f);
                continue;
            };
            let c = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0 + 2.0 * sag);
            let (p0, pc, p2) = (inv.apply(a.0, a.1), inv.apply(c.0, c.1), inv.apply(b.0, b.1));
            samples.push((f, [p0.0, p0.1, pc.0, pc.1, p2.0, p2.1]));
        }
        if !flat.is_empty() {
            let word = if flat.len() == 1 { "frame" } else { "frames" };
            self.warn(format!("{}: {id} is scaled to 0 at {word} {}; no tether keys there", it.at, frame_list(&flat, 6)));
        }
        if samples.is_empty() {
            return Err(it.err("target", format!("{id} has no frame to tether in {s}–{e}")).with_hint("give it a non-zero scale"));
        }
        let keys: Vec<Key> = keep_samples(&samples, TETHER_TOLERANCE)
            .into_iter()
            .map(|i| {
                let (f, v) = samples[i];
                let p: Vec<String> = v.iter().map(|x| geom::fmt_num((x * 100.0).round() / 100.0)).collect();
                key(f, text_value(&format!("M{} {} Q{} {} {} {}", p[0], p[1], p[2], p[3], p[4], p[5])), Ease::Linear)
            })
            .collect();
        let count = keys.len();
        self.write(&id, "d", s, e, keys);
        let hint = "tether keys are baked from where the ends are now; run tether again after changing their motion (sag is a fixed droop in px)";
        if !self.hints.iter().any(|h| h == hint) {
            self.hints.push(hint.to_string());
        }
        Ok(format!("tether {id}: d {s}–{e}, {count} key{}", if count == 1 { "" } else { "s" }))
    }

    /// The node at `frame`: static props with every key applied (this call's
    /// working keys win over the scene's).
    fn node_at(&self, id: &str, frame: u32) -> Option<Node> {
        let mut node = self.scene.node(id)?.clone();
        let mut seen: Vec<&str> = Vec::new();
        for t in self.tracks.iter().chain(&self.scene.tracks) {
            if t.target != id || seen.contains(&t.prop.as_str()) {
                continue;
            }
            seen.push(&t.prop);
            if let Some(v) = anim::value_at(t, frame as f64) {
                let _ = props::set_unchecked(&mut node, &t.prop, v);
            }
        }
        Some(node)
    }

    /// `id`'s local → world (pre-camera) matrix at `frame`, with the node as it is then.
    fn world_at(&self, id: &str, frame: u32) -> Option<(Affine, Node)> {
        let node = self.node_at(id, frame)?;
        let mut m = geom::node_transform(&node);
        let mut parent = node.parent.clone();
        // a parent chain visits each node once; the bound only stops a corrupt cycle
        for _ in 0..self.scene.nodes.len() {
            let Some(p) = parent.as_deref().and_then(|p| self.node_at(p, frame)) else { break };
            m = geom::node_transform(&p).mul(&m);
            parent = p.parent;
        }
        Some((m, node))
    }

    /// World position of a tether end at `frame`.
    fn end_at(&self, end: &End, frame: u32) -> Option<(f64, f64)> {
        match end {
            End::Point([x, y]) => Some((*x, *y)),
            End::Node { id, at } => {
                let (m, node) = self.world_at(id, frame)?;
                let [x, y] = match at {
                    Some(p) => *p,
                    None => node.pivot.unwrap_or_else(|| {
                        geom::content_bounds(self.scene, &node).map(|r| [r.x + r.w / 2.0, r.y + r.h / 2.0]).unwrap_or([0.0, 0.0])
                    }),
                };
                Some(m.apply(x, y))
            }
        }
    }
}

/// Indices of the samples worth keys: an interior sample is dropped when the
/// straight line between its kept neighbours stays within `tol` of every
/// sample it skips (all six numbers), so still or steady stretches need two keys.
fn keep_samples(samples: &[(u32, [f64; 6])], tol: f64) -> Vec<usize> {
    let n = samples.len();
    if n <= 2 {
        return (0..n).collect();
    }
    let mut keep = vec![0];
    let mut anchor = 0;
    for i in 1..n - 1 {
        let (fa, va) = samples[anchor];
        let (fb, vb) = samples[i + 1];
        let fits = (anchor + 1..=i).all(|j| {
            let (fj, vj) = samples[j];
            let t = (fj - fa) as f64 / (fb - fa).max(1) as f64;
            (0..6).all(|k| (va[k] + (vb[k] - va[k]) * t - vj[k]).abs() <= tol)
        });
        if !fits {
            keep.push(i);
            anchor = i;
        }
    }
    keep.push(n - 1);
    keep
}

/// `name` must be one of the switch group's children; errors point at `field`.
fn check_child(it: &Item, field: &str, name: &str, names: &[String], extra: Option<&str>) -> Result<String> {
    if names.iter().any(|c| c == name) {
        return Ok(name.to_string());
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut hint = match props::suggest(name, &refs) {
        Some(s) => format!("did you mean \"{s}\"? children: {}", refs.join(", ")),
        None => format!("children: {}", refs.join(", ")),
    };
    if let Some(x) = extra {
        hint.push_str("; ");
        hint.push_str(x);
    }
    Err(it.err(field, format!("the switch group has no child named \"{name}\"")).with_hint(hint))
}

// ─────────────────────────── lipsync ───────────────────────────

/// Mouth positions; `Round*` fall back to half/open when there is no round shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mouth {
    Closed,
    Half,
    Open,
    RoundHalf,
    RoundOpen,
}

/// The child name for a mouth position given [closed, half, open, round?]
/// (two shapes: [closed, open]).
fn shape_name(m: Mouth, shapes: &[String]) -> &str {
    let closed = shapes.first().map(String::as_str).unwrap_or("closed");
    let (half, open) = match shapes.len() {
        0 | 1 => (closed, closed),
        2 => (shapes[1].as_str(), shapes[1].as_str()),
        _ => (shapes[1].as_str(), shapes[2].as_str()),
    };
    let round = shapes.get(3).map(String::as_str);
    match m {
        Mouth::Closed => closed,
        Mouth::Half => half,
        Mouth::Open => open,
        Mouth::RoundHalf => round.unwrap_or(half),
        Mouth::RoundOpen => round.unwrap_or(open),
    }
}

/// Vowel of each hiragana from U+3041 to U+3096 (`x` = small tsu, `n` = ん).
const HIRAGANA_VOWELS: &[u8; 86] = b"aaiiuueeooaaiiuueeooaaiiuueeooaaiixuueeooaiueoaaaiiiuuueeeoooaiueoaauuooaiueoaaieonuae";
/// Small kana that change the previous mora's vowel (ぁぃぅぇぉゃゅょゎ).
const SMALL_KANA: [u32; 9] = [0x3041, 0x3043, 0x3045, 0x3047, 0x3049, 0x3083, 0x3085, 0x3087, 0x308E];

/// (vowel class, is small) for hiragana and katakana.
fn kana(c: char) -> Option<(u8, bool)> {
    let mut cp = c as u32;
    if (0x30F7..=0x30FA).contains(&cp) {
        return Some((b"aieo"[(cp - 0x30F7) as usize], false));
    }
    if (0x30A1..=0x30F6).contains(&cp) {
        cp -= 0x60;
    }
    if (0x3041..=0x3096).contains(&cp) {
        Some((HIRAGANA_VOWELS[(cp - 0x3041) as usize], SMALL_KANA.contains(&cp)))
    } else {
        None
    }
}

fn vowel_mouth(v: u8) -> Mouth {
    match v {
        b'a' => Mouth::Open,
        b'o' => Mouth::RoundOpen,
        b'u' => Mouth::RoundHalf,
        b'x' | b'n' => Mouth::Closed,
        _ => Mouth::Half,
    }
}

fn push_unit(out: &mut Vec<(Mouth, f64)>, m: Mouth, w: f64) {
    match out.last_mut() {
        Some(last) if last.0 == m => last.1 += w,
        _ => out.push((m, w)),
    }
}

/// Latin letters: (mouth, weight, is a vowel). a/o open, e/i/y half, u round
/// half; w round, m/b/p closed, f/v half, other consonants half (short).
fn latin(ch: char) -> Option<(Mouth, f64, bool)> {
    Some(match ch {
        'a' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'æ' => (Mouth::Open, 1.0, true),
        'o' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => (Mouth::RoundOpen, 1.0, true),
        'u' | 'ù' | 'ú' | 'û' | 'ü' => (Mouth::RoundHalf, 0.9, true),
        'e' | 'è' | 'é' | 'ê' | 'ë' | 'i' | 'ì' | 'í' | 'î' | 'ï' | 'y' => (Mouth::Half, 0.9, true),
        'w' => (Mouth::RoundHalf, 0.6, false),
        'm' | 'b' | 'p' => (Mouth::Closed, 0.7, false),
        'f' | 'v' => (Mouth::Half, 0.6, false),
        c if c.is_ascii_alphabetic() => (Mouth::Half, 0.5, false),
        _ => return None,
    })
}

/// How open a vowel reads: 1 half (e, i, u), 2 open (a, o).
fn openness(m: Mouth) -> u8 {
    match m {
        Mouth::Closed => 0,
        Mouth::Half | Mouth::RoundHalf => 1,
        Mouth::Open | Mouth::RoundOpen => 2,
    }
}

/// Longest a consonant cluster between two like vowels holds, in units.
const CLUSTER_MAX: f64 = 0.8;

/// Push the consonants waiting since the last vowel. Between two vowels that
/// read alike (`prev`, `next` openness) the cluster would melt into them, so it
/// becomes one short contrasting unit: closed between half vowels, half
/// between open ones. Clusters with m/b/p stay as they are (closed lips).
fn flush_cluster(out: &mut Vec<(Mouth, f64)>, cluster: &mut Vec<(Mouth, f64)>, prev: Option<u8>, next: Option<u8>) {
    let lips = cluster.iter().any(|u| u.0 == Mouth::Closed);
    match (prev, next) {
        (Some(a), Some(b)) if a == b && a > 0 && !cluster.is_empty() && !lips => {
            let w: f64 = cluster.iter().map(|u| u.1).sum();
            push_unit(out, if a == 1 { Mouth::Closed } else { Mouth::Half }, w.min(CLUSTER_MAX));
        }
        _ => {
            for &(m, w) in cluster.iter() {
                push_unit(out, m, w);
            }
        }
    }
    cluster.clear();
}

/// Text → weighted mouth units: Latin letters as [`latin`] (a consonant
/// cluster between like vowels contrasts with them, see [`flush_cluster`]),
/// pauses closed. Kana map by their vowel. Leading and trailing pauses are
/// dropped.
fn visemes(text: &str) -> Vec<(Mouth, f64)> {
    let mut out: Vec<(Mouth, f64)> = Vec::new();
    let mut flip = false;
    // Latin consonants since the last vowel, and that vowel's openness
    let mut cluster: Vec<(Mouth, f64)> = Vec::new();
    let mut last_vowel: Option<u8> = None;
    for ch in text.chars().flat_map(char::to_lowercase) {
        if let Some((m, w, vowel)) = latin(ch) {
            if vowel {
                let open = openness(m);
                flush_cluster(&mut out, &mut cluster, last_vowel, Some(open));
                push_unit(&mut out, m, w);
                last_vowel = Some(open);
            } else {
                cluster.push((m, w));
            }
            continue;
        }
        flush_cluster(&mut out, &mut cluster, None, None);
        last_vowel = None;
        if let Some((v, small)) = kana(ch) {
            let m = vowel_mouth(v);
            if small {
                if let Some(last) = out.last_mut() {
                    if last.0 != Mouth::Closed {
                        last.0 = m;
                        continue;
                    }
                }
            }
            push_unit(&mut out, m, if m == Mouth::Closed { 0.6 } else { 1.0 });
            continue;
        }
        let (m, w) = match ch {
            'ー' | '〜' | '~' => {
                if let Some(last) = out.last_mut() {
                    last.1 += 1.0;
                }
                continue;
            }
            ' ' | '\t' | '\u{3000}' | '・' => (Mouth::Closed, 0.5),
            ',' | ';' | ':' | '、' | '-' | '–' | '—' => (Mouth::Closed, 1.5),
            '.' | '!' | '?' | '…' | '。' | '！' | '？' | '\n' | '\r' => (Mouth::Closed, 2.0),
            c if c.is_ascii_digit() => (Mouth::Open, 1.2),
            c if c.is_alphabetic() => {
                flip = !flip;
                (if flip { Mouth::Open } else { Mouth::Half }, 1.0)
            }
            _ => continue,
        };
        push_unit(&mut out, m, w);
    }
    flush_cluster(&mut out, &mut cluster, None, None);
    while out.first().is_some_and(|u| u.0 == Mouth::Closed) {
        out.remove(0);
    }
    while out.last().is_some_and(|u| u.0 == Mouth::Closed) {
        out.pop();
    }
    out
}

/// Lay mouth units over `[s, e]`: closed at `s`, one shape per 2-frame window
/// (on twos, so every shape holds ≥ 2 frames), closed again by `e`.
fn mouth_keys(units: &[(Mouth, f64)], s: u32, e: u32) -> Vec<(u32, Mouth)> {
    let mut segs: Vec<(Mouth, f64, f64)> = Vec::with_capacity(units.len() + 2);
    let mut acc = 0.0;
    for &(m, w) in std::iter::once(&(Mouth::Closed, 1.0)).chain(units).chain(std::iter::once(&(Mouth::Closed, 1.0))) {
        segs.push((m, acc, acc + w));
        acc += w;
    }
    let span = (e - s) as f64;
    let at = |t: f64| s as f64 + t / acc * span;
    let mut keys = vec![(s, Mouth::Closed)];
    let mut f = s + 2;
    while f < e {
        let (w0, w1) = (f as f64, (f + 2).min(e) as f64);
        let mut best = (Mouth::Closed, 0.0);
        for &(m, a, b) in &segs {
            let overlap = at(b).min(w1) - at(a).max(w0);
            if overlap > best.1 + 1e-9 {
                best = (m, overlap);
            }
        }
        if keys.last().map(|k| k.1) != Some(best.0) {
            keys.push((f, best.0));
        }
        f += 2;
    }
    // end closed, at least 2 frames after the previous change
    while let Some(&(lf, m)) = keys.last() {
        if m == Mouth::Closed {
            break;
        }
        if e - lf >= 2 || keys.len() == 1 {
            keys.push((e, Mouth::Closed));
            break;
        }
        keys.pop();
    }
    keys
}

/// `23, 61, 98` — at most `max` frames, then `+N more`.
/// The full text of an old-style typewriter track — keys of growing prefixes
/// starting from "" — else `None`.
fn typed_text(track: &Track) -> Option<String> {
    let [first, _, ..] = track.keys.as_slice() else { return None };
    if first.value.as_str() != Some("") {
        return None;
    }
    let mut prev = "";
    for k in &track.keys {
        let s = k.value.as_str().filter(|s| s.starts_with(prev))?;
        prev = s;
    }
    (!prev.is_empty()).then(|| prev.to_string())
}

fn frame_list(frames: &[u32], max: usize) -> String {
    let mut out: Vec<String> = frames.iter().take(max).map(u32::to_string).collect();
    if frames.len() > max {
        out.push(format!("+{} more", frames.len() - max));
    }
    out.join(", ")
}

/// JSON for error messages, cut to 60 characters.
fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 60 {
        let cut: String = s.chars().take(60).collect();
        format!("{cut}…")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_table_lines_up() {
        assert_eq!(kana('あ'), Some((b'a', false)));
        assert_eq!(kana('ん'), Some((b'n', false)));
        assert_eq!(kana('ょ'), Some((b'o', true)));
        assert_eq!(kana('ゖ'), Some((b'e', false)));
        assert_eq!(kana('カ'), Some((b'a', false)));
        assert_eq!(kana('ッ'), Some((b'x', false)));
        assert_eq!(kana('ヴ'), Some((b'u', false)));
        assert_eq!(kana('x'), None);
    }

    #[test]
    fn visemes_trim_pauses() {
        let v = visemes("  Mama!  ");
        assert_eq!(v.first().map(|u| u.0), Some(Mouth::Open));
        assert_eq!(v.last().map(|u| u.0), Some(Mouth::Open));
        assert!(visemes("...").is_empty());
        assert!(!visemes("きょうは").is_empty());
    }

    /// Shapes the mouth takes while speaking (between the first and last key).
    fn spoken(keys: &[(u32, Mouth)]) -> Vec<Mouth> {
        keys[1..keys.len() - 1].iter().map(|k| k.1).collect()
    }

    #[test]
    fn consonants_between_like_vowels_contrast() {
        use Mouth::*;
        // every letter of "fireflies" reads half: r and fl now close briefly
        assert_eq!(visemes("fireflies").iter().map(|u| u.0).collect::<Vec<_>>(), [Half, Closed, Half, Closed, Half]);
        for (frames, text) in [(14, "fireflies"), (20, "fireflies"), (24, "Look, fireflies!")] {
            let keys = mouth_keys(&visemes(text), 0, frames);
            let shapes = spoken(&keys);
            assert!(shapes.len() >= 3, "{text} over {frames}: {keys:?}");
            for w in keys.windows(2) {
                assert!(w[1].0 >= w[0].0 + 2, "on twos: {keys:?}");
            }
        }
        // m/b/p close on every one
        assert_eq!(visemes("mama"), [(Open, 1.0), (Closed, 0.7), (Open, 1.0)]);
        assert_eq!(spoken(&mouth_keys(&visemes("mama"), 0, 16)), [Open, Closed, Open]);
        // between open vowels a cluster is one short half
        assert_eq!(visemes("astra"), [(Open, 1.0), (Half, CLUSTER_MAX), (Open, 1.0)]);
        assert_eq!(visemes("amra"), [(Open, 1.0), (Closed, 0.7), (Half, 0.5), (Open, 1.0)]);
        // different vowels already contrast: consonants keep their shapes
        assert_eq!(visemes("ati").iter().map(|u| u.0).collect::<Vec<_>>(), [Open, Half]);
        // kana are unchanged
        assert_eq!(visemes("きょうは"), [(RoundOpen, 1.0), (RoundHalf, 1.0), (Open, 1.0)]);
        assert_eq!(visemes("いっぱい"), [(Half, 1.0), (Closed, 0.6), (Open, 1.0), (Half, 1.0)]);
        assert_eq!(visemes("ラーメン"), [(Open, 2.0), (Half, 1.0)]);
    }

    #[test]
    fn mouth_keys_hold_two_frames() {
        let keys = mouth_keys(&visemes("Wait for me!"), 10, 40);
        assert_eq!(keys.first(), Some(&(10, Mouth::Closed)));
        assert_eq!(keys.last().map(|k| k.1), Some(Mouth::Closed));
        for w in keys.windows(2) {
            assert!(w[1].0 >= w[0].0 + 2, "{keys:?}");
            assert_ne!(w[0].1, w[1].1);
        }
    }
}
