//! Renderer::geometry: covers every drawn node and agrees with the model.

mod render_support;

use kaer_core::geom::{camera_matrix, world_bounds, world_transform, Affine};
use kaer_render::{NoAssets, NodeGeom, Renderer};
use render_support::{add, renderer, scene};
use serde_json::json;
use std::collections::HashMap;

fn geometry(r: &Renderer, s: &kaer_core::Scene) -> HashMap<String, NodeGeom> {
    r.geometry(s, &NoAssets).expect("geometry")
}

fn close(a: &[f64], b: &[f64], tol: f64) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
}

fn rig() -> kaer_core::Scene {
    let mut s = scene(800, 600);
    add(&mut s, None, json!({"id":"bg","type":"rect","w":800,"h":600,"fill":"#eee","parallax":0.5}));
    add(&mut s, None, json!({"id":"box","type":"rect","x":100,"y":80,"w":120,"h":60,"rotate":25,"scale_x":1.3,"fill":"#f00",
        "stroke":{"color":"#000","width":6,"join":"miter","cap":"butt"}}));
    add(&mut s, None, json!({"id":"body","type":"group","x":400,"y":300,"rotate":-10,"pivot":[0,0]}));
    add(&mut s, Some("body"), json!({"id":"head","type":"ellipse","y":-80,"rx":40,"ry":50,"fill":"#fc9"}));
    add(&mut s, Some("body"), json!({"id":"arm","type":"path","d":"M0 0 L80 40","stroke":{"color":"#000","width":8},"fill":"none","rotate":15,"pivot":[0,0]}));
    add(&mut s, Some("body"), json!({"id":"mouth","type":"group","switch":"open","y":-60}));
    add(&mut s, Some("mouth"), json!({"id":"m-closed","name":"closed","type":"rect","w":20,"h":2,"fill":"#000"}));
    add(&mut s, Some("mouth"), json!({"id":"m-open","name":"open","type":"ellipse","rx":8,"ry":6,"fill":"#000"}));
    add(&mut s, None, json!({"id":"eye","type":"group","mask":true,"x":600,"y":100}));
    add(&mut s, Some("eye"), json!({"id":"eye-shape","type":"ellipse","rx":30,"ry":15,"fill":"#fff"}));
    add(&mut s, Some("eye"), json!({"id":"pupil","type":"ellipse","x":20,"rx":20,"ry":20,"fill":"#333"}));
    add(&mut s, None, json!({"id":"photo","type":"image","asset":"feed","x":50,"y":400,"w":160,"h":90,"rotate":90}));
    add(&mut s, None, json!({"id":"caption","type":"text","x":400,"y":520,"text":"Hi there","size":30,"align":"middle","parallax":0,"fill":"#000"}));
    add(&mut s, None, json!({"id":"empty","type":"group","x":10,"y":10}));
    add(&mut s, None, json!({"id":"hidden","type":"rect","w":5,"h":5,"visible":false,"fill":"#000"}));
    s.camera.x = 450.0;
    s.camera.y = 320.0;
    s.camera.zoom = 1.5;
    s
}

#[test]
fn covers_every_drawn_node() {
    let s = rig();
    let g = geometry(renderer(), &s);
    for id in ["bg", "box", "body", "head", "arm", "mouth", "m-open", "eye", "eye-shape", "pupil", "photo", "caption", "empty"] {
        assert!(g.contains_key(id), "missing {id}");
    }
    assert!(!g.contains_key("hidden"));
    assert!(!g.contains_key("m-closed"), "unselected switch child");
    assert_eq!(g.len(), 13);
}

#[test]
fn matrices_match_the_model() {
    let s = rig();
    let g = geometry(renderer(), &s);
    for (id, parallax) in [("bg", 0.5), ("box", 1.0), ("head", 1.0), ("arm", 1.0), ("m-open", 1.0), ("pupil", 1.0), ("eye-shape", 1.0), ("caption", 0.0)] {
        let cam = camera_matrix(&s, parallax);
        let want = cam.mul(&world_transform(&s, id));
        assert!(close(&g[id].ctm, &want.to_array(), 1e-3), "{id}: {:?} vs {:?}", g[id].ctm, want.to_array());
        let parent = match s.nodes[id].parent.as_deref() {
            Some(p) => cam.mul(&world_transform(&s, p)),
            None => cam,
        };
        let parent = if parallax == 0.0 { Affine::IDENTITY } else { parent };
        assert!(close(&g[id].parent_ctm, &parent.to_array(), 1e-3), "{id} parent: {:?} vs {:?}", g[id].parent_ctm, parent.to_array());
    }
}

#[test]
fn bounds_match_world_bounds() {
    let s = rig();
    let g = geometry(renderer(), &s);
    // rect with miter-joined stroke under rotation/scale, ellipse in a rotated group, rotated image
    for id in ["box", "head", "photo"] {
        let parallax = s.nodes[id].parallax.unwrap_or(1.0);
        let want = camera_matrix(&s, parallax).apply_rect(&world_bounds(&s, id).unwrap());
        let got = g[id].bounds;
        if id == "head" {
            // world_bounds rotates the ellipse's box (looser than the ellipse): the real bounds sit inside it
            assert!(got[0] >= want.x - 1.0 && got[1] >= want.y - 1.0, "{id}: {got:?} vs {want:?}");
            assert!(got[0] + got[2] <= want.x + want.w + 1.0 && got[1] + got[3] <= want.y + want.h + 1.0, "{id}: {got:?} vs {want:?}");
            continue;
        }
        assert!(close(&got, &want.to_array(), 1.0), "{id}: {got:?} vs {want:?}");
    }
    // unrotated ellipse is exact
    let mut flat = scene(200, 200);
    add(&mut flat, None, json!({"id":"e","type":"ellipse","x":100,"y":100,"rx":40,"ry":20,"scale_x":1.5,"scale_y":1.5,"fill":"#000","stroke":{"color":"#000","width":4}}));
    let g = geometry(renderer(), &flat);
    let want = world_bounds(&flat, "e").unwrap();
    assert!(close(&g["e"].bounds, &want.to_array(), 0.5), "{:?} vs {want:?}", g["e"].bounds);
}

#[test]
fn group_bounds_union_children_and_masks_clip() {
    let s = rig();
    let g = geometry(renderer(), &s);
    let body = g["body"].bounds;
    for c in ["head", "arm", "m-open"] {
        let b = g[c].bounds;
        assert!(b[0] >= body[0] - 1e-3 && b[1] >= body[1] - 1e-3, "{c} outside body");
        assert!(b[0] + b[2] <= body[0] + body[2] + 1e-3 && b[1] + b[3] <= body[1] + body[3] + 1e-3, "{c} outside body");
    }
    // the masked eye is no larger than its mask shape
    let eye = g["eye"].bounds;
    let shape = g["eye-shape"].bounds;
    assert!(eye[0] >= shape[0] - 1e-3 && eye[0] + eye[2] <= shape[0] + shape[2] + 1e-3, "{eye:?} vs {shape:?}");
}

#[test]
fn nodes_without_drawable_content_get_estimates() {
    let s = rig();
    // no fonts: text cannot be measured, so its bounds are estimated from the model
    let r = Renderer::without_fonts();
    let g = geometry(&r, &s);
    let cap = &g["caption"];
    assert!(cap.bounds[2] > 50.0 && cap.bounds[3] > 20.0, "{:?}", cap.bounds);
    assert!(cap.bounds[0] < 400.0 && cap.bounds[0] + cap.bounds[2] > 400.0, "centred on x=400: {:?}", cap.bounds);
    let empty = &g["empty"];
    let cam = camera_matrix(&s, 1.0);
    let (ex, ey) = cam.apply(10.0, 10.0);
    assert!(close(&empty.bounds, &[ex, ey, 0.0, 0.0], 1e-3), "{:?}", empty.bounds);
}

#[test]
fn text_is_measured_with_real_fonts() {
    let r = renderer();
    if r.font_count() == 0 {
        eprintln!("no system fonts: skipping text measurement");
        return;
    }
    let mut s = scene(400, 200);
    add(&mut s, None, json!({"id":"t","type":"text","x":20,"y":30,"text":"Measure me","size":40,"fill":"#000"}));
    let g = geometry(r, &s);
    let b = g["t"].bounds;
    assert!((15.0..40.0).contains(&b[0]), "{b:?}");
    assert!((15.0..45.0).contains(&b[1]), "{b:?}");
    assert!(b[2] > 100.0 && b[2] < 400.0, "{b:?}");
}
