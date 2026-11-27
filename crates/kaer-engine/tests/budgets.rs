//! Output budgets: big scenes and long lists stay short for agents, every cut
//! names the call that shows the rest, and that call works.

mod common;

use common::*;
use kaer_core::SceneKind;
use kaer_engine::{Caller, CallerKind, Engine, Event, ToolOutput};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

const BUDGET: usize = 12 * 1024;

fn agent(e: &Engine) -> Caller {
    e.open_session("claude-code", CallerKind::Agent, None)
}

fn good(e: &Arc<Engine>, who: &Caller, tool: &str, args: Value) -> ToolOutput {
    let out = e.call_blocking(who, tool, args.clone());
    assert!(!out.is_error(), "{tool} {args} failed: {}", out.text);
    out
}

/// The `tool {…}` calls a text names, parsed.
fn calls(text: &str, tool: &str) -> Vec<Value> {
    let marker = format!("{tool} {{");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(&marker) {
        let json = &rest[i + tool.len() + 1..];
        let v: Value = serde_json::Deserializer::from_str(json).into_iter().next().expect("a call").expect("call JSON parses");
        out.push(v);
        rest = &json[1..];
    }
    out
}

/// Node ids listed in an outline (`- id (type)` lines).
fn listed(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("- "))
        .map(|l| l.split([' ', '"']).next().unwrap_or("").to_string())
        .collect()
}

fn rain_scene(e: &Arc<Engine>, who: &Caller) -> (String, ToolOutput) {
    let p = seed_project(e, "Storm", vec![shot("shot-01", 1920, 1080, 24, 48)]);
    let mut ops = vec![
        json!({"op": "create", "node": {"type": "rect", "id": "night", "w": 1920, "h": 1080, "fill": "#101820"}}),
        json!({"op": "create", "node": {"type": "group", "id": "rain"}}),
    ];
    ops.extend((1..=1200).map(|i| {
        json!({"op": "create", "parent": "rain", "node": {"type": "path", "id": format!("streak-{i}"), "d": format!("M{} 0 L{} 40", i % 1900, i % 1900 + 6), "stroke": "#9cf"}})
    }));
    ops.push(json!({"op": "create", "node": {"type": "group", "id": "splashes", "children": [
        {"type": "ellipse", "id": "splash-1", "rx": 4, "ry": 2, "fill": "#9cf"},
        {"type": "ellipse", "id": "splash-2", "rx": 4, "ry": 2, "fill": "#9cf"}
    ]}}));
    let edit = good(e, who, "edit", json!({"project": p, "scene": "shot-01", "ops": ops}));
    (p, edit)
}

#[test]
fn a_big_edit_folds_its_warnings_and_counts_its_ids() {
    let (_d, e) = engine();
    let a = agent(&e);
    let (_, out) = rain_scene(&e, &a);
    assert!(out.text.len() < 1024, "{} bytes:\n{}", out.text.len(), out.text);
    let first = out.text.lines().next().unwrap();
    assert!(first.contains("created 1,203: night, rain, streak-1 … streak-1200, splashes"), "{first}");
    let warnings: Vec<&str> = out.text.lines().skip(1).collect();
    assert_eq!(
        warnings,
        ["warning: 1,200 nodes (streak-1 … streak-1200): fill defaulted to none because a stroke was given (set \"fill\" to fill them)"],
        "{}",
        out.text
    );
    // the data keeps every id
    assert_eq!(out.data["created"].as_array().map(Vec::len), Some(1203));
}

#[test]
fn animate_folds_the_same_warning_for_many_items() {
    let (_d, e) = engine();
    let a = agent(&e);
    let p = seed_project(&e, "Fades", vec![shot("shot-01", 640, 360, 24, 48)]);
    let ops: Vec<Value> = (1..=60).map(|i| json!({"op": "create", "node": {"type": "rect", "id": format!("r-{i}"), "w": 4, "h": 4}})).collect();
    good(&e, &a, "edit", json!({"project": p, "ops": ops}));
    let items: Vec<Value> = (1..=60).map(|i| json!({"preset": "fade_in", "target": format!("r-{i}"), "start": 0, "end": 200})).collect();
    let out = good(&e, &a, "animate", json!({"project": p, "items": items}));
    let warnings: Vec<&str> = out.text.lines().filter(|l| l.starts_with("warning: ")).collect();
    assert_eq!(warnings.len(), 1, "{}", out.text);
    assert!(warnings[0].starts_with("warning: 60 entries (items[0] … items[59]): end 200 is past the end of the shot"), "{}", out.text);
    assert_eq!(out.data["warnings"].as_array().map(Vec::len), Some(1), "{}", out.data);
}

#[test]
fn a_big_scene_reads_under_budget_and_its_follow_ups_work() {
    let (_d, e) = engine();
    let a = agent(&e);
    let (p, _) = rain_scene(&e, &a);
    let out = good(&e, &a, "read", json!({"project": p, "scene": "shot-01"}));
    assert!(out.text.len() <= BUDGET, "{} bytes", out.text.len());
    assert_eq!(listed(&out.text), ["night", "rain", "splashes", "splash-1", "splash-2"], "{}", out.text);
    assert!(out.text.contains("  … 1,200 children: 1,200 path; streak-1 … streak-1200 — read {"), "{}", out.text);
    assert!(out.text.trim_end().ends_with("\nnot shown: 1,200 of 1,205 nodes — each … line names the read that lists them"), "{}", out.text);
    assert_eq!(out.data["omitted"], json!(1200));
    assert_eq!(out.data["nodes"].as_array().map(Vec::len), Some(5));

    // the named read pages the group, and its own … line pages on
    let follow = calls(&out.text, "read");
    assert_eq!(follow, [json!({"scene": "shot-01", "target": "rain", "limit": 40, "project": p})]);
    let page = good(&e, &a, "read", follow[0].clone());
    let ids = listed(&page.text);
    assert_eq!((ids.len(), ids[0].as_str(), ids[40].as_str()), (41, "rain", "streak-40"), "{}", page.text);
    assert!(page.text.contains("… 1,160 more children of rain (listed 1–40 of 1,200)"), "{}", page.text);
    let next = calls(&page.text, "read");
    assert_eq!(next[0]["offset"], json!(40));
    let page = good(&e, &a, "read", next[0].clone());
    assert_eq!(listed(&page.text)[1], "streak-41", "{}", page.text);

    // depth 1 = the top-level nodes alone
    let top = good(&e, &a, "read", json!({"project": p, "scene": "shot-01", "depth": 1}));
    assert_eq!(listed(&top.text), ["night", "rain", "splashes"], "{}", top.text);
    assert!(top.text.contains("children=1200") || top.text.contains("children=1,200"), "{}", top.text);
}

#[test]
fn a_thousand_top_level_nodes_page_to_the_end() {
    let (_d, e) = engine();
    let a = agent(&e);
    let p = seed_project(&e, "Boxes", vec![still("grid", 1920, 1080)]);
    let ops: Vec<Value> = (1..=1000)
        .map(|i| json!({"op": "create", "node": {"type": "rect", "id": format!("box-{i}"), "x": (i % 40) * 48, "y": (i / 40) * 40, "w": 40, "h": 32, "fill": "#cc8844"}}))
        .collect();
    good(&e, &a, "edit", json!({"project": p, "ops": ops}));
    let mut seen = BTreeSet::new();
    let mut args = json!({"project": p, "scene": "grid"});
    for _ in 0..100 {
        let out = good(&e, &a, "read", args.clone());
        assert!(out.text.len() <= BUDGET, "{} bytes", out.text.len());
        seen.extend(listed(&out.text));
        let next = calls(&out.text, "read");
        match next.iter().find(|c| c.get("offset").is_some() && c.get("target").is_none() && out.text.contains("more top-level nodes")) {
            Some(c) => args = c.clone(),
            None => break,
        }
    }
    assert_eq!(seen.len(), 1000);
    // full's doc holds the shown nodes only, roots included
    let full = good(&e, &a, "read", json!({"project": p, "scene": "grid", "full": true}));
    let shown = full.data["nodes"].as_array().map(Vec::len).unwrap();
    assert!(shown < 1000 && full.data["omitted"] == json!(1000 - shown), "{}", full.text);
    assert_eq!(full.data["doc"]["roots"].as_array().map(Vec::len), Some(shown));
    assert_eq!(full.data["doc"]["nodes"].as_object().map(|m| m.len()), Some(shown));
}

#[test]
fn the_camera_reads_as_a_target() {
    let (_d, e) = engine();
    let a = agent(&e);
    let p = seed_project(&e, "Cam", vec![shot("shot-01", 1920, 1080, 24, 72)]);
    good(
        &e,
        &a,
        "edit",
        json!({"project": p, "ops": [
            {"op": "create", "node": {"type": "rect", "id": "bg", "w": 1920, "h": 1080, "fill": "#222"}},
            {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 24, "value": 1, "ease": "ease-in-out"}, {"frame": 48, "value": 1.5}]}
        ]}),
    );
    let out = good(&e, &a, "read", json!({"project": p, "target": "camera", "keys": true}));
    assert!(out.text.contains("camera zoom: 24=1 ease-in-out, 48=1.5"), "{}", out.text);
    assert!(out.text.lines().nth(1).unwrap().starts_with("camera x=960 y=540 zoom=1 rotate=0"), "{}", out.text);
    assert_eq!(out.data["camera"]["zoom"].as_f64(), Some(1.0));
    let out = good(&e, &a, "read", json!({"project": p, "targets": ["bg", "camera"], "frame": 48}));
    assert!(out.text.contains("- bg (rect)") && out.text.contains("camera x=960 y=540 zoom=1.5"), "{}", out.text);
    // an unknown target still gets the did-you-mean error
    let out = e.call_blocking(&a, "read", json!({"project": p, "target": "bgg"}));
    let err = out.error.expect("error");
    assert_eq!(err.at.as_deref(), Some("target"));
    assert!(err.hint.as_deref().unwrap_or_default().contains("\"bg\""), "{:?}", err.hint);
}

fn wide_stage(e: &Arc<Engine>, who: &Caller) -> String {
    let p = seed_project(e, "Pan", vec![shot("shot-01", 1920, 1080, 24, 48)]);
    good(e, who, "edit", json!({"project": p, "ops": [{"op": "create", "node": {"type": "rect", "id": "bg", "w": 3200, "h": 1080, "fill": "#335"}}]}));
    p
}

#[test]
fn camera_moves_warn_when_the_frame_shows_past_the_artwork() {
    let (_d, e) = engine();
    let a = agent(&e);
    let p = wide_stage(&e, &a);
    let pan = |from: f64| {
        e.call_blocking(&a, "animate", json!({"project": p, "items": [{"preset": "pan", "from": [from, 540], "to": [2200, 540]}]}))
    };
    let out = pan(900.0);
    assert!(!out.is_error(), "{}", out.text);
    let warned: Vec<&str> = out.text.lines().filter(|l| l.contains("camera shows past the artwork")).collect();
    assert_eq!(warned.len(), 1, "{}", out.text);
    assert!(warned[0].contains("on the left at frame") && warned[0].contains("keep camera x ≥ 960"), "{}", out.text);
    let out = pan(1020.0);
    assert!(!out.text.contains("camera shows past"), "{}", out.text);

    // edit camera keys and settings are checked too
    let out = good(&e, &a, "edit", json!({"project": p, "ops": [{"op": "keys", "target": "camera", "prop": "x", "replace": true, "keys": [{"frame": 0, "value": 2200}, {"frame": 47, "value": 2400}]}]}));
    assert!(out.text.contains("camera shows past the artwork on the right at frames"), "{}", out.text);
    assert!(out.text.contains("keep camera x ≤ 2240"), "{}", out.text);
    let out = good(&e, &a, "edit", json!({"project": p, "ops": [{"op": "keys", "target": "camera", "prop": "x", "replace": true, "keys": [{"frame": 0, "value": 1000}, {"frame": 47, "value": 2200}]}]}));
    assert!(!out.text.contains("camera shows past"), "{}", out.text);
    let out = good(&e, &a, "edit", json!({"project": p, "ops": [{"op": "unkey", "target": "camera", "prop": "x", "frame": 0}, {"op": "unkey", "target": "camera", "prop": "x", "frame": 47}, {"op": "scene", "set": {"camera.zoom": 0.5}}]}));
    // zoomed out, the frame is taller than the artwork: top and bottom ask
    // for zoom, the left (right is still covered) for a camera x
    let lines: Vec<&str> = out.text.lines().filter(|l| l.contains("camera shows past")).collect();
    assert_eq!(lines.len(), 3, "{}", out.text);
    assert!(lines[0].contains("on the left") && lines[0].contains("keep camera x ≥ 1920"), "{}", out.text);
    assert!(lines[1..].iter().all(|l| l.contains("zoom in (camera zoom ≥ 1)")), "{}", out.text);
}

#[test]
fn a_still_given_a_duration_by_edit_becomes_a_shot() {
    let (_d, e) = engine();
    let a = agent(&e);
    let p = seed_project(&e, "Promo", vec![still("board", 640, 360), still("held", 640, 360)]);
    let mut rx = e.events().subscribe();
    let out = good(&e, &a, "edit", json!({"project": p, "scene": "board", "ops": [{"op": "scene", "set": {"duration": 24}}]}));
    assert!(out.text.contains("board is now a shot: stills have one frame; it now plays in the film"), "{}", out.text);
    let s = scene(&e, &p, "board");
    assert_eq!((s.kind, s.duration, s.rev), (SceneKind::Shot, 24, 1));
    let mut lists = 0;
    while let Ok(ev) = rx.try_recv() {
        lists += matches!(ev, Event::SceneList { .. }) as usize;
    }
    assert_eq!(lists, 1);
    let film = good(&e, &a, "film", json!({"project": p, "action": "get"}));
    assert!(film.data["shots"].as_array().unwrap().iter().any(|s| s["id"] == "board"), "{}", film.data);
    // one undo step takes it back
    good(&e, &a, "history", json!({"project": p, "scene": "board", "action": "undo"}));
    assert_eq!(scene(&e, &p, "board").kind, SceneKind::Still);

    // an explicit kind is kept
    let out = good(&e, &a, "edit", json!({"project": p, "scene": "held", "ops": [{"op": "scene", "set": {"kind": "still", "duration": 24}}]}));
    assert!(!out.text.contains("now a shot"), "{}", out.text);
    assert_eq!(scene(&e, &p, "held").kind, SceneKind::Still);
}

#[test]
fn long_lists_page_for_agents_and_stay_whole_for_the_person() {
    let (_d, e) = engine();
    let a = agent(&e);
    let scenes = (1..=60).map(|i| still(&format!("s-{i}"), 64, 64)).collect();
    let p = seed_project(&e, "Board", scenes);

    let first = good(&e, &a, "scene", json!({"project": p, "action": "list"}));
    assert_eq!(first.data["scenes"].as_array().map(Vec::len), Some(50));
    let more = first.text.lines().last().unwrap();
    assert!(more.starts_with("… 10 more (listed 1–50 of 60): scene {"), "{more}");
    let next = calls(more, "scene");
    assert_eq!(next[0]["offset"], json!(50));
    let rest = good(&e, &a, "scene", next[0].clone());
    assert_eq!(rest.data["scenes"].as_array().map(Vec::len), Some(10));
    assert!(rest.text.contains("s-60") && !rest.text.contains("s-50 "), "{}", rest.text);
    let past = good(&e, &a, "scene", json!({"project": p, "action": "list", "offset": 99}));
    assert!(past.text.contains("offset 99 is past the end (60 in all)"), "{}", past.text);
    // the person's list (the app) keeps every row
    let all = ok(&e, "scene", json!({"project": p, "action": "list"}));
    assert_eq!(all.data["scenes"].as_array().map(Vec::len), Some(60));

    // project info names the scene list call past 40 scenes
    let info = good(&e, &a, "project", json!({"id": p, "action": "info"}));
    assert!(info.text.contains("… 20 more: scene {\"action\":\"list\""), "{}", info.text);
    assert_eq!(info.data["scene_count"], json!(60));

    // projects page the same way
    for i in 0..45 {
        e.workspace().create_project(&format!("Extra {i}"), Default::default()).unwrap();
    }
    let projects = good(&e, &a, "project", json!({"action": "list"}));
    let line = projects.text.lines().last().unwrap();
    assert!(line.contains("more (listed 1–40 of 46): project {\"action\":\"list\",\"offset\":40}"), "{line}");
    let rest = good(&e, &a, "project", calls(line, "project")[0].clone());
    assert!(!rest.text.contains("more (listed"), "{}", rest.text);
}

#[test]
fn a_refused_import_stores_nothing() {
    use base64::Engine as _;
    let (dir, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 64, 64)]);
    let files = || -> BTreeSet<String> {
        fn walk(d: &std::path::Path, out: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.components().any(|c| c.as_os_str() == "assets") {
                    out.insert(path.display().to_string());
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(dir.path(), &mut out);
        out
    };
    let before = (files(), ok(&e, "library", json!({"project": p, "action": "list", "kind": "assets"})).data);
    let text = base64::engine::general_purpose::STANDARD.encode(b"just some notes, not a picture");
    let (code, out) = fails(&e, "library", json!({"project": p, "action": "import", "data": text, "mime": "text/plain", "name": "notes"}));
    assert_eq!(code, "invalid_argument", "{}", out.text);
    assert!(out.text.contains("not an image, audio or video file"), "{}", out.text);
    let after = (files(), ok(&e, "library", json!({"project": p, "action": "list", "kind": "assets"})).data);
    assert_eq!(before, after);
}

/// Runs `first`, then every `… N more` call it names, until the last page;
/// returns the texts.
fn all_pages(e: &Arc<Engine>, who: &Caller, tool: &str, first: Value) -> Vec<String> {
    let mut texts = Vec::new();
    let mut args = first;
    for _ in 0..20 {
        let out = good(e, who, tool, args.clone());
        assert!(out.text.len() < 8 * 1024, "{tool}: {} bytes", out.text.len());
        let next = out.text.lines().filter(|l| l.contains(" more (listed ")).flat_map(|l| calls(l, tool)).next();
        texts.push(out.text);
        match next {
            Some(n) => args = n,
            None => return texts,
        }
    }
    panic!("{tool} pages never end");
}

#[test]
fn library_jobs_reviews_and_checkpoints_page() {
    use base64::Engine as _;
    let (_d, e) = engine();
    let a = agent(&e);
    let p = seed_project(&e, "Lists", vec![still("pic", 32, 32)]);
    for i in 1..=45u32 {
        let img = image::RgbaImage::from_pixel(i, 1, image::Rgba([i as u8, 0, 0, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
        good(&e, &a, "library", json!({"project": p, "action": "import", "data": data, "mime": "image/png", "name": format!("tex-{i}")}));
    }
    // the agent is now in another project: a more-call names the listed one
    let other = seed_project(&e, "Elsewhere", vec![still("x", 8, 8)]);
    good(&e, &a, "project", json!({"action": "open", "id": other}));
    let pages = all_pages(&e, &a, "library", json!({"project": p, "action": "list", "kind": "assets"}));
    assert_eq!(pages.len(), 2, "{pages:?}");
    let more = format!("… 5 more (listed 1–40 of 45): library {{\"action\":\"list\",\"project\":\"{p}\",\"kind\":\"assets\",\"offset\":40}}");
    assert!(pages[0].contains(&more), "{}", pages[0]);
    let names: BTreeSet<&str> = pages.iter().flat_map(|t| t.lines()).filter_map(|l| l.rsplit_once(" \"tex-")).map(|(_, n)| n).collect();
    assert_eq!(names.len(), 45, "{pages:?}");
    // the person (the app) gets every row
    assert_eq!(ok(&e, "library", json!({"project": p, "action": "list", "kind": "assets"})).data["assets"].as_array().map(Vec::len), Some(45));

    for _ in 0..22 {
        good(&e, &a, "export", json!({"project": p, "scene": "pic", "wait": true}));
    }
    let pages = all_pages(&e, &a, "job", json!({"action": "list"}));
    assert_eq!(pages.len(), 2, "{pages:?}");
    assert!(pages[0].contains("… 2 more (listed 1–20 of 22): job {\"action\":\"list\",\"offset\":20}"), "{}", pages[0]);

    for i in 0..31 {
        good(&e, &a, "review", json!({"project": p, "action": "request", "scene": "pic", "message": format!("look {i}")}));
    }
    let pages = all_pages(&e, &a, "review", json!({"project": p, "action": "list", "status": "pending"}));
    assert_eq!(pages.len(), 2, "{pages:?}");
    assert!(pages[0].contains(&format!("… 1 more (listed 1–30 of 31): review {{\"action\":\"list\",\"project\":\"{p}\",\"status\":\"pending\",\"offset\":30}}")), "{}", pages[0]);

    for i in 0..25 {
        good(&e, &a, "history", json!({"project": p, "action": "checkpoint", "name": format!("cp {i}")}));
    }
    let first = good(&e, &a, "history", json!({"project": p, "action": "checkpoints"}));
    let next = first.data["next"].as_i64().expect("next");
    assert!(first.text.starts_with(&format!("20 checkpoints in {p} · 5 older: before {next}")), "{}", first.text);
    let rest = good(&e, &a, "history", json!({"project": p, "action": "checkpoints", "before": next}));
    assert!(rest.text.starts_with("5 checkpoints") && rest.data["next"].is_null(), "{}", rest.text);
}
