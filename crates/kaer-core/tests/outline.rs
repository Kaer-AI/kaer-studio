//! Outline snapshots for a realistic character shot.

mod common;

use common::*;
use kaer_core::outline::{outline, OutlineOptions};
use serde_json::json;
use std::collections::HashMap;

fn opts() -> OutlineOptions {
    OutlineOptions::default()
}

#[test]
fn character_scene_outline() {
    let s = character_scene();
    let expected = "\
scene shot-01 \"Rooftop\" shot 1920×1080 @24fps 72f (3.0s) rev 0 bg #101820 cam 960,540 ×1
shot number=1 action=\"Hana runs to the edge\" dialogue=\"HANA: Wait for me!\"
- sky (rect) w=1920 h=1080 fill=linear-gradient parallax=0.1
- sun (ellipse) x=1500 y=220 rx=90 ry=90 fill=#ffd27a blur=2
- hana \"Hana\" (group) x=820 y=300 pivot=180,319.25 anim: x(3) rotate(2)
  - head (ellipse) x=180 y=120 rx=90 ry=100 fill=#f2c9a0 stroke=#3a1f1f/3
  - mouth (group) x=160 y=170 switch=closed of closed|half|open pivot=10,0 anim: switch(2)
    - closed (path) d=\"M0 0 Q10 3 20 0\" fill=none stroke=#3a1f1f/3
    - half (ellipse) x=10 rx=8 ry=4 fill=#7a2630
    - open (ellipse) x=10 rx=9 ry=7 fill=#7a2630
  - body (rect) x=100 y=220 w=160 h=400 r=40 fill=#2d4b8e
- title (text) x=960 y=900 \"Wait for me!\" size=64 font=Inter align=middle fill=#ffffff parallax=0
camera anim: x(2)
";
    assert_eq!(outline(&s, &opts(), None), expected);
}

#[test]
fn keys_listing_and_camera_keys() {
    let s = character_scene();
    let text = outline(&s, &OutlineOptions { keys: true, ..opts() }, None);
    let expected_part = "\
- hana \"Hana\" (group) x=820 y=300 pivot=180,319.25
    x: 0=200 ease-out, 24=900, 48=1000
    rotate: 0=-5, 24=0
  - head (ellipse) x=180 y=120 rx=90 ry=100 fill=#f2c9a0 stroke=#3a1f1f/3
  - mouth (group) x=160 y=170 switch=closed of closed|half|open pivot=10,0
      switch: 0=closed hold, 6=open
";
    assert!(text.contains(expected_part), "{text}");
    assert!(text.ends_with("camera x: 0=960, 71=1200 ease-in-out\n"), "{text}");
    assert!(!text.contains("anim:"));
}

#[test]
fn bounds_depth_and_root() {
    let s = character_scene();
    let mut bounds = HashMap::new();
    bounds.insert("sky".to_string(), [0.0, 0.0, 1920.0, 1080.0]);
    bounds.insert("hana".to_string(), [780.04, 280.0, 360.0, 760.56]);
    let text = outline(&s, &OutlineOptions { depth: Some(0), ..opts() }, Some(&bounds));
    assert!(text.contains("- sky (rect) w=1920 h=1080 fill=linear-gradient parallax=0.1 [0,0 1920×1080]\n"), "{text}");
    assert!(text.contains("- hana \"Hana\" (group) x=820 y=300 pivot=180,319.25 children=3 [780,280 360×760.6] anim: x(3) rotate(2)\n"), "{text}");
    assert!(!text.contains("  - head"));
    let sub = outline(&s, &OutlineOptions { root: Some("mouth".into()), ..opts() }, None);
    let lines: Vec<&str> = sub.lines().collect();
    assert!(lines[0].starts_with("scene shot-01"));
    assert_eq!(lines[2], "- mouth (group) x=160 y=170 switch=closed of closed|half|open pivot=10,0 anim: switch(2)");
    assert_eq!(lines[3], "  - closed (path) d=\"M0 0 Q10 3 20 0\" fill=none stroke=#3a1f1f/3");
    assert!(!sub.contains("camera anim"));
    let none = outline(&s, &OutlineOptions { root: Some("nobody".into()), ..opts() }, None);
    assert!(none.ends_with("(no node \"nobody\")\n"));
}

#[test]
fn full_props() {
    let s = character_scene();
    let text = outline(&s, &OutlineOptions { full: true, ..opts() }, None);
    assert!(text.contains("- sun \"sun\" (ellipse) rx=90 ry=90 x=1500 y=220 fill=#ffd27a blur=2\n"), "{text}");
    assert!(text.contains("- title \"title\" (text) text=\"Wait for me!\" size=64 align=middle x=960 y=900 parallax=0 fill=#ffffff\n"), "{text}");
    assert!(text.contains("- head \"head\" (ellipse) rx=90 ry=100 x=180 y=120 fill=#f2c9a0 stroke.color=#3a1f1f stroke.width=3\n"), "{text}");
    // the default view hides a name equal to the id; full shows every name
    assert!(text.contains("- hana \"Hana\" (group)"), "{text}");
    assert!(outline(&s, &opts(), None).contains("- sun (ellipse)"));
    assert!(text.contains("fill={\"type\":\"linear\""), "{text}");
}

#[test]
fn flags_names_and_truncation() {
    let mut s = shot();
    s.kind = kaer_core::SceneKind::Still;
    s.background = None;
    let long_d = format!("M0 0 {}", "L10 10 ".repeat(20));
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "mouth-2", "name": "mouth \"big\"", "type": "rect", "w": 4, "h": 2, "visible": false, "locked": true,
                "rotate": 15, "scale_x": 2, "scale_y": 0.5, "opacity": 0.25, "blend": "multiply"}},
            {"op": "create", "node": {"id": "line", "type": "path", "d": long_d, "fill_rule": "evenodd", "fill": "#000"}},
            {"op": "create", "node": {"id": "ink", "type": "paint", "w": 64, "h": 32}},
            {"op": "create", "node": {"id": "ref", "type": "image", "asset": "0123456789abcdef0123456789abcdef", "w": 800, "h": 600}},
            {"op": "create", "node": {"id": "cap", "type": "text", "text": "line one\nline two", "font": "\"Noto Sans\", sans-serif", "weight": 700}}
        ]),
    );
    let text = outline(&s, &opts(), None);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "scene shot-01 \"Rooftop\" still 1920×1080 rev 0 bg none");
    assert_eq!(lines[1], "- mouth-2 \"mouth \\\"big\\\"\" (rect) w=4 h=2 rotate=15 scale=2,0.5 opacity=0.25 blend=multiply fill=#000000 hidden locked");
    let d_preview: String = long_d.chars().take(40).collect();
    assert_eq!(lines[2], format!("- line (path) d=\"{d_preview}…\"({} chars) fill_rule=evenodd fill=#000", long_d.chars().count()));
    assert_eq!(lines[3], "- ink (paint) w=64 h=32 cel=0/1");
    assert_eq!(lines[4], "- ref (image) asset=01234567… w=800 h=600");
    assert_eq!(lines[5], "- cap (text) \"line one\\nline two\" size=48 font=\"Noto Sans\" weight=700 fill=#000000");
    assert_eq!(lines.len(), 6);
}

#[test]
fn outline_is_stable_after_undo() {
    let s = character_scene();
    let before = outline(&s, &OutlineOptions { keys: true, ..opts() }, None);
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "unkey", "target": "hana", "prop": "x"}, {"op": "delete", "target": "mouth"}]));
    kaer_core::ops::apply_all(&mut t, &out.inverse).unwrap();
    assert_eq!(outline(&t, &OutlineOptions { keys: true, ..opts() }, None), before);
}

/// The stress scene: a background, a group of `streaks` animated paths and a
/// group of 300 ellipses (1,503 nodes for 1,200 streaks).
fn rain(streaks: usize) -> kaer_core::Scene {
    let mut s = shot();
    let paths: Vec<serde_json::Value> = (1..=streaks)
        .map(|i| json!({"type": "path", "id": format!("streak-{i}"), "name": format!("streak {i}"), "d": format!("M{} -900 l -8 50", i % 1900), "stroke": {"color": "#9fb4d8", "width": 1.5}}))
        .collect();
    let splashes: Vec<serde_json::Value> = (1..=300).map(|i| json!({"type": "ellipse", "id": format!("splash-{i}"), "x": i * 6, "y": 1070, "rx": 6, "ry": 2, "fill": "#9fb4d8"})).collect();
    let mut ops = vec![
        json!({"op": "create", "node": {"id": "night", "type": "rect", "w": 1920, "h": 1080, "fill": "#0b1020"}}),
        json!({"op": "create", "node": {"id": "rain", "type": "group", "children": paths}}),
        json!({"op": "create", "node": {"id": "splashes", "type": "group", "children": splashes}}),
    ];
    for i in 1..=streaks {
        ops.push(json!({"op": "keys", "target": format!("streak-{i}"), "prop": "y", "keys": [{"frame": 0, "value": 0}, {"frame": 47, "value": 1300}]}));
    }
    run(&mut s, serde_json::Value::Array(ops));
    s
}

fn budgeted() -> OutlineOptions {
    OutlineOptions { budget: Some(kaer_core::outline::DEFAULT_BUDGET), ..opts() }
}

#[test]
fn big_groups_get_one_summary_line() {
    let s = rain(1200);
    let v = kaer_core::outline::outline_view(&s, &budgeted(), None);
    assert!(v.text.len() < 2_000, "{} bytes:\n{}", v.text.len(), v.text);
    let lines: Vec<&str> = v.text.lines().collect();
    assert_eq!(lines[1], "- night (rect) w=1920 h=1080 fill=#0b1020");
    assert!(lines[2].starts_with("- rain (group)"), "{}", lines[2]);
    assert_eq!(
        lines[3],
        "  … 1,200 children: 1,200 path, 1,200 animated; streak-1 … streak-1200 — read {\"scene\":\"shot-01\",\"target\":\"rain\",\"limit\":40}"
    );
    assert!(lines[4].starts_with("- splashes (group)"), "{}", lines[4]);
    assert!(lines[5].starts_with("  … 300 children: 300 ellipse; splash-1 … splash-300 — read {"), "{}", lines[5]);
    assert_eq!(*lines.last().unwrap(), "not shown: 1,500 of 1,503 nodes — each … line names the read that lists them");
    assert_eq!(v.shown, ["night", "rain", "splashes"]);
    assert_eq!(v.omitted, 1500);
    // without a budget (the assistant's context) every node is listed, as before
    assert_eq!(outline(&s, &opts(), None).lines().count(), 1 + 1503);
}

#[test]
fn a_target_pages_its_children() {
    let s = rain(1200);
    let page = |offset: usize, limit: Option<usize>| {
        let o = OutlineOptions { targets: vec!["rain".into()], offset, limit, short_header: true, call_args: "\"keys\":true".into(), ..budgeted() };
        kaer_core::outline::outline_view(&s, &o, None)
    };
    let v = page(40, Some(40));
    let lines: Vec<&str> = v.text.lines().collect();
    assert_eq!(lines[0], "scene shot-01 rev 0");
    assert!(lines[1].starts_with("- rain (group)"), "{}", lines[1]);
    assert!(lines[2].starts_with("  - streak-41 \"streak 41\" (path)"), "{}", lines[2]);
    assert!(lines[41].starts_with("  - streak-80 "), "{}", lines[41]);
    assert_eq!(
        lines[42],
        "  … 1,120 more children of rain (listed 41–80 of 1,200): 1,120 path, 1,120 animated; streak-81 … streak-1200 — read {\"scene\":\"shot-01\",\"target\":\"rain\",\"offset\":80,\"limit\":40,\"keys\":true}"
    );
    assert!(lines[43].starts_with("not shown: 1,160 of 1,201 nodes"), "{}", lines[43]);
    assert_eq!(lines.len(), 44);
    assert_eq!(v.shown.len(), 41);
    // no offset/limit: the first 40, the same follow-up shape
    let first = page(0, None);
    assert!(first.text.contains("  - streak-40 ") && !first.text.contains("  - streak-41 "), "{}", first.text);
    assert!(first.text.contains("— read {\"scene\":\"shot-01\",\"target\":\"rain\",\"offset\":40,\"limit\":40,\"keys\":true}"), "{}", first.text);
    // the last page says what came before it
    let last = page(1160, Some(40));
    assert!(last.text.contains("  - streak-1200 "), "{}", last.text);
    assert!(last.text.contains("… listed 1,161–1,200 of 1,200 children of rain; earlier: read {"), "{}", last.text);
}

#[test]
fn the_budget_cuts_long_top_level_lists() {
    let mut s = shot();
    let rects: Vec<serde_json::Value> = (0..1000).map(|i| json!({"op": "create", "node": {"id": format!("tile-{i}"), "type": "rect", "x": i, "w": 10, "h": 10}})).collect();
    run(&mut s, serde_json::Value::Array(rects));
    let v = kaer_core::outline::outline_view(&s, &budgeted(), None);
    assert!(v.text.len() <= kaer_core::outline::DEFAULT_BUDGET + 600, "{} bytes", v.text.len());
    let shown = v.shown.len();
    assert!(shown > 100 && shown < 1000, "{shown}");
    let more = v.text.lines().rev().nth(1).unwrap();
    assert!(more.starts_with(&format!("… {} more top-level nodes (listed 1–{shown} of 1,000): ", 1000 - shown)), "{more}");
    assert!(more.ends_with(&format!("— read {{\"scene\":\"shot-01\",\"offset\":{shown},\"limit\":40}}")), "{more}");
    // following it lists the next 40
    let next = OutlineOptions { offset: shown, limit: Some(40), ..budgeted() };
    let v2 = kaer_core::outline::outline_view(&s, &next, None);
    assert_eq!(v2.shown.first().map(String::as_str), Some(format!("tile-{shown}").as_str()));
    assert_eq!(v2.shown.len(), 40);
}

#[test]
fn small_scenes_read_the_same_with_a_budget() {
    let s = character_scene();
    for o in [opts(), OutlineOptions { keys: true, ..opts() }, OutlineOptions { full: true, ..opts() }, OutlineOptions { depth: Some(0), ..opts() }] {
        let with = OutlineOptions { budget: Some(kaer_core::outline::DEFAULT_BUDGET), ..o.clone() };
        let v = kaer_core::outline::outline_view(&s, &with, None);
        assert_eq!(v.text, outline(&s, &o, None));
        assert_eq!(v.omitted, 0);
    }
}

#[test]
fn camera_target_and_long_key_lists() {
    let s = character_scene();
    let o = OutlineOptions { targets: vec!["camera".into()], keys: true, short_header: true, ..opts() };
    assert_eq!(outline(&s, &o, None), "scene shot-01 rev 0\ncamera x=960 y=540 zoom=1 rotate=0\ncamera x: 0=960, 71=1200 ease-in-out\n");
    let o = OutlineOptions { targets: vec!["camera".into(), "sun".into()], short_header: true, ..opts() };
    assert_eq!(outline(&s, &o, None), "scene shot-01 rev 0\ncamera x=960 y=540 zoom=1 rotate=0 anim: x(2)\n- sun (ellipse) x=1500 y=220 rx=90 ry=90 fill=#ffd27a blur=2\n");
    let mut t = shot();
    let keys: Vec<serde_json::Value> = (0..100).map(|f| json!({"frame": f, "value": f})).collect();
    run(&mut t, json!([{"op": "create", "node": {"id": "dot", "type": "rect", "w": 1, "h": 1}}, {"op": "keys", "target": "dot", "prop": "x", "keys": keys}]));
    let text = outline(&t, &OutlineOptions { keys: true, ..opts() }, None);
    assert!(text.contains(", 59=59, +40 more (frames 60–99)\n"), "{text}");
}
