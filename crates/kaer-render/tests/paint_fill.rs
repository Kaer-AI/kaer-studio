//! Flood fill, gradients and clears.

use image::{Rgba as Px, RgbaImage};
use kaer_core::color::Rgba;
use kaer_core::{ErrorCode, Gradient, GradientKind, GradientUnits, Spread, Stop};
use kaer_render::paint::{clear, flood_fill, gradient, try_gradient, DirtyRect, LayerPixels};

const RED: Rgba = Rgba { r: 255, g: 0, b: 0, a: 255 };

/// White sample with an optional vertical black line `x0..x1`.
fn sample(w: u32, h: u32, line: Option<(u32, u32)>) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, _| match line {
        Some((a, b)) if x >= a && x < b => Px([0, 0, 0, 255]),
        _ => Px([255, 255, 255, 255]),
    })
}

fn alpha(l: &LayerPixels, x: i32, y: i32) -> u8 {
    l.premul_at(x, y).unwrap()[3]
}

#[test]
fn fill_is_bounded_by_a_line_in_the_sample() {
    let mut l = LayerPixels::new(100, 60);
    let d = flood_fill(&mut l, Some(&sample(100, 60, Some((50, 51)))), 20, 20, RED, 0.1, 0);
    assert_eq!(l.premul_at(20, 20), Some([255, 0, 0, 255]));
    assert_eq!(l.premul_at(49, 59), Some([255, 0, 0, 255]));
    assert_eq!(alpha(&l, 80, 20), 0, "leaked across the line");
    assert_eq!(alpha(&l, 51, 20), 0);
    assert!(alpha(&l, 50, 20) > 0 && alpha(&l, 50, 20) < 255, "soft edge onto the line");
    assert_eq!(d, DirtyRect::new(0, 0, 51, 60));
}

#[test]
fn fill_leaks_without_the_line() {
    let mut l = LayerPixels::new(100, 60);
    let d = flood_fill(&mut l, Some(&sample(100, 60, None)), 20, 20, RED, 0.1, 0);
    assert_eq!(alpha(&l, 80, 20), 255);
    assert_eq!(d, DirtyRect::new(0, 0, 100, 60));
}

#[test]
fn fill_in_layer_itself_treats_transparency_as_one_region() {
    let mut l = LayerPixels::new(80, 40);
    for y in 0..40 {
        let i = (y * 80 + 40) * 4;
        l.data[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
    }
    flood_fill(&mut l, None, 5, 5, RED, 0.0, 0);
    assert_eq!(l.premul_at(39, 39), Some([255, 0, 0, 255]));
    assert_eq!(l.premul_at(40, 10).unwrap()[3], 255);
    assert_eq!(alpha(&l, 60, 10), 0);
}

#[test]
fn tolerance_controls_the_region() {
    let img = RgbaImage::from_fn(60, 20, |x, _| if x < 30 { Px([200, 200, 200, 255]) } else { Px([210, 210, 210, 255]) });
    let mut strict = LayerPixels::new(60, 20);
    flood_fill(&mut strict, Some(&img), 5, 5, RED, 0.0, 0);
    assert_eq!(alpha(&strict, 50, 5), 0);
    let mut loose = LayerPixels::new(60, 20);
    flood_fill(&mut loose, Some(&img), 5, 5, RED, 0.1, 0);
    assert_eq!(alpha(&loose, 50, 5), 255);
}

#[test]
fn expand_tucks_under_lines() {
    let img = sample(100, 40, Some((49, 52)));
    let mut plain = LayerPixels::new(100, 40);
    flood_fill(&mut plain, Some(&img), 10, 10, RED, 0.1, 0);
    assert_eq!(alpha(&plain, 49, 10), 128);
    assert_eq!(alpha(&plain, 50, 10), 0);
    let mut grown = LayerPixels::new(100, 40);
    let d = flood_fill(&mut grown, Some(&img), 10, 10, RED, 0.1, 2);
    assert_eq!(alpha(&grown, 49, 10), 255);
    assert_eq!(alpha(&grown, 50, 10), 255);
    assert_eq!(alpha(&grown, 51, 10), 128);
    assert_eq!(alpha(&grown, 52, 10), 0);
    assert_eq!(d.right(), 52);
}

#[test]
fn fill_outside_or_on_wall_does_nothing() {
    let mut l = LayerPixels::new(20, 20);
    assert!(flood_fill(&mut l, None, -1, 5, RED, 0.0, 0).is_empty());
    assert!(flood_fill(&mut l, None, 5, 20, RED, 0.0, 0).is_empty());
    let small = sample(10, 10, None);
    assert!(flood_fill(&mut l, Some(&small), 15, 15, RED, 0.0, 0).is_empty());
    assert!(l.is_transparent());
    // a smaller sample limits the fill to its area (plus the soft edge)
    let d = flood_fill(&mut l, Some(&small), 2, 2, RED, 0.0, 0);
    assert_eq!(d, DirtyRect::new(0, 0, 11, 11));
}

#[test]
fn translucent_fill_is_source_over() {
    let mut l = LayerPixels::new(10, 10);
    flood_fill(&mut l, None, 0, 0, Rgba::new(0, 0, 255, 128), 0.0, 0);
    assert_eq!(l.premul_at(5, 5), Some([0, 0, 128, 128]));
}

fn grad(kind: GradientKind, stops: &[(f64, &str)]) -> Gradient {
    Gradient {
        kind,
        stops: stops.iter().map(|(o, c)| Stop { offset: *o, color: c.to_string() }).collect(),
        units: GradientUnits::Box,
        spread: Spread::Pad,
        x1: None,
        y1: None,
        x2: None,
        y2: None,
        cx: None,
        cy: None,
        r: None,
        fx: None,
        fy: None,
    }
}

fn close(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter().zip(b).all(|(x, y)| (*x as i32 - y as i32).abs() <= tol)
}

#[test]
fn linear_gradient_endpoints() {
    let mut l = LayerPixels::new(100, 200);
    let g = grad(GradientKind::Linear, &[(0.0, "#ff0000"), (1.0, "#0000ff")]);
    let d = gradient(&mut l, &g, None);
    assert_eq!(d, DirtyRect::new(0, 0, 100, 200));
    // default: top → bottom
    assert!(close(l.premul_at(50, 0).unwrap(), [255, 0, 0, 255], 3), "{:?}", l.premul_at(50, 0));
    assert!(close(l.premul_at(50, 199).unwrap(), [0, 0, 255, 255], 3));
    assert!(close(l.premul_at(50, 100).unwrap(), [127, 0, 128, 255], 3));
    // horizontal with explicit points
    let mut g2 = grad(GradientKind::Linear, &[(0.0, "black"), (1.0, "white")]);
    g2.x2 = Some(1.0);
    g2.y2 = Some(0.0);
    let mut l2 = LayerPixels::new(100, 10);
    gradient(&mut l2, &g2, None);
    assert!(close(l2.premul_at(0, 5).unwrap(), [0, 0, 0, 255], 3));
    assert!(close(l2.premul_at(99, 5).unwrap(), [255, 255, 255, 255], 3));
}

#[test]
fn radial_gradient_centre_and_rim() {
    let mut l = LayerPixels::new(101, 101);
    gradient(&mut l, &grad(GradientKind::Radial, &[(0.0, "#ffffff"), (1.0, "#000000")]), None);
    assert!(close(l.premul_at(50, 50).unwrap(), [255, 255, 255, 255], 3));
    assert!(close(l.premul_at(0, 0).unwrap(), [0, 0, 0, 255], 1));
    assert!(close(l.premul_at(100, 50).unwrap(), [0, 0, 0, 255], 6));
}

#[test]
fn gradient_rect_user_units_and_spread() {
    let mut l = LayerPixels::new(100, 100);
    let mut g = grad(GradientKind::Linear, &[(0.0, "#000"), (1.0, "#fff")]);
    g.units = GradientUnits::User;
    g.x1 = Some(0.0);
    g.y1 = Some(0.0);
    g.x2 = Some(10.0);
    g.y2 = Some(0.0);
    g.spread = Spread::Repeat;
    let d = gradient(&mut l, &g, Some([20, 20, 40, 40]));
    assert_eq!(d, DirtyRect::new(20, 20, 40, 40));
    assert_eq!(alpha(&l, 10, 10), 0);
    assert_eq!(alpha(&l, 70, 30), 0);
    // repeat: x = 20.5 and x = 30.5 have the same t (0.05)
    assert_eq!(l.premul_at(20, 30), l.premul_at(30, 30));
    assert!(close(l.premul_at(29, 30).unwrap(), [242, 242, 242, 255], 3));
}

#[test]
fn transparent_stops_interpolate_premultiplied() {
    let mut l = LayerPixels::new(10, 101);
    gradient(&mut l, &grad(GradientKind::Linear, &[(0.0, "#ffffff"), (1.0, "#ffffff00")]), None);
    let p = l.premul_at(5, 50).unwrap();
    assert!(close(p, [127, 127, 127, 127], 3), "{p:?}");
}

#[test]
fn bad_gradient_stops_error_with_path() {
    let mut l = LayerPixels::new(10, 10);
    let g = grad(GradientKind::Linear, &[(0.0, "#fff"), (1.0, "blurple")]);
    let e = try_gradient(&mut l, &g, None).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.to_line().contains("stops[1]"), "{}", e.to_line());
    assert!(l.is_transparent());
    // lenient form skips the bad stop
    assert!(!gradient(&mut l, &g, None).is_empty());
    assert_eq!(l.premul_at(5, 5), Some([255, 255, 255, 255]));
    let none = grad(GradientKind::Linear, &[]);
    assert!(try_gradient(&mut l, &none, None).is_err());
}

#[test]
fn clear_rect_and_all() {
    let mut l = LayerPixels::new(20, 20);
    l.data.fill(255);
    let d = clear(&mut l, Some([5, 5, 100, 4]));
    assert_eq!(d, DirtyRect::new(5, 5, 15, 4));
    assert_eq!(alpha(&l, 4, 6), 255);
    assert_eq!(alpha(&l, 19, 6), 0);
    assert_eq!(alpha(&l, 10, 9), 255);
    assert!(clear(&mut l, Some([50, 50, 5, 5])).is_empty());
    assert_eq!(clear(&mut l, None), DirtyRect::new(0, 0, 20, 20));
    assert!(l.is_transparent());
}

#[test]
#[ignore = "perf: run with --release -- --ignored"]
fn perf_flood_fill_one_megapixel() {
    let img = sample(1024, 1024, None);
    let base = LayerPixels::new(1024, 1024);
    let mut ms = f64::MAX;
    for _ in 0..5 {
        let mut l = base.clone();
        let t = std::time::Instant::now();
        flood_fill(&mut l, Some(&img), 512, 512, RED, 0.1, 2);
        ms = ms.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("flood fill 1 MP: {ms:.2} ms");
    assert!(ms < 40.0, "{ms} ms");
}
