//! `draw`: SVG import (gradients, text, embedded images → assets), ink strokes,
//! generated shapes, placement, errors and undo.

mod common;

use common::*;
use kaer_core::geom::world_bounds;
use kaer_core::model::{Node, NodeKind, Scene};
use kaer_engine::{Caller, Engine};
use serde_json::{json, Value};
use std::sync::Arc;

const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn add(scene: &mut Scene, parent: Option<&str>, v: Value) {
    let mut n: Node = serde_json::from_value(v).expect("node json");
    n.parent = parent.map(str::to_string);
    let id = n.id.clone();
    match parent {
        Some(p) => scene.nodes.get_mut(p).expect("parent").children.push(id.clone()),
        None => scene.roots.push(id.clone()),
    }
    scene.nodes.insert(id, n);
}

fn setup(scene: Scene) -> (tempfile::TempDir, Arc<Engine>, String) {
    let (dir, e) = engine();
    let slug = seed_project(&e, "Art", vec![scene]);
    (dir, e, slug)
}

fn draw(e: &Arc<Engine>, slug: &str, mut args: Value) -> kaer_engine::ToolOutput {
    args["project"] = json!(slug);
    args["scene"] = json!("poster");
    ok(e, "draw", args)
}

fn children<'a>(s: &'a Scene, id: &str) -> Vec<&'a Node> {
    s.nodes[id].children.iter().map(|c| &s.nodes[c]).collect()
}

#[test]
fn svg_import_with_gradient_text_and_embedded_png() {
    let (_d, e, slug) = setup(still("poster", 800, 600));
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 400 300" width="400" height="300">
  <defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffb88c"/><stop offset="1" stop-color="#2b1d4d"/></linearGradient></defs>
  <rect id="sky" width="400" height="300" fill="url(#g)"/>
  <text id="title" x="200" y="40" font-size="24" text-anchor="middle" fill="#222">Hello</text>
  <image id="photo" x="300" y="200" width="40" height="40" xlink:href="data:image/png;base64,{PNG_1X1}"/>
</svg>"##
    );
    let out = draw(&e, &slug, json!({ "name": "poster art", "x": 10, "y": 20, "svg": svg }));
    assert!(out.text.starts_with("rev 1 · imported svg as "), "{}", out.text);
    assert!(out.text.contains("1 image asset"), "{}", out.text);
    let group = out.data["group"].as_str().unwrap().to_string();
    assert_eq!(out.data["created_group"], json!(true));
    let assets = out.data["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    let hash = assets[0].as_str().unwrap();

    let s = scene(&e, &slug, "poster");
    assert_eq!(s.rev, 1);
    let g = &s.nodes[&group];
    assert_eq!(g.name, "poster art");
    assert_eq!((g.x, g.y), (10.0, 20.0));
    // the scene never holds base64
    let doc = serde_json::to_string(&*s).unwrap();
    assert!(!doc.contains("base64") && !doc.contains("data:image"), "scene holds inline image data");
    // the image node points at the stored asset
    let image = s.nodes.values().find(|n| matches!(n.kind, NodeKind::Image { .. })).expect("image node");
    match &image.kind {
        NodeKind::Image { asset, w, h } => {
            assert_eq!(asset, hash);
            assert_eq!((*w, *h), (40.0, 40.0));
        }
        _ => unreachable!(),
    }
    let p = e.project(&slug).unwrap();
    let meta = p.store.asset_meta(hash).unwrap().expect("asset recorded");
    assert_eq!(meta.mime, "image/png");
    assert!(p.assets.bytes(hash).is_ok());
    // gradient fill and an editable text node survive
    let v = serde_json::to_value(&*s).unwrap();
    let nodes = v["nodes"].as_object().unwrap();
    assert!(nodes.values().any(|n| n["fill"]["type"] == json!("linear")), "no gradient fill: {v}");
    assert!(nodes.values().any(|n| n["type"] == json!("text") && n["text"] == json!("Hello")), "no text node");
    // bounds come back (the group starts at its x, y)
    let b = out.data["bounds"].as_array().unwrap();
    assert!((b[0].as_f64().unwrap() - 10.0).abs() < 1.0 && (b[1].as_f64().unwrap() - 20.0).abs() < 1.0, "{b:?}");
}

#[test]
fn ink_strokes_become_paths_in_a_reusable_group() {
    let (_d, e, slug) = setup(still("poster", 800, 600));
    let strokes = json!([
        { "points": [[100, 200, 0.4], [140, 210, 0.9], [190, 260, 0.6]], "size": 8, "color": "#1a1a1a", "taper": 0.6 },
        { "points": [[120, 300], [180, 320]], "size": 6 },
        { "points": [[300, 100, 0.5], [320, 140, 1.0]], "size": 10, "opacity": 0.8 }
    ]);
    let out = draw(&e, &slug, json!({ "group": "hana-lines", "ink": strokes }));
    assert_eq!(
        out.text.lines().next().unwrap().split(" · bounds").next().unwrap(),
        "rev 1 · drew 3 ink strokes into new group hana-lines (ids hana-lines-stroke-1 … hana-lines-stroke-3)"
    );
    assert_eq!(out.data["ids"], json!(["hana-lines-stroke-1", "hana-lines-stroke-2", "hana-lines-stroke-3"]));
    let s = scene(&e, &slug, "poster");
    let kids = children(&s, "hana-lines");
    assert_eq!(kids.len(), 3);
    for (k, (lo, hi)) in kids.iter().zip([((100.0, 200.0), (190.0, 260.0)), ((120.0, 300.0), (180.0, 320.0)), ((300.0, 100.0), (320.0, 140.0))]) {
        let NodeKind::Path { d, .. } = &k.kind else { panic!("{} is not a path", k.id) };
        assert!(d.starts_with('M') && d.contains('Z'), "{d}");
        let b = world_bounds(&s, &k.id).unwrap();
        // the outline hugs the points: within the stroke size of their box
        assert!(b.x >= lo.0 - 10.0 && b.y >= lo.1 - 10.0, "{} {b:?}", k.id);
        assert!(b.x + b.w <= hi.0 + 10.0 && b.y + b.h <= hi.1 + 10.0, "{} {b:?}", k.id);
        assert!(b.w > 1.0 && b.h > 1.0, "{} {b:?}", k.id);
    }
    assert_eq!(kids[2].opacity, 0.8);
    let bounds = out.data["bounds"].as_array().unwrap();
    assert!(bounds[0].as_f64().unwrap() <= 100.5 && bounds[2].as_f64().unwrap() > 200.0, "{bounds:?}");

    // a second call adds to the same group
    let out = draw(&e, &slug, json!({ "group": "hana-lines", "ink": [{ "points": [[400, 400], [450, 420]] }] }));
    assert!(out.text.starts_with("rev 2 · drew 1 ink stroke into hana-lines (ids hana-lines-stroke-4)"), "{}", out.text);
    assert_eq!(out.data["created_group"], json!(false));
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.nodes["hana-lines"].children.len(), 4);
    assert_eq!(s.roots, vec!["hana-lines".to_string()]);

    // merge: strokes with the same colour share one path
    let out = draw(
        &e,
        &slug,
        json!({ "name": "hair", "merge": true, "ink": [
        { "points": [[10, 10], [60, 20]] }, { "points": [[10, 30], [60, 40]] }, { "points": [[10, 50], [60, 60]], "color": "#ff0000" }
    ] }),
    );
    assert!(out.text.contains("drew 3 ink strokes as 2 paths into new group hair"), "{}", out.text);
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.nodes["hair"].children.len(), 2);
}

#[test]
fn the_new_group_takes_its_name_before_its_strokes() {
    let (_d, e, slug) = setup(still("poster", 800, 600));
    let line = |y: f64| json!({ "points": [[100, y], [300, y + 10.0]], "size": 4 });
    let strokes: Vec<Value> = (0..12).map(|i| line(20.0 + 40.0 * i as f64)).collect();
    let out = draw(&e, &slug, json!({ "name": "ink", "ink": strokes }));
    assert_eq!(out.data["group"], json!("ink"));
    let ids: Vec<String> = (1..=12).map(|n| format!("ink-stroke-{n}")).collect();
    assert_eq!(out.data["ids"], json!(ids));
    assert!(out.text.starts_with("rev 1 · drew 12 ink strokes into new group ink (ids ink-stroke-1 … ink-stroke-12)"), "{}", out.text);
    // Another ink-only drawing (default name "ink") gets the next group number, not a stroke's.
    let out = draw(&e, &slug, json!({ "ink": [line(500.0), line(540.0)] }));
    assert_eq!(out.data["group"], json!("ink-2"));
    assert_eq!(out.data["ids"], json!(["ink-2-stroke-1", "ink-2-stroke-2"]));
    // Named strokes keep their names as ids; same-name siblings count up.
    let out = draw(&e, &slug, json!({ "group": "ink", "ink": [
        { "points": [[10, 10], [60, 20]], "name": "brow" }, { "points": [[10, 30], [60, 40]], "name": "brow" }, { "points": [[10, 50], [60, 60]] }
    ] }));
    assert_eq!(out.data["ids"], json!(["brow", "brow-2", "ink-stroke-13"]));
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.roots, vec!["ink".to_string(), "ink-2".to_string()]);
    assert_eq!(s.nodes["ink"].children.len(), 15);
    assert_eq!(s.nodes["ink-stroke-1"].name, "ink");
}

#[test]
fn nested_shape_parts_are_prefixed_not_numbered() {
    let (_d, e, slug) = setup(still("poster", 1920, 1080));
    let bubble = |x: f64| json!({ "kind": "bubble", "x": x, "y": 100, "w": 300, "h": 120, "text": "Hi" });
    let out = draw(&e, &slug, json!({ "shapes": [bubble(100.0), bubble(600.0)] }));
    assert_eq!(out.data["ids"], json!(["bubble", "bubble-2"]));
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.nodes["bubble"].children, vec!["body".to_string(), "text".to_string()]);
    assert_eq!(s.nodes["bubble-2"].children, vec!["bubble-2-body".to_string(), "bubble-2-text".to_string()]);
    // A second call: its group is shapes-2 and its parts take that prefix.
    let out = draw(&e, &slug, json!({ "shapes": [bubble(1100.0)] }));
    assert_eq!((out.data["group"].clone(), out.data["ids"].clone()), (json!("shapes-2"), json!(["shapes-2-bubble"])));
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.nodes["shapes-2-bubble"].children, vec!["shapes-2-bubble-body".to_string(), "shapes-2-bubble-text".to_string()]);
}

#[test]
fn shapes_land_in_one_group_with_their_ids() {
    let (_d, e, slug) = setup(still("poster", 1920, 1080));
    let out = draw(
        &e,
        &slug,
        json!({ "shapes": [
        { "kind": "star", "x": 300, "y": 200, "points": 5, "r1": 60, "r2": 26, "fill": "#ffd700" },
        { "kind": "polygon", "x": 500, "y": 200, "sides": 6, "r": 50 },
        { "kind": "bubble", "x": 1200, "y": 160, "w": 420, "h": 160, "tail": [1100, 330], "text": "Wait for me!" },
        { "kind": "arrow", "from": [100, 100], "to": [400, 300], "width": 6, "id": "pointer" }
    ] }),
    );
    assert!(out.text.starts_with("rev 1 · drew 4 shapes into new group shapes (ids "), "{}", out.text);
    let ids: Vec<String> = out.data["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(ids[3], "pointer");
    let s = scene(&e, &slug, "poster");
    let star = &s.nodes[&ids[0]];
    assert_eq!((star.x, star.y), (300.0, 200.0));
    let b = world_bounds(&s, &ids[0]).unwrap();
    assert!((b.x + b.w / 2.0 - 300.0).abs() < 8.0 && b.w > 100.0 && b.w < 125.0, "{b:?}");
    let bubble = &s.nodes[&ids[2]];
    assert!(bubble.is_group());
    assert!(children(&s, &ids[2]).iter().any(|n| matches!(&n.kind, NodeKind::Text { text, .. } if text == "Wait for me!")));
    assert_eq!(out.data["nodes"].as_u64().unwrap() as usize, s.nodes.len());
}

#[test]
fn the_agent_cursor_is_in_frame_space() {
    let mut s = still("poster", 400, 300);
    pan_camera(&mut s);
    add(&mut s, None, json!({"id": "far", "name": "far", "type": "group", "parallax": 0.5}));
    let (_d, e, slug) = setup(s);
    let mut rx = e.events().subscribe();
    // A diamond centred on world (300, 200), which the camera puts at the frame centre.
    let diamond = json!([{ "kind": "polygon", "x": 300, "y": 200, "sides": 4, "r": 10 }]);
    draw(&e, &slug, json!({ "shapes": diamond }));
    assert_near(last_focus(&mut rx), [200.0, 150.0]);
    draw(&e, &slug, json!({ "group": "far", "shapes": diamond }));
    assert_near(last_focus(&mut rx), [275.0, 187.5]);
}

#[test]
fn placement_maps_scene_px_into_the_parent() {
    let mut sc = still("poster", 800, 600);
    add(&mut sc, None, json!({"id": "bg", "name": "bg", "type": "group", "x": 100, "y": 50}));
    add(&mut sc, Some("bg"), json!({"id": "ground", "name": "ground", "type": "rect", "w": 10, "h": 10}));
    let (_d, e, slug) = setup(sc);
    let out =
        draw(&e, &slug, json!({ "parent": "bg", "below": "ground", "name": "lines", "ink": [{ "points": [[150, 100], [250, 100]], "size": 4 }] }));
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.nodes["bg"].children, vec!["lines".to_string(), "ground".to_string()]);
    let b = world_bounds(&s, "lines").unwrap();
    assert!((b.x - 148.0).abs() < 3.0 && (b.x + b.w - 252.0).abs() < 3.0, "{b:?}");
    assert!((b.y + b.h / 2.0 - 100.0).abs() < 2.0, "{b:?}");
    assert_eq!(out.data["group"], json!("lines"));
}

#[test]
fn shapes_in_a_scaled_group_keep_their_scene_px_size() {
    let mut sc = still("poster", 1600, 1200);
    add(&mut sc, None, json!({"id": "big", "name": "big", "type": "group", "x": 100, "y": 50, "scale_x": 2, "scale_y": 2}));
    let (_d, e, slug) = setup(sc);
    let shapes = json!([
        { "kind": "star", "x": 300, "y": 200, "points": 5, "r1": 60, "r2": 26 },
        { "kind": "star", "x": 700, "y": 400, "r1": 40, "scale": 1.5, "rotate": 30 },
        { "kind": "arrow", "from": [100, 100], "to": [400, 300], "width": 6 },
        { "kind": "bubble", "x": 900, "y": 160, "w": 300, "h": 120, "text": "Hi!" }
    ]);
    let into = draw(&e, &slug, json!({ "group": "big", "shapes": shapes }));
    assert!(!into.text.contains("placed by position only"), "{}", into.text);
    let reference = draw(&e, &slug, json!({ "group": "flat", "shapes": shapes }));
    let s = scene(&e, &slug, "poster");
    let ids = |out: &kaer_engine::ToolOutput| -> Vec<String> {
        out.data["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
    };
    let (scaled, flat) = (ids(&into), ids(&reference));
    assert_eq!(scaled.len(), 4);
    assert_eq!(s.nodes[&scaled[0]].parent.as_deref(), Some("big"));
    for (a, b) in scaled.iter().zip(&flat) {
        let (ba, bb) = (world_bounds(&s, a).unwrap(), world_bounds(&s, b).unwrap());
        let near = |p: f64, q: f64| (p - q).abs() < 0.05;
        assert!(near(ba.x, bb.x) && near(ba.y, bb.y) && near(ba.w, bb.w) && near(ba.h, bb.h), "{a}: {ba:?} vs {b}: {bb:?}");
    }
    // a 5-point star with r1 60 is ~2·60·sin 72° wide in scene px, not twice that
    let star = world_bounds(&s, &scaled[0]).unwrap();
    assert!((star.w - 2.0 * 60.0 * 72f64.to_radians().sin()).abs() < 1.0, "{star:?}");
    assert_eq!(s.nodes[&scaled[0]].scale_x, 0.5);
    assert_eq!(s.nodes[&scaled[1]].scale_x, 0.75);
}

#[test]
fn errors_are_located_and_leave_the_scene_alone() {
    let mut sc = still("poster", 800, 600);
    add(&mut sc, None, json!({"id": "sky", "name": "sky", "type": "rect", "w": 800, "h": 600}));
    let (_d, e, slug) = setup(sc);
    let (code, out) = fails(&e, "draw", json!({ "project": slug, "scene": "poster" }));
    assert_eq!(code, "invalid_argument");
    assert!(out.text.contains("nothing to draw"), "{}", out.text);
    let (code, out) = fails(&e, "draw", json!({ "project": slug, "scene": "poster", "group": "sky", "ink": [{ "points": [[0, 0], [5, 5]] }] }));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.unwrap().at.as_deref(), Some("group"));
    let (code, out) = fails(&e, "draw", json!({ "project": slug, "scene": "poster", "shapes": [{ "kind": "star", "id": "sky" }] }));
    assert_eq!(code, "conflict");
    assert_eq!(out.error.unwrap().at.as_deref(), Some("shapes[0].id"));
    let (code, out) = fails(&e, "draw", json!({ "project": slug, "scene": "poster", "ink": [{ "points": [[0, 0], "x"] }] }));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.unwrap().at.as_deref(), Some("ink[0].points[1]"));
    let (code, _) = fails(&e, "draw", json!({ "project": slug, "scene": "poster", "expect_rev": 7, "shapes": [{ "kind": "star" }] }));
    assert_eq!(code, "conflict");
    let (code, out) = fails(&e, "draw", json!({ "project": slug, "scene": "poster", "svg": "just some words, no markup", "name": "x" }));
    assert_eq!(code, "invalid_argument");
    assert!(out.error.unwrap().at.unwrap_or_default().starts_with("svg"));
    assert_eq!(scene(&e, &slug, "poster").rev, 0);
}

#[test]
fn one_call_is_one_undo_step() {
    let (_d, e, slug) = setup(still("poster", 800, 600));
    draw(&e, &slug, json!({ "ink": [{ "points": [[0, 0], [50, 50]] }], "shapes": [{ "kind": "heart", "x": 100, "y": 100, "w": 40, "h": 40 }] }));
    let s = scene(&e, &slug, "poster");
    assert_eq!(s.roots, vec!["drawing".to_string()]);
    assert_eq!(s.nodes.len(), 3);
    let p = e.project(&slug).unwrap();
    let (c, _) = e.undo(&Caller::person(), &p, "poster", None).unwrap();
    assert_eq!(c.rev, 2);
    let s = scene(&e, &slug, "poster");
    assert!(s.nodes.is_empty() && s.roots.is_empty());
}
