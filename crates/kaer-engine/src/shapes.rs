//! `draw` shapes and ink strokes (docs/TOOLS.md `draw`).
//!
//! [`shape_nodes`] turns `shapes` items into node JSON ready for
//! `kaer_core::edit::EditOp::Create` (most kinds are one `path` node whose `x`,`y`
//! is the shape's centre and whose `d` is local; a bubble is a group of its body
//! path and a centred text node). [`parse_ink`] checks `ink` strokes; the engine
//! outlines them with `kaer_render::ink::ink_path` and wraps the result with
//! [`InkStroke::node`]. Everything is deterministic: jittered shapes use `seed`.

use crate::pathdata::{polar, PathData, Rng};
use kaer_core::color::parse_color;
use kaer_core::error::{KaerError, Result};
use kaer_core::geom::estimate_text_size;
use kaer_core::ids;
use kaer_core::props;
use serde_json::{json, Map, Value};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Every shape kind `draw` can generate.
pub const SHAPE_KINDS: [&str; 10] = ["star", "polygon", "burst", "speed_lines", "bubble", "arrow", "ring", "sparkle", "heart", "sunburst"];

/// Bubble body styles: rounded rect, ellipse, spiky shout, cloud with a trail of puffs.
pub const BUBBLE_STYLES: [&str; 4] = ["speech", "oval", "shout", "thought"];

/// Ink stroke fields (anything else must be a path node prop such as `opacity` or `name`).
pub const INK_FIELDS: [&str; 9] = ["points", "size", "color", "thinning", "smoothing", "streamline", "taper", "taper_start", "taper_end"];

/// Kinds drawn as lines (filled outlines of strokes): their `stroke` is the
/// line colour and `stroke_width` the line width.
pub const LINE_KINDS: [&str; 2] = ["arrow", "speed_lines"];

/// Field aliases shared by every kind: `(alias, field, kinds)`, where an empty
/// `kinds` means all of them. `fill` is every shape's colour (a node prop, so
/// gradients work too); a line's `stroke` is its colour and `stroke_width`
/// its `width`. Aliases are renamed before anything else reads the shape.
pub const SHAPE_ALIASES: [(&str, &str, &[&str]); 3] = [("color", "fill", &[]), ("stroke", "fill", &LINE_KINDS), ("stroke_width", "width", &LINE_KINDS)];

/// Fields each kind reads besides `kind`, `fill` and its aliases; every other
/// key must be a node prop.
pub fn shape_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "star" => &["x", "y", "points", "r1", "r2", "rotation"],
        "polygon" => &["x", "y", "sides", "r", "rotation"],
        "burst" => &["x", "y", "rays", "r1", "r2", "rotation", "jitter", "seed"],
        "speed_lines" => &["x", "y", "count", "r1", "r2", "width", "jitter", "seed"],
        "bubble" => &["x", "y", "w", "h", "r", "style", "tail", "tail_width", "text", "size", "font", "weight", "text_color", "jitter", "seed"],
        "arrow" => &["from", "to", "width", "head", "head_width", "bend", "double"],
        "ring" => &["x", "y", "r1", "r2"],
        "sparkle" => &["x", "y", "points", "r1", "r2", "rotation"],
        "heart" => &["x", "y", "w", "h"],
        "sunburst" => &["x", "y", "rays", "r1", "r2", "rotation"],
        _ => &[],
    }
}

/// The fields an error lists for `kind`: its own, then `fill` and the aliases
/// that apply (`fill (or color)`, `stroke (= fill)`, `stroke_width (= width)`).
pub fn shape_field_list(kind: &str) -> String {
    let mut out: Vec<String> = shape_fields(kind).iter().map(|f| f.to_string()).collect();
    let mut fill = "fill (or color".to_string();
    for (alias, field, kinds) in SHAPE_ALIASES {
        if alias != "color" && (kinds.is_empty() || kinds.contains(&kind)) {
            if field == "fill" {
                fill.push_str(&format!(", {alias}"));
            } else {
                out.push(format!("{alias} (= {field})"));
            }
        }
    }
    fill.push(')');
    out.push(fill);
    out.join(", ")
}

/// `shape` with its aliases renamed to their fields (see [`SHAPE_ALIASES`]).
/// A line's `stroke` may be an object: its `color` is the fill, its `width`
/// the width. Two names for one field must agree.
fn normalize(kind: &str, obj: &Map<String, Value>) -> Result<Map<String, Value>> {
    let mut out = obj.clone();
    for (alias, field, kinds) in SHAPE_ALIASES {
        if !(kinds.is_empty() || kinds.contains(&kind)) {
            continue;
        }
        let Some(v) = out.remove(alias) else { continue };
        let mut pairs = vec![(field, v.clone())];
        if let (Value::Object(m), "stroke") = (&v, alias) {
            pairs = Vec::new();
            for (k, f) in [("color", "fill"), ("width", "width")] {
                if let Some(x) = m.get(k) {
                    pairs.push((f, x.clone()));
                }
            }
        }
        for (f, value) in pairs {
            match out.get(f) {
                Some(have) if have != &value && !have.is_null() => {
                    return Err(KaerError::invalid(format!("\"{alias}\" and \"{f}\" disagree ({} vs {})", short(&value), short(have)))
                        .with_hint(format!("{alias} is another name for {f}: give one"))
                        .at(alias));
                }
                _ => {
                    out.insert(f.to_string(), value);
                }
            }
        }
    }
    Ok(out)
}

/// Node JSON for each shape, in order. Errors are located (`shapes[2].r1`).
pub fn shape_nodes(shapes: &[Value]) -> Result<Vec<Value>> {
    shapes.iter().enumerate().map(|(i, s)| shape_node(s).map_err(|e| e.at(format!("shapes[{i}]")))).collect()
}

/// Node JSON for one shape; errors are located relative to it (`r1`, `tail`).
pub fn shape_node(shape: &Value) -> Result<Value> {
    let obj = shape.as_object().ok_or_else(|| {
        KaerError::invalid(format!("a shape must be an object, got {}", short(shape)))
            .with_hint("e.g. {\"kind\":\"star\",\"x\":300,\"y\":200,\"r1\":60}")
    })?;
    let kind = match obj.get("kind") {
        Some(Value::String(k)) => {
            let norm = k.trim().to_ascii_lowercase().replace(['-', ' '], "_");
            SHAPE_KINDS.iter().copied().find(|s| *s == norm).ok_or_else(|| props::unknown("shape kind", k, &SHAPE_KINDS).at("kind"))?
        }
        Some(v) => return Err(bad("kind", "a shape kind", v)),
        None => return Err(KaerError::invalid("missing \"kind\"").with_hint(format!("kinds: {}", SHAPE_KINDS.join(", "))).at("kind")),
    };
    let obj = &normalize(kind, obj)?;
    let a = Args { obj, kind };
    let mut node = match kind {
        "star" => star(&a)?,
        "polygon" => polygon(&a)?,
        "burst" => burst(&a)?,
        "speed_lines" => speed_lines(&a)?,
        "bubble" => return bubble(&a),
        "arrow" => arrow(&a)?,
        "ring" => ring(&a)?,
        "sparkle" => sparkle(&a)?,
        "heart" => heart(&a)?,
        _ => sunburst(&a)?,
    };
    pass_through(&a, &mut node, None)?;
    Ok(Value::Object(node))
}

// ───────────────────────────── args ─────────────────────────────

struct Args<'a> {
    obj: &'a Map<String, Value>,
    kind: &'static str,
}

impl Args<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.obj.get(key).filter(|v| !v.is_null())
    }

    fn num(&self, key: &str, default: f64) -> Result<f64> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad(key, "a number", v)),
        }
    }

    fn positive(&self, key: &str, default: f64) -> Result<f64> {
        let v = self.num(key, default)?;
        if v > 0.0 {
            Ok(v)
        } else {
            Err(KaerError::invalid(format!("\"{key}\" must be > 0, got {v}")).at(key))
        }
    }

    fn count(&self, key: &str, default: u32, min: u32, max: u32) -> Result<u32> {
        let v = self.num(key, default as f64)?;
        let r = v.round();
        if (v - r).abs() > 1e-9 || r < min as f64 || r > max as f64 {
            return Err(KaerError::invalid(format!("\"{key}\" must be a whole number from {min} to {max}, got {v}")).at(key));
        }
        Ok(r as u32)
    }

    fn unit(&self, key: &str, default: f64) -> Result<f64> {
        let v = self.num(key, default)?;
        if (0.0..=1.0).contains(&v) {
            Ok(v)
        } else {
            Err(KaerError::invalid(format!("\"{key}\" must be between 0 and 1, got {v}")).at(key))
        }
    }

    fn seed(&self) -> Result<u64> {
        Ok(self.num("seed", 1.0)?.round() as i64 as u64)
    }

    fn point(&self, key: &str) -> Result<Option<(f64, f64)>> {
        let Some(v) = self.get(key) else { return Ok(None) };
        let nums: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(|n| n.as_f64().filter(|n| n.is_finite())).collect());
        match nums {
            Some(p) if p.len() == 2 => Ok(Some((p[0], p[1]))),
            _ => Err(bad(key, "[x, y]", v)),
        }
    }

    fn text(&self, key: &str) -> Result<Option<&str>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(v) => Err(bad(key, "a string", v)),
        }
    }

    fn color(&self, key: &str) -> Result<Option<String>> {
        match self.text(key)? {
            None => Ok(None),
            Some(c) => {
                parse_color(c).map_err(|e| relocate(e, key))?;
                Ok(Some(c.trim().to_string()))
            }
        }
    }

    fn boolean(&self, key: &str, default: bool) -> Result<bool> {
        match self.get(key) {
            None => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(v) => Err(bad(key, "true or false", v)),
        }
    }

    fn choice(&self, key: &str, options: &[&'static str], default: &'static str) -> Result<&'static str> {
        match self.text(key)? {
            None => Ok(default),
            Some(s) => options.iter().copied().find(|o| o.eq_ignore_ascii_case(s.trim())).ok_or_else(|| props::unknown(key, s, options).at(key)),
        }
    }
}

fn bad(key: &str, expected: &str, got: &Value) -> KaerError {
    KaerError::invalid(format!("\"{key}\" expects {expected}, got {}", short(got))).at(key)
}

fn relocate(mut e: KaerError, at: &str) -> KaerError {
    e.at = Some(at.to_string());
    e
}

/// JSON number rounded to 3 decimals.
fn num(v: f64) -> Value {
    props::num_value((v * 1000.0).round() / 1000.0)
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 60 {
        format!("{}…", s.chars().take(60).collect::<String>())
    } else {
        s
    }
}

/// Copy the remaining keys onto the node as validated node props. For a bubble
/// group, paint props (`fill`, `stroke`…) go to the body (`body`) instead.
fn pass_through(a: &Args, node: &mut Map<String, Value>, mut body: Option<&mut Map<String, Value>>) -> Result<()> {
    let own = shape_fields(a.kind);
    let ty = node.get("type").and_then(Value::as_str).unwrap_or("path").to_string();
    for (k, v) in a.obj {
        let k = k.as_str();
        if k == "kind" || own.contains(&k) {
            continue;
        }
        if matches!(k, "type" | "children" | "parent" | "d") {
            return Err(KaerError::invalid(format!("\"{k}\" cannot be set on a generated {}", a.kind))
                .with_hint("draw the shape, then change it with edit")
                .at(k));
        }
        if k == "id" {
            match v.as_str() {
                Some(id) if ids::valid_id(id) => {
                    node.insert("id".into(), json!(id));
                    continue;
                }
                _ => return Err(KaerError::invalid(format!("invalid id {}", short(v))).with_hint("1–64 chars of A-Z a-z 0-9 _ -").at("id")),
            }
        }
        if v.is_null() {
            continue;
        }
        if SHAPE_KINDS.iter().any(|kind| shape_fields(kind).contains(&k)) {
            return Err(KaerError::invalid(format!("\"{k}\" is not used by {}", a.kind))
                .with_hint(format!("{} fields: {}", a.kind, shape_field_list(a.kind)))
                .at(k));
        }
        let target_is_body = body.is_some() && props::node_spec(&ty, k).is_err() && props::node_spec("path", k).is_ok();
        let spec_ty = if target_is_body { "path" } else { ty.as_str() };
        let spec = props::node_spec(spec_ty, k).map_err(|e| {
            let mut e = relocate(e, k);
            if e.hint.is_none() {
                e.hint = Some(format!("{} fields: {}", a.kind, shape_field_list(a.kind)));
            }
            e
        })?;
        let value = props::check_value(spec, v).map_err(|e| relocate(e, k))?;
        match body.as_mut() {
            Some(b) if target_is_body => {
                b.insert(k.to_string(), value);
            }
            _ => {
                node.insert(k.to_string(), value);
            }
        }
    }
    Ok(())
}

fn path_node(name: &str, x: f64, y: f64, d: String) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("type".into(), json!("path"));
    m.insert("name".into(), json!(name));
    m.insert("x".into(), num(x));
    m.insert("y".into(), num(y));
    m.insert("d".into(), json!(d));
    m
}

// ───────────────────────────── kinds ─────────────────────────────

fn star(a: &Args) -> Result<Map<String, Value>> {
    let n = a.count("points", 5, 3, 200)?;
    let r1 = a.positive("r1", 50.0)?;
    let r2 = a.positive("r2", r1 * 0.45)?;
    let rot = a.num("rotation", 0.0)?;
    let pts: Vec<(f64, f64)> = (0..2 * n)
        .map(|k| polar(0.0, 0.0, if k % 2 == 0 { r1 } else { r2 }, -90.0 + rot + k as f64 * 180.0 / n as f64))
        .collect();
    let mut p = PathData::new();
    p.polygon(&pts);
    Ok(path_node("star", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn polygon(a: &Args) -> Result<Map<String, Value>> {
    let n = a.count("sides", 6, 3, 200)?;
    let r = a.positive("r", 50.0)?;
    let rot = a.num("rotation", 0.0)?;
    let pts: Vec<(f64, f64)> = (0..n).map(|k| polar(0.0, 0.0, r, -90.0 + rot + k as f64 * 360.0 / n as f64)).collect();
    let mut p = PathData::new();
    p.polygon(&pts);
    Ok(path_node("polygon", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn burst(a: &Args) -> Result<Map<String, Value>> {
    let rays = a.count("rays", 16, 3, 360)?;
    let r1 = a.positive("r1", 60.0)?;
    let r2 = a.positive("r2", r1 * 2.5)?;
    if r2 <= r1 {
        return Err(KaerError::invalid(format!("burst needs r2 (spike tips, {r2}) > r1 (valleys, {r1})")).at("r2"));
    }
    let rot = a.num("rotation", 0.0)?;
    let jitter = a.unit("jitter", 0.2)?;
    let mut rng = Rng::new(a.seed()?);
    let step = 360.0 / rays as f64;
    let mut pts = Vec::with_capacity(2 * rays as usize);
    for k in 0..rays {
        let base = -90.0 + rot + k as f64 * step;
        let tip_r = r2 * (1.0 - jitter * 0.5 * rng.unit());
        let tip_a = base + jitter * 0.25 * step * rng.signed();
        let val_r = r1 * (1.0 - jitter * 0.3 * rng.unit());
        let val_a = base + step / 2.0 + jitter * 0.2 * step * rng.signed();
        pts.push(polar(0.0, 0.0, tip_r.max(val_r * 1.05), tip_a));
        pts.push(polar(0.0, 0.0, val_r, val_a));
    }
    let mut p = PathData::new();
    p.polygon(&pts);
    Ok(path_node("burst", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn speed_lines(a: &Args) -> Result<Map<String, Value>> {
    let count = a.count("count", 48, 1, 500)?;
    let r1 = a.positive("r1", 200.0)?;
    let r2 = a.positive("r2", 1200.0)?;
    if r2 <= r1 {
        return Err(KaerError::invalid(format!("speed_lines needs r2 (outer, {r2}) > r1 (inner, {r1})")).at("r2"));
    }
    let width = a.positive("width", 6.0)?;
    let jitter = a.unit("jitter", 0.5)?;
    let mut rng = Rng::new(a.seed()?);
    let step = 360.0 / count as f64;
    let mut p = PathData::new();
    for k in 0..count {
        let ang = k as f64 * step + jitter * 0.5 * step * rng.signed();
        let inner = (r1 * (1.0 + jitter * 0.6 * rng.unit())).min(r1 + (r2 - r1) * 0.9);
        let w = width * (0.35 + 0.65 * rng.unit());
        let half = (w / 2.0 / r2).atan().to_degrees();
        // a thin wedge: point at the inner end, `w` wide at the outer end
        p.polygon(&[polar(0.0, 0.0, inner, ang), polar(0.0, 0.0, r2, ang - half), polar(0.0, 0.0, r2, ang + half)]);
    }
    let mut node = path_node("speed lines", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish());
    node.insert("fill".into(), json!("#000000"));
    Ok(node)
}

fn ring(a: &Args) -> Result<Map<String, Value>> {
    let r1 = a.positive("r1", 60.0)?;
    let r2 = a.positive("r2", r1 * 0.8)?;
    if r2 >= r1 {
        return Err(KaerError::invalid(format!("ring needs r2 (inner, {r2}) < r1 (outer, {r1})")).at("r2"));
    }
    let mut p = PathData::new();
    // opposite windings: the inner circle is a hole under either fill rule
    p.ellipse(0.0, 0.0, r1, r1, true);
    p.ellipse(0.0, 0.0, r2, r2, false);
    Ok(path_node("ring", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn sparkle(a: &Args) -> Result<Map<String, Value>> {
    let n = a.count("points", 4, 3, 64)?;
    let r1 = a.positive("r1", 40.0)?;
    let r2 = a.positive("r2", r1 * 0.25)?;
    let rot = a.num("rotation", 0.0)?;
    let step = 360.0 / n as f64;
    let tips: Vec<(f64, f64)> = (0..n).map(|k| polar(0.0, 0.0, r1, -90.0 + rot + k as f64 * step)).collect();
    let mut p = PathData::new();
    p.move_to(tips[0].0, tips[0].1);
    for k in 0..n as usize {
        let next = tips[(k + 1) % n as usize];
        // curves bowed toward the centre give the four-pointed glint shape
        let ctrl = polar(0.0, 0.0, r2, -90.0 + rot + (k as f64 + 0.5) * step);
        p.quad_to(ctrl.0, ctrl.1, next.0, next.1);
    }
    p.close();
    Ok(path_node("sparkle", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn heart(a: &Args) -> Result<Map<String, Value>> {
    let w = a.positive("w", 100.0)?;
    let h = a.positive("h", w * 0.9)?;
    // a 100×90 heart, centred and scaled to w×h
    let m = |x: f64, y: f64| ((x - 50.0) / 100.0 * w, (y - 45.0) / 90.0 * h);
    let mut p = PathData::new();
    let s = m(50.0, 90.0);
    p.move_to(s.0, s.1);
    for c in [
        [20.0, 70.0, 0.0, 50.0, 0.0, 28.0],
        [0.0, 12.0, 12.0, 0.0, 27.0, 0.0],
        [38.0, 0.0, 46.0, 6.0, 50.0, 15.0],
        [54.0, 6.0, 62.0, 0.0, 73.0, 0.0],
        [88.0, 0.0, 100.0, 12.0, 100.0, 28.0],
        [100.0, 50.0, 80.0, 70.0, 50.0, 90.0],
    ] {
        let (p1, p2, p3) = (m(c[0], c[1]), m(c[2], c[3]), m(c[4], c[5]));
        p.cubic_to(p1.0, p1.1, p2.0, p2.1, p3.0, p3.1);
    }
    p.close();
    Ok(path_node("heart", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn sunburst(a: &Args) -> Result<Map<String, Value>> {
    let rays = a.count("rays", 16, 2, 360)?;
    let r1 = a.num("r1", 0.0)?.max(0.0);
    let r2 = a.positive("r2", 1200.0)?;
    if r2 <= r1 {
        return Err(KaerError::invalid(format!("sunburst needs r2 (outer, {r2}) > r1 (inner, {r1})")).at("r2"));
    }
    let rot = a.num("rotation", 0.0)?;
    let step = 360.0 / rays as f64;
    let mut p = PathData::new();
    for k in 0..rays {
        // each wedge covers half of its slice, centred on the ray direction
        let a0 = (-90.0 + rot + k as f64 * step - step / 4.0).to_radians();
        let a1 = a0 + (step / 2.0).to_radians();
        if r1 > 0.0 {
            p.move_to(r1 * a0.cos(), r1 * a0.sin());
            p.line_to(r2 * a0.cos(), r2 * a0.sin());
            p.arc(0.0, 0.0, r2, r2, a0, a1);
            p.line_to(r1 * a1.cos(), r1 * a1.sin());
            p.arc(0.0, 0.0, r1, r1, a1, a0);
        } else {
            p.move_to(0.0, 0.0);
            p.line_to(r2 * a0.cos(), r2 * a0.sin());
            p.arc(0.0, 0.0, r2, r2, a0, a1);
        }
        p.close();
    }
    Ok(path_node("sunburst", a.num("x", 0.0)?, a.num("y", 0.0)?, p.finish()))
}

fn arrow(a: &Args) -> Result<Map<String, Value>> {
    let from = a.point("from")?.ok_or_else(|| KaerError::invalid("arrow needs \"from\": [x, y]").at("from"))?;
    let to = a.point("to")?.ok_or_else(|| KaerError::invalid("arrow needs \"to\": [x, y]").at("to"))?;
    let width = a.positive("width", 6.0)?;
    let head = a.positive("head", (width * 4.0).max(12.0))?;
    let head_width = a.positive("head_width", (width * 3.0).max(width + 6.0))?;
    let bend = a.num("bend", 0.0)?;
    let double = a.boolean("double", false)?;
    let t = (to.0 - from.0, to.1 - from.1);
    let len = (t.0 * t.0 + t.1 * t.1).sqrt();
    if len < 1e-6 {
        return Err(KaerError::invalid("arrow needs \"from\" and \"to\" to differ").at("to"));
    }
    let unit = |v: (f64, f64)| {
        let l = (v.0 * v.0 + v.1 * v.1).sqrt();
        if l < 1e-9 {
            (t.0 / len, t.1 / len)
        } else {
            (v.0 / l, v.1 / l)
        }
    };
    let perp = |v: (f64, f64)| (-v.1, v.0);
    let add = |p: (f64, f64), v: (f64, f64), k: f64| (p.0 + v.0 * k, p.1 + v.1 * k);
    let u = (t.0 / len, t.1 / len);
    // control point: `bend` px to the right of the direction of travel
    let c = add((t.0 / 2.0, t.1 / 2.0), perp(u), bend);
    let ts = unit(c);
    let te = unit((t.0 - c.0, t.1 - c.1));
    let hl = head.min(len * if double { 0.45 } else { 0.9 });
    let start = (0.0, 0.0);
    let hbase = add(t, te, -hl);
    let sbase = if double { add(start, ts, hl) } else { start };
    let (ns, ne) = (perp(ts), perp(te));
    let nm = unit((ns.0 + ne.0, ns.1 + ne.1));
    let (half, hh) = (width / 2.0, head_width.max(width) / 2.0);
    let curved = bend.abs() > 1e-9;
    let mut p = PathData::new();
    if double {
        p.move_to(start.0, start.1);
        let q = add(sbase, ns, hh);
        p.line_to(q.0, q.1);
        let q = add(sbase, ns, half);
        p.line_to(q.0, q.1);
    } else {
        let q = add(sbase, ns, half);
        p.move_to(q.0, q.1);
    }
    let end_left = add(hbase, ne, half);
    if curved {
        let cc = add(c, nm, half);
        p.quad_to(cc.0, cc.1, end_left.0, end_left.1);
    } else {
        p.line_to(end_left.0, end_left.1);
    }
    for q in [add(hbase, ne, hh), t, add(hbase, ne, -hh), add(hbase, ne, -half)] {
        p.line_to(q.0, q.1);
    }
    let start_right = add(sbase, ns, -half);
    if curved {
        let cc = add(c, nm, -half);
        p.quad_to(cc.0, cc.1, start_right.0, start_right.1);
    } else {
        p.line_to(start_right.0, start_right.1);
    }
    if double {
        let q = add(sbase, ns, -hh);
        p.line_to(q.0, q.1);
    }
    p.close();
    Ok(path_node("arrow", from.0, from.1, p.finish()))
}

// ───────────────────────────── bubble ─────────────────────────────

fn bubble(a: &Args) -> Result<Value> {
    let x = a.num("x", 0.0)?;
    let y = a.num("y", 0.0)?;
    let w = a.positive("w", 300.0)?;
    let h = a.positive("h", 140.0)?;
    let style = a.choice("style", &BUBBLE_STYLES, "speech")?;
    let tail = match a.get("tail") {
        None | Some(Value::Bool(true)) => Some((w * 0.3, h * 1.45)),
        Some(Value::Bool(false)) => None,
        Some(_) => a.point("tail")?.map(|(tx, ty)| (tx - x, ty - y)),
    };
    let tail_width = a.positive("tail_width", (w.min(h) * 0.22).max(6.0))?;
    let jitter = a.unit("jitter", 0.5)?;
    let seed = a.seed()?;
    let d = match style {
        "speech" => {
            let r = a.num("r", w.min(h) * 0.3)?.clamp(0.0, w.min(h) / 2.0);
            speech_body(w, h, r, tail, tail_width)
        }
        "oval" => oval_body(w, h, tail, tail_width),
        "shout" => shout_body(w, h, tail, jitter, seed),
        _ => thought_body(w, h, tail, tail_width),
    };
    let mut body = path_node("body", 0.0, 0.0, d);
    body.insert("fill".into(), json!("#ffffff"));
    body.insert("stroke".into(), json!({"color": "#111111", "width": 3, "join": if style == "shout" { "miter" } else { "round" }}));
    let mut group = Map::new();
    group.insert("type".into(), json!("group"));
    group.insert("name".into(), json!("bubble"));
    group.insert("x".into(), num(x));
    group.insert("y".into(), num(y));
    pass_through(a, &mut group, Some(&mut body))?;
    let mut children = vec![Value::Object(body)];
    if let Some(text) = a.text("text")?.filter(|t| !t.trim().is_empty()) {
        children.push(bubble_text(a, text, w, h, style)?);
    }
    group.insert("children".into(), Value::Array(children));
    Ok(Value::Object(group))
}

/// The centred text node of a bubble, sized to fit unless `size` is given.
fn bubble_text(a: &Args, text: &str, w: f64, h: f64, style: &str) -> Result<Value> {
    let line_height = 1.2;
    let (bw, bh) = if style == "speech" {
        let pad = w.min(h) * 0.12;
        (w - 2.0 * pad, h - 2.0 * pad)
    } else {
        (w * 0.68, h * 0.62)
    };
    let size = match a.get("size") {
        Some(_) => a.positive("size", 32.0)?,
        None => {
            let (tw, th) = estimate_text_size(text, 1.0, line_height, 0.0);
            let fit = if tw > 0.0 { (bw / tw).min(bh / th) } else { bh / th };
            (fit.clamp(8.0, 160.0) * 10.0).floor() / 10.0
        }
    };
    let (_, th) = estimate_text_size(text, size, line_height, 0.0);
    let mut t = Map::new();
    t.insert("type".into(), json!("text"));
    t.insert("name".into(), json!("text"));
    t.insert("text".into(), json!(text));
    t.insert("x".into(), num(w / 2.0));
    t.insert("y".into(), num((h - th) / 2.0));
    t.insert("size".into(), num(size));
    t.insert("align".into(), json!("middle"));
    t.insert("line_height".into(), json!(line_height));
    t.insert("fill".into(), json!(a.color("text_color")?.unwrap_or_else(|| "#111111".into())));
    if let Some(font) = a.text("font")? {
        t.insert("font".into(), json!(font));
    }
    if a.get("weight").is_some() {
        t.insert("weight".into(), num(a.count("weight", 400, 100, 900)? as f64));
    }
    Ok(Value::Object(t))
}

/// Which side of a w×h box the tail leaves from and where along it: (side, centre).
/// Sides: 0 top, 1 right, 2 bottom, 3 left. `None` when the tip is inside the box.
fn tail_side(w: f64, h: f64, t: (f64, f64)) -> Option<(u8, f64)> {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (dx, dy) = (t.0 - cx, t.1 - cy);
    let side = if t.1 > h {
        2
    } else if t.1 < 0.0 {
        0
    } else if t.0 < 0.0 {
        3
    } else if t.0 > w {
        1
    } else {
        return None;
    };
    // where the line from the centre to the tip crosses that side
    let along = match side {
        0 | 2 => cx + dx * (cy / dy.abs().max(1e-9)),
        _ => cy + dy * (cx / dx.abs().max(1e-9)),
    };
    Some((side, along))
}

/// Rounded rect with the tail cut into one side, clockwise, as one closed path.
fn speech_body(w: f64, h: f64, r: f64, tail: Option<(f64, f64)>, tw: f64) -> String {
    let side = tail.and_then(|t| tail_side(w, h, t).map(|(s, c)| (s, c, t)));
    let mut p = PathData::new();
    // the tail's base on side `s`, kept clear of the corners
    let base = |s: u8, c: f64| {
        let len = if matches!(s, 0 | 2) { w } else { h };
        let tw = tw.min((len - 2.0 * r) * 0.9).max(1.0);
        let lo = r + tw / 2.0;
        let hi = len - r - tw / 2.0;
        let c = if lo <= hi { c.clamp(lo, hi) } else { len / 2.0 };
        (c - tw / 2.0, c + tw / 2.0)
    };
    let corner = |p: &mut PathData, cx: f64, cy: f64, a0: f64| {
        if r > 1e-9 {
            p.arc(cx, cy, r, r, a0, a0 + FRAC_PI_2);
        }
    };
    p.move_to(r, 0.0);
    if let Some((0, c, t)) = side {
        let (b0, b1) = base(0, c);
        p.line_to(b0, 0.0);
        p.line_to(t.0, t.1);
        p.line_to(b1, 0.0);
    }
    p.line_to(w - r, 0.0);
    corner(&mut p, w - r, r, -FRAC_PI_2);
    if let Some((1, c, t)) = side {
        let (b0, b1) = base(1, c);
        p.line_to(w, b0);
        p.line_to(t.0, t.1);
        p.line_to(w, b1);
    }
    p.line_to(w, h - r);
    corner(&mut p, w - r, h - r, 0.0);
    if let Some((2, c, t)) = side {
        let (b0, b1) = base(2, c);
        p.line_to(b1, h);
        p.line_to(t.0, t.1);
        p.line_to(b0, h);
    }
    p.line_to(r, h);
    corner(&mut p, r, h - r, FRAC_PI_2);
    if let Some((3, c, t)) = side {
        let (b0, b1) = base(3, c);
        p.line_to(0.0, b1);
        p.line_to(t.0, t.1);
        p.line_to(0.0, b0);
    }
    p.line_to(0.0, r);
    corner(&mut p, r, r, PI);
    p.close();
    p.finish()
}

/// Angle (ellipse parameter) towards `t` from the centre, and whether `t` is outside.
fn ellipse_dir(w: f64, h: f64, t: (f64, f64)) -> (f64, bool) {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let (dx, dy) = ((t.0 - rx) / rx, (t.1 - ry) / ry);
    (dy.atan2(dx), dx * dx + dy * dy > 1.0)
}

fn oval_body(w: f64, h: f64, tail: Option<(f64, f64)>, tw: f64) -> String {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let mut p = PathData::new();
    match tail.map(|t| (t, ellipse_dir(w, h, t))) {
        Some((t, (phi, true))) => {
            let delta = (tw / 2.0 / ((rx + ry) / 2.0)).min(0.6);
            let a0 = phi + delta;
            p.move_to(rx + rx * a0.cos(), ry + ry * a0.sin());
            p.arc(rx, ry, rx, ry, a0, phi - delta + TAU);
            p.line_to(t.0, t.1);
            p.close();
        }
        _ => p.ellipse(rx, ry, rx, ry, true),
    }
    p.finish()
}

fn shout_body(w: f64, h: f64, tail: Option<(f64, f64)>, jitter: f64, seed: u64) -> String {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let n = ((PI * (rx + ry)) / 45.0).round().clamp(10.0, 48.0) as usize;
    let step = TAU / n as f64;
    let tip_at = tail.and_then(|t| {
        let (phi, outside) = ellipse_dir(w, h, t);
        let nearest = (((phi + FRAC_PI_2) / step).round() as i64).rem_euclid(n as i64) as usize;
        outside.then_some(nearest)
    });
    let mut rng = Rng::new(seed);
    let mut pts = Vec::with_capacity(2 * n);
    for k in 0..n {
        let a = -FRAC_PI_2 + k as f64 * step + jitter * 0.3 * step * rng.signed();
        let out = 1.0 - jitter * 0.12 * rng.unit();
        let tip = (rx + rx * out * a.cos(), ry + ry * out * a.sin());
        pts.push(match (tip_at, tail) {
            (Some(i), Some(t)) if i == k => t,
            _ => tip,
        });
        let av = -FRAC_PI_2 + (k as f64 + 0.5) * step + jitter * 0.15 * step * rng.signed();
        let inn = 0.78 + jitter * 0.06 * rng.signed();
        pts.push((rx + rx * inn * av.cos(), ry + ry * inn * av.sin()));
    }
    let mut p = PathData::new();
    p.polygon(&pts);
    p.finish()
}

fn thought_body(w: f64, h: f64, tail: Option<(f64, f64)>, tw: f64) -> String {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let n = ((PI * (rx + ry)) / 70.0).round().clamp(8.0, 28.0) as usize;
    let step = TAU / n as f64;
    let at = |a: f64, k: f64| (rx + rx * k * a.cos(), ry + ry * k * a.sin());
    let mut p = PathData::new();
    let first = at(-FRAC_PI_2, 0.86);
    p.move_to(first.0, first.1);
    for k in 0..n {
        let a0 = -FRAC_PI_2 + k as f64 * step;
        let ctrl = at(a0 + step / 2.0, 1.16);
        let next = at(a0 + step, 0.86);
        p.quad_to(ctrl.0, ctrl.1, next.0, next.1);
    }
    p.close();
    if let Some(t) = tail {
        let (phi, outside) = ellipse_dir(w, h, t);
        if outside {
            // a trail of shrinking puffs from the cloud's edge to the tip
            let e = at(phi, 1.05);
            for (f, k) in [(0.3, 0.5), (0.62, 0.36), (0.9, 0.24)] {
                let c = (e.0 + (t.0 - e.0) * f, e.1 + (t.1 - e.1) * f);
                let r = (tw * k).max(2.0);
                p.ellipse(c.0, c.1, r, r, true);
            }
        }
    }
    p.finish()
}

// ───────────────────────────── ink ─────────────────────────────

/// One `draw` ink stroke, checked and resolved. The engine outlines it with
/// `kaer_render::ink::ink_path(&stroke.points, &InkOptions { size, thinning,
/// smoothing, streamline, taper_start, taper_end, simulate_pressure })` and
/// inserts [`InkStroke::node`].
#[derive(Clone, Debug, PartialEq)]
pub struct InkStroke {
    /// `[x, y, pressure]` in scene px; pressure −1 when no point carried one.
    pub points: Vec<[f64; 3]>,
    /// Diameter px (default 8).
    pub size: f64,
    /// How much low pressure narrows the line, −1–1 (default 0.6).
    pub thinning: f64,
    /// Outline softening 0–1 (default 0.5).
    pub smoothing: f64,
    /// Input point smoothing 0–1 (default 0.5).
    pub streamline: f64,
    /// Taper length at the start, px (`taper_start`, or `taper` as a share of the length).
    pub taper_start: f64,
    /// Taper length at the end, px.
    pub taper_end: f64,
    /// True when no point had pressure (the outliner simulates it from speed).
    pub simulate_pressure: bool,
    /// Fill colour of the outline (default `#000000`).
    pub color: String,
    /// Other path node props given on the stroke (`opacity`, `name`, `blend`…), validated.
    pub props: Map<String, Value>,
}

impl InkStroke {
    /// Length of the polyline through the points, px.
    pub fn length(&self) -> f64 {
        self.points.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt()).sum()
    }

    /// Path node JSON for the stroke, given its outline path data (scene px).
    pub fn node(&self, d: &str) -> Value {
        let mut m = Map::new();
        m.insert("type".into(), json!("path"));
        m.insert("name".into(), json!("ink"));
        m.insert("d".into(), json!(d));
        m.insert("fill".into(), json!(self.color));
        for (k, v) in &self.props {
            m.insert(k.clone(), v.clone());
        }
        Value::Object(m)
    }
}

/// Parse `ink` strokes; errors are located (`ink[1].points[3]`).
pub fn parse_ink(strokes: &[Value]) -> Result<Vec<InkStroke>> {
    strokes.iter().enumerate().map(|(i, s)| parse_ink_stroke(s).map_err(|e| e.at(format!("ink[{i}]")))).collect()
}

/// Parse one ink stroke; errors are located relative to it.
pub fn parse_ink_stroke(stroke: &Value) -> Result<InkStroke> {
    let obj = stroke.as_object().ok_or_else(|| {
        KaerError::invalid(format!("an ink stroke must be an object, got {}", short(stroke)))
            .with_hint("e.g. {\"points\":[[100,200,0.4],[140,210,0.9]],\"size\":8}")
    })?;
    let a = Args { obj, kind: "ink" };
    let raw = match a.get("points") {
        Some(Value::Array(list)) if !list.is_empty() => list,
        Some(Value::Array(_)) | None => {
            return Err(KaerError::invalid("an ink stroke needs \"points\"").with_hint("[[x, y, pressure?], …] in scene px").at("points"))
        }
        Some(v) => return Err(bad("points", "[[x, y, pressure?], …]", v)),
    };
    if raw.len() > 10_000 {
        return Err(KaerError::invalid(format!("too many points ({}; max 10000)", raw.len())).with_hint("split the stroke").at("points"));
    }
    let mut pts: Vec<(f64, f64, Option<f64>)> = Vec::with_capacity(raw.len());
    for (j, p) in raw.iter().enumerate() {
        let nums: Option<Vec<f64>> = p.as_array().and_then(|a| a.iter().map(|n| n.as_f64().filter(|n| n.is_finite())).collect());
        match nums.as_deref() {
            Some([x, y]) => pts.push((*x, *y, None)),
            Some([x, y, pr]) => pts.push((*x, *y, Some(pr.clamp(0.0, 1.0)))),
            _ => return Err(KaerError::invalid(format!("a point is [x, y] or [x, y, pressure], got {}", short(p))).at(format!("points[{j}]"))),
        }
    }
    let any_pressure = pts.iter().any(|p| p.2.is_some());
    let points: Vec<[f64; 3]> = pts.iter().map(|p| [p.0, p.1, p.2.unwrap_or(if any_pressure { 0.5 } else { -1.0 })]).collect();
    let thinning = a.num("thinning", 0.6)?;
    if !(-1.0..=1.0).contains(&thinning) {
        return Err(KaerError::invalid(format!("\"thinning\" must be between -1 and 1, got {thinning}")).at("thinning"));
    }
    let mut ink = InkStroke {
        points,
        size: a.positive("size", 8.0)?,
        thinning,
        smoothing: a.unit("smoothing", 0.5)?,
        streamline: a.unit("streamline", 0.5)?,
        taper_start: 0.0,
        taper_end: 0.0,
        simulate_pressure: !any_pressure,
        color: a.color("color")?.unwrap_or_else(|| "#000000".into()),
        props: Map::new(),
    };
    let taper = a.num("taper", 0.0)?;
    if taper < 0.0 {
        return Err(KaerError::invalid(format!("\"taper\" must be ≥ 0, got {taper}")).with_hint("0–1 = share of the stroke length").at("taper"));
    }
    // 0–1: share of the length split over both ends; larger values read as px per end
    let each = if taper <= 1.0 { taper * ink.length() / 2.0 } else { taper };
    ink.taper_start = a.num("taper_start", each)?.max(0.0);
    ink.taper_end = a.num("taper_end", each)?.max(0.0);
    for (k, v) in obj {
        let k = k.as_str();
        if INK_FIELDS.contains(&k) || v.is_null() {
            continue;
        }
        if matches!(k, "type" | "children" | "parent" | "d") {
            return Err(KaerError::invalid(format!("\"{k}\" cannot be set on an ink stroke")).at(k));
        }
        if k == "id" {
            match v.as_str() {
                Some(id) if ids::valid_id(id) => {
                    ink.props.insert("id".into(), json!(id));
                    continue;
                }
                _ => return Err(KaerError::invalid(format!("invalid id {}", short(v))).with_hint("1–64 chars of A-Z a-z 0-9 _ -").at("id")),
            }
        }
        let spec = props::node_spec("path", k).map_err(|e| {
            let mut e = relocate(e, k);
            e.hint = Some(format!("ink fields: {}; or a path prop such as opacity, name, blend", INK_FIELDS.join(", ")));
            e
        })?;
        let value = props::check_value(spec, v).map_err(|e| relocate(e, k))?;
        ink.props.insert(k.to_string(), value);
    }
    Ok(ink)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_sides() {
        assert_eq!(tail_side(100.0, 50.0, (50.0, 25.0)), None);
        assert_eq!(tail_side(100.0, 50.0, (30.0, 90.0)).map(|s| s.0), Some(2));
        assert_eq!(tail_side(100.0, 50.0, (130.0, 20.0)).map(|s| s.0), Some(1));
        assert_eq!(tail_side(100.0, 50.0, (50.0, -20.0)).map(|s| s.0), Some(0));
    }

    #[test]
    fn unknown_field_is_located() {
        let e = shape_node(&json!({"kind": "star", "sides": 6})).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("sides"));
        let e = shape_node(&json!({"kind": "star", "fil": "red"})).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("fil"));
        assert!(e.hint.unwrap().contains("fill"));
    }
}
