//! The tool catalog: the 17 tools agents (MCP, CLI, built-in assistant) and the
//! app UI call. Descriptions are written for AI agents; input schemas are plain
//! JSON Schema (draft 2020-12 compatible) kept deliberately simple so every MCP
//! client and LLM provider accepts them: an object root, no top-level
//! `oneOf`/`anyOf`/`allOf`, string enums (`action`, `kind`, `preset`, `op`) and
//! optional fields whose descriptions say which variant uses them.
//!
//! See docs/TOOLS.md for the reference this mirrors. [`validate`] is a small
//! structural validator (types, enums, required, unknown fields) that reports
//! errors with an `at` path such as `ops[3].op`.

use kaer_core::error::{KaerError, Result};
use kaer_core::props::suggest;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// Every tool name, in catalog order.
pub const TOOL_NAMES: [&str; 17] = [
    "guide", "project", "scene", "read", "edit", "draw", "paint", "animate", "render", "library", "export", "job", "history", "review", "skills",
    "ext", "film",
];

/// One tool: what agents see in `tools/list`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ToolDef {
    /// Stable tool name (`edit`).
    pub name: String,
    /// Human title (`Edit scene`).
    pub title: String,
    /// One paragraph for the agent: what it does, when to call it, key rules.
    pub description: String,
    /// JSON Schema of the arguments (root is always `{"type":"object"}`).
    pub input_schema: Value,
    /// Does not change documents (MCP `readOnlyHint`).
    pub read_only: bool,
    /// May delete or overwrite data (MCP `destructiveHint`).
    pub destructive: bool,
    /// Repeating the same call has no further effect (MCP `idempotentHint`).
    pub idempotent: bool,
    /// Talks to the outside world: internet, external servers (MCP `openWorldHint`).
    pub open_world: bool,
}

impl ToolDef {
    /// The MCP `Tool` object: `{name, title, description, inputSchema, annotations}`.
    pub fn mcp(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": self.input_schema,
            "annotations": {
                "title": self.title,
                "readOnlyHint": self.read_only,
                "destructiveHint": self.destructive,
                "idempotentHint": self.idempotent,
                "openWorldHint": self.open_world,
            }
        })
    }

    /// Structurally validate call arguments against this tool's schema
    /// (see [`validate`]). `null` is treated as `{}`.
    pub fn check(&self, args: &Value) -> Result<()> {
        if args.is_null() {
            return validate(&self.input_schema, &Value::Object(Map::new()));
        }
        validate(&self.input_schema, args)
    }
}

/// All 17 tools, in [`TOOL_NAMES`] order.
pub fn catalog() -> Vec<ToolDef> {
    cached().to_vec()
}

/// The tool named `name`, if any (exact match).
pub fn tool(name: &str) -> Option<ToolDef> {
    cached().iter().find(|t| t.name == name).cloned()
}

/// The closest tool name to a misspelled one (`"eidt"` → `"edit"`).
pub fn suggest_tool(name: &str) -> Option<&'static str> {
    suggest(name.trim(), &TOOL_NAMES)
}

/// [`tool`], or a `not_found` error with a did-you-mean hint listing the tools.
pub fn find_tool(name: &str) -> Result<ToolDef> {
    if let Some(t) = tool(name.trim()) {
        return Ok(t);
    }
    let hint = match suggest_tool(name) {
        Some(s) => format!("did you mean \"{s}\"? tools: {}", TOOL_NAMES.join(", ")),
        None => format!("tools: {}", TOOL_NAMES.join(", ")),
    };
    Err(KaerError::not_found(format!("unknown tool \"{name}\"")).with_hint(hint))
}

/// The whole catalog as MCP `tools/list` entries.
pub fn catalog_json() -> Value {
    Value::Array(cached().iter().map(ToolDef::mcp).collect())
}

fn cached() -> &'static [ToolDef] {
    static CATALOG: OnceLock<Vec<ToolDef>> = OnceLock::new();
    CATALOG.get_or_init(build)
}

// ─────────────────────────── schema helpers ───────────────────────────

fn typed(ty: &str, desc: &str) -> Value {
    json!({"type": ty, "description": desc})
}
fn st(desc: &str) -> Value {
    typed("string", desc)
}
fn int(desc: &str) -> Value {
    typed("integer", desc)
}
fn num(desc: &str) -> Value {
    typed("number", desc)
}
fn boolean(desc: &str) -> Value {
    typed("boolean", desc)
}
fn en(values: &[&str], desc: &str) -> Value {
    json!({"type": "string", "enum": values, "description": desc})
}
/// An `action` enum: the values say it all, so it carries no description.
fn actions(values: &[&str]) -> Value {
    json!({"type": "string", "enum": values})
}
/// Any JSON value (polymorphic fields; the description says which forms).
fn any(desc: &str) -> Value {
    json!({ "description": desc })
}
fn arr(items: Value, desc: &str) -> Value {
    json!({"type": "array", "items": items, "description": desc})
}
fn strs(desc: &str) -> Value {
    arr(json!({"type": "string"}), desc)
}
fn nums(desc: &str) -> Value {
    arr(json!({"type": "number"}), desc)
}
fn ints(desc: &str) -> Value {
    arr(json!({"type": "integer"}), desc)
}
/// `[[x, y, pressure?], …]`
fn point_list(desc: &str) -> Value {
    arr(json!({"type": "array", "items": {"type": "number"}}), desc)
}
/// Free-form object (node props, tool arguments).
fn open_obj(desc: &str) -> Value {
    json!({"type": "object", "description": desc, "additionalProperties": true})
}
fn obj(desc: Option<&str>, props: Vec<(&str, Value)>, required: &[&str], additional: bool) -> Value {
    let mut o = Map::new();
    o.insert("type".into(), json!("object"));
    if let Some(d) = desc {
        o.insert("description".into(), json!(d));
    }
    let mut p = Map::new();
    for (k, v) in props {
        p.insert(k.to_string(), v);
    }
    o.insert("properties".into(), Value::Object(p));
    if !required.is_empty() {
        o.insert("required".into(), json!(required));
    }
    o.insert("additionalProperties".into(), json!(additional));
    Value::Object(o)
}
fn root(props: Vec<(&str, Value)>, required: &[&str]) -> Value {
    obj(None, props, required, false)
}

fn project() -> Value {
    st("Project id (default: current)")
}
fn scene() -> Value {
    st("Scene id (default: current)")
}
fn expect_rev() -> Value {
    int("Fail with conflict unless the scene is at this rev (from read)")
}
fn message() -> Value {
    st("History note (default: generated)")
}
fn offset() -> Value {
    int("Paging: skip this many")
}

const EASES: &str = "linear (default), hold, ease, ease-in, ease-out, ease-in-out, back-in, back-out, back-in-out, elastic-out, bounce-out, cubic-bezier(x1,y1,x2,y2)";

struct Spec {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    schema: Value,
    read_only: bool,
    destructive: bool,
    idempotent: bool,
    open_world: bool,
}

fn build() -> Vec<ToolDef> {
    let specs = [
        guide_spec(),
        project_spec(),
        scene_spec(),
        read_spec(),
        edit_spec(),
        draw_spec(),
        paint_spec(),
        animate_spec(),
        render_spec(),
        library_spec(),
        export_spec(),
        job_spec(),
        history_spec(),
        review_spec(),
        skills_spec(),
        ext_spec(),
        film_spec(),
    ];
    specs
        .into_iter()
        .map(|s| ToolDef {
            name: s.name.into(),
            title: s.title.into(),
            description: s.description.into(),
            input_schema: s.schema,
            read_only: s.read_only,
            destructive: s.destructive,
            idempotent: s.idempotent,
            open_world: s.open_world,
        })
        .collect()
}

// ─────────────────────────── the tools ───────────────────────────

fn guide_spec() -> Spec {
    Spec {
        name: "guide",
        title: "Studio guide",
        description: "Docs on demand. Call it first in a new session (no topic = overview: workflow, conventions, tool map), then fetch only the topic you need: scene (node model, props, gradients, addressing), tools (every tool with examples), edit, paint, animation, camera, anime (shot production), painting, export, skills, ext, tips.",
        schema: root(
            vec![(
                "topic",
                en(
                    &["overview", "scene", "tools", "edit", "paint", "animation", "camera", "anime", "painting", "export", "skills", "ext", "tips"],
                    "Topic (default overview)",
                ),
            )],
            &[],
        ),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    }
}

fn project_spec() -> Spec {
    Spec {
        name: "project",
        title: "Projects",
        description: "Projects hold scenes (stills, shots), a library, palettes and the film. create also opens it; open {id} makes it current; info (read it first): settings, brief, scenes, palettes, film; update settings or brief; delete (person only) trashes it; trash lists; restore {id}. Other tools use the current project unless given project.",
        schema: root(
            vec![
                ("action", actions(&["list", "create", "open", "info", "update", "delete", "trash", "restore"])),
                ("id", st("Project id (default: current); restore: trash entry")),
                ("project", st("Same as id")),
                ("scene", st("open: scene to open (default: first)")),
                ("name", st("Project name")),
                (
                    "template",
                    en(
                        &["blank", "painting", "anime", "storyboard"],
                        "create: blank (1 still), painting (still + paint layer), anime (sheet + 3 shots), storyboard (6 shots)",
                    ),
                ),
                ("width", int("Frame width px (default 1920)")),
                ("height", int("Frame height px (default 1080)")),
                ("fps", int("Frames per second (default 24)")),
                ("brief", st("Logline, synopsis, style notes")),
                ("background", st("Default scene background")),
                ("offset", offset()),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }
}

fn scene_spec() -> Spec {
    Spec {
        name: "scene",
        title: "Scenes",
        description: "Scenes are stills (one image) or shots (timed; the film plays shots in storyboard order). list (storyboard order); create opens it (size/fps from the project; shot = storyboard notes; after/index place it); open {id} makes it current; update {id, set} sets props by path, undoable (name, duration, shot… work as fields too); duplicate; delete/restore; reorder {order}. Durations are frames (72 = 3 s at 24 fps).",
        schema: root(
            vec![
                ("action", actions(&["list", "create", "open", "update", "duplicate", "delete", "restore", "reorder"])),
                ("project", project()),
                ("id", st("Scene id (default: current)")),
                ("scene", st("Same as id")),
                ("name", st("Scene name")),
                ("kind", en(&["still", "shot"], "create: still (default) or shot (default with duration/shot)")),
                ("duration", int("Length in frames (default 3 s; makes a still a shot)")),
                ("width", int("Frame width px (default: project's)")),
                ("height", int("Frame height px (default: project's)")),
                ("fps", int("Frames per second (default: project's)")),
                ("background", st("Colour or \"none\"")),
                (
                    "shot",
                    obj(
                        Some("Storyboard notes"),
                        vec![
                            ("number", st("Display number, e.g. 3A")),
                            ("action", st("What happens on screen")),
                            ("dialogue", st("NAME: line, one per line (subtitles)")),
                            ("camera", st("Camera direction")),
                            ("notes", st("Notes")),
                            ("status", en(&["todo", "wip", "review", "done"], "Production status")),
                        ],
                        &[],
                        false,
                    ),
                ),
                ("after", st("create: insert after this scene (default: end)")),
                ("index", int("create: storyboard position, 0 = first")),
                (
                    "set",
                    open_obj(r##"update: props by path, e.g. {"duration":96,"shot.status":"review"}"##),
                ),
                ("order", strs("reorder: ids in the new order")),
                ("offset", offset()),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }
}

fn read_spec() -> Spec {
    Spec {
        name: "read",
        title: "Read scene",
        description: "Scene outline: a header (size, rev, background, camera; id + rev only with target(s)), then a line per node: id, \"name\" if not the id, type, key props, frame bounds [x,y w×h], animation. ≤ ~12 KB: big groups and cut lists end in a … line naming the read that pages them. Read before editing for ids and the rev (expect_rev). Data: nodes shown [{id, type, name, parent, bounds}]; full adds JSON.",
        schema: root(
            vec![
                ("project", project()),
                ("scene", scene()),
                ("target", st("Only this subtree (id, /path or name; \"camera\")")),
                ("targets", strs("Only these subtrees")),
                ("depth", int("Levels: 1 = top level (or target + children)")),
                ("offset", offset()),
                ("limit", int("List at most this many")),
                ("frame", int("Evaluate at this frame (default 0)")),
                ("full", boolean("Every prop (default false)")),
                ("keys", boolean("Every keyframe (default false)")),
            ],
            &[],
        ),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    }
}

fn edit_spec() -> Spec {
    let key_item = obj(
        None,
        vec![
            ("frame", int("Frame (0-based)")),
            ("value", any("Value (number, colour, [x,y], path data, child name…)")),
            ("ease", st("Curve to the next key (default linear)")),
        ],
        &["frame", "value"],
        false,
    );
    let op = obj(
        None,
        vec![
            (
                "op",
                en(
                    &["create", "update", "delete", "move", "group", "ungroup", "duplicate", "key", "keys", "unkey", "move_key", "scene", "align"],
                    "Operation",
                ),
            ),
            (
                "node",
                open_obj("create: node JSON {type, id?, name?, …props}; type group|rect|ellipse|path|text|image|paint; groups nest children: [nodes]"),
            ),
            ("parent", st("Parent group (default: top level)")),
            ("index", int("Position among siblings, 0 = bottom, -1 = top (default)")),
            ("above", st("Just above this sibling")),
            ("below", st("Just below this sibling")),
            ("target", st("Node id, /name/path or name; \"camera\" for camera keys")),
            ("targets", strs("Several targets")),
            (
                "set",
                open_obj(r##"update: props ({"fill":"#f00","stroke.width":3}); scene: scene props ({"duration":96})"##),
            ),
            ("to", any("move: front|back|forward|backward; align: left|center|right|top|middle|bottom; move_key: new frame")),
            ("name", st("group/duplicate: new node name")),
            ("id", st("group/duplicate: new node id")),
            ("dx", num("duplicate: x offset px")),
            ("dy", num("duplicate: y offset px")),
            ("prop", st("Prop, e.g. x, y, rotate, scale, opacity, fill, d, switch, cel")),
            ("frame", int("Frame (0-based)")),
            ("value", any("key: value (default: current)")),
            ("ease", st(&format!("key: curve from this key to the next: {EASES}"))),
            ("keys", arr(key_item, "keys: [{frame, value, ease?}]")),
            ("replace", boolean("keys: drop existing keys first")),
            ("from", int("move_key: frame of the key to move")),
            ("relative", st("align: to this target's bounds, not the frame")),
        ],
        &["op"],
        false,
    );
    Spec {
        name: "edit",
        title: "Edit scene",
        description: "Change a scene with a batch of ops: create (node JSON, nested children ok), update (set props on target(s)), delete, move, group, ungroup, duplicate, key/keys/unkey/move_key (keyframes; target \"camera\": x, y, zoom, rotate), scene (scene props: duration, \"shot.dialogue\"…), align. One call = one undo step; atomic: an error changes nothing and names the op (ops[3].set.colour) with a hint. px, +y down, degrees clockwise, frames 0-based. Pass expect_rev from your last read; prefer one big batch. See guide edit.",
        schema: root(
            vec![
                ("project", project()),
                ("scene", scene()),
                ("expect_rev", expect_rev()),
                ("message", message()),
                ("ops", arr(op, "Operations, applied in order")),
            ],
            &["ops"],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }
}

fn draw_spec() -> Spec {
    let ink = obj(
        Some("Ink stroke; path props (name, id, opacity…) pass through"),
        vec![
            ("points", point_list("[[x, y, pressure 0–1?], …] scene px")),
            ("size", num("Diameter px (8)")),
            ("color", st("Default #000000")),
            ("thinning", num("0–1 pressure narrowing (0.6)")),
            ("smoothing", num("0–1 outline softening (0.5)")),
            ("streamline", num("0–1 point smoothing (0.5)")),
            ("taper", num("0–1 share of the length tapered (both ends)")),
            ("taper_start", num("Start taper px")),
            ("taper_end", num("End taper px")),
            ("opacity", num("0–1")),
        ],
        &["points"],
        true,
    );
    let shape = obj(
        Some("Shape; node props (stroke, rotate, name, id…) pass through"),
        vec![
            (
                "kind",
                en(&["star", "polygon", "burst", "speed_lines", "bubble", "arrow", "ring", "sparkle", "heart", "sunburst"], "Shape kind"),
            ),
            ("x", num("Centre x (bubble: body left)")),
            ("y", num("Centre y (bubble: body top)")),
            ("points", int("star: points (5); sparkle (4)")),
            ("r1", num("star/sparkle: tip radius; burst/speed_lines/sunburst: inner; ring: outer")),
            ("r2", num("star/sparkle: inner radius; burst/speed_lines/sunburst: outer; ring: inner")),
            ("r", num("polygon: radius; bubble: corner radius")),
            ("sides", int("polygon: sides (6)")),
            ("rotation", num("Degrees clockwise, baked in")),
            ("rays", int("burst: spikes; sunburst: wedges (16)")),
            ("count", int("speed_lines: lines (48)")),
            ("fill", st("Every kind; alias color (arrow/speed_lines: stroke)")),
            ("width", num("speed_lines: max line width; arrow: shaft (6); alias stroke_width")),
            ("jitter", num("burst/speed_lines/shout: 0–1 irregularity")),
            ("seed", int("Jitter seed (1)")),
            ("w", num("bubble/heart: width")),
            ("h", num("bubble/heart: height")),
            ("style", en(&["speech", "oval", "shout", "thought"], "bubble body (speech)")),
            ("tail", nums("bubble: [x, y] tail tip")),
            ("tail_width", num("bubble: tail base px")),
            ("text", st("bubble: centred text (\\n = new line)")),
            ("size", num("bubble: font px (fits)")),
            ("font", st("bubble: font family")),
            ("weight", int("bubble: font weight")),
            ("text_color", st("bubble: text colour (#111111)")),
            ("from", nums("arrow: [x, y] start")),
            ("to", nums("arrow: [x, y] tip")),
            ("head", num("arrow: head length (4 × width)")),
            ("head_width", num("arrow: head width (3 × width)")),
            ("bend", num("arrow: sideways curve px")),
            ("double", boolean("arrow: heads at both ends")),
        ],
        &["kind"],
        true,
    );
    Spec {
        name: "draw",
        title: "Draw vector art",
        description: "Vector art as editable nodes in one new group (name; parent, index, above/below) or an existing group (group; a new name creates it). svg: any SVG → groups, paths, text, gradients (embedded images become assets); x, y, scale place it. ink: pressure strokes → variable-width filled paths. shapes: star, burst, speech bubble, arrow…; x,y = centre. Scene px, +y down. One call = one undo step; returns ids and bounds.",
        schema: root(
            vec![
                ("project", project()),
                ("scene", scene()),
                ("expect_rev", expect_rev()),
                ("message", message()),
                ("parent", st("Group for the new group (default top level)")),
                ("name", st("New group name (default: svg id, ink, shapes or drawing)")),
                ("group", st("Group to draw into (new name: created)")),
                ("index", int("Among siblings: 0 bottom, -1 top (default)")),
                ("above", st("Just above this sibling")),
                ("below", st("Just below this sibling")),
                ("x", num("svg: x of its (0,0)")),
                ("y", num("svg: y of its (0,0)")),
                ("scale", num("svg: scale (1)")),
                ("svg", st("SVG markup")),
                ("text_as_paths", boolean("svg: outline text (needs fonts)")),
                ("ink", arr(ink, "Ink strokes")),
                ("merge", boolean("ink: same-colour strokes share one path")),
                ("shapes", arr(shape, "Generated shapes")),
            ],
            &[],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }
}

fn paint_spec() -> Spec {
    let stroke = obj(
        None,
        vec![
            (
                "brush",
                en(
                    &["round", "pencil", "ink", "marker", "airbrush", "watercolor", "chalk", "eraser", "blur"],
                    "round (default; soft/hard via hardness), pencil (grainy), ink (pressure → size), marker (flat), airbrush (soft), watercolor (wet edges), chalk (textured), eraser, blur (softens)",
                ),
            ),
            ("points", point_list("[[x, y, pressure 0–1?], …] scene px")),
            ("color", st("Default #000000")),
            ("size", num("Diameter px (default per brush: round 24, pencil 4, ink 6…)")),
            ("opacity", num("0–1 whole stroke")),
            ("flow", num("0–1 per dab")),
            ("hardness", num("0 soft … 1 hard")),
            ("spacing", num("Dab spacing × size")),
            ("smoothing", num("0–1; 0 = straight lines")),
        ],
        &["points"],
        false,
    );
    let fill = obj(
        None,
        vec![
            ("x", num("Seed x, scene px")),
            ("y", num("Seed y, scene px")),
            ("color", st("Default #000000")),
            ("tolerance", num("0–1 colour distance (0.15)")),
            ("expand", num("Grow px to tuck under lines (0; merged 2)")),
            ("sample", en(&["layer", "merged"], "layer (default) or merged: bounded by line art on other layers")),
        ],
        &["x", "y"],
        false,
    );
    let gradient = obj(
        Some("Gradient over the layer or rect"),
        vec![
            ("type", en(&["linear", "radial"], "Default linear")),
            ("stops", arr(any("[offset 0–1, colour]"), "[[0, \"#ffd9a8\"], [1, \"#6b5ca5\"]]")),
            ("x1", num("0–1 of the layer/rect")),
            ("y1", num("0–1")),
            ("x2", num("0–1")),
            ("y2", num("0–1 (default top → bottom)")),
            ("cx", num("radial centre, 0–1")),
            ("cy", num("radial centre, 0–1")),
            ("r", num("radial radius, 0–1")),
            ("fx", num("radial focus")),
            ("fy", num("radial focus")),
            ("units", en(&["box", "user"], "box (0–1, default) or user (layer px)")),
            ("spread", en(&["pad", "reflect", "repeat"], "Default pad")),
            ("rect", nums("[x, y, w, h] scene px")),
        ],
        &["stops"],
        false,
    );
    Spec {
        name: "paint",
        title: "Paint raster",
        description: "Raster painting on a paint layer (a new layer name or new_layer creates one at scene size, on top, under parent or above/below a node). strokes: brush, size, opacity, flow, hardness, spacing, smoothing, color; points [x, y] or [x, y, pressure]. fills: flood fill; sample merged = regions bounded by line art on other layers (flats under the ink). gradient over the layer or a rect; clear erases. Runs clear, gradient, fills, polygons, strokes, or order ([\"strokes\", \"fills\"] fills the outline). Scene px. One call = one undo step: batch strokes. See guide painting.",
        schema: root(
            vec![
                ("project", project()),
                ("scene", scene()),
                ("expect_rev", expect_rev()),
                ("message", message()),
                ("layer", st("Paint layer id or name (default topmost; new name creates)")),
                ("new_layer", boolean("Make a new layer (paint, paint-2…)")),
                ("parent", st("New layer: group to put it in")),
                ("above", st("New layer: just above this node")),
                ("below", st("New layer: just below this node")),
                ("cel", int("Cel index (default: shown at frame; count adds one)")),
                ("frame", int("Frame for the shown cel and layer position (0)")),
                ("key", boolean("Also key cel at frame (shown from there)")),
                ("strokes", arr(stroke, "Brush strokes, in order")),
                ("fills", arr(fill, "Flood fills")),
                ("polygons", arr(any("{points [[x, y], …], color, opacity, feather px}"), "Filled shapes")),
                ("gradient", gradient),
                ("clear", any("true clears the layer; [x, y, w, h] a rect")),
                ("order", strs("Run order: kinds or items (strokes[0], fills[1-3]), each once")),
            ],
            &[],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }
}

fn animate_spec() -> Spec {
    let item = obj(
        None,
        vec![
            (
                "preset",
                en(
                    &["move", "fade_in", "fade_out", "pop", "bob", "shake", "blink", "lipsync", "pan", "zoom", "cycle", "spin", "typewriter", "tether"],
                    "Preset",
                ),
            ),
            ("target", st("Node id, /path or name (shake: or camera, default; pan/zoom: camera; tether: a path)")),
            ("start", int("First frame (0; fade_out: end − 0.5 s)")),
            ("end", int("Last frame (clamped; per preset)")),
            ("ease", st("linear, hold, ease-in-out, back-out… (per preset)")),
            ("from", any("move/pan: [x, y]; zoom/fade: number (default current); tether: node, {node, at} or [x, y]")),
            ("to", any("move/pan: [x, y]; zoom: number; fade_in: opacity; pop: scale; tether: as from")),
            ("amplitude", num("bob px (6); shake px (10)")),
            ("period", int("bob: frames per cycle (1 s)")),
            ("prop", st("cycle (switch; paint: cel) or bob (y) prop")),
            ("values", arr(any("A value"), "cycle: values to step through")),
            ("every", int("frames: cycle per value (2), blink between (3 s), shake per jolt (2)")),
            ("hold", int("blink: frames closed (3)")),
            ("open", st("blink: open child (open)")),
            ("closed", st("blink: closed child (closed)")),
            ("half", st("blink: optional half-closed child")),
            ("text", st("lipsync: spoken line; typewriter: text (default the node's)")),
            ("shapes", strs("lipsync: mouth children [closed, half, open, round?]")),
            ("turns", num("spin: turns, negative = counter-clockwise (1)")),
            ("axis", en(&["both", "x", "y"], "shake axes (both)")),
            ("seed", int("shake/blink jitter seed")),
            ("sag", num("tether: droop px (0)")),
            ("step", int("tether: frames per key (1)")),
        ],
        &["preset"],
        false,
    );
    Spec {
        name: "animate",
        title: "Animate with presets",
        description: "Presets compiled to ordinary keys; one call = one undo step. move (x/y), fade_in/fade_out (opacity), pop (scale, overshoot), bob, shake (node or camera), blink/lipsync (switch groups), pan/zoom (camera), cycle (switch children, paint cels; on twos), spin, typewriter, tether (bakes a path's d between moving ends). Frames 0-based, clamped to the shot (warned); keys replace a prop's keys in [start, end]. Shots only. See guide animation.",
        schema: root(
            vec![
                ("project", project()),
                ("scene", scene()),
                ("expect_rev", expect_rev()),
                ("message", message()),
                ("items", arr(item, "Presets, applied in order")),
            ],
            &["items"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }
}

fn render_spec() -> Spec {
    Spec {
        name: "render",
        title: "Render to look",
        description: "Returns an image to look at. frame (default 0); frames: a labelled contact sheet; region [x, y, w, h] zooms into frame px; target(s) frame nodes with padding. size: longest edge (default 768, max 4096). grid: labelled coordinates; onion: previous/next keyed frames in red/green. sample [[x, y], …]: #rrggbb + alpha there (image:false: no image). film:true: film frames (frames, or at: seconds) as exported, labelled shot + frame. save: also write to renders/.",
        schema: root(
            vec![
                ("project", project()),
                ("scene", scene()),
                ("frame", int("Frame (default 0)")),
                ("frames", ints("Sheet of these frames")),
                ("region", nums("[x, y, w, h] frame px")),
                ("columns", int("Sheet columns")),
                ("target", st("Frame this node")),
                ("targets", strs("Frame these nodes")),
                ("padding", num("Margin px (16)")),
                ("size", int("Longest edge px")),
                ("format", en(&["png", "jpeg"], "Default png")),
                ("grid", any("true or step px")),
                ("onion", boolean("Ghost keyed frames")),
                ("save", boolean("Also write to renders/")),
                ("camera", boolean("false: no camera")),
                ("background", boolean("false: transparent")),
                ("sample", point_list("[[x, y], …] frame px")),
                ("image", boolean("false: samples only")),
                ("film", boolean("Show the film")),
                ("at", nums("film: seconds")),
            ],
            &[],
        ),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    }
}

fn library_spec() -> Spec {
    Spec {
        name: "library",
        title: "Library",
        description: "Reusable material. list {kind}; import (path, url or base64 data + mime) → asset hash; place_asset {asset, x, y, w} adds an image; save {target(s), name, tags, notes} stores nodes + animation as a piece; place {item, x, y, scale, anchor} copies it in (ids kept unless taken); delete {item}; palette {name, colors}; palette_delete {name}.",
        schema: root(
            vec![
                ("action", actions(&["list", "import", "place_asset", "save", "place", "delete", "palette", "palette_delete"])),
                ("project", project()),
                ("kind", en(&["items", "assets", "palettes"], "list: one section (default all)")),
                ("path", st("import: absolute file path")),
                ("url", st("import: http(s) URL")),
                ("data", st("import: base64 bytes (give mime)")),
                ("mime", st("import: MIME of data, e.g. image/png")),
                ("name", st("import/save/palette(_delete): name")),
                ("asset", st("place_asset: asset hash")),
                ("scene", st("place(_asset): scene (default current)")),
                ("x", num("place(_asset): x px")),
                ("y", num("place(_asset): y px")),
                ("anchor", en(&["origin", "bbox", "center"], "place(_asset): x, y set origin (default: root x, y, a rig's feet), bbox top-left or center")),
                ("w", num("place_asset: width px (keeps aspect)")),
                ("h", num("place_asset: height px")),
                ("scale", num("place(_asset): scale factor")),
                ("parent", st("place(_asset): parent group")),
                ("target", st("save: one node (or targets)")),
                ("targets", strs("save: nodes saved as one piece")),
                ("tags", strs("save: tags (character, prop…)")),
                ("notes", st("save: notes (how the rig works)")),
                ("item", st("place/delete: item; save: id to replace")),
                ("colors", arr(any("\"#hex\" or {name, color}"), "palette: colours")),
                ("expect_rev", int("place(_asset): fail unless the scene is at this rev")),
                ("message", st("place(_asset): history note")),
                ("offset", offset()),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: true,
    }
}

fn export_spec() -> Spec {
    Spec {
        name: "export",
        title: "Export files",
        description: "Write files: kind image (png/jpeg/webp), svg, gif, apng, video (mp4/webm, needs ffmpeg), film (shots + audio + subtitles; gif without ffmpeg), frames (PNG folder), sprite_sheet. Returns a job; wait (seconds) blocks and returns the path (else poll job). Output: <project>/exports/ unless out. size: longest edge px, or scale (2 = 2x).",
        schema: root(
            vec![
                (
                    "kind",
                    en(
                        &["image", "svg", "gif", "apng", "video", "film", "frames", "sprite_sheet"],
                        "What to export (default: image for a still, video for a shot)",
                    ),
                ),
                ("project", project()),
                ("scene", scene()),
                ("format", en(&["png", "jpeg", "webp", "gif", "mp4", "webm"], "image: png|jpeg|webp; video/film: mp4|webm")),
                ("size", int("Longest edge px (default: scene's)")),
                ("scale", num("Size factor (2 = 2x)")),
                ("fps", int("gif/apng/video: fps (default: scene's)")),
                ("loop", boolean("gif/apng: loop forever (default true)")),
                ("range", ints("[first, last] frames (default: all)")),
                ("frame", int("image/svg: frame to export (default 0)")),
                ("columns", int("sprite_sheet: frames per row (default 8)")),
                ("wait", any("Seconds to block (true = 600, max 3600)")),
                ("out", st("Absolute output path (default <project>/exports/)")),
                ("background", boolean("false: transparent (png/webp/apng/gif/frames/sheet)")),
            ],
            &[],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }
}

fn job_spec() -> Spec {
    Spec {
        name: "job",
        title: "Export jobs",
        description: "Background jobs (exports): list; get {id} returns status, progress and the result path when done; wait {id, timeout} blocks until it finishes; cancel {id}.",
        schema: root(
            vec![
                ("action", actions(&["list", "get", "wait", "cancel"])),
                ("id", st("get/wait/cancel: job id")),
                ("timeout", num("wait: max seconds (default 60)")),
                ("offset", offset()),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    }
}

fn history_spec() -> Spec {
    Spec {
        name: "history",
        title: "History",
        description: "undo reverts your newest not-yet-undone change in the scene (repeat to step back; redo reverts undos) or any change by id; redo reverts your newest undo. Both refuse (conflict) to overwrite later changes to the same tiles, props or nodes unless force: true. list changes (project, or scene); checkpoint {name} snapshots the project (or scene) before risky rework; checkpoints; restore {checkpoint}. Undo and restore can be undone too.",
        schema: root(
            vec![
                ("action", actions(&["list", "undo", "redo", "checkpoint", "checkpoints", "restore"])),
                ("project", project()),
                ("scene", scene()),
                ("limit", int("list/checkpoints: max entries (default 20)")),
                ("author", st("list: only this author (\"me\" = you)")),
                ("before", int("list/checkpoints: older than this id")),
                ("id", int("undo: change id (default: your last)")),
                ("force", boolean("undo/redo: even over later changes")),
                ("name", st("checkpoint: name")),
                ("checkpoint", int("restore: checkpoint id")),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }
}

fn review_spec() -> Spec {
    Spec {
        name: "review",
        title: "Ask for review",
        description: "Ask the person to look. request {scene, frame, message} shows them a card with a render; wait blocks until they approve or ask for changes and returns the decision and note. list; get {id, wait}; comments: notes pinned on scenes (unread: true for new). Use at milestones (character design, storyboard, animatic, final), not every step.",
        schema: root(
            vec![
                ("action", actions(&["request", "list", "get", "comments"])),
                ("project", project()),
                ("scene", scene()),
                ("frame", int("request: frame to show (default 0)")),
                ("message", st("request: what you want them to judge")),
                ("wait", any("request/get: true (600 s) or seconds to block, max 1800")),
                ("timeout", num("request/get: alias of wait")),
                ("id", st("get: review id")),
                ("status", en(&["pending", "approved", "changes"], "list: only this status")),
                ("unread", boolean("comments: only notes you have not seen")),
                ("resolved", boolean("comments: include resolved notes")),
                ("offset", offset()),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }
}

fn skills_spec() -> Spec {
    Spec {
        name: "skills",
        title: "Craft skills",
        description: "Craft knowledge as skills (folders with a SKILL.md). Built-ins: the studio, painting, line art and colour, character design, storyboarding, animation timing, backgrounds, colour scripts, effects, anime production; people add their own. list; read {name} before that kind of work; file {name, path} reads a reference file; create {name, description, body, scope} saves a reusable technique as a skill.",
        schema: root(
            vec![
                ("action", actions(&["list", "read", "file", "create"])),
                ("project", project()),
                ("name", st("read/file/create: skill name")),
                ("path", st("file: path inside the skill, e.g. references/checklist.md")),
                ("description", st("create: one line saying when to use it")),
                ("body", st("create: SKILL.md markdown body")),
                ("scope", en(&["user", "project"], "create: user (every project, default) or project (this project only)")),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }
}

fn ext_spec() -> Spec {
    Spec {
        name: "ext",
        title: "External tools",
        description: "Use tools from external MCP servers the person connected in the app. servers lists them; tools {server}; describe {server, tool} returns a tool's input schema; call {server, tool, args} runs it; images in results become assets (hashes returned) and, with place {scene, x, y, w}, image nodes in a scene. External tools may be slow, cost money or need the person's approval.",
        schema: root(
            vec![
                ("action", actions(&["servers", "tools", "describe", "call"])),
                ("server", st("tools/describe/call: server id or name")),
                ("tool", st("describe/call: tool name")),
                ("args", open_obj("call: arguments for the external tool")),
                ("project", project()),
                ("offset", offset()),
                (
                    "place",
                    obj(
                        Some("call: place returned images into a scene"),
                        vec![
                            ("scene", st("Scene id (default: current)")),
                            ("x", num("x px (default: centred)")),
                            ("y", num("y px (default: centred)")),
                            ("w", num("Width px (height keeps the aspect)")),
                            ("h", num("Height px (width keeps the aspect)")),
                        ],
                        &[],
                        false,
                    ),
                ),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: true,
    }
}

fn film_spec() -> Spec {
    Spec {
        name: "film",
        title: "Film",
        description: "Film = shots in storyboard order + audio + subtitles; frames are film frames. get: shots, audio, subtitle cues; audio_add {path|asset, start, gain_db, name, lane}; audio_update {id, …}; audio_remove {id}; subtitles {enabled (burn in), dialogue (cues from shot dialogue), cues [{start, end, text}]}; audio_levels {scene?, from?, to?}: loudness per frame for lip-sync and beats. Exports write .srt/.vtt; reorder with scene reorder.",
        schema: root(
            vec![
                ("action", actions(&["get", "audio_add", "audio_update", "audio_remove", "subtitles", "audio_levels"])),
                ("project", project()),
                ("path", st("audio_add: absolute audio file path")),
                ("asset", st("audio_add: or an imported audio asset hash")),
                ("name", st("audio_add/update: clip name")),
                ("id", st("audio_update/remove: clip id")),
                ("start", int("audio_add/update: start film frame")),
                ("gain_db", num("audio_add/update: gain dB (default 0)")),
                ("offset_ms", int("audio_add/update: skip this much of the source")),
                ("duration_ms", int("audio_add/update: play at most this long (0 = all)")),
                ("lane", int("audio_add/update: track lane 0–15 (display)")),
                ("scene", st("audio_levels: a shot (shot frames)")),
                ("from", int("audio_levels: first frame")),
                ("to", int("audio_levels: end frame (excl.)")),
                ("enabled", boolean("subtitles: burn subtitles into the film")),
                ("dialogue", boolean("subtitles: make cues from shot dialogue (default true)")),
                ("cues", arr(json!({"type": "object", "properties": {"start": {"type": "integer"}, "end": {"type": "integer"}, "text": {"type": "string"}}, "required": ["start", "end", "text"], "additionalProperties": false}), "subtitles: explicit cues (replace earlier ones)")),
            ],
            &["action"],
        ),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }
}

// ─────────────────────────── validation ───────────────────────────

/// Validate `value` against a (simple) JSON Schema: `type` (string, number,
/// integer, boolean, array, object, null), `enum`, `properties`, `required`,
/// `additionalProperties` (bool or schema) and `items`. Other keywords are
/// ignored. Errors are `invalid_argument` with `at` set to the failing path
/// (`ops[2].op`, `items[0].start`) and a did-you-mean hint for unknown fields
/// and enum values.
pub fn validate(schema: &Value, value: &Value) -> Result<()> {
    check(schema, value, "")
}

fn join(at: &str, key: &str) -> String {
    if at.is_empty() {
        key.to_string()
    } else {
        format!("{at}.{key}")
    }
}

fn located(e: KaerError, at: &str) -> KaerError {
    if at.is_empty() {
        e
    } else {
        e.at(at)
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 48 {
        let cut: String = s.chars().take(48).collect();
        format!("{cut}…")
    } else {
        s
    }
}

fn type_ok(ty: &str, v: &Value) -> bool {
    match ty {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.is_finite() && f.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn type_words(ty: &str) -> &str {
    match ty {
        "string" => "a string",
        "number" => "a number",
        "integer" => "a whole number",
        "boolean" => "true or false",
        "array" => "an array",
        "object" => "an object",
        "null" => "null",
        other => other,
    }
}

fn check(schema: &Value, v: &Value, at: &str) -> Result<()> {
    let Some(sch) = schema.as_object() else {
        return Ok(());
    };
    if let Some(ty) = sch.get("type").and_then(Value::as_str) {
        if !type_ok(ty, v) {
            let what = if at.is_empty() { "arguments".to_string() } else { format!("\"{at}\"") };
            return Err(located(KaerError::invalid(format!("{what} expects {}, got {}", type_words(ty), short(v))), at));
        }
    }
    if let Some(options) = sch.get("enum").and_then(Value::as_array) {
        if !options.contains(v) {
            let names: Vec<&str> = options.iter().filter_map(Value::as_str).collect();
            let got = v.as_str().map(str::to_string).unwrap_or_else(|| short(v));
            let hint = match suggest(&got, &names) {
                Some(s) => format!("did you mean \"{s}\"? valid: {}", names.join(", ")),
                None => format!("valid: {}", names.join(", ")),
            };
            return Err(located(KaerError::invalid(format!("unknown value \"{got}\"")).with_hint(hint), at));
        }
    }
    if let Some(o) = v.as_object() {
        let props = sch.get("properties").and_then(Value::as_object);
        if let Some(req) = sch.get("required").and_then(Value::as_array) {
            for r in req.iter().filter_map(Value::as_str) {
                if !o.contains_key(r) {
                    let fields: Vec<&str> = props.map(|p| p.keys().map(String::as_str).collect()).unwrap_or_default();
                    let mut e = KaerError::invalid(format!("missing required field \"{r}\""));
                    if !fields.is_empty() {
                        e = e.with_hint(format!("fields: {}", fields.join(", ")));
                    }
                    return Err(located(e, &join(at, r)));
                }
            }
        }
        let additional = sch.get("additionalProperties");
        for (k, val) in o {
            match props.and_then(|p| p.get(k)) {
                Some(ps) => check(ps, val, &join(at, k))?,
                None => match additional {
                    Some(Value::Bool(false)) => {
                        let fields: Vec<&str> = props.map(|p| p.keys().map(String::as_str).collect()).unwrap_or_default();
                        let hint = match suggest(k, &fields) {
                            Some(s) => format!("did you mean \"{s}\"? fields: {}", fields.join(", ")),
                            None => format!("fields: {}", fields.join(", ")),
                        };
                        return Err(located(KaerError::invalid(format!("unknown field \"{k}\"")).with_hint(hint), &join(at, k)));
                    }
                    Some(extra @ Value::Object(_)) => check(extra, val, &join(at, k))?,
                    _ => {}
                },
            }
        }
    }
    if let (Some(items), Some(a)) = (sch.get("items"), v.as_array()) {
        for (i, item) in a.iter().enumerate() {
            check(items, item, &format!("{at}[{i}]"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_catalog_order() {
        let names: Vec<String> = catalog().into_iter().map(|t| t.name).collect();
        assert_eq!(names, TOOL_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn did_you_mean() {
        assert_eq!(suggest_tool("eidt"), Some("edit"));
        let e = find_tool("animat").unwrap_err();
        assert!(e.hint.unwrap().contains("\"animate\""));
        assert!(find_tool("render").is_ok());
    }

    #[test]
    fn validator_paths() {
        let edit = tool("edit").unwrap();
        let e = edit.check(&json!({"ops": [{"op": "create", "node": {}}, {"op": "updte"}]})).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("ops[1].op"));
        assert!(e.hint.unwrap().contains("\"update\""));
        let e = edit.check(&json!({"ops": [{"op": "key", "frmae": 3}]})).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("ops[0].frmae"));
        let e = edit.check(&json!({})).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("ops"));
        let e = edit.check(&json!({"ops": [{"op": "key", "frame": 1.5}]})).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("ops[0].frame"));
        assert!(edit.check(&json!({"ops": [{"op": "key", "frame": 2.0, "target": "a", "prop": "x", "value": 3}]})).is_ok());
    }
}
