//! Rasterisation: pixels land where the model says, sizes, regions, camera,
//! effects, assets, text and encoders.

mod render_support;

use kaer_core::geom::{camera_matrix, world_bounds};
use kaer_render::paint::{premultiply, LayerPixels};
use kaer_render::raster::{encode_jpeg, encode_png, encode_webp};
use kaer_render::{NoAssets, RenderOptions, RgbaImage};
use render_support::{add, bbox_where, near, px, reddish, renderer, scene, MemAssets};
use serde_json::json;
use std::sync::Arc;

const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn render(s: &kaer_core::Scene, opts: &RenderOptions) -> RgbaImage {
    renderer().render(s, &NoAssets, opts).expect("render")
}

#[test]
fn red_rect_lands_exactly() {
    let mut s = scene(100, 80);
    add(&mut s, None, json!({"id":"r","type":"rect","x":10,"y":20,"w":30,"h":40,"fill":"#ff0000"}));
    let img = render(&s, &RenderOptions::default());
    assert_eq!(img.dimensions(), (100, 80));
    assert_eq!(px(&img, 25, 40), RED);
    assert_eq!(px(&img, 10, 20), RED);
    assert_eq!(px(&img, 39, 59), RED);
    assert_eq!(px(&img, 9, 20), WHITE);
    assert_eq!(px(&img, 40, 20), WHITE);
    assert_eq!(px(&img, 10, 60), WHITE);
    assert_eq!(bbox_where(&img, |p| p == RED), Some([10, 20, 40, 60]));
}

#[test]
fn transparent_and_background_override() {
    let mut s = scene(20, 20);
    add(&mut s, None, json!({"id":"r","type":"rect","x":5,"y":5,"w":10,"h":10,"fill":"#ff0000"}));
    let img = render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() });
    assert_eq!(px(&img, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&img, 10, 10), RED);
    let img = render(&s, &RenderOptions { background: Some("#0000ff".into()), ..RenderOptions::default() });
    assert_eq!(px(&img, 0, 0), [0, 0, 255, 255]);
    let err = renderer().render(&s, &NoAssets, &RenderOptions { background: Some("blurple".into()), ..RenderOptions::default() });
    assert!(err.is_err());
}

#[test]
fn size_rules() {
    let s = scene(1920, 1080);
    let img = render(&s, &RenderOptions { width: Some(480), ..RenderOptions::default() });
    assert_eq!(img.dimensions(), (480, 270));
    let img = render(&s, &RenderOptions { max_size: Some(256), ..RenderOptions::default() });
    assert_eq!(img.dimensions(), (256, 144));
    let img = render(&s, &RenderOptions { width: Some(1000), max_size: Some(500), ..RenderOptions::default() });
    assert_eq!(img.dimensions(), (500, 281));
    let img = render(&s, &RenderOptions { region: Some([0.0, 0.0, 100.0, 300.0]), max_size: Some(150), ..RenderOptions::default() });
    assert_eq!(img.dimensions(), (50, 150));
    let r = renderer();
    assert!(r.render(&s, &NoAssets, &RenderOptions { width: Some(0), ..RenderOptions::default() }).is_err());
    assert!(r.render(&s, &NoAssets, &RenderOptions { width: Some(100_000), ..RenderOptions::default() }).is_err());
    assert!(r.render(&s, &NoAssets, &RenderOptions { region: Some([0.0, 0.0, 0.0, 10.0]), ..RenderOptions::default() }).is_err());
    assert!(r.render(&scene(0, 10), &NoAssets, &RenderOptions::default()).is_err());
}

#[test]
fn region_renders_only_that_area() {
    let mut s = scene(200, 100);
    add(&mut s, None, json!({"id":"r","type":"rect","x":100,"y":50,"w":50,"h":25,"fill":"#ff0000"}));
    let img = render(&s, &RenderOptions { region: Some([100.0, 50.0, 50.0, 25.0]), width: Some(100), ..RenderOptions::default() });
    assert_eq!(img.dimensions(), (100, 50));
    assert!(img.pixels().all(|p| p.0 == RED));
    let img = render(&s, &RenderOptions { region: Some([140.0, 40.0, 20.0, 20.0]), ..RenderOptions::default() });
    assert_eq!(px(&img, 0, 0), WHITE);
    assert_eq!(px(&img, 5, 15), RED);
    assert_eq!(px(&img, 15, 15), WHITE);
}

#[test]
fn pivot_rotate_scale_match_world_bounds() {
    let mut s = scene(600, 400);
    add(&mut s, None, json!({"id":"r","type":"rect","x":200,"y":150,"w":100,"h":50,"rotate":30,"scale_x":1.5,"scale_y":0.8,"fill":"#ff0000"}));
    add(&mut s, None, json!({"id":"g","type":"group","x":100,"y":40,"rotate":-20,"pivot":[0,0]}));
    add(&mut s, Some("g"), json!({"id":"e","type":"rect","x":60,"y":60,"w":80,"h":40,"rotate":45,"scale_x":1.2,"scale_y":1.2,"pivot":[10,0],"fill":"#ff0000"}));
    let img = render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() });
    for id in ["r", "e"] {
        let mut only = s.clone();
        let other = if id == "r" { "g" } else { "r" };
        only.nodes.get_mut(other).unwrap().visible = false;
        let img = render(&only, &RenderOptions { transparent: true, ..RenderOptions::default() });
        let want = world_bounds(&s, id).unwrap();
        let got = bbox_where(&img, |p| p[3] > 8).expect("pixels drawn");
        let close = |a: f64, b: u32| (a - b as f64).abs() <= 1.0;
        assert!(
            close(want.x, got[0]) && close(want.y, got[1]) && close(want.x + want.w, got[2]) && close(want.y + want.h, got[3]),
            "{id}: model {want:?} vs pixels {got:?}"
        );
    }
    assert!(bbox_where(&img, reddish).is_some());
}

#[test]
fn camera_zoom_and_pan() {
    let mut s = scene(200, 100);
    add(&mut s, None, json!({"id":"r","type":"rect","x":90,"y":40,"w":20,"h":20,"fill":"#ff0000"}));
    s.camera.zoom = 2.0;
    s.camera.x = 120.0; // look 20 px right of centre
    let img = render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() });
    let m = camera_matrix(&s, 1.0);
    let (x0, y0) = m.apply(90.0, 40.0);
    let (x1, y1) = m.apply(110.0, 60.0);
    assert_eq!((x0, y0, x1, y1), (40.0, 30.0, 80.0, 70.0));
    assert_eq!(bbox_where(&img, |p| p[3] > 127), Some([40, 30, 80, 70]));
    // camera off: raw world coordinates
    let img = render(&s, &RenderOptions { transparent: true, camera: false, ..RenderOptions::default() });
    assert_eq!(bbox_where(&img, |p| p[3] > 127), Some([90, 40, 110, 60]));
}

#[test]
fn parallax_zero_pins_and_half_moves_half() {
    let mut s = scene(400, 100);
    add(&mut s, None, json!({"id":"pinned","type":"rect","x":10,"y":10,"w":20,"h":20,"parallax":0,"fill":"#ff0000"}));
    add(&mut s, None, json!({"id":"half","type":"rect","x":200,"y":10,"w":20,"h":20,"parallax":0.5,"fill":"#0000ff"}));
    add(&mut s, None, json!({"id":"full","type":"rect","x":300,"y":60,"w":20,"h":20,"fill":"#00ff00"}));
    s.camera.x += 100.0;
    let img = render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() });
    assert_eq!(bbox_where(&img, |p| p[3] > 127 && p[0] > 200), Some([10, 10, 30, 30]), "pinned");
    assert_eq!(bbox_where(&img, |p| p[3] > 127 && p[2] > 200), Some([150, 10, 170, 30]), "half");
    assert_eq!(bbox_where(&img, |p| p[3] > 127 && p[1] > 200), Some([200, 60, 220, 80]), "full");
}

#[test]
fn opacity_blend_mask_and_gradient() {
    let mut s = scene(100, 100);
    add(&mut s, None, json!({"id":"half","type":"rect","w":10,"h":10,"opacity":0.5,"fill":"#000000"}));
    add(&mut s, None, json!({"id":"yellow","type":"rect","x":20,"w":10,"h":10,"fill":"#ffff00"}));
    add(&mut s, None, json!({"id":"cyan","type":"rect","x":20,"w":10,"h":10,"fill":"#00ffff","blend":"multiply"}));
    add(&mut s, None, json!({"id":"m","type":"group","mask":true,"x":60,"y":20}));
    add(&mut s, Some("m"), json!({"id":"shape","type":"rect","w":10,"h":10,"fill":"#ffffff"}));
    add(&mut s, Some("m"), json!({"id":"big","type":"rect","x":-20,"y":-20,"w":60,"h":60,"fill":"#ff0000"}));
    add(&mut s, None, json!({"id":"grad","type":"rect","y":60,"w":40,"h":40,
        "fill":{"type":"linear","stops":[[0,"#ff0000"],[1,"#0000ff"]]}}));
    let img = render(&s, &RenderOptions::default());
    assert!(near(px(&img, 5, 5), [128, 128, 128, 255], 2), "opacity {:?}", px(&img, 5, 5));
    assert!(near(px(&img, 25, 5), [0, 255, 0, 255], 2), "multiply {:?}", px(&img, 25, 5));
    assert_eq!(px(&img, 65, 25), RED, "inside mask");
    assert_eq!(px(&img, 55, 25), WHITE, "outside mask");
    assert_eq!(px(&img, 75, 25), WHITE, "outside mask");
    let top = px(&img, 20, 61);
    let bottom = px(&img, 20, 98);
    assert!(top[0] > 230 && top[2] < 25, "{top:?}");
    assert!(bottom[2] > 230 && bottom[0] < 25, "{bottom:?}");
    // hidden mask shape disables the mask
    s.nodes.get_mut("shape").unwrap().visible = false;
    let img = render(&s, &RenderOptions::default());
    assert_eq!(px(&img, 55, 25), RED);
}

#[test]
fn blur_and_shadow_spread_beyond_the_shape() {
    let mut s = scene(200, 100);
    add(&mut s, None, json!({"id":"b","type":"rect","x":20,"y":30,"w":40,"h":40,"blur":4,"fill":"#000000"}));
    add(&mut s, None, json!({"id":"sh","type":"rect","x":120,"y":20,"w":40,"h":40,"fill":"#ff0000",
        "shadow":{"dx":0,"dy":20,"blur":4,"color":"#000000"}}));
    let img = render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() });
    // blur reaches past the edge (x 20) but stays soft
    let edge = px(&img, 16, 50);
    assert!(edge[3] > 0 && edge[3] < 255, "{edge:?}");
    assert!(px(&img, 40, 50)[3] > 240);
    // the shadow shows below the red square
    let below = px(&img, 140, 70);
    assert!(below[3] > 100 && below[0] < 60, "{below:?}");
    assert_eq!(px(&img, 140, 30), RED);
}

#[test]
fn image_assets_resolve_and_missing_ones_draw_nothing() {
    let mut tile = RgbaImage::new(2, 2);
    for p in tile.pixels_mut() {
        p.0 = RED;
    }
    let mut assets = MemAssets::default();
    assets.0.insert("cafe".into(), Arc::new(encode_png(&tile)));
    assets.0.insert("jpg".into(), Arc::new(encode_jpeg(&tile, 95)));
    let mut s = scene(100, 50);
    add(&mut s, None, json!({"id":"img","type":"image","asset":"cafe","x":10,"y":10,"w":30,"h":20}));
    add(&mut s, None, json!({"id":"j","type":"image","asset":"jpg","x":60,"y":10,"w":10,"h":10}));
    add(&mut s, None, json!({"id":"gone","type":"image","asset":"nope","x":80,"y":10,"w":10,"h":10}));
    let img = renderer().render(&s, &assets, &RenderOptions::default()).unwrap();
    assert!(reddish(px(&img, 25, 20)), "{:?}", px(&img, 25, 20));
    assert!(reddish(px(&img, 65, 15)), "{:?}", px(&img, 65, 15));
    assert_eq!(px(&img, 85, 15), WHITE);
    assert_eq!(px(&img, 5, 5), WHITE);
}

#[test]
fn local_files_are_never_loaded() {
    let dir = std::env::temp_dir().join("kaer-render-test-img.png");
    let mut tile = RgbaImage::new(1, 1);
    tile.put_pixel(0, 0, image::Rgba(RED));
    std::fs::write(&dir, encode_png(&tile)).unwrap();
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><image href=\"{}\" width=\"10\" height=\"10\"/></svg>",
        dir.display()
    );
    let img = renderer().render_svg_str(&svg, &NoAssets, 10, 10).unwrap();
    assert_eq!(px(&img, 5, 5), [0, 0, 0, 0]);
    let _ = std::fs::remove_file(dir);
}

#[test]
fn text_draws_when_fonts_exist() {
    let r = renderer();
    if r.font_count() == 0 {
        eprintln!("no system fonts: skipping text pixels");
        return;
    }
    let mut s = scene(300, 100);
    add(&mut s, None, json!({"id":"t","type":"text","x":10,"y":10,"text":"Hello\nWorld","size":32,"fill":"#000000"}));
    add(&mut s, None, json!({"id":"m","type":"text","x":150,"y":60,"text":"mid","size":20,"align":"middle","font":"serif","weight":700,"italic":true,"fill":"#ff0000"}));
    let img = render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() });
    let b = bbox_where(&img, |p| p[3] > 100 && p[0] < 80).expect("black text pixels");
    // top of the first line is near y = 10; two lines reach well below one line
    assert!((8..=20).contains(&b[1]), "{b:?}");
    assert!(b[3] > 10 + 40, "{b:?}");
    assert!(b[0] >= 9, "{b:?}");
    let m = bbox_where(&img, reddish).expect("red text pixels");
    assert!(m[0] < 150 && m[2] > 150, "middle anchor centres the line: {m:?}");
}

#[test]
fn reveal_types_centred_text_in_place() {
    let r = renderer();
    if r.font_count() == 0 {
        eprintln!("no system fonts: skipping text pixels");
        return;
    }
    let draw = |reveal: Option<f64>| {
        let mut s = scene(400, 100);
        let mut t = json!({"id":"t","type":"text","x":200,"y":20,"text":"Type writer","size":40,"align":"middle","fill":"#000000"});
        if let Some(r) = reveal {
            t["reveal"] = json!(r);
        }
        add(&mut s, None, t);
        render(&s, &RenderOptions { transparent: true, ..RenderOptions::default() })
    };
    let ink = |p: [u8; 4]| p[3] > 0;
    let full = draw(None);
    let f = bbox_where(&full, ink).expect("text pixels");
    // ⌊4.6⌋ = 4: "Type" shows, " writer" is laid out but hidden
    let half = draw(Some(4.6));
    let h = bbox_where(&half, ink).expect("the shown letters");
    assert!(h[0].abs_diff(f[0]) <= 1, "the line starts where the whole line starts: full {f:?}, typed {h:?}");
    assert!(f[2] > h[2] + 40, "the rest of the line is not drawn: full {f:?}, typed {h:?}");
    // the shown letters are the full line's letters, pixel for pixel
    for (x, y, p) in half.enumerate_pixels() {
        if x < h[2] {
            assert!(near(p.0, px(&full, x, y), 2), "({x}, {y}): {:?} vs {:?}", p.0, px(&full, x, y));
        }
    }
    assert_eq!(bbox_where(&draw(Some(0.0)), ink), None, "reveal 0 draws nothing");
    assert_eq!(bbox_where(&draw(Some(11.0)), ink), Some(f), "reveal at the end draws it all");
}

#[test]
fn sample_reads_the_frame() {
    let mut s = scene(100, 100);
    s.background = Some("#112233".into());
    add(&mut s, None, json!({"id":"r","type":"rect","x":50,"y":50,"w":10,"h":10,"fill":"#ff0000"}));
    let r = renderer();
    let c = r.sample(&s, &NoAssets, 55.0, 55.0).unwrap();
    assert_eq!((c.r, c.g, c.b, c.a), (255, 0, 0, 255));
    let c = r.sample(&s, &NoAssets, 5.0, 5.0).unwrap();
    assert_eq!((c.r, c.g, c.b, c.a), (0x11, 0x22, 0x33, 255));
    assert!(r.sample(&s, &NoAssets, f64::NAN, 5.0).is_err());
}

#[test]
fn grid_overlays_lines() {
    let s = scene(400, 200);
    let plain = render(&s, &RenderOptions::default());
    let grid = render(&s, &RenderOptions { grid: Some(100.0), ..RenderOptions::default() });
    assert!(plain.pixels().all(|p| p.0 == WHITE));
    assert_ne!(px(&grid, 100, 150), WHITE, "vertical line at x=100");
    assert_ne!(px(&grid, 250, 100), WHITE, "horizontal line at y=100");
    assert_eq!(px(&grid, 150, 150), WHITE);
}

#[test]
fn svg_strings_render_and_bad_markup_errors() {
    let r = renderer();
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"5\" height=\"10\" fill=\"red\"/></svg>";
    let img = r.render_svg_str(svg, &NoAssets, 20, 20).unwrap();
    assert_eq!(img.dimensions(), (20, 20));
    assert_eq!(px(&img, 5, 10), RED);
    assert_eq!(px(&img, 15, 10), [0, 0, 0, 0]);
    let err = r.render_svg_str("<svg", &NoAssets, 10, 10).unwrap_err();
    assert_eq!(err.code, kaer_core::ErrorCode::InvalidArgument);
    assert!(r.render_svg_str(svg, &NoAssets, 0, 10).is_err());
}

#[test]
fn encoders_round_trip() {
    let mut img = RgbaImage::new(16, 8);
    for (x, y, p) in img.enumerate_pixels_mut() {
        p.0 = [(x * 16) as u8, (y * 32) as u8, 128, if x < 8 { 255 } else { 100 }];
    }
    let png = encode_png(&img);
    let back = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(back, img);
    let webp = encode_webp(&img);
    let back = image::load_from_memory(&webp).unwrap().to_rgba8();
    assert_eq!(back, img);
    let jpg = encode_jpeg(&img, 90);
    let back = image::load_from_memory(&jpg).unwrap().to_rgba8();
    assert_eq!(back.dimensions(), (16, 8));
    assert!(back.pixels().all(|p| p.0[3] == 255));
    // a transparent pixel is flattened onto white
    let clear = RgbaImage::new(8, 8);
    let back = image::load_from_memory(&encode_jpeg(&clear, 90)).unwrap().to_rgba8();
    assert!(near(back.get_pixel(4, 4).0, WHITE, 3));
    assert!(encode_png(&RgbaImage::new(0, 0)).is_empty());
}

/// A `w`×`h` paint layer node at (x, y): a busy colour pattern whose alpha
/// fades towards the bottom (low alpha exercises premultiply rounding). Its
/// tiles go into `assets`.
fn painted(id: &str, w: u32, h: u32, x: f64, y: f64, opacity: f64, assets: &mut MemAssets) -> serde_json::Value {
    let mut l = LayerPixels::new(w, h);
    for py in 0..h {
        for px in 0..w {
            let a = (255 - py * 254 / h.max(1)) as u8;
            let p = premultiply([(px * 7 % 256) as u8, (py * 5 % 256) as u8, ((px + py) % 256) as u8, a]);
            let i = ((py * w + px) * 4) as usize;
            l.data[i..i + 4].copy_from_slice(&p);
        }
    }
    let mut tiles = serde_json::Map::new();
    for (key, png) in l.encode_tiles(l.bounds()) {
        if let Some(bytes) = png {
            let hash = format!("{id}-tile-{key}");
            assets.0.insert(hash.clone(), Arc::new(bytes));
            tiles.insert(key, json!(hash));
        }
    }
    json!({"id": id, "type": "paint", "x": x, "y": y, "w": w, "h": h, "opacity": opacity, "cels": [{"id": "c1", "tiles": tiles}]})
}

#[test]
fn layer_crops_match_the_whole_layer() {
    let mut assets = MemAssets::default();
    let mut s = scene(10, 10);
    add(&mut s, None, painted("p", 600, 300, 0.0, 0.0, 1.0, &mut assets));
    let node = s.nodes["p"].clone();
    let r = renderer();
    let full = image::load_from_memory(&r.layer_png(&node, 0, &assets).unwrap()).unwrap().to_rgba8();
    for crop in [[250, 10, 300, 200], [590, 290, 50, 50], [256, 256, 1, 1], [0, 0, 600, 300]] {
        let img = image::load_from_memory(&r.layer_crop_png(&node, 0, crop, &assets).unwrap()).unwrap().to_rgba8();
        let (w, h) = (crop[2].min(600 - crop[0]), crop[3].min(300 - crop[1]));
        assert_eq!(img.dimensions(), (w, h), "{crop:?}");
        assert!(img == image::imageops::crop_imm(&full, crop[0], crop[1], w, h).to_image(), "{crop:?} differs from the whole layer");
    }
    assert!(r.layer_crop_png(&node, 0, [600, 0, 10, 10], &assets).is_err());
    assert!(r.layer_crop_png(&node, 3, [0, 0, 10, 10], &assets).is_err());
}

/// Largest channel difference, the share of pixels off by more than 1 and
/// the box `[x0, y0, x1, y1]` around the pixels off by more than 3.
fn diff(a: &RgbaImage, b: &RgbaImage) -> (u8, f64, Option<[u32; 4]>) {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut worst = 0u8;
    let mut off = 0usize;
    let mut bad: Option<[u32; 4]> = None;
    for ((x, y, p), q) in a.enumerate_pixels().zip(b.pixels()) {
        let d = p.0.iter().zip(q.0.iter()).map(|(m, n)| m.abs_diff(*n)).max().unwrap_or(0);
        worst = worst.max(d);
        off += usize::from(d > 1);
        if d > 3 {
            bad = Some(match bad {
                Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
                None => [x, y, x, y],
            });
        }
    }
    (worst, off as f64 / (a.width() * a.height()).max(1) as f64, bad)
}

#[test]
fn region_renders_match_a_crop_of_the_whole_frame() {
    let mut assets = MemAssets::default();
    let mut tile = RgbaImage::new(40, 30);
    for (x, y, p) in tile.enumerate_pixels_mut() {
        p.0 = [(x * 6) as u8, (y * 8) as u8, 200, 255];
    }
    assets.0.insert("photo".into(), Arc::new(encode_png(&tile)));
    let mut s = scene(400, 300);
    add(&mut s, None, painted("layer", 600, 300, -100.0, 0.0, 0.8, &mut assets));
    add(&mut s, None, json!({"id":"blurred","type":"rect","x":40,"y":40,"w":200,"h":120,"blur":6,"fill":"#2255cc"}));
    add(&mut s, None, json!({"id":"shadowed","type":"rect","x":250,"y":60,"w":80,"h":80,"fill":"#ffcc00",
        "shadow":{"dx":10,"dy":12,"blur":12,"color":"#000000aa"}}));
    add(&mut s, None, json!({"id":"fade","type":"group","opacity":0.6}));
    add(&mut s, Some("fade"), json!({"id":"oval","type":"ellipse","x":200,"y":150,"rx":180,"ry":120,
        "fill":{"type":"linear","stops":[[0,"#ff0000"],[1,"#00ff88"]]}}));
    add(&mut s, None, json!({"id":"mul","type":"rect","w":400,"h":300,"fill":"#ff00ff60","blend":"multiply"}));
    add(&mut s, None, json!({"id":"m","type":"group","mask":true,"x":120,"y":80}));
    add(&mut s, Some("m"), json!({"id":"m-shape","type":"ellipse","x":60,"y":40,"rx":60,"ry":40,"fill":"#ffffff"}));
    add(&mut s, Some("m"), json!({"id":"m-fill","type":"rect","x":-50,"y":-50,"w":300,"h":200,"blur":3,"fill":"#00aa00"}));
    add(&mut s, None, json!({"id":"spin","type":"group","x":300,"y":200,"rotate":25,"opacity":0.7}));
    add(&mut s, Some("spin"), json!({"id":"spin-box","type":"rect","x":-60,"y":-40,"w":120,"h":80,"blur":4,"fill":"#111111"}));
    add(&mut s, None, json!({"id":"img","type":"image","asset":"photo","x":180,"y":100,"w":120,"h":90}));
    add(&mut s, None, json!({"id":"t","type":"text","x":150,"y":180,"text":"Region","size":48,"fill":"#003366"}));
    let r = renderer();
    let whole = r.render(&s, &assets, &RenderOptions { width: Some(800), ..RenderOptions::default() }).unwrap();
    for region in [[100.0, 60.0, 200.0, 120.0], [0.0, 0.0, 120.0, 90.0], [230.0, 150.0, 170.0, 150.0], [148.0, 98.0, 24.0, 18.0]] {
        let w = (region[2] * 2.0) as u32;
        let part = r.render(&s, &assets, &RenderOptions { width: Some(w), region: Some(region), ..RenderOptions::default() }).unwrap();
        let want = image::imageops::crop_imm(&whole, (region[0] * 2.0) as u32, (region[1] * 2.0) as u32, w, (region[3] * 2.0) as u32).to_image();
        let (worst, off, bad) = diff(&part, &want);
        let report = format!("region {region:?}: max diff {worst}, {:.2}% pixels off, off by >3 within {bad:?}", off * 100.0);
        eprintln!("{report}");
        // A curve that crosses the edge of a clipped layer (the faded oval
        // here) is flattened anew from where it is cut, so its anti-aliased
        // edge pixels may differ by one coverage step (1/4 of the colour
        // difference). Anything culled wrongly would show over far more pixels.
        assert!(worst <= 64 && off <= 0.01, "{report}");
    }
}

/// A moved, zoomed and turned camera with parallax layers, sharp miter joins,
/// a shadow cast into the view from outside it, a switch, a blur under a
/// stretched transform, a mask inside a faded group, a screen blend and text.
fn camera_scene() -> kaer_core::Scene {
    let mut s = scene(400, 300);
    s.camera = kaer_core::model::Camera { x: 230.0, y: 140.0, zoom: 1.6, rotate: 12.0 };
    add(&mut s, None, json!({"id":"sky","type":"rect","x":-200,"y":-150,"w":800,"h":600,"parallax":0.3,
        "fill":{"type":"linear","stops":[[0,"#88aaff"],[1,"#ffeecc"]]}}));
    add(&mut s, None, json!({"id":"spikes","type":"path","d":"M0 80 L60 0 L70 80 L130 2 L140 80 Z","x":150,"y":110,"opacity":0.85,
        "fill":"#226633","stroke":{"color":"#000000","width":5,"join":"miter","cap":"butt"}}));
    add(&mut s, None, json!({"id":"caster","type":"rect","x":-120,"y":120,"w":60,"h":40,"fill":"#ff8800",
        "shadow":{"dx":300,"dy":20,"blur":5,"color":"#000000cc"}}));
    add(&mut s, None, json!({"id":"sw","type":"group","switch":"b","x":260,"y":90}));
    add(&mut s, Some("sw"), json!({"id":"a","type":"rect","w":30,"h":30,"fill":"#ff0000"}));
    add(&mut s, Some("sw"), json!({"id":"b","type":"ellipse","rx":30,"ry":18,"blur":3,"fill":"#0000ff"}));
    add(&mut s, None, json!({"id":"stretch","type":"group","x":120,"y":200,"rotate":30,"scale_x":3,"scale_y":0.5}));
    add(&mut s, Some("stretch"), json!({"id":"stretch-box","type":"rect","x":-20,"y":-20,"w":40,"h":40,"blur":4,"fill":"#aa00aa"}));
    add(&mut s, None, json!({"id":"fade","type":"group","opacity":0.7,"parallax":1.4}));
    add(&mut s, Some("fade"), json!({"id":"mm","type":"group","mask":true,"x":200,"y":150}));
    add(&mut s, Some("mm"), json!({"id":"mm-shape","type":"ellipse","rx":70,"ry":45,"fill":"#ffffff"}));
    add(&mut s, Some("mm"), json!({"id":"mm-fill","type":"rect","x":-100,"y":-100,"w":200,"h":200,"fill":"#00cccc"}));
    add(&mut s, None, json!({"id":"glow","type":"ellipse","x":300,"y":220,"rx":90,"ry":60,"fill":"#ffff0080","blend":"screen"}));
    add(&mut s, None, json!({"id":"label","type":"text","x":40,"y":30,"text":"Culled","size":36,"fill":"#331100","rotate":-8}));
    s
}

#[test]
fn culling_changes_nothing_a_region_shows() {
    use kaer_render::svg::{scene_svg_ext, Cull, SvgExtras, SvgOptions};
    let s = camera_scene();
    let r = renderer();
    // The same canvas with and without culling, so only culling can differ:
    // zoomed in, 1:1, zoomed out over the whole frame, and a small corner.
    for (region, w) in [([60.0, 40.0, 100.0, 75.0], 400u32), ([200.0, 150.0, 200.0, 150.0], 200), ([0.0, 0.0, 400.0, 300.0], 200), ([170.0, 120.0, 40.0, 30.0], 320)] {
        let step = region[2] / w as f64;
        let h = (region[3] / step).round() as u32;
        let opts = SvgOptions { region: Some(region), ..SvgOptions::default() };
        let plain_svg = scene_svg_ext(&s, &opts, &SvgExtras::default());
        let culled_svg = scene_svg_ext(&s, &opts, &SvgExtras { cull: Some(Cull { rect: region, px: step }), ..SvgExtras::default() });
        let plain = r.render_svg_str(&plain_svg, &NoAssets, w, h).unwrap();
        let culled = r.render_svg_str(&culled_svg, &NoAssets, w, h).unwrap();
        let (worst, off, bad) = diff(&culled, &plain);
        let report = format!(
            "region {region:?} at {w}x{h}: max diff {worst}, {:.2}% pixels off, off by >3 within {bad:?}; svg {} -> {} bytes",
            off * 100.0,
            plain_svg.len(),
            culled_svg.len()
        );
        eprintln!("{report}");
        // As above: only anti-aliased edges of curves cut at a clipped layer may move.
        assert!(worst <= 64 && off <= 0.01, "{report}");
    }
}
