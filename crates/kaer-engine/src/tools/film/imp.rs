//! `film`: the whole film — shots in storyboard order with their timing,
//! audio clips on lanes, and subtitles (shot dialogue and/or explicit cues).
//! Stored in the project meta (`film`); every change emits `project.changed`.
//! `audio_levels` (per-frame loudness of the mix) lives in [`levels`].

mod levels;

use crate::args::Args;
use crate::engine::Ctx;
use crate::media::film::{self, FilmExtra, FilmModel, FrameCue};
use crate::media::meta;
use crate::output::ToolOutput;
use crate::projects::ProjectState;
use kaer_core::geom::fmt_num;
use kaer_core::ids::random_id;
use kaer_core::model::{AssetMeta, AudioClip, ProjectMeta};
use kaer_core::{KaerError, Result};
use serde_json::{json, Map, Value};
use std::path::Path;

const KNOWN: &[&str] = &["get", "audio_add", "audio_update", "audio_remove", "subtitles", "audio_levels"];
const GET_KEYS: &[&str] = &["action", "project"];
const ADD_KEYS: &[&str] = &["action", "project", "path", "asset", "name", "start", "gain_db", "offset_ms", "duration_ms", "lane"];
const UPDATE_KEYS: &[&str] = &["action", "project", "id", "name", "start", "gain_db", "offset_ms", "duration_ms", "lane"];
const REMOVE_KEYS: &[&str] = &["action", "project", "id"];
const SUBTITLE_KEYS: &[&str] = &["action", "project", "enabled", "dialogue", "cues"];
/// Highest audio lane.
const MAX_LANE: u32 = 15;
/// Most explicit cues.
const MAX_CUES: usize = 1000;
/// Most planned cues listed by `get` (explicit plus dialogue).
const MAX_PLANNED: usize = 2000;

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("get")? {
        "get" | "plan" => {
            args.only(GET_KEYS)?;
            get(ctx, args)
        }
        "audio_add" => audio_add(ctx, args),
        "audio_update" => audio_update(ctx, args),
        "audio_remove" => audio_remove(ctx, args),
        "subtitles" => subtitles(ctx, args),
        "audio_levels" => levels::audio_levels(ctx, args),
        other => Err(crate::tools::bad_action(other, KNOWN)),
    }
}

// ───────────────────────────── get ─────────────────────────────

fn get(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let project = ctx.project(args)?;
    let model = film::load(&project)?;
    let plan = &model.plan;
    let lanes: std::collections::BTreeSet<u32> = model.film.audio.iter().map(|c| model.extra.lane(&c.id)).collect();
    let dialogue_cues = if model.extra.dialogue { plan.cues.len().saturating_sub(model.extra.cues.len()) } else { 0 };
    let mut lines = vec![format!(
        "film · {} shot{} · {}f @{}fps ({:.2}s) · audio {} clip{} ({} lane{}) · subtitles {} · {} cue{}",
        plan.shots.len(),
        plural(plan.shots.len()),
        plan.total_frames,
        fmt_num(model.fps),
        plan.duration_s,
        model.film.audio.len(),
        plural(model.film.audio.len()),
        lanes.len(),
        plural(lanes.len()),
        if model.film.subtitles { "on" } else { "off" },
        plan.cues.len(),
        plural(plan.cues.len()),
    )];
    let mut shots = Vec::with_capacity(plan.shots.len());
    for (i, (p, s)) in plan.shots.iter().zip(&model.shots).enumerate() {
        let mut line = format!("{}. {} \"{}\" f{}–{} · {:.2}s", i + 1, p.id, s.name, p.start_frame, (p.start_frame + p.frames).saturating_sub(1), p.duration_s);
        let dialogue_lines = s.shot.dialogue.lines().filter(|l| !l.trim().is_empty()).count();
        if dialogue_lines > 0 {
            line.push_str(&format!(" · {dialogue_lines} line{} of dialogue", plural(dialogue_lines)));
        }
        if s.fps as f64 != model.fps {
            line.push_str(&format!(" · own {}fps", s.fps));
        }
        lines.push(line);
        shots.push(json!({
            "id": p.id, "name": s.name, "start_frame": p.start_frame, "frames": p.frames,
            "start_s": round3(p.start_s), "duration_s": round3(p.duration_s), "fps": s.fps,
            "size": [s.width, s.height], "status": s.shot.status, "dialogue": s.shot.dialogue,
        }));
    }
    if plan.shots.is_empty() {
        lines.push("no shots yet: scene {\"action\":\"create\",\"kind\":\"shot\",\"duration\":72}".to_string());
    }
    let mut audio = Vec::with_capacity(model.film.audio.len());
    for clip in &model.film.audio {
        let asset = project.store.asset_meta(&clip.asset).ok().flatten();
        lines.push(clip_line(clip, model.extra.lane(&clip.id), asset.as_ref(), model.fps));
        audio.push(clip_json(clip, model.extra.lane(&clip.id), asset.as_ref(), model.fps));
    }
    let explicit: Vec<Value> = model.extra.cues.iter().map(|c| json!({"start": c.start, "end": c.end, "text": c.text})).collect();
    let planned = planned_cues(&model);
    let planned_more = planned.len().saturating_sub(MAX_PLANNED);
    let planned: Vec<Value> = planned.into_iter().take(MAX_PLANNED).collect();
    let mut subs = json!({"enabled": model.film.subtitles, "dialogue": model.extra.dialogue, "cues": plan.cues.len(), "dialogue_cues": dialogue_cues, "explicit": explicit, "planned": planned});
    if planned_more > 0 {
        subs["planned_more"] = json!(planned_more);
    }
    let data = json!({
        "fps": model.fps, "width": model.size.0, "height": model.size.1,
        "total_frames": plan.total_frames, "duration_s": round3(plan.duration_s),
        "shots": shots, "audio": audio, "lanes": lanes.len(),
        "subtitles": subs,
    });
    Ok(ToolOutput::json(lines.join("\n"), data))
}

/// Every cue the export shows, in time order (as `media::film::merge_cues`
/// orders them): each shot's dialogue spread over the shot (when dialogue is
/// on) and the explicit cues, as `{start, end (film frames, end exclusive),
/// text, source: "dialogue"|"explicit", shot}`; `shot` is the shot a cue
/// starts in (`null` past the end).
fn planned_cues(model: &FilmModel) -> Vec<Value> {
    let fps = model.fps;
    let frame = |s: f64| (s * fps).round().max(0.0) as u32;
    let mut out: Vec<(f64, Value)> = Vec::new();
    if model.extra.dialogue {
        for (p, s) in model.plan.shots.iter().zip(&model.shots) {
            for c in kaer_export::film::dialogue_cues(&s.shot.dialogue, p.start_s, p.duration_s) {
                let start = frame(c.start);
                let end = frame(c.end).max(start + 1);
                out.push((c.start, json!({"start": start, "end": end, "text": c.text, "source": "dialogue", "shot": p.id})));
            }
        }
    }
    for c in &model.extra.cues {
        let text = c.text.trim();
        if c.end <= c.start || text.is_empty() {
            continue;
        }
        let shot = model.plan.shots.iter().find(|p| c.start >= p.start_frame && c.start < p.start_frame + p.frames).map(|p| p.id.clone());
        out.push((c.start as f64 / fps, json!({"start": c.start, "end": c.end, "text": text, "source": "explicit", "shot": shot})));
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out.into_iter().map(|(_, v)| v).collect()
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// `- au_x "theme" · lane 0 · f0 (0.00s) · -6 dB · 12.3s`
fn clip_line(clip: &AudioClip, lane: u32, asset: Option<&AssetMeta>, fps: f64) -> String {
    let mut s = format!("- {} \"{}\" · lane {lane} · f{} ({:.2}s)", clip.id, clip.name, clip.start, clip.start as f64 / fps);
    if clip.gain_db != 0.0 {
        s.push_str(&format!(" · {} dB", fmt_num(clip.gain_db)));
    }
    if clip.offset_ms > 0 {
        s.push_str(&format!(" · from {:.2}s", clip.offset_ms as f64 / 1000.0));
    }
    match (clip.duration_ms, asset.and_then(|a| a.duration_ms)) {
        (Some(d), _) => s.push_str(&format!(" · plays {:.2}s", d as f64 / 1000.0)),
        (None, Some(d)) => s.push_str(&format!(" · {:.2}s", d.saturating_sub(clip.offset_ms as u64) as f64 / 1000.0)),
        (None, None) => {}
    }
    if asset.is_none() {
        s.push_str(" · missing asset");
    }
    s
}

/// `{id, name, asset, start, start_s, offset_ms, duration_ms?, gain_db, lane, mime?, source_ms?}`.
fn clip_json(clip: &AudioClip, lane: u32, asset: Option<&AssetMeta>, fps: f64) -> Value {
    json!({
        "id": clip.id, "name": clip.name, "asset": clip.asset, "start": clip.start, "start_s": round3(clip.start as f64 / fps),
        "offset_ms": clip.offset_ms, "duration_ms": clip.duration_ms, "gain_db": clip.gain_db, "lane": lane,
        "mime": asset.map(|a| a.mime.clone()), "source_ms": asset.and_then(|a| a.duration_ms),
    })
}

// ───────────────────────────── audio ─────────────────────────────

/// Optional clip fields from the arguments.
#[derive(Default)]
struct ClipArgs {
    name: Option<String>,
    start: Option<u32>,
    gain_db: Option<f64>,
    offset_ms: Option<u32>,
    duration_ms: Option<Option<u32>>,
    lane: Option<u32>,
}

fn clip_args(args: &Args) -> Result<ClipArgs> {
    let gain_db = args.f64("gain_db")?;
    if let Some(g) = gain_db {
        if !(-60.0..=24.0).contains(&g) {
            return Err(KaerError::invalid("gain_db must be -60 to +24").with_hint("-6 is about half as loud; 0 leaves it unchanged").at("gain_db"));
        }
    }
    let lane = args.u32("lane")?;
    if lane.is_some_and(|l| l > MAX_LANE) {
        return Err(KaerError::invalid(format!("lane must be 0–{MAX_LANE}")).at("lane"));
    }
    let duration_ms = match args.get("duration_ms") {
        None => None,
        Some(_) => match args.u32("duration_ms")? {
            Some(0) => Some(None),
            v => Some(v),
        },
    };
    Ok(ClipArgs {
        name: args.nonempty("name")?.map(str::to_string),
        start: args.u32("start")?,
        gain_db,
        offset_ms: args.u32("offset_ms")?,
        duration_ms,
        lane,
    })
}

fn audio_add(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(ADD_KEYS)?;
    let project = ctx.project(args)?;
    let a = clip_args(args)?;
    let asset = audio_asset(&project, args)?;
    let mut clip = AudioClip {
        id: random_id("au"),
        name: a.name.clone().unwrap_or_else(|| stem(&asset.name).unwrap_or_else(|| "audio".into())),
        asset: asset.hash.clone(),
        start: 0,
        offset_ms: 0,
        duration_ms: None,
        gain_db: 0.0,
    };
    apply_clip_args(&mut clip, &a);
    let lane = a.lane.unwrap_or(0);
    let fps = meta::update(ctx.engine, &project, |m| {
        m.film.audio.push(clip.clone());
        let mut extra = FilmExtra::load(m);
        extra.lanes.insert(clip.id.clone(), lane);
        extra.store(m);
        Ok(fps_of(m))
    })?;
    let text = format!("added audio {}", clip_line(&clip, lane, Some(&asset), fps).trim_start_matches("- "));
    Ok(ToolOutput::json(text, json!({"clip": clip_json(&clip, lane, Some(&asset), fps)})))
}

/// The asset an `audio_add` plays: `asset` (hash of an audio import) or `path` (imported now).
fn audio_asset(project: &ProjectState, args: &Args) -> Result<AssetMeta> {
    let asset = match (args.nonempty("asset")?, args.nonempty("path")?) {
        (Some(_), Some(_)) => return Err(KaerError::invalid("give asset or path, not both").at("path")),
        (None, None) => return Err(KaerError::invalid("missing \"path\" or \"asset\"").with_hint("pass path (an absolute audio file) or the hash of an imported audio asset").at("path")),
        (Some(hash), None) => {
            let hash = hash.to_ascii_lowercase();
            project.store.asset_meta(&hash)?.ok_or_else(|| {
                KaerError::not_found(format!("no asset {hash}")).with_hint("import the file first (library import) or pass path").at("asset")
            })?
        }
        (None, Some(p)) => {
            let path = Path::new(p);
            if !path.is_absolute() {
                return Err(KaerError::invalid(format!("path must be absolute, got \"{p}\"")).at("path"));
            }
            // The store checks the path (private folders are denied), then the
            // file's bytes and name; what is not audio is refused before it is
            // stored or recorded in the project.
            let meta = project
                .store
                .assets()
                .import_path_if(path, None, |p, file| if film::is_audio_kind(p.kind) { Ok(()) } else { Err(not_audio(file, &p.mime, "path")) })
                .map_err(|e| if e.at.is_some() { e } else { e.at("path") })?;
            project.store.record_asset(&meta).map_err(|e| e.at("path"))?
        }
    };
    if !film::is_audio_kind(asset.kind) {
        let at = if args.has("asset") { "asset" } else { "path" };
        return Err(not_audio(if asset.name.is_empty() { &asset.hash } else { &asset.name }, &asset.mime, at));
    }
    Ok(asset)
}

fn not_audio(name: &str, mime: &str, at: &str) -> KaerError {
    KaerError::invalid(format!("{name} is {mime}, not audio")).with_hint("use a WAV, MP3, OGG, M4A or FLAC file (a video's sound works too)").at(at)
}

fn stem(name: &str) -> Option<String> {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty())
}

fn fps_of(m: &ProjectMeta) -> f64 {
    m.settings.fps.max(1) as f64
}

fn apply_clip_args(clip: &mut AudioClip, a: &ClipArgs) {
    if let Some(n) = &a.name {
        clip.name = n.clone();
    }
    if let Some(s) = a.start {
        clip.start = s;
    }
    if let Some(g) = a.gain_db {
        clip.gain_db = g;
    }
    if let Some(o) = a.offset_ms {
        clip.offset_ms = o;
    }
    if let Some(d) = a.duration_ms {
        clip.duration_ms = d;
    }
}

/// The index of clip `id` (or a unique name) with a did-you-mean error.
fn find_clip(m: &ProjectMeta, id: &str) -> Result<usize> {
    if let Some(i) = m.film.audio.iter().position(|c| c.id == id) {
        return Ok(i);
    }
    let by_name: Vec<usize> = m.film.audio.iter().enumerate().filter(|(_, c)| c.name.eq_ignore_ascii_case(id)).map(|(i, _)| i).collect();
    if by_name.len() == 1 {
        return Ok(by_name[0]);
    }
    let ids: Vec<&str> = m.film.audio.iter().map(|c| c.id.as_str()).collect();
    let err = KaerError::not_found(format!("no audio clip \"{id}\"")).at("id");
    Err(match kaer_core::props::suggest(id, &ids) {
        Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
        None if ids.is_empty() => err.with_hint("the film has no audio; add some with film {\"action\":\"audio_add\",\"path\":\"…\"}"),
        None => err.with_hint(format!("clips: {}", ids.join(", "))),
    })
}

fn clip_id(args: &Args) -> Result<String> {
    Ok(args.nonempty("id")?.ok_or_else(|| crate::args::missing("id").with_hint("film {\"action\":\"get\"} lists clip ids"))?.to_string())
}

fn audio_update(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(UPDATE_KEYS)?;
    let project = ctx.project(args)?;
    let id = clip_id(args)?;
    let a = clip_args(args)?;
    let (clip, lane, fps) = meta::update(ctx.engine, &project, |m| {
        let i = find_clip(m, &id)?;
        apply_clip_args(&mut m.film.audio[i], &a);
        let clip = m.film.audio[i].clone();
        let mut extra = FilmExtra::load(m);
        if let Some(l) = a.lane {
            extra.lanes.insert(clip.id.clone(), l);
            extra.store(m);
        }
        Ok((clip.clone(), extra.lane(&clip.id), fps_of(m)))
    })?;
    let asset = project.store.asset_meta(&clip.asset).ok().flatten();
    let text = format!("updated audio {}", clip_line(&clip, lane, asset.as_ref(), fps).trim_start_matches("- "));
    Ok(ToolOutput::json(text, json!({"clip": clip_json(&clip, lane, asset.as_ref(), fps)})))
}

fn audio_remove(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(REMOVE_KEYS)?;
    let project = ctx.project(args)?;
    let id = clip_id(args)?;
    let (clip, left) = meta::update(ctx.engine, &project, |m| {
        let i = find_clip(m, &id)?;
        let clip = m.film.audio.remove(i);
        let mut extra = FilmExtra::load(m);
        if extra.lanes.remove(&clip.id).is_some() {
            extra.store(m);
        }
        Ok((clip, m.film.audio.len()))
    })?;
    Ok(ToolOutput::json(format!("removed audio {} \"{}\" · {left} clip{} left", clip.id, clip.name, plural(left)), json!({"removed": clip.id, "audio": left})))
}

// ───────────────────────────── subtitles ─────────────────────────────

fn subtitles(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(SUBTITLE_KEYS)?;
    let project = ctx.project(args)?;
    let enabled = args.bool("enabled")?;
    let dialogue = args.bool("dialogue")?;
    let cues = match args.array("cues")? {
        None => None,
        Some(list) => Some(parse_cues(list)?),
    };
    if enabled.is_none() && dialogue.is_none() && cues.is_none() {
        return Err(KaerError::invalid("nothing to change").with_hint("pass enabled (burn subtitles into the film), dialogue (use shot dialogue) and/or cues").at("enabled"));
    }
    meta::update(ctx.engine, &project, |m| {
        if let Some(e) = enabled {
            m.film.subtitles = e;
        }
        let mut extra = FilmExtra::load(m);
        if let Some(d) = dialogue {
            extra.dialogue = d;
        }
        if let Some(c) = &cues {
            extra.cues = c.clone();
        }
        extra.store(m);
        Ok(())
    })?;
    let model = film::load(&project)?;
    let explicit = model.extra.cues.len();
    let total = model.plan.cues.len();
    let mut text = format!(
        "subtitles {} · {total} cue{} ({} from dialogue{}, {explicit} explicit)",
        if model.film.subtitles { "on" } else { "off" },
        plural(total),
        total.saturating_sub(explicit),
        if model.extra.dialogue { "" } else { " — dialogue off" },
    );
    if !model.film.subtitles && total > 0 {
        text.push_str("\nsubtitles are still written as .srt/.vtt next to film exports");
    }
    let late = model.extra.cues.iter().filter(|c| c.start >= model.plan.total_frames).count();
    let mut out = ToolOutput::json(text, json!({"enabled": model.film.subtitles, "dialogue": model.extra.dialogue, "cues": total, "explicit": explicit}));
    if late > 0 && model.plan.total_frames > 0 {
        out = out.with_warnings(&[format!("{late} cue{} start after the film ends (frame {})", plural(late), model.plan.total_frames)]);
    }
    Ok(out)
}

/// `[{start, end, text}]` in film frames (end exclusive).
fn parse_cues(list: &[Value]) -> Result<Vec<FrameCue>> {
    if list.len() > MAX_CUES {
        return Err(KaerError::invalid(format!("at most {MAX_CUES} cues")).at("cues"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        let at = format!("cues[{i}]");
        let o: &Map<String, Value> = v.as_object().ok_or_else(|| KaerError::invalid("expected {start, end, text}").at(at.as_str()))?;
        if let Some(k) = o.keys().find(|k| !["start", "end", "text"].contains(&k.as_str())) {
            return Err(KaerError::invalid(format!("unknown field \"{k}\"")).with_hint("a cue is {\"start\": frame, \"end\": frame, \"text\": \"…\"}").at(format!("{at}.{k}")));
        }
        let frame = |k: &str| o.get(k).and_then(crate::args::as_u32).ok_or_else(|| KaerError::invalid("expected a film frame ≥ 0").at(format!("{at}.{k}")));
        let (start, end) = (frame("start")?, frame("end")?);
        if end <= start {
            return Err(KaerError::invalid(format!("end ({end}) must be after start ({start})")).at(format!("{at}.end")));
        }
        let text = o.get("text").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
        let text = text.ok_or_else(|| KaerError::invalid("missing \"text\"").at(format!("{at}.text")))?;
        out.push(FrameCue { start, end, text: text.to_string() });
    }
    out.sort_by_key(|c| c.start);
    Ok(out)
}
