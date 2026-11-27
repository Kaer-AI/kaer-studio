//! Ink strokes: closed, deterministic outlines with tapers, dots and clean corners.

use kaer_render::ink::{ink_bounds, ink_length, ink_outline, ink_outlines, ink_path, InkOptions};

fn wave() -> Vec<[f64; 3]> {
    (0..40)
        .map(|i| {
            let t = i as f64 / 39.0;
            [20.0 + t * 300.0, 100.0 + (t * 9.0).sin() * 30.0, 0.3 + 0.7 * (t * 3.0).sin().abs()]
        })
        .collect()
}

/// Max half-width of the outline among vertices whose x is within `dx` of `x`.
fn half_width_at(rings: &[Vec<[f64; 2]>], x: f64, dx: f64, cy: f64) -> f64 {
    rings.iter().flatten().filter(|p| (p[0] - x).abs() <= dx).map(|p| (p[1] - cy).abs()).fold(0.0, f64::max)
}

#[test]
fn path_is_closed_non_empty_and_deterministic() {
    let o = InkOptions::default();
    let a = ink_path(&wave(), &o);
    let b = ink_path(&wave(), &o);
    assert_eq!(a, b);
    assert!(a.starts_with('M'));
    assert!(a.ends_with('Z'));
    assert_eq!(a.matches('M').count(), a.matches('Z').count());
    assert!(a.len() > 100);
    assert!(!a.contains("NaN") && !a.contains("inf"));
}

#[test]
fn tapered_ends_are_narrower() {
    let pts = [[0.0, 0.0, 1.0], [100.0, 0.0, 1.0], [200.0, 0.0, 1.0]];
    let o = InkOptions { size: 20.0, taper_start: 60.0, taper_end: 60.0, ..Default::default() };
    let rings = ink_outlines(&pts, &o);
    let mid = half_width_at(&rings, 100.0, 4.0, 0.0);
    assert!((mid - 10.0).abs() < 0.5, "mid half-width {mid}");
    assert!(half_width_at(&rings, 10.0, 3.0, 0.0) < mid * 0.6);
    assert!(half_width_at(&rings, 190.0, 3.0, 0.0) < mid * 0.6);
    // without taper the ends stay full width (round caps)
    let flat = ink_outlines(&pts, &InkOptions { size: 20.0, ..Default::default() });
    assert!(half_width_at(&flat, 10.0, 3.0, 0.0) > 9.0);
}

#[test]
fn pressure_and_thinning_narrow_the_line() {
    let line = |p: f64| [[0.0, 0.0, p], [100.0, 0.0, p], [200.0, 0.0, p]];
    let o = InkOptions { size: 20.0, thinning: 0.8, ..Default::default() };
    let hi = half_width_at(&ink_outlines(&line(1.0), &o), 100.0, 4.0, 0.0);
    let lo = half_width_at(&ink_outlines(&line(0.1), &o), 100.0, 4.0, 0.0);
    assert!(lo < hi * 0.5, "lo {lo} hi {hi}");
    let none = InkOptions { thinning: 0.0, ..o };
    let same = half_width_at(&ink_outlines(&line(0.1), &none), 100.0, 4.0, 0.0);
    assert!((same - 10.0).abs() < 0.5);
}

#[test]
fn one_point_is_a_dot_and_two_points_a_capsule() {
    let o = InkOptions { size: 10.0, ..Default::default() };
    let dot = ink_outlines(&[[50.0, 50.0, 1.0]], &o);
    assert_eq!(dot.len(), 1);
    let b = ink_bounds(&[[50.0, 50.0, 1.0]], &o).unwrap();
    assert!((b[2] - 10.0).abs() < 0.2 && (b[3] - 10.0).abs() < 0.2, "{b:?}");
    assert!(ink_path(&[[50.0, 50.0, -1.0]], &o).ends_with('Z'));
    let cap = ink_bounds(&[[0.0, 0.0, -1.0], [40.0, 0.0, -1.0]], &InkOptions { simulate_pressure: false, ..o }).unwrap();
    assert!((cap[0] + 5.0).abs() < 0.3 && (cap[2] - 50.0).abs() < 0.5 && (cap[3] - 10.0).abs() < 0.3, "{cap:?}");
    // repeated identical points are a dot too
    assert_eq!(ink_outlines(&[[5.0, 5.0, 1.0], [5.0, 5.0, 1.0]], &o).len(), 1);
}

#[test]
fn sharp_corners_have_no_spikes() {
    // A hairpin and a zig-zag: nothing may stick out beyond the input bounds by more
    // than the stroke radius (plus a small allowance for the round join).
    let cases: [Vec<[f64; 3]>; 2] = [
        vec![[0.0, 0.0, 1.0], [200.0, 0.0, 1.0], [0.0, 6.0, 1.0]],
        vec![[0.0, 0.0, 1.0], [50.0, 80.0, 1.0], [100.0, 0.0, 1.0], [150.0, 80.0, 1.0], [200.0, 0.0, 1.0]],
    ];
    for pts in cases {
        let o = InkOptions { size: 16.0, smoothing: 0.0, streamline: 0.0, ..Default::default() };
        let b = ink_bounds(&pts, &o).unwrap();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in &pts {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let slack = 8.0 * 1.25;
        assert!(b[0] >= x0 - slack && b[1] >= y0 - slack, "{b:?}");
        assert!(b[0] + b[2] <= x1 + slack && b[1] + b[3] <= y1 + slack, "{b:?}");
        assert!(ink_path(&pts, &o).ends_with('Z'));
    }
}

#[test]
fn outline_polygon_is_closed_and_finite() {
    let poly = ink_outline(&wave(), &InkOptions::default());
    assert!(poly.len() > 10);
    assert!(poly.iter().all(|p| p[0].is_finite() && p[1].is_finite()));
    let corner = ink_outline(&[[0.0, 0.0, 1.0], [100.0, 0.0, 1.0], [0.0, 5.0, 1.0]], &InkOptions { smoothing: 0.0, streamline: 0.0, ..Default::default() });
    // multi-ring polygons return to the first ring's start
    assert_eq!(corner.first(), corner.last());
}

#[test]
fn bad_input_is_ignored() {
    let o = InkOptions::default();
    assert_eq!(ink_path(&[], &o), "");
    assert!(ink_outline(&[], &o).is_empty());
    assert!(ink_bounds(&[[f64::NAN, 0.0, 1.0]], &o).is_none());
    let p = ink_path(&[[0.0, 0.0, 1.0], [f64::NAN, 3.0, 1.0], [50.0, 0.0, f64::NAN]], &o);
    assert!(p.starts_with('M') && !p.contains("NaN"));
    let weird = InkOptions { size: f64::NAN, thinning: 9.0, smoothing: -1.0, streamline: f64::INFINITY, taper_start: -5.0, taper_end: f64::NAN, simulate_pressure: true };
    assert!(ink_path(&wave(), &weird).ends_with('Z'));
}

#[test]
fn simulated_pressure_varies_with_speed() {
    // slow start (dense points) then fast (sparse): the fast part is thinner
    let mut pts: Vec<[f64; 3]> = (0..30).map(|i| [i as f64 * 1.0, 0.0, -1.0]).collect();
    pts.extend((1..6).map(|i| [29.0 + i as f64 * 40.0, 0.0, -1.0]));
    let o = InkOptions { size: 16.0, ..Default::default() };
    let rings = ink_outlines(&pts, &o);
    let slow = half_width_at(&rings, 20.0, 2.0, 0.0);
    let fast = half_width_at(&rings, 200.0, 2.0, 0.0);
    assert!(fast < slow, "slow {slow} fast {fast}");
    assert!((ink_length(&pts) - 229.0).abs() < 1e-9);
}
