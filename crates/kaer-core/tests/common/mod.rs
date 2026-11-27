//! Shared helpers for the edit / outline integration tests.
#![allow(dead_code)]

use kaer_core::edit::{apply_edits, parse_edits, EditOp, EditOutcome};
use kaer_core::geom;
use kaer_core::ops;
use kaer_core::{KaerError, Scene, SceneKind};
use serde_json::{json, Value};

/// An empty 1920×1080 shot, 72 frames at 24 fps.
pub fn shot() -> Scene {
    let mut s = Scene::new("shot-01", "Rooftop", SceneKind::Shot, 1920, 1080, 24);
    s.duration = 72;
    s
}

/// Parse an ops array (panics with the agent-facing line on error).
pub fn ops(v: Value) -> Vec<EditOp> {
    parse_edits(&v).unwrap_or_else(|e| panic!("parse failed: {}", e.to_line()))
}

/// Apply a batch that must succeed.
pub fn run(scene: &mut Scene, v: Value) -> EditOutcome {
    let list = ops(v);
    apply_edits(scene, &list).unwrap_or_else(|e| panic!("edit failed: {}", e.to_line()))
}

/// Apply a batch that must fail; asserts the scene is untouched.
pub fn fail(scene: &mut Scene, v: Value) -> KaerError {
    let before = canon(scene);
    let list = ops(v);
    let e = match apply_edits(scene, &list) {
        Ok(out) => panic!("expected an error, got {out:?}"),
        Err(e) => e,
    };
    assert_eq!(canon(scene), before, "scene changed after a failed batch");
    e
}

/// Scene JSON with tracks sorted by (target, prop): undo may re-append tracks.
pub fn canon(scene: &Scene) -> Value {
    let mut s = scene.clone();
    s.tracks.sort_by(|a, b| (a.target.as_str(), a.prop.as_str()).cmp(&(b.target.as_str(), b.prop.as_str())));
    serde_json::to_value(&s).expect("scene serializes")
}

/// Apply `v`, then the outcome's inverse, and check the scene JSON is restored;
/// then re-apply the recorded ops and check they reproduce the edited scene.
pub fn assert_roundtrip(scene: &Scene, v: Value) -> EditOutcome {
    let mut s = scene.clone();
    let out = run(&mut s, v);
    let edited = canon(&s);
    let mut undone = s.clone();
    ops::apply_all(&mut undone, &out.inverse).unwrap_or_else(|e| panic!("inverse failed: {}", e.to_line()));
    assert_eq!(canon(&undone), canon(scene), "inverse did not restore the scene");
    let mut redone = scene.clone();
    ops::apply_all(&mut redone, &out.ops).unwrap_or_else(|e| panic!("replay failed: {}", e.to_line()));
    assert_eq!(canon(&redone), edited, "replaying ops did not reproduce the edit");
    out
}

/// World bounds as an array (panics when the node has none).
pub fn wb(scene: &Scene, id: &str) -> [f64; 4] {
    geom::world_bounds(scene, id).unwrap_or_else(|| panic!("{id} has no bounds")).to_array()
}

/// Element-wise closeness.
pub fn close(a: [f64; 4], b: [f64; 4], eps: f64) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= eps)
}

/// A realistic little character shot used by several tests.
pub fn character_scene() -> Scene {
    let mut s = shot();
    run(
        &mut s,
        json!([
            {"op": "create", "node": {"id": "sky", "type": "rect", "w": 1920, "h": 1080, "parallax": 0.1,
                "fill": {"type": "linear", "stops": [[0, "#ffb88c"], [1, "#2b1d4d"]]}}},
            {"op": "create", "node": {"id": "sun", "type": "ellipse", "x": 1500, "y": 220, "rx": 90, "ry": 90, "fill": "#ffd27a", "blur": 2}},
            {"op": "create", "node": {"type": "group", "name": "Hana", "x": 820, "y": 300, "children": [
                {"type": "ellipse", "name": "head", "x": 180, "y": 120, "rx": 90, "ry": 100, "fill": "#f2c9a0",
                    "stroke": {"color": "#3a1f1f", "width": 3}},
                {"type": "group", "name": "mouth", "x": 160, "y": 170, "switch": "closed", "children": [
                    {"type": "path", "name": "closed", "d": "M0 0 Q10 3 20 0", "stroke": {"color": "#3a1f1f", "width": 3}},
                    {"type": "ellipse", "name": "half", "x": 10, "rx": 8, "ry": 4, "fill": "#7a2630"},
                    {"type": "ellipse", "name": "open", "x": 10, "rx": 9, "ry": 7, "fill": "#7a2630"}
                ]},
                {"type": "rect", "name": "body", "x": 100, "y": 220, "w": 160, "h": 400, "r": 40, "fill": "#2d4b8e"}
            ]}},
            {"op": "create", "node": {"type": "text", "name": "title", "text": "Wait for me!", "x": 960, "y": 900, "size": 64,
                "align": "middle", "fill": "#ffffff", "parallax": 0}},
            {"op": "keys", "target": "hana", "prop": "x", "keys": [
                {"frame": 0, "value": 200, "ease": "ease-out"}, {"frame": 24, "value": 900}, {"frame": 48, "value": 1000}]},
            {"op": "keys", "target": "hana", "prop": "rotate", "keys": [{"frame": 0, "value": -5}, {"frame": 24, "value": 0}]},
            {"op": "keys", "target": "mouth", "prop": "switch", "keys": [
                {"frame": 0, "value": "closed", "ease": "hold"}, {"frame": 6, "value": "open"}]},
            {"op": "keys", "target": "camera", "prop": "x", "keys": [
                {"frame": 0, "value": 960}, {"frame": 71, "value": 1200, "ease": "ease-in-out"}]},
            {"op": "scene", "set": {"background": "#101820",
                "shot": {"number": "1", "action": "Hana runs to the edge", "dialogue": "HANA: Wait for me!"}}}
        ]),
    );
    s
}
