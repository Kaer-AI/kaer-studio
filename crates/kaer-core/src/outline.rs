//! Compact text views of a scene for agents: cheap on tokens, rich in what matters
//! (ids, types, key props, bounds, animation). See docs/TOOLS.md (`read`).

use crate::model::{NodeId, Scene};
use std::collections::HashMap;

mod text;

/// A group with more children than this lists them as one summary line
/// (count, types, first … last id, the `read` that pages them).
pub const GROUP_MAX: usize = 40;

/// The text budget `read` gives an outline, in bytes (about 12 KB).
pub const DEFAULT_BUDGET: usize = 12 * 1024;

/// Keys listed per track with `keys` before "+N more".
pub const KEYS_MAX: usize = 60;

/// What [`outline`] prints.
#[derive(Clone, Debug, Default)]
pub struct OutlineOptions {
    /// Only this subtree (node id, /name/path or name; `"camera"` for the camera).
    pub root: Option<NodeId>,
    /// Several subtrees (read `targets`), printed in order after `root`; they
    /// share the budget. `"camera"` prints the camera.
    pub targets: Vec<NodeId>,
    /// Max depth below the root (None = all): 0 = the root (or the top-level
    /// nodes) alone.
    pub depth: Option<usize>,
    /// Include every prop (as JSON-ish `k=v` pairs) instead of the key ones.
    pub full: bool,
    /// List keyframes per track instead of a per-track summary.
    pub keys: bool,
    /// Text budget in bytes (None = no limit). Past it, groups print a summary
    /// line instead of their children and the top-level list (or the target's
    /// children) is cut with a "… N more" line; every cut names the `read`
    /// call that shows what it left out, and a last line counts what is missing.
    /// With a budget, groups of more than [`GROUP_MAX`] children are summarised.
    pub budget: Option<usize>,
    /// Paging of the listed children: the top-level nodes, or the children of
    /// the one root. Skip this many.
    pub offset: usize,
    /// ... and list at most this many (None: as many as fit; a target with more
    /// than [`GROUP_MAX`] children lists [`GROUP_MAX`]).
    pub limit: Option<usize>,
    /// Extra args the follow-up `read` calls repeat, as JSON members
    /// (`"frame":12,"keys":true`).
    pub call_args: String,
    /// Header is just `scene <id> rev <n>` (targeted reads).
    pub short_header: bool,
}

/// An outline and what it left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutlineView {
    /// The outline text (ends with a newline).
    pub text: String,
    /// Node ids shown, in outline order (parents first).
    pub shown: Vec<NodeId>,
    /// Nodes within `depth` that the budget, a big group or paging left out.
    pub omitted: usize,
}

/// Render the outline. `bounds` maps node id → `[x, y, w, h]` in frame pixels (from the
/// renderer); when present each line ends with `[x,y w×h]`.
///
/// Format (one node per line, indented two spaces per level, bottom → top):
/// ```text
/// scene shot-01 "Rooftop" shot 1920×1080 @24fps 72f (3.0s) rev 41 bg #ffffff cam 960,540 ×1
/// - bg (group) [0,0 1920×1080]
///   - sky (rect) w=1920 h=700 fill=linear-gradient [0,0 1920×700]
/// - hana (group) x=820 y=300 pivot=180,700 [780,280 360×760] anim: x(3) rotate(2)
///   - mouth (group) switch=open of closed|half|open
/// - rain (group) [0,0 1920×1080]
///   … 1,200 children: 1,200 path, 1,200 animated; streak-1 … streak-1200 — read {"scene":"shot-01","target":"rain","limit":40}
/// camera anim: x(2)
/// not shown: 1,200 of 1,206 nodes — each … line names the read that lists them
/// ```
/// Names are shown when they differ from the id: `mouth-2 "mouth"`; a bare id means
/// the name is the id (`full` prints every name, so `kai-2 "kai-2"` shows a copy
/// that took its new id as its name). Hidden nodes are
/// marked `hidden`, locked `locked`. Key props per type: rect w h r; ellipse rx ry;
/// path d (first 40 chars + length); text "text" size font; image asset w h; paint w h
/// cel n/N; plus fill/stroke/opacity/blend/rotate/scale when not default.
pub fn outline(scene: &Scene, opts: &OutlineOptions, bounds: Option<&HashMap<NodeId, [f64; 4]>>) -> String {
    text::view(scene, opts, bounds).text
}

/// [`outline`] plus the ids it shows and how many it left out.
pub fn outline_view(scene: &Scene, opts: &OutlineOptions, bounds: Option<&HashMap<NodeId, [f64; 4]>>) -> OutlineView {
    text::view(scene, opts, bounds)
}

/// `1,200`: a count with thousands separators.
pub fn count_text(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    // a separator goes where a multiple of three digits remains (written
    // without `is_multiple_of`, which needs Rust 1.87; the MSRV is 1.85)
    let head = digits.len() % 3;
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && i % 3 == head {
            out.push(',');
        }
        out.push(c);
    }
    out
}
