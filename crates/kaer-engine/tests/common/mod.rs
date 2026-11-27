//! Shared helpers for engine integration tests: `mod common;` then `use common::*;`.
//! Projects are seeded straight into the store, so tests do not depend on the
//! `project` / `scene` tools.
#![allow(dead_code)]

use kaer_core::{ProjectSettings, Scene, SceneKind};
use kaer_engine::{Caller, Engine, EngineOptions, ToolOutput};
use serde_json::Value;
use std::sync::Arc;

/// An engine over a fresh temporary workspace and config dir (no system fonts,
/// no external connections). Keep the `TempDir` alive for the test.
pub fn engine() -> (tempfile::TempDir, Arc<Engine>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = Engine::open(EngineOptions::isolated(dir.path())).expect("engine opens");
    (dir, engine)
}

/// A still scene (white background, 1 frame).
pub fn still(id: &str, width: u32, height: u32) -> Scene {
    Scene::new(id, id, SceneKind::Still, width, height, 24)
}

/// A shot scene of `duration` frames.
pub fn shot(id: &str, width: u32, height: u32, fps: u32, duration: u32) -> Scene {
    let mut s = Scene::new(id, id, SceneKind::Shot, width, height, fps);
    s.duration = duration.max(1);
    s
}

/// Create a project with `scenes` (in order) directly in the store; returns its slug.
pub fn seed_project(engine: &Engine, name: &str, scenes: Vec<Scene>) -> String {
    let (slug, store) = engine.workspace().create_project(name, ProjectSettings::default()).expect("create project");
    for (i, mut s) in scenes.into_iter().enumerate() {
        s.order = i as i64;
        store.create_scene(&s).expect("create scene");
    }
    slug
}

/// Call a tool as the person and assert it succeeded.
pub fn ok(engine: &Arc<Engine>, tool: &str, args: Value) -> ToolOutput {
    let out = engine.call_blocking(&Caller::person(), tool, args.clone());
    assert!(!out.is_error(), "{tool} {args} failed: {}", out.text);
    out
}

/// Call a tool as the person and assert it failed; returns the error code.
pub fn fails(engine: &Arc<Engine>, tool: &str, args: Value) -> (String, ToolOutput) {
    let out = engine.call_blocking(&Caller::person(), tool, args.clone());
    assert!(out.is_error(), "{tool} {args} should fail but returned: {}", out.text);
    let code = out.error.as_ref().map(|e| e.code.as_str().to_string()).unwrap_or_default();
    (code, out)
}

/// The current stored scene (through the engine cache).
pub fn scene(engine: &Engine, project: &str, scene: &str) -> Arc<Scene> {
    let p = engine.project(project).expect("project");
    p.scene(scene).expect("scene")
}

/// The `focus` of the last `scene.changed` event waiting in `rx` (drains it).
pub fn last_focus(rx: &mut tokio::sync::broadcast::Receiver<kaer_engine::Event>) -> [f64; 2] {
    let mut focus = None;
    while let Ok(ev) = rx.try_recv() {
        let v = serde_json::to_value(&ev).expect("event json");
        if v["type"] == "scene.changed" {
            focus = Some(serde_json::from_value(v["focus"].clone()).expect("scene.changed carries a focus"));
        }
    }
    focus.expect("a scene.changed event")
}

/// `got` within 0.05 px of `want`.
pub fn assert_near(got: [f64; 2], want: [f64; 2]) {
    assert!((got[0] - want[0]).abs() < 0.05 && (got[1] - want[1]).abs() < 0.05, "focus {got:?}, want {want:?}");
}

/// Pan `scene`'s camera to (300, 200) at zoom 2. On a 400×300 frame a world
/// point maps to (200 + 2·(x − 300), 150 + 2·(y − 200)); under a top-level
/// group with parallax 0.5, to (200 + 1.5·(x − 250), 150 + 1.5·(y − 175)).
pub fn pan_camera(scene: &mut Scene) {
    (scene.camera.x, scene.camera.y, scene.camera.zoom) = (300.0, 200.0, 2.0);
}

/* ---- TOOLS.md / guide example checks ---- */

/// Remove `//` comments that sit outside JSON strings.
pub fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            for d in chars.by_ref() {
                if d == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Every JSON value in a block: one value, or a stream of them (one per line).
pub fn json_values(block: &str) -> Result<Vec<Value>, String> {
    let clean = strip_comments(block);
    serde_json::Deserializer::from_str(&clean).into_iter::<Value>().map(|r| r.map_err(|e| e.to_string())).collect()
}

/// Fenced code blocks of a Markdown text as (nearest `###`/`##` heading, info string, body).
pub fn fences(md: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut open: Option<(String, String)> = None;
    for line in md.lines() {
        if let Some((info, body)) = open.as_mut() {
            if line.trim() == "```" {
                out.push((heading.clone(), info.clone(), body.clone()));
                open = None;
            } else {
                body.push_str(line);
                body.push('\n');
            }
            continue;
        }
        if let Some(rest) = line.trim_start().strip_prefix("```") {
            open = Some((rest.trim().to_string(), String::new()));
        } else if let Some(h) = line.strip_prefix("### ").or_else(|| line.strip_prefix("## ")) {
            heading = h.trim().to_string();
        }
    }
    assert!(open.is_none(), "unclosed code fence");
    out
}

fn type_ok(ty: &str, v: &Value) -> bool {
    match ty {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_f64().is_some_and(|f| f.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// A tiny schema check written independently of `catalog::validate`:
/// `type`, `enum`, `required`, `properties`, `additionalProperties` and `items`.
pub fn mini_validate(schema: &Value, v: &Value, at: &str) -> Result<(), String> {
    let Some(s) = schema.as_object() else { return Ok(()) };
    let types: Vec<&str> = match s.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !types.is_empty() && !types.iter().any(|t| type_ok(t, v)) {
        return Err(format!("{at}: expected {types:?}, got {v}"));
    }
    if let Some(Value::Array(options)) = s.get("enum") {
        if !options.contains(v) {
            return Err(format!("{at}: {v} is not one of {options:?}"));
        }
    }
    if let Some(obj) = v.as_object() {
        if let Some(Value::Array(required)) = s.get("required") {
            for r in required.iter().filter_map(Value::as_str) {
                if !obj.contains_key(r) {
                    return Err(format!("{at}: missing \"{r}\""));
                }
            }
        }
        let props = s.get("properties").and_then(Value::as_object);
        for (k, val) in obj {
            let path = format!("{at}.{k}");
            match props.and_then(|p| p.get(k)) {
                Some(sub) => mini_validate(sub, val, &path)?,
                None => match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => return Err(format!("{path}: unknown field")),
                    Some(sub @ Value::Object(_)) => mini_validate(sub, val, &path)?,
                    _ => {}
                },
            }
        }
    }
    if let (Some(items), Some(list)) = (s.get("items"), v.as_array()) {
        for (i, x) in list.iter().enumerate() {
            mini_validate(items, x, &format!("{at}[{i}]"))?;
        }
    }
    Ok(())
}
