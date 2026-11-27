//! # kaer-export
//!
//! Frame pipelines and encoders for Kaer Studio: PNG/JPEG/WebP stills,
//! numbered frame folders, sprite sheets, GIF, APNG, and MP4/WebM through an
//! ffmpeg subprocess; film assembly (shots, burned subtitles, SRT sidecars,
//! audio mix); and the background [`JobManager`] the `export`/`job` tools use.
//!
//! The engine implements [`FrameSource`] per scene and combines sources with
//! [`Concat`], [`Retime`], [`Range`] and [`Overlay`]. Every long export takes a
//! [`Control`] (progress + cooperative cancel), usually from [`JobCtx::control`].

pub mod animated;
pub mod ffmpeg;
pub mod film;
pub mod frames;
pub mod jobs;
pub mod output;
pub mod overlay;
pub mod pipeline;
pub mod source;
pub mod still;
pub mod video;

pub use animated::{apng_delays, export_apng, export_gif, gif_delays, ApngOptions, GifOptions, MAX_GIF_FPS};
pub use film::{dialogue_cues, export_film, format_srt, plan, write_srt, FilmInputs, FilmOptions, FilmPicture, FilmPlan, PlannedShot, ShotInfo};
pub use frames::{export_frames, export_sprite_sheet, sprite_layout, FramesOptions, SpriteLayout, SpriteOptions, SpriteSheetMeta};
pub use image::RgbaImage;
pub use jobs::{JobCtx, JobEvent, JobInfo, JobManager, JobStatus};
pub use output::{reserve_path, safe_stem, unique_path, JobResult};
pub use overlay::{Cue, Overlay, SvgRaster};
pub use pipeline::{cancelled, is_cancelled, Control, ProgressSink};
pub use source::{retimed_len, Concat, FnSource, FrameSource, Range, Retime};
pub use still::{encode_still, write_still, StillFormat};
pub use video::{export_video, AudioInput, VideoFormat, VideoOptions};
