//! Shared helpers for the render_* integration tests.
#![allow(dead_code)]

use kaer_core::{Node, Scene, SceneKind};
use kaer_render::{AssetSource, Renderer, RgbaImage};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// One renderer (system fonts loaded once) for every test in a binary.
pub fn renderer() -> &'static Renderer {
    static R: OnceLock<Renderer> = OnceLock::new();
    R.get_or_init(Renderer::new)
}

/// An empty still scene with an opaque white background.
pub fn scene(w: u32, h: u32) -> Scene {
    Scene::new("s", "S", SceneKind::Still, w, h, 24)
}

/// Add a node from flat JSON (`name` defaults to `id`) under `parent` (or at the top).
pub fn add(scene: &mut Scene, parent: Option<&str>, mut v: Value) -> String {
    let obj = v.as_object_mut().expect("node json object");
    if !obj.contains_key("name") {
        let id = obj["id"].clone();
        obj.insert("name".into(), id);
    }
    let mut node: Node = serde_json::from_value(v).expect("valid node json");
    node.parent = parent.map(|p| p.to_string());
    let id = node.id.clone();
    match parent {
        Some(p) => scene.nodes.get_mut(p).expect("parent exists").children.push(id.clone()),
        None => scene.roots.push(id.clone()),
    }
    scene.nodes.insert(id.clone(), node);
    id
}

/// In-memory assets.
#[derive(Default)]
pub struct MemAssets(pub HashMap<String, Arc<Vec<u8>>>);

impl AssetSource for MemAssets {
    fn asset_bytes(&self, hash: &str) -> Option<Arc<Vec<u8>>> {
        self.0.get(hash).cloned()
    }
}

/// Pixel as `[r, g, b, a]`.
pub fn px(img: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    img.get_pixel(x, y).0
}

/// True when every channel is within `tol` of `want`.
pub fn near(got: [u8; 4], want: [u8; 4], tol: u8) -> bool {
    got.iter().zip(want.iter()).all(|(a, b)| a.abs_diff(*b) <= tol)
}

/// Bounding box `[x0, y0, x1, y1]` (exclusive max) of pixels matching `pred`.
pub fn bbox_where(img: &RgbaImage, pred: impl Fn([u8; 4]) -> bool) -> Option<[u32; 4]> {
    let mut b: Option<[u32; 4]> = None;
    for (x, y, p) in img.enumerate_pixels() {
        if pred(p.0) {
            b = Some(match b {
                None => [x, y, x + 1, y + 1],
                Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)],
            });
        }
    }
    b
}

/// Mostly red (anti-aliased edges count when red dominates).
pub fn reddish(p: [u8; 4]) -> bool {
    p[3] > 127 && p[0] > 160 && p[1] < 100 && p[2] < 100
}
