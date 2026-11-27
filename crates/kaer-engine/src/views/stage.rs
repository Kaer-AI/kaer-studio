//! The stage view (SVG + geometry), playback frames, thumbnails, the
//! eyedropper and asset / paint-layer bytes. docs/ENGINE.md (Rendering paths).

use super::cache::{FrameKey, Geometry, ThumbKey};
use crate::engine::Engine;
use crate::projects::ProjectState;
use kaer_core::anim::evaluate;
use kaer_core::model::{Camera, Scene, SceneKind};
use kaer_core::{KaerError, Result};
use kaer_render::svg::{scene_svg, SvgOptions};
use kaer_render::{encode_png, RenderOptions};
use rayon::prelude::*;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Most frames one `GET /api/frames` returns.
pub const MAX_FRAMES: u32 = 240;
/// Thumbnail sizes (longest edge) are clamped to this range.
pub const THUMB_MIN: u32 = 32;
/// See [`THUMB_MIN`].
pub const THUMB_MAX: u32 = 1024;

/// Frame bit of the cache keys of layout views and frames (camera left out),
/// so they never mix with the camera ones. Shots are far shorter (at most
/// 1,000,000 frames), and invalidation only looks at project, scene and rev.
const LAYOUT: u32 = 1 << 31;

/// Cache key of `frame` with or without the camera.
fn view_key(project: &str, scene: &str, rev: u64, frame: u32, camera: bool) -> FrameKey {
    FrameKey::new(project, scene, rev, if camera { frame } else { frame | LAYOUT })
}

/// `ev` with the camera centred at zoom 1, unrotated: every layer's camera
/// matrix (whatever its parallax) is then the identity, so SVG and geometry
/// come in world coordinates, as `render {camera: false}` draws them.
fn without_camera(mut ev: Scene) -> Scene {
    ev.camera = Camera::centered(ev.width, ev.height);
    ev
}

/// `{x, y, zoom, rotate}` of an evaluated scene's camera.
fn camera_json(c: &Camera) -> Value {
    json!({ "x": c.x, "y": c.y, "zoom": c.zoom, "rotate": c.rotate })
}

/// The frame a view shows: 0 for stills, else clamped to the shot.
pub(crate) fn view_frame(scene: &Scene, frame: u32) -> u32 {
    match scene.kind {
        SceneKind::Still => 0,
        SceneKind::Shot => frame.min(scene.duration.max(1) - 1),
    }
}

/// `scene` evaluated at `frame` (no copy when nothing is animated).
pub(crate) fn evaluated(scene: &Arc<Scene>, frame: u32) -> Arc<Scene> {
    if scene.tracks.is_empty() {
        scene.clone()
    } else {
        Arc::new(evaluate(scene, frame as f64))
    }
}

/// Frame-space geometry of `doc` evaluated at `frame` (`ev`), cached by revision.
pub(crate) fn geometry(engine: &Engine, project: &ProjectState, doc: &Scene, ev: &Scene, frame: u32) -> Result<Geometry> {
    geometry_keyed(engine, project, ev, FrameKey::new(&project.slug, &doc.id, doc.rev, frame))
}

/// Geometry of the evaluated scene `ev`, cached under `key`.
fn geometry_keyed(engine: &Engine, project: &ProjectState, ev: &Scene, key: FrameKey) -> Result<Geometry> {
    if let Some(g) = engine.views.geometry.get(&key) {
        return Ok(g);
    }
    let g = Arc::new(engine.renderer().geometry(ev, &*project.assets)?);
    engine.views.geometry.put(key, g.clone());
    Ok(g)
}

/// SVG options for the UI: `/assets/…` and `/layers/…` hrefs, `data-node` groups.
fn ui_svg_options(project: &str, scene: &str) -> SvgOptions {
    SvgOptions {
        asset_prefix: Some(format!("/assets/{project}/")),
        layer_prefix: Some(format!("/layers/{project}/{scene}/")),
        node_attrs: true,
        background: true,
        camera: true,
        region: None,
        grid: None,
    }
}

/// `{id: {bounds, ctm, parent_ctm}}` in id order.
fn geom_json(g: &Geometry) -> Value {
    let sorted: BTreeMap<&str, &kaer_render::NodeGeom> = g.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let mut m = Map::new();
    for (id, geo) in sorted {
        m.insert(id.to_string(), json!({ "bounds": geo.bounds, "ctm": geo.ctm, "parent_ctm": geo.parent_ctm }));
    }
    Value::Object(m)
}

impl Engine {
    /// The project and live scene for a view request (slug or name; id or name).
    fn view_target(&self, project: &str, scene: &str) -> Result<(Arc<ProjectState>, Arc<Scene>)> {
        let p = self.find_project(project).map_err(|e| e.at("project"))?;
        let id = self.find_scene_id(&p, scene).map_err(|e| e.at("scene"))?;
        let doc = p.scene(&id)?;
        Ok((p, doc))
    }

    /// `GET /api/scene`: `{scene, rev, frame, svg, geom: {id: {bounds, ctm, parent_ctm}}, camera_at}` —
    /// the scene document, and the scene evaluated at `frame` (clamped to the
    /// shot) as SVG with `/assets/…` and `/layers/…` hrefs and `data-node`
    /// groups, plus frame-space geometry of every drawn node for hit-testing
    /// and the camera at that frame (`{x, y, zoom, rotate}`).
    /// Cached by (project, scene, rev, frame).
    pub fn scene_view(&self, project: &str, scene: &str, frame: u32) -> Result<Value> {
        self.scene_view_with(project, scene, frame, true)
    }

    /// [`Engine::scene_view`]; `camera: false` is the layout view: SVG and
    /// geometry in world coordinates (no camera, parallax ignored, like
    /// `render {camera: false}`), `camera_at` still the camera at `frame`.
    /// `GET /api/scene?camera=false`.
    pub fn scene_view_with(&self, project: &str, scene: &str, frame: u32, camera: bool) -> Result<Value> {
        let (p, doc) = self.view_target(project, scene)?;
        let frame = view_frame(&doc, frame);
        let key = view_key(&p.slug, &doc.id, doc.rev, frame, camera);
        if let Some(v) = self.views.views.get(&key) {
            return Ok((*v).clone());
        }
        let ev = evaluated(&doc, frame);
        let camera_at = camera_json(&ev.camera);
        let ev = if camera { ev } else { Arc::new(without_camera((*ev).clone())) };
        let svg = self.frame_svg(&p, &doc, &ev, frame, camera);
        let geom = geometry_keyed(self, &p, &ev, key.clone())?;
        let view = Arc::new(json!({
            "scene": &*doc,
            "rev": doc.rev,
            "frame": frame,
            "svg": &*svg,
            "geom": geom_json(&geom),
            "camera_at": camera_at,
        }));
        self.views.views.put(key, view.clone());
        Ok((*view).clone())
    }

    /// The UI SVG of one evaluated frame (`ev`, already without the camera
    /// when `camera` is false), cached with the playback frames.
    fn frame_svg(&self, p: &ProjectState, doc: &Scene, ev: &Scene, frame: u32, camera: bool) -> Arc<String> {
        let key = view_key(&p.slug, &doc.id, doc.rev, frame, camera);
        if let Some(s) = self.views.frames.get(&key) {
            return s;
        }
        let svg = Arc::new(scene_svg(ev, &ui_svg_options(&p.slug, &doc.id)));
        self.views.frames.put(key, svg.clone());
        svg
    }

    /// `GET /api/frames`: SVG per frame in `[from, to]` (inclusive; clamped to
    /// the shot and to at most 240 frames from `from`) for playback. Stills
    /// give one frame. Missing frames render in parallel; all are cached.
    pub fn frames(&self, project: &str, scene: &str, from: u32, to: u32) -> Result<Vec<String>> {
        self.frames_with(project, scene, from, to, true)
    }

    /// [`Engine::frames`]; `camera: false` gives layout frames (world
    /// coordinates, as [`Engine::scene_view_with`]). `GET /api/frames?camera=false`.
    pub fn frames_with(&self, project: &str, scene: &str, from: u32, to: u32, camera: bool) -> Result<Vec<String>> {
        let (p, doc) = self.view_target(project, scene)?;
        if to < from {
            return Err(KaerError::invalid(format!("frame range {from}–{to} is backwards")).with_hint("pass from ≤ to").at("to"));
        }
        let from = view_frame(&doc, from);
        let to = view_frame(&doc, to).min(from.saturating_add(MAX_FRAMES - 1));
        let range: Vec<u32> = (from..=to).collect();
        let key = |f: u32| view_key(&p.slug, &doc.id, doc.rev, f, camera);
        let mut out: Vec<Option<Arc<String>>> = range.iter().map(|f| self.views.frames.get(&key(*f))).collect();
        let missing: Vec<(usize, u32)> = range.iter().enumerate().filter(|(i, _)| out[*i].is_none()).map(|(i, f)| (i, *f)).collect();
        let opts = ui_svg_options(&p.slug, &doc.id);
        let made: Vec<(usize, u32, Arc<String>)> = missing
            .par_iter()
            .map(|(i, f)| {
                let ev = evaluate(&doc, *f as f64);
                let ev = if camera { ev } else { without_camera(ev) };
                (*i, *f, Arc::new(scene_svg(&ev, &opts)))
            })
            .collect();
        for (i, f, svg) in made {
            self.views.frames.put(key(f), svg.clone());
            out[i] = Some(svg);
        }
        Ok(out.into_iter().flatten().map(|s| (*s).clone()).collect())
    }

    /// `GET /api/thumb`: PNG thumbnail, longest edge `size` (clamped 32–1024),
    /// of `frame` (default 0). Cached by (scene, rev, size, frame).
    pub fn thumb(&self, project: &str, scene: &str, size: u32, frame: Option<u32>) -> Result<Arc<Vec<u8>>> {
        let (p, doc) = self.view_target(project, scene)?;
        let frame = view_frame(&doc, frame.unwrap_or(0));
        let size = size.clamp(THUMB_MIN, THUMB_MAX);
        let key = ThumbKey { frame: FrameKey::new(&p.slug, &doc.id, doc.rev, frame), size };
        if let Some(png) = self.views.thumbs.get(&key) {
            return Ok(png);
        }
        let ev = evaluated(&doc, frame);
        let (w, h) = (doc.width.max(1), doc.height.max(1));
        let width = if w >= h { size } else { ((size as u64 * w as u64) / h as u64).max(1) as u32 };
        let opts = RenderOptions { width: Some(width), max_size: Some(size), ..RenderOptions::default() };
        let img = self.renderer().render(&ev, &*p.assets, &opts)?;
        let png = encode_png(&img);
        if png.is_empty() {
            return Err(KaerError::internal("thumbnail encoding failed"));
        }
        let png = Arc::new(png);
        self.views.thumbs.put(key, png.clone());
        Ok(png)
    }

    /// `GET /api/sample`: the colour (`#rrggbb`, or `#rrggbbaa` where the
    /// frame is not opaque) at a frame-space point of `frame`.
    pub fn sample_color(&self, project: &str, scene: &str, frame: u32, x: f64, y: f64) -> Result<String> {
        let (p, doc) = self.view_target(project, scene)?;
        if !(x.is_finite() && y.is_finite()) {
            return Err(KaerError::invalid("x and y must be numbers").at("x"));
        }
        let ev = evaluated(&doc, view_frame(&doc, frame));
        let c = self.renderer().sample(&ev, &*p.assets, x, y)?;
        Ok(c.to_hex())
    }

    /// `GET /assets/:project/:hash`: `(mime, bytes)`.
    pub fn asset_bytes(&self, project: &str, hash: &str) -> Result<(String, Arc<Vec<u8>>)> {
        let p = self.find_project(project).map_err(|e| e.at("project"))?;
        if !kaer_store::assets::is_valid_hash(hash) {
            return Err(KaerError::invalid(format!("\"{hash}\" is not an asset hash")).with_hint("asset hashes are 32 hex characters").at("hash"));
        }
        let bytes = p.assets.bytes(hash).map_err(|e| e.at("hash"))?;
        let mime = match p.store.asset_meta(hash)? {
            Some(m) if !m.mime.is_empty() => m.mime,
            _ => kaer_store::assets::probe(&bytes, "", None).mime,
        };
        Ok((mime, bytes))
    }

    /// `GET /layers/:project/:scene/:node/:cel`: the composed paint-layer PNG of
    /// a cel (cached by tile set in the renderer).
    pub fn layer_png(&self, project: &str, scene: &str, node: &str, cel: u32) -> Result<Arc<Vec<u8>>> {
        let (p, doc) = self.view_target(project, scene)?;
        let id = kaer_core::resolve::resolve(&doc, node).map_err(|e| e.at("node"))?;
        let n = doc.node(&id).ok_or_else(|| KaerError::not_found(format!("no node \"{node}\"")).at("node"))?;
        self.renderer().layer_png(n, cel, &*p.assets)
    }
}
