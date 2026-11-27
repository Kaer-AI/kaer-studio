//! Parallel frame pipeline: render frames with rayon in bounded chunks,
//! prepare them in parallel (quantise, encode, …) and deliver them to a
//! sequential sink in frame order.
//!
//! Rendering of chunk `k + 1` overlaps with the sink consuming chunk `k`, so
//! at most two chunks are in memory. The chunk length is about two frames per
//! worker thread, capped so that two chunks of raw RGBA stay under
//! [`MAX_IN_FLIGHT_BYTES`] (4K films stay bounded).

use crate::source::FrameSource;
use image::RgbaImage;
use kaer_core::{ErrorCode, KaerError, Result};
use std::sync::atomic::{AtomicBool, Ordering};

/// Upper bound for raw frame bytes held by the pipeline at once (two chunks).
pub const MAX_IN_FLIGHT_BYTES: u64 = 512 * 1024 * 1024;

const CANCELLED_MESSAGE: &str = "export cancelled";

/// The error returned when an export stops because it was cancelled.
pub fn cancelled() -> KaerError {
    KaerError::new(ErrorCode::Denied, CANCELLED_MESSAGE).with_hint("the job was cancelled; start the export again if you still need it")
}

/// True when `err` is the [`cancelled`] error.
pub fn is_cancelled(err: &KaerError) -> bool {
    err.code == ErrorCode::Denied && err.message == CANCELLED_MESSAGE
}

/// Receives progress reports: `fraction` in 0..=1 and a short message.
pub trait ProgressSink: Sync {
    /// Report progress. Called often; implementations throttle.
    fn progress(&self, fraction: f64, message: &str);
}

impl<F: Fn(f64, &str) + Sync> ProgressSink for F {
    fn progress(&self, fraction: f64, message: &str) {
        self(fraction, message)
    }
}

/// Progress + cooperative cancellation handed to every long-running export.
///
/// A `Control` may cover only part of the overall work: [`Control::sub`] maps
/// its 0..1 progress into a sub-range of the parent (e.g. 0..0.95 for frames
/// and 0.95..1 for muxing).
#[derive(Clone, Copy, Default)]
pub struct Control<'a> {
    cancel: Option<&'a AtomicBool>,
    sink: Option<&'a dyn ProgressSink>,
    lo: f64,
    hi: f64,
}

impl<'a> Control<'a> {
    /// No progress reporting, never cancelled.
    pub fn none() -> Control<'static> {
        Control { cancel: None, sink: None, lo: 0.0, hi: 1.0 }
    }

    /// Report to `sink` and stop when `cancel` becomes true (either optional).
    pub fn new(cancel: Option<&'a AtomicBool>, sink: Option<&'a dyn ProgressSink>) -> Self {
        Control { cancel, sink, lo: 0.0, hi: 1.0 }
    }

    /// A control whose 0..1 progress maps to `from..to` of this one.
    pub fn sub(&self, from: f64, to: f64) -> Control<'a> {
        let span = self.span();
        Control { cancel: self.cancel, sink: self.sink, lo: self.lo + span * from.clamp(0.0, 1.0), hi: self.lo + span * to.clamp(0.0, 1.0) }
    }

    fn span(&self) -> f64 {
        if self.hi > self.lo {
            self.hi - self.lo
        } else if self.hi == 0.0 && self.lo == 0.0 {
            1.0 // Default-constructed control.
        } else {
            0.0
        }
    }

    /// Report `fraction` (0..1 of this control's range) with a message.
    pub fn report(&self, fraction: f64, message: &str) {
        if let Some(sink) = self.sink {
            let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
            sink.progress(self.lo + self.span() * f, message);
        }
    }

    /// True once cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false)
    }

    /// `Err(cancelled())` once cancellation was requested.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(cancelled())
        } else {
            Ok(())
        }
    }
}

/// Frames per chunk for a source of `size`: ~2× worker threads, memory-capped.
pub fn chunk_len(size: (u32, u32)) -> usize {
    let threads = rayon::current_num_threads().max(1);
    let wanted = (threads * 2).max(2);
    let frame_bytes = (size.0 as u64 * size.1 as u64 * 4).max(1);
    let cap = (MAX_IN_FLIGHT_BYTES / 2 / frame_bytes).max(1) as usize;
    wanted.min(cap).max(1)
}

/// Render every frame of `source`, run `prepare(index, image)` in parallel,
/// and hand the results to `sink(index, value)` strictly in frame order.
///
/// Reports `done / len` progress after each delivered frame, checks `ctl` for
/// cancellation before every frame, and stops at the first error. Returns the
/// number of frames delivered.
pub fn run<T, P, S>(source: &dyn FrameSource, ctl: &Control<'_>, prepare: P, mut sink: S) -> Result<u32>
where
    T: Send,
    P: Fn(u32, RgbaImage) -> Result<T> + Sync,
    S: FnMut(u32, T) -> Result<()> + Send,
{
    let len = source.len();
    let size = source.size();
    let chunk = chunk_len(size) as u32;
    let produce = |from: u32| -> Vec<Result<T>> {
        let to = from.saturating_add(chunk).min(len);
        use rayon::prelude::*;
        (from..to)
            .into_par_iter()
            .map(|i| {
                ctl.check()?;
                let img = source.render(i).map_err(|e| e.at(format!("frame {i}")))?;
                check_frame(&img, size, i)?;
                prepare(i, img)
            })
            .collect()
    };
    let mut delivered = 0u32;
    let mut consume = |batch: Vec<Result<T>>, first: u32| -> Result<()> {
        for (k, item) in batch.into_iter().enumerate() {
            ctl.check()?;
            let index = first + k as u32;
            sink(index, item?)?;
            delivered = index + 1;
            ctl.report(delivered as f64 / len as f64, &format!("frame {delivered}/{len}"));
        }
        Ok(())
    };
    let mut pending: Option<(u32, Vec<Result<T>>)> = None;
    let mut next = 0u32;
    while next < len {
        ctl.check()?;
        let from = next;
        next = from.saturating_add(chunk).min(len);
        let (rendered, consumed) = match pending.take() {
            Some((first, batch)) => rayon::join(|| produce(from), || consume(batch, first)),
            None => (produce(from), Ok(())),
        };
        consumed?;
        pending = Some((from, rendered));
    }
    if let Some((first, batch)) = pending {
        consume(batch, first)?;
    }
    Ok(delivered)
}

fn check_frame(img: &RgbaImage, size: (u32, u32), index: u32) -> Result<()> {
    if img.dimensions() == size {
        Ok(())
    } else {
        let (w, h) = img.dimensions();
        Err(KaerError::internal(format!("frame {index} is {w}×{h} but the source declares {}×{}", size.0, size.1)))
    }
}
