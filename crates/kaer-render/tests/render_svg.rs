//! scene_svg: structure, determinism and usvg compatibility of every feature.

mod render_support;

use kaer_core::Cel;
use kaer_render::svg::{layer_version, scene_svg_ext, SvgExtras};
use kaer_render::{scene_svg, SvgOptions};
use render_support::{add, scene};
use resvg::usvg;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};

/// A scene that uses every node type and style feature.
fn kitchen_sink() -> kaer_core::Scene {
    let mut s = scene(640, 360);
    s.camera.zoom = 1.25;
    s.camera.x = 300.0;
    add(&mut s, None, json!({"id":"sky","type":"rect","w":640,"h":360,"parallax":0.2,
        "fill":{"type":"linear","stops":[[0,"#ffb88c"],[1,"#2b1d4d80"]]}}));
    add(&mut s, None, json!({"id":"sun","type":"ellipse","x":500,"y":80,"rx":40,"ry":40,"blur":3,
        "fill":{"type":"radial","units":"user","cx":0,"cy":0,"r":40,"spread":"reflect","stops":[[0,"#fff"],{"offset":1,"color":"#ffd27a00"}]}}));
    add(&mut s, None, json!({"id":"hill","type":"path","d":"M0 300 C 100 200 300 200 640 300 L640 360 L0 360 Z",
        "fill_rule":"evenodd","fill":"hsl(120, 40%, 30%)","stroke":{"color":"#102010","width":3,"cap":"square","join":"bevel","dash":[8,4],"dash_offset":2}}));
    add(&mut s, None, json!({"id":"card","type":"rect","x":40,"y":40,"w":200,"h":120,"r":16,"fill":"#ffffffcc",
        "shadow":{"dx":0,"dy":6,"blur":12,"color":"#00000066"},"opacity":0.9,"blend":"multiply","rotate":-5,"scale_x":1.1,"scale_y":1.1}));
    add(&mut s, None, json!({"id":"title","type":"text","x":60,"y":60,"text":"Hello <World> & \"friends\"\nsecond line",
        "font":"Inter, \"Helvetica Neue\", sans-serif","size":24,"weight":700,"italic":true,"align":"middle","letter_spacing":1.5,"line_height":1.4,"fill":"#222"}));
    add(&mut s, None, json!({"id":"photo","type":"image","asset":"0123456789abcdef0123456789abcdef","x":300,"y":200,"w":120,"h":90}));
    add(&mut s, None, json!({"id":"ink","type":"paint","w":256,"h":256,"cel":0,"cels":[{"id":"c1","tiles":{"0,0":"aa"}}]}));
    add(&mut s, None, json!({"id":"mouth","type":"group","switch":"open","x":100,"y":250}));
    add(&mut s, Some("mouth"), json!({"id":"m-closed","name":"closed","type":"rect","w":20,"h":4,"fill":"#000"}));
    add(&mut s, Some("mouth"), json!({"id":"m-open","name":"open","type":"ellipse","rx":10,"ry":8,"fill":"#000"}));
    add(&mut s, None, json!({"id":"eye","type":"group","mask":true,"x":400,"y":250}));
    add(&mut s, Some("eye"), json!({"id":"eye-shape","type":"ellipse","rx":30,"ry":15,"fill":"#fff"}));
    add(&mut s, Some("eye"), json!({"id":"pupil","type":"ellipse","x":10,"rx":12,"ry":12,"fill":"#333","stroke":"#000"}));
    add(&mut s, None, json!({"id":"subtitle","type":"text","x":320,"y":330,"text":"pinned","parallax":0,"size":16,"fill":"#fff","align":"end"}));
    add(&mut s, None, json!({"id":"ghost","type":"rect","w":10,"h":10,"visible":false,"fill":"red"}));
    s
}

fn all_on() -> SvgOptions {
    SvgOptions { node_attrs: true, grid: Some(100.0), ..SvgOptions::default() }
}

fn parse(svg: &str) -> usvg::Tree {
    usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap_or_else(|e| panic!("usvg rejected the SVG: {e}\n{svg}"))
}

#[test]
fn every_feature_parses_with_usvg() {
    let s = kitchen_sink();
    for opts in [
        all_on(),
        SvgOptions::default(),
        SvgOptions { camera: false, background: false, ..all_on() },
        SvgOptions { region: Some([100.0, 50.0, 200.0, 100.0]), ..all_on() },
        SvgOptions { asset_prefix: Some("/assets/p/".into()), layer_prefix: Some("/layers/p/s/".into()), ..all_on() },
    ] {
        let svg = scene_svg(&s, &opts);
        let tree = parse(&svg);
        assert!(tree.root().has_children());
    }
}

#[test]
fn output_is_deterministic() {
    let s = kitchen_sink();
    assert_eq!(scene_svg(&s, &all_on()), scene_svg(&s, &all_on()));
}

#[test]
fn node_attrs_mark_drawn_nodes_only() {
    let s = kitchen_sink();
    let svg = scene_svg(&s, &all_on());
    for id in ["sky", "sun", "hill", "card", "title", "photo", "ink", "mouth", "m-open", "eye", "eye-shape", "pupil", "subtitle"] {
        assert!(svg.contains(&format!("id=\"n-{id}\" data-node=\"{id}\"")), "missing {id}");
    }
    assert!(!svg.contains("n-ghost"), "invisible node drawn");
    assert!(!svg.contains("n-m-closed"), "switch drew an unselected child");
    let plain = scene_svg(&s, &SvgOptions::default());
    assert!(!plain.contains("data-node"));
}

#[test]
fn def_ids_are_unique_and_prefixed() {
    let s = kitchen_sink();
    let svg = scene_svg_ext(&s, &all_on(), &SvgExtras { def_prefix: "f3".into(), ..SvgExtras::default() });
    let mut seen = HashSet::new();
    for part in svg.split(" id=\"").skip(1) {
        let id = &part[..part.find('"').unwrap()];
        assert!(seen.insert(id.to_string()), "duplicate id {id}");
    }
    assert!(svg.contains("id=\"f3g1\""), "gradient id");
    assert!(svg.contains("<mask id=\"f3m"), "mask id");
    assert!(svg.contains("<filter id=\"f3f"), "filter id");
}

#[test]
fn text_is_escaped_and_split_into_lines() {
    let s = kitchen_sink();
    let svg = scene_svg(&s, &all_on());
    assert!(svg.contains("Hello &lt;World&gt; &amp; &quot;friends&quot;"));
    assert!(svg.contains("font-family=\"Inter, &quot;Helvetica Neue&quot;, sans-serif\""));
    // first baseline at 0.8 em, second one line-height lower
    assert!(svg.contains("<tspan x=\"0\" y=\"19.2\">"), "{svg}");
    assert!(svg.contains("<tspan x=\"0\" y=\"52.8\">second line</tspan>"));
    assert!(svg.contains("text-anchor=\"middle\""));
    assert!(svg.contains("font-weight=\"700\"") && svg.contains("font-style=\"italic\""));
    assert!(svg.contains("letter-spacing=\"1.5\""));
}

#[test]
fn reveal_hides_the_rest_of_the_text_in_place() {
    let mut s = scene(400, 200);
    add(&mut s, None, json!({"id":"t","type":"text","x":200,"y":20,"text":"Hello\nWorld","size":20,"align":"middle","fill":"#000"}));
    let full = scene_svg(&s, &SvgOptions::default());
    let with = |reveal: serde_json::Value| {
        let mut t = s.clone();
        kaer_core::props::set(t.nodes.get_mut("t").expect("text node"), "reveal", reveal).expect("reveal is a text prop");
        scene_svg(&t, &SvgOptions::default())
    };
    // unset, null or covering every character: the SVG is exactly as without reveal
    for r in [json!(null), json!(10), json!(25.5)] {
        assert_eq!(with(r.clone()), full, "reveal {r}");
    }
    // the full text is laid out; what is not shown yet keeps its advance, hidden
    let svg = with(json!(7.9));
    assert!(svg.contains("<tspan x=\"0\" y=\"16\">Hello</tspan>"), "{svg}");
    assert!(svg.contains("<tspan x=\"0\" y=\"40\">Wo<tspan visibility=\"hidden\">rld</tspan></tspan>"), "{svg}");
    let svg = with(json!(3));
    assert!(svg.contains(">Hel<tspan visibility=\"hidden\">lo</tspan></tspan>"), "{svg}");
    assert!(svg.contains("<tspan x=\"0\" y=\"40\" visibility=\"hidden\">World</tspan>"), "{svg}");
    let svg = with(json!(5));
    assert!(svg.contains(">Hello</tspan><tspan x=\"0\" y=\"40\" visibility=\"hidden\">World</tspan>"), "{svg}");
    for r in [json!(0), json!(-2)] {
        let svg = with(r);
        assert_eq!(svg.matches("visibility=\"hidden\"").count(), 2, "{svg}");
        assert!(svg.contains("visibility=\"hidden\">Hello</tspan>") && svg.contains("visibility=\"hidden\">World</tspan>"));
    }
    parse(&with(json!(3)));
}

#[test]
fn hrefs_follow_prefixes() {
    let s = kitchen_sink();
    let svg = scene_svg(&s, &SvgOptions::default());
    assert!(svg.contains("href=\"kaer:asset/0123456789abcdef0123456789abcdef\""));
    assert!(svg.contains("href=\"kaer:layer/ink/0\""));
    let svg = scene_svg(&s, &SvgOptions { asset_prefix: Some("/assets/p/".into()), layer_prefix: Some("/layers/p/s/".into()), ..SvgOptions::default() });
    assert!(svg.contains("href=\"/assets/p/0123456789abcdef0123456789abcdef\""));
    let mut tiles = BTreeMap::new();
    tiles.insert("0,0".to_string(), "aa".to_string());
    let v = layer_version(256, 256, &Cel { id: "c1".into(), tiles });
    assert_eq!(v.len(), 16);
    assert!(svg.contains(&format!("href=\"/layers/p/s/ink/0?v={v}\"")), "{svg}");
}

#[test]
fn camera_wraps_roots_by_parallax() {
    let mut s = scene(200, 100);
    add(&mut s, None, json!({"id":"a","type":"rect","w":10,"h":10,"fill":"#f00"}));
    add(&mut s, None, json!({"id":"b","type":"rect","w":10,"h":10,"fill":"#f00","parallax":0}));
    // identity camera: no wrappers at all
    let svg = scene_svg(&s, &SvgOptions::default());
    assert!(!svg.contains("<g transform"), "{svg}");
    s.camera.x += 50.0;
    let svg = scene_svg(&s, &SvgOptions::default());
    assert_eq!(svg.matches("<g transform=\"translate(-50 0)\">").count(), 1, "{svg}");
    // camera off: no wrapper even when the camera moved
    let svg = scene_svg(&s, &SvgOptions { camera: false, ..SvgOptions::default() });
    assert!(!svg.contains("<g transform"), "{svg}");
}

#[test]
fn background_region_and_override() {
    let mut s = scene(200, 100);
    s.background = Some("tomato".into());
    let svg = scene_svg(&s, &SvgOptions { region: Some([10.0, 20.0, 30.0, 40.0]), ..SvgOptions::default() });
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"30\" height=\"40\" viewBox=\"10 20 30 40\">"), "{svg}");
    assert!(svg.contains("<rect x=\"10\" y=\"20\" width=\"30\" height=\"40\" fill=\"#ff6347\"/>"), "{svg}");
    let svg = scene_svg_ext(&s, &SvgOptions::default(), &SvgExtras { background_color: Some("#00000080".into()), ..SvgExtras::default() });
    assert!(svg.contains("fill=\"#000000\" fill-opacity=\"0.502\""), "{svg}");
    let svg = scene_svg(&s, &SvgOptions { background: false, ..SvgOptions::default() });
    assert!(!svg.contains("<rect"));
    s.background = None;
    let svg = scene_svg(&s, &SvgOptions::default());
    assert!(!svg.contains("<rect"));
}

#[test]
fn fill_defaults_and_stroke_attrs() {
    let mut s = scene(100, 100);
    add(&mut s, None, json!({"id":"a","type":"rect","w":10,"h":10,"stroke":{"color":"#00f","width":4}}));
    let svg = scene_svg(&s, &SvgOptions::default());
    assert!(svg.contains("<rect width=\"10\" height=\"10\" fill=\"none\" stroke=\"#0000ff\" stroke-width=\"4\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"), "{svg}");
}

#[test]
fn malformed_scenes_do_not_break_the_document() {
    let mut s = scene(100, 100);
    add(&mut s, None, json!({"id":"loop","type":"group"}));
    // a cycle: the group contains itself
    s.nodes.get_mut("loop").unwrap().children.push("loop".into());
    s.roots.push("missing".into());
    add(&mut s, None, json!({"id":"bad","type":"rect","w":-5,"h":10,"fill":"not-a-colour"}));
    add(&mut s, None, json!({"id":"ctl","type":"text","text":"a\u{1}b","fill":"#000"}));
    let svg = scene_svg(&s, &SvgOptions { node_attrs: true, ..SvgOptions::default() });
    parse(&svg);
}
