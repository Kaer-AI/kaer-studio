//! `job`: list / get / wait / cancel around export jobs.

mod common;

use common::*;
use kaer_core::model::Node;
use kaer_core::Scene;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn add(scene: &mut Scene, v: Value) {
    let n: Node = serde_json::from_value(v).expect("node json");
    scene.roots.push(n.id.clone());
    scene.nodes.insert(n.id.clone(), n);
}

/// A long, large shot so its export is still running when we look.
fn long_shot() -> Scene {
    let mut s = shot("long", 1920, 1080, 24, 2000);
    for i in 0..40 {
        add(&mut s, json!({"id": format!("c{i}"), "name": "c", "type": "ellipse", "x": 40 * i, "y": 500, "rx": 300, "ry": 300, "fill": "#88aaff", "blur": 12, "opacity": 0.5}));
    }
    s
}

#[test]
fn wait_get_and_list() {
    let (_d, e) = engine();
    let mut s = shot("short", 160, 90, 12, 6);
    add(&mut s, json!({"id": "a", "name": "a", "type": "rect", "w": 20, "h": 20, "fill": "#000000"}));
    let p = seed_project(&e, "Jobs", vec![s]);
    let started = ok(&e, "export", json!({"project": p, "scene": "short", "kind": "gif"}));
    let id = started.data["id"].as_str().expect("job id").to_string();
    assert!(id.starts_with("job_"), "{id}");
    assert!(started.text.starts_with(&id), "{}", started.text);
    assert!(started.text.contains(" → "), "{}", started.text);
    assert!(started.data["out"].as_str().is_some_and(|o| o.ends_with("short-gif.gif")));

    let done = ok(&e, "job", json!({"action": "wait", "id": id, "timeout": 60}));
    assert_eq!(done.data["status"], json!("done"), "{}", done.text);
    assert!(done.text.starts_with(&format!("{id} done · gif short-gif.gif · 160x90 · 6f 0.50s")), "{}", done.text);
    let path = done.data["path"].as_str().unwrap();
    assert!(std::path::Path::new(path).exists());
    assert!(done.text.lines().any(|l| l == path), "path on its own line: {}", done.text);

    let got = ok(&e, "job", json!({"action": "get", "id": id}));
    assert_eq!(got.data["status"], json!("done"));
    assert_eq!(got.data["frames"], json!(6));

    let list = ok(&e, "job", json!({"action": "list"}));
    assert!(list.text.starts_with("1 job (0 active)"), "{}", list.text);
    assert_eq!(list.data["jobs"][0]["id"].as_str(), Some(id.as_str()));

    let (code, _) = fails(&e, "job", json!({"action": "get", "id": "job_999"}));
    assert_eq!(code, "not_found");
    let (code, _) = fails(&e, "job", json!({"action": "wait"}));
    assert_eq!(code, "invalid_argument");
}

#[test]
fn wait_times_out_then_cancel_stops_it() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Jobs", vec![long_shot()]);
    let started = ok(&e, "export", json!({"project": p, "scene": "long", "kind": "frames"}));
    let id = started.data["id"].as_str().unwrap().to_string();

    let t = Instant::now();
    let pending = ok(&e, "job", json!({"action": "wait", "id": id, "timeout": 0.3}));
    assert!(t.elapsed() < Duration::from_secs(5));
    let status = pending.data["status"].as_str().unwrap().to_string();
    assert!(status == "running" || status == "queued", "{}", pending.text);
    assert!(pending.text.contains("after 0 s") && pending.text.contains("\"action\":\"wait\""), "{}", pending.text);

    let cancelled = ok(&e, "job", json!({"action": "cancel", "id": id}));
    assert!(cancelled.text.contains("cancel"), "{}", cancelled.text);
    let end = ok(&e, "job", json!({"action": "wait", "id": id, "timeout": 60}));
    assert_eq!(end.data["status"], json!("cancelled"), "{}", end.text);
    assert!(t.elapsed() < Duration::from_secs(60));

    let again = ok(&e, "job", json!({"action": "cancel", "id": id}));
    assert!(again.text.contains("nothing to cancel") || again.text.contains("cancelled"), "{}", again.text);
}

#[test]
fn export_wait_true_blocks_until_done() {
    let (_d, e) = engine();
    let mut s = still("pic", 300, 200);
    add(&mut s, json!({"id": "a", "name": "a", "type": "rect", "w": 20, "h": 20, "fill": "#000000"}));
    let p = seed_project(&e, "Jobs", vec![s]);
    let out = ok(&e, "export", json!({"project": p, "scene": "pic", "wait": true}));
    assert_eq!(out.data["status"], json!("done"));
    assert_eq!((out.data["width"].as_u64(), out.data["height"].as_u64()), (Some(300), Some(200)));
}
