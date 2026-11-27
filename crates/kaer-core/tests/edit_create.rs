//! `create` and `build_subtree`: nesting, ids, defaults, placement, errors.

mod common;

use common::*;
use kaer_core::edit::build_subtree;
use kaer_core::{ErrorCode, NodeKind, Paint};
use serde_json::json;

#[test]
fn nested_children_any_depth_with_parent_wiring() {
    let mut s = shot();
    let out = run(
        &mut s,
        json!([{"op": "create", "node": {"type": "group", "name": "Hana", "children": [
            {"type": "group", "name": "head", "children": [
                {"type": "group", "name": "face", "children": [
                    {"type": "ellipse", "name": "eye", "rx": 4}
                ]}
            ]}
        ]}}]),
    );
    assert_eq!(out.created, vec!["hana"]);
    assert_eq!(s.roots, vec!["hana"]);
    assert_eq!(s.nodes["hana"].name, "Hana");
    assert_eq!(s.nodes["hana"].children, vec!["head"]);
    assert_eq!(s.nodes["face"].parent.as_deref(), Some("head"));
    assert_eq!(s.nodes["eye"].parent.as_deref(), Some("face"));
    assert_eq!(s.nodes["eye"].kind, NodeKind::Ellipse { rx: 4.0, ry: 4.0 });
    assert_eq!(s.path_of("eye"), "/Hana/head/face/eye");
}

#[test]
fn ids_from_names_types_and_unique_across_scene_and_batch() {
    let mut s = shot();
    let out = run(
        &mut s,
        json!([
            {"op": "create", "node": {"type": "rect", "name": "Tree trunk", "w": 10, "h": 50}},
            {"op": "create", "node": {"type": "rect", "name": "Tree trunk", "w": 10, "h": 50}},
            {"op": "create", "node": {"type": "group", "children": [
                {"type": "rect", "w": 1, "h": 1}, {"type": "rect", "w": 1, "h": 1}, {"type": "rect", "name": "tree trunk", "w": 1, "h": 1}]}},
            {"op": "create", "node": {"id": "my_id-1", "type": "ellipse", "rx": 3, "ry": 3}}
        ]),
    );
    assert_eq!(out.created, vec!["tree-trunk", "tree-trunk-2", "group", "my_id-1"]);
    // same-name siblings count up; a child whose name is taken elsewhere gets its
    // parent's id as a prefix instead of the next top-level number (tree-trunk-3)
    assert_eq!(s.nodes["group"].children, vec!["rect", "rect-2", "group-tree-trunk"]);
    assert_eq!(s.nodes["group-tree-trunk"].name, "tree trunk");
    // name defaults to id
    assert_eq!(s.nodes["rect-2"].name, "rect-2");
    assert_eq!(s.nodes["my_id-1"].name, "my_id-1");
}

#[test]
fn child_ids_never_take_the_numbers_their_parents_siblings_get() {
    let mut s = shot();
    // A lamp group with a part named like it, then lamp-2 (explicit) and "lamp 3":
    // the parts are prefixed, so lamp-2 and lamp-3 stay free for the groups.
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"type": "group", "name": "lamp", "children": [{"type": "rect", "name": "lamp", "w": 4, "h": 4}]}},
            {"op": "create", "node": {"type": "group", "id": "lamp-2", "children": [{"type": "rect", "name": "lamp", "w": 4, "h": 4}]}},
            {"op": "create", "node": {"type": "group", "name": "lamp 3"}}
        ]),
    );
    assert_eq!(s.roots, vec!["lamp", "lamp-2", "lamp-3"]);
    assert_eq!(s.nodes["lamp"].children, vec!["lamp-lamp"]);
    assert_eq!(s.nodes["lamp-2"].children, vec!["lamp-2-lamp"]);
    assert_eq!(s.nodes["lamp-2-lamp"].name, "lamp", "the name stays as given");
    assert_eq!(s.path_of("lamp-2-lamp"), "/lamp-2/lamp");
    // Under op parents too: siblings count up, a name used under another parent is prefixed.
    run(
        &mut s,
        json!([
            {"op": "create", "parent": "lamp-3", "node": {"type": "rect", "name": "bulb", "w": 1, "h": 1}},
            {"op": "create", "parent": "lamp-3", "node": {"type": "rect", "name": "bulb", "w": 1, "h": 1}},
            {"op": "create", "parent": "lamp-2", "node": {"type": "rect", "name": "bulb", "w": 1, "h": 1}}
        ]),
    );
    assert_eq!(s.nodes["lamp-3"].children, vec!["bulb", "bulb-2"]);
    assert_eq!(s.nodes["lamp-2"].children, vec!["lamp-2-lamp", "lamp-2-bulb"]);
    // Top-level nodes keep counting up.
    let out = run(&mut s, json!([{"op": "create", "node": {"type": "group", "name": "lamp"}}]));
    assert_eq!(out.created, vec!["lamp-4"]);
}

#[test]
fn group_and_named_duplicate_ids_follow_the_child_rule() {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"type": "group", "name": "lamp"}},
            {"op": "create", "node": {"type": "group", "id": "lamp-2", "children": [
                {"type": "rect", "name": "glass", "w": 2, "h": 2}, {"type": "rect", "name": "base", "w": 2, "h": 2}
            ]}}
        ]),
    );
    // A group made inside lamp-2 and named like the top-level lamp is prefixed.
    let out = run(&mut s, json!([{"op": "group", "targets": ["glass", "base"], "name": "lamp"}]));
    assert_eq!(out.created, vec!["lamp-2-lamp"]);
    // So is a named copy next to it; at the top level a copy counts up.
    let out = run(&mut s, json!([{"op": "duplicate", "target": "lamp-2-lamp", "name": "lamp"}]));
    assert_eq!(out.created, vec!["lamp-2-lamp-2"]);
    let out = run(&mut s, json!([{"op": "duplicate", "target": "lamp", "name": "lamp"}]));
    assert_eq!(out.created, vec!["lamp-3"]);
}

#[test]
fn caller_id_must_be_valid_and_unused() {
    let mut s = shot();
    run(&mut s, json!([{"op": "create", "node": {"id": "sky", "type": "rect", "w": 1, "h": 1}}]));
    let e = fail(&mut s, json!([{"op": "create", "node": {"id": "sky", "type": "rect", "w": 1, "h": 1}}]));
    assert_eq!(e.code, ErrorCode::Conflict);
    assert_eq!(e.at.as_deref(), Some("ops[0].node.id"));
    assert!(e.hint.unwrap().contains("sky-2"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"id": "has space", "type": "rect", "w": 1, "h": 1}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.id"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"id": "camera", "type": "rect", "w": 1, "h": 1}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.id"));
    // the same id twice inside one subtree
    let e = fail(
        &mut s,
        json!([{"op": "create", "node": {"type": "group", "children": [
            {"id": "a", "type": "rect", "w": 1, "h": 1}, {"id": "a", "type": "rect", "w": 1, "h": 1}]}}]),
    );
    assert_eq!(e.at.as_deref(), Some("ops[0].node.children[1].id"));
}

#[test]
fn fill_default_rule() {
    let mut s = shot();
    let out = run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "a", "type": "rect", "w": 1, "h": 1}},
            {"op": "create", "node": {"id": "b", "type": "path", "d": "M0 0 L10 10", "stroke": "#123"}},
            {"op": "create", "node": {"id": "c", "type": "ellipse", "rx": 2, "stroke": "none"}},
            {"op": "create", "node": {"id": "d", "type": "text", "text": "hi", "stroke": {"color": "#fff", "width": 2}}},
            {"op": "create", "node": {"id": "e", "type": "rect", "w": 1, "h": 1, "stroke.width": 4}},
            {"op": "create", "node": {"id": "f", "type": "rect", "w": 1, "h": 1, "stroke": "#000", "fill": "red"}}
        ]),
    );
    let black = Some(Paint::Color("#000000".into()));
    assert_eq!(s.nodes["a"].fill, black);
    assert_eq!(s.nodes["b"].fill, None);
    assert_eq!(s.nodes["c"].fill, black);
    assert_eq!(s.nodes["d"].fill, black);
    assert_eq!(s.nodes["e"].fill, None);
    assert_eq!(s.nodes["e"].stroke.as_ref().unwrap().width, 4.0);
    assert_eq!(s.nodes["f"].fill, Some(Paint::Color("red".into())));
    assert_eq!(out.warnings.len(), 2, "{:?}", out.warnings);
    assert!(out.warnings[0].starts_with("b:") && out.warnings[0].contains("fill"));
    assert!(out.warnings[1].starts_with("e:"));
}

#[test]
fn group_with_children_gets_content_centre_pivot() {
    let mut s = shot();
    run(
        &mut s,
        json!([{"op": "create", "node": {"id": "g", "type": "group", "x": 100, "rotate": 30, "children": [
            {"type": "rect", "x": 10, "y": 20, "w": 100, "h": 50},
            {"type": "group", "id": "inner", "children": [{"type": "ellipse", "x": 300, "y": 300, "rx": 10, "ry": 20}]},
            {"type": "group", "id": "empty"}
        ]}}]),
    );
    // content: rect (10,20)-(110,70) ∪ ellipse (290,280)-(310,320) → centre (160,170)
    assert_eq!(s.nodes["g"].pivot, Some([160.0, 170.0]));
    assert_eq!(s.nodes["inner"].pivot, Some([300.0, 300.0]));
    assert_eq!(s.nodes["empty"].pivot, None);
    // explicit pivot wins
    run(&mut s, json!([{"op": "create", "node": {"id": "h", "type": "group", "pivot": [0, 0], "children": [{"type": "rect", "w": 4, "h": 4}]}}]));
    assert_eq!(s.nodes["h"].pivot, Some([0.0, 0.0]));
}

#[test]
fn paint_defaults() {
    let mut s = shot();
    run(&mut s, json!([{"op": "create", "node": {"type": "paint", "name": "underpaint"}}]));
    match &s.nodes["underpaint"].kind {
        NodeKind::Paint { w, h, cels, cel } => {
            assert_eq!((*w, *h, *cel), (1920, 1080, 0));
            assert_eq!(cels.len(), 1);
            assert_eq!(cels[0].id, "c1");
        }
        k => panic!("not paint: {k:?}"),
    }
    assert_eq!(s.nodes["underpaint"].fill, None);
    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "paint", "cel": 2}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.cel"));
}

#[test]
fn placement_index_above_below_parent() {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "a", "type": "rect", "w": 1, "h": 1}},
            {"op": "create", "node": {"id": "b", "type": "rect", "w": 1, "h": 1}},
            {"op": "create", "node": {"id": "bottom", "type": "rect", "w": 1, "h": 1}, "index": 0},
            {"op": "create", "node": {"id": "top", "type": "rect", "w": 1, "h": 1}, "index": -1},
            {"op": "create", "node": {"id": "under-top", "type": "rect", "w": 1, "h": 1}, "index": -2},
            {"op": "create", "node": {"id": "over-a", "type": "rect", "w": 1, "h": 1}, "above": "a"},
            {"op": "create", "node": {"id": "under-a", "type": "rect", "w": 1, "h": 1}, "below": "a"},
            {"op": "create", "node": {"id": "far", "type": "rect", "w": 1, "h": 1}, "index": 99}
        ]),
    );
    assert_eq!(s.roots, vec!["bottom", "under-a", "a", "over-a", "b", "under-top", "top", "far"]);
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "g", "type": "group"}},
            {"op": "create", "parent": "g", "node": {"id": "g1", "type": "rect", "w": 1, "h": 1}},
            {"op": "create", "parent": "g", "node": {"id": "g0", "type": "rect", "w": 1, "h": 1}, "index": 0},
            {"op": "create", "node": {"id": "g2", "type": "rect", "w": 1, "h": 1}, "above": "g1"}
        ]),
    );
    assert_eq!(s.nodes["g"].children, vec!["g0", "g1", "g2"]);
    assert_eq!(s.nodes["g2"].parent.as_deref(), Some("g"));
    let e = fail(&mut s, json!([{"op": "create", "parent": "a", "node": {"type": "rect", "w": 1, "h": 1}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].parent"));
    let e = fail(&mut s, json!([{"op": "create", "parent": "g", "above": "a", "node": {"type": "rect", "w": 1, "h": 1}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].above"));
    let e = fail(&mut s, json!([{"op": "create", "above": "zzz-nope", "node": {"type": "rect", "w": 1, "h": 1}}]));
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.at.as_deref(), Some("ops[0].above"));
}

#[test]
fn error_paths_and_hints() {
    let mut s = shot();
    let e = fail(
        &mut s,
        json!([
            {"op": "create", "node": {"type": "rect", "w": 1, "h": 1}},
            {"op": "create", "node": {"type": "group", "children": [
                {"type": "rect", "w": 1, "h": 1}, {"type": "rect", "w": 1, "h": 1}, {"type": "rectangle", "w": 1}]}}
        ]),
    );
    assert_eq!(e.at.as_deref(), Some("ops[1].node.children[2].type"));
    assert!(e.hint.unwrap().contains("did you mean \"rect\""));

    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "rect", "w": 1, "h": 1, "colour": "red"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.colour"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "rect", "w": 1, "h": 1, "fill": "blurple"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.fill"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "rect", "w": 1}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.h"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "ellipse", "rx": 1, "w": 4}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.w"));
    assert!(e.message.contains("does not apply"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "rect", "w": 1, "h": 1, "children": [{"type": "rect", "w": 1, "h": 1}]}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.children"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"w": 1}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.type"));
    let e = fail(&mut s, json!([{"op": "create", "node": {"type": "path", "d": "M0 0 X 5"}}]));
    assert_eq!(e.at.as_deref(), Some("ops[0].node.d"));
}

#[test]
fn props_scale_meta_and_dotted() {
    let mut s = shot();
    run(
        &mut s,
        json!([{"op": "create", "node": {"id": "r", "type": "rect", "w": 10, "h": 10, "scale": 2, "opacity": 3,
            "meta": {"role": "prop"}, "meta.layer": "fg", "shadow.dy": 9, "stroke": "#f00", "stroke.width": 5}}]),
    );
    let r = &s.nodes["r"];
    assert_eq!((r.scale_x, r.scale_y), (2.0, 2.0));
    assert_eq!(r.opacity, 1.0);
    assert_eq!(r.meta["role"], "prop");
    assert_eq!(r.meta["layer"], "fg");
    assert_eq!(r.shadow.as_ref().unwrap().dy, 9.0);
    let st = r.stroke.as_ref().unwrap();
    assert_eq!((st.color.as_color(), st.width), (Some("#f00"), 5.0));
}

#[test]
fn build_subtree_is_pure_and_root_first() {
    let s = character_scene();
    let before = canon(&s);
    let (nodes, warnings) =
        build_subtree(&s, &json!({"type": "group", "name": "mouth", "children": [{"type": "path", "name": "closed", "d": "M0 0 L1 1", "stroke": "#000"}]}), Some("hana"))
            .unwrap();
    assert_eq!(canon(&s), before);
    // hana already has a mouth: the new one is its sibling, so it counts up;
    // "closed" lives under that other mouth, so the copy's part is prefixed
    assert_eq!(nodes[0].id, "mouth-2");
    assert_eq!(nodes[0].parent.as_deref(), Some("hana"));
    assert_eq!(nodes[1].id, "mouth-2-closed");
    assert_eq!(nodes[1].parent.as_deref(), Some("mouth-2"));
    assert_eq!(nodes[0].children, vec!["mouth-2-closed"]);
    assert_eq!(warnings.len(), 1);
}
