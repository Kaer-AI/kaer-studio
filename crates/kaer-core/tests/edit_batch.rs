//! Whole batches: atomicity, inverse round trips, outcome fields, op parsing.

mod common;

use common::*;
use kaer_core::edit::{apply_edits, parse_edits, EditOp};
use serde_json::json;

#[test]
fn later_ops_see_earlier_results() {
    let mut s = shot();
    let out = run(
        &mut s,
        json!([
            {"op": "create", "node": {"type": "group", "name": "Hero"}},
            {"op": "create", "parent": "hero", "node": {"type": "rect", "name": "torso", "w": 50, "h": 80}},
            {"op": "update", "target": "/Hero/torso", "set": {"fill": "#2d4b8e"}},
            {"op": "key", "target": "torso", "prop": "x", "frame": 0, "value": 10},
            {"op": "update", "target": "hero", "set": {"x": 100}}
        ]),
    );
    assert_eq!(out.created, vec!["hero", "torso"]);
    assert!(out.changed.is_empty(), "created ids are not reported as changed: {:?}", out.changed);
    assert_eq!(s.nodes["torso"].parent.as_deref(), Some("hero"));
    // focus = centre of the last created/changed node's frame bounds (hero → torso at
    // x 100; the default camera maps world px 1:1)
    assert_eq!(out.focus, Some([125.0, 40.0]));
}

#[test]
fn focus_is_in_frame_space() {
    let mut s = shot();
    // Pan 200, 100 px from the centre and zoom 2.
    (s.camera.x, s.camera.y, s.camera.zoom) = (1160.0, 640.0, 2.0);
    let out = run(&mut s, json!([{"op": "create", "node": {"type": "rect", "name": "box", "x": 1150, "y": 630, "w": 20, "h": 20}}]));
    assert_eq!(out.focus, Some([960.0, 540.0]), "the camera centre is the frame centre");
    let out = run(
        &mut s,
        json!([
            {"op": "create", "node": {"type": "group", "name": "far", "parallax": 0.5}},
            {"op": "create", "parent": "far", "node": {"type": "rect", "name": "hill", "x": 1150, "y": 630, "w": 20, "h": 20}}
        ]),
    );
    // Parallax 0.5: half the pan (camera centre 1060, 590) at zoom 1.5.
    assert_eq!(out.focus, Some([1110.0, 615.0]));
    // Rounded to 0.01 px: a 0.333 px dot puts its centre 0.333 frame px off the frame centre.
    let out = run(&mut s, json!([{"op": "create", "node": {"type": "rect", "name": "dot", "x": 1160, "y": 640, "w": 0.333, "h": 0.333}}]));
    assert_eq!(out.focus, Some([960.33, 540.33]));
}

#[test]
fn failing_op_rolls_back_the_whole_batch() {
    let mut s = character_scene();
    let e = fail(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "extra", "type": "rect", "w": 1, "h": 1}},
            {"op": "delete", "target": "sun"},
            {"op": "key", "target": "hana", "prop": "x", "frame": 3, "value": 1},
            {"op": "scene", "set": {"duration": 200}},
            {"op": "update", "target": "extra", "set": {"colour": "red"}}
        ]),
    );
    assert_eq!(e.at.as_deref(), Some("ops[4].set.colour"));
    assert!(e.to_line().starts_with("invalid_argument at ops[4].set.colour: "));
    assert!(s.nodes.contains_key("sun") && !s.nodes.contains_key("extra"));
}

#[test]
fn big_mixed_batch_inverts_exactly() {
    let s = character_scene();
    let out = assert_roundtrip(
        &s,
        json!([
            {"op": "create", "node": {"type": "group", "name": "fx", "children": [
                {"type": "ellipse", "name": "spark", "rx": 4, "fill": "#fff"}]}, "below": "title"},
            {"op": "update", "targets": ["sun", "head"], "set": {"opacity": 0.8, "stroke.width": 5, "meta.note": "x"}},
            {"op": "update", "target": "sky", "set": {"parallax": null}},
            {"op": "move", "target": "sun", "parent": "hana", "to": "back"},
            {"op": "group", "targets": ["head", "body"], "name": "upper"},
            {"op": "duplicate", "target": "upper", "dx": 300},
            {"op": "ungroup", "target": "mouth"},
            {"op": "key", "target": "upper", "prop": "rotate", "frame": 10, "value": 15},
            {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1}, {"frame": 40, "value": 1.3}]},
            {"op": "move_key", "target": "hana", "prop": "x", "from": 48, "to": 50},
            {"op": "unkey", "target": "hana", "prop": "rotate"},
            {"op": "align", "targets": ["title"], "to": "center"},
            {"op": "scene", "set": {"duration": 96, "shot": {"notes": "rough"}, "camera": {"zoom": 1.1}}},
            {"op": "delete", "target": "sky"}
        ]),
    );
    assert_eq!(out.created, vec!["fx", "upper", "upper-2"]);
    assert_eq!(out.deleted, vec!["mouth", "sky"]);
    assert_eq!(out.inverse.len(), out.ops.len());
    assert!(out.focus.is_some());
}

#[test]
fn outcome_lists_are_deduped_and_net() {
    let mut s = character_scene();
    let out = run(
        &mut s,
        json!([
            {"op": "update", "target": "sun", "set": {"x": 1}},
            {"op": "update", "target": "sun", "set": {"y": 1}},
            {"op": "create", "node": {"id": "tmp", "type": "rect", "w": 1, "h": 1}},
            {"op": "delete", "target": "tmp"},
            {"op": "update", "target": "body", "set": {"r": 0}},
            {"op": "delete", "target": "body"}
        ]),
    );
    assert_eq!(out.changed, vec!["sun"]);
    assert!(out.created.is_empty());
    assert_eq!(out.deleted, vec!["body"]);
}

#[test]
fn empty_batch_is_a_no_op() {
    let mut s = character_scene();
    let before = canon(&s);
    let out = apply_edits(&mut s, &[]).unwrap();
    assert!(out.ops.is_empty() && out.focus.is_none());
    assert_eq!(canon(&s), before);
}

#[test]
fn parse_errors_are_located_with_hints() {
    let e = parse_edits(&json!([{"op": "update", "target": "a", "set": {}}, {"op": "udpate", "target": "a"}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[1].op"));
    assert!(e.hint.unwrap().contains("did you mean \"update\""));
    let e = parse_edits(&json!([{"op": "move", "target": "a", "abvoe": "b"}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0].abvoe"));
    assert!(e.hint.unwrap().contains("did you mean \"above\""));
    let e = parse_edits(&json!([{"op": "key", "target": "a", "prop": "x", "frame": 0, "ease": "ease-outt"}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0].ease"));
    assert!(e.hint.unwrap().contains("did you mean \"ease-out\""));
    let e = parse_edits(&json!([{"op": "keys", "target": "a", "prop": "x", "keys": [{"frame": 0, "value": 1}, {"frame": 2, "value": 3, "ease": "bounce-outt"}]}]))
        .unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0].keys[1].ease"));
    let e = parse_edits(&json!([{"op": "keys", "target": "a", "prop": "x", "keys": [{"frame": 0, "vlaue": 1}]}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0].keys[0].vlaue"));
    let e = parse_edits(&json!([{"op": "align", "targets": ["a"], "to": "centre"}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0].to"));
    assert!(e.hint.unwrap().contains("did you mean \"center\""));
    let e = parse_edits(&json!([{"op": "create"}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0].node"));
    let e = parse_edits(&json!([{"op": "key", "target": "a", "prop": "x", "frame": -1}])).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops[0]"));
    let e = parse_edits(&json!({"op": "update"})).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ops"));
    let ops = parse_edits(&json!([{"op": "move-key", "target": "a", "prop": "x", "from": 1, "to": 2}])).unwrap();
    assert_eq!(ops[0], EditOp::MoveKey { target: "a".into(), prop: "x".into(), from: 1, to: 2 });
}

#[test]
fn ops_serialize_round_trip() {
    let list = ops(json!([
        {"op": "create", "node": {"type": "rect", "w": 1, "h": 1}, "index": -1},
        {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1, "ease": "cubic-bezier(0.2,0,0,1)"}]},
        {"op": "align", "targets": ["a"], "to": "middle", "relative": "selection"}
    ]));
    let v = serde_json::to_value(&list).unwrap();
    assert_eq!(parse_edits(&v).unwrap(), list);
}
