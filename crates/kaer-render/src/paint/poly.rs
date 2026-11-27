//! Filled polygons.
//!
//! Coverage is the exact area of each pixel inside the outline: every edge adds
//! its signed area to an accumulation row, and a running sum along the row turns
//! that into coverage (nonzero winding, so overlaps fill once). An optional
//! feather blurs the coverage before it is composited source-over.

use super::blur::{blur_plane, box_radius, reach, Outside};
use super::layer::{DirtyRect, LayerPixels};
use kaer_core::color::Rgba;
use rayon::prelude::*;

/// Largest `feather` honoured, px; larger values are clamped.
pub const MAX_FEATHER: f32 = 256.0;
/// Rows rasterised by one parallel task.
const BAND: usize = 32;
/// Alpha below this cannot change an 8-bit pixel (it moves a channel by under
/// 0.25), so the pixel is skipped.
const EPSILON: f32 = 1.0 / 1024.0;
/// Far bound for pixel coordinates (junk input stays finite in i32).
const FAR: f64 = 1.0e9;

/// Fill the polygon through `points` (layer px, closed automatically) with
/// `color` × `opacity`, source-over onto the premultiplied layer. Edges are
/// anti-aliased by exact pixel area; self-overlaps fill once (nonzero winding).
/// `feather` > 0 (≤ [`MAX_FEATHER`]) softens the edge over about that many px,
/// centred on the outline. Non-finite points are skipped. Returns the rect of
/// the pixels that changed (empty when none did).
pub fn fill_polygon(layer: &mut LayerPixels, points: &[[f64; 2]], color: Rgba, opacity: f32, feather: f32) -> DirtyRect {
    let pts: Vec<[f64; 2]> = points.iter().copied().filter(|p| p[0].is_finite() && p[1].is_finite()).collect();
    let opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 };
    let k = opacity * color.a as f32 / 255.0;
    if pts.len() < 3 || k <= 0.0 || layer.w == 0 || layer.h == 0 {
        return DirtyRect::default();
    }
    let feather = if feather.is_finite() { feather.clamp(0.0, MAX_FEATHER) } else { 0.0 };
    // The 5–95% ramp of a Gaussian is about 3.3σ.
    let radius = box_radius(feather / 3.3);
    // Coverage that far outside the layer still blurs into it.
    let pad = reach(radius);
    let reachable = DirtyRect::new(-pad, -pad, layer.w as i32 + 2 * pad, layer.h as i32 + 2 * pad);
    let region = grow(bounds(&pts), pad).intersect(&reachable);
    if region.is_empty() {
        return DirtyRect::default();
    }
    let mut cov = coverage(&pts, region);
    blur_plane(&mut cov, region.w as usize, region.h as usize, radius, Outside::Zero);
    composite(layer, &cov, region, color, k)
}

/// `r` grown by `by` px on every side.
fn grow(r: DirtyRect, by: i32) -> DirtyRect {
    DirtyRect::new(r.x - by, r.y - by, r.w + 2 * by, r.h + 2 * by)
}

/// Pixel box around the points (clamped to ±[`FAR`]).
fn bounds(pts: &[[f64; 2]]) -> DirtyRect {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in pts {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let lo = |v: f64| v.floor().clamp(-FAR, FAR) as i32;
    let hi = |v: f64| v.ceil().clamp(-FAR, FAR) as i32;
    DirtyRect::new(lo(x0), lo(y0), hi(x1) - lo(x0), hi(y1) - lo(y0))
}

/// One edge, top to bottom; `dir` is +1 when the outline runs down it.
#[derive(Clone, Copy)]
struct Edge {
    x0: f64,
    y0: f64,
    y1: f64,
    /// x per unit of y.
    slope: f64,
    dir: f64,
}

/// Coverage 0..1 of every pixel in `region` (row-major, `region.w` per row).
fn coverage(pts: &[[f64; 2]], region: DirtyRect) -> Vec<f32> {
    let mut edges = Vec::with_capacity(pts.len());
    for (i, a) in pts.iter().enumerate() {
        let b = pts[(i + 1) % pts.len()];
        if a[1] == b[1] {
            continue;
        }
        let (top, bot, dir) = if a[1] < b[1] { (*a, b, 1.0) } else { (b, *a, -1.0) };
        let slope = (bot[0] - top[0]) / (bot[1] - top[1]);
        // a near-flat edge of junk magnitude covers no area worth an overflow
        if slope.is_finite() {
            edges.push(Edge { x0: top[0], y0: top[1], y1: bot[1], slope, dir });
        }
    }
    let w = region.w as usize;
    let mut cov = vec![0.0f32; w * region.h as usize];
    cov.par_chunks_mut(BAND * w).enumerate().for_each(|(band, rows)| {
        let top = region.y + (band * BAND) as i32;
        let bottom = top + (rows.len() / w) as i32;
        for e in &edges {
            if e.y1 <= top as f64 || e.y0 >= bottom as f64 {
                continue;
            }
            let first = (e.y0.floor() as i32).max(top);
            let last = (e.y1.ceil() as i32).min(bottom);
            for y in first..last {
                let ya = e.y0.max(y as f64);
                let yb = e.y1.min((y + 1) as f64);
                if yb <= ya {
                    continue;
                }
                let xa = e.x0 + (ya - e.y0) * e.slope;
                let xb = e.x0 + (yb - e.y0) * e.slope;
                if !(xa.is_finite() && xb.is_finite()) {
                    continue;
                }
                let row = &mut rows[(y - top) as usize * w..][..w];
                accumulate(row, region.x, xa.min(xb), xa.max(xb), (yb - ya) * e.dir);
            }
        }
        for row in rows.chunks_exact_mut(w) {
            let mut sum = 0.0f32;
            for v in row.iter_mut() {
                sum += *v;
                *v = sum.abs().min(1.0);
            }
        }
    });
    cov
}

/// Add one row piece of an edge to `row` (pixel `x0` at index 0): the piece
/// spans `lo..=hi` in x and `d` (signed) in y. Afterwards the running sum at a
/// pixel is the piece's signed area right of the edge up to that pixel's right
/// side; pieces left of the row add all of `d` at index 0.
fn accumulate(row: &mut [f32], x0: i32, lo: f64, hi: f64, d: f64) {
    let last = x0 + row.len() as i32 - 1;
    let a = (lo.floor().clamp(-FAR, FAR) as i32).max(x0);
    let b = (hi.ceil().clamp(-FAR, FAR) as i32).min(last);
    if a > b {
        if hi < x0 as f64 {
            row[0] += d as f32;
        }
        return;
    }
    let mut prev = 0.0;
    for i in a..=b {
        let cur = d * right_of(lo, hi, (i + 1) as f64);
        row[(i - x0) as usize] += (cur - prev) as f32;
        prev = cur;
    }
}

/// Mean over a piece whose x runs evenly from `lo` to `hi` of the part of the
/// pixel ending at `c` that lies right of the piece: `clamp(c − x, 0, 1)`.
fn right_of(lo: f64, hi: f64, c: f64) -> f64 {
    if c <= lo {
        return 0.0;
    }
    if c >= hi + 1.0 {
        return 1.0;
    }
    if hi - lo < 1e-9 {
        return (c - lo).clamp(0.0, 1.0);
    }
    // ∫ clamp(u, 0, 1) du from −∞
    let area = |u: f64| {
        if u <= 0.0 {
            0.0
        } else if u <= 1.0 {
            0.5 * u * u
        } else {
            u - 0.5
        }
    };
    ((area(c - lo) - area(c - hi)) / (hi - lo)).clamp(0.0, 1.0)
}

/// Source-over `color × coverage × k` for the part of `region` on the layer;
/// returns the rect of the pixels that changed.
fn composite(layer: &mut LayerPixels, cov: &[f32], region: DirtyRect, color: Rgba, k: f32) -> DirtyRect {
    let vis = region.clip(layer.w, layer.h);
    if vis.is_empty() {
        return DirtyRect::default();
    }
    let (cr, cg, cb) = (color.r as f32, color.g as f32, color.b as f32);
    let stride = layer.w as usize * 4;
    let rw = region.w as usize;
    let band = &mut layer.data[vis.y as usize * stride..vis.bottom() as usize * stride];
    let spans: Vec<Option<(i32, i32)>> = band
        .par_chunks_mut(stride)
        .enumerate()
        .map(|(ly, pixels)| {
            let y = vis.y + ly as i32;
            let src = &cov[(y - region.y) as usize * rw..][..rw];
            let mut span: Option<(i32, i32)> = None;
            for x in vis.x..vis.right() {
                let a = (src[(x - region.x) as usize] * k).min(1.0);
                if a < EPSILON {
                    continue;
                }
                let inv = 1.0 - a;
                let px = &mut pixels[x as usize * 4..x as usize * 4 + 4];
                let old = [px[0], px[1], px[2], px[3]];
                px[0] = to_u8(cr * a + px[0] as f32 * inv);
                px[1] = to_u8(cg * a + px[1] as f32 * inv);
                px[2] = to_u8(cb * a + px[2] as f32 * inv);
                px[3] = to_u8(255.0 * a + px[3] as f32 * inv);
                if px[..] != old[..] {
                    span = Some(span.map_or((x, x), |(lo, _)| (lo, x)));
                }
            }
            span
        })
        .collect();
    let mut out = DirtyRect::default();
    for (ly, span) in spans.into_iter().enumerate() {
        if let Some((x0, x1)) = span {
            out = out.union(&DirtyRect::new(x0, vis.y + ly as i32, x1 - x0 + 1, 1));
        }
    }
    out
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_of_matches_a_numeric_mean() {
        for (lo, hi, c) in [(0.2, 0.7, 1.0), (0.5, 3.5, 2.0), (-1.0, 4.0, 0.3), (2.0, 2.0, 2.4), (1.0, 1.5, 2.6)] {
            let n = 20_000;
            let mean: f64 = (0..n).map(|i| lo + (hi - lo) * (i as f64 + 0.5) / n as f64).map(|x| (c - x).clamp(0.0, 1.0)).sum::<f64>() / n as f64;
            assert!((right_of(lo, hi, c) - mean).abs() < 1e-4, "{lo} {hi} {c}: {} vs {mean}", right_of(lo, hi, c));
        }
    }

    #[test]
    fn pieces_left_of_the_row_count_in_full() {
        let mut row = vec![0.0f32; 4];
        accumulate(&mut row, 10, 2.0, 5.0, 0.5);
        accumulate(&mut row, 10, 8.0, 11.5, -0.25);
        let sums: Vec<f32> = row
            .iter()
            .scan(0.0, |s, v| {
                *s += v;
                Some(*s)
            })
            .collect();
        assert!((sums[3] - 0.25).abs() < 1e-6, "{sums:?}");
        assert!((sums[0] - (0.5 - 0.25 * right_of(8.0, 11.5, 11.0) as f32)).abs() < 1e-6, "{sums:?}");
    }
}
