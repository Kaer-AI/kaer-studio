//! Frame sources and combinators.
//!
//! A [`FrameSource`] is anything that can produce numbered RGBA frames of one
//! size at one frame rate. The engine implements it per scene; the
//! combinators here build films and variants out of those (concatenate shots,
//! change the frame rate, cut a range). Every frame a source returns must be
//! exactly [`FrameSource::size`] pixels.

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use kaer_core::{KaerError, Result};
use std::sync::Arc;

/// Something that renders numbered frames (a scene, a film, a variant of either).
///
/// `render` is called from several threads at once, in any order, so
/// implementations must be cheap to share and must not rely on call order.
pub trait FrameSource: Send + Sync {
    /// Number of frames (frames are `0..len`).
    fn len(&self) -> u32;
    /// Playback rate in frames per second (> 0).
    fn fps(&self) -> f64;
    /// Output size `(width, height)` in px of every frame.
    fn size(&self) -> (u32, u32);
    /// Render frame `index` (`0..len`). The image must be exactly `size()`.
    fn render(&self, index: u32) -> Result<RgbaImage>;

    /// True when the source has no frames.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Length in seconds (`len / fps`).
    fn duration_s(&self) -> f64 {
        duration_of(self.len(), self.fps())
    }
}

impl<T: FrameSource + ?Sized> FrameSource for &T {
    fn len(&self) -> u32 {
        (**self).len()
    }
    fn fps(&self) -> f64 {
        (**self).fps()
    }
    fn size(&self) -> (u32, u32) {
        (**self).size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        (**self).render(index)
    }
}

impl<T: FrameSource + ?Sized> FrameSource for Arc<T> {
    fn len(&self) -> u32 {
        (**self).len()
    }
    fn fps(&self) -> f64 {
        (**self).fps()
    }
    fn size(&self) -> (u32, u32) {
        (**self).size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        (**self).render(index)
    }
}

impl<T: FrameSource + ?Sized> FrameSource for Box<T> {
    fn len(&self) -> u32 {
        (**self).len()
    }
    fn fps(&self) -> f64 {
        (**self).fps()
    }
    fn size(&self) -> (u32, u32) {
        (**self).size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        (**self).render(index)
    }
}

/// Seconds covered by `frames` at `fps` (0 when `fps` is not positive).
pub fn duration_of(frames: u32, fps: f64) -> f64 {
    if fps > 0.0 && fps.is_finite() {
        frames as f64 / fps
    } else {
        0.0
    }
}

/// Number of frames a clip of `len` frames at `from_fps` has when resampled to
/// `to_fps`, keeping its duration (rounded to the nearest frame, at least 1
/// for a non-empty clip). [`Retime`], [`Concat`] and film planning all use this.
pub fn retimed_len(len: u32, from_fps: f64, to_fps: f64) -> u32 {
    if len == 0 || from_fps.is_nan() || to_fps.is_nan() || from_fps <= 0.0 || to_fps <= 0.0 {
        return 0;
    }
    if (from_fps - to_fps).abs() < 1e-9 {
        return len;
    }
    let n = (len as f64 * to_fps / from_fps).round();
    n.clamp(1.0, u32::MAX as f64) as u32
}

fn check_fps(fps: f64, what: &str) -> Result<()> {
    if fps > 0.0 && fps.is_finite() && fps <= 1000.0 {
        Ok(())
    } else {
        Err(KaerError::invalid(format!("{what} fps must be in (0, 1000], got {fps}")).with_hint("use a frame rate such as 12, 24 or 30"))
    }
}

/// Error for a frame index outside `0..len`.
pub(crate) fn out_of_range(index: u32, len: u32) -> KaerError {
    KaerError::invalid(format!("frame {index} is out of range (source has {len} frames)"))
        .with_hint(format!("use a frame in 0..={}", len.saturating_sub(1)))
}

// ───────────────────────────── FnSource ─────────────────────────────

/// A frame source backed by a closure. Handy for engines and tests.
pub struct FnSource<F> {
    len: u32,
    fps: f64,
    size: (u32, u32),
    f: F,
}

impl<F> FnSource<F>
where
    F: Fn(u32) -> Result<RgbaImage> + Send + Sync,
{
    /// `len` frames of `size` at `fps`; `f(index)` renders one frame.
    pub fn new(len: u32, fps: f64, size: (u32, u32), f: F) -> Self {
        FnSource { len, fps, size, f }
    }
}

impl<F> FrameSource for FnSource<F>
where
    F: Fn(u32) -> Result<RgbaImage> + Send + Sync,
{
    fn len(&self) -> u32 {
        self.len
    }
    fn fps(&self) -> f64 {
        self.fps
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        if index >= self.len {
            return Err(out_of_range(index, self.len));
        }
        (self.f)(index)
    }
}

// ───────────────────────────── Retime ─────────────────────────────

/// Resamples a source to another frame rate by picking the source frame that
/// is showing at each output frame's start time (duplicates or drops frames).
pub struct Retime<S> {
    inner: S,
    fps: f64,
    len: u32,
}

impl<S: FrameSource> Retime<S> {
    /// Play `inner` at `fps`; the duration is kept (see [`retimed_len`]).
    pub fn new(inner: S, fps: f64) -> Result<Self> {
        check_fps(fps, "output")?;
        check_fps(inner.fps(), "source")?;
        let len = retimed_len(inner.len(), inner.fps(), fps);
        Ok(Retime { inner, fps, len })
    }

    /// Source frame shown at output frame `index`.
    pub fn source_index(&self, index: u32) -> u32 {
        map_frame(index, self.fps, self.inner.fps(), self.inner.len())
    }

    /// The wrapped source.
    pub fn inner(&self) -> &S {
        &self.inner
    }
}

/// Source frame at output frame `index` when going from `out_fps` to `src_fps`.
fn map_frame(index: u32, out_fps: f64, src_fps: f64, src_len: u32) -> u32 {
    if (out_fps - src_fps).abs() < 1e-9 {
        return index.min(src_len.saturating_sub(1));
    }
    let t = index as f64 / out_fps;
    let i = (t * src_fps + 1e-6).floor();
    (i.max(0.0) as u32).min(src_len.saturating_sub(1))
}

impl<S: FrameSource> FrameSource for Retime<S> {
    fn len(&self) -> u32 {
        self.len
    }
    fn fps(&self) -> f64 {
        self.fps
    }
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        if index >= self.len {
            return Err(out_of_range(index, self.len));
        }
        self.inner.render(self.source_index(index))
    }
}

// ───────────────────────────── Range ─────────────────────────────

/// Frames `start..=end` of a source, renumbered from 0.
pub struct Range<S> {
    inner: S,
    start: u32,
    len: u32,
}

impl<S: FrameSource> Range<S> {
    /// Inclusive range like the `export` tool's `"range": [0, 23]`. `end` is
    /// clamped to the last frame; `start` must be a valid frame and ≤ `end`.
    pub fn new(inner: S, start: u32, end_inclusive: u32) -> Result<Self> {
        let n = inner.len();
        if n == 0 {
            return Err(KaerError::invalid("cannot take a range of an empty source").at("range"));
        }
        if start >= n || start > end_inclusive {
            return Err(KaerError::invalid(format!("range [{start}, {end_inclusive}] is outside 0..={}", n - 1))
                .with_hint(format!("use [first, last] with 0 ≤ first ≤ last ≤ {}", n - 1))
                .at("range"));
        }
        let end = end_inclusive.min(n - 1);
        Ok(Range { inner, start, len: end - start + 1 })
    }

    /// First source frame of the range.
    pub fn start(&self) -> u32 {
        self.start
    }
}

impl<S: FrameSource> FrameSource for Range<S> {
    fn len(&self) -> u32 {
        self.len
    }
    fn fps(&self) -> f64 {
        self.inner.fps()
    }
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        if index >= self.len {
            return Err(out_of_range(index, self.len));
        }
        self.inner.render(self.start + index)
    }
}

// ───────────────────────────── Concat ─────────────────────────────

/// Shots played one after another at one size and frame rate.
///
/// Parts with another frame rate are retimed; parts with another size are
/// scaled to fit and letterboxed on `background` (render parts at the output
/// size when you can: it is faster and sharper).
pub struct Concat {
    parts: Vec<Arc<dyn FrameSource>>,
    /// Frame rate and length of each part as given (before retiming).
    own: Vec<(f64, u32)>,
    /// `starts[i]` = first output frame of part `i`; `starts[parts.len()]` = total.
    starts: Vec<u32>,
    size: (u32, u32),
    fps: f64,
    background: [u8; 4],
}

impl Concat {
    /// Concatenate `parts` into one `size` source at `fps`, letterboxing on black.
    pub fn new(parts: Vec<Arc<dyn FrameSource>>, size: (u32, u32), fps: f64) -> Result<Self> {
        Self::with_background(parts, size, fps, [0, 0, 0, 255])
    }

    /// Like [`Concat::new`] with an explicit letterbox colour (RGBA).
    pub fn with_background(parts: Vec<Arc<dyn FrameSource>>, size: (u32, u32), fps: f64, background: [u8; 4]) -> Result<Self> {
        check_fps(fps, "output")?;
        check_size(size)?;
        let mut out = Vec::with_capacity(parts.len());
        let mut own = Vec::with_capacity(parts.len());
        let mut starts = Vec::with_capacity(parts.len() + 1);
        let mut total: u64 = 0;
        for (i, part) in parts.into_iter().enumerate() {
            check_fps(part.fps(), "shot").map_err(|e| e.at(format!("parts[{i}]")))?;
            own.push((part.fps(), part.len()));
            let part: Arc<dyn FrameSource> =
                if (part.fps() - fps).abs() < 1e-9 { part } else { Arc::new(Retime::new(part, fps)?) };
            starts.push(total as u32);
            total += part.len() as u64;
            if total > u32::MAX as u64 {
                return Err(KaerError::invalid("film is too long").with_hint("export fewer or shorter shots"));
            }
            out.push(part);
        }
        starts.push(total as u32);
        Ok(Concat { parts: out, own, starts, size, fps, background })
    }

    /// First output frame of each part, in order.
    pub fn starts(&self) -> &[u32] {
        &self.starts[..self.parts.len()]
    }

    /// `(part, frame within part)` for output frame `index`.
    pub fn locate(&self, index: u32) -> Option<(usize, u32)> {
        if index >= self.len() {
            return None;
        }
        // Last part whose start ≤ index (skips empty parts naturally).
        let p = self.starts.partition_point(|&s| s <= index).saturating_sub(1);
        Some((p, index - self.starts[p]))
    }

    /// `(part, the part's own frame)` shown at output frame `index`: like
    /// [`Concat::locate`], but counted in the part's own frames when it was
    /// retimed to the output rate (the frame a scene render of it would use).
    pub fn source_frame(&self, index: u32) -> Option<(usize, u32)> {
        let (p, local) = self.locate(index)?;
        let (fps, len) = self.own[p];
        Some((p, map_frame(local, self.fps, fps, len)))
    }
}

impl FrameSource for Concat {
    fn len(&self) -> u32 {
        self.starts.last().copied().unwrap_or(0)
    }
    fn fps(&self) -> f64 {
        self.fps
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        let (p, local) = self.locate(index).ok_or_else(|| out_of_range(index, self.len()))?;
        let img = self.parts[p].render(local)?;
        Ok(fit_letterbox(img, self.size, self.background))
    }
}

/// Reject zero or absurd output sizes.
pub(crate) fn check_size(size: (u32, u32)) -> Result<()> {
    let (w, h) = size;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(KaerError::invalid(format!("output size {w}×{h} is not supported"))
            .with_hint("use a width and height between 1 and 16384 px"));
    }
    Ok(())
}

/// Scale `img` to fit inside `size` (keeping aspect) and centre it on a
/// `background` canvas. Returns `img` untouched when it already has `size`.
pub fn fit_letterbox(img: RgbaImage, size: (u32, u32), background: [u8; 4]) -> RgbaImage {
    let (w, h) = size;
    if img.dimensions() == size {
        return img;
    }
    let (iw, ih) = img.dimensions();
    let mut canvas = RgbaImage::from_pixel(w, h, Rgba(background));
    if iw == 0 || ih == 0 {
        return canvas;
    }
    let scale = (w as f64 / iw as f64).min(h as f64 / ih as f64);
    let nw = ((iw as f64 * scale).round() as u32).clamp(1, w);
    let nh = ((ih as f64 * scale).round() as u32).clamp(1, h);
    let scaled = if (nw, nh) == (iw, ih) { img } else { imageops::resize(&img, nw, nh, FilterType::Triangle) };
    let x = ((w - nw) / 2) as i64;
    let y = ((h - nh) / 2) as i64;
    imageops::overlay(&mut canvas, &scaled, x, y);
    canvas
}

/// Fit `(w, h)` inside a longest edge of `max` px, keeping aspect (never upscales).
pub fn fit_within(size: (u32, u32), max: u32) -> (u32, u32) {
    let (w, h) = size;
    let long = w.max(h);
    if long <= max || long == 0 {
        return size;
    }
    let s = max as f64 / long as f64;
    (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
}
