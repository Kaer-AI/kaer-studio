//! Dirty-tile bookkeeping for `paint`: which tiles a call touched, which of
//! those really changed, encoding them, and keeping the in-memory pixels equal
//! to what decoding the stored tiles gives (so cache hits and misses paint the
//! same result).

use kaer_core::{Cel, TILE_SIZE};
use kaer_render::paint::{premultiply, tile_rect, unpremultiply, DirtyRect, LayerPixels};
use rayon::prelude::*;
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::OnceLock;

/// Tiles `(tx, ty)` overlapping any of `rects`, row-major (sorted by ty, tx).
pub(crate) fn touched_tiles(layer: &LayerPixels, rects: &[DirtyRect]) -> Vec<(u32, u32)> {
    let mut set: BTreeSet<(u32, u32)> = BTreeSet::new();
    for r in rects.iter().filter(|r| !r.is_empty()) {
        for (tx, ty) in layer.tiles_in(*r) {
            set.insert((ty, tx));
        }
    }
    set.into_iter().map(|(ty, tx)| (tx, ty)).collect()
}

/// Of `tiles`, those whose pixels differ between `before` (`None` = fully
/// transparent) and `after`. Both layers must have the same size.
pub(crate) fn changed_tiles(before: Option<&LayerPixels>, after: &LayerPixels, tiles: &[(u32, u32)]) -> Vec<(u32, u32)> {
    tiles.par_iter().copied().filter(|&(tx, ty)| tile_differs(before, after, tx, ty)).collect()
}

fn tile_differs(before: Option<&LayerPixels>, after: &LayerPixels, tx: u32, ty: u32) -> bool {
    let r = after.tile_rect(tx, ty);
    if r.is_empty() {
        return false;
    }
    let stride = after.w as usize * 4;
    (r.y..r.bottom()).any(|y| {
        let start = y as usize * stride + r.x as usize * 4;
        let end = start + r.w as usize * 4;
        let now = &after.data[start..end];
        match before {
            Some(b) => b.data.get(start..end) != Some(now),
            None => now.iter().any(|&v| v != 0),
        }
    })
}

/// Encode `tiles` (straight-alpha PNG; `None` when fully transparent), in order.
pub(crate) fn encode(layer: &LayerPixels, tiles: &[(u32, u32)]) -> Vec<(String, Option<Vec<u8>>)> {
    tiles
        .par_iter()
        .map(|&(tx, ty)| {
            let png = layer.encode_tiles(layer.tile_rect(tx, ty)).into_iter().next().and_then(|(_, png)| png);
            (Cel::tile_key(tx, ty), png)
        })
        .collect()
}

/// Round-trip the pixels of `tiles` through straight alpha, exactly as storing
/// and decoding them does, so the cached copy equals a fresh decode.
pub(crate) fn normalize(layer: &mut LayerPixels, tiles: &[(u32, u32)]) {
    let (w, h) = (layer.w, layer.h);
    let stride = w as usize * 4;
    if tiles.is_empty() || stride == 0 {
        return;
    }
    let ts = TILE_SIZE as usize;
    // The byte span of each listed tile, grouped by tile row.
    let mut spans: Vec<Vec<Range<usize>>> = vec![Vec::new(); (h as usize).div_ceil(ts)];
    for &(tx, ty) in tiles {
        let r = tile_rect(tx, ty, w, h);
        if !r.is_empty() {
            spans[ty as usize].push(r.x as usize * 4..r.right() as usize * 4);
        }
    }
    let lut = round_trip_lut();
    // Pixel rows are independent, so they run in parallel.
    layer.data.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
        for span in &spans[y / ts] {
            for p in row[span.clone()].chunks_exact_mut(4) {
                let base = (p[3] as usize) << 8;
                p[0] = lut[base | p[0] as usize];
                p[1] = lut[base | p[1] as usize];
                p[2] = lut[base | p[2] as usize];
            }
        }
    });
}

/// `lut[a << 8 | c]` = channel `c` of a premultiplied pixel with alpha `a` after
/// unpremultiply → premultiply (both are per channel).
fn round_trip_lut() -> &'static [u8] {
    static LUT: OnceLock<Vec<u8>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = vec![0u8; 65536];
        for a in 0..=255u32 {
            for c in 0..=255u32 {
                let px = [c as u8, 0, 0, a as u8];
                t[((a << 8) | c) as usize] = premultiply(unpremultiply(px))[0];
            }
        }
        t
    })
}

/// Union of `rects` (empty when none is set).
pub(crate) fn union(rects: &[DirtyRect]) -> DirtyRect {
    rects.iter().fold(DirtyRect::default(), |acc, r| acc.union(r))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaer_core::Cel;
    use kaer_render::paint::{decode_png_rgba, LayerPixels};

    #[test]
    fn only_changed_tiles_are_reported() {
        let before = LayerPixels::new(600, 300);
        let mut after = before.clone();
        // one pixel in tile (1, 0)
        let i = (10 * 600 + 300) * 4;
        after.data[i..i + 4].copy_from_slice(&[10, 20, 30, 40]);
        let touched = touched_tiles(&after, &[DirtyRect::new(0, 0, 600, 300)]);
        assert_eq!(touched.len(), 6);
        assert_eq!(changed_tiles(Some(&before), &after, &touched), vec![(1, 0)]);
        assert_eq!(changed_tiles(None, &after, &touched), vec![(1, 0)]);
    }

    #[test]
    fn normalized_pixels_equal_a_decode() {
        let mut layer = LayerPixels::new(300, 20);
        for (k, p) in layer.data.chunks_exact_mut(4).enumerate() {
            let a = (k % 256) as u8;
            let c = (k * 7 % 256) as u8;
            let q = premultiply([c, c / 2, 255 - c, a]);
            p.copy_from_slice(&q);
        }
        let tiles = vec![(0, 0), (1, 0)];
        let encoded = encode(&layer, &tiles);
        normalize(&mut layer, &tiles);
        let mut cel = Cel { id: "c1".into(), tiles: Default::default() };
        let store = MemStore(encoded.iter().map(|(k, png)| (k.clone(), png.clone().unwrap())).collect());
        for (k, _) in &encoded {
            cel.tiles.insert(k.clone(), k.clone());
        }
        let loaded = LayerPixels::load(300, 20, &cel, &store).unwrap();
        assert_eq!(loaded.data, layer.data);
        assert!(decode_png_rgba(&encoded[0].1.clone().unwrap()).is_ok());
    }

    #[test]
    fn normalize_touches_only_the_listed_tiles() {
        // 3×3 tiles, the last row and column cropped.
        let (w, h) = (600u32, 600u32);
        let mut layer = LayerPixels::new(w, h);
        for p in layer.data.chunks_exact_mut(4) {
            // Colour above alpha: the straight-alpha round trip brings it down to 3.
            p.copy_from_slice(&[10, 10, 10, 3]);
        }
        let before = layer.clone();
        let listed = [(1, 0), (0, 1), (2, 2)];
        normalize(&mut layer, &listed);
        assert_eq!(changed_tiles(Some(&before), &layer, &touched_tiles(&layer, &[layer.bounds()])), listed);
        for (tx, ty) in listed {
            let r = layer.tile_rect(tx, ty);
            let last = (((r.bottom() - 1) as u32 * w + (r.right() - 1) as u32) * 4) as usize;
            assert_eq!(layer.data[last..last + 4], [3, 3, 3, 3], "tile {tx},{ty}");
        }
    }

    struct MemStore(Vec<(String, Vec<u8>)>);
    impl kaer_render::AssetSource for MemStore {
        fn asset_bytes(&self, hash: &str) -> Option<std::sync::Arc<Vec<u8>>> {
            self.0.iter().find(|(k, _)| k == hash).map(|(_, b)| std::sync::Arc::new(b.clone()))
        }
    }
}
