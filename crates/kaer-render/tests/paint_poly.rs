//! Filled polygons: exact-area anti-aliasing, nonzero winding, clipping,
//! feathered edges and exact dirty rects.

use kaer_core::color::Rgba;
use kaer_render::paint::{fill_polygon, DirtyRect, LayerPixels};

const ORANGE: Rgba = Rgba { r: 200, g: 100, b: 50, a: 255 };

fn alpha(l: &LayerPixels, x: i32, y: i32) -> u8 {
    l.premul_at(x, y).unwrap()[3]
}

/// Bounding box of the pixels that differ.
fn changed(before: &LayerPixels, after: &LayerPixels) -> DirtyRect {
    let mut out = DirtyRect::default();
    for y in 0..before.h as i32 {
        for x in 0..before.w as i32 {
            if before.premul_at(x, y) != after.premul_at(x, y) {
                out = out.union(&DirtyRect::new(x, y, 1, 1));
            }
        }
    }
    out
}

fn premultiplied(l: &LayerPixels) -> bool {
    l.data.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
}

#[test]
fn whole_pixel_rect_fills_exactly_its_pixels() {
    let mut l = LayerPixels::new(50, 40);
    let d = fill_polygon(&mut l, &[[10.0, 10.0], [30.0, 10.0], [30.0, 20.0], [10.0, 20.0]], ORANGE, 1.0, 0.0);
    assert_eq!(d, DirtyRect::new(10, 10, 20, 10));
    for y in 0..40 {
        for x in 0..50 {
            let want = if (10..30).contains(&x) && (10..20).contains(&y) { [200, 100, 50, 255] } else { [0, 0, 0, 0] };
            assert_eq!(l.premul_at(x, y), Some(want), "({x},{y})");
        }
    }
}

#[test]
fn edges_are_covered_by_area() {
    let mut l = LayerPixels::new(40, 20);
    let d = fill_polygon(&mut l, &[[10.5, 10.0], [20.5, 10.0], [20.5, 12.0], [10.5, 12.0]], ORANGE, 1.0, 0.0);
    assert_eq!(d, DirtyRect::new(10, 10, 11, 2));
    assert_eq!(l.premul_at(10, 10), Some([100, 50, 25, 128]), "half a pixel");
    assert_eq!(alpha(&l, 15, 11), 255);
    assert_eq!(alpha(&l, 20, 11), 128);
    assert_eq!(alpha(&l, 21, 11), 0);
    // a triangle keeps its area
    let mut t = LayerPixels::new(100, 80);
    let pts = [[5.3, 7.1], [90.2, 20.7], [40.6, 70.9]];
    fill_polygon(&mut t, &pts, Rgba::BLACK, 1.0, 0.0);
    let area = 0.5 * ((pts[1][0] - pts[0][0]) * (pts[2][1] - pts[0][1]) - (pts[2][0] - pts[0][0]) * (pts[1][1] - pts[0][1])).abs();
    let painted: f64 = t.data.chunks_exact(4).map(|p| p[3] as f64 / 255.0).sum();
    assert!((painted - area).abs() < 0.002 * area, "painted {painted} vs area {area}");
    // edge pixels are partial, not all-or-nothing
    assert!(t.data.chunks_exact(4).filter(|p| p[3] > 0 && p[3] < 255).count() > 100);
}

#[test]
fn overlaps_fill_once_and_crossed_outlines_fill_both_lobes() {
    let square = [[5.0, 5.0], [25.0, 5.0], [25.0, 25.0], [5.0, 25.0]];
    let twice: Vec<[f64; 2]> = square.iter().chain(square.iter()).copied().collect();
    let mut l = LayerPixels::new(30, 30);
    fill_polygon(&mut l, &twice, Rgba::BLACK, 0.5, 0.0);
    assert_eq!(alpha(&l, 15, 15), 128, "winding 2 still fills once");
    // a bow tie: both lobes fill, the gaps between them do not
    let mut b = LayerPixels::new(40, 40);
    fill_polygon(&mut b, &[[0.0, 0.0], [40.0, 40.0], [40.0, 0.0], [0.0, 40.0]], Rgba::BLACK, 1.0, 0.0);
    assert_eq!((alpha(&b, 5, 20), alpha(&b, 35, 20)), (255, 255));
    assert_eq!((alpha(&b, 20, 5), alpha(&b, 20, 35)), (0, 0));
    assert!(premultiplied(&b));
}

#[test]
fn polygons_clip_to_the_layer() {
    let mut l = LayerPixels::new(40, 40);
    let d = fill_polygon(&mut l, &[[-50.0, -50.0], [30.0, -50.0], [30.0, 30.0], [-50.0, 30.0]], ORANGE, 1.0, 0.0);
    assert_eq!(d, DirtyRect::new(0, 0, 30, 30));
    assert_eq!((alpha(&l, 0, 0), alpha(&l, 29, 29), alpha(&l, 30, 29)), (255, 255, 0));
    // far outside: nothing
    let before = l.clone();
    assert!(fill_polygon(&mut l, &[[500.0, 0.0], [600.0, 0.0], [550.0, 30.0]], ORANGE, 1.0, 4.0).is_empty());
    assert_eq!(l.data, before.data);
}

#[test]
fn feather_softens_the_edge_and_the_dirty_rect_stays_exact() {
    let before = LayerPixels::new(100, 100);
    let mut l = before.clone();
    let d = fill_polygon(&mut l, &[[20.0, 20.0], [80.0, 20.0], [80.0, 80.0], [20.0, 80.0]], Rgba::BLACK, 1.0, 10.0);
    assert_eq!(d, changed(&before, &l), "rect is exactly the changed pixels");
    assert_eq!(alpha(&l, 50, 50), 255);
    assert!(alpha(&l, 30, 50) > 245, "10 px inside: {}", alpha(&l, 30, 50));
    assert!((100..170).contains(&alpha(&l, 20, 50)), "on the edge: {}", alpha(&l, 20, 50));
    assert!(alpha(&l, 10, 50) < 10, "10 px outside: {}", alpha(&l, 10, 50));
    assert!(alpha(&l, 15, 50) > 0, "the soft edge spreads outward");
    // symmetric about the square's centre (to rounding)
    assert!(alpha(&l, 20, 50).abs_diff(alpha(&l, 79, 50)) <= 1);
    assert!(alpha(&l, 50, 20).abs_diff(alpha(&l, 50, 79)) <= 1);
    assert!(alpha(&l, 20, 50).abs_diff(alpha(&l, 50, 20)) <= 1, "rows and columns blur alike");
    // paint past the layer edge still blurs in: no faded rim at the border
    let mut full = LayerPixels::new(60, 60);
    fill_polygon(&mut full, &[[-30.0, -30.0], [90.0, -30.0], [90.0, 90.0], [-30.0, 90.0]], Rgba::BLACK, 1.0, 12.0);
    assert!(full.data.chunks_exact(4).all(|p| p[3] == 255), "the whole layer is covered");
    // feathered strokes only ever paint what they report, translucent paint included
    let mut over = LayerPixels::new(100, 100);
    for px in over.data.chunks_exact_mut(4) {
        px.copy_from_slice(&[10, 10, 40, 60]);
    }
    let ground = over.clone();
    let d = fill_polygon(&mut over, &[[10.0, 70.0], [50.0, 5.0], [95.0, 90.0]], ORANGE, 0.4, 6.0);
    assert_eq!(d, changed(&ground, &over));
    assert!(premultiplied(&over));
}

#[test]
fn degenerate_polygons_paint_nothing() {
    let mut l = LayerPixels::new(20, 20);
    for pts in [
        vec![],
        vec![[1.0, 1.0], [10.0, 10.0]],
        vec![[1.0, 1.0], [5.0, 5.0], [9.0, 9.0]],
        vec![[1.0, 1.0], [f64::NAN, 5.0], [9.0, 9.0]],
        vec![[2.0, 2.0], [2.0, 2.0], [2.0, 2.0], [2.0, 2.0]],
    ] {
        assert!(fill_polygon(&mut l, &pts, ORANGE, 1.0, 0.0).is_empty(), "{pts:?}");
    }
    assert!(fill_polygon(&mut l, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], ORANGE, 0.0, 0.0).is_empty(), "opacity 0");
    assert!(fill_polygon(&mut l, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], Rgba::new(1, 2, 3, 0), 1.0, 0.0).is_empty(), "clear colour");
    assert!(l.is_transparent());
    let mut empty = LayerPixels::new(0, 0);
    assert!(fill_polygon(&mut empty, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], ORANGE, 1.0, 3.0).is_empty());
    // junk coordinates stay finite
    let mut j = LayerPixels::new(20, 20);
    let d = fill_polygon(&mut j, &[[-1e300, -1e300], [1e300, -1e300], [1e300, 1e300], [-1e300, 1e300]], ORANGE, 1.0, 0.0);
    assert_eq!(d, DirtyRect::new(0, 0, 20, 20));
}

#[test]
fn polygons_are_deterministic() {
    let pts: Vec<[f64; 2]> = (0..400)
        .map(|i| {
            let t = i as f64 * 0.157;
            let r = 60.0 + 40.0 * (5.0 * t).sin();
            [150.0 + r * t.cos(), 150.0 + r * t.sin()]
        })
        .collect();
    let paint = || {
        let mut l = LayerPixels::new(300, 300);
        fill_polygon(&mut l, &pts, ORANGE, 0.8, 3.5);
        l.data
    };
    assert_eq!(paint(), paint());
}
