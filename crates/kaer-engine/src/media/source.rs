//! A scene as a [`kaer_export::FrameSource`]: evaluate the animation at each
//! frame and rasterise it at the export size. Shared by `export`, the film and
//! `review`; `render` uses the same sizing helpers.

use crate::projects::ProjectAssets;
use image::imageops::{self, FilterType};
use kaer_core::anim::evaluate;
use kaer_core::model::Scene;
use kaer_core::{KaerError, Result};
use kaer_export::{FrameSource, RgbaImage};
use kaer_render::{RenderOptions, Renderer};
use std::sync::Arc;

/// Largest longest edge of an export, px.
pub(crate) const MAX_EXPORT_EDGE: u32 = 8192;

/// `size` scaled so its longest edge is `edge` px (aspect kept; may upscale).
pub(crate) fn fit_long_edge(size: (u32, u32), edge: u32) -> (u32, u32) {
    let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let s = edge.max(1) as f64 / w.max(h);
    (((w * s).round() as u32).max(1), ((h * s).round() as u32).max(1))
}

/// `size` scaled to fit inside `bounds` (aspect kept; may upscale).
pub(crate) fn fit_box(size: (u32, u32), bounds: (u32, u32)) -> (u32, u32) {
    let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let s = (bounds.0.max(1) as f64 / w).min(bounds.1.max(1) as f64 / h);
    (((w * s).round() as u32).clamp(1, bounds.0.max(1)), ((h * s).round() as u32).clamp(1, bounds.1.max(1)))
}

/// Make `img` exactly `size`: unchanged when it already is, padded/cropped
/// when it is off by a rounding pixel, resampled otherwise.
pub(crate) fn exact_size(img: RgbaImage, size: (u32, u32)) -> RgbaImage {
    let (w, h) = img.dimensions();
    if (w, h) == size {
        return img;
    }
    if w.abs_diff(size.0) <= 2 && h.abs_diff(size.1) <= 2 {
        let mut out = RgbaImage::new(size.0, size.1);
        imageops::replace(&mut out, &img, 0, 0);
        return out;
    }
    imageops::resize(&img, size.0, size.1, FilterType::Triangle)
}

/// Render one frame of a scene at exactly `size` px.
pub(crate) fn render_frame(
    renderer: &Renderer,
    scene: &Scene,
    assets: &ProjectAssets,
    frame: u32,
    size: (u32, u32),
    transparent: bool,
) -> Result<RgbaImage> {
    let ev = evaluate(scene, frame as f64);
    let opts = RenderOptions { width: Some(size.0), transparent, ..RenderOptions::default() };
    let img = renderer.render(&ev, assets, &opts).map_err(|e| e.at(format!("frame {frame}")))?;
    Ok(exact_size(img, size))
}

/// A scene's frames `[start, start + len)` rendered at `size`, at the scene's fps.
#[derive(Clone)]
pub(crate) struct SceneSource {
    scene: Arc<Scene>,
    assets: Arc<ProjectAssets>,
    renderer: Arc<Renderer>,
    size: (u32, u32),
    start: u32,
    len: u32,
    transparent: bool,
}

impl SceneSource {
    /// Every frame of `scene` at `size`.
    pub(crate) fn new(scene: Arc<Scene>, assets: Arc<ProjectAssets>, renderer: Arc<Renderer>, size: (u32, u32)) -> SceneSource {
        let len = scene.duration.max(1);
        SceneSource { scene, assets, renderer, size, start: 0, len, transparent: false }
    }

    /// Only frames `first..=last` (validated against the scene's length).
    pub(crate) fn range(mut self, first: u32, last: u32) -> Result<SceneSource> {
        let total = self.scene.duration.max(1);
        if first > last || last >= total {
            return Err(KaerError::invalid(format!("range [{first}, {last}] is outside {} (frames 0–{})", self.scene.id, total - 1))
                .with_hint(format!("use [first, last] with 0 ≤ first ≤ last ≤ {}", total - 1))
                .at("range"));
        }
        self.start = first;
        self.len = last - first + 1;
        Ok(self)
    }

    /// Render without the scene background (alpha where nothing is drawn).
    pub(crate) fn transparent(mut self, yes: bool) -> SceneSource {
        self.transparent = yes;
        self
    }

    /// First scene frame of the source.
    pub(crate) fn start(&self) -> u32 {
        self.start
    }
}

impl FrameSource for SceneSource {
    fn len(&self) -> u32 {
        self.len
    }

    fn fps(&self) -> f64 {
        self.scene.fps.max(1) as f64
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn render(&self, index: u32) -> Result<RgbaImage> {
        if index >= self.len {
            return Err(KaerError::internal(format!("frame {index} is past the end ({} frames)", self.len)));
        }
        render_frame(&self.renderer, &self.scene, &self.assets, self.start + index, self.size, self.transparent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(fit_long_edge((1920, 1080), 768), (768, 432));
        assert_eq!(fit_long_edge((1080, 1920), 640), (360, 640));
        assert_eq!(fit_long_edge((100, 50), 400), (400, 200));
        assert_eq!(fit_box((800, 600), (1920, 1080)), (1440, 1080));
        assert_eq!(fit_box((1920, 1080), (1920, 1080)), (1920, 1080));
        let img = RgbaImage::new(767, 433);
        assert_eq!(exact_size(img, (768, 432)).dimensions(), (768, 432));
        let img = RgbaImage::new(100, 100);
        assert_eq!(exact_size(img, (50, 50)).dimensions(), (50, 50));
    }
}
