//! `render`: the agent's eyes. One small image per call — a frame, a region,
//! one or more nodes, or a labelled contact sheet of frames — rendered with
//! the same SVG the UI shows, optionally with the colours at sample points
//! (or only those). `film: true` shows film frames instead ([`film`]).
//! Repeated identical renders of an unchanged scene come from a small cache.

mod film;

use crate::args::Args;
use crate::engine::Ctx;
use crate::output::{ImageOut, ToolOutput};
use crate::projects::ProjectState;
use image::imageops::{self, FilterType};
use kaer_core::anim::evaluate;
use kaer_core::color::Rgba;
use kaer_core::geom::{world_bounds, Rect};
use kaer_core::model::{Camera, Scene};
use kaer_core::resolve::resolve;
use kaer_core::{KaerError, Result};
use kaer_render::{contact_sheet, encode_jpeg, encode_png, onion_skin, RenderOptions, Renderer, RgbaImage};
use lru::LruCache;
use parking_lot::Mutex;
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

const KEYS: &[&str] = &[
    "project", "scene", "frame", "frames", "columns", "region", "target", "targets", "padding", "size", "format", "grid", "onion", "save", "camera",
    "background", "sample", "image", "film", "at",
];
/// Largest `size`.
pub(crate) const MAX_SIZE: u32 = 4096;
/// Largest image returned to the caller (larger renders are saved full size).
const MAX_RETURN: u32 = 2048;
/// Most frames in one contact sheet.
const MAX_FRAMES: usize = 64;
/// Most `sample` points in one call.
const MAX_SAMPLES: usize = 64;
/// Margin around `target` renders, frame px.
const DEFAULT_PADDING: f64 = 16.0;
/// JPEG quality of returned and saved renders.
const JPEG_QUALITY: u8 = 85;
/// Cached renders.
const CACHE_ENTRIES: usize = 32;

/// A parsed `render` call.
#[derive(Clone, Debug)]
struct Req {
    frame: u32,
    frames: Option<Vec<u32>>,
    columns: u32,
    region: Option<[f64; 4]>,
    targets: Vec<String>,
    padding: f64,
    size: u32,
    jpeg: bool,
    grid: Option<f64>,
    grid_auto: bool,
    onion: bool,
    save: bool,
    camera: bool,
    background: bool,
    /// Frame px whose colours to report.
    sample: Vec<[f64; 2]>,
    /// false: report samples only, render no image.
    image: bool,
}

/// A finished render (what the cache keeps).
struct Rendered {
    image: ImageOut,
    text: String,
    data: Value,
}

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    if args.flag("film", false)? {
        return film::sheet(ctx, args);
    }
    args.only(KEYS)?;
    let project = ctx.project(args)?;
    let (_slot, scene) = ctx.scene(&project, args)?;
    let default_size = ctx.engine.settings().rendering.default_size.clamp(16, MAX_SIZE);
    let req = parse(args, &scene, default_size)?;
    if !req.image {
        return samples_only(ctx, &project, &scene, &req);
    }
    let key = cache_key(ctx, &project, &scene, &req);
    if !req.save {
        if let Some(hit) = cache().lock().get(&key).cloned() {
            return Ok(ToolOutput::json(hit.text.clone(), hit.data.clone()).with_image(hit.image.clone()));
        }
    }
    ctx.check_cancelled()?;
    let renderer = ctx.engine.renderer();
    let mut warnings = Vec::new();
    let view = view_of(ctx, &renderer, &project, &scene, &req)?;
    let grid = if req.grid_auto { Some(auto_grid(view)) } else { req.grid };
    let (img, onion) = match &req.frames {
        Some(frames) => (sheet(ctx, &renderer, &project, &scene, &req, frames, view, grid)?, None),
        None => single(&renderer, &project, &scene, &req, view, grid, &mut warnings)?,
    };
    let colors = if req.sample.is_empty() { Vec::new() } else { sample_colors(&renderer, &project, &scene, &req)? };
    if req.jpeg && !req.background {
        warnings.push("jpeg has no transparency: the background is white; use png".to_string());
    }
    let stem = match &req.frames {
        Some(_) => format!("{}-sheet", scene.id),
        None => format!("{}-f{}", scene.id, req.frame),
    };
    let Delivered { image, size: (w, h), path } = deliver(&project, img, req.jpeg, req.save, &stem, &mut warnings)?;
    let mut text = summary(&req, &scene, (w, h), view, grid, onion);
    let mut data = json!({
        "scene": scene.id,
        "frame": req.frame,
        "rev": scene.rev,
        "width": w,
        "height": h,
        "format": if req.jpeg { "jpeg" } else { "png" },
        "view": view.map(round2),
        "scale": round2(w as f64 / view[2].max(1e-9)),
    });
    if let Some(g) = grid {
        data["grid"] = json!(g);
    }
    if let Some(frames) = &req.frames {
        data["frames"] = json!(frames);
    }
    if let Some((prev, next)) = onion {
        data["onion"] = json!({"prev": prev, "next": next});
    }
    if !colors.is_empty() {
        let (lines, rows) = sample_rows(&req.sample, &colors);
        for l in &lines {
            text.push('\n');
            text.push_str(l);
        }
        data["samples"] = rows;
    }
    let mut out = ToolOutput::json(text.clone(), data.clone()).with_image(image.clone());
    if let Some(p) = &path {
        out.data["path"] = json!(p.display().to_string());
        out = out.with_line(format!("saved {}", p.display()));
    } else if warnings.is_empty() {
        cache().lock().put(key, Arc::new(Rendered { image, text, data }));
    }
    Ok(out.with_warnings(&warnings))
}

// ───────────────────────────── arguments ─────────────────────────────

fn parse(args: &Args, scene: &Scene, default_size: u32) -> Result<Req> {
    let total = scene.duration.max(1);
    let frame = args.u32("frame")?.unwrap_or(0);
    check_frame(frame, total, scene, "frame")?;
    let frames = match args.array("frames")? {
        None => None,
        Some(list) if list.is_empty() => return Err(KaerError::invalid("frames is empty").with_hint("pass frames like [0, 12, 24]").at("frames")),
        Some(list) if list.len() > MAX_FRAMES => {
            return Err(KaerError::invalid(format!("{} frames is too many for one sheet", list.len()))
                .with_hint(format!("pass at most {MAX_FRAMES} frames, e.g. every 6th"))
                .at("frames"))
        }
        Some(list) => {
            let mut out = Vec::with_capacity(list.len());
            for (i, v) in list.iter().enumerate() {
                let at = format!("frames[{i}]");
                let f = crate::args::as_u32(v).ok_or_else(|| KaerError::invalid("expected a frame number ≥ 0").at(at.as_str()))?;
                check_frame(f, total, scene, &at)?;
                out.push(f);
            }
            Some(out)
        }
    };
    let size = parse_size(args, default_size)?;
    let mut targets = args.strings("targets")?.unwrap_or_default();
    if let Some(t) = args.nonempty("target")? {
        targets.insert(0, t.to_string());
    }
    let region = match args.get("region") {
        None => None,
        Some(_) => Some(args.rect("region")?.ok_or_else(|| KaerError::invalid("expected [x, y, w, h]").at("region"))?),
    };
    if region.is_some() && !targets.is_empty() {
        return Err(KaerError::invalid("give region or target, not both").with_hint("target frames the node itself; region frames a rectangle").at("region"));
    }
    let padding = args.f64("padding")?.unwrap_or(DEFAULT_PADDING);
    if !(0.0..=10_000.0).contains(&padding) {
        return Err(KaerError::invalid("padding must be 0–10000 px").at("padding"));
    }
    let jpeg = parse_jpeg(args)?;
    let (grid, grid_auto) = match args.get("grid") {
        None | Some(Value::Bool(false)) => (None, false),
        Some(Value::Bool(true)) => (None, true),
        Some(v) => match v.as_f64() {
            Some(step) if step.is_finite() && step >= 1.0 => (Some(step), false),
            _ => return Err(KaerError::invalid("grid must be true or a step in px ≥ 1").at("grid")),
        },
    };
    let columns = args.u32("columns")?.unwrap_or(0).min(16);
    if args.has("at") {
        return Err(KaerError::invalid("at is film time in seconds").with_hint("add film:true to see the film at those times; for this scene use frame or frames").at("at"));
    }
    let sample = parse_sample(args)?;
    let image = args.flag("image", true)?;
    let save = args.flag("save", false)?;
    if !image && sample.is_empty() {
        return Err(KaerError::invalid("image:false needs sample points").with_hint("render {\"sample\":[[120,80]],\"image\":false} reads colours without an image").at("image"));
    }
    if !image && save {
        return Err(KaerError::invalid("image:false renders nothing to save").with_hint("drop save, or image:false").at("save"));
    }
    if !sample.is_empty() && frames.is_some() {
        return Err(KaerError::invalid("sample reads one frame").with_hint("use frame with sample, not frames").at("sample"));
    }
    Ok(Req {
        frame,
        frames,
        columns,
        region,
        targets,
        padding,
        size,
        jpeg,
        grid,
        grid_auto,
        onion: args.flag("onion", false)?,
        save,
        camera: args.flag("camera", true)?,
        background: args.flag("background", true)?,
        sample,
        image,
    })
}

/// `size`: the longest edge in px.
fn parse_size(args: &Args, default: u32) -> Result<u32> {
    let size = args.u32("size")?.unwrap_or(default);
    if !(16..=MAX_SIZE).contains(&size) {
        return Err(KaerError::invalid(format!("size {size} is out of range")).with_hint(format!("use 16–{MAX_SIZE} px (longest edge)")).at("size"));
    }
    Ok(size)
}

/// `format`: true for jpeg.
fn parse_jpeg(args: &Args) -> Result<bool> {
    match args.str("format")? {
        None | Some("png") => Ok(false),
        Some("jpeg") | Some("jpg") => Ok(true),
        Some(other) => Err(KaerError::invalid(format!("unknown format \"{other}\"")).with_hint("use png or jpeg").at("format")),
    }
}

/// `sample`: up to [`MAX_SAMPLES`] `[x, y]` frame-px points.
fn parse_sample(args: &Args) -> Result<Vec<[f64; 2]>> {
    let Some(list) = args.array("sample")? else { return Ok(Vec::new()) };
    if list.is_empty() || list.len() > MAX_SAMPLES {
        return Err(KaerError::invalid(format!("sample takes 1–{MAX_SAMPLES} points, got {}", list.len())).with_hint("pass frame px like [[120, 80], [300, 40]]").at("sample"));
    }
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            crate::args::nums::<2>(v)
                .ok_or_else(|| KaerError::invalid("expected [x, y] in frame px").with_hint("each point is two numbers, e.g. [120, 80]").at(format!("sample[{i}]")))
        })
        .collect()
}

fn check_frame(frame: u32, total: u32, scene: &Scene, at: &str) -> Result<()> {
    if frame >= total {
        return Err(KaerError::invalid(format!("frame {frame} is past the end of {} ({total} frame{}: 0–{})", scene.id, if total == 1 { "" } else { "s" }, total - 1))
            .with_hint(format!("use a frame from 0 to {}", total - 1))
            .at(at));
    }
    Ok(())
}

// ───────────────────────────── what to show ─────────────────────────────

/// The frame-space rectangle the image shows.
fn view_of(ctx: &Ctx, renderer: &Renderer, project: &ProjectState, scene: &Scene, req: &Req) -> Result<[f64; 4]> {
    if let Some(r) = req.region {
        return Ok(r);
    }
    if req.targets.is_empty() {
        return Ok([0.0, 0.0, scene.width.max(1) as f64, scene.height.max(1) as f64]);
    }
    let ids = req
        .targets
        .iter()
        .enumerate()
        .map(|(i, t)| resolve(scene, t).map_err(|e| e.at(if i == 0 && req.targets.len() == 1 { "target".to_string() } else { format!("targets[{i}]") })))
        .collect::<Result<Vec<_>>>()?;
    let frames: Vec<u32> = req.frames.clone().unwrap_or_else(|| vec![req.frame]);
    let cancel = ctx.cancel.clone();
    let boxes = frames
        .par_iter()
        .map(|&f| {
            if cancel.is_cancelled() {
                return Err(KaerError::timeout("cancelled by the client"));
            }
            targets_bounds(renderer, project, scene, &ids, f, req.camera)
        })
        .collect::<Result<Vec<Option<Rect>>>>()?;
    let union = boxes.into_iter().flatten().reduce(|a, b| a.union(&b));
    let r = union.ok_or_else(|| {
        KaerError::invalid(format!("{} has nothing visible to frame", req.targets.join(", ")))
            .with_hint("it may be hidden, empty or switched off; render the whole frame instead")
            .at("target")
    })?;
    let r = r.inflate(req.padding);
    Ok([r.x, r.y, r.w.max(1.0), r.h.max(1.0)])
}

/// Union of the nodes' frame-space bounds at `frame` (camera applied unless off).
fn targets_bounds(renderer: &Renderer, project: &ProjectState, scene: &Scene, ids: &[String], frame: u32, camera: bool) -> Result<Option<Rect>> {
    let mut ev = evaluate(scene, frame as f64);
    if !camera {
        ev.camera = Camera::centered(ev.width, ev.height);
    }
    let geom = renderer.geometry(&ev, &*project.assets)?;
    let mut acc: Option<Rect> = None;
    for id in ids {
        let b = match geom.get(id) {
            Some(g) => Some(Rect::new(g.bounds[0], g.bounds[1], g.bounds[2], g.bounds[3])),
            None => world_bounds(&ev, id),
        };
        if let Some(b) = b.filter(|b| b.w.is_finite() && b.h.is_finite()) {
            acc = Some(match acc {
                Some(a) => a.union(&b),
                None => b,
            });
        }
    }
    Ok(acc)
}

/// A step giving about 6–12 labelled lines across the view.
fn auto_grid(view: [f64; 4]) -> f64 {
    let long = view[2].max(view[3]);
    for step in [5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0, 2500.0, 5000.0] {
        if long / step <= 12.0 {
            return step;
        }
    }
    10_000.0
}

/// Render options for `view` with the longest edge `edge`.
fn options(req: &Req, view: [f64; 4], edge: u32, grid: Option<f64>, transparent: bool) -> RenderOptions {
    let (vw, vh) = (view[2].max(1e-6), view[3].max(1e-6));
    let width = if vw >= vh { edge } else { ((edge as f64 * vw / vh).round() as u32).max(1) };
    let full = view == [0.0, 0.0, view[2], view[3]] && req.region.is_none() && req.targets.is_empty();
    RenderOptions {
        width: Some(width),
        max_size: Some(edge),
        region: if full { None } else { Some(view) },
        background: None,
        transparent,
        grid,
        camera: req.camera,
    }
}

fn render_at(renderer: &Renderer, project: &ProjectState, scene: &Scene, frame: u32, opts: &RenderOptions) -> Result<RgbaImage> {
    let ev = evaluate(scene, frame as f64);
    renderer.render(&ev, &*project.assets, opts)
}

/// One frame, optionally with onion skins. Returns the image and the onion frames used.
#[allow(clippy::type_complexity)]
fn single(
    renderer: &Renderer,
    project: &ProjectState,
    scene: &Scene,
    req: &Req,
    view: [f64; 4],
    grid: Option<f64>,
    warnings: &mut Vec<String>,
) -> Result<(RgbaImage, Option<(Option<u32>, Option<u32>)>)> {
    let opts = options(req, view, req.size, grid, !req.background);
    let img = render_at(renderer, project, scene, req.frame, &opts)?;
    if !req.onion {
        return Ok((img, None));
    }
    let (prev, next) = keyed_neighbours(scene, req.frame);
    if prev.is_none() && next.is_none() {
        warnings.push("onion: no keyed frames before or after this one".to_string());
        return Ok((img, Some((None, None))));
    }
    let ghost_opts = RenderOptions { transparent: true, grid: None, ..opts };
    let ghost = |f: Option<u32>| f.map(|f| render_at(renderer, project, scene, f, &ghost_opts)).transpose();
    let (p, n) = rayon::join(|| ghost(prev), || ghost(next));
    let (p, n) = (p?, n?);
    Ok((onion_skin(p.as_ref(), &img, n.as_ref()), Some((prev, next))))
}

/// The closest keyed frames before and after `frame` (any track).
fn keyed_neighbours(scene: &Scene, frame: u32) -> (Option<u32>, Option<u32>) {
    let keys: BTreeSet<u32> = scene.tracks.iter().flat_map(|t| t.keys.iter().map(|k| k.frame)).collect();
    (keys.range(..frame).next_back().copied(), keys.range(frame + 1..).next().copied())
}

/// A labelled contact sheet of `frames`, rendered in parallel.
#[allow(clippy::too_many_arguments)]
fn sheet(ctx: &Ctx, renderer: &Renderer, project: &ProjectState, scene: &Scene, req: &Req, frames: &[u32], view: [f64; 4], grid: Option<f64>) -> Result<RgbaImage> {
    let n = frames.len() as u32;
    let cols = if req.columns == 0 { (n as f64).sqrt().ceil() as u32 } else { req.columns.min(n) }.max(1);
    let edge = (req.size / cols).max(64);
    let opts = options(req, view, edge, grid, !req.background);
    let cancel = ctx.cancel.clone();
    let cells = frames
        .par_iter()
        .map(|&f| {
            if cancel.is_cancelled() {
                return Err(KaerError::timeout("cancelled by the client"));
            }
            render_at(renderer, project, scene, f, &opts).map(|img| (f.to_string(), img))
        })
        .collect::<Result<Vec<(String, RgbaImage)>>>()?;
    contact_sheet(renderer, &cells, cols)
}

// ───────────────────────────── samples ─────────────────────────────

/// Colours of the frame at the `sample` points (frame px), read the way
/// `GET /api/sample` reads them, with the render's background and camera.
fn sample_colors(renderer: &Renderer, project: &ProjectState, scene: &Scene, req: &Req) -> Result<Vec<Rgba>> {
    let ev = evaluate(scene, req.frame as f64);
    let opts = RenderOptions { transparent: !req.background, camera: req.camera, ..RenderOptions::default() };
    renderer.sample_points(&ev, &*project.assets, &req.sample, &opts)
}

/// `sample 150,150 #ff0000 alpha 1` lines and `{x, y, color, alpha}` rows.
fn sample_rows(points: &[[f64; 2]], colors: &[Rgba]) -> (Vec<String>, Value) {
    let fmt = kaer_core::geom::fmt_num;
    let mut lines = Vec::with_capacity(points.len());
    let mut rows = Vec::with_capacity(points.len());
    for (p, c) in points.iter().zip(colors) {
        let (hex, alpha) = (c.to_hex_rgb(), round2(c.a as f64 / 255.0));
        lines.push(format!("sample {},{} {hex} alpha {}", fmt(p[0]), fmt(p[1]), fmt(alpha)));
        rows.push(json!({"x": p[0], "y": p[1], "color": hex, "alpha": alpha}));
    }
    (lines, Value::Array(rows))
}

/// `image: false`: the colours at the sample points, no image.
fn samples_only(ctx: &Ctx, project: &ProjectState, scene: &Scene, req: &Req) -> Result<ToolOutput> {
    ctx.check_cancelled()?;
    let colors = sample_colors(&ctx.engine.renderer(), project, scene, req)?;
    let (lines, rows) = sample_rows(&req.sample, &colors);
    let n = req.sample.len();
    let mut text = format!("frame {} · rev {} · {n} sample{}", req.frame, scene.rev, if n == 1 { "" } else { "s" });
    if !req.camera {
        text.push_str(" · no camera");
    }
    for l in &lines {
        text.push('\n');
        text.push_str(l);
    }
    Ok(ToolOutput::json(text, json!({"scene": scene.id, "frame": req.frame, "rev": scene.rev, "samples": rows})))
}

// ───────────────────────────── output ─────────────────────────────

/// An image ready to return.
struct Delivered {
    image: ImageOut,
    /// Size of the returned image.
    size: (u32, u32),
    /// Where the full-size file was saved (`save`).
    path: Option<PathBuf>,
}

/// Save `img` full size to the project's renders/ as `<stem>.png|jpg` when
/// `save`, then cap it to [`MAX_RETURN`] and encode it (warning when capped).
fn deliver(project: &ProjectState, img: RgbaImage, jpeg: bool, save: bool, stem: &str, warnings: &mut Vec<String>) -> Result<Delivered> {
    let full_size = img.dimensions();
    let mut path = None;
    if save {
        let bytes = encode(&img, jpeg);
        let dir = kaer_store::paths::renders_dir(&project.dir())?;
        let p = kaer_export::reserve_path(&dir, stem, if jpeg { "jpg" } else { "png" })?;
        kaer_export::output::write_atomic(&p, &bytes)?;
        path = Some(p);
    }
    let shown = cap(img, MAX_RETURN);
    let (w, h) = shown.dimensions();
    if (w, h) != full_size {
        warnings.push(match &path {
            Some(_) => format!("shown at {w}x{h}; the saved file is {}x{}", full_size.0, full_size.1),
            None => format!("images are shown at most {MAX_RETURN} px; add save:true for the full {}x{} file", full_size.0, full_size.1),
        });
    }
    let bytes = encode(&shown, jpeg);
    let image = if jpeg { ImageOut::jpeg(bytes) } else { ImageOut::png(bytes) };
    Ok(Delivered { image, size: (w, h), path })
}

fn encode(img: &RgbaImage, jpeg: bool) -> Vec<u8> {
    if jpeg {
        encode_jpeg(img, JPEG_QUALITY)
    } else {
        encode_png(img)
    }
}

/// Scale down so the longest edge is at most `max`.
fn cap(img: RgbaImage, max: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= max {
        return img;
    }
    let (nw, nh) = crate::media::source::fit_long_edge((w, h), max);
    imageops::resize(&img, nw, nh, FilterType::Triangle)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// `frame 12 · 768x432 · rev 44` (+ region/target, grid, onion).
fn summary(req: &Req, scene: &Scene, size: (u32, u32), view: [f64; 4], grid: Option<f64>, onion: Option<(Option<u32>, Option<u32>)>) -> String {
    let head = match &req.frames {
        Some(frames) => format!("frames {}", frame_list(frames)),
        None => format!("frame {}", req.frame),
    };
    let mut s = format!("{head} · {}x{} · rev {}", size.0, size.1, scene.rev);
    let v = view.map(|n| kaer_core::geom::fmt_num(round2(n)));
    if !req.targets.is_empty() {
        s.push_str(&format!(" · target {} [{},{} {}x{}]", req.targets.join(","), v[0], v[1], v[2], v[3]));
    } else if req.region.is_some() {
        s.push_str(&format!(" · region {},{} {}x{}", v[0], v[1], v[2], v[3]));
    }
    if let Some(g) = grid {
        s.push_str(&format!(" · grid {}", kaer_core::geom::fmt_num(g)));
    }
    if let Some((p, n)) = onion {
        let f = |x: Option<u32>| x.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
        s.push_str(&format!(" · onion {}<{}>{}", f(p), req.frame, f(n)));
    }
    if !req.camera {
        s.push_str(" · no camera");
    }
    s
}

/// `0,12,24` or `0–60 (11)` for long regular lists.
fn frame_list(frames: &[u32]) -> String {
    if frames.len() <= 8 {
        return frames.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(",");
    }
    format!("{}–{} ({})", frames[0], frames[frames.len() - 1], frames.len())
}

// ───────────────────────────── cache ─────────────────────────────

fn cache() -> &'static Mutex<LruCache<String, Arc<Rendered>>> {
    static CACHE: OnceLock<Mutex<LruCache<String, Arc<Rendered>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruCache::new(NonZeroUsize::new(CACHE_ENTRIES).unwrap_or(NonZeroUsize::MIN))))
}

fn cache_key(ctx: &Ctx, project: &ProjectState, scene: &Scene, req: &Req) -> String {
    format!("{}|{}|{}|{}|{:?}", ctx.engine.workspace().root().display(), project.slug, scene.id, scene.rev, req)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(auto_grid([0.0, 0.0, 1920.0, 1080.0]), 200.0);
        assert_eq!(auto_grid([0.0, 0.0, 100.0, 60.0]), 10.0);
        assert_eq!(frame_list(&[0, 12, 24]), "0,12,24");
        assert_eq!(frame_list(&(0..12).map(|i| i * 6).collect::<Vec<_>>()), "0–66 (12)");
        let mut s = Scene::new("s", "s", kaer_core::model::SceneKind::Shot, 10, 10, 24);
        s.tracks.push(kaer_core::model::Track {
            target: "a".into(),
            prop: "x".into(),
            keys: [0u32, 6, 18].iter().map(|&f| kaer_core::model::Key { frame: f, value: json!(f), ease: Default::default() }).collect(),
        });
        assert_eq!(keyed_neighbours(&s, 12), (Some(6), Some(18)));
        assert_eq!(keyed_neighbours(&s, 0), (None, Some(6)));
        assert_eq!(cap(RgbaImage::new(4096, 2048), 2048).dimensions(), (2048, 1024));
    }
}
