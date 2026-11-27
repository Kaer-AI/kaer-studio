//! `film audio_levels`: per-frame loudness of the film's mixed audio, so
//! agents can time lip-sync (mouth shapes where loudness rises) and beats.
//!
//! The mix follows the export: every clip at its start frame, from its
//! offset, for its duration, with its gain, summed. Levels are the RMS of the
//! mix per frame on a 60 dB scale (0 = silent, 1 = full scale). PCM and float
//! WAV are read here; other files go through ffmpeg (the one film export
//! uses) when it is installed.

use crate::args::Args;
use crate::engine::Ctx;
use crate::media::film;
use crate::output::ToolOutput;
use kaer_core::{KaerError, Result};
use serde_json::json;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

pub(super) const KEYS: &[&str] = &["action", "project", "scene", "from", "to"];
/// Most frames per call.
pub(super) const MAX_FRAMES: u32 = 2000;
/// Longest stretch per call (s); only matters below 6.67 fps.
const MAX_SECONDS: f64 = 300.0;
/// Rate the mix is evaluated at (Hz).
const RATE: u32 = 16_000;
/// dB below full scale that reads 0.
const RANGE_DB: f64 = 60.0;
/// WAV frames read per chunk.
const CHUNK: u64 = 1 << 16;

/// The timeline levels are measured on.
struct Span {
    fps: f64,
    /// Film time (s) of frame 0.
    base_s: f64,
    frames: u32,
    /// The shot (shot-local frames), or `None` for film frames.
    scene: Option<String>,
}

pub(super) fn audio_levels(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(KEYS)?;
    let project = ctx.project(args)?;
    let model = film::load(&project)?;
    let span = match args.nonempty("scene")? {
        Some(key) => {
            let id = ctx.engine.find_scene_id(&project, key).map_err(|e| e.at("scene"))?;
            let i = model.plan.shots.iter().position(|p| p.id == id).ok_or_else(|| {
                KaerError::invalid(format!("{id} is a still, not a shot of the film")).with_hint("pass a shot, or leave scene out for the whole film").at("scene")
            })?;
            let shot = &model.shots[i];
            Span { fps: shot.fps.max(1) as f64, base_s: model.plan.shots[i].start_s, frames: shot.duration, scene: Some(id) }
        }
        None => Span { fps: model.fps, base_s: 0.0, frames: model.plan.total_frames, scene: None },
    };
    if span.frames == 0 {
        return Err(KaerError::not_found("the film has no shots yet").with_hint("create shot scenes: scene {\"action\":\"create\",\"kind\":\"shot\",\"duration\":72}"));
    }
    if model.film.audio.is_empty() {
        return Err(KaerError::not_found("the film has no audio")
            .with_hint("add a clip first: film {\"action\":\"audio_add\",\"path\":\"/abs/voice.wav\",\"start\":0}")
            .at("action"));
    }
    let from = args.u32("from")?.unwrap_or(0);
    if from >= span.frames {
        return Err(KaerError::invalid(format!("from ({from}) is past the last frame ({})", span.frames - 1)).with_hint(format!("pass 0–{}", span.frames - 1)).at("from"));
    }
    let to = args.u32("to")?.unwrap_or(span.frames).min(span.frames);
    if to <= from {
        return Err(KaerError::invalid(format!("to ({to}) must be after from ({from})")).with_hint("to is the frame where measuring stops (exclusive)").at("to"));
    }
    let cap = MAX_FRAMES.min(((MAX_SECONDS * span.fps).floor() as u32).max(1));
    let end = to.min(from.saturating_add(cap));

    // The mix over [t0, t1) of film time, at RATE.
    let t0 = span.base_s + from as f64 / span.fps;
    let t1 = span.base_s + end as f64 / span.fps;
    let mut mix = vec![0f32; ((t1 - t0) * RATE as f64).ceil() as usize];
    let ffmpeg = kaer_export::ffmpeg::locate(ctx.engine.settings().rendering.ffmpeg_path.as_deref());
    let mut warnings = Vec::new();
    let mut heard = 0usize;
    for clip in &model.film.audio {
        let Some(path) = project.store.assets().path_of(&clip.asset) else {
            warnings.push(format!("audio {} ({}) is missing its file and was left out", clip.id, clip.name));
            continue;
        };
        let start = clip.start as f64 / model.fps;
        let a = t0.max(start);
        let b = clip.duration_ms.map_or(t1, |d| t1.min(start + d as f64 / 1000.0));
        if b <= a {
            continue;
        }
        let source_from = clip.offset_ms as f64 / 1000.0 + (a - start);
        let samples = decode(&path, source_from, b - a, ffmpeg.as_deref()).map_err(|mut e| {
            e.message = format!("audio {} \"{}\": {}", clip.id, clip.name, e.message);
            if e.at.is_none() {
                e.at(clip.id.as_str())
            } else {
                e
            }
        })?;
        let gain = if clip.gain_db.is_finite() { 10f64.powf(clip.gain_db / 20.0) as f32 } else { 1.0 };
        let j0 = ((a - t0) * RATE as f64).round() as usize;
        for (m, v) in mix.iter_mut().skip(j0).zip(&samples) {
            *m += v * gain;
        }
        heard += 1;
    }

    let levels: Vec<f64> = (0..end - from)
        .map(|k| {
            let i = ((k as f64 / span.fps) * RATE as f64).round() as usize;
            let j = (((k + 1) as f64 / span.fps) * RATE as f64).round() as usize;
            let w = &mix[i.min(mix.len())..j.min(mix.len())];
            let mean = if w.is_empty() { 0.0 } else { w.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / w.len() as f64 };
            (level(mean.sqrt()) * 100.0).round() / 100.0
        })
        .collect();

    let what = match &span.scene {
        Some(id) => format!("{id} f{from}–{} @{}fps (film {:.2}–{:.2}s)", end - 1, kaer_core::geom::fmt_num(span.fps), t0, t1),
        None => format!("film f{from}–{} @{}fps", end - 1, kaer_core::geom::fmt_num(span.fps)),
    };
    let clips = model.film.audio.len();
    let mut lines = vec![format!(
        "audio levels · {what} · {heard} of {clips} clip{} heard · 00–99 = RMS loudness (60 dB range), one line per second",
        if clips == 1 { "" } else { "s" }
    )];
    lines.extend(second_lines(&levels, from, span.fps));
    if let Some((k, peak)) = levels.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) {
        lines.push(format!("peak {} at f{}", two_digits(*peak), from as usize + k));
    }
    let next = (end < to).then_some(end);
    if let Some(n) = next {
        // The exact call for the next page (same project, shot and end).
        let mut call = serde_json::Map::new();
        call.insert("action".into(), json!("audio_levels"));
        if args.has("project") {
            call.insert("project".into(), json!(project.slug));
        }
        if let Some(id) = &span.scene {
            call.insert("scene".into(), json!(id));
        }
        call.insert("from".into(), json!(n));
        if args.has("to") {
            call.insert("to".into(), json!(to));
        }
        lines.push(format!("{} more: film {}", to - end, serde_json::Value::Object(call)));
    }
    let data = json!({"fps": span.fps, "from": from, "to": end, "scene": span.scene, "levels": levels, "next": next});
    Ok(ToolOutput::json(lines.join("\n"), data).with_warnings(&warnings))
}

/// 0..1 on a [`RANGE_DB`] scale: 0 at −60 dBFS or quieter, 1 at full scale.
fn level(rms: f64) -> f64 {
    if rms <= 0.0 || !rms.is_finite() {
        return 0.0;
    }
    (1.0 + 20.0 * rms.log10() / RANGE_DB).clamp(0.0, 1.0)
}

fn two_digits(level: f64) -> String {
    format!("{:02}", (level * 100.0).round().clamp(0.0, 99.0) as u32)
}

/// `0:02 f48 85 85 …`: the levels of `from..` grouped by the second they start in.
fn second_lines(levels: &[f64], from: u32, fps: f64) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current: Option<u64> = None;
    for (k, l) in levels.iter().enumerate() {
        let frame = from as usize + k;
        let second = (frame as f64 / fps + 1e-9).floor() as u64;
        if current != Some(second) {
            current = Some(second);
            out.push(format!("{}:{:02} f{frame}", second / 60, second % 60));
        }
        if let Some(line) = out.last_mut() {
            line.push(' ');
            line.push_str(&two_digits(*l));
        }
    }
    out
}

// ───────────────────────────── decoding ─────────────────────────────

/// `len` seconds of `path` from `from` seconds of it, mono at [`RATE`]
/// (shorter when the file ends first).
fn decode(path: &Path, from: f64, len: f64, ffmpeg: Option<&Path>) -> Result<Vec<f32>> {
    if let Some(mut wav) = Wav::open(path)? {
        return wav.mono(from, len);
    }
    let Some(ffmpeg) = ffmpeg else {
        return Err(KaerError::unsupported("only WAV audio can be measured without ffmpeg, which was not found")
            .with_hint(format!("use a PCM WAV file, or {}", kaer_export::ffmpeg::INSTALL_HINT)));
    };
    with_ffmpeg(ffmpeg, path, from, len)
}

fn with_ffmpeg(ffmpeg: &Path, path: &Path, from: f64, len: f64) -> Result<Vec<f32>> {
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-ss", &format!("{from:.4}"), "-t", &format!("{len:.4}"), "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "f32le", "pipe:1"])
        .output()
        .map_err(|e| KaerError::unsupported(format!("could not run ffmpeg at {}: {e}", ffmpeg.display())).with_hint(kaer_export::ffmpeg::INSTALL_HINT))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("no details");
        return Err(KaerError::invalid(format!("ffmpeg could not read the audio: {}", crate::args::truncate_chars(last, 200)))
            .with_hint("re-import the clip as WAV, MP3, OGG, M4A or FLAC"));
    }
    Ok(out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sample {
    U8,
    I16,
    I24,
    I32,
    F32,
    F64,
}

impl Sample {
    fn of(format: u16, bits: u16) -> Option<Sample> {
        match (format, bits) {
            (1, 8) => Some(Sample::U8),
            (1, 16) => Some(Sample::I16),
            (1, 24) => Some(Sample::I24),
            (1, 32) => Some(Sample::I32),
            (3, 32) => Some(Sample::F32),
            (3, 64) => Some(Sample::F64),
            _ => None,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Sample::U8 => 1,
            Sample::I16 => 2,
            Sample::I24 => 3,
            Sample::I32 | Sample::F32 => 4,
            Sample::F64 => 8,
        }
    }

    /// One sample as −1..1.
    fn read(self, b: &[u8]) -> f32 {
        match self {
            Sample::U8 => (b[0] as f32 - 128.0) / 128.0,
            Sample::I16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
            Sample::I24 => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            Sample::I32 => (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2_147_483_648.0) as f32,
            Sample::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Sample::F64 => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
        }
    }
}

/// A PCM or float WAV file, read in chunks.
struct Wav {
    file: File,
    /// Byte offset of the sample data.
    data: u64,
    /// Sample frames in the data.
    frames: u64,
    channels: usize,
    rate: u32,
    sample: Sample,
}

fn read_err(path: &Path, e: std::io::Error) -> KaerError {
    KaerError::internal(format!("could not read {}: {e}", path.display())).with_hint("the asset file may be damaged; import the audio again")
}

impl Wav {
    /// `None` when `path` is not a RIFF/WAVE file with integer or float
    /// samples (those go through ffmpeg).
    fn open(path: &Path) -> Result<Option<Wav>> {
        let mut file = File::open(path).map_err(|e| read_err(path, e))?;
        let len = file.metadata().map_err(|e| read_err(path, e))?.len();
        let mut head = [0u8; 12];
        if file.read_exact(&mut head).is_err() || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
            return Ok(None);
        }
        let mut fmt: Option<(usize, u32, Sample)> = None;
        let mut pos = 12u64;
        while pos + 8 <= len {
            let mut h = [0u8; 8];
            file.seek(SeekFrom::Start(pos)).and_then(|_| file.read_exact(&mut h)).map_err(|e| read_err(path, e))?;
            let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
            let body = pos + 8;
            if &h[0..4] == b"fmt " {
                let mut f = vec![0u8; size.min(40) as usize];
                file.read_exact(&mut f).map_err(|e| read_err(path, e))?;
                fmt = parse_fmt(&f);
                if fmt.is_none() {
                    return Ok(None);
                }
            } else if &h[0..4] == b"data" {
                let Some((channels, rate, sample)) = fmt else { return Ok(None) };
                // Streams sometimes write 0 or 0xFFFFFFFF: use what is there.
                let avail = len - body;
                let size = if size == 0 || size > avail { avail } else { size };
                let frames = size / (channels * sample.bytes()) as u64;
                return Ok(Some(Wav { file, data: body, frames, channels, rate, sample }));
            }
            pos = body + size + (size & 1);
        }
        Ok(None)
    }

    /// `len` seconds from `from` seconds, mixed down to mono and sampled at [`RATE`].
    fn mono(&mut self, from: f64, len: f64) -> Result<Vec<f32>> {
        let block = self.channels * self.sample.bytes();
        let count = (len * RATE as f64).round().max(0.0) as usize;
        let mut out = Vec::with_capacity(count.min(1 << 24));
        let mut raw: Vec<u8> = Vec::new();
        let mut buf: Vec<f32> = Vec::new();
        let mut buf_start = 0u64;
        for j in 0..count {
            let i = ((from + j as f64 / RATE as f64) * self.rate as f64).floor().max(0.0) as u64;
            if i >= self.frames {
                break;
            }
            if i < buf_start || i >= buf_start + buf.len() as u64 {
                let n = CHUNK.min(self.frames - i) as usize;
                raw.resize(n * block, 0);
                self.file
                    .seek(SeekFrom::Start(self.data + i * block as u64))
                    .and_then(|_| self.file.read_exact(&mut raw))
                    .map_err(|e| KaerError::internal(format!("could not read the WAV data: {e}")).with_hint("the asset file may be damaged; import the audio again"))?;
                let (sample, bytes, channels) = (self.sample, self.sample.bytes(), self.channels);
                buf = raw.chunks_exact(block).map(|fr| fr.chunks_exact(bytes).map(|b| sample.read(b)).sum::<f32>() / channels as f32).collect();
                buf_start = i;
            }
            out.push(buf[(i - buf_start) as usize]);
        }
        Ok(out)
    }
}

/// `(channels, rate, sample)` from a `fmt ` chunk body, when supported.
fn parse_fmt(f: &[u8]) -> Option<(usize, u32, Sample)> {
    if f.len() < 16 {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([f[i], f[i + 1]]);
    let mut format = u16_at(0);
    let channels = u16_at(2) as usize;
    let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
    let block = u16_at(12) as usize;
    let bits = u16_at(14);
    if format == 0xFFFE {
        // WAVE_FORMAT_EXTENSIBLE: the real format leads the sub-format GUID.
        if f.len() < 26 {
            return None;
        }
        format = u16_at(24);
    }
    let sample = Sample::of(format, bits)?;
    (channels > 0 && rate > 0 && block == channels * sample.bytes()).then_some((channels, rate, sample))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV of `samples` (−1..1) in `sample` format, `channels` interleaved copies.
    fn wav(format: u16, bits: u16, channels: u16, rate: u32, samples: &[f64]) -> Vec<u8> {
        let bytes = bits as u32 / 8;
        let mut data = Vec::new();
        for s in samples {
            for _ in 0..channels {
                match (format, bits) {
                    (1, 8) => data.push(((s * 127.0) + 128.0).round() as u8),
                    (1, 16) => data.extend_from_slice(&((s * 32_767.0) as i16).to_le_bytes()),
                    (1, 24) => data.extend_from_slice(&((s * 8_388_607.0) as i32).to_le_bytes()[..3]),
                    (1, 32) => data.extend_from_slice(&((s * 2_147_483_647.0) as i32).to_le_bytes()),
                    (_, 32) => data.extend_from_slice(&(*s as f32).to_le_bytes()),
                    _ => data.extend_from_slice(&s.to_le_bytes()),
                }
            }
        }
        let block = channels as u32 * bytes;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(4 + 8 + 16 + 8 + 4 + 8 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&format.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * block).to_le_bytes());
        b.extend_from_slice(&(block as u16).to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        // An odd-sized chunk before the data is skipped (with its pad byte).
        b.extend_from_slice(b"LIST");
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(b"abc\0");
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        b
    }

    #[test]
    fn wav_formats_decode_to_mono() {
        let dir = tempfile::tempdir().unwrap();
        let samples = [0.0, 0.5, -0.5, 0.25];
        for (format, bits) in [(1, 8), (1, 16), (1, 24), (1, 32), (3, 32), (3, 64)] {
            let path = dir.path().join(format!("{format}-{bits}.wav"));
            std::fs::write(&path, wav(format, bits, 2, 4000, &samples)).unwrap();
            let mut w = Wav::open(&path).unwrap().unwrap_or_else(|| panic!("{format}/{bits} opens"));
            assert_eq!((w.channels, w.rate, w.frames), (2, 4000, 4));
            // 1 ms at 16 kHz = 16 points over 4 source samples (4 each).
            let m = w.mono(0.0, 0.001).unwrap();
            assert_eq!(m.len(), 4 * (RATE / 4000) as usize, "{format}/{bits}");
            for (k, want) in samples.iter().enumerate() {
                assert!((m[k * 4] as f64 - want).abs() < 0.01, "{format}/{bits}: {m:?}");
            }
            // From the middle, and past the end: shorter, not an error.
            assert_eq!(w.mono(0.0005, 1.0).unwrap().len(), 8);
        }
        let other = dir.path().join("x.mp3");
        std::fs::write(&other, b"ID3\x03not a wav").unwrap();
        assert!(Wav::open(&other).unwrap().is_none());
        let adpcm = dir.path().join("adpcm.wav");
        let mut bytes = wav(1, 16, 1, 8000, &samples);
        bytes[20] = 2; // MS ADPCM: left to ffmpeg
        std::fs::write(&adpcm, bytes).unwrap();
        assert!(Wav::open(&adpcm).unwrap().is_none());
    }

    #[test]
    fn levels_and_lines() {
        assert_eq!(level(0.0), 0.0);
        assert_eq!(level(1.0), 1.0);
        assert!((level(0.1) - 2.0 / 3.0).abs() < 1e-9, "−20 dBFS reads 0.67");
        assert_eq!(level(0.0005), 0.0, "below −60 dBFS is silent");
        assert_eq!(two_digits(1.0), "99");
        assert_eq!(two_digits(0.034), "03");
        let lines = second_lines(&[0.0, 0.5, 1.0, 0.25, 0.1], 1, 2.0);
        assert_eq!(lines, ["0:00 f1 00", "0:01 f2 50 99", "0:02 f4 25 10"]);
    }
}
