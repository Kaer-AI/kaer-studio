//! Edge cases: switch-group warnings after structural edits, exact undo, transient
//! nodes, typed (unparsed) ops and the animated-camera align note.

mod common;

use common::*;
use kaer_core::anim;
use kaer_core::edit::{apply_edits, EditOp};
use kaer_core::ops;
use serde_json::{json, Map, Value};

fn has(warnings: &[String], needle: &str) -> bool {
    warnings.iter().any(|w| w.contains(needle))
}

#[test]
fn switch_warnings_follow_structure_changes() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "update", "target": "closed", "set": {"name": "shut"}}]));
    assert!(has(&out.warnings, "switch \"closed\" matches no child"), "{:?}", out.warnings);

    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "move", "target": "closed", "parent": "hana"}]));
    assert!(has(&out.warnings, "mouth: switch \"closed\""), "{:?}", out.warnings);

    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "move", "target": "open", "to": "back"}]));
    assert!(out.warnings.is_empty(), "reordering inside the switch group is fine: {:?}", out.warnings);

    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "group", "targets": ["closed"], "name": "lips"}]));
    assert!(has(&out.warnings, "mouth: switch \"closed\""), "{:?}", out.warnings);
    let out = run(&mut t, json!([{"op": "update", "target": "mouth", "set": {"switch": "lips"}}]));
    assert!(!has(&out.warnings, "matches no child"), "{:?}", out.warnings);
    let out = run(&mut t, json!([{"op": "ungroup", "target": "lips"}]));
    assert!(has(&out.warnings, "mouth: switch \"lips\""), "{:?}", out.warnings);
}

#[test]
fn align_notes_an_animated_camera_only_for_frame_alignment() {
    let mut s = character_scene();
    let out = run(&mut s, json!([{"op": "align", "targets": ["sun"], "to": "center"}]));
    assert!(has(&out.warnings, "camera is animated"), "{:?}", out.warnings);
    let out = run(&mut s, json!([{"op": "align", "targets": ["sun"], "to": "top", "relative": "title"}]));
    assert!(!has(&out.warnings, "camera is animated"), "{:?}", out.warnings);
}

#[test]
fn undo_is_exact_when_no_track_is_removed() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(
        &mut t,
        json!([
            {"op": "create", "parent": "hana", "node": {"type": "group", "name": "hair", "children": [
                {"type": "path", "name": "bang", "d": "M0 0 C 10 20 30 20 40 0", "fill": "#222"}]}, "below": "head"},
            {"op": "update", "targets": ["sun", "body"], "set": {"opacity": 0.5, "shadow.dy": 6, "meta.pass": 2}},
            {"op": "move", "target": "sun", "to": "back"},
            {"op": "group", "targets": ["head", "body"], "name": "torso"},
            {"op": "duplicate", "target": "torso", "dx": 50},
            {"op": "keys", "target": "torso-2", "prop": "y", "keys": [{"frame": 0, "value": 0}, {"frame": 12, "value": -20, "ease": "back-out"}]},
            {"op": "key", "target": "camera", "prop": "zoom", "frame": 30, "value": 1.2},
            {"op": "move_key", "target": "hana", "prop": "x", "from": 24, "to": 20},
            {"op": "scene", "set": {"shot.camera": "slow push in", "fps": 12}}
        ]),
    );
    let mut undone = t.clone();
    ops::apply_all(&mut undone, &out.inverse).unwrap();
    assert_eq!(undone, s, "scene equality, tracks in their original order");
    assert_eq!(serde_json::to_value(&undone).unwrap(), serde_json::to_value(&s).unwrap());
}

#[test]
fn undo_of_track_removal_is_equivalent_frame_by_frame() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "unkey", "target": "hana", "prop": "x"}, {"op": "delete", "target": "mouth"}]));
    let mut undone = t.clone();
    ops::apply_all(&mut undone, &out.inverse).unwrap();
    assert_eq!(canon(&undone), canon(&s));
    for f in [0.0, 3.0, 6.5, 24.0, 71.0] {
        assert_eq!(anim::evaluate(&undone, f).nodes, anim::evaluate(&s, f).nodes, "frame {f}");
    }
}

#[test]
fn delete_and_recreate_the_same_id_round_trips() {
    let mut s = shot();
    run(&mut s, json!([{"op": "create", "node": {"id": "a", "type": "rect", "w": 10, "h": 10}}, {"op": "key", "target": "a", "prop": "x", "frame": 0, "value": 5}]));
    let out = assert_roundtrip(
        &s,
        json!([{"op": "delete", "target": "a"}, {"op": "create", "node": {"id": "a", "type": "ellipse", "rx": 3}}]),
    );
    assert_eq!(out.deleted, Vec::<String>::new(), "a still exists after the batch");
    assert_eq!(out.created, vec!["a"]);
    let mut t = s.clone();
    run(&mut t, json!([{"op": "delete", "target": "a"}, {"op": "create", "node": {"id": "a", "type": "ellipse", "rx": 3}}]));
    assert_eq!(t.nodes["a"].type_name(), "ellipse");
    assert!(t.track("a", "x").is_none(), "the old node's keys went with it");
}

#[test]
fn transient_nodes_leave_no_trace() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(
        &mut t,
        json!([
            {"op": "create", "parent": "hana", "node": {"id": "tmp", "type": "rect", "w": 4, "h": 4}},
            {"op": "update", "target": "tmp", "set": {"fill": "#f00"}},
            {"op": "keys", "target": "tmp", "prop": "opacity", "keys": [{"frame": 0, "value": 0}, {"frame": 4, "value": 1}]},
            {"op": "delete", "target": "tmp"}
        ]),
    );
    assert!(out.created.is_empty() && out.changed.is_empty() && out.deleted.is_empty(), "{out:?}");
    assert_eq!(canon(&t), canon(&s));
    assert_eq!(out.ops.len(), out.inverse.len());
}

#[test]
fn typed_ops_work_without_parsing() {
    let mut s = character_scene();
    let mut set = Map::new();
    set.insert("rotate".into(), json!(12));
    let typed = vec![
        EditOp::Update { target: Some("sun".into()), targets: vec![], set },
        EditOp::Key { target: "sun".into(), prop: "rotate".into(), frame: 10, value: None, ease: Some(kaer_core::Ease::EaseIn) },
    ];
    let out = apply_edits(&mut s, &typed).unwrap();
    assert_eq!(out.changed, vec!["sun"]);
    assert_eq!(s.track("sun", "rotate").unwrap().keys[0].value, json!(12.0));
    // plain serde also reads agent JSON (without the located parse errors)
    let via_serde: Vec<EditOp> =
        serde_json::from_value(json!([{"op": "move_key", "target": "sun", "prop": "rotate", "from": 10, "to": 11}])).unwrap();
    apply_edits(&mut s, &via_serde).unwrap();
    assert_eq!(s.track("sun", "rotate").unwrap().keys[0].frame, 11);
}

#[test]
fn errors_in_later_targets_and_nested_children_are_located() {
    let mut s = character_scene();
    let e = fail(&mut s, json!([{"op": "update", "targets": ["sun", "body"], "set": {"rx": 3}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.rx"), "rx applies to the sun but not the body rect");
    let e = fail(
        &mut s,
        json!([{"op": "create", "node": {"type": "group", "children": [
            {"type": "group", "children": [{"type": "ellipse", "rx": 1, "fill": {"type": "linear", "stops": [[0, "nope"]]}}]}]}}]),
    );
    assert_eq!(e.at.as_deref(), Some("ops[0].node.children[0].children[0].fill"));
    let e = fail(&mut s, json!([{"op": "duplicate", "target": "sun", "id": "hana"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].id"));
    assert!(e.hint.unwrap().contains("hana-2"));
    let e = fail(&mut s, json!([{"op": "group", "targets": ["sun"], "id": "bad id"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].id"));
    let e = fail(&mut s, json!([{"op": "scene", "set": {"camera": 3}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.camera"));
    let e = fail(&mut s, json!([{"op": "scene", "set": {"rev": 3}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.rev"));
}

#[test]
fn duplicate_into_another_parent_goes_on_top_and_keeps_switch_names() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "duplicate", "target": "mouth", "parent": "/", "dx": 10}]));
    assert_eq!(out.created, vec!["mouth-2"]);
    assert_eq!(t.roots.last().map(String::as_str), Some("mouth-2"));
    let names: Vec<&str> = t.nodes["mouth-2"].children.iter().map(|c| t.nodes[c].name.as_str()).collect();
    assert_eq!(names, vec!["closed", "half", "open"]);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let keys: Vec<Value> = t.track("mouth-2", "switch").unwrap().keys.iter().map(|k| k.value.clone()).collect();
    assert_eq!(keys, vec![json!("closed"), json!("open")]);
}
