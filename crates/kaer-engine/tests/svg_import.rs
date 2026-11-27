use kaer_core::error::ErrorCode;
use kaer_core::geom::path_bounds;
use kaer_core::ids::valid_id;
use kaer_engine::svg_import::{import_svg, set_asset, ImportOptions, SvgImport};
use serde_json::{json, Value};
use std::collections::HashSet;

const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn sample() -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" id="Poster" viewBox="0 0 400 300" width="800" height="600">
  <defs>
    <linearGradient id="sky-grad" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#ffb88c"/>
      <stop offset="1" stop-color="#2b1d4d" stop-opacity="0.5"/>
    </linearGradient>
    <radialGradient id="sun-grad" cx="200" cy="100" r="40" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#fff7c0"/>
      <stop offset="1" stop-color="#ffcf70"/>
    </radialGradient>
    <clipPath id="frame"><rect x="10" y="10" width="380" height="280"/></clipPath>
  </defs>
  <style>.caption {{ font-family: Georgia, serif; font-weight: bold; }}</style>
  <rect id="sky" width="400" height="300" fill="url(#sky-grad)"/>
  <g id="scenery" transform="translate(10 20)" opacity="0.8">
    <circle id="sun" cx="190" cy="80" r="40" fill="url(#sun-grad)"/>
    <g id="hills" transform="scale(2)">
      <path id="hill" d="M0 100 L50 60 L100 100 Z" fill="#335533" stroke="#112211" stroke-width="2"
            stroke-linecap="round" stroke-linejoin="bevel" stroke-dasharray="4 2"/>
    </g>
  </g>
  <g clip-path="url(#frame)">
    <rect id="border" x="0" y="0" width="400" height="300" fill="none" stroke="#000" stroke-width="30"/>
  </g>
  <text id="title" x="200" y="40" font-size="24" text-anchor="middle" fill="#222">Hello <tspan>world</tspan></text>
  <text class="caption" x="20" y="260" font-size="12"><tspan x="20" y="260">Line one</tspan><tspan x="20" y="276">Line two</tspan></text>
  <image id="photo" x="300" y="200" width="40" height="40" xlink:href="data:image/png;base64,{PNG_1X1}"/>
</svg>"##
    )
}

fn import(svg: &str) -> SvgImport {
    import_svg(svg, &ImportOptions::default()).unwrap_or_else(|e| panic!("{}", e.to_line()))
}

/// Every node in the tree (the root first).
fn all(node: &Value) -> Vec<&Value> {
    let mut out = vec![node];
    if let Some(kids) = node["children"].as_array() {
        for k in kids {
            out.extend(all(k));
        }
    }
    out
}

fn by_name<'a>(root: &'a Value, name: &str) -> &'a Value {
    all(root).into_iter().find(|n| n["name"] == json!(name)).unwrap_or_else(|| panic!("no node named {name} in {root:#}"))
}

fn of_type<'a>(root: &'a Value, ty: &str) -> Vec<&'a Value> {
    all(root).into_iter().filter(|n| n["type"] == json!(ty)).collect()
}

fn near(a: &Value, b: f64) -> bool {
    a.as_f64().is_some_and(|a| (a - b).abs() < 1e-3)
}

#[test]
fn sample_maps_onto_editable_nodes() {
    let opts = ImportOptions { x: 100.0, y: 50.0, scale: 0.5, reserved_ids: vec!["sky".into()], ..ImportOptions::default() };
    let out = import_svg(&sample(), &opts).unwrap_or_else(|e| panic!("{}", e.to_line()));
    let root = &out.node;
    assert_eq!(out.size, [800.0, 600.0]);
    assert_eq!((root["type"].clone(), root["id"].clone(), root["name"].clone()), (json!("group"), json!("poster"), json!("Poster")));
    assert_eq!((root["x"].clone(), root["y"].clone(), root["scale"].clone()), (json!(100), json!(50), json!(0.5)));
    assert_eq!(root["children"].as_array().unwrap().len(), 6, "{root:#}");
    assert_eq!(out.nodes, all(root).len());

    // ids: explicit, valid, unique, avoiding the scene's
    let ids: Vec<&str> = all(root).iter().map(|n| n["id"].as_str().expect("every node has an id")).collect();
    assert!(ids.iter().all(|id| valid_id(id)), "{ids:?}");
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len(), "{ids:?}");
    assert!(!ids.contains(&"sky"));

    // sky: viewBox ×2 baked into the path, bounding-box gradient → user units
    let sky = by_name(root, "sky");
    assert_eq!(sky["id"], json!("sky-2"));
    let b = path_bounds(sky["d"].as_str().unwrap()).unwrap();
    assert_eq!((b.x, b.y, b.w, b.h), (0.0, 0.0, 800.0, 600.0));
    assert_eq!(
        sky["fill"],
        json!({"type": "linear", "units": "user", "spread": "pad", "x1": 0, "y1": 0, "x2": 0, "y2": 600, "stops": [[0, "#ffb88c"], [1, "#2b1d4d80"]]})
    );

    // groups keep ids, names and opacity; transforms are baked
    let scenery = by_name(root, "scenery");
    assert_eq!((scenery["type"].clone(), scenery["opacity"].clone()), (json!("group"), json!(0.8)));
    assert!(scenery.get("x").is_none() && scenery.get("transform").is_none());
    let sun = by_name(root, "sun");
    let b = path_bounds(sun["d"].as_str().unwrap()).unwrap();
    assert!((b.x - 320.0).abs() < 0.01 && (b.y - 120.0).abs() < 0.01 && (b.w - 160.0).abs() < 0.01, "{b:?}");
    let fill = &sun["fill"];
    assert_eq!((fill["type"].clone(), fill["units"].clone()), (json!("radial"), json!("user")));
    assert!(near(&fill["cx"], 420.0) && near(&fill["cy"], 240.0) && near(&fill["r"], 80.0) && near(&fill["fx"], 420.0), "{fill}");

    let hills = by_name(root, "hills");
    let hill = &hills["children"][0];
    assert_eq!((hill["name"].clone(), hill["fill"].clone()), (json!("hill"), json!("#335533")));
    assert_eq!(hill["d"], json!("M20 440 L220 280 L420 440 Z"));
    assert_eq!(hill["stroke"], json!({"color": "#112211", "width": 8, "cap": "round", "join": "bevel", "dash": [16, 8]}));

    // clip-path → mask group whose first child is the white clip shape
    let masked = all(root).into_iter().find(|n| n["mask"] == json!(true)).expect("a mask group");
    let kids = masked["children"].as_array().unwrap();
    assert_eq!(kids[0]["name"], json!("clip"));
    let clip_shape = &kids[0]["children"][0];
    assert_eq!(clip_shape["fill"], json!("#ffffff"));
    let b = path_bounds(clip_shape["d"].as_str().unwrap()).unwrap();
    assert_eq!((b.x, b.y, b.w, b.h), (20.0, 20.0, 760.0, 560.0));
    let border = &kids[1];
    assert_eq!((border["name"].clone(), border["fill"].clone(), border["stroke"]["width"].clone()), (json!("border"), json!("none"), json!(60)));

    // text → text nodes (top of the first line = baseline − 0.8 em), uniform scale folded into size
    let title = by_name(root, "title");
    assert_eq!(title["type"], json!("text"));
    assert_eq!(title["text"], json!("Hello world"));
    assert_eq!((title["align"].clone(), title["fill"].clone(), title["size"].clone()), (json!("middle"), json!("#222222"), json!(48)));
    assert!(near(&title["x"], 400.0) && near(&title["y"], 41.6), "{title}");
    let texts = of_type(root, "text");
    assert_eq!(texts.len(), 2);
    let caption = texts.iter().find(|t| t["text"] == json!("Line one\nLine two")).expect("two-line caption");
    assert_eq!((caption["font"].clone(), caption["weight"].clone(), caption["size"].clone()), (json!("Georgia, serif"), json!(700), json!(24)));
    assert!(near(&caption["x"], 40.0) && near(&caption["y"], 500.8) && near(&caption["line_height"], 1.333), "{caption}");

    // the embedded PNG → an image node + side list entry
    let photo = by_name(root, "photo");
    assert_eq!((photo["type"].clone(), photo["asset"].clone()), (json!("image"), json!("")));
    assert!(near(&photo["x"], 600.0) && near(&photo["y"], 400.0) && near(&photo["w"], 80.0) && near(&photo["h"], 80.0), "{photo}");
    assert_eq!(out.images.len(), 1);
    assert_eq!((out.images[0].node_id.as_str(), out.images[0].mime.as_str()), (photo["id"].as_str().unwrap(), "image/png"));
    assert!(out.images[0].data.starts_with(b"\x89PNG"));

    let mut node = out.node.clone();
    assert!(set_asset(&mut node, "photo", "0123456789abcdef0123456789abcdef"));
    assert_eq!(by_name(&node, "photo")["asset"], json!("0123456789abcdef0123456789abcdef"));
    assert!(!set_asset(&mut node, "sky-2", "x"), "only image nodes take assets");
    assert!(!set_asset(&mut node, "nope", "x"));

    // deterministic
    assert_eq!(import_svg(&sample(), &opts).unwrap(), out);
}

#[test]
fn opacity_and_blend_go_on_the_element_not_a_wrapper_group() {
    let out = import(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <rect id="post-l" width="10" height="80" fill="#333"/>
            <rect id="post-l-shade" width="4" height="80" fill="#000" opacity="0.8"/>
            <circle id="lamp" cx="50" cy="10" r="8" fill="#ff0" opacity="0.5" transform="translate(5 0)"/>
            <path id="glow" d="M0 0 L10 10 L0 10 Z" fill="#fff" opacity="0.3" style="mix-blend-mode:screen"/>
            <g opacity="0.5"><rect id="inner" width="5" height="5" fill="red" opacity="0.5"/></g>
            <image id="pic" width="4" height="4" opacity="0.4" href="data:image/png;base64,{PNG_1X1}"/>
            <g opacity="0.7"><rect id="a" width="5" height="5" fill="red"/><rect id="b" x="2" width="5" height="5" fill="blue"/></g>
        </svg>"##
    ));
    let root = &out.node;
    let kids: Vec<&str> = root["children"].as_array().unwrap().iter().map(|k| k["id"].as_str().unwrap()).collect();
    assert_eq!(kids, ["post-l", "post-l-shade", "lamp", "glow", "inner", "pic", "group"], "{root:#}");
    assert_eq!(out.nodes, 10, "root + 6 elements + one real group of 2");
    let get = |id: &str| all(root).into_iter().find(|n| n["id"] == json!(id)).unwrap_or_else(|| panic!("no {id} in {root:#}"));
    assert!(get("post-l").get("opacity").is_none());
    assert_eq!(get("post-l-shade")["opacity"], json!(0.8));
    assert_eq!(get("lamp")["opacity"], json!(0.5));
    let b = path_bounds(get("lamp")["d"].as_str().unwrap()).unwrap();
    assert!((b.x - 47.0).abs() < 0.01, "the transform is still baked: {b:?}");
    assert_eq!((get("glow")["opacity"].clone(), get("glow")["blend"].clone()), (json!(0.3), json!("screen")));
    assert_eq!(get("inner")["opacity"], json!(0.25), "a group's opacity multiplies into its only child");
    assert_eq!((get("pic")["type"].clone(), get("pic")["opacity"].clone()), (json!("image"), json!(0.4)));
    // Several children: group opacity is not per-child opacity, so the group stays.
    let g = get("group");
    assert_eq!((g["opacity"].clone(), g["children"].as_array().unwrap().len()), (json!(0.7), 2));
    assert!(get("a").get("opacity").is_none());
}

#[test]
fn a_blend_inside_a_faded_or_blended_group_stays_isolated() {
    // A group's opacity or blend isolates the blend inside it (it mixes only with
    // the group's own content), so moving both onto the rect would change the look.
    let out = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <g opacity="0.5"><rect id="mul" width="10" height="10" fill="red" style="mix-blend-mode:multiply"/></g>
            <g style="mix-blend-mode:screen"><rect id="scr" width="10" height="10" fill="blue" style="mix-blend-mode:multiply"/></g>
        </svg>"##,
    );
    let root = &out.node;
    let kids = root["children"].as_array().unwrap();
    assert_eq!(kids.len(), 2, "{root:#}");
    let (faded, screened) = (&kids[0], &kids[1]);
    assert_eq!((faded["type"].clone(), faded["opacity"].clone(), faded.get("blend")), (json!("group"), json!(0.5), None), "{root:#}");
    let mul = &faded["children"][0];
    assert_eq!((mul["id"].clone(), mul["blend"].clone(), mul.get("opacity")), (json!("mul"), json!("multiply"), None), "{root:#}");
    assert_eq!((screened["type"].clone(), screened["blend"].clone()), (json!("group"), json!("screen")), "{root:#}");
    assert_eq!((screened["children"][0]["id"].clone(), screened["children"][0]["blend"].clone()), (json!("scr"), json!("multiply")));
}

#[test]
fn text_through_use_percentages_and_baselines() {
    let out = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 200 100">
            <defs><g id="label"><text x="0" y="10" font-size="10" fill="#c00">Hi</text></g></defs>
            <use xlink:href="#label" x="5" y="5"/>
            <use xlink:href="#label" x="50" y="5"/>
            <text x="50%" y="50%" text-anchor="middle" dominant-baseline="middle" font-size="20">Mid</text>
            <text x="10" y="90" transform="rotate(90 10 90)" font-size="10">Up</text>
        </svg>"##,
    );
    let texts = of_type(&out.node, "text");
    assert_eq!(texts.len(), 4, "{:#}", out.node);
    let his: Vec<&&Value> = texts.iter().filter(|t| t["text"] == json!("Hi")).collect();
    assert_eq!(his.len(), 2, "both <use> copies become text nodes");
    let mut xs: Vec<f64> = his.iter().map(|t| t["x"].as_f64().unwrap()).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs, [5.0, 50.0]);
    assert!(his.iter().all(|t| near(&t["y"], 7.0) && t["fill"] == json!("#cc0000")));
    let mid = texts.iter().find(|t| t["text"] == json!("Mid")).unwrap();
    assert!(near(&mid["x"], 100.0) && near(&mid["y"], 41.0) && mid["align"] == json!("middle"), "{mid}");
    let up = texts.iter().find(|t| t["text"] == json!("Up")).unwrap();
    assert!(near(&up["rotate"], 90.0) && up["pivot"] == json!([0, 0]), "{up}");
    // the text's top-left (10, 82) turns about (10, 90): → (18, 90)
    assert!(near(&up["x"], 18.0) && near(&up["y"], 90.0), "{up}");
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

#[test]
fn unsupported_features_warn() {
    let out = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <defs>
              <filter id="soft"><feGaussianBlur stdDeviation="2"/></filter>
              <mask id="m"><rect width="50" height="100" fill="#fff"/></mask>
              <path id="curve" d="M10 50 Q50 0 90 50"/>
            </defs>
            <rect width="40" height="40" fill="red" filter="url(#soft)"/>
            <rect x="50" width="40" height="40" fill="blue" mask="url(#m)"/>
            <text font-size="8"><textPath href="#curve">Along the curve</textPath></text>
            <image x="0" y="60" width="10" height="10" href="https://example.com/a.png"/>
        </svg>"##,
    );
    let all_warnings = out.warnings.join("\n");
    for needle in ["filters", "masks", "text on a path", "external image"] {
        assert!(all_warnings.contains(needle), "missing {needle:?} in {all_warnings}");
    }
    assert!(out.images.is_empty());
    assert_eq!(of_type(&out.node, "text").len(), 1, "approximated as a text node without fonts");

    let out = import_svg(
        "<svg xmlns='http://www.w3.org/2000/svg'><text y='20'>hi</text></svg>",
        &ImportOptions { text_as_paths: true, ..ImportOptions::default() },
    )
    .unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("text_as_paths needs fonts")), "{:?}", out.warnings);
}

#[test]
fn near_svg_input_is_accepted() {
    // no xmlns, fragment, undeclared xlink, chatter around the markup, HTML entity
    let out = import("<svg viewBox='0 0 10 10'><rect width='10' height='10' fill='red'/></svg>");
    assert_eq!(of_type(&out.node, "path").len(), 1);
    let out = import("<circle cx='5' cy='5' r='5' fill='blue'/>");
    assert_eq!(of_type(&out.node, "path")[0]["fill"], json!("#0000ff"));
    let out = import(
        "<svg xmlns='http://www.w3.org/2000/svg'><defs><rect id='r' width='5' height='5'/></defs><use xlink:href='#r' x='2'/></svg>",
    );
    let b = path_bounds(of_type(&out.node, "path")[0]["d"].as_str().unwrap()).unwrap();
    assert_eq!((b.x, b.w), (2.0, 5.0));
    let out = import("Sure! Here it is:\n```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\"><text y=\"20\">a&nbsp;b</text></svg>\n```\nEnjoy.");
    assert_eq!(of_type(&out.node, "text")[0]["text"], json!("a\u{a0}b"));
}

#[test]
fn junk_is_an_error_not_a_panic() {
    let deep = format!("<svg>{}{}</svg>", "<g>".repeat(300), "</g>".repeat(300));
    let cases: [String; 10] = [
        String::new(),
        "   ".into(),
        "not svg at all".into(),
        "<svg><path d='M0 0 L10 10' stroke='red'/>".into(),
        "<svg xmlns='http://www.w3.org/2000/svg'></svg>".into(),
        "<svg xmlns='http://www.w3.org/2000/svg'><path d='garbage'/></svg>".into(),
        "<svg width='0' height='0'><rect width='5' height='5'/></svg>".into(),
        "\u{0}\u{1}<<<>>>&&&".into(),
        "<svg><text>&bogus;</text></svg>".into(),
        deep,
    ];
    for svg in cases {
        let e = import_svg(&svg, &ImportOptions::default()).expect_err(&svg);
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{svg}: {}", e.to_line());
        assert_eq!(e.at.as_deref(), Some("svg"), "{svg}: {}", e.to_line());
        assert!(e.hint.is_some(), "{svg}: {}", e.to_line());
    }
    let e = import_svg("<svg/>", &ImportOptions { scale: 0.0, ..ImportOptions::default() }).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("scale"));
}

#[test]
fn unstyled_text_is_outlined_in_the_family_a_text_node_draws_in() {
    let renderer = kaer_render::Renderer::new();
    if renderer.font_count() == 0 {
        eprintln!("no system fonts here, so no text can be outlined; skipping");
        return;
    }
    let fontdb = renderer.fontdb();
    // A text node without a family draws in the renderer's sans-serif family.
    let sans = fontdb.family_name(&resvg::usvg::fontdb::Family::SansSerif).to_string();
    let outline = |attrs: &str| -> Vec<Value> {
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='200' height='60'><text x='4' y='40' font-size='30'{attrs}>Ag Rx</text></svg>");
        let out = import_svg(&svg, &ImportOptions { fontdb: Some(fontdb.clone()), text_as_paths: true, ..ImportOptions::default() })
            .unwrap_or_else(|e| panic!("{}", e.to_line()));
        assert!(of_type(&out.node, "text").is_empty(), "{attrs}: outlined, not a text node");
        of_type(&out.node, "path").iter().map(|p| p["d"].clone()).collect()
    };
    let unstyled = outline("");
    assert!(!unstyled.is_empty(), "the text was outlined");
    assert_eq!(unstyled, outline(&format!(" font-family=\"{sans}\"")), "unstyled text uses {sans}");
    assert_eq!(unstyled, outline(" font-family='sans-serif'"));
}
