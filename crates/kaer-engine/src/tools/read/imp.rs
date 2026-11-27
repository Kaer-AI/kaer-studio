//! `read` tool: a compact outline of a scene evaluated at a frame, with
//! frame-space bounds per node from the renderer. docs/TOOLS.md (read).

use crate::args::Args;
use crate::engine::Ctx;
use crate::output::ToolOutput;
use kaer_core::model::{NodeId, Scene, SceneKind, CAMERA_TARGET};
use kaer_core::outline::{outline_view, OutlineOptions, DEFAULT_BUDGET};
use kaer_core::{KaerError, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let p = ctx.project(args)?;
    let (_slot, doc) = ctx.scene(&p, args)?;
    let mut warnings = Vec::new();
    let asked = args.u32("frame")?;
    let frame = crate::views::view_frame(&doc, asked.unwrap_or(0));
    if let Some(a) = asked {
        if a != frame {
            warnings.push(match doc.kind {
                SceneKind::Still => format!("{} is a still (one frame); showing frame 0", doc.id),
                SceneKind::Shot => format!("frame {a} is past the end ({} frames); showing frame {frame}", doc.duration),
            });
        }
    }
    let ev = crate::views::evaluated(&doc, frame);
    let bounds: HashMap<NodeId, [f64; 4]> = match crate::views::geometry(ctx.engine, &p, &doc, &ev, frame) {
        Ok(g) => g.iter().map(|(id, geo)| (id.clone(), round4(geo.bounds))).collect(),
        Err(e) => {
            warnings.push(format!("bounds unavailable: {}", e.message));
            HashMap::new()
        }
    };
    let targets = targets(&ev, args)?;
    let full = args.flag("full", false)?;
    let keys = args.flag("keys", false)?;
    let (offset, limit) = paging(args, &targets)?;
    // depth counts levels below the scene (1 = top-level nodes) or below the target
    let depth = args.u32("depth")?.map(|d| if targets.is_empty() { (d as usize).saturating_sub(1) } else { d as usize });
    let mut call_args = Vec::new();
    if args.has("project") {
        call_args.push(format!("\"project\":{}", json!(p.slug)));
    }
    if doc.kind == SceneKind::Shot && frame != 0 {
        call_args.push(format!("\"frame\":{frame}"));
    }
    if full {
        call_args.push("\"full\":true".to_string());
    }
    if keys {
        call_args.push("\"keys\":true".to_string());
    }
    let opts = OutlineOptions {
        root: None,
        targets: targets.clone(),
        depth,
        full,
        keys,
        budget: Some(DEFAULT_BUDGET),
        offset,
        limit,
        call_args: call_args.join(","),
        // a targeted read gets a one-line header: the full one (size, camera,
        // shot notes) is a whole-scene read's job
        short_header: !targets.is_empty(),
    };
    let view = outline_view(&ev, &opts, Some(&bounds));
    let mut text = view.text;
    if doc.kind == SceneKind::Shot {
        stamp_frame(&mut text, frame);
    }
    let nodes = node_rows(&ev, &view.shown, &bounds);
    let mut data = json!({
        "scene": {
            "id": doc.id,
            "name": doc.name,
            "kind": doc.kind,
            "width": doc.width,
            "height": doc.height,
            "fps": doc.fps,
            "duration": doc.duration,
            "rev": doc.rev,
            "background": doc.background,
        },
        "frame": frame,
        "nodes": nodes,
    });
    if view.omitted > 0 {
        data["omitted"] = json!(view.omitted);
    }
    if targets.iter().any(|t| t == CAMERA_TARGET) {
        let c = &ev.camera;
        data["camera"] = json!({ "x": c.x, "y": c.y, "zoom": c.zoom, "rotate": c.rotate });
    }
    if full {
        let ids: Vec<NodeId> = targets.iter().filter(|t| *t != CAMERA_TARGET).cloned().collect();
        data["doc"] = if view.omitted > 0 {
            // what the text shows, not the whole (cut) scene
            let roots = if targets.is_empty() { ev.roots.clone() } else { ids };
            shown_json(&ev, &roots, &view.shown)
        } else if targets.is_empty() {
            serde_json::to_value(&*ev)?
        } else {
            subtree_json(&ev, &ids)
        };
    }
    let text = text.trim_end().to_string();
    Ok(ToolOutput::json(text, data).with_warnings(&warnings))
}

/// `target` / `targets` resolved to node ids, `"camera"` for the camera
/// (empty = whole scene).
fn targets(scene: &Scene, args: &Args) -> Result<Vec<NodeId>> {
    let mut out: Vec<NodeId> = Vec::new();
    let mut add = |t: &str, at: String| -> Result<()> {
        let id = if t.trim() == CAMERA_TARGET { CAMERA_TARGET.to_string() } else { kaer_core::resolve::resolve(scene, t).map_err(|e| e.at(at))? };
        if !out.contains(&id) {
            out.push(id);
        }
        Ok(())
    };
    if let Some(t) = args.nonempty("target")? {
        add(t, "target".into())?;
    }
    if let Some(list) = args.strings("targets")? {
        for (i, t) in list.iter().enumerate() {
            add(t, format!("targets[{i}]"))?;
        }
    }
    Ok(out)
}

/// `offset` / `limit`: they page the top-level nodes, or one target's children.
fn paging(args: &Args, targets: &[NodeId]) -> Result<(usize, Option<usize>)> {
    let offset = args.u32("offset")?.unwrap_or(0) as usize;
    let limit = args.u32("limit")?.map(|l| l as usize);
    if limit == Some(0) {
        return Err(KaerError::invalid("limit must be at least 1").with_hint("e.g. \"limit\":40").at("limit"));
    }
    let paged = offset > 0 || limit.is_some();
    if paged && (targets.len() > 1 || targets.iter().any(|t| t == CAMERA_TARGET)) {
        let at = if offset > 0 { "offset" } else { "limit" };
        return Err(KaerError::invalid("offset and limit page one target's children (or the top-level nodes)")
            .with_hint("pass one node as target, e.g. {\"target\":\"rain\",\"offset\":40,\"limit\":40}")
            .at(at));
    }
    Ok((offset, limit))
}

/// Append ` · frame N` to the header line.
fn stamp_frame(text: &mut String, frame: u32) {
    let end = text.find('\n').unwrap_or(text.len());
    text.insert_str(end, &format!(" · frame {frame}"));
}

/// Whole-pixel `[x, y, w, h]`.
fn round4(b: [f64; 4]) -> [f64; 4] {
    let x = b[0].round();
    let y = b[1].round();
    [x, y, (b[0] + b[2]).round() - x, (b[1] + b[3]).round() - y]
}

/// `[{id, type, name, parent, bounds}]` for the ids the outline shows, in its
/// order (bottom → top, parents first).
fn node_rows(scene: &Scene, shown: &[NodeId], bounds: &HashMap<NodeId, [f64; 4]>) -> Vec<Value> {
    shown
        .iter()
        .filter_map(|id| scene.nodes.get(id))
        .map(|n| {
            let b = bounds.get(&n.id).map(|b| json!([b[0] as i64, b[1] as i64, b[2] as i64, b[3] as i64]));
            json!({
                "id": n.id,
                "type": n.type_name(),
                "name": n.name,
                "parent": n.parent,
                "bounds": b,
            })
        })
        .collect()
}

/// `{roots, nodes: {...}, tracks: [...]}` for the shown nodes only (`roots`
/// too: a paged top level lists only its page).
fn shown_json(scene: &Scene, roots: &[NodeId], shown: &[NodeId]) -> Value {
    let set: HashSet<&NodeId> = shown.iter().collect();
    let roots: Vec<&NodeId> = roots.iter().filter(|r| set.contains(r)).collect();
    let nodes: serde_json::Map<String, Value> =
        shown.iter().filter_map(|id| scene.nodes.get(id)).map(|n| (n.id.clone(), serde_json::to_value(n).unwrap_or(Value::Null))).collect();
    let tracks: Vec<&kaer_core::model::Track> = scene.tracks.iter().filter(|t| set.contains(&t.target)).collect();
    json!({ "roots": roots, "nodes": nodes, "tracks": tracks })
}

/// `{nodes: {...}, tracks: [...]}` for the subtrees under `ids`.
fn subtree_json(scene: &Scene, ids: &[NodeId]) -> Value {
    let mut nodes = serde_json::Map::new();
    let mut set: HashSet<NodeId> = HashSet::new();
    for r in ids {
        for id in scene.subtree_ids(r) {
            if let Some(n) = scene.nodes.get(&id) {
                if set.insert(id.clone()) {
                    nodes.insert(id.clone(), serde_json::to_value(n).unwrap_or(Value::Null));
                }
            }
        }
    }
    let tracks: Vec<&kaer_core::model::Track> = scene.tracks.iter().filter(|t| set.contains(&t.target)).collect();
    json!({ "roots": ids, "nodes": nodes, "tracks": tracks })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_stamp_and_rounding() {
        let mut t = "scene a still\n- n".to_string();
        stamp_frame(&mut t, 12);
        assert_eq!(t, "scene a still · frame 12\n- n");
        assert_eq!(round4([0.4, 1.6, 10.2, 9.0]), [0.0, 2.0, 11.0, 9.0]);
    }
}
