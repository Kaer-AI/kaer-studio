//! Animated images: GIF (per-frame palettes) and APNG.

use crate::output::{io_err, mime_for_ext, JobResult, PartialFile};
use crate::pipeline::{run, Control};
use crate::source::{FrameSource, Retime};
use image::RgbaImage;
use kaer_core::{KaerError, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Highest GIF frame rate: delays are whole 1/100 s and viewers slow down
/// frames shorter than 2/100 s, so faster sources are retimed to this.
pub const MAX_GIF_FPS: f64 = 50.0;

/// GIF options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GifOptions {
    /// Loop forever (true) or play once.
    pub looping: bool,
    /// Quantiser speed 1 (best) – 30 (fastest). Frames with ≤ 256 colours
    /// always get an exact palette. Default 10.
    pub speed: i32,
    /// Pixels with alpha below this become transparent; others opaque. Default 128.
    pub alpha_threshold: u8,
}

impl Default for GifOptions {
    fn default() -> Self {
        GifOptions { looping: true, speed: 10, alpha_threshold: 128 }
    }
}

/// APNG options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApngOptions {
    /// Loop forever (true) or play once.
    pub looping: bool,
}

impl Default for ApngOptions {
    fn default() -> Self {
        ApngOptions { looping: true }
    }
}

/// Per-frame delays in `1/unit` seconds for `n` frames at `fps`, with
/// error-diffused rounding: frame `i` lasts `round((i+1)·unit/fps) −
/// round(i·unit/fps)`, so the total is `round(n·unit/fps)` exactly.
pub fn diffused_delays(n: u32, fps: f64, unit: f64) -> Vec<u32> {
    if !(fps.is_finite() && fps > 0.0) {
        return vec![0; n as usize];
    }
    let step = unit / fps;
    (0..n)
        .map(|i| {
            let a = (i as f64 * step).round();
            let b = ((i + 1) as f64 * step).round();
            (b - a).max(0.0) as u32
        })
        .collect()
}

/// GIF frame delays in 1/100 s (see [`diffused_delays`]).
pub fn gif_delays(n: u32, fps: f64) -> Vec<u16> {
    diffused_delays(n, fps, 100.0).into_iter().map(|d| d.min(u16::MAX as u32) as u16).collect()
}

/// APNG frame delays as `(numerator, denominator)` seconds: exact `1/fps`
/// for whole frame rates, else error-diffused milliseconds.
pub fn apng_delays(n: u32, fps: f64) -> Vec<(u16, u16)> {
    if fps.fract().abs() < 1e-9 && fps >= 1.0 && fps <= u16::MAX as f64 {
        return vec![(1, fps as u16); n as usize];
    }
    diffused_delays(n, fps, 1000.0).into_iter().map(|d| (d.min(u16::MAX as u32) as u16, 1000)).collect()
}

fn gif_err(e: impl std::fmt::Display) -> KaerError {
    KaerError::internal(format!("GIF encoding failed: {e}"))
}

fn png_err(e: impl std::fmt::Display) -> KaerError {
    KaerError::internal(format!("APNG encoding failed: {e}"))
}

fn animation_result(path: &Path, bytes: u64, mime: &str, size: (u32, u32), frames: u32, duration_s: f64) -> JobResult {
    JobResult {
        path: Some(path.to_path_buf()),
        paths: vec![path.to_path_buf()],
        bytes,
        mime: mime.into(),
        width: size.0,
        height: size.1,
        frames,
        duration_s,
        warnings: Vec::new(),
    }
}

fn require_frames(source: &dyn FrameSource) -> Result<()> {
    if source.is_empty() {
        return Err(KaerError::invalid("nothing to export: the source has no frames").with_hint("give the shot a duration of at least 1 frame"));
    }
    Ok(())
}

/// Quantise one RGBA frame into a GIF frame with its own palette.
pub fn gif_frame(mut img: RgbaImage, delay: u16, opts: &GifOptions) -> Result<gif::Frame<'static>> {
    let (w, h) = img.dimensions();
    if w > u16::MAX as u32 || h > u16::MAX as u32 {
        return Err(KaerError::invalid(format!("{w}×{h} is too large for GIF")).with_hint("export at a smaller size"));
    }
    let mut transparent = false;
    for p in img.pixels_mut() {
        if p.0[3] < opts.alpha_threshold {
            p.0 = [0, 0, 0, 0];
            transparent = true;
        } else {
            p.0[3] = 255;
        }
    }
    let speed = opts.speed.clamp(1, 30);
    let mut frame = gif::Frame::from_rgba_speed(w as u16, h as u16, img.as_mut(), speed);
    frame.delay = delay;
    frame.dispose = if transparent { gif::DisposalMethod::Background } else { gif::DisposalMethod::Keep };
    Ok(frame)
}

/// Encode `source` as a GIF at `path`. Sources faster than [`MAX_GIF_FPS`] are
/// retimed. Frames are quantised in parallel.
pub fn export_gif(source: &dyn FrameSource, path: &Path, opts: &GifOptions, ctl: &Control<'_>) -> Result<JobResult> {
    require_frames(source)?;
    if source.fps() > MAX_GIF_FPS {
        let retimed = Retime::new(source, MAX_GIF_FPS)?;
        return export_gif_exact(&retimed, path, opts, ctl);
    }
    export_gif_exact(source, path, opts, ctl)
}

fn export_gif_exact(source: &dyn FrameSource, path: &Path, opts: &GifOptions, ctl: &Control<'_>) -> Result<JobResult> {
    let (w, h) = source.size();
    if w > u16::MAX as u32 || h > u16::MAX as u32 {
        return Err(KaerError::invalid(format!("{w}×{h} is too large for GIF")).with_hint("export at a smaller size"));
    }
    let n = source.len();
    let delays = gif_delays(n, source.fps());
    let mut file = PartialFile::create(path)?;
    let frames = {
        let mut enc = gif::Encoder::new(file.writer()?, w as u16, h as u16, &[]).map_err(gif_err)?;
        enc.set_repeat(if opts.looping { gif::Repeat::Infinite } else { gif::Repeat::Finite(0) }).map_err(gif_err)?;
        let frames = run(
            source,
            ctl,
            |i, img| gif_frame(img, delays[i as usize], opts),
            |_, frame| enc.write_frame(&frame).map_err(gif_err),
        )?;
        enc.into_inner().map_err(|e| io_err(e, path))?;
        frames
    };
    let bytes = file.commit()?;
    Ok(animation_result(path, bytes, mime_for_ext("gif"), (w, h), frames, delays.iter().map(|&d| d as f64).sum::<f64>() / 100.0))
}

/// Encode `source` as an animated PNG at `path` (full RGBA, exact frames).
pub fn export_apng(source: &dyn FrameSource, path: &Path, opts: &ApngOptions, ctl: &Control<'_>) -> Result<JobResult> {
    require_frames(source)?;
    let (w, h) = source.size();
    let n = source.len();
    let delays = apng_delays(n, source.fps());
    let mut file = PartialFile::create(path)?;
    let frames = {
        let mut enc = png::Encoder::new(file.writer()?, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_animated(n, if opts.looping { 0 } else { 1 }).map_err(png_err)?;
        let mut writer = enc.write_header().map_err(png_err)?;
        let frames = run(
            source,
            ctl,
            |_, img| Ok(img),
            |i, img| {
                let (num, den) = delays[i as usize];
                writer.set_frame_delay(num, den).map_err(png_err)?;
                writer.write_image_data(img.as_raw()).map_err(png_err)
            },
        )?;
        writer.finish().map_err(png_err)?;
        frames
    };
    let bytes = file.commit()?;
    let duration: f64 = delays.iter().map(|&(a, b)| a as f64 / b.max(1) as f64).sum();
    Ok(animation_result(path, bytes, "image/png", (w, h), frames, duration))
}
