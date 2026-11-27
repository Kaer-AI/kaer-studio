//! `edit` tool: a batch of node / keyframe / scene ops, compiled by
//! `kaer_core::edit` and committed as one undoable revision. docs/TOOLS.md (edit).

use crate::args::{missing, Args};
use crate::commit::{rev_prefix, Change};
use crate::engine::Ctx;
use crate::output::ToolOutput;
use crate::events::Event;
use crate::tools::scene::shared::{changed_scene_keys, drop_no_effect, is_listed_key, keys_past_end, list_text, plural, promote_still};
use kaer_core::edit::{apply_edits, parse_edits, EditOp, EditOutcome};
use kaer_core::model::{NodeId, CAMERA_TARGET};
use kaer_core::ops::Op;
use kaer_core::Result;
use serde_json::{json, Value};
use std::collections::HashSet;

/// Ids listed in the text before "+N more"; a longer created list shows its
/// count and runs (`streak-1 … streak-1200`).
const LIST_MAX: usize = 12;

/// Longest scene value shown next to its key (`background #101820`).
const VALUE_MAX: usize = 24;

/// What a batch did, minus the ops the commit stores.
struct Done {
    created: Vec<NodeId>,
    changed: Vec<NodeId>,
    deleted: Vec<NodeId>,
    /// Scene props that changed, with short new values: `fps 30`, `shot.dialogue`.
    scene: Vec<String>,
    /// Camera keys were written.
    camera: bool,
    warnings: Vec<String>,
    focus: Option<[f64; 2]>,
    /// A scene prop shown in scene lists changed (`scene.list` is due).
    listed: bool,
}

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["project", "scene", "expect_rev", "message", "ops"])?;
    let raw = args.get("ops").ok_or_else(|| missing("ops").with_hint("edit {\"ops\":[{\"op\":\"update\",\"target\":\"sun\",\"set\":{\"fill\":\"#ffcf70\"}}]}"))?;
    let mut edits = parse_edits(raw)?;
    let p = ctx.project(args)?;
    let (_slot, doc) = ctx.scene(&p, args)?;
    let expect = args.expect_rev()?;
    let message = args.message()?;
    let op_count = edits.len();
    let (c, done) = ctx.engine.commit(ctx.caller, &p, &doc.id, expect, message.as_deref(), |scene| {
        // a still given a duration becomes a shot, as scene update does
        let mut promoted = None;
        if !edits.iter().any(|e| matches!(e, EditOp::Scene { set } if set.contains_key("kind"))) {
            for e in edits.iter_mut() {
                if let EditOp::Scene { set } = e {
                    if let Some(w) = promote_still(scene, set) {
                        promoted = Some(w);
                        break;
                    }
                }
            }
        }
        let mut out = apply_edits(scene, &edits)?;
        out.warnings.extend(promoted);
        // one line for every late key, checked against the final length (the
        // core warns per channel, mid-batch, and only for shots); a batch that
        // changes nothing still says it
        out.warnings.retain(|w| !w.contains(" is past the end of the shot (frames 0-"));
        if let Some(w) = keys_past_end(scene, &out.ops) {
            out.warnings.push(w);
        }
        if drop_no_effect(&mut out.ops, &mut out.inverse) > 0 {
            let touched: HashSet<NodeId> = out.ops.iter().flat_map(|o| o.touched()).collect();
            out.changed.retain(|id| touched.contains(id));
        }
        if out.ops.is_empty() {
            let done = Done { created: vec![], changed: vec![], deleted: vec![], scene: vec![], camera: false, warnings: out.warnings, focus: None, listed: false };
            return Ok((Change::default(), done));
        }
        out.warnings.extend(crate::framing::camera_warnings(scene, &out.ops));
        let keys = changed_scene_keys(&out.ops, &out.inverse);
        let listed = keys.iter().any(|k| is_listed_key(k));
        let scene_changes = scene_changes(&out.ops, &keys);
        let camera = out.ops.iter().any(|o| matches!(o, Op::Track { target, .. } if target == CAMERA_TARGET));
        let summary = summarize(&out, &scene_changes, camera);
        let EditOutcome { ops, inverse, created, changed, deleted, warnings, focus } = out;
        let mut nodes = created.clone();
        nodes.extend(changed.iter().cloned());
        let change = Change { ops, inverse, summary, focus, nodes };
        Ok((change, Done { created, changed, deleted, scene: scene_changes, camera, warnings, focus, listed }))
    })?;
    if !c.noop && done.listed {
        ctx.engine.emit(Event::SceneList { project: p.slug.clone() });
    }
    let mut text = rev_prefix(&c);
    if !c.noop {
        let parts = parts(&done.created, &done.changed, &done.deleted, &done.scene, done.camera, LIST_MAX, usize::MAX);
        let line = if parts.is_empty() { plural(op_count, "op") } else { parts.join(" · ") };
        text.push_str(&format!(" · {line}"));
    }
    let data = json!({
        "rev": c.rev,
        "txn": c.txn,
        "noop": c.noop,
        "created": done.created,
        "changed": done.changed,
        "deleted": done.deleted,
        "scene": done.scene,
        "warnings": crate::output::condense_warnings(&done.warnings),
        "focus": done.focus,
    });
    Ok(ToolOutput::json(text, data).with_warnings(&done.warnings))
}

/// `created sky, sun`, `changed hana`, `deleted old-bg`, `scene: fps 30`,
/// `camera keys` — the non-empty ones. `max` ids per list (created ids up to
/// `created_max`; unlimited means the result line, which past [`LIST_MAX`]
/// gives the count and runs: `created 1,503: night, rain, streak-1 … streak-1200, …`).
fn parts(created: &[NodeId], changed: &[NodeId], deleted: &[NodeId], scene: &[String], camera: bool, max: usize, created_max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    if created_max == usize::MAX && created.len() > LIST_MAX {
        let n = kaer_core::outline::count_text(created.len());
        parts.push(format!("created {n}: {}", crate::output::id_runs(created, LIST_MAX)));
    } else if !created.is_empty() {
        parts.push(format!("created {}", list_text(created, created_max)));
    }
    if !changed.is_empty() {
        parts.push(format!("changed {}", list_text(changed, max)));
    }
    if !deleted.is_empty() {
        parts.push(format!("deleted {}", list_text(deleted, max)));
    }
    if !scene.is_empty() {
        parts.push(format!("scene: {}", list_text(scene, 8)));
    }
    if camera {
        parts.push("camera keys".to_string());
    }
    parts
}

/// History line: `created sky, sun · changed hana · scene: background #000`.
fn summarize(out: &EditOutcome, scene: &[String], camera: bool) -> String {
    let parts = parts(&out.created, &out.changed, &out.deleted, scene, camera, 6, 6);
    if parts.is_empty() {
        return plural(out.ops.len(), "op");
    }
    parts.join(" · ")
}

/// Changed scene props (`keys`, from [`changed_scene_keys`]) with their new
/// value when it is short: `background #101820`, `duration 96`, `shot.dialogue`.
fn scene_changes(ops: &[Op], keys: &[String]) -> Vec<String> {
    keys.iter()
        .map(|k| {
            let value = ops.iter().rev().find_map(|o| match o {
                Op::Scene { values } => values.get(k),
                _ => None,
            });
            match value.and_then(short_value) {
                Some(v) => format!("{k} {v}"),
                None => k.clone(),
            }
        })
        .collect()
}

/// A scalar shown inline: `none` for null, numbers compact, short one-line text.
fn short_value(v: &Value) -> Option<String> {
    let s = match v {
        Value::Null => "none".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => kaer_core::geom::fmt_num(n.as_f64()?),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    (s.chars().count() <= VALUE_MAX && !s.contains('\n')).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    #[test]
    fn scene_changes_show_short_values() {
        let values = Map::from_iter([
            ("background".to_string(), json!("#101820")),
            ("fps".to_string(), json!(30)),
            ("shot.dialogue".to_string(), json!("HANA: Wait for me, I said wait!")),
        ]);
        let ops = vec![Op::Scene { values }];
        let keys: Vec<String> = ["background", "fps", "shot.dialogue"].iter().map(|s| s.to_string()).collect();
        assert_eq!(scene_changes(&ops, &keys), ["background #101820", "fps 30", "shot.dialogue"]);
        assert_eq!(parts(&[], &[], &[], &[], true, 12, 12), ["camera keys"]);
    }
}
