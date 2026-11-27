//! Parse and check a `paint` call's work items (scene px) before any pixel is
//! touched, so a bad item fails the whole call with a located error.

use crate::args::{kind_of, Args};
use kaer_core::color::{parse_color, Rgba};
use kaer_core::props::suggest;
use kaer_core::{Gradient, KaerError, Result};
use kaer_render::paint::{Brush, BrushPreset, MAX_EXPAND};
use serde_json::{Map, Value};

/// Most strokes one call may carry.
pub(crate) const MAX_STROKES: usize = 2_000;
/// Most fills one call may carry.
pub(crate) const MAX_FILLS: usize = 200;
/// Most polygons one call may carry.
pub(crate) const MAX_POLYGONS: usize = 500;
/// Most points one stroke or polygon may carry.
pub(crate) const MAX_POINTS: usize = 20_000;
/// Largest brush diameter, px.
pub(crate) const MAX_SIZE: f64 = 4096.0;
/// Largest polygon `feather`, px.
pub(crate) const MAX_FEATHER: f64 = kaer_render::paint::MAX_FEATHER as f64;
/// Default fill tolerance.
pub(crate) const DEFAULT_TOLERANCE: f64 = 0.15;
/// Default `expand` for fills that sample the merged image (tucks flats under ink).
pub(crate) const MERGED_EXPAND: u32 = 2;

const STROKE_FIELDS: &[&str] = &["brush", "points", "color", "size", "opacity", "flow", "hardness", "spacing", "smoothing"];
const FILL_FIELDS: &[&str] = &["x", "y", "color", "tolerance", "expand", "sample"];
const POLYGON_FIELDS: &[&str] = &["points", "color", "opacity", "feather"];
const GRADIENT_FIELDS: &[&str] = &["type", "stops", "x1", "y1", "x2", "y2", "cx", "cy", "r", "fx", "fy", "units", "spread", "rect"];
/// `order` words: the kinds, singular forms included.
const ORDER_WORDS: &[&str] = &["clear", "gradient", "fills", "polygons", "strokes", "fill", "polygon", "stroke"];

/// One brush stroke in scene px.
#[derive(Clone, Debug)]
pub(crate) struct StrokeReq {
    /// Brush with its size in scene px (scaled to layer px when painting).
    pub brush: Brush,
    /// `[x, y, pressure]`; pressure −1 when the point carried none.
    pub points: Vec<[f64; 3]>,
}

/// One flood fill; the seed is in scene px.
#[derive(Clone, Debug)]
pub(crate) struct FillReq {
    pub x: f64,
    pub y: f64,
    pub color: Rgba,
    pub tolerance: f32,
    pub expand: u32,
    /// Regions come from a render of the scene without this layer.
    pub merged: bool,
}

/// One filled polygon; points are in scene px.
#[derive(Clone, Debug)]
pub(crate) struct PolygonReq {
    pub points: Vec<[f64; 2]>,
    pub color: Rgba,
    pub opacity: f32,
    /// Soft edge, scene px (0 = crisp, anti-aliased).
    pub feather: f64,
}

/// The gradient to paint and its optional scene-px rect.
#[derive(Clone, Debug)]
pub(crate) struct GradientReq {
    pub gradient: Gradient,
    pub rect: Option<[f64; 4]>,
}

/// What `clear` asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ClearReq {
    None,
    All,
    Rect([f64; 4]),
}

/// One work item of a call, in run order (indexes into the item lists).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Step {
    Clear,
    Gradient,
    Fill(usize),
    Polygon(usize),
    Stroke(usize),
}

impl Step {
    /// `fills[2]`-style name (as `order` spells it).
    fn label(self) -> String {
        match self {
            Step::Clear => "clear".into(),
            Step::Gradient => "gradient".into(),
            Step::Fill(i) => format!("fills[{i}]"),
            Step::Polygon(i) => format!("polygons[{i}]"),
            Step::Stroke(i) => format!("strokes[{i}]"),
        }
    }
}

/// Everything one `paint` call does; `steps` is the run order (default clear →
/// gradient → fills → polygons → strokes, or the call's `order`).
#[derive(Clone, Debug)]
pub(crate) struct PaintRequest {
    pub clear: ClearReq,
    pub gradient: Option<GradientReq>,
    pub fills: Vec<FillReq>,
    pub polygons: Vec<PolygonReq>,
    pub strokes: Vec<StrokeReq>,
    pub steps: Vec<Step>,
}

impl PaintRequest {
    /// Parse `clear`, `gradient`, `fills`, `polygons`, `strokes` and `order`.
    pub(crate) fn parse(args: &Args) -> Result<PaintRequest> {
        let clear = parse_clear(args.get("clear"))?;
        let gradient = match args.get("gradient") {
            Some(v) => Some(parse_gradient(v).map_err(|e| e.at("gradient"))?),
            None => None,
        };
        let fills = match args.array("fills")? {
            Some(list) => {
                if list.len() > MAX_FILLS {
                    return Err(KaerError::invalid(format!("too many fills ({}; max {MAX_FILLS})", list.len()))
                        .with_hint("split them over several calls")
                        .at("fills"));
                }
                list.iter().enumerate().map(|(i, f)| parse_fill(f).map_err(|e| e.at(format!("fills[{i}]")))).collect::<Result<Vec<_>>>()?
            }
            None => Vec::new(),
        };
        let polygons = match args.array("polygons")? {
            Some(list) => {
                if list.len() > MAX_POLYGONS {
                    return Err(KaerError::invalid(format!("too many polygons ({}; max {MAX_POLYGONS})", list.len()))
                        .with_hint("split them over several calls")
                        .at("polygons"));
                }
                list.iter().enumerate().map(|(i, g)| parse_polygon(g).map_err(|e| e.at(format!("polygons[{i}]")))).collect::<Result<Vec<_>>>()?
            }
            None => Vec::new(),
        };
        let strokes = match args.array("strokes")? {
            Some(list) => {
                if list.len() > MAX_STROKES {
                    return Err(KaerError::invalid(format!("too many strokes ({}; max {MAX_STROKES})", list.len()))
                        .with_hint("split them over several calls")
                        .at("strokes"));
                }
                list.iter().enumerate().map(|(i, s)| parse_stroke(s).map_err(|e| e.at(format!("strokes[{i}]")))).collect::<Result<Vec<_>>>()?
            }
            None => Vec::new(),
        };
        let mut req = PaintRequest { clear, gradient, fills, polygons, strokes, steps: Vec::new() };
        req.steps = match args.get("order") {
            None | Some(Value::Null) => req.default_steps(),
            Some(v) => req.parse_order(v)?,
        };
        Ok(req)
    }

    /// Every item, in the default order: clear → gradient → fills → polygons → strokes.
    fn default_steps(&self) -> Vec<Step> {
        let mut out = Vec::with_capacity(2 + self.fills.len() + self.polygons.len() + self.strokes.len());
        if self.clear != ClearReq::None {
            out.push(Step::Clear);
        }
        if self.gradient.is_some() {
            out.push(Step::Gradient);
        }
        out.extend((0..self.fills.len()).map(Step::Fill));
        out.extend((0..self.polygons.len()).map(Step::Polygon));
        out.extend((0..self.strokes.len()).map(Step::Stroke));
        out
    }

    /// `order`: `["strokes", "fills"]`, or single items and ranges
    /// (`"strokes[0]"`, `"fills[1-3]"`). Every item runs exactly once.
    fn parse_order(&self, v: &Value) -> Result<Vec<Step>> {
        let Value::Array(list) = v else {
            return Err(KaerError::invalid(format!("expected a list, got {}", kind_of(v))).with_hint("e.g. [\"strokes\", \"fills\"] (outline, then fill it)").at("order"));
        };
        let mut steps: Vec<Step> = Vec::new();
        for (k, word) in list.iter().enumerate() {
            let at = format!("order[{k}]");
            let Some(s) = word.as_str() else {
                return Err(KaerError::invalid(format!("expected a string, got {}", kind_of(word))).with_hint("e.g. \"strokes\" or \"fills[0]\"").at(at));
            };
            for step in self.order_word(s).map_err(|e| e.at(at.clone()))? {
                if steps.contains(&step) {
                    return Err(KaerError::invalid(format!("{} is listed twice", step.label())).with_hint("each item runs once").at(at));
                }
                steps.push(step);
            }
        }
        let missing: Vec<String> = self.default_steps().into_iter().filter(|s| !steps.contains(s)).map(Step::label).collect();
        if !missing.is_empty() {
            let shown = missing.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
            let more = if missing.len() > 6 { format!(" +{} more", missing.len() - 6) } else { String::new() };
            return Err(KaerError::invalid(format!("order leaves out {shown}{more}"))
                .with_hint("list every item once: kinds (\"strokes\", \"fills\") or items (\"strokes[0]\", \"fills[1-2]\")")
                .at("order"));
        }
        Ok(steps)
    }

    /// The steps one `order` word names.
    fn order_word(&self, word: &str) -> Result<Vec<Step>> {
        let w = word.trim().to_ascii_lowercase();
        let (kind, range) = match w.split_once('[') {
            Some((k, rest)) => {
                let inner = rest.strip_suffix(']').ok_or_else(|| bad_word(word))?;
                let (a, b) = inner.split_once('-').unwrap_or((inner, inner));
                let a: usize = a.trim().parse().map_err(|_| bad_word(word))?;
                let b: usize = b.trim().parse().map_err(|_| bad_word(word))?;
                if b < a {
                    return Err(bad_word(word));
                }
                (k.trim().to_string(), Some((a, b)))
            }
            None => (w.clone(), None),
        };
        let (len, make): (usize, fn(usize) -> Step) = match kind.as_str() {
            "clear" | "gradient" => {
                let present = if kind == "clear" { self.clear != ClearReq::None } else { self.gradient.is_some() };
                if range.is_some() {
                    return Err(bad_word(word));
                }
                if !present {
                    return Err(KaerError::invalid(format!("order names {kind}, but the call has none")).with_hint(format!("pass {kind} or drop it from order")));
                }
                return Ok(vec![if kind == "clear" { Step::Clear } else { Step::Gradient }]);
            }
            "fills" | "fill" => (self.fills.len(), Step::Fill),
            "polygons" | "polygon" => (self.polygons.len(), Step::Polygon),
            "strokes" | "stroke" => (self.strokes.len(), Step::Stroke),
            _ => return Err(bad_word(word)),
        };
        match range {
            None => Ok((0..len).map(make).collect()),
            Some((_, b)) if b >= len => {
                let plural_kind = if kind.ends_with('s') { kind.clone() } else { format!("{kind}s") };
                let have = if len == 0 { format!("the call has no {plural_kind}") } else { format!("{plural_kind} are 0–{}", len - 1) };
                Err(KaerError::invalid(format!("no {plural_kind}[{b}]: {have}")).with_hint("indexes count from 0 in each list"))
            }
            Some((a, b)) => Ok((a..=b).map(make).collect()),
        }
    }

    /// True when the call paints nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// "2 fills, 12 strokes" style list of what was asked for.
    pub(crate) fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match self.clear {
            ClearReq::None => {}
            ClearReq::All => parts.push("clear".into()),
            ClearReq::Rect(_) => parts.push("clear rect".into()),
        }
        if self.gradient.is_some() {
            parts.push("gradient".into());
        }
        if !self.fills.is_empty() {
            parts.push(plural(self.fills.len(), "fill", "fills"));
        }
        if !self.polygons.is_empty() {
            parts.push(plural(self.polygons.len(), "polygon", "polygons"));
        }
        if !self.strokes.is_empty() {
            let count = |p: BrushPreset| self.strokes.iter().filter(|s| s.brush.preset == p).count();
            let erasing = count(BrushPreset::Eraser);
            let blurring = count(BrushPreset::Blur);
            let painting = self.strokes.len() - erasing - blurring;
            if painting > 0 {
                parts.push(plural(painting, "stroke", "strokes"));
            }
            if erasing > 0 {
                parts.push(plural(erasing, "eraser stroke", "eraser strokes"));
            }
            if blurring > 0 {
                parts.push(plural(blurring, "blur stroke", "blur strokes"));
            }
        }
        parts.join(", ")
    }
}

/// An `order` word that does not parse.
fn bad_word(word: &str) -> KaerError {
    let base = word.split('[').next().unwrap_or(word).trim().to_ascii_lowercase();
    let usage = "use clear, gradient, fills, polygons, strokes, one item (\"strokes[0]\") or a range (\"fills[1-3]\")";
    let hint = match suggest(&base, ORDER_WORDS) {
        Some(s) if s != base => format!("did you mean \"{s}\"? {usage}"),
        _ => usage.to_string(),
    };
    KaerError::invalid(format!("unknown order item \"{word}\"")).with_hint(hint)
}

/// `1 fill` / `3 fills`.
pub(crate) fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn object<'a>(v: &'a Value, example: &str) -> Result<&'a Map<String, Value>> {
    v.as_object().ok_or_else(|| KaerError::invalid(format!("expected an object, got {}", kind_of(v))).with_hint(format!("e.g. {example}")))
}

fn known(obj: &Map<String, Value>, fields: &[&str]) -> Result<()> {
    for k in obj.keys() {
        if !fields.contains(&k.as_str()) {
            let hint = match suggest(k, fields) {
                Some(s) => format!("did you mean \"{s}\"? fields: {}", fields.join(", ")),
                None => format!("fields: {}", fields.join(", ")),
            };
            return Err(KaerError::invalid(format!("unknown field \"{k}\"")).with_hint(hint).at(k.as_str()));
        }
    }
    Ok(())
}

/// Optional finite number field.
fn num(obj: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() => Ok(Some(n)),
            _ => Err(KaerError::invalid(format!("expected a number, got {}", kind_of(v))).at(key)),
        },
    }
}

/// Optional number in 0–1.
fn unit(obj: &Map<String, Value>, key: &str) -> Result<Option<f32>> {
    match num(obj, key)? {
        Some(n) if !(0.0..=1.0).contains(&n) => Err(KaerError::invalid(format!("\"{key}\" must be between 0 and 1, got {n}")).at(key)),
        other => Ok(other.map(|n| n as f32)),
    }
}

fn color(obj: &Map<String, Value>, key: &str, default: &str) -> Result<Rgba> {
    match obj.get(key) {
        None | Some(Value::Null) => parse_color(default),
        Some(Value::String(s)) => parse_color(s).map_err(|e| e.at(key)),
        Some(v) => Err(KaerError::invalid(format!("expected a colour string, got {}", kind_of(v))).with_hint("e.g. \"#3b5b8a\"").at(key)),
    }
}

fn parse_stroke(v: &Value) -> Result<StrokeReq> {
    let obj = object(v, r##"{"brush":"round","color":"#333","size":12,"points":[[10,10],[200,40]]}"##)?;
    known(obj, STROKE_FIELDS)?;
    let preset = match obj.get("brush") {
        None | Some(Value::Null) => BrushPreset::Round,
        Some(Value::String(s)) => BrushPreset::parse(s).ok_or_else(|| {
            let hint = match suggest(s, BrushPreset::NAMES) {
                Some(g) => format!("did you mean \"{g}\"? brushes: {}", BrushPreset::NAMES.join(", ")),
                None => format!("brushes: {}", BrushPreset::NAMES.join(", ")),
            };
            KaerError::invalid(format!("unknown brush \"{s}\"")).with_hint(hint).at("brush")
        })?,
        Some(v) => return Err(KaerError::invalid(format!("expected a brush name, got {}", kind_of(v))).at("brush")),
    };
    let points = parse_points(obj.get("points"))?;
    let size = match num(obj, "size")? {
        Some(s) if s <= 0.0 || s > MAX_SIZE => {
            return Err(KaerError::invalid(format!("\"size\" must be > 0 and ≤ {MAX_SIZE}, got {s}"))
                .with_hint("brush diameter in scene px")
                .at("size"))
        }
        Some(s) => s as f32,
        None => preset.default_size(),
    };
    let mut brush = Brush::preset(preset, size, color(obj, "color", "#000000")?);
    if let Some(o) = unit(obj, "opacity")? {
        brush.opacity = o;
    }
    if let Some(f) = unit(obj, "flow")? {
        brush.flow = f;
    }
    if let Some(h) = unit(obj, "hardness")? {
        brush.hardness = h;
    }
    if let Some(s) = unit(obj, "smoothing")? {
        brush.smoothing = s;
    }
    if let Some(sp) = num(obj, "spacing")? {
        if sp <= 0.0 || sp > 10.0 {
            return Err(KaerError::invalid(format!("\"spacing\" must be > 0 and ≤ 10, got {sp}"))
                .with_hint("dab spacing as a share of the size, e.g. 0.1")
                .at("spacing"));
        }
        brush.spacing = sp as f32;
    }
    Ok(StrokeReq { brush, points })
}

fn parse_points(v: Option<&Value>) -> Result<Vec<[f64; 3]>> {
    let list = match v {
        Some(Value::Array(list)) if !list.is_empty() => list,
        Some(Value::Array(_)) | None | Some(Value::Null) => {
            return Err(KaerError::invalid("a stroke needs \"points\"").with_hint("[[x, y], [x, y, pressure 0–1], …] in scene px").at("points"))
        }
        Some(v) => return Err(KaerError::invalid(format!("expected [[x, y, pressure?], …], got {}", kind_of(v))).at("points")),
    };
    if list.len() > MAX_POINTS {
        return Err(KaerError::invalid(format!("too many points ({}; max {MAX_POINTS})", list.len())).with_hint("split the stroke").at("points"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (j, p) in list.iter().enumerate() {
        let nums: Option<Vec<f64>> = p.as_array().and_then(|a| a.iter().map(|n| n.as_f64().filter(|n| n.is_finite())).collect());
        match nums.as_deref() {
            Some([x, y]) => out.push([*x, *y, -1.0]),
            Some([x, y, pr]) => out.push([*x, *y, pr.clamp(0.0, 1.0)]),
            _ => {
                return Err(KaerError::invalid(format!("a point is [x, y] or [x, y, pressure], got {}", short(p))).at(format!("points[{j}]")));
            }
        }
    }
    Ok(out)
}

fn parse_fill(v: &Value) -> Result<FillReq> {
    let obj = object(v, r##"{"x":640,"y":410,"color":"#f2c9a0","sample":"merged"}"##)?;
    known(obj, FILL_FIELDS)?;
    let x = num(obj, "x")?.ok_or_else(|| KaerError::invalid("missing \"x\"").with_hint("seed point in scene px").at("x"))?;
    let y = num(obj, "y")?.ok_or_else(|| KaerError::invalid("missing \"y\"").with_hint("seed point in scene px").at("y"))?;
    let merged = match obj.get("sample") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) if s == "layer" => false,
        Some(Value::String(s)) if s == "merged" => true,
        Some(other) => {
            let got = other.as_str().map(str::to_string).unwrap_or_else(|| short(other));
            return Err(KaerError::invalid(format!("unknown sample \"{got}\""))
                .with_hint("layer (this layer's pixels) or merged (all other layers)")
                .at("sample"));
        }
    };
    let tolerance = match num(obj, "tolerance")? {
        Some(t) if !(0.0..=1.0).contains(&t) => {
            return Err(KaerError::invalid(format!("\"tolerance\" must be between 0 and 1, got {t}")).at("tolerance"));
        }
        Some(t) => t,
        None => DEFAULT_TOLERANCE,
    };
    let expand = match num(obj, "expand")? {
        Some(e) if e < 0.0 => return Err(KaerError::invalid(format!("\"expand\" must be ≥ 0, got {e}")).at("expand")),
        Some(e) => (e.round() as u32).min(MAX_EXPAND),
        None if merged => MERGED_EXPAND,
        None => 0,
    };
    Ok(FillReq { x, y, color: color(obj, "color", "#000000")?, tolerance: tolerance as f32, expand, merged })
}

fn parse_polygon(v: &Value) -> Result<PolygonReq> {
    let obj = object(v, r##"{"points":[[0,600],[400,380],[800,600]],"color":"#2b2d4a"}"##)?;
    known(obj, POLYGON_FIELDS)?;
    let list = match obj.get("points") {
        Some(Value::Array(list)) => list,
        None | Some(Value::Null) => {
            return Err(KaerError::invalid("a polygon needs \"points\"").with_hint("[[x, y], [x, y], [x, y], …] in scene px; it closes itself").at("points"))
        }
        Some(other) => return Err(KaerError::invalid(format!("expected [[x, y], …], got {}", kind_of(other))).at("points")),
    };
    if list.len() < 3 {
        return Err(KaerError::invalid(format!("a polygon needs at least 3 points, got {}", list.len()))
            .with_hint("[[x, y], [x, y], [x, y], …] in scene px; it closes itself")
            .at("points"));
    }
    if list.len() > MAX_POINTS {
        return Err(KaerError::invalid(format!("too many points ({}; max {MAX_POINTS})", list.len())).with_hint("split the polygon").at("points"));
    }
    let mut points = Vec::with_capacity(list.len());
    for (j, p) in list.iter().enumerate() {
        match crate::args::nums::<2>(p) {
            Some(xy) => points.push(xy),
            None => return Err(KaerError::invalid(format!("a point is [x, y], got {}", short(p))).at(format!("points[{j}]"))),
        }
    }
    let feather = match num(obj, "feather")? {
        Some(f) if !(0.0..=MAX_FEATHER).contains(&f) => {
            return Err(KaerError::invalid(format!("\"feather\" must be 0–{MAX_FEATHER}, got {f}")).with_hint("soft edge in scene px; 0 = crisp").at("feather"))
        }
        Some(f) => f,
        None => 0.0,
    };
    Ok(PolygonReq { points, color: color(obj, "color", "#000000")?, opacity: unit(obj, "opacity")?.unwrap_or(1.0), feather })
}

fn parse_gradient(v: &Value) -> Result<GradientReq> {
    let obj = object(v, r##"{"type":"linear","stops":[[0,"#ffd9a8"],[1,"#6b5ca5"]]}"##)?;
    known(obj, GRADIENT_FIELDS)?;
    let rect = match obj.get("rect") {
        None | Some(Value::Null) => None,
        Some(r) => Some(rect4(r).map_err(|e| e.at("rect"))?),
    };
    let mut g = obj.clone();
    g.remove("rect");
    match g.get("stops") {
        Some(Value::Array(s)) if !s.is_empty() => {}
        _ => return Err(KaerError::invalid("a gradient needs \"stops\"").with_hint("[[0, \"#ffd9a8\"], [1, \"#6b5ca5\"]]").at("stops")),
    }
    let gradient: Gradient = serde_json::from_value(Value::Object(g)).map_err(|e| {
        KaerError::invalid(format!("bad gradient: {e}"))
            .with_hint("{\"type\":\"linear\",\"stops\":[[0,\"#fff\"],[1,\"#000\"]],\"x1\":0,\"y1\":0,\"x2\":0,\"y2\":1}")
    })?;
    for (i, s) in gradient.stops.iter().enumerate() {
        parse_color(&s.color).map_err(|e| e.at(format!("stops[{i}]")))?;
    }
    Ok(GradientReq { gradient, rect })
}

fn parse_clear(v: Option<&Value>) -> Result<ClearReq> {
    match v {
        None | Some(Value::Bool(false)) => Ok(ClearReq::None),
        Some(Value::Bool(true)) => Ok(ClearReq::All),
        Some(r @ Value::Array(_)) => rect4(r).map(ClearReq::Rect).map_err(|e| e.at("clear")),
        Some(other) => Err(KaerError::invalid(format!("expected true or [x, y, w, h], got {}", kind_of(other))).at("clear")),
    }
}

/// `[x, y, w, h]` with w, h > 0.
fn rect4(v: &Value) -> Result<[f64; 4]> {
    match crate::args::nums::<4>(v) {
        Some(r) if r[2] > 0.0 && r[3] > 0.0 => Ok(r),
        _ => Err(KaerError::invalid(format!("expected [x, y, w, h] with w and h > 0, got {}", short(v)))),
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 48 {
        format!("{}…", s.chars().take(48).collect::<String>())
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(v: Value) -> Args {
        Args::new(v).unwrap()
    }

    #[test]
    fn parses_items_in_scene_px() {
        let r = PaintRequest::parse(&args(json!({
            "strokes": [{"brush": "pencil", "color": "#222", "size": 4, "points": [[1, 2], [3, 4, 0.5]]}],
            "fills": [{"x": 5, "y": 6, "sample": "merged"}],
            "gradient": {"stops": [[0, "#fff"], [1, "#000"]], "rect": [0, 0, 10, 10]},
            "clear": [0, 0, 4, 4],
        })))
        .unwrap();
        assert_eq!(r.strokes[0].brush.preset, BrushPreset::Pencil);
        assert_eq!(r.strokes[0].points, vec![[1.0, 2.0, -1.0], [3.0, 4.0, 0.5]]);
        assert!(r.fills[0].merged);
        assert_eq!(r.fills[0].expand, MERGED_EXPAND);
        assert_eq!(r.gradient.as_ref().unwrap().rect, Some([0.0, 0.0, 10.0, 10.0]));
        assert_eq!(r.clear, ClearReq::Rect([0.0, 0.0, 4.0, 4.0]));
        assert_eq!(r.describe(), "clear rect, gradient, 1 fill, 1 stroke");
    }

    #[test]
    fn errors_are_located() {
        let e = PaintRequest::parse(&args(json!({"strokes": [{"points": [[0, 0]]}, {"brush": "pensil", "points": [[0, 0]]}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("strokes[1].brush"));
        assert!(e.hint.unwrap().contains("pencil"));
        let e = PaintRequest::parse(&args(json!({"strokes": [{"points": [[0, 0], [1]]}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("strokes[0].points[1]"));
        let e = PaintRequest::parse(&args(json!({"fills": [{"x": 1, "y": 2, "color": "nope"}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("fills[0].color"));
        let e = PaintRequest::parse(&args(json!({"gradient": {"stops": [[0, "#fff"], [1, "bad"]]}}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("gradient.stops[1]"));
        let e = PaintRequest::parse(&args(json!({"clear": [0, 0, 0, 5]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("clear"));
        let e = PaintRequest::parse(&args(json!({"strokes": [{"points": [[0, 0]], "opacity": 2}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("strokes[0].opacity"));
    }

    fn mixed(order: Option<Value>) -> Result<PaintRequest> {
        let mut v = json!({
            "strokes": [{"points": [[0, 0], [9, 9]]}, {"brush": "blur", "points": [[1, 1]]}],
            "fills": [{"x": 5, "y": 5}],
            "polygons": [{"points": [[0, 0], [10, 0], [5, 8]], "color": "#123", "feather": 2}],
        });
        if let Some(o) = order {
            v["order"] = o;
        }
        PaintRequest::parse(&args(v))
    }

    #[test]
    fn polygons_parse_and_run_between_fills_and_strokes() {
        let r = mixed(None).unwrap();
        assert_eq!(r.steps, vec![Step::Fill(0), Step::Polygon(0), Step::Stroke(0), Step::Stroke(1)]);
        assert_eq!(r.describe(), "1 fill, 1 polygon, 1 stroke, 1 blur stroke");
        assert_eq!((r.polygons[0].points.len(), r.polygons[0].feather, r.polygons[0].opacity), (3, 2.0, 1.0));
        let e = PaintRequest::parse(&args(json!({"polygons": [{"points": [[0, 0], [1, 1]]}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("polygons[0].points"));
        let e = PaintRequest::parse(&args(json!({"polygons": [{"points": [[0, 0], [1, 1], [2]]}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("polygons[0].points[2]"));
        let e = PaintRequest::parse(&args(json!({"polygons": [{"points": [[0, 0], [1, 1], [2, 0]], "feather": -1}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("polygons[0].feather"));
        let e = PaintRequest::parse(&args(json!({"polygons": [{"points": [[0, 0], [1, 1], [2, 0]], "colour": "#fff"}]}))).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("polygons[0].colour"));
    }

    #[test]
    fn order_runs_kinds_items_and_ranges() {
        let steps = |o: Value| mixed(Some(o)).unwrap().steps;
        assert_eq!(steps(json!(["strokes", "fills", "polygons"])), vec![Step::Stroke(0), Step::Stroke(1), Step::Fill(0), Step::Polygon(0)]);
        assert_eq!(steps(json!(["stroke[1]", "polygon", "fills[0]", "strokes[0-0]"])), vec![Step::Stroke(1), Step::Polygon(0), Step::Fill(0), Step::Stroke(0)]);
        assert_eq!(steps(json!(["Polygons", "strokes[0-1]", "fills"]))[0], Step::Polygon(0));
        let err = |o: Value| mixed(Some(o)).unwrap_err();
        let e = err(json!(["strokes", "fills"]));
        assert_eq!(e.at.as_deref(), Some("order"));
        assert!(e.message.contains("leaves out polygons[0]"), "{}", e.message);
        let e = err(json!(["strokes", "strokes[0]", "fills", "polygons"]));
        assert_eq!((e.at.as_deref(), e.message.as_str()), (Some("order[1]"), "strokes[0] is listed twice"));
        let e = err(json!(["strokes[0-5]", "fills", "polygons"]));
        assert_eq!(e.at.as_deref(), Some("order[0]"));
        assert!(e.message.contains("strokes are 0–1"), "{}", e.message);
        let e = err(json!(["stroks", "fills", "polygons"]));
        assert!(e.hint.unwrap().contains("did you mean \"strokes\""));
        let e = err(json!(["clear", "strokes", "fills", "polygons"]));
        assert_eq!(e.at.as_deref(), Some("order[0]"));
        let e = err(json!("strokes"));
        assert_eq!(e.at.as_deref(), Some("order"));
        // clear and gradient can move too
        let r = PaintRequest::parse(&args(json!({"clear": true, "strokes": [{"points": [[0, 0]]}], "order": ["strokes", "clear"]}))).unwrap();
        assert_eq!(r.steps, vec![Step::Stroke(0), Step::Clear]);
    }
}
