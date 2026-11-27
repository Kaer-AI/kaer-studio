//! Numbered frame folders and sprite sheets.

use crate::animated::diffused_delays;
use crate::output::{io_err, write_atomic, JobResult};
use crate::pipeline::{run, Control};
use crate::source::FrameSource;
use crate::still::{encode_jpeg, encode_png, encode_webp, PngSpeed, StillFormat};
use image::{Rgba, RgbaImage};
use kaer_core::{KaerError, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Largest sprite sheet edge in px.
pub const MAX_SHEET_EDGE: u32 = 16384;

/// Options for a numbered frame folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FramesOptions {
    /// Image format of each frame. Default PNG.
    pub format: StillFormat,
    /// JPEG quality (1–100). Default 90.
    pub quality: Option<u8>,
    /// File name prefix. Default `frame_`.
    pub prefix: String,
    /// Number of the first file. Default 1 (`frame_0001.png`).
    pub start_number: u32,
    /// Minimum digits (zero padded). Default 4; grows for long sequences.
    pub digits: u32,
}

impl Default for FramesOptions {
    fn default() -> Self {
        FramesOptions { format: StillFormat::Png, quality: None, prefix: "frame_".into(), start_number: 1, digits: 4 }
    }
}

/// `prefix` + zero-padded `number` + `.ext`, e.g. `frame_0001.png`.
pub fn frame_name(prefix: &str, number: u32, digits: u32, ext: &str) -> String {
    format!("{prefix}{number:0width$}.{ext}", width = digits as usize)
}

/// Digits needed so every number up to `last` has the same width (≥ `min`).
fn digits_for(last: u32, min: u32) -> u32 {
    let mut d = 1;
    let mut v = last / 10;
    while v > 0 {
        d += 1;
        v /= 10;
    }
    d.max(min).max(1)
}

/// Write every frame of `source` into `dir` (created if missing) as
/// `frame_0001.png`, `frame_0002.png`, … Frames are encoded and written in
/// parallel; on error or cancel the files written so far are removed.
pub fn export_frames(source: &dyn FrameSource, dir: &Path, opts: &FramesOptions, ctl: &Control<'_>) -> Result<JobResult> {
    let n = source.len();
    if n == 0 {
        return Err(KaerError::invalid("nothing to export: the source has no frames").with_hint("give the shot a duration of at least 1 frame"));
    }
    fs::create_dir_all(dir).map_err(|e| io_err(e, dir))?;
    let last = opts.start_number.saturating_add(n - 1);
    let digits = digits_for(last, opts.digits);
    let ext = opts.format.ext();
    let written: Mutex<Vec<(u32, PathBuf, u64)>> = Mutex::new(Vec::with_capacity(n as usize));
    let result = run(
        source,
        ctl,
        |i, img| {
            let bytes = match opts.format {
                StillFormat::Png => encode_png(&img, PngSpeed::Fast)?,
                StillFormat::Jpeg => encode_jpeg(&img, opts.quality.unwrap_or(90))?,
                StillFormat::Webp => encode_webp(&img)?,
            };
            let path = dir.join(frame_name(&opts.prefix, opts.start_number.saturating_add(i), digits, ext));
            let len = write_atomic(&path, &bytes)?;
            written.lock().push((i, path, len));
            Ok(())
        },
        |_, ()| Ok(()),
    );
    let mut files = written.into_inner();
    if let Err(e) = result {
        for (_, p, _) in &files {
            let _ = fs::remove_file(p);
        }
        return Err(e);
    }
    files.sort_by_key(|(i, _, _)| *i);
    let (w, h) = source.size();
    Ok(JobResult {
        path: Some(dir.to_path_buf()),
        bytes: files.iter().map(|(_, _, b)| *b).sum(),
        paths: files.into_iter().map(|(_, p, _)| p).collect(),
        mime: "inode/directory".into(),
        width: w,
        height: h,
        frames: n,
        duration_s: source.duration_s(),
        warnings: Vec::new(),
    })
}

/// Sprite sheet options.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteOptions {
    /// Frames per row; 0 = automatic (about square).
    pub columns: u32,
    /// Gap in px around and between frames.
    pub padding: u32,
    /// Sheet background (RGBA); `None` = transparent.
    pub background: Option<[u8; 4]>,
}

/// Geometry of a sprite sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpriteLayout {
    /// Frames per row.
    pub columns: u32,
    /// Number of rows.
    pub rows: u32,
    /// Sheet width in px.
    pub width: u32,
    /// Sheet height in px.
    pub height: u32,
    /// `[x, y, w, h]` of every frame, in frame order.
    pub rects: Vec<[u32; 4]>,
}

/// Lay out `n` frames of `frame` size in a grid with `columns` (0 = auto) and
/// `padding` px around and between cells. Fails if the sheet would exceed
/// [`MAX_SHEET_EDGE`].
pub fn sprite_layout(n: u32, frame: (u32, u32), columns: u32, padding: u32) -> Result<SpriteLayout> {
    if n == 0 {
        return Err(KaerError::invalid("nothing to export: the source has no frames"));
    }
    let cols = if columns == 0 { (n as f64).sqrt().ceil() as u32 } else { columns }.clamp(1, n);
    let rows = n.div_ceil(cols);
    let (fw, fh) = frame;
    let width = cols as u64 * (fw as u64 + padding as u64) + padding as u64;
    let height = rows as u64 * (fh as u64 + padding as u64) + padding as u64;
    if width > MAX_SHEET_EDGE as u64 || height > MAX_SHEET_EDGE as u64 {
        return Err(KaerError::invalid(format!("sprite sheet would be {width}×{height} px (max {MAX_SHEET_EDGE})"))
            .with_hint("use a smaller size, fewer frames (range) or a different number of columns"));
    }
    let rects = (0..n)
        .map(|i| {
            let (c, r) = (i % cols, i / cols);
            [padding + c * (fw + padding), padding + r * (fh + padding), fw, fh]
        })
        .collect();
    Ok(SpriteLayout { columns: cols, rows, width: width as u32, height: height as u32, rects })
}

/// One frame in the sprite sheet JSON sidecar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpriteFrame {
    /// Frame index (0-based).
    pub index: u32,
    /// Left edge in the sheet.
    pub x: u32,
    /// Top edge in the sheet.
    pub y: u32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
    /// How long the frame shows (ms, error-diffused so the sum is exact).
    pub duration_ms: u32,
}

/// The JSON sidecar written next to a sprite sheet (`<stem>.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpriteSheetMeta {
    /// Sheet image file name.
    pub image: String,
    /// Sheet width.
    pub width: u32,
    /// Sheet height.
    pub height: u32,
    /// Width of one frame.
    pub frame_width: u32,
    /// Height of one frame.
    pub frame_height: u32,
    /// Frames per row.
    pub columns: u32,
    /// Rows.
    pub rows: u32,
    /// Padding in px.
    pub padding: u32,
    /// Frame rate.
    pub fps: f64,
    /// Every frame, in order.
    pub frames: Vec<SpriteFrame>,
}

/// Render `source` into one PNG sprite sheet at `path` plus a JSON sidecar
/// (same stem, `.json`) describing the frame rects.
pub fn export_sprite_sheet(source: &dyn FrameSource, path: &Path, opts: &SpriteOptions, ctl: &Control<'_>) -> Result<JobResult> {
    let n = source.len();
    let frame = source.size();
    let layout = sprite_layout(n, frame, opts.columns, opts.padding)?;
    let mut sheet = RgbaImage::from_pixel(layout.width, layout.height, Rgba(opts.background.unwrap_or([0, 0, 0, 0])));
    let encode = ctl.sub(0.0, 0.9);
    run(
        source,
        &encode,
        |_, img| Ok(img),
        |i, img| {
            let r = layout.rects[i as usize];
            image::imageops::replace(&mut sheet, &img, r[0] as i64, r[1] as i64);
            Ok(())
        },
    )?;
    ctl.check()?;
    ctl.report(0.9, "encoding sheet");
    let png = encode_png(&sheet, PngSpeed::Default)?;
    let bytes = write_atomic(path, &png)?;
    let durations = diffused_delays(n, source.fps(), 1000.0);
    let meta = SpriteSheetMeta {
        image: path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        width: layout.width,
        height: layout.height,
        frame_width: frame.0,
        frame_height: frame.1,
        columns: layout.columns,
        rows: layout.rows,
        padding: opts.padding,
        fps: source.fps(),
        frames: layout
            .rects
            .iter()
            .zip(durations)
            .enumerate()
            .map(|(i, (r, d))| SpriteFrame { index: i as u32, x: r[0], y: r[1], w: r[2], h: r[3], duration_ms: d })
            .collect(),
    };
    let json_path = path.with_extension("json");
    let json = serde_json::to_vec_pretty(&meta).map_err(|e| KaerError::internal(e.to_string()))?;
    let json_bytes = write_atomic(&json_path, &json)?;
    ctl.report(1.0, "done");
    Ok(JobResult {
        path: Some(path.to_path_buf()),
        paths: vec![path.to_path_buf(), json_path],
        bytes: bytes + json_bytes,
        mime: "image/png".into(),
        width: layout.width,
        height: layout.height,
        frames: n,
        duration_s: source.duration_s(),
        warnings: Vec::new(),
    })
}
