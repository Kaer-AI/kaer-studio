//! Speed of the paths agents call in loops. Budgets apply to release builds;
//! debug builds only check that the work finishes.

mod render_support;

use kaer_render::paint::LayerPixels;
use kaer_render::{scene_svg, NoAssets, RenderOptions, SvgOptions};
use render_support::{add, renderer, scene, MemAssets};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A 1920×1080 scene with ~300 nodes of mixed types.
fn busy_scene() -> kaer_core::Scene {
    let mut s = scene(1920, 1080);
    s.camera.zoom = 1.1;
    for gi in 0..30 {
        let g = add(&mut s, None, json!({"id": format!("g{gi}"), "type":"group", "x": (gi % 6) as f64 * 300.0, "y": (gi / 6) as f64 * 200.0, "rotate": gi as f64}));
        for k in 0..9 {
            let id = format!("n{gi}-{k}");
            let v = match k % 5 {
                0 => json!({"id": id, "type":"rect","x":k*10,"y":k*5,"w":60,"h":40,"r":6,"fill":"#3366cc","stroke":{"color":"#000","width":2}}),
                1 => json!({"id": id, "type":"ellipse","x":k*12,"y":30,"rx":20,"ry":14,"fill":{"type":"linear","stops":[[0,"#fff"],[1,"#000"]]}}),
                2 => json!({"id": id, "type":"path","d":"M0 0 C 20 40 60 40 80 0 S 140 -40 160 0","stroke":{"color":"#222","width":3},"fill":"none","rotate":10}),
                3 => json!({"id": id, "type":"text","x":5,"y":90,"text":"Label line","size":18,"fill":"#111"}),
                _ => json!({"id": id, "type":"rect","w":30,"h":30,"fill":"#ff000080","blur":2,"opacity":0.8}),
            };
            add(&mut s, Some(g.as_str()), v);
        }
    }
    s
}

fn best_of(n: usize, mut f: impl FnMut()) -> Duration {
    (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .min()
        .unwrap_or_default()
}

#[test]
fn svg_and_geometry_are_fast() {
    let s = busy_scene();
    assert!(s.nodes.len() >= 300);
    let r = renderer();
    let opts = SvgOptions { node_attrs: true, ..SvgOptions::default() };
    let svg_time = best_of(5, || {
        std::hint::black_box(scene_svg(&s, &opts));
    });
    let geom_time = best_of(3, || {
        std::hint::black_box(r.geometry(&s, &NoAssets).unwrap());
    });
    let g = r.geometry(&s, &NoAssets).unwrap();
    assert_eq!(g.len(), s.nodes.len());
    eprintln!("scene_svg {svg_time:?}, geometry {geom_time:?} ({} nodes)", s.nodes.len());
    let slack = if cfg!(debug_assertions) { 20 } else { 1 };
    assert!(svg_time < Duration::from_millis(5) * slack, "scene_svg took {svg_time:?}");
    assert!(geom_time < Duration::from_millis(30) * slack, "geometry took {geom_time:?}");
}

/// 960×540 with every kind of full-frame layer resvg isolates: a painted
/// layer with opacity, a blurred rect, a multiply blend and a mask.
fn layered_scene(assets: &mut MemAssets) -> kaer_core::Scene {
    let (w, h) = (960u32, 540u32);
    let mut l = LayerPixels::new(w, h);
    for (i, p) in l.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        p.copy_from_slice(&[(x % 256) as u8, (y % 256) as u8, 120, 255]);
    }
    let mut tiles = serde_json::Map::new();
    for (key, png) in l.encode_tiles(l.bounds()) {
        if let Some(bytes) = png {
            let hash = format!("tile-{key}");
            assets.0.insert(hash.clone(), Arc::new(bytes));
            tiles.insert(key, json!(hash));
        }
    }
    let mut s = scene(w, h);
    add(&mut s, None, json!({"id":"layer","type":"paint","w":w,"h":h,"opacity":0.8,"cels":[{"id":"c1","tiles":tiles}]}));
    add(&mut s, None, json!({"id":"haze","type":"rect","x":-20,"y":-20,"w":1000,"h":580,"blur":4,"opacity":0.5,"fill":"#3366cc"}));
    add(&mut s, None, json!({"id":"tint","type":"ellipse","x":480,"y":270,"rx":600,"ry":400,"fill":"#ff00ff80","blend":"multiply"}));
    add(&mut s, None, json!({"id":"m","type":"group","mask":true}));
    add(&mut s, Some("m"), json!({"id":"m-shape","type":"ellipse","x":480,"y":270,"rx":470,"ry":260,"fill":"#ffffff"}));
    add(&mut s, Some("m"), json!({"id":"m-fill","type":"rect","w":960,"h":540,"fill":"#00aa0080"}));
    s
}

#[test]
fn zoomed_regions_cost_what_their_pixels_cost() {
    let mut assets = MemAssets::default();
    let s = layered_scene(&mut assets);
    let r = renderer();
    let whole = RenderOptions { width: Some(960), ..RenderOptions::default() };
    // A 5× zoom at the same output size: resvg would size each isolated layer
    // to the zoomed scene (25× the pixels) without culling.
    let zoom = RenderOptions { width: Some(960), region: Some([384.0, 216.0, 192.0, 108.0]), ..RenderOptions::default() };
    r.render(&s, &assets, &whole).unwrap();
    r.render(&s, &assets, &zoom).unwrap();
    let t_whole = best_of(3, || {
        std::hint::black_box(r.render(&s, &assets, &whole).unwrap());
    });
    let t_zoom = best_of(3, || {
        std::hint::black_box(r.render(&s, &assets, &zoom).unwrap());
    });
    eprintln!("whole frame {t_whole:?}, 5x zoom {t_zoom:?} (both 960x540)");
    assert!(t_zoom < t_whole * 3, "a 5x zoom took {t_zoom:?}; the whole frame at the same size {t_whole:?}");
}
