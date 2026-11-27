//! `render {film: true}`: film frames exactly as `export kind:film` draws them
//! (shots in storyboard order, letterboxed to the project size, subtitles
//! burned in when the film has them on), in one contact sheet whose cells are
//! labelled with the shot and its own frame (`shot-02 f6`).

use super::{deliver, frame_list, parse_jpeg, parse_size, round2, Delivered, MAX_FRAMES, MAX_SIZE};
use crate::args::Args;
use crate::engine::Ctx;
use crate::media::film;
use crate::media::source::fit_long_edge;
use crate::output::ToolOutput;
use kaer_core::geom::fmt_num;
use kaer_core::{KaerError, Result};
use kaer_export::FrameSource;
use kaer_render::{contact_sheet, RgbaImage};
use rayon::prelude::*;
use serde_json::{json, Value};

/// Fields of a film sheet; `scene` is accepted (the UI adds it) and ignored.
const KEYS: &[&str] = &["project", "scene", "film", "frame", "frames", "at", "columns", "size", "format", "save"];

pub(super) fn sheet(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(KEYS)?;
    let project = ctx.project(args)?;
    let model = film::load(&project)?;
    let (total, fps) = (model.plan.total_frames, model.plan.fps);
    if total == 0 || model.shots.is_empty() {
        return Err(KaerError::not_found("the film has no shots yet").with_hint("create shot scenes: scene {\"action\":\"create\",\"kind\":\"shot\",\"duration\":72}"));
    }
    let frames = film_frames(args, total, fps)?;
    let default_size = ctx.engine.settings().rendering.default_size.clamp(16, MAX_SIZE);
    let size = parse_size(args, default_size)?;
    let jpeg = parse_jpeg(args)?;
    let save = args.flag("save", false)?;
    let n = frames.len() as u32;
    let columns = args.u32("columns")?.unwrap_or(0).min(16);
    let cols = if columns == 0 { (n as f64).sqrt().ceil() as u32 } else { columns.min(n) }.max(1);
    let cell = fit_long_edge(model.size, (size / cols).max(64));
    ctx.check_cancelled()?;
    let renderer = ctx.engine.renderer();
    let picture = crate::tools::export::film_picture(&project, &model, &renderer, cell)?;
    let cancel = ctx.cancel.clone();
    let shown = frames
        .par_iter()
        .map(|&f| {
            if cancel.is_cancelled() {
                return Err(KaerError::timeout("cancelled by the client"));
            }
            let (shot, local) = picture.shot_frame(f).ok_or_else(|| KaerError::internal(format!("film frame {f} has no shot")))?;
            Ok((f, shot, local, picture.render(f)?))
        })
        .collect::<Result<Vec<(u32, usize, u32, RgbaImage)>>>()?;
    let mut cells = Vec::with_capacity(shown.len());
    let mut lines = Vec::with_capacity(shown.len());
    let mut rows = Vec::with_capacity(shown.len());
    for (f, shot, local, img) in shown {
        let id = &model.plan.shots[shot].id;
        let t = round2(f as f64 / fps);
        let sub = picture.subtitle_at(f);
        let mut line = format!("- {f} ({}s): {id} f{local}", fmt_num(t));
        if let Some(text) = sub {
            line.push_str(&format!(" · \"{}\"", text.replace('\n', " / ")));
        }
        lines.push(line);
        rows.push(json!({"frame": f, "time": t, "shot": id, "shot_frame": local, "subtitle": sub}));
        cells.push((format!("{id} f{local}"), img));
    }
    let img = contact_sheet(&renderer, &cells, cols)?;
    let mut warnings = Vec::new();
    let Delivered { image, size: (w, h), path } = deliver(&project, img, jpeg, save, "film-sheet", &mut warnings)?;
    let subtitles = if model.film.subtitles { "on" } else { "off" };
    let mut text = format!("film frames {} · {w}x{h} · {total}f @{}fps · subtitles {subtitles}", frame_list(&frames), fmt_num(fps));
    for l in &lines {
        text.push('\n');
        text.push_str(l);
    }
    let mut data = json!({
        "film": true,
        "frames": frames,
        "cells": Value::Array(rows),
        "width": w,
        "height": h,
        "format": if jpeg { "jpeg" } else { "png" },
        "total_frames": total,
        "fps": fps,
        "subtitles": model.film.subtitles,
    });
    if let Some(p) = &path {
        data["path"] = json!(p.display().to_string());
    }
    let mut out = ToolOutput::json(text, data).with_image(image);
    if let Some(p) = &path {
        out = out.with_line(format!("saved {}", p.display()));
    }
    Ok(out.with_warnings(&warnings))
}

/// Film frames to show: `frames` (film frame numbers), or `at` (seconds of
/// film time), else `frame` (default 0).
fn film_frames(args: &Args, total: u32, fps: f64) -> Result<Vec<u32>> {
    let past = |what: String, at: &str| {
        KaerError::invalid(format!("{what} is past the end of the film ({total} frames, {}s)", fmt_num(round2(total as f64 / fps))))
            .with_hint(format!("use film frames 0–{} or seconds below {}", total - 1, fmt_num(round2(total as f64 / fps))))
            .at(at)
    };
    match (list(args, "frames")?, list(args, "at")?) {
        (Some(_), Some(_)) => Err(KaerError::invalid("give frames or at, not both").with_hint("frames are film frame numbers; at is seconds").at("at")),
        (Some(l), None) => l
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let at = format!("frames[{i}]");
                match crate::args::as_u32(v) {
                    None => Err(KaerError::invalid("expected a film frame number ≥ 0")
                        .with_hint("film frames count from 0 across all shots, e.g. [0, 24, 48]")
                        .at(at)),
                    Some(f) if f >= total => Err(past(format!("frame {f}"), &at)),
                    Some(f) => Ok(f),
                }
            })
            .collect(),
        (None, Some(l)) => l
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let at = format!("at[{i}]");
                match v.as_f64().filter(|t| t.is_finite() && *t >= 0.0) {
                    None => Err(KaerError::invalid("expected seconds ≥ 0").with_hint("at is film time in seconds, e.g. [0.5, 2]").at(at)),
                    Some(t) => {
                        // The frame showing at time t (as the subtitles count time).
                        let f = (t * fps + 1e-6).floor();
                        if f >= total as f64 {
                            Err(past(format!("{}s", fmt_num(t)), &at))
                        } else {
                            Ok(f as u32)
                        }
                    }
                }
            })
            .collect(),
        (None, None) => {
            let f = args.u32("frame")?.unwrap_or(0);
            if f >= total {
                return Err(past(format!("frame {f}"), "frame"));
            }
            Ok(vec![f])
        }
    }
}

/// A non-empty list of at most [`MAX_FRAMES`] values.
fn list<'a>(args: &'a Args, key: &str) -> Result<Option<&'a Vec<Value>>> {
    match args.array(key)? {
        Some(l) if l.is_empty() => Err(KaerError::invalid(format!("{key} is empty")).with_hint("pass a few, e.g. [0, 24, 48] frames or [0.5, 2] seconds").at(key)),
        Some(l) if l.len() > MAX_FRAMES => {
            Err(KaerError::invalid(format!("{} is too many for one sheet", l.len())).with_hint(format!("pass at most {MAX_FRAMES}")).at(key))
        }
        l => Ok(l),
    }
}
