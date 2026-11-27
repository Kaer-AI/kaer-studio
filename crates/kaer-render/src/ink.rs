//! Variable-width vector strokes ("ink"): pressure-sensitive points → a filled
//! outline polygon → smoothed SVG path data. Clean line art that stays vector.
//!
//! Pipeline: clean the input → resolve pressure (given, or simulated from speed) →
//! flatten a centripetal Catmull–Rom spline through the points → streamline
//! (exponential follow) and smooth the centre line → radius per point from
//! pressure, thinning and tapers (slope-limited so the outline never folds) →
//! split at corners too sharp for the local width → offset each run into a ring
//! with round caps. Overlapping runs give round joins at corners, and every ring
//! has the same orientation, so the union fills correctly under the nonzero rule
//! (SVG's default) with no spikes.

/// Options for [`ink_path`] / [`ink_outline`].
#[derive(Clone, Debug)]
pub struct InkOptions {
    /// Base diameter in px.
    pub size: f64,
    /// 0..1 — how much low pressure narrows the line.
    pub thinning: f64,
    /// 0..1 — corner softening of the outline.
    pub smoothing: f64,
    /// 0..1 — input point smoothing.
    pub streamline: f64,
    /// Taper length at the start / end in px (0 = none).
    pub taper_start: f64,
    /// Taper length at the end in px (0 = none).
    pub taper_end: f64,
    /// Fake pressure from speed when points carry none.
    pub simulate_pressure: bool,
}

impl Default for InkOptions {
    fn default() -> Self {
        InkOptions { size: 8.0, thinning: 0.6, smoothing: 0.5, streamline: 0.5, taper_start: 0.0, taper_end: 0.0, simulate_pressure: true }
    }
}

use crate::paint::curve;
use std::fmt::Write as _;

/// Outline of a stroke as ONE polygon. Points are `[x, y, pressure]` (pressure 0..1,
/// or <0 = unknown).
///
/// A stroke with sharp corners is made of several closed rings (see
/// [`ink_outlines`]); they are concatenated here, each ring closed explicitly and
/// followed by a return to the first ring's start, so the bridging edges cancel and
/// the polygon fills exactly like the rings under the nonzero rule. Empty input
/// gives an empty polygon.
pub fn ink_outline(points: &[[f64; 3]], opts: &InkOptions) -> Vec<[f64; 2]> {
    let rings = ink_outlines(points, opts);
    let Some(hub) = rings.first().and_then(|r| r.first()).copied() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(rings.iter().map(|r| r.len() + 2).sum());
    for (i, ring) in rings.iter().enumerate() {
        out.extend_from_slice(ring);
        out.push(ring[0]);
        if i > 0 {
            out.push(hub);
        }
    }
    out
}

/// Closed, smoothed SVG path data for the stroke outline: one `M … Q … Z` subpath
/// per ring, corners rounded with quadratic curves through edge midpoints.
/// Coordinates have at most 2 decimals. Fill with the nonzero rule (the default).
/// Empty input gives an empty string.
pub fn ink_path(points: &[[f64; 3]], opts: &InkOptions) -> String {
    let rings = ink_outlines(points, opts);
    let mut out = String::with_capacity(rings.iter().map(|r| r.len() * 24).sum());
    for ring in &rings {
        if ring.len() < 3 {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        write_ring(&mut out, ring);
    }
    out
}

/// The closed rings (first point not repeated) whose nonzero union is the stroke.
/// All rings share one orientation. One ring for smooth strokes and dots; corners
/// sharper than the local width allows start a new ring.
pub fn ink_outlines(points: &[[f64; 3]], opts: &InkOptions) -> Vec<Vec<[f64; 2]>> {
    let o = Opts::new(opts);
    let raw = curve::clean(points, 1e-3);
    if raw.is_empty() {
        return Vec::new();
    }
    let raw = resolve_pressure(raw, &o);
    let line = centre_line(&raw, &o);
    let total = arc_total(&line);
    if line.len() < 2 || total < 0.05 {
        let p = raw.iter().map(|q| q[2]).fold(0.0f64, f64::max);
        return vec![dot_ring(raw[0][0], raw[0][1], o.radius(p))];
    }
    let radii = radii(&line, &o, total);
    let mut rings = Vec::new();
    for (a, b) in runs(&line, &radii) {
        rings.push(run_ring(&line[a..=b], &radii[a..=b]));
    }
    rings
}

/// Length in px of the polyline through `points` (e.g. to turn a 0..1 taper
/// fraction into `taper_start` / `taper_end` px). Non-finite points are ignored.
pub fn ink_length(points: &[[f64; 3]]) -> f64 {
    let pts = curve::clean(points, 0.0);
    pts.windows(2).map(|w| curve::dist(&w[0], &w[1])).sum()
}

/// Bounds `[x, y, w, h]` of the stroke outline; `None` for empty input.
pub fn ink_bounds(points: &[[f64; 3]], opts: &InkOptions) -> Option<[f64; 4]> {
    let rings = ink_outlines(points, opts);
    let mut it = rings.iter().flatten();
    let first = it.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first[0], first[1], first[0], first[1]);
    for p in it {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}

/// Sanitised options.
struct Opts {
    size: f64,
    thinning: f64,
    smoothing: f64,
    streamline: f64,
    taper_start: f64,
    taper_end: f64,
    simulate: bool,
}

impl Opts {
    fn new(o: &InkOptions) -> Opts {
        let unit = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let len = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Opts {
            size: if o.size.is_finite() && o.size > 0.0 { o.size.min(4096.0) } else { 8.0 },
            thinning: unit(o.thinning),
            smoothing: unit(o.smoothing),
            streamline: unit(o.streamline),
            taper_start: len(o.taper_start),
            taper_end: len(o.taper_end),
            simulate: o.simulate_pressure,
        }
    }

    /// Radius at `pressure` before tapering.
    fn radius(&self, pressure: f64) -> f64 {
        (self.size * 0.5 * (1.0 - self.thinning * (1.0 - pressure.clamp(0.0, 1.0)))).max(0.01)
    }
}

/// Give every point a pressure in 0..1: known values carry forward over unknown
/// ones; with none known, simulate from speed (fast = thin) or use 1.
fn resolve_pressure(mut pts: Vec<[f64; 3]>, o: &Opts) -> Vec<[f64; 3]> {
    let first_known = pts.iter().map(|p| p[2]).find(|&p| p >= 0.0);
    match first_known {
        Some(mut last) => {
            for p in pts.iter_mut() {
                if p[2] >= 0.0 {
                    last = p[2].min(1.0);
                }
                p[2] = last;
            }
        }
        None if o.simulate && pts.len() > 1 => {
            let speed = |i: usize| (curve::dist(&pts[i - 1], &pts[i]) / o.size).min(1.0);
            let mut pr = 1.0 - 0.7 * speed(1);
            let mut out = Vec::with_capacity(pts.len());
            for i in 0..pts.len() {
                if i > 0 {
                    pr += (1.0 - 0.7 * speed(i) - pr) * 0.4;
                }
                out.push(pr);
            }
            for (p, v) in pts.iter_mut().zip(out) {
                p[2] = v;
            }
        }
        None => pts.iter_mut().for_each(|p| p[2] = 1.0),
    }
    pts
}

/// Dense, streamlined and smoothed centre line.
fn centre_line(raw: &[[f64; 3]], o: &Opts) -> Vec<[f64; 3]> {
    let step = (o.size * 0.3).clamp(0.5, 4.0);
    let mut line = curve::flatten(raw, step);
    if o.streamline > 0.0 && line.len() > 2 {
        let k = 1.0 - o.streamline * 0.8;
        let end = line[line.len() - 1];
        for i in 1..line.len() {
            let prev = line[i - 1];
            line[i][0] = prev[0] + (line[i][0] - prev[0]) * k;
            line[i][1] = prev[1] + (line[i][1] - prev[1]) * k;
        }
        let n = line.len();
        line[n - 1] = end;
    }
    curve::smooth(&mut line, (o.smoothing * 6.0).round() as usize);
    curve::clean(&line, 0.05)
}

fn arc_total(line: &[[f64; 3]]) -> f64 {
    line.windows(2).map(|w| curve::dist(&w[0], &w[1])).sum()
}

/// Radius per centre-line point: pressure, thinning and tapers, then limited so
/// it changes by less than the distance travelled (no folded outlines).
fn radii(line: &[[f64; 3]], o: &Opts, total: f64) -> Vec<f64> {
    let ease = |d: f64, len: f64| {
        if len <= 0.0 {
            1.0
        } else {
            let t = (d / len).clamp(0.0, 1.0);
            t * (2.0 - t)
        }
    };
    let mut s = 0.0;
    let mut r: Vec<f64> = Vec::with_capacity(line.len());
    for (i, p) in line.iter().enumerate() {
        if i > 0 {
            s += curve::dist(&line[i - 1], p);
        }
        let taper = ease(s, o.taper_start).min(ease(total - s, o.taper_end));
        r.push((o.radius(p[2]) * taper).max(0.01));
    }
    let ds: Vec<f64> = line.windows(2).map(|w| curve::dist(&w[0], &w[1])).collect();
    for i in 1..r.len() {
        r[i] = r[i].min(r[i - 1] + 0.9 * ds[i - 1]);
    }
    for i in (0..r.len() - 1).rev() {
        r[i] = r[i].min(r[i + 1] + 0.9 * ds[i]);
    }
    r
}

/// Split the centre line into runs `[a, b]` (inclusive) at vertices whose turn is
/// sharper than the local radius allows (the inner offset would fold).
fn runs(line: &[[f64; 3]], radii: &[f64]) -> Vec<(usize, usize)> {
    let n = line.len();
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..n - 1 {
        let (d0, l0) = dir(&line[i - 1], &line[i]);
        let (d1, l1) = dir(&line[i], &line[i + 1]);
        let turn = (d0[0] * d1[0] + d0[1] * d1[1]).clamp(-1.0, 1.0).acos();
        if turn > 1.05 || radii[i] * turn > 0.9 * l0.min(l1) {
            out.push((start, i));
            start = i;
        }
    }
    out.push((start, n - 1));
    out
}

/// Unit direction and length from `a` to `b` (x axis for coincident points).
fn dir(a: &[f64; 3], b: &[f64; 3]) -> ([f64; 2], f64) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx.hypot(dy);
    if l > 1e-12 {
        ([dx / l, dy / l], l)
    } else {
        ([1.0, 0.0], 0.0)
    }
}

/// Left normal of a unit direction.
#[inline]
fn normal(d: [f64; 2]) -> [f64; 2] {
    [-d[1], d[0]]
}

/// Ring for one run: left side forward, round end cap, right side back, round start cap.
fn run_ring(pts: &[[f64; 3]], r: &[f64]) -> Vec<[f64; 2]> {
    let n = pts.len();
    let dirs: Vec<[f64; 2]> = pts.windows(2).map(|w| dir(&w[0], &w[1]).0).collect();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for i in 0..n {
        let (nv, scale) = if i == 0 {
            (normal(dirs[0]), 1.0)
        } else if i == n - 1 {
            (normal(dirs[n - 2]), 1.0)
        } else {
            let (a, b) = (normal(dirs[i - 1]), normal(dirs[i]));
            let s = [a[0] + b[0], a[1] + b[1]];
            let len = s[0].hypot(s[1]);
            if len < 1e-9 {
                (a, 1.0)
            } else {
                // Keep the full width through bends (miter), bounded.
                ([s[0] / len, s[1] / len], 1.0 / (len * 0.5).max(0.6))
            }
        };
        let off = r[i] * scale;
        left.push([pts[i][0] + nv[0] * off, pts[i][1] + nv[1] * off]);
        right.push([pts[i][0] - nv[0] * off, pts[i][1] - nv[1] * off]);
    }
    let mut ring = Vec::with_capacity(2 * n + 34);
    ring.extend_from_slice(&left);
    cap(&mut ring, &pts[n - 1], r[n - 1], dirs[n - 2], 1.0);
    ring.extend(right.iter().rev());
    cap(&mut ring, &pts[0], r[0], dirs[0], -1.0);
    ring
}

/// Interior points of a semicircular cap at `p` from the left side to the right
/// (`sign` 1, end cap, bulging forward) or right to left (`sign` −1, start cap).
fn cap(ring: &mut Vec<[f64; 2]>, p: &[f64; 3], r: f64, d: [f64; 2], sign: f64) {
    let nv = normal(d);
    // Odd count so the cap tip (φ = π/2) is always a vertex.
    let k = ((r * 0.8).ceil() as usize).clamp(3, 15) | 1;
    for j in 1..=k {
        let phi = std::f64::consts::PI * j as f64 / (k + 1) as f64;
        let (c, s) = (phi.cos(), phi.sin());
        ring.push([p[0] + sign * r * (nv[0] * c + d[0] * s), p[1] + sign * r * (nv[1] * c + d[1] * s)]);
    }
}

/// Circle ring for a dot, oriented like run rings.
fn dot_ring(x: f64, y: f64, r: f64) -> Vec<[f64; 2]> {
    let k = ((r * 1.5).ceil() as usize).clamp(8, 48);
    (0..k)
        .map(|j| {
            let a = std::f64::consts::TAU * j as f64 / k as f64;
            [x + r * a.cos(), y - r * a.sin()]
        })
        .collect()
}

/// `M mid Q p mid … Z` through edge midpoints.
fn write_ring(out: &mut String, ring: &[[f64; 2]]) {
    let n = ring.len();
    let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let m0 = mid(ring[n - 1], ring[0]);
    out.push('M');
    push_pt(out, m0);
    for i in 0..n {
        let p = ring[i];
        let m = mid(p, ring[(i + 1) % n]);
        out.push('Q');
        push_pt(out, p);
        out.push(' ');
        push_pt(out, m);
    }
    out.push('Z');
}

fn push_pt(out: &mut String, p: [f64; 2]) {
    push_num(out, p[0]);
    out.push(',');
    push_num(out, p[1]);
}

/// Number with at most 2 decimals, trailing zeros trimmed, no `-0`.
fn push_num(out: &mut String, v: f64) {
    let v = if v.is_finite() { (v * 100.0).round() / 100.0 } else { 0.0 };
    let v = if v == 0.0 { 0.0 } else { v };
    let start = out.len();
    let _ = write!(out, "{v:.2}");
    while out.ends_with('0') {
        out.pop();
    }
    if out.ends_with('.') {
        out.pop();
    }
    if out.len() == start {
        out.push('0');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(ring: &[[f64; 2]]) -> f64 {
        let n = ring.len();
        (0..n).map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        }).sum::<f64>() * 0.5
    }

    #[test]
    fn numbers_are_compact() {
        let mut s = String::new();
        push_num(&mut s, 1.0);
        s.push(' ');
        push_num(&mut s, -0.001);
        s.push(' ');
        push_num(&mut s, 2.456);
        assert_eq!(s, "1 0 2.46");
    }

    #[test]
    fn rings_share_orientation() {
        let pts = [[0.0, 0.0, 0.5], [100.0, 0.0, 0.9], [100.0, 4.0, 0.9], [0.0, 8.0, 0.5]];
        let opts = InkOptions { smoothing: 0.0, streamline: 0.0, ..Default::default() };
        let rings = ink_outlines(&pts, &opts);
        assert!(rings.len() >= 2, "hairpin should split");
        let sign = area(&rings[0]).signum();
        assert!(rings.iter().all(|r| area(r).signum() == sign));
        let dot = ink_outlines(&[[5.0, 5.0, 1.0]], &opts);
        assert_eq!(area(&dot[0]).signum(), sign);
    }
}
