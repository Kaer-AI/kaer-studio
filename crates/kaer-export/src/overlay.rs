//! Burned-in subtitles: timed cues drawn over a frame source.
//!
//! Each cue is drawn once (bottom-centred white text with a dark outline,
//! sized relative to the frame height) through an [`SvgRaster`] — normally
//! the shared `kaer_render::Renderer` — cropped to its visible pixels and
//! cached, then alpha-composited onto every frame it covers.

use crate::source::{out_of_range, FrameSource};
use image::RgbaImage;
use kaer_core::Result;
use kaer_render::{AssetSource, Renderer};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// One subtitle: `text` shown from `start` to `end` seconds (film time).
/// `text` may hold one `\n` line break.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    /// Start time in seconds (inclusive).
    pub start: f64,
    /// End time in seconds (exclusive).
    pub end: f64,
    /// The text; lines separated by `\n`.
    pub text: String,
}

/// Rasterises SVG markup to RGBA (used for subtitle text).
pub trait SvgRaster: Send + Sync {
    /// Render `svg` at exactly `width`×`height` px.
    fn rasterize(&self, svg: &str, width: u32, height: u32) -> Result<RgbaImage>;
}

/// An asset source without assets (subtitle SVGs reference none).
pub struct NoAssets;

impl AssetSource for NoAssets {
    fn asset_bytes(&self, _hash: &str) -> Option<Arc<Vec<u8>>> {
        None
    }
}

impl SvgRaster for Renderer {
    fn rasterize(&self, svg: &str, width: u32, height: u32) -> Result<RgbaImage> {
        self.render_svg_str(svg, &NoAssets, width, height)
    }
}

/// Escape text for use inside SVG/XML.
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// SVG for one subtitle on a transparent `width`×`height` frame: bottom-centred,
/// white, sans-serif, with a dark rounded outline; font size ≈ 5.5% of height.
pub fn subtitle_svg(text: &str, width: u32, height: u32) -> String {
    let h = height.max(1) as f64;
    let size = (h * 0.055).max(10.0);
    let line_h = size * 1.25;
    let outline = (size * 0.18).max(1.5);
    let bottom = h - h * 0.07;
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let n = lines.len();
    let cx = width as f64 / 2.0;
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        let y = bottom - (n - 1 - i) as f64 * line_h;
        body.push_str(&format!(
            "<text x=\"{cx:.1}\" y=\"{y:.1}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-weight=\"600\" font-size=\"{size:.1}\" fill=\"#ffffff\" stroke=\"#0b0b0f\" stroke-opacity=\"0.9\" stroke-width=\"{outline:.2}\" stroke-linejoin=\"round\" paint-order=\"stroke\">{}</text>",
            xml_escape(line)
        ));
    }
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">{body}</svg>")
}

/// A rendered cue, cropped to its non-transparent pixels.
struct Sprite {
    x: u32,
    y: u32,
    img: RgbaImage,
}

const CACHE_LIMIT: usize = 8;

/// A source with subtitle cues burned in.
pub struct Overlay<S> {
    inner: S,
    cues: Vec<Cue>,
    raster: Arc<dyn SvgRaster>,
    cache: Mutex<HashMap<usize, Arc<Option<Sprite>>>>,
}

impl<S: FrameSource> Overlay<S> {
    /// Draw `cues` over `inner` with `raster`. Cues are sorted by start time;
    /// empty and zero-length cues are dropped. Where cues overlap the one that
    /// started last wins.
    pub fn new(inner: S, cues: Vec<Cue>, raster: Arc<dyn SvgRaster>) -> Self {
        let mut cues: Vec<Cue> = cues.into_iter().filter(|c| c.end > c.start && !c.text.trim().is_empty()).collect();
        cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        Overlay { inner, cues, raster, cache: Mutex::new(HashMap::new()) }
    }

    /// The cues in display order.
    pub fn cues(&self) -> &[Cue] {
        &self.cues
    }

    /// Index of the cue showing at time `t` seconds, if any.
    pub fn cue_at(&self, t: f64) -> Option<usize> {
        let n = self.cues.partition_point(|c| c.start <= t + 1e-9);
        (0..n).rev().find(|&i| self.cues[i].end > t + 1e-9)
    }

    fn sprite(&self, cue: usize) -> Result<Arc<Option<Sprite>>> {
        if let Some(s) = self.cache.lock().get(&cue) {
            return Ok(s.clone());
        }
        let (w, h) = self.inner.size();
        let svg = subtitle_svg(&self.cues[cue].text, w, h);
        let img = self.raster.rasterize(&svg, w, h)?;
        let sprite = Arc::new(crop_visible(&img));
        let mut cache = self.cache.lock();
        if cache.len() >= CACHE_LIMIT {
            // Cues are visited roughly in order: drop the earliest ones.
            let mut keys: Vec<usize> = cache.keys().copied().collect();
            keys.sort_unstable();
            for k in keys.into_iter().take(CACHE_LIMIT / 2) {
                cache.remove(&k);
            }
        }
        cache.insert(cue, sprite.clone());
        Ok(sprite)
    }
}

impl<S: FrameSource> FrameSource for Overlay<S> {
    fn len(&self) -> u32 {
        self.inner.len()
    }
    fn fps(&self) -> f64 {
        self.inner.fps()
    }
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        if index >= self.len() {
            return Err(out_of_range(index, self.len()));
        }
        let mut frame = self.inner.render(index)?;
        let t = index as f64 / self.fps();
        if let Some(cue) = self.cue_at(t) {
            if let Some(s) = self.sprite(cue)?.as_ref() {
                composite_over(&mut frame, &s.img, s.x, s.y);
            }
        }
        Ok(frame)
    }
}

/// Crop `img` to the bounding box of pixels with alpha > 0 (None when empty).
fn crop_visible(img: &RgbaImage) -> Option<Sprite> {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] != 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 > x1 || y0 > y1 {
        return None;
    }
    let sub = image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
    Some(Sprite { x: x0, y: y0, img: sub })
}

/// Source-over composite of straight-alpha `src` onto `dst` at `(x, y)`.
pub fn composite_over(dst: &mut RgbaImage, src: &RgbaImage, x: u32, y: u32) {
    let (dw, dh) = dst.dimensions();
    let (sw, sh) = src.dimensions();
    for sy in 0..sh.min(dh.saturating_sub(y)) {
        for sx in 0..sw.min(dw.saturating_sub(x)) {
            let s = src.get_pixel(sx, sy).0;
            if s[3] == 0 {
                continue;
            }
            let d = dst.get_pixel_mut(x + sx, y + sy);
            d.0 = blend_px(s, d.0);
        }
    }
}

fn blend_px(s: [u8; 4], d: [u8; 4]) -> [u8; 4] {
    if s[3] == 255 {
        return s;
    }
    let sa = s[3] as f32 / 255.0;
    let da = d[3] as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return [0, 0, 0, 0];
    }
    let ch = |c: usize| ((s[c] as f32 * sa + d[c] as f32 * da * (1.0 - sa)) / oa).round().clamp(0.0, 255.0) as u8;
    [ch(0), ch(1), ch(2), (oa * 255.0).round().clamp(0.0, 255.0) as u8]
}
