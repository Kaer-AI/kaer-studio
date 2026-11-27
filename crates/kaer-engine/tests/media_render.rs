//! `render`: size, format, grid, region, target framing, contact sheets,
//! onion skin, camera/background switches and saving into renders/.

mod common;

use common::*;
use kaer_core::model::{Ease, Key, Node, Track};
use kaer_core::Scene;
use serde_json::json;
use std::path::Path;

fn node(v: serde_json::Value) -> Node {
    serde_json::from_value(v).expect("node json")
}

fn add(scene: &mut Scene, n: Node) {
    scene.roots.push(n.id.clone());
    scene.nodes.insert(n.id.clone(), n);
}

/// A 1920x1080 still with a red box at (100,100) 200x100.
fn painting() -> Scene {
    let mut s = still("painting", 1920, 1080);
    add(&mut s, node(json!({"id": "box", "name": "box", "type": "rect", "x": 100, "y": 100, "w": 200, "h": 100, "fill": "#ff0000"})));
    add(&mut s, node(json!({"id": "dot", "name": "dot", "type": "ellipse", "x": 1500, "y": 800, "rx": 50, "ry": 50, "fill": "#0000ff"})));
    s
}

/// A 640x360 shot, 24 frames, with a ball keyed at frames 0, 10 and 20.
fn bouncing() -> Scene {
    let mut s = shot("shot-01", 640, 360, 24, 24);
    add(&mut s, node(json!({"id": "ball", "name": "ball", "type": "ellipse", "x": 100, "y": 180, "rx": 30, "ry": 30, "fill": "#22aa44"})));
    let key = |frame: u32, v: f64| Key { frame, value: json!(v), ease: Ease::Linear };
    s.tracks.push(Track { target: "ball".into(), prop: "x".into(), keys: vec![key(0, 100.0), key(10, 300.0), key(20, 500.0)] });
    s
}

fn decode(out: &kaer_engine::ToolOutput) -> image::DynamicImage {
    assert_eq!(out.images.len(), 1, "one image: {}", out.text);
    image::load_from_memory(&out.images[0].bytes).expect("image decodes")
}

#[test]
fn size_and_format() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Render", vec![painting()]);
    let out = ok(&e, "render", json!({"project": p, "scene": "painting"}));
    assert!(out.text.starts_with("frame 0 · 768x432 · rev "), "{}", out.text);
    assert_eq!(out.images[0].mime, "image/png");
    let img = decode(&out);
    assert_eq!((img.width(), img.height()), (768, 432));
    assert_eq!((out.data["width"].as_u64(), out.data["height"].as_u64()), (Some(768), Some(432)));
    assert_eq!(out.data["frame"], json!(0));
    assert!(out.data.get("path").is_none());

    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "size": 300, "format": "jpeg"}));
    assert_eq!(out.images[0].mime, "image/jpeg");
    let img = decode(&out);
    assert_eq!((img.width(), img.height()), (300, 169));
    assert!(out.text.starts_with("frame 0 · 300x169 · rev "), "{}", out.text);

    // The red box lands where it should: (150,125) in scene px → ×0.4 in a 768 render.
    let img = decode(&ok(&e, "render", json!({"project": p, "scene": "painting"}))).to_rgba8();
    let px = img.get_pixel(80, 50);
    assert!(px[0] > 200 && px[1] < 60 && px[2] < 60, "box pixel {px:?}");
    let px = img.get_pixel(5, 5);
    assert!(px[0] > 240 && px[1] > 240 && px[2] > 240, "background {px:?}");
}

#[test]
fn bad_arguments_say_what_is_wrong() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Render", vec![painting()]);
    let (code, out) = fails(&e, "render", json!({"project": p, "scene": "painting", "frame": 3}));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.as_ref().and_then(|e| e.at.clone()).as_deref(), Some("frame"), "{}", out.text);
    let (code, _) = fails(&e, "render", json!({"project": p, "scene": "painting", "size": 9000}));
    assert_eq!(code, "invalid_argument");
    let (code, _) = fails(&e, "render", json!({"project": p, "scene": "painting", "target": "box", "region": [0, 0, 10, 10]}));
    assert_eq!(code, "invalid_argument");
    let (code, out) = fails(&e, "render", json!({"project": p, "scene": "painting", "target": "bxo"}));
    assert_eq!(code, "not_found", "{}", out.text);
}

#[test]
fn grid_region_and_target() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Render", vec![painting()]);

    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "grid": true}));
    assert!(out.data["grid"].as_f64().is_some_and(|g| g > 0.0), "{}", out.data);
    assert!(out.text.contains(" · grid "), "{}", out.text);
    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "grid": 100}));
    assert_eq!(out.data["grid"].as_f64(), Some(100.0));

    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "region": [0, 0, 400, 400], "size": 200}));
    let img = decode(&out);
    assert_eq!((img.width(), img.height()), (200, 200));
    assert_eq!(out.data["view"], json!([0.0, 0.0, 400.0, 400.0]));
    assert!(out.text.contains("region 0,0 400x400"), "{}", out.text);

    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "target": "box", "padding": 0, "size": 400}));
    let img = decode(&out);
    assert_eq!((img.width(), img.height()), (400, 200));
    assert_eq!(out.data["view"], json!([100.0, 100.0, 200.0, 100.0]));
    assert!(out.text.contains("target box"), "{}", out.text);
    let px = img.to_rgba8().get_pixel(200, 100).0;
    assert!(px[0] > 200 && px[1] < 60, "target render is the box: {px:?}");

    // Two targets: the union of both bounds plus the default padding (16).
    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "targets": ["box", "dot"]}));
    assert_eq!(out.data["view"], json!([84.0, 84.0, 1482.0, 782.0]));
}

#[test]
fn contact_sheet_and_onion() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Anim", vec![bouncing()]);
    let out = ok(&e, "render", json!({"project": p, "scene": "shot-01", "frames": [0, 5, 10, 15], "size": 800}));
    assert_eq!(out.data["frames"], json!([0, 5, 10, 15]));
    let img = decode(&out);
    // 2x2 cells of 400x225 plus labels and gutters.
    assert!((800..=900).contains(&img.width()) && img.height() > 450 && img.height() < 700, "{}x{}", img.width(), img.height());
    assert!(out.text.starts_with("frames 0,5,10,15 · "), "{}", out.text);

    let (code, _) = fails(&e, "render", json!({"project": p, "scene": "shot-01", "frames": [0, 30]}));
    assert_eq!(code, "invalid_argument");

    let out = ok(&e, "render", json!({"project": p, "scene": "shot-01", "frame": 12, "onion": true}));
    assert_eq!(out.data["onion"], json!({"prev": 10, "next": 20}));
    assert!(out.text.contains("onion"), "{}", out.text);
}

#[test]
fn camera_and_background_switches() {
    let (_d, e) = engine();
    let mut s = painting();
    s.camera.zoom = 2.0;
    let p = seed_project(&e, "Cam", vec![s]);
    let zoomed = ok(&e, "render", json!({"project": p, "scene": "painting", "size": 384}));
    let whole = ok(&e, "render", json!({"project": p, "scene": "painting", "size": 384, "camera": false}));
    assert_ne!(zoomed.images[0].bytes, whole.images[0].bytes);
    assert!(whole.text.contains("no camera"), "{}", whole.text);

    let clear = decode(&ok(&e, "render", json!({"project": p, "scene": "painting", "size": 384, "background": false}))).to_rgba8();
    assert_eq!(clear.get_pixel(2, 2)[3], 0, "transparent background");
}

#[test]
fn save_writes_into_renders() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Save", vec![painting(), bouncing()]);
    let dir = e.project(&p).unwrap().dir();
    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "save": true, "size": 2400}));
    let path = out.data["path"].as_str().expect("path").to_string();
    assert!(Path::new(&path).starts_with(dir.join("renders")), "{path}");
    assert!(out.text.contains(&format!("saved {path}")), "{}", out.text);
    let saved = image::open(&path).expect("saved file decodes");
    assert_eq!((saved.width(), saved.height()), (2400, 1350));
    // The returned image is capped; the saved one is full size.
    let shown = decode(&out);
    assert_eq!((shown.width(), shown.height()), (2048, 1152));

    let again = ok(&e, "render", json!({"project": p, "scene": "painting", "save": true, "size": 256}));
    let second = again.data["path"].as_str().unwrap().to_string();
    assert_ne!(second, path, "every save gets its own file");
    assert!(Path::new(&path).exists() && Path::new(&second).exists());

    let sheet = ok(&e, "render", json!({"project": p, "scene": "shot-01", "frames": [0, 12], "save": true, "size": 400}));
    let sp = sheet.data["path"].as_str().unwrap();
    assert!(sp.contains("shot-01-sheet"), "{sp}");
}

#[test]
fn agents_render_too() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Agent", vec![painting()]);
    let agent = e.open_session("render-test", kaer_engine::CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "render", json!({"project": p, "scene": "painting", "size": 128}));
    assert!(!out.is_error(), "{}", out.text);
    assert_eq!(out.data["width"], json!(128));
}

#[test]
fn sample_reads_colours_with_or_without_an_image() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Sample", vec![painting()]);
    let points = [(150.0, 150.0), (5.0, 5.0), (1500.0, 800.0)];
    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "sample": [[150, 150], [5, 5], [1500, 800]], "image": false}));
    assert!(out.images.is_empty(), "image:false returns no image: {}", out.text);
    assert!(out.text.starts_with("frame 0 · rev ") && out.text.contains(" · 3 samples"), "{}", out.text);
    for line in ["\nsample 150,150 #ff0000 alpha 1", "\nsample 5,5 #ffffff alpha 1", "\nsample 1500,800 #0000ff alpha 1"] {
        assert!(out.text.contains(line), "{line:?} in {}", out.text);
    }
    assert_eq!(out.data["samples"][0], json!({"x": 150.0, "y": 150.0, "color": "#ff0000", "alpha": 1.0}));
    // The colours GET /api/sample reads.
    for (i, (x, y)) in points.into_iter().enumerate() {
        assert_eq!(out.data["samples"][i]["color"], json!(e.sample_color(&p, "painting", 0, x, y).unwrap()), "point {i}");
    }

    // With the image (the default) the samples come along.
    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "sample": [[150, 150]], "size": 200}));
    assert_eq!(decode(&out).width(), 200);
    assert!(out.text.starts_with("frame 0 · 200x"), "{}", out.text);
    assert!(out.text.contains("\nsample 150,150 #ff0000 alpha 1"), "{}", out.text);
    assert_eq!(out.data["samples"][0]["color"], json!("#ff0000"));
    // No background: nothing is drawn there.
    let out = ok(&e, "render", json!({"project": p, "scene": "painting", "sample": [[5, 5]], "image": false, "background": false}));
    assert_eq!(out.data["samples"][0]["alpha"], json!(0.0));

    let at = |args: serde_json::Value| fails(&e, "render", args).1.error.and_then(|x| x.at);
    assert_eq!(at(json!({"project": p, "scene": "painting", "image": false})).as_deref(), Some("image"));
    assert_eq!(at(json!({"project": p, "scene": "painting", "sample": []})).as_deref(), Some("sample"));
    assert_eq!(at(json!({"project": p, "scene": "painting", "sample": [[1, 2], [3]]})).as_deref(), Some("sample[1]"));
    let err = fails(&e, "render", json!({"project": p, "scene": "painting", "sample": [[1, 2], [3]]})).1.error.unwrap();
    assert!(err.hint.as_deref().is_some_and(|h| h.contains("[120, 80]")), "a bad point says how to write one: {err:?}");
    let many: Vec<[u32; 2]> = (0..65).map(|i| [i, i]).collect();
    assert_eq!(at(json!({"project": p, "scene": "painting", "sample": many})).as_deref(), Some("sample"));
}
