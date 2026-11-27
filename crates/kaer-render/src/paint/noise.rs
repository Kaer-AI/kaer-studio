//! Deterministic value noise for brush textures (paper grain, chalk, granulation).
//! Integer hashing only: identical input always gives identical pixels on every platform.

/// Mix two lattice coordinates and a seed into a well-scrambled 32-bit value.
#[inline]
pub fn hash2(ix: i32, iy: i32, seed: u32) -> u32 {
    let mut h = (ix as u32).wrapping_mul(0x8da6_b343) ^ (iy as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}

/// Lattice value in 0..1.
#[inline]
fn lattice(ix: i32, iy: i32, seed: u32) -> f32 {
    (hash2(ix, iy, seed) >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Smoothly interpolated value noise in 0..1 at (x, y) (lattice spacing 1).
#[inline]
pub fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let fx = x.floor();
    let fy = y.floor();
    let (ix, iy) = (fx as i32, fy as i32);
    let tx = x - fx;
    let ty = y - fy;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let a = lattice(ix, iy, seed);
    let b = lattice(ix.wrapping_add(1), iy, seed);
    let c = lattice(ix, iy.wrapping_add(1), seed);
    let d = lattice(ix.wrapping_add(1), iy.wrapping_add(1), seed);
    let top = a + (b - a) * sx;
    let bot = c + (d - c) * sx;
    top + (bot - top) * sy
}

/// Two-octave noise in 0..1: `scale` is the coarse feature size in px.
#[inline]
pub fn grain(x: f32, y: f32, scale: f32, seed: u32) -> f32 {
    let inv = 1.0 / scale.max(0.25);
    let n1 = value_noise(x * inv, y * inv, seed);
    let n2 = value_noise(x * inv * 2.13 + 17.3, y * inv * 2.13 - 5.1, seed ^ 0x5bd1_e995);
    n1 * 0.65 + n2 * 0.35
}

/// Stable 32-bit seed from stroke points (bit patterns, so equal input → equal seed).
pub fn seed_from_points(points: &[[f32; 3]], salt: u32) -> u32 {
    let mut h: u32 = 0x811c_9dc5 ^ salt;
    for p in points {
        for v in p {
            h ^= v.to_bits();
            h = h.wrapping_mul(0x0100_0193);
            h ^= h >> 13;
        }
    }
    hash2(h as i32, points.len() as i32, salt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_and_deterministic() {
        for i in 0..500 {
            let x = i as f32 * 0.37 - 50.0;
            let y = i as f32 * 0.91 + 3.0;
            let n = grain(x, y, 2.0, 7);
            assert!((0.0..=1.0).contains(&n));
            assert_eq!(n, grain(x, y, 2.0, 7));
        }
        assert_ne!(seed_from_points(&[[1.0, 2.0, 0.5]], 1), seed_from_points(&[[1.0, 2.0, 0.6]], 1));
    }
}
