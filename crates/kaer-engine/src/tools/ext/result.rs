//! An external tool's result as a Kaer tool output: text passes through,
//! images and audio become project assets (images are also returned to the
//! model, at most 768 px), and `place` drops images into a scene as image
//! nodes in one commit.

use crate::args::{truncate_chars, Args};
use crate::commit::{rev_prefix, Change, Committed};
use crate::engine::Ctx;
use crate::events::Event;
use crate::output::{ImageOut, ToolOutput};
use crate::projects::ProjectState;
use crate::tools::scene::shared::plural;
use base64::Engine as _;
use kaer_core::edit::{apply_edits, EditOp};
use kaer_core::model::AssetMeta;
use kaer_core::{KaerError, Result};
use kaer_mcp::{CallToolResult, Content, ResourceContents};
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// Longest external text passed through.
const MAX_TEXT_CHARS: usize = 12_000;
/// Longest edge of images returned to the model.
const MODEL_IMAGE_PX: u32 = 768;
/// Largest media item accepted from a server.
const MAX_MEDIA_BYTES: usize = 64 * 1024 * 1024;
/// Offset between several placed images.
const CASCADE_PX: f64 = 24.0;

/// The connection a result came from: its id (for arguments and asset
/// sources) and the name results show (see `ExtState::label`).
pub(crate) struct Who {
    pub id: String,
    pub label: String,
}

/// Where `place` puts returned images.
pub(crate) struct Placement {
    pub project: Arc<ProjectState>,
    pub scene: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub w: Option<f64>,
    pub h: Option<f64>,
}

/// Prefix an error's `at` with `place` (`place.scene`, `place.w`, …).
fn under_place(e: KaerError) -> KaerError {
    e.at("place")
}

impl Placement {
    /// Check `place {scene, x, y, w, h}` and resolve its project and scene.
    pub(crate) fn resolve(ctx: &Ctx, args: &Args, place: &Map<String, Value>) -> Result<Placement> {
        let p = Args::from_map(place.clone());
        p.only(&["scene", "x", "y", "w", "h"]).map_err(under_place)?;
        let project = ctx.project(args)?;
        let (_, doc) = ctx.engine.resolve_scene(ctx.caller, &project, p.str("scene").map_err(under_place)?).map_err(under_place)?;
        let size = |key: &str| -> Result<Option<f64>> {
            match p.f64(key).map_err(under_place)? {
                Some(v) if v <= 0.0 => Err(KaerError::invalid(format!("{key} must be > 0")).at(format!("place.{key}"))),
                other => Ok(other),
            }
        };
        Ok(Placement {
            scene: doc.id.clone(),
            x: p.f64("x").map_err(under_place)?,
            y: p.f64("y").map_err(under_place)?,
            w: size("w")?,
            h: size("h")?,
            project,
        })
    }
}

/// A decoded media item from the result.
pub(crate) struct Media {
    pub kind: &'static str,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// The result's content, sorted into text, media and notes.
#[derive(Default)]
pub(crate) struct Mapped {
    pub text: String,
    pub media: Vec<Media>,
    pub notes: Vec<String>,
    pub links: Vec<String>,
}

fn decode(b64: &str) -> Option<Vec<u8>> {
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(clean.as_bytes()).ok().filter(|b| !b.is_empty() && b.len() <= MAX_MEDIA_BYTES)
}

fn media_kind(mime: &str) -> Option<&'static str> {
    if mime.starts_with("image/") {
        Some("image")
    } else if mime.starts_with("audio/") {
        Some("audio")
    } else {
        None
    }
}

/// Sort `res.content` into text, media (decoded) and notes.
pub(crate) fn map_content(res: &CallToolResult) -> Mapped {
    let mut out = Mapped::default();
    let mut texts: Vec<String> = Vec::new();
    for c in &res.content {
        match c {
            Content::Text(t) => texts.push(t.text.clone()),
            Content::Image(m) | Content::Audio(m) => {
                let kind = if matches!(c, Content::Image(_)) { "image" } else { "audio" };
                match decode(&m.data) {
                    Some(bytes) => out.media.push(Media { kind, mime: m.mime_type.clone(), bytes }),
                    None => out.notes.push(format!("an {kind} in the result could not be decoded")),
                }
            }
            Content::ResourceLink(l) => {
                texts.push(format!("link: {} ({})", l.uri, l.name));
                out.links.push(l.uri.clone());
            }
            Content::Resource(r) => match &r.resource {
                ResourceContents::Text { uri, text, .. } => texts.push(format!("resource {uri}:\n{text}")),
                ResourceContents::Blob { uri, mime_type, blob } => {
                    let mime = mime_type.clone().unwrap_or_else(|| "application/octet-stream".into());
                    match (media_kind(&mime), decode(blob)) {
                        (Some(kind), Some(bytes)) => out.media.push(Media { kind, mime, bytes }),
                        (_, Some(bytes)) => out.notes.push(format!("binary resource {uri} ({mime}, {} bytes) not shown", bytes.len())),
                        (_, None) => out.notes.push(format!("resource {uri} could not be decoded")),
                    }
                }
            },
            Content::Unknown(v) => {
                let kind = v.get("type").and_then(Value::as_str).unwrap_or("unknown");
                out.notes.push(format!("content of type {kind} not shown"));
            }
        }
    }
    if texts.is_empty() && out.media.is_empty() {
        if let Some(s) = &res.structured_content {
            texts.push(truncate_chars(&s.to_string(), 4000));
        }
    }
    out.text = truncate_chars(texts.join("\n").trim(), MAX_TEXT_CHARS);
    out
}

/// Turn a successful (or failed) MCP result into the tool output. Text and
/// history name the connection by its label; arguments in hints use its id.
pub(crate) fn finish(ctx: &Ctx, who: &Who, tool: &str, res: CallToolResult, project: Option<&ProjectState>, placement: Option<&Placement>) -> Result<ToolOutput> {
    let (server, label) = (who.id.as_str(), who.label.as_str());
    let mapped = map_content(&res);
    if res.is_error() {
        let msg = if mapped.text.is_empty() { "no details".to_string() } else { truncate_chars(&mapped.text.replace('\n', " "), 600) };
        return Err(KaerError::io(format!("{label}/{tool} failed: {msg}"))
            .at("tool")
            .with_hint(format!("ext {{\"action\":\"describe\",\"server\":\"{server}\",\"tool\":\"{tool}\"}} shows the arguments")));
    }
    let mut warnings: Vec<String> = mapped.notes.clone();
    let assets = save_media(ctx, who, tool, &mapped.media, project, &mut warnings)?;
    let images: Vec<&AssetMeta> = assets.iter().filter(|a| a.mime.starts_with("image/")).collect();
    let mut out = ToolOutput::default();
    for m in mapped.media.iter().filter(|m| m.kind == "image") {
        match crate::assistant::images::fit(&m.bytes, MODEL_IMAGE_PX) {
            Some(f) => out.images.push(ImageOut { mime: f.mime, bytes: f.bytes }),
            None => warnings.push(format!("an image ({}) could not be decoded for viewing", m.mime)),
        }
    }
    let placed = match (placement, images.is_empty()) {
        (Some(p), false) => Some(place(ctx, label, tool, p, &images)?),
        (Some(_), true) => {
            warnings.push("nothing to place: the result had no images".into());
            None
        }
        (None, _) => None,
    };

    let mut head = format!("{label}/{tool} ok");
    if !assets.is_empty() {
        let hashes: Vec<String> = assets.iter().take(4).map(|a| a.hash.clone()).collect();
        let more = if assets.len() > 4 { format!(" +{}", assets.len() - 4) } else { String::new() };
        let kinds = if images.len() == assets.len() { plural(images.len(), "image") } else { plural(assets.len(), "file") };
        head.push_str(&format!(" · {kinds} → asset {}{more}", hashes.join(", ")));
    }
    if let Some((c, nodes, scene)) = &placed {
        head = format!("{} · {head} · placed {} in {scene}", rev_prefix(c), nodes.join(", "));
    }
    out.text = head;
    out = out.with_warnings(&warnings);
    if !mapped.text.is_empty() {
        out = out.with_line(&mapped.text);
    }
    if !assets.is_empty() && placed.is_none() && !images.is_empty() {
        out = out.with_line("hint: library {\"action\":\"place_asset\",\"asset\":\"…\"} or call again with place puts an image in a scene");
    }
    let asset_rows: Vec<Value> = assets
        .iter()
        .map(|a| json!({ "hash": a.hash, "kind": a.kind, "mime": a.mime, "name": a.name, "width": a.width, "height": a.height }))
        .collect();
    out.data = json!({
        "server": server,
        "server_name": label,
        "tool": tool,
        "assets": asset_rows,
        "placed": placed.as_ref().map(|(c, nodes, scene)| json!({ "scene": scene, "rev": c.rev, "nodes": nodes })),
        "links": mapped.links,
        "structured": res.structured_content,
    });
    Ok(out)
}

/// Store media as project assets named after the connection's label (source
/// `ext:<id>/<tool>`).
fn save_media(ctx: &Ctx, who: &Who, tool: &str, media: &[Media], project: Option<&ProjectState>, warnings: &mut Vec<String>) -> Result<Vec<AssetMeta>> {
    if media.is_empty() {
        return Ok(Vec::new());
    }
    let Some(project) = project else {
        warnings.push("no project open: media not saved as assets (open or create a project first)".into());
        return Ok(Vec::new());
    };
    let source = format!("ext:{}/{tool}", who.id);
    let stem = kaer_mcp::hub::slugify(&who.label);
    let mut out = Vec::with_capacity(media.len());
    for (i, m) in media.iter().enumerate() {
        let name = if media.len() == 1 { format!("{stem}-{tool}") } else { format!("{stem}-{tool}-{}", i + 1) };
        out.push(project.store.import_bytes(&m.bytes, &name, Some(&m.mime), Some(&source))?);
    }
    ctx.engine.emit(Event::ProjectChanged { project: project.slug.clone() });
    Ok(out)
}

/// Size of a placed image: explicit w/h (the other keeps the aspect), else
/// the natural size shrunk to fit the frame.
fn placed_size(want: (Option<f64>, Option<f64>), natural: (f64, f64), frame: (f64, f64)) -> (f64, f64) {
    let (nw, nh) = (natural.0.max(1.0), natural.1.max(1.0));
    match want {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * nh / nw),
        (None, Some(h)) => (h * nw / nh, h),
        (None, None) => {
            let k = (frame.0 / nw).min(frame.1 / nh).min(1.0);
            (nw * k, nh * k)
        }
    }
}

/// Commit one image node per image (one undo step; the history line names
/// the connection by `label`). Returns the commit, the created ids and the scene id.
fn place(ctx: &Ctx, label: &str, tool: &str, p: &Placement, images: &[&AssetMeta]) -> Result<(Committed, Vec<String>, String)> {
    let doc = p.project.scene(&p.scene)?;
    let frame = (f64::from(doc.width), f64::from(doc.height));
    let mut edits: Vec<EditOp> = Vec::with_capacity(images.len());
    for (i, a) in images.iter().enumerate() {
        let natural = (f64::from(a.width.unwrap_or(512)), f64::from(a.height.unwrap_or(512)));
        let (w, h) = placed_size((p.w, p.h), natural, frame);
        let offset = CASCADE_PX * i as f64;
        let x = p.x.unwrap_or((frame.0 - w) / 2.0) + offset;
        let y = p.y.unwrap_or((frame.1 - h) / 2.0) + offset;
        let node = json!({ "type": "image", "name": tool, "asset": a.hash, "x": round1(x), "y": round1(y), "w": round1(w), "h": round1(h) });
        let op: EditOp = serde_json::from_value(json!({ "op": "create", "node": node })).map_err(|e| KaerError::internal(format!("image node: {e}")))?;
        edits.push(op);
    }
    let summary = format!("placed {} from {label}/{tool}", plural(images.len(), "image"));
    let (c, created) = ctx.engine.commit(ctx.caller, &p.project, &p.scene, None, None, |scene| {
        let outcome = apply_edits(scene, &edits).map_err(under_place)?;
        let created = outcome.created.clone();
        let change = Change::new(outcome.ops, outcome.inverse, summary.clone()).focus(outcome.focus).nodes(created.clone());
        Ok((change, created))
    })?;
    Ok((c, created, p.scene.clone()))
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaer_mcp::{EmbeddedResource, MediaContent, ResourceLink};

    #[test]
    fn sizes_keep_aspect_and_fit() {
        assert_eq!(placed_size((Some(200.0), None), (400.0, 100.0), (1000.0, 1000.0)), (200.0, 50.0));
        assert_eq!(placed_size((None, Some(50.0)), (400.0, 100.0), (1000.0, 1000.0)), (200.0, 50.0));
        assert_eq!(placed_size((None, None), (4000.0, 1000.0), (1000.0, 1000.0)), (1000.0, 250.0));
        assert_eq!(placed_size((None, None), (100.0, 50.0), (1000.0, 1000.0)), (100.0, 50.0));
    }

    #[test]
    fn content_mapping() {
        let png = base64::engine::general_purpose::STANDARD.encode([137u8, 80, 78, 71]);
        let res = CallToolResult {
            content: vec![
                Content::text("hello"),
                Content::Image(MediaContent { data: png.clone(), mime_type: "image/png".into(), annotations: None }),
                Content::Image(MediaContent { data: "!!!".into(), mime_type: "image/png".into(), annotations: None }),
                Content::ResourceLink(ResourceLink {
                    uri: "file:///a.txt".into(),
                    name: "a".into(),
                    title: None,
                    description: None,
                    mime_type: None,
                    size: None,
                    annotations: None,
                }),
                Content::Resource(EmbeddedResource {
                    resource: ResourceContents::Blob { uri: "x:1".into(), mime_type: Some("audio/wav".into()), blob: png },
                    annotations: None,
                }),
            ],
            ..Default::default()
        };
        let m = map_content(&res);
        assert_eq!(m.text, "hello\nlink: file:///a.txt (a)");
        assert_eq!(m.media.len(), 2);
        assert_eq!(m.media[1].kind, "audio");
        assert_eq!(m.notes.len(), 1);
        assert_eq!(m.links, vec!["file:///a.txt".to_string()]);
        let only_structured = CallToolResult { structured_content: Some(json!({"ok": true})), ..Default::default() };
        assert_eq!(map_content(&only_structured).text, "{\"ok\":true}");
    }
}
