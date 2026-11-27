//! Still images: PNG, JPEG and lossless WebP.

use crate::output::{mime_for_ext, write_atomic, JobResult};
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use kaer_core::{KaerError, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Still image formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StillFormat {
    /// Lossless with alpha.
    #[default]
    Png,
    /// Lossy, no alpha (flattened over white).
    Jpeg,
    /// Lossless with alpha.
    Webp,
}

impl StillFormat {
    /// Parse `png`, `jpeg`/`jpg` or `webp` (case-insensitive).
    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "png" => Ok(StillFormat::Png),
            "jpeg" | "jpg" => Ok(StillFormat::Jpeg),
            "webp" => Ok(StillFormat::Webp),
            other => Err(KaerError::invalid(format!("unknown image format \"{other}\"")).with_hint("use one of: png, jpeg, webp").at("format")),
        }
    }

    /// File extension without dot.
    pub fn ext(self) -> &'static str {
        match self {
            StillFormat::Png => "png",
            StillFormat::Jpeg => "jpg",
            StillFormat::Webp => "webp",
        }
    }

    /// MIME type.
    pub fn mime(self) -> &'static str {
        mime_for_ext(self.ext())
    }
}

/// PNG compression effort.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PngSpeed {
    /// Fast, slightly larger files (frame sequences, APNG).
    Fast,
    /// Balanced (stills).
    #[default]
    Default,
}

fn png_err(e: impl std::fmt::Display) -> KaerError {
    KaerError::internal(format!("PNG encoding failed: {e}"))
}

/// Encode RGBA as an 8-bit PNG.
pub fn encode_png(img: &RgbaImage, speed: PngSpeed) -> Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w as usize * h as usize).max(64));
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(match speed {
            PngSpeed::Fast => png::Compression::Fast,
            PngSpeed::Default => png::Compression::Default,
        });
        let mut writer = enc.write_header().map_err(png_err)?;
        writer.write_image_data(img.as_raw()).map_err(png_err)?;
        writer.finish().map_err(png_err)?;
    }
    Ok(out)
}

/// Encode as JPEG (`quality` 1–100, alpha flattened over white).
pub fn encode_jpeg(img: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for p in img.pixels() {
        let [r, g, b, a] = p.0;
        let a = a as u32;
        let over = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        rgb.extend_from_slice(&[over(r), over(g), over(b)]);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
        .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| KaerError::internal(format!("JPEG encoding failed: {e}")))?;
    Ok(out)
}

/// Encode as lossless WebP (keeps alpha).
pub fn encode_webp(img: &RgbaImage) -> Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    let mut out = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut out)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .map_err(|e| KaerError::internal(format!("WebP encoding failed: {e}")))?;
    Ok(out)
}

/// Encode `img` in `format`. `quality` applies to JPEG only (default 90).
pub fn encode_still(img: &RgbaImage, format: StillFormat, quality: Option<u8>) -> Result<Vec<u8>> {
    match format {
        StillFormat::Png => encode_png(img, PngSpeed::Default),
        StillFormat::Jpeg => encode_jpeg(img, quality.unwrap_or(90)),
        StillFormat::Webp => encode_webp(img),
    }
}

/// Encode `img` and write it atomically to `path`.
pub fn write_still(img: &RgbaImage, format: StillFormat, quality: Option<u8>, path: &Path) -> Result<JobResult> {
    let bytes = encode_still(img, format, quality)?;
    let n = write_atomic(path, &bytes)?;
    Ok(JobResult {
        path: Some(path.to_path_buf()),
        paths: vec![path.to_path_buf()],
        bytes: n,
        mime: format.mime().into(),
        width: img.width(),
        height: img.height(),
        frames: 1,
        duration_s: 0.0,
        warnings: Vec::new(),
    })
}
