//! update, delete, move, group, ungroup, duplicate, align and scene ops.

mod common;

use common::*;
use kaer_core::edit::clone_subtree;
use kaer_core::{ErrorCode, Paint, ShotStatus};
use serde_json::json;

fn row() -> kaer_core::Scene {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "a", "type": "rect", "x": 0, "w": 10, "h": 10}},
            {"op": "create", "node": {"id": "b", "type": "rect", "x": 20, "w": 10, "h": 10}},
            {"op": "create", "node": {"id": "c", "type": "rect", "x": 40, "w": 10, "h": 10}},
            {"op": "create", "node": {"id": "d", "type": "rect", "x": 60, "w": 10, "h": 10}}
        ]),
    );
    s
}

#[test]
fn update_targets_scale_dotted_and_meta() {
    let mut s = row();
    let out = assert_roundtrip(
        &s,
        json!([
            {"op": "update", "target": "a", "set": {"fill": "#ffcf70", "scale": 2, "stroke.width": 6, "meta.role": "hero"}},
            {"op": "update", "targets": ["b", "c", "b"], "set": {"opacity": 0.5, "shadow.blur": 3}}
        ]),
    );
    assert_eq!(out.changed, vec!["a", "b", "c"]);
    run(&mut s, json!([{"op": "update", "target": "a", "set": {"fill": "#ffcf70", "scale": 2, "stroke.width": 6, "meta.role": "hero"}}]));
    let a = &s.nodes["a"];
    assert_eq!(a.fill, Some(Paint::Color("#ffcf70".into())));
    assert_eq!((a.scale_x, a.scale_y), (2.0, 2.0));
    assert_eq!(a.stroke.as_ref().unwrap().width, 6.0);
    assert_eq!(a.meta["role"], "hero");
    run(&mut s, json!([{"op": "update", "target": "a", "set": {"meta.role": null, "meta.tag": 1}}]));
    assert!(s.nodes["a"].meta.get("role").is_none());
    assert_eq!(s.nodes["a"].meta["tag"], 1);
}

#[test]
fn update_errors_name_the_field() {
    let mut s = row();
    let e = fail(&mut s, json!([{"op": "update", "target": "a", "set": {"x": 1}}, {"op": "update", "target": "a", "set": {"colour": "red"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[1].set.colour"));
    let e = fail(&mut s, json!([{"op": "update", "target": "a", "set": {"wdth": 4}}]));
    assert!(e.hint.unwrap().contains("did you mean \"w\""));
    let e = fail(&mut s, json!([{"op": "update", "target": "a", "set": {"fill": "blurple"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.fill"));
    let e = fail(&mut s, json!([{"op": "update", "targets": ["a", "bb"], "set": {"x": 1}}]));
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.at.as_deref(), Some("ops[0].targets[1]"));
    assert!(e.hint.unwrap().contains("did you mean"));
    let e = fail(&mut s, json!([{"op": "update", "target": "a", "set": {"parent": "b"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.parent"));
    let e = fail(&mut s, json!([{"op": "update", "target": "a", "set": {}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set"));
}

#[test]
fn update_warns_about_animated_props_and_bad_switch() {
    let mut s = character_scene();
    let out = run(&mut s, json!([{"op": "update", "target": "hana", "set": {"x": 5}}, {"op": "update", "target": "mouth", "set": {"switch": "wide"}}]));
    assert!(out.warnings.iter().any(|w| w.contains("hana.x is animated")), "{:?}", out.warnings);
    assert!(out.warnings.iter().any(|w| w.contains("switch \"wide\"")), "{:?}", out.warnings);
}

#[test]
fn delete_removes_subtree_and_its_tracks() {
    let s = character_scene();
    let out = assert_roundtrip(&s, json!([{"op": "delete", "targets": ["hana", "mouth"]}]));
    assert_eq!(out.deleted, vec!["hana"]);
    let mut s2 = s.clone();
    run(&mut s2, json!([{"op": "delete", "target": "/Hana"}]));
    assert!(!s2.nodes.contains_key("mouth") && !s2.nodes.contains_key("open"));
    assert!(s2.tracks.iter().all(|t| t.target == "camera"), "{:?}", s2.tracks);
    let mut s3 = s.clone();
    let e = fail(&mut s3, json!([{"op": "delete", "target": "sunn"}]));
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.at.as_deref(), Some("ops[0].target"));
    assert!(e.hint.unwrap().contains("\"sun\""));
}

#[test]
fn move_variants() {
    let s = row();
    let mut t = s.clone();
    run(&mut t, json!([{"op": "move", "target": "a", "above": "c"}]));
    assert_eq!(t.roots, vec!["b", "c", "a", "d"]);
    run(&mut t, json!([{"op": "move", "target": "d", "below": "b"}]));
    assert_eq!(t.roots, vec!["d", "b", "c", "a"]);
    run(&mut t, json!([{"op": "move", "target": "d", "to": "front"}]));
    assert_eq!(t.roots, vec!["b", "c", "a", "d"]);
    run(&mut t, json!([{"op": "move", "target": "d", "to": "back"}]));
    assert_eq!(t.roots, vec!["d", "b", "c", "a"]);
    run(&mut t, json!([{"op": "move", "target": "b", "to": "forward"}]));
    assert_eq!(t.roots, vec!["d", "c", "b", "a"]);
    run(&mut t, json!([{"op": "move", "target": "b", "to": "backward"}]));
    assert_eq!(t.roots, vec!["d", "b", "c", "a"]);
    run(&mut t, json!([{"op": "move", "target": "a", "index": 0}]));
    assert_eq!(t.roots, vec!["a", "d", "b", "c"]);
    let out = run(&mut t, json!([{"op": "move", "target": "a", "to": "back"}]));
    assert!(out.ops.is_empty(), "no-op move should emit nothing");

    assert_roundtrip(&s, json!([{"op": "move", "target": "a", "above": "c"}, {"op": "move", "target": "d", "to": "back"}]));
    let mut g = s.clone();
    run(&mut g, json!([{"op": "create", "node": {"id": "grp", "type": "group"}}, {"op": "move", "target": "b", "parent": "grp"},
        {"op": "move", "target": "c", "parent": "grp", "to": "back"}]));
    assert_eq!(g.nodes["grp"].children, vec!["c", "b"]);
    assert_eq!(g.nodes["b"].parent.as_deref(), Some("grp"));
    run(&mut g, json!([{"op": "move", "target": "b", "parent": "/"}]));
    assert_eq!(g.roots.last().map(String::as_str), Some("b"));
}

#[test]
fn move_rejects_cycles_and_bad_combinations() {
    let mut s = character_scene();
    let e = fail(&mut s, json!([{"op": "move", "target": "hana", "parent": "mouth"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].parent"));
    let e = fail(&mut s, json!([{"op": "move", "target": "hana", "parent": "hana"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].parent"));
    let e = fail(&mut s, json!([{"op": "move", "target": "hana", "above": "open"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].above"));
    let e = fail(&mut s, json!([{"op": "move", "target": "hana"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].to"));
    let e = fail(&mut s, json!([{"op": "move", "target": "sun", "above": "hana", "below": "sky"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].below"));
    let e = fail(&mut s, json!([{"op": "move", "target": "sun", "parent": "hana", "to": "forward"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].to"));
}

#[test]
fn group_wraps_siblings_in_place_without_moving_them() {
    let s = row();
    let mut t = s.clone();
    let before: Vec<[f64; 4]> = ["a", "c"].iter().map(|id| wb(&t, id)).collect();
    let out = run(&mut t, json!([{"op": "group", "targets": ["c", "a"], "name": "pair"}]));
    assert_eq!(out.created, vec!["pair"]);
    assert_eq!(t.roots, vec!["b", "pair", "d"]);
    assert_eq!(t.nodes["pair"].children, vec!["a", "c"]);
    assert_eq!(t.nodes["pair"].pivot, Some([25.0, 5.0]));
    let after: Vec<[f64; 4]> = ["a", "c"].iter().map(|id| wb(&t, id)).collect();
    assert_eq!(before, after);
    assert_eq!(out.changed, vec!["a", "c"]);
    assert_roundtrip(&s, json!([{"op": "group", "targets": ["c", "a"], "id": "arm-left", "name": "left arm"}]));

    let mut u = s.clone();
    run(&mut u, json!([{"op": "group", "targets": ["a", "b"], "id": "arm-left", "name": "left arm"}]));
    assert_eq!(u.nodes["arm-left"].name, "left arm");
    let mut c = character_scene();
    let e = fail(&mut c, json!([{"op": "group", "targets": ["sun", "mouth"]}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].targets[1]"));
}

#[test]
fn group_moves_shared_parallax_to_the_group() {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "h1", "type": "rect", "w": 5, "h": 5, "parallax": 0.3}},
            {"op": "create", "node": {"id": "h2", "type": "rect", "w": 5, "h": 5, "parallax": 0.3}},
            {"op": "group", "targets": ["h1", "h2"], "name": "hills"}
        ]),
    );
    assert_eq!(s.nodes["hills"].parallax, Some(0.3));
    assert_eq!(s.nodes["h1"].parallax, None);
}

fn nested_transforms() -> kaer_core::Scene {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "g", "type": "group", "x": 300, "y": 120, "rotate": 25, "scale": 1.5, "children": [
                {"id": "r", "type": "rect", "x": 10, "y": 20, "w": 80, "h": 40, "rotate": 10, "scale": 0.5},
                {"id": "e", "type": "ellipse", "x": -40, "y": 60, "rx": 30, "ry": 12, "rotate": 370},
                {"id": "p", "type": "path", "x": 5, "d": "M0 0 C 0 100 100 100 100 0", "stroke": "#000", "scale_x": -1},
                {"id": "inner", "type": "group", "x": 50, "rotate": -45, "children": [
                    {"id": "t", "type": "text", "text": "hey", "size": 20}
                ]}
            ]}}
        ]),
    );
    s
}

#[test]
fn ungroup_keeps_world_bounds() {
    let s = nested_transforms();
    let ids = ["r", "e", "p", "inner", "t"];
    let before: Vec<[f64; 4]> = ids.iter().map(|id| wb(&s, id)).collect();
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "ungroup", "target": "g"}]));
    assert!(!t.nodes.contains_key("g"));
    assert_eq!(t.roots, vec!["r", "e", "p", "inner"]);
    assert_eq!(out.deleted, vec!["g"]);
    for (id, b) in ids.iter().zip(before) {
        let a = wb(&t, id);
        assert!(close(a, b, 1e-6), "{id}: {a:?} vs {b:?}");
    }
    assert!(out.warnings.is_empty(), "uniform scale has no skew: {:?}", out.warnings);
    // rotation lands near the naive sum, flips stay on x
    assert_eq!(t.nodes["r"].rotate, 35.0);
    assert_eq!(t.nodes["e"].rotate, 395.0);
    assert!(t.nodes["p"].scale_x < 0.0 && t.nodes["p"].scale_y > 0.0);
    assert_roundtrip(&s, json!([{"op": "ungroup", "target": "g"}]));
}

#[test]
fn ungroup_skew_is_approximated_with_a_warning() {
    let mut s = shot();
    run(
        &mut s,
        json!([{"op": "create", "node": {"id": "g", "type": "group", "scale_x": 2, "scale_y": 1, "children": [
            {"id": "r", "type": "rect", "x": 100, "y": 100, "w": 50, "h": 50, "rotate": 30}]}}]),
    );
    let before = wb(&s, "r");
    let out = run(&mut s, json!([{"op": "ungroup", "target": "g"}]));
    assert!(out.warnings.iter().any(|w| w.contains("skew")), "{:?}", out.warnings);
    // the pivot (rect centre) still lands in the same place
    let after = wb(&s, "r");
    let c = |b: [f64; 4]| (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
    let (bc, ac) = (c(before), c(after));
    assert!((bc.0 - ac.0).abs() < 1e-6 && (bc.1 - ac.1).abs() < 1e-6);
}

#[test]
fn ungroup_drops_group_tracks_shifts_child_keys_and_carries_look() {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "g", "type": "group", "x": 100, "y": 50, "opacity": 0.5, "parallax": 0.5, "children": [
                {"id": "a", "type": "rect", "w": 10, "h": 10, "opacity": 0.8}]}},
            {"op": "key", "target": "g", "prop": "opacity", "frame": 0, "value": 0.2},
            {"op": "keys", "target": "a", "prop": "x", "keys": [{"frame": 0, "value": 0}, {"frame": 10, "value": 30}]}
        ]),
    );
    let out = run(&mut s, json!([{"op": "ungroup", "target": "g"}]));
    assert!(out.warnings.iter().any(|w| w.contains("dropped 1 group track")), "{:?}", out.warnings);
    let a = &s.nodes["a"];
    assert_eq!((a.x, a.y), (100.0, 50.0));
    assert!((a.opacity - 0.4).abs() < 1e-9);
    assert_eq!(a.parallax, Some(0.5));
    let xs: Vec<f64> = s.track("a", "x").unwrap().keys.iter().map(|k| k.value.as_f64().unwrap()).collect();
    assert_eq!(xs, vec![100.0, 130.0]);
    assert!(s.tracks.iter().all(|t| t.target != "g"));
    let mut c = character_scene();
    let e = fail(&mut c, json!([{"op": "ungroup", "target": "sun"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].target"));
}

#[test]
fn ungroup_switch_group_hides_unselected_children() {
    let mut s = character_scene();
    run(&mut s, json!([{"op": "ungroup", "target": "mouth"}]));
    assert!(s.nodes["closed"].visible);
    assert!(!s.nodes["open"].visible && !s.nodes["half"].visible);
    assert_eq!(s.nodes["closed"].parent.as_deref(), Some("hana"));
}

#[test]
fn duplicate_deep_copies_with_tracks() {
    let s = character_scene();
    let mut t = s.clone();
    let out = run(&mut t, json!([{"op": "duplicate", "target": "hana", "dx": 240, "dy": -10}]));
    assert_eq!(out.created, vec!["hana-2"]);
    let pos = t.roots.iter().position(|r| r == "hana").unwrap();
    assert_eq!(t.roots[pos + 1], "hana-2");
    let h2 = &t.nodes["hana-2"];
    assert_eq!(h2.name, "Hana");
    assert_eq!((h2.x, h2.y), (1060.0, 290.0));
    assert_eq!(h2.children, vec!["head-2", "mouth-2", "body-2"]);
    assert_eq!(t.nodes["mouth-2"].children, vec!["closed-2", "half-2", "open-2"]);
    assert_eq!(t.nodes["closed-2"].name, "closed", "names inside the copy keep switch targets working");
    let xs: Vec<f64> = t.track("hana-2", "x").unwrap().keys.iter().map(|k| k.value.as_f64().unwrap()).collect();
    assert_eq!(xs, vec![440.0, 1140.0, 1240.0]);
    assert!(t.track("mouth-2", "switch").is_some());
    assert_eq!(t.track("hana", "x").unwrap().keys[0].value.as_f64(), Some(200.0));
    assert_roundtrip(&s, json!([{"op": "duplicate", "target": "hana", "dx": 240}]));

    let mut u = s.clone();
    run(&mut u, json!([{"op": "duplicate", "target": "sun", "name": "Sun B", "parent": "hana"},
        {"op": "duplicate", "target": "sun", "id": "sun-c"}]));
    assert_eq!(u.nodes["sun-b"].name, "Sun B");
    assert_eq!(u.nodes["sun-b"].parent.as_deref(), Some("hana"));
    assert_eq!(u.nodes["hana"].children.last().map(String::as_str), Some("sun-b"));
    assert!(u.nodes.contains_key("sun-c"));
    assert_eq!(u.nodes["sun-c"].name, u.nodes["sun"].name, "a copy keeps its source's name; only the id is new");
}

#[test]
fn clone_subtree_across_scenes() {
    let src = character_scene();
    let empty = shot();
    let (nodes, tracks, map) = clone_subtree(&src, "hana", &empty).unwrap();
    assert_eq!(nodes[0].id, "hana", "ids are kept when free in the destination");
    assert_eq!(nodes[0].parent, None);
    assert_eq!(map.len(), nodes.len());
    assert_eq!(tracks.len(), 3);
    let (nodes, tracks, map) = clone_subtree(&src, "/Hana/mouth", &src).unwrap();
    assert_eq!(nodes[0].id, "mouth-2");
    assert_eq!(nodes[0].name, "mouth", "the copy keeps the source's name");
    assert_eq!(map[0], ("mouth".to_string(), "mouth-2".to_string()));
    assert_eq!(tracks[0].target, "mouth-2");
    assert!(clone_subtree(&src, "nobody", &src).is_err());
}

#[test]
fn align_to_frame_and_to_nodes() {
    let mut s = row();
    run(&mut s, json!([{"op": "align", "targets": ["a"], "to": "center"}, {"op": "align", "targets": ["a"], "to": "middle"}]));
    assert_eq!((s.nodes["a"].x, s.nodes["a"].y), (955.0, 535.0));
    run(&mut s, json!([{"op": "align", "targets": ["b"], "to": "right"}, {"op": "align", "targets": ["b"], "to": "bottom"}]));
    assert_eq!((s.nodes["b"].x, s.nodes["b"].y), (1910.0, 1070.0));
    let out = run(&mut s, json!([{"op": "align", "targets": ["c", "d"], "to": "top", "relative": "b"}]));
    assert_eq!((s.nodes["c"].y, s.nodes["d"].y), (1070.0, 1070.0));
    assert_eq!(out.changed, vec!["c", "d"]);
    run(&mut s, json!([{"op": "align", "targets": ["c", "d"], "to": "left", "relative": "selection"}]));
    assert_eq!((s.nodes["c"].x, s.nodes["d"].x), (40.0, 40.0));
    let e = fail(&mut s, json!([{"op": "align", "targets": ["a"], "to": "left", "relative": "nobody"}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].relative"));
}

#[test]
fn align_inside_a_rotated_group_adjusts_only_x_y() {
    let mut s = shot();
    run(
        &mut s,
        json!([{"op": "create", "node": {"id": "g", "type": "group", "x": 500, "y": 300, "rotate": 90, "pivot": [0, 0], "children": [
            {"id": "r", "type": "rect", "w": 40, "h": 20}]}},
            {"op": "align", "targets": ["r"], "to": "left"}]),
    );
    let b = wb(&s, "r");
    assert!(b[0].abs() < 1e-6, "{b:?}");
    assert_eq!(s.nodes["r"].rotate, 0.0);
    assert_eq!(s.nodes["g"].x, 500.0);
}

#[test]
fn align_respects_the_static_camera() {
    let mut s = row();
    run(&mut s, json!([{"op": "scene", "set": {"camera": {"x": 1060}}}, {"op": "align", "targets": ["a"], "to": "left"}]));
    assert_eq!(s.nodes["a"].x, 100.0);
}

#[test]
fn scene_op_merges_nested_and_validates() {
    let s = character_scene();
    let mut t = s.clone();
    run(&mut t, json!([{"op": "scene", "set": {"duration": 96, "shot.dialogue": "HANA: Now!", "camera": {"zoom": 1.2}, "shot": {"status": "review"}}}]));
    assert_eq!(t.duration, 96);
    assert_eq!(t.shot.dialogue, "HANA: Now!");
    assert_eq!(t.shot.action, "Hana runs to the edge", "nested shot object is merged");
    assert_eq!(t.shot.status, ShotStatus::Review);
    assert_eq!(t.camera.zoom, 1.2);
    assert_roundtrip(&s, json!([{"op": "scene", "set": {"duration": 96, "camera": {"zoom": 1.2}, "background": "none"}}]));
    let e = fail(&mut t, json!([{"op": "scene", "set": {"shot": {"statuss": "done"}}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.shot.statuss"));
    assert!(e.hint.unwrap().contains("shot.status"));
    let e = fail(&mut t, json!([{"op": "scene", "set": {"fps": 0}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.fps"));
    let e = fail(&mut t, json!([{"op": "scene", "set": {"background": "blurple"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].set.background"));
}

#[test]
fn scene_resize_keeps_a_centred_camera_centred() {
    let mut s = row();
    run(&mut s, json!([{"op": "scene", "set": {"width": 1280, "height": 720}}]));
    assert_eq!((s.camera.x, s.camera.y), (640.0, 360.0));
}
