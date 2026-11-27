//! Engine core: sessions, context resolution, dispatch, person-only actions.

use kaer_engine::{Caller, CallerKind, Engine, EngineOptions};
use serde_json::json;

fn engine() -> (tempfile::TempDir, std::sync::Arc<Engine>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = Engine::open(EngineOptions::isolated(dir.path())).expect("engine opens");
    (dir, engine)
}

#[test]
fn unknown_tool_suggests() {
    let (_d, e) = engine();
    let out = e.call_blocking(&Caller::person(), "edti", json!({}));
    assert!(out.is_error());
    assert!(out.text.contains("edit"), "{}", out.text);
}

#[test]
fn guide_works_without_projects() {
    let (_d, e) = engine();
    let out = e.call_blocking(&Caller::person(), "guide", json!({}));
    assert!(!out.is_error(), "{}", out.text);
    assert!(!out.text.is_empty());
}

#[test]
fn no_project_yet_has_a_hint() {
    let (_d, e) = engine();
    let err = e.resolve_project(&Caller::person(), None).err().expect("no projects");
    assert_eq!(err.code.as_str(), "not_found");
    assert!(err.hint.unwrap_or_default().contains("create"));
}

#[test]
fn person_only_actions_are_denied_to_agents() {
    let (_d, e) = engine();
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "review", json!({"action": "decide", "id": "rv_x", "status": "approved"}));
    assert!(out.is_error());
    assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{}", out.text);
}

#[test]
fn sessions_join_and_leave() {
    let (_d, e) = engine();
    let mut rx = e.events().subscribe();
    let agent = e.open_session("Cursor", CallerKind::Agent, Some("cursor 1.0".into()));
    assert_eq!(agent.kind, CallerKind::Agent);
    e.end_session(&agent.session);
    let mut kinds = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        kinds.push(serde_json::to_value(&ev).unwrap()["state"].as_str().unwrap_or("").to_string());
    }
    assert_eq!(kinds, vec!["joined", "left"]);
}

#[test]
fn settings_patch_roundtrip() {
    let (_d, e) = engine();
    let s = e.patch_settings(&json!({"theme": "dark", "assistant": {"effort": "low"}})).expect("patch");
    assert_eq!(serde_json::to_value(&s).unwrap()["theme"], "dark");
    assert_eq!(e.settings().assistant.effort, "low");
    assert!(e.patch_settings(&json!({"theme": 42})).is_err());
}

mod common;

#[test]
fn seeded_project_resolves_as_the_latest() {
    let (_d, e) = common::engine();
    let slug = common::seed_project(&e, "Seeded", vec![common::still("canvas", 800, 600), common::shot("shot-01", 1920, 1080, 24, 48)]);
    let p = e.resolve_project(&Caller::person(), None).expect("latest project");
    assert_eq!(p.slug, slug);
    let (_slot, s) = e.resolve_scene(&Caller::person(), &p, Some("shot-01")).expect("scene");
    assert_eq!(s.duration, 48);
    assert_eq!(common::scene(&e, &slug, "canvas").width, 800);
}
