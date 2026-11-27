//! Separable box blurs: three passes of a box with a fractional radius (the
//! outermost taps weigh the fraction) approximate a Gaussian. Used by feathered
//! polygons and the blur brush.

use rayon::prelude::*;

/// What lies past the edge of a blurred buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outside {
    /// Zero (coverage masks).
    Zero,
    /// The edge value repeats (layer pixels: no faded rim at the canvas edge).
    Clamp,
}

/// Box radius whose three passes have standard deviation `sigma` px; 0 (no
/// blur) below 0.2 px.
pub(crate) fn box_radius(sigma: f32) -> f32 {
    if sigma.is_nan() || sigma < 0.2 {
        return 0.0;
    }
    let target = (sigma as f64).powi(2) / 3.0;
    // Variance of one pass: taps −n..=n weigh 1, ±(n + 1) weigh the fraction.
    let var = |r: f64| {
        let n = r.floor();
        let f = r - n;
        (n * (n + 1.0) * (2.0 * n + 1.0) / 3.0 + 2.0 * f * (n + 1.0).powi(2)) / (2.0 * r + 1.0)
    };
    let (mut lo, mut hi) = (0.0f64, sigma as f64 + 1.0);
    for _ in 0..48 {
        let mid = 0.5 * (lo + hi);
        if var(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (0.5 * (lo + hi)) as f32
}

/// How far (px) three passes of radius `r` carry a value.
pub(crate) fn reach(r: f32) -> i32 {
    if r > 0.0 {
        3 * (r.floor() as i32 + 1)
    } else {
        0
    }
}

/// Blur a `w`×`h` row-major plane in place: three passes along rows, then
/// three along columns. Rows run in parallel; the result does not depend on
/// the thread count.
pub(crate) fn blur_plane(buf: &mut [f32], w: usize, h: usize, r: f32, edge: Outside) {
    if r <= 0.0 || w == 0 || h == 0 || buf.len() != w * h {
        return;
    }
    blur_rows(buf, w, r, edge);
    let mut t = transpose(buf, w, h);
    blur_rows(&mut t, h, r, edge);
    buf.copy_from_slice(&transpose(&t, h, w));
}

fn blur_rows(buf: &mut [f32], w: usize, r: f32, edge: Outside) {
    buf.par_chunks_mut(w).for_each_init(
        || (vec![0.0f64; w + 1], vec![0.0f32; w]),
        |(sums, out), row| {
            for _ in 0..3 {
                box_pass(row, out, sums, r, edge);
            }
        },
    );
}

/// One box pass of radius `r` over `row`; `out` (row length) and `sums` (row
/// length + 1, `sums[0]` = 0) are scratch.
pub(crate) fn box_pass(row: &mut [f32], out: &mut [f32], sums: &mut [f64], r: f32, edge: Outside) {
    let n = row.len();
    if n == 0 {
        return;
    }
    sums[0] = 0.0;
    for (i, v) in row.iter().enumerate() {
        sums[i + 1] = sums[i] + *v as f64;
    }
    let ni = n as isize;
    let whole = r.floor() as isize;
    let frac = (r - r.floor()) as f64;
    let norm = 1.0 / (2.0 * r as f64 + 1.0);
    let clamp = edge == Outside::Clamp;
    let (first, last) = (row[0] as f64, row[n - 1] as f64);
    let at = |i: isize| -> f64 {
        if i < 0 {
            if clamp {
                first
            } else {
                0.0
            }
        } else if i >= ni {
            if clamp {
                last
            } else {
                0.0
            }
        } else {
            row[i as usize] as f64
        }
    };
    for (x, o) in out.iter_mut().enumerate() {
        // whole taps [a, b), fractional taps a − 1 and b
        let a = x as isize - whole;
        let b = x as isize + whole + 1;
        let mut s = sums[b.min(ni) as usize] - sums[a.max(0) as usize];
        if clamp {
            s += (-a).max(0) as f64 * first + (b - ni).max(0) as f64 * last;
        }
        if frac > 0.0 {
            s += frac * (at(a - 1) + at(b));
        }
        *o = (s * norm) as f32;
    }
    row.copy_from_slice(out);
}

/// `src` (`w` × `h`, row-major) with rows and columns swapped.
fn transpose(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    out.par_chunks_mut(h).enumerate().for_each(|(x, col)| {
        for (y, v) in col.iter_mut().enumerate() {
            *v = src[y * w + x];
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spread(r: f32, edge: Outside) -> (Vec<f32>, f64) {
        let n = 12 * (r as usize + 2) + 1;
        let mut row = vec![0.0f32; n];
        row[n / 2] = 1.0;
        let (mut out, mut sums) = (vec![0.0f32; n], vec![0.0f64; n + 1]);
        for _ in 0..3 {
            box_pass(&mut row, &mut out, &mut sums, r, edge);
        }
        let var: f64 = row.iter().enumerate().map(|(i, v)| (i as f64 - (n / 2) as f64).powi(2) * *v as f64).sum();
        (row, var.sqrt())
    }

    #[test]
    fn three_passes_give_the_asked_sigma_and_keep_the_total() {
        for sigma in [0.5f32, 1.0, 3.3, 20.0] {
            let (row, got) = spread(box_radius(sigma), Outside::Zero);
            assert!((got - sigma as f64).abs() < 0.02 * sigma as f64 + 0.01, "sigma {sigma}: got {got}");
            assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4, "blur keeps the total");
            assert!(reach(box_radius(sigma)) as usize >= row.iter().rposition(|v| *v > 0.0).unwrap() - row.len() / 2);
        }
        assert_eq!(box_radius(0.1), 0.0);
        assert_eq!(box_radius(f32::NAN), 0.0);
    }

    #[test]
    fn clamped_edges_keep_a_flat_row_flat() {
        let mut row = vec![0.75f32; 9];
        let (mut out, mut sums) = (vec![0.0f32; 9], vec![0.0f64; 10]);
        box_pass(&mut row, &mut out, &mut sums, 2.5, Outside::Clamp);
        assert!(row.iter().all(|v| (v - 0.75).abs() < 1e-6), "{row:?}");
        let mut row = vec![0.75f32; 9];
        box_pass(&mut row, &mut out, &mut sums, 2.5, Outside::Zero);
        assert!(row[0] < 0.5 && (row[4] - 0.75).abs() < 1e-6);
    }

    #[test]
    fn planes_blur_both_ways() {
        let (w, h) = (21, 15);
        let mut p = vec![0.0f32; w * h];
        p[7 * w + 10] = 1.0;
        blur_plane(&mut p, w, h, box_radius(1.5), Outside::Zero);
        let at = |x: usize, y: usize| p[y * w + x];
        assert!((at(10, 5) - at(8, 7)).abs() < 1e-6, "same spread across and down");
        assert!((p.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    }
}
