//! `library`: imports (data, path, url vetting) with dedupe, place_asset,
//! save + place with fresh ids and moved keys, delete and palettes.

mod common;

use base64::Engine as _;
use common::*;
use kaer_core::geom::{subtree_bounds, world_bounds};
use kaer_core::model::{Ease, Key, Node, Palette, Swatch, Track};
use kaer_core::resolve::resolve;
use kaer_core::Scene;
use kaer_engine::CallerKind;
use serde_json::json;

fn node(v: serde_json::Value) -> Node {
    serde_json::from_value(v).expect("node json")
}

/// Insert a node (JSON) under `parent` (or at the top level).
fn add(scene: &mut Scene, parent: Option<&str>, v: serde_json::Value) {
    let mut n = node(v);
    n.parent = parent.map(str::to_string);
    let id = n.id.clone();
    match parent {
        Some(p) => scene.nodes.get_mut(p).expect("parent").children.push(id.clone()),
        None => scene.roots.push(id.clone()),
    }
    scene.nodes.insert(id, n);
}

/// A character sheet with a rig whose root "kai" sits at the feet (pivot 0,0):
/// a body above the root and a head (pivot at the neck) holding a mouth.
fn rig() -> Scene {
    let mut s = still("sheet", 1920, 1080);
    add(&mut s, None, json!({"id": "kai", "name": "kai", "type": "group", "x": 960, "y": 960, "pivot": [0, 0]}));
    add(&mut s, Some("kai"), json!({"id": "body", "name": "body", "type": "rect", "x": -40, "y": -400, "w": 80, "h": 400}));
    add(&mut s, Some("kai"), json!({"id": "head", "name": "head", "type": "group", "y": -400, "pivot": [0, 0]}));
    add(&mut s, Some("head"), json!({"id": "mouth", "name": "mouth", "type": "rect", "x": -10, "y": -60, "w": 20, "h": 6}));
    s
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// PNG bytes of a `w`×`h` gradient.
fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 4) as u8, (y * 4) as u8, 128, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("encode png");
    out.into_inner()
}

/// Shot with a "hana" group (body + head) whose x is keyed 0 → 100 over 12 frames.
fn stage() -> Scene {
    let mut s = shot("shot-01", 1280, 720, 24, 24);
    let mut hana = node(json!({"id": "hana", "name": "Hana", "type": "group", "x": 200, "y": 300}));
    hana.children = vec!["body".into(), "head".into()];
    let mut body = node(json!({"id": "body", "name": "body", "type": "rect", "w": 80, "h": 160, "fill": "#cc3366"}));
    body.parent = Some("hana".into());
    let mut head = node(json!({"id": "head", "name": "head", "type": "ellipse", "x": 40, "y": -30, "rx": 30, "ry": 30, "fill": "#ffcc99"}));
    head.parent = Some("hana".into());
    s.roots.push("hana".into());
    s.nodes.insert("hana".into(), hana);
    s.nodes.insert("body".into(), body);
    s.nodes.insert("head".into(), head);
    let key = |frame: u32, v: f64| Key { frame, value: json!(v), ease: Ease::Linear };
    s.tracks.push(Track { target: "hana".into(), prop: "x".into(), keys: vec![key(0, 200.0), key(12, 300.0)] });
    s.tracks.push(Track { target: "head".into(), prop: "rotate".into(), keys: vec![key(0, 0.0), key(12, 10.0)] });
    s
}

#[test]
fn import_data_and_path_dedupe() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 1920, 1080)]);
    let bytes = png(64, 32);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);

    let first = ok(&e, "library", json!({"project": p, "action": "import", "data": b64, "mime": "image/png", "name": "gen-01"}));
    let hash = first.data["hash"].as_str().expect("hash").to_string();
    assert!(first.text.starts_with(&format!("imported {hash} · image image/png 64x32")), "{}", first.text);
    assert_eq!(first.data["existing"], json!(false));

    // Same bytes as a data: URI → same hash, flagged as already there.
    let uri = format!("data:image/png;base64,{b64}");
    let again = ok(&e, "library", json!({"project": p, "action": "import", "data": uri}));
    assert_eq!(again.data["hash"].as_str(), Some(hash.as_str()));
    assert_eq!(again.data["existing"], json!(true));
    assert!(again.text.contains("already in the project"), "{}", again.text);

    // From a file on disk.
    let file = dir.path().join("ref.png");
    std::fs::write(&file, &bytes).unwrap();
    let from_path = ok(&e, "library", json!({"project": p, "action": "import", "path": file.display().to_string(), "name": "reference"}));
    assert_eq!(from_path.data["hash"].as_str(), Some(hash.as_str()));

    let other = ok(&e, "library", json!({"project": p, "action": "import", "data": base64::engine::general_purpose::STANDARD.encode(png(10, 10))}));
    assert_ne!(other.data["hash"].as_str(), Some(hash.as_str()));

    let list = ok(&e, "library", json!({"project": p, "action": "list", "kind": "assets"}));
    assert_eq!(list.data["assets"].as_array().map(Vec::len), Some(2), "{}", list.data);
    assert!(list.text.starts_with("2 assets"), "{}", list.text);

    let (code, _) = fails(&e, "library", json!({"project": p, "action": "import", "path": "relative/ref.png"}));
    assert_eq!(code, "invalid_argument");
    let (code, _) = fails(&e, "library", json!({"project": p, "action": "import", "data": "not base64 at all!!"}));
    assert_eq!(code, "invalid_argument");
    let (code, _) = fails(&e, "library", json!({"project": p, "action": "import", "data": b64, "path": file.display().to_string()}));
    assert_eq!(code, "invalid_argument");
}

#[test]
fn urls_are_vetted() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 640, 480)]);
    let (code, _) = fails(&e, "library", json!({"project": p, "action": "import", "url": "ftp://example.com/a.png"}));
    assert_eq!(code, "invalid_argument");
    let agent = e.open_session("lib-test", CallerKind::Agent, None);
    let out = e.call_blocking(&agent, "library", json!({"project": p, "action": "import", "url": "http://127.0.0.1:9/a.png"}));
    assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{}", out.text);
    let out = e.call_blocking(&agent, "library", json!({"project": p, "action": "import", "url": "http://192.168.1.10/a.png"}));
    assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{}", out.text);
}

#[test]
fn place_asset_sizes_from_the_image() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 1920, 1080)]);
    let b64 = base64::engine::general_purpose::STANDARD.encode(png(64, 32));
    let hash = ok(&e, "library", json!({"project": p, "action": "import", "data": b64}))
        .data["hash"]
        .as_str()
        .unwrap()
        .to_string();

    let out = ok(&e, "library", json!({"project": p, "action": "place_asset", "scene": "canvas", "asset": hash, "x": 10, "y": 20}));
    let id = out.data["node"].as_str().expect("node id").to_string();
    assert_eq!(out.data["bounds"], json!([10.0, 20.0, 64.0, 32.0]));
    assert!(out.text.contains(&format!("placed image {id} 64x32 at 10,20")), "{}", out.text);
    let s = scene(&e, &p, "canvas");
    let n = s.node(&id).expect("image node");
    assert_eq!(n.type_name(), "image");
    assert_eq!((n.x, n.y), (10.0, 20.0));

    let out = ok(&e, "library", json!({"project": p, "action": "place_asset", "scene": "canvas", "asset": hash, "w": 640}));
    assert_eq!(out.data["bounds"], json!([0.0, 0.0, 640.0, 320.0]));
    // anchor center: the image's centre lands at x, y.
    let out = ok(&e, "library", json!({"project": p, "action": "place_asset", "scene": "canvas", "asset": hash, "x": 100, "y": 100, "anchor": "center"}));
    assert_eq!(out.data["bounds"], json!([68.0, 84.0, 64.0, 32.0]));

    let (code, _) = fails(&e, "library", json!({"project": p, "action": "place_asset", "scene": "canvas", "asset": "00".repeat(16)}));
    assert_eq!(code, "not_found");
    let (code, _) = fails(&e, "library", json!({"project": p, "action": "place_asset", "scene": "canvas", "asset": "nothex"}));
    assert_eq!(code, "invalid_argument");
}

#[test]
fn placing_puts_the_agent_cursor_in_frame_space() {
    let (_d, e) = engine();
    let mut s = still("canvas", 400, 300);
    pan_camera(&mut s);
    for n in [json!({"id": "far", "name": "far", "type": "group", "parallax": 0.5}), json!({"id": "box", "name": "box", "type": "rect", "w": 20, "h": 20})] {
        let n = node(n);
        s.roots.push(n.id.clone());
        s.nodes.insert(n.id.clone(), n);
    }
    let p = seed_project(&e, "Lib", vec![s]);
    let b64 = base64::engine::general_purpose::STANDARD.encode(png(64, 32));
    let hash = ok(&e, "library", json!({"project": p, "action": "import", "data": b64})).data["hash"].as_str().unwrap().to_string();
    ok(&e, "library", json!({"project": p, "action": "save", "scene": "canvas", "target": "box", "name": "Box"}));
    let mut rx = e.events().subscribe();
    // Everything below is centred on world (300, 200): the frame centre.
    let asset = json!({"project": p, "action": "place_asset", "scene": "canvas", "asset": hash, "x": 268, "y": 184});
    ok(&e, "library", asset.clone());
    assert_near(last_focus(&mut rx), [200.0, 150.0]);
    let mut in_far = asset;
    in_far["parent"] = json!("far");
    ok(&e, "library", in_far);
    assert_near(last_focus(&mut rx), [275.0, 187.5]);
    ok(&e, "library", json!({"project": p, "action": "place", "item": "box", "scene": "canvas", "x": 290, "y": 190}));
    assert_near(last_focus(&mut rx), [200.0, 150.0]);
    ok(&e, "library", json!({"project": p, "action": "place", "item": "box", "scene": "canvas", "x": 290, "y": 190, "parent": "far"}));
    assert_near(last_focus(&mut rx), [275.0, 187.5]);
    // Scaled ×2 on the root itself, around its pivot (the box's centre): still centred on world (300, 200).
    ok(&e, "library", json!({"project": p, "action": "place", "item": "box", "scene": "canvas", "x": 290, "y": 190, "scale": 2}));
    assert_near(last_focus(&mut rx), [200.0, 150.0]);
    // anchor bbox: the 40×40 bounds start at (290, 190), centred on world (310, 210).
    ok(&e, "library", json!({"project": p, "action": "place", "item": "box", "scene": "canvas", "x": 290, "y": 190, "scale": 2, "anchor": "bbox"}));
    assert_near(last_focus(&mut rx), [220.0, 170.0]);
}

#[test]
fn place_puts_the_root_origin_at_x_y_and_keeps_ids() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![rig(), shot("shot-01", 1920, 1080, 24, 24)]);
    let saved = ok(&e, "library", json!({"project": p, "action": "save", "scene": "sheet", "target": "kai", "name": "Kai"}));
    // The hint's x, y are the root's saved origin (its feet), not 0,0 (which would
    // put a rig above the frame now that x, y set the root origin).
    assert!(saved.text.ends_with("\nhint: library {\"action\":\"place\",\"item\":\"kai\",\"scene\":\"…\",\"x\":960,\"y\":960}"), "{}", saved.text);
    // The usability repro: an empty shot, feet at (760, 850), 0.55 scale.
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "kai", "scene": "shot-01", "x": 760, "y": 850, "scale": 0.55}));
    assert!(!out.text.contains("renamed"), "{}", out.text);
    assert!(out.text.starts_with("rev 1 · placed kai: root kai at 760,850 ×0.55 (4 nodes) · bounds ["), "{}", out.text);
    assert_eq!(out.data["root"], json!("kai"));
    assert_eq!((out.data["x"].as_f64(), out.data["y"].as_f64(), out.data["scale"].as_f64()), (Some(760.0), Some(850.0), Some(0.55)));
    assert_eq!(out.data["renamed"], json!({}));
    let s = scene(&e, &p, "shot-01");
    assert_eq!(s.roots, vec!["kai".to_string()], "no wrapper group");
    let kai = s.node("kai").expect("the rig keeps its id");
    assert_eq!((kai.x, kai.y, kai.scale_x, kai.scale_y, kai.name.as_str()), (760.0, 850.0, 0.55, 0.55, "kai"));
    assert_eq!(resolve(&s, "/kai/head/mouth").unwrap(), "mouth", "name paths from the rig still work");
    // The feet are where we asked: the body's bottom centre is (760, 850).
    let b = world_bounds(&s, "body").unwrap();
    assert!(near(b.y + b.h, 850.0) && near(b.x + b.w / 2.0, 760.0) && near(b.h, 220.0), "{b:?}");

    // Only ids that really clash are renamed, and the output says which.
    let mut other = shot("shot-02", 1920, 1080, 24, 24);
    add(&mut other, None, json!({"id": "mouth", "name": "mouth", "type": "rect", "w": 5, "h": 5}));
    let p2 = seed_project(&e, "Lib 2", vec![rig(), other]);
    ok(&e, "library", json!({"project": p2, "action": "save", "scene": "sheet", "target": "kai", "name": "Kai"}));
    let out = ok(&e, "library", json!({"project": p2, "action": "place", "item": "kai", "scene": "shot-02", "x": 300, "y": 900}));
    assert!(out.text.contains("\nrenamed (ids were taken): mouth→mouth-2"), "{}", out.text);
    assert_eq!(out.data["renamed"], json!({"mouth": "mouth-2"}));
    let s = scene(&e, &p2, "shot-02");
    assert_eq!(resolve(&s, "/kai/head/mouth").unwrap(), "mouth-2", "names are kept, so the path still finds the rig's mouth");
    assert_eq!((s.node("kai").unwrap().x, s.node("kai").unwrap().y), (300.0, 900.0));
}

#[test]
fn place_anchors_bbox_and_center_with_scale() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![rig(), still("stage", 1920, 1080)]);
    let saved = ok(&e, "library", json!({"project": p, "action": "save", "scene": "sheet", "target": "kai", "name": "Kai"}));
    let b = saved.data["item"]["bounds"].clone();
    let (w, h) = (b[2].as_f64().unwrap(), b[3].as_f64().unwrap());
    // bbox: the scaled bounds' top-left lands at x, y.
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "kai", "scene": "stage", "x": 100, "y": 50, "scale": 2, "anchor": "bbox"}));
    let s = scene(&e, &p, "stage");
    let got = subtree_bounds(&s, "kai").unwrap();
    assert!(near(got.x, 100.0) && near(got.y, 50.0) && near(got.w, 2.0 * w) && near(got.h, 2.0 * h), "{got:?}");
    assert_eq!(out.data["anchor"], json!("bbox"));
    assert_eq!(s.node("kai").unwrap().scale_x, 2.0);
    // center: the bounds' centre lands at x, y (ids now clash, so this copy is kai-2).
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "kai", "scene": "stage", "x": 960, "y": 540, "anchor": "center"}));
    let root = out.data["root"].as_str().unwrap().to_string();
    assert_eq!(root, "kai-2");
    let s = scene(&e, &p, "stage");
    let (cx, cy) = subtree_bounds(&s, &root).unwrap().center();
    assert!(near(cx, 960.0) && near(cy, 540.0), "({cx}, {cy})");
    let (code, out) = fails(&e, "library", json!({"project": p, "action": "place", "item": "kai", "scene": "stage", "anchor": "feet"}));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.unwrap().at.as_deref(), Some("anchor"));
}

#[test]
fn a_stroked_background_placed_at_0_0_stays_at_0_0() {
    // The stroke overhangs the rect by 2 px; the old bounds placement moved it by 2 px.
    let (_d, e) = engine();
    let mut src = still("bgs", 1280, 720);
    add(&mut src, None, json!({"id": "bg", "name": "bg", "type": "rect", "w": 1280, "h": 720, "fill": "#334455", "stroke": {"color": "#000000", "width": 4}}));
    let p = seed_project(&e, "Lib", vec![src, still("shot", 1280, 720)]);
    ok(&e, "library", json!({"project": p, "action": "save", "scene": "bgs", "target": "bg", "name": "Background"}));
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "background", "scene": "shot", "x": 0, "y": 0}));
    // Unscaled: no "×1" in the line; the bounds keep the stroke overhang.
    assert_eq!(out.text, "rev 1 · placed background: root bg at 0,0 (1 node) · bounds [-2,-2,1284,724]");
    let s = scene(&e, &p, "shot");
    let bg = s.node("bg").unwrap();
    assert_eq!((bg.x, bg.y), (0.0, 0.0));
}

#[test]
fn saved_sizes_are_shown_rounded() {
    let (_d, e) = engine();
    let mut src = still("sheet", 640, 480);
    add(&mut src, None, json!({"id": "egg", "name": "egg", "type": "ellipse", "x": 200, "y": 200, "rx": 100.3, "ry": 50.191}));
    let p = seed_project(&e, "Lib", vec![src]);
    let out = ok(&e, "library", json!({"project": p, "action": "save", "scene": "sheet", "target": "egg", "name": "Egg"}));
    assert!(out.text.starts_with("saved item egg \"Egg\" · 1 node · 201x100\n"), "{}", out.text);
    assert!((out.data["item"]["bounds"][2].as_f64().unwrap() - 200.6).abs() < 1e-9, "data keeps the exact size");
    let list = ok(&e, "library", json!({"project": p, "action": "list", "kind": "items"}));
    assert!(list.text.contains("- egg \"Egg\" · 1 node · 201x100"), "{}", list.text);
}

#[test]
fn many_roots_are_listed_briefly() {
    let (_d, e) = engine();
    let mut src = still("sheet", 640, 480);
    let ids: Vec<String> = (1..=10).map(|i| format!("r{i}")).collect();
    for (i, id) in ids.iter().enumerate() {
        add(&mut src, None, json!({"id": id, "name": id, "type": "rect", "x": 20 * i, "w": 10, "h": 10}));
    }
    let p = seed_project(&e, "Lib", vec![src, still("stage", 640, 480)]);
    ok(&e, "library", json!({"project": p, "action": "save", "scene": "sheet", "targets": ids, "name": "Row"}));
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "row", "scene": "stage", "x": 0, "y": 0}));
    assert!(out.text.contains("(10 nodes, other roots r2, r3, r4, r5, r6, r7, r8, r9 +1 more)"), "{}", out.text);
    assert_eq!(out.data["roots"].as_array().map(Vec::len), Some(10), "data lists every root");
}

#[test]
fn save_and_place_with_fresh_ids() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![stage(), shot("shot-02", 1280, 720, 24, 24)]);

    let saved = ok(&e, "library", json!({"project": p, "action": "save", "scene": "shot-01", "targets": ["hana", "head"], "name": "Hana", "tags": ["character"], "notes": "rig"}));
    assert!(saved.text.starts_with("saved item hana \"Hana\" · 3 nodes"), "{}", saved.text);
    let item = &saved.data["item"];
    assert_eq!(item["roots"], json!(["hana"]), "head is inside hana: {item}");
    assert_eq!(item["tracks"], json!(2));
    assert!(item["thumb"].is_string(), "thumbnail stored: {item}");

    // Into another scene: the ids are free there.
    let placed = ok(&e, "library", json!({"project": p, "action": "place", "item": "hana", "scene": "shot-02", "x": 400, "y": 300}));
    let ids = placed.data["ids"].as_object().expect("ids").clone();
    assert_eq!(ids.len(), 3);
    let s2 = scene(&e, &p, "shot-02");
    let root = ids["hana"].as_str().unwrap();
    assert!(s2.roots.iter().any(|r| r == root));
    assert_eq!(s2.tracks.len(), 2, "tracks come along");
    assert!(s2.tracks.iter().all(|t| ids.values().any(|v| v.as_str() == Some(t.target.as_str()))), "tracks retargeted");

    // Into the source scene: every id is taken, so all are fresh.
    let placed = ok(&e, "library", json!({"project": p, "action": "place", "item": "Hana", "scene": "shot-01", "x": 800, "y": 100}));
    let ids = placed.data["ids"].as_object().unwrap().clone();
    for (old, new) in &ids {
        assert_ne!(old, new.as_str().unwrap(), "fresh id for {old}");
    }
    assert!(placed.text.contains("renamed"), "{}", placed.text);
    let s1 = scene(&e, &p, "shot-01");
    let copy = ids["hana"].as_str().unwrap();
    let t = s1.tracks.iter().find(|t| t.target == copy && t.prop == "x").expect("copied x track");
    // The root's origin (x 200 at frame 0) moves to x=800; its keys move by the same amount.
    let xs: Vec<f64> = t.keys.iter().map(|k| k.value.as_f64().unwrap()).collect();
    assert_eq!(xs, [800.0, 900.0]);
    assert_eq!((s1.node(copy).unwrap().x, s1.node(copy).unwrap().y), (800.0, 100.0));
    assert_eq!(s1.nodes.len(), 6);
    // anchor bbox: the saved bounds' top-left lands at x, y (keys shift with it).
    let placed = ok(&e, "library", json!({"project": p, "action": "place", "item": "hana", "scene": "shot-02", "x": 800, "y": 100, "anchor": "bbox"}));
    let copy = placed.data["root"].as_str().unwrap().to_string();
    let s2 = scene(&e, &p, "shot-02");
    let shift = 800.0 - item["bounds"][0].as_f64().unwrap();
    let t = s2.tracks.iter().find(|t| t.target == copy && t.prop == "x").expect("copied x track");
    assert_eq!(t.keys[0].value.as_f64(), Some(200.0 + shift));
    assert_eq!(s2.node(&copy).unwrap().x, 200.0 + shift);
    assert_eq!(s2.node(&copy).unwrap().y, 300.0 + 100.0 - item["bounds"][1].as_f64().unwrap());

    let list = ok(&e, "library", json!({"project": p, "action": "list", "kind": "items"}));
    assert_eq!(list.data["items"][0]["id"], json!("hana"));
    let again = ok(&e, "library", json!({"project": p, "action": "save", "scene": "shot-01", "targets": ["hana"], "name": "Hana"}));
    assert!(again.text.contains("replaced the earlier version"), "{}", again.text);
    assert_eq!(again.data["item"]["tags"], json!(["character"]), "tags kept");

    let (code, out) = fails(&e, "library", json!({"project": p, "action": "place", "item": "hanna", "scene": "shot-02"}));
    assert_eq!(code, "not_found");
    assert!(out.text.contains("hana"), "did you mean: {}", out.text);
    ok(&e, "library", json!({"project": p, "action": "delete", "item": "hana"}));
    let list = ok(&e, "library", json!({"project": p, "action": "list", "kind": "items"}));
    assert_eq!(list.data["items"], json!([]));
}

#[test]
fn palettes() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 640, 480)]);
    let mut rx = e.events().subscribe();
    let out = ok(&e, "library", json!({"project": p, "action": "palette", "name": "Dusk", "colors": ["#FFB88C", {"name": "shadow", "color": "#2b1d4d"}]}));
    assert_eq!(out.text, "palette dusk \"Dusk\" · 2 colours (created)");
    assert_eq!(out.data["palette"]["colors"][0]["color"], json!("#ffb88c"));
    let mut changed = false;
    while let Ok(ev) = rx.try_recv() {
        changed |= serde_json::to_value(&ev).unwrap()["type"] == json!("project.changed");
    }
    assert!(changed, "project.changed emitted");

    let out = ok(&e, "library", json!({"project": p, "action": "palette", "name": "dusk", "colors": ["#000000", "#ffffff", "#ff0000"]}));
    assert!(out.text.ends_with("3 colours (replaced)"), "{}", out.text);
    let list = ok(&e, "library", json!({"project": p, "action": "list", "kind": "palettes"}));
    assert_eq!(list.data["palettes"].as_array().map(Vec::len), Some(1));

    let (code, _) = fails(&e, "library", json!({"project": p, "action": "palette", "name": "Bad", "colors": ["notacolour"]}));
    assert_eq!(code, "invalid_argument");
    ok(&e, "library", json!({"project": p, "action": "palette_delete", "name": "Dusk"}));
    let (code, _) = fails(&e, "library", json!({"project": p, "action": "palette_delete", "name": "Dusk"}));
    assert_eq!(code, "not_found");
}

#[test]
fn palettes_match_an_exact_id_before_a_name() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 640, 480)]);
    // The first palette is *named* like the second one's id.
    let store = e.project(&p).unwrap().store.clone();
    let mut meta = store.meta().unwrap();
    let pal = |id: &str, name: &str, c: &str| Palette { id: id.into(), name: name.into(), colors: vec![Swatch { name: None, color: c.into() }] };
    meta.palettes = vec![pal("warm", "Cool", "#ff0000"), pal("cool", "Warm", "#0000ff")];
    store.put_meta(&meta).unwrap();

    let out = ok(&e, "library", json!({"project": p, "action": "palette", "name": "cool", "colors": ["#00ff00"]}));
    assert_eq!(out.text, "palette cool \"Warm\" · 1 colour (replaced)");
    let out = ok(&e, "library", json!({"project": p, "action": "palette_delete", "name": "cool"}));
    assert_eq!(out.text, "deleted palette cool \"Warm\"");
    let left = store.meta().unwrap().palettes;
    assert_eq!(left, vec![pal("warm", "Cool", "#ff0000")], "the palette named Cool is untouched");
    // No id matches: the name still does (any case).
    ok(&e, "library", json!({"project": p, "action": "palette_delete", "name": "cool"}));
    assert!(store.meta().unwrap().palettes.is_empty());
}

#[test]
fn items_match_an_exact_id_before_a_name() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![stage()]);
    // Item "cool" is named Warm; the item named Cool gets id cool-2 (and lists first).
    ok(&e, "library", json!({"project": p, "action": "save", "scene": "shot-01", "target": "hana", "name": "Warm", "item": "cool"}));
    let saved = ok(&e, "library", json!({"project": p, "action": "save", "scene": "shot-01", "target": "head", "name": "Cool"}));
    assert_eq!(saved.data["item"]["id"], json!("cool-2"));
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "cool", "scene": "shot-01"}));
    assert!(out.data["ids"].get("hana").is_some(), "placed the item whose id is cool: {}", out.data);
    let out = ok(&e, "library", json!({"project": p, "action": "delete", "item": "cool"}));
    assert_eq!(out.text, "deleted item cool \"Warm\"");
    // No id matches now: the name does.
    let out = ok(&e, "library", json!({"project": p, "action": "place", "item": "cool", "scene": "shot-01"}));
    assert!(out.data["ids"].get("head").is_some(), "{}", out.data);
}

#[test]
fn names_that_slug_alike_keep_their_own_items() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Lib", vec![stage()]);
    let agent = e.open_session("lib-test", CallerKind::Agent, None);
    let call = |args: serde_json::Value| {
        let out = e.call_blocking(&agent, "library", args.clone());
        assert!(!out.is_error(), "{args} failed: {}", out.text);
        out
    };
    // Agents pass target (one node) and the schema accepts it.
    let a = call(json!({"project": p, "action": "save", "scene": "shot-01", "target": "hana", "name": "ハナ"}));
    let b = call(json!({"project": p, "action": "save", "scene": "shot-01", "target": "head", "name": "カイ"}));
    let c = call(json!({"project": p, "action": "save", "scene": "shot-01", "target": "body", "name": "Hana!"}));
    let d = call(json!({"project": p, "action": "save", "scene": "shot-01", "target": "hana", "name": "Hana"}));
    let ids: Vec<String> = [&a, &b, &c, &d].iter().map(|o| o.data["item"]["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, ["item", "item-2", "hana", "hana-2"]);
    assert!([&a, &b, &c, &d].iter().all(|o| !o.text.contains("replaced")));
    // The same name (any case) replaces its own item.
    let again = call(json!({"project": p, "action": "save", "scene": "shot-01", "target": "head", "name": "カイ"}));
    assert_eq!(again.data["item"]["id"], json!("item-2"));
    assert!(again.text.contains("replaced the earlier version"), "{}", again.text);
    let again = call(json!({"project": p, "action": "save", "scene": "shot-01", "target": "hana", "name": "hana"}));
    assert_eq!(again.data["item"]["id"], json!("hana-2"));
    let list = call(json!({"project": p, "action": "list", "kind": "items"}));
    assert_eq!(list.data["items"].as_array().map(Vec::len), Some(4));
    // Placing a non-Latin item works; expect_rev and message are accepted.
    let rev = e.project(&p).unwrap().store.scene_rev("shot-01").unwrap_or_default();
    let placed = call(json!({"project": p, "action": "place", "item": "item", "scene": "shot-01", "x": 10, "y": 10, "expect_rev": rev, "message": "place ハナ"}));
    assert!(placed.data["ids"].as_object().is_some_and(|m| m.len() == 3), "{}", placed.text);

    // Palettes: distinct non-Latin names get distinct ids.
    let p1 = call(json!({"project": p, "action": "palette", "name": "夕焼け", "colors": ["#ff8800"]}));
    let p2 = call(json!({"project": p, "action": "palette", "name": "夜", "colors": ["#001133"]}));
    assert_eq!((p1.data["palette"]["id"].as_str(), p2.data["palette"]["id"].as_str()), (Some("palette"), Some("palette-2")));
    let p3 = call(json!({"project": p, "action": "palette", "name": "夜", "colors": ["#002244"]}));
    assert_eq!(p3.data["created"], json!(false));
    let list = call(json!({"project": p, "action": "list", "kind": "palettes"}));
    assert_eq!(list.data["palettes"].as_array().map(Vec::len), Some(2));
}

#[test]
fn imported_files_keep_their_kind_whatever_they_are_called() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Lib", vec![still("canvas", 1920, 1080)]);
    // A tiny 8-bit mono WAV.
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + 800).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    for v in [16u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 8000u32.to_le_bytes().to_vec(), 8000u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 8u16.to_le_bytes().to_vec()] {
        wav.extend_from_slice(&v);
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&800u32.to_le_bytes());
    wav.resize(wav.len() + 800, 128);

    // A person's name for it (no extension) does not turn it into a plain file.
    let file = dir.path().join("firefly-theme.wav");
    std::fs::write(&file, &wav).unwrap();
    let out = ok(&e, "library", json!({"project": p, "action": "import", "path": file.display().to_string(), "name": "Firefly theme"}));
    assert_eq!((out.data["kind"].as_str(), out.data["mime"].as_str(), out.data["name"].as_str()), (Some("audio"), Some("audio/wav"), Some("Firefly theme")), "{}", out.data);
    // No extension on disk either: the bytes say WAV.
    let bare = dir.path().join("theme");
    std::fs::write(&bare, &wav[..wav.len() - 1]).unwrap();
    let out = ok(&e, "library", json!({"project": p, "action": "import", "path": bare.display().to_string()}));
    assert_eq!(out.data["kind"].as_str(), Some("audio"), "{}", out.data);
    // Base64 data with a name and no mime: sniffed too.
    let b64 = base64::engine::general_purpose::STANDARD.encode(&wav[..wav.len() - 2]);
    let out = ok(&e, "library", json!({"project": p, "action": "import", "data": b64, "name": "Hum"}));
    assert_eq!(out.data["kind"].as_str(), Some("audio"), "{}", out.data);

    // What is not media is refused at path and never recorded.
    let txt = dir.path().join("notes.txt");
    std::fs::write(&txt, b"just words").unwrap();
    let (code, out) = fails(&e, "library", json!({"project": p, "action": "import", "path": txt.display().to_string(), "name": "Clip"}));
    assert_eq!(code, "invalid_argument");
    assert!(out.text.contains("notes.txt is not an image, audio or video file (text/plain)"), "{}", out.text);
    let list = ok(&e, "library", json!({"project": p, "action": "list", "kind": "assets"}));
    assert_eq!(list.data["assets"].as_array().map(Vec::len), Some(3), "{}", list.data);
}
