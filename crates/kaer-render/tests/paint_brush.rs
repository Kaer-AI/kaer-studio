//! Brush engine behaviour: dirty rects, opacity/flow semantics, eraser, blur,
//! straight segments at smoothing 0, determinism.

use kaer_core::color::Rgba;
use kaer_render::paint::{stroke, Brush, BrushPreset, DirtyRect, LayerPixels};

fn stroke_pts() -> Vec<[f32; 3]> {
    vec![[40.0, 100.0, -1.0], [80.0, 80.0, 0.8], [120.0, 110.0, 0.6], [160.0, 95.0, 0.9]]
}

fn opaque_layer(w: u32, h: u32, c: [u8; 4]) -> LayerPixels {
    let mut l = LayerPixels::new(w, h);
    for px in l.data.chunks_exact_mut(4) {
        px.copy_from_slice(&c);
    }
    l
}

fn changed_outside(before: &LayerPixels, after: &LayerPixels, d: DirtyRect) -> usize {
    let mut n = 0;
    for y in 0..before.h as i32 {
        for x in 0..before.w as i32 {
            if !d.contains(x, y) && before.premul_at(x, y) != after.premul_at(x, y) {
                n += 1;
            }
        }
    }
    n
}

fn changed_inside(before: &LayerPixels, after: &LayerPixels, d: DirtyRect) -> usize {
    let mut n = 0;
    for y in d.y..d.bottom() {
        for x in d.x..d.right() {
            if before.premul_at(x, y) != after.premul_at(x, y) {
                n += 1;
            }
        }
    }
    n
}

/// Vertical stripes 3 px wide: opaque red, then clear.
fn stripes(w: u32, h: u32) -> LayerPixels {
    let mut l = LayerPixels::new(w, h);
    for (i, px) in l.data.chunks_exact_mut(4).enumerate() {
        if (i % w as usize / 3) & 1 == 0 {
            px.copy_from_slice(&[200, 10, 10, 255]);
        }
    }
    l
}

/// Opaque red left of x = `edge`, clear right of it.
fn red_left_of(w: u32, h: u32, edge: usize) -> LayerPixels {
    let mut l = LayerPixels::new(w, h);
    for (i, px) in l.data.chunks_exact_mut(4).enumerate() {
        if i % (w as usize) < edge {
            px.copy_from_slice(&[200, 10, 10, 255]);
        }
    }
    l
}

fn max_alpha(l: &LayerPixels) -> u8 {
    l.data.chunks_exact(4).map(|p| p[3]).max().unwrap_or(0)
}

#[test]
fn every_preset_paints_inside_its_dirty_rect_only() {
    let color = Rgba::new(40, 90, 160, 255);
    for preset in BrushPreset::ALL {
        let before = match preset {
            BrushPreset::Eraser => opaque_layer(200, 200, [200, 10, 10, 255]),
            BrushPreset::Blur => stripes(200, 200),
            _ => LayerPixels::new(200, 200),
        };
        let mut layer = before.clone();
        let brush = Brush::preset(preset, 20.0, color);
        let d = stroke(&mut layer, &stroke_pts(), &brush);
        assert!(!d.is_empty(), "{preset:?} dirty rect empty");
        assert!(d.x >= 0 && d.y >= 0 && d.right() <= 200 && d.bottom() <= 200, "{preset:?} dirty {d:?} outside layer");
        assert!(changed_inside(&before, &layer, d) > 50, "{preset:?} changed too little");
        assert_eq!(changed_outside(&before, &layer, d), 0, "{preset:?} changed pixels outside {d:?}");
        // premultiplied invariant
        assert!(layer.data.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]), "{preset:?} broke premultiplication");
    }
}

#[test]
fn presets_have_names_and_parse_back() {
    for (p, name) in BrushPreset::ALL.iter().zip(BrushPreset::NAMES) {
        assert_eq!(p.name(), *name);
        assert_eq!(BrushPreset::parse(name), Some(*p));
        assert!(p.default_size() > 0.0);
    }
}

#[test]
fn round_and_marker_do_not_darken_on_self_overlap() {
    for (preset, cap) in [(BrushPreset::Round, 0.5f32), (BrushPreset::Marker, 0.75), (BrushPreset::Ink, 0.5)] {
        let mut layer = LayerPixels::new(200, 100);
        let mut brush = Brush::preset(preset, 24.0, Rgba::BLACK);
        brush.opacity = cap;
        // A zig-zag that crosses itself many times.
        let pts: Vec<[f32; 3]> = (0..12).map(|i| [if i % 2 == 0 { 30.0 } else { 170.0 }, 50.0 + (i % 3) as f32, 1.0]).collect();
        stroke(&mut layer, &pts, &brush);
        let limit = (cap * 255.0).round() as u8 + 1;
        assert!(max_alpha(&layer) <= limit, "{preset:?}: {} > {limit}", max_alpha(&layer));
        assert!(max_alpha(&layer) + 2 >= limit, "{preset:?} never reached its opacity");
    }
}

#[test]
fn airbrush_builds_up_within_a_stroke() {
    let brush = Brush::preset(BrushPreset::Airbrush, 60.0, Rgba::BLACK);
    let mut once = LayerPixels::new(200, 100);
    stroke(&mut once, &[[30.0, 50.0, 1.0], [170.0, 50.0, 1.0]], &brush);
    let mut many = LayerPixels::new(200, 100);
    let pts: Vec<[f32; 3]> = (0..8).map(|i| [if i % 2 == 0 { 30.0 } else { 170.0 }, 50.0, 1.0]).collect();
    stroke(&mut many, &pts, &brush);
    let a1 = once.premul_at(100, 50).unwrap()[3];
    let a2 = many.premul_at(100, 50).unwrap()[3];
    assert!(a1 > 0 && a1 < 230, "single pass alpha {a1}");
    assert!(a2 > a1 + 30, "airbrush did not build up: {a1} -> {a2}");
    // and across strokes
    let mut twice = once.clone();
    stroke(&mut twice, &[[30.0, 50.0, 1.0], [170.0, 50.0, 1.0]], &brush);
    assert!(twice.premul_at(100, 50).unwrap()[3] > a1);
}

#[test]
fn eraser_clears() {
    let mut layer = opaque_layer(100, 100, [10, 20, 30, 255]);
    let brush = Brush::preset(BrushPreset::Eraser, 30.0, Rgba::BLACK);
    let d = stroke(&mut layer, &[[10.0, 50.0, 1.0], [90.0, 50.0, 1.0]], &brush);
    assert!(d.contains(50, 50));
    assert_eq!(layer.premul_at(50, 50), Some([0, 0, 0, 0]));
    assert_eq!(layer.premul_at(50, 5), Some([10, 20, 30, 255]));
}

#[test]
fn strokes_are_deterministic() {
    for preset in BrushPreset::ALL {
        let brush = Brush::preset(preset, 16.0, Rgba::new(200, 50, 50, 255));
        let mut a = LayerPixels::new(200, 200);
        let mut b = LayerPixels::new(200, 200);
        stroke(&mut a, &stroke_pts(), &brush);
        stroke(&mut b, &stroke_pts(), &brush);
        assert_eq!(a.data, b.data, "{preset:?} not deterministic");
    }
}

#[test]
fn textured_presets_differ_from_round() {
    let pts = stroke_pts();
    let mut round = LayerPixels::new(200, 200);
    stroke(&mut round, &pts, &Brush::preset(BrushPreset::Round, 16.0, Rgba::BLACK));
    for preset in [BrushPreset::Pencil, BrushPreset::Chalk, BrushPreset::Watercolor] {
        let mut l = LayerPixels::new(200, 200);
        let mut b = Brush::preset(preset, 16.0, Rgba::BLACK);
        b.hardness = 0.8;
        b.opacity = 1.0;
        b.pressure_opacity = false;
        stroke(&mut l, &pts, &b);
        // texture => alpha varies within the stroke core
        let alphas: Vec<u8> = (90..=110).filter_map(|y| l.premul_at(100, y).map(|p| p[3])).filter(|&a| a > 0).collect();
        let min = alphas.iter().copied().min().unwrap_or(0);
        let max = alphas.iter().copied().max().unwrap_or(0);
        assert!(max > min + 10, "{preset:?} looks untextured ({min}..{max})");
    }
}

#[test]
fn watercolor_edges_are_darker_than_interior() {
    let mut l = LayerPixels::new(200, 100);
    let mut b = Brush::preset(BrushPreset::Watercolor, 40.0, Rgba::BLACK);
    b.pressure_size = false;
    stroke(&mut l, &[[20.0, 50.0, 1.0], [180.0, 50.0, 1.0]], &b);
    let col: Vec<u8> = (25..=50).map(|y| l.premul_at(100, y).unwrap()[3]).collect();
    let centre = col[col.len() - 1] as i32;
    let rim = *col.iter().max().unwrap() as i32;
    assert!(rim > centre + 15, "no wet edge: rim {rim} centre {centre}");
}

#[test]
fn ink_pressure_drives_width() {
    let width = |p: f32| {
        let mut l = LayerPixels::new(200, 100);
        stroke(&mut l, &[[20.0, 50.0, p], [180.0, 50.0, p]], &Brush::preset(BrushPreset::Ink, 20.0, Rgba::BLACK));
        (0..100).filter(|&y| l.premul_at(100, y).unwrap()[3] > 128).count()
    };
    let thin = width(0.1);
    let thick = width(1.0);
    assert!(thick >= 18 && thin < thick / 2, "thin {thin} thick {thick}");
}

#[test]
fn ink_tapers_at_the_ends() {
    let mut l = LayerPixels::new(300, 100);
    stroke(&mut l, &[[20.0, 50.0, 1.0], [280.0, 50.0, 1.0]], &Brush::preset(BrushPreset::Ink, 20.0, Rgba::BLACK));
    let w = |x: i32| (0..100).filter(|&y| l.premul_at(x, y).unwrap()[3] > 128).count();
    assert!(w(23) < w(150), "start {} mid {}", w(23), w(150));
    assert!(w(277) < w(150));
}

#[test]
fn degenerate_input_is_safe() {
    let brush = Brush::preset(BrushPreset::Round, 10.0, Rgba::BLACK);
    let mut l = LayerPixels::new(50, 50);
    assert!(stroke(&mut l, &[], &brush).is_empty());
    assert!(stroke(&mut l, &[[f32::NAN, 1.0, 1.0], [f32::INFINITY, 2.0, 1.0]], &brush).is_empty());
    assert!(stroke(&mut l, &[[500.0, 500.0, 1.0], [600.0, 500.0, 1.0]], &brush).is_empty());
    assert!(l.is_transparent());
    // single point: a dab
    let d = stroke(&mut l, &[[25.0, 25.0, -1.0]], &brush);
    assert!(d.contains(25, 25) && l.premul_at(25, 25).unwrap()[3] > 200);
    // silly brush values are clamped, not panics
    let mut weird = brush.clone();
    weird.size = f32::NAN;
    weird.spacing = 0.0;
    weird.opacity = 7.0;
    weird.flow = -1.0;
    stroke(&mut l, &[[0.0, 0.0, 1.0], [49.0, 49.0, 1.0]], &weird);
    let mut empty = LayerPixels::new(0, 0);
    assert!(stroke(&mut empty, &[[0.0, 0.0, 1.0]], &brush).is_empty());
}

/// blake3 of the layer bytes (16 hex chars).
fn digest(l: &LayerPixels) -> String {
    blake3::hash(&l.data).to_hex().as_str()[..16].to_string()
}

/// Golden pixels of smoothed strokes (every preset's default smoothing is > 0), taken
/// before `smoothing: 0` switched to straight segments: smoothing > 0 must not change.
#[test]
fn smoothed_strokes_keep_their_pixels() {
    let pts: Vec<[f32; 3]> = vec![[20.0, 150.0, -1.0], [60.0, 40.0, 0.8], [110.0, 160.0, 0.3], [170.0, 60.0, 1.0], [230.0, 140.0, 0.6]];
    let color = Rgba::new(40, 90, 160, 255);
    let presets = [
        BrushPreset::Round,
        BrushPreset::Pencil,
        BrushPreset::Ink,
        BrushPreset::Marker,
        BrushPreset::Airbrush,
        BrushPreset::Watercolor,
        BrushPreset::Chalk,
        BrushPreset::Eraser,
    ];
    let mut got = Vec::new();
    for preset in presets {
        let mut l = if preset == BrushPreset::Eraser { opaque_layer(256, 200, [200, 10, 10, 255]) } else { LayerPixels::new(256, 200) };
        stroke(&mut l, &pts, &Brush::preset(preset, 18.0, color));
        got.push(format!("{}={}", preset.name(), digest(&l)));
    }
    for s in [0.01f32, 0.5, 1.0] {
        let mut l = LayerPixels::new(256, 200);
        let mut b = Brush::preset(BrushPreset::Round, 9.0, color);
        b.smoothing = s;
        b.hardness = 1.0;
        stroke(&mut l, &pts, &b);
        got.push(format!("round@{s}={}", digest(&l)));
    }
    let want: Vec<String> = GOLDEN.iter().map(|s| s.to_string()).collect();
    assert_eq!(got, want);
}

const GOLDEN: &[&str] = &[
    "round=91440ff994060987",
    "pencil=a203529cd46200b2",
    "ink=6c4012c2f8e8acd3",
    "marker=8385d839bd10007a",
    "airbrush=505ff8ac93f48391",
    "watercolor=999e7587a2cff73f",
    "chalk=b1348c347b84dd53",
    "eraser=35cdc5f11791a7fd",
    "round@0.01=987aa56b4e1e2c69",
    "round@0.5=5ef52d18f548d251",
    "round@1=b32bae51a8c9289f",
];

#[test]
fn smoothing_zero_draws_straight_segments() {
    // A skyline with right-angle corners: a spline through it bulges past them.
    let pts: Vec<[f32; 3]> =
        [[20.0, 150.0], [20.0, 50.0], [120.0, 50.0], [120.0, 150.0], [220.0, 150.0], [220.0, 50.0]].iter().map(|p| [p[0], p[1], 1.0]).collect();
    let mut b = Brush::preset(BrushPreset::Round, 10.0, Rgba::BLACK);
    b.smoothing = 0.0;
    b.hardness = 1.0;
    let mut l = LayerPixels::new(256, 200);
    let d = stroke(&mut l, &pts, &b);
    // dabs (radius 5) only on the segments: x 20–220, y 50–150
    assert_eq!(d, DirtyRect::new(14, 44, 212, 112));
    let a = |x: i32, y: i32| l.premul_at(x, y).unwrap()[3];
    for x in [30, 70, 110] {
        assert_eq!((a(x, 47), a(x, 50), a(x, 53)), (255, 255, 255), "top run at x={x}");
        assert_eq!(a(x, 43), 0, "nothing above the top run at x={x}");
    }
    for y in [60, 100, 140] {
        assert_eq!((a(17, y), a(20, y), a(23, y)), (255, 255, 255), "left post at y={y}");
        assert_eq!((a(13, y), a(27, y)), (0, 0), "the post is straight at y={y}");
    }
    // the corner is the round end of a dab, not a curve cutting inside it
    assert_eq!(a(20, 50), 255);
    assert_eq!(a(70, 60), 0, "the inside of the corner stays clear");
}

#[test]
fn smoothing_zero_still_interpolates_pressure() {
    let mut b = Brush::preset(BrushPreset::Round, 20.0, Rgba::BLACK);
    b.smoothing = 0.0;
    b.hardness = 1.0;
    let mut l = LayerPixels::new(200, 100);
    stroke(&mut l, &[[20.0, 50.0, 0.0], [100.0, 50.0, 1.0], [180.0, 50.0, 0.0]], &b);
    let width = |x: i32| (0..100).filter(|&y| l.premul_at(x, y).unwrap()[3] > 128).count();
    let (w40, w70, w100, w130, w160) = (width(40), width(70), width(100), width(130), width(160));
    assert!(w40 < w70 && w70 < w100, "{w40} {w70} {w100}");
    assert!(w160 < w130 && w130 < w100, "{w100} {w130} {w160}");
    assert!(w100 >= 17, "full pressure is full size: {w100}");
}

#[test]
fn blur_softens_what_is_under_it_only() {
    let before = red_left_of(200, 100, 100);
    let mut l = before.clone();
    let mut b = Brush::preset(BrushPreset::Blur, 30.0, Rgba::BLACK);
    b.hardness = 1.0;
    let d = stroke(&mut l, &[[100.0, 30.0, 1.0], [100.0, 70.0, 1.0]], &b);
    assert_eq!(changed_outside(&before, &l, d), 0);
    let a = |x: i32, y: i32| l.premul_at(x, y).unwrap()[3];
    // under the brush the hard edge at x = 100 turns into a ramp
    assert!(a(98, 50) < 255 && a(101, 50) > 0, "{} {}", a(98, 50), a(101, 50));
    assert!(a(95, 50) > a(98, 50) && a(98, 50) > a(101, 50) && a(101, 50) > a(104, 50));
    // away from it the edge stays hard and flat areas stay put
    assert_eq!((a(99, 5), a(100, 5)), (255, 0));
    assert_eq!(l.premul_at(60, 50), Some([200, 10, 10, 255]));
    assert_eq!(l.premul_at(140, 50), Some([0, 0, 0, 0]));
    // it mixes what is there (premultiplied red), it does not paint a colour
    assert!(l.data.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    let p = l.premul_at(100, 50).unwrap();
    assert!(p[3] > 0 && (p[0] as i32 - 200 * p[3] as i32 / 255).abs() <= 2, "{p:?}");
}

#[test]
fn blur_strength_follows_opacity_and_hardness() {
    let run = |x: f32, opacity: f32, hardness: f32| {
        let mut l = red_left_of(200, 100, 100);
        let mut b = Brush::preset(BrushPreset::Blur, 30.0, Rgba::BLACK);
        b.opacity = opacity;
        b.hardness = hardness;
        stroke(&mut l, &[[x, 30.0, 1.0], [x, 70.0, 1.0]], &b);
        l.premul_at(98, 50).unwrap()[3]
    };
    assert_eq!(run(100.0, 0.0, 1.0), 255, "opacity 0 changes nothing");
    let (half, full) = (run(100.0, 0.5, 1.0), run(100.0, 1.0, 1.0));
    assert!(full < half && half < 255, "full {full} half {half}");
    // 10 px off the brush centre a soft brush blurs less than a hard one
    let (soft, hard) = (run(110.0, 1.0, 0.0), run(110.0, 1.0, 1.0));
    assert!(hard < soft && soft < 255, "hard {hard} soft {soft}");
    // a flat colour stays flat, right up to the layer border
    let mut flat = opaque_layer(120, 80, [30, 60, 90, 200]);
    let before = flat.clone();
    stroke(&mut flat, &[[0.0, 0.0, 1.0], [119.0, 79.0, 1.0], [0.0, 79.0, 1.0]], &Brush::preset(BrushPreset::Blur, 40.0, Rgba::BLACK));
    assert!(flat.data == before.data, "blurring a flat colour changed it");
}

#[test]
fn thin_pencil_line_is_continuous() {
    let mut l = LayerPixels::new(200, 50);
    let mut b = Brush::preset(BrushPreset::Round, 1.0, Rgba::BLACK);
    b.smoothing = 0.0;
    stroke(&mut l, &[[10.0, 25.3, 1.0], [190.0, 25.3, 1.0]], &b);
    for x in 12..188 {
        let a = (20..30).map(|y| l.premul_at(x, y).unwrap()[3] as u32).sum::<u32>();
        assert!(a > 40, "gap at x={x}");
    }
}

/// Best wall time in ms over a few runs (the build host is shared, so one run is noisy).
fn best_ms(mut f: impl FnMut()) -> f64 {
    (0..5)
        .map(|_| {
            let t = std::time::Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .fold(f64::MAX, f64::min)
}

fn perf_points(n: usize, w: f32, h: f32) -> Vec<[f32; 3]> {
    (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            [t * w, h * 0.5 + (t * 12.0).sin() * h * 0.3, 0.5 + 0.5 * (t * 7.0).cos()]
        })
        .collect()
}

#[test]
#[ignore = "perf: run with --release -- --ignored"]
fn perf_round_120_200_points() {
    let mut l = LayerPixels::new(2048, 1536);
    let b = Brush::preset(BrushPreset::Round, 120.0, Rgba::new(59, 91, 138, 255));
    let pts = perf_points(200, 2048.0, 1536.0);
    let ms = best_ms(|| {
        stroke(&mut l, &pts, &b);
    });
    eprintln!("round 120 x 200 pts: {ms:.2} ms");
    assert!(ms < 25.0, "{ms} ms");
}

#[test]
#[ignore = "perf: run with --release -- --ignored"]
fn perf_pencil_4_500_points() {
    let mut l = LayerPixels::new(2048, 1536);
    let b = Brush::preset(BrushPreset::Pencil, 4.0, Rgba::BLACK);
    let pts = perf_points(500, 1500.0, 800.0);
    let ms = best_ms(|| {
        stroke(&mut l, &pts, &b);
    });
    eprintln!("pencil 4 x 500 pts: {ms:.2} ms");
    assert!(ms < 5.0, "{ms} ms");
}

/// Big soft airbrush passes over a full-HD layer (item: large airbrush strokes).
#[test]
#[ignore = "perf: run with --release -- --ignored"]
fn perf_airbrush_800_three_strokes() {
    let mut l = LayerPixels::new(1920, 1080);
    let b = Brush::preset(BrushPreset::Airbrush, 800.0, Rgba::new(120, 160, 220, 255));
    let strokes = [perf_points(60, 1920.0, 1080.0), perf_points(30, 1200.0, 900.0), perf_points(90, 1900.0, 600.0)];
    let ms = best_ms(|| {
        for pts in &strokes {
            stroke(&mut l, pts, &b);
        }
    });
    eprintln!("airbrush 800 x 3 strokes on 1920x1080: {ms:.1} ms");
    assert!(ms < 1500.0, "{ms} ms");
}
