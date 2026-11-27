//! The film model: shot scenes in storyboard order, audio clips (project
//! `meta.film.audio`), subtitles (shot dialogue and/or explicit cues), and the
//! extras the core `Film` type has no field for (audio lanes, explicit cues,
//! the dialogue switch), kept in `meta.meta.film`.

use crate::projects::ProjectState;
use kaer_core::model::{AssetKind, Film, ProjectMeta, Scene, SceneKind};
use kaer_core::Result;
use kaer_export::{AudioInput, Cue, FilmPlan, ShotInfo};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// Key of the film extras inside `ProjectMeta.meta`.
pub(crate) const META_KEY: &str = "film";

/// An explicit subtitle on the film timeline (film frames, end exclusive).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct FrameCue {
    /// First film frame.
    pub start: u32,
    /// Film frame where it disappears (exclusive).
    pub end: u32,
    /// Text (`\n` for a second line).
    pub text: String,
}

/// Film settings beyond `kaer_core::Film`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct FilmExtra {
    /// Audio lane per clip id (UI rows; default 0).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lanes: BTreeMap<String, u32>,
    /// Explicit cues, in addition to (or instead of) shot dialogue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<FrameCue>,
    /// Use each shot's `dialogue` as cues.
    #[serde(default = "yes")]
    pub dialogue: bool,
}

fn yes() -> bool {
    true
}

impl Default for FilmExtra {
    fn default() -> Self {
        FilmExtra { lanes: BTreeMap::new(), cues: Vec::new(), dialogue: true }
    }
}

impl FilmExtra {
    /// The extras stored in `meta` (defaults when missing or unreadable).
    pub(crate) fn load(meta: &ProjectMeta) -> FilmExtra {
        meta.meta.get(META_KEY).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
    }

    /// Write the extras back into `meta`.
    pub(crate) fn store(&self, meta: &mut ProjectMeta) {
        if let Ok(v) = serde_json::to_value(self) {
            meta.meta.insert(META_KEY.to_string(), v);
        }
    }

    /// The lane of a clip.
    pub(crate) fn lane(&self, clip: &str) -> u32 {
        self.lanes.get(clip).copied().unwrap_or(0)
    }
}

/// Everything about the film at one moment.
pub(crate) struct FilmModel {
    /// Audio clips and the subtitle switch.
    pub film: Film,
    /// Lanes, explicit cues, dialogue switch.
    pub extra: FilmExtra,
    /// Shot scenes in storyboard order (plan order).
    pub shots: Vec<Arc<Scene>>,
    /// Timeline at the project fps; `cues` already merged (dialogue + explicit).
    pub plan: FilmPlan,
    /// Film frame rate (project fps).
    pub fps: f64,
    /// Film frame size (project size).
    pub size: (u32, u32),
}

/// Read the film of `project`.
pub(crate) fn load(project: &ProjectState) -> Result<FilmModel> {
    let meta = project.store.meta()?;
    let mut shots = Vec::new();
    for info in project.store.scenes()?.iter().filter(|s| s.kind == SceneKind::Shot) {
        shots.push(project.scene(&info.id)?);
    }
    let fps = meta.settings.fps.max(1) as f64;
    let infos: Vec<ShotInfo> = shots.iter().map(|s| ShotInfo::from_scene(s)).collect();
    let mut plan = kaer_export::plan(&infos, fps)?;
    let extra = FilmExtra::load(&meta);
    plan.cues = merge_cues(&plan.cues, &extra, fps);
    let size = (meta.settings.width.max(1), meta.settings.height.max(1));
    let film = meta.film;
    Ok(FilmModel { film, extra, shots, plan, fps, size })
}

/// Dialogue cues (when enabled) plus explicit cues, in time order.
pub(crate) fn merge_cues(dialogue: &[Cue], extra: &FilmExtra, fps: f64) -> Vec<Cue> {
    let mut out: Vec<Cue> = if extra.dialogue { dialogue.to_vec() } else { Vec::new() };
    for c in &extra.cues {
        let text = c.text.trim();
        if c.end > c.start && !text.is_empty() {
            out.push(Cue { start: c.start as f64 / fps, end: c.end as f64 / fps, text: text.to_string() });
        }
    }
    out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Resolve audio clips to files on disk. Missing assets become warnings.
pub(crate) fn audio_inputs(project: &ProjectState, film: &Film, fps: f64) -> (Vec<AudioInput>, Vec<String>) {
    let mut inputs = Vec::new();
    let mut warnings = Vec::new();
    for clip in &film.audio {
        match project.store.assets().path_of(&clip.asset) {
            Some(path) => inputs.push(AudioInput::from_clip(clip, path, fps)),
            None => warnings.push(format!("audio {} ({}) is missing its file and was left out", clip.id, clip.name)),
        }
    }
    (inputs, warnings)
}

/// True for asset kinds that can play on the film's audio track.
pub(crate) fn is_audio_kind(kind: AssetKind) -> bool {
    matches!(kind, AssetKind::Audio | AssetKind::Video)
}

/// WebVTT text for `cues`.
pub(crate) fn format_vtt(cues: &[Cue]) -> String {
    let mut s = String::from("WEBVTT\n\n");
    for (i, c) in cues.iter().enumerate() {
        s.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, vtt_time(c.start), vtt_time(c.end), c.text.trim()));
    }
    s
}

/// `HH:MM:SS.mmm`.
fn vtt_time(seconds: f64) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Write `cues` as WebVTT to `path`; returns the bytes written.
pub(crate) fn write_vtt(path: &Path, cues: &[Cue]) -> Result<u64> {
    kaer_export::output::write_atomic(path, format_vtt(cues).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vtt_and_merged_cues() {
        let cues = vec![Cue { start: 0.5, end: 2.25, text: "Wait!".into() }];
        assert_eq!(format_vtt(&cues), "WEBVTT\n\n1\n00:00:00.500 --> 00:00:02.250\nWait!\n\n");
        let extra = FilmExtra { cues: vec![FrameCue { start: 0, end: 12, text: "Title".into() }], ..FilmExtra::default() };
        let merged = merge_cues(&cues, &extra, 24.0);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].text, "Title");
        let off = FilmExtra { dialogue: false, ..extra };
        assert_eq!(merge_cues(&cues, &off, 24.0).len(), 1);
        assert_eq!(vtt_time(3725.004), "01:02:05.004");
    }
}
