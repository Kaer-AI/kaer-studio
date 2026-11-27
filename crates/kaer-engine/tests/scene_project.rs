//! engine-scene: the `project` and `scene` tools.

mod common;

use common::*;
use kaer_core::model::{NodeKind, SceneKind};
use kaer_engine::{Caller, CallerKind, Engine, Event};
use serde_json::{json, Value};
use std::sync::Arc;

/// Event types received so far.
fn drain(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        out.push(serde_json::to_value(&ev).unwrap());
    }
    out
}

fn types(events: &[Value]) -> Vec<String> {
    events.iter().map(|e| e["type"].as_str().unwrap_or("").to_string()).collect()
}

fn scene_ids(e: &Arc<Engine>, project: &str) -> Vec<String> {
    e.project(project).unwrap().store.scenes().unwrap().into_iter().map(|s| s.id).collect()
}

#[test]
fn templates_create_their_scenes_and_open_them() {
    let (_d, e) = engine();
    let mut rx = e.events().subscribe();

    let out = ok(&e, "project", json!({"action": "create", "name": "Sakura Run", "template": "anime", "brief": "Hana chases the last train."}));
    assert_eq!(out.text.lines().next().unwrap(), "created project sakura-run (anime) · scenes: character-sheet, shot-01, shot-02, shot-03 · open: character-sheet · brief saved");
    assert_eq!(out.data["id"], "sakura-run");
    assert_eq!(scene_ids(&e, "sakura-run"), ["character-sheet", "shot-01", "shot-02", "shot-03"]);
    let s1 = scene(&e, "sakura-run", "shot-01");
    assert_eq!((s1.kind, s1.duration, s1.fps, s1.width), (SceneKind::Shot, 72, 24, 1920));
    assert_eq!(e.project("sakura-run").unwrap().store.meta().unwrap().brief, "Hana chases the last train.");
    let f = e.focus();
    assert_eq!((f.project.as_deref(), f.scene.as_deref()), (Some("sakura-run"), Some("character-sheet")));
    assert!(types(&drain(&mut rx)).contains(&"projects.changed".to_string()));

    ok(&e, "project", json!({"action": "create", "name": "Study", "template": "painting"}));
    let p = scene(&e, "study", "painting");
    assert_eq!((p.width, p.height, p.background.as_deref()), (2048, 1536, Some("#ffffff")));
    assert_eq!(p.roots, ["paint"]);
    let NodeKind::Paint { w, h, cels, .. } = &p.nodes["paint"].kind else { panic!("paint layer") };
    assert_eq!((*w, *h, cels.len()), (2048, 1536, 1));

    ok(&e, "project", json!({"action": "create", "name": "Boards", "template": "storyboard", "fps": 12}));
    let ids = scene_ids(&e, "boards");
    assert_eq!(ids.len(), 6);
    assert_eq!(ids[5], "shot-06");
    assert_eq!(scene(&e, "boards", "shot-03").duration, 24);

    ok(&e, "project", json!({"action": "create", "name": "Blank one", "width": 800, "height": 600}));
    let c = scene(&e, "blank-one", "canvas");
    assert_eq!((c.kind, c.width, c.height), (SceneKind::Still, 800, 600));

    // An agent's create moves its own context, not the person's focus.
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "project", json!({"action": "create", "name": "Agent piece", "template": "anime"}));
    assert!(!out.is_error(), "{}", out.text);
    assert_eq!(e.focus().project.as_deref(), Some("blank-one"));
    assert_eq!(e.sessions().context(&agent.session), (Some("agent-piece".into()), Some("character-sheet".into())));
    let out = e.call_blocking(&agent, "scene", json!({"action": "list"}));
    assert!(out.text.starts_with("4 scenes in agent-piece"), "{}", out.text);

    let (code, out) = fails(&e, "project", json!({"action": "create", "name": "x", "template": "animee"}));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("template"));
    let (_, out) = fails(&e, "project", json!({"action": "create", "name": "x", "width": 0}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("width"));
}

#[test]
fn project_list_open_info_update() {
    let (_d, e) = engine();
    ok(&e, "project", json!({"action": "create", "name": "First", "template": "storyboard"}));
    ok(&e, "project", json!({"action": "create", "name": "Second"}));

    let out = ok(&e, "project", json!({"action": "list"}));
    assert!(out.text.starts_with("2 projects (newest first)"), "{}", out.text);
    let rows = out.data["projects"].as_array().unwrap();
    assert_eq!(rows[0]["id"], "second");
    assert_eq!(rows[0]["current"], true);
    assert_eq!(rows[1]["scenes"], 6);

    let agent = e.open_session("Cursor", CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "project", json!({"action": "open", "id": "first", "scene": "shot-03"}));
    assert!(out.text.starts_with("opened first"), "{}", out.text);
    assert!(out.text.contains("- shot-03 \"Shot 3\" shot 1920×1080 @24fps 48f (2.0s) · todo · rev 0 · 0 nodes · current"), "{}", out.text);
    assert!(out.text.contains("film: 6 shots · 288f (12.0s)"), "{}", out.text);
    assert_eq!(e.sessions().context(&agent.session), (Some("first".into()), Some("shot-03".into())));
    assert_eq!(e.focus().project.as_deref(), Some("second"), "an agent does not move the person's focus");
    // Its next calls use that context.
    let out = e.call_blocking(&agent, "read", json!({}));
    assert!(out.text.starts_with("scene shot-03"), "{}", out.text);

    let out = ok(&e, "project", json!({"action": "info", "id": "first"}));
    assert_eq!(out.data["film"]["shots"], 6);
    assert_eq!(out.data["settings"]["fps"], 24);
    assert_eq!(out.data["library"]["items"], 0);
    assert_eq!(out.data["reviews"]["open"], 0);
    // The workspace listing (GET /api/state) carries frame settings and the template.
    let state = e.state().unwrap();
    let row = state["projects"].as_array().unwrap().iter().find(|p| p["slug"] == "first").expect("first listed").clone();
    assert_eq!((&row["template"], &row["fps"]), (&json!("storyboard"), &json!(24)));
    assert_eq!((&row["width"], &row["height"]), (&out.data["settings"]["width"], &out.data["settings"]["height"]));
    let out = ok(&e, "project", json!({"action": "info", "id": "second"}));
    assert!(out.text.contains("\nfilm: 0 shots · 0f (0.0s) ·"), "{}", out.text);

    let mut rx = e.events().subscribe();
    let out = ok(&e, "project", json!({"action": "update", "id": "first", "name": "First Light", "brief": "dawn", "fps": 12, "background": "#101820"}));
    assert!(out.text.starts_with("updated project first: name \"First Light\", brief, fps 12, background #101820"), "{}", out.text);
    assert!(out.text.contains("existing scenes keep"), "{}", out.text);
    let evs = types(&drain(&mut rx));
    assert!(evs.contains(&"project.changed".to_string()) && evs.contains(&"projects.changed".to_string()), "{evs:?}");
    let meta = e.project("first").unwrap().store.meta().unwrap();
    assert_eq!((meta.name.as_str(), meta.settings.fps, meta.settings.background.as_deref()), ("First Light", 12, Some("#101820")));
    let out = ok(&e, "project", json!({"action": "update", "id": "first", "brief": "dawn"}));
    assert_eq!(out.text, "project first (no change)");
    // Scenes created later use the new defaults.
    let out = ok(&e, "scene", json!({"action": "create", "project": "first", "kind": "shot"}));
    assert_eq!(out.data["fps"], 12);
    assert_eq!(out.data["duration"], 36);
}

#[test]
fn delete_is_person_only_and_recoverable() {
    let (_d, e) = engine();
    ok(&e, "project", json!({"action": "create", "name": "Keep"}));
    ok(&e, "project", json!({"action": "create", "name": "Doomed", "template": "anime"}));
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "project", json!({"action": "delete", "id": "doomed"}));
    assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{}", out.text);

    let (_, out) = fails(&e, "project", json!({"action": "delete"}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("id"));
    let (_, out) = fails(&e, "project", json!({"action": "delete", "id": "doomd"}));
    assert!(out.text.contains("did you mean \"doomed\""), "{}", out.text);

    let mut rx = e.events().subscribe();
    let out = ok(&e, "project", json!({"action": "delete", "id": "doomed"}));
    assert!(out.text.starts_with("deleted project doomed → trash"), "{}", out.text);
    assert!(out.text.ends_with("· open: keep"), "{}", out.text);
    assert!(types(&drain(&mut rx)).contains(&"projects.changed".to_string()));
    assert_eq!(e.focus().project.as_deref(), Some("keep"));
    assert!(e.find_project("doomed").is_err());
    let list = ok(&e, "project", json!({"action": "list"}));
    assert_eq!(list.data["projects"].as_array().unwrap().len(), 1);

    let trash = ok(&e, "project", json!({"action": "trash"}));
    let entry = trash.data["trash"][0]["name"].as_str().unwrap().to_string();
    assert!(entry.starts_with("doomed-"), "{entry}");
    let out = ok(&e, "project", json!({"action": "restore", "id": entry}));
    assert_eq!(out.data["id"], "doomed");
    assert_eq!(scene_ids(&e, "doomed"), ["character-sheet", "shot-01", "shot-02", "shot-03"]);
}

#[test]
fn scene_create_numbering_and_placement() {
    let (_d, e) = engine();
    let mut rx = e.events().subscribe();
    ok(&e, "project", json!({"action": "create", "name": "Board", "template": "storyboard"}));
    drain(&mut rx);

    let out = ok(&e, "scene", json!({"action": "create", "kind": "shot", "shot": {"action": "Hana jumps", "status": "wip"}}));
    assert!(out.text.starts_with("created scene shot-07 \"Shot 7\" · shot 1920×1080 @24fps 72f (3.0s) · now open"), "{}", out.text);
    assert_eq!(scene(&e, "board", "shot-07").shot.action, "Hana jumps");
    assert_eq!(e.focus().scene.as_deref(), Some("shot-07"));
    assert!(types(&drain(&mut rx)).contains(&"scene.list".to_string()));

    let out = ok(&e, "scene", json!({"action": "create", "name": "Rooftop", "duration": 96, "background": "none", "after": "shot-02"}));
    assert_eq!(out.data["id"], "rooftop");
    assert_eq!(out.data["kind"], "shot", "duration implies a shot");
    assert!(out.text.contains("after shot-02"), "{}", out.text);
    assert_eq!(scene_ids(&e, "board")[2], "rooftop");
    assert_eq!(scene(&e, "board", "rooftop").background, None);

    let out = ok(&e, "scene", json!({"action": "create", "name": "Title card", "index": 0, "width": 1280, "height": 720}));
    assert_eq!(out.data["kind"], "still");
    assert_eq!(scene_ids(&e, "board")[0], "title-card");
    let out = ok(&e, "scene", json!({"action": "create", "name": "Rooftop"}));
    assert_eq!(out.data["id"], "rooftop-2");
    // Extreme indexes clamp instead of overflowing.
    let out = ok(&e, "scene", json!({"action": "create", "name": "Far back", "index": i64::MIN}));
    assert_eq!(out.data["id"], "far-back");
    assert_eq!(scene_ids(&e, "board")[0], "far-back");
    ok(&e, "scene", json!({"action": "create", "name": "Far end", "index": i64::MAX}));
    assert_eq!(scene_ids(&e, "board").last().map(String::as_str), Some("far-end"));

    let (code, out) = fails(&e, "scene", json!({"action": "create", "id": "rooftop"}));
    assert_eq!(code, "conflict");
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("id"));
    let (_, out) = fails(&e, "scene", json!({"action": "create", "after": "shot-99"}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("after"));
    let (_, out) = fails(&e, "scene", json!({"action": "create", "shot": {"status": "almost"}}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("shot.status"));
}

#[test]
fn scene_update_duplicate_delete_restore() {
    let (_d, e) = engine();
    ok(&e, "project", json!({"action": "create", "name": "Film", "template": "anime"}));
    let mut rx = e.events().subscribe();

    let out = ok(&e, "scene", json!({"action": "update", "id": "shot-02", "name": "Rooftop", "set": {"duration": 96, "shot.status": "review", "camera.zoom": 1.2}}));
    assert!(out.text.starts_with("rev 1 · updated shot-02: name, duration, shot.status, camera.zoom"), "{}", out.text);
    let s = scene(&e, "film", "shot-02");
    assert_eq!((s.name.as_str(), s.duration, s.camera.zoom, s.rev), ("Rooftop", 96, 1.2, 1));
    let evs = types(&drain(&mut rx));
    assert!(evs.contains(&"scene.changed".to_string()) && evs.contains(&"scene.list".to_string()), "{evs:?}");
    // Undoable like any change.
    ok(&e, "history", json!({"action": "undo", "scene": "shot-02"}));
    assert_eq!(scene(&e, "film", "shot-02").duration, 72);
    let (_, out) = fails(&e, "scene", json!({"action": "update", "id": "shot-02", "set": {"duraton": 5}}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("set.duraton"));
    assert!(out.text.contains("did you mean \"duration\""), "{}", out.text);
    let (_, out) = fails(&e, "scene", json!({"action": "update", "id": "shot-02", "shot": {"status": "nope"}}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("shot.status"));
    let (_, out) = fails(&e, "scene", json!({"action": "update", "id": "shot-02", "duration": 0}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("duration"));

    // Duplicate: deep copy, new id, right after the source, opened.
    ok(&e, "edit", json!({"scene": "shot-01", "ops": [{"op": "create", "node": {"id": "sky", "type": "rect", "w": 1920, "h": 1080, "fill": "#88aaff"}}]}));
    let out = ok(&e, "scene", json!({"action": "duplicate", "id": "shot-01"}));
    assert_eq!(out.data["id"], "shot-01-copy");
    assert_eq!(scene_ids(&e, "film")[2], "shot-01-copy");
    let copy = scene(&e, "film", "shot-01-copy");
    assert_eq!((copy.nodes.len(), copy.rev, copy.name.as_str()), (1, 0, "Shot 1 copy"));
    assert_eq!(e.focus().scene.as_deref(), Some("shot-01-copy"));
    let out = ok(&e, "scene", json!({"action": "duplicate", "id": "shot-01", "name": "Rooftop B"}));
    assert_eq!(out.data["id"], "rooftop-b");

    // Delete is soft; restore brings it back.
    let out = ok(&e, "scene", json!({"action": "delete", "id": "shot-01-copy"}));
    assert!(out.text.starts_with("deleted scene shot-01-copy"), "{}", out.text);
    assert!(!scene_ids(&e, "film").contains(&"shot-01-copy".to_string()));
    assert_ne!(e.focus().scene.as_deref(), Some("shot-01-copy"));
    let (code, _) = fails(&e, "read", json!({"scene": "shot-01-copy"}));
    assert_eq!(code, "not_found");
    let list = ok(&e, "scene", json!({"action": "list"}));
    assert_eq!(list.data["deleted"], json!(["shot-01-copy"]));
    let out = ok(&e, "scene", json!({"action": "restore", "id": "shot-01-copy"}));
    assert!(out.text.starts_with("restored scene shot-01-copy"), "{}", out.text);
    assert_eq!(scene(&e, "film", "shot-01-copy").nodes.len(), 1);
    let (code, _) = fails(&e, "scene", json!({"action": "restore", "id": "shot-01-copy"}));
    assert_eq!(code, "not_found");
    let (_, out) = fails(&e, "scene", json!({"action": "delete"}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("id"));
}

#[test]
fn reorder_refreshes_cached_order() {
    let (_d, e) = engine();
    ok(&e, "project", json!({"action": "create", "name": "Order", "template": "storyboard"}));
    // Load every scene into the cache first.
    for id in scene_ids(&e, "order") {
        scene(&e, "order", &id);
    }
    let mut rx = e.events().subscribe();
    let out = ok(&e, "scene", json!({"action": "reorder", "order": ["shot-03", "shot-01"]}));
    assert_eq!(out.text, "reordered order: shot-03, shot-01, shot-02, shot-04, shot-05, shot-06");
    assert!(types(&drain(&mut rx)).contains(&"scene.list".to_string()));
    assert_eq!(scene(&e, "order", "shot-03").order, 0);
    assert_eq!(scene(&e, "order", "shot-02").order, 2);
    // A commit after the reorder keeps the new order.
    ok(&e, "edit", json!({"scene": "shot-02", "ops": [{"op": "scene", "set": {"duration": 30}}]}));
    assert_eq!(scene_ids(&e, "order"), ["shot-03", "shot-01", "shot-02", "shot-04", "shot-05", "shot-06"]);
    assert_eq!(e.project("order").unwrap().store.scene("shot-02").unwrap().order, 2);

    let (_, out) = fails(&e, "scene", json!({"action": "reorder", "order": ["shot-01", "shot-99"]}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("order[1]"));
    let (_, out) = fails(&e, "scene", json!({"action": "reorder", "order": ["shot-01", "shot-01"]}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("order[1]"));
}

#[test]
fn scene_open_and_list_by_caller() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Seeded", vec![still("cover", 800, 600), shot("shot-01", 1920, 1080, 24, 48)]);
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "scene", json!({"action": "open", "id": "shot-01"}));
    assert_eq!(out.text, "opened scene shot-01 · shot 1920×1080 @24fps 48f (2.0s) · rev 0 · 0 nodes");
    let out = e.call_blocking(&agent, "scene", json!({"action": "list"}));
    assert!(out.text.contains("- shot-01 shot 1920×1080 @24fps 48f (2.0s) · todo · rev 0 · 0 nodes · current"), "{}", out.text);
    assert_eq!(out.data["project"], slug);
    let person = e.call_blocking(&Caller::person(), "scene", json!({"action": "list"}));
    assert!(person.text.contains("current: cover"), "{}", person.text);
    let (_, out) = fails(&e, "scene", json!({"action": "open", "id": "shot-1"}));
    assert!(out.text.contains("did you mean \"shot-01\""), "{}", out.text);
    let (_, out) = fails(&e, "scene", json!({"action": "opne"}));
    assert!(out.text.contains("did you mean \"open\""), "{}", out.text);
}

const TOOLS_MD: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/TOOLS.md"));

/// `(tool heading, json fence body)` for every ```json block under a `### tool` heading.
fn json_fences(md: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut body: Option<String> = None;
    for line in md.lines() {
        if let Some(b) = body.as_mut() {
            if line.trim_start().starts_with("```") {
                out.push((heading.clone(), body.take().unwrap_or_default()));
            } else {
                b.push_str(strip_comment(line));
                b.push('\n');
            }
        } else if let Some(h) = line.strip_prefix("### ") {
            heading = h.trim().to_string();
        } else if line.trim() == "```json" {
            body = Some(String::new());
        }
    }
    out
}

/// A line without its trailing `// comment` (outside strings).
fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut prev = ' ';
    for (i, c) in line.char_indices() {
        match c {
            '"' if prev != '\\' => in_str = !in_str,
            '/' if !in_str && prev == '/' => return &line[..i - 1],
            _ => {}
        }
        prev = c;
    }
    line
}

#[test]
fn tools_md_examples_fit_the_schemas() {
    let mut checked = 0;
    for (heading, body) in json_fences(TOOLS_MD) {
        if !["project", "scene", "read", "edit", "history"].contains(&heading.as_str()) {
            continue;
        }
        let def = kaer_engine::catalog::tool(&heading).expect("tool");
        for v in serde_json::Deserializer::from_str(&body).into_iter::<Value>() {
            let v = v.unwrap_or_else(|e| panic!("TOOLS.md {heading}: bad JSON: {e}\n{body}"));
            if let Err(e) = def.check(&v) {
                panic!("TOOLS.md {heading} example fails the schema: {}\n{v}", e.to_line());
            }
            checked += 1;
        }
    }
    assert!(checked >= 30, "{checked} examples checked");
    // Agents pay for the catalog on every session: keep this family's share small.
    // (The whole catalog's size is the sum of every tool family's entries.)
    let catalog = kaer_engine::catalog::catalog_json();
    let ours: usize = catalog
        .as_array()
        .expect("catalog array")
        .iter()
        .filter(|t| ["project", "scene", "read", "edit", "history"].contains(&t["name"].as_str().unwrap_or("")))
        .map(|t| serde_json::to_string(t).unwrap().len())
        .sum();
    assert!(ours < 16_000, "project/scene/read/edit/history catalog entries are {ours} bytes");
}

#[test]
fn project_info_says_whether_video_export_works() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Caps", vec![]);
    let out = ok(&e, "project", json!({"action": "info", "id": p}));
    // Whatever this machine has: the line export would act on.
    let here = kaer_export::ffmpeg::video_status(None);
    assert!(out.text.contains(&format!("\n{}", here.line())), "{}", out.text);
    assert_eq!(out.data["export"]["video"], json!(here.ready()));
    if here.path.is_none() {
        assert!(out.text.contains("\nexport: mp4/webm need ffmpeg — install it or set Settings → Rendering"), "{}", out.text);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("ffmpeg");
        std::fs::write(&fake, "#!/bin/sh\necho 'ffmpeg version 7.1 Copyright (c) 2000-2024 the FFmpeg developers'\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        e.patch_settings(&json!({"rendering": {"ffmpeg_path": fake.display().to_string()}})).unwrap();
        let out = ok(&e, "project", json!({"action": "info", "id": p}));
        assert!(out.text.contains("\nexport: mp4/webm ready (ffmpeg 7.1)"), "{}", out.text);
        assert_eq!(out.data["export"], json!({"video": true, "ffmpeg": "7.1"}));
    }
}
