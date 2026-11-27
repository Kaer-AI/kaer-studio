//! Node geometry from the usvg tree of a scene's SVG (`node_attrs` on): every
//! node's `<g id="n-<id>">` gives its frame-space transform, and the drawn
//! content below it gives its bounds (stroke included, effects excluded).

use crate::raster::NodeGeom;
use crate::svg::{root_camera, switch_child, MAX_DEPTH};
use kaer_core::geom::{content_bounds, node_transform, Affine, Rect};
use kaer_core::{Node, NodeId, NodeKind, Scene};
use resvg::usvg;
use std::collections::HashMap;

/// Geometry of every drawn node. Nodes usvg dropped (nothing drawable, e.g.
/// an empty group) are filled in from the scene model with estimated bounds.
pub(crate) fn collect(tree: &usvg::Tree, scene: &Scene) -> HashMap<NodeId, NodeGeom> {
    let mut out = HashMap::with_capacity(scene.nodes.len());
    let mut walker = Walker { scene, out: &mut out };
    walker.children(tree.root(), &Affine::IDENTITY, &Affine::IDENTITY);
    fill_missing(scene, &mut out);
    out
}

struct Walker<'a> {
    scene: &'a Scene,
    out: &'a mut HashMap<NodeId, NodeGeom>,
}

impl Walker<'_> {
    /// Visit the children of `g` and return the frame-space union of what they draw.
    /// `base` maps this usvg (sub)tree's canvas into frame px (identity for the
    /// main tree, the masked group's CTM inside a mask); `parent` is `g`'s frame CTM.
    fn children(&mut self, g: &usvg::Group, base: &Affine, parent: &Affine) -> Option<Rect> {
        let mut acc = None;
        for child in g.children() {
            let b = match child {
                usvg::Node::Group(cg) => self.group(cg, base, parent),
                usvg::Node::Path(p) if p.is_visible() => leaf(base, path_bounds(p)),
                usvg::Node::Path(_) => None,
                usvg::Node::Image(im) => {
                    let s = im.size();
                    let m = base.mul(&affine(im.abs_transform()));
                    Some(m.apply_rect(&Rect::new(0.0, 0.0, s.width() as f64, s.height() as f64)))
                }
                usvg::Node::Text(t) => leaf(base, t.abs_stroke_bounding_box()),
            };
            acc = union(acc, b);
        }
        acc
    }

    fn group(&mut self, g: &usvg::Group, base: &Affine, parent: &Affine) -> Option<Rect> {
        let ctm = base.mul(&affine(g.abs_transform()));
        let mut bounds = self.children(g, base, &ctm);
        if let Some(mask) = g.mask() {
            // Mask content lives in the masked element's user space.
            let shape = self.children(mask.root(), &ctm, &ctm);
            if let (Some(b), Some(m)) = (bounds, shape) {
                bounds = Some(b.intersect(&m).unwrap_or(b));
            }
        }
        if let Some(id) = g.id().strip_prefix("n-") {
            if let Some(node) = self.scene.nodes.get(id) {
                let b = bounds.unwrap_or_else(|| estimated_bounds(self.scene, node, &ctm));
                self.out.insert(node.id.clone(), NodeGeom { bounds: b.to_array(), ctm: ctm.to_array(), parent_ctm: parent.to_array() });
            }
        }
        bounds
    }
}

/// Canvas bounds of a path with its stroke. usvg measures the stroke of rotated
/// paths in canvas units (ignoring the transform's scale); stroke the local
/// outline and transform it instead so scaled, rotated strokes are exact.
fn path_bounds(p: &usvg::Path) -> usvg::Rect {
    let t = p.abs_transform();
    if let (Some(stroke), true) = (p.stroke(), t.has_skew()) {
        let mut st = stroke.to_tiny_skia();
        st.dash = None;
        let outline = p.data().stroke(&st, 1.0).and_then(|o| o.transform(t));
        if let Some(b) = outline.as_ref().and_then(|o| o.compute_tight_bounds()) {
            return b;
        }
    }
    p.abs_stroke_bounding_box()
}

/// A usvg canvas rect mapped through `base` into frame px.
fn leaf(base: &Affine, r: usvg::Rect) -> Option<Rect> {
    let r = Rect::new(r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
    if !(r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite()) {
        return None;
    }
    Some(if base.is_identity() { r } else { base.apply_rect(&r) })
}

fn union(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(&b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// usvg (tiny-skia) transform → `[a b c d e f]` affine.
fn affine(t: usvg::Transform) -> Affine {
    Affine { a: t.sx as f64, b: t.ky as f64, c: t.kx as f64, d: t.sy as f64, e: t.tx as f64, f: t.ty as f64 }
}

/// Model-based bounds (text sizes estimated) for a node that drew nothing.
fn estimated_bounds(scene: &Scene, node: &Node, ctm: &Affine) -> Rect {
    match content_bounds(scene, node) {
        Some(r) => ctm.apply_rect(&r),
        None => Rect::new(ctm.e, ctm.f, 0.0, 0.0),
    }
}

/// Add model-based geometry for drawn nodes the usvg tree does not contain.
fn fill_missing(scene: &Scene, out: &mut HashMap<NodeId, NodeGeom>) {
    for id in &scene.roots {
        let Some(n) = scene.nodes.get(id) else { continue };
        if !n.visible {
            continue;
        }
        let cam = root_camera(scene, n).unwrap_or(Affine::IDENTITY);
        visit(scene, n, &cam, out, 0);
    }
}

fn visit(scene: &Scene, n: &Node, parent: &Affine, out: &mut HashMap<NodeId, NodeGeom>, depth: usize) {
    if !n.visible || depth > MAX_DEPTH {
        return;
    }
    let ctm = match out.get(&n.id) {
        Some(g) => {
            let [a, b, c, d, e, f] = g.ctm;
            Affine { a, b, c, d, e, f }
        }
        None => {
            let ctm = parent.mul(&node_transform(n));
            let b = estimated_bounds(scene, n, &ctm);
            out.insert(n.id.clone(), NodeGeom { bounds: b.to_array(), ctm: ctm.to_array(), parent_ctm: parent.to_array() });
            ctm
        }
    };
    let NodeKind::Group { switch, .. } = &n.kind else { return };
    match switch {
        Some(name) => {
            if let Some(c) = switch_child(scene, n, name) {
                visit(scene, c, &ctm, out, depth + 1);
            }
        }
        None => {
            for c in &n.children {
                if let Some(child) = scene.nodes.get(c) {
                    visit(scene, child, &ctm, out, depth + 1);
                }
            }
        }
    }
}
