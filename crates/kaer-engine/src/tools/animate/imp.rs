//! The `animate` handler: `presets::compile` → `apply_edits` in one commit.

use crate::args::{missing, Args};
use crate::commit::{rev_prefix, Change};
use crate::engine::Ctx;
use crate::output::ToolOutput;
use crate::presets;
use crate::tools::scene::shared::{keys_past_end, list_text, plural};
use kaer_core::edit::{apply_edits, EditOp};
use kaer_core::Result;
use serde_json::{json, Value};

const KEYS: &[&str] = &["project", "scene", "expect_rev", "message", "items"];

/// Longest first line that lists every item's summary inline.
const INLINE_MAX: usize = 160;

/// Most items listed one per line; a bigger call gets counts per preset.
const LIST_MAX: usize = 10;

/// Target ids named in a summarised result before "+N more".
const EXAMPLE_IDS: usize = 8;

/// `animate {items: […]}` — see docs/TOOLS.md (animate).
pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(KEYS)?;
    let items = args
        .array("items")?
        .ok_or_else(|| missing("items").with_hint("e.g. [{\"preset\":\"fade_in\",\"target\":\"title\",\"start\":0,\"end\":12}]"))?;
    let project = ctx.project(args)?;
    let (_slot, doc) = ctx.scene(&project, args)?;
    let message = args.message()?;
    let (committed, compiled) = ctx.engine.commit(ctx.caller, &project, &doc.id, args.expect_rev()?, message.as_deref(), |scene| {
        let mut compiled = presets::compile(scene, items)?;
        let outcome = apply_edits(scene, &compiled.ops)?;
        // the core's per-track "past the end of the shot" notes become one line
        for w in outcome.warnings.iter().filter(|w| !w.contains(" is past the end of the shot (frames 0-")) {
            if !compiled.warnings.contains(w) {
                compiled.warnings.push(w.clone());
            }
        }
        compiled.warnings.extend(keys_past_end(scene, &outcome.ops));
        compiled.warnings.extend(crate::framing::camera_warnings(scene, &outcome.ops));
        let change = Change::new(outcome.ops, outcome.inverse, history_line(&compiled.summary)).focus(outcome.focus).nodes(outcome.changed);
        Ok((change, compiled))
    })?;

    let tracks: Vec<Value> = compiled.ops.iter().filter_map(track_info).collect();
    let mut text = rev_prefix(&committed);
    text.push_str(&result_text(&compiled, tracks.len()));
    let data = json!({
        "rev": committed.rev,
        "items": compiled.summary,
        "tracks": tracks,
        "warnings": crate::output::condense_warnings(&compiled.warnings),
    });
    let mut out = ToolOutput::json(text, data).with_warnings(&compiled.warnings);
    for h in &compiled.hints {
        out = out.with_line(format!("hint: {h}"));
    }
    Ok(out)
}

/// The text after the rev: every item inline when short, one line each up to
/// [`LIST_MAX`] items, else counts per preset, the frame range and example ids.
fn result_text(c: &presets::Compiled, tracks: usize) -> String {
    let n = c.summary.len();
    let inline = c.summary.join(" · ");
    if n <= 4 && inline.chars().count() <= INLINE_MAX {
        return format!(" · {inline}");
    }
    if n <= LIST_MAX {
        let mut text = format!(" · animated {n} items, {}", plural(tracks, "track"));
        for line in &c.summary {
            text.push_str("\n- ");
            text.push_str(line);
        }
        return text;
    }
    // summaries read "<preset> <target>: …"
    let mut counts: Vec<(&str, usize)> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for line in &c.summary {
        let (head, _) = line.split_once(':').unwrap_or((line.as_str(), ""));
        let (preset, id) = head.split_once(' ').unwrap_or((head, ""));
        match counts.iter_mut().find(|(p, _)| *p == preset) {
            Some((_, k)) => *k += 1,
            None => counts.push((preset, 1)),
        }
        if !id.is_empty() && !ids.iter().any(|i| i == id) {
            ids.push(id.to_string());
        }
    }
    let counts: Vec<String> = counts.iter().map(|(p, k)| format!("{k} {p}")).collect();
    let mut text = format!(" · animated {n} items ({}), {}", counts.join(", "), plural(tracks, "track"));
    if let (Some(first), Some(last)) = (c.spans.iter().map(|s| s.0).min(), c.spans.iter().map(|s| s.1).max()) {
        text.push_str(&format!(", frames {first}–{last}"));
    }
    text.push_str(&format!("\ntargets: {}", list_text(&ids, EXAMPLE_IDS)));
    text
}

/// `{target, prop, keys, first, last}` for one written track.
fn track_info(op: &EditOp) -> Option<Value> {
    match op {
        EditOp::Keys { target, prop, keys, .. } => {
            let first = keys.iter().map(|k| k.frame).min();
            let last = keys.iter().map(|k| k.frame).max();
            Some(json!({ "target": target, "prop": prop, "keys": keys.len(), "first": first, "last": last }))
        }
        _ => None,
    }
}

/// History line from the item summaries (first two, then a count).
fn history_line(summary: &[String]) -> String {
    match summary {
        [] => "animate".to_string(),
        [one] => one.clone(),
        [a, b] => format!("{a}; {b}"),
        [a, b, rest @ ..] => format!("{a}; {b}; +{} more", rest.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_lines_stay_short() {
        let s: Vec<String> = ["move a: x 0–10", "fade_in b: opacity 0–12", "pop c: scale 0–8"].iter().map(|s| s.to_string()).collect();
        assert_eq!(history_line(&s[..1]), "move a: x 0–10");
        assert_eq!(history_line(&s), "move a: x 0–10; fade_in b: opacity 0–12; +1 more");
    }

    #[test]
    fn big_calls_are_summarised() {
        let mut c = presets::Compiled::default();
        for i in 0..12 {
            let preset = if i % 3 == 0 { "blink" } else { "bob" };
            c.summary.push(format!("{preset} n{i}: y {i}–{}", 40 + i));
            c.spans.push((i, 40 + i));
        }
        let text = result_text(&c, 12);
        assert_eq!(text, " · animated 12 items (4 blink, 8 bob), 12 tracks, frames 0–51\ntargets: n0, n1, n2, n3, n4, n5, n6, n7 +4 more");
        c.summary.truncate(6);
        assert_eq!(result_text(&c, 1).lines().count(), 7, "up to 10 items get a line each");
    }
}
