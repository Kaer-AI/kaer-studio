//! `scene` tool: list, create, open, update, duplicate, delete, restore and
//! reorder the project's stills and shots. docs/TOOLS.md (scene).

use super::shared::{self, open_context, plural, scene_json, scene_line, size_text};
use crate::args::{missing, Args};
use crate::commit::{rev_prefix, Change};
use crate::engine::Ctx;
use crate::events::Event;
use crate::output::{Page, ToolOutput};
use crate::projects::ProjectState;
use kaer_core::edit::{apply_edits, EditOp};
use kaer_core::ids::{slugify, unique_id, valid_id};
use kaer_core::model::{Scene, SceneKind, ShotMeta};
use kaer_core::{KaerError, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const ACTIONS: &[&str] = &["list", "create", "open", "update", "duplicate", "delete", "restore", "reorder"];
const COMMON: &[&str] = &["action", "project", "scene", "id"];
const CREATE_KEYS: &[&str] =
    &["action", "project", "scene", "id", "name", "kind", "duration", "width", "height", "fps", "background", "shot", "after", "index"];
const UPDATE_KEYS: &[&str] = &["action", "project", "scene", "id", "name", "kind", "duration", "width", "height", "fps", "background", "shot", "set"];
const SHOT_KEYS: &[&str] = &["number", "action", "dialogue", "camera", "notes", "status"];

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("list")? {
        "list" => list(ctx, args),
        "create" => create(ctx, args),
        "open" => open(ctx, args),
        "update" => update(ctx, args),
        "duplicate" => duplicate(ctx, args),
        "delete" => delete(ctx, args),
        "restore" => restore(ctx, args),
        "reorder" => reorder(ctx, args),
        other => Err(super::super::bad_action(other, ACTIONS)),
    }
}

fn only(args: &Args, extra: &[&str]) -> Result<()> {
    let mut keys: Vec<&str> = COMMON.to_vec();
    keys.extend_from_slice(extra);
    args.only(&keys)
}

// ───────────────────────────── list / open ─────────────────────────────

/// Scenes listed per `list` page.
const LIST_LINES: usize = 50;

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    only(args, &["offset"])?;
    let p = ctx.project(args)?;
    let page = Page::from_args(args, LIST_LINES, false)?;
    let scenes = p.store.scenes()?;
    let deleted = p.store.deleted_scenes()?;
    let current = shared::current_scene(ctx, &p);
    let mut text = format!("{} in {} (storyboard order)", plural(scenes.len(), "scene"), p.slug);
    if let Some(c) = &current {
        text.push_str(&format!(" · current: {c}"));
    }
    let range = page.range(scenes.len());
    for s in &scenes[range.clone()] {
        text.push('\n');
        text.push_str(&scene_line(s, current.as_deref()));
    }
    if let Some(more) = page.more(scenes.len(), |o| list_call(args, &p.slug, o)) {
        text.push('\n');
        text.push_str(&more);
    }
    let deleted_ids: Vec<String> = deleted.iter().map(|s| s.id.clone()).collect();
    if !deleted_ids.is_empty() {
        text.push_str(&format!("\ndeleted (restorable): {}", shared::list_text(&deleted_ids, 12)));
    }
    if scenes.is_empty() {
        text.push_str("\nhint: scene {\"action\":\"create\",\"name\":\"Shot 1\",\"kind\":\"shot\"}");
    }
    // the app lists every scene; agents get the page the text shows
    let shown = if ctx.caller.is_person() { &scenes[..] } else { &scenes[range] };
    let rows: Vec<Value> = shown.iter().map(scene_json).collect();
    Ok(ToolOutput::json(text, json!({ "project": p.slug, "scenes": rows, "current": current, "deleted": deleted_ids })))
}

/// `scene {"action":"list","offset":50}` (with the project when the call named one).
pub(crate) fn list_call(args: &Args, project: &str, offset: usize) -> String {
    let mut members = vec![("action", json!("list"))];
    if args.has("project") {
        members.push(("project", json!(project)));
    }
    members.push(("offset", json!(offset)));
    crate::output::call_text("scene", &members)
}

fn open(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    only(args, &[])?;
    let p = ctx.project(args)?;
    let id = match shared::explicit_scene(ctx.engine, &p, args)? {
        Some(id) => id,
        None => return Err(missing("id").with_hint("scene {\"action\":\"open\",\"id\":\"shot-02\"}; scene {\"action\":\"list\"} shows ids")),
    };
    let doc = p.scene(&id)?;
    open_context(ctx, &p.slug, Some(&id))?;
    let text = format!(
        "opened scene {}{} · {} · rev {} · {}",
        doc.id,
        shared::name_part(&doc.id, &doc.name),
        size_text(doc.kind, doc.width, doc.height, doc.fps, doc.duration),
        doc.rev,
        plural(doc.nodes.len(), "node")
    );
    Ok(ToolOutput::json(text, shared::doc_json(&doc)))
}

// ───────────────────────────── create / duplicate ─────────────────────────────

fn create(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(CREATE_KEYS)?;
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let settings = p.store.meta()?.settings;
    let shot = parse_shot(args)?;
    let duration = shared::duration(args)?;
    let kind = match args.str("kind")? {
        Some("still") => SceneKind::Still,
        Some("shot") => SceneKind::Shot,
        Some(other) => return Err(kaer_core::props::unknown("scene kind", other, &["still", "shot"]).at("kind")),
        None if duration.is_some_and(|d| d > 1) || shot.is_some() => SceneKind::Shot,
        None => SceneKind::Still,
    };
    let name = args.nonempty("name")?;
    let id = choose_id(&p, args.nonempty("id")?, name, kind)?;
    let name = name.map(str::to_string).unwrap_or_else(|| default_name(&id, kind));
    let width = shared::side(args, "width")?.unwrap_or(settings.width);
    let height = shared::side(args, "height")?.unwrap_or(settings.height);
    let fps = shared::fps(args)?.unwrap_or(settings.fps.max(1));
    let mut scene = Scene::new(id.clone(), name, kind, width, height, fps);
    scene.background = shared::background(args, "background")?.unwrap_or_else(|| settings.background.clone());
    let mut warnings = Vec::new();
    match kind {
        SceneKind::Shot => scene.duration = duration.unwrap_or(fps * 3),
        SceneKind::Still => {
            if duration.is_some_and(|d| d > 1) {
                warnings.push("stills have one frame; duration ignored (use kind \"shot\" for timed scenes)".to_string());
            }
        }
    }
    if let Some(m) = shot {
        scene.shot = m;
    }
    let live: Vec<String> = p.store.scenes()?.into_iter().map(|s| s.id).collect();
    let position = placement(ctx, &p, args, &live)?;
    scene.order = p.store.next_order()?;
    p.store.create_scene(&scene).map_err(|err| err.at("id"))?;
    p.insert_scene(scene.clone());
    crate::views::forget_scene(e, &p.slug, &id);
    let mut where_text = String::new();
    if let Some(pos) = position {
        let mut ids = live.clone();
        let pos = pos.min(ids.len());
        ids.insert(pos, id.clone());
        shared::reorder(&p, &ids)?;
        where_text = match pos.checked_sub(1).and_then(|i| live.get(i)) {
            Some(prev) => format!(" · after {prev}"),
            None => " · first".to_string(),
        };
    }
    open_context(ctx, &p.slug, Some(&id))?;
    e.emit(Event::SceneList { project: p.slug.clone() });
    let doc = p.scene(&id)?;
    let text = format!(
        "created scene {}{} · {}{where_text} · now open",
        doc.id,
        shared::name_part(&doc.id, &doc.name),
        size_text(doc.kind, doc.width, doc.height, doc.fps, doc.duration)
    );
    Ok(ToolOutput::json(text, shared::doc_json(&doc)).with_warnings(&warnings))
}

fn duplicate(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    only(args, &["name"])?;
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let src = match shared::explicit_scene(e, &p, args)? {
        Some(id) => p.scene(&id)?,
        None => ctx.scene(&p, args)?.1,
    };
    let name = args.nonempty("name")?.map(str::to_string).unwrap_or_else(|| format!("{} copy", src.name));
    let base = match args.nonempty("name")? {
        Some(n) => slugify(n),
        None => format!("{}-copy", src.id),
    };
    let id = unique_scene_id(&p, &base)?;
    let mut copy = (*src).clone();
    copy.id = id.clone();
    copy.name = name;
    copy.rev = 0;
    copy.order = p.store.next_order()?;
    let live: Vec<String> = p.store.scenes()?.into_iter().map(|s| s.id).collect();
    p.store.create_scene(&copy)?;
    p.insert_scene(copy);
    crate::views::forget_scene(e, &p.slug, &id);
    let mut ids = live;
    let at = ids.iter().position(|s| *s == src.id).map(|i| i + 1).unwrap_or(ids.len());
    ids.insert(at, id.clone());
    shared::reorder(&p, &ids)?;
    open_context(ctx, &p.slug, Some(&id))?;
    e.emit(Event::SceneList { project: p.slug.clone() });
    let doc = p.scene(&id)?;
    let text = format!(
        "duplicated {} → {}{} · {} · right after {} · now open",
        src.id,
        doc.id,
        shared::name_part(&doc.id, &doc.name),
        plural(doc.nodes.len(), "node"),
        src.id
    );
    Ok(ToolOutput::json(text, shared::doc_json(&doc)))
}

/// Storyboard position for a new scene from `after` / `index` (None = at the end).
fn placement(ctx: &Ctx, p: &ProjectState, args: &Args, live: &[String]) -> Result<Option<usize>> {
    if let Some(after) = args.nonempty("after")? {
        let id = ctx.engine.find_scene_id(p, after).map_err(|e| e.at("after"))?;
        return Ok(live.iter().position(|s| *s == id).map(|i| i + 1));
    }
    match args.i64("index")? {
        None => Ok(None),
        // -1 = at the end, -2 = before the last, ...; far out of range clamps to the start.
        Some(i) if i < 0 => {
            let back = usize::try_from(i.unsigned_abs() - 1).unwrap_or(usize::MAX);
            Ok(Some(live.len().saturating_sub(back)))
        }
        Some(i) => Ok(Some(usize::try_from(i).unwrap_or(usize::MAX).min(live.len()))),
    }
}

/// The new scene's id: the caller's (validated, unused), a slug of the name,
/// or the next `shot-NN` / `still-NN`.
fn choose_id(p: &ProjectState, explicit: Option<&str>, name: Option<&str>, kind: SceneKind) -> Result<String> {
    if let Some(id) = explicit {
        if !valid_id(id) {
            return Err(KaerError::invalid(format!("\"{id}\" is not a valid scene id")).with_hint("use 1–64 letters, digits, - or _").at("id"));
        }
        if p.store.scene_exists(id)? {
            let deleted = p.store.deleted_scenes()?.iter().any(|s| s.id == id);
            let hint = if deleted {
                format!("a deleted scene has that id: scene {{\"action\":\"restore\",\"id\":\"{id}\"}}, or pick another id")
            } else {
                "pick another id (scene list shows the ids in use)".to_string()
            };
            return Err(KaerError::conflict(format!("scene \"{id}\" already exists")).with_hint(hint).at("id"));
        }
        return Ok(id.to_string());
    }
    if let Some(n) = name {
        let base = slugify(n);
        if base != "node" || n.to_lowercase().contains("node") {
            return unique_scene_id(p, &base);
        }
    }
    let stem = if kind == SceneKind::Shot { "shot" } else { "still" };
    let mut all: Vec<String> = p.store.scenes()?.into_iter().map(|s| s.id).collect();
    all.extend(p.store.deleted_scenes()?.into_iter().map(|s| s.id));
    let next = all.iter().filter_map(|id| numbered(id, stem)).max().unwrap_or(0) + 1;
    unique_scene_id(p, &format!("{stem}-{next:02}"))
}

/// `shot-07` → 7 for stem `shot`.
fn numbered(id: &str, stem: &str) -> Option<u32> {
    let rest = id.strip_prefix(stem)?.strip_prefix('-')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn unique_scene_id(p: &ProjectState, base: &str) -> Result<String> {
    let mut base = base.trim_matches('-').to_string();
    if base.len() > 56 {
        base.truncate(56);
    }
    if base.is_empty() {
        base = "scene".into();
    }
    let mut taken: Vec<String> = p.store.scenes()?.into_iter().map(|s| s.id).collect();
    taken.extend(p.store.deleted_scenes()?.into_iter().map(|s| s.id));
    Ok(unique_id(&base, |c| taken.iter().any(|t| t == c)))
}

/// `shot-07` → "Shot 7"; `still-02` → "Still 2"; anything else as is.
fn default_name(id: &str, kind: SceneKind) -> String {
    let stem = if kind == SceneKind::Shot { "shot" } else { "still" };
    match numbered(id, stem) {
        Some(n) if kind == SceneKind::Shot => format!("Shot {n}"),
        Some(n) => format!("Still {n}"),
        None => id.to_string(),
    }
}

/// `shot: {...}` as storyboard notes (located errors).
fn parse_shot(args: &Args) -> Result<Option<ShotMeta>> {
    let Some(obj) = args.object("shot")? else { return Ok(None) };
    let a = Args::from_map(obj.clone());
    a.only(SHOT_KEYS).map_err(|e| e.at("shot"))?;
    let meta: ShotMeta = serde_json::from_value(Value::Object(obj.clone())).map_err(|e| {
        KaerError::invalid(format!("invalid shot notes: {e}")).with_hint("status is todo, wip, review or done; the rest are text").at("shot")
    })?;
    Ok(Some(meta))
}

// ───────────────────────────── update ─────────────────────────────

fn update(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(UPDATE_KEYS)?;
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let id = match shared::explicit_scene(e, &p, args)? {
        Some(id) => id,
        None => ctx.scene(&p, args)?.1.id.clone(),
    };
    let (set, origin) = collect_set(args)?;
    if set.is_empty() {
        return Err(KaerError::invalid("nothing to update")
            .with_hint("pass set, e.g. {\"action\":\"update\",\"id\":\"shot-02\",\"set\":{\"duration\":96,\"shot.status\":\"review\"}}")
            .at("set"));
    }
    let keys: Vec<String> = set.keys().cloned().collect();
    let (c, (warnings, keys)) = e.commit(ctx.caller, &p, &id, None, None, |scene| {
        // a still has one frame: giving it a duration makes it a shot (as create
        // does), which the film then plays — the warning says both
        let mut set = set.clone();
        let promoted = shared::promote_still(scene, &mut set);
        let mut out = apply_edits(scene, &[EditOp::Scene { set }]).map_err(|err| relocate(err, &origin))?;
        out.warnings.extend(promoted);
        // keys a shorter length leaves past the end, as edit's scene op warns
        out.warnings.extend(shared::keys_past_end(scene, &out.ops));
        shared::drop_no_effect(&mut out.ops, &mut out.inverse);
        if out.ops.is_empty() {
            return Ok((Change::default(), (out.warnings, Vec::new())));
        }
        let mut changed = shared::changed_scene_keys(&out.ops, &out.inverse);
        if changed.is_empty() {
            changed = keys.clone();
        }
        let summary = settings_summary(&changed);
        Ok((Change::new(out.ops, out.inverse, summary), (out.warnings, changed)))
    })?;
    if !c.noop && keys.iter().any(|k| shared::is_listed_key(k)) {
        e.emit(Event::SceneList { project: p.slug.clone() });
    }
    let doc = p.scene(&id)?;
    let text = if c.noop {
        format!("{} · {id} already has those settings", rev_prefix(&c))
    } else {
        format!("{} · updated {id}: {}", rev_prefix(&c), shared::list_text(&keys, 12))
    };
    let mut data = shared::doc_json(&doc);
    if let Value::Object(m) = &mut data {
        m.insert("changed".into(), json!(keys));
        m.insert("txn".into(), json!(c.txn));
    }
    Ok(ToolOutput::json(text, data).with_warnings(&warnings))
}

/// History line for a settings change, in words a person reads in the
/// History panel: "shot notes: dialogue", "scene settings: length, frame rate".
fn settings_summary(changed: &[String]) -> String {
    let notes = !changed.is_empty() && changed.iter().all(|k| k == "shot" || k.starts_with("shot."));
    let mut labels: Vec<String> = Vec::new();
    for k in changed {
        let label = match k.as_str() {
            "duration" => "length",
            "fps" => "frame rate",
            "width" | "height" => "size",
            "order" => "film order",
            "meta" => "notes data",
            "shot" => "shot notes",
            "shot.number" => "number",
            "shot.action" => "action",
            "shot.dialogue" => "dialogue",
            "shot.camera" => if notes { "camera" } else { "camera notes" },
            "shot.notes" => "notes",
            "shot.status" => "status",
            c if c == "camera" || c.starts_with("camera.") => "camera",
            other => other,
        };
        if !labels.iter().any(|l| l == label) {
            labels.push(label.to_string());
        }
    }
    let what = if notes { "shot notes" } else { "scene settings" };
    if notes && labels == ["shot notes"] {
        return what.to_string();
    }
    format!("{what}: {}", shared::list_text(&labels, 8))
}

/// Scene props to set from top-level fields, `shot {…}` and `set {…}`, with
/// the request path each came from (for error locations).
fn collect_set(args: &Args) -> Result<(Map<String, Value>, HashMap<String, String>)> {
    let mut set = Map::new();
    let mut origin = HashMap::new();
    for key in ["name", "kind", "duration", "width", "height", "fps", "background"] {
        if let Some(v) = args.get(key) {
            set.insert(key.to_string(), v.clone());
            origin.insert(key.to_string(), key.to_string());
        }
    }
    if let Some(obj) = args.object("shot")? {
        Args::from_map(obj.clone()).only(SHOT_KEYS).map_err(|e| e.at("shot"))?;
        for (k, v) in obj {
            let path = format!("shot.{k}");
            set.insert(path.clone(), v.clone());
            origin.insert(path.clone(), path);
        }
    }
    if let Some(obj) = args.object("set")? {
        for (k, v) in obj {
            set.insert(k.clone(), v.clone());
            origin.insert(k.clone(), format!("set.{k}"));
        }
    }
    for (k, v) in &set {
        let range = match k.as_str() {
            "width" | "height" => Some((1, shared::MAX_SIDE)),
            "fps" => Some((1, shared::MAX_FPS)),
            "duration" => Some((1, shared::MAX_DURATION)),
            _ => None,
        };
        if let Some((lo, hi)) = range {
            let ok = crate::args::as_u32(v).is_some_and(|n| (lo..=hi).contains(&n));
            if !ok {
                let at = origin.get(k).cloned().unwrap_or_else(|| k.clone());
                return Err(KaerError::invalid(format!("{k} must be a whole number {lo}–{hi}, got {v}")).at(at));
            }
        }
    }
    Ok((set, origin))
}

/// Map `ops[0].set.<path>` (from the edit compiler) back to the request path.
fn relocate(mut err: KaerError, origin: &HashMap<String, String>) -> KaerError {
    let Some(at) = err.at.take() else { return err };
    let rest = at.strip_prefix("ops[0]").unwrap_or(&at).trim_start_matches('.');
    let path = rest.strip_prefix("set.").unwrap_or(rest);
    let mapped = origin
        .get(path)
        .cloned()
        .or_else(|| origin.iter().filter(|(k, _)| path.starts_with(k.as_str())).max_by_key(|(k, _)| k.len()).map(|(k, o)| format!("{o}{}", &path[k.len()..])));
    err.at = Some(mapped.unwrap_or_else(|| if rest.is_empty() { "set".to_string() } else { rest.to_string() }));
    err
}

// ───────────────────────────── delete / restore / reorder ─────────────────────────────

fn delete(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    only(args, &[])?;
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let Some(id) = shared::explicit_scene(e, &p, args)? else {
        return Err(missing("id").with_hint("name the scene to delete: scene {\"action\":\"delete\",\"id\":\"shot-02\"}"));
    };
    let live: Vec<String> = p.store.scenes()?.into_iter().map(|s| s.id).collect();
    let slot = p.slot(&id)?;
    {
        let _w = slot.write.lock();
        p.store.delete_scene(&id)?;
        p.forget_scene(&id);
    }
    e.sessions().forget_scene(&p.slug, &id);
    crate::views::forget_scene(e, &p.slug, &id);
    let pos = live.iter().position(|s| *s == id).unwrap_or(0);
    let rest: Vec<&String> = live.iter().filter(|s| **s != id).collect();
    let neighbour = rest.get(pos).or_else(|| rest.last()).map(|s| s.to_string());
    let focus = e.focus();
    if focus.project.as_deref() == Some(p.slug.as_str()) && focus.scene.as_deref() == Some(id.as_str()) {
        if let Some(n) = &neighbour {
            e.set_focus(Some(p.slug.clone()), Some(n.clone()), Some(0))?;
        }
    }
    e.emit(Event::SceneList { project: p.slug.clone() });
    let mut text = format!("deleted scene {id} (restore: scene {{\"action\":\"restore\",\"id\":\"{id}\"}})");
    if rest.is_empty() {
        text.push_str(" · the project has no scenes left");
    }
    Ok(ToolOutput::json(text, json!({ "id": id, "deleted": true, "scenes": rest })))
}

fn restore(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    only(args, &[])?;
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let Some((key, at)) = shared::scene_key(args)? else {
        return Err(missing("id").with_hint("scene {\"action\":\"restore\",\"id\":\"shot-02\"}; scene list shows deleted scenes"));
    };
    let deleted = p.store.deleted_scenes()?;
    let lower = key.to_lowercase();
    let by_name: Vec<&kaer_store::SceneInfo> = deleted.iter().filter(|s| s.name.to_lowercase() == lower).collect();
    let found = deleted.iter().find(|s| s.id == key).or(if by_name.len() == 1 { Some(by_name[0]) } else { None });
    let Some(found) = found else {
        let ids: Vec<&str> = deleted.iter().map(|s| s.id.as_str()).collect();
        let mut err = KaerError::not_found(format!("no deleted scene \"{key}\""));
        err = match kaer_core::props::suggest(key, &ids) {
            Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
            None if ids.is_empty() => err.with_hint("there are no deleted scenes"),
            None => err.with_hint(format!("deleted scenes: {}", ids.join(", "))),
        };
        return Err(err.at(at));
    };
    let id = found.id.clone();
    let info = p.store.restore_scene(&id)?;
    p.forget_scene(&id);
    crate::views::forget_scene(e, &p.slug, &id);
    e.emit(Event::SceneList { project: p.slug.clone() });
    let live = p.store.scenes()?;
    let pos = live.iter().position(|s| s.id == id).map(|i| i + 1).unwrap_or(live.len());
    let text = format!("restored scene {id}{} · position {pos} of {}", shared::name_part(&id, &info.name), live.len());
    Ok(ToolOutput::json(text, scene_json(&info)))
}

fn reorder(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    only(args, &["order"])?;
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let order = args.strings("order")?.ok_or_else(|| missing("order").with_hint("scene {\"action\":\"reorder\",\"order\":[\"shot-01\",\"shot-03\",\"shot-02\"]}"))?;
    let mut ids: Vec<String> = Vec::with_capacity(order.len());
    for (i, k) in order.iter().enumerate() {
        let id = e.find_scene_id(&p, k).map_err(|err| err.at(format!("order[{i}]")))?;
        if ids.contains(&id) {
            return Err(KaerError::invalid(format!("scene \"{id}\" is listed twice")).at(format!("order[{i}]")));
        }
        ids.push(id);
    }
    let infos = shared::reorder(&p, &ids)?;
    e.emit(Event::SceneList { project: p.slug.clone() });
    let all: Vec<String> = infos.iter().map(|s| s.id.clone()).collect();
    let text = format!("reordered {}: {}", p.slug, shared::list_text(&all, 40));
    Ok(ToolOutput::json(text, json!({ "project": p.slug, "order": all })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbering() {
        assert_eq!(numbered("shot-07", "shot"), Some(7));
        assert_eq!(numbered("shot-7a", "shot"), None);
        assert_eq!(numbered("shots-1", "shot"), None);
        assert_eq!(default_name("shot-07", SceneKind::Shot), "Shot 7");
        assert_eq!(default_name("rooftop", SceneKind::Shot), "rooftop");
    }

    #[test]
    fn relocates_compiler_paths() {
        let mut origin = HashMap::new();
        origin.insert("duration".to_string(), "duration".to_string());
        origin.insert("shot.status".to_string(), "shot.status".to_string());
        origin.insert("camera".to_string(), "set.camera".to_string());
        let e = relocate(KaerError::invalid("x").at("ops[0].set.shot.status"), &origin);
        assert_eq!(e.at.as_deref(), Some("shot.status"));
        let e = relocate(KaerError::invalid("x").at("ops[0].set.camera.zoom"), &origin);
        assert_eq!(e.at.as_deref(), Some("set.camera.zoom"));
        let e = relocate(KaerError::invalid("x").at("ops[0]"), &origin);
        assert_eq!(e.at.as_deref(), Some("set"));
    }
}

#[cfg(test)]
mod summary_tests {
    use super::settings_summary;

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn settings_read_as_words() {
        assert_eq!(settings_summary(&keys(&["shot.dialogue"])), "shot notes: dialogue");
        assert_eq!(settings_summary(&keys(&["shot.status", "shot.camera"])), "shot notes: status, camera");
        assert_eq!(settings_summary(&keys(&["duration", "fps", "width", "height"])), "scene settings: length, frame rate, size");
        assert_eq!(settings_summary(&keys(&["camera.x", "camera.zoom", "shot.camera"])), "scene settings: camera, camera notes");
        assert_eq!(settings_summary(&keys(&["shot"])), "shot notes");
        assert_eq!(settings_summary(&keys(&["background", "name"])), "scene settings: background, name");
    }
}
