//! `project` tool: list, create (from a template), open, info, update,
//! delete (person only, to the trash), trash and restore. docs/TOOLS.md (project).

use super::templates::Template;
use crate::args::{missing, Args};
use crate::engine::Ctx;
use crate::events::Event;
use crate::output::{call_text, Page, ToolOutput};
use crate::projects::ProjectState;
use crate::tools::scene::shared::{self, ago, open_context, plural, scene_json, scene_line};
use kaer_core::model::{now_ms, ProjectSettings, SceneKind};
use kaer_core::{KaerError, Result};
use kaer_store::ReviewStatus;
use serde_json::{json, Value};
use std::sync::Arc;

const ACTIONS: &[&str] = &["list", "create", "open", "info", "update", "delete", "trash", "restore"];
/// The UI adds `project`/`scene` to every call; they are accepted everywhere.
const COMMON: &[&str] = &["action", "project", "scene", "id"];
const CREATE_KEYS: &[&str] = &["action", "project", "scene", "name", "template", "width", "height", "fps", "brief", "background"];
const UPDATE_KEYS: &[&str] = &["action", "project", "scene", "id", "name", "brief", "width", "height", "fps", "background"];
/// Longest brief shown in `open` text (info shows it whole).
const OPEN_BRIEF_CHARS: usize = 600;
/// Projects, trashed projects and scenes listed in one result.
const LIST_LINES: usize = 40;

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("list")? {
        "list" => list(ctx, args),
        "create" => create(ctx, args),
        "open" => open(ctx, args),
        "info" | "get" => info(ctx, args),
        "update" => update(ctx, args),
        "delete" => delete(ctx, args),
        "trash" => trash(ctx, args),
        "restore" => restore(ctx, args),
        other => Err(crate::tools::bad_action(other, ACTIONS)),
    }
}

/// The project named by `id` / `project`, else the caller's current one.
fn target(ctx: &Ctx, args: &Args) -> Result<Arc<ProjectState>> {
    if let Some(k) = args.nonempty("id")? {
        return ctx.engine.find_project(k).map_err(|e| e.at("id"));
    }
    if let Some(k) = args.nonempty("project")? {
        return ctx.engine.find_project(k).map_err(|e| e.at("project"));
    }
    ctx.engine.resolve_project(ctx.caller, None)
}

// ───────────────────────────── list ─────────────────────────────

/// `project {"action":"list","offset":40}`.
fn page_call(action: &str, offset: usize) -> String {
    call_text("project", &[("action", json!(action)), ("offset", json!(offset))])
}

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "project", "scene", "id", "offset"])?;
    let page = Page::from_args(args, LIST_LINES, false)?;
    let e = ctx.engine;
    let all = e.workspace().list_projects()?;
    if all.is_empty() {
        return Ok(ToolOutput::json(
            "no projects yet\nhint: project {\"action\":\"create\",\"name\":\"My piece\",\"template\":\"painting\"}",
            json!({ "projects": [], "current": null }),
        ));
    }
    let current = e.resolve_project(ctx.caller, None).ok().map(|p| p.slug.clone());
    let mut text = format!("{} (newest first)", plural(all.len(), "project"));
    let mut rows = Vec::with_capacity(all.len());
    let range = page.range(all.len());
    for (i, s) in all.iter().enumerate() {
        let is_current = current.as_deref() == Some(s.slug.as_str());
        if range.contains(&i) {
            text.push_str(&format!(
                "\n- {}{} · {} · updated {}{}",
                s.slug,
                shared::name_part(&s.slug, &s.name),
                plural(s.scenes, "scene"),
                ago(s.updated),
                if is_current { " · current" } else { "" }
            ));
        } else if !ctx.caller.is_person() {
            // agents get the page the text shows; the app gets every project
            continue;
        }
        rows.push(json!({
            "id": s.slug,
            "name": s.name,
            "created": s.created,
            "updated": s.updated,
            "scenes": s.scenes,
            "cover": s.cover,
            "current": is_current,
        }));
    }
    if let Some(more) = page.more(all.len(), |o| page_call("list", o)) {
        text.push('\n');
        text.push_str(&more);
    }
    Ok(ToolOutput::json(text, json!({ "projects": rows, "current": current })))
}

// ───────────────────────────── create ─────────────────────────────

fn create(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(CREATE_KEYS)?;
    let e = ctx.engine;
    let name = args.nonempty("name")?.ok_or_else(|| {
        missing("name").with_hint("project {\"action\":\"create\",\"name\":\"Sakura Run\",\"template\":\"anime\"}")
    })?;
    let template = match args.str("template")? {
        Some(t) => Template::parse(t).map_err(|err| err.at("template"))?,
        None => Template::Blank,
    };
    let (dw, dh) = template.default_size();
    let settings = ProjectSettings {
        width: shared::side(args, "width")?.unwrap_or(dw),
        height: shared::side(args, "height")?.unwrap_or(dh),
        fps: shared::fps(args)?.unwrap_or(24),
        background: shared::background(args, "background")?.unwrap_or_else(|| Some("#ffffff".to_string())),
    };
    let brief = args.str("brief")?.map(str::trim).unwrap_or("").to_string();
    let scenes = template.scenes(&settings)?;
    let (slug, store) = e.workspace().create_project(name, settings.clone())?;
    let filled = (|| -> Result<()> {
        let mut meta = store.meta()?;
        meta.brief = brief.clone();
        meta.meta.insert("template".into(), json!(template.name()));
        store.put_meta(&meta)?;
        for s in &scenes {
            store.create_scene(s)?;
        }
        Ok(())
    })();
    if let Err(err) = filled {
        drop(store);
        if let Err(cleanup) = e.workspace().delete_project(&slug) {
            tracing::warn!(slug = %slug, error = %cleanup, "could not clean up a half-created project");
        }
        return Err(err);
    }
    crate::views::forget_project(e, &slug);
    let project = e.adopt_project(&slug, store);
    let ids: Vec<String> = scenes.iter().map(|s| s.id.clone()).collect();
    for s in scenes {
        project.insert_scene(s);
    }
    let first = ids.first().cloned();
    open_context(ctx, &slug, first.as_deref())?;
    e.emit(Event::ProjectsChanged {});
    let mut text = format!("created project {slug} ({}) · scenes: {}", template.name(), shared::list_text(&ids, 12));
    if let Some(f) = &first {
        text.push_str(&format!(" · open: {f}"));
    }
    if !brief.is_empty() {
        text.push_str(" · brief saved");
    }
    let data = json!({
        "id": slug,
        "name": name,
        "template": template.name(),
        "width": settings.width,
        "height": settings.height,
        "fps": settings.fps,
        "background": settings.background,
        "scenes": ids,
        "open": first,
    });
    Ok(ToolOutput::json(text, data))
}

// ───────────────────────────── open / info ─────────────────────────────

fn open(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(COMMON)?;
    let e = ctx.engine;
    let p = target(ctx, args)?;
    let scene = match args.nonempty("scene")? {
        Some(s) => Some(e.find_scene_id(&p, s).map_err(|err| err.at("scene"))?),
        None => p.store.scenes()?.first().map(|s| s.id.clone()),
    };
    open_context(ctx, &p.slug, scene.as_deref())?;
    let (text, data) = summary(&p, scene.as_deref(), "opened", Some(OPEN_BRIEF_CHARS))?;
    Ok(ToolOutput::json(text, data))
}

fn info(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(COMMON)?;
    let p = target(ctx, args)?;
    let current = shared::current_scene(ctx, &p);
    let (mut text, mut data) = summary(&p, current.as_deref(), "project", None)?;
    // Whether mp4/webm export works here (export errors repeat the same line).
    let video = kaer_export::ffmpeg::video_status(ctx.engine.settings().rendering.ffmpeg_path.as_deref());
    text.push('\n');
    text.push_str(&video.line());
    data["export"] = json!({ "video": video.ready(), "ffmpeg": video.version });
    Ok(ToolOutput::json(text, data))
}

/// The project summary `open` and `info` return: settings, brief, scenes,
/// palettes, film, library and review counts.
fn summary(p: &ProjectState, current: Option<&str>, verb: &str, brief_max: Option<usize>) -> Result<(String, Value)> {
    let meta = p.store.meta()?;
    let scenes = p.store.scenes()?;
    let template = meta.meta.get("template").and_then(Value::as_str).map(str::to_string);
    let st = &meta.settings;
    let mut text = format!("{verb} {}{}", p.slug, shared::name_part(&p.slug, &meta.name));
    if let Some(t) = &template {
        text.push_str(&format!(" · {t}"));
    }
    text.push_str(&format!(" · {}×{} @{}fps bg {}", st.width, st.height, st.fps, st.background.as_deref().unwrap_or("none")));
    text.push_str(&format!(" · updated {}", ago(meta.updated)));
    if !meta.brief.is_empty() {
        let brief = match brief_max {
            Some(max) => crate::args::truncate_chars(&meta.brief, max),
            None => meta.brief.clone(),
        };
        text.push_str(&format!("\nbrief: {brief}"));
    }
    text.push_str(&format!("\nscenes ({}, storyboard order):", scenes.len()));
    for s in scenes.iter().take(LIST_LINES) {
        text.push('\n');
        text.push_str(&scene_line(s, current));
    }
    if scenes.len() > LIST_LINES {
        let next = call_text("scene", &[("action", json!("list")), ("project", json!(p.slug)), ("offset", json!(LIST_LINES))]);
        text.push_str(&format!("\n… {} more: {next}", kaer_core::outline::count_text(scenes.len() - LIST_LINES)));
    }
    if scenes.is_empty() {
        text.push_str(" none — scene {\"action\":\"create\",\"name\":\"Shot 1\",\"kind\":\"shot\"}");
    }
    let shots: Vec<&kaer_store::SceneInfo> = scenes.iter().filter(|s| s.kind == SceneKind::Shot).collect();
    let frames: u64 = shots.iter().map(|s| u64::from(s.duration)).sum();
    // Folded from +0.0: an empty f64 `sum()` is -0.0, which prints as "-0.0s".
    let seconds = shots.iter().fold(0.0, |t, s| t + s.duration as f64 / s.fps.max(1) as f64);
    text.push_str(&format!(
        "\nfilm: {} · {frames}f ({seconds:.1}s) · {} audio · subtitles {}",
        plural(shots.len(), "shot"),
        meta.film.audio.len(),
        if meta.film.subtitles { "on" } else { "off" }
    ));
    if !meta.palettes.is_empty() {
        let pals: Vec<String> = meta.palettes.iter().map(|p| format!("{} ({})", p.name, p.colors.len())).collect();
        text.push_str(&format!("\npalettes: {}", shared::list_text(&pals, 10)));
    }
    let items = p.store.library()?.len();
    let assets = p.store.list_assets(None)?.len();
    let open_reviews = p.store.reviews(Some(ReviewStatus::Pending), None)?.len();
    text.push_str(&format!("\nlibrary: {} · {} · open reviews: {open_reviews}", plural(items, "piece"), plural(assets, "asset")));
    // the first page, as in the text: scene list pages the rest
    let rows: Vec<Value> = scenes.iter().take(LIST_LINES).map(scene_json).collect();
    let data = json!({
        "id": p.slug,
        "name": meta.name,
        "template": template,
        "created": meta.created,
        "updated": meta.updated,
        "brief": meta.brief,
        "settings": {
            "width": st.width,
            "height": st.height,
            "fps": st.fps,
            "background": st.background,
        },
        "scenes": rows,
        "scene_count": scenes.len(),
        "current_scene": current,
        "palettes": meta.palettes,
        "film": {
            "shots": shots.len(),
            "frames": frames,
            "seconds": (seconds * 100.0).round() / 100.0,
            "audio": meta.film.audio.len(),
            "subtitles": meta.film.subtitles,
        },
        "library": { "items": items, "assets": assets },
        "reviews": { "open": open_reviews },
    });
    Ok((text, data))
}

// ───────────────────────────── update ─────────────────────────────

fn update(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(UPDATE_KEYS)?;
    let e = ctx.engine;
    let p = target(ctx, args)?;
    let req = MetaUpdate::parse(args)?;
    // Cheap no-op check first, so an update that changes nothing writes nothing.
    if req.apply(&mut p.store.meta()?).changed.is_empty() {
        return Ok(ToolOutput::json(format!("project {} (no change)", p.slug), json!({ "id": p.slug, "changed": [] })));
    }
    // The real read-modify-write runs under the meta lock the media tools use
    // (palettes, film), so concurrent meta edits are not lost. It emits project.changed.
    let (applied, name, settings) = crate::media::meta::update(e, &p, |meta| {
        let applied = req.apply(meta);
        if !applied.changed.is_empty() {
            meta.updated = now_ms();
        }
        Ok((applied, meta.name.clone(), meta.settings.clone()))
    })?;
    if applied.renamed {
        e.emit(Event::ProjectsChanged {});
    }
    let mut out = ToolOutput::json(
        format!("updated project {}: {}", p.slug, applied.changed.join(", ")),
        json!({ "id": p.slug, "name": name, "changed": applied.changed, "settings": settings }),
    );
    if applied.resized {
        out = out.with_line("hint: these are defaults for new scenes; existing scenes keep their size and fps (scene update changes one)");
    }
    Ok(out)
}

/// Validated `project update` fields (None = leave as is).
struct MetaUpdate {
    name: Option<String>,
    brief: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    background: Option<Option<String>>,
}

/// What applying a [`MetaUpdate`] changed.
struct MetaApplied {
    changed: Vec<String>,
    renamed: bool,
    resized: bool,
}

impl MetaUpdate {
    /// Read and validate the update args.
    fn parse(args: &Args) -> Result<Self> {
        let name = match args.str("name")? {
            Some(n) if n.trim().is_empty() => return Err(KaerError::invalid("a project needs a name").at("name")),
            Some(n) => Some(n.trim().to_string()),
            None => None,
        };
        Ok(MetaUpdate {
            name,
            brief: args.str("brief")?.map(|b| b.trim().to_string()),
            width: shared::side(args, "width")?,
            height: shared::side(args, "height")?,
            fps: shared::fps(args)?,
            background: shared::background(args, "background")?,
        })
    }

    /// Apply to `meta`, listing what really changed (in a stable order).
    fn apply(&self, meta: &mut kaer_core::model::ProjectMeta) -> MetaApplied {
        let mut a = MetaApplied { changed: Vec::new(), renamed: false, resized: false };
        if let Some(n) = &self.name {
            if *n != meta.name {
                meta.name = n.clone();
                a.renamed = true;
                a.changed.push(format!("name \"{n}\""));
            }
        }
        if let Some(b) = &self.brief {
            if *b != meta.brief {
                meta.brief = b.clone();
                a.changed.push("brief".into());
            }
        }
        for (key, want, slot) in [("width", self.width, &mut meta.settings.width), ("height", self.height, &mut meta.settings.height)] {
            if let Some(v) = want {
                if *slot != v {
                    *slot = v;
                    a.resized = true;
                    a.changed.push(format!("{key} {v}"));
                }
            }
        }
        if let Some(v) = self.fps {
            if meta.settings.fps != v {
                meta.settings.fps = v;
                a.resized = true;
                a.changed.push(format!("fps {v}"));
            }
        }
        if let Some(bg) = &self.background {
            if meta.settings.background != *bg {
                a.changed.push(format!("background {}", bg.as_deref().unwrap_or("none")));
                meta.settings.background = bg.clone();
            }
        }
        a
    }
}

// ───────────────────────────── delete / trash / restore ─────────────────────────────

fn delete(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    ctx.caller.require_person("deleting projects")?;
    args.only(COMMON)?;
    let e = ctx.engine;
    let (key, at) = match (args.nonempty("id")?, args.nonempty("project")?) {
        (Some(k), _) => (k, "id"),
        (None, Some(k)) => (k, "project"),
        (None, None) => return Err(missing("id").with_hint("name the project to delete: project {\"action\":\"delete\",\"id\":\"…\"}")),
    };
    let p = e.find_project(key).map_err(|err| err.at(at))?;
    let slug = p.slug.clone();
    let name = p.store.meta().map(|m| m.name).unwrap_or_else(|_| slug.clone());
    drop(p);
    e.forget_project(&slug);
    crate::views::forget_project(e, &slug);
    let entry = e.workspace().delete_project(&slug)?;
    let next = e.workspace().list_projects()?.into_iter().next().map(|s| s.slug);
    if let Some(n) = &next {
        let first = e.project(n)?.store.scenes()?.first().map(|s| s.id.clone());
        e.set_focus(Some(n.clone()), first, Some(0))?;
    }
    e.emit(Event::ProjectsChanged {});
    let mut text = format!(
        "deleted project {slug}{} → trash (restore: project {{\"action\":\"restore\",\"id\":\"{}\"}})",
        shared::name_part(&slug, &name),
        entry.name
    );
    if let Some(n) = &next {
        text.push_str(&format!(" · open: {n}"));
    }
    Ok(ToolOutput::json(text, json!({ "id": slug, "trash": entry.name, "open": next })))
}

fn trash(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "project", "scene", "id", "offset"])?;
    let page = Page::from_args(args, LIST_LINES, false)?;
    let entries = ctx.engine.workspace().list_trash()?;
    if entries.is_empty() {
        return Ok(ToolOutput::json("the trash is empty", json!({ "trash": [] })));
    }
    let mut text = format!("{} in the trash (newest first)", plural(entries.len(), "project"));
    let range = page.range(entries.len());
    for t in &entries[range.clone()] {
        let name = t.project.as_deref().map(|n| shared::name_part(&t.slug, n)).unwrap_or_default();
        text.push_str(&format!("\n- {}{name} · deleted {}", t.name, ago(t.deleted_ms)));
    }
    if let Some(more) = page.more(entries.len(), |o| page_call("trash", o)) {
        text.push('\n');
        text.push_str(&more);
    }
    text.push_str(&format!("\nrestore: project {{\"action\":\"restore\",\"id\":\"{}\"}}", entries[0].name));
    // agents get the page the text shows; the person every entry
    let rows = if ctx.caller.is_person() { &entries[..] } else { &entries[range] };
    Ok(ToolOutput::json(text, json!({ "trash": rows })))
}

fn restore(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(COMMON)?;
    let e = ctx.engine;
    let key = args.nonempty("id")?.ok_or_else(|| missing("id").with_hint("project {\"action\":\"trash\"} lists the entries"))?;
    let entries = e.workspace().list_trash()?;
    // Accept the entry name, or the old slug (the newest entry with it).
    let entry = entries.iter().find(|t| t.name == key).or_else(|| entries.iter().find(|t| t.slug == key));
    let Some(entry) = entry else {
        let names: Vec<&str> = entries.iter().map(|t| t.name.as_str()).collect();
        let err = KaerError::not_found(format!("no trash entry \"{key}\""));
        let err = if names.is_empty() { err.with_hint("the trash is empty") } else { err.with_hint(format!("entries: {}", names.join(", "))) };
        return Err(err.at("id"));
    };
    let slug = e.workspace().restore_project(&entry.name)?;
    crate::views::forget_project(e, &slug);
    e.emit(Event::ProjectsChanged {});
    let text = format!("restored project {slug} from the trash (open it with project {{\"action\":\"open\",\"id\":\"{slug}\"}})");
    Ok(ToolOutput::json(text, json!({ "id": slug })))
}
