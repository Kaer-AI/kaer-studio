use kaer_core::geom::{path_bounds, Rect};
use kaer_engine::shapes::{parse_ink, shape_fields, shape_node, shape_nodes, BUBBLE_STYLES, SHAPE_KINDS};
use serde_json::{json, Value};

fn bounds(node: &Value) -> Rect {
    let d = node["d"].as_str().unwrap_or_else(|| panic!("no d in {node}"));
    path_bounds(d).unwrap_or_else(|| panic!("path data does not parse: {d}"))
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn subpaths(node: &Value) -> usize {
    node["d"].as_str().unwrap().matches('M').count()
}

#[test]
fn every_kind_makes_valid_path_data() {
    for kind in SHAPE_KINDS {
        let mut shape = json!({ "kind": kind, "x": 10, "y": 20 });
        if kind == "arrow" {
            shape = json!({ "kind": "arrow", "from": [0, 0], "to": [100, 50] });
        }
        let node = shape_node(&shape).unwrap_or_else(|e| panic!("{kind}: {}", e.to_line()));
        let path = if kind == "bubble" { node["children"][0].clone() } else { node.clone() };
        let b = bounds(&path);
        assert!(b.w > 1.0 && b.h > 1.0 && b.w.is_finite() && b.h.is_finite(), "{kind}: {b:?}");
        assert!(!shape_fields(kind).is_empty());
    }
}

#[test]
fn star_polygon_sparkle_heart_ring_bounds() {
    let star = shape_node(&json!({ "kind": "star", "x": 300, "y": 200, "points": 5, "r1": 60, "r2": 26, "fill": "#ffd700" })).unwrap();
    assert_eq!((star["type"].clone(), star["x"].clone(), star["y"].clone(), star["fill"].clone()), (json!("path"), json!(300), json!(200), json!("#ffd700")));
    let b = bounds(&star);
    // first tip straight up; the outer tips span 2·r1·cos 18°; the lower tips sit at r1·cos 36°
    assert!(near(b.y, -60.0, 0.002) && near(b.w, 114.127, 0.003) && near(b.y + b.h, 48.541, 0.002), "{b:?}");

    let hex = shape_node(&json!({ "kind": "polygon", "sides": 6, "r": 50 })).unwrap();
    let b = bounds(&hex);
    assert!(near(b.x, -43.301, 0.002) && near(b.y, -50.0, 0.002) && near(b.h, 100.0, 0.002), "{b:?}");

    let sparkle = shape_node(&json!({ "kind": "sparkle", "r1": 40 })).unwrap();
    let b = bounds(&sparkle);
    assert!(near(b.x, -40.0, 0.002) && near(b.w, 80.0, 0.004) && near(b.h, 80.0, 0.004), "{b:?}");

    let heart = shape_node(&json!({ "kind": "heart", "w": 200, "h": 160, "color": "#e0245e" })).unwrap();
    assert_eq!(heart["fill"], json!("#e0245e"));
    let b = bounds(&heart);
    assert!(near(b.x, -100.0, 0.01) && near(b.w, 200.0, 0.02) && near(b.y, -80.0, 0.01) && near(b.h, 160.0, 0.02), "{b:?}");

    let ring = shape_node(&json!({ "kind": "ring", "r1": 60, "r2": 48 })).unwrap();
    let b = bounds(&ring);
    assert!(near(b.x, -60.0, 0.05) && near(b.w, 120.0, 0.1), "{b:?}");
    assert_eq!(subpaths(&ring), 2);
}

#[test]
fn rays_and_lines_stay_within_their_radii() {
    let burst = json!({ "kind": "burst", "x": 960, "y": 540, "rays": 24, "r1": 120, "r2": 600, "fill": "#fff" });
    let a = shape_node(&burst).unwrap();
    assert_eq!(a, shape_node(&burst).unwrap(), "deterministic");
    let b = bounds(&a);
    assert!(b.x >= -600.01 && b.x + b.w <= 600.01 && b.w > 1000.0, "{b:?}");
    let other = shape_node(&json!({ "kind": "burst", "rays": 24, "r1": 120, "r2": 600, "seed": 7 })).unwrap();
    assert_ne!(a["d"], other["d"], "seed changes the jitter");

    let lines = shape_node(&json!({ "kind": "speed_lines", "x": 960, "y": 540, "count": 60, "r1": 300, "r2": 1200, "color": "#ffffff", "width": 3 })).unwrap();
    assert_eq!(lines["fill"], json!("#ffffff"));
    assert_eq!(subpaths(&lines), 60, "one path, one wedge per line");
    let b = bounds(&lines);
    assert!(b.x >= -1200.01 && b.x + b.w <= 1200.01 && b.w > 2000.0, "{b:?}");

    let sun = shape_node(&json!({ "kind": "sunburst", "rays": 16, "r2": 1200 })).unwrap();
    let b = bounds(&sun);
    assert!(near(b.y, -1200.0, 1.0) && b.w > 2000.0, "{b:?}");
    assert_eq!(subpaths(&sun), 16);
}

#[test]
fn arrow_runs_from_to() {
    let arrow = shape_node(&json!({ "kind": "arrow", "from": [100, 100], "to": [400, 300], "width": 6 })).unwrap();
    assert_eq!((arrow["x"].clone(), arrow["y"].clone()), (json!(100), json!(100)));
    let b = bounds(&arrow);
    assert!(b.x < 0.0 && b.x > -5.0 && b.y < 0.0 && b.y > -5.0, "{b:?}");
    assert!(near(b.x + b.w, 300.0, 0.5) && near(b.y + b.h, 200.0, 0.5), "{b:?}");
    assert_eq!(subpaths(&arrow), 1);
    let bent = shape_node(&json!({ "kind": "arrow", "from": [0, 0], "to": [300, 0], "bend": 60, "double": true })).unwrap();
    let b = bounds(&bent);
    // the control point sits 60 px to the right of travel (down for +x): the curve peaks near 30
    assert!(b.y + b.h > 25.0 && b.y > -15.0, "{b:?}");
    let e = shape_node(&json!({ "kind": "arrow", "from": [5, 5], "to": [5, 5] })).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("to"));
}

#[test]
fn bubble_is_body_plus_centred_text() {
    let node = shape_node(&json!({ "kind": "bubble", "x": 1200, "y": 160, "w": 420, "h": 160, "tail": [1100, 330], "text": "Wait for me!", "fill": "#fff", "stroke": "#111" })).unwrap();
    assert_eq!((node["type"].clone(), node["x"].clone(), node["y"].clone()), (json!("group"), json!(1200), json!(160)));
    let kids = node["children"].as_array().unwrap();
    assert_eq!(kids.len(), 2);
    let body = &kids[0];
    assert_eq!((body["type"].clone(), body["fill"].clone(), body["stroke"].clone()), (json!("path"), json!("#fff"), json!("#111")));
    assert_eq!(subpaths(body), 1, "body and tail are one path");
    let b = bounds(body);
    // the tail tip is at the scene point (1100, 330) = local (-100, 170)
    assert!(near(b.x, -100.0, 1.0) && near(b.y + b.h, 170.0, 1.0) && near(b.y, 0.0, 1.0) && near(b.x + b.w, 420.0, 1.0), "{b:?}");
    let text = &kids[1];
    assert_eq!((text["type"].clone(), text["text"].clone(), text["align"].clone(), text["x"].clone()), (json!("text"), json!("Wait for me!"), json!("middle"), json!(210)));
    let size = text["size"].as_f64().unwrap();
    assert!((8.0..=160.0).contains(&size), "{size}");

    for style in BUBBLE_STYLES {
        let node = shape_node(&json!({ "kind": "bubble", "style": style, "w": 300, "h": 140 })).unwrap();
        let body = &node["children"][0];
        let b = bounds(body);
        assert!(b.w >= 0.8 * 300.0 && b.h >= 0.8 * 140.0, "{style}: {b:?}");
        assert_eq!(node["children"].as_array().unwrap().len(), 1, "{style}: no text node without text");
        let tailless = shape_node(&json!({ "kind": "bubble", "style": style, "w": 300, "h": 140, "tail": false })).unwrap();
        let tb = bounds(&tailless["children"][0]);
        assert!(tb.y + tb.h <= 140.0 * 1.15, "{style}: no tail below the body: {tb:?}");
    }
}

#[test]
fn errors_name_the_field() {
    let e = shape_nodes(&[json!({ "kind": "star" }), json!({ "kind": "star", "r1": -5 })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("shapes[1].r1"));
    let e = shape_nodes(&[json!({ "kind": "hexagonn" })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("shapes[0].kind"));
    let e = shape_node(&json!({ "kind": "ring", "r1": 40, "r2": 50 })).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("r2"));
    let e = shape_node(&json!({ "kind": "bubble", "style": "whisper" })).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("style"));
    let e = shape_node(&json!({ "kind": "polygon", "points": 5 })).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("points"));
    assert!(e.hint.unwrap_or_default().contains("sides"));
    let e = shape_node(&json!({ "kind": "star", "opacity": "high" })).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("opacity"));
    // node props pass through, validated
    let n = shape_node(&json!({ "kind": "star", "opacity": 0.5, "name": "gold star", "id": "star-1" })).unwrap();
    assert_eq!((n["opacity"].clone(), n["name"].clone(), n["id"].clone()), (json!(0.5), json!("gold star"), json!("star-1")));
}

#[test]
fn ink_strokes_resolve_options() {
    let strokes = parse_ink(&[json!({ "points": [[100, 200, 0.4], [140, 210, 0.9], [190, 260, 0.6]], "size": 8, "color": "#1a1a1a", "taper": 0.6 })]).unwrap();
    let s = &strokes[0];
    assert_eq!((s.points.len(), s.size, s.color.as_str(), s.simulate_pressure), (3, 8.0, "#1a1a1a", false));
    assert_eq!(s.points[1], [140.0, 210.0, 0.9]);
    let len = s.length();
    assert!(near(s.taper_start, 0.3 * len, 1e-9) && near(s.taper_end, 0.3 * len, 1e-9));
    let node = s.node("M0 0 L1 0 L1 1 Z");
    assert_eq!((node["type"].clone(), node["fill"].clone()), (json!("path"), json!("#1a1a1a")));

    let s = &parse_ink(&[json!({ "points": [[0, 0], [10, 0]], "taper_start": 4, "opacity": 0.5 })]).unwrap()[0];
    assert!(s.simulate_pressure && s.points[0][2] < 0.0);
    assert_eq!((s.taper_start, s.taper_end), (4.0, 0.0));
    assert_eq!(s.node("M0 0")["opacity"], json!(0.5));

    let e = parse_ink(&[json!({ "points": [[0, 0]] }), json!({ "points": [[0, 0], [1]] })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ink[1].points[1]"));
    let e = parse_ink(&[json!({ "points": [[0, 0]], "thinning": 2 })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ink[0].thinning"));
    let e = parse_ink(&[json!({ "points": [[0, 0]], "brush": "round" })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("ink[0].brush"));
}

/// The fill of a shape's node (a bubble's body).
fn fill_of(node: &serde_json::Value) -> serde_json::Value {
    match node["type"].as_str() {
        Some("group") => node["children"][0]["fill"].clone(),
        _ => node["fill"].clone(),
    }
}

#[test]
fn every_kind_takes_fill_and_the_old_names_still_work() {
    for kind in kaer_engine::shapes::SHAPE_KINDS {
        let base = match kind {
            "arrow" => json!({ "kind": kind, "from": [0, 0], "to": [100, 0] }),
            _ => json!({ "kind": kind }),
        };
        let with = |k: &str, v: serde_json::Value| {
            let mut s = base.clone();
            s[k] = v;
            shape_node(&s).unwrap_or_else(|e| panic!("{kind} {k}: {}", e.to_line()))
        };
        assert_eq!(fill_of(&with("fill", json!("#ffffff"))), json!("#ffffff"), "{kind} fill");
        assert_eq!(fill_of(&with("color", json!("#ff0000"))), json!("#ff0000"), "{kind} color");
        // a gradient fill passes as a node prop
        assert_eq!(fill_of(&with("fill", json!({"type": "linear", "stops": [[0, "#000"], [1, "#fff"]]})))["type"], json!("linear"), "{kind}");
        // two names for one field must agree
        let mut both = base.clone();
        both["fill"] = json!("#fff");
        both["color"] = json!("#000");
        assert_eq!(shape_node(&both).unwrap_err().at.as_deref(), Some("color"), "{kind}");
    }
    // lines: stroke is the line colour, stroke_width its width (a stroke object too)
    let a = shape_node(&json!({ "kind": "arrow", "from": [0, 0], "to": [300, 0], "stroke": "#e33", "stroke_width": 10 })).unwrap();
    let b = shape_node(&json!({ "kind": "arrow", "from": [0, 0], "to": [300, 0], "color": "#e33", "width": 10 })).unwrap();
    assert_eq!(a, b);
    let c = shape_node(&json!({ "kind": "arrow", "from": [0, 0], "to": [300, 0], "stroke": {"color": "#e33", "width": 10} })).unwrap();
    assert_eq!(a, c);
    let l = shape_node(&json!({ "kind": "speed_lines", "count": 8, "stroke": "#fff", "stroke_width": 2 })).unwrap();
    assert_eq!(l, shape_node(&json!({ "kind": "speed_lines", "count": 8, "fill": "#fff", "width": 2 })).unwrap());
    // other kinds keep stroke as their outline
    let star = shape_node(&json!({ "kind": "star", "fill": "#ffd700", "stroke": "#111" })).unwrap();
    assert_eq!((star["fill"].clone(), star["stroke"].clone()), (json!("#ffd700"), json!("#111")));
    // errors list the fields, fill and its aliases included
    let e = shape_node(&json!({ "kind": "sparkle", "sides": 3 })).unwrap_err();
    let hint = e.hint.unwrap();
    assert!(hint.contains("sparkle fields: x, y, points, r1, r2, rotation, fill (or color)"), "{hint}");
    let e = shape_node(&json!({ "kind": "arrow", "from": [0, 0], "to": [1, 1], "sides": 3 })).unwrap_err();
    assert!(e.hint.unwrap().contains("stroke_width (= width), fill (or color, stroke)"));
}
