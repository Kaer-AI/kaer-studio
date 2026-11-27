//! Film assembly: timeline planning, subtitles from dialogue, SRT sidecars,
//! the film's picture ([`FilmPicture`]: shots concatenated, subtitles burned)
//! and the film export (that picture plus the audio mix).

use crate::animated::{export_gif, GifOptions};
use crate::output::{remove_if_empty_placeholder, unique_path, write_atomic, JobResult};
use crate::overlay::{Cue, Overlay, SvgRaster};
use crate::pipeline::Control;
use crate::source::{duration_of, fit_within, retimed_len, Concat, FrameSource};
use crate::video::{export_video, AudioInput, VideoFormat, VideoOptions};
use image::RgbaImage;
use kaer_core::{KaerError, Result, Scene, SceneKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Comfortable reading speed in characters per second.
pub const READING_CPS: f64 = 15.0;
/// Shortest time a subtitle should stay up (s), when the shot allows.
pub const MIN_CUE_S: f64 = 1.0;
/// Longest time one subtitle stays up (s).
pub const MAX_CUE_S: f64 = 7.0;
/// Characters per subtitle line before wrapping.
pub const MAX_LINE_CHARS: usize = 42;

/// What planning needs to know about one shot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotInfo {
    /// Scene id.
    pub id: String,
    /// Length in the shot's own frames.
    pub frames: u32,
    /// The shot's frame rate.
    pub fps: f64,
    /// Dialogue text ("NAME: line" per line).
    #[serde(default)]
    pub dialogue: String,
}

impl ShotInfo {
    /// From a scene (its id, duration, fps and `shot.dialogue`).
    pub fn from_scene(scene: &Scene) -> Self {
        ShotInfo { id: scene.id.clone(), frames: scene.duration, fps: scene.fps.max(1) as f64, dialogue: scene.shot.dialogue.clone() }
    }
}

/// Only the `shot` scenes of `scenes`, sorted by storyboard order (stable).
pub fn film_shots(scenes: &[Scene]) -> Vec<&Scene> {
    let mut shots: Vec<&Scene> = scenes.iter().filter(|s| s.kind == SceneKind::Shot).collect();
    shots.sort_by_key(|s| s.order);
    shots
}

/// One shot on the film timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedShot {
    /// Scene id.
    pub id: String,
    /// First film frame.
    pub start_frame: u32,
    /// Length in film frames.
    pub frames: u32,
    /// Start time (s).
    pub start_s: f64,
    /// Length (s).
    pub duration_s: f64,
}

/// The film timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilmPlan {
    /// Film frame rate.
    pub fps: f64,
    /// Shots in order.
    pub shots: Vec<PlannedShot>,
    /// Total length in film frames.
    pub total_frames: u32,
    /// Total length (s).
    pub duration_s: f64,
    /// Subtitle cues from every shot's dialogue, in time order.
    pub cues: Vec<Cue>,
}

/// Lay `shots` end to end at `fps` (each shot keeps its duration; see
/// [`retimed_len`]) and derive subtitle cues from their dialogue.
pub fn plan(shots: &[ShotInfo], fps: f64) -> Result<FilmPlan> {
    if !(fps.is_finite() && fps > 0.0 && fps <= 1000.0) {
        return Err(KaerError::invalid(format!("film fps must be in (0, 1000], got {fps}")).with_hint("use the project fps, e.g. 24"));
    }
    let mut out = Vec::with_capacity(shots.len());
    let mut cues = Vec::new();
    let mut start: u64 = 0;
    for (i, s) in shots.iter().enumerate() {
        let frames = retimed_len(s.frames, s.fps, fps);
        if s.frames > 0 && frames == 0 {
            return Err(KaerError::invalid(format!("shot {} has an invalid fps {}", s.id, s.fps)).at(format!("shots[{i}]")));
        }
        if start + frames as u64 > u32::MAX as u64 {
            return Err(KaerError::invalid("film is too long").with_hint("use fewer or shorter shots"));
        }
        let start_s = duration_of(start as u32, fps);
        let duration_s = duration_of(frames, fps);
        cues.extend(dialogue_cues(&s.dialogue, start_s, duration_s));
        out.push(PlannedShot { id: s.id.clone(), start_frame: start as u32, frames, start_s, duration_s });
        start += frames as u64;
    }
    let total_frames = start as u32;
    Ok(FilmPlan { fps, shots: out, total_frames, duration_s: duration_of(total_frames, fps), cues })
}

/// Strip a leading speaker label written in capitals (`"HANA: Wait!"` → `"Wait!"`).
pub fn strip_speaker(line: &str) -> &str {
    if let Some((name, rest)) = line.split_once(':') {
        let name = name.trim();
        let label_char = |c: char| !c.is_lowercase() && !matches!(c, '!' | '?' | ',' | ';' | '"' | '“' | '”');
        let is_label = !name.is_empty() && name.chars().count() <= 24 && name.chars().any(char::is_alphabetic) && name.chars().all(label_char);
        if is_label && !rest.trim().is_empty() {
            return rest.trim();
        }
    }
    line.trim()
}

/// Break `text` into subtitle chunks of at most two lines of about
/// `max_line` characters each (word boundaries; very long words are split).
pub fn split_cue_text(text: &str, max_line: usize) -> Vec<String> {
    let max_line = max_line.max(8);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let mut word = word.to_string();
        while word.chars().count() > max_line {
            let head: String = word.chars().take(max_line).collect();
            let tail: String = word.chars().skip(max_line).collect();
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            lines.push(head);
            word = tail;
        }
        let need = cur.chars().count() + usize::from(!cur.is_empty()) + word.chars().count();
        if !cur.is_empty() && need > max_line {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines.chunks(2).map(|pair| pair.join("\n")).collect()
}

/// Cues for one shot's dialogue placed inside `[start_s, start_s + duration_s)`.
///
/// Each spoken line (speaker label removed, long lines split into two-line
/// chunks) wants `chars / READING_CPS` seconds clamped to
/// [`MIN_CUE_S`, `MAX_CUE_S`]. Cues run back to back from the shot start; if
/// the shot is longer they are stretched (up to `MAX_CUE_S` each), if it is
/// shorter they are compressed so every cue stays inside the shot.
pub fn dialogue_cues(dialogue: &str, start_s: f64, duration_s: f64) -> Vec<Cue> {
    if duration_s <= 0.0 {
        return Vec::new();
    }
    let texts: Vec<String> = dialogue
        .lines()
        .map(strip_speaker)
        .filter(|l| !l.is_empty())
        .flat_map(|l| split_cue_text(l, MAX_LINE_CHARS))
        .collect();
    if texts.is_empty() {
        return Vec::new();
    }
    let wanted: Vec<f64> = texts.iter().map(|t| (t.chars().filter(|c| !c.is_whitespace()).count() as f64 / READING_CPS).clamp(MIN_CUE_S, MAX_CUE_S)).collect();
    let total: f64 = wanted.iter().sum();
    let scale = duration_s / total;
    let lens: Vec<f64> = if scale >= 1.0 { wanted.iter().map(|w| (w * scale).min(MAX_CUE_S.max(*w))).collect() } else { wanted.iter().map(|w| w * scale).collect() };
    let end_limit = start_s + duration_s;
    let mut t = start_s;
    let mut cues = Vec::with_capacity(texts.len());
    for (text, len) in texts.into_iter().zip(lens) {
        let end = (t + len).min(end_limit);
        if end > t {
            cues.push(Cue { start: t, end, text });
        }
        t = end;
    }
    cues
}

/// `HH:MM:SS,mmm` for SRT.
pub fn srt_time(seconds: f64) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60, ms % 1000)
}

/// SubRip text for `cues` (numbered from 1, blank line between entries).
pub fn format_srt(cues: &[Cue]) -> String {
    let mut s = String::new();
    for (i, c) in cues.iter().enumerate() {
        s.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, srt_time(c.start), srt_time(c.end), c.text.trim()));
    }
    s
}

/// Write `cues` as an `.srt` file. Returns bytes written.
pub fn write_srt(path: &Path, cues: &[Cue]) -> Result<u64> {
    write_atomic(path, format_srt(cues).as_bytes())
}

/// Film export settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilmOptions {
    /// Output width in px.
    pub width: u32,
    /// Output height in px.
    pub height: u32,
    /// Container/codec when ffmpeg is available.
    pub format: VideoFormat,
    /// Constant quality override.
    pub crf: Option<u8>,
    /// ffmpeg executable; `None` = export a GIF instead.
    pub ffmpeg: Option<PathBuf>,
    /// Burn cues into the picture (the film's `subtitles` flag).
    pub burn_subtitles: bool,
    /// Also write `<stem>.srt` next to the output when there are cues.
    pub srt_sidecar: bool,
    /// GIF fallback: longest edge in px.
    pub gif_max_size: u32,
    /// GIF fallback: frame rate.
    pub gif_fps: f64,
}

impl Default for FilmOptions {
    fn default() -> Self {
        FilmOptions {
            width: 1920,
            height: 1080,
            format: VideoFormat::Mp4,
            crf: None,
            ffmpeg: None,
            burn_subtitles: false,
            srt_sidecar: true,
            gif_max_size: 640,
            gif_fps: 12.0,
        }
    }
}

/// The film's picture: one source per planned shot played end to end at the
/// plan's frame rate, scaled to fit and letterboxed on black, with the plan's
/// cues burned in when asked. [`export_film`] encodes frames from this, so a
/// frame shown from it is the frame the export writes at that size.
pub struct FilmPicture {
    film: Arc<Concat>,
    overlay: Option<Overlay<Arc<Concat>>>,
}

impl FilmPicture {
    /// `shots` (one per `plan.shots`, any size/fps) at `size`. With `burn`
    /// and cues in the plan, subtitles are drawn with `raster` (required then).
    pub fn new(shots: Vec<Arc<dyn FrameSource>>, plan: &FilmPlan, size: (u32, u32), burn: bool, raster: Option<Arc<dyn SvgRaster>>) -> Result<Self> {
        if shots.len() != plan.shots.len() {
            return Err(KaerError::invalid(format!("film plan has {} shots but {} sources were given", plan.shots.len(), shots.len())));
        }
        let film = Arc::new(Concat::new(shots, size, plan.fps)?);
        if film.len() != plan.total_frames {
            return Err(KaerError::internal(format!("shots add up to {} frames but the plan says {}", film.len(), plan.total_frames)));
        }
        let overlay = match (burn && !plan.cues.is_empty(), raster) {
            (false, _) => None,
            (true, Some(r)) => Some(Overlay::new(film.clone(), plan.cues.clone(), r)),
            (true, None) => return Err(KaerError::internal("burned subtitles need a text rasteriser")),
        };
        Ok(FilmPicture { film, overlay })
    }

    /// `(shot index in the plan, the shot's own frame)` at film frame `index`.
    pub fn shot_frame(&self, index: u32) -> Option<(usize, u32)> {
        self.film.source_frame(index)
    }

    /// The subtitle burned into film frame `index`, if any.
    pub fn subtitle_at(&self, index: u32) -> Option<&str> {
        let o = self.overlay.as_ref()?;
        o.cue_at(index as f64 / self.film.fps()).map(|i| o.cues()[i].text.as_str())
    }
}

impl FrameSource for FilmPicture {
    fn len(&self) -> u32 {
        self.film.len()
    }
    fn fps(&self) -> f64 {
        self.film.fps()
    }
    fn size(&self) -> (u32, u32) {
        self.film.size()
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        match &self.overlay {
            Some(o) => o.render(index),
            None => self.film.render(index),
        }
    }
}

/// Everything the film export needs from the engine.
pub struct FilmInputs {
    /// One frame source per planned shot, in plan order (any size/fps).
    pub shots: Vec<Arc<dyn FrameSource>>,
    /// The timeline from [`plan`].
    pub plan: FilmPlan,
    /// Audio clips (already resolved to files).
    pub audio: Vec<AudioInput>,
    /// Text rasteriser for burned subtitles (the shared `Renderer`); required
    /// when `burn_subtitles` is set and there are cues.
    pub subtitle_raster: Option<Arc<dyn SvgRaster>>,
}

/// Export the film to `out` (`.mp4`/`.webm`). Without ffmpeg it writes a GIF
/// next to it instead (`out` with a `.gif` extension, made unique) and says so
/// in `warnings`. An `.srt` sidecar is written when enabled and cues exist.
pub fn export_film(inputs: FilmInputs, out: &Path, opts: &FilmOptions, ctl: &Control<'_>) -> Result<JobResult> {
    let FilmInputs { shots, plan, audio, subtitle_raster } = inputs;
    if shots.len() != plan.shots.len() {
        return Err(KaerError::invalid(format!("film plan has {} shots but {} sources were given", plan.shots.len(), shots.len())));
    }
    if plan.total_frames == 0 {
        return Err(KaerError::invalid("the film has no frames").with_hint("create shot scenes (scene create kind:\"shot\") with a duration"));
    }
    let (fps, size, gif) = match &opts.ffmpeg {
        Some(_) => (plan.fps, (opts.width, opts.height), false),
        None => (opts.gif_fps.clamp(1.0, 50.0), fit_within((opts.width, opts.height), opts.gif_max_size.max(16)), true),
    };
    let source = FilmPicture::new(shots, &plan, size, opts.burn_subtitles, subtitle_raster)?;
    let mut result = if gif {
        let gif_path = unique_path(out.parent().unwrap_or(Path::new(".")), &stem_of(out), "gif");
        remove_if_empty_placeholder(out);
        let retimed = crate::source::Retime::new(&source, fps)?;
        let mut r = export_gif(&retimed, &gif_path, &GifOptions::default(), ctl)?;
        r.warnings.push(format!("ffmpeg was not found, so the film was exported as a GIF ({}×{} @ {} fps). {}", size.0, size.1, fps, crate::ffmpeg::INSTALL_HINT));
        r
    } else {
        let vopts = VideoOptions { format: opts.format, crf: opts.crf, ffmpeg: opts.ffmpeg.clone().unwrap_or_default(), audio: audio.clone() };
        export_video(&source, out, &vopts, ctl)?
    };
    if gif && !audio.is_empty() {
        result.warnings.push("audio clips are not included in a GIF".into());
    }
    if opts.srt_sidecar && !plan.cues.is_empty() {
        let main = result.path.clone().unwrap_or_else(|| out.to_path_buf());
        let srt = main.with_extension("srt");
        result.bytes += write_srt(&srt, &plan.cues)?;
        result.paths.push(srt);
    }
    Ok(result)
}

fn stem_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "film".into())
}
