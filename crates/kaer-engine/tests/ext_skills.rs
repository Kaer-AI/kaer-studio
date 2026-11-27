//! `skills`: list / read / file / create for agents, person-only management,
//! project skills and `skills.changed`.

mod common;

use common::*;
use kaer_engine::{Caller, CallerKind, Engine, Event};
use serde_json::{json, Value};
use std::sync::Arc;

fn agent(e: &Engine) -> Caller {
    e.open_session("claude-code", CallerKind::Agent, None)
}

fn call(e: &Arc<Engine>, who: &Caller, args: Value) -> kaer_engine::ToolOutput {
    e.call_blocking(who, "skills", args)
}

/// Number of `skills.changed` events waiting on `rx`.
fn changes(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> usize {
    let mut n = 0;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, Event::SkillsChanged {}) {
            n += 1;
        }
    }
    n
}

fn names(data: &Value, group: &str) -> Vec<String> {
    data["skills"][group].as_array().map(|a| a.iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

#[test]
fn list_groups_builtins_and_hints_agents() {
    let (_d, e) = engine();
    let a = agent(&e);
    let out = call(&e, &a, json!({"action": "list"}));
    assert!(!out.is_error(), "{}", out.text);
    let first = out.text.lines().next().unwrap();
    assert!(first.contains("skills · ") && first.contains("built-in"), "{first}");
    assert!(out.text.contains("- anime-production — "), "{}", out.text);
    assert!(out.text.contains("hint: skills"), "{}", out.text);
    let builtin = names(&out.data, "builtin");
    for n in ["anime-production", "painting", "kaer-studio-basics"] {
        assert!(builtin.iter().any(|b| b == n), "{n} missing from {builtin:?}");
    }
    assert!(names(&out.data, "user").is_empty());
    let row = &out.data["skills"]["builtin"][0];
    for k in ["name", "title", "description", "source", "enabled"] {
        assert!(row.get(k).is_some(), "row lacks {k}: {row}");
    }
    assert!(row.get("path").is_none(), "agents do not see paths");
    assert_eq!(out.data["count"].as_u64().unwrap() as usize, builtin.len());
}

#[test]
fn read_and_file_return_the_body() {
    let (_d, e) = engine();
    let a = agent(&e);
    let out = call(&e, &a, json!({"action": "read", "name": "anime-production"}));
    assert!(!out.is_error(), "{}", out.text);
    assert!(out.text.starts_with("skill anime-production (built-in) · files: "), "{}", out.text);
    assert!(out.text.contains("references/checklist.md"), "{}", out.text);
    assert!(out.text.len() > 400, "body in the text");
    assert!(out.data["files"].as_array().unwrap().iter().any(|f| f == "references/checklist.md"));
    assert_eq!(out.data["title"], "Anime production");

    let file = call(&e, &a, json!({"action": "file", "name": "anime-production", "path": "references/checklist.md"}));
    assert!(!file.is_error(), "{}", file.text);
    assert!(file.text.starts_with("anime-production/references/checklist.md ("), "{}", file.text);
    assert!(file.data["bytes"].as_u64().unwrap() > 0);

    let missing = call(&e, &a, json!({"action": "read", "name": "anime-prodution"}));
    assert!(missing.is_error());
    let err = missing.error.as_ref().unwrap();
    assert_eq!(err.at.as_deref(), Some("name"), "{}", missing.text);
    assert!(missing.text.contains("anime-production"), "did-you-mean: {}", missing.text);

    let bad = call(&e, &a, json!({"action": "file", "name": "painting", "path": "../../etc/passwd"}));
    assert!(bad.is_error(), "{}", bad.text);
}

#[test]
fn agents_create_user_skills_and_changes_are_announced() {
    let (dir, e) = engine();
    let a = agent(&e);
    let mut rx = e.events().subscribe();
    let body = "# Neon signs\n\nPaint the tube core near white, then two soft glows.";
    let out = call(&e, &a, json!({"action": "create", "name": "neon-signs", "description": "Glowing neon in paintings", "body": body}));
    assert!(!out.is_error(), "{}", out.text);
    assert!(out.text.starts_with("created user skill neon-signs"), "{}", out.text);
    assert_eq!(changes(&mut rx), 1);
    assert!(dir.path().join("config/skills/neon-signs/SKILL.md").is_file());

    let list = call(&e, &a, json!({"action": "list"}));
    assert_eq!(names(&list.data, "user"), vec!["neon-signs"]);
    let read = call(&e, &a, json!({"action": "read", "name": "neon-signs"}));
    assert!(read.text.contains("two soft glows"), "{}", read.text);

    // Creating over it is a conflict that points at name.
    let again = call(&e, &a, json!({"action": "create", "name": "neon-signs", "description": "x", "body": "y"}));
    assert!(again.is_error());
    let err = again.error.as_ref().unwrap();
    assert_eq!((err.code.as_str(), err.at.as_deref()), ("conflict", Some("name")), "{}", again.text);

    // Bad names and missing fields.
    let bad = call(&e, &a, json!({"action": "create", "name": "Neon Signs!", "description": "x", "body": "y"}));
    assert!(bad.is_error(), "{}", bad.text);
    let missing = call(&e, &a, json!({"action": "create", "name": "ok-name", "body": "y"}));
    assert_eq!(missing.error.as_ref().unwrap().at.as_deref(), Some("description"), "{}", missing.text);
    assert_eq!(changes(&mut rx), 0);
}

#[test]
fn project_skills_live_in_the_project() {
    let (_d, e) = engine();
    let a = agent(&e);
    // No project yet: project scope is refused.
    let out = call(&e, &a, json!({"action": "create", "name": "house-style", "description": "Line weights", "body": "Use 3 px lines.", "scope": "project"}));
    assert_eq!(out.error.as_ref().map(|x| x.at.as_deref()), Some(Some("scope")), "{}", out.text);

    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    let out = call(&e, &a, json!({"action": "create", "name": "house-style", "description": "Line weights", "body": "Use 3 px lines.", "scope": "project", "project": slug}));
    assert!(!out.is_error(), "{}", out.text);
    let p = e.project(&slug).unwrap();
    assert!(p.dir().join("skills/house-style/SKILL.md").is_file(), "skill saved under the project folder");

    let list = call(&e, &a, json!({"action": "list", "project": slug}));
    assert_eq!(names(&list.data, "project"), vec!["house-style"]);
    assert!(list.text.contains(&format!("project {slug}")), "{}", list.text);

    let unknown = call(&e, &a, json!({"action": "list", "project": "nope"}));
    assert_eq!(unknown.error.as_ref().unwrap().at.as_deref(), Some("project"));
}

#[test]
fn management_is_person_only() {
    let (_d, e) = engine();
    let a = agent(&e);
    for args in [
        json!({"action": "update", "name": "painting", "description": "x"}),
        json!({"action": "delete", "name": "painting"}),
        json!({"action": "disable", "name": "painting"}),
        json!({"action": "enable", "name": "painting"}),
        json!({"action": "copy", "name": "painting"}),
        json!({"action": "import", "path": "/tmp/x"}),
    ] {
        let out = call(&e, &a, args.clone());
        assert!(out.is_error(), "{args} should be denied");
        assert_eq!(out.error.as_ref().unwrap().code.as_str(), "denied", "{args}: {}", out.text);
    }
    // And they are not offered to agents.
    let bad = call(&e, &a, json!({"action": "frobnicate"}));
    assert!(bad.is_error());
}

#[test]
fn the_person_manages_skills() {
    let (dir, e) = engine();
    let me = Caller::person();
    let a = agent(&e);
    let mut rx = e.events().subscribe();

    // disable hides it from agents (list and read) but not from the person
    let off = ok(&e, "skills", json!({"action": "disable", "name": "painting"}));
    assert!(off.text.starts_with("turned off skill painting"), "{}", off.text);
    assert_eq!(changes(&mut rx), 1);
    let list = call(&e, &a, json!({"action": "list"}));
    assert!(!list.text.contains("- painting — "), "{}", list.text);
    assert!(list.text.contains("turned off by the person: painting"), "{}", list.text);
    let read = call(&e, &a, json!({"action": "read", "name": "painting"}));
    assert_eq!(read.error.as_ref().unwrap().code.as_str(), "denied", "{}", read.text);
    let mine = call(&e, &me, json!({"action": "list"}));
    assert!(mine.text.contains("- painting [off] — "), "{}", mine.text);
    ok(&e, "skills", json!({"action": "enable", "name": "painting"}));
    assert!(!call(&e, &a, json!({"action": "read", "name": "painting"})).is_error());

    // copy a built-in to user skills; it shadows the built-in, then update and delete it
    let copied = ok(&e, "skills", json!({"action": "copy", "name": "effects"}));
    assert!(copied.text.contains("copied skill effects"), "{}", copied.text);
    let list = call(&e, &me, json!({"action": "list"}));
    assert_eq!(names(&list.data, "user"), vec!["effects"]);
    let updated = ok(&e, "skills", json!({"action": "update", "name": "effects", "description": "My effects notes"}));
    assert_eq!(updated.data["source"], "user");
    let read = call(&e, &a, json!({"action": "read", "name": "effects"}));
    assert_eq!(read.data["description"], "My effects notes");
    assert_eq!(read.data["source"], "user");
    let gone = ok(&e, "skills", json!({"action": "delete", "name": "effects"}));
    assert!(gone.text.starts_with("deleted user skill effects"), "{}", gone.text);
    let read = call(&e, &a, json!({"action": "read", "name": "effects"}));
    assert_eq!(read.data["source"], "builtin", "built-in visible again");

    // import a folder
    let src = dir.path().join("incoming/ink-wash");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("SKILL.md"), "---\nname: ink-wash\ndescription: Ink wash backgrounds\n---\n\n# Ink wash\n\nWet on wet.\n").unwrap();
    let imported = ok(&e, "skills", json!({"action": "import", "path": src.display().to_string()}));
    assert!(imported.text.starts_with("imported skill ink-wash"), "{}", imported.text);
    let rel = fails(&e, "skills", json!({"action": "import", "path": "incoming/ink-wash"}));
    assert_eq!(rel.1.error.as_ref().unwrap().at.as_deref(), Some("path"));
    // enable, copy, update, delete, import (failed calls announce nothing)
    assert_eq!(changes(&mut rx), 5);
}

#[test]
fn rows_carry_the_revision_and_update_refuses_a_stale_one() {
    let (_d, e) = engine();
    let a = agent(&e);
    ok(&e, "skills", json!({"action": "copy", "name": "effects"}));
    let list = ok(&e, "skills", json!({"action": "list"}));
    let row = list.data["skills"]["user"][0].clone();
    let rev = row["rev"].as_str().expect("rows carry rev").to_string();
    assert_eq!(rev.len(), 16, "{row}");
    assert!(list.data["skills"]["builtin"][0]["rev"].is_string(), "built-ins too");
    let read = call(&e, &a, json!({"action": "read", "name": "effects"}));
    assert_eq!(read.data["rev"], json!(rev), "agents see it in read");

    // The person edits SKILL.md by hand after the app read it.
    let path = std::path::Path::new(row["path"].as_str().unwrap()).join("SKILL.md");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}\nHand-written note.\n")).unwrap();
    let now = ok(&e, "skills", json!({"action": "read", "name": "effects"})).data["rev"].as_str().unwrap().to_string();
    assert_ne!(now, rev);

    // An update made from the stale read is refused and names the current revision.
    let (code, out) = fails(&e, "skills", json!({"action": "update", "name": "effects", "description": "Mine", "rev": rev}));
    assert_eq!(code, "conflict", "{}", out.text);
    let err = out.error.unwrap();
    assert_eq!(err.at.as_deref(), Some("rev"));
    assert!(err.message.contains(&now), "{}", err.message);
    assert!(err.hint.as_deref().unwrap_or("").contains("read the skill again"), "{:?}", err.hint);
    assert!(std::fs::read_to_string(&path).unwrap().contains("Hand-written note."), "the hand edit survived");

    // With the current revision it goes through; without one it is not checked.
    let done = ok(&e, "skills", json!({"action": "update", "name": "effects", "description": "Mine", "rev": now}));
    assert_ne!(done.data["rev"], json!(now), "a new revision after the edit");
    assert!(std::fs::read_to_string(&path).unwrap().contains("Hand-written note."));
    ok(&e, "skills", json!({"action": "update", "name": "effects", "description": "Mine again"}));
}

#[test]
fn list_shows_skill_folders_that_cannot_load() {
    let (dir, e) = engine();
    let a = agent(&e);
    let user = dir.path().join("config/skills");
    for i in 0..4 {
        let f = user.join(format!("broken-{i}"));
        std::fs::create_dir_all(&f).unwrap();
        std::fs::write(f.join("SKILL.md"), format!("---\nname: broken-{i}\ndescription oops\n---\nbody")).unwrap();
    }
    for name in ["Neon Signs", "Ink Wash", "Sky Glow"] {
        std::fs::create_dir_all(user.join(name)).unwrap();
        std::fs::write(user.join(name).join("SKILL.md"), "---\ndescription: d\n---\nbody").unwrap();
    }
    let out = call(&e, &a, json!({"action": "list"}));
    assert!(!out.is_error(), "{}", out.text);
    assert!(out.text.contains("\n7 skill folders could not be loaded"), "{}", out.text);
    let listed: Vec<&str> = out.text.lines().filter(|l| l.contains(" (user): ")).collect();
    assert_eq!(listed.len(), 5, "{}", out.text);
    assert!(out.text.contains("\n+2 more"), "{}", out.text);
    assert!(out.text.contains("- broken-0 (user): ") && out.text.contains("(at SKILL.md:3)"), "{}", out.text);
    let problems = out.data["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 7);
    let neon = problems.iter().find(|p| p["folder"] == "Neon Signs").expect("misnamed folder listed");
    assert_eq!(neon["source"], "user");
    assert!(neon["error"]["hint"].as_str().unwrap().contains("neon-signs"), "{neon}");
    assert!(neon.get("path").is_none(), "agents do not see paths");
    let mine = ok(&e, "skills", json!({"action": "list"}));
    assert!(mine.data["problems"][0]["path"].is_string());

    // Healthy folders: no problem lines.
    let (_d2, clean) = engine();
    let out = call(&clean, &agent(&clean), json!({"action": "list"}));
    assert!(!out.text.contains("could not be loaded"), "{}", out.text);
    assert_eq!(out.data["problems"], json!([]));
}

#[test]
fn long_skill_lists_stay_short_in_text() {
    let (_d, e) = engine();
    let a = agent(&e);
    for i in 0..80 {
        let out = call(&e, &a, json!({"action": "create", "name": format!("note-{i:02}"), "description": "A note", "body": "Body."}));
        assert!(!out.is_error(), "{}", out.text);
    }
    let out = call(&e, &a, json!({"action": "list"}));
    let lines = out.text.lines().filter(|l| l.starts_with("- ")).count();
    assert_eq!(lines, 60, "{}", out.text);
    let total = out.data["count"].as_u64().unwrap() as usize;
    assert!(out.text.contains(&format!("\n+{} more, by name", total - 60)), "{}", out.text);
    // The skills past the cap are named, so `read` reaches them from the text alone.
    assert!(out.text.contains("note-79") && !out.text.contains("- note-79"), "{}", out.text);
    assert!(out.text.len() < 16_000, "{} bytes", out.text.len());
    assert_eq!(out.data["skills"]["user"].as_array().unwrap().len(), 80, "data keeps every row");
}

/// The `skills` and `ext` examples in docs/TOOLS.md pass the catalog schemas
/// (one JSON object per line in those sections).
#[test]
fn tools_md_examples_for_skills_and_ext_validate() {
    let md = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/TOOLS.md"));
    for name in ["skills", "ext"] {
        let start = md.find(&format!("\n### {name}\n")).unwrap_or_else(|| panic!("no {name} section"));
        let section = &md[start + 1..];
        let section = &section[..section[4..].find("\n### ").map(|i| i + 4).unwrap_or(section.len())];
        let fence = section.split("```json\n").nth(1).and_then(|s| s.split("```").next()).expect("json fence");
        let tool = kaer_engine::catalog::tool(name).expect("tool");
        let mut n = 0;
        for line in fence.lines().filter(|l| !l.trim().is_empty()) {
            let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{name}: bad JSON {e}: {line}"));
            if let Err(e) = tool.check(&v) {
                panic!("{name} example fails the schema: {}\n{line}", e.to_line());
            }
            n += 1;
        }
        assert!(n >= 4, "{name}: {n} examples");
    }
    assert_eq!(kaer_engine::catalog::catalog().len(), 17);
    let bytes = serde_json::to_string(&kaer_engine::catalog::catalog_json()).unwrap().len();
    assert!(bytes < 40_000, "catalog JSON is {bytes} bytes");
}
