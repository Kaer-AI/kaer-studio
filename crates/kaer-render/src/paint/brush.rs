//! Dab-based brushes.
//!
//! A stroke is painted in four steps:
//! 1. clean and smooth the input points, then flatten a centripetal Catmull–Rom
//!    spline through them (sparse agent points still give smooth curves);
//!    `smoothing` 0 keeps straight segments between the points instead;
//! 2. walk the path placing round dabs every `spacing × diameter` px at sub-pixel
//!    positions; pressure drives size and/or opacity per preset;
//! 3. render the dabs into a sparse coverage mask over the stroke bounds —
//!    `max` accumulation for most presets (a stroke never darkens where it overlaps
//!    itself), source-over accumulation for the airbrush (it builds up with flow);
//!    mask blocks render in parallel, each applying its dabs in stroke order, so
//!    the result equals painting the dabs one by one; then apply the preset
//!    texture (pencil grain, chalk breakup, watercolour edges);
//! 4. composite mask × colour × opacity onto the premultiplied layer once
//!    (destination-out for the eraser; the blur brush mixes each pixel toward
//!    a blur of the layer around it instead).

use super::layer::{DirtyRect, LayerPixels};
use super::{blur, curve, noise};
use kaer_core::color::Rgba;
use rayon::prelude::*;
use std::collections::HashMap;

/// Brush presets (`"brush"` in the `paint` tool).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushPreset {
    /// Smooth round brush; soft or hard via `hardness`.
    Round,
    /// Small, grainy (paper texture).
    Pencil,
    /// Hard, pressure → size, slight taper.
    Ink,
    /// Flat, alpha capped per stroke.
    Marker,
    /// Very soft, low flow, builds up.
    Airbrush,
    /// Soft, translucent, darker wet edges, slight granulation.
    Watercolor,
    /// Coarse texture, broken edges.
    Chalk,
    /// Removes paint (destination-out).
    Eraser,
    /// Blurs the paint under it (Gaussian, σ = size / 8); `opacity` is the strength.
    Blur,
}

impl BrushPreset {
    /// Canonical preset names, in declaration order.
    pub const NAMES: &'static [&'static str] = &["round", "pencil", "ink", "marker", "airbrush", "watercolor", "chalk", "eraser", "blur"];
    /// Parse a preset name or alias (case-insensitive): `brush`, `pen`, `spray`, `pastel`, `erase`, `soften`, ….
    pub fn parse(s: &str) -> Option<BrushPreset> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "round" | "brush" | "soft" | "hard" => BrushPreset::Round,
            "pencil" => BrushPreset::Pencil,
            "ink" | "pen" => BrushPreset::Ink,
            "marker" => BrushPreset::Marker,
            "airbrush" | "air" | "spray" => BrushPreset::Airbrush,
            "watercolor" | "watercolour" => BrushPreset::Watercolor,
            "chalk" | "pastel" => BrushPreset::Chalk,
            "eraser" | "erase" => BrushPreset::Eraser,
            "blur" | "soften" => BrushPreset::Blur,
            _ => return None,
        })
    }
}

impl BrushPreset {
    /// Every preset, in [`BrushPreset::NAMES`] order.
    pub const ALL: [BrushPreset; 9] = [
        BrushPreset::Round,
        BrushPreset::Pencil,
        BrushPreset::Ink,
        BrushPreset::Marker,
        BrushPreset::Airbrush,
        BrushPreset::Watercolor,
        BrushPreset::Chalk,
        BrushPreset::Eraser,
        BrushPreset::Blur,
    ];

    /// Canonical lowercase name (as in [`BrushPreset::NAMES`]).
    pub fn name(self) -> &'static str {
        match self {
            BrushPreset::Round => "round",
            BrushPreset::Pencil => "pencil",
            BrushPreset::Ink => "ink",
            BrushPreset::Marker => "marker",
            BrushPreset::Airbrush => "airbrush",
            BrushPreset::Watercolor => "watercolor",
            BrushPreset::Chalk => "chalk",
            BrushPreset::Eraser => "eraser",
            BrushPreset::Blur => "blur",
        }
    }

    /// Diameter in px to use when the caller gives no `size`.
    pub fn default_size(self) -> f32 {
        match self {
            BrushPreset::Round => 24.0,
            BrushPreset::Pencil => 4.0,
            BrushPreset::Ink => 6.0,
            BrushPreset::Marker => 20.0,
            BrushPreset::Airbrush => 80.0,
            BrushPreset::Watercolor => 48.0,
            BrushPreset::Chalk => 28.0,
            BrushPreset::Eraser => 40.0,
            BrushPreset::Blur => 32.0,
        }
    }

    /// Fraction of the diameter left at zero pressure when pressure drives size.
    fn min_size_fraction(self) -> f32 {
        match self {
            BrushPreset::Ink => 0.12,
            BrushPreset::Pencil => 0.55,
            _ => 0.3,
        }
    }

    /// True when dabs accumulate source-over (build up) instead of by `max`.
    fn builds_up(self) -> bool {
        self == BrushPreset::Airbrush
    }
}

/// A configured brush. Start from [`Brush::preset`] and override fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Brush {
    /// Preset that selects texture, accumulation and pressure behaviour.
    pub preset: BrushPreset,
    /// Diameter in px at full pressure.
    pub size: f32,
    /// Max opacity of one stroke (0..1).
    pub opacity: f32,
    /// Per-dab alpha (0..1).
    pub flow: f32,
    /// 0 = soft edge, 1 = hard edge.
    pub hardness: f32,
    /// Dab spacing as a fraction of the diameter.
    pub spacing: f32,
    /// Input smoothing 0..1; 0 keeps straight segments between the points.
    pub smoothing: f32,
    /// Paint colour (straight alpha; its alpha multiplies `opacity`). Ignored by the eraser and blur.
    pub color: Rgba,
    /// Pressure scales the diameter.
    pub pressure_size: bool,
    /// Pressure scales the dab alpha.
    pub pressure_opacity: bool,
}

impl Brush {
    /// Tuned defaults for a preset at diameter `size` (px) in `color`.
    ///
    /// | preset | opacity | flow | hardness | spacing | smoothing | pressure → |
    /// |---|---|---|---|---|---|---|
    /// | round | 1 | 1 | 0.8 | 0.08 | 0.3 | size |
    /// | pencil | 0.9 | 1 | 0.6 | 0.12 | 0.2 | size, opacity |
    /// | ink | 1 | 1 | 0.95 | 0.05 | 0.5 | size |
    /// | marker | 0.75 | 1 | 0.9 | 0.06 | 0.3 | — |
    /// | airbrush | 1 | 0.08 | 0 | 0.06 | 0.3 | opacity |
    /// | watercolor | 0.6 | 1 | 0.35 | 0.06 | 0.4 | size, opacity |
    /// | chalk | 0.95 | 1 | 0.75 | 0.08 | 0.2 | size, opacity |
    /// | eraser | 1 | 1 | 0.85 | 0.08 | 0.2 | size |
    /// | blur | 1 | 1 | 0.5 | 0.1 | 0.3 | opacity |
    pub fn preset(preset: BrushPreset, size: f32, color: Rgba) -> Brush {
        let (opacity, flow, hardness, spacing, smoothing, p_size, p_opacity) = match preset {
            BrushPreset::Round => (1.0, 1.0, 0.8, 0.08, 0.3, true, false),
            BrushPreset::Pencil => (0.9, 1.0, 0.6, 0.12, 0.2, true, true),
            BrushPreset::Ink => (1.0, 1.0, 0.95, 0.05, 0.5, true, false),
            BrushPreset::Marker => (0.75, 1.0, 0.9, 0.06, 0.3, false, false),
            BrushPreset::Airbrush => (1.0, 0.08, 0.0, 0.06, 0.3, false, true),
            BrushPreset::Watercolor => (0.6, 1.0, 0.35, 0.06, 0.4, true, true),
            BrushPreset::Chalk => (0.95, 1.0, 0.75, 0.08, 0.2, true, true),
            BrushPreset::Eraser => (1.0, 1.0, 0.85, 0.08, 0.2, true, false),
            BrushPreset::Blur => (1.0, 1.0, 0.5, 0.1, 0.3, false, true),
        };
        let size = if size.is_finite() && size > 0.0 { size } else { preset.default_size() };
        Brush {
            preset,
            size,
            opacity,
            flow,
            hardness,
            spacing,
            smoothing,
            color,
            pressure_size: p_size,
            pressure_opacity: p_opacity,
        }
    }
}

/// Paint one stroke (`[x, y, pressure]` in layer px; pressure < 0 = unknown = 1.0)
/// onto the layer. Returns the changed pixel rect (clipped to the layer; empty when
/// nothing landed on it). Non-finite points are ignored; out-of-range brush values
/// are clamped.
pub fn stroke(layer: &mut LayerPixels, points: &[[f32; 3]], brush: &Brush) -> DirtyRect {
    let params = Params::from_brush(brush);
    let path = build_path(points, &params);
    if path.is_empty() {
        return DirtyRect::default();
    }
    let dabs = place_dabs(&path, &params);
    let rect = dab_bounds(&dabs).clip(layer.w, layer.h);
    if rect.is_empty() {
        return DirtyRect::default();
    }
    let mut mask = render_mask(&dabs, rect, &params);
    let seed = noise::seed_from_points(points, params.preset as u32 + 1);
    apply_texture(&mut mask, &params, seed);
    match params.preset {
        BrushPreset::Eraser => erase(layer, &mask, params.opacity),
        BrushPreset::Blur => soften(layer, &mask, params.size, params.opacity),
        _ => composite(layer, &mask, brush.color, params.opacity),
    }
    rect
}

/// Upper bound on dabs per stroke (spacing widens beyond it).
const MAX_DABS: f64 = 250_000.0;
/// Entries in a radial falloff table (indexed by squared normalised distance).
const LUT_LEN: usize = 1024;

/// Sanitised brush values.
struct Params {
    preset: BrushPreset,
    size: f32,
    opacity: f32,
    flow: f32,
    hardness: f32,
    spacing: f32,
    smoothing: f32,
    pressure_size: bool,
    pressure_opacity: bool,
}

impl Params {
    fn from_brush(b: &Brush) -> Params {
        let unit = |v: f32, d: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { d };
        Params {
            preset: b.preset,
            size: if b.size.is_finite() && b.size > 0.0 { b.size.clamp(0.1, 4096.0) } else { b.preset.default_size() },
            opacity: unit(b.opacity, 1.0),
            flow: unit(b.flow, 1.0),
            hardness: unit(b.hardness, 0.8),
            spacing: if b.spacing.is_finite() { b.spacing.clamp(0.02, 10.0) } else { 0.1 },
            smoothing: unit(b.smoothing, 0.0),
            pressure_size: b.pressure_size,
            pressure_opacity: b.pressure_opacity,
        }
    }

    /// Diameter at `pressure` and arc position `s` of a path `total` px long.
    fn diameter(&self, pressure: f32, s: f32, total: f32) -> f32 {
        let mut d = self.size;
        if self.pressure_size {
            let m = self.preset.min_size_fraction();
            d *= m + (1.0 - m) * pressure;
        }
        if self.preset == BrushPreset::Ink {
            d *= ink_taper(s, total, self.size);
        }
        d
    }

    /// Per-dab alpha at `pressure`.
    fn dab_alpha(&self, pressure: f32) -> f32 {
        if self.pressure_opacity {
            self.flow * pressure
        } else {
            self.flow
        }
    }
}

/// Slight taper for ink: narrower over ~1.5 diameters at both ends.
fn ink_taper(s: f32, total: f32, size: f32) -> f32 {
    let len = (size * 1.5).min(total / 3.0).max(1e-3);
    let ease = |d: f32| {
        let t = (d / len).clamp(0.0, 1.0);
        t * (2.0 - t)
    };
    0.3 + 0.7 * ease(s).min(ease(total - s))
}

/// Cleaned, smoothed and flattened path with pressure resolved to 0..1;
/// smoothing 0 keeps the cleaned points as straight segments (pressure is
/// still interpolated along them when dabs are placed).
fn build_path(points: &[[f32; 3]], p: &Params) -> Vec<[f32; 3]> {
    let raw: Vec<[f64; 3]> = points
        .iter()
        .map(|q| {
            let pr = if q[2].is_finite() && q[2] >= 0.0 { q[2].min(1.0) } else { 1.0 };
            [q[0] as f64, q[1] as f64, pr as f64]
        })
        .collect();
    let pts = curve::clean(&raw, 0.25);
    if p.smoothing <= 0.0 {
        return pts.into_iter().map(|q| [q[0] as f32, q[1] as f32, q[2].clamp(0.0, 1.0) as f32]).collect();
    }
    let step = (p.size as f64 * 0.25).clamp(1.0, 3.0);
    // Smooth the dense path (not the sparse input) so smoothing removes jitter and
    // softens corners at the scale of a few px without collapsing intended shapes.
    let mut dense = curve::flatten(&pts, step);
    curve::smooth(&mut dense, (p.smoothing * 6.0).round() as usize);
    dense.into_iter().map(|q| [q[0] as f32, q[1] as f32, q[2].clamp(0.0, 1.0) as f32]).collect()
}

/// One round dab: centre, radius in px and peak alpha.
#[derive(Clone, Copy, Debug)]
struct Dab {
    x: f32,
    y: f32,
    r: f32,
    a: f32,
}

fn make_dab(x: f32, y: f32, pressure: f32, s: f32, total: f32, p: &Params) -> Dab {
    let r = p.diameter(pressure, s, total) * 0.5;
    let a = p.dab_alpha(pressure);
    // Dabs under 1 px radius are drawn at 1 px with alpha scaled by area, so thin
    // lines stay continuous instead of missing pixel centres.
    if r < 1.0 {
        Dab { x, y, r: 1.0, a: a * r.max(0.05).powi(2) }
    } else {
        Dab { x, y, r, a }
    }
}

/// Walk the path and place dabs every `spacing × diameter` px.
fn place_dabs(path: &[[f32; 3]], p: &Params) -> Vec<Dab> {
    let total: f32 = path.windows(2).map(|w| seg_len(&w[0], &w[1])).sum();
    if path.len() == 1 || total < 1e-3 {
        let pr = path.iter().map(|q| q[2]).fold(0.0f32, f32::max);
        return vec![make_dab(path[0][0], path[0][1], pr, 0.0, 0.0, p)];
    }
    let min_step = ((total as f64 / MAX_DABS) as f32).max(0.25);
    let mut dabs = Vec::with_capacity((total / (p.size * p.spacing).max(min_step)) as usize + 2);
    let mut next = 0.0f32;
    let mut s0 = 0.0f32;
    let mut last = (0.0f32, 1.0f32);
    for w in path.windows(2) {
        let len = seg_len(&w[0], &w[1]);
        if len <= 0.0 {
            continue;
        }
        while next <= s0 + len {
            let t = (next - s0) / len;
            let x = w[0][0] + (w[1][0] - w[0][0]) * t;
            let y = w[0][1] + (w[1][1] - w[0][1]) * t;
            let pr = w[0][2] + (w[1][2] - w[0][2]) * t;
            let dab = make_dab(x, y, pr, next, total, p);
            let step = (p.spacing * dab.r * 2.0).max(min_step);
            dabs.push(dab);
            last = (next, step);
            next += step;
        }
        s0 += len;
    }
    if total - last.0 > 0.3 * last.1 {
        if let Some(end) = path.last() {
            dabs.push(make_dab(end[0], end[1], end[2], total, total, p));
        }
    }
    dabs
}

#[inline]
fn seg_len(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

/// Pixel span `[lo, hi)` touched by a dab along one axis.
#[inline]
fn dab_span(c: f32, r: f32) -> (i32, i32) {
    let lo = (c - r - 0.5).floor().max(-1.0e9) as i32;
    let hi = (c + r + 0.5).ceil().min(1.0e9) as i32;
    (lo, hi)
}

fn dab_bounds(dabs: &[Dab]) -> DirtyRect {
    let mut out = DirtyRect::default();
    for d in dabs {
        let (x0, x1) = dab_span(d.x, d.r);
        let (y0, y1) = dab_span(d.y, d.r);
        out = out.union(&DirtyRect::new(x0, y0, x1 - x0, y1 - y0));
    }
    out
}

/// Radial falloff tables per quantised radius (hardness is fixed per stroke).
struct Falloff {
    hardness: f32,
    tables: Vec<Vec<f32>>,
    by_key: HashMap<u32, usize>,
    /// Most recent `(key, table)`: consecutive dabs usually share a radius.
    last: Option<(u32, usize)>,
}

impl Falloff {
    fn new(hardness: f32) -> Falloff {
        Falloff { hardness, tables: Vec::new(), by_key: HashMap::new(), last: None }
    }

    /// Index in `tables` of the table for radius `r`: alpha by squared normalised
    /// distance (`d²/r² × (LUT_LEN-1)`). The hard core ends at `hardness × r` but at
    /// least 1 px before the rim, so even hardness 1 is anti-aliased.
    fn index(&mut self, r: f32) -> usize {
        let key = (r * 4.0).round() as u32;
        match self.last {
            Some((k, i)) if k == key => i,
            _ => {
                let i = match self.by_key.get(&key) {
                    Some(&i) => i,
                    None => {
                        self.tables.push(falloff_table(key as f32 / 4.0, self.hardness));
                        self.by_key.insert(key, self.tables.len() - 1);
                        self.tables.len() - 1
                    }
                };
                self.last = Some((key, i));
                i
            }
        }
    }
}

/// Smoothstep falloff from the hard core to the rim for a dab of radius `r`.
fn falloff_table(r: f32, hardness: f32) -> Vec<f32> {
    let rq = r.max(0.25);
    let inner = (hardness * rq).min(rq - 1.0).max(0.0) / rq;
    (0..LUT_LEN)
        .map(|i| {
            let u = (i as f32 / (LUT_LEN - 1) as f32).sqrt();
            if u <= inner {
                1.0
            } else {
                let t = ((u - inner) / (1.0 - inner).max(1e-6)).min(1.0);
                1.0 - t * t * (3.0 - 2.0 * t)
            }
        })
        .collect()
}

/// Edge in px of the square blocks the stroke mask is stored in.
const CELL: i32 = 32;
/// Coverage values per block.
const CELL_AREA: usize = (CELL * CELL) as usize;
/// Block index of a cell that holds no coverage.
const NO_BLOCK: u32 = u32::MAX;
/// Most (dab, block) pairs indexed at once; longer strokes render in runs.
const RUN_PAIRS: usize = 1 << 20;

/// Sparse stroke coverage (0..1) over `rect`: `CELL`×`CELL` blocks allocated only
/// where dabs land, so a long, thin stroke costs memory and time in proportion to
/// its length rather than its bounding box.
struct Mask {
    rect: DirtyRect,
    cols: usize,
    /// Block number per cell (row-major), [`NO_BLOCK`] when empty.
    index: Vec<u32>,
    /// Block storage, `CELL_AREA` values per block, rows of `CELL`.
    data: Vec<f32>,
    /// Cell of each block; blocks are numbered in row-major cell order.
    owners: Vec<u32>,
}

/// A dab that lands on the mask: mask-local, with its pixel span
/// `[x0, x1, y0, y1]` (exclusive ends) and its falloff table.
struct Placed {
    dab: LocalDab,
    span: [i32; 4],
    table: usize,
}

impl Placed {
    /// The dab clipped to `rect`, or `None` when it adds nothing there.
    fn new(d: &Dab, rect: DirtyRect, falloff: &mut Falloff) -> Option<Placed> {
        if d.a <= 0.0 {
            return None;
        }
        let (x0, x1) = dab_span(d.x, d.r);
        let (y0, y1) = dab_span(d.y, d.r);
        let (x0, x1) = (x0.max(rect.x) - rect.x, x1.min(rect.right()) - rect.x);
        let (y0, y1) = (y0.max(rect.y) - rect.y, y1.min(rect.bottom()) - rect.y);
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let dab = LocalDab { x: d.x - rect.x as f32, y: d.y - rect.y as f32, r2: d.r * d.r, a: d.a };
        Some(Placed { dab, span: [x0, x1, y0, y1], table: falloff.index(d.r) })
    }

    /// Block columns `cx0..=cx1` and rows `cy0..=cy1` the dab covers.
    fn cells(&self) -> [usize; 4] {
        let s = self.span;
        [(s[0] / CELL) as usize, ((s[1] - 1) / CELL) as usize, (s[2] / CELL) as usize, ((s[3] - 1) / CELL) as usize]
    }

    fn block_count(&self) -> usize {
        let [cx0, cx1, cy0, cy1] = self.cells();
        (cx1 - cx0 + 1) * (cy1 - cy0 + 1)
    }
}

impl Mask {
    fn new(rect: DirtyRect) -> Mask {
        let cols = (rect.w as usize).div_ceil(CELL as usize);
        let rows = (rect.h as usize).div_ceil(CELL as usize);
        Mask { rect, cols, index: vec![NO_BLOCK; cols * rows], data: Vec::new(), owners: Vec::new() }
    }

    /// Allocate a zeroed block for every cell a dab covers.
    fn allocate(&mut self, placed: &[Placed]) {
        let mut used = vec![false; self.index.len()];
        for p in placed {
            let [cx0, cx1, cy0, cy1] = p.cells();
            for cy in cy0..=cy1 {
                used[cy * self.cols + cx0..=cy * self.cols + cx1].fill(true);
            }
        }
        for (cell, _) in used.iter().enumerate().filter(|(_, u)| **u) {
            self.index[cell] = self.owners.len() as u32;
            self.owners.push(cell as u32);
        }
        self.data = vec![0.0; self.owners.len() * CELL_AREA];
    }

    /// Accumulate `run` (consecutive dabs of the stroke) into the allocated blocks,
    /// blocks in parallel, each applying its dabs in `run` order.
    fn render(&mut self, run: &[Placed], tables: &[Vec<f32>], build: bool) {
        // Each block's dabs, listed in stroke order: block b owns `items[start[b]..start[b + 1]]`.
        let mut start = vec![0usize; self.owners.len() + 1];
        for p in run {
            for b in self.blocks_of(p) {
                start[b + 1] += 1;
            }
        }
        let mut total = 0;
        for s in &mut start {
            total += *s;
            *s = total;
        }
        let mut next = start.clone();
        let mut items = vec![0u32; start[self.owners.len()]];
        for (i, p) in run.iter().enumerate() {
            for b in self.blocks_of(p) {
                items[next[b]] = i as u32;
                next[b] += 1;
            }
        }
        let (owners, cols) = (&self.owners, self.cols);
        self.data.par_chunks_mut(CELL_AREA).enumerate().for_each(|(b, block)| {
            let cell = owners[b] as usize;
            let (bx, by) = ((cell % cols) as i32 * CELL, (cell / cols) as i32 * CELL);
            for &i in &items[start[b]..start[b + 1]] {
                let p = &run[i as usize];
                let span = [p.span[0].max(bx), p.span[1].min(bx + CELL), p.span[2].max(by), p.span[3].min(by + CELL)];
                dab_into_block(block, bx, by, span, &p.dab, &tables[p.table], build);
            }
        });
    }

    /// Numbers of the (allocated) blocks under `p`.
    fn blocks_of<'a>(&'a self, p: &Placed) -> impl Iterator<Item = usize> + 'a {
        let [cx0, cx1, cy0, cy1] = p.cells();
        (cy0..=cy1).flat_map(move |cy| (cx0..=cx1).map(move |cx| self.index[cy * self.cols + cx] as usize))
    }

    /// Every allocated block in block (row-major) order: `(layer x, layer y,
    /// width, height)`; block rows are `CELL` values apart.
    fn blocks(&self) -> Vec<(i32, i32, usize, usize)> {
        let (mw, mh, c) = (self.rect.w as usize, self.rect.h as usize, CELL as usize);
        self.owners
            .iter()
            .map(|&cell| {
                let (cx, cy) = (cell as usize % self.cols * c, cell as usize / self.cols * c);
                (self.rect.x + cx as i32, self.rect.y + cy as i32, c.min(mw - cx), c.min(mh - cy))
            })
            .collect()
    }
}

/// Render every dab into a coverage mask covering `rect`.
fn render_mask(dabs: &[Dab], rect: DirtyRect, p: &Params) -> Mask {
    let mut falloff = Falloff::new(p.hardness);
    let placed: Vec<Placed> = dabs.iter().filter_map(|d| Placed::new(d, rect, &mut falloff)).collect();
    let mut mask = Mask::new(rect);
    mask.allocate(&placed);
    let build = p.preset.builds_up();
    // Runs keep the per-block dab lists small; at least one dab per run.
    let mut rest = placed.as_slice();
    while !rest.is_empty() {
        let mut pairs = 0;
        let n = rest
            .iter()
            .take_while(|d| {
                pairs += d.block_count();
                pairs <= RUN_PAIRS
            })
            .count();
        let (run, tail) = rest.split_at(n.max(1));
        mask.render(run, &falloff.tables, build);
        rest = tail;
    }
    mask
}

/// A dab in mask-local coordinates.
struct LocalDab {
    x: f32,
    y: f32,
    r2: f32,
    a: f32,
}

/// Accumulate one dab into the block at (bx, by) over local px span `[x0, x1, y0, y1]`.
fn dab_into_block(block: &mut [f32], bx: i32, by: i32, span: [i32; 4], d: &LocalDab, lut: &[f32], build: bool) {
    let scale = (LUT_LEN - 1) as f32 / d.r2;
    for y in span[2]..span[3] {
        let dy = y as f32 + 0.5 - d.y;
        let dy2 = dy * dy;
        if dy2 >= d.r2 {
            continue;
        }
        // Only pixel centres strictly inside the circle on this row.
        let half = (d.r2 - dy2).sqrt();
        let xs = ((d.x - half - 0.5).ceil() as i32).max(span[0]);
        let xe = ((d.x + half - 0.5).floor() as i32 + 1).min(span[1]);
        let row = &mut block[((y - by) * CELL) as usize..][..CELL as usize];
        for x in xs..xe {
            let dx = x as f32 + 0.5 - d.x;
            let d2 = dx * dx + dy2;
            let a = lut[((d2 * scale) as usize).min(LUT_LEN - 1)] * d.a;
            let m = &mut row[(x - bx) as usize];
            if build {
                *m += a * (1.0 - *m);
            } else if a > *m {
                *m = a;
            }
        }
    }
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Preset textures, applied once to the finished mask in canvas space.
fn apply_texture(mask: &mut Mask, p: &Params, seed: u32) {
    let shade: fn(f32, f32, f32, f32, u32) -> f32 = match p.preset {
        BrushPreset::Pencil => pencil_shade,
        BrushPreset::Chalk => chalk_shade,
        BrushPreset::Watercolor => watercolor_shade,
        _ => return,
    };
    let c = CELL as usize;
    let blocks = mask.blocks();
    mask.data.par_chunks_mut(CELL_AREA).zip(blocks).for_each(|(block, (x0, y0, w, h))| {
        for (ly, row) in block.chunks_exact_mut(c).take(h).enumerate() {
            let fy = (y0 + ly as i32) as f32 + 0.5;
            for (lx, m) in row[..w].iter_mut().enumerate() {
                if *m > 0.0 {
                    *m = shade(*m, (x0 + lx as i32) as f32 + 0.5, fy, p.size, seed);
                }
            }
        }
    });
}

/// Pencil: fine paper grain modulates coverage.
fn pencil_shade(m: f32, x: f32, y: f32, _size: f32, seed: u32) -> f32 {
    let g = noise::grain(x, y, 1.4, seed);
    m * (0.3 + 0.7 * smoothstep(0.2, 0.8, g))
}

/// Chalk: coarse texture breaks the edges up; the core stays mostly solid.
fn chalk_shade(m: f32, x: f32, y: f32, size: f32, seed: u32) -> f32 {
    let g = noise::grain(x, y, (size * 0.07).max(1.6), seed);
    let lo = g * 0.7;
    smoothstep(lo, lo + 0.3, m) * (0.75 + 0.25 * noise::grain(x, y, 1.2, seed ^ 0x9e37))
}

/// Watercolour: pigment pools at the wet edge (rim darker than the interior) with
/// slight granulation.
fn watercolor_shade(m: f32, x: f32, y: f32, _size: f32, seed: u32) -> f32 {
    const PEAK: f32 = 0.45;
    const INTERIOR: f32 = 0.62;
    let wet = if m < PEAK { m / PEAK } else { 1.0 - (1.0 - INTERIOR) * (m - PEAK) / (1.0 - PEAK) };
    wet * (0.86 + 0.14 * noise::grain(x, y, 3.0, seed))
}

/// Call `f(layer pixels, coverage)` for every row segment of every mask block;
/// block rows (disjoint bands of the layer) run in parallel.
fn for_each_row(layer: &mut LayerPixels, mask: &Mask, f: impl Fn(&mut [u8], &[f32]) + Sync) {
    for_each_row_at(layer, mask, |_, _, pixels, span| f(pixels, span));
}

/// A mask block placed on the layer: (block number, layer x, layer y, width, height).
type PlacedBlock = (usize, usize, i32, usize, usize);

/// [`for_each_row`] that also passes the layer (x, y) of each segment's first pixel.
fn for_each_row_at(layer: &mut LayerPixels, mask: &Mask, f: impl Fn(i32, i32, &mut [u8], &[f32]) + Sync) {
    let stride = layer.w as usize * 4;
    let c = CELL as usize;
    let r = mask.rect;
    // The blocks of each block row.
    let mut rows: Vec<Vec<PlacedBlock>> = vec![Vec::new(); (r.h as usize).div_ceil(c)];
    for (b, (x, y, w, h)) in mask.blocks().into_iter().enumerate() {
        rows[(y - r.y) as usize / c].push((b, x as usize, y, w, h));
    }
    let band = &mut layer.data[r.y as usize * stride..r.bottom() as usize * stride];
    band.par_chunks_mut(c * stride).zip(rows).for_each(|(pixels, blocks)| {
        for (b, x, y, w, h) in blocks {
            let block = &mask.data[b * CELL_AREA..][..CELL_AREA];
            for (ly, row) in block.chunks_exact(c).take(h).enumerate() {
                let start = ly * stride + x * 4;
                f(x as i32, y + ly as i32, &mut pixels[start..start + w * 4], &row[..w]);
            }
        }
    });
}

/// Source-over `color × mask × opacity` onto the premultiplied layer.
fn composite(layer: &mut LayerPixels, mask: &Mask, color: Rgba, opacity: f32) {
    let k = opacity * color.a as f32 / 255.0;
    if k <= 0.0 {
        return;
    }
    let (cr, cg, cb) = (color.r as f32, color.g as f32, color.b as f32);
    for_each_row(layer, mask, |drow, span| {
        for (px, &m) in drow.chunks_exact_mut(4).zip(span) {
            if m <= 0.0 {
                continue;
            }
            let a = (m * k).min(1.0);
            let inv = 1.0 - a;
            px[0] = to_u8(cr * a + px[0] as f32 * inv);
            px[1] = to_u8(cg * a + px[1] as f32 * inv);
            px[2] = to_u8(cb * a + px[2] as f32 * inv);
            px[3] = to_u8(255.0 * a + px[3] as f32 * inv);
        }
    });
}

/// Destination-out by `mask × opacity`.
fn erase(layer: &mut LayerPixels, mask: &Mask, opacity: f32) {
    for_each_row(layer, mask, |drow, span| {
        for (px, &m) in drow.chunks_exact_mut(4).zip(span) {
            if m <= 0.0 {
                continue;
            }
            let keep = 1.0 - (m * opacity).min(1.0);
            for c in px.iter_mut() {
                *c = to_u8(*c as f32 * keep);
            }
        }
    });
}

/// Blur brush: mix each pixel under the mask toward a Gaussian blur (σ = size
/// / 8, edges of the layer repeated) of the layer around it, by mask × opacity.
/// Premultiplied channels blur and mix linearly, so colours stay valid.
fn soften(layer: &mut LayerPixels, mask: &Mask, size: f32, opacity: f32) {
    let r = blur::box_radius((size / 8.0).max(0.5));
    if r <= 0.0 || opacity <= 0.0 {
        return;
    }
    let reach = blur::reach(r);
    let m = mask.rect;
    let win = DirtyRect::new(m.x - reach, m.y - reach, m.w + 2 * reach, m.h + 2 * reach).clip(layer.w, layer.h);
    let (ww, wh) = (win.w as usize, win.h as usize);
    let stride = layer.w as usize * 4;
    let src = &layer.data;
    let planes: Vec<Vec<f32>> = (0..4)
        .map(|c| {
            let mut plane = vec![0.0f32; ww * wh];
            plane.par_chunks_mut(ww).enumerate().for_each(|(y, row)| {
                let start = (win.y as usize + y) * stride + win.x as usize * 4;
                for (v, px) in row.iter_mut().zip(src[start..start + ww * 4].chunks_exact(4)) {
                    *v = px[c] as f32;
                }
            });
            blur::blur_plane(&mut plane, ww, wh, r, blur::Outside::Clamp);
            plane
        })
        .collect();
    for_each_row_at(layer, mask, |x, y, pixels, span| {
        let at = (y - win.y) as usize * ww + (x - win.x) as usize;
        for (i, (px, &m)) in pixels.chunks_exact_mut(4).zip(span).enumerate() {
            if m <= 0.0 {
                continue;
            }
            let a = (m * opacity).min(1.0);
            for (c, v) in px.iter_mut().enumerate() {
                let old = *v as f32;
                *v = to_u8(old + (planes[c][at + i] - old) * a);
            }
            // float rounding never lifts a colour above its alpha
            let alpha = px[3];
            for v in &mut px[..3] {
                *v = (*v).min(alpha);
            }
        }
    });
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falloff_is_monotonic_and_antialiased() {
        let mut f = Falloff::new(1.0);
        let i = f.index(10.0);
        let t = f.tables[i].clone();
        assert_eq!(t[0], 1.0);
        assert!(t[LUT_LEN - 1] < 0.05);
        assert!(t.windows(2).all(|w| w[1] <= w[0] + 1e-6));
    }

    #[test]
    fn single_point_places_one_dab() {
        let p = Params::from_brush(&Brush::preset(BrushPreset::Round, 10.0, Rgba::BLACK));
        let path = build_path(&[[5.0, 5.0, -1.0]], &p);
        assert_eq!(place_dabs(&path, &p).len(), 1);
    }

    #[test]
    fn ink_tapers_at_ends() {
        assert!(ink_taper(0.0, 100.0, 10.0) < ink_taper(50.0, 100.0, 10.0));
        assert!(ink_taper(100.0, 100.0, 10.0) < 0.5);
    }

    #[test]
    fn mask_blocks_are_seamless_across_cell_edges() {
        let p = Params::from_brush(&Brush::preset(BrushPreset::Round, 10.0, Rgba::BLACK));
        let dab = Dab { x: 40.0, y: 40.0, r: 5.0, a: 1.0 };
        let rect = DirtyRect::new(3, 3, 80, 80);
        let mask = render_mask(&[dab], rect, &p);
        assert_eq!(mask.owners.len(), 4, "dab straddles four cells");
        let at = |x: i32, y: i32| -> f32 {
            let (lx, ly) = (x - rect.x, y - rect.y);
            let b = mask.index[(ly / CELL) as usize * mask.cols + (lx / CELL) as usize];
            if b == NO_BLOCK {
                return 0.0;
            }
            mask.data[b as usize * CELL_AREA + ((ly % CELL) * CELL + lx % CELL) as usize]
        };
        // Radially symmetric about the dab centre, whichever block a pixel is in.
        for d in 0..6 {
            let v = at(40 + d, 40);
            assert!((v - at(39 - d, 40)).abs() < 1e-6 && (v - at(40, 39 - d)).abs() < 1e-6);
        }
        assert!(at(40, 40) > 0.99 && at(46, 40) == 0.0);
    }

    #[test]
    fn parallel_blocks_equal_painting_dab_by_dab() {
        // The airbrush builds up, so a dab applied twice, skipped or out of order shows.
        let p = Params::from_brush(&Brush::preset(BrushPreset::Airbrush, 48.0, Rgba::BLACK));
        let path = build_path(&[[4.0, 6.0, 1.0], [150.0, 70.0, 0.4], [12.0, 140.0, 1.0]], &p);
        let dabs = place_dabs(&path, &p);
        let rect = dab_bounds(&dabs).clip(160, 160);
        let build = p.preset.builds_up();
        let mut falloff = Falloff::new(p.hardness);
        let placed: Vec<Placed> = dabs.iter().filter_map(|d| Placed::new(d, rect, &mut falloff)).collect();
        // Reference: each dab into each block it covers, one dab after another.
        let mut want = Mask::new(rect);
        want.allocate(&placed);
        for d in &placed {
            let [cx0, cx1, cy0, cy1] = d.cells();
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    let (bx, by) = (cx as i32 * CELL, cy as i32 * CELL);
                    let b = want.index[cy * want.cols + cx] as usize;
                    let span = [d.span[0].max(bx), d.span[1].min(bx + CELL), d.span[2].max(by), d.span[3].min(by + CELL)];
                    dab_into_block(&mut want.data[b * CELL_AREA..][..CELL_AREA], bx, by, span, &d.dab, &falloff.tables[d.table], build);
                }
            }
        }
        assert!(placed.len() > 20 && want.owners.len() > 4, "{} dabs over {} blocks", placed.len(), want.owners.len());
        assert!(render_mask(&dabs, rect, &p).data == want.data, "one run differs from dab by dab");
        let mut runs = Mask::new(rect);
        runs.allocate(&placed);
        for run in placed.chunks(7) {
            runs.render(run, &falloff.tables, build);
        }
        assert!(runs.data == want.data, "runs of 7 dabs differ from dab by dab");
    }
}
