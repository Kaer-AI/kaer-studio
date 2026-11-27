//! High-level edits: the JSON ops agents send to the `edit` tool. Each batch is
//! validated, compiled to primitive [`Op`]s and applied atomically.
//! See docs/TOOLS.md (`edit`) for the agent-facing reference.

use crate::error::Result;
use crate::model::{Ease, Node, NodeId, Scene, Track};
use crate::ops::Op;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

mod bake;
mod build;
mod compile;
mod keys;
mod parse;

pub use parse::{parse_edit, parse_edits, OP_NAMES};

/// Z-order step for `move` (`"to": "front"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZOrder {
    /// Top of its siblings.
    Front,
    /// Bottom of its siblings.
    Back,
    /// One step up.
    Forward,
    /// One step down.
    Backward,
}

/// Edge or centre line for `align` (left/center/right move x; top/middle/bottom move y).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignTo {
    /// Left edges.
    Left,
    /// Vertical centre lines.
    Center,
    /// Right edges.
    Right,
    /// Top edges.
    Top,
    /// Horizontal centre lines.
    Middle,
    /// Bottom edges.
    Bottom,
}

/// A keyframe as agents send it (ease optional).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyInput {
    /// 0-based frame.
    pub frame: u32,
    /// Value, validated against the prop.
    pub value: Value,
    /// Curve from this key to the next (default linear).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

/// One op of an `edit` batch, exactly as agents send it (see docs/TOOLS.md `edit`).
/// Use [`parse_edits`] to read agent JSON with located errors and did-you-mean hints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditOp {
    /// Create a node (or a whole subtree: `node.children` may hold nested node objects).
    /// Placement: `parent` (target of a group; default top level), then `index`
    /// (0 = bottom, -1 = top, default top) or `above`/`below` a sibling target.
    Create {
        node: Value,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        index: Option<i64>,
        #[serde(default)]
        above: Option<String>,
        #[serde(default)]
        below: Option<String>,
    },
    /// Set props on one or more nodes.
    Update {
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        targets: Vec<String>,
        set: Map<String, Value>,
    },
    /// Remove nodes (with their subtrees and every track that targets them).
    Delete {
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        targets: Vec<String>,
    },
    /// Reparent and/or reorder. Give `parent` (and optionally `index`), or `above`/`below`, or `to`.
    Move {
        target: String,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        index: Option<i64>,
        #[serde(default)]
        above: Option<String>,
        #[serde(default)]
        below: Option<String>,
        #[serde(default)]
        to: Option<ZOrder>,
    },
    /// Wrap siblings in a new group (placed where the topmost one was). Pivot = content centre.
    Group {
        targets: Vec<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        id: Option<String>,
    },
    /// Replace a group by its children (their transforms are baked so nothing moves).
    Ungroup { target: String },
    /// Deep-copy a node (fresh ids), optionally offset and/or into another parent.
    Duplicate {
        target: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
        #[serde(default)]
        parent: Option<String>,
    },
    /// Set one key. `value` defaults to the prop's current static value.
    /// `target` may be "camera" (props x, y, zoom, rotate).
    Key {
        target: String,
        prop: String,
        frame: u32,
        #[serde(default)]
        value: Option<Value>,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Set many keys on one prop; `replace: true` drops existing keys first.
    Keys {
        target: String,
        prop: String,
        keys: Vec<KeyInput>,
        #[serde(default)]
        replace: bool,
    },
    /// Remove keys: one frame of one prop, all keys of one prop, or every track of the target.
    Unkey {
        target: String,
        #[serde(default)]
        prop: Option<String>,
        #[serde(default)]
        frame: Option<u32>,
    },
    /// Retime one key.
    MoveKey { target: String, prop: String, from: u32, to: u32 },
    /// Set scene props (`name`, `width`, `height`, `fps`, `duration`, `background`,
    /// `camera.x`…, `shot.action`…). Nested objects `camera`/`shot` are merged.
    Scene { set: Map<String, Value> },
    /// Align nodes' bounds to the scene frame (default) or to the selection's bounds.
    Align {
        targets: Vec<String>,
        to: AlignTo,
        #[serde(default)]
        relative: Option<String>,
    },
}

/// What a batch did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EditOutcome {
    /// Primitive ops applied, in order.
    pub ops: Vec<Op>,
    /// Inverse ops in undo order.
    pub inverse: Vec<Op>,
    /// Root ids created by create/group/duplicate, in op order.
    pub created: Vec<NodeId>,
    /// Ids whose props, place or keys changed (deduped, in first-touch order).
    pub changed: Vec<NodeId>,
    /// Ids removed by delete/ungroup that existed before the batch (subtree roots only).
    pub deleted: Vec<NodeId>,
    /// Non-fatal notes for the agent ("fill defaulted to none because stroke was given").
    pub warnings: Vec<String>,
    /// Frame-space point where the change happened, used for agent cursors: the
    /// centre of the last created/changed node's bounds through the static camera
    /// with its top-level parallax ([`crate::geom::frame_bounds`]), rounded to 0.01 px.
    pub focus: Option<[f64; 2]>,
}

/// Validate, compile and apply a batch atomically. On error the scene is unchanged
/// and the error's `at` names the failing op (`ops[2].set.colour`).
///
/// Rules (see docs/SCENE.md, docs/TOOLS.md):
/// - Node JSON keys are checked against `props::NODE_PROPS` for the node type; unknown
///   keys fail with a did-you-mean hint. `type` is required and checked with `props::check_type`.
/// - Ids: a caller `id` must pass `ids::valid_id` and be unused; otherwise derive from
///   `name` (or the type) with `ids::slugify` + `ids::child_id` (a clash with a sibling
///   counts up, a clash elsewhere takes the parent's id as prefix). `name` defaults to the id.
/// - Fill default on create when `fill` is absent: shapes and text get `#000000`, except
///   paths/rects/ellipses that have a `stroke`, which get no fill (note it in `warnings`).
/// - Groups created with children get an explicit `pivot` at the centre of their content.
/// - `paint` nodes get one empty cel (`id` "c1") when `cels` is absent; `w`/`h` default to
///   the scene size.
/// - Targets resolve with `resolve::resolve`; parents with `resolve::resolve_parent`.
/// - Locked nodes can still be edited (locks only affect canvas clicks).
/// - `key`: prop must be animatable (`props::animatable`, or `props::camera_prop` for the
///   camera); value is validated with `props::check_value`; default value = current value.
/// - `delete` of a missing target is an error; deleting a node also drops its tracks.
pub fn apply_edits(scene: &mut Scene, edits: &[EditOp]) -> Result<EditOutcome> {
    compile::apply_edits(scene, edits)
}

/// Build nodes from agent JSON (one node object, possibly with nested `children`).
/// Returns the subtree root first, then descendants (parent/children wired, ids unique
/// against `scene` and each other), plus warnings. `parent` is the id the root will go under.
pub fn build_subtree(scene: &Scene, json: &Value, parent: Option<&str>) -> Result<(Vec<Node>, Vec<String>)> {
    let mut pool = build::IdPool::new(scene);
    build::build(scene, json, parent, &mut pool)
}

/// A deep copy from [`clone_subtree`]: nodes root-first, tracks retargeted to the new
/// ids, and the old→new id pairs in pre-order.
pub type ClonedSubtree = (Vec<Node>, Vec<Track>, Vec<(NodeId, NodeId)>);

/// Deep-copy the subtree at `root` from `src` with fresh ids that are unique in `dest`.
/// Returns (nodes root-first, tracks retargeted to the new ids, old→new id map).
///
/// `root` may be an id, a `/name/path` or a unique name. Each copy keeps its original id
/// when that is free in `dest`, else gets `stem-2`, `stem-3`… (`tree-1` → `tree-2`). The
/// root comes back with `parent: None` (set it when inserting). Every copy keeps its
/// source's name (only ids must be unique), so switch groups keep working.
pub fn clone_subtree(src: &Scene, root: &str, dest: &Scene) -> Result<ClonedSubtree> {
    let root = crate::resolve::resolve(src, root)?;
    let mut pool = build::IdPool::new(dest);
    build::clone_into(src, &root, &mut pool, None)
}
