//! MP4 (H.264) and WebM (VP9) through an ffmpeg subprocess.
//!
//! Frames are streamed as raw RGBA to ffmpeg's stdin (padded to even
//! dimensions by ffmpeg), audio clips are extra inputs mixed with
//! `adelay`/`volume`/`amix`, and the output is trimmed to the video length.
//! ffmpeg writes to a hidden `.part` file that is renamed on success.

use crate::output::{JobResult, PartialFile};
use crate::pipeline::{run, Control};
use crate::source::FrameSource;
use kaer_core::{AudioClip, KaerError, Result};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

/// Video containers/codecs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoFormat {
    /// H.264 yuv420p in MP4 with `+faststart`, AAC audio.
    #[default]
    Mp4,
    /// VP9 in WebM, Opus audio.
    Webm,
}

impl VideoFormat {
    /// Parse `mp4` or `webm` (case-insensitive).
    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "mp4" => Ok(VideoFormat::Mp4),
            "webm" => Ok(VideoFormat::Webm),
            other => Err(KaerError::invalid(format!("unknown video format \"{other}\"")).with_hint("use mp4 or webm").at("format")),
        }
    }
    /// File extension.
    pub fn ext(self) -> &'static str {
        match self {
            VideoFormat::Mp4 => "mp4",
            VideoFormat::Webm => "webm",
        }
    }
    /// MIME type.
    pub fn mime(self) -> &'static str {
        match self {
            VideoFormat::Mp4 => "video/mp4",
            VideoFormat::Webm => "video/webm",
        }
    }
    /// Default constant-quality value (H.264 18, VP9 32).
    pub fn default_crf(self) -> u8 {
        match self {
            VideoFormat::Mp4 => 18,
            VideoFormat::Webm => 32,
        }
    }
}

/// An audio file placed on the video timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioInput {
    /// Audio file on disk.
    pub path: PathBuf,
    /// Where it starts on the video timeline (s).
    pub start_s: f64,
    /// Skip this much of the source (s).
    #[serde(default)]
    pub offset_s: f64,
    /// Play at most this long (s); `None` = to the end.
    #[serde(default)]
    pub duration_s: Option<f64>,
    /// Gain in dB (0 = unchanged).
    #[serde(default)]
    pub gain_db: f64,
}

impl AudioInput {
    /// From a film [`AudioClip`] whose asset file is `path`, on a timeline at `fps`.
    pub fn from_clip(clip: &AudioClip, path: PathBuf, fps: f64) -> Self {
        let start_s = if fps > 0.0 { clip.start as f64 / fps } else { 0.0 };
        AudioInput {
            path,
            start_s,
            offset_s: clip.offset_ms as f64 / 1000.0,
            duration_s: clip.duration_ms.map(|d| d as f64 / 1000.0),
            gain_db: if clip.gain_db.is_finite() { clip.gain_db } else { 0.0 },
        }
    }
}

/// Video export options.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoOptions {
    /// Container/codec.
    pub format: VideoFormat,
    /// Constant quality override (lower = better). Default per format.
    pub crf: Option<u8>,
    /// ffmpeg executable (see [`crate::ffmpeg::locate`]).
    pub ffmpeg: PathBuf,
    /// Audio clips to mix in.
    pub audio: Vec<AudioInput>,
}

/// Format a frame rate for ffmpeg (`24`, `23.976024`).
fn fps_arg(fps: f64) -> String {
    if (fps - fps.round()).abs() < 1e-9 {
        format!("{}", fps.round() as u64)
    } else {
        format!("{fps:.6}")
    }
}

fn secs(v: f64) -> String {
    format!("{:.3}", v.max(0.0))
}

/// Audio filter graph mixing `audio` (inputs 1..) into `[aout]`, trimmed to
/// `duration_s`. Empty when there is no audio.
pub fn audio_filter(audio: &[AudioInput], duration_s: f64) -> String {
    if audio.is_empty() {
        return String::new();
    }
    let mut graph = String::new();
    let mut labels = String::new();
    for (k, a) in audio.iter().enumerate() {
        let delay_ms = (a.start_s.max(0.0) * 1000.0).round() as u64;
        let gain = if a.gain_db.is_finite() { a.gain_db } else { 0.0 };
        graph.push_str(&format!(
            "[{input}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,adelay={delay_ms}|{delay_ms},volume={gain:.3}dB[a{k}];",
            input = k + 1
        ));
        labels.push_str(&format!("[a{k}]"));
    }
    let trim = format!("atrim=0:{}", secs(duration_s));
    if audio.len() == 1 {
        graph.push_str(&format!("[a0]{trim}[aout]"));
    } else {
        graph.push_str(&format!("{labels}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,{trim}[aout]", audio.len()));
    }
    graph
}

/// Full ffmpeg argument list for encoding `size`@`fps` RGBA from stdin into
/// `out` (format forced, so `out` may have any extension).
pub fn ffmpeg_args(size: (u32, u32), fps: f64, frames: u32, opts: &VideoOptions, out: &Path) -> Vec<OsString> {
    let (w, h) = size;
    let duration_s = frames as f64 / fps;
    let mut a: Vec<OsString> = Vec::new();
    fn add(a: &mut Vec<OsString>, items: &[&str]) {
        a.extend(items.iter().map(OsString::from));
    }
    add(&mut a, &["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]);
    add(&mut a, &["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &fps_arg(fps), "-i", "pipe:0"]);
    for clip in &opts.audio {
        if clip.offset_s > 0.0 {
            add(&mut a, &["-ss", &secs(clip.offset_s)]);
        }
        if let Some(d) = clip.duration_s {
            add(&mut a, &["-t", &secs(d)]);
        }
        add(&mut a, &["-i"]);
        a.push(clip.path.clone().into_os_string());
    }
    let even_w = w + (w & 1);
    let even_h = h + (h & 1);
    let mut vf = String::new();
    if (even_w, even_h) != (w, h) {
        vf.push_str(&format!("pad={even_w}:{even_h}:0:0:color=black,"));
    }
    vf.push_str("format=yuv420p");
    let af = audio_filter(&opts.audio, duration_s);
    if af.is_empty() {
        add(&mut a, &["-vf", &vf, "-map", "0:v"]);
    } else {
        add(&mut a, &["-filter_complex", &format!("[0:v]{vf}[vout];{af}"), "-map", "[vout]", "-map", "[aout]"]);
    }
    let crf = opts.crf.unwrap_or(opts.format.default_crf()).to_string();
    match opts.format {
        VideoFormat::Mp4 => {
            add(&mut a, &["-c:v", "libx264", "-preset", "medium", "-crf", &crf, "-pix_fmt", "yuv420p"]);
            if !af.is_empty() {
                add(&mut a, &["-c:a", "aac", "-b:a", "192k"]);
            }
            add(&mut a, &["-movflags", "+faststart", "-f", "mp4"]);
        }
        VideoFormat::Webm => {
            add(&mut a, &["-c:v", "libvpx-vp9", "-crf", &crf, "-b:v", "0", "-pix_fmt", "yuv420p", "-row-mt", "1", "-deadline", "good", "-cpu-used", "2"]);
            if !af.is_empty() {
                add(&mut a, &["-c:a", "libopus", "-b:a", "160k"]);
            }
            add(&mut a, &["-f", "webm"]);
        }
    }
    add(&mut a, &["-t", &secs(duration_s)]);
    a.push(out.as_os_str().to_os_string());
    a
}

/// Keeps the last lines of ffmpeg's stderr.
struct StderrTail {
    handle: Option<JoinHandle<Vec<String>>>,
}

impl StderrTail {
    const KEEP: usize = 12;

    fn spawn(child: &mut Child) -> Self {
        let handle = child.stderr.take().map(|err| {
            std::thread::Builder::new()
                .name("kaer-ffmpeg-stderr".into())
                .spawn(move || {
                    let mut tail: VecDeque<String> = VecDeque::with_capacity(Self::KEEP);
                    for line in BufReader::new(err).lines() {
                        let Ok(line) = line else { break };
                        let line = line.trim().to_string();
                        if line.is_empty() {
                            continue;
                        }
                        if tail.len() == Self::KEEP {
                            tail.pop_front();
                        }
                        tail.push_back(line);
                    }
                    tail.into_iter().collect()
                })
                .ok()
        });
        StderrTail { handle: handle.flatten() }
    }

    fn collect(&mut self) -> Vec<String> {
        self.handle.take().and_then(|h| h.join().ok()).unwrap_or_default()
    }
}

/// Kills the child unless it was waited for.
struct ChildGuard {
    child: Option<Child>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn ffmpeg_failed(status: impl std::fmt::Display, tail: &[String]) -> KaerError {
    let detail = if tail.is_empty() { String::new() } else { format!(": {}", tail.join(" | ")) };
    let hint = if tail.iter().any(|l| l.contains("Unknown encoder") || l.contains("libx264") || l.contains("libvpx")) {
        "this ffmpeg build lacks the encoder; install a full ffmpeg build (with libx264 / libvpx-vp9) or export gif/apng"
    } else if tail.iter().any(|l| l.contains("No such file") || l.contains("Invalid data")) {
        "an audio clip could not be read; check the film's audio clips (film get) and remove or replace broken ones"
    } else {
        "check the ffmpeg message above; exporting gif or apng works without ffmpeg"
    };
    KaerError::io(format!("ffmpeg failed ({status}){detail}")).with_hint(hint)
}

/// Encode `source` to `path` with ffmpeg. Progress covers frame delivery
/// (0..0.97) then muxing; cancel kills ffmpeg and removes the partial file.
pub fn export_video(source: &dyn FrameSource, path: &Path, opts: &VideoOptions, ctl: &Control<'_>) -> Result<JobResult> {
    let n = source.len();
    if n == 0 {
        return Err(KaerError::invalid("nothing to export: the source has no frames").with_hint("give the shot a duration of at least 1 frame"));
    }
    let size = source.size();
    let fps = source.fps();
    for (i, a) in opts.audio.iter().enumerate() {
        if !a.path.is_file() {
            return Err(KaerError::not_found(format!("audio file {} does not exist", a.path.display()))
                .at(format!("audio[{i}]"))
                .with_hint("re-import the audio clip or remove it from the film"));
        }
    }
    let part = PartialFile::external(path)?;
    let tmp = part.temp_path().to_path_buf();
    let args = ffmpeg_args(size, fps, n, opts, &tmp);
    let child = Command::new(&opts.ffmpeg)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| KaerError::unsupported(format!("cannot start ffmpeg at {}: {e}", opts.ffmpeg.display())).with_hint(crate::ffmpeg::INSTALL_HINT))?;
    let mut guard = ChildGuard { child: Some(child) };
    let (stdin, mut tail) = match guard.child.as_mut() {
        Some(c) => (c.stdin.take(), StderrTail::spawn(c)),
        None => return Err(KaerError::internal("ffmpeg process vanished")),
    };
    let mut stdin: Option<ChildStdin> = stdin;
    let frames_ctl = ctl.sub(0.0, 0.97);
    let broken = AtomicBool::new(false);
    let fed = run(
        source,
        &frames_ctl,
        |_, img| Ok(img),
        |_, img| {
            let pipe = stdin.as_mut().ok_or_else(|| KaerError::internal("ffmpeg stdin closed"))?;
            pipe.write_all(img.as_raw()).map_err(|e| {
                broken.store(true, Ordering::Relaxed);
                KaerError::io(format!("writing frames to ffmpeg failed: {e}"))
            })
        },
    );
    drop(stdin.take()); // EOF → ffmpeg finishes.
    let fed = match fed {
        Ok(n) => n,
        Err(e) if broken.load(Ordering::Relaxed) => {
            // ffmpeg died: report its own message instead of the pipe error.
            let _ = e;
            let status = guard.child.take().map(|mut c| c.wait().map(|s| s.to_string()).unwrap_or_default()).unwrap_or_default();
            return Err(ffmpeg_failed(status, &tail.collect()));
        }
        Err(e) => return Err(e), // Guard kills ffmpeg; PartialFile removes the temp file.
    };
    ctl.report(0.97, "finishing video");
    let status = match guard.child.take() {
        Some(mut c) => c.wait().map_err(|e| KaerError::io(format!("waiting for ffmpeg failed: {e}")))?,
        None => return Err(KaerError::internal("ffmpeg process vanished")),
    };
    let lines = tail.collect();
    if !status.success() {
        return Err(ffmpeg_failed(status, &lines));
    }
    ctl.check()?;
    let bytes = part.commit_external()?;
    ctl.report(1.0, "done");
    Ok(JobResult {
        path: Some(path.to_path_buf()),
        paths: vec![path.to_path_buf()],
        bytes,
        mime: opts.format.mime().into(),
        width: size.0 + (size.0 & 1),
        height: size.1 + (size.1 & 1),
        frames: fed,
        duration_s: n as f64 / fps,
        warnings: Vec::new(),
    })
}
