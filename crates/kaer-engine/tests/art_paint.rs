//! `paint`: auto-created layers, dirty tiles only, undo by tile hashes,
//! eraser, merged vs layer fills, gradients and clears, polygons, the blur
//! brush, `order`, straight strokes at smoothing 0, cels, the decoded layer
//! cache and errors.

mod common;

use common::*;
use kaer_core::color::Rgba;
use kaer_core::model::{Cel, Node, NodeKind, Scene};
use kaer_engine::{Caller, Engine, ToolOutput};
use kaer_render::paint::LayerPixels;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

fn add(scene: &mut Scene, parent: Option<&str>, v: Value) {
    let mut n: Node = serde_json::from_value(v).expect("node json");
    n.parent = parent.map(str::to_string);
    let id = n.id.clone();
    match parent {
        Some(p) => scene.nodes.get_mut(p).expect("parent").children.push(id.clone()),
        None => scene.roots.push(id.clone()),
    }
    scene.nodes.insert(id, n);
}

fn with_layer(id: &str, w: u32, h: u32) -> Scene {
    let mut s = still("art", w, h);
    add(&mut s, None, json!({"id": id, "name": id, "type": "paint", "w": w, "h": h, "cels": [{"id": "c1"}]}));
    s
}

fn setup(scene: Scene) -> (tempfile::TempDir, Arc<Engine>, String) {
    let (dir, e) = engine();
    let slug = seed_project(&e, "Paint", vec![scene]);
    (dir, e, slug)
}

fn paint(e: &Arc<Engine>, slug: &str, mut args: Value) -> ToolOutput {
    args["project"] = json!(slug);
    args["scene"] = json!("art");
    ok(e, "paint", args)
}

fn cels(e: &Engine, slug: &str, layer: &str) -> Vec<Cel> {
    match &scene(e, slug, "art").nodes[layer].kind {
        NodeKind::Paint { cels, .. } => cels.clone(),
        other => panic!("{layer} is not a paint layer: {other:?}"),
    }
}

fn tiles(e: &Engine, slug: &str, layer: &str) -> BTreeMap<String, String> {
    cels(e, slug, layer)[0].tiles.clone()
}

/// Decode a cel straight from the store and read one pixel.
fn pixel(e: &Engine, slug: &str, layer: &str, cel: usize, x: i32, y: i32) -> Rgba {
    let s = scene(e, slug, "art");
    let NodeKind::Paint { w, h, cels, .. } = &s.nodes[layer].kind else { panic!("not paint") };
    let p = e.project(slug).unwrap();
    let px = LayerPixels::load(*w, *h, &cels[cel], &*p.assets).expect("layer decodes");
    px.pixel(x, y).expect("inside the layer")
}

fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    json!([[x0, y0], [(x0 + x1) / 2.0, (y0 + y1) / 2.0], [x1, y1]])
}

#[test]
fn a_layer_is_created_when_the_scene_has_none() {
    let (_d, e, slug) = setup(still("art", 600, 400));
    let out = paint(
        &e,
        &slug,
        json!({ "strokes": [{ "brush": "round", "color": "#ff0000", "size": 30, "hardness": 1, "points": line(100.0, 100.0, 200.0, 100.0) }] }),
    );
    assert!(out.text.starts_with("rev 1 · new paint layer paint (600×400) · painted 1 stroke on paint (cel 0) · 1 tile"), "{}", out.text);
    assert_eq!(out.data["created"], json!(true));
    assert_eq!(out.data["layer"], json!("paint"));
    let s = scene(&e, &slug, "art");
    assert_eq!(s.roots, vec!["paint".to_string()]);
    let NodeKind::Paint { w, h, cels, .. } = &s.nodes["paint"].kind else { panic!() };
    assert_eq!((*w, *h, cels.len()), (600, 400, 1));
    let p = pixel(&e, &slug, "paint", 0, 150, 100);
    assert_eq!((p.r, p.g, p.b, p.a), (255, 0, 0, 255));
    assert_eq!(pixel(&e, &slug, "paint", 0, 400, 300).a, 0);
    // the next call paints the same (topmost) layer; new_layer makes another
    let out = paint(&e, &slug, json!({ "strokes": [{ "points": line(10.0, 10.0, 20.0, 20.0) }] }));
    assert_eq!(out.data["layer"], json!("paint"));
    assert_eq!(out.data["created"], json!(false));
    let out = paint(&e, &slug, json!({ "new_layer": true, "strokes": [{ "points": line(10.0, 10.0, 20.0, 20.0) }] }));
    assert_eq!(out.data["layer"], json!("paint-2"));
    assert_eq!(scene(&e, &slug, "art").roots, vec!["paint".to_string(), "paint-2".to_string()]);
}

#[test]
fn strokes_change_only_the_tiles_they_touch() {
    let (_d, e, slug) = setup(with_layer("canvas", 2048, 1536));
    // 20 short strokes inside the first tile
    let strokes: Vec<Value> = (0..20)
        .map(|i| {
            let y = 20.0 + i as f64 * 9.0;
            json!({ "brush": "pencil", "color": "#222", "size": 6, "points": [[20.0, y, 0.5], [120.0, y + 4.0, 0.9], [200.0, y, 0.6]] })
        })
        .collect();
    let out = paint(&e, &slug, json!({ "layer": "canvas", "strokes": strokes }));
    assert_eq!(out.data["tiles_changed"], json!(1), "{}", out.text);
    assert!(out.text.contains("painted 20 strokes on canvas (cel 0) · 1 tile"), "{}", out.text);
    let first = tiles(&e, &slug, "canvas");
    assert_eq!(first.keys().cloned().collect::<Vec<_>>(), vec!["0,0".to_string()]);

    // a stroke in the far corner adds one tile and leaves the first alone
    let out = paint(&e, &slug, json!({ "layer": "canvas", "strokes": [{ "size": 20, "points": line(1900.0, 1400.0, 2000.0, 1450.0) }] }));
    assert_eq!(out.data["tiles_changed"], json!(1));
    let second = tiles(&e, &slug, "canvas");
    assert_eq!(second.len(), 2);
    assert_eq!(second["0,0"], first["0,0"]);
    assert!(second.contains_key("7,5"), "{second:?}");
    let b = out.data["bounds"].as_array().unwrap();
    assert!(b[0].as_f64().unwrap() >= 1880.0 && b[1].as_f64().unwrap() >= 1380.0, "{b:?}");
}

#[test]
fn undo_restores_the_previous_tile_hashes_and_pixels() {
    let (_d, e, slug) = setup(with_layer("canvas", 512, 512));
    paint(&e, &slug, json!({ "strokes": [{ "color": "#ff0000", "size": 40, "hardness": 1, "points": line(50.0, 50.0, 450.0, 50.0) }] }));
    let red = tiles(&e, &slug, "canvas");
    paint(&e, &slug, json!({ "strokes": [{ "color": "#0000ff", "size": 40, "hardness": 1, "points": line(50.0, 50.0, 450.0, 50.0) }] }));
    let blue = tiles(&e, &slug, "canvas");
    assert_ne!(red, blue);
    assert_eq!(pixel(&e, &slug, "canvas", 0, 100, 50).b, 255);

    let p = e.project(&slug).unwrap();
    let (c, undone) = e.undo(&Caller::person(), &p, "art", None).unwrap();
    assert_eq!(c.rev, 3);
    assert!(undone.summary.contains("painted 1 stroke on canvas"), "{}", undone.summary);
    assert_eq!(tiles(&e, &slug, "canvas"), red);
    let px = pixel(&e, &slug, "canvas", 0, 100, 50);
    assert_eq!((px.r, px.b), (255, 0));
    // painting after the undo starts from the restored pixels (cache hit on the old state)
    let out = paint(&e, &slug, json!({ "strokes": [{ "color": "#00ff00", "size": 10, "points": line(300.0, 400.0, 320.0, 400.0) }] }));
    assert_eq!(out.data["cached"], json!(true));
    assert_eq!(pixel(&e, &slug, "canvas", 0, 100, 50).r, 255);
    e.undo(&Caller::person(), &p, "art", None).unwrap();
    e.redo(&Caller::person(), &p, "art").unwrap();
    assert_eq!(pixel(&e, &slug, "canvas", 0, 310, 400).g, 255);
}

#[test]
fn eraser_removes_pixels_and_empty_tiles() {
    let (_d, e, slug) = setup(with_layer("canvas", 600, 400));
    paint(
        &e,
        &slug,
        json!({ "strokes": [
        { "size": 20, "points": [[50, 50], [60, 50]] },
        { "size": 20, "points": [[400, 300], [420, 300]] }
    ] }),
    );
    assert_eq!(tiles(&e, &slug, "canvas").len(), 2);
    let out = paint(&e, &slug, json!({ "strokes": [{ "brush": "eraser", "size": 120, "hardness": 1, "points": [[55, 50], [56, 50]] }] }));
    assert!(out.text.contains("1 eraser stroke on canvas"), "{}", out.text);
    assert_eq!(out.data["tiles_changed"], json!(1));
    let t = tiles(&e, &slug, "canvas");
    assert_eq!(t.keys().cloned().collect::<Vec<_>>(), vec!["1,1".to_string()], "the erased tile is dropped");
    assert_eq!(pixel(&e, &slug, "canvas", 0, 55, 50).a, 0);
    assert_eq!(pixel(&e, &slug, "canvas", 0, 410, 300).a, 255);
}

#[test]
fn merged_fills_respect_line_art_on_other_layers_and_layer_fills_do_not() {
    let mut s = still("art", 400, 300);
    add(
        &mut s,
        None,
        json!({"id": "box", "name": "box", "type": "rect", "x": 100, "y": 100, "w": 200, "h": 100, "fill": "none", "stroke": {"color": "#000000", "width": 6}}),
    );
    let (_d, e, slug) = setup(s);
    let out =
        paint(&e, &slug, json!({ "layer": "flats", "below": "box", "fills": [{ "x": 200, "y": 150, "color": "#ff0000", "sample": "merged" }] }));
    assert_eq!(out.data["created"], json!(true));
    assert_eq!(scene(&e, &slug, "art").roots, vec!["flats".to_string(), "box".to_string()]);
    let inside = pixel(&e, &slug, "flats", 0, 200, 150);
    assert_eq!((inside.r, inside.g, inside.a), (255, 0, 255));
    // expand tucks the flat under the line, but it stays inside the box
    assert!(pixel(&e, &slug, "flats", 0, 102, 150).a > 0);
    assert_eq!(pixel(&e, &slug, "flats", 0, 96, 150).a, 0);
    assert_eq!(pixel(&e, &slug, "flats", 0, 50, 50).a, 0);
    assert_eq!(pixel(&e, &slug, "flats", 0, 350, 250).a, 0);

    // sample: layer only sees this layer's pixels: the transparent outside is one region
    paint(&e, &slug, json!({ "layer": "flats", "fills": [{ "x": 20, "y": 20, "color": "#00ff00" }] }));
    let outside = pixel(&e, &slug, "flats", 0, 350, 250);
    assert_eq!((outside.g, outside.a), (255, 255));
    let still_red = pixel(&e, &slug, "flats", 0, 200, 150);
    assert_eq!((still_red.r, still_red.g), (255, 0));
}

#[test]
fn the_second_call_hits_the_layer_cache() {
    let (_d, e, slug) = setup(with_layer("canvas", 1024, 768));
    let out = paint(&e, &slug, json!({ "strokes": [{ "points": line(10.0, 10.0, 900.0, 700.0) }] }));
    assert_eq!(out.data["cached"], json!(false));
    let out = paint(&e, &slug, json!({ "strokes": [{ "points": line(10.0, 700.0, 900.0, 10.0) }] }));
    assert_eq!(out.data["cached"], json!(true), "{}", out.text);
    // the cached copy stays equal to the stored tiles: painting on a cache hit
    // and on a fresh decode gives the same tiles
    let (_d2, e2, slug2) = setup(with_layer("canvas", 1024, 768));
    paint(&e2, &slug2, json!({ "strokes": [{ "points": line(10.0, 10.0, 900.0, 700.0) }] }));
    let p2 = e2.project(&slug2).unwrap();
    p2.forget_all();
    let other = Engine::open(kaer_engine::EngineOptions::isolated(_d2.path())).unwrap();
    let out = paint(&other, &slug2, json!({ "strokes": [{ "points": line(10.0, 700.0, 900.0, 10.0) }] }));
    assert_eq!(out.data["cached"], json!(false));
    assert_eq!(tiles(&other, &slug2, "canvas"), tiles(&e, &slug, "canvas"));
}

#[test]
fn gradient_then_clear_rect() {
    let (_d, e, slug) = setup(with_layer("sky", 512, 300));
    let out = paint(
        &e,
        &slug,
        json!({ "layer": "sky", "clear": [0, 0, 256, 256],
        "gradient": { "type": "linear", "stops": [[0, "#ffd9a8"], [1, "#6b5ca5"]], "x1": 0, "y1": 0, "x2": 0, "y2": 1 } }),
    );
    // clear runs first, so the gradient covers everything
    assert_eq!(out.data["tiles_changed"], json!(4));
    let top = pixel(&e, &slug, "sky", 0, 10, 1);
    let bottom = pixel(&e, &slug, "sky", 0, 10, 298);
    assert!(top.r > 240 && bottom.b > 150 && bottom.r < 120, "{top:?} {bottom:?}");
    let out = paint(&e, &slug, json!({ "layer": "sky", "clear": [0, 0, 256, 256] }));
    assert!(out.text.contains("painted clear rect on sky (cel 0) · 1 tile"), "{}", out.text);
    let t = tiles(&e, &slug, "sky");
    assert!(!t.contains_key("0,0") && t.len() == 3, "{t:?}");
    let out = paint(&e, &slug, json!({ "layer": "sky", "clear": true }));
    assert_eq!(out.data["tiles_changed"], json!(3));
    assert!(tiles(&e, &slug, "sky").is_empty());
    let out = paint(&e, &slug, json!({ "layer": "sky", "clear": true }));
    assert!(out.text.starts_with("rev 3 (no change)"), "{}", out.text);
}

#[test]
fn cels_and_layer_position() {
    let mut s = still("art", 400, 300);
    add(&mut s, None, json!({"id": "anim", "name": "anim", "type": "paint", "x": 100, "y": 50, "w": 200, "h": 200, "cels": [{"id": "c1"}]}));
    let (_d, e, slug) = setup(s);
    // scene px map into the layer: (150, 100) is layer px (50, 50)
    paint(&e, &slug, json!({ "layer": "anim", "strokes": [{ "size": 10, "hardness": 1, "points": [[148, 100], [152, 100]] }] }));
    assert_eq!(pixel(&e, &slug, "anim", 0, 50, 50).a, 255);
    // cel = cel count adds a cel
    let out = paint(&e, &slug, json!({ "layer": "anim", "cel": 1, "strokes": [{ "size": 10, "points": [[250, 200], [252, 200]] }] }));
    assert_eq!(out.data["new_cel"], json!(true));
    assert!(out.text.contains("(new cel 1)"), "{}", out.text);
    let c = cels(&e, &slug, "anim");
    assert_eq!(c.len(), 2);
    assert_eq!(c[1].id, "c2");
    assert!(!c[1].tiles.is_empty());
    assert_eq!(pixel(&e, &slug, "anim", 0, 150, 150).a, 0, "cel 0 untouched");
    assert_eq!(pixel(&e, &slug, "anim", 1, 150, 150).a, 255);
    // undo removes the cel again
    let p = e.project(&slug).unwrap();
    e.undo(&Caller::person(), &p, "art", None).unwrap();
    assert_eq!(cels(&e, &slug, "anim").len(), 1);
    let (code, out) = fails(&e, "paint", json!({ "project": slug, "scene": "art", "layer": "anim", "cel": 5, "strokes": [{ "points": [[0, 0]] }] }));
    assert_eq!(code, "not_found");
    assert_eq!(out.error.unwrap().at.as_deref(), Some("cel"));
}

#[test]
fn errors_name_the_problem() {
    let mut s = with_layer("canvas", 300, 300);
    add(&mut s, None, json!({"id": "sky", "name": "sky", "type": "rect", "w": 300, "h": 300}));
    let (_d, e, slug) = setup(s);
    let base = json!({ "project": slug, "scene": "art" });
    let with = |extra: Value| {
        let mut v = base.clone();
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        v
    };
    let (code, out) = fails(&e, "paint", with(json!({ "layer": "sky", "strokes": [{ "points": [[0, 0]] }] })));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("layer"));
    assert!(out.error.unwrap().hint.unwrap().contains("canvas"));
    let (_, out) = fails(&e, "paint", with(json!({ "strokes": [{ "brush": "pensil", "points": [[0, 0]] }] })));
    assert_eq!(out.error.as_ref().unwrap().at.as_deref(), Some("strokes[0].brush"));
    assert!(out.error.unwrap().hint.unwrap().contains("pencil"));
    let (code, out) = fails(&e, "paint", with(json!({})));
    assert_eq!(code, "invalid_argument");
    assert!(out.text.contains("nothing to paint"));
    let (_, out) = fails(&e, "paint", with(json!({ "layer": "canvas", "new_layer": true, "clear": true })));
    assert_eq!(out.error.unwrap().at.as_deref(), Some("new_layer"));
    let (code, _) = fails(&e, "paint", with(json!({ "expect_rev": 4, "clear": true })));
    assert_eq!(code, "conflict");
    let (_, out) = fails(&e, "paint", with(json!({ "fills": [{ "x": 1, "y": 1, "tolerance": 3 }] })));
    assert_eq!(out.error.unwrap().at.as_deref(), Some("fills[0].tolerance"));
    // a typo'd layer name creates a layer, with a warning naming the close one
    let out = paint(&e, &slug, json!({ "layer": "canvsa", "strokes": [{ "points": [[5, 5], [9, 9]] }] }));
    assert!(out.text.contains("did you mean the existing \"canvas\""), "{}", out.text);
    assert_eq!(scene(&e, &slug, "art").rev, 1);
}

#[test]
fn agents_paint_too() {
    let (_d, e, slug) = setup(with_layer("canvas", 256, 256));
    let agent = e.open_session("claude-code", kaer_engine::CallerKind::Agent, None);
    let out = e.call_blocking(
        &agent,
        "paint",
        json!({ "project": slug, "scene": "art", "strokes": [{ "brush": "watercolor", "points": [[20, 20], [200, 200]] }] }),
    );
    assert!(!out.is_error(), "{}", out.text);
    let p = e.project(&slug).unwrap();
    let last = p.store.history(&kaer_store::HistoryQuery { scene: Some("art".into()), ..Default::default() }).unwrap();
    assert_eq!(last[0].author, "claude-code");
}

#[test]
fn the_agent_cursor_is_in_frame_space() {
    let mut s = still("art", 400, 300);
    pan_camera(&mut s);
    add(&mut s, None, json!({"id": "far", "name": "far", "type": "group", "parallax": 0.5}));
    add(&mut s, Some("far"), json!({"id": "bg", "name": "bg", "type": "paint", "w": 400, "h": 300, "cels": [{"id": "c1"}]}));
    let (_d, e, slug) = setup(s);
    let mut rx = e.events().subscribe();
    // Painted around world (300, 200), which the camera puts at the frame centre.
    let dot = json!([{"brush": "round", "size": 10, "points": [[295, 200], [305, 200]]}]);
    paint(&e, &slug, json!({"layer": "ink", "new_layer": true, "strokes": dot}));
    assert_near(last_focus(&mut rx), [200.0, 150.0]);
    paint(&e, &slug, json!({"layer": "bg", "strokes": dot}));
    assert_near(last_focus(&mut rx), [275.0, 187.5]);
    // A new layer under the parallax group takes its parallax too.
    paint(&e, &slug, json!({"layer": "mist", "parent": "far", "strokes": dot}));
    assert_near(last_focus(&mut rx), [275.0, 187.5]);
}

#[test]
fn polygons_fill_with_soft_or_crisp_edges() {
    let (_d, e, slug) = setup(with_layer("canvas", 400, 300));
    let out = paint(
        &e,
        &slug,
        json!({ "layer": "canvas", "polygons": [
            { "points": [[20, 20], [180, 20], [100, 160]], "color": "#ff0000" },
            { "points": [[220, 40], [380, 40], [380, 200], [220, 200]], "color": "#0000ff", "opacity": 0.5, "feather": 8 }
        ] }),
    );
    assert!(out.text.contains("painted 2 polygons on canvas (cel 0)"), "{}", out.text);
    let red = pixel(&e, &slug, "canvas", 0, 100, 60);
    assert_eq!((red.r, red.g, red.b, red.a), (255, 0, 0, 255));
    assert_eq!(pixel(&e, &slug, "canvas", 0, 100, 170).a, 0, "below the triangle's tip");
    let blue = pixel(&e, &slug, "canvas", 0, 300, 120);
    assert_eq!((blue.b, blue.a), (255, 128));
    assert!(pixel(&e, &slug, "canvas", 0, 217, 120).a > 0, "the feather spreads past the edge");
    assert_eq!(pixel(&e, &slug, "canvas", 0, 210, 120).a, 0);
    // one call, one undo step
    assert_eq!(scene(&e, &slug, "art").rev, 1);
    let (_, bad) = fails(&e, "paint", json!({ "project": slug, "scene": "art", "polygons": [{ "points": [[0, 0], [5, 5]] }] }));
    assert_eq!(bad.error.unwrap().at.as_deref(), Some("polygons[0].points"));
    // a polygon off the layer is named
    let out = paint(&e, &slug, json!({ "layer": "canvas", "polygons": [{ "points": [[900, 0], [990, 0], [950, 40]] }] }));
    assert!(out.text.contains("polygons 0 changed nothing"), "{}", out.text);
}

#[test]
fn order_lets_one_call_outline_a_shape_and_fill_it() {
    let square = json!([[50, 50], [150, 50], [150, 150], [50, 150], [50, 50]]);
    let call = |order: Option<Value>| {
        let (d, e, slug) = setup(with_layer("canvas", 300, 200));
        let mut args = json!({ "layer": "canvas",
            "strokes": [{ "size": 6, "hardness": 1, "smoothing": 0, "color": "#111111", "points": square }],
            "fills": [{ "x": 100, "y": 100, "color": "#ffcc00" }] });
        if let Some(o) = order {
            args["order"] = o;
        }
        let out = paint(&e, &slug, args);
        assert!(out.text.contains("painted 1 fill, 1 stroke on canvas"), "{}", out.text);
        assert_eq!(scene(&e, &slug, "art").rev, 1, "one undo step");
        (pixel(&e, &slug, "canvas", 0, 100, 100), pixel(&e, &slug, "canvas", 0, 250, 100), d)
    };
    // default order: the fill runs first and floods the empty layer
    let (inside, outside, _d1) = call(None);
    assert_eq!((outside.r, outside.g, outside.a), (255, 204, 255));
    assert_eq!((inside.r, inside.g), (255, 204));
    // outline first: the fill stays inside it
    let (inside, outside, _d2) = call(Some(json!(["strokes", "fills"])));
    assert_eq!((inside.r, inside.g, inside.b, inside.a), (255, 204, 0, 255));
    assert_eq!(outside.a, 0);
    let (_d, e, slug) = setup(with_layer("canvas", 300, 200));
    let (_, bad) = fails(&e, "paint", json!({ "project": slug, "scene": "art", "strokes": [{ "points": [[0, 0]] }], "fills": [{ "x": 1, "y": 1 }], "order": ["strokes"] }));
    assert_eq!(bad.error.as_ref().unwrap().at.as_deref(), Some("order"));
    assert!(bad.text.contains("order leaves out fills[0]"), "{}", bad.text);
}

#[test]
fn the_blur_brush_softens_paint_under_it() {
    let (_d, e, slug) = setup(with_layer("canvas", 200, 100));
    paint(&e, &slug, json!({ "layer": "canvas", "polygons": [{ "points": [[0, 0], [100, 0], [100, 100], [0, 100]], "color": "#c80a0a" }] }));
    assert_eq!((pixel(&e, &slug, "canvas", 0, 99, 50).a, pixel(&e, &slug, "canvas", 0, 100, 50).a), (255, 0));
    let out = paint(&e, &slug, json!({ "layer": "canvas", "strokes": [{ "brush": "blur", "size": 30, "hardness": 1, "points": [[100, 25], [100, 75]] }] }));
    assert!(out.text.contains("painted 1 blur stroke on canvas"), "{}", out.text);
    let (left, right) = (pixel(&e, &slug, "canvas", 0, 98, 50), pixel(&e, &slug, "canvas", 0, 101, 50));
    assert!(left.a < 255 && right.a > 0 && left.a > right.a, "{left:?} {right:?}");
    assert!((right.r as i32 - 200).abs() <= 3 && right.g <= 16 && right.b <= 16, "it spreads the red that is there: {right:?}");
    // away from the stroke the edge stays hard
    assert_eq!((pixel(&e, &slug, "canvas", 0, 99, 2).a, pixel(&e, &slug, "canvas", 0, 100, 2).a), (255, 0));
}

#[test]
fn smoothing_zero_strokes_are_straight_and_bounds_read_like_read() {
    let (_d, e, slug) = setup(with_layer("canvas", 256, 200));
    let skyline = json!([[20, 150], [20, 50], [120, 50], [120, 150], [220, 150], [220, 50]]);
    let out = paint(&e, &slug, json!({ "layer": "canvas", "strokes": [{ "size": 10, "hardness": 1, "smoothing": 0, "points": skyline }] }));
    // dabs of radius 5 on the segments only: no spline bulging past the corners
    assert!(out.text.contains(" · bounds [14,44 212×112]"), "{}", out.text);
    assert_eq!(out.data["bounds"], json!([14.0, 44.0, 212.0, 112.0]));
    assert_eq!(pixel(&e, &slug, "canvas", 0, 20, 43).a, 0);
    // fractional bounds print like read's (one decimal at most)
    let mut s = still("art", 400, 300);
    add(&mut s, None, json!({"id": "half", "name": "half", "type": "paint", "x": 0.5, "y": 0.25, "w": 100, "h": 100, "cels": [{"id": "c1"}]}));
    let (_d2, e2, slug2) = setup(s);
    let out = paint(&e2, &slug2, json!({ "layer": "half", "polygons": [{ "points": [[10.5, 10.25], [30.5, 10.25], [30.5, 20.25], [10.5, 20.25]] }] }));
    assert!(out.text.contains(" · bounds [10.5,10.3 20×10]"), "{}", out.text);
}

#[test]
fn placing_a_new_layer_skips_the_did_you_mean_warning() {
    let (_d, e, slug) = setup(with_layer("canvas", 300, 300));
    let dot = json!([{ "points": [[5, 5], [9, 9]] }]);
    // "canvas2" is close to "canvas", but above / new_layer / parent say a new layer is meant
    let out = paint(&e, &slug, json!({ "layer": "canvas2", "above": "canvas", "strokes": dot }));
    assert_eq!(out.data["created"], json!(true));
    assert_eq!(out.data["warnings"], json!([]), "{}", out.text);
    let out = paint(&e, &slug, json!({ "layer": "canvas3", "new_layer": true, "strokes": dot }));
    assert_eq!(out.data["warnings"], json!([]), "{}", out.text);
    let out = paint(&e, &slug, json!({ "layer": "canvas4", "below": "canvas", "strokes": dot }));
    assert!(!out.text.contains("did you mean"), "{}", out.text);
    // a bare unknown name still asks
    let out = paint(&e, &slug, json!({ "layer": "canvsa", "strokes": dot }));
    assert!(out.text.contains("did you mean the existing"), "{}", out.text);
}

/// `[(frame, cel)]` of layer `id`'s `cel` keys.
fn cel_keys(e: &Engine, slug: &str, id: &str) -> Vec<(u32, u64)> {
    let s = scene(e, slug, "art");
    s.track(id, "cel").map(|t| t.keys.iter().map(|k| (k.frame, k.value.as_u64().expect("cel index"))).collect()).unwrap_or_default()
}

/// The centre pixel of `render` at `frame`.
fn frame_pixel(e: &Arc<Engine>, slug: &str, frame: u32) -> [u8; 4] {
    let out = ok(e, "render", json!({ "project": slug, "scene": "art", "frame": frame, "size": 64 }));
    let img = image::load_from_memory(&out.images[0].bytes).expect("image decodes").to_rgba8();
    img.get_pixel(32, 32).0
}

#[test]
fn key_shows_each_new_cel_from_its_frame() {
    let (_d, e, slug) = setup(shot("art", 64, 64, 24, 8));
    let square = |c: &str| json!([{ "points": [[0, 0], [64, 0], [64, 64], [0, 64]], "color": c }]);
    let count = |e: &Engine| if scene(e, &slug, "art").nodes.contains_key("hana") { cels(e, &slug, "hana").len() } else { 0 };
    // Frame-by-frame: each drawing is one paint call on a new cel, shown from its frame on.
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": count(&e), "frame": 0, "key": true, "polygons": square("#ff0000") }));
    assert!(out.text.contains("cel 0 already shown at frame 0"), "{}", out.text);
    assert_eq!(out.data["keyed"], Value::Null);
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": count(&e), "frame": 2, "key": true, "polygons": square("#00ff00") }));
    assert!(out.text.contains("(new cel 1)") && out.text.contains("keyed cel 1 at frame 2 (frame 0 holds cel 0)"), "{}", out.text);
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": count(&e), "frame": 4, "key": true, "polygons": square("#0000ff") }));
    assert!(out.text.contains("keyed cel 2 at frame 4"), "{}", out.text);
    assert_eq!(out.data["keyed"], json!({ "frame": 4, "cel": 2 }));
    assert_eq!(cel_keys(&e, &slug, "hana"), vec![(0, 0), (2, 1), (4, 2)]);
    let p = e.project(&slug).unwrap();
    let history = p.store.history(&kaer_store::HistoryQuery { scene: Some("art".into()), ..Default::default() }).unwrap();
    assert_eq!(history.len(), 3, "one undo step per drawing");
    // Frame 3 holds drawing 1 (green); 1 and 5 show drawings 0 and 2.
    for (frame, want) in [(1, [255, 0, 0, 255]), (3, [0, 255, 0, 255]), (5, [0, 0, 255, 255])] {
        assert_eq!(frame_pixel(&e, &slug, frame), want, "frame {frame}");
    }
    // Without key nothing is keyed; undo takes the cel and its key back together.
    paint(&e, &slug, json!({ "layer": "hana", "cel": 3, "frame": 6, "polygons": square("#000000") }));
    assert_eq!(cel_keys(&e, &slug, "hana"), vec![(0, 0), (2, 1), (4, 2)]);
    e.undo(&Caller::person(), &p, "art", None).unwrap();
    e.undo(&Caller::person(), &p, "art", None).unwrap();
    assert_eq!(cel_keys(&e, &slug, "hana"), vec![(0, 0), (2, 1)]);
    assert_eq!(cels(&e, &slug, "hana").len(), 2);
    // Keying an existing cel before a track's first key (key only, nothing
    // painted): frame 0 keeps the drawing it showed.
    let keys = json!([{ "op": "keys", "target": "hana", "prop": "cel", "replace": true, "keys": [{ "frame": 4, "value": 1 }] }]);
    ok(&e, "edit", json!({ "project": slug, "scene": "art", "ops": keys }));
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": 0, "frame": 2, "key": true }));
    assert!(out.text.contains("keyed cel 0 at frame 2 (frame 0 holds cel 1)"), "{}", out.text);
    assert_eq!(cel_keys(&e, &slug, "hana"), vec![(0, 1), (2, 0), (4, 1)]);
    let history = p.store.history(&kaer_store::HistoryQuery { scene: Some("art".into()), ..Default::default() }).unwrap();
    assert_eq!(history[0].summary, "hana: keyed cel 0 at frame 2 (frame 0 holds cel 1)", "a key-only call did not paint");
    // A key past the end of the 8-frame shot names the call that lengthens it.
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": 0, "frame": 9, "key": true }));
    let warning = out.data["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).find(|w| w.contains("past the end")).expect("warning");
    assert!(warning.contains(r#"scene {"action":"update","id":"art","duration":10}"#), "{warning}");
    ok(&e, "scene", json!({ "project": slug, "action": "update", "id": "art", "duration": 10 }));
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": 1, "frame": 9, "key": true }));
    assert!(!out.text.contains("past the end") && out.data["warnings"] == json!([]), "{}", out.text);
    let (_, out) = fails(&e, "paint", json!({ "project": slug, "scene": "art", "layer": "hana", "key": "yes", "clear": true }));
    assert_eq!(out.error.unwrap().at.as_deref(), Some("key"));
}

#[test]
fn key_on_a_still_or_frame_zero_sets_the_layers_cel() {
    let mut s = still("art", 64, 64);
    add(&mut s, None, json!({"id": "hana", "name": "hana", "type": "paint", "w": 64, "h": 64, "cels": [{"id": "c1"}]}));
    let (_d, e, slug) = setup(s);
    let out = paint(&e, &slug, json!({ "layer": "hana", "cel": 1, "key": true, "clear": true }));
    assert!(out.text.contains("set layer cel to 1"), "{}", out.text);
    assert_eq!(out.data["keyed"], json!({ "frame": 0, "cel": 1 }));
    let s = scene(&e, &slug, "art");
    assert!(matches!(s.nodes["hana"].kind, NodeKind::Paint { cel: 1, .. }));
    assert!(s.tracks.is_empty());
}

/// Release timing: `cargo test -p kaer-engine --release --test art_paint -- --ignored --nocapture`.
#[test]
#[ignore]
fn perf_twenty_strokes_on_a_big_layer() {
    let (_d, e, slug) = setup(with_layer("canvas", 2048, 1536));
    let strokes = |dx: f64| -> Vec<Value> {
        (0..20)
            .map(|i| json!({ "brush": "round", "size": 40, "points": [[dx + i as f64 * 90.0, 10.0], [dx + i as f64 * 90.0 + 40.0, 1500.0]] }))
            .collect()
    };
    paint(&e, &slug, json!({ "strokes": strokes(0.0) }));
    let t = std::time::Instant::now();
    let out = paint(&e, &slug, json!({ "strokes": strokes(30.0) }));
    let full = t.elapsed();
    assert_eq!(out.data["cached"], json!(true));
    let t = std::time::Instant::now();
    let local: Vec<Value> =
        (0..20).map(|i| json!({ "brush": "pencil", "size": 4, "points": [[100.0 + i as f64, 100.0], [200.0, 150.0 + i as f64]] })).collect();
    let out = paint(&e, &slug, json!({ "strokes": local }));
    let small = t.elapsed();
    assert_eq!(out.data["tiles_changed"], json!(1));
    eprintln!("20 canvas-tall strokes: {full:?}; 20 local strokes: {small:?}");
    assert!(full.as_millis() < 400 && small.as_millis() < 100, "{full:?} {small:?}");
}
