//! engine-scene: the UI views (`/api/scene`, frames, thumbs, activity, files,
//! uploads) and the events the scene tools emit.

mod common;

use common::*;
use kaer_engine::{CallerKind, Engine, Event};
use serde_json::{json, Value};
use std::sync::Arc;

fn drain(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        out.push(serde_json::to_value(&ev).unwrap());
    }
    out
}

/// A project "views" with a still "board" holding a group with two rects
/// (one hidden) and a shot "walk" with an animated ball.
fn setup() -> (tempfile::TempDir, Arc<Engine>) {
    let (d, e) = engine();
    seed_project(&e, "Views", vec![still("board", 400, 300), shot("walk", 320, 180, 24, 24)]);
    ok(
        &e,
        "edit",
        json!({"project": "views", "scene": "board", "ops": [
            {"op": "create", "node": {"id": "bg", "type": "rect", "w": 400, "h": 300, "fill": "#203040"}},
            {"op": "create", "node": {"id": "hero", "type": "group", "x": 50, "y": 40}},
            {"op": "create", "parent": "hero", "node": {"id": "body", "type": "rect", "w": 30, "h": 60, "fill": "#ff0000"}},
            {"op": "create", "parent": "hero", "node": {"id": "ghost", "type": "rect", "w": 30, "h": 60, "visible": false}}
        ]}),
    );
    ok(
        &e,
        "edit",
        json!({"project": "views", "scene": "walk", "ops": [
            {"op": "create", "node": {"id": "ball", "type": "rect", "w": 10, "h": 10, "y": 50, "fill": "#ffffff"}},
            {"op": "key", "target": "ball", "prop": "x", "frame": 0, "value": 0},
            {"op": "key", "target": "ball", "prop": "x", "frame": 23, "value": 230}
        ]}),
    );
    (d, e)
}

#[test]
fn scene_view_has_svg_node_ids_and_geometry() {
    let (_d, e) = setup();
    let v = e.scene_view("views", "board", 0).unwrap();
    assert_eq!(v["rev"], 1);
    assert_eq!(v["frame"], 0);
    assert_eq!(v["scene"]["id"], "board");
    assert!(v["scene"]["nodes"]["body"].is_object(), "the raw scene document");
    let svg = v["svg"].as_str().unwrap();
    assert!(svg.starts_with("<svg"), "{svg}");
    let geom = v["geom"].as_object().unwrap();
    for id in ["bg", "hero", "body"] {
        assert!(svg.contains(&format!("data-node=\"{id}\"")), "svg lacks {id}");
        assert!(geom.contains_key(id), "geom lacks {id}");
    }
    assert!(!geom.contains_key("ghost"), "hidden nodes have no geometry");
    assert_eq!(geom["body"]["bounds"], json!([50.0, 40.0, 30.0, 60.0]));
    assert_eq!(geom["body"]["ctm"].as_array().unwrap().len(), 6);

    // Cached by revision; an edit is visible immediately.
    assert_eq!(e.scene_view("views", "board", 0).unwrap(), v);
    ok(&e, "edit", json!({"project": "views", "scene": "board", "ops": [{"op": "update", "target": "body", "set": {"x": 100}}]}));
    let v2 = e.scene_view("views", "board", 0).unwrap();
    assert_eq!(v2["rev"], 2);
    assert_eq!(v2["geom"]["body"]["bounds"], json!([150.0, 40.0, 30.0, 60.0]));

    // Shots evaluate at the frame; out-of-range frames clamp.
    let w = e.scene_view("views", "walk", 10).unwrap();
    assert_eq!(w["geom"]["ball"]["bounds"][0], json!(100.0));
    assert_eq!(e.scene_view("views", "walk", 99).unwrap()["frame"], 23);
    // By name too; unknown scenes say where.
    let err = e.scene_view("views", "nope", 0).unwrap_err();
    assert_eq!(err.at.as_deref(), Some("scene"));
    let err = e.scene_view("nope", "board", 0).unwrap_err();
    assert_eq!(err.at.as_deref(), Some("project"));
}

/// A shot "pan" (400×300, 24 frames) whose camera pans x 200 → 300 and zooms
/// 1 → 2 over frames 0–10, with a top-level rect and a parallax-0.5 group.
fn panning() -> (tempfile::TempDir, Arc<Engine>, String) {
    let (d, e) = engine();
    let slug = seed_project(&e, "Layout", vec![shot("pan", 400, 300, 24, 24)]);
    ok(
        &e,
        "edit",
        json!({"project": slug, "scene": "pan", "ops": [
            {"op": "create", "node": {"id": "box", "type": "rect", "x": 100, "y": 50, "w": 40, "h": 30, "fill": "#ff0000"}},
            {"op": "create", "node": {"id": "far", "type": "group", "parallax": 0.5}},
            {"op": "create", "parent": "far", "node": {"id": "hill", "type": "rect", "x": 10, "y": 200, "w": 80, "h": 20}},
            {"op": "keys", "target": "camera", "prop": "x", "keys": [{"frame": 0, "value": 200}, {"frame": 10, "value": 300}]},
            {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1}, {"frame": 10, "value": 2}]}
        ]}),
    );
    (d, e, slug)
}

#[test]
fn layout_view_leaves_the_camera_out_and_says_where_it_is() {
    let (_d, e, slug) = panning();
    let identity = json!([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let ev = kaer_core::anim::evaluate(&scene(&e, &slug, "pan"), 5.0);
    let camera_at = json!({"x": ev.camera.x, "y": ev.camera.y, "zoom": ev.camera.zoom, "rotate": ev.camera.rotate});
    assert_eq!(camera_at, json!({"x": 250.0, "y": 150.0, "zoom": 1.5, "rotate": 0.0}), "the camera evaluated at frame 5");

    // camera=false: world coordinates, parallax ignored; camera_at still says where the camera is.
    let lay = e.scene_view_with(&slug, "pan", 5, false).unwrap();
    for id in ["box", "far"] {
        assert_eq!(lay["geom"][id]["parent_ctm"], identity, "{id}");
    }
    assert_eq!(lay["geom"]["box"]["bounds"], json!([100.0, 50.0, 40.0, 30.0]));
    assert_eq!(lay["geom"]["hill"]["bounds"], json!([10.0, 200.0, 80.0, 20.0]));
    assert_eq!(lay["camera_at"], camera_at);

    // The default view is unchanged apart from camera_at: the camera is in the geometry.
    let cam = e.scene_view(&slug, "pan", 5).unwrap();
    let mut keys: Vec<&str> = cam.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["camera_at", "frame", "geom", "rev", "scene", "svg"]);
    assert_eq!(cam["camera_at"], camera_at);
    assert_eq!((cam["frame"].clone(), cam["rev"].clone()), (lay["frame"].clone(), lay["rev"].clone()));
    assert_eq!(cam["scene"], lay["scene"], "the raw scene document either way");
    assert_ne!(cam["geom"]["box"]["parent_ctm"], identity);
    assert!((cam["geom"]["box"]["parent_ctm"][0].as_f64().unwrap() - 1.5).abs() < 1e-6, "zoom 1.5: {}", cam["geom"]["box"]);
    assert_ne!(cam["svg"], lay["svg"]);
    assert_eq!(e.scene_view_with(&slug, "pan", 5, true).unwrap(), cam);

    // Frames: the same SVGs as the views; the two modes are cached apart.
    let cam_frames = e.frames(&slug, "pan", 4, 6).unwrap();
    let lay_frames = e.frames_with(&slug, "pan", 4, 6, false).unwrap();
    assert_eq!(cam_frames[1], cam["svg"].as_str().unwrap());
    assert_eq!(lay_frames[1], lay["svg"].as_str().unwrap());
    assert_ne!(cam_frames, lay_frames);
    assert_eq!(e.frames(&slug, "pan", 4, 6).unwrap(), cam_frames);
    assert_eq!(e.scene_view_with(&slug, "pan", 5, false).unwrap(), lay);

    // A camera without keys is reported too (stills and unanimated shots).
    let (_d2, e2) = setup();
    let still_view = e2.scene_view_with("views", "board", 0, false).unwrap();
    assert_eq!(still_view["camera_at"], json!({"x": 200.0, "y": 150.0, "zoom": 1.0, "rotate": 0.0}));
}

#[test]
fn frames_are_clamped_and_capped() {
    let (_d, e) = setup();
    let all = e.frames("views", "walk", 0, 1000).unwrap();
    assert_eq!(all.len(), 24);
    assert!(all.iter().all(|s| s.starts_with("<svg") && s.contains("data-node=\"ball\"")));
    assert_ne!(all[0], all[23], "the ball moves");
    let some = e.frames("views", "walk", 5, 7).unwrap();
    assert_eq!(some, all[5..=7].to_vec(), "cached frames match fresh ones");
    assert_eq!(e.frames("views", "board", 0, 10).unwrap().len(), 1, "a still has one frame");
    let err = e.frames("views", "walk", 7, 5).unwrap_err();
    assert_eq!(err.at.as_deref(), Some("to"));

    ok(&e, "scene", json!({"action": "update", "project": "views", "id": "walk", "duration": 600}));
    assert_eq!(e.frames("views", "walk", 0, 599).unwrap().len(), 240);
}

#[test]
fn thumbs_are_cached_per_revision() {
    let (_d, e) = setup();
    let a = e.thumb("views", "board", 128, None).unwrap();
    assert_eq!(&a[..8], b"\x89PNG\r\n\x1a\n");
    let b = e.thumb("views", "board", 128, None).unwrap();
    assert!(Arc::ptr_eq(&a, &b), "second request is a cache hit");
    let small = e.thumb("views", "board", 1, None).unwrap();
    assert!(!Arc::ptr_eq(&a, &small));
    assert!(Arc::ptr_eq(&small, &e.thumb("views", "board", 32, None).unwrap()), "sizes clamp to 32");
    ok(&e, "edit", json!({"project": "views", "scene": "board", "ops": [{"op": "update", "target": "bg", "set": {"fill": "#ffffff"}}]}));
    let c = e.thumb("views", "board", 128, None).unwrap();
    assert!(!Arc::ptr_eq(&a, &c), "a new revision renders again");
    let img = image::load_from_memory(&c).unwrap();
    assert_eq!((img.width(), img.height()), (128, 96));
}

#[test]
fn sample_color_reads_the_frame() {
    let (_d, e) = setup();
    assert_eq!(e.sample_color("views", "board", 0, 5.0, 5.0).unwrap(), "#203040");
    assert_eq!(e.sample_color("views", "board", 0, 60.0, 60.0).unwrap(), "#ff0000");
    let err = e.sample_color("views", "board", 0, f64::NAN, 1.0).unwrap_err();
    assert_eq!(err.at.as_deref(), Some("x"));
}

#[test]
fn activity_pages_newest_first() {
    let (_d, e) = setup();
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    for i in 0..4 {
        let out = e.call_blocking(&agent, "edit", json!({"project": "views", "scene": "board", "ops": [{"op": "update", "target": "body", "set": {"y": i * 10 + 1}}]}));
        assert!(!out.is_error(), "{}", out.text);
    }
    let page = e.activity(Some("views"), 3, None).unwrap();
    let rows = page["activity"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["author"], "claude-code");
    assert_eq!(rows[0]["project"], "views");
    assert!(rows[0]["color"].is_string(), "agents carry their colour");
    let ids: Vec<i64> = rows.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] > w[1]), "{ids:?}");
    let next = page["next"].as_i64().unwrap();
    let rest = e.activity(Some("views"), 3, Some(next)).unwrap();
    let rest_ids: Vec<i64> = rest["activity"].as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(rest_ids.len(), 3, "6 changes in all");
    assert!(rest_ids.iter().all(|id| *id < next));
    assert!(rest["next"].is_i64() || rest["next"].is_null());
    let end = e.activity(Some("views"), 3, Some(*rest_ids.last().unwrap())).unwrap();
    assert!(end["activity"].as_array().unwrap().is_empty());
    assert!(end["next"].is_null());
    let person = rest["activity"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((person["author"].as_str(), person["color"].is_null()), (Some("You"), true));

    // Across projects, paged by time: every change exactly once.
    seed_project(&e, "Other", vec![still("x", 10, 10)]);
    ok(&e, "edit", json!({"project": "other", "scene": "x", "ops": [{"op": "create", "node": {"type": "rect", "w": 1, "h": 1}}]}));
    let mut seen: Vec<(String, i64)> = Vec::new();
    let mut before: Option<i64> = None;
    for _ in 0..10 {
        let page = e.activity(None, 2, before).unwrap();
        for r in page["activity"].as_array().unwrap() {
            seen.push((r["project"].as_str().unwrap().to_string(), r["id"].as_i64().unwrap()));
        }
        match page["next"].as_i64() {
            Some(n) => before = Some(n),
            None => break,
        }
    }
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!((seen.len(), unique.len()), (7, 7), "{seen:?}");
}

#[test]
fn workspace_files_stay_inside() {
    let (dir, e) = setup();
    let root = e.workspace().root().to_path_buf();
    std::fs::create_dir_all(root.join("exports")).unwrap();
    std::fs::write(root.join("exports/a.png"), b"png").unwrap();
    let got = e.workspace_file("exports/a.png").unwrap();
    assert!(got.ends_with("exports/a.png"));
    assert!(e.workspace_file(&root.join("exports/a.png").to_string_lossy()).is_ok());

    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, b"secret").unwrap();
    let err = e.workspace_file(&outside.to_string_lossy()).unwrap_err();
    assert_eq!(err.code.as_str(), "denied");
    assert_eq!(err.at.as_deref(), Some("path"));
    let err = e.workspace_file("../outside.txt").unwrap_err();
    assert!(matches!(err.code.as_str(), "denied" | "not_found"), "{err:?}");
    assert_eq!(e.workspace_file("exports").unwrap_err().code.as_str(), "not_found");
    assert_eq!(e.workspace_file("nope.png").unwrap_err().code.as_str(), "not_found");
    let db = std::fs::read_dir(root.join("views")).unwrap().flatten().find(|f| f.file_name().to_string_lossy().starts_with("project.kaer"));
    if let Some(db) = db {
        assert_eq!(e.workspace_file(&db.path().to_string_lossy()).unwrap_err().code.as_str(), "denied");
    }
    assert_eq!(e.reveal(&outside.to_string_lossy()).unwrap_err().code.as_str(), "denied");
}

#[test]
fn uploads_dedupe_and_serve() {
    let (_d, e) = setup();
    let mut rx = e.events().subscribe();
    let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([10, 20, 30, 255]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let a = e.upload("views", "swatch.png", &png).unwrap();
    let b = e.upload("views", "again.png", &png).unwrap();
    assert_eq!(a.hash, b.hash, "same bytes, one asset");
    assert_eq!((a.width, a.height), (Some(4), Some(3)));
    let assets = e.project("views").unwrap().store.list_assets(None).unwrap();
    assert_eq!(assets.len(), 1);
    assert!(drain(&mut rx).iter().any(|v| v["type"] == "project.changed"));
    let (mime, bytes) = e.asset_bytes("views", &a.hash).unwrap();
    assert_eq!((mime.as_str(), bytes.len()), ("image/png", png.len()));
    assert_eq!(e.upload("views", "x", &[]).unwrap_err().at.as_deref(), Some("body"));
    assert_eq!(e.asset_bytes("views", "zz").unwrap_err().at.as_deref(), Some("hash"));
}

#[test]
fn tools_emit_scene_and_project_events() {
    let (_d, e) = engine();
    let mut rx = e.events().subscribe();
    ok(&e, "project", json!({"action": "create", "name": "Events", "template": "storyboard"}));
    let evs = drain(&mut rx);
    assert!(evs.iter().any(|v| v["type"] == "projects.changed"), "{evs:?}");

    ok(&e, "scene", json!({"action": "create", "name": "Extra"}));
    assert!(drain(&mut rx).iter().any(|v| v["type"] == "scene.list" && v["project"] == "events"));

    ok(&e, "edit", json!({"scene": "extra", "ops": [{"op": "create", "node": {"id": "r", "type": "rect", "w": 5, "h": 5}}]}));
    let evs = drain(&mut rx);
    let changed = evs.iter().find(|v| v["type"] == "scene.changed").expect("scene.changed");
    assert_eq!((changed["project"].as_str(), changed["scene"].as_str(), changed["rev"].as_u64()), (Some("events"), Some("extra"), Some(1)));
    assert!(evs.iter().all(|v| v["type"] != "scene.list"), "node edits do not touch the list: {evs:?}");

    ok(&e, "scene", json!({"action": "reorder", "order": ["extra"]}));
    assert!(drain(&mut rx).iter().any(|v| v["type"] == "scene.list"));
    ok(&e, "scene", json!({"action": "delete", "id": "extra"}));
    assert!(drain(&mut rx).iter().any(|v| v["type"] == "scene.list"));
    ok(&e, "scene", json!({"action": "restore", "id": "extra"}));
    assert!(drain(&mut rx).iter().any(|v| v["type"] == "scene.list"));
    ok(&e, "project", json!({"action": "update", "name": "Events 2"}));
    let evs = drain(&mut rx);
    assert!(evs.iter().any(|v| v["type"] == "projects.changed") && evs.iter().any(|v| v["type"] == "project.changed"), "{evs:?}");

    // Views follow the scene after it is deleted and recreated with the same id.
    let v1 = e.scene_view("events", "extra", 0).unwrap();
    assert_eq!(v1["scene"]["nodes"].as_object().unwrap().len(), 1);
    ok(&e, "scene", json!({"action": "delete", "id": "extra"}));
    e.project("events").unwrap().store.purge_scene("extra").unwrap();
    ok(&e, "scene", json!({"action": "create", "id": "extra"}));
    let v2 = e.scene_view("events", "extra", 0).unwrap();
    assert_eq!(v2["rev"], 0);
    assert!(v2["scene"]["nodes"].as_object().is_none_or(|m| m.is_empty()));
}
