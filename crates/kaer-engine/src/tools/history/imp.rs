//! `history` tool: list changes, undo / redo (per author), checkpoints and
//! restoring them. docs/TOOLS.md (history), docs/ENGINE.md (commit pipeline).
//!
//! Undo and redo first check that applying the inverse would not overwrite a
//! later change to the same things ([`super::overlap`]); the check runs just
//! before the commit, outside the scene lock.

use super::overlap::later_conflicts;
use crate::args::{missing, Args};
use crate::commit::{rev_prefix, Committed};
use crate::engine::Ctx;
use crate::events::Event;
use crate::output::ToolOutput;
use crate::projects::ProjectState;
use crate::tools::scene::shared::{ago, list_text, ops_touch_listing, plural};
use kaer_core::{KaerError, Result};
use kaer_store::{HistoryQuery, TxnKind, TxnRecord, TxnSummary, UndoScope};
use serde_json::{json, Value};

const ACTIONS: &[&str] = &["list", "undo", "redo", "checkpoint", "checkpoints", "restore"];
/// Default and largest `list` page.
const DEFAULT_LIMIT: u32 = 20;
const MAX_LIMIT: u32 = 200;

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("list")? {
        "list" => list(ctx, args),
        "undo" => undo(ctx, args),
        "redo" => redo(ctx, args),
        "checkpoint" => checkpoint(ctx, args),
        "checkpoints" => checkpoints(ctx, args),
        "restore" => super::restore::restore(ctx, args),
        other => Err(crate::tools::bad_action(other, ACTIONS)),
    }
}

/// An explicitly named scene (`scene` arg) as a live id.
fn explicit_scene(ctx: &Ctx, p: &crate::projects::ProjectState, args: &Args) -> Result<Option<String>> {
    match args.nonempty("scene")? {
        Some(s) => ctx.engine.find_scene_id(p, s).map(Some).map_err(|e| e.at("scene")),
        None => Ok(None),
    }
}

fn kind_str(k: TxnKind) -> &'static str {
    match k {
        TxnKind::Do => "do",
        TxnKind::Undo => "undo",
        TxnKind::Redo => "redo",
    }
}

/// `#41 rev 18 · Claude Code · animate hana walk · 2m ago · undone by #45`.
fn line(t: &TxnSummary, with_scene: bool) -> String {
    let scene = if with_scene { format!(" {}", t.scene) } else { String::new() };
    let mut s = format!("#{}{scene} rev {} · {} · {} · {}", t.id, t.rev, t.author, t.summary, ago(t.created_ms));
    if let Some(by) = t.undone_by {
        s.push_str(&format!(" · undone by #{by}"));
    }
    s
}

fn row(t: &TxnSummary) -> Value {
    json!({
        "id": t.id,
        "scene": t.scene,
        "kind": kind_str(t.kind),
        "author": t.author,
        "author_kind": t.author_kind,
        "summary": t.summary,
        "rev": t.rev,
        "rev_before": t.rev_before,
        "at": t.created_ms,
        "undo_of": t.undo_of,
        "undone_by": t.undone_by,
        "ops": t.op_count,
    })
}

// ───────────────────────────── list ─────────────────────────────

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let p = ctx.project(args)?;
    let scene = explicit_scene(ctx, &p, args)?;
    let author = args.nonempty("author")?.map(|a| if a.eq_ignore_ascii_case("me") { ctx.caller.name.clone() } else { a.to_string() });
    let limit = args.u32("limit")?.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let before = args.i64("before")?;
    let q = HistoryQuery { scene: scene.clone(), author: author.clone(), session: None, before, limit: limit as usize };
    let rows = p.store.history(&q)?;
    let scope = match &scene {
        Some(s) => format!("{} / {s}", p.slug),
        None => p.slug.clone(),
    };
    let mut text = format!("history {scope}");
    if let Some(a) = &author {
        text.push_str(&format!(" by {a}"));
    }
    text.push_str(&format!(" · {}, newest first", plural(rows.len(), "change")));
    let next = if rows.len() == limit as usize { rows.last().map(|t| t.id) } else { None };
    if let Some(n) = next {
        text.push_str(&format!(" · older: before {n}"));
    }
    for t in &rows {
        text.push('\n');
        text.push_str(&line(t, scene.is_none()));
    }
    if rows.is_empty() {
        text.push_str("\nno changes yet");
    }
    let data = json!({ "project": p.slug, "scene": scene, "changes": rows.iter().map(row).collect::<Vec<_>>(), "next": next });
    Ok(ToolOutput::json(text, data))
}

// ───────────────────────────── undo / redo ─────────────────────────────

/// Most later changes the overwrite check reads; past that an undo needs `force`.
const SCAN: usize = 5_000;

/// `undo`: by `id` any change; without, the caller's newest change in the
/// scene that is not undone yet (`do` or `redo`; undo entries are skipped, so
/// repeated undos step back, and the result names a skipped undo-by-id and how
/// to bring its change back). Refuses with `conflict` when a later change (by
/// anyone) wrote what the undo would write back, unless `force`.
fn undo(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let id = args.i64("id")?;
    let force = args.flag("force", false)?;
    let scene_id = match (id, explicit_scene(ctx, &p, args)?) {
        (_, Some(s)) => s,
        (Some(id), None) => p.store.txn(id).map_err(|err| err.at("id"))?.info.scene,
        (None, None) => ctx.scene(&p, args)?.1.id.clone(),
    };
    // Pick the change first, so the check and the undo see the same one.
    let target = match id {
        Some(id) => Some(p.store.txn(id).map_err(|err| err.at("id"))?),
        None => match p.store.last_undoable(&scene_id, UndoScope::Author(&ctx.caller.name))? {
            Some(t) => Some(p.store.txn(t.id)?),
            None => None,
        },
    };
    let mut forced: Vec<i64> = Vec::new();
    let mut skipped: Vec<(i64, i64)> = Vec::new();
    if let Some(t) = target.as_ref().filter(|t| t.info.scene == scene_id && t.info.undone_by.is_none()) {
        let later = p.store.txns_after(&scene_id, t.info.id, SCAN)?;
        let at = if id.is_some() { "id" } else { "action" };
        forced = guard(&format!("undoing #{}", t.info.id), t, &later, force, at)?;
        if id.is_none() {
            skipped = later
                .iter()
                .filter(|l| l.info.author == ctx.caller.name && l.info.kind == TxnKind::Undo && l.info.undone_by.is_none())
                .filter_map(|l| l.info.undo_of.filter(|&o| o < t.info.id).map(|o| (l.info.id, o)))
                .collect();
        }
    }
    let pick = target.as_ref().map(|t| t.info.id);
    let (c, info) = e.undo(ctx.caller, &p, &scene_id, pick).map_err(|err| if id.is_some() && err.at.is_none() { err.at("id") } else { err })?;
    announce_listing(ctx, &p, &c);
    let by = if info.author == ctx.caller.name { String::new() } else { format!(" by {}", info.author) };
    let mut text = format!("{} · undid #{} \"{}\"{by} in {scene_id}", rev_prefix(&c), info.id, info.summary);
    if id.is_some() {
        text.push_str(" · redo reverts this");
    }
    if !forced.is_empty() {
        text.push_str(&format!(" · forced over later {}", id_list(&forced)));
    }
    match skipped.as_slice() {
        [] => {}
        [(u, o)] => text.push_str(&format!(
            "\nskipped your undo #{u} (of #{o}): plain undo steps back through your own changes and never reverts an undo; history {{\"action\":\"undo\",\"id\":{u}}} brings #{o} back"
        )),
        many => {
            let list: Vec<String> = many.iter().map(|(u, o)| format!("#{u} (of #{o})")).collect();
            text.push_str(&format!(
                "\nskipped your undos {}: plain undo never reverts an undo; undo one by id to bring its change back",
                list.join(", ")
            ));
        }
    }
    let skipped_ids: Vec<i64> = skipped.iter().map(|(u, _)| *u).collect();
    Ok(ToolOutput::json(text, json!({ "rev": c.rev, "txn": c.txn, "undone": info.id, "scene": scene_id, "forced": forced, "skipped": skipped_ids })))
}

/// `conflict` when applying `target`'s inverse (an undo, or a redo when
/// `target` is an undo entry) would overwrite live later changes, unless
/// `force`; returns the ids it forced over. `doing` starts the message
/// ("undoing #27"), `at` names the argument.
fn guard(doing: &str, target: &TxnRecord, later: &[TxnRecord], force: bool, at: &str) -> Result<Vec<i64>> {
    let conflicts = later_conflicts(target, later);
    let truncated = later.len() >= SCAN;
    let ids: Vec<i64> = conflicts.iter().map(|c| c.id).collect();
    if force || (conflicts.is_empty() && !truncated) {
        return Ok(ids);
    }
    let Some(newest) = conflicts.last() else {
        return Err(KaerError::conflict(format!("{doing}: more than {SCAN} later changes in the scene, too many to check what it would overwrite"))
            .with_hint("pass \"force\": true to apply it anyway, or restore a checkpoint")
            .at(at));
    };
    let mut what: Vec<&str> = Vec::new();
    for c in &conflicts {
        for w in &c.what {
            if !what.contains(&w.as_str()) {
                what.push(w);
            }
        }
    }
    let what = list_text(&what.into_iter().map(str::to_string).collect::<Vec<_>>(), 4);
    let named: Vec<String> = conflicts.iter().rev().map(|c| format!("#{} {} \"{}\"", c.id, c.author, crate::args::truncate_chars(&c.summary, 48))).collect();
    Err(KaerError::conflict(format!("{doing} would wipe {} to the same things ({what}): {}", plural(conflicts.len(), "later change"), list_text(&named, 3)))
        .with_hint(format!(
            "undo those first, newest first (history {{\"action\":\"undo\",\"id\":{}}}), or pass \"force\": true to go ahead and lose their edits there",
            newest.id
        ))
        .at(at))
}

/// `#38, #41` (at most 8, then `+N more`).
fn id_list(ids: &[i64]) -> String {
    list_text(&ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>(), 8)
}

/// `redo`: revert the caller's newest undo in the scene (right after undos,
/// before new changes of theirs). Refuses like `undo` when a later change
/// wrote the same things, unless `force`.
fn redo(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let e = ctx.engine;
    let p = ctx.project(args)?;
    let force = args.flag("force", false)?;
    let scene_id = match explicit_scene(ctx, &p, args)? {
        Some(s) => s,
        None => ctx.scene(&p, args)?.1.id.clone(),
    };
    let mut forced: Vec<i64> = Vec::new();
    if let Some(u) = p.store.last_redoable(&scene_id, UndoScope::Author(&ctx.caller.name))? {
        let rec = p.store.txn(u.id)?;
        let later = p.store.txns_after(&scene_id, u.id, SCAN)?;
        let doing = match u.undo_of {
            Some(o) => format!("redoing #{o}"),
            None => format!("redoing #{}", u.id),
        };
        forced = guard(&doing, &rec, &later, force, "action")?;
    }
    let (c, undo) = e.redo(ctx.caller, &p, &scene_id)?;
    announce_listing(ctx, &p, &c);
    let what = undo.summary.strip_prefix("undo: ").unwrap_or(&undo.summary).to_string();
    let original = undo.undo_of.map(|o| format!(" (#{o})")).unwrap_or_default();
    let mut text = format!("{} · redid \"{what}\"{original} in {scene_id}", rev_prefix(&c));
    if !forced.is_empty() {
        text.push_str(&format!(" · forced over later {}", id_list(&forced)));
    }
    Ok(ToolOutput::json(text, json!({ "rev": c.rev, "txn": c.txn, "redone": undo.undo_of, "scene": scene_id, "forced": forced })))
}

/// Emit `scene.list` when an undo / redo commit set a scene prop shown in
/// scene lists (name, size, duration, shot fields...).
fn announce_listing(ctx: &Ctx, p: &ProjectState, c: &Committed) {
    if c.noop {
        return;
    }
    let Some(txn) = c.txn else { return };
    let listed = p.store.txn(txn).map(|rec| ops_touch_listing(&rec.ops)).unwrap_or(false);
    if listed {
        ctx.engine.emit(Event::SceneList { project: p.slug.clone() });
    }
}

// ───────────────────────────── checkpoints ─────────────────────────────

fn checkpoint(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let p = ctx.project(args)?;
    let scene = explicit_scene(ctx, &p, args)?;
    let name = match args.nonempty("name")? {
        Some(n) => crate::args::truncate_chars(n, 120),
        None => format!("checkpoint {}", p.store.checkpoints(None)?.len() + 1),
    };
    let info = p.store.create_checkpoint(scene.as_deref(), &name)?;
    let scope = match &info.scene {
        Some(s) => s.clone(),
        None => format!("whole project ({})", plural(info.scenes, "scene")),
    };
    let text = format!(
        "checkpoint #{} \"{}\" · {scope} · restore: history {{\"action\":\"restore\",\"checkpoint\":{}}}",
        info.id, info.name, info.id
    );
    Ok(ToolOutput::json(text, serde_json::to_value(&info)?))
}

fn checkpoints(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let p = ctx.project(args)?;
    let scene = explicit_scene(ctx, &p, args)?;
    let limit = args.u32("limit")?.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
    let before = args.i64("before")?;
    let mut list = p.store.checkpoints(scene.as_deref())?;
    if let Some(b) = before {
        list.retain(|c| c.id < b);
    }
    let older = list.len().saturating_sub(limit);
    list.truncate(limit);
    let mut text = format!("{} in {}", plural(list.len(), "checkpoint"), p.slug);
    if let Some(s) = &scene {
        text.push_str(&format!(" for {s} (plus whole-project ones)"));
    }
    let next = if older > 0 { list.last().map(|c| c.id) } else { None };
    if let Some(n) = next {
        text.push_str(&format!(" · {older} older: before {n}"));
    }
    for c in &list {
        let scope = match &c.scene {
            Some(s) => s.clone(),
            None => format!("project ({})", plural(c.scenes, "scene")),
        };
        text.push_str(&format!("\n#{} \"{}\" · {scope} · {}", c.id, c.name, ago(c.created_ms)));
    }
    if list.is_empty() {
        text.push_str("\nmake one: history {\"action\":\"checkpoint\",\"name\":\"before lighting pass\"}");
    }
    Ok(ToolOutput::json(text, json!({ "checkpoints": list, "next": next })))
}

/// `missing "checkpoint"` with an example.
pub(crate) fn missing_checkpoint() -> KaerError {
    missing("checkpoint").with_hint("history {\"action\":\"restore\",\"checkpoint\":7}; history {\"action\":\"checkpoints\"} lists them")
}

