//! Camera coverage. Agents cannot see what the camera frames without
//! rendering, so after a change that moves the camera (`animate` camera
//! presets, `edit` camera keys or settings) a few frames of the changed span
//! are checked, and a warning names each side where the frame shows past the
//! artwork. docs/TOOLS.md (animate, edit).

use kaer_core::anim::evaluate;
use kaer_core::geom::{fmt_num, frame_bounds, subtree_bounds, Rect};
use kaer_core::model::{Camera, Scene, SceneKind, CAMERA_TARGET};
use kaer_core::ops::Op;

/// Most frames checked per change.
const MAX_CHECKS: u32 = 12;
/// Frames between checks when the span is short enough.
const STEP: u32 = 12;
/// Gaps up to this many px are rounding, not a problem.
const SLACK: f64 = 2.0;

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

const SIDES: [Side; 4] = [Side::Left, Side::Top, Side::Right, Side::Bottom];

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
        }
    }

    fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
        }
    }

    /// How far inside the frame (`w`×`h`) the content's edge on this side is.
    fn gap(self, r: &Rect, w: f64, h: f64) -> f64 {
        match self {
            Side::Left => r.x,
            Side::Top => r.y,
            Side::Right => w - (r.x + r.w),
            Side::Bottom => h - (r.y + r.h),
        }
    }
}

/// What one side showed across the checked frames.
#[derive(Default)]
struct Seen {
    frames: Vec<u32>,
    worst: f64,
    /// Camera and gaps (this side, the opposite side) at the worst frame.
    at_worst: Option<(Camera, f64, f64)>,
}

/// Warnings for the camera after `ops` (applied to `scene`); empty when the
/// ops leave the camera alone, the scene has no visible top-level node, or
/// the artwork covers the frame. A side counts only when the artwork covers
/// it with the camera at rest (centred, zoom 1), so scenes that rely on
/// their background colour there stay quiet.
pub(crate) fn camera_warnings(scene: &Scene, ops: &[Op]) -> Vec<String> {
    let Some((first, last)) = affected(scene, ops) else { return Vec::new() };
    if !scene.roots.iter().any(|id| scene.nodes.get(id).is_some_and(|n| n.visible)) {
        return Vec::new();
    }
    let (w, h) = (scene.width as f64, scene.height as f64);
    let mut seen: [Seen; 4] = Default::default();
    for f in check_frames(first, last) {
        let ev = evaluate(scene, f as f64);
        let top: Vec<&String> = ev.roots.iter().filter(|id| ev.nodes.get(*id).is_some_and(|n| n.visible)).collect();
        let framed = top.iter().filter_map(|id| frame_bounds(&ev, id)).reduce(|a, b| a.union(&b));
        let rest = top.iter().filter_map(|id| subtree_bounds(&ev, id)).reduce(|a, b| a.union(&b));
        let (Some(framed), Some(rest)) = (framed, rest) else { continue };
        for (i, side) in SIDES.iter().enumerate() {
            let gap = side.gap(&framed, w, h);
            if gap <= SLACK || side.gap(&rest, w, h) > SLACK {
                continue;
            }
            let s = &mut seen[i];
            s.frames.push(f);
            if gap > s.worst {
                s.worst = gap;
                s.at_worst = Some((ev.camera, gap, side.opposite().gap(&framed, w, h)));
            }
        }
    }
    let shot = scene.kind == SceneKind::Shot;
    SIDES.iter().zip(seen.iter()).filter_map(|(side, s)| line(*side, s, shot, w, h)).collect()
}

/// `camera shows past the artwork on the left at frames 0–24 (by up to 60 px) — …`.
fn line(side: Side, s: &Seen, shot: bool, w: f64, h: f64) -> Option<String> {
    let (cam, gap, opposite) = s.at_worst?;
    let when = match (shot, s.frames.as_slice()) {
        (false, _) | (_, []) => String::new(),
        (true, [one]) => format!(" at frame {one}"),
        (true, [a, .., b]) => format!(" at frames {a}–{b}"),
    };
    let zoom = cam.zoom.max(1e-6);
    let fix = if opposite > SLACK {
        // both sides show past it: the frame is wider (or taller) than the artwork
        let size = if matches!(side, Side::Left | Side::Right) { w } else { h };
        let need = cam.zoom * size / (size - gap - opposite).max(1.0);
        format!("zoom in (camera zoom ≥ {}) there or widen the artwork", fmt_num((need * 100.0).ceil() / 100.0))
    } else {
        let shift = gap / zoom;
        match side {
            Side::Left => format!("keep camera x ≥ {} there or widen the artwork", fmt_num((cam.x + shift).ceil())),
            Side::Right => format!("keep camera x ≤ {} there or widen the artwork", fmt_num((cam.x - shift).floor())),
            Side::Top => format!("keep camera y ≥ {} there or widen the artwork", fmt_num((cam.y + shift).ceil())),
            Side::Bottom => format!("keep camera y ≤ {} there or widen the artwork", fmt_num((cam.y - shift).floor())),
        }
    };
    let by = if s.frames.len() > 1 { "by up to" } else { "by" };
    Some(format!("camera shows past the artwork on the {}{when} ({by} {} px) — {fix}", side.name(), fmt_num(s.worst.round())))
}

/// The frames whose camera `ops` changed: each written camera track's keyed
/// span (all frames for a track of under two keys), or every frame when the
/// camera itself was set. None when the camera is untouched.
fn affected(scene: &Scene, ops: &[Op]) -> Option<(u32, u32)> {
    let last = match scene.kind {
        SceneKind::Still => 0,
        SceneKind::Shot => scene.duration.max(1) - 1,
    };
    let mut span: Option<(u32, u32)> = None;
    let mut add = |a: u32, b: u32| {
        span = Some(match span {
            Some((x, y)) => (x.min(a), y.max(b)),
            None => (a, b),
        });
    };
    for op in ops {
        match op {
            Op::Track { target, keys, .. } if target == CAMERA_TARGET => {
                let lo = keys.iter().map(|k| k.frame).min();
                let hi = keys.iter().map(|k| k.frame).max();
                match (lo, hi) {
                    (Some(a), Some(b)) if a < b => add(a, b),
                    _ => add(0, last),
                }
            }
            Op::Scene { values } if values.keys().any(|k| k == "camera" || k.starts_with("camera.")) => add(0, last),
            _ => {}
        }
    }
    span.map(|(a, b)| (a.min(last), b.min(last)))
}

/// `first`, every [`STEP`] frames, and `last`; at most [`MAX_CHECKS`].
fn check_frames(first: u32, last: u32) -> Vec<u32> {
    let len = last - first;
    let step = STEP.max(len.div_ceil(MAX_CHECKS - 1)).max(1);
    let mut out: Vec<u32> = (0..).map(|i| first + i * step).take_while(|f| *f < last).collect();
    out.push(last);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_stay_few() {
        assert_eq!(check_frames(0, 0), [0]);
        assert_eq!(check_frames(0, 30), [0, 12, 24, 30]);
        let long = check_frames(0, 1000);
        assert!(long.len() <= MAX_CHECKS as usize + 1, "{long:?}");
        assert_eq!((long[0], *long.last().unwrap()), (0, 1000));
    }
}
