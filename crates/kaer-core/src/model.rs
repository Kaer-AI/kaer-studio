//! The document model. JSON shapes here ARE the agent-facing language
//! (see docs/SCENE.md), so field names are short, flat and SVG-flavoured.
//!
//! Coordinates are pixels, origin top-left of the scene frame, +y down,
//! angles in degrees clockwise. Frames are 0-based.

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub type NodeId = String;
pub type SceneId = String;
pub type ProjectId = String;
/// Content hash of an asset (lowercase hex blake3, 32 chars).
pub type AssetHash = String;

/// Paint layers are stored as square tiles of this many pixels.
pub const TILE_SIZE: u32 = 256;
/// Target name used by tracks that animate the scene camera.
pub const CAMERA_TARGET: &str = "camera";

fn one() -> f64 {
    1.0
}
fn yes() -> bool {
    true
}
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn is_one(v: &f64) -> bool {
    *v == 1.0
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_true(v: &bool) -> bool {
    *v
}

// ───────────────────────────── scene ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneKind {
    /// A single image: painting, design, character sheet, background.
    #[default]
    Still,
    /// A timed shot that belongs to the film, in storyboard order.
    Shot,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShotStatus {
    #[default]
    Todo,
    Wip,
    Review,
    Done,
}

/// Storyboard metadata for a shot. Free text, all optional.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShotMeta {
    /// Display number such as "3" or "3A". Defaults to storyboard position.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub number: String,
    /// What happens on screen.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    /// Spoken lines, "NAME: line" per line. Used for subtitles.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub dialogue: String,
    /// Camera direction ("slow push in", "pan left").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub camera: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub status: ShotStatus,
}

/// 2D camera. `x`,`y` is the world point shown at the frame centre.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    #[serde(default = "one")]
    pub zoom: f64,
    #[serde(default)]
    pub rotate: f64,
}

impl Camera {
    pub fn centered(width: u32, height: u32) -> Self {
        Camera { x: width as f64 / 2.0, y: height as f64 / 2.0, zoom: 1.0, rotate: 0.0 }
    }
    pub fn is_identity_for(&self, width: u32, height: u32) -> bool {
        self.x == width as f64 / 2.0 && self.y == height as f64 / 2.0 && self.zoom == 1.0 && self.rotate == 0.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: SceneId,
    pub name: String,
    #[serde(default)]
    pub kind: SceneKind,
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    /// Length in frames. Stills are 1.
    #[serde(default = "default_duration")]
    pub duration: u32,
    /// Frame background colour; `None` = transparent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    pub camera: Camera,
    #[serde(default)]
    pub shot: ShotMeta,
    /// Storyboard sort key (ascending).
    #[serde(default)]
    pub order: i64,
    /// Monotonic revision, bumped by every committed transaction.
    #[serde(default)]
    pub rev: u64,
    /// Top-level nodes, bottom → top.
    #[serde(default)]
    pub roots: Vec<NodeId>,
    #[serde(default)]
    pub nodes: IndexMap<NodeId, Node>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub meta: Map<String, Value>,
}

fn default_fps() -> u32 {
    24
}
fn default_duration() -> u32 {
    1
}

impl Scene {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: SceneKind, width: u32, height: u32, fps: u32) -> Self {
        let duration = if kind == SceneKind::Shot { fps.max(1) * 3 } else { 1 };
        Scene {
            id: id.into(),
            name: name.into(),
            kind,
            width,
            height,
            fps,
            duration,
            background: Some("#ffffff".into()),
            camera: Camera::centered(width, height),
            shot: ShotMeta::default(),
            order: 0,
            rev: 0,
            roots: Vec::new(),
            nodes: IndexMap::new(),
            tracks: Vec::new(),
            meta: Map::new(),
        }
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }
    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.get_mut(id)
    }

    /// Children of `parent` (or the top level when `None`), bottom → top.
    pub fn children_of(&self, parent: Option<&str>) -> &[NodeId] {
        match parent {
            None => &self.roots,
            Some(p) => self.nodes.get(p).map(|n| n.children.as_slice()).unwrap_or(&[]),
        }
    }

    pub fn children_of_mut(&mut self, parent: Option<&str>) -> Option<&mut Vec<NodeId>> {
        match parent {
            None => Some(&mut self.roots),
            Some(p) => self.nodes.get_mut(p).map(|n| &mut n.children),
        }
    }

    /// Position of `id` among its siblings.
    pub fn index_in_parent(&self, id: &str) -> Option<usize> {
        let parent = self.nodes.get(id)?.parent.clone();
        self.children_of(parent.as_deref()).iter().position(|c| c == id)
    }

    /// `id` and every node below it, depth-first, parent before children.
    pub fn subtree_ids(&self, id: &str) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![id.to_string()];
        while let Some(cur) = stack.pop() {
            if let Some(n) = self.nodes.get(&cur) {
                out.push(cur.clone());
                for c in n.children.iter().rev() {
                    stack.push(c.clone());
                }
            }
        }
        out
    }

    /// Every node in paint order (bottom → top, parents before children).
    pub fn walk(&self) -> Vec<NodeId> {
        let mut out = Vec::with_capacity(self.nodes.len());
        for r in &self.roots {
            out.extend(self.subtree_ids(r));
        }
        out
    }

    /// Name path from the top, e.g. `/hana/head/mouth`.
    pub fn path_of(&self, id: &str) -> String {
        let mut parts = Vec::new();
        let mut cur = self.nodes.get(id);
        while let Some(n) = cur {
            parts.push(n.name.clone());
            cur = n.parent.as_deref().and_then(|p| self.nodes.get(p));
        }
        parts.reverse();
        format!("/{}", parts.join("/"))
    }

    pub fn is_ancestor(&self, maybe_ancestor: &str, of: &str) -> bool {
        let mut cur = self.nodes.get(of).and_then(|n| n.parent.clone());
        while let Some(p) = cur {
            if p == maybe_ancestor {
                return true;
            }
            cur = self.nodes.get(&p).and_then(|n| n.parent.clone());
        }
        false
    }

    pub fn track(&self, target: &str, prop: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.target == target && t.prop == prop)
    }
    pub fn tracks_of<'a>(&'a self, target: &'a str) -> impl Iterator<Item = &'a Track> + 'a {
        self.tracks.iter().filter(move |t| t.target == target)
    }

    pub fn seconds(&self) -> f64 {
        self.duration as f64 / self.fps.max(1) as f64
    }
}

// ───────────────────────────── nodes ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub fn is_normal(&self) -> bool {
        *self == BlendMode::Normal
    }
    pub fn css(&self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Multiply => "multiply",
            BlendMode::Screen => "screen",
            BlendMode::Overlay => "overlay",
            BlendMode::Darken => "darken",
            BlendMode::Lighten => "lighten",
            BlendMode::ColorDodge => "color-dodge",
            BlendMode::ColorBurn => "color-burn",
            BlendMode::HardLight => "hard-light",
            BlendMode::SoftLight => "soft-light",
            BlendMode::Difference => "difference",
            BlendMode::Exclusion => "exclusion",
            BlendMode::Hue => "hue",
            BlendMode::Saturation => "saturation",
            BlendMode::Color => "color",
            BlendMode::Luminosity => "luminosity",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillRule {
    #[default]
    Nonzero,
    Evenodd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineCap {
    Butt,
    #[default]
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineJoin {
    Miter,
    #[default]
    Round,
    Bevel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientUnits {
    /// 0..1 relative to the shape's bounding box (default).
    #[default]
    Box,
    /// Local pixel coordinates of the node.
    User,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

/// A gradient stop. Accepts `[offset, "color"]` or `{"offset":..,"color":..}`; writes the pair form.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub offset: f64,
    pub color: String,
}

impl Serialize for Stop {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        (self.offset, &self.color).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Stop {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Pair(f64, String),
            Obj { offset: f64, color: String },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Pair(offset, color) => Stop { offset, color },
            Repr::Obj { offset, color } => Stop { offset, color },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    #[serde(rename = "type", default)]
    pub kind: GradientKind,
    pub stops: Vec<Stop>,
    #[serde(default)]
    pub units: GradientUnits,
    #[serde(default)]
    pub spread: Spread,
    // linear (defaults: top → bottom)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x1: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y1: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y2: Option<f64>,
    // radial (defaults: centred, r = 0.5)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cx: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cy: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fy: Option<f64>,
}

impl Gradient {
    /// Resolved linear endpoints (x1, y1, x2, y2). Default: vertical, top to bottom.
    pub fn linear_points(&self) -> (f64, f64, f64, f64) {
        (self.x1.unwrap_or(0.0), self.y1.unwrap_or(0.0), self.x2.unwrap_or(0.0), self.y2.unwrap_or(1.0))
    }
    /// Resolved radial geometry (cx, cy, r, fx, fy). Default: centred, r 0.5.
    pub fn radial_geometry(&self) -> (f64, f64, f64, f64, f64) {
        let cx = self.cx.unwrap_or(0.5);
        let cy = self.cy.unwrap_or(0.5);
        (cx, cy, self.r.unwrap_or(0.5), self.fx.unwrap_or(cx), self.fy.unwrap_or(cy))
    }
}

/// A fill: a CSS colour string or a gradient. "No fill" is `Option::None` on the node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Paint {
    Color(String),
    Gradient(Gradient),
}

impl Paint {
    pub fn as_color(&self) -> Option<&str> {
        match self {
            Paint::Color(c) => Some(c),
            Paint::Gradient(_) => None,
        }
    }
}

/// `Option<Paint>` that writes `"none"` for no paint and reads `"none"`, `null` or absent as none.
pub mod opt_paint {
    use super::Paint;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Paint>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            None => s.serialize_str("none"),
            Some(p) => p.serialize(s),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Paint>, D::Error> {
        let v: Option<Paint> = Option::deserialize(d)?;
        Ok(match v {
            Some(Paint::Color(c)) if c.trim().eq_ignore_ascii_case("none") || c.trim().is_empty() => None,
            other => other,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stroke {
    pub color: Paint,
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dash: Vec<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub dash_offset: f64,
}

impl Default for Stroke {
    fn default() -> Self {
        Stroke { color: Paint::Color("#000000".into()), width: 2.0, cap: LineCap::Round, join: LineJoin::Round, dash: vec![], dash_offset: 0.0 }
    }
}

/// Accepts `"#000"` (width 2) or a full object.
impl<'de> Deserialize<'de> for Stroke {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Full {
            #[serde(default = "black")]
            color: Paint,
            #[serde(default = "two")]
            width: f64,
            #[serde(default)]
            cap: LineCap,
            #[serde(default)]
            join: LineJoin,
            #[serde(default)]
            dash: Vec<f64>,
            #[serde(default)]
            dash_offset: f64,
        }
        fn black() -> Paint {
            Paint::Color("#000000".into())
        }
        fn two() -> f64 {
            2.0
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Color(String),
            Full(Full),
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Color(c) => Stroke { color: Paint::Color(c), ..Stroke::default() },
            Repr::Full(f) => Stroke { color: f.color, width: f.width, cap: f.cap, join: f.join, dash: f.dash, dash_offset: f.dash_offset },
        })
    }
}

/// `Option<Stroke>` that writes `"none"` for no stroke and reads `"none"`, `null` or absent as none.
pub mod opt_stroke {
    use super::Stroke;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    pub fn serialize<S: Serializer>(v: &Option<Stroke>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            None => s.serialize_str("none"),
            Some(p) => p.serialize(s),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Stroke>, D::Error> {
        let v = Value::deserialize(d)?;
        match &v {
            Value::Null => Ok(None),
            Value::String(s) if s.trim().eq_ignore_ascii_case("none") || s.trim().is_empty() => Ok(None),
            _ => Stroke::deserialize(v).map(Some).map_err(serde::de::Error::custom),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    #[serde(default)]
    pub dx: f64,
    #[serde(default = "four")]
    pub dy: f64,
    #[serde(default = "eight")]
    pub blur: f64,
    #[serde(default = "shadow_color")]
    pub color: String,
}

fn four() -> f64 {
    4.0
}
fn eight() -> f64 {
    8.0
}
fn shadow_color() -> String {
    "#00000066".into()
}

/// One drawing of a paint layer. Tiles are keyed `"tx,ty"` (tile column, row).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cel {
    pub id: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tiles: BTreeMap<String, AssetHash>,
}

impl Cel {
    pub fn tile_key(tx: u32, ty: u32) -> String {
        format!("{tx},{ty}")
    }
    pub fn parse_tile_key(key: &str) -> Option<(u32, u32)> {
        let (a, b) = key.split_once(',')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    }
}

fn default_font() -> String {
    "Inter, Helvetica, Arial, sans-serif".into()
}
fn default_text_size() -> f64 {
    48.0
}
fn default_weight() -> u32 {
    400
}
fn default_line_height() -> f64 {
    1.2
}

/// Kind-specific data. Serialized flat into the node with `"type"` as the tag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    /// Container. `mask`: the first child is an alpha mask for the rest.
    /// `switch`: only the child with this name is drawn (replacement animation).
    Group {
        #[serde(default, skip_serializing_if = "is_false")]
        mask: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        switch: Option<String>,
    },
    /// Box from local (0,0) to (w,h); `r` rounds the corners.
    Rect {
        w: f64,
        h: f64,
        #[serde(default, skip_serializing_if = "is_zero")]
        r: f64,
    },
    /// Ellipse centred on local (0,0).
    Ellipse { rx: f64, ry: f64 },
    /// SVG path data in local coordinates.
    Path {
        d: String,
        #[serde(default)]
        fill_rule: FillRule,
    },
    /// Text block; local (0,0) is the top-left of the first line (top-centre for
    /// `align: middle`, top-right for `end`). `\n` breaks lines.
    Text {
        text: String,
        #[serde(default = "default_font")]
        font: String,
        #[serde(default = "default_text_size")]
        size: f64,
        #[serde(default = "default_weight")]
        weight: u32,
        #[serde(default, skip_serializing_if = "is_false")]
        italic: bool,
        #[serde(default)]
        align: TextAlign,
        #[serde(default = "default_line_height")]
        line_height: f64,
        #[serde(default, skip_serializing_if = "is_zero")]
        letter_spacing: f64,
        /// Characters shown, for typing on (`None` = all); see [`reveal_cut`].
        /// Hidden characters keep their place, so the line does not move.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reveal: Option<f64>,
    },
    /// Raster image asset drawn from local (0,0) to (w,h).
    Image { asset: AssetHash, w: f64, h: f64 },
    /// Raster paint layer, `w`×`h` pixels, drawn from local (0,0). Holds one or
    /// more cels (drawings); `cel` picks the one shown (animate it for frame-by-frame).
    Paint {
        w: u32,
        h: u32,
        #[serde(default)]
        cels: Vec<Cel>,
        #[serde(default)]
        cel: u32,
    },
}

impl NodeKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            NodeKind::Group { .. } => "group",
            NodeKind::Rect { .. } => "rect",
            NodeKind::Ellipse { .. } => "ellipse",
            NodeKind::Path { .. } => "path",
            NodeKind::Text { .. } => "text",
            NodeKind::Image { .. } => "image",
            NodeKind::Paint { .. } => "paint",
        }
    }
    pub fn is_group(&self) -> bool {
        matches!(self, NodeKind::Group { .. })
    }
    /// Kinds that take `fill`/`stroke`.
    pub fn is_shape(&self) -> bool {
        matches!(self, NodeKind::Rect { .. } | NodeKind::Ellipse { .. } | NodeKind::Path { .. } | NodeKind::Text { .. })
    }
    pub const TYPES: &'static [&'static str] = &["group", "rect", "ellipse", "path", "text", "image", "paint"];
}

/// Characters a text node's `reveal` counts: every char of `text` except line breaks.
pub fn reveal_len(text: &str) -> usize {
    text.chars().filter(|c| !matches!(c, '\n' | '\r')).count()
}

/// How many characters of `text` a `reveal` value shows, when it hides some:
/// ⌊max(reveal, 0)⌋ counted as in [`reveal_len`]. `None` when `reveal` is unset
/// or covers every character (the text draws in full).
pub fn reveal_cut(text: &str, reveal: Option<f64>) -> Option<usize> {
    // NaN → 0 (max ignores NaN); huge values saturate
    let shown = reveal?.max(0.0).floor() as usize;
    (shown < reveal_len(text)).then_some(shown)
}

/// A layer in the scene tree. Serialized flat: common props, kind props and
/// `"type"` side by side, e.g. `{"id":"sun","type":"ellipse","x":300,"y":200,"rx":80,"ry":80,"fill":"#ffcc33"}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<NodeId>,
    /// Child ids bottom → top (groups only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<NodeId>,
    #[serde(flatten)]
    pub kind: NodeKind,

    // transform: translate(x,y) · translate(pivot) · rotate · scale · translate(-pivot)
    #[serde(default, skip_serializing_if = "is_zero")]
    pub x: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub y: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotate: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale_x: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale_y: f64,
    /// Rotation/scale origin in local coordinates. `None` = centre of the node's own geometry
    /// (groups: local (0,0); the edit layer stores an explicit pivot when it creates a group).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 2]>,

    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
    pub blend: BlendMode,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// Top-level nodes only: share of the camera motion this layer follows.
    /// 1 = moves with the world (default), 0 = pinned to the screen, 0.3 = far background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallax: Option<f64>,

    // style (shapes and text)
    #[serde(default, with = "opt_paint", skip_serializing_if = "Option::is_none")]
    pub fill: Option<Paint>,
    #[serde(default, with = "opt_stroke", skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,

    // effects
    /// Gaussian blur, standard deviation in px.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blur: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,

    /// Free-form notes and tags for agents and tools (`{"role":"mouth"}`).
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub meta: Map<String, Value>,
}

impl Node {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: NodeKind) -> Self {
        Node {
            id: id.into(),
            name: name.into(),
            parent: None,
            children: Vec::new(),
            kind,
            x: 0.0,
            y: 0.0,
            rotate: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            pivot: None,
            opacity: 1.0,
            blend: BlendMode::Normal,
            visible: true,
            locked: false,
            parallax: None,
            fill: None,
            stroke: None,
            blur: 0.0,
            shadow: None,
            meta: Map::new(),
        }
    }
    pub fn group(id: impl Into<String>, name: impl Into<String>) -> Self {
        Node::new(id, name, NodeKind::Group { mask: false, switch: None })
    }
    pub fn type_name(&self) -> &'static str {
        self.kind.type_name()
    }
    pub fn is_group(&self) -> bool {
        self.kind.is_group()
    }
}

// ─────────────────────────── animation ───────────────────────────

/// Easing from a key to the next one. Written as CSS-style strings:
/// `linear`, `hold` (alias `step`), `ease`, `ease-in`, `ease-out`, `ease-in-out`,
/// `back-in`, `back-out`, `back-in-out`, `elastic-out`, `bounce-out`, `cubic-bezier(x1,y1,x2,y2)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ease {
    #[default]
    Linear,
    Hold,
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
    BackIn,
    BackOut,
    BackInOut,
    ElasticOut,
    BounceOut,
    Bezier(f64, f64, f64, f64),
}

impl Ease {
    pub const NAMES: &'static [&'static str] = &[
        "linear", "hold", "ease", "ease-in", "ease-out", "ease-in-out", "back-in", "back-out", "back-in-out", "elastic-out", "bounce-out",
        "cubic-bezier(x1,y1,x2,y2)",
    ];

    pub fn parse(s: &str) -> Option<Ease> {
        let t = s.trim().to_ascii_lowercase().replace('_', "-");
        Some(match t.as_str() {
            "linear" | "" => Ease::Linear,
            "hold" | "step" | "steps" | "constant" => Ease::Hold,
            "ease" => Ease::Ease,
            "ease-in" | "in" | "in-quad" | "ease-in-quad" | "in-cubic" | "ease-in-cubic" => Ease::EaseIn,
            "ease-out" | "out" | "out-quad" | "ease-out-quad" | "out-cubic" | "ease-out-cubic" => Ease::EaseOut,
            "ease-in-out" | "in-out" | "in-out-quad" | "in-out-cubic" | "ease-in-out-cubic" | "smooth" => Ease::EaseInOut,
            "back-in" | "ease-in-back" => Ease::BackIn,
            "back-out" | "ease-out-back" | "overshoot" => Ease::BackOut,
            "back-in-out" | "ease-in-out-back" => Ease::BackInOut,
            "elastic-out" | "elastic" | "ease-out-elastic" => Ease::ElasticOut,
            "bounce-out" | "bounce" | "ease-out-bounce" => Ease::BounceOut,
            _ => {
                let inner = t.strip_prefix("cubic-bezier(")?.strip_suffix(')')?;
                let v: Vec<f64> = inner.split(',').map(|p| p.trim().parse::<f64>()).collect::<Result<_, _>>().ok()?;
                if v.len() != 4 {
                    return None;
                }
                Ease::Bezier(v[0], v[1], v[2], v[3])
            }
        })
    }

    pub fn name(&self) -> String {
        match self {
            Ease::Linear => "linear".into(),
            Ease::Hold => "hold".into(),
            Ease::Ease => "ease".into(),
            Ease::EaseIn => "ease-in".into(),
            Ease::EaseOut => "ease-out".into(),
            Ease::EaseInOut => "ease-in-out".into(),
            Ease::BackIn => "back-in".into(),
            Ease::BackOut => "back-out".into(),
            Ease::BackInOut => "back-in-out".into(),
            Ease::ElasticOut => "elastic-out".into(),
            Ease::BounceOut => "bounce-out".into(),
            Ease::Bezier(a, b, c, d) => format!("cubic-bezier({a},{b},{c},{d})"),
        }
    }
    pub fn is_linear(&self) -> bool {
        *self == Ease::Linear
    }
}

impl Serialize for Ease {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for Ease {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ease::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown ease \"{s}\"; use one of: {}", Ease::NAMES.join(", "))))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub frame: u32,
    pub value: Value,
    #[serde(default, skip_serializing_if = "Ease::is_linear")]
    pub ease: Ease,
}

/// Keyframes for one property of one node (or of the camera when `target == "camera"`).
/// Keys are kept sorted by frame, one key per frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub target: String,
    pub prop: String,
    pub keys: Vec<Key>,
}

// ─────────────────────────── project ───────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        ProjectSettings { width: 1920, height: 1080, fps: 24, background: Some("#ffffff".into()) }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub colors: Vec<Swatch>,
}

/// A sound placed on the film timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub id: String,
    pub name: String,
    pub asset: AssetHash,
    /// Film frame where the clip starts.
    pub start: u32,
    /// Skip this much of the source (ms).
    #[serde(default)]
    pub offset_ms: u32,
    /// Play at most this long (ms); `None` = to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    #[serde(default)]
    pub gain_db: f64,
}

/// The film: every `shot` scene in storyboard order, plus audio and subtitles.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Film {
    #[serde(default)]
    pub audio: Vec<AudioClip>,
    /// Burn shot dialogue in as subtitles when exporting the film.
    #[serde(default)]
    pub subtitles: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub id: ProjectId,
    pub name: String,
    /// Unix ms.
    pub created: i64,
    pub updated: i64,
    #[serde(default)]
    pub settings: ProjectSettings,
    #[serde(default)]
    pub film: Film,
    #[serde(default)]
    pub palettes: Vec<Palette>,
    /// Free text: logline, synopsis, style notes. Agents read this first.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brief: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub meta: Map<String, Value>,
}

/// A reusable piece (character, prop, background) saved from a scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Top-level node ids of the saved piece.
    pub roots: Vec<NodeId>,
    pub nodes: IndexMap<NodeId, Node>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    /// Bounding box at save time `[x, y, w, h]` in the source scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<AssetHash>,
    pub created: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Image,
    Audio,
    Video,
    /// Internal paint-layer tile.
    Tile,
    File,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetMeta {
    pub hash: AssetHash,
    pub kind: AssetKind,
    pub mime: String,
    #[serde(default)]
    pub name: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Where it came from: `import:/path`, `url:https://…`, `ext:server/tool`, `render`, `paint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub created: i64,
}

// ─────────────────────────── history ───────────────────────────

/// One committed change: what an author did in one tool call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Txn {
    /// Assigned by the store (0 before it is saved).
    #[serde(default)]
    pub id: i64,
    pub scene: SceneId,
    /// Display name of who did it: "You", "Claude Code", "Assistant".
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub summary: String,
    /// Unix ms.
    pub ts: i64,
    pub ops: Vec<crate::ops::Op>,
    pub inverse: Vec<crate::ops::Op>,
    pub rev_before: u64,
    pub rev_after: u64,
    #[serde(default)]
    pub undone: bool,
    /// Where on the frame the change happened (for agent cursors), scene px.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<[f64; 2]>,
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn node_roundtrip_is_flat() {
        let n: Node = serde_json::from_value(json!({
            "id": "sun", "name": "sun", "type": "ellipse", "x": 300, "y": 200, "rx": 80, "ry": 80, "fill": "#ffcc33"
        }))
        .unwrap();
        assert_eq!(n.kind, NodeKind::Ellipse { rx: 80.0, ry: 80.0 });
        assert_eq!(n.fill, Some(Paint::Color("#ffcc33".into())));
        let v = serde_json::to_value(&n).unwrap();
        assert_eq!(v["type"], "ellipse");
        assert_eq!(v["rx"], 80.0);
        assert_eq!(v["stroke"], Value::Null); // absent
    }

    #[test]
    fn stroke_shorthand_and_none() {
        let n: Node = serde_json::from_value(json!({"id":"a","name":"a","type":"path","d":"M0 0L10 10","stroke":"#123","fill":"none"})).unwrap();
        assert_eq!(n.stroke.as_ref().unwrap().width, 2.0);
        assert!(n.fill.is_none());
        let n: Node = serde_json::from_value(json!({"id":"a","name":"a","type":"rect","w":1,"h":1,"stroke":null})).unwrap();
        assert!(n.stroke.is_none());
    }

    #[test]
    fn gradient_stops_both_forms() {
        let p: Paint = serde_json::from_value(json!({"type":"linear","stops":[[0,"#fff"],{"offset":1,"color":"#000"}]})).unwrap();
        match p {
            Paint::Gradient(g) => {
                assert_eq!(g.stops.len(), 2);
                assert_eq!(g.linear_points(), (0.0, 0.0, 0.0, 1.0));
            }
            _ => panic!("expected gradient"),
        }
    }

    #[test]
    fn ease_parse() {
        assert_eq!(Ease::parse("ease-in-out"), Some(Ease::EaseInOut));
        assert_eq!(Ease::parse("step"), Some(Ease::Hold));
        assert_eq!(Ease::parse("cubic-bezier(0.2, 0, 0, 1)"), Some(Ease::Bezier(0.2, 0.0, 0.0, 1.0)));
        assert_eq!(Ease::parse("wobble"), None);
    }
}
