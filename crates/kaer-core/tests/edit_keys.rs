//! key, keys, unkey, move_key: validation, defaults, camera keys.

mod common;

use common::*;
use kaer_core::{Ease, ErrorCode};
use serde_json::json;

fn frames(s: &kaer_core::Scene, target: &str, prop: &str) -> Vec<(u32, serde_json::Value, Ease)> {
    s.track(target, prop).map(|t| t.keys.iter().map(|k| (k.frame, k.value.clone(), k.ease)).collect()).unwrap_or_default()
}

#[test]
fn key_defaults_to_current_value_and_keeps_keys_sorted_unique() {
    let mut s = character_scene();
    let out = run(
        &mut s,
        json!([
            {"op": "key", "target": "sun", "prop": "y", "frame": 30},
            {"op": "key", "target": "sun", "prop": "y", "frame": 10, "value": 100, "ease": "ease-in"},
            {"op": "key", "target": "sun", "prop": "y", "frame": 30, "value": 50},
            {"op": "key", "target": "sun", "prop": "y", "frame": 10, "value": 120}
        ]),
    );
    assert_eq!(frames(&s, "sun", "y"), vec![(10, json!(120), Ease::EaseIn), (30, json!(50), Ease::Linear)]);
    assert_eq!(out.changed, vec!["sun"]);
    assert_eq!(out.ops.len(), 4);
    let mut t = character_scene();
    run(&mut t, json!([{"op": "key", "target": "sun", "prop": "y", "frame": 30}]));
    assert_eq!(frames(&t, "sun", "y"), vec![(30, json!(220.0), Ease::Linear)]);
}

#[test]
fn key_validates_prop_and_value() {
    let mut s = character_scene();
    let e = fail(&mut s, json!([{"op": "key", "target": "sun", "prop": "colour", "frame": 0, "value": "red"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].prop"));
    let e = fail(&mut s, json!([{"op": "key", "target": "sun", "prop": "locked", "frame": 0, "value": true}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].prop"));
    assert!(e.message.contains("cannot be animated"));
    assert!(e.hint.unwrap().contains("opacity"));
    let e = fail(&mut s, json!([{"op": "key", "target": "sun", "prop": "fill", "frame": 0, "value": "blurple"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].value"));
    let e = fail(&mut s, json!([{"op": "key", "target": "sun", "prop": "x", "frame": 0, "value": "far"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].value"));
    let e = fail(&mut s, json!([{"op": "key", "target": "sunny", "prop": "x", "frame": 0, "value": 1}]));
    assert_eq!((e.code, e.at.as_deref()), (ErrorCode::NotFound, Some("ops[0].target")));
    let e = fail(&mut s, json!([{"op": "keys", "target": "sun", "prop": "x", "keys": [{"frame": 0, "value": 1}, {"frame": 5, "value": "x"}]}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].keys[1].value"));
    let e = fail(&mut s, json!([{"op": "keys", "target": "sun", "prop": "x", "keys": []}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].keys"));
}

#[test]
fn camera_keys() {
    let mut s = character_scene();
    let out = assert_roundtrip(
        &s,
        json!([
            {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1}, {"frame": 71, "value": 1.15, "ease": "ease-in-out"}]},
            {"op": "key", "target": "camera", "prop": "camera.y", "frame": 12}
        ]),
    );
    assert!(out.changed.is_empty());
    run(&mut s, json!([{"op": "key", "target": "camera", "prop": "rotate", "frame": 0, "value": 3}]));
    assert_eq!(frames(&s, "camera", "rotate"), vec![(0, json!(3), Ease::Linear)]);
    let e = fail(&mut s, json!([{"op": "key", "target": "camera", "prop": "zoon", "frame": 0, "value": 2}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].prop"));
    assert!(e.hint.unwrap().contains("did you mean \"zoom\""));
    let e = fail(&mut s, json!([{"op": "key", "target": "camera", "prop": "x", "frame": 0, "value": "left"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].value"));
}

#[test]
fn keys_merge_or_replace_and_keep_eases() {
    let mut s = character_scene();
    run(&mut s, json!([{"op": "keys", "target": "hana", "prop": "x", "keys": [{"frame": 24, "value": 950}, {"frame": 60, "value": 1100}, {"frame": 60, "value": 1200}]}]));
    assert_eq!(
        frames(&s, "hana", "x"),
        vec![(0, json!(200), Ease::EaseOut), (24, json!(950), Ease::Linear), (48, json!(1000), Ease::Linear), (60, json!(1200), Ease::Linear)]
    );
    run(&mut s, json!([{"op": "keys", "target": "hana", "prop": "x", "keys": [{"frame": 0, "value": 300}], "replace": true}]));
    assert_eq!(frames(&s, "hana", "x"), vec![(0, json!(300), Ease::Linear)]);
    run(&mut s, json!([{"op": "keys", "target": "hana", "prop": "x", "keys": [], "replace": true}]));
    assert!(s.track("hana", "x").is_none());
}

#[test]
fn unkey_forms() {
    let s = character_scene();
    let mut t = s.clone();
    run(&mut t, json!([{"op": "unkey", "target": "hana", "prop": "x", "frame": 24}]));
    assert_eq!(frames(&t, "hana", "x").iter().map(|k| k.0).collect::<Vec<_>>(), vec![0, 48]);
    run(&mut t, json!([{"op": "unkey", "target": "hana", "prop": "x"}]));
    assert!(t.track("hana", "x").is_none());
    run(&mut t, json!([{"op": "unkey", "target": "hana"}]));
    assert_eq!(t.tracks_of("hana").count(), 0);
    let out = run(&mut t, json!([{"op": "unkey", "target": "hana"}]));
    assert!(out.warnings[0].contains("no keys"));
    assert_roundtrip(&s, json!([{"op": "unkey", "target": "hana"}, {"op": "unkey", "target": "camera"}]));
    let mut u = s.clone();
    let e = fail(&mut u, json!([{"op": "unkey", "target": "hana", "prop": "x", "frame": 5}]));
    assert_eq!((e.code, e.at.as_deref()), (ErrorCode::NotFound, Some("ops[0].frame")));
    assert!(e.hint.unwrap().contains("0, 24, 48"));
    let e = fail(&mut u, json!([{"op": "unkey", "target": "hana", "prop": "y"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].prop"));
    assert!(e.hint.unwrap().contains("rotate"));
    let e = fail(&mut u, json!([{"op": "unkey", "target": "hana", "frame": 3}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].frame"));
}

#[test]
fn move_key_retimes() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "move_key", "target": "hana", "prop": "x", "from": 24, "to": 30}]));
    assert_eq!(frames(&t, "hana", "x").iter().map(|k| k.0).collect::<Vec<_>>(), vec![0, 30, 48]);
    assert!(out.warnings.is_empty());
    let out = run(&mut t, json!([{"op": "move_key", "target": "hana", "prop": "x", "from": 30, "to": 48}]));
    assert_eq!(frames(&t, "hana", "x"), vec![(0, json!(200), Ease::EaseOut), (48, json!(900), Ease::Linear)]);
    assert!(out.warnings[0].contains("replaced"));
    assert_roundtrip(&s, json!([{"op": "move_key", "target": "hana", "prop": "x", "from": 0, "to": 6}]));
    let mut u = s.clone();
    let e = fail(&mut u, json!([{"op": "move_key", "target": "hana", "prop": "x", "from": 1, "to": 6}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].from"));
}

#[test]
fn key_warnings_past_end_and_switch_names() {
    let mut s = character_scene();
    let out = run(
        &mut s,
        json!([
            {"op": "key", "target": "sun", "prop": "x", "frame": 80, "value": 3},
            {"op": "key", "target": "mouth", "prop": "switch", "frame": 9, "value": "wide"}
        ]),
    );
    assert!(out.warnings.iter().any(|w| w.contains("frame 80 is past the end")), "{:?}", out.warnings);
    assert!(out.warnings.iter().any(|w| w.contains("\"wide\"")), "{:?}", out.warnings);
}

#[test]
fn key_props_of_every_kind() {
    let mut s = character_scene();
    run(
        &mut s,
        json!([
            {"op": "key", "target": "head", "prop": "stroke.width", "frame": 0},
            {"op": "key", "target": "head", "prop": "fill", "frame": 12, "value": "#ff0000"},
            {"op": "key", "target": "closed", "prop": "d", "frame": 12, "value": "M0 0 Q10 8 20 0"},
            {"op": "key", "target": "hana", "prop": "scale", "frame": 0, "value": 1.2},
            {"op": "key", "target": "hana", "prop": "pivot", "frame": 0},
            {"op": "key", "target": "title", "prop": "parallax", "frame": 0},
            {"op": "key", "target": "title", "prop": "visible", "frame": 40, "value": false}
        ]),
    );
    assert_eq!(frames(&s, "head", "stroke.width")[0].1, json!(3.0));
    assert_eq!(frames(&s, "hana", "pivot")[0].1, serde_json::to_value(s.nodes["hana"].pivot.unwrap()).unwrap());
    assert_eq!(frames(&s, "title", "parallax")[0].1, json!(0.0));
}

#[test]
fn text_reveal_is_set_cleared_keyed_and_checked() {
    let s = character_scene();
    let mut t = s.clone();
    let out = assert_roundtrip(&t, json!([{"op": "update", "target": "title", "set": {"reveal": 4}}]));
    assert_eq!(out.changed, vec!["title"]);
    run(&mut t, json!([{"op": "update", "target": "title", "set": {"reveal": 4}}]));
    assert_eq!(kaer_core::props::get(&t.nodes["title"], "reveal"), Some(json!(4.0)));
    assert_roundtrip(&t, json!([{"op": "update", "target": "title", "set": {"reveal": null}}]));
    run(&mut t, json!([{"op": "update", "target": "title", "set": {"reveal": null}}]));
    assert_eq!(canon(&t), canon(&s), "null clears reveal; the node JSON is as before");
    let e = fail(&mut t, json!([{"op": "update", "target": "title", "set": {"reveal": "four"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.reveal"), "{}", e.to_line());
    let e = fail(&mut t, json!([{"op": "update", "target": "sun", "set": {"reveal": 2}}]));
    assert!(e.message.contains("does not apply"), "{}", e.to_line());
    // created with reveal null = unset; keyed without a value = every character shown
    run(&mut t, json!([{"op": "create", "node": {"id": "cap", "type": "text", "text": "Hi\nyou", "reveal": null}}]));
    assert!(serde_json::to_value(&t.nodes["cap"]).unwrap().get("reveal").is_none());
    run(&mut t, json!([{"op": "key", "target": "cap", "prop": "reveal", "frame": 10}, {"op": "key", "target": "cap", "prop": "reveal", "frame": 0, "value": 0}]));
    assert_eq!(frames(&t, "cap", "reveal"), vec![(0, json!(0), Ease::Linear), (10, json!(5), Ease::Linear)]);
    let mid = kaer_core::anim::evaluate(&t, 5.0);
    assert_eq!(kaer_core::props::get(&mid.nodes["cap"], "reveal"), Some(json!(2.5)));
}
