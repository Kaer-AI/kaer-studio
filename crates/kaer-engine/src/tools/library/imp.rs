//! `library`: assets (imported images and audio), saved pieces (characters,
//! props: deep copies with their animation) and project palettes.

use crate::args::Args;
use crate::commit::{nodes_focus, rev_prefix, Change};
use crate::engine::Ctx;
use crate::media::{jobs::human_bytes, meta, net};
use crate::output::{Page, ToolOutput};
use crate::projects::ProjectState;
use base64::Engine as _;
use kaer_core::anim::evaluate;
use kaer_core::edit::{apply_edits, clone_subtree, EditOp};
use kaer_core::geom::{fmt_num, pivot_of, subtree_bounds, Rect};
use kaer_core::ids::{slugify, unique_id, valid_id};
use kaer_core::model::{now_ms, AssetKind, AssetMeta, LibraryItem, Node, NodeId, Palette, Scene, SceneKind, Swatch, Track};
use kaer_core::ops::{apply, Op};
use kaer_core::resolve::{resolve, resolve_parent};
use kaer_core::{KaerError, Result};
use kaer_render::{encode_png, RenderOptions};
use serde_json::{json, Map, Value};
use std::path::Path;

const KNOWN: &[&str] = &["list", "import", "place_asset", "save", "place", "delete", "palette", "palette_delete"];
const LIST_KEYS: &[&str] = &["action", "project", "kind", "offset"];
const IMPORT_KEYS: &[&str] = &["action", "project", "path", "url", "data", "mime", "name"];
const PLACE_ASSET_KEYS: &[&str] = &["action", "project", "scene", "asset", "x", "y", "anchor", "w", "h", "scale", "parent", "name", "expect_rev", "message"];
const SAVE_KEYS: &[&str] = &["action", "project", "scene", "target", "targets", "name", "tags", "notes", "item"];
const PLACE_KEYS: &[&str] = &["action", "project", "scene", "item", "x", "y", "anchor", "scale", "parent", "expect_rev", "message"];
const DELETE_KEYS: &[&str] = &["action", "project", "item"];
const PALETTE_KEYS: &[&str] = &["action", "project", "name", "colors"];
const PALETTE_DELETE_KEYS: &[&str] = &["action", "project", "name"];
/// Largest base64 import (decoded bytes).
const MAX_DATA: usize = 64 * 1024 * 1024;
/// Longest edge of library thumbnails.
const THUMB_EDGE: u32 = 256;
/// Most colours in one palette.
const MAX_COLORS: usize = 256;
/// Most lines of a listing in the text result.
const MAX_LIST_LINES: usize = 40;
/// Most renamed ids (and other roots) listed in a place result.
const MAX_RENAMED: usize = 8;

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("list")? {
        "list" => list(ctx, args),
        "import" => import(ctx, args),
        "place_asset" => place_asset(ctx, args),
        "save" => save(ctx, args),
        "place" => place(ctx, args),
        "delete" => delete(ctx, args),
        "palette" => palette(ctx, args),
        "palette_delete" => palette_delete(ctx, args),
        other => Err(crate::tools::bad_action(other, KNOWN)),
    }
}

// ───────────────────────────── list ─────────────────────────────

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(LIST_KEYS)?;
    let project = ctx.project(args)?;
    let kind = args.nonempty("kind")?;
    let want = |k: &str| kind.map(|x| x == k).unwrap_or(true);
    if let Some(k) = kind.filter(|k| !["items", "assets", "palettes"].contains(k)) {
        return Err(KaerError::invalid(format!("unknown kind \"{k}\"")).with_hint("use items, assets or palettes").at("kind"));
    }
    let page = Page::from_args(args, MAX_LIST_LINES, false)?;
    // the app shows every entry; agents get the page the text shows
    let person = ctx.caller.is_person();
    let mut lines = Vec::new();
    let mut data = Map::new();
    // the next page's call, in the same project when the call named one
    let next = |k: &str, o: usize| {
        let mut members = vec![("action", json!("list"))];
        if args.has("project") {
            members.push(("project", json!(project.slug)));
        }
        members.extend([("kind", json!(k)), ("offset", json!(o))]);
        crate::output::call_text("library", &members)
    };
    if want("items") {
        let items = project.store.library()?;
        lines.push(format!("{} item{}", items.len(), plural(items.len())));
        let shown = &items[page.range(items.len())];
        lines.extend(shown.iter().map(item_line));
        lines.extend(page.more(items.len(), |o| next("items", o)));
        let rows = if person { &items[..] } else { shown };
        data.insert("items".into(), Value::Array(rows.iter().map(item_json).collect()));
    }
    if want("assets") {
        let assets: Vec<AssetMeta> = project.store.list_assets(None)?.into_iter().filter(|a| a.kind != AssetKind::Tile).collect();
        lines.push(format!("{} asset{}", assets.len(), plural(assets.len())));
        let shown = &assets[page.range(assets.len())];
        lines.extend(shown.iter().map(asset_line));
        lines.extend(page.more(assets.len(), |o| next("assets", o)));
        data.insert("assets".into(), serde_json::to_value(if person { &assets[..] } else { shown })?);
    }
    if want("palettes") {
        let palettes = project.store.meta()?.palettes;
        lines.push(format!("{} palette{}", palettes.len(), plural(palettes.len())));
        let shown = &palettes[page.range(palettes.len())];
        lines.extend(shown.iter().map(palette_line));
        lines.extend(page.more(palettes.len(), |o| next("palettes", o)));
        data.insert("palettes".into(), serde_json::to_value(if person { &palettes[..] } else { shown })?);
    }
    Ok(ToolOutput::json(lines.join("\n"), Value::Object(data)))
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// Whole pixels for display; data keeps the exact numbers.
fn px(v: f64) -> String {
    fmt_num(v.round())
}

fn item_line(i: &LibraryItem) -> String {
    let mut s = format!("- {} \"{}\" · {} node{}", i.id, i.name, i.nodes.len(), plural(i.nodes.len()));
    if let Some(b) = i.bounds {
        s.push_str(&format!(" · {}x{}", px(b[2]), px(b[3])));
    }
    if !i.tracks.is_empty() {
        s.push_str(&format!(" · {} track{}", i.tracks.len(), plural(i.tracks.len())));
    }
    if !i.tags.is_empty() {
        s.push_str(&format!(" · {}", i.tags.join(", ")));
    }
    s
}

fn item_json(i: &LibraryItem) -> Value {
    json!({
        "id": i.id, "name": i.name, "tags": i.tags, "notes": i.notes, "roots": i.roots,
        "nodes": i.nodes.len(), "tracks": i.tracks.len(), "bounds": i.bounds, "thumb": i.thumb, "created": i.created,
    })
}

fn asset_line(a: &AssetMeta) -> String {
    let mut s = format!("- {} {} {}", a.hash, kind_name(a.kind), a.mime);
    if let (Some(w), Some(h)) = (a.width, a.height) {
        s.push_str(&format!(" {w}x{h}"));
    }
    if let Some(d) = a.duration_ms {
        s.push_str(&format!(" {:.1}s", d as f64 / 1000.0));
    }
    s.push_str(&format!(" {} \"{}\"", human_bytes(a.size), a.name));
    s
}

fn kind_name(k: AssetKind) -> &'static str {
    match k {
        AssetKind::Image => "image",
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
        AssetKind::Tile => "tile",
        AssetKind::File => "file",
    }
}

/// Colours named in a palette line before "+N more".
const PALETTE_COLORS: usize = 24;

fn palette_line(p: &Palette) -> String {
    let colors: Vec<String> = p.colors.iter().map(|c| match &c.name {
        Some(n) => format!("{n} {}", c.color),
        None => c.color.clone(),
    }).collect();
    format!("- {} \"{}\": {}", p.id, p.name, crate::tools::scene::shared::list_text(&colors, PALETTE_COLORS))
}

// ───────────────────────────── import ─────────────────────────────

fn import(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(IMPORT_KEYS)?;
    let project = ctx.project(args)?;
    let given: Vec<&str> = ["path", "url", "data"].into_iter().filter(|k| args.has(k)).collect();
    if given.len() != 1 {
        let msg = if given.is_empty() { "nothing to import".to_string() } else { format!("give one of path, url or data, not {}", given.join(" and ")) };
        return Err(KaerError::invalid(msg).with_hint("pass path (absolute file), url (http/https) or data (base64) with mime").at(given.get(1).copied().unwrap_or("path")));
    }
    let name = args.nonempty("name")?;
    let assets = project.store.assets();
    let mut asset = match given[0] {
        "path" => {
            let raw = args.req_str("path")?;
            let path = Path::new(raw.trim());
            if !path.is_absolute() {
                return Err(KaerError::invalid(format!("path must be absolute, got \"{raw}\"")).with_hint("pass a full path like /Users/me/refs/hana.png").at("path"));
            }
            // Checked before it is stored: a refused file never lands in assets/.
            assets
                .import_path_if(path, name, |p, file| check_media(p.kind, file, &p.mime, "path"))
                .map_err(|e| if e.at.is_some() { e } else { e.at("path") })?
        }
        // downloaded and pasted bytes are checked before they are stored, so
        // a refused file never lands in assets/
        "url" => {
            let url = args.req_str("url")?;
            ctx.progress(0.0, "downloading");
            let got = net::fetch(url, ctx.caller.is_person(), &ctx.cancel)?;
            let src = if got.name.is_empty() { "download".to_string() } else { got.name.clone() };
            let file = name.map(str::to_string).filter(|n| !n.is_empty()).unwrap_or_else(|| src.clone());
            // The kind comes from the bytes, the server's type and the URL's file name, not the name given.
            let probe = kaer_store::assets::probe(&got.bytes, &src, got.mime.as_deref());
            check_media(probe.kind, &file, &probe.mime, "url")?;
            let mut m = assets.put_bytes(&got.bytes, &file, Some(&probe.mime))?;
            m.source = Some(format!("url:{}", got.url));
            m
        }
        _ => {
            let (bytes, mime) = decode_data(args.req_str("data")?, args.nonempty("mime")?)?;
            let file = name.unwrap_or("import");
            let probe = kaer_store::assets::probe(&bytes, file, mime.as_deref());
            check_media(probe.kind, file, &probe.mime, "data")?;
            assets.put_bytes(&bytes, file, Some(&probe.mime))?
        }
    };
    check_media(asset.kind, &asset.name, &asset.mime, given[0])?;
    if let Some(n) = name {
        asset.name = n.to_string();
    }
    let existed = project.store.asset_meta(&asset.hash)?.is_some();
    let stored = project.store.record_asset(&asset)?;
    if !existed {
        meta::changed(ctx.engine, &project);
    }
    let mut text = format!("imported {} · {} {}", stored.hash, kind_name(stored.kind), stored.mime);
    if let (Some(w), Some(h)) = (stored.width, stored.height) {
        text.push_str(&format!(" {w}x{h}"));
    }
    if let Some(d) = stored.duration_ms {
        text.push_str(&format!(" {:.1}s", d as f64 / 1000.0));
    }
    text.push_str(&format!(" · {}", human_bytes(stored.size)));
    if existed {
        text.push_str(" (already in the project)");
    }
    let hint = match stored.kind {
        AssetKind::Image => format!("hint: library {{\"action\":\"place_asset\",\"asset\":\"{}\",\"x\":0,\"y\":0}} puts it in a scene", stored.hash),
        _ => format!("hint: film {{\"action\":\"audio_add\",\"asset\":\"{}\",\"start\":0}} puts it on the film", stored.hash),
    };
    let mut data = serde_json::to_value(&stored)?;
    data["existing"] = json!(existed);
    Ok(ToolOutput::json(text, data).with_line(hint))
}

/// Only images, audio and video are imported.
fn check_media(kind: AssetKind, name: &str, mime: &str, at: &str) -> Result<()> {
    if matches!(kind, AssetKind::Image | AssetKind::Audio | AssetKind::Video) {
        return Ok(());
    }
    Err(KaerError::invalid(format!("{} is not an image, audio or video file ({mime})", if name.is_empty() { "the file" } else { name }))
        .with_hint("import PNG, JPEG, WebP, GIF, SVG images or WAV/MP3/OGG/M4A audio; give mime for base64 data")
        .at(at))
}

/// Decode base64 (or a `data:` URI) into bytes and a MIME hint.
fn decode_data(raw: &str, mime: Option<&str>) -> Result<(Vec<u8>, Option<String>)> {
    let raw = raw.trim();
    let (body, uri_mime) = match raw.strip_prefix("data:").and_then(|r| r.split_once(',')) {
        Some((head, body)) => (body, head.split(';').next().filter(|m| !m.is_empty()).map(str::to_string)),
        None => (raw, None),
    };
    if body.len() / 4 * 3 > MAX_DATA + 3 {
        return Err(KaerError::invalid(format!("data is over {} MB", MAX_DATA / (1024 * 1024))).with_hint("save the file and import it with path").at("data"));
    }
    let clean: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.as_bytes()))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(clean.trim_end_matches('=').as_bytes()))
        .map_err(|e| KaerError::invalid(format!("data is not valid base64: {e}")).with_hint("pass standard base64 (A–Z, a–z, 0–9, +, /)").at("data"))?;
    if bytes.is_empty() {
        return Err(KaerError::invalid("data is empty").at("data"));
    }
    Ok((bytes, mime.map(str::to_string).or(uri_mime)))
}

// ───────────────────────────── place_asset ─────────────────────────────

/// An image node from an asset. `x`, `y` (default 0, 0) set its origin, which for
/// an image is its top-left (anchor origin or bbox); anchor center puts its centre there.
fn place_asset(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(PLACE_ASSET_KEYS)?;
    let project = ctx.project(args)?;
    let (_slot, scene) = ctx.scene(&project, args)?;
    let hash = args.req_str("asset")?.trim().to_ascii_lowercase();
    let (natural, label) = image_size(&project, &hash)?;
    let (w, h) = placed_size(args, natural, (scene.width, scene.height))?;
    let centred = anchor_arg(args)? == Anchor::Center;
    let x = args.f64("x")?.unwrap_or(0.0) - if centred { w / 2.0 } else { 0.0 };
    let y = args.f64("y")?.unwrap_or(0.0) - if centred { h / 2.0 } else { 0.0 };
    let parent = resolve_parent(&scene, args.nonempty("parent")?).map_err(|e| e.at("parent"))?;
    let name = args.nonempty("name")?.map(str::to_string).unwrap_or(label);
    let node = json!({"type": "image", "name": name, "asset": hash, "w": w, "h": h, "x": x, "y": y});
    let message = args.message()?;
    let (c, created) = ctx.engine.commit(ctx.caller, &project, &scene.id, args.expect_rev()?, message.as_deref(), |s| {
        let out = apply_edits(s, &[EditOp::Create { node, parent: parent.clone(), index: None, above: None, below: None }])?;
        let summary = format!("placed image {}", out.created.join(", "));
        let focus = nodes_focus(s, &out.created);
        Ok((Change::new(out.ops, out.inverse, summary).focus(focus).nodes(out.created.clone()), out.created))
    })?;
    let id = created.first().cloned().unwrap_or_default();
    let text = format!("{} · placed image {id} {}x{} at {},{}", rev_prefix(&c), fmt_num(w), fmt_num(h), fmt_num(x), fmt_num(y));
    Ok(ToolOutput::json(text, json!({"rev": c.rev, "created": created, "node": id, "bounds": [x, y, w, h]})))
}

/// Natural pixel size of an image asset and a default node name.
fn image_size(project: &ProjectState, hash: &str) -> Result<((f64, f64), String)> {
    if !kaer_store::assets::is_valid_hash(hash) {
        return Err(KaerError::invalid(format!("\"{hash}\" is not an asset hash")).with_hint("hashes are 32 hex characters; list them with library {\"action\":\"list\",\"kind\":\"assets\"}").at("asset"));
    }
    let meta = project.store.asset_meta(hash)?;
    if let Some(m) = &meta {
        if m.kind != AssetKind::Image {
            return Err(KaerError::invalid(format!("asset {hash} is {} ({}), not an image", kind_name(m.kind), m.mime))
                .with_hint("audio goes on the film: film {\"action\":\"audio_add\",\"asset\":\"…\"}")
                .at("asset"));
        }
    }
    let label = meta.as_ref().map(|m| file_stem(&m.name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "image".to_string());
    if let Some((Some(w), Some(h))) = meta.as_ref().map(|m| (m.width, m.height)) {
        return Ok(((w as f64, h as f64), label));
    }
    let bytes = project.assets.bytes(hash).map_err(|e| e.at("asset"))?;
    if let Ok((w, h)) = image::ImageReader::new(std::io::Cursor::new(bytes.as_slice())).with_guessed_format().map_err(|_| ()).and_then(|r| r.into_dimensions().map_err(|_| ())) {
        return Ok(((w as f64, h as f64), label));
    }
    match resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default()) {
        Ok(tree) => Ok(((tree.size().width() as f64, tree.size().height() as f64), label)),
        Err(_) => Err(KaerError::invalid(format!("asset {hash} is not an image the studio can read")).at("asset")),
    }
}

fn file_stem(name: &str) -> String {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Node size from `w`, `h` or `scale`; by default the natural size, shrunk to fit the scene.
fn placed_size(args: &Args, natural: (f64, f64), scene: (u32, u32)) -> Result<(f64, f64)> {
    let (nw, nh) = (natural.0.max(1.0), natural.1.max(1.0));
    let positive = |key: &str| -> Result<Option<f64>> {
        match args.f64(key)? {
            Some(v) if v <= 0.0 => Err(KaerError::invalid(format!("{key} must be > 0")).at(key)),
            v => Ok(v),
        }
    };
    let (w, h, scale) = (positive("w")?, positive("h")?, positive("scale")?);
    Ok(match (w, h, scale) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, _) => (w, w * nh / nw),
        (None, Some(h), _) => (h * nw / nh, h),
        (None, None, Some(s)) => (nw * s, nh * s),
        (None, None, None) => {
            let fit = (scene.0.max(1) as f64 / nw).min(scene.1.max(1) as f64 / nh).min(1.0);
            (nw * fit, nh * fit)
        }
    })
}

// ───────────────────────────── save ─────────────────────────────

fn save(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(SAVE_KEYS)?;
    let project = ctx.project(args)?;
    let (_slot, scene) = ctx.scene(&project, args)?;
    let mut targets = args.strings("targets")?.unwrap_or_default();
    if let Some(t) = args.nonempty("target")? {
        targets.insert(0, t.to_string());
    }
    if targets.is_empty() {
        return Err(KaerError::invalid("nothing to save").with_hint("pass targets: the node ids that make up the piece, e.g. [\"hana\"]").at("targets"));
    }
    let mut ids: Vec<NodeId> = Vec::new();
    for (i, t) in targets.iter().enumerate() {
        let id = resolve(&scene, t).map_err(|e| e.at(format!("targets[{i}]")))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    // A target inside another target is already part of it.
    let roots: Vec<NodeId> = ids.iter().filter(|id| !ids.iter().any(|o| o != *id && scene.is_ancestor(o, id))).cloned().collect();
    let piece = piece_scene(&scene, &roots)?;
    let name = args.nonempty("name")?.map(str::to_string).unwrap_or_else(|| scene.nodes[&roots[0]].name.clone());
    let id = match args.nonempty("item")? {
        Some(i) if valid_id(i) => i.to_string(),
        Some(i) => return Err(KaerError::invalid(format!("\"{i}\" is not a valid item id")).with_hint("use letters, digits, - and _").at("item")),
        None => item_id_for(&project.store.library()?, &name),
    };
    let previous = project.store.library().ok().and_then(|all| all.into_iter().find(|i| i.id == id));
    let bounds = piece_bounds(&piece);
    let thumb = thumbnail(ctx, &project, &piece, bounds, &id);
    let item = LibraryItem {
        id: id.clone(),
        name: name.clone(),
        tags: args.strings("tags")?.unwrap_or_else(|| previous.as_ref().map(|p| p.tags.clone()).unwrap_or_default()),
        notes: args.str("notes")?.map(str::to_string).unwrap_or_else(|| previous.as_ref().map(|p| p.notes.clone()).unwrap_or_default()),
        roots: piece.roots.clone(),
        nodes: piece.nodes.clone(),
        tracks: piece.tracks.clone(),
        bounds: bounds.map(|b| b.to_array()),
        thumb,
        created: previous.as_ref().map(|p| p.created).unwrap_or_else(now_ms),
    };
    project.store.put_library_item(&item)?;
    meta::changed(ctx.engine, &project);
    let mut text = format!("saved item {} \"{}\" · {} node{}", item.id, item.name, item.nodes.len(), plural(item.nodes.len()));
    if let Some(b) = item.bounds {
        text.push_str(&format!(" · {}x{}", px(b[2]), px(b[3])));
    }
    if !item.tracks.is_empty() {
        text.push_str(&format!(" · {} track{}", item.tracks.len(), plural(item.tracks.len())));
    }
    if previous.is_some() {
        text.push_str(" (replaced the earlier version)");
    }
    // x, y in the hint: where the first root's origin was saved (a rig's feet),
    // so following it lands the piece where it stood rather than off the frame.
    let origin = piece.roots.first().map(|r| root_at(&piece, r, 0).pos).unwrap_or_default();
    let hint = format!("hint: library {{\"action\":\"place\",\"item\":\"{}\",\"scene\":\"…\",\"x\":{},\"y\":{}}}", item.id, px(origin[0]), px(origin[1]));
    Ok(ToolOutput::json(text, json!({"item": item_json(&item)})).with_line(hint))
}

/// The id a `save` without `item` writes to: the item already saved under
/// this name (case-insensitive) is replaced; any other name gets a fresh id,
/// so names that slug alike ("Hana" / "Hana!", or non-Latin names) never
/// overwrite each other.
fn item_id_for(items: &[LibraryItem], name: &str) -> String {
    if let Some(same) = items.iter().find(|i| i.name.eq_ignore_ascii_case(name)) {
        return same.id.clone();
    }
    unique_id(&slug_base(name, "item"), |c| items.iter().any(|i| i.id == c))
}

/// `slugify(name)`, or `fallback` when the name has no ASCII letters or digits
/// (slugify would give the meaningless "node").
fn slug_base(name: &str, fallback: &str) -> String {
    if name.chars().any(|c| c.is_ascii_alphanumeric()) {
        slugify(name)
    } else {
        fallback.to_string()
    }
}

/// A scene holding deep copies of `roots` (with their tracks) and nothing else.
fn piece_scene(scene: &Scene, roots: &[NodeId]) -> Result<Scene> {
    let mut piece = Scene::new("piece", "piece", SceneKind::Still, scene.width, scene.height, scene.fps);
    piece.background = None;
    piece.duration = scene.duration;
    for (i, root) in roots.iter().enumerate() {
        let (nodes, tracks, _) = clone_subtree(scene, root, &piece).map_err(|e| e.at(format!("targets[{i}]")))?;
        let index = piece.roots.len();
        apply(&mut piece, &Op::Insert { nodes, parent: None, index, tracks })?;
    }
    Ok(piece)
}

/// Union of the roots' bounds in their parent space.
fn piece_bounds(piece: &Scene) -> Option<Rect> {
    piece.roots.iter().filter_map(|r| subtree_bounds(piece, r)).reduce(|a, b| a.union(&b))
}

/// A small transparent PNG of the piece at frame 0, stored as an (unlisted) asset.
fn thumbnail(ctx: &Ctx, project: &ProjectState, piece: &Scene, bounds: Option<Rect>, id: &str) -> Option<String> {
    let b = bounds.filter(|b| b.w > 0.0 && b.h > 0.0)?.inflate(4.0);
    let width = if b.w >= b.h { THUMB_EDGE } else { ((THUMB_EDGE as f64 * b.w / b.h).round() as u32).max(1) };
    let opts = RenderOptions { width: Some(width), max_size: Some(THUMB_EDGE), region: Some(b.to_array()), transparent: true, camera: false, ..RenderOptions::default() };
    let ev = evaluate(piece, 0.0);
    let img = match ctx.engine.renderer().render(&ev, &*project.assets, &opts) {
        Ok(img) => img,
        Err(e) => {
            tracing::warn!(error = %e, "library thumbnail failed");
            return None;
        }
    };
    project.store.assets().put_bytes(&encode_png(&img), &format!("{id}-thumb.png"), Some("image/png")).ok().map(|m| m.hash)
}

// ───────────────────────────── place ─────────────────────────────

fn place(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(PLACE_KEYS)?;
    let project = ctx.project(args)?;
    let item = find_item(&project, args.req_str("item")?)?;
    let (_slot, scene) = ctx.scene(&project, args)?;
    let parent = resolve_parent(&scene, args.nonempty("parent")?).map_err(|e| e.at("parent"))?;
    let scale = args.f64("scale")?.unwrap_or(1.0);
    if !(scale > 0.0 && scale <= 100.0) {
        return Err(KaerError::invalid("scale must be > 0 (1 = saved size)").at("scale"));
    }
    let anchor = anchor_arg(args)?;
    let source = item_scene(&item, &scene);
    let fit = Fit::solve(&source, item.bounds, anchor, scale, [args.f64("x")?, args.f64("y")?]);
    let message = args.message()?;
    let (c, placed) = ctx.engine.commit(ctx.caller, &project, &scene.id, args.expect_rev()?, message.as_deref(), |work| {
        let placed = insert_piece(work, &source, parent.as_deref(), &fit)?;
        let summary = format!("placed {} from the library", item.name);
        let focus = nodes_focus(work, &placed.created);
        let change = Change::new(placed.ops.clone(), placed.inverse.clone(), summary).focus(focus).nodes(placed.created.clone());
        Ok((change, placed))
    })?;
    // The first root as it stands at frame 0.
    let pose = source.roots.first().map(|r| root_at(&source, r, 0)).unwrap_or_default();
    let (x, y) = (fit.pos(0, pose.pos[0], pose.pivot[0]), fit.pos(1, pose.pos[1], pose.pivot[1]));
    let (sx, sy) = (snap(pose.scale[0] * scale), snap(pose.scale[1] * scale));
    let root = placed.created.first().cloned().unwrap_or_default();
    let n = placed.ids.len();
    // The root's resulting scale, left out when it is 1.
    let shown = match (sx == 1.0 && sy == 1.0, sx == sy) {
        (true, _) => String::new(),
        (false, true) => format!(" ×{}", fmt_num(sx)),
        (false, false) => format!(" ×{},{}", fmt_num(sx), fmt_num(sy)),
    };
    let others = if placed.created.len() > 1 { format!(", other roots {}", capped(&placed.created[1..])) } else { String::new() };
    let mut text = format!("{} · placed {}: root {root} at {},{}{shown} ({n} node{}{others})", rev_prefix(&c), item.id, fmt_num(x), fmt_num(y), plural(n));
    let bounds = item.bounds.map(|b| fit.rect(b));
    if let Some(b) = bounds {
        text.push_str(&format!(" · bounds [{}]", b.iter().map(|v| px(*v)).collect::<Vec<_>>().join(",")));
    }
    let renamed: Vec<&(NodeId, NodeId)> = placed.ids.iter().filter(|(a, b)| a != b).collect();
    let mut data = json!({
        "rev": c.rev, "item": item.id, "root": root, "x": x, "y": y, "scale": sx, "anchor": anchor.name(), "roots": placed.created,
        "created": placed.created, "ids": id_map(placed.ids.iter()), "renamed": id_map(renamed.iter().copied()), "bounds": bounds,
    });
    if sx != sy {
        data["scale_y"] = json!(sy);
    }
    let mut out = ToolOutput::json(text, data);
    if !renamed.is_empty() {
        let pairs: Vec<String> = renamed.iter().map(|(a, b)| format!("{a}→{b}")).collect();
        out = out.with_line(format!("renamed (ids were taken): {}", capped(&pairs)));
    }
    Ok(out)
}

/// The first [`MAX_RENAMED`] entries joined with ", ", then " +N more".
fn capped(entries: &[String]) -> String {
    let mut s = entries.iter().take(MAX_RENAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
    if entries.len() > MAX_RENAMED {
        s.push_str(&format!(" +{} more", entries.len() - MAX_RENAMED));
    }
    s
}

/// Old → new ids as a JSON object.
fn id_map<'a>(pairs: impl Iterator<Item = &'a (NodeId, NodeId)>) -> Map<String, Value> {
    pairs.map(|(a, b)| (a.clone(), json!(b))).collect()
}

/// What `x`, `y` put in place: the first root's origin (its own x, y: a rig's
/// root sits at the feet), the saved bounds' top-left, or their centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    Origin,
    Bbox,
    Center,
}

impl Anchor {
    fn name(self) -> &'static str {
        match self {
            Anchor::Origin => "origin",
            Anchor::Bbox => "bbox",
            Anchor::Center => "center",
        }
    }
}

/// `anchor` (default origin).
fn anchor_arg(args: &Args) -> Result<Anchor> {
    match args.nonempty("anchor")? {
        None | Some("origin") => Ok(Anchor::Origin),
        Some("bbox") => Ok(Anchor::Bbox),
        Some("center") => Ok(Anchor::Center),
        Some(other) => Err(KaerError::invalid(format!("unknown anchor \"{other}\"")).with_hint("use origin (root x, y), bbox (bounds top-left) or center").at("anchor")),
    }
}

/// A library item by exact id, else by name (any case), with a did-you-mean hint.
fn find_item(project: &ProjectState, key: &str) -> Result<LibraryItem> {
    let key = key.trim();
    let all = project.store.library()?;
    if let Some(i) = all.iter().find(|i| i.id == key).or_else(|| all.iter().find(|i| i.name.eq_ignore_ascii_case(key))) {
        return Ok(i.clone());
    }
    let ids: Vec<&str> = all.iter().map(|i| i.id.as_str()).collect();
    let err = KaerError::not_found(format!("no library item \"{key}\"")).at("item");
    Err(match kaer_core::props::suggest(key, &ids) {
        Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
        None if ids.is_empty() => err.with_hint("the library is empty; save a piece with library {\"action\":\"save\",\"targets\":[…],\"name\":\"…\"}"),
        None => err.with_hint(format!("items: {}", ids.join(", "))),
    })
}

/// The item as a scene to clone from.
fn item_scene(item: &LibraryItem, like: &Scene) -> Scene {
    let mut s = Scene::new("library", &item.name, SceneKind::Still, like.width, like.height, like.fps);
    s.roots = item.roots.clone();
    s.nodes = item.nodes.clone();
    s.tracks = item.tracks.clone();
    s
}

/// What placing a piece applied.
#[derive(Clone, Debug, Default)]
struct Placed {
    ops: Vec<Op>,
    inverse: Vec<Op>,
    /// New top-level node ids: the copied roots.
    created: Vec<NodeId>,
    /// Old → new id of every copied node.
    ids: Vec<(NodeId, NodeId)>,
}

/// Copy the item's roots into `work` (on top of `parent`'s children), each root
/// taking `fit` in its own props: no wrapper group. Copies keep their ids where
/// those are free in `work` (else `id-2`…), so only clashing nodes are renamed.
fn insert_piece(work: &mut Scene, source: &Scene, parent: Option<&str>, fit: &Fit) -> Result<Placed> {
    let mut placed = Placed::default();
    let mut inverse = Vec::new();
    for old in &source.roots {
        let (mut nodes, mut tracks, map) = clone_subtree(source, old, work)?;
        let Some(root) = nodes.first_mut() else { continue };
        fit.root(root, &mut tracks, |frame| root_at(source, old, frame).pivot);
        let new_root = root.id.clone();
        let index = work.children_of(parent).len();
        let op = Op::Insert { nodes, parent: parent.map(str::to_string), index, tracks };
        inverse.push(apply(work, &op)?);
        placed.ops.push(op);
        placed.created.push(new_root);
        placed.ids.extend(map);
    }
    inverse.reverse();
    placed.inverse = inverse;
    Ok(placed)
}

/// The uniform map `q → scale·q + t` (parent space) a placement applies to the piece.
/// Roots take it in their own props: `x` becomes `scale·x + t + (scale − 1)·pivot`
/// and the scales are multiplied, so each root scales about its own pivot and its
/// content lands exactly where the map sends it (rotation is unchanged).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    scale: f64,
    t: [f64; 2],
}

impl Fit {
    /// The map that puts the anchor's point at `at`; an axis left out keeps the
    /// saved point (so the piece scales about it). Without saved bounds, bbox and
    /// center fall back to the origin.
    fn solve(source: &Scene, bounds: Option<[f64; 4]>, anchor: Anchor, scale: f64, at: [Option<f64>; 2]) -> Fit {
        let origin = source.roots.first().map(|r| root_at(source, r, 0)).unwrap_or_default();
        let mut t = [0.0; 2];
        for (i, ti) in t.iter_mut().enumerate() {
            let point = match (anchor, bounds) {
                (Anchor::Bbox, Some(b)) => Some(b[i]),
                (Anchor::Center, Some(b)) => Some(b[i] + b[i + 2] / 2.0),
                _ => None,
            };
            *ti = match point {
                Some(p) => at[i].unwrap_or(p) - scale * p,
                // The root's new x (see `pos`) equals the requested one.
                None => at[i].unwrap_or(origin.pos[i]) - scale * origin.pos[i] - (scale - 1.0) * origin.pivot[i],
            };
        }
        Fit { scale, t }
    }

    /// A root's position on `axis` (0 = x, 1 = y) given its pivot on that axis.
    fn pos(&self, axis: usize, v: f64, pivot: f64) -> f64 {
        snap(self.scale * v + self.t[axis] + (self.scale - 1.0) * pivot)
    }

    /// Bounds `[x, y, w, h]` after the map.
    fn rect(&self, b: [f64; 4]) -> [f64; 4] {
        let s = self.scale;
        [snap(s * b[0] + self.t[0]), snap(s * b[1] + self.t[1]), snap(s * b[2]), snap(s * b[3])]
    }

    /// Apply to a copied root and its keys (tracks already retargeted to `root.id`):
    /// x/y keys like the static x/y, using the pivot at each key's frame
    /// (`pivot_at`: pivots can be keyed); scale keys multiplied.
    fn root(&self, root: &mut Node, tracks: &mut [Track], pivot_at: impl Fn(u32) -> [f64; 2]) {
        let p = pivot_of(root);
        root.x = self.pos(0, root.x, p[0]);
        root.y = self.pos(1, root.y, p[1]);
        root.scale_x = snap(root.scale_x * self.scale);
        root.scale_y = snap(root.scale_y * self.scale);
        for t in tracks.iter_mut().filter(|t| t.target == root.id) {
            let axis = match t.prop.as_str() {
                "x" => Some(0),
                "y" => Some(1),
                "scale" | "scale_x" | "scale_y" => None,
                _ => continue,
            };
            for k in &mut t.keys {
                let Some(v) = k.value.as_f64() else { continue };
                let v = match axis {
                    Some(a) => self.pos(a, v, if self.scale == 1.0 { 0.0 } else { pivot_at(k.frame)[a] }),
                    None => snap(v * self.scale),
                };
                k.value = json!(v);
            }
        }
    }
}

/// A root's position, pivot and scale at `frame` (all can be keyed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pose {
    pos: [f64; 2],
    pivot: [f64; 2],
    scale: [f64; 2],
}

fn root_at(source: &Scene, id: &str, frame: u32) -> Pose {
    let ev = evaluate(source, frame as f64);
    ev.nodes.get(id).map(|n| Pose { pos: [n.x, n.y], pivot: pivot_of(n), scale: [n.scale_x, n.scale_y] }).unwrap_or_default()
}

/// Drop float noise (`760.0000000001` → `760`).
fn snap(v: f64) -> f64 {
    if v.is_finite() {
        (v * 1e9).round() / 1e9
    } else {
        v
    }
}

// ───────────────────────────── delete ─────────────────────────────

fn delete(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(DELETE_KEYS)?;
    let project = ctx.project(args)?;
    let item = find_item(&project, args.req_str("item")?)?;
    project.store.delete_library_item(&item.id)?;
    meta::changed(ctx.engine, &project);
    Ok(ToolOutput::json(format!("deleted item {} \"{}\"", item.id, item.name), json!({"deleted": item.id})))
}

// ───────────────────────────── palettes ─────────────────────────────

fn palette(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(PALETTE_KEYS)?;
    let project = ctx.project(args)?;
    let name = args.nonempty("name")?.ok_or_else(|| crate::args::missing("name"))?.to_string();
    let colors = parse_colors(args)?;
    let (pal, created) = meta::update(ctx.engine, &project, |m| {
        let by_id = m.palettes.iter().position(|p| p.id == name);
        let pos = by_id.or_else(|| palette_named(&m.palettes, &name));
        let (id, label) = match pos {
            // Matched by id: the palette keeps its name.
            Some(i) if by_id.is_some() => (m.palettes[i].id.clone(), m.palettes[i].name.clone()),
            Some(i) => (m.palettes[i].id.clone(), name.clone()),
            None => (unique_id(&slug_base(&name, "palette"), |c| m.palettes.iter().any(|p| p.id == c)), name.clone()),
        };
        let pal = Palette { id, name: label, colors: colors.clone() };
        match pos {
            Some(i) => m.palettes[i] = pal.clone(),
            None => m.palettes.push(pal.clone()),
        }
        Ok((pal, pos.is_none()))
    })?;
    let text = format!("palette {} \"{}\" · {} colour{} ({})", pal.id, pal.name, pal.colors.len(), plural(pal.colors.len()), if created { "created" } else { "replaced" });
    Ok(ToolOutput::json(text, json!({"palette": pal, "created": created})))
}

/// The palette whose name is `name` (any case). Callers try an exact id first,
/// so a palette named like another one's id never shadows it.
fn palette_named(palettes: &[Palette], name: &str) -> Option<usize> {
    palettes.iter().position(|p| p.name.eq_ignore_ascii_case(name))
}

fn parse_colors(args: &Args) -> Result<Vec<Swatch>> {
    let list = args.array("colors")?.ok_or_else(|| crate::args::missing("colors"))?;
    if list.is_empty() || list.len() > MAX_COLORS {
        return Err(KaerError::invalid(format!("a palette holds 1–{MAX_COLORS} colours")).at("colors"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        let at = format!("colors[{i}]");
        let (name, color) = match v {
            Value::String(c) => (None, c.as_str()),
            Value::Object(o) => {
                if let Some(k) = o.keys().find(|k| *k != "name" && *k != "color") {
                    return Err(KaerError::invalid(format!("unknown field \"{k}\"")).with_hint("a swatch is \"#hex\" or {\"name\": …, \"color\": …}").at(format!("{at}.{k}")));
                }
                let color = o.get("color").and_then(Value::as_str).ok_or_else(|| KaerError::invalid("missing \"color\"").at(format!("{at}.color")))?;
                (o.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string), color)
            }
            _ => return Err(KaerError::invalid("expected \"#hex\" or {name, color}").at(at)),
        };
        let color = kaer_core::color::normalize(color).map_err(|e| e.at(at.as_str()))?;
        out.push(Swatch { name, color });
    }
    Ok(out)
}

fn palette_delete(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(PALETTE_DELETE_KEYS)?;
    let project = ctx.project(args)?;
    let name = args.nonempty("name")?.ok_or_else(|| crate::args::missing("name"))?.to_string();
    let removed = meta::update(ctx.engine, &project, |m| {
        let pos = m.palettes.iter().position(|p| p.id == name).or_else(|| palette_named(&m.palettes, &name));
        match pos {
            Some(i) => Ok(m.palettes.remove(i)),
            None => {
                let names: Vec<&str> = m.palettes.iter().map(|p| p.id.as_str()).collect();
                let err = KaerError::not_found(format!("no palette \"{name}\"")).at("name");
                Err(match kaer_core::props::suggest(&name, &names) {
                    Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
                    None => err.with_hint(if names.is_empty() { "the project has no palettes".to_string() } else { format!("palettes: {}", names.join(", ")) }),
                })
            }
        }
    })?;
    Ok(ToolOutput::json(format!("deleted palette {} \"{}\"", removed.id, removed.name), json!({"deleted": removed.id})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_forms() {
        let (b, m) = decode_data("data:image/png;base64,aGVsbG8=", None).unwrap();
        assert_eq!(b, b"hello");
        assert_eq!(m.as_deref(), Some("image/png"));
        assert_eq!(decode_data("aGVs\nbG8", Some("audio/wav")).unwrap().0, b"hello");
        assert_eq!(decode_data("***", None).unwrap_err().at.as_deref(), Some("data"));
    }

    #[test]
    fn a_fit_scales_each_root_about_its_pivot() {
        let key = |frame: u32, v: f64| kaer_core::model::Key { frame, value: json!(v), ease: Default::default() };
        let mut root: Node = serde_json::from_value(json!({"id": "a", "name": "a", "type": "rect", "x": 10, "y": 20, "w": 40, "h": 20})).unwrap();
        let mut tracks = vec![
            Track { target: "a".into(), prop: "x".into(), keys: vec![key(0, 10.0), key(12, 30.0)] },
            Track { target: "a".into(), prop: "scale".into(), keys: vec![key(0, 1.0), key(12, 2.0)] },
            Track { target: "a".into(), prop: "rotate".into(), keys: vec![key(0, 5.0)] },
        ];
        // ×2, then shifted so the rect's x lands at 100 (its pivot is its centre: 20, 10).
        let fit = Fit { scale: 2.0, t: [100.0 - 2.0 * 10.0 - 20.0, 0.0] };
        fit.root(&mut root, &mut tracks, |_| [20.0, 10.0]);
        assert_eq!((root.x, root.y, root.scale_x, root.scale_y), (100.0, 50.0, 2.0, 2.0));
        let values = |t: &Track| t.keys.iter().map(|k| k.value.as_f64().unwrap()).collect::<Vec<_>>();
        assert_eq!(values(&tracks[0]), [100.0, 140.0]);
        assert_eq!(values(&tracks[1]), [2.0, 4.0]);
        assert_eq!(values(&tracks[2]), [5.0], "rotation is untouched");
        assert_eq!(fit.rect([0.0, 0.0, 10.0, 5.0]), [60.0, 0.0, 20.0, 10.0]);
    }
}
