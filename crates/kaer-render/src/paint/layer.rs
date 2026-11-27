//! Layer pixels and tile (de)serialisation.
//!
//! In memory a layer is premultiplied RGBA8, row-major. On disk a cel is a set of
//! 256×256 straight-alpha PNG tiles keyed `"tx,ty"` ([`Cel::tile_key`]); edge tiles
//! are cropped to the layer, and fully transparent tiles are not stored at all.

use crate::raster::AssetSource;
use image::RgbaImage;
use kaer_core::color::Rgba;
use kaer_core::{Cel, KaerError, Result, TILE_SIZE};
use rayon::prelude::*;

/// Pixel rectangle `[x, y, w, h]` that changed (empty when w or h is 0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtyRect {
    /// Left edge in layer px.
    pub x: i32,
    /// Top edge in layer px.
    pub y: i32,
    /// Width in px.
    pub w: i32,
    /// Height in px.
    pub h: i32,
}

impl DirtyRect {
    /// True when the rect covers no pixels.
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    /// Smallest rect covering both (an empty side is ignored).
    pub fn union(&self, o: &DirtyRect) -> DirtyRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        let r = (self.x + self.w).max(o.x + o.w);
        let b = (self.y + self.h).max(o.y + o.h);
        DirtyRect { x, y, w: r - x, h: b - y }
    }
}

impl DirtyRect {
    /// A rectangle from position and size.
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> DirtyRect {
        DirtyRect { x, y, w, h }
    }

    /// From `[x, y, w, h]`.
    pub fn from_array(r: [i32; 4]) -> DirtyRect {
        DirtyRect { x: r[0], y: r[1], w: r[2], h: r[3] }
    }

    /// As `[x, y, w, h]`.
    pub fn to_array(&self) -> [i32; 4] {
        [self.x, self.y, self.w, self.h]
    }

    /// Exclusive right edge.
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }

    /// Exclusive bottom edge.
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }

    /// Overlap of two rectangles (empty default when they do not overlap).
    pub fn intersect(&self, o: &DirtyRect) -> DirtyRect {
        if self.is_empty() || o.is_empty() {
            return DirtyRect::default();
        }
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= x || b <= y {
            return DirtyRect::default();
        }
        DirtyRect { x, y, w: r - x, h: b - y }
    }

    /// Clip to a `w`×`h` layer at the origin.
    pub fn clip(&self, w: u32, h: u32) -> DirtyRect {
        self.intersect(&DirtyRect { x: 0, y: 0, w: clamp_dim(w), h: clamp_dim(h) })
    }

    /// True when pixel (x, y) lies inside.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        !self.is_empty() && x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

fn clamp_dim(v: u32) -> i32 {
    v.min(i32::MAX as u32) as i32
}

/// Premultiplied RGBA8 pixels of one cel.
#[derive(Clone, Debug)]
pub struct LayerPixels {
    /// Width in px.
    pub w: u32,
    /// Height in px.
    pub h: u32,
    /// Premultiplied RGBA8, row-major, `w * h * 4` bytes.
    pub data: Vec<u8>,
}

impl LayerPixels {
    /// A fully transparent `w`×`h` layer.
    pub fn new(w: u32, h: u32) -> Self {
        LayerPixels { w, h, data: vec![0; (w as usize) * (h as usize) * 4] }
    }
}

impl LayerPixels {
    /// Decode a cel's tiles into a `w`×`h` layer.
    ///
    /// Keys absent from `cel.tiles` are transparent. Edge tiles may be smaller than
    /// [`TILE_SIZE`]; tiles (or tile parts) outside the layer are ignored, so a cel
    /// painted on a larger layer loads cropped. Errors when a key does not parse,
    /// a tile asset is missing, or its bytes are not a PNG.
    pub fn load(w: u32, h: u32, cel: &Cel, src: &dyn AssetSource) -> Result<Self> {
        let mut layer = LayerPixels::new(w, h);
        let mut jobs = Vec::with_capacity(cel.tiles.len());
        for (key, hash) in &cel.tiles {
            let (tx, ty) = Cel::parse_tile_key(key).ok_or_else(|| {
                KaerError::invalid(format!("tile key \"{key}\" is not \"tx,ty\""))
                    .with_hint("paint tiles are keyed by tile column and row, e.g. \"0,1\"")
                    .at(format!("tiles.{key}"))
            })?;
            if layer.tile_rect(tx, ty).is_empty() {
                continue;
            }
            jobs.push((key.as_str(), hash.as_str(), tx, ty));
        }
        // Tiles decode and premultiply in parallel; placing them is a row copy.
        let decoded: Vec<Result<(u32, u32, DecodedTile)>> = jobs
            .par_iter()
            .map(|&(key, hash, tx, ty)| {
                let bytes = src.asset_bytes(hash).ok_or_else(|| {
                    KaerError::not_found(format!("paint tile asset {hash} is missing"))
                        .with_hint("the project store lost this tile; repaint the area or restore the asset")
                        .at(format!("tiles.{key}"))
                })?;
                let mut tile = decode_png_rgba(&bytes).map_err(|e| e.at(format!("tiles.{key}")))?;
                premultiply_in_place(&mut tile.data);
                Ok((tx, ty, tile))
            })
            .collect();
        for item in decoded {
            let (tx, ty, tile) = item?;
            layer.put_premultiplied(tx, ty, tile.w, tile.h, &tile.data);
        }
        Ok(layer)
    }

    /// Encode the tiles overlapping `dirty` (clipped to the layer), row by row:
    /// `(key "tx,ty", Some(png) | None when fully transparent)`. Edge tiles are
    /// cropped to the layer; PNGs are straight alpha with fast compression.
    pub fn encode_tiles(&self, dirty: DirtyRect) -> Vec<(String, Option<Vec<u8>>)> {
        self.tiles_in(dirty)
            .par_iter()
            .map(|&(tx, ty)| (Cel::tile_key(tx, ty), self.encode_tile(tx, ty)))
            .collect()
    }

    /// Straight-alpha image of the whole layer.
    pub fn to_image(&self) -> RgbaImage {
        let mut out = vec![0u8; self.data.len()];
        out.par_chunks_mut(4096).zip(self.data.par_chunks(4096)).for_each(|(o, i)| {
            for (op, ip) in o.chunks_exact_mut(4).zip(i.chunks_exact(4)) {
                op.copy_from_slice(&unpremultiply([ip[0], ip[1], ip[2], ip[3]]));
            }
        });
        RgbaImage::from_raw(self.w, self.h, out).unwrap_or_else(|| RgbaImage::new(self.w, self.h))
    }

    /// Premultiplied layer from a straight-alpha image.
    pub fn from_image(img: &RgbaImage) -> LayerPixels {
        let mut data = img.as_raw().clone();
        data.par_chunks_mut(4096).for_each(premultiply_in_place);
        LayerPixels { w: img.width(), h: img.height(), data }
    }

    /// The whole layer as one straight-alpha PNG (fast compression).
    pub fn encode_png(&self) -> Vec<u8> {
        let img = self.to_image();
        encode_rgba_png(self.w, self.h, img.as_raw())
    }

    /// Whole layer bounds.
    pub fn bounds(&self) -> DirtyRect {
        DirtyRect { x: 0, y: 0, w: clamp_dim(self.w), h: clamp_dim(self.h) }
    }

    /// Straight-alpha colour at (x, y); `None` outside the layer.
    pub fn pixel(&self, x: i32, y: i32) -> Option<Rgba> {
        let p = self.premul_at(x, y)?;
        let s = unpremultiply(p);
        Some(Rgba::new(s[0], s[1], s[2], s[3]))
    }

    /// Premultiplied RGBA at (x, y); `None` outside the layer.
    pub fn premul_at(&self, x: i32, y: i32) -> Option<[u8; 4]> {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return None;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        Some([self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]])
    }

    /// True when every pixel has zero alpha.
    pub fn is_transparent(&self) -> bool {
        self.data.chunks_exact(4).all(|p| p[3] == 0)
    }

    /// Pixel rect of tile (tx, ty) clipped to this layer (empty when outside).
    pub fn tile_rect(&self, tx: u32, ty: u32) -> DirtyRect {
        tile_rect(tx, ty, self.w, self.h)
    }

    /// Tiles `(tx, ty)` overlapping `dirty` (clipped to the layer), row-major.
    pub fn tiles_in(&self, dirty: DirtyRect) -> Vec<(u32, u32)> {
        let d = dirty.clip(self.w, self.h);
        if d.is_empty() {
            return Vec::new();
        }
        let ts = TILE_SIZE as i32;
        let (tx0, ty0) = ((d.x / ts) as u32, (d.y / ts) as u32);
        let (tx1, ty1) = (((d.right() - 1) / ts) as u32, ((d.bottom() - 1) / ts) as u32);
        let mut out = Vec::with_capacity(((tx1 - tx0 + 1) * (ty1 - ty0 + 1)) as usize);
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                out.push((tx, ty));
            }
        }
        out
    }

    /// Every tile key of this layer that holds a visible pixel, row-major.
    pub fn nonempty_tiles(&self) -> Vec<(u32, u32)> {
        self.tiles_in(self.bounds()).into_iter().filter(|&(tx, ty)| !self.tile_is_transparent(tx, ty)).collect()
    }

    fn tile_is_transparent(&self, tx: u32, ty: u32) -> bool {
        let r = self.tile_rect(tx, ty);
        let stride = self.w as usize * 4;
        (r.y..r.bottom()).all(|y| {
            let row = y as usize * stride;
            self.data[row + r.x as usize * 4..row + r.right() as usize * 4].chunks_exact(4).all(|p| p[3] == 0)
        })
    }

    /// Straight-alpha PNG of one tile, `None` when fully transparent or outside.
    fn encode_tile(&self, tx: u32, ty: u32) -> Option<Vec<u8>> {
        let r = self.tile_rect(tx, ty);
        if r.is_empty() {
            return None;
        }
        let (tw, th) = (r.w as usize, r.h as usize);
        let mut buf = vec![0u8; tw * th * 4];
        let stride = self.w as usize * 4;
        let mut any = false;
        for row in 0..th {
            let src = (r.y as usize + row) * stride + r.x as usize * 4;
            let src = &self.data[src..src + tw * 4];
            let dst = &mut buf[row * tw * 4..(row + 1) * tw * 4];
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                if s[3] != 0 {
                    any = true;
                    d.copy_from_slice(&unpremultiply([s[0], s[1], s[2], s[3]]));
                }
            }
        }
        if !any {
            return None;
        }
        Some(encode_rgba_png(tw as u32, th as u32, &buf))
    }

    /// Copy premultiplied `tw`×`th` tile pixels into tile (tx, ty), cropped to the layer.
    fn put_premultiplied(&mut self, tx: u32, ty: u32, tw: u32, th: u32, pixels: &[u8]) {
        let r = self.tile_rect(tx, ty);
        let cw = (r.w as u32).min(tw) as usize;
        let ch = (r.h as u32).min(th) as usize;
        let stride = self.w as usize * 4;
        for row in 0..ch {
            let src = &pixels[row * tw as usize * 4..][..cw * 4];
            let di = (r.y as usize + row) * stride + r.x as usize * 4;
            self.data[di..di + cw * 4].copy_from_slice(src);
        }
    }
}

/// Premultiply straight-alpha RGBA8 pixels in place.
fn premultiply_in_place(data: &mut [u8]) {
    for p in data.chunks_exact_mut(4) {
        let q = premultiply([p[0], p[1], p[2], p[3]]);
        p.copy_from_slice(&q);
    }
}

/// Pixel rect of tile (tx, ty) for a `w`×`h` layer, clipped (empty when outside).
pub fn tile_rect(tx: u32, ty: u32, w: u32, h: u32) -> DirtyRect {
    let ts = TILE_SIZE as i64;
    let x = tx as i64 * ts;
    let y = ty as i64 * ts;
    if x >= w as i64 || y >= h as i64 {
        return DirtyRect::default();
    }
    let tw = ts.min(w as i64 - x);
    let th = ts.min(h as i64 - y);
    DirtyRect { x: x as i32, y: y as i32, w: tw as i32, h: th as i32 }
}

/// Content key of a cel's tile set: blake3 over the sorted `key=hash` pairs,
/// 32 lowercase hex chars. Equal tile sets give equal keys (cache/version key).
pub fn tileset_hash(cel: &Cel) -> String {
    let mut h = blake3::Hasher::new();
    // BTreeMap iterates in sorted key order.
    for (k, v) in &cel.tiles {
        h.update(k.as_bytes());
        h.update(b"=");
        h.update(v.as_bytes());
        h.update(b"\n");
    }
    let hex = h.finalize().to_hex();
    hex.as_str()[..32].to_string()
}

/// Straight → premultiplied (exact rounding).
#[inline]
pub fn premultiply(p: [u8; 4]) -> [u8; 4] {
    let a = p[3] as u32;
    if a == 255 {
        return p;
    }
    if a == 0 {
        return [0; 4];
    }
    [mul_div255(p[0] as u32, a), mul_div255(p[1] as u32, a), mul_div255(p[2] as u32, a), p[3]]
}

/// Premultiplied → straight (rounded; colour of a fully transparent pixel is 0).
#[inline]
pub fn unpremultiply(p: [u8; 4]) -> [u8; 4] {
    let a = p[3] as u32;
    if a == 255 {
        return p;
    }
    if a == 0 {
        return [0; 4];
    }
    let f = |c: u8| -> u8 { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
    [f(p[0]), f(p[1]), f(p[2]), p[3]]
}

/// `round(c * a / 255)` for bytes.
#[inline]
pub(crate) fn mul_div255(c: u32, a: u32) -> u8 {
    let t = c * a + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Encode straight-alpha RGBA8 as a PNG with fast compression.
pub fn encode_rgba_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 4 + 64);
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_filter(png::FilterType::Sub);
    enc.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
    // Writing into a Vec only fails on mismatched sizes, which callers rule out.
    let ok = enc.write_header().and_then(|mut wr| {
        wr.write_image_data(rgba)?;
        wr.finish()
    });
    if ok.is_err() {
        out.clear();
    }
    out
}

/// A decoded straight-alpha RGBA8 image.
#[derive(Clone, Debug)]
pub struct DecodedTile {
    /// Width in px.
    pub w: u32,
    /// Height in px.
    pub h: u32,
    /// Straight-alpha RGBA8, row-major.
    pub data: Vec<u8>,
}

/// Largest tile edge accepted when decoding (guards memory on corrupt input).
const MAX_TILE_DECODE: u32 = 4096;

/// Decode any 8/16-bit PNG (grey, grey+alpha, RGB, RGBA, palette) to straight RGBA8.
pub fn decode_png_rgba(bytes: &[u8]) -> Result<DecodedTile> {
    let bad = |e: String| KaerError::invalid(format!("paint tile is not a readable PNG: {e}"));
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| bad(e.to_string()))?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > MAX_TILE_DECODE || h > MAX_TILE_DECODE {
        return Err(bad(format!("unexpected size {w}x{h}")));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| bad(e.to_string()))?;
    let (w, h) = (info.width, info.height);
    let px = w as usize * h as usize;
    let src = &buf[..info.buffer_size()];
    let data = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => expand(src, 3, px, |s| [s[0], s[1], s[2], 255]),
        png::ColorType::GrayscaleAlpha => expand(src, 2, px, |s| [s[0], s[0], s[0], s[1]]),
        png::ColorType::Grayscale => expand(src, 1, px, |s| [s[0], s[0], s[0], 255]),
        png::ColorType::Indexed => return Err(bad("palette was not expanded".into())),
    };
    if data.len() < px * 4 {
        return Err(bad("truncated image data".into()));
    }
    Ok(DecodedTile { w, h, data })
}

fn expand(src: &[u8], n: usize, px: usize, f: impl Fn(&[u8]) -> [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px * 4);
    for s in src.chunks_exact(n).take(px) {
        out.extend_from_slice(&f(s));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_round_trip_within_one() {
        for a in 0..=255u32 {
            for c in (0..=255u32).step_by(7) {
                let p = premultiply([c as u8, c as u8, c as u8, a as u8]);
                assert!(p[0] as u32 <= a);
                let s = unpremultiply(p);
                let q = premultiply(s);
                assert!((q[0] as i32 - p[0] as i32).abs() <= 1, "a={a} c={c}");
            }
        }
    }

    #[test]
    fn rect_ops() {
        let a = DirtyRect::new(0, 0, 10, 10);
        let b = DirtyRect::new(5, 5, 10, 10);
        assert_eq!(a.intersect(&b), DirtyRect::new(5, 5, 5, 5));
        assert!(a.intersect(&DirtyRect::new(20, 20, 2, 2)).is_empty());
        assert_eq!(DirtyRect::new(-5, -5, 20, 20).clip(8, 8), DirtyRect::new(0, 0, 8, 8));
        assert_eq!(tile_rect(1, 0, 300, 100), DirtyRect::new(256, 0, 44, 100));
        assert!(tile_rect(2, 0, 300, 100).is_empty());
    }
}
