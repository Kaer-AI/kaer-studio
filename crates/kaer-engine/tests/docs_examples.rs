//! The JSON examples that docs/TOOLS.md, the guide and the built-in skills
//! show for `draw` ink ids, `paint` cel keys and order, `animate` (tether),
//! `render` sample/film, `library` save/place, `edit` scene ops and `read`
//! paging run against a fixture, and their results say what the docs say.

mod common;

use common::*;
use kaer_core::Scene;
use kaer_engine::guide::guide;
use serde_json::{json, Value};

const TOOLS_MD: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/TOOLS.md"));
const LINE_ART: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/line-art-and-color/SKILL.md"));
const BACKGROUNDS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/backgrounds/SKILL.md"));
const BASICS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/kaer-studio-basics/SKILL.md"));

/// Insert a node (JSON) under `parent` (or at the top level).
fn add(scene: &mut Scene, parent: Option<&str>, v: Value) {
    let mut n: kaer_core::Node = serde_json::from_value(v).expect("node json");
    n.parent = parent.map(str::to_string);
    let id = n.id.clone();
    match parent {
        Some(p) => scene.nodes.get_mut(p).expect("parent").children.push(id.clone()),
        None => scene.roots.push(id.clone()),
    }
    scene.nodes.insert(id, n);
}

/// shot-01 (10 s) with every node the animate, read and library examples name.
fn shot_01() -> Scene {
    let mut s = shot("shot-01", 1920, 1080, 24, 240);
    for (id, x) in [("sky", 0), ("far", 0), ("mid", 0), ("stage", 0), ("fg", 0)] {
        add(&mut s, None, json!({"id": id, "name": id, "type": "rect", "x": x, "y": 600, "w": 2600, "h": 100, "fill": "#334455"}));
    }
    add(&mut s, None, json!({"id": "hana", "name": "hana", "type": "group", "x": 500, "y": 900, "pivot": [0, 0]}));
    add(&mut s, Some("hana"), json!({"id": "body", "name": "body", "type": "rect", "x": -40, "y": -400, "w": 80, "h": 400, "fill": "#cc3366"}));
    add(&mut s, None, json!({"id": "title", "name": "title", "type": "text", "text": "Hello"}));
    add(&mut s, None, json!({"id": "star", "name": "star", "type": "path", "d": "M0 0 L10 0 L5 8 Z", "x": 300, "y": 200}));
    add(&mut s, None, json!({"id": "wheel", "name": "wheel", "type": "ellipse", "rx": 20, "ry": 20}));
    add(&mut s, None, json!({"id": "caption", "name": "caption", "type": "text", "text": "Once upon a time"}));
    add(&mut s, None, json!({"id": "eyes", "name": "eyes", "type": "group", "switch": "open"}));
    add(&mut s, Some("eyes"), json!({"id": "eyes-open", "name": "open", "type": "ellipse", "rx": 4, "ry": 6}));
    add(&mut s, Some("eyes"), json!({"id": "eyes-closed", "name": "closed", "type": "path", "d": "M0 0 L8 0"}));
    add(&mut s, None, json!({"id": "mouth", "name": "mouth", "type": "group", "switch": "closed"}));
    for m in ["closed", "half", "open"] {
        add(&mut s, Some("mouth"), json!({"id": format!("mouth-{m}"), "name": m, "type": "ellipse", "rx": 5, "ry": 3}));
    }
    add(&mut s, None, json!({"id": "legs", "name": "legs", "type": "group", "switch": "a"}));
    for l in ["a", "b", "c"] {
        add(&mut s, Some("legs"), json!({"id": format!("legs-{l}"), "name": l, "type": "rect", "w": 10, "h": 40}));
    }
    add(&mut s, None, json!({"id": "kite", "name": "kite", "type": "rect", "x": 1400, "y": 200, "w": 60, "h": 40}));
    add(&mut s, None, json!({"id": "kite-string", "name": "kite-string", "type": "path", "d": "M0 0 L1 0", "stroke": "#222"}));
    add(&mut s, None, json!({"id": "rain", "name": "rain", "type": "group"}));
    for i in 1..=100 {
        add(&mut s, Some("rain"), json!({"id": format!("streak-{i}"), "name": format!("streak-{i}"), "type": "path", "d": format!("M{} 0 L{} 40", i * 10, i * 10 + 4), "stroke": "#99aabb"}));
    }
    s
}

/// The values of every fence whose info string is `info` (e.g. `json animate`).
fn blocks(md: &str, info: &str) -> Vec<Vec<Value>> {
    fences(md).into_iter().filter(|(_, i, _)| i == info).map(|(_, _, body)| json_values(&body).expect("json")).collect()
}

/// TOOLS.md values under `### heading`.
fn tools_md(heading: &str) -> Vec<Value> {
    fences(TOOLS_MD).into_iter().filter(|(h, i, _)| h == heading && i == "json").flat_map(|(_, _, body)| json_values(&body).expect("json")).collect()
}

fn with(mut v: Value, extra: Value) -> Value {
    for (k, x) in extra.as_object().unwrap() {
        if v.get(k).is_none() {
            v[k] = x.clone();
        }
    }
    v
}

#[test]
fn animate_tether_and_render_examples_run() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Docs", vec![shot_01(), shot("shot-02", 1920, 1080, 24, 48), shot("shot-03", 1920, 1080, 24, 48)]);

    // guide animation: every preset, ending with tether
    let topic = guide(Some("animation")).unwrap();
    let block = blocks(&topic, "json animate").into_iter().find(|b| b[0].to_string().contains("tether")).expect("tether block");
    let out = ok(&e, "animate", with(block[0].clone(), json!({"project": p})));
    assert!(out.text.contains("animated 10 items"), "{}", out.text);
    assert!(out.text.contains("- tether kite-string: d 0–239, "), "{}", out.text);
    assert!(out.text.contains("\nhint: tether keys are baked from where the ends are now"), "{}", out.text);
    assert_eq!(out.data["items"].as_array().unwrap().len(), 10, "{}", out.data);

    // TOOLS.md animate: 14 items, summarised
    let v = tools_md("animate").remove(0);
    let out = ok(&e, "animate", with(v, json!({"project": p})));
    assert!(out.text.contains("animated 14 items ("), "{}", out.text);
    assert!(out.text.contains("\ntargets: "), "{}", out.text);
    assert_eq!(out.data["items"].as_array().unwrap().len(), 14);

    // end past the shot is clamped with the scene update named; a start past it fails
    let out = ok(&e, "animate", json!({"project": p, "scene": "shot-01", "items": [
        {"preset": "fade_in", "target": "title", "start": 0, "end": 500}
    ]}));
    assert!(out.text.contains("items[0]: end 500 is past the end of the shot (frames 0–239); clamped to 239 — lengthen it with scene {\"action\":\"update\",\"id\":\"shot-01\",\"duration\":501}"), "{}", out.text);
    let (code, out) = fails(&e, "animate", json!({"project": p, "scene": "shot-02", "items": [{"preset": "spin", "target": "x", "start": 500}]}));
    assert_eq!(code, "not_found", "the target is checked first: {}", out.text);
    let (_, out) = fails(&e, "animate", json!({"project": p, "scene": "shot-01", "items": [{"preset": "spin", "target": "wheel", "start": 500}]}));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("items[0].start"));
    assert!(out.text.contains("scene {\"action\":\"update\",\"id\":\"shot-01\",\"duration\":"), "{}", out.text);
    // text for a number: the preset's hint where the schema takes any value (from/to)
    let (_, out) = fails(&e, "animate", json!({"project": p, "scene": "shot-01", "items": [{"preset": "zoom", "to": "1.3"}]}));
    assert!(out.text.contains("a plain JSON number, without quotes or units"), "{}", out.text);
    let (_, out) = fails(&e, "animate", json!({"project": p, "scene": "shot-01", "items": [{"preset": "spin", "target": "wheel", "turns": "2"}]}));
    assert!(out.text.contains("\"items[0].turns\" expects a number, got \"2\""), "{}", out.text);

    // read: TOOLS.md examples, including paging and the camera
    for v in tools_md("read") {
        let out = ok(&e, "read", with(v.clone(), json!({"project": p})));
        if v.get("target").and_then(Value::as_str) == Some("hana") && v.get("frame").is_some() {
            assert!(out.text.starts_with("scene shot-01 rev 3 · frame 12\n"), "{}", out.text);
        }
        if v.get("offset").is_some() {
            assert!(out.text.contains("of rain (listed 41–80 of 100)"), "{}", out.text);
        }
        if v.get("target").and_then(Value::as_str) == Some("camera") {
            assert!(out.text.contains("camera zoom: "), "{}", out.text);
        }
    }

    // render: sample, image:false, and the film sheet
    let mut film_runs = 0;
    for v in tools_md("render") {
        let v = with(v, json!({"project": p, "scene": "shot-01"}));
        if v.get("save").is_some() {
            continue;
        }
        let out = ok(&e, "render", v.clone());
        if v.get("sample").is_some() {
            assert!(out.images.is_empty(), "image:false returns no image");
            assert!(out.text.contains("sample 120,80 #"), "{}", out.text);
            assert_eq!(out.data["samples"].as_array().unwrap().len(), 2);
        }
        if v.get("film").is_some() {
            film_runs += 1;
            assert!(out.text.starts_with("film frames 12,96,222 · "), "{}", out.text);
            assert!(out.text.contains(" · 336f @24fps · subtitles off"), "{}", out.text);
            assert!(out.text.contains("\n- 12 (0.5s): shot-01 f12"), "{}", out.text);
            for k in ["film", "frames", "cells", "width", "height", "format", "total_frames", "fps", "subtitles"] {
                assert!(out.data.get(k).is_some(), "data.{k}: {}", out.data);
            }
        }
    }
    assert_eq!(film_runs, 1);
    // guide export tip: render {"film": true, "at": [2, 5]}
    let out = ok(&e, "render", json!({"project": p, "film": true, "at": [2, 5]}));
    assert!(out.text.starts_with("film frames 48,120 · "), "{}", out.text);
}

#[test]
fn library_place_examples_run() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Docs", vec![shot_01(), shot("shot-02", 1920, 1080, 24, 48), shot("shot-03", 1920, 1080, 24, 48)]);
    // guide tools topic: save, then place at the feet with a scale
    let topic = guide(Some("tools")).unwrap();
    let lib = blocks(&topic, "json library");
    let save = lib.iter().flatten().find(|v| v["action"] == "save").unwrap().clone();
    let out = ok(&e, "library", with(save, json!({"project": p, "scene": "shot-01"})));
    assert!(out.text.starts_with("saved item hana \"Hana\" · 2 nodes · "), "{}", out.text);
    assert!(out.text.contains("\nhint: library {\"action\":\"place\",\"item\":\"hana\",\"scene\":\"…\",\"x\":500,\"y\":900}"), "{}", out.text);
    let place = lib.iter().flatten().find(|v| v["action"] == "place").unwrap().clone();
    let out = ok(&e, "library", with(place, json!({"project": p})));
    assert!(out.text.contains("placed hana: root hana at 760,850 ×0.55 (2 nodes)"), "{}", out.text);
    assert!(!out.text.contains("renamed"), "ids were free: {}", out.text);
    assert_eq!((out.data["x"].as_f64(), out.data["y"].as_f64(), out.data["scale"].as_f64()), (Some(760.0), Some(850.0), Some(0.55)));
    for k in ["rev", "item", "root", "anchor", "roots", "created", "ids", "renamed", "bounds"] {
        assert!(out.data.get(k).is_some(), "data.{k}: {}", out.data);
    }
    // guide anime topic and the basics skill: feet at 400, 900; ids now taken
    let anime = guide(Some("anime")).unwrap();
    let place = blocks(&anime, "json library").into_iter().flatten().find(|v| v["action"] == "place").unwrap();
    let out = ok(&e, "library", with(place, json!({"project": p})));
    assert!(out.text.contains("placed hana: root hana-2 at 400,900 (2 nodes)"), "{}", out.text);
    assert!(out.text.contains("\nrenamed (ids were taken): hana→hana-2, body→body-2"), "{}", out.text);
    let basics: Vec<Value> = fences(BASICS).into_iter().filter(|(_, i, b)| i == "json" && b.contains("\"place\"")).flat_map(|(_, _, b)| json_values(&b).unwrap()).collect();
    let place = basics.into_iter().find(|v| v["action"] == "place").unwrap();
    let out = ok(&e, "library", with(place, json!({"project": p})));
    assert!(out.text.contains(" at 400,900 "), "{}", out.text);
    // character-design: feet at 760, 960
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "hana", "scene": "shot-03", "x": 760, "y": 960}));
    assert!(out.text.contains("root hana at 760,960 (2 nodes)"), "{}", out.text);

    // backgrounds skill: save the layers, place without x/y keeps their place
    let bg: Vec<Value> = fences(BACKGROUNDS).into_iter().filter(|(_, i, b)| i == "json" && b.contains("rooftop-dusk")).flat_map(|(_, _, b)| json_values(&b).unwrap()).collect();
    assert_eq!(bg.len(), 2, "save + place");
    ok(&e, "library", with(bg[0].clone(), json!({"project": p, "scene": "shot-01"})));
    let out = ok(&e, "library", with(bg[1].clone(), json!({"project": p})));
    assert!(out.text.contains("placed rooftop-dusk: root sky at 0,600 (5 nodes, other roots far, mid, stage, fg)"), "{}", out.text);

    // TOOLS.md library: list with offset, place with anchor center, place without x/y
    ok(&e, "library", json!({"project": p, "scene": "shot-01", "action": "save", "targets": ["kite"], "name": "Logo"}));
    for v in tools_md("library") {
        let action = v["action"].as_str().unwrap_or("").to_string();
        let item = v["item"].as_str().unwrap_or("").to_string();
        if action == "list" || (action == "place" && item == "logo") {
            let extra = if action == "place" { json!({"project": p, "scene": "shot-02"}) } else { json!({"project": p}) };
            let out = ok(&e, "library", with(v.clone(), extra));
            if item == "logo" {
                let b: Vec<f64> = out.data["bounds"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
                assert_eq!((b[0] + b[2] / 2.0, b[1] + b[3] / 2.0), (960.0, 540.0), "{}", out.text);
                assert_eq!(out.data["anchor"], "center");
            }
        }
    }
}

#[test]
fn draw_paint_and_edit_examples_run() {
    let (_d, e) = engine();
    let mut sheet = still("hana-sheet", 1920, 1080);
    add(&mut sheet, None, json!({"id": "ink", "name": "ink", "type": "group"}));
    let p = seed_project(&e, "Docs", vec![sheet, shot("anim", 1920, 1080, 24, 24), still("poster", 640, 360), still("card", 640, 360)]);

    // line-art skill: group face, strokes face-stroke-1 … face-stroke-5
    let face = fences(LINE_ART).into_iter().find(|(_, i, b)| i == "json" && b.contains("\"face\"")).map(|(_, _, b)| json_values(&b).unwrap().remove(0)).unwrap();
    let out = ok(&e, "draw", with(face, json!({"project": p})));
    assert_eq!(out.data["group"], "face", "{}", out.data);
    let ids: Vec<&str> = out.data["ids"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(ids, ["face-stroke-1", "face-stroke-2", "face-stroke-3", "face-stroke-4", "face-stroke-5"], "{}", out.text);
    assert!(out.text.contains("(ids face-stroke-1 … face-stroke-5)"), "{}", out.text);

    // guide tools topic: line-art group, more strokes continue the numbers
    let topic = guide(Some("tools")).unwrap();
    let ink = blocks(&topic, "json draw").into_iter().flatten().find(|v| v.get("ink").is_some()).unwrap();
    let out = ok(&e, "draw", with(ink.clone(), json!({"project": p, "scene": "hana-sheet"})));
    assert!(out.text.contains("(ids line-art-stroke-1)"), "{}", out.text);
    let more = json!({"project": p, "scene": "hana-sheet", "group": "line-art", "ink": ink["ink"]});
    let out = ok(&e, "draw", more);
    assert!(out.text.contains("(ids line-art-stroke-2)"), "{}", out.text);

    // TOOLS.md draw: ink into hana-lines, the shapes with stroke/stroke_width
    for v in tools_md("draw").into_iter().filter(|v| v.get("svg").is_none()) {
        let out = ok(&e, "draw", with(v.clone(), json!({"project": p, "scene": "hana-sheet"})));
        if v.get("group").is_some() {
            assert!(out.text.contains("into new group hana-lines (ids hana-lines-stroke-1)"), "{}", out.text);
        }
    }

    // guide paint: cel 3 keyed at frame 4 (cels 1 and 2 added first)
    ok(&e, "edit", json!({"project": p, "scene": "anim", "ops": [{"op": "create", "node": {"type": "paint", "id": "hana"}}]}));
    let stroke = json!([{"brush": "ink", "size": 5, "points": [[10, 10], [40, 30]]}]);
    for cel in [1, 2] {
        ok(&e, "paint", json!({"project": p, "scene": "anim", "layer": "hana", "cel": cel, "strokes": stroke}));
    }
    let paint = guide(Some("paint")).unwrap();
    let keyed = blocks(&paint, "json paint").into_iter().flatten().find(|v| v.get("key").is_some()).unwrap();
    let out = ok(&e, "paint", with(keyed.clone(), json!({"project": p, "scene": "anim"})));
    assert!(out.text.contains("keyed cel 3 at frame 4"), "{}", out.text);
    assert_eq!(out.data["keyed"], json!({"frame": 4, "cel": 3}));
    // the same call in TOOLS.md, run again: already shown
    let v = tools_md("paint").into_iter().find(|v| v.get("key").is_some()).unwrap();
    assert_eq!(v, keyed, "TOOLS.md and the guide show the same call");
    // order strokes, then fills (fill inside an outline just drawn)
    let out = ok(&e, "paint", json!({"project": p, "scene": "anim", "layer": "hana", "cel": 0, "order": ["strokes", "fills"],
        "strokes": [{"brush": "ink", "size": 4, "points": [[100, 100], [200, 100], [200, 200], [100, 200], [100, 100]]}],
        "fills": [{"x": 150, "y": 150, "color": "#ff0000"}],
    }));
    assert!(out.text.contains("painted 1 fill, 1 stroke"), "{}", out.text);
    let out = ok(&e, "paint", json!({"project": p, "scene": "anim", "layer": "hana", "cel": 0,
        "polygons": [{"points": [[300, 50], [400, 50], [350, 120]], "color": "#00ff00", "opacity": 0.8, "feather": 2}],
        "strokes": [{"brush": "blur", "points": [[300, 50], [400, 120]]}],
    }));
    assert!(!out.text.contains("changed nothing"), "{}", out.text);

    // guide edit: the scene op on a still makes it a shot
    let edit = guide(Some("edit")).unwrap();
    let scene_op = blocks(&edit, "json edit").into_iter().flatten().find(|v| v.to_string().contains("HANA: Now!")).unwrap();
    let out = ok(&e, "edit", with(scene_op, json!({"project": p, "scene": "poster"})));
    assert!(out.text.starts_with("rev 1 · scene: "), "{}", out.text);
    assert!(out.text.contains("duration 96"), "{}", out.text);
    assert!(out.text.contains("warning: poster is now a shot: stills have one frame; it now plays in the film"), "{}", out.text);
    assert!(out.data["scene"].as_array().is_some_and(|a| !a.is_empty()), "{}", out.data);

    // a still cannot animate: unsupported at scene, the hint makes it a shot
    let (code, out) = fails(&e, "animate", json!({"project": p, "scene": "card", "items": [{"preset": "fade_in", "target": "x"}]}));
    assert_eq!((code.as_str(), out.error.as_ref().unwrap().at.as_deref()), ("unsupported", Some("scene")));
    assert!(out.text.contains("make it a shot with a duration: scene {\"action\":\"update\",\"id\":\"card\",\"duration\":72}"), "{}", out.text);

    // guide export: scale multiplies the size; an out-of-range scale names the range
    let out = ok(&e, "export", json!({"project": p, "scene": "card", "kind": "image", "scale": 2, "background": false, "wait": 60}));
    assert!(out.text.contains("1280x720"), "{}", out.text);
    let (code, out) = fails(&e, "export", json!({"project": p, "scene": "card", "kind": "image", "scale": 20}));
    assert_eq!(code, "invalid_argument");
    assert!(out.text.contains("use scale 0.03–12.8 here"), "{}", out.text);
}

#[test]
fn list_paging_examples_run() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Docs", vec![shot("shot-01", 640, 360, 24, 24)]);
    for v in tools_md("project").into_iter().filter(|v| v["action"] == "list") {
        ok(&e, "project", v);
    }
    for v in tools_md("scene").into_iter().filter(|v| v["action"] == "list") {
        ok(&e, "scene", with(v, json!({"project": p})));
    }
}
