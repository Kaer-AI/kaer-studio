//! Rasterisation (resvg), geometry and encoders.
//!
//! Every render goes scene → SVG ([`crate::svg::scene_svg`]) → usvg tree →
//! tiny-skia pixmap, so rasters match what the UI shows. `kaer:` hrefs in the
//! SVG are resolved here: `kaer:asset/<hash>` from the [`AssetSource`] and
//! `kaer:layer/<node>/<cel>[/<x>,<y>,<w>,<h>]` by composing the paint layer's
//! tiles (all, or only those under the crop). Nothing else is loaded: no file
//! paths, no network.
//!
//! Region renders are culled ([`crate::svg::Cull`]): resvg sizes every
//! isolated layer by its content (up to 5× the output per side), so without it
//! a zoomed-in region cost as much as the whole scene at that zoom.

use crate::paint::{decode_png_rgba, premultiply, tile_rect, unpremultiply, DecodedTile, DirtyRect};
use crate::svg::{layer_hash, scene_svg, scene_svg_ext, Cull, SvgExtras, SvgOptions};
use image::RgbaImage;
use kaer_core::color::{parse_color, Rgba};
use kaer_core::{Cel, KaerError, Node, NodeId, NodeKind, Result, Scene};
use lru::LruCache;
use parking_lot::Mutex;
use rayon::prelude::*;
use resvg::tiny_skia;
use resvg::usvg;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// Where asset bytes come from (implemented by the engine over `kaer-store`).
pub trait AssetSource: Send + Sync {
    /// Bytes of the asset with this content hash, `None` when it does not exist.
    fn asset_bytes(&self, hash: &str) -> Option<Arc<Vec<u8>>>;
}

/// An [`AssetSource`] without assets (labels, tests, scenes without images).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoAssets;

impl AssetSource for NoAssets {
    fn asset_bytes(&self, _hash: &str) -> Option<Arc<Vec<u8>>> {
        None
    }
}

/// Options for [`Renderer::render`].
#[derive(Clone, Debug)]
pub struct RenderOptions {
    /// Output width in px (height follows the aspect). Default: the view width
    /// (scene width, or region width), i.e. 1 output px per frame px.
    pub width: Option<u32>,
    /// Longest edge cap in px (applied after `width`).
    pub max_size: Option<u32>,
    /// Render only this frame-space region `[x, y, w, h]`.
    pub region: Option<[f64; 4]>,
    /// Override the background colour (CSS). Ignored when `transparent`.
    pub background: Option<String>,
    /// No background at all (alpha where nothing is drawn).
    pub transparent: bool,
    /// Labelled grid overlay every N frame px.
    pub grid: Option<f64>,
    /// Apply the camera (default true).
    pub camera: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions { width: None, max_size: None, region: None, background: None, transparent: false, grid: None, camera: true }
    }
}

/// Geometry of one node in frame pixels.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NodeGeom {
    /// Axis-aligned bounds `[x, y, w, h]` (with stroke) in frame px.
    pub bounds: [f64; 4],
    /// Local → frame matrix `[a, b, c, d, e, f]`.
    pub ctm: [f64; 6],
    /// Parent-local → frame matrix (map pointer deltas into the node's parent space).
    /// For top-level nodes this is the camera matrix of the node's parallax.
    pub parent_ctm: [f64; 6],
}

/// Largest output side in px.
pub const MAX_SIDE: u32 = 16_384;
/// Largest output area in px (256 MB of RGBA).
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;
/// Byte budget of the composed paint-layer cache.
const LAYER_CACHE_BYTES: usize = 256 << 20;
/// Side of the canvas a colour sample is rendered on (odd: the point is the
/// centre pixel). Filters near the point need room: resvg clips filter
/// regions to 2 canvases beyond the canvas.
const SAMPLE_SIDE: u32 = 65;

/// LRU of composed paint-layer PNGs keyed by [`layer_hash`], bounded by bytes.
struct LayerCache {
    lru: LruCache<[u8; 32], Arc<Vec<u8>>>,
    bytes: usize,
}

impl LayerCache {
    fn get(&mut self, key: &[u8; 32]) -> Option<Arc<Vec<u8>>> {
        self.lru.get(key).cloned()
    }

    fn insert(&mut self, key: [u8; 32], png: Arc<Vec<u8>>) {
        self.bytes += png.len();
        if let Some(old) = self.lru.put(key, png) {
            self.bytes -= old.len();
        }
        while self.bytes > LAYER_CACHE_BYTES && self.lru.len() > 1 {
            match self.lru.pop_lru() {
                Some((_, v)) => self.bytes -= v.len(),
                None => break,
            }
        }
    }
}

/// Shared renderer: owns the font database and caches. Cheap to share via `Arc`;
/// all methods take `&self` and are safe to call from many threads.
pub struct Renderer {
    fontdb: Arc<usvg::fontdb::Database>,
    sans: String,
    layers: Mutex<LayerCache>,
}

/// How `<image>` hrefs are resolved for one parse.
#[derive(Clone, Copy)]
enum Hrefs<'a> {
    /// `kaer:asset/…` from the source, `kaer:layer/…` from the scene (when given).
    Kaer { scene: Option<&'a Scene>, src: &'a dyn AssetSource },
    /// Every href becomes a 1×1 placeholder: geometry needs sizes, not pixels.
    Placeholder,
}

impl Renderer {
    /// A renderer on the process-wide system font database, which the first
    /// call loads (~100–300 ms; call at startup in the background).
    pub fn new() -> Self {
        let (db, sans) = crate::fonts::system_fonts();
        Self::with_fontdb(db.clone(), sans.clone())
    }

    /// A renderer with no fonts at all: instant to create; text is not drawn
    /// (geometry falls back to estimated text sizes).
    pub fn without_fonts() -> Self {
        Self::with_fontdb(Arc::new(usvg::fontdb::Database::new()), "sans-serif".to_string())
    }

    fn with_fontdb(fontdb: Arc<usvg::fontdb::Database>, sans: String) -> Self {
        Renderer { fontdb, sans, layers: Mutex::new(LayerCache { lru: LruCache::unbounded(), bytes: 0 }) }
    }

    /// Number of font faces available for text.
    pub fn font_count(&self) -> usize {
        self.fontdb.len()
    }

    /// The font database text is laid out with: share it (it is never reloaded)
    /// rather than loading system fonts again. Empty for [`Renderer::without_fonts`].
    pub fn fontdb(&self) -> Arc<usvg::fontdb::Database> {
        self.fontdb.clone()
    }

    /// Rasterise an evaluated scene (`kaer_core::anim::evaluate`) to a straight-alpha image.
    ///
    /// Size: `width` (default: 1 px per frame px of the view), height from the
    /// view's aspect, then scaled down so the longest edge is at most `max_size`.
    /// A `region` render only draws what can show in it, so its cost follows
    /// the output size, not the zoom.
    pub fn render(&self, scene: &Scene, src: &dyn AssetSource, opts: &RenderOptions) -> Result<RgbaImage> {
        let view = checked_view(scene, opts.region)?;
        let (w, h) = output_size(view, opts.width, opts.max_size)?;
        if let Some(bg) = &opts.background {
            if !opts.transparent {
                parse_color(bg).map_err(|e| e.at("background"))?;
            }
        }
        let svg_opts = SvgOptions {
            node_attrs: false,
            background: !opts.transparent,
            camera: opts.camera,
            region: Some(view),
            grid: opts.grid,
            ..SvgOptions::default()
        };
        let cull = opts.region.map(|_| Cull { rect: view, px: (view[2] / w as f64).max(view[3] / h as f64) });
        let extras = SvgExtras { background_color: opts.background.clone(), cull, ..SvgExtras::default() };
        let svg = scene_svg_ext(scene, &svg_opts, &extras);
        let tree = self
            .parse(&svg, Hrefs::Kaer { scene: Some(scene), src })
            .map_err(|e| KaerError::internal(format!("scene SVG did not parse: {e}")))?;
        rasterize(&tree, w, h)
    }

    /// Rasterise arbitrary SVG markup at exactly `width`×`height` px (the
    /// document is stretched to fit). `kaer:asset/<hash>` hrefs resolve from
    /// `src`; `kaer:layer/…` hrefs need a scene and are skipped here.
    pub fn render_svg_str(&self, svg: &str, src: &dyn AssetSource, width: u32, height: u32) -> Result<RgbaImage> {
        check_size(width, height)?;
        let tree = self.parse(svg, Hrefs::Kaer { scene: None, src }).map_err(|e| {
            KaerError::invalid(format!("SVG did not parse: {e}")).with_hint("pass a complete <svg xmlns=\"http://www.w3.org/2000/svg\" …> document with width/height or viewBox")
        })?;
        rasterize(&tree, width, height)
    }

    /// Frame-space geometry of every visible node of an evaluated scene, with
    /// the camera applied. Parses the scene's SVG without rasterising and
    /// without loading assets; text is measured with the real fonts.
    pub fn geometry(&self, scene: &Scene, src: &dyn AssetSource) -> Result<HashMap<NodeId, NodeGeom>> {
        let _ = src; // images are sized by their width/height attributes: no bytes needed
        let svg = scene_svg(scene, &SvgOptions { node_attrs: true, background: false, camera: true, ..SvgOptions::default() });
        let tree = self.parse(&svg, Hrefs::Placeholder).map_err(|e| KaerError::internal(format!("scene SVG did not parse: {e}")))?;
        Ok(crate::geometry::collect(&tree, scene))
    }

    /// Composed image of one cel (index into `cels`) of a paint layer, as PNG
    /// bytes. Cached by the cel's tile set, so repeated calls are cheap.
    pub fn layer_png(&self, node: &Node, cel: u32, src: &dyn AssetSource) -> Result<Arc<Vec<u8>>> {
        let (w, h, c) = paint_cel(node, cel)?;
        let key = layer_hash(w, h, c);
        if let Some(png) = self.layers.lock().get(&key) {
            return Ok(png);
        }
        // Compose outside the lock: other renders keep going meanwhile.
        let pixels = crate::paint::LayerPixels::load(w, h, c, src)?;
        let png = Arc::new(encode_png(&pixels.to_image()));
        self.layers.lock().insert(key, png.clone());
        Ok(png)
    }

    /// The part `[x, y, w, h]` (layer px, clipped to the layer) of one cel's
    /// composed image, as PNG bytes. Only the tiles under it are decoded; the
    /// pixels equal that part of [`Renderer::layer_png`]. Not cached (region
    /// renders ask for a new part each time); the whole layer comes from
    /// [`Renderer::layer_png`].
    pub fn layer_crop_png(&self, node: &Node, cel: u32, crop: [u32; 4], src: &dyn AssetSource) -> Result<Arc<Vec<u8>>> {
        let (w, h, c) = paint_cel(node, cel)?;
        let (x, y) = (crop[0].min(w), crop[1].min(h));
        let (cw, ch) = (crop[2].min(w - x), crop[3].min(h - y));
        if cw == 0 || ch == 0 {
            return Err(KaerError::invalid(format!("crop {crop:?} is outside layer \"{}\" ({w}×{h})", node.id)).with_hint("crop is [x, y, w, h] inside the layer"));
        }
        if (x, y, cw, ch) == (0, 0, w, h) {
            return self.layer_png(node, cel, src);
        }
        Ok(Arc::new(encode_png(&compose_crop(w, h, c, [x, y, cw, ch], src)?)))
    }

    /// Colour of the rendered frame at a frame-space point (camera and
    /// background included), straight alpha.
    pub fn sample(&self, scene: &Scene, src: &dyn AssetSource, x: f64, y: f64) -> Result<Rgba> {
        if !(x.is_finite() && y.is_finite()) {
            return Err(KaerError::invalid("sample point must be finite numbers").with_hint("pass frame px, e.g. x: 120, y: 80"));
        }
        let c = self.sample_points(scene, src, &[[x, y]], &RenderOptions::default())?;
        c.into_iter().next().ok_or_else(|| KaerError::internal("sampling returned no colour"))
    }

    /// Colours of the rendered frame at frame-space points `[x, y]`, straight
    /// alpha, in order. Each is the frame px centred on the point, as a render
    /// at 1 px per frame px shows it. `opts` supplies the background,
    /// transparency and camera; its size, region and grid are ignored.
    pub fn sample_points(&self, scene: &Scene, src: &dyn AssetSource, points: &[[f64; 2]], opts: &RenderOptions) -> Result<Vec<Rgba>> {
        if let Some(i) = points.iter().position(|p| !(p[0].is_finite() && p[1].is_finite())) {
            return Err(KaerError::invalid("sample point must be finite numbers").with_hint("pass frame px, e.g. [120, 80]").at(format!("sample[{i}]")));
        }
        let side = SAMPLE_SIDE as f64;
        let mid = SAMPLE_SIDE / 2;
        points
            .par_iter()
            .map(|&[x, y]| {
                let region = [x - mid as f64 - 0.5, y - mid as f64 - 0.5, side, side];
                let o = RenderOptions { width: Some(SAMPLE_SIDE), max_size: None, region: Some(region), grid: None, ..opts.clone() };
                let img = self.render(scene, src, &o)?;
                let p = img.get_pixel(mid, mid);
                Ok(Rgba::new(p[0], p[1], p[2], p[3]))
            })
            .collect()
    }

    fn parse(&self, svg: &str, hrefs: Hrefs<'_>) -> std::result::Result<usvg::Tree, usvg::Error> {
        let opts = self.options(hrefs);
        usvg::Tree::from_str(svg, &opts)
    }

    /// usvg options with this renderer's fonts and an href resolver.
    fn options<'a>(&'a self, hrefs: Hrefs<'a>) -> usvg::Options<'a> {
        let resolver = usvg::ImageHrefResolver {
            resolve_data: match hrefs {
                Hrefs::Placeholder => Box::new(|_: &str, _: Arc<Vec<u8>>, _: &usvg::Options| Some(usvg::ImageKind::PNG(placeholder_png()))),
                Hrefs::Kaer { .. } => Box::new(move |mime: &str, data: Arc<Vec<u8>>, _: &usvg::Options| self.data_image(mime, data)),
            },
            resolve_string: Box::new(move |href: &str, _: &usvg::Options| match hrefs {
                Hrefs::Placeholder => Some(usvg::ImageKind::PNG(placeholder_png())),
                Hrefs::Kaer { scene, src } => self.kaer_image(href, scene, src),
            }),
        };
        usvg::Options { fontdb: self.fontdb.clone(), font_family: self.sans.clone(), image_href_resolver: resolver, ..usvg::Options::default() }
    }

    /// Options for SVG images nested in a render: same fonts, no image loading.
    fn nested_options(&self) -> usvg::Options<'static> {
        let resolver = usvg::ImageHrefResolver {
            resolve_data: Box::new(|_: &str, _: Arc<Vec<u8>>, _: &usvg::Options| None),
            resolve_string: Box::new(|_: &str, _: &usvg::Options| None),
        };
        usvg::Options { fontdb: self.fontdb.clone(), font_family: self.sans.clone(), image_href_resolver: resolver, ..usvg::Options::default() }
    }

    /// `data:` URLs: raster formats as-is, SVG without nested images.
    fn data_image(&self, mime: &str, data: Arc<Vec<u8>>) -> Option<usvg::ImageKind> {
        match mime {
            "image/svg+xml" => self.svg_image(&data),
            _ => self.bytes_image(data),
        }
    }

    /// Resolve a `kaer:` href. Unknown schemes and file paths resolve to nothing.
    fn kaer_image(&self, href: &str, scene: Option<&Scene>, src: &dyn AssetSource) -> Option<usvg::ImageKind> {
        if let Some(hash) = href.strip_prefix("kaer:asset/") {
            let hash = percent_decode(hash)?;
            let Some(bytes) = src.asset_bytes(&hash) else {
                tracing::warn!(asset = %hash, "image asset not found; drawing nothing");
                return None;
            };
            return self.bytes_image(bytes);
        }
        if let Some(rest) = href.strip_prefix("kaer:layer/") {
            let mut parts = rest.split('/');
            let node = percent_decode(parts.next()?)?;
            let cel: u32 = parts.next()?.parse().ok()?;
            let crop = match parts.next() {
                Some(c) => Some(parse_crop(c)?),
                None => None,
            };
            if parts.next().is_some() {
                return None;
            }
            let node = scene?.nodes.get(&node)?;
            let png = match crop {
                Some(c) => self.layer_crop_png(node, cel, c, src),
                None => self.layer_png(node, cel, src),
            };
            return match png {
                Ok(png) => Some(usvg::ImageKind::PNG(png)),
                Err(e) => {
                    tracing::warn!(error = %e, "paint layer could not be composed; drawing nothing");
                    None
                }
            };
        }
        None
    }

    /// Image bytes of any supported format → an image usvg can draw.
    fn bytes_image(&self, data: Arc<Vec<u8>>) -> Option<usvg::ImageKind> {
        match image::guess_format(&data) {
            Ok(image::ImageFormat::Png) => Some(usvg::ImageKind::PNG(data)),
            Ok(image::ImageFormat::Jpeg) => Some(usvg::ImageKind::JPEG(data)),
            Ok(image::ImageFormat::Gif) => Some(usvg::ImageKind::GIF(data)),
            Ok(image::ImageFormat::WebP) => Some(usvg::ImageKind::WEBP(data)),
            Ok(_) => {
                // Other raster formats the image crate reads (e.g. BMP): convert to PNG.
                let img = image::load_from_memory(&data).ok()?.to_rgba8();
                Some(usvg::ImageKind::PNG(Arc::new(encode_png(&img))))
            }
            Err(_) if looks_like_svg(&data) => self.svg_image(&data),
            Err(_) => None,
        }
    }

    fn svg_image(&self, data: &[u8]) -> Option<usvg::ImageKind> {
        match usvg::Tree::from_data(data, &self.nested_options()) {
            Ok(tree) => Some(usvg::ImageKind::SVG(tree)),
            Err(e) => {
                tracing::warn!(error = %e, "SVG image did not parse; drawing nothing");
                None
            }
        }
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

/// Size and cel `cel` of a paint layer node, or why there is none.
fn paint_cel(node: &Node, cel: u32) -> Result<(u32, u32, &Cel)> {
    let NodeKind::Paint { w, h, cels, .. } = &node.kind else {
        return Err(KaerError::invalid(format!("\"{}\" is a {}, not a paint layer", node.id, node.type_name()))
            .with_hint("layer images exist only for nodes of type \"paint\""));
    };
    let Some(c) = cels.get(cel as usize) else {
        let hint = if cels.is_empty() {
            format!("layer \"{}\" has no cels yet; paint on it first", node.id)
        } else {
            format!("layer \"{}\" has {} cels: use 0–{}", node.id, cels.len(), cels.len() - 1)
        };
        return Err(KaerError::not_found(format!("no cel {cel} in layer \"{}\"", node.id)).with_hint(hint));
    };
    check_size(*w, *h).map_err(|e| e.at(node.id.clone()))?;
    Ok((*w, *h, c))
}

/// Part `[x, y, w, h]` (inside the layer) of a `w`×`h` cel, straight alpha,
/// from the tiles under it. Placement and rounding follow
/// [`crate::paint::LayerPixels::load`] + `to_image`, so pixels match exactly.
fn compose_crop(w: u32, h: u32, cel: &Cel, crop: [u32; 4], src: &dyn AssetSource) -> Result<RgbaImage> {
    let [x0, y0, cw, ch] = crop;
    let want = DirtyRect::new(x0 as i32, y0 as i32, cw as i32, ch as i32);
    let mut jobs = Vec::new();
    for (key, hash) in &cel.tiles {
        let (tx, ty) = Cel::parse_tile_key(key).ok_or_else(|| {
            KaerError::invalid(format!("tile key \"{key}\" is not \"tx,ty\""))
                .with_hint("paint tiles are keyed by tile column and row, e.g. \"0,1\"")
                .at(format!("tiles.{key}"))
        })?;
        let r = tile_rect(tx, ty, w, h);
        if !r.intersect(&want).is_empty() {
            jobs.push((key.as_str(), hash.as_str(), r));
        }
    }
    let decoded: Vec<Result<(DirtyRect, DecodedTile)>> = jobs
        .par_iter()
        .map(|&(key, hash, r)| {
            let bytes = src.asset_bytes(hash).ok_or_else(|| {
                KaerError::not_found(format!("paint tile asset {hash} is missing"))
                    .with_hint("the project store lost this tile; repaint the area or restore the asset")
                    .at(format!("tiles.{key}"))
            })?;
            let tile = decode_png_rgba(&bytes).map_err(|e| e.at(format!("tiles.{key}")))?;
            Ok((r, tile))
        })
        .collect();
    let mut out = RgbaImage::new(cw, ch);
    for item in decoded {
        let (r, tile) = item?;
        // The tile's top-left sits at the tile origin, cut to the tile slot.
        let placed = DirtyRect::new(r.x, r.y, r.w.min(tile.w as i32), r.h.min(tile.h as i32));
        let part = placed.intersect(&want);
        if part.is_empty() {
            continue;
        }
        for y in part.y..part.bottom() {
            let row = (y - r.y) as usize * tile.w as usize;
            for x in part.x..part.right() {
                let i = (row + (x - r.x) as usize) * 4;
                let p = [tile.data[i], tile.data[i + 1], tile.data[i + 2], tile.data[i + 3]];
                out.put_pixel((x - x0 as i32) as u32, (y - y0 as i32) as u32, image::Rgba(unpremultiply(premultiply(p))));
            }
        }
    }
    Ok(out)
}

/// `x,y,w,h` (whole px) of a cropped layer href.
fn parse_crop(s: &str) -> Option<[u32; 4]> {
    let mut it = s.split(',').map(|v| v.parse::<u32>().ok());
    let crop = [it.next()??, it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(crop)
}

/// A 1×1 transparent PNG, shared.
fn placeholder_png() -> Arc<Vec<u8>> {
    static PNG: OnceLock<Arc<Vec<u8>>> = OnceLock::new();
    PNG.get_or_init(|| Arc::new(encode_png(&RgbaImage::new(1, 1)))).clone()
}

/// SVG or SVGZ (gzip) text.
fn looks_like_svg(data: &[u8]) -> bool {
    if data.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    data.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<')
}

/// Decode `%XX` escapes (as written by [`crate::svg`]); `None` on bad input.
fn percent_decode(s: &str) -> Option<String> {
    if !s.contains('%') {
        return Some(s.to_string());
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The view rectangle of a render; errors on a malformed region or an empty scene.
fn checked_view(scene: &Scene, region: Option<[f64; 4]>) -> Result<[f64; 4]> {
    if scene.width == 0 || scene.height == 0 {
        return Err(KaerError::invalid(format!("scene \"{}\" is {}×{} px", scene.id, scene.width, scene.height))
            .with_hint("give the scene a width and height of at least 1 px"));
    }
    match region {
        None => Ok([0.0, 0.0, scene.width as f64, scene.height as f64]),
        Some(r) if r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0 => Ok(r),
        Some(r) => Err(KaerError::invalid(format!("region {r:?} is empty or not finite"))
            .with_hint("region is [x, y, w, h] in frame px with w and h > 0")
            .at("region")),
    }
}

/// Output pixel size for a view: `width` (default view width), aspect-locked
/// height, then capped by `max_size` on the longest edge.
pub(crate) fn output_size(view: [f64; 4], width: Option<u32>, max_size: Option<u32>) -> Result<(u32, u32)> {
    if width == Some(0) {
        return Err(KaerError::invalid("width must be at least 1 px").at("width"));
    }
    if max_size == Some(0) {
        return Err(KaerError::invalid("max_size must be at least 1 px").at("max_size"));
    }
    let (vw, vh) = (view[2], view[3]);
    let mut w = width.map(|w| w as f64).unwrap_or(vw);
    let mut h = w * vh / vw;
    if let Some(m) = max_size {
        let long = w.max(h);
        if long > m as f64 {
            let s = m as f64 / long;
            w *= s;
            h *= s;
        }
    }
    let (w, h) = (w.round().max(1.0), h.round().max(1.0));
    if w > MAX_SIDE as f64 || h > MAX_SIDE as f64 {
        return Err(KaerError::invalid(format!("output would be {w}×{h} px"))
            .with_hint(format!("keep each side at most {MAX_SIDE} px: pass a smaller width or max_size")));
    }
    check_size(w as u32, h as u32)?;
    Ok((w as u32, h as u32))
}

/// Pixel dimensions are usable: 1..=MAX_SIDE per side and at most MAX_PIXELS in all.
pub(crate) fn check_size(w: u32, h: u32) -> Result<()> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || (w as u64) * (h as u64) > MAX_PIXELS {
        return Err(KaerError::invalid(format!("image size {w}×{h} px is out of range"))
            .with_hint(format!("each side must be 1–{MAX_SIDE} px and the area at most {MAX_PIXELS} px")));
    }
    Ok(())
}

/// Draw a tree stretched to `w`×`h` px; returns straight-alpha pixels.
fn rasterize(tree: &usvg::Tree, w: u32, h: u32) -> Result<RgbaImage> {
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| KaerError::invalid(format!("cannot allocate a {w}×{h} image")))?;
    let size = tree.size();
    let ts = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(tree, ts, &mut pixmap.as_mut());
    let mut data = pixmap.take();
    demultiply(&mut data);
    RgbaImage::from_raw(w, h, data).ok_or_else(|| KaerError::internal("pixel buffer size mismatch"))
}

/// Premultiplied → straight alpha, in place.
fn demultiply(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            continue;
        }
        for c in &mut px[..3] {
            *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

/// PNG (RGBA8, fast compression). Returns an empty vector only for a 0-sized image.
pub fn encode_png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.as_raw().len() / 3 + 1024);
    match write_png(&mut out, img) {
        Ok(()) => out,
        Err(e) => {
            tracing::warn!(error = %e, "PNG encoding failed");
            Vec::new()
        }
    }
}

fn write_png(out: &mut Vec<u8>, img: &RgbaImage) -> std::result::Result<(), png::EncodingError> {
    let mut enc = png::Encoder::new(out, img.width(), img.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header()?;
    writer.write_image_data(img.as_raw())?;
    writer.finish()
}

/// JPEG at `quality` 1–100; transparency is flattened onto white.
/// Returns an empty vector only for a 0-sized image.
pub fn encode_jpeg(img: &RgbaImage, quality: u8) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let mut rgb = Vec::with_capacity(img.as_raw().len() / 4 * 3);
    for px in img.as_raw().chunks_exact(4) {
        let a = px[3] as u32;
        for &c in &px[..3] {
            rgb.push(((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8);
        }
    }
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(rgb.len() / 8 + 1024);
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    match enc.encode(&rgb, w, h, image::ExtendedColorType::Rgb8) {
        Ok(()) => out,
        Err(e) => {
            tracing::warn!(error = %e, "JPEG encoding failed");
            Vec::new()
        }
    }
}

/// Lossless WebP (RGBA). Returns an empty vector only for a 0-sized image.
pub fn encode_webp(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(img.as_raw().len() / 4 + 1024);
    let enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    match enc.encode(img.as_raw(), w, h, image::ExtendedColorType::Rgba8) {
        Ok(()) => out,
        Err(e) => {
            tracing::warn!(error = %e, "WebP encoding failed");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_rules() {
        let view = [0.0, 0.0, 1920.0, 1080.0];
        assert_eq!(output_size(view, None, None).unwrap(), (1920, 1080));
        assert_eq!(output_size(view, Some(960), None).unwrap(), (960, 540));
        assert_eq!(output_size(view, None, Some(768)).unwrap(), (768, 432));
        assert_eq!(output_size([0.0, 0.0, 100.0, 400.0], None, Some(200)).unwrap(), (50, 200));
        assert!(output_size(view, Some(0), None).is_err());
        assert!(output_size(view, Some(40_000), None).is_err());
    }

    #[test]
    fn demultiplies() {
        let mut px = [64u8, 32, 0, 128, 10, 10, 10, 0, 1, 2, 3, 255];
        demultiply(&mut px);
        assert_eq!(px, [128, 64, 0, 128, 0, 0, 0, 0, 1, 2, 3, 255]);
    }

    #[test]
    fn percent_round_trip() {
        assert_eq!(percent_decode("a%20b%2Fc").as_deref(), Some("a b/c"));
        assert_eq!(percent_decode("plain").as_deref(), Some("plain"));
        assert_eq!(percent_decode("bad%2"), None);
    }

    #[test]
    fn svg_sniffing() {
        assert!(looks_like_svg(b"  <svg/>"));
        assert!(looks_like_svg(&[0x1f, 0x8b, 0]));
        assert!(!looks_like_svg(b"GIF89a"));
    }

    #[test]
    fn crop_hrefs_parse() {
        assert_eq!(parse_crop("94,94,62,62"), Some([94, 94, 62, 62]));
        assert_eq!(parse_crop("1,2,3"), None);
        assert_eq!(parse_crop("1,2,3,4,5"), None);
        assert_eq!(parse_crop("1,-2,3,4"), None);
    }
}
