//! Flood fill, gradients and clears.

use super::layer::{premultiply, DirtyRect, LayerPixels};
use image::RgbaImage;
use kaer_core::color::{parse_color, Rgba};
use kaer_core::{Gradient, GradientKind, GradientUnits, KaerError, Result, Spread};
use rayon::prelude::*;

/// Largest `expand` honoured (px); larger values are clamped.
pub const MAX_EXPAND: u32 = 64;

/// Flood fill from (x, y) with `color` (source-over; an opaque colour paints the
/// region opaque) and a softened 1 px outer edge.
///
/// Regions are found in `sample` (straight alpha, e.g. the merged render for
/// line-art-bounded fills) or in the layer itself when `None`. Sample pixels outside
/// the sample image act as walls, so a smaller sample limits the fill. `tolerance`
/// 0..1 is the premultiplied RGBA distance from the seed colour (0 = exact; all fully
/// transparent pixels are equal, so empty areas form one region). `expand` grows the
/// filled mask by N px (≤ [`MAX_EXPAND`]) so flats tuck under ink lines.
/// Returns the changed rect (empty when the seed is outside the layer or sample).
pub fn flood_fill(layer: &mut LayerPixels, sample: Option<&RgbaImage>, x: i32, y: i32, color: Rgba, tolerance: f32, expand: u32) -> DirtyRect {
    if !layer.bounds().contains(x, y) {
        return DirtyRect::default();
    }
    let tol = if tolerance.is_finite() { tolerance.clamp(0.0, 1.0) } else { 0.0 };
    let region = match sample {
        Some(img) => {
            let src = ImageSrc { img, w: layer.w.min(img.width()), h: layer.h.min(img.height()) };
            find_region(&src, layer.w, layer.h, x, y, tol)
        }
        None => find_region(&LayerSrc(layer), layer.w, layer.h, x, y, tol),
    };
    let Some(region) = region else {
        return DirtyRect::default();
    };
    let cov = coverage(&region, layer.w, layer.h, expand.min(MAX_EXPAND));
    paint_coverage(layer, &cov, color)
}

/// Colour source for region finding: premultiplied RGBA at (x, y), `None` = wall.
trait Sampler {
    fn get(&self, x: u32, y: u32) -> Option<[u8; 4]>;
}

struct LayerSrc<'a>(&'a LayerPixels);

impl Sampler for LayerSrc<'_> {
    #[inline]
    fn get(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let i = (y as usize * self.0.w as usize + x as usize) * 4;
        let d = &self.0.data;
        Some([d[i], d[i + 1], d[i + 2], d[i + 3]])
    }
}

struct ImageSrc<'a> {
    img: &'a RgbaImage,
    w: u32,
    h: u32,
}

impl Sampler for ImageSrc<'_> {
    #[inline]
    fn get(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.w || y >= self.h {
            return None;
        }
        Some(premultiply(self.img.get_pixel(x, y).0))
    }
}

/// Fixed-size bitset.
struct Bits(Vec<u64>);

impl Bits {
    fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    #[inline]
    fn get(&self, i: usize) -> bool {
        self.0[i >> 6] >> (i & 63) & 1 == 1
    }
    #[inline]
    fn set(&mut self, i: usize) {
        self.0[i >> 6] |= 1 << (i & 63);
    }
}

/// A filled region: membership bits over the layer and its bounding rect.
struct Region {
    bits: Bits,
    rect: DirtyRect,
}

/// Scanline flood fill; `None` when the seed is a wall.
fn find_region<S: Sampler>(src: &S, w: u32, h: u32, x: i32, y: i32, tol: f32) -> Option<Region> {
    let seed = src.get(x as u32, y as u32)?;
    let thr = (tol * 510.0) as f64;
    let thr2 = (thr * thr).round() as i64;
    let matches = |px: u32, py: u32| -> bool {
        match src.get(px, py) {
            Some(c) => {
                let d2: i64 = c
                    .iter()
                    .zip(seed.iter())
                    .map(|(&a, &b)| {
                        let d = a as i64 - b as i64;
                        d * d
                    })
                    .sum();
                d2 <= thr2
            }
            None => false,
        }
    };
    let wu = w as usize;
    let mut bits = Bits::new(wu * h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    let mut stack: Vec<(u32, u32)> = vec![(x as u32, y as u32)];
    while let Some((sx, sy)) = stack.pop() {
        let row = sy as usize * wu;
        if bits.get(row + sx as usize) || !matches(sx, sy) {
            continue;
        }
        let mut l = sx;
        while l > 0 && !bits.get(row + l as usize - 1) && matches(l - 1, sy) {
            l -= 1;
        }
        let mut r = sx;
        while r + 1 < w && !bits.get(row + r as usize + 1) && matches(r + 1, sy) {
            r += 1;
        }
        for i in l..=r {
            bits.set(row + i as usize);
        }
        x0 = x0.min(l);
        x1 = x1.max(r);
        y0 = y0.min(sy);
        y1 = y1.max(sy);
        let mut scan = |ny: u32| {
            let nrow = ny as usize * wu;
            let mut run = false;
            for i in l..=r {
                let ok = !bits.get(nrow + i as usize) && matches(i, ny);
                if ok && !run {
                    stack.push((i, ny));
                }
                run = ok;
            }
        };
        if sy > 0 {
            scan(sy - 1);
        }
        if sy + 1 < h {
            scan(sy + 1);
        }
    }
    if x0 > x1 {
        return None;
    }
    let rect = DirtyRect::new(x0 as i32, y0 as i32, (x1 - x0 + 1) as i32, (y1 - y0 + 1) as i32);
    Some(Region { bits, rect })
}

/// Per-pixel fill coverage (0..1) over `rect`.
struct Coverage {
    rect: DirtyRect,
    cov: Vec<f32>,
}

/// Dilate the region by `expand` px (disc) and add a soft 1 px outer edge.
fn coverage(region: &Region, w: u32, h: u32, expand: u32) -> Coverage {
    let n = expand as i32;
    let rect = DirtyRect::new(region.rect.x - n - 1, region.rect.y - n - 1, region.rect.w + 2 * n + 2, region.rect.h + 2 * n + 2).clip(w, h);
    let (rw, rh) = (rect.w as usize, rect.h as usize);
    let wu = w as usize;
    let mut inside = vec![false; rw * rh];
    for ly in 0..rh {
        let row = (rect.y as usize + ly) * wu + rect.x as usize;
        for lx in 0..rw {
            inside[ly * rw + lx] = region.bits.get(row + lx);
        }
    }
    if n > 0 {
        inside = dilate(&inside, rw, rh, n);
    }
    let mut cov = vec![0.0f32; rw * rh];
    for ly in 0..rh {
        for lx in 0..rw {
            let i = ly * rw + lx;
            cov[i] = if inside[i] { 1.0 } else { edge_weight(&inside, rw, rh, lx, ly) };
        }
    }
    Coverage { rect, cov }
}

/// Soft edge outside the mask: 0.5 next to an edge neighbour, 0.25 diagonal only.
fn edge_weight(inside: &[bool], rw: usize, rh: usize, lx: usize, ly: usize) -> f32 {
    let at = |dx: i32, dy: i32| -> bool {
        let x = lx as i32 + dx;
        let y = ly as i32 + dy;
        x >= 0 && y >= 0 && (x as usize) < rw && (y as usize) < rh && inside[y as usize * rw + x as usize]
    };
    if at(-1, 0) || at(1, 0) || at(0, -1) || at(0, 1) {
        0.5
    } else if at(-1, -1) || at(1, -1) || at(-1, 1) || at(1, 1) {
        0.25
    } else {
        0.0
    }
}

/// Disc dilation by `n` px: per-row distance to the nearest set pixel, then a
/// vertical window combining it with the row offset.
fn dilate(inside: &[bool], rw: usize, rh: usize, n: i32) -> Vec<bool> {
    let cap = (n + 1) as u16;
    let mut hd = vec![cap; rw * rh];
    for y in 0..rh {
        let row = &inside[y * rw..(y + 1) * rw];
        let out = &mut hd[y * rw..(y + 1) * rw];
        let mut d = cap;
        for x in 0..rw {
            d = if row[x] { 0 } else { (d + 1).min(cap) };
            out[x] = d;
        }
        d = cap;
        for x in (0..rw).rev() {
            d = if row[x] { 0 } else { (d + 1).min(cap) };
            out[x] = out[x].min(d);
        }
    }
    let r2 = ((n as f32 + 0.5) * (n as f32 + 0.5)) as i32;
    let mut out = vec![false; rw * rh];
    for y in 0..rh {
        let lo = (y as i32 - n).max(0) as usize;
        let hi = ((y as i32 + n) as usize).min(rh - 1);
        for x in 0..rw {
            out[y * rw + x] = (lo..=hi).any(|yy| {
                let dx = hd[yy * rw + x] as i32;
                let dy = yy as i32 - y as i32;
                dx <= n && dx * dx + dy * dy <= r2
            });
        }
    }
    out
}

/// Source-over `color × coverage`; returns the rect of touched pixels.
fn paint_coverage(layer: &mut LayerPixels, c: &Coverage, color: Rgba) -> DirtyRect {
    let ca = color.a as f32 / 255.0;
    let (cr, cg, cb) = (color.r as f32, color.g as f32, color.b as f32);
    let stride = layer.w as usize * 4;
    let rw = c.rect.w as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for ly in 0..c.rect.h as usize {
        let start = (c.rect.y as usize + ly) * stride + c.rect.x as usize * 4;
        let drow = &mut layer.data[start..start + rw * 4];
        for (lx, px) in drow.chunks_exact_mut(4).enumerate() {
            let v = c.cov[ly * rw + lx];
            if v <= 0.0 {
                continue;
            }
            let (gx, gy) = (c.rect.x + lx as i32, c.rect.y + ly as i32);
            x0 = x0.min(gx);
            x1 = x1.max(gx);
            y0 = y0.min(gy);
            y1 = y1.max(gy);
            over(px, [cr * ca * v, cg * ca * v, cb * ca * v, 255.0 * ca * v]);
        }
    }
    if x0 > x1 {
        return DirtyRect::default();
    }
    DirtyRect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
}

/// Source-over of a premultiplied source (0..255 scale) onto a premultiplied pixel.
#[inline]
fn over(px: &mut [u8], s: [f32; 4]) {
    over_with(px, s, 1.0 - s[3] / 255.0);
}

/// [`over`] with `inv` (1 − source alpha) worked out by the caller.
#[inline]
fn over_with(px: &mut [u8], s: [f32; 4], inv: f32) {
    for (d, &v) in px.iter_mut().zip(s.iter()) {
        *d = (v + *d as f32 * inv + 0.5).clamp(0.0, 255.0) as u8;
    }
}

/// Paint a gradient over the layer (source-over), limited to `rect` `[x, y, w, h]`
/// (default the whole layer). Box units are 0..1 of that rect; user units are layer
/// px. Unparsable stop colours are skipped; see [`try_gradient`] to get an error.
pub fn gradient(layer: &mut LayerPixels, g: &Gradient, rect: Option<[i32; 4]>) -> DirtyRect {
    let mut g2 = g.clone();
    g2.stops.retain(|s| parse_color(&s.color).is_ok());
    try_gradient(layer, &g2, rect).unwrap_or_default()
}

/// [`gradient`] that validates first: errors (nothing painted) when a stop colour
/// does not parse (`at` = `stops[i]`) or there are no stops.
pub fn try_gradient(layer: &mut LayerPixels, g: &Gradient, rect: Option<[i32; 4]>) -> Result<DirtyRect> {
    let lut = GradientLut::new(g)?;
    let full = match rect {
        Some(r) => DirtyRect::from_array(r),
        None => layer.bounds(),
    };
    let area = full.clip(layer.w, layer.h);
    if area.is_empty() {
        return Ok(DirtyRect::default());
    }
    let shape = Shape::new(g, full);
    let stride = layer.w as usize * 4;
    let span = area.x as usize * 4..area.right() as usize * 4;
    // Rows are independent, so they are painted in parallel.
    layer.data[area.y as usize * stride..area.bottom() as usize * stride]
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(r, row)| {
            let y = area.y + r as i32;
            for (i, px) in row[span.clone()].chunks_exact_mut(4).enumerate() {
                let x = area.x + i as i32;
                if let Some(t) = shape.t(x as f64 + 0.5, y as f64 + 0.5) {
                    lut.at(apply_spread(t, g.spread)).paint(px);
                }
            }
        });
    Ok(area)
}

/// Map a raw gradient parameter into 0..1 by the spread method.
fn apply_spread(t: f64, spread: Spread) -> f64 {
    if !t.is_finite() {
        return 1.0;
    }
    match spread {
        Spread::Pad => t.clamp(0.0, 1.0),
        Spread::Repeat => t - t.floor(),
        Spread::Reflect => {
            let m = t.rem_euclid(2.0);
            if m > 1.0 {
                2.0 - m
            } else {
                m
            }
        }
    }
}

/// The stops sampled into a table of what each colour does to a pixel.
struct GradientLut(Vec<Ink>);

const GRAD_LUT: usize = 1024;

impl GradientLut {
    fn new(g: &Gradient) -> Result<GradientLut> {
        if g.stops.is_empty() {
            return Err(KaerError::invalid("gradient has no stops")
                .with_hint("give at least one stop, e.g. \"stops\": [[0, \"#ffd9a8\"], [1, \"#6b5ca5\"]]")
                .at("stops"));
        }
        let mut stops = Vec::with_capacity(g.stops.len());
        let mut max_off = 0.0f64;
        for (i, s) in g.stops.iter().enumerate() {
            let c = parse_color(&s.color).map_err(|e| e.at(format!("stops[{i}]")))?;
            // SVG rule: offsets are clamped to 0..1 and never decrease.
            let off = if s.offset.is_finite() { s.offset.clamp(0.0, 1.0) } else { 0.0 }.max(max_off);
            max_off = off;
            let a = c.a as f32 / 255.0;
            stops.push((off, [c.r as f32 * a, c.g as f32 * a, c.b as f32 * a, c.a as f32]));
        }
        let table = (0..GRAD_LUT)
            .map(|i| {
                let t = i as f64 / (GRAD_LUT - 1) as f64;
                Ink::new(sample_stops(&stops, t))
            })
            .collect();
        Ok(GradientLut(table))
    }

    #[inline]
    fn at(&self, t: f64) -> Ink {
        let i = (t * (GRAD_LUT - 1) as f64 + 0.5) as usize;
        self.0[i.min(GRAD_LUT - 1)]
    }
}

/// One gradient colour (premultiplied, 0..255 scale) prepared for source-over,
/// so a pixel costs a lookup and at most one blend.
#[derive(Clone, Copy)]
enum Ink {
    /// Transparent: the pixel is left alone.
    Clear,
    /// Opaque: the pixel becomes these bytes (what [`over`] gives at alpha 255).
    Solid([u8; 4]),
    /// Translucent: the colour and its `1 − alpha`.
    Blend([f32; 4], f32),
}

impl Ink {
    fn new(c: [f32; 4]) -> Ink {
        if c[3] <= 0.0 {
            return Ink::Clear;
        }
        let inv = 1.0 - c[3] / 255.0;
        if inv == 0.0 {
            Ink::Solid(c.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8))
        } else {
            Ink::Blend(c, inv)
        }
    }

    #[inline]
    fn paint(self, px: &mut [u8]) {
        match self {
            Ink::Clear => {}
            Ink::Solid(b) => px.copy_from_slice(&b),
            Ink::Blend(c, inv) => over_with(px, c, inv),
        }
    }
}

/// Interpolate premultiplied stop colours at `t`.
fn sample_stops(stops: &[(f64, [f32; 4])], t: f64) -> [f32; 4] {
    let first = stops[0];
    if t <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let (o0, c0) = w[0];
        let (o1, c1) = w[1];
        if t <= o1 {
            let span = o1 - o0;
            let u = if span > 0.0 { ((t - o0) / span) as f32 } else { 1.0 };
            return [c0[0] + (c1[0] - c0[0]) * u, c0[1] + (c1[1] - c0[1]) * u, c0[2] + (c1[2] - c0[2]) * u, c0[3] + (c1[3] - c0[3]) * u];
        }
    }
    stops[stops.len() - 1].1
}

/// Gradient geometry resolved into layer px.
struct Shape {
    /// Box origin and size (user units: identity).
    origin: [f64; 2],
    scale: [f64; 2],
    kind: ShapeKind,
}

enum ShapeKind {
    Linear { p1: [f64; 2], d: [f64; 2], inv_len2: f64 },
    Radial { c: [f64; 2], f: [f64; 2], r: f64 },
    Solid,
}

impl Shape {
    fn new(g: &Gradient, rect: DirtyRect) -> Shape {
        let (origin, scale) = match g.units {
            GradientUnits::Box => ([rect.x as f64, rect.y as f64], [rect.w.max(1) as f64, rect.h.max(1) as f64]),
            GradientUnits::User => ([0.0, 0.0], [1.0, 1.0]),
        };
        let kind = match g.kind {
            GradientKind::Linear => {
                let (x1, y1, x2, y2) = g.linear_points();
                let d = [x2 - x1, y2 - y1];
                let len2 = d[0] * d[0] + d[1] * d[1];
                if len2 > 1e-12 && len2.is_finite() {
                    ShapeKind::Linear { p1: [x1, y1], d, inv_len2: 1.0 / len2 }
                } else {
                    ShapeKind::Solid
                }
            }
            GradientKind::Radial => {
                let (cx, cy, r, fx, fy) = g.radial_geometry();
                if r > 0.0 && r.is_finite() {
                    // Keep the focal point inside the circle (SVG 1.1 behaviour).
                    let (dx, dy) = (fx - cx, fy - cy);
                    let fd = dx.hypot(dy);
                    let lim = r * 0.999;
                    let f = if fd > lim { [cx + dx * lim / fd, cy + dy * lim / fd] } else { [fx, fy] };
                    ShapeKind::Radial { c: [cx, cy], f, r }
                } else {
                    ShapeKind::Solid
                }
            }
        };
        Shape { origin, scale, kind }
    }

    /// Raw gradient parameter at layer point (x, y); `None` when undefined.
    fn t(&self, x: f64, y: f64) -> Option<f64> {
        let u = (x - self.origin[0]) / self.scale[0];
        let v = (y - self.origin[1]) / self.scale[1];
        match self.kind {
            ShapeKind::Linear { p1, d, inv_len2 } => Some(((u - p1[0]) * d[0] + (v - p1[1]) * d[1]) * inv_len2),
            ShapeKind::Radial { c, f, r } => radial_t([u, v], c, f, r),
            ShapeKind::Solid => Some(1.0),
        }
    }
}

/// Focal radial gradient: the `t` whose circle (centre `f + t(c − f)`, radius `t·r`)
/// passes through `p`.
fn radial_t(p: [f64; 2], c: [f64; 2], f: [f64; 2], r: f64) -> Option<f64> {
    let d = [c[0] - f[0], c[1] - f[1]];
    let q = [p[0] - f[0], p[1] - f[1]];
    let a = d[0] * d[0] + d[1] * d[1] - r * r; // < 0: focal inside the circle
    let qd = q[0] * d[0] + q[1] * d[1];
    let qq = q[0] * q[0] + q[1] * q[1];
    let disc = qd * qd - a * qq;
    if disc < 0.0 {
        return None;
    }
    let t = (qd - disc.sqrt()) / a;
    if t.is_finite() && t >= 0.0 {
        Some(t)
    } else {
        Some(0.0)
    }
}

/// Clear pixels to transparent (whole layer when `rect` `[x, y, w, h]` is None).
/// Returns the cleared rect clipped to the layer.
pub fn clear(layer: &mut LayerPixels, rect: Option<[i32; 4]>) -> DirtyRect {
    let area = match rect {
        Some(r) => DirtyRect::from_array(r).clip(layer.w, layer.h),
        None => layer.bounds(),
    };
    if area.is_empty() {
        return DirtyRect::default();
    }
    if area == layer.bounds() {
        layer.data.fill(0);
        return area;
    }
    let stride = layer.w as usize * 4;
    for y in area.y..area.bottom() {
        let start = y as usize * stride + area.x as usize * 4;
        layer.data[start..start + area.w as usize * 4].fill(0);
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_modes() {
        assert_eq!(apply_spread(1.5, Spread::Pad), 1.0);
        assert!((apply_spread(1.25, Spread::Repeat) - 0.25).abs() < 1e-9);
        assert!((apply_spread(1.25, Spread::Reflect) - 0.75).abs() < 1e-9);
        assert!((apply_spread(-0.25, Spread::Reflect) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn radial_t_at_centre_and_rim() {
        let c = [0.5, 0.5];
        assert!(radial_t([0.5, 0.5], c, c, 0.5).unwrap().abs() < 1e-9);
        assert!((radial_t([1.0, 0.5], c, c, 0.5).unwrap() - 1.0).abs() < 1e-9);
        // off-centre focus: still 1.0 on the rim
        assert!((radial_t([1.0, 0.5], c, [0.4, 0.5], 0.5).unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn prepared_ink_matches_source_over() {
        for a in [0.0f32, 0.4, 1.0, 128.0, 254.6, 255.0] {
            let c = [a * 0.8, a * 0.5, a * 0.1, a];
            for base in [[0u8, 0, 0, 0], [200, 100, 50, 255], [10, 20, 30, 40]] {
                let mut want = base;
                if a > 0.0 {
                    over(&mut want, c);
                }
                let mut got = base;
                Ink::new(c).paint(&mut got);
                assert_eq!(got, want, "alpha {a} over {base:?}");
            }
        }
    }

    #[test]
    fn dilate_grows_a_point_into_a_disc() {
        let (w, h) = (11usize, 11usize);
        let mut m = vec![false; w * h];
        m[5 * w + 5] = true;
        let d = dilate(&m, w, h, 3);
        assert!(d[5 * w + 8] && d[8 * w + 5] && d[7 * w + 7]);
        assert!(!d[5 * w + 9] && !d[8 * w + 8]);
    }
}
