//! Small SVG path-data writer shared by generated shapes and the SVG importer.
//! Numbers are written with [`kaer_core::geom::fmt_num`] (at most 3 decimals).

use kaer_core::geom::fmt_num;
use std::f64::consts::{FRAC_PI_2, PI};

/// Builds an SVG `d` string: `M10 20 L30 40 C… Z`.
#[derive(Clone, Debug, Default)]
pub(crate) struct PathData {
    d: String,
}

impl PathData {
    pub(crate) fn new() -> Self {
        PathData::default()
    }

    fn cmd(&mut self, c: char, nums: &[f64]) {
        if !self.d.is_empty() {
            self.d.push(' ');
        }
        self.d.push(c);
        for (i, n) in nums.iter().enumerate() {
            if i > 0 {
                self.d.push(' ');
            }
            self.d.push_str(&fmt_num(*n));
        }
    }

    pub(crate) fn move_to(&mut self, x: f64, y: f64) {
        self.cmd('M', &[x, y]);
    }

    pub(crate) fn line_to(&mut self, x: f64, y: f64) {
        self.cmd('L', &[x, y]);
    }

    pub(crate) fn quad_to(&mut self, x1: f64, y1: f64, x: f64, y: f64) {
        self.cmd('Q', &[x1, y1, x, y]);
    }

    pub(crate) fn cubic_to(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) {
        self.cmd('C', &[x1, y1, x2, y2, x, y]);
    }

    pub(crate) fn close(&mut self) {
        if !self.d.is_empty() {
            self.d.push(' ');
        }
        self.d.push('Z');
    }

    /// Elliptical arc on the ellipse centred at (cx, cy) with radii (rx, ry), from
    /// angle `a0` to `a1` (radians; +angle turns clockwise on screen because +y is
    /// down). Draws cubic Béziers of at most 90° each, starting from the current
    /// point (the caller is expected to be at the arc's start).
    pub(crate) fn arc(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, a0: f64, a1: f64) {
        let sweep = a1 - a0;
        if sweep.abs() < 1e-12 {
            return;
        }
        let n = (sweep.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
        let step = sweep / n as f64;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let mut a = a0;
        for _ in 0..n {
            let b = a + step;
            let (sa, ca) = a.sin_cos();
            let (sb, cb) = b.sin_cos();
            let p1 = (cx + rx * (ca - k * sa), cy + ry * (sa + k * ca));
            let p2 = (cx + rx * (cb + k * sb), cy + ry * (sb - k * cb));
            let p3 = (cx + rx * cb, cy + ry * sb);
            self.cubic_to(p1.0, p1.1, p2.0, p2.1, p3.0, p3.1);
            a = b;
        }
    }

    /// A closed ellipse as its own subpath. `clockwise` picks the winding (use
    /// opposite windings for holes under the nonzero rule).
    pub(crate) fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, clockwise: bool) {
        self.move_to(cx + rx, cy);
        if clockwise {
            self.arc(cx, cy, rx, ry, 0.0, 2.0 * PI);
        } else {
            self.arc(cx, cy, rx, ry, 0.0, -2.0 * PI);
        }
        self.close();
    }

    /// Closed polygon through `pts`.
    pub(crate) fn polygon(&mut self, pts: &[(f64, f64)]) {
        if let Some((first, rest)) = pts.split_first() {
            self.move_to(first.0, first.1);
            for p in rest {
                self.line_to(p.0, p.1);
            }
            self.close();
        }
    }

    pub(crate) fn finish(self) -> String {
        self.d
    }
}

/// Point on a circle/ellipse at `deg` degrees (0 = +x, clockwise on screen).
pub(crate) fn polar(cx: f64, cy: f64, r: f64, deg: f64) -> (f64, f64) {
    let a = deg.to_radians();
    (cx + r * a.cos(), cy + r * a.sin())
}

/// Deterministic pseudo-random numbers (SplitMix64). Same seed → same sequence.
#[derive(Clone, Debug)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    /// Seed from a string (FNV-1a) mixed with a number.
    pub(crate) fn seeded(s: &str, salt: u64) -> Self {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in s.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        Rng::new(h ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub(crate) fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [-1, 1).
    pub(crate) fn signed(&mut self) -> f64 {
        self.unit() * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_compact_commands() {
        let mut p = PathData::new();
        p.move_to(0.0, 0.0);
        p.line_to(10.5, -2.0);
        p.close();
        assert_eq!(p.finish(), "M0 0 L10.5 -2 Z");
    }

    #[test]
    fn ellipse_bounds_are_right() {
        let mut p = PathData::new();
        p.ellipse(50.0, 40.0, 30.0, 20.0, true);
        let b = kaer_core::geom::path_bounds(&p.finish()).unwrap();
        assert!((b.x - 20.0).abs() < 0.01 && (b.y - 20.0).abs() < 0.01, "{b:?}");
        assert!((b.w - 60.0).abs() < 0.01 && (b.h - 40.0).abs() < 0.01, "{b:?}");
    }

    #[test]
    fn rng_is_deterministic() {
        let a: Vec<u64> = (0..4).map(|_| 0).scan(Rng::new(7), |r, _| Some(r.next_u64())).collect();
        let b: Vec<u64> = (0..4).map(|_| 0).scan(Rng::new(7), |r, _| Some(r.next_u64())).collect();
        assert_eq!(a, b);
        let mut r = Rng::seeded("hana", 3);
        for _ in 0..100 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u));
        }
    }
}
