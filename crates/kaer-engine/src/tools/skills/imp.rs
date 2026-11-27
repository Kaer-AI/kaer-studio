//! The `skills` handler.
//!
//! Text is written for agents (one line per skill, descriptions clipped);
//! `data` carries the full rows for the app. Disabled skills are hidden from
//! agents (the person turned them off) but listed for the person.

use crate::args::{missing, truncate_chars, Args};
use crate::engine::{Ctx, Engine};
use crate::events::Event;
use crate::output::ToolOutput;
use crate::projects::ProjectState;
use kaer_core::{KaerError, Result};
use kaer_skills::{Skill, SkillPatch, SkillProblem, SkillRegistry, SkillScope, SkillSource, SkillSummary};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::Arc;

/// Actions agents may call.
const AGENT_ACTIONS: &[&str] = &["list", "read", "file", "create"];
/// Every action (the person's UI also uses the person-only ones).
const ALL_ACTIONS: &[&str] = &["list", "read", "file", "create", "update", "delete", "enable", "disable", "copy", "import"];

/// Longest description shown per skill in list text.
const LIST_DESCRIPTION_CHARS: usize = 140;
/// Skill lines in list text (every row stays in `data`).
const LIST_LINES: usize = 60;
/// Broken skill folders named in list text.
const LIST_PROBLEMS: usize = 5;
/// Characters of names listed for the skills past [`LIST_LINES`].
const LIST_MORE_CHARS: usize = 3000;

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("list")? {
        "list" => list(ctx, args),
        "read" => read(ctx, args),
        "file" => file(ctx, args),
        "create" => create(ctx, args),
        "update" => person(ctx, args, "update", update),
        "delete" => person(ctx, args, "delete", delete),
        "enable" => person(ctx, args, "enable", |c, a| set_enabled(c, a, true)),
        "disable" => person(ctx, args, "disable", |c, a| set_enabled(c, a, false)),
        "copy" => person(ctx, args, "copy", copy),
        "import" => person(ctx, args, "import", import),
        other => {
            let known = if ctx.caller.is_person() { ALL_ACTIONS } else { AGENT_ACTIONS };
            Err(crate::tools::bad_action(other, known))
        }
    }
}

/// Person-only actions: the engine already denies other callers; check again
/// (defence in depth), run, then announce the change.
fn person(ctx: &Ctx, args: &Args, action: &str, f: fn(&Ctx, &Args) -> Result<ToolOutput>) -> Result<ToolOutput> {
    ctx.caller.require_person(&format!("skills {action}"))?;
    let out = f(ctx, args)?;
    ctx.engine.emit(Event::SkillsChanged {});
    Ok(out)
}

// ───────────────────────────── registry access ─────────────────────────────

/// Run `f` with the registry pointed at `project`'s skills
/// (`<project dir>/skills`), serialised with every other skills call.
fn with_registry<R>(engine: &Engine, project: Option<&ProjectState>, f: impl FnOnce(&SkillRegistry) -> R) -> R {
    let _g = engine.skills_lock.lock();
    engine.skills().set_project(project.map(ProjectState::dir));
    f(engine.skills())
}

/// The project whose skills are included: `project` when given (must exist),
/// else the caller's current project, else none (skills work without projects).
fn project(ctx: &Ctx, args: &Args) -> Result<Option<Arc<ProjectState>>> {
    match args.nonempty("project")? {
        Some(p) => ctx.engine.find_project(p).map(Some).map_err(|e| e.at("project")),
        None => Ok(ctx.engine.resolve_project(ctx.caller, None).ok()),
    }
}

fn name_arg(args: &Args) -> Result<&str> {
    args.nonempty("name")?.ok_or_else(|| missing("name").with_hint("skills {\"action\":\"list\"} shows the names"))
}

fn scope_arg(args: &Args, default: SkillScope) -> Result<SkillScope> {
    match args.nonempty("scope")? {
        Some(s) => SkillScope::parse(s),
        None => Ok(default),
    }
}

// ───────────────────────────── rows and labels ─────────────────────────────

/// "anime-production" → "Anime production".
pub(crate) fn title_of(name: &str) -> String {
    let words = name.replace('-', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn source_label(source: SkillSource) -> &'static str {
    match source {
        SkillSource::BuiltIn => "built-in",
        SkillSource::User => "user",
        SkillSource::Project => "project",
    }
}

/// One skill as the app and agents see it in `data`.
fn row(s: &SkillSummary, person: bool) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), json!(s.name));
    m.insert("title".into(), json!(title_of(&s.name)));
    m.insert("description".into(), json!(s.description));
    m.insert("source".into(), json!(s.source.as_str()));
    m.insert("enabled".into(), json!(s.enabled));
    m.insert("shadowed".into(), json!(s.shadowed));
    m.insert("tags".into(), json!(s.tags));
    m.insert("files".into(), json!(s.files.len()));
    // Pass it back to `update` so an edit made since is not overwritten.
    m.insert("rev".into(), json!(s.rev));
    if person {
        if let Some(p) = &s.path {
            m.insert("path".into(), json!(p.display().to_string()));
        }
    }
    Value::Object(m)
}

// ───────────────────────────── list ─────────────────────────────

/// A problem's message; agents get the folder name in place of its local
/// path (I/O errors name the file), as rows give `path` to the person only.
fn problem_message(p: &SkillProblem, person: bool) -> String {
    if person {
        return p.error.message.clone();
    }
    p.error.message.replace(&p.path.display().to_string(), &p.folder)
}

/// A folder that could not be loaded, for `data.problems`.
fn problem_row(p: &SkillProblem, person: bool) -> Value {
    let mut m = Map::new();
    m.insert("folder".into(), json!(p.folder));
    m.insert("source".into(), json!(p.source.as_str()));
    m.insert("error".into(), json!({"code": p.error.code.as_str(), "message": problem_message(p, person), "hint": p.error.hint, "at": p.error.at}));
    if person {
        m.insert("path".into(), json!(p.path.display().to_string()));
    }
    Value::Object(m)
}

/// `- Neon Signs (user): <message> (at SKILL.md:3) — <hint>`.
fn problem_line(p: &SkillProblem, person: bool) -> String {
    let mut line = format!("- {} ({}): {}", p.folder, source_label(p.source), truncate_chars(&problem_message(p, person), LIST_DESCRIPTION_CHARS));
    if let Some(at) = &p.error.at {
        line.push_str(&format!(" (at {at})"));
    }
    if let Some(h) = &p.error.hint {
        line.push_str(&format!(" — {}", truncate_chars(h, LIST_DESCRIPTION_CHARS)));
    }
    line
}

/// A skill shown in list text: its name and its line.
type Shown<'a> = (&'a str, String);

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "project"])?;
    let project = project(ctx, args)?;
    let (all, problems) = with_registry(ctx.engine, project.as_deref(), |r| (r.list(), r.problems()));
    let person = ctx.caller.is_person();
    let shadowing: Vec<&str> = all.iter().filter(|s| s.shadowed).map(|s| s.name.as_str()).collect();

    // Per source: data rows, and (name, text line) of each skill shown.
    let mut groups: [(SkillSource, Vec<Value>, Vec<Shown>); 3] =
        [(SkillSource::BuiltIn, vec![], vec![]), (SkillSource::User, vec![], vec![]), (SkillSource::Project, vec![], vec![])];
    let mut disabled: Vec<&str> = Vec::new();
    let mut shown = 0usize;
    for s in &all {
        let Some(group) = groups.iter_mut().find(|g| g.0 == s.source) else { continue };
        group.1.push(row(s, person));
        if s.shadowed {
            continue;
        }
        if !s.enabled && !person {
            disabled.push(&s.name);
            continue;
        }
        shown += 1;
        let mut line = format!("- {}", s.name);
        if !s.enabled {
            line.push_str(" [off]");
        }
        if s.source != SkillSource::BuiltIn && shadowing.contains(&s.name.as_str()) {
            line.push_str(" (overrides a built-in or user copy)");
        }
        line.push_str(" — ");
        line.push_str(&truncate_chars(&s.description, LIST_DESCRIPTION_CHARS));
        group.2.push((s.name.as_str(), line));
    }

    let counts: Vec<String> = groups
        .iter()
        .filter(|g| !g.2.is_empty())
        .map(|g| format!("{} {}", g.2.len(), source_label(g.0)))
        .collect();
    let mut text = format!("{shown} skills");
    if !counts.is_empty() {
        text.push_str(&format!(" · {}", counts.join(" · ")));
    }
    if let Some(p) = &project {
        text.push_str(&format!(" · project {}", p.slug));
    }
    let mut budget = LIST_LINES;
    let mut rest: Vec<&str> = Vec::new();
    for g in &groups {
        if g.2.is_empty() {
            continue;
        }
        if budget > 0 {
            text.push('\n');
            text.push_str(source_label(g.0));
        }
        for (i, (name, line)) in g.2.iter().enumerate() {
            if i < budget {
                text.push('\n');
                text.push_str(line);
            } else {
                rest.push(*name);
            }
        }
        budget -= g.2.len().min(budget);
    }
    if !rest.is_empty() {
        text.push_str(&more_names(&rest));
    }
    if !disabled.is_empty() {
        let names: Vec<&str> = disabled.iter().take(LIST_LINES).copied().collect();
        let more = if disabled.len() > LIST_LINES { format!(" +{} more", disabled.len() - LIST_LINES) } else { String::new() };
        text.push_str(&format!("\n{} turned off by the person: {}{more}", disabled.len(), names.join(", ")));
    }
    if !problems.is_empty() {
        let n = problems.len();
        text.push_str(&format!("\n{n} skill folder{} could not be loaded (fix the SKILL.md or rename the folder):", if n == 1 { "" } else { "s" }));
        for p in problems.iter().take(LIST_PROBLEMS) {
            text.push('\n');
            text.push_str(&problem_line(p, person));
        }
        if n > LIST_PROBLEMS {
            text.push_str(&format!("\n+{} more (data.problems lists every one)", n - LIST_PROBLEMS));
        }
    }
    if !person {
        text.push_str("\nhint: skills {\"action\":\"read\",\"name\":\"…\"} before starting that kind of work");
    }
    let [(_, builtin, _), (_, user, _), (_, proj, _)] = groups;
    let problems: Vec<Value> = problems.iter().map(|p| problem_row(p, person)).collect();
    let data = json!({
        "count": shown,
        "project": project.as_ref().map(|p| p.slug.clone()),
        "skills": { "builtin": builtin, "user": user, "project": proj },
        "problems": problems,
    });
    Ok(ToolOutput::json(text, data))
}

/// `+N more, by name (skills {read} reads any): a, b, …` for the skills past
/// [`LIST_LINES`]; names past [`LIST_MORE_CHARS`] are only counted.
fn more_names(rest: &[&str]) -> String {
    let mut names = String::new();
    let mut named = 0;
    for name in rest {
        if names.len() + name.len() + 2 > LIST_MORE_CHARS {
            break;
        }
        if named > 0 {
            names.push_str(", ");
        }
        names.push_str(name);
        named += 1;
    }
    let mut line = format!("\n+{} more, by name (skills {{\"action\":\"read\",\"name\":\"…\"}} reads any): {names}", rest.len());
    if named < rest.len() {
        line.push_str(&format!(" … and {} more (data.skills lists every row)", rest.len() - named));
    }
    line
}

// ───────────────────────────── read / file ─────────────────────────────

/// An agent may not read a skill the person turned off.
fn check_enabled(ctx: &Ctx, s: &SkillSummary) -> Result<()> {
    if s.enabled || ctx.caller.is_person() {
        return Ok(());
    }
    Err(KaerError::denied(format!("skill \"{}\" is turned off by the person", s.name))
        .with_hint("pick another one from skills {\"action\":\"list\"}")
        .at("name"))
}

fn read(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "name", "project"])?;
    let name = name_arg(args)?;
    let project = project(ctx, args)?;
    let skill: Skill = with_registry(ctx.engine, project.as_deref(), |r| r.read(name)).map_err(at_name)?;
    check_enabled(ctx, &skill.summary)?;
    let s = &skill.summary;
    let mut head = format!("skill {} ({})", s.name, source_label(s.source));
    if s.files.is_empty() {
        head.push_str(" · no extra files");
    } else {
        head.push_str(&format!(" · files: {}", s.files.join(", ")));
    }
    let person = ctx.caller.is_person();
    let mut data = row(s, person);
    if let Value::Object(m) = &mut data {
        m.insert("files".into(), json!(s.files));
        // Agents get the body in the text; the app reads it from data.
        if person {
            m.insert("body".into(), json!(skill.body));
        }
    }
    let text = format!("{head}\n\n{}", skill.body.trim_end());
    Ok(ToolOutput::json(text, data))
}

fn file(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "name", "path", "project"])?;
    let name = name_arg(args)?;
    let path = args.nonempty("path")?.ok_or_else(|| missing("path").with_hint("skills {\"action\":\"read\"} lists a skill's files"))?;
    let project = project(ctx, args)?;
    let (summary, content) = with_registry(ctx.engine, project.as_deref(), |r| -> Result<(SkillSummary, String)> {
        let skill = r.read(name).map_err(at_name)?;
        let text = r.file(name, path).map_err(|e| if e.at.is_none() { e.at("path") } else { e })?;
        Ok((skill.summary, text))
    })?;
    check_enabled(ctx, &summary)?;
    let mut data = json!({ "name": summary.name, "path": path, "bytes": content.len() });
    if ctx.caller.is_person() {
        data["text"] = json!(content);
    }
    let text = format!("{}/{} ({})\n{}", summary.name, path, size_label(content.len()), content.trim_end());
    Ok(ToolOutput::json(text, data))
}

fn size_label(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

fn at_name(e: KaerError) -> KaerError {
    if e.at.is_none() {
        e.at("name")
    } else {
        e
    }
}

// ───────────────────────────── create ─────────────────────────────

fn create(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "name", "description", "body", "scope", "project"])?;
    let name = name_arg(args)?;
    kaer_skills::validate_name(name)?;
    let description = args
        .nonempty("description")?
        .ok_or_else(|| missing("description").with_hint("one line saying when to use the skill"))?;
    let body = args.nonempty("body")?.ok_or_else(|| missing("body").with_hint("the SKILL.md markdown: when to use it, steps, examples"))?;
    let scope = scope_arg(args, SkillScope::User)?;
    let project = project(ctx, args)?;
    if scope == SkillScope::Project && project.is_none() {
        return Err(KaerError::invalid("project scope needs a project").at("scope").with_hint("open or create a project first, or use scope \"user\""));
    }
    let summary = with_registry(ctx.engine, project.as_deref(), |r| r.create(scope, name, description, body, false)).map_err(|e| {
        if e.code == kaer_core::ErrorCode::Conflict {
            at_name(e).with_hint("pick another name; only the person can edit an existing skill")
        } else {
            at_name(e)
        }
    })?;
    ctx.engine.emit(Event::SkillsChanged {});
    let text = format!("created {} skill {}\nread it with skills {{\"action\":\"read\",\"name\":\"{}\"}}", scope_word(scope), summary.name, summary.name);
    Ok(ToolOutput::json(text, row(&summary, ctx.caller.is_person())))
}

fn scope_word(scope: SkillScope) -> &'static str {
    match scope {
        SkillScope::User => "user",
        SkillScope::Project => "project",
    }
}

// ───────────────────────────── person-only ─────────────────────────────

/// `update {name, description?, body?, tags?, rev?}`: with `rev` (from list or
/// read) the edit fails with `conflict` when the SKILL.md changed since.
fn update(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "name", "description", "body", "tags", "rev", "project"])?;
    let name = name_arg(args)?;
    let patch = SkillPatch {
        description: args.str("description")?.map(str::to_string),
        body: args.str("body")?.map(str::to_string),
        tags: args.strings("tags")?,
    };
    if patch.description.is_none() && patch.body.is_none() && patch.tags.is_none() {
        return Err(KaerError::invalid("nothing to update").with_hint("pass description, body and/or tags"));
    }
    let rev = args.nonempty("rev")?;
    let project = project(ctx, args)?;
    let s = with_registry(ctx.engine, project.as_deref(), |r| r.update_checked(name, patch, rev)).map_err(at_name)?;
    Ok(ToolOutput::json(format!("updated skill {} ({})", s.name, source_label(s.source)), row(&s, true)))
}

fn delete(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "name", "scope", "project"])?;
    let name = name_arg(args)?;
    let scope = match args.nonempty("scope")? {
        Some(s) => Some(SkillScope::parse(s)?),
        None => None,
    };
    let project = project(ctx, args)?;
    let s = with_registry(ctx.engine, project.as_deref(), |r| r.delete(name, scope)).map_err(at_name)?;
    Ok(ToolOutput::json(format!("deleted {} skill {}", source_label(s.source), s.name), row(&s, true)))
}

fn set_enabled(ctx: &Ctx, args: &Args, enabled: bool) -> Result<ToolOutput> {
    args.only(&["action", "name", "project"])?;
    let name = name_arg(args)?;
    let project = project(ctx, args)?;
    let s = with_registry(ctx.engine, project.as_deref(), |r| r.set_enabled(name, enabled)).map_err(at_name)?;
    let word = if enabled { "turned on" } else { "turned off" };
    Ok(ToolOutput::json(format!("{word} skill {}", s.name), row(&s, true)))
}

fn copy(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "name", "project"])?;
    let name = name_arg(args)?;
    let project = project(ctx, args)?;
    let s = with_registry(ctx.engine, project.as_deref(), |r| r.copy_to_user(name)).map_err(at_name)?;
    Ok(ToolOutput::json(format!("copied skill {} into your skills (it now overrides the original)", s.name), row(&s, true)))
}

fn import(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "path", "scope", "project"])?;
    let path = args.nonempty("path")?.ok_or_else(|| missing("path").with_hint("the folder that holds SKILL.md"))?;
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err(KaerError::invalid("path must be absolute").at("path").with_hint("pass the full path of the skill folder"));
    }
    let scope = scope_arg(args, SkillScope::User)?;
    let project = project(ctx, args)?;
    if scope == SkillScope::Project && project.is_none() {
        return Err(KaerError::invalid("project scope needs a project").at("scope").with_hint("open a project first, or use scope \"user\""));
    }
    let s = with_registry(ctx.engine, project.as_deref(), |r| r.import_dir(path, scope)).map_err(|e| if e.at.is_none() { e.at("path") } else { e })?;
    Ok(ToolOutput::json(format!("imported skill {} ({})", s.name, scope_word(scope)), row(&s, true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(title_of("anime-production"), "Anime production");
        assert_eq!(title_of("x"), "X");
        assert_eq!(title_of(""), "");
    }

    #[test]
    fn sizes() {
        assert_eq!(size_label(10), "10 B");
        assert_eq!(size_label(2048), "2.0 KB");
    }
}
