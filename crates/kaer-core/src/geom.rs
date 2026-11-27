//! Geometry: affine matrices, rectangles, local bounds, node transforms.

use crate::model::{Node, NodeKind, Scene};
use serde::{Deserialize, Serialize};

/// SVG-style affine matrix: x' = a·x + c·y + e, y' = b·x + d·y + f.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(tx: f64, ty: f64) -> Self {
        Affine { e: tx, f: ty, ..Affine::IDENTITY }
    }
    pub fn scale(sx: f64, sy: f64) -> Self {
        Affine { a: sx, d: sy, ..Affine::IDENTITY }
    }
    /// Clockwise in screen space (+y down), degrees.
    pub fn rotate_deg(deg: f64) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Affine { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }
    /// `self · other` — apply `other` first, then `self`.
    pub fn mul(&self, o: &Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }
    pub fn then(&self, o: &Affine) -> Affine {
        o.mul(self)
    }
    pub fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }
    pub fn invert(&self) -> Option<Affine> {
        let det = self.det();
        if det.abs() < 1e-12 {
            return None;
        }
        let id = 1.0 / det;
        Some(Affine {
            a: self.d * id,
            b: -self.b * id,
            c: -self.c * id,
            d: self.a * id,
            e: (self.c * self.f - self.d * self.e) * id,
            f: (self.b * self.e - self.a * self.f) * id,
        })
    }
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }
    /// Apply without translation (for deltas).
    pub fn apply_vec(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y, self.b * x + self.d * y)
    }
    pub fn is_identity(&self) -> bool {
        *self == Affine::IDENTITY
    }
    pub fn to_array(&self) -> [f64; 6] {
        [self.a, self.b, self.c, self.d, self.e, self.f]
    }
    /// `matrix(a b c d e f)` for SVG.
    pub fn to_svg(&self) -> String {
        format!("matrix({} {} {} {} {} {})", fmt_num(self.a), fmt_num(self.b), fmt_num(self.c), fmt_num(self.d), fmt_num(self.e), fmt_num(self.f))
    }
    /// Approximate uniform scale factor (for stroke widths / brush sizes).
    pub fn scale_factor(&self) -> f64 {
        self.det().abs().sqrt()
    }
    /// Transform an axis-aligned rect and return the axis-aligned box around it.
    pub fn apply_rect(&self, r: &Rect) -> Rect {
        let pts = [self.apply(r.x, r.y), self.apply(r.x + r.w, r.y), self.apply(r.x, r.y + r.h), self.apply(r.x + r.w, r.y + r.h)];
        Rect::from_points(pts.iter().copied()).unwrap_or(*r)
    }
}

/// Compact number formatting for SVG output and agent text: at most 3 decimals, no trailing zeros.
pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() && r.abs() < 1e15 {
        format!("{}", r as i64)
    } else {
        let s = format!("{r:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Rect { x, y, w, h }
    }
    pub fn from_points(pts: impl IntoIterator<Item = (f64, f64)>) -> Option<Rect> {
        let mut it = pts.into_iter();
        let (x0, y0) = it.next()?;
        let (mut minx, mut miny, mut maxx, mut maxy) = (x0, y0, x0, y0);
        for (x, y) in it {
            minx = minx.min(x);
            miny = miny.min(y);
            maxx = maxx.max(x);
            maxy = maxy.max(y);
        }
        Some(Rect { x: minx, y: miny, w: maxx - minx, h: maxy - miny })
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        let r = (self.x + self.w).max(o.x + o.w);
        let b = (self.y + self.h).max(o.y + o.h);
        Rect { x, y, w: r - x, h: b - y }
    }
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = (self.x + self.w).min(o.x + o.w);
        let b = (self.y + self.h).min(o.y + o.h);
        if r <= x || b <= y {
            None
        } else {
            Some(Rect { x, y, w: r - x, h: b - y })
        }
    }
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.w && y <= self.y + self.h
    }
    pub fn inflate(&self, by: f64) -> Rect {
        Rect { x: self.x - by, y: self.y - by, w: self.w + 2.0 * by, h: self.h + 2.0 * by }
    }
    pub fn to_array(&self) -> [f64; 4] {
        [self.x, self.y, self.w, self.h]
    }
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }
}

/// Bounds of SVG path data (exact for lines and Béziers; arcs are flattened by the parser).
pub fn path_bounds(d: &str) -> Option<Rect> {
    use svgtypes::SimplifyingPathParser;
    use svgtypes::SimplePathSegment as S;
    let mut pts: Vec<(f64, f64)> = Vec::new();
    let (mut cx, mut cy) = (0.0f64, 0.0f64);
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    for seg in SimplifyingPathParser::from(d) {
        let seg = seg.ok()?;
        match seg {
            S::MoveTo { x, y } => {
                cx = x;
                cy = y;
                sx = x;
                sy = y;
                pts.push((x, y));
            }
            S::LineTo { x, y } => {
                cx = x;
                cy = y;
                pts.push((x, y));
            }
            S::CurveTo { x1, y1, x2, y2, x, y } => {
                cubic_extrema((cx, cy), (x1, y1), (x2, y2), (x, y), &mut pts);
                cx = x;
                cy = y;
            }
            S::Quadratic { x1, y1, x, y } => {
                // elevate to cubic
                let c1 = (cx + 2.0 / 3.0 * (x1 - cx), cy + 2.0 / 3.0 * (y1 - cy));
                let c2 = (x + 2.0 / 3.0 * (x1 - x), y + 2.0 / 3.0 * (y1 - y));
                cubic_extrema((cx, cy), c1, c2, (x, y), &mut pts);
                cx = x;
                cy = y;
            }
            S::ClosePath => {
                cx = sx;
                cy = sy;
            }
        }
    }
    Rect::from_points(pts)
}

fn cubic_extrema(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), out: &mut Vec<(f64, f64)>) {
    out.push(p0);
    out.push(p3);
    let eval = |t: f64| -> (f64, f64) {
        let mt = 1.0 - t;
        let a = mt * mt * mt;
        let b = 3.0 * mt * mt * t;
        let c = 3.0 * mt * t * t;
        let d = t * t * t;
        (a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1)
    };
    for axis in 0..2 {
        let (v0, v1, v2, v3) = if axis == 0 { (p0.0, p1.0, p2.0, p3.0) } else { (p0.1, p1.1, p2.1, p3.1) };
        // derivative coefficients: a t^2 + b t + c
        let a = -v0 + 3.0 * v1 - 3.0 * v2 + v3;
        let b = 2.0 * (v0 - 2.0 * v1 + v2);
        let c = v1 - v0;
        let mut roots = Vec::with_capacity(2);
        if a.abs() < 1e-12 {
            if b.abs() > 1e-12 {
                roots.push(-c / b);
            }
        } else {
            let disc = b * b - 4.0 * a * c;
            if disc >= 0.0 {
                let sq = disc.sqrt();
                roots.push((-b + sq) / (2.0 * a));
                roots.push((-b - sq) / (2.0 * a));
            }
        }
        for t in roots {
            if t > 0.0 && t < 1.0 {
                out.push(eval(t));
            }
        }
    }
}

/// Rough text block size (no font metrics in core): ~0.56 em per char.
pub fn estimate_text_size(text: &str, size: f64, line_height: f64, letter_spacing: f64) -> (f64, f64) {
    let lines: Vec<&str> = text.split('\n').collect();
    let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
    let w = max_chars * (size * 0.56 + letter_spacing);
    let h = (lines.len().max(1) as f64 - 1.0) * size * line_height + size * 1.2;
    (w, h)
}

/// Geometry bounds in the node's own local space (before its transform).
/// Groups return `None` (use [`subtree_bounds`]).
pub fn local_bounds(node: &Node) -> Option<Rect> {
    match &node.kind {
        NodeKind::Group { .. } => None,
        NodeKind::Rect { w, h, .. } => Some(Rect::new(0.0, 0.0, *w, *h)),
        NodeKind::Ellipse { rx, ry } => Some(Rect::new(-rx, -ry, rx * 2.0, ry * 2.0)),
        NodeKind::Path { d, .. } => path_bounds(d),
        NodeKind::Text { text, size, line_height, letter_spacing, align, .. } => {
            let (w, h) = estimate_text_size(text, *size, *line_height, *letter_spacing);
            let x = match align {
                crate::model::TextAlign::Start => 0.0,
                crate::model::TextAlign::Middle => -w / 2.0,
                crate::model::TextAlign::End => -w,
            };
            Some(Rect::new(x, 0.0, w, h))
        }
        NodeKind::Image { w, h, .. } => Some(Rect::new(0.0, 0.0, *w, *h)),
        NodeKind::Paint { w, h, .. } => Some(Rect::new(0.0, 0.0, *w as f64, *h as f64)),
    }
}

/// The pivot used for rotation/scale, in local coordinates.
pub fn pivot_of(node: &Node) -> [f64; 2] {
    if let Some(p) = node.pivot {
        return p;
    }
    match local_bounds(node) {
        Some(r) => {
            let (cx, cy) = r.center();
            [cx, cy]
        }
        None => [0.0, 0.0],
    }
}

/// Local → parent matrix: translate(x,y) · translate(pivot) · rotate · scale · translate(-pivot).
pub fn node_transform(node: &Node) -> Affine {
    let [px, py] = pivot_of(node);
    let mut m = Affine::translate(node.x, node.y);
    if node.rotate != 0.0 || node.scale_x != 1.0 || node.scale_y != 1.0 {
        m = m
            .mul(&Affine::translate(px, py))
            .mul(&Affine::rotate_deg(node.rotate))
            .mul(&Affine::scale(node.scale_x, node.scale_y))
            .mul(&Affine::translate(-px, -py));
    }
    m
}

/// Bounds of a node and its descendants in its PARENT's coordinate space
/// (i.e. after the node's own transform). Invisible nodes still count.
pub fn subtree_bounds(scene: &Scene, id: &str) -> Option<Rect> {
    let node = scene.nodes.get(id)?;
    let m = node_transform(node);
    let local = content_bounds(scene, node)?;
    Some(m.apply_rect(&local))
}

/// Bounds of a node's content in its OWN local space.
pub fn content_bounds(scene: &Scene, node: &Node) -> Option<Rect> {
    if node.is_group() {
        let mut acc: Option<Rect> = None;
        for c in &node.children {
            if let Some(b) = subtree_bounds(scene, c) {
                acc = Some(match acc {
                    Some(a) => a.union(&b),
                    None => b,
                });
            }
        }
        acc
    } else {
        let mut b = local_bounds(node)?;
        if let Some(s) = &node.stroke {
            b = b.inflate(s.width / 2.0);
        }
        Some(b)
    }
}

/// Local → scene (world) matrix: product of transforms from the top down to `id`.
pub fn world_transform(scene: &Scene, id: &str) -> Affine {
    let mut chain = Vec::new();
    let mut cur = scene.nodes.get(id);
    while let Some(n) = cur {
        chain.push(node_transform(n));
        cur = n.parent.as_deref().and_then(|p| scene.nodes.get(p));
    }
    chain.iter().rev().fold(Affine::IDENTITY, |acc, m| acc.mul(m))
}

/// World-space (pre-camera) bounds of a node and its descendants.
pub fn world_bounds(scene: &Scene, id: &str) -> Option<Rect> {
    let node = scene.nodes.get(id)?;
    let local = content_bounds(scene, node)?;
    Some(world_transform(scene, id).apply_rect(&local))
}

/// The camera matrix for a top-level layer with the given parallax:
/// world → frame pixels. With parallax p, the camera offset and zoom are scaled by p.
pub fn camera_matrix(scene: &Scene, parallax: f64) -> Affine {
    let cam = &scene.camera;
    let (w2, h2) = (scene.width as f64 / 2.0, scene.height as f64 / 2.0);
    let p = parallax;
    let cx = w2 + (cam.x - w2) * p;
    let cy = h2 + (cam.y - h2) * p;
    let zoom = 1.0 + (cam.zoom - 1.0) * p;
    let rot = cam.rotate * p;
    Affine::translate(w2, h2)
        .mul(&Affine::scale(zoom, zoom))
        .mul(&Affine::rotate_deg(-rot))
        .mul(&Affine::translate(-cx, -cy))
}

/// Parallax of the top-level ancestor of `id` (itself when top-level): 1 when
/// unset or when `id` is not in the scene.
pub fn top_parallax(scene: &Scene, id: &str) -> f64 {
    let mut cur = scene.nodes.get(id);
    let mut top = None;
    // A parent chain visits each node once; the bound only stops a corrupt cycle.
    for _ in 0..=scene.nodes.len() {
        let Some(n) = cur else { break };
        top = Some(n);
        cur = n.parent.as_deref().and_then(|p| scene.nodes.get(p));
    }
    top.and_then(|n| n.parallax).unwrap_or(1.0)
}

/// Local → frame matrix of a node: its world transform, then the scene's camera
/// with the node's top-level parallax. Pass a scene evaluated at a frame
/// (`anim::evaluate`) for that frame's camera; the raw scene gives the static one.
pub fn frame_transform(scene: &Scene, id: &str) -> Affine {
    camera_matrix(scene, top_parallax(scene, id)).mul(&world_transform(scene, id))
}

/// Frame-space bounds of a node and its descendants (see [`frame_transform`]).
pub fn frame_bounds(scene: &Scene, id: &str) -> Option<Rect> {
    let node = scene.nodes.get(id)?;
    let local = content_bounds(scene, node)?;
    Some(frame_transform(scene, id).apply_rect(&local))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, NodeKind};

    #[test]
    fn invert_roundtrip() {
        let m = Affine::translate(10.0, 5.0).mul(&Affine::rotate_deg(30.0)).mul(&Affine::scale(2.0, 3.0));
        let inv = m.invert().unwrap();
        let (x, y) = m.apply(7.0, -2.0);
        let (bx, by) = inv.apply(x, y);
        assert!((bx - 7.0).abs() < 1e-9 && (by + 2.0).abs() < 1e-9);
    }

    #[test]
    fn rect_pivot_is_center() {
        let mut n = Node::new("r", "r", NodeKind::Rect { w: 100.0, h: 50.0, r: 0.0 });
        n.rotate = 180.0;
        let m = node_transform(&n);
        let (x, y) = m.apply(0.0, 0.0);
        assert!((x - 100.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
    }

    #[test]
    fn path_bounds_curve() {
        let r = path_bounds("M0 0 C 0 100 100 100 100 0").unwrap();
        assert!((r.h - 75.0).abs() < 1e-6, "{r:?}");
        assert_eq!(r.w, 100.0);
    }

    #[test]
    fn frame_space_uses_the_camera_and_top_level_parallax() {
        let mut s = Scene::new("s", "s", crate::model::SceneKind::Still, 400, 300, 24);
        (s.camera.x, s.camera.y, s.camera.zoom) = (300.0, 200.0, 2.0);
        let mut sun = Node::new("sun", "sun", NodeKind::Rect { w: 20.0, h: 20.0, r: 0.0 });
        (sun.x, sun.y) = (300.0, 200.0);
        let mut far = Node::group("far", "far");
        far.parallax = Some(0.5);
        far.children.push("hill".into());
        let mut hill = Node::new("hill", "hill", NodeKind::Rect { w: 10.0, h: 10.0, r: 0.0 });
        (hill.x, hill.y, hill.parent) = (310.0, 210.0, Some("far".into()));
        for n in [sun, far, hill] {
            if n.parent.is_none() {
                s.roots.push(n.id.clone());
            }
            s.nodes.insert(n.id.clone(), n);
        }
        assert_eq!((top_parallax(&s, "hill"), top_parallax(&s, "sun"), top_parallax(&s, "gone")), (0.5, 1.0, 1.0));
        // Camera centre lands on the frame centre, zoom 2.
        assert_eq!(frame_bounds(&s, "sun"), Some(Rect::new(200.0, 150.0, 40.0, 40.0)));
        // Parallax 0.5: half the pan (centre 250,175) and zoom 1.5.
        let b = frame_bounds(&s, "hill").unwrap();
        assert!((b.x - 290.0).abs() < 1e-9 && (b.y - 202.5).abs() < 1e-9 && (b.w - 15.0).abs() < 1e-9, "{b:?}");
        let (x, y) = frame_transform(&s, "hill").apply(5.0, 5.0);
        assert!((x - 297.5).abs() < 1e-9 && (y - 210.0).abs() < 1e-9, "{x},{y}");
    }

    #[test]
    fn fmt_compact() {
        assert_eq!(fmt_num(1.0), "1");
        assert_eq!(fmt_num(1.25), "1.25");
        assert_eq!(fmt_num(0.333333), "0.333");
    }
}
