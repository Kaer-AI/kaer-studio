//! `export`: write files on the job manager — stills (png/jpeg/webp), portable
//! SVG, GIF, APNG, MP4/WebM (ffmpeg), frame folders, sprite sheets and the
//! film (every shot in storyboard order + audio + subtitles).

use crate::args::Args;
use crate::engine::Ctx;
use crate::media::film::{self, FilmModel};
use crate::media::jobs::{self, MAX_WAIT_S};
use crate::media::out::{self, OutPath};
use crate::media::source::{fit_box, fit_long_edge, render_frame, SceneSource, MAX_EXPORT_EDGE};
use crate::media::svg::portable_svg;
use crate::output::ToolOutput;
use crate::projects::{ProjectAssets, ProjectState};
use kaer_core::anim::evaluate;
use kaer_core::model::{Scene, SceneKind};
use kaer_core::{KaerError, Result};
use kaer_export::ffmpeg::MISSING_LINE;
use kaer_export::{
    export_apng, export_film, export_frames, export_gif, export_sprite_sheet, export_video, write_still, write_srt, ApngOptions, Cue, FilmInputs,
    FilmOptions, FilmPicture, FrameSource, FramesOptions, GifOptions, JobCtx, JobResult, Retime, SpriteOptions, StillFormat, SvgRaster, VideoFormat,
    VideoOptions,
};
use kaer_render::Renderer;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const KEYS: &[&str] = &["kind", "project", "scene", "format", "size", "scale", "fps", "loop", "range", "frame", "columns", "wait", "out", "background"];
const KINDS: &[&str] = &["image", "svg", "gif", "apng", "video", "film", "frames", "sprite_sheet"];
/// Default `wait: true`, seconds.
const DEFAULT_WAIT_S: f64 = 600.0;
/// Default frame size of sprite sheets.
const SPRITE_EDGE: u32 = 256;
/// Default longest edge and frame rate of a film exported as GIF.
const FILM_GIF_EDGE: u32 = 640;
const FILM_GIF_FPS: f64 = 12.0;

type Task = Box<dyn FnOnce(&JobCtx) -> Result<JobResult> + Send>;

/// One export, ready to submit.
struct Plan {
    kind: &'static str,
    out: OutPath,
    warnings: Vec<String>,
    task: Task,
}

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(KEYS)?;
    let project = ctx.project(args)?;
    let wait = jobs::wait_arg(args.get("wait"), "wait", DEFAULT_WAIT_S, MAX_WAIT_S)?;
    let ffmpeg = kaer_export::ffmpeg::locate(ctx.engine.settings().rendering.ffmpeg_path.as_deref());
    let kind = args.nonempty("kind")?;
    if let Some(k) = kind.filter(|k| !KINDS.contains(k)) {
        return Err(crate::tools::bad_action(k, KINDS).at("kind"));
    }
    let plan = match kind {
        Some("film") => film_plan(ctx, args, &project, ffmpeg)?,
        _ => scene_plan(ctx, args, &project, kind, ffmpeg)?,
    };
    let Plan { kind, out, warnings, task } = plan;
    let title = out.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| kind.to_string());
    let cleanup = out.clone();
    let id = ctx.engine.jobs().submit(kind, &title, move |jctx| {
        let r = task(&jctx);
        if r.is_err() {
            out::cleanup_failed(&cleanup);
        }
        r
    });
    let result = match wait {
        Some(d) => jobs::report(jobs::wait(ctx, &id, d, true)?, Some(d)),
        None => {
            let info = ctx.engine.jobs().get(&id)?;
            let mut data = jobs::job_json(&info);
            data["out"] = json!(out.path.display().to_string());
            ToolOutput::json(format!("{} → {}", jobs::job_line(&info), out.path.display()), data)
                .with_line(format!("hint: job {{\"action\":\"wait\",\"id\":\"{id}\"}} returns the file when it is done"))
        }
    };
    Ok(result.with_warnings(&warnings))
}

// ───────────────────────────── scene exports ─────────────────────────────

/// What every scene export shares.
struct SceneJob {
    scene: Arc<Scene>,
    assets: Arc<ProjectAssets>,
    renderer: Arc<Renderer>,
    transparent: bool,
}

impl SceneJob {
    fn source(&self, size: (u32, u32), range: Option<(u32, u32)>) -> Result<SceneSource> {
        let src = SceneSource::new(self.scene.clone(), self.assets.clone(), self.renderer.clone(), size).transparent(self.transparent);
        match range {
            Some((a, b)) => src.range(a, b),
            None => Ok(src),
        }
    }
}

fn scene_plan(ctx: &Ctx, args: &Args, project: &ProjectState, kind: Option<&str>, ffmpeg: Option<PathBuf>) -> Result<Plan> {
    let (_slot, scene) = ctx.scene(project, args)?;
    let mut warnings = Vec::new();
    let kind: &'static str = match kind {
        Some(k) => KINDS.iter().copied().find(|x| *x == k).unwrap_or("image"),
        None if scene.kind == SceneKind::Shot && ffmpeg.is_some() => "video",
        None if scene.kind == SceneKind::Shot => {
            warnings.push(format!("ffmpeg was not found, so the shot was exported as a GIF; {MISSING_LINE}"));
            "gif"
        }
        None => "image",
    };
    let out_arg = args.nonempty("out")?;
    let format = args.nonempty("format")?.map(str::to_string).or_else(|| out::out_ext(out_arg));
    let job = SceneJob { scene: scene.clone(), assets: project.assets.clone(), renderer: ctx.engine.renderer(), transparent: !args.flag("background", true)? };
    let range = parse_range(args, &scene)?;
    let frame = args.u32("frame")?.unwrap_or(0);
    if frame >= scene.duration.max(1) {
        return Err(KaerError::invalid(format!("frame {frame} is past the end of {} (frames 0–{})", scene.id, scene.duration.max(1) - 1)).at("frame"));
    }
    let fps = parse_fps(args)?;
    let looping = args.flag("loop", true)?;
    let natural = scene.width.max(scene.height);
    let edge_default = if kind == "sprite_sheet" { SPRITE_EDGE } else { natural };
    let size = fit_long_edge((scene.width, scene.height), parse_edge(args, natural, edge_default)?);
    let stem = format!("{}-{}", scene.id, if kind == "sprite_sheet" { "sheet" } else { kind });
    let exports = kaer_store::paths::exports_dir(&project.dir())?;
    let ws = ctx.engine.workspace().root().to_path_buf();
    let resolve = |ext: &str| out::resolve(ctx.caller, &ws, &exports, out_arg, &stem, ext);
    let (out, task): (OutPath, Task) = match kind {
        "image" => {
            let fmt = still_format(format.as_deref(), "png")?;
            let out = resolve(fmt.ext())?;
            let path = out.path.clone();
            (out, boxed(move |_jctx| {
                let img = render_frame(&job.renderer, &job.scene, &job.assets, frame, size, job.transparent)?;
                write_still(&img, fmt, None, &path)
            }))
        }
        "svg" => {
            only_format(format.as_deref(), "svg")?;
            let out = resolve("svg")?;
            let path = out.path.clone();
            (out, boxed(move |_jctx| svg_job(&job, frame, size, &path)))
        }
        "gif" | "apng" => {
            only_format(format.as_deref(), if kind == "gif" { "gif" } else { "png" })?;
            let src = job.source(size, range)?;
            let out = resolve(if kind == "gif" { "gif" } else { "png" })?;
            let path = out.path.clone();
            (out, boxed(move |jctx| {
                let src = retimed(src, fps)?;
                if kind == "gif" {
                    export_gif(&*src, &path, &GifOptions { looping, ..GifOptions::default() }, &jctx.control())
                } else {
                    export_apng(&*src, &path, &ApngOptions { looping }, &jctx.control())
                }
            }))
        }
        "video" => {
            let vf = video_format(format.as_deref())?;
            let ffmpeg = ffmpeg.ok_or_else(|| KaerError::unsupported(format!("{} export needs ffmpeg, which was not found", vf.ext())).with_hint(format!("{MISSING_LINE}; or export kind gif, apng or frames")).at("kind"))?;
            if job.transparent {
                warnings.push("video has no transparency: background:false is ignored".into());
            }
            let src = job.source(size, range)?;
            let out = resolve(vf.ext())?;
            let path = out.path.clone();
            (out, boxed(move |jctx| {
                let src = retimed(src, fps)?;
                export_video(&*src, &path, &VideoOptions { format: vf, crf: None, ffmpeg, audio: Vec::new() }, &jctx.control())
            }))
        }
        "frames" => {
            let fmt = still_format(format.as_deref(), "png")?;
            let src = job.source(size, range)?;
            let out = resolve("")?;
            let dir = out.path.clone();
            let start = src.start();
            (out, boxed(move |jctx| {
                let opts = FramesOptions { format: fmt, start_number: start, ..FramesOptions::default() };
                export_frames(&src, &dir, &opts, &jctx.control())
            }))
        }
        "sprite_sheet" => {
            only_format(format.as_deref(), "png")?;
            let columns = args.u32("columns")?.unwrap_or(8);
            if !(1..=64).contains(&columns) {
                return Err(KaerError::invalid("columns must be 1–64").at("columns"));
            }
            let src = job.source(size, range)?;
            let out = resolve("png")?;
            let path = out.path.clone();
            (out, boxed(move |jctx| {
                let src = retimed(src, fps)?;
                export_sprite_sheet(&*src, &path, &SpriteOptions { columns, ..SpriteOptions::default() }, &jctx.control())
            }))
        }
        _ => return Err(KaerError::invalid("export the film with kind film").at("kind")),
    };
    Ok(Plan { kind, out, warnings, task })
}

/// Box a job body.
fn boxed(f: impl FnOnce(&JobCtx) -> Result<JobResult> + Send + 'static) -> Task {
    Box::new(f)
}

/// `[first, last]` frames, when given.
fn parse_range(args: &Args, scene: &Scene) -> Result<Option<(u32, u32)>> {
    let Some(list) = args.array("range")? else { return Ok(None) };
    let nums: Option<Vec<u32>> = list.iter().map(crate::args::as_u32).collect();
    match nums.as_deref() {
        Some([a, b]) => {
            let last = scene.duration.max(1) - 1;
            if a > b || *a > last {
                return Err(KaerError::invalid(format!("range [{a}, {b}] is outside {} (frames 0–{last})", scene.id)).with_hint(format!("use [first, last] within 0–{last}")).at("range"));
            }
            Ok(Some((*a, (*b).min(last))))
        }
        _ => Err(KaerError::invalid("range is [first, last] frame numbers").with_hint("e.g. [0, 23]").at("range")),
    }
}

fn parse_fps(args: &Args) -> Result<Option<f64>> {
    match args.u32("fps")? {
        None => Ok(None),
        Some(f) if (1..=120).contains(&f) => Ok(Some(f as f64)),
        Some(_) => Err(KaerError::invalid("fps must be 1–120").with_hint("12 keeps GIFs small; 24 is film rate").at("fps")),
    }
}

/// The longest edge: `size` px, or `scale` × the `natural` longest edge
/// (never both), else `default`.
fn parse_edge(args: &Args, natural: u32, default: u32) -> Result<u32> {
    let (edge, at) = match (args.u32("size")?, args.f64("scale")?) {
        (Some(_), Some(_)) => {
            return Err(KaerError::invalid("give size or scale, not both").with_hint("size is the longest edge in px; scale multiplies the natural size (2 = 2x)").at("scale"))
        }
        (Some(edge), None) => (edge, "size"),
        (None, Some(k)) if k > 0.0 => {
            let n = natural.max(1) as f64;
            let edge = (n * k).round().min(u32::MAX as f64) as u32;
            if !(16..=MAX_EXPORT_EDGE).contains(&edge) {
                // The scales that keep the longest edge in range, 2 decimals inside it.
                let (lo, hi) = ((1600.0 / n).ceil() / 100.0, (MAX_EXPORT_EDGE as f64 * 100.0 / n).floor() / 100.0);
                let fmt = kaer_core::geom::fmt_num;
                return Err(KaerError::invalid(format!("scale {} makes the longest edge {edge} px", fmt(k)))
                    .with_hint(format!("exports are 16–{MAX_EXPORT_EDGE} px on the longest edge: use scale {}–{} here", fmt(lo), fmt(hi)))
                    .at("scale"));
            }
            (edge, "scale")
        }
        (None, Some(k)) => return Err(KaerError::invalid(format!("scale {k} must be above 0")).with_hint("e.g. 2 for 2x, 0.5 for half size").at("scale")),
        (None, None) => (default, "size"),
    };
    if !(16..=MAX_EXPORT_EDGE).contains(&edge) {
        return Err(KaerError::invalid(format!("size {edge} is out of range")).with_hint(format!("use 16–{MAX_EXPORT_EDGE} px (longest edge)")).at(at));
    }
    Ok(edge)
}

fn still_format(format: Option<&str>, default: &str) -> Result<StillFormat> {
    StillFormat::parse(format.unwrap_or(default)).map_err(|_| KaerError::invalid(format!("format {} is not a still format", format.unwrap_or(default))).with_hint("use png, jpeg or webp").at("format"))
}

fn video_format(format: Option<&str>) -> Result<VideoFormat> {
    VideoFormat::parse(format.unwrap_or("mp4")).map_err(|_| KaerError::invalid(format!("format {} is not a video format", format.unwrap_or(""))).with_hint("use mp4 or webm").at("format"))
}

/// `format` must be absent or `want` (gif for gif, png for apng / sheets).
fn only_format(format: Option<&str>, want: &str) -> Result<()> {
    match format {
        None => Ok(()),
        Some(f) if f.eq_ignore_ascii_case(want) => Ok(()),
        Some(f) => Err(KaerError::invalid(format!("format {f} does not apply here (this export writes {want})")).with_hint("leave format out, or pick the kind that writes it (image, video, gif, apng)").at("format")),
    }
}

/// The source at `fps` (unchanged when `None` or equal).
fn retimed(src: SceneSource, fps: Option<f64>) -> Result<Box<dyn FrameSource>> {
    match fps {
        Some(f) if (f - src.fps()).abs() > 1e-9 => Ok(Box::new(Retime::new(src, f)?)),
        _ => Ok(Box::new(src)),
    }
}

/// Portable SVG of one frame.
fn svg_job(job: &SceneJob, frame: u32, size: (u32, u32), path: &Path) -> Result<JobResult> {
    let ev = evaluate(&job.scene, frame as f64);
    let (svg, warnings) = portable_svg(&job.renderer, &ev, &job.assets, Some(size), job.transparent);
    let bytes = kaer_export::output::write_atomic(path, svg.as_bytes())?;
    Ok(JobResult {
        path: Some(path.to_path_buf()),
        paths: vec![path.to_path_buf()],
        bytes,
        mime: "image/svg+xml".into(),
        width: size.0,
        height: size.1,
        frames: 1,
        duration_s: 0.0,
        warnings,
    })
}

// ───────────────────────────── the film ─────────────────────────────

fn film_plan(ctx: &Ctx, args: &Args, project: &ProjectState, ffmpeg: Option<PathBuf>) -> Result<Plan> {
    let model = film::load(project)?;
    if model.plan.total_frames == 0 || model.shots.is_empty() {
        return Err(KaerError::not_found("the film has no shots yet").with_hint("create shot scenes: scene {\"action\":\"create\",\"kind\":\"shot\",\"duration\":72}"));
    }
    let mut warnings = Vec::new();
    let out_arg = args.nonempty("out")?;
    let format = args.nonempty("format")?.map(str::to_string).or_else(|| out::out_ext(out_arg));
    let gif = match format.as_deref() {
        Some("gif") => true,
        Some(f) => {
            let vf = video_format(Some(f))?;
            if ffmpeg.is_none() {
                return Err(KaerError::unsupported(format!("{} export needs ffmpeg, which was not found", vf.ext())).with_hint(format!("{MISSING_LINE}; or export the film with format gif")).at("format"));
            }
            false
        }
        None if ffmpeg.is_none() => {
            warnings.push(format!("ffmpeg was not found, so the film was exported as a GIF without audio; {MISSING_LINE}"));
            true
        }
        None => false,
    };
    let vf = if gif { VideoFormat::Mp4 } else { video_format(format.as_deref())? };
    let natural = model.size.0.max(model.size.1);
    let edge = parse_edge(args, natural, if gif { FILM_GIF_EDGE } else { natural })?;
    let size = fit_long_edge(model.size, edge);
    let fps = parse_fps(args)?;
    if fps.is_some() && !gif {
        warnings.push("fps applies to GIF films only; video films play at the project fps".into());
    }
    let (audio, missing) = film::audio_inputs(project, &model.film, model.fps);
    warnings.extend(missing);
    if gif && !audio.is_empty() {
        warnings.push("audio clips are not included in a GIF".into());
    }
    let renderer = ctx.engine.renderer();
    // A GIF encodes the film picture itself; a video hands the same shots to export_film.
    let picture = if gif { Some(film_picture(project, &model, &renderer, size)?) } else { None };
    let shots = if gif { Vec::new() } else { film_shots(project, &model, &renderer, size) };
    let ext = if gif { "gif" } else { vf.ext() };
    let exports = kaer_store::paths::exports_dir(&project.dir())?;
    let out = out::resolve(ctx.caller, ctx.engine.workspace().root(), &exports, out_arg, &format!("{}-film", project.slug), ext)?;
    let path = out.path.clone();
    let burn = model.film.subtitles;
    let FilmModel { plan, .. } = model;
    let cues = plan.cues.clone();
    if !cues.is_empty() {
        // The subtitle sidecars land next to the film; vet them like the film itself.
        let ws = ctx.engine.workspace().root();
        if let Err(e) = ["srt", "vtt"].iter().try_for_each(|side| out::check_overwrite(ctx.caller, ws, &path.with_extension(side))) {
            out::cleanup_failed(&out);
            return Err(e);
        }
    }
    let raster: Arc<dyn SvgRaster> = renderer;
    let gif_fps = fps.unwrap_or(FILM_GIF_FPS);
    let task = boxed(move |jctx| {
        let ctl = jctx.control();
        let mut r = match picture {
            Some(picture) => {
                let src = Retime::new(&picture, gif_fps.min(plan.fps.max(1.0)))?;
                export_gif(&src, &path, &GifOptions::default(), &ctl)?
            }
            None => {
                let opts = FilmOptions { width: size.0, height: size.1, format: vf, crf: None, ffmpeg: Some(ffmpeg_or_default(ffmpeg)), burn_subtitles: burn, srt_sidecar: false, ..FilmOptions::default() };
                export_film(FilmInputs { shots, plan, audio, subtitle_raster: Some(raster) }, &path, &opts, &ctl)?
            }
        };
        write_sidecars(&mut r, &path, &cues)?;
        Ok(r)
    });
    Ok(Plan { kind: "film", out, warnings, task })
}

/// One source per planned shot, each fitted inside the film `size` (the film
/// letterboxes what is left).
fn film_shots(project: &ProjectState, model: &FilmModel, renderer: &Arc<Renderer>, size: (u32, u32)) -> Vec<Arc<dyn FrameSource>> {
    model
        .shots
        .iter()
        .map(|s| Arc::new(SceneSource::new(s.clone(), project.assets.clone(), renderer.clone(), fit_box((s.width, s.height), size))) as Arc<dyn FrameSource>)
        .collect()
}

/// The film at `size` as `export kind:film` draws it: shots in plan order,
/// letterboxed, subtitles burned when the film has them on. `render
/// {film:true}` shows frames from this, so its sheets match the export.
pub(crate) fn film_picture(project: &ProjectState, model: &FilmModel, renderer: &Arc<Renderer>, size: (u32, u32)) -> Result<FilmPicture> {
    let raster: Arc<dyn SvgRaster> = renderer.clone();
    FilmPicture::new(film_shots(project, model, renderer, size), &model.plan, size, model.film.subtitles, Some(raster))
}

fn ffmpeg_or_default(p: Option<PathBuf>) -> PathBuf {
    p.unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

/// `<film>.srt` and `<film>.vtt` next to the output when there are cues.
fn write_sidecars(r: &mut JobResult, out: &Path, cues: &[Cue]) -> Result<()> {
    if cues.is_empty() {
        return Ok(());
    }
    let main = r.path.clone().unwrap_or_else(|| out.to_path_buf());
    let srt = main.with_extension("srt");
    r.bytes += write_srt(&srt, cues)?;
    r.paths.push(srt);
    let vtt = main.with_extension("vtt");
    r.bytes += film::write_vtt(&vtt, cues)?;
    r.paths.push(vtt);
    Ok(())
}
