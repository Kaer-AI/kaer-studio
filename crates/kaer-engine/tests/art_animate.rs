//! `animate`: presets become tracks that evaluate at the right frames, one
//! undo step per call, stills refuse with a hint.

mod common;

use common::*;
use kaer_core::anim::evaluate;
use kaer_core::model::{Node, NodeKind, Scene};
use kaer_engine::{Caller, Engine};
use serde_json::{json, Value};
use std::sync::Arc;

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

fn rooftop() -> Scene {
    let mut s = shot("shot-01", 1920, 1080, 24, 72);
    add(&mut s, None, json!({"id": "hana", "name": "hana", "type": "rect", "w": 100, "h": 200, "x": 200, "y": 600}));
    add(&mut s, None, json!({"id": "title", "name": "title", "type": "text", "text": "Run!"}));
    add(&mut s, None, json!({"id": "legs", "name": "legs", "type": "group", "switch": "a"}));
    for l in ["a", "b", "c"] {
        add(&mut s, Some("legs"), json!({"id": format!("legs-{l}"), "name": l, "type": "rect", "w": 10, "h": 40}));
    }
    s
}

fn setup(scenes: Vec<Scene>) -> (tempfile::TempDir, Arc<Engine>, String) {
    let (dir, e) = engine();
    let slug = seed_project(&e, "Anim", scenes);
    (dir, e, slug)
}

fn switch_at(s: &Scene, id: &str, frame: f64) -> Option<String> {
    match &evaluate(s, frame).nodes[id].kind {
        NodeKind::Group { switch, .. } => switch.clone(),
        _ => None,
    }
}

#[test]
fn presets_produce_tracks_that_evaluate_at_the_right_frames() {
    let (_d, e, slug) = setup(vec![rooftop()]);
    let out = ok(
        &e,
        "animate",
        json!({ "project": slug, "scene": "shot-01", "items": [
        { "preset": "move", "target": "hana", "from": [200, 600], "to": [900, 600], "start": 0, "end": 30, "ease": "linear" },
        { "preset": "fade_in", "target": "title", "start": 0, "end": 12 },
        { "preset": "cycle", "target": "legs", "values": ["a", "b", "c"], "every": 2, "start": 0, "end": 11 },
        { "preset": "pan", "from": [700, 540], "to": [1200, 540], "start": 0, "end": 80, "ease": "linear" }
    ] }),
    );
    let first = out.text.lines().next().unwrap();
    assert!(first.starts_with("rev 1 · move hana"), "{}", out.text);
    assert!(out.text.contains("warning:"), "the clamped pan end is reported: {}", out.text);
    assert_eq!(out.data["rev"], json!(1));
    assert_eq!(out.data["items"].as_array().unwrap().len(), 4);
    assert!(out.data["tracks"].as_array().unwrap().iter().any(|t| t["target"] == json!("camera") && t["prop"] == json!("x")));

    let s = scene(&e, &slug, "shot-01");
    let x = |f: f64| evaluate(&s, f).nodes["hana"].x;
    assert_eq!(x(0.0), 200.0);
    assert!((x(15.0) - 550.0).abs() < 1e-6, "{}", x(15.0));
    assert_eq!(x(30.0), 900.0);
    assert_eq!(x(60.0), 900.0);
    let opacity = |f: f64| evaluate(&s, f).nodes["title"].opacity;
    assert_eq!(opacity(0.0), 0.0);
    assert!(opacity(6.0) > 0.0 && opacity(6.0) < 1.0);
    assert_eq!(opacity(12.0), 1.0);
    assert_eq!(switch_at(&s, "legs", 0.0).as_deref(), Some("a"));
    assert_eq!(switch_at(&s, "legs", 1.0).as_deref(), Some("a"));
    assert_eq!(switch_at(&s, "legs", 2.0).as_deref(), Some("b"));
    assert_eq!(switch_at(&s, "legs", 4.0).as_deref(), Some("c"));
    let cam = |f: f64| evaluate(&s, f).camera.x;
    assert_eq!(cam(0.0), 700.0);
    assert_eq!(cam(71.0), 1200.0);
}

#[test]
fn one_call_is_one_undo_step() {
    let (_d, e, slug) = setup(vec![rooftop()]);
    ok(
        &e,
        "animate",
        json!({ "project": slug, "scene": "shot-01", "items": [
        { "preset": "pop", "target": "hana", "start": 10, "end": 22 },
        { "preset": "spin", "target": "hana", "turns": 1, "start": 0, "end": 48 },
        { "preset": "shake", "target": "camera", "amplitude": 12, "start": 40, "end": 52 }
    ] }),
    );
    let s = scene(&e, &slug, "shot-01");
    assert!(s.tracks.len() >= 3, "{:?}", s.tracks);
    let p = e.project(&slug).unwrap();
    let (c, info) = e.undo(&Caller::person(), &p, "shot-01", None).unwrap();
    assert_eq!(c.rev, 2);
    assert!(info.summary.starts_with("pop hana"), "{}", info.summary);
    assert!(scene(&e, &slug, "shot-01").tracks.is_empty());
}

#[test]
fn typewriter_is_one_undo_step_with_its_text() {
    let mut start = rooftop();
    add(&mut start, None, json!({"id": "sign", "name": "sign", "type": "text", "text": "Open", "align": "middle", "x": 960}));
    // an old-style typewriter track: growing prefixes on hold
    let prefixes = ["", "O", "Op", "Ope", "Open"];
    let keys = prefixes.iter().enumerate().map(|(i, p)| kaer_core::model::Key { frame: i as u32 * 2, value: json!(p), ease: kaer_core::model::Ease::Hold });
    start.tracks.push(kaer_core::model::Track { target: "sign".into(), prop: "text".into(), keys: keys.collect() });
    let (_d, e, slug) = setup(vec![start]);
    let out = ok(&e, "animate", json!({ "project": slug, "scene": "shot-01", "items": [
        { "preset": "typewriter", "target": "sign", "text": "Open late", "start": 0, "end": 18 }
    ] }));
    assert!(out.text.starts_with("rev 1 · typewriter sign: reveal 0→9 over 0–18"), "{}", out.text);
    let s = scene(&e, &slug, "shot-01");
    assert!(s.track("sign", "text").is_none(), "the old prefixes are gone: {:?}", s.tracks);
    let shown = |f: f64| match &evaluate(&s, f).nodes["sign"].kind {
        NodeKind::Text { text, reveal, .. } => (text.clone(), kaer_core::model::reveal_cut(text, *reveal)),
        _ => unreachable!(),
    };
    assert_eq!(shown(0.0), ("Open late".to_string(), Some(0)));
    assert_eq!(shown(9.0), ("Open late".to_string(), Some(4)));
    assert_eq!(shown(18.0), ("Open late".to_string(), None));
    // one history entry: undo brings back the old text and track together
    let p = e.project(&slug).unwrap();
    let (c, info) = e.undo(&Caller::person(), &p, "shot-01", None).unwrap();
    assert_eq!(c.rev, 2);
    assert!(info.summary.starts_with("typewriter sign"), "{}", info.summary);
    let back = scene(&e, &slug, "shot-01");
    assert!(matches!(&back.nodes["sign"].kind, NodeKind::Text { text, reveal: None, .. } if text == "Open"));
    assert_eq!(back.track("sign", "text").map(|t| t.keys.len()), Some(5));
    assert!(back.track("sign", "reveal").is_none());
}

#[test]
fn many_items_list_one_line_each() {
    let (_d, e, slug) = setup(vec![rooftop()]);
    let items: Vec<Value> =
        (0..6).map(|i| json!({ "preset": "bob", "target": "hana", "amplitude": 4 + i, "start": i * 10, "end": i * 10 + 9 })).collect();
    let out = ok(&e, "animate", json!({ "project": slug, "scene": "shot-01", "items": items }));
    let lines: Vec<&str> = out.text.lines().collect();
    assert!(lines[0].starts_with("rev 1 · animated 6 items, "), "{}", out.text);
    assert_eq!(lines.iter().filter(|l| l.starts_with("- bob hana")).count(), 6, "{}", out.text);
}

#[test]
fn stills_cannot_animate() {
    let (_d, e, slug) = setup(vec![still("poster", 800, 600)]);
    let (code, out) = fails(&e, "animate", json!({ "project": slug, "scene": "poster", "items": [{ "preset": "fade_in", "target": "title" }] }));
    assert_eq!(code, "unsupported");
    let err = out.error.unwrap();
    assert!(err.message.contains("still"), "{}", err.message);
    let hint = err.hint.unwrap_or_default();
    assert!(hint.contains("shot") && hint.contains("scene {\"action\":\"update\",\"id\":\"poster\",\"duration\":72}"), "{hint}");
    assert_eq!(scene(&e, &slug, "poster").rev, 0);

    // following the hint turns the still into a shot that animates
    let out = ok(&e, "scene", json!({ "project": slug, "action": "update", "id": "poster", "duration": 72 }));
    assert!(out.text.starts_with("rev 1 · updated poster: duration, kind"), "{}", out.text);
    assert!(out.text.contains("warning: poster is now a shot: stills have one frame"), "{}", out.text);
    assert_eq!(out.data["kind"], "shot");
    ok(&e, "edit", json!({ "project": slug, "scene": "poster", "ops": [{ "op": "create", "node": { "id": "title", "type": "text", "text": "Hi" } }] }));
    let out = ok(&e, "animate", json!({ "project": slug, "scene": "poster", "items": [{ "preset": "fade_in", "target": "title" }] }));
    assert!(out.text.starts_with("rev 3 · fade_in title: opacity 0–12"), "{}", out.text);
}

/// The numbers of path data (`M300 600 Q…` or `M 300 600 Q …`).
fn path_nums(d: &str) -> Vec<f64> {
    d.split(|c: char| c == ' ' || c.is_ascii_alphabetic()).filter(|t| !t.is_empty()).map(|t| t.parse().expect("number")).collect()
}

#[test]
fn tether_keeps_a_string_on_both_moving_ends() {
    let mut s = rooftop();
    add(&mut s, None, json!({"id": "string", "name": "string", "type": "path", "d": "M0 0 L1 0", "stroke": "#222"}));
    add(&mut s, None, json!({"id": "kite", "name": "kite", "type": "rect", "w": 40, "h": 20, "x": 100, "y": 50}));
    let (_d, e, slug) = setup(vec![s]);
    // an eased flight that also climbs: the string must follow the curve, not a straight line
    ok(&e, "edit", json!({ "project": slug, "scene": "shot-01", "ops": [
        { "op": "keys", "target": "kite", "prop": "x", "keys": [{ "frame": 0, "value": 100, "ease": "ease-in-out" }, { "frame": 48, "value": 900 }] },
        { "op": "keys", "target": "kite", "prop": "y", "keys": [{ "frame": 0, "value": 50, "ease": "ease-out" }, { "frame": 30, "value": 10 }] }
    ] }));
    let out = ok(&e, "animate", json!({ "project": slug, "scene": "shot-01", "items": [
        { "preset": "tether", "target": "string", "from": "hana", "to": "kite", "start": 0, "end": 48, "sag": 40 }
    ] }));
    assert!(out.text.starts_with("rev 2 · tether string: d 0–48, "), "{}", out.text);
    assert!(out.text.contains("\nhint: tether keys are baked"), "{}", out.text);
    let s = scene(&e, &slug, "shot-01");
    assert_eq!(s.rev, 2, "one call, one revision");
    for f in [0.0, 7.0, 13.0, 24.0, 37.0, 48.0] {
        let ev = evaluate(&s, f);
        let NodeKind::Path { d, .. } = &ev.nodes["string"].kind else { panic!("string is a path") };
        let n = path_nums(d);
        let (hana, kite) = (&ev.nodes["hana"], &ev.nodes["kite"]);
        let near = |a: f64, b: f64| (a - b).abs() < 0.1;
        assert!(near(n[0], hana.x + 50.0) && near(n[1], hana.y + 100.0), "frame {f}: {d}");
        assert!(near(n[4], kite.x + 20.0) && near(n[5], kite.y + 10.0), "frame {f}: {d} vs kite at {}, {}", kite.x, kite.y);
        let mid = 0.25 * n[1] + 0.5 * n[3] + 0.25 * n[5];
        assert!(near(mid, (n[1] + n[5]) / 2.0 + 40.0), "frame {f}: the middle hangs 40 px low: {d}");
    }
    // one undo takes the whole tether back
    ok(&e, "history", json!({ "action": "undo", "project": slug, "scene": "shot-01" }));
    assert!(scene(&e, &slug, "shot-01").track("string", "d").is_none());
}

#[test]
fn big_calls_are_summarised() {
    let mut s = rooftop();
    for i in 0..12 {
        add(&mut s, None, json!({"id": format!("star-{i}"), "name": format!("star-{i}"), "type": "ellipse", "rx": 4, "ry": 4, "x": 100 * i, "y": 100}));
    }
    let (_d, e, slug) = setup(vec![s]);
    let mut items: Vec<Value> = (0..12).map(|i| json!({ "preset": "bob", "target": format!("star-{i}"), "start": i, "end": 40 + i })).collect();
    items.push(json!({ "preset": "spin", "target": "star-0", "start": 0, "end": 60 }));
    let out = ok(&e, "animate", json!({ "project": slug, "scene": "shot-01", "items": items }));
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines[0], "rev 1 · animated 13 items (12 bob, 1 spin), 13 tracks, frames 0–60", "{}", out.text);
    assert_eq!(lines[1], "targets: star-0, star-1, star-2, star-3, star-4, star-5, star-6, star-7 +4 more");
    assert_eq!(lines.len(), 2, "{}", out.text);
    assert_eq!(out.data["items"].as_array().unwrap().len(), 13, "the data keeps every item");
}

#[test]
fn bad_items_are_located() {
    let (_d, e, slug) = setup(vec![rooftop()]);
    let (code, out) = fails(
        &e,
        "animate",
        json!({ "project": slug, "scene": "shot-01", "items": [
        { "preset": "fade_in", "target": "title" },
        { "preset": "move", "target": "hanna", "to": [1, 2] }
    ] }),
    );
    assert_eq!(code, "not_found");
    let err = out.error.unwrap();
    assert_eq!(err.at.as_deref(), Some("items[1].target"));
    assert!(err.hint.unwrap_or_default().contains("hana"));
    let (code, _) =
        fails(&e, "animate", json!({ "project": slug, "scene": "shot-01", "expect_rev": 3, "items": [{ "preset": "fade_in", "target": "title" }] }));
    assert_eq!(code, "conflict");
    assert!(scene(&e, &slug, "shot-01").tracks.is_empty());
}
