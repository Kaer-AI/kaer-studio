//! Animation: easing curves, value interpolation and scene evaluation at a frame.

use crate::color;
use crate::model::{Ease, Key, Scene, Track, CAMERA_TARGET};
use crate::props;
use serde_json::{json, Map, Value};

/// Map linear progress `t` (0..1) through an easing curve.
pub fn ease(e: Ease, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match e {
        Ease::Linear => t,
        Ease::Hold => {
            if t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        Ease::Ease => cubic_bezier(0.25, 0.1, 0.25, 1.0, t),
        Ease::EaseIn => cubic_bezier(0.42, 0.0, 1.0, 1.0, t),
        Ease::EaseOut => cubic_bezier(0.0, 0.0, 0.58, 1.0, t),
        Ease::EaseInOut => cubic_bezier(0.42, 0.0, 0.58, 1.0, t),
        Ease::BackIn => {
            let c1 = 1.70158;
            let c3 = c1 + 1.0;
            c3 * t * t * t - c1 * t * t
        }
        Ease::BackOut => {
            let c1 = 1.70158;
            let c3 = c1 + 1.0;
            1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
        }
        Ease::BackInOut => {
            let c2 = 1.70158 * 1.525;
            if t < 0.5 {
                ((2.0 * t).powi(2) * ((c2 + 1.0) * 2.0 * t - c2)) / 2.0
            } else {
                ((2.0 * t - 2.0).powi(2) * ((c2 + 1.0) * (t * 2.0 - 2.0) + c2) + 2.0) / 2.0
            }
        }
        Ease::ElasticOut => {
            if t == 0.0 || t == 1.0 {
                t
            } else {
                let c4 = (2.0 * std::f64::consts::PI) / 3.0;
                2f64.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
            }
        }
        Ease::BounceOut => bounce_out(t),
        Ease::Bezier(x1, y1, x2, y2) => cubic_bezier(x1, y1, x2, y2, t),
    }
}

fn bounce_out(t: f64) -> f64 {
    let n1 = 7.5625;
    let d1 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984375
    }
}

/// CSS cubic-bezier timing function: solve x(s) = t for s, return y(s).
pub fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let bx = |s: f64| 3.0 * (1.0 - s) * (1.0 - s) * s * x1 + 3.0 * (1.0 - s) * s * s * x2 + s * s * s;
    let by = |s: f64| 3.0 * (1.0 - s) * (1.0 - s) * s * y1 + 3.0 * (1.0 - s) * s * s * y2 + s * s * s;
    let dx = |s: f64| 3.0 * (1.0 - s) * (1.0 - s) * x1 + 6.0 * (1.0 - s) * s * (x2 - x1) + 3.0 * s * s * (1.0 - x2);
    // Newton, then bisection fallback
    let mut s = t;
    for _ in 0..8 {
        let err = bx(s) - t;
        if err.abs() < 1e-7 {
            return by(s);
        }
        let d = dx(s);
        if d.abs() < 1e-7 {
            break;
        }
        s = (s - err / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    s = t;
    for _ in 0..40 {
        let x = bx(s);
        if (x - t).abs() < 1e-7 {
            break;
        }
        if x < t {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.0;
    }
    by(s)
}

/// Interpolate two prop values at eased progress `t`.
/// Numbers lerp; colour strings lerp in sRGB; equal-length number arrays lerp per item;
/// path data morphs when both share the same command structure; objects lerp per field;
/// everything else holds `a` until `t` reaches 1.
pub fn interpolate(a: &Value, b: &Value, t: f64) -> Value {
    if t <= 0.0 {
        return a.clone();
    }
    if t >= 1.0 {
        return b.clone();
    }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0));
            json!(x + (y - x) * t)
        }
        (Value::String(x), Value::String(y)) => {
            if x == y {
                return a.clone();
            }
            if let (Ok(cx), Ok(cy)) = (color::parse_color(x), color::parse_color(y)) {
                return json!(cx.lerp(cy, t).to_hex());
            }
            if let Some(d) = morph_path(x, y, t) {
                return json!(d);
            }
            a.clone()
        }
        (Value::Array(xs), Value::Array(ys)) if xs.len() == ys.len() && xs.iter().chain(ys.iter()).all(|v| v.is_number()) => {
            Value::Array(xs.iter().zip(ys).map(|(x, y)| interpolate(x, y, t)).collect())
        }
        (Value::Object(xo), Value::Object(yo)) => {
            // gradients: lerp stops and geometry when structure matches
            let mut out = Map::new();
            for (k, xv) in xo {
                match yo.get(k) {
                    Some(yv) => {
                        out.insert(k.clone(), interpolate(xv, yv, t));
                    }
                    None => {
                        out.insert(k.clone(), xv.clone());
                    }
                }
            }
            for (k, yv) in yo {
                if !out.contains_key(k) {
                    out.insert(k.clone(), yv.clone());
                }
            }
            Value::Object(out)
        }
        (Value::Array(xs), Value::Array(ys)) if xs.len() == ys.len() => {
            Value::Array(xs.iter().zip(ys).map(|(x, y)| interpolate(x, y, t)).collect())
        }
        _ => a.clone(),
    }
}

/// Morph between two SVG paths with identical command letters (after normalising
/// to absolute coordinates). Returns `None` when the structures differ.
pub fn morph_path(a: &str, b: &str, t: f64) -> Option<String> {
    let pa = path_numbers(a)?;
    let pb = path_numbers(b)?;
    if pa.len() != pb.len() {
        return None;
    }
    let mut out = String::with_capacity(a.len());
    for ((ca, na), (cb, nb)) in pa.iter().zip(pb.iter()) {
        if ca != cb || na.len() != nb.len() {
            return None;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push(*ca);
        for (x, y) in na.iter().zip(nb.iter()) {
            out.push(' ');
            out.push_str(&crate::geom::fmt_num(x + (y - x) * t));
        }
    }
    Some(out)
}

/// Absolute, simplified segments as (command letter, numbers).
fn path_numbers(d: &str) -> Option<Vec<(char, Vec<f64>)>> {
    use svgtypes::SimplePathSegment as S;
    let mut out = Vec::new();
    for seg in svgtypes::SimplifyingPathParser::from(d) {
        out.push(match seg.ok()? {
            S::MoveTo { x, y } => ('M', vec![x, y]),
            S::LineTo { x, y } => ('L', vec![x, y]),
            S::CurveTo { x1, y1, x2, y2, x, y } => ('C', vec![x1, y1, x2, y2, x, y]),
            S::Quadratic { x1, y1, x, y } => ('Q', vec![x1, y1, x, y]),
            S::ClosePath => ('Z', vec![]),
        });
    }
    Some(out)
}

/// Value of a track at a (possibly fractional) frame. `None` for an empty track.
pub fn value_at(track: &Track, frame: f64) -> Option<Value> {
    let keys = &track.keys;
    let first = keys.first()?;
    if frame <= first.frame as f64 || keys.len() == 1 {
        return Some(first.value.clone());
    }
    let last = keys.last()?;
    if frame >= last.frame as f64 {
        return Some(last.value.clone());
    }
    // keys are sorted; find the segment
    let idx = keys.partition_point(|k| (k.frame as f64) <= frame);
    let k0: &Key = &keys[idx - 1];
    // Step props (a paint layer's cel, text, visibility…) hold each key until the next.
    if holds(&track.prop) {
        return Some(k0.value.clone());
    }
    let k1: &Key = &keys[idx];
    let span = (k1.frame - k0.frame).max(1) as f64;
    let t = ease(k0.ease, (frame - k0.frame as f64) / span);
    Some(interpolate(&k0.value, &k1.value, t))
}

/// A prop that steps from key to key instead of interpolating ([`props::Anim::Step`]).
fn holds(prop: &str) -> bool {
    props::NODE_PROPS.iter().chain(props::SCENE_PROPS.iter()).any(|s| s.anim == props::Anim::Step && s.name == prop)
}

/// A copy of the scene with every track applied at `frame`. The copy keeps its
/// tracks (so callers can still inspect them) but its props hold the evaluated values.
/// Tracks whose target or prop no longer exists are skipped.
pub fn evaluate(scene: &Scene, frame: f64) -> Scene {
    let mut out = scene.clone();
    apply_tracks(&mut out, frame);
    out
}

/// In-place variant of [`evaluate`].
pub fn apply_tracks(scene: &mut Scene, frame: f64) {
    if scene.tracks.is_empty() {
        return;
    }
    let tracks = std::mem::take(&mut scene.tracks);
    for track in &tracks {
        let Some(v) = value_at(track, frame) else { continue };
        if track.target == CAMERA_TARGET {
            let _ = props::scene_set_unchecked(scene, &format!("camera.{}", track.prop.trim_start_matches("camera.")), v);
        } else if let Some(node) = scene.nodes.get_mut(&track.target) {
            let _ = props::set_unchecked(node, &track.prop, v);
        }
    }
    scene.tracks = tracks;
}

/// Insert or replace a key in a sorted key list (one key per frame).
pub fn upsert_key(keys: &mut Vec<Key>, key: Key) {
    match keys.binary_search_by_key(&key.frame, |k| k.frame) {
        Ok(i) => keys[i] = key,
        Err(i) => keys.insert(i, key),
    }
}

/// Timecode `HH:MM:SS:FF` for a frame at `fps`.
pub fn timecode(frame: u32, fps: u32) -> String {
    let fps = fps.max(1);
    let total_s = frame / fps;
    let ff = frame % fps;
    format!("{:02}:{:02}:{:02}:{:02}", total_s / 3600, (total_s / 60) % 60, total_s % 60, ff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, NodeKind, SceneKind};

    #[test]
    fn eases_hit_endpoints() {
        for e in [Ease::Linear, Ease::Ease, Ease::EaseIn, Ease::EaseOut, Ease::EaseInOut, Ease::BackOut, Ease::ElasticOut, Ease::BounceOut] {
            assert!((ease(e, 0.0)).abs() < 1e-6, "{e:?}");
            assert!((ease(e, 1.0) - 1.0).abs() < 1e-6, "{e:?}");
        }
        assert_eq!(ease(Ease::Hold, 0.99), 0.0);
        assert!(ease(Ease::EaseIn, 0.25) < 0.25);
    }

    #[test]
    fn track_values() {
        let tr = Track {
            target: "a".into(),
            prop: "x".into(),
            keys: vec![
                Key { frame: 0, value: json!(0), ease: Ease::Linear },
                Key { frame: 10, value: json!(100), ease: Ease::Hold },
                Key { frame: 20, value: json!(200), ease: Ease::Linear },
            ],
        };
        assert_eq!(value_at(&tr, 5.0), Some(json!(50.0)));
        assert_eq!(value_at(&tr, 15.0), Some(json!(100)));
        assert_eq!(value_at(&tr, 25.0), Some(json!(200)));
        assert_eq!(value_at(&tr, -3.0), Some(json!(0)));
    }

    #[test]
    fn step_props_hold_until_the_next_key() {
        let key = |frame, value| Key { frame, value: json!(value), ease: Ease::Linear };
        let cel = Track { target: "a".into(), prop: "cel".into(), keys: vec![key(0, 0), key(2, 1), key(4, 2)] };
        let at = |f: f64| value_at(&cel, f);
        assert_eq!([at(1.0), at(2.0), at(3.0), at(3.9), at(4.0), at(9.0)], [0, 1, 1, 1, 2, 2].map(|v| Some(json!(v))));
        let dash = Track {
            target: "a".into(),
            prop: "stroke.dash".into(),
            keys: vec![Key { frame: 0, value: json!([8, 4]), ease: Ease::Linear }, Key { frame: 10, value: json!([2, 2]), ease: Ease::Linear }],
        };
        assert_eq!(value_at(&dash, 5.0), Some(json!([8, 4])), "number arrays of a step prop do not lerp");
    }

    #[test]
    fn colors_and_paths() {
        assert_eq!(interpolate(&json!("#000000"), &json!("#ffffff"), 0.5), json!("#808080"));
        assert_eq!(interpolate(&json!("M0 0 L10 0"), &json!("M0 0 L20 10"), 0.5), json!("M 0 0 L 15 5"));
        // structure mismatch holds
        assert_eq!(interpolate(&json!("M0 0 L10 0"), &json!("M0 0 Q5 5 10 0"), 0.5), json!("M0 0 L10 0"));
        assert_eq!(interpolate(&json!("open"), &json!("closed"), 0.5), json!("open"));
    }

    #[test]
    fn evaluate_scene() {
        let mut s = Scene::new("s", "s", SceneKind::Shot, 100, 100, 24);
        let n = Node::new("a", "a", NodeKind::Rect { w: 10.0, h: 10.0, r: 0.0 });
        s.roots.push("a".into());
        s.nodes.insert("a".into(), n);
        s.tracks.push(Track { target: "a".into(), prop: "x".into(), keys: vec![Key { frame: 0, value: json!(0), ease: Ease::Linear }, Key { frame: 10, value: json!(10), ease: Ease::Linear }] });
        s.tracks.push(Track { target: "camera".into(), prop: "zoom".into(), keys: vec![Key { frame: 0, value: json!(1), ease: Ease::Linear }, Key { frame: 10, value: json!(2), ease: Ease::Linear }] });
        let e = evaluate(&s, 5.0);
        assert_eq!(e.nodes["a"].x, 5.0);
        assert_eq!(e.camera.zoom, 1.5);
        assert_eq!(s.nodes["a"].x, 0.0);
    }

    #[test]
    fn timecodes() {
        assert_eq!(timecode(0, 24), "00:00:00:00");
        assert_eq!(timecode(24 * 61 + 5, 24), "00:01:01:05");
    }
}
