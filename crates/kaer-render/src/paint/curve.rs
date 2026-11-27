//! Polyline helpers shared by the brush engine and ink strokes: cleaning input
//! points, smoothing and centripetal Catmull–Rom flattening. Points are
//! `[x, y, pressure]`; pressure is interpolated linearly alongside position.

/// Drop non-finite points and points closer than `min_dist` to the previous kept one.
/// When the final input point was merged away, the last kept point moves onto it so
/// strokes always end exactly where the input ends.
pub fn clean(points: &[[f64; 3]], min_dist: f64) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = Vec::with_capacity(points.len());
    let mut merged_tail = false;
    for p in points {
        if !(p[0].is_finite() && p[1].is_finite()) {
            continue;
        }
        let pr = if p[2].is_finite() { p[2] } else { -1.0 };
        let q = [p[0], p[1], pr];
        match out.last() {
            Some(l) if dist(l, &q) < min_dist => merged_tail = true,
            _ => {
                out.push(q);
                merged_tail = false;
            }
        }
    }
    if merged_tail && out.len() > 1 {
        if let Some(last) = points.iter().rev().find(|p| p[0].is_finite() && p[1].is_finite()) {
            let n = out.len();
            let prev = out[n - 2];
            let cand = [last[0], last[1], out[n - 1][2]];
            if dist(&prev, &cand) >= min_dist {
                out[n - 1] = cand;
            }
        }
    }
    out
}

/// Euclidean distance of the xy parts.
#[inline]
pub fn dist(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

/// `passes` rounds of [1 2 1]/4 smoothing on interior points (ends stay fixed).
/// Pressure is smoothed too.
pub fn smooth(points: &mut [[f64; 3]], passes: usize) {
    let n = points.len();
    if n < 3 || passes == 0 {
        return;
    }
    let mut prev = points.to_vec();
    for _ in 0..passes {
        for i in 1..n - 1 {
            for c in 0..3 {
                points[i][c] = 0.25 * prev[i - 1][c] + 0.5 * prev[i][c] + 0.25 * prev[i + 1][c];
            }
        }
        prev.copy_from_slice(points);
    }
}

/// Flatten the centripetal Catmull–Rom spline through `points` into a polyline whose
/// steps are at most `max_step` px (capped at 256 sub-steps per input segment).
/// Centripetal knots never overshoot into loops on unevenly spaced input.
pub fn flatten(points: &[[f64; 3]], max_step: f64) -> Vec<[f64; 3]> {
    let n = points.len();
    if n < 3 {
        return flatten_linear(points, max_step);
    }
    let step = max_step.max(0.05);
    let mut out = Vec::with_capacity(n * 2);
    out.push(points[0]);
    for i in 0..n - 1 {
        let p1 = points[i];
        let p2 = points[i + 1];
        let p0 = if i == 0 { reflect(&p2, &p1) } else { points[i - 1] };
        let p3 = if i + 2 < n { points[i + 2] } else { reflect(&p1, &p2) };
        let chord = dist(&p1, &p2);
        let subs = ((chord / step).ceil() as usize).clamp(1, 256);
        let seg = Segment::new(p0, p1, p2, p3);
        for k in 1..=subs {
            let u = k as f64 / subs as f64;
            let mut q = if k == subs { p2 } else { seg.eval(u) };
            q[2] = p1[2] + (p2[2] - p1[2]) * u;
            out.push(q);
        }
    }
    out
}

/// Straight-line subdivision (used for 1–2 points).
fn flatten_linear(points: &[[f64; 3]], max_step: f64) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    let Some(first) = points.first() else {
        return out;
    };
    out.push(*first);
    for w in points.windows(2) {
        let subs = ((dist(&w[0], &w[1]) / max_step.max(0.05)).ceil() as usize).clamp(1, 4096);
        for k in 1..=subs {
            let u = k as f64 / subs as f64;
            out.push(lerp3(&w[0], &w[1], u));
        }
    }
    out
}

fn reflect(about_from: &[f64; 3], center: &[f64; 3]) -> [f64; 3] {
    [2.0 * center[0] - about_from[0], 2.0 * center[1] - about_from[1], center[2]]
}

/// Linear interpolation of all three components.
#[inline]
pub fn lerp3(a: &[f64; 3], b: &[f64; 3], t: f64) -> [f64; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// One centripetal Catmull–Rom span between `p1` and `p2`.
struct Segment {
    p: [[f64; 2]; 4],
    t: [f64; 4],
}

impl Segment {
    fn new(p0: [f64; 3], p1: [f64; 3], p2: [f64; 3], p3: [f64; 3]) -> Segment {
        let p = [[p0[0], p0[1]], [p1[0], p1[1]], [p2[0], p2[1]], [p3[0], p3[1]]];
        let knot = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]).hypot(b[1] - a[1])).sqrt().max(1e-6);
        let t1 = knot(p[0], p[1]);
        let t2 = t1 + knot(p[1], p[2]);
        let t3 = t2 + knot(p[2], p[3]);
        Segment { p, t: [0.0, t1, t2, t3] }
    }

    /// Point at local parameter `u` in 0..1 (Barry–Goldman pyramid).
    fn eval(&self, u: f64) -> [f64; 3] {
        let [t0, t1, t2, t3] = self.t;
        let t = t1 + (t2 - t1) * u;
        let mix = |a: [f64; 2], b: [f64; 2], ta: f64, tb: f64| -> [f64; 2] {
            let w = (t - ta) / (tb - ta);
            [a[0] + (b[0] - a[0]) * w, a[1] + (b[1] - a[1]) * w]
        };
        let a1 = mix(self.p[0], self.p[1], t0, t1);
        let a2 = mix(self.p[1], self.p[2], t1, t2);
        let a3 = mix(self.p[2], self.p[3], t2, t3);
        let b1 = mix(a1, a2, t0, t2);
        let b2 = mix(a2, a3, t1, t3);
        let c = mix(b1, b2, t1, t2);
        [c[0], c[1], 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatten_passes_through_inputs_and_bounds_steps() {
        let pts = [[0.0, 0.0, 1.0], [100.0, 0.0, 0.5], [100.0, 100.0, 0.2], [300.0, 120.0, 1.0]];
        let f = flatten(&pts, 3.0);
        assert_eq!(f.first().copied(), Some(pts[0]));
        assert_eq!(f.last().copied(), Some(pts[3]));
        for w in f.windows(2) {
            assert!(dist(&w[0], &w[1]) < 6.0);
        }
        assert!(f.iter().any(|p| (p[0] - 100.0).abs() < 1e-9 && (p[1] - 100.0).abs() < 1e-9));
    }

    #[test]
    fn clean_drops_bad_and_duplicate_points() {
        let pts = [[0.0, 0.0, 1.0], [f64::NAN, 1.0, 1.0], [0.01, 0.0, 1.0], [5.0, 0.0, 1.0], [5.01, 0.0, 1.0]];
        let c = clean(&pts, 0.1);
        assert_eq!(c.len(), 2);
        assert!((c[1][0] - 5.01).abs() < 1e-9);
    }
}
