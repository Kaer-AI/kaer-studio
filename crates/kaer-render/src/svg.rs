//! Scene → SVG. One builder serves the UI (displays the SVG directly) and
//! rasterisation (resvg). Input scenes are already evaluated at a frame
//! (`kaer_core::anim::evaluate`).
//!
//! The output only uses SVG features that both browsers and resvg support:
//! `<g>` with `transform`/`opacity`/`filter`/`mask`, `mix-blend-mode` via
//! `style`, `<rect>`, `<ellipse>`, `<path>`, `<text>`/`<tspan>` (unrevealed
//! characters in a `visibility="hidden"` tspan, which keeps its advance), `<image>`,
//! linear/radial gradients, `feGaussianBlur` and `feDropShadow` (region
//! renders also use a pass-through `feOffset` whose region clips a layer),
//! and `<mask mask-type="alpha">`.

use kaer_core::color::{parse_color, Rgba};
use kaer_core::geom::{camera_matrix, fmt_num, local_bounds, node_transform, path_bounds, Affine, Rect};
use kaer_core::{
    reveal_cut, reveal_len, Cel, FillRule, Gradient, GradientKind, GradientUnits, LineCap, LineJoin, Node, NodeKind, Paint, Scene, Shadow, Spread,
    TextAlign,
};
use std::collections::HashMap;

/// Options for [`scene_svg`].
#[derive(Clone, Debug)]
pub struct SvgOptions {
    /// Prefix for image assets, e.g. `/assets/<project>/` → href = prefix + hash.
    /// `None` → `kaer:asset/<hash>` (resolved by [`crate::Renderer`]).
    pub asset_prefix: Option<String>,
    /// Prefix for paint layers, e.g. `/layers/<project>/<scene>/` → href =
    /// prefix + `<node>/<cel>?v=<tileset-hash>`. `None` → `kaer:layer/<node>/<cel>`.
    pub layer_prefix: Option<String>,
    /// Emit `id="n-<id>"` and `data-node="<id>"` on every node's `<g>`.
    pub node_attrs: bool,
    /// Draw the scene background colour.
    pub background: bool,
    /// Apply the camera (with per-layer parallax). `false` = raw world coordinates.
    pub camera: bool,
    /// viewBox override `[x, y, w, h]` in frame px (region renders).
    pub region: Option<[f64; 4]>,
    /// Labelled coordinate grid overlay every N frame px.
    pub grid: Option<f64>,
}

impl Default for SvgOptions {
    fn default() -> Self {
        SvgOptions { asset_prefix: None, layer_prefix: None, node_attrs: false, background: true, camera: true, region: None, grid: None }
    }
}

/// Less common knobs of [`scene_svg_ext`].
#[derive(Clone, Debug)]
pub struct SvgExtras {
    /// Background colour override (any CSS colour) used when
    /// [`SvgOptions::background`] is on. `None` → the scene's own background.
    pub background_color: Option<String>,
    /// Prefix of generated definition ids (gradients `<p>g1`, filters `<p>f1`,
    /// masks `<p>m1`). Give each document a different prefix when several are
    /// inlined into one HTML page. Default `"k"`.
    pub def_prefix: String,
    /// Region renders: write only what can show inside [`Cull::rect`], so the
    /// cost follows the output size. Nodes that cannot reach it are left out;
    /// groups drawn into their own layer (opacity, blend, mask, blur, shadow)
    /// get a filter region clipped to it; paint layers that show less than
    /// half of themselves load only the tiles under it
    /// (`kaer:layer/<node>/<cel>/<x>,<y>,<w>,<h>`). Pixels inside the
    /// rect stay as without culling, except that the anti-aliased edge of a
    /// curve cut by a clipped layer may move by a coverage step. `None`
    /// (default) writes everything.
    pub cull: Option<Cull>,
}

impl Default for SvgExtras {
    fn default() -> Self {
        SvgExtras { background_color: None, def_prefix: "k".into(), cull: None }
    }
}

/// The part of the frame a region render shows (see [`SvgExtras::cull`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cull {
    /// Frame-space rect `[x, y, w, h]` the output shows.
    pub rect: [f64; 4],
    /// Size of one output pixel in frame px (slack for rounding and filters).
    pub px: f64,
}

/// Baseline of the first text line below the node origin, in em.
/// Local (0,0) of a text node is the top of its first line.
pub const TEXT_ASCENT: f64 = 0.8;

/// Groups nested deeper than this are not drawn (guards against cycles in malformed scenes).
pub(crate) const MAX_DEPTH: usize = 256;

/// Half-extent of the user-space region of generated masks (local px).
const MASK_EXTENT: f64 = 100_000.0;

/// Build the SVG document for an evaluated scene.
///
/// Deterministic: the same scene and options always give byte-identical output.
pub fn scene_svg(scene: &Scene, opts: &SvgOptions) -> String {
    scene_svg_ext(scene, opts, &SvgExtras::default())
}

/// [`scene_svg`] with a background override and a definition-id prefix.
pub fn scene_svg_ext(scene: &Scene, opts: &SvgOptions, extras: &SvgExtras) -> String {
    let view = view_rect(scene, opts.region);
    let mut w = SvgWriter::new(scene, opts, extras);
    w.document(view);
    w.finish()
}

/// Cache-busting version of a paint-layer cel: 16 hex chars over the layer size
/// and the cel's tile hashes. Changes whenever the composed image would change.
pub fn layer_version(w: u32, h: u32, cel: &Cel) -> String {
    let hash = blake3::Hash::from(layer_hash(w, h, cel));
    hash.to_hex().as_str()[..16].to_string()
}

/// Identity of a composed paint-layer image: blake3 over the size and tile hashes.
pub(crate) fn layer_hash(w: u32, h: u32, cel: &Cel) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&w.to_le_bytes());
    hasher.update(&h.to_le_bytes());
    for (k, v) in &cel.tiles {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
        hasher.update(b";");
    }
    *hasher.finalize().as_bytes()
}

/// The frame-space rectangle `[x, y, w, h]` a document shows: the region when
/// it is valid, else the whole frame.
pub(crate) fn view_rect(scene: &Scene, region: Option<[f64; 4]>) -> [f64; 4] {
    match region {
        Some(r) if r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0 => r,
        _ => [0.0, 0.0, scene.width.max(1) as f64, scene.height.max(1) as f64],
    }
}

/// The child a `switch` group draws: the first visible child whose name (or id) is `name`.
pub(crate) fn switch_child<'a>(scene: &'a Scene, group: &Node, name: &str) -> Option<&'a Node> {
    let mut by_id = None;
    for c in &group.children {
        if let Some(n) = scene.nodes.get(c) {
            if !n.visible {
                continue;
            }
            if n.name == name {
                return Some(n);
            }
            if by_id.is_none() && n.id == name {
                by_id = Some(n);
            }
        }
    }
    by_id
}

/// The mask shape of a `mask: true` group: its first child, when it is visible
/// and something else is left to mask. A hidden mask child disables the mask.
pub(crate) fn mask_child<'a>(scene: &'a Scene, group: &Node) -> Option<&'a Node> {
    match &group.kind {
        NodeKind::Group { mask: true, switch: None } if group.children.len() >= 2 => {
            scene.nodes.get(&group.children[0]).filter(|n| n.visible)
        }
        _ => None,
    }
}

/// Camera matrix of a top-level node, `None` when it is the identity.
pub(crate) fn root_camera(scene: &Scene, node: &Node) -> Option<Affine> {
    let m = camera_matrix(scene, node.parallax.unwrap_or(1.0));
    let id = Affine::IDENTITY;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    if near(m.a, id.a) && near(m.b, id.b) && near(m.c, id.c) && near(m.d, id.d) && near(m.e, id.e) && near(m.f, id.f) {
        None
    } else {
        Some(m)
    }
}

/// Percent-encode everything but RFC 3986 unreserved characters.
pub(crate) fn url_encode(out: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 15) as usize] as char);
        }
    }
}

// ───────────────────────────── culling ─────────────────────────────

/// How large one output pixel can be in some coordinate space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale {
    /// Upper bound of an output pixel's size, in this space's units.
    px: f64,
    /// Upper bound of how unevenly this space is stretched on the way to the
    /// output (largest over smallest singular value): filter spreads grow by it.
    stretch: f64,
}

impl Scale {
    /// The scale inside a child drawn with `m` (child → this space); `None`
    /// when `m` (nearly) collapses space.
    fn through(self, m: &Affine) -> Option<Scale> {
        let (big, small) = singular_values(m);
        if small.is_nan() || small <= 1e-9 {
            return None;
        }
        let s = Scale { px: self.px / small, stretch: self.stretch * big / small };
        (s.px.is_finite() && s.stretch.is_finite()).then_some(s)
    }
}

/// Largest and smallest singular values of the linear part of `m`.
fn singular_values(m: &Affine) -> (f64, f64) {
    let t = m.a * m.a + m.b * m.b + m.c * m.c + m.d * m.d;
    let det = (m.a * m.d - m.b * m.c).abs();
    let big = ((t + (t * t - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt();
    let small = if big > 0.0 { det / big } else { 0.0 };
    (big, small)
}

/// What can show of the content being written, in its coordinate space.
#[derive(Clone, Copy, Debug)]
struct Need {
    /// Everything outside this rect is invisible in the output.
    rect: Rect,
    scale: Scale,
}

impl Need {
    /// The shown rect plus two output px of slack, `None` when malformed.
    fn root(c: &Cull) -> Option<Need> {
        let [x, y, w, h] = c.rect;
        let ok = [x, y, w, h, c.px].iter().all(|v| v.is_finite()) && w > 0.0 && h > 0.0 && c.px > 0.0;
        ok.then(|| Need { rect: Rect::new(x, y, w, h).inflate(2.0 * c.px), scale: Scale { px: c.px, stretch: 1.0 } })
    }

    /// The same area in the space of a child drawn with `m` (child → this
    /// space); `None` (stop culling below) when `m` cannot be inverted.
    fn through(self, m: &Affine) -> Option<Need> {
        if m.is_identity() {
            return Some(self);
        }
        let scale = self.scale.through(m)?;
        let rect = m.invert()?.apply_rect(&self.rect);
        finite(&rect).then_some(Need { rect, scale })
    }

    fn grow(self, by: f64) -> Need {
        Need { rect: self.rect.inflate(by), ..self }
    }
}

/// What a node can draw, in its own local space.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reach {
    /// No pixels at all.
    Nothing,
    /// Only pixels inside this rect.
    Within(Rect),
    /// Bounds not known: treat as anywhere.
    Unknown,
}

impl Reach {
    fn of(r: Rect) -> Reach {
        if finite(&r) {
            Reach::Within(r)
        } else {
            Reach::Unknown
        }
    }

    fn union(self, o: Reach) -> Reach {
        match (self, o) {
            (Reach::Unknown, _) | (_, Reach::Unknown) => Reach::Unknown,
            (Reach::Nothing, x) | (x, Reach::Nothing) => x,
            (Reach::Within(a), Reach::Within(b)) => Reach::of(a.union(&b)),
        }
    }

    fn map(self, m: &Affine) -> Reach {
        match self {
            Reach::Within(r) => Reach::of(m.apply_rect(&r)),
            x => x,
        }
    }

    fn grow(self, by: f64) -> Reach {
        match self {
            Reach::Within(r) => Reach::of(r.inflate(by)),
            x => x,
        }
    }
}

fn finite(r: &Rect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite()
}

/// `inner` lies inside `outer`.
fn contains(outer: &Rect, inner: &Rect) -> bool {
    inner.x >= outer.x && inner.y >= outer.y && inner.x + inner.w <= outer.x + outer.w && inner.y + inner.h <= outer.y + outer.h
}

/// `r` grown outwards to the 1/1000 px grid the SVG numbers are written on.
fn outward(r: Rect) -> Rect {
    let (x0, y0) = ((r.x * 1000.0).floor() / 1000.0, (r.y * 1000.0).floor() / 1000.0);
    let (x1, y1) = (((r.x + r.w) * 1000.0).ceil() / 1000.0, ((r.y + r.h) * 1000.0).ceil() / 1000.0);
    Rect::new(x0, y0, (x1 - x0).max(0.001), (y1 - y0).max(0.001))
}

/// What a leaf draws in its local space: geometry plus stroke (miter joins
/// reach twice the width) and a px of antialiasing. Text sizes are only
/// estimated, so text gets a box wide enough for any font.
fn leaf_reach(n: &Node) -> Reach {
    let stroke = match &n.stroke {
        Some(s) if pos(s.width) => 2.0 * s.width,
        _ => 0.0,
    };
    let r = match &n.kind {
        NodeKind::Rect { w, h, .. } if pos(*w) && pos(*h) => Rect::new(0.0, 0.0, *w, *h),
        NodeKind::Ellipse { rx, ry } if pos(*rx) && pos(*ry) => Rect::new(-rx, -ry, rx * 2.0, ry * 2.0),
        NodeKind::Path { d, .. } if !d.trim().is_empty() => match path_bounds(d) {
            Some(b) => b,
            None => return Reach::Unknown,
        },
        NodeKind::Text { text, size, line_height, letter_spacing, .. } if pos(*size) && !text.trim().is_empty() => {
            let lines = text.split('\n').count() as f64;
            let chars = text.split('\n').map(|l| l.chars().count()).max().unwrap_or(0) as f64;
            let ls = if letter_spacing.is_finite() { letter_spacing.abs() } else { 0.0 };
            let lh = if line_height.is_finite() { line_height.abs().max(1.0) } else { 1.2 };
            let across = chars * (1.2 * size + ls) + 3.0 * size;
            let down = lines * lh * size + 3.0 * size;
            Rect::new(-across, -down, 2.0 * across, 2.0 * down)
        }
        NodeKind::Image { asset, w, h } if !asset.is_empty() && pos(*w) && pos(*h) => Rect::new(0.0, 0.0, *w, *h),
        NodeKind::Paint { w, h, cels, cel } if *w > 0 && *h > 0 && cels.get(*cel as usize).is_some_and(|c| !c.tiles.is_empty()) => {
            Rect::new(0.0, 0.0, *w as f64, *h as f64)
        }
        NodeKind::Group { .. } => return Reach::Unknown,
        _ => return Reach::Nothing,
    };
    Reach::of(r.inflate(stroke + 1.0))
}

/// A drop shadow that draws something.
fn visible_shadow(n: &Node) -> Option<&Shadow> {
    n.shadow.as_ref().filter(|s| parse_color(&s.color).map(|c| c.a > 0).unwrap_or(false))
}

/// How far (local px) a node's blur / drop shadow moves pixels: every pixel of
/// its output depends only on content this close, and its content shows only
/// this far out. resvg blurs with 5 box passes (≈ 3.9 σ) of whole-px widths.
fn filter_reach(n: &Node, s: Scale) -> f64 {
    let mut sigma = effect_blur(n);
    let mut shift = 0.0;
    if let Some(sh) = visible_shadow(n) {
        sigma += shadow_sigma(sh.blur);
        shift = finite_or_zero(sh.dx).abs().max(finite_or_zero(sh.dy).abs());
    }
    (4.0 * sigma + shift) * s.stretch + 12.0 * s.px
}

// ───────────────────────────── writer ─────────────────────────────

struct SvgWriter<'a> {
    scene: &'a Scene,
    opts: &'a SvgOptions,
    extras: &'a SvgExtras,
    out: String,
    defs: String,
    next_def: u32,
    /// Memo of [`SvgWriter::reach`] (culling only).
    reach: HashMap<&'a str, Reach>,
}

impl<'a> SvgWriter<'a> {
    fn new(scene: &'a Scene, opts: &'a SvgOptions, extras: &'a SvgExtras) -> Self {
        let cap = 512 + scene.nodes.len() * 192;
        SvgWriter { scene, opts, extras, out: String::with_capacity(cap), defs: String::new(), next_def: 0, reach: HashMap::new() }
    }

    /// What `n` can draw in its own space (`s`: the scale there), memoised.
    /// A node with a filter reaches its content plus the filter's spread.
    fn reach(&mut self, n: &'a Node, depth: usize, s: Scale) -> Reach {
        if let Some(r) = self.reach.get(n.id.as_str()) {
            return *r;
        }
        let r = if !n.visible {
            Reach::Nothing
        } else if depth > MAX_DEPTH {
            Reach::Unknown
        } else {
            let base = match &n.kind {
                NodeKind::Group { switch, .. } => {
                    let scene = self.scene;
                    match switch.as_deref() {
                        Some(name) => match switch_child(scene, n, name) {
                            Some(c) => self.child_reach(c, depth + 1, s),
                            None => Reach::Nothing,
                        },
                        None => {
                            let skip = usize::from(mask_child(scene, n).is_some());
                            let mut acc = Reach::Nothing;
                            for id in n.children.iter().skip(skip) {
                                if let Some(c) = scene.nodes.get(id) {
                                    acc = acc.union(self.child_reach(c, depth + 1, s));
                                }
                            }
                            acc
                        }
                    }
                }
                _ => leaf_reach(n),
            };
            if self.filter_region(n).is_some() {
                base.grow(filter_reach(n, s))
            } else {
                base
            }
        };
        self.reach.insert(n.id.as_str(), r);
        r
    }

    /// What child `c` can draw, in its parent's space (`s`: the scale there).
    fn child_reach(&mut self, c: &'a Node, depth: usize, s: Scale) -> Reach {
        let m = node_transform(c);
        match s.through(&m) {
            Some(cs) => self.reach(c, depth, cs).map(&m),
            None => Reach::Unknown,
        }
    }

    fn finish(self) -> String {
        self.out
    }

    fn document(&mut self, view: [f64; 4]) {
        self.out.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\"");
        attr_num(&mut self.out, "width", view[2]);
        attr_num(&mut self.out, "height", view[3]);
        self.out.push_str(" viewBox=\"");
        push_nums(&mut self.out, &view);
        self.out.push_str("\">");
        let defs_at = self.out.len();
        self.background(view);
        self.roots();
        if let Some(step) = self.opts.grid {
            grid(&mut self.out, view, step);
        }
        self.out.push_str("</svg>");
        if !self.defs.is_empty() {
            let mut block = String::with_capacity(self.defs.len() + 13);
            block.push_str("<defs>");
            block.push_str(&self.defs);
            block.push_str("</defs>");
            self.out.insert_str(defs_at, &block);
        }
    }

    fn background(&mut self, view: [f64; 4]) {
        if !self.opts.background {
            return;
        }
        let css = self.extras.background_color.as_deref().or(self.scene.background.as_deref());
        let Some(c) = css.and_then(|c| parse_color(c).ok()) else { return };
        if c.a == 0 {
            return;
        }
        self.out.push_str("<rect");
        attr_num(&mut self.out, "x", view[0]);
        attr_num(&mut self.out, "y", view[1]);
        attr_num(&mut self.out, "width", view[2]);
        attr_num(&mut self.out, "height", view[3]);
        color_attr(&mut self.out, "fill", c);
        self.out.push_str("/>");
    }

    /// Top-level nodes, each run of equal camera matrices in one wrapper group.
    fn roots(&mut self) {
        let scene = self.scene;
        let shown = self.extras.cull.as_ref().and_then(Need::root);
        let mut open: Option<Affine> = None;
        for id in &scene.roots {
            let Some(n) = scene.nodes.get(id) else { continue };
            if !n.visible {
                continue;
            }
            let cam = if self.opts.camera { root_camera(scene, n) } else { None };
            if cam != open {
                if open.is_some() {
                    self.out.push_str("</g>");
                }
                if let Some(m) = &cam {
                    self.out.push_str("<g transform=\"");
                    push_transform(&mut self.out, m);
                    self.out.push_str("\">");
                }
                open = cam;
            }
            let need = match (&shown, &cam) {
                (Some(nd), Some(m)) => nd.through(m),
                (nd, None) => *nd,
                (None, _) => None,
            };
            self.node(n, 0, need);
        }
        if open.is_some() {
            self.out.push_str("</g>");
        }
    }

    fn def_id(&mut self, kind: char) -> String {
        self.next_def += 1;
        let mut id = String::with_capacity(self.extras.def_prefix.len() + 6);
        for ch in self.extras.def_prefix.chars() {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                id.push(ch);
            }
        }
        if id.is_empty() || !id.starts_with(|c: char| c.is_ascii_alphabetic()) {
            id.insert(0, 'k');
        }
        id.push(kind);
        id.push_str(&self.next_def.to_string());
        id
    }

    /// Write one node. `need` (culling only) is what can show of it, in its
    /// parent's space.
    fn node(&mut self, n: &'a Node, depth: usize, need: Option<Need>) {
        if !n.visible || depth > MAX_DEPTH {
            return;
        }
        let m = node_transform(n);
        let opacity = if n.opacity.is_finite() { n.opacity.clamp(0.0, 1.0) } else { 1.0 };
        let effects = self.filter_region(n);
        // Culling: skip what cannot show; clip what gets its own layer.
        let need = need.and_then(|nd| nd.through(&m));
        let mut layer = effects;
        let mut clip = None;
        let mut inner = need;
        if let Some(nd) = need {
            let reach = self.reach(n, depth, nd.scale);
            match reach {
                Reach::Nothing => return,
                Reach::Within(b) if b.intersect(&nd.rect).is_none() => return,
                _ => {}
            }
            if let Some(region) = effects {
                let grown = nd.grow(filter_reach(n, nd.scale));
                if !contains(&grown.rect, &region) {
                    match region.intersect(&grown.rect) {
                        Some(r) => layer = Some(outward(r).intersect(&region).unwrap_or(r)),
                        None => return,
                    }
                }
                inner = Some(grown);
            } else if opacity < 1.0 || !n.blend.is_normal() {
                clip = match reach {
                    Reach::Within(b) if contains(&nd.rect, &b) => None,
                    Reach::Within(b) => b.intersect(&nd.rect).map(outward),
                    _ => Some(outward(nd.rect)),
                };
            }
        }
        let start = self.out.len();
        self.out.push_str("<g");
        if self.opts.node_attrs {
            self.out.push_str(" id=\"n-");
            esc(&mut self.out, &n.id);
            self.out.push_str("\" data-node=\"");
            esc(&mut self.out, &n.id);
            self.out.push('"');
        }
        if !m.is_identity() {
            self.out.push_str(" transform=\"");
            push_transform(&mut self.out, &m);
            self.out.push('"');
        }
        if opacity < 1.0 {
            attr_num(&mut self.out, "opacity", opacity);
        }
        let fid = match (layer, clip) {
            (Some(region), _) => Some(self.filter_def(n, region)),
            (None, Some(region)) => Some(self.clip_def(region)),
            (None, None) => None,
        };
        if let Some(fid) = fid {
            self.out.push_str(" filter=\"url(#");
            self.out.push_str(&fid);
            self.out.push_str(")\"");
        }
        if !n.blend.is_normal() {
            self.out.push_str(" style=\"mix-blend-mode:");
            self.out.push_str(n.blend.css());
            self.out.push('"');
        }
        let wrapped = self.out.len() > start + 2;
        if wrapped {
            self.out.push('>');
        } else {
            self.out.truncate(start);
        }
        self.content(n, depth, inner);
        if wrapped {
            self.out.push_str("</g>");
        }
    }

    /// Write a node's own content. `need` (culling only) is what can show of
    /// it, in its local space.
    fn content(&mut self, n: &'a Node, depth: usize, need: Option<Need>) {
        match &n.kind {
            NodeKind::Group { switch, .. } => self.group(n, switch.as_deref(), depth, need),
            NodeKind::Rect { w, h, r } => {
                if !(pos(*w) && pos(*h)) {
                    return;
                }
                self.out.push_str("<rect");
                attr_num(&mut self.out, "width", *w);
                attr_num(&mut self.out, "height", *h);
                let r = if r.is_finite() { r.min(w / 2.0).min(h / 2.0) } else { 0.0 };
                if r > 0.0 {
                    attr_num(&mut self.out, "rx", r);
                }
                self.paint_attrs(n);
                self.out.push_str("/>");
            }
            NodeKind::Ellipse { rx, ry } => {
                if !(pos(*rx) && pos(*ry)) {
                    return;
                }
                self.out.push_str("<ellipse");
                attr_num(&mut self.out, "rx", *rx);
                attr_num(&mut self.out, "ry", *ry);
                self.paint_attrs(n);
                self.out.push_str("/>");
            }
            NodeKind::Path { d, fill_rule } => {
                if d.trim().is_empty() {
                    return;
                }
                self.out.push_str("<path d=\"");
                esc(&mut self.out, d);
                self.out.push('"');
                if *fill_rule == FillRule::Evenodd {
                    self.out.push_str(" fill-rule=\"evenodd\"");
                }
                self.paint_attrs(n);
                self.out.push_str("/>");
            }
            NodeKind::Text { .. } => self.text(n),
            NodeKind::Image { asset, w, h } => {
                if asset.is_empty() || !(pos(*w) && pos(*h)) {
                    return;
                }
                self.out.push_str("<image href=\"");
                match &self.opts.asset_prefix {
                    Some(p) => {
                        esc(&mut self.out, p);
                        let mut enc = String::with_capacity(asset.len());
                        url_encode(&mut enc, asset);
                        esc(&mut self.out, &enc);
                    }
                    None => {
                        self.out.push_str("kaer:asset/");
                        let mut enc = String::with_capacity(asset.len());
                        url_encode(&mut enc, asset);
                        esc(&mut self.out, &enc);
                    }
                }
                self.out.push('"');
                attr_num(&mut self.out, "width", *w);
                attr_num(&mut self.out, "height", *h);
                self.out.push_str(" preserveAspectRatio=\"none\"/>");
            }
            NodeKind::Paint { w, h, cels, cel } => {
                let Some(c) = cels.get(*cel as usize) else { return };
                if c.tiles.is_empty() || *w == 0 || *h == 0 {
                    return;
                }
                let crop = match (&self.opts.layer_prefix, need) {
                    // Its edge may sit inside the view's slack yet show nothing:
                    // load no tiles for it then (not the whole layer).
                    (None, Some(nd)) if Rect::new(0.0, 0.0, *w as f64, *h as f64).intersect(&nd.rect).is_none() => return,
                    (None, Some(nd)) => layer_crop(*w, *h, &nd.rect),
                    _ => None,
                };
                let mut href = String::with_capacity(64);
                match &self.opts.layer_prefix {
                    Some(p) => {
                        href.push_str(p);
                        url_encode(&mut href, &n.id);
                        href.push('/');
                        href.push_str(&cel.to_string());
                        href.push_str("?v=");
                        href.push_str(&layer_version(*w, *h, c));
                    }
                    None => {
                        href.push_str("kaer:layer/");
                        url_encode(&mut href, &n.id);
                        href.push('/');
                        href.push_str(&cel.to_string());
                        if let Some([x, y, cw, ch]) = crop {
                            href.push_str(&format!("/{x},{y},{cw},{ch}"));
                        }
                    }
                }
                self.out.push_str("<image href=\"");
                esc(&mut self.out, &href);
                self.out.push('"');
                match crop {
                    Some([x, y, cw, ch]) => {
                        attr_num(&mut self.out, "x", x as f64);
                        attr_num(&mut self.out, "y", y as f64);
                        attr_num(&mut self.out, "width", cw as f64);
                        attr_num(&mut self.out, "height", ch as f64);
                    }
                    None => {
                        attr_num(&mut self.out, "width", *w as f64);
                        attr_num(&mut self.out, "height", *h as f64);
                    }
                }
                self.out.push_str(" preserveAspectRatio=\"none\"/>");
            }
        }
    }

    fn group(&mut self, n: &'a Node, switch: Option<&str>, depth: usize, need: Option<Need>) {
        let scene = self.scene;
        if let Some(name) = switch {
            if let Some(c) = switch_child(scene, n, name) {
                self.node(c, depth + 1, need);
            }
            return;
        }
        if let Some(mask) = mask_child(scene, n) {
            // Culling: the masked layer is clipped like any isolated group.
            let mut clip = None;
            if let Some(nd) = need {
                let mut reach = Reach::Nothing;
                for c in &n.children[1..] {
                    if let Some(child) = scene.nodes.get(c) {
                        reach = reach.union(self.child_reach(child, depth + 1, nd.scale));
                    }
                }
                clip = match reach {
                    Reach::Nothing => return,
                    Reach::Within(b) => match b.intersect(&nd.rect) {
                        None => return,
                        Some(_) if contains(&nd.rect, &b) => None,
                        Some(r) => Some(outward(r)),
                    },
                    Reach::Unknown => Some(outward(nd.rect)),
                };
            }
            let mid = self.def_id('m');
            self.out.push_str("<mask id=\"");
            self.out.push_str(&mid);
            self.out.push_str("\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\"");
            attr_num(&mut self.out, "x", -MASK_EXTENT);
            attr_num(&mut self.out, "y", -MASK_EXTENT);
            attr_num(&mut self.out, "width", 2.0 * MASK_EXTENT);
            attr_num(&mut self.out, "height", 2.0 * MASK_EXTENT);
            self.out.push('>');
            self.node(mask, depth + 1, need);
            self.out.push_str("</mask><g mask=\"url(#");
            self.out.push_str(&mid);
            self.out.push_str(")\"");
            if let Some(r) = clip {
                let fid = self.clip_def(r);
                self.out.push_str(" filter=\"url(#");
                self.out.push_str(&fid);
                self.out.push_str(")\"");
            }
            self.out.push('>');
            for c in &n.children[1..] {
                if let Some(child) = scene.nodes.get(c) {
                    self.node(child, depth + 1, need);
                }
            }
            self.out.push_str("</g>");
            return;
        }
        for c in &n.children {
            if let Some(child) = scene.nodes.get(c) {
                self.node(child, depth + 1, need);
            }
        }
    }

    fn text(&mut self, n: &Node) {
        let NodeKind::Text { text, font, size, weight, italic, align, line_height, letter_spacing, reveal } = &n.kind else { return };
        if !pos(*size) || text.trim().is_empty() {
            return;
        }
        self.out.push_str("<text font-family=\"");
        font_family(&mut self.out, font);
        self.out.push('"');
        attr_num(&mut self.out, "font-size", *size);
        if *weight != 400 {
            self.out.push_str(" font-weight=\"");
            self.out.push_str(&(*weight).clamp(1, 1000).to_string());
            self.out.push('"');
        }
        if *italic {
            self.out.push_str(" font-style=\"italic\"");
        }
        match align {
            TextAlign::Start => {}
            TextAlign::Middle => self.out.push_str(" text-anchor=\"middle\""),
            TextAlign::End => self.out.push_str(" text-anchor=\"end\""),
        }
        if letter_spacing.is_finite() && *letter_spacing != 0.0 {
            attr_num(&mut self.out, "letter-spacing", *letter_spacing);
        }
        self.out.push_str(" xml:space=\"preserve\"");
        self.paint_attrs(n);
        self.out.push('>');
        let lh = if line_height.is_finite() { *line_height } else { 1.2 };
        // `reveal`: characters still to show. The full text is laid out either way
        // and the rest of each line goes in a hidden tspan that keeps its advance,
        // so centred / end-aligned lines do not move while they type on.
        let mut left = reveal_cut(text, *reveal);
        for (i, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            self.out.push_str("<tspan x=\"0\"");
            attr_num(&mut self.out, "y", size * TEXT_ASCENT + i as f64 * lh * size);
            match left {
                None => {
                    self.out.push('>');
                    esc(&mut self.out, line);
                }
                Some(0) => {
                    self.out.push_str(" visibility=\"hidden\">");
                    esc(&mut self.out, line);
                }
                Some(k) => {
                    // byte index after the k-th counted character (line breaks do not count)
                    let cut = line.char_indices().filter(|(_, c)| *c != '\r').nth(k).map(|(b, _)| b);
                    self.out.push('>');
                    match cut {
                        None => {
                            esc(&mut self.out, line);
                            left = Some(k - reveal_len(line));
                        }
                        Some(b) => {
                            esc(&mut self.out, &line[..b]);
                            self.out.push_str("<tspan visibility=\"hidden\">");
                            esc(&mut self.out, &line[b..]);
                            self.out.push_str("</tspan>");
                            left = Some(0);
                        }
                    }
                }
            }
            self.out.push_str("</tspan>");
        }
        self.out.push_str("</text>");
    }

    /// `fill` and `stroke` attributes of a shape or text node.
    fn paint_attrs(&mut self, n: &Node) {
        match &n.fill {
            None => self.out.push_str(" fill=\"none\""),
            Some(p) => self.paint_attr("fill", p),
        }
        let Some(s) = &n.stroke else { return };
        if !pos(s.width) {
            return;
        }
        self.paint_attr("stroke", &s.color);
        attr_num(&mut self.out, "stroke-width", s.width);
        match s.cap {
            LineCap::Butt => {}
            LineCap::Round => self.out.push_str(" stroke-linecap=\"round\""),
            LineCap::Square => self.out.push_str(" stroke-linecap=\"square\""),
        }
        match s.join {
            LineJoin::Miter => {}
            LineJoin::Round => self.out.push_str(" stroke-linejoin=\"round\""),
            LineJoin::Bevel => self.out.push_str(" stroke-linejoin=\"bevel\""),
        }
        let dash_ok = !s.dash.is_empty() && s.dash.iter().all(|v| v.is_finite() && *v >= 0.0) && s.dash.iter().sum::<f64>() > 0.0;
        if dash_ok {
            self.out.push_str(" stroke-dasharray=\"");
            push_nums(&mut self.out, &s.dash);
            self.out.push('"');
            if s.dash_offset.is_finite() && s.dash_offset != 0.0 {
                attr_num(&mut self.out, "stroke-dashoffset", s.dash_offset);
            }
        }
    }

    fn paint_attr(&mut self, name: &str, p: &Paint) {
        match p {
            Paint::Color(c) => {
                let c = parse_color(c).unwrap_or(Rgba::BLACK);
                color_attr(&mut self.out, name, c);
            }
            Paint::Gradient(g) => {
                let id = self.gradient_def(g);
                self.out.push(' ');
                self.out.push_str(name);
                self.out.push_str("=\"url(#");
                self.out.push_str(&id);
                self.out.push_str(")\"");
            }
        }
    }

    fn gradient_def(&mut self, g: &Gradient) -> String {
        let id = self.def_id('g');
        let d = &mut self.defs;
        match g.kind {
            GradientKind::Linear => {
                let (x1, y1, x2, y2) = g.linear_points();
                d.push_str("<linearGradient id=\"");
                d.push_str(&id);
                d.push('"');
                attr_num(d, "x1", x1);
                attr_num(d, "y1", y1);
                attr_num(d, "x2", x2);
                attr_num(d, "y2", y2);
            }
            GradientKind::Radial => {
                let (cx, cy, r, fx, fy) = g.radial_geometry();
                d.push_str("<radialGradient id=\"");
                d.push_str(&id);
                d.push('"');
                attr_num(d, "cx", cx);
                attr_num(d, "cy", cy);
                attr_num(d, "r", r.max(0.0));
                if fx != cx || fy != cy {
                    attr_num(d, "fx", fx);
                    attr_num(d, "fy", fy);
                }
            }
        }
        if g.units == GradientUnits::User {
            d.push_str(" gradientUnits=\"userSpaceOnUse\"");
        }
        match g.spread {
            Spread::Pad => {}
            Spread::Reflect => d.push_str(" spreadMethod=\"reflect\""),
            Spread::Repeat => d.push_str(" spreadMethod=\"repeat\""),
        }
        d.push('>');
        for s in &g.stops {
            let c = parse_color(&s.color).unwrap_or(Rgba::BLACK);
            let off = if s.offset.is_finite() { s.offset.clamp(0.0, 1.0) } else { 0.0 };
            d.push_str("<stop");
            attr_num(d, "offset", off);
            d.push_str(" stop-color=\"");
            d.push_str(&c.to_hex_rgb());
            d.push('"');
            if c.a < 255 {
                attr_num(d, "stop-opacity", c.alpha_f());
            }
            d.push_str("/>");
        }
        d.push_str(match g.kind {
            GradientKind::Linear => "</linearGradient>",
            GradientKind::Radial => "</radialGradient>",
        });
        id
    }

    /// Region (local px, whole px) of a node's blur / drop-shadow filter,
    /// `None` when it has no effects or no content.
    fn filter_region(&self, n: &Node) -> Option<Rect> {
        if effect_blur(n) <= 0.0 && visible_shadow(n).is_none() {
            return None;
        }
        let r = effect_bounds(self.scene, n, 0)?;
        Some(Rect::new(r.x.floor(), r.y.floor(), (r.w + 2.0).ceil(), (r.h + 2.0).ceil()))
    }

    /// A filter that passes its input through: its region alone clips the
    /// group's layer (culling).
    fn clip_def(&mut self, region: Rect) -> String {
        let id = self.def_id('f');
        let d = &mut self.defs;
        d.push_str("<filter id=\"");
        d.push_str(&id);
        d.push_str("\" filterUnits=\"userSpaceOnUse\"");
        attr_num(d, "x", region.x);
        attr_num(d, "y", region.y);
        attr_num(d, "width", region.w);
        attr_num(d, "height", region.h);
        d.push_str(" color-interpolation-filters=\"sRGB\"><feOffset/></filter>");
        id
    }

    /// Blur / drop-shadow filter of a node over `region` (from [`Self::filter_region`]).
    fn filter_def(&mut self, n: &Node, region: Rect) -> String {
        let blur = effect_blur(n);
        let shadow = visible_shadow(n);
        let id = self.def_id('f');
        let d = &mut self.defs;
        d.push_str("<filter id=\"");
        d.push_str(&id);
        d.push_str("\" filterUnits=\"userSpaceOnUse\"");
        attr_num(d, "x", region.x);
        attr_num(d, "y", region.y);
        attr_num(d, "width", region.w);
        attr_num(d, "height", region.h);
        d.push_str(" color-interpolation-filters=\"sRGB\">");
        if blur > 0.0 {
            d.push_str("<feGaussianBlur");
            attr_num(d, "stdDeviation", blur);
            d.push_str("/>");
        }
        if let Some(s) = shadow {
            let c = parse_color(&s.color).unwrap_or(Rgba::BLACK);
            d.push_str("<feDropShadow");
            attr_num(d, "dx", finite_or_zero(s.dx));
            attr_num(d, "dy", finite_or_zero(s.dy));
            attr_num(d, "stdDeviation", shadow_sigma(s.blur));
            d.push_str(" flood-color=\"");
            d.push_str(&c.to_hex_rgb());
            d.push('"');
            if c.a < 255 {
                attr_num(d, "flood-opacity", c.alpha_f());
            }
            d.push_str("/>");
        }
        d.push_str("</filter>");
        id
    }
}

/// The part `[x, y, w, h]` of a `w`×`h` paint layer that can show inside
/// `need` (local px) plus 4 px for bicubic sampling; `None` when that is more
/// than half the layer (or nothing: callers skip such layers first). A part
/// is composed and encoded on every render, while the whole layer comes from
/// the renderer's cache, so only a small part is worth loading on its own.
fn layer_crop(w: u32, h: u32, need: &Rect) -> Option<[u32; 4]> {
    let (fw, fh) = (w as f64, h as f64);
    let vis = Rect::new(0.0, 0.0, fw, fh).intersect(need)?;
    let x0 = (vis.x - 4.0).floor().max(0.0);
    let y0 = (vis.y - 4.0).floor().max(0.0);
    let x1 = (vis.x + vis.w + 4.0).ceil().min(fw);
    let y1 = (vis.y + vis.h + 4.0).ceil().min(fh);
    if x1 <= x0 || y1 <= y0 || 2.0 * (x1 - x0) * (y1 - y0) > fw * fh {
        return None;
    }
    Some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

// ───────────────────────────── effects ─────────────────────────────

fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// The node's own blur (standard deviation, local px), 0 when none.
fn effect_blur(n: &Node) -> f64 {
    if n.blur.is_finite() && n.blur > 0.0 {
        n.blur
    } else {
        0.0
    }
}

/// Standard deviation of a drop shadow: `shadow.blur` is a CSS-style blur radius (2σ).
fn shadow_sigma(blur: f64) -> f64 {
    if blur.is_finite() && blur > 0.0 {
        blur / 2.0
    } else {
        0.0
    }
}

/// How far a node's own effects reach beyond its geometry (local px).
fn effect_pad(n: &Node) -> f64 {
    let mut pad = 3.0 * effect_blur(n);
    if let Some(s) = &n.shadow {
        pad += 3.0 * shadow_sigma(s.blur) + finite_or_zero(s.dx).abs().max(finite_or_zero(s.dy).abs());
    }
    pad
}

/// Generous local-space bounds of everything a node draws, including stroke,
/// descendants' transforms and effects. Text sizes are estimates, so text gets slack.
fn effect_bounds(scene: &Scene, n: &Node, depth: usize) -> Option<Rect> {
    if depth > MAX_DEPTH {
        return None;
    }
    let base = match &n.kind {
        NodeKind::Group { switch, .. } => {
            let mut acc: Option<Rect> = None;
            let mut add = |c: &Node| {
                if let Some(b) = effect_bounds(scene, c, depth + 1) {
                    let b = node_transform(c).apply_rect(&b);
                    acc = Some(match acc {
                        Some(a) => a.union(&b),
                        None => b,
                    });
                }
            };
            match switch {
                Some(name) => {
                    if let Some(c) = switch_child(scene, n, name) {
                        add(c);
                    }
                }
                None => {
                    for id in &n.children {
                        if let Some(c) = scene.nodes.get(id).filter(|c| c.visible) {
                            add(c);
                        }
                    }
                }
            }
            acc?
        }
        NodeKind::Text { size, .. } => {
            let b = local_bounds(n)?;
            b.inflate(0.3 * b.w.max(0.0) + 0.5 * size.abs())
        }
        _ => local_bounds(n)?,
    };
    let stroke = match &n.stroke {
        Some(s) if n.kind.is_shape() && pos(s.width) => s.width,
        _ => 0.0,
    };
    let r = base.inflate(stroke + effect_pad(n) + 1.0);
    if r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite() {
        Some(r)
    } else {
        None
    }
}

// ───────────────────────────── grid ─────────────────────────────

/// Labelled coordinate grid over the view, in frame space: each line is a thin
/// light stroke over a darker halo and labels are light text with a dark outline,
/// so it reads on any background.
fn grid(out: &mut String, view: [f64; 4], step: f64) {
    if !(step.is_finite() && step > 0.0) {
        return;
    }
    let [vx, vy, vw, vh] = view;
    let span = vw.max(vh);
    // At most ~256 lines per axis.
    let step = step * (span / step / 256.0).ceil().max(1.0);
    let fs = span / 64.0;
    let lw = span / 1000.0;
    let pad = fs * 0.3;
    let label_every = ((fs * 3.4) / step).ceil().max(1.0) as i64;

    let xs = grid_lines(vx, vw, step);
    let ys = grid_lines(vy, vh, step);
    if xs.is_empty() && ys.is_empty() {
        return;
    }
    let mut d = String::with_capacity((xs.len() + ys.len()) * 24);
    for &(_, x) in &xs {
        d.push('M');
        push_nums(&mut d, &[x, vy]);
        d.push('V');
        d.push_str(&fmt_num(vy + vh));
    }
    for &(_, y) in &ys {
        d.push('M');
        push_nums(&mut d, &[vx, y]);
        d.push('H');
        d.push_str(&fmt_num(vx + vw));
    }
    out.push_str("<g fill=\"none\"><path d=\"");
    out.push_str(&d);
    out.push_str("\" stroke=\"#000000\" stroke-opacity=\"0.35\"");
    attr_num(out, "stroke-width", lw * 2.5);
    out.push_str("/><path d=\"");
    out.push_str(&d);
    out.push_str("\" stroke=\"#ffffff\" stroke-opacity=\"0.7\"");
    attr_num(out, "stroke-width", lw);
    out.push_str("/>");

    out.push_str("<g font-family=\"sans-serif\" fill=\"#ffffff\" stroke=\"#000000\" stroke-opacity=\"0.8\" stroke-linejoin=\"round\" paint-order=\"stroke\"");
    attr_num(out, "font-size", fs);
    attr_num(out, "stroke-width", fs * 0.18);
    out.push('>');
    for &(i, x) in &xs {
        if i % label_every != 0 {
            continue;
        }
        label(out, x + pad, vy + pad + fs * TEXT_ASCENT, x);
    }
    for &(i, y) in &ys {
        if i % label_every != 0 || y - vy < fs * 1.6 {
            continue;
        }
        label(out, vx + pad, y + pad + fs * TEXT_ASCENT, y);
    }
    out.push_str("</g></g>");
}

/// Interior grid lines `(index, position)` of one axis; index counts from 0 at the origin.
fn grid_lines(start: f64, len: f64, step: f64) -> Vec<(i64, f64)> {
    let first = (start / step).floor() as i64 + 1;
    let last = ((start + len) / step).ceil() as i64 - 1;
    if last < first {
        return Vec::new();
    }
    let mut v = Vec::with_capacity((last - first + 1) as usize);
    for i in first..=last {
        let p = i as f64 * step;
        if p > start && p < start + len {
            v.push((i, p));
        }
    }
    v
}

fn label(out: &mut String, x: f64, y: f64, value: f64) {
    out.push_str("<text");
    attr_num(out, "x", x);
    attr_num(out, "y", y);
    out.push('>');
    out.push_str(&fmt_num(value));
    out.push_str("</text>");
}

// ───────────────────────────── text helpers ─────────────────────────────

fn pos(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// CSS generic families: a list ending in one falls back the same way in
/// browsers and in resvg (whose generics point at installed fonts).
const GENERIC_FAMILIES: &[&str] = &["serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui"];

/// Escaped `font-family` list, with `sans-serif` appended when it does not
/// already end in a generic family (so missing fonts fall back alike everywhere).
fn font_family(out: &mut String, list: &str) {
    let list = list.trim().trim_end_matches(',').trim_end();
    let last = list.rsplit(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
    if list.is_empty() {
        out.push_str("sans-serif");
        return;
    }
    esc(out, list);
    if !GENERIC_FAMILIES.iter().any(|g| g.eq_ignore_ascii_case(last)) {
        out.push_str(", sans-serif");
    }
}

/// ` name="v"` with a compact number.
fn attr_num(out: &mut String, name: &str, v: f64) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&fmt_num(v));
    out.push('"');
}

/// Space-separated compact numbers.
fn push_nums(out: &mut String, vs: &[f64]) {
    for (i, v) in vs.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&fmt_num(*v));
    }
}

/// ` name="#rrggbb"` plus ` name-opacity` when not opaque.
fn color_attr(out: &mut String, name: &str, c: Rgba) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&c.to_hex_rgb());
    out.push('"');
    if c.a < 255 {
        out.push(' ');
        out.push_str(name);
        out.push_str("-opacity=\"");
        out.push_str(&fmt_num(c.alpha_f()));
        out.push('"');
    }
}

/// `translate(e f)` for pure translations, else `matrix(…)` with 6-decimal
/// coefficients (rotations of large shapes need more than 3 decimals).
fn push_transform(out: &mut String, m: &Affine) {
    if m.a == 1.0 && m.b == 0.0 && m.c == 0.0 && m.d == 1.0 {
        out.push_str("translate(");
        push_nums(out, &[m.e, m.f]);
        out.push(')');
        return;
    }
    out.push_str("matrix(");
    for (i, v) in [m.a, m.b, m.c, m.d].iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&fmt_fine(*v));
    }
    out.push(' ');
    push_nums(out, &[m.e, m.f]);
    out.push(')');
}

/// Like `fmt_num` with 6 decimals.
fn fmt_fine(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let r = (v * 1e6).round() / 1e6;
    if r == r.trunc() && r.abs() < 1e15 {
        format!("{}", r as i64)
    } else {
        let s = format!("{r:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// XML-escape into `out`, dropping characters XML 1.0 cannot carry.
pub(crate) fn esc(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_drops_control_chars() {
        let mut s = String::new();
        esc(&mut s, "a<b>&\"c'\u{1}d");
        assert_eq!(s, "a&lt;b&gt;&amp;&quot;c&apos;d");
    }

    #[test]
    fn fine_numbers() {
        assert_eq!(fmt_fine(0.8660254), "0.866025");
        assert_eq!(fmt_fine(1.0), "1");
        assert_eq!(fmt_fine(-0.5), "-0.5");
    }

    #[test]
    fn grid_lines_are_interior() {
        let v = grid_lines(0.0, 300.0, 100.0);
        assert_eq!(v, vec![(1, 100.0), (2, 200.0)]);
        let v = grid_lines(50.0, 100.0, 100.0);
        assert_eq!(v, vec![(1, 100.0)]);
    }

    #[test]
    fn font_lists_end_in_a_generic_family() {
        let fam = |s: &str| {
            let mut o = String::new();
            font_family(&mut o, s);
            o
        };
        assert_eq!(fam("Inter, Helvetica, Arial, sans-serif"), "Inter, Helvetica, Arial, sans-serif");
        assert_eq!(fam("Georgia"), "Georgia, sans-serif");
        assert_eq!(fam("\"Helvetica Neue\", Serif"), "&quot;Helvetica Neue&quot;, Serif");
        assert_eq!(fam("  "), "sans-serif");
        assert_eq!(fam("Menlo, monospace,"), "Menlo, monospace");
    }

    #[test]
    fn url_encoding() {
        let mut s = String::new();
        url_encode(&mut s, "a b/c-d");
        assert_eq!(s, "a%20b%2Fc-d");
    }

    /// Add a node from JSON (`name` = `id`) under `parent` or at the top.
    fn put(scene: &mut Scene, parent: Option<&str>, mut v: serde_json::Value) {
        let id = v["id"].as_str().unwrap().to_string();
        v["name"] = serde_json::json!(id);
        let mut node: Node = serde_json::from_value(v).unwrap();
        node.parent = parent.map(str::to_string);
        match parent {
            Some(p) => scene.nodes.get_mut(p).unwrap().children.push(id.clone()),
            None => scene.roots.push(id.clone()),
        }
        scene.nodes.insert(id, node);
    }

    fn layered_scene() -> Scene {
        use serde_json::json;
        let mut s = Scene::new("s", "S", kaer_core::SceneKind::Still, 1000, 1000, 24);
        put(&mut s, None, json!({"id": "far", "type": "image", "asset": "aa", "x": 800, "y": 800, "w": 50, "h": 50}));
        put(&mut s, None, json!({"id": "near", "type": "image", "asset": "bb", "x": 120, "y": 120, "w": 10, "h": 10}));
        put(&mut s, None, json!({"id": "fade", "type": "rect", "w": 1000, "h": 1000, "opacity": 0.5, "fill": "#00ff00"}));
        put(&mut s, None, json!({"id": "soft", "type": "rect", "x": 140, "y": 140, "w": 200, "h": 200, "blur": 4, "fill": "#0000ff"}));
        put(&mut s, None, json!({"id": "layer", "type": "paint", "w": 600, "h": 600, "cels": [{"id": "c1", "tiles": {"0,0": "t1", "1,1": "t2"}}]}));
        put(&mut s, None, json!({"id": "gone", "type": "group", "x": 900, "y": 900}));
        put(&mut s, Some("gone"), json!({"id": "gone-box", "type": "rect", "w": 50, "h": 50, "fill": "#123456"}));
        put(&mut s, None, json!({"id": "far-text", "type": "text", "x": 700, "y": 20, "text": "far away", "size": 20, "fill": "#654321"}));
        put(&mut s, None, json!({"id": "m", "type": "group", "mask": true, "x": 100, "y": 100}));
        put(&mut s, Some("m"), json!({"id": "m-shape", "type": "rect", "w": 30, "h": 30, "fill": "#ffffff"}));
        put(&mut s, Some("m"), json!({"id": "m-big", "type": "rect", "w": 500, "h": 500, "fill": "#ff0000"}));
        s
    }

    #[test]
    fn culling_is_off_by_default() {
        let s = layered_scene();
        let svg = scene_svg(&s, &SvgOptions::default());
        assert!(svg.contains("kaer:asset/aa") && svg.contains("kaer:asset/bb") && svg.contains("#123456") && svg.contains("#654321"));
        assert!(svg.contains("href=\"kaer:layer/layer/0\" width=\"600\" height=\"600\""), "{svg}");
        assert!(!svg.contains("feOffset"));
        assert_eq!(svg, scene_svg_ext(&s, &SvgOptions::default(), &SvgExtras::default()));
    }

    #[test]
    fn culling_clips_layers_and_drops_what_cannot_show() {
        let s = layered_scene();
        let extras = SvgExtras { cull: Some(Cull { rect: [100.0, 100.0, 50.0, 50.0], px: 1.0 }), ..SvgExtras::default() };
        let svg = scene_svg_ext(&s, &SvgOptions { region: Some([100.0, 100.0, 50.0, 50.0]), ..SvgOptions::default() }, &extras);
        // Out of reach: left out.
        assert!(!svg.contains("kaer:asset/aa") && !svg.contains("#123456") && !svg.contains("#654321"), "{svg}");
        assert!(svg.contains("kaer:asset/bb"), "{svg}");
        // The half-transparent full-frame rect: its layer is clipped to the view + 2 px.
        assert!(svg.contains("x=\"98\" y=\"98\" width=\"54\" height=\"54\" color-interpolation-filters=\"sRGB\"><feOffset/>"), "{svg}");
        // The blur keeps its own region where it is smaller, clipped to view + spread.
        assert!(svg.contains("x=\"-13\" y=\"-13\" width=\"53\" height=\"53\" color-interpolation-filters=\"sRGB\"><feGaussianBlur"), "{svg}");
        // The paint layer loads only the part that shows, plus 4 px.
        assert!(svg.contains("href=\"kaer:layer/layer/0/94,94,62,62\" x=\"94\" y=\"94\" width=\"62\" height=\"62\""), "{svg}");
        // The masked layer is clipped too.
        assert!(svg.contains(")\" filter=\"url(#"), "{svg}");
        // A view covering everything clips nothing and crops no layer.
        let all = SvgExtras { cull: Some(Cull { rect: [-100.0, -100.0, 1200.0, 1200.0], px: 1.0 }), ..SvgExtras::default() };
        let svg = scene_svg_ext(&s, &SvgOptions { region: Some([-100.0, -100.0, 1200.0, 1200.0]), ..SvgOptions::default() }, &all);
        assert!(!svg.contains("feOffset") && svg.contains("href=\"kaer:layer/layer/0\" width=\"600\""), "{svg}");
        assert!(svg.contains("kaer:asset/aa") && svg.contains("#123456") && svg.contains("#654321"));
    }

    #[test]
    fn cull_scales_follow_transforms() {
        let s = Scale { px: 1.0, stretch: 1.0 };
        let rot = Affine::rotate_deg(30.0);
        let r = s.through(&rot).unwrap();
        assert!((r.px - 1.0).abs() < 1e-9 && (r.stretch - 1.0).abs() < 1e-9, "{r:?}");
        let squash = s.through(&Affine::scale(4.0, 0.5)).unwrap();
        assert!((squash.px - 2.0).abs() < 1e-9 && (squash.stretch - 8.0).abs() < 1e-9, "{squash:?}");
        assert!(s.through(&Affine::scale(0.0, 1.0)).is_none());
        let o = outward(Rect::new(0.0004, -1.2341, 1.0, 2.0));
        assert_eq!((o.x, o.y), (0.0, -1.235));
        assert!(o.x + o.w >= 1.0004 && o.y + o.h >= 0.7659);
    }

    #[test]
    fn culling_loads_no_tiles_of_a_layer_just_outside_the_view() {
        use serde_json::json;
        let mut s = Scene::new("s", "S", kaer_core::SceneKind::Still, 1000, 1000, 24);
        // The view [100, 100, 50, 50] plus 2 px of slack ends at x = 152; the
        // layer starts half a px later, inside its own 1 px antialiasing reach.
        put(&mut s, None, json!({"id": "edge", "type": "paint", "x": 152.5, "y": 100, "w": 4000, "h": 4000, "cels": [{"id": "c1", "tiles": {"0,0": "t1"}}]}));
        let extras = SvgExtras { cull: Some(Cull { rect: [100.0, 100.0, 50.0, 50.0], px: 1.0 }), ..SvgExtras::default() };
        let svg = scene_svg_ext(&s, &SvgOptions { region: Some([100.0, 100.0, 50.0, 50.0]), ..SvgOptions::default() }, &extras);
        assert!(!svg.contains("kaer:layer/edge"), "{svg}");
        // A px closer it shows, and only its first columns load.
        s.nodes.get_mut("edge").unwrap().x = 151.0;
        let svg = scene_svg_ext(&s, &SvgOptions { region: Some([100.0, 100.0, 50.0, 50.0]), ..SvgOptions::default() }, &extras);
        assert!(svg.contains("href=\"kaer:layer/edge/0/0,0,5,56\""), "{svg}");
    }

    #[test]
    fn culling_loads_a_mostly_shown_layer_whole() {
        let s = layered_scene();
        // The view shows 57% of the 600×600 paint layer: composing that part
        // on every render costs more than the cached whole layer.
        let extras = SvgExtras { cull: Some(Cull { rect: [0.0, 0.0, 500.0, 400.0], px: 1.0 }), ..SvgExtras::default() };
        let svg = scene_svg_ext(&s, &SvgOptions { region: Some([0.0, 0.0, 500.0, 400.0]), ..SvgOptions::default() }, &extras);
        assert!(svg.contains("href=\"kaer:layer/layer/0\" width=\"600\" height=\"600\""), "{svg}");
    }
}
