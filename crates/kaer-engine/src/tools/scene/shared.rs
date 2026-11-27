//! Helpers shared by the scene-family tools (`project`, `scene`, `read`,
//! `edit`, `history`): argument ranges, compact text lines, context switches
//! and storyboard reordering.

use crate::args::Args;
use crate::engine::{Ctx, Engine};
use crate::projects::ProjectState;
use kaer_core::model::{now_ms, Scene, SceneKind};
use kaer_core::{KaerError, Result};
use kaer_store::SceneInfo;
use kaer_core::ops::Op;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// Largest frame side the renderer accepts.
pub(crate) const MAX_SIDE: u32 = 16_384;
/// Highest frame rate a scene may use.
pub(crate) const MAX_FPS: u32 = 240;
/// Longest scene, in frames.
pub(crate) const MAX_DURATION: u32 = 1_000_000;

/// Optional whole number in `lo..=hi`, located at `key`.
pub(crate) fn ranged(args: &Args, key: &str, lo: u32, hi: u32) -> Result<Option<u32>> {
    match args.u32(key)? {
        None => Ok(None),
        Some(v) if (lo..=hi).contains(&v) => Ok(Some(v)),
        Some(v) => Err(KaerError::invalid(format!("{key} {v} is out of range")).with_hint(format!("use {lo}–{hi}")).at(key)),
    }
}

/// Frame width/height (1–16384 px).
pub(crate) fn side(args: &Args, key: &str) -> Result<Option<u32>> {
    ranged(args, key, 1, MAX_SIDE)
}

/// Frames per second (1–240).
pub(crate) fn fps(args: &Args) -> Result<Option<u32>> {
    ranged(args, "fps", 1, MAX_FPS)
}

/// Duration in frames (1–1000000).
pub(crate) fn duration(args: &Args) -> Result<Option<u32>> {
    ranged(args, "duration", 1, MAX_DURATION)
}

/// A background colour: `Some(None)` for `"none"`/`"transparent"`, `Some(Some(css))`
/// for a valid colour, `None` when the key is absent.
pub(crate) fn background(args: &Args, key: &str) -> Result<Option<Option<String>>> {
    let Some(raw) = args.str(key)? else { return Ok(None) };
    parse_background(raw).map(Some).map_err(|e| e.at(key))
}

/// See [`background`].
pub(crate) fn parse_background(raw: &str) -> Result<Option<String>> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("transparent") || s.is_empty() {
        return Ok(None);
    }
    kaer_core::color::parse_color(s)
        .map(|_| Some(s.to_string()))
        .map_err(|_| KaerError::invalid(format!("\"{s}\" is not a colour")).with_hint("use a CSS colour like #101820, rgb(16,24,32), tomato, or \"none\""))
}

/// `1920×1080`, plus ` @24fps 72f (3.0s)` for shots.
pub(crate) fn size_text(kind: SceneKind, width: u32, height: u32, fps: u32, duration: u32) -> String {
    match kind {
        SceneKind::Still => format!("still {width}×{height}"),
        SceneKind::Shot => {
            let secs = duration as f64 / fps.max(1) as f64;
            format!("shot {width}×{height} @{fps}fps {duration}f ({secs:.1}s)")
        }
    }
}

/// `"Rooftop" ` when the name is not just the id spelled differently, else "".
pub(crate) fn name_part(id: &str, name: &str) -> String {
    if kaer_core::ids::slugify(name) == id || name == id {
        String::new()
    } else {
        format!(" \"{}\"", name.replace('"', "'"))
    }
}

/// `wip` etc. for a shot status.
pub(crate) fn status_text(status: kaer_core::model::ShotStatus) -> &'static str {
    use kaer_core::model::ShotStatus::*;
    match status {
        Todo => "todo",
        Wip => "wip",
        Review => "review",
        Done => "done",
    }
}

/// One scene in a list: `- shot-01 "Rooftop" shot 1920×1080 @24fps 72f (3.0s) · wip · rev 18 · 40 nodes`.
pub(crate) fn scene_line(info: &SceneInfo, current: Option<&str>) -> String {
    let mut s = format!("- {}{} {}", info.id, name_part(&info.id, &info.name), size_text(info.kind, info.width, info.height, info.fps, info.duration));
    if info.kind == SceneKind::Shot {
        s.push_str(" · ");
        s.push_str(status_text(info.status));
    }
    s.push_str(&format!(" · rev {} · {}", info.rev, plural(info.nodes, "node")));
    if current == Some(info.id.as_str()) {
        s.push_str(" · current");
    }
    s
}

/// The structured row of a scene (as `scene list` returns it).
pub(crate) fn scene_json(info: &SceneInfo) -> Value {
    json!({
        "id": info.id,
        "name": info.name,
        "kind": info.kind,
        "width": info.width,
        "height": info.height,
        "fps": info.fps,
        "duration": info.duration,
        "status": info.status,
        "rev": info.rev,
        "nodes": info.nodes,
        "order": info.order,
    })
}

/// The structured row of a scene document.
pub(crate) fn doc_json(scene: &Scene) -> Value {
    scene_json(&SceneInfo::of(scene))
}

/// One rule for a still's length, shared by `scene update` and `edit`'s scene
/// op: a duration over one frame on a still, with no kind given, makes it a
/// shot (as `scene create` does), which the film then plays. Adds
/// `kind: "shot"` to `set` and returns the warning that says both.
pub(crate) fn promote_still(scene: &Scene, set: &mut Map<String, Value>) -> Option<String> {
    let timed = set.get("duration").and_then(crate::args::as_u32).is_some_and(|d| d > 1);
    if !timed || scene.kind != SceneKind::Still || set.contains_key("kind") {
        return None;
    }
    set.insert("kind".into(), json!("shot"));
    Some(format!("{} is now a shot: stills have one frame; it now plays in the film", scene.id))
}

/// `3 nodes`, `1 node`.
pub(crate) fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// `a, b, c` — at most `max` items, then `+N more`.
pub(crate) fn list_text(items: &[String], max: usize) -> String {
    if items.len() <= max {
        return items.join(", ");
    }
    format!("{} +{} more", items[..max].join(", "), items.len() - max)
}

/// `just now`, `12s ago`, `4m ago`, `3h ago`, `2d ago`.
pub(crate) fn ago(ms: i64) -> String {
    ago_at(ms, now_ms())
}

/// [`ago`] relative to `now`.
pub(crate) fn ago_at(ms: i64, now: i64) -> String {
    let s = (now - ms).max(0) / 1000;
    match s {
        0..=4 => "just now".to_string(),
        5..=59 => format!("{s}s ago"),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86_399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86_400),
    }
}

/// Make `project` (and `scene`) the caller's current context. For the person
/// this moves the app's focus; for other callers it updates the session (and
/// announces it so presence shows where the agent works).
pub(crate) fn open_context(ctx: &Ctx, project: &str, scene: Option<&str>) -> Result<()> {
    let e = ctx.engine;
    if ctx.caller.is_person() {
        e.set_focus(Some(project.to_string()), scene.map(str::to_string), Some(0))?;
    } else {
        e.sessions().set_context(&ctx.caller.session, Some(project), Some(scene.unwrap_or("")));
        if let Some(s) = e.sessions().get(&ctx.caller.session) {
            e.emit(s.event());
        }
    }
    Ok(())
}

/// The caller's current scene id in `project`, if it has any scene.
pub(crate) fn current_scene(ctx: &Ctx, project: &ProjectState) -> Option<String> {
    ctx.engine.resolve_scene(ctx.caller, project, None).ok().map(|(_, s)| s.id.clone())
}

/// Reorder the storyboard: `ids` first (in that order), then the rest.
///
/// The store renumbers `order` without bumping revisions, so every live
/// scene's writer is held while it does and the cached documents get the new
/// `order` before anyone can commit again (a commit writes `order` back).
pub(crate) fn reorder(project: &ProjectState, ids: &[String]) -> Result<Vec<SceneInfo>> {
    let live = project.store.scenes()?;
    let mut slots = Vec::with_capacity(live.len());
    for info in &live {
        slots.push((info.id.clone(), project.slot(&info.id)?));
    }
    slots.sort_by(|a, b| a.0.cmp(&b.0));
    let guards: Vec<_> = slots.iter().map(|(_, s)| s.write.lock()).collect();
    let infos = project.store.reorder(ids).map_err(|e| match e.at.as_deref() {
        Some(at) if at.starts_with("ids") => {
            let rest = at.trim_start_matches("ids").to_string();
            KaerError { at: Some(format!("order{rest}")), ..e }
        }
        _ => e,
    })?;
    let order: HashMap<&str, i64> = infos.iter().map(|i| (i.id.as_str(), i.order)).collect();
    for (id, slot) in &slots {
        if let Some(o) = order.get(id.as_str()) {
            let cur = slot.get();
            if cur.order != *o {
                let mut doc = (*cur).clone();
                doc.order = *o;
                slot.swap(Arc::new(doc));
            }
        }
    }
    drop(guards);
    Ok(infos)
}

/// Resolve a scene key given as `id` or `scene` (in that order), if any.
pub(crate) fn scene_key(args: &Args) -> Result<Option<(&str, &'static str)>> {
    if let Some(k) = args.nonempty("id")? {
        return Ok(Some((k, "id")));
    }
    Ok(args.nonempty("scene")?.map(|k| (k, "scene")))
}

/// A live scene id from `id`/`scene`, located at the key it came from.
pub(crate) fn explicit_scene(engine: &Engine, project: &ProjectState, args: &Args) -> Result<Option<String>> {
    match scene_key(args)? {
        Some((k, at)) => engine.find_scene_id(project, k).map(Some).map_err(|e| e.at(at)),
        None => Ok(None),
    }
}

// ───────────────────────────── no-effect ops ─────────────────────────────

/// Drop the ops that changed nothing — setting values a node or the scene
/// already has, so the inverse is the op itself (numbers compare by value:
/// `320` equals `320.0`). `inverse` is in undo order (`inverse[n-1-i]` undoes
/// `ops[i]`). Returns how many ops were dropped.
pub(crate) fn drop_no_effect(ops: &mut Vec<Op>, inverse: &mut Vec<Op>) -> usize {
    let n = ops.len();
    if inverse.len() != n {
        return 0;
    }
    let keep: Vec<bool> = (0..n).map(|i| !no_effect(&ops[i], &inverse[n - 1 - i])).collect();
    let dropped = keep.iter().filter(|k| !**k).count();
    if dropped == 0 {
        return 0;
    }
    let mut i = 0;
    ops.retain(|_| {
        i += 1;
        keep[i - 1]
    });
    let mut j = 0;
    inverse.retain(|_| {
        j += 1;
        keep[n - j]
    });
    dropped
}

/// True when applying `op` left the scene as it was (its inverse is itself).
fn no_effect(op: &Op, inv: &Op) -> bool {
    match (op, inv) {
        (Op::Set { id: a, values: x }, Op::Set { id: b, values: y }) => a == b && same_map(x, y),
        (Op::Scene { values: x }, Op::Scene { values: y }) => same_map(x, y),
        (Op::Track { target: a, prop: p, keys: k }, Op::Track { target: b, prop: q, keys: l }) => {
            a == b && p == q && k.len() == l.len() && k.iter().zip(l).all(|(m, n)| m.frame == n.frame && m.ease == n.ease && same_value(&m.value, &n.value))
        }
        (Op::Move { .. }, Op::Move { .. }) | (Op::Tiles { .. }, Op::Tiles { .. }) => op == inv,
        _ => false,
    }
}

/// Scene props whose change shows in scene lists (board cards, the scene
/// menu); every `shot.*` key counts too.
pub(crate) const LISTED: &[&str] = &["name", "kind", "width", "height", "fps", "duration", "shot", "order"];

/// Whether a change to scene prop `key` shows in scene lists.
pub(crate) fn is_listed_key(key: &str) -> bool {
    LISTED.contains(&key) || key.starts_with("shot.")
}

/// Whether `ops` set a scene prop that shows in scene lists (`scene.list` is due).
pub(crate) fn ops_touch_listing(ops: &[Op]) -> bool {
    ops.iter().any(|o| matches!(o, Op::Scene { values } if values.keys().any(|k| is_listed_key(k))))
}

/// Frames a scene plays: one for a still, `duration` for a shot.
pub(crate) fn frame_count(scene: &Scene) -> u32 {
    match scene.kind {
        SceneKind::Still => 1,
        SceneKind::Shot => scene.duration.max(1),
    }
}

/// One warning when keys on the tracks `ops` wrote (every track, when `ops`
/// change the scene's length or kind) sit past the scene's last frame, e.g.
/// `keys at 6–24 (sun.x, sun.y) are past the end of poster (1 frame) — make it
/// a shot with scene {"action":"update","id":"poster","duration":25}`.
pub(crate) fn keys_past_end(scene: &Scene, ops: &[Op]) -> Option<String> {
    let all = ops.iter().any(|o| matches!(o, Op::Scene { values } if values.contains_key("duration") || values.contains_key("kind")));
    let mut touched: Vec<(&str, &str)> = Vec::new();
    for op in ops {
        match op {
            Op::Track { target, prop, .. } => touched.push((target.as_str(), prop.as_str())),
            Op::Insert { tracks, .. } => touched.extend(tracks.iter().map(|t| (t.target.as_str(), t.prop.as_str()))),
            _ => {}
        }
    }
    let n = frame_count(scene);
    let (mut lo, mut hi, mut count) = (u32::MAX, 0, 0);
    let mut labels: Vec<String> = Vec::new();
    for t in &scene.tracks {
        if !all && !touched.iter().any(|(a, p)| *a == t.target && *p == t.prop) {
            continue;
        }
        let late: Vec<u32> = t.keys.iter().map(|k| k.frame).filter(|f| *f >= n).collect();
        let (Some(a), Some(b)) = (late.iter().min(), late.iter().max()) else { continue };
        (lo, hi, count) = (lo.min(*a), hi.max(*b), count + late.len());
        labels.push(format!("{}.{}", t.target, t.prop.trim_start_matches("camera.")));
    }
    if labels.is_empty() {
        return None;
    }
    let keys = match (count, lo == hi) {
        (1, _) => format!("a key at {lo} ({}) is", labels[0]),
        (_, true) => format!("keys at {lo} ({}) are", list_text(&labels, 3)),
        _ => format!("keys at {lo}–{hi} ({}) are", list_text(&labels, 3)),
    };
    let (frames, fix) = match scene.kind {
        SceneKind::Still => ("1 frame".to_string(), "make it a shot with"),
        SceneKind::Shot if n == 1 => ("1 frame".to_string(), "lengthen it with"),
        SceneKind::Shot => (format!("{n} frames: 0–{}", n - 1), "lengthen it with"),
    };
    let id = &scene.id;
    Some(format!("{keys} past the end of {id} ({frames}) — {fix} scene {{\"action\":\"update\",\"id\":\"{id}\",\"duration\":{}}}", hi + 1))
}

/// Keys of the remaining `Op::Scene` ops whose value really changed.
pub(crate) fn changed_scene_keys(ops: &[Op], inverse: &[Op]) -> Vec<String> {
    let n = ops.len();
    let mut out: Vec<String> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let Op::Scene { values } = op else { continue };
        let old = match inverse.get(n - 1 - i) {
            Some(Op::Scene { values }) => Some(values),
            _ => None,
        };
        for (k, v) in values {
            let same = old.and_then(|o| o.get(k)).is_some_and(|o| same_value(o, v));
            if !same && !out.contains(k) {
                out.push(k.clone());
            }
        }
    }
    out
}

fn same_map(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same_value(v, w)))
}

/// JSON equality with numbers compared as f64.
pub(crate) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x == y || x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q)),
        (Value::Object(x), Value::Object(y)) => same_map(x, y),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ago_buckets() {
        let now = 10_000_000;
        assert_eq!(ago_at(now, now), "just now");
        assert_eq!(ago_at(now - 12_000, now), "12s ago");
        assert_eq!(ago_at(now - 125_000, now), "2m ago");
        assert_eq!(ago_at(now - 3 * 3_600_000, now), "3h ago");
        assert_eq!(ago_at(now + 5_000, now), "just now");
    }

    #[test]
    fn lists_and_names() {
        let items: Vec<String> = (0..5).map(|i| format!("n{i}")).collect();
        assert_eq!(list_text(&items, 3), "n0, n1, n2 +2 more");
        assert_eq!(list_text(&items[..2], 3), "n0, n1");
        assert_eq!(name_part("shot-01", "shot-01"), "");
        assert_eq!(name_part("rooftop", "Rooftop"), "");
        assert_eq!(name_part("shot-01", "Rooftop"), " \"Rooftop\"");
        assert_eq!(size_text(SceneKind::Shot, 1920, 1080, 24, 72), "shot 1920×1080 @24fps 72f (3.0s)");
    }

    #[test]
    fn backgrounds() {
        assert_eq!(parse_background("none").unwrap(), None);
        assert_eq!(parse_background(" #101820 ").unwrap().as_deref(), Some("#101820"));
        assert!(parse_background("not-a-colour").is_err());
    }

    #[test]
    fn no_effect_ops_are_dropped() {
        let set = |x: Value| Op::Set { id: "a".into(), values: Map::from_iter([("x".to_string(), x)]) };
        let mut ops = vec![set(json!(320)), set(json!(5))];
        // undo order: the second op's inverse first
        let mut inv = vec![set(json!(4.0)), set(json!(320.0))];
        assert_eq!(drop_no_effect(&mut ops, &mut inv), 1);
        assert_eq!(ops, vec![set(json!(5))]);
        assert_eq!(inv, vec![set(json!(4.0))]);
        let sc = |k: &str, v: Value| Op::Scene { values: Map::from_iter([(k.to_string(), v)]) };
        let ops = vec![Op::Scene { values: Map::from_iter([("fps".to_string(), json!(24)), ("name".to_string(), json!("B"))]) }];
        let inv = vec![Op::Scene { values: Map::from_iter([("fps".to_string(), json!(24)), ("name".to_string(), json!("A"))]) }];
        assert_eq!(changed_scene_keys(&ops, &inv), ["name"]);
        assert!(no_effect(&sc("fps", json!(24)), &sc("fps", json!(24.0))));
    }
}
