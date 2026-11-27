//! Tile storage: encode → asset source → load round trips, transparency, hashing.

use kaer_core::color::Rgba;
use kaer_core::{Cel, ErrorCode, Gradient, GradientKind, GradientUnits, Spread, Stop};
use kaer_render::paint::{decode_png_rgba, gradient, stroke, tile_rect, tileset_hash, Brush, BrushPreset, DirtyRect, LayerPixels};
use kaer_render::AssetSource;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
struct MemSource(HashMap<String, Arc<Vec<u8>>>);

impl AssetSource for MemSource {
    fn asset_bytes(&self, hash: &str) -> Option<Arc<Vec<u8>>> {
        self.0.get(hash).cloned()
    }
}

/// Store encoded tiles the way the engine would: hash → bytes, key → hash.
fn store(tiles: Vec<(String, Option<Vec<u8>>)>, src: &mut MemSource, cel: &mut Cel) {
    for (key, png) in tiles {
        match png {
            Some(bytes) => {
                let hash = blake3::hash(&bytes).to_hex().as_str()[..32].to_string();
                src.0.insert(hash.clone(), Arc::new(bytes));
                cel.tiles.insert(key, hash);
            }
            None => {
                cel.tiles.remove(&key);
            }
        }
    }
}

fn painted_layer() -> LayerPixels {
    // 600×300 = 3×2 tiles with partial edge tiles; tile (2,0) stays empty.
    let mut l = LayerPixels::new(600, 300);
    let g = Gradient {
        kind: GradientKind::Linear,
        stops: vec![Stop { offset: 0.0, color: "#ff880080".into() }, Stop { offset: 1.0, color: "#2040ffee".into() }],
        units: GradientUnits::Box,
        spread: Spread::Pad,
        x1: Some(0.0),
        y1: Some(0.0),
        x2: Some(1.0),
        y2: Some(1.0),
        cx: None,
        cy: None,
        r: None,
        fx: None,
        fy: None,
    };
    gradient(&mut l, &g, Some([10, 10, 400, 280]));
    let mut b = Brush::preset(BrushPreset::Airbrush, 50.0, Rgba::new(30, 200, 90, 255));
    b.flow = 0.3;
    stroke(&mut l, &[[50.0, 250.0, 1.0], [300.0, 150.0, 0.5], [500.0, 290.0, 1.0]], &b);
    l
}

fn assert_close(a: &LayerPixels, b: &LayerPixels) {
    assert_eq!((a.w, a.h), (b.w, b.h));
    for (i, (x, y)) in a.data.iter().zip(&b.data).enumerate() {
        assert!((*x as i32 - *y as i32).abs() <= 1, "byte {i}: {x} vs {y}");
    }
}

#[test]
fn tiles_round_trip_and_omit_transparent() {
    let layer = painted_layer();
    let tiles = layer.encode_tiles(layer.bounds());
    let keys: Vec<&str> = tiles.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["0,0", "1,0", "2,0", "0,1", "1,1", "2,1"]);
    let empty: Vec<&str> = tiles.iter().filter(|(_, p)| p.is_none()).map(|(k, _)| k.as_str()).collect();
    assert_eq!(empty, ["2,0"]);
    let mut src = MemSource::default();
    let mut cel = Cel { id: "c1".into(), tiles: Default::default() };
    store(tiles, &mut src, &mut cel);
    assert_eq!(cel.tiles.len(), 5);
    let back = LayerPixels::load(600, 300, &cel, &src).unwrap();
    assert_close(&layer, &back);
}

#[test]
fn edge_tiles_are_cropped() {
    let layer = painted_layer();
    let tiles = layer.encode_tiles(DirtyRect::new(590, 290, 10, 10));
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].0, "2,1");
    let png = tiles[0].1.as_ref().unwrap();
    let t = decode_png_rgba(png).unwrap();
    assert_eq!((t.w, t.h), (88, 44));
    assert_eq!(tile_rect(2, 1, 600, 300), DirtyRect::new(512, 256, 88, 44));
}

#[test]
fn encode_only_touches_tiles_overlapping_dirty() {
    let layer = painted_layer();
    let t = layer.encode_tiles(DirtyRect::new(250, 10, 10, 10));
    let keys: Vec<&str> = t.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["0,0", "1,0"]);
    assert!(layer.encode_tiles(DirtyRect::new(700, 0, 10, 10)).is_empty());
    assert!(layer.encode_tiles(DirtyRect::default()).is_empty());
}

#[test]
fn incremental_update_round_trips() {
    let mut layer = painted_layer();
    let mut src = MemSource::default();
    let mut cel = Cel { id: "c".into(), tiles: Default::default() };
    store(layer.encode_tiles(layer.bounds()), &mut src, &mut cel);
    let before = tileset_hash(&cel);
    let d = stroke(&mut layer, &[[20.0, 20.0, 1.0], [60.0, 40.0, 1.0]], &Brush::preset(BrushPreset::Eraser, 30.0, Rgba::BLACK));
    store(layer.encode_tiles(d), &mut src, &mut cel);
    assert_ne!(tileset_hash(&cel), before);
    let back = LayerPixels::load(600, 300, &cel, &src).unwrap();
    assert_close(&layer, &back);
}

#[test]
fn loading_smaller_layer_crops_and_missing_keys_are_transparent() {
    let layer = painted_layer();
    let mut src = MemSource::default();
    let mut cel = Cel::default();
    store(layer.encode_tiles(layer.bounds()), &mut src, &mut cel);
    let full = LayerPixels::load(600, 300, &cel, &src).unwrap();
    let small = LayerPixels::load(300, 200, &cel, &src).unwrap();
    assert_eq!(small.pixel(100, 100), full.pixel(100, 100));
    assert_eq!(small.pixel(299, 199), full.pixel(299, 199));
    assert!(small.pixel(100, 100).unwrap().a > 0);
    let empty = LayerPixels::load(64, 64, &Cel::default(), &src).unwrap();
    assert!(empty.is_transparent());
}

#[test]
fn load_errors_name_the_tile() {
    let src = MemSource::default();
    let mut cel = Cel::default();
    cel.tiles.insert("0,0".into(), "deadbeef".into());
    let e = LayerPixels::load(10, 10, &cel, &src).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.at.as_deref(), Some("tiles.0,0"));
    let mut bad = Cel::default();
    bad.tiles.insert("zero".into(), "x".into());
    assert_eq!(LayerPixels::load(10, 10, &bad, &src).unwrap_err().code, ErrorCode::InvalidArgument);
    let mut junk_src = MemSource::default();
    junk_src.0.insert("j".into(), Arc::new(b"not a png".to_vec()));
    let mut junk = Cel::default();
    junk.tiles.insert("0,0".into(), "j".into());
    assert!(LayerPixels::load(10, 10, &junk, &junk_src).is_err());
}

#[test]
fn tileset_hash_is_stable_and_content_keyed() {
    let mut a = Cel::default();
    a.tiles.insert("1,0".into(), "bbb".into());
    a.tiles.insert("0,0".into(), "aaa".into());
    let mut b = Cel { id: "other".into(), tiles: Default::default() };
    b.tiles.insert("0,0".into(), "aaa".into());
    b.tiles.insert("1,0".into(), "bbb".into());
    assert_eq!(tileset_hash(&a), tileset_hash(&b));
    assert_eq!(tileset_hash(&a).len(), 32);
    b.tiles.insert("1,0".into(), "bbc".into());
    assert_ne!(tileset_hash(&a), tileset_hash(&b));
}

#[test]
fn image_round_trip() {
    let layer = painted_layer();
    let img = layer.to_image();
    assert_eq!(img.dimensions(), (600, 300));
    let back = LayerPixels::from_image(&img);
    assert_close(&layer, &back);
    let p = layer.pixel(200, 150).unwrap();
    assert_eq!(img.get_pixel(200, 150).0, [p.r, p.g, p.b, p.a]);
    let png = layer.encode_png();
    let t = decode_png_rgba(&png).unwrap();
    assert_eq!(t.data, img.into_raw());
}

#[test]
#[ignore = "perf: run with --release -- --ignored"]
fn perf_encode_256_dirty() {
    let mut layer = LayerPixels::new(2048, 1536);
    let mut b = Brush::preset(BrushPreset::Round, 200.0, Rgba::new(200, 120, 40, 255));
    b.hardness = 0.3;
    stroke(&mut layer, &[[300.0, 300.0, 1.0], [460.0, 420.0, 1.0]], &b);
    let mut ms = f64::MAX;
    let mut tiles = Vec::new();
    for _ in 0..5 {
        let t = std::time::Instant::now();
        tiles = layer.encode_tiles(DirtyRect::new(300, 300, 256, 256));
        ms = ms.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("encode 256 px dirty ({} tiles): {ms:.2} ms", tiles.len());
    assert!(ms < 5.0, "{ms} ms");
}
