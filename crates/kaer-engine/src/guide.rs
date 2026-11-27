//! The `guide` tool: compact, example-rich docs for agents, one topic per call.
//!
//! Code fences tagged with a tool name (```` ```json edit ````) hold arguments for
//! that tool; tests validate them against the [`crate::catalog`] schemas, so the
//! examples here always match the real tools.

use kaer_core::error::{KaerError, Result};
use kaer_core::props::suggest;

/// Every topic, in the order the overview lists them.
pub const TOPICS: [&str; 13] = ["overview", "scene", "tools", "edit", "paint", "animation", "camera", "anime", "painting", "export", "skills", "ext", "tips"];

/// The markdown for `topic` (default `overview`). Accepts a few aliases
/// (`animate` → `animation`, `nodes` → `scene`, `mcp` → `ext`, …). Unknown topics
/// fail with `not_found`, a did-you-mean hint and the topic list.
pub fn guide(topic: Option<&str>) -> Result<String> {
    let raw = topic.map(str::trim).filter(|t| !t.is_empty()).unwrap_or("overview");
    let t = raw.to_ascii_lowercase().replace([' ', '-'], "_");
    let key = match t.as_str() {
        "overview" | "intro" | "start" | "help" | "index" => "overview",
        "scene" | "scenes" | "model" | "nodes" | "node" | "props" => "scene",
        "tools" | "tool" | "catalog" | "examples" => "tools",
        "edit" | "edits" | "ops" => "edit",
        "paint" | "brushes" | "brush" | "raster" => "paint",
        "animation" | "animate" | "animations" | "keys" | "keyframes" | "presets" | "timing" => "animation",
        "camera" | "parallax" => "camera",
        "anime" | "shots" | "storyboard" | "production" => "anime",
        "painting" | "illustration" => "painting",
        "export" | "exports" | "jobs" | "film" => "export",
        "skills" | "skill" => "skills",
        "ext" | "external" | "mcp" | "extensions" => "ext",
        "tips" | "tip" | "best_practices" => "tips",
        _ => {
            let hint = match suggest(&t, &TOPICS) {
                Some(s) => format!("did you mean \"{s}\"? topics: {}", TOPICS.join(", ")),
                None => format!("topics: {}", TOPICS.join(", ")),
            };
            return Err(KaerError::not_found(format!("unknown guide topic \"{raw}\"")).with_hint(hint).at("topic"));
        }
    };
    Ok(text(key).to_string())
}

/// Topic names (same as [`TOPICS`]).
pub fn topics() -> &'static [&'static str] {
    &TOPICS
}

fn text(key: &str) -> &'static str {
    match key {
        "scene" => SCENE,
        "tools" => TOOLS,
        "edit" => EDIT,
        "paint" => PAINT,
        "animation" => ANIMATION,
        "camera" => CAMERA,
        "anime" => ANIME,
        "painting" => PAINTING,
        "export" => EXPORT,
        "skills" => SKILLS,
        "ext" => EXT,
        "tips" => TIPS,
        _ => OVERVIEW,
    }
}

const OVERVIEW: &str = r##"# Kaer Studio — overview

Kaer Studio is a desktop studio for painting, illustration, storyboards and
anime shorts, built to be driven by agents. You use the same small set of tools
as the person's UI, and they watch every change land live (and can undo it).

## The loop
1. **Orient** — `project {"action":"info"}` for the brief and scenes, then
   `read` a scene for ids, bounds and its `rev`.
2. **Make** — `edit` (nodes, props, keyframes), `draw` (SVG, ink, generated
   shapes), `paint` (raster brushes), `animate` (presets).
3. **Look** — `render` small (768 px) and often; `frames` for a contact sheet,
   `grid: true` to read coordinates off the image.
4. **Check in** — `review` at milestones; `history` to undo or checkpoint.
5. **Ship** — `export` stills, GIF/MP4, frames, or the whole `film`.

## Conventions
- Pixels. Origin is the top-left of the frame, +x right, **+y down**.
- Angles are **degrees clockwise**. Frames are **0-based**: a shot with
  `duration: 72` at 24 fps runs frames 0–71 (3 s).
- Colours are CSS: `#rrggbb`, `#rrggbbaa`, `rgb()`, `hsl()`, `tomato`, `transparent`.
- A **target** is an id (`sky`), a name path (`/hana/head/mouth`) or a unique name.
- **One call = one undo step = one revision.** Batch: one `edit` with 30 ops
  beats 30 calls. Batches are atomic — all or nothing.
- Mutating calls accept `expect_rev`; if the scene moved on you get `conflict`
  with the current rev: `read` again, then retry.
- Errors read `code at where: message — hint: …`, for example
  `not_found at ops[1].target: no node "skyy" in scene "Rooftop" — hint: did you mean "sky"?`
- Tools use your current project and scene; pass `project` / `scene` to act
  elsewhere, or switch with `project`/`scene` `{"action":"open","id":…}`.

## First minutes
```json project
{"action": "info"}
```
```json read
{"scene": "shot-01", "depth": 2}
```
```json edit
{"scene": "shot-01", "expect_rev": 41, "ops": [
  {"op": "create", "node": {"id": "sun", "type": "ellipse", "x": 1500, "y": 220, "rx": 90, "ry": 90, "fill": "#ffd27a"}},
  {"op": "key", "target": "sun", "prop": "y", "frame": 0, "value": 220, "ease": "ease-in-out"},
  {"op": "key", "target": "sun", "prop": "y", "frame": 71, "value": 420}
]}
```
```json render
{"scene": "shot-01", "frames": [0, 24, 48, 71], "size": 768}
```

## Tools
| tool | use it to |
|---|---|
| `guide` | read these docs by topic |
| `project` | list, create, open, inspect projects |
| `scene` | list, create, open, update, reorder stills and shots |
| `read` | outline a scene: ids, props, bounds, animation |
| `edit` | batch node / keyframe / scene ops |
| `draw` | insert SVG, ink strokes, generated shapes |
| `paint` | raster brush strokes, fills, gradients |
| `animate` | keyframe presets: move, fade, pop, bob, shake, blink, lipsync, pan, zoom, cycle, spin, typewriter, tether |
| `render` | see a frame, a region, a node or a contact sheet |
| `library` | assets, reusable pieces (characters, props), palettes |
| `export` | PNG/JPEG/WebP/SVG, GIF/APNG/MP4/WebM, frames, sprite sheets, the film |
| `job` | follow export jobs |
| `history` | undo, redo, checkpoints |
| `review` | ask the person; read their comments |
| `skills` | craft skills: read before you start, save what you learn |
| `ext` | tools from external MCP servers the person connected |
| `film` | shot order, audio, subtitles |

## More topics
`scene` · `tools` · `edit` · `paint` · `animation` · `camera` · `anime` ·
`painting` · `export` · `skills` · `ext` · `tips` — e.g. `guide {"topic": "edit"}`.
"##;

const SCENE: &str = r##"# Scene model

Everything is a **scene**: a still (painting, design, character sheet,
background) or a **shot** (timed; the film plays shots in storyboard order).
A scene holds a tree of **nodes** (layers, bottom → top), **tracks**
(keyframes) and a **camera**.

```json
{"id": "shot-01", "name": "Rooftop", "kind": "shot", "width": 1920, "height": 1080, "fps": 24, "duration": 72,
 "background": "#101820", "camera": {"x": 960, "y": 540, "zoom": 1, "rotate": 0},
 "shot": {"number": "1", "action": "Hana runs to the edge", "dialogue": "HANA: Wait for me!", "camera": "slow push in", "status": "wip"}}
```

## Nodes
Every node is a flat object: common props + type props.

```json
{"id": "sun", "type": "ellipse", "x": 1500, "y": 220, "rx": 90, "ry": 90, "fill": "#ffd27a", "blur": 2}
```

| type | props | local geometry |
|---|---|---|
| `group` | `children`, `mask`, `switch` | union of children |
| `rect` | `w`, `h`, `r` (corner radius) | (0,0)–(w,h) |
| `ellipse` | `rx`, `ry` | centred on (0,0) |
| `path` | `d` (SVG path data), `fill_rule` (`nonzero`/`evenodd`) | as drawn |
| `text` | `text` (`\n` = new line), `font`, `size`, `weight`, `italic`, `align`, `line_height`, `letter_spacing`, `reveal` (characters shown; null = all) | (0,0) = top of the first line, at its left / centre / right (`align` start / middle / end) |
| `image` | `asset` (hash), `w`, `h` | (0,0)–(w,h) |
| `paint` | `w`, `h`, `cels`, `cel` | raster layer (0,0)–(w,h) |

Common props: `x`, `y` (px; place the local origin in the parent), `rotate`
(degrees clockwise), `scale` (or `scale_x`/`scale_y`; negative flips),
`pivot` (`[x, y]` local px; default geometry centre), `opacity` 0–1, `blend`
(`multiply`, `screen`, `overlay`, …), `visible`, `locked`, `parallax`
(top-level nodes), `fill` (colour, gradient or `"none"`), `stroke`
(`{color, width, cap, join, dash, dash_offset}`, a colour, or `"none"`),
`blur` px, `shadow` `{dx, dy, blur, color}`, `meta` (free-form object).

Transform: `translate(x,y) · translate(pivot) · rotate · scale · translate(-pivot)`.

**Fill default**: shapes and text get black, except a `rect`, `ellipse` or
`path` created with a `stroke` and no `fill`, which gets none. Write
`"fill": "none"` to be explicit.

## Groups, switches, masks
- Groups draw children bottom → top. A group created with children gets its
  `pivot` at the centre of its content.
- **Switch groups** draw only the child named by `switch` — replacement
  animation. Put mouth shapes `closed`, `half`, `open` in a `mouth` group and
  key `switch` (or use the `lipsync` and `blink` presets).
- `mask: true` uses the first child's alpha as a mask for the rest.

```json
{"type": "group", "name": "mouth", "switch": "closed", "children": [
  {"type": "path", "name": "closed", "d": "M0 0 Q10 3 20 0", "stroke": {"color": "#3a1f1f", "width": 3}},
  {"type": "ellipse", "name": "half", "x": 10, "y": 1, "rx": 8, "ry": 3, "fill": "#7a2630"},
  {"type": "ellipse", "name": "open", "x": 10, "y": 3, "rx": 9, "ry": 7, "fill": "#7a2630"}]}
```

## Gradients
```json
{"type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#ffb88c"], [1, "#2b1d4d"]]}
```
```json
{"type": "radial", "cx": 0.5, "cy": 0.4, "r": 0.6, "stops": [[0, "#fff"], [1, "#fff0"]]}
```
Coordinates are 0–1 of the shape's bounding box; add `"units": "user"` for
local px. `spread`: `pad` (default), `reflect`, `repeat`. Gradients work for
`fill` and `stroke.color`.

## Paint layers and images
- `paint` nodes hold raster pixels painted with the `paint` tool. A layer can
  hold several **cels** (drawings); `cel` picks the one shown — key it for
  frame-by-frame animation.
- `image` nodes show an asset (hash) imported with `library` or made by an
  external tool.

## Addressing
A target is an id (`sky`), a name path from the top (`/hana/head/mouth`) or a
name that is unique in the scene (`mouth`). Ids are readable (`"Hana head"` →
`hana-head`), stable and unique per scene; you may choose them on create.

## Animation in one paragraph
Tracks animate one prop of one node or of the camera: keys `{frame, value,
ease}`, where `ease` is the curve from this key to the next. Numbers, colours,
`[x, y]` and same-structure path data interpolate; `switch`, `cel`, `text`,
`visible` and `blend` hold. See `guide animation` and `guide camera`.
"##;

const TOOLS: &str = r##"# Tools with examples

Every tool takes one JSON object. Batch tools (`edit`, `draw`, `paint`,
`animate`) take arrays — one call is one undo step. Mutating scene tools accept
`expect_rev` and `message`.

## project · scene · read
```json project
{"action": "create", "name": "Sakura Run", "template": "anime", "width": 1920, "height": 1080, "fps": 24, "brief": "Hana chases the last train at dusk. Clean cel characters, soft painted backgrounds."}
```
```json scene
{"action": "create", "name": "Rooftop", "kind": "shot", "duration": 72, "background": "#101820", "shot": {"action": "Hana runs to the edge", "dialogue": "HANA: Wait for me!"}}
```
```json scene
{"action": "update", "id": "shot-02", "set": {"duration": 96, "shot.status": "review"}}
```
```json read
{"scene": "shot-01", "target": "hana", "depth": 2, "frame": 12}
```

## edit
```json edit
{"expect_rev": 41, "message": "block in the skyline", "ops": [
  {"op": "create", "node": {"id": "sky", "type": "rect", "w": 1920, "h": 1080, "fill": {"type": "linear", "stops": [[0, "#ffb88c"], [1, "#2b1d4d"]]}}, "index": 0},
  {"op": "update", "targets": ["tree-1", "tree-2"], "set": {"opacity": 0.8}},
  {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1}, {"frame": 71, "value": 1.15, "ease": "ease-in-out"}]}
]}
```

## draw
```json draw
{"name": "skyline", "x": 0, "y": 400, "svg": "<svg viewBox='0 0 1920 680'><path d='M0 680V300h120v-80h60v80h200V680z' fill='#1d2433'/></svg>"}
```
```json draw
{"name": "fx", "shapes": [
  {"kind": "speed_lines", "x": 960, "y": 540, "count": 60, "r1": 300, "r2": 1200, "color": "#ffffff", "width": 6},
  {"kind": "bubble", "x": 1200, "y": 160, "w": 420, "h": 160, "tail": [1100, 330], "text": "Wait for me!"},
  {"kind": "star", "x": 300, "y": 200, "points": 5, "r1": 60, "r2": 26, "fill": "#ffd700"}
]}
```
```json draw
{"name": "line art", "ink": [{"points": [[100, 200, 0.4], [140, 210, 0.9], [190, 260, 0.6]], "size": 8, "color": "#1a1a1a", "taper": 0.6}]}
```
That makes group `line-art` holding `line-art-stroke-1`; more strokes into
it (`"group": "line-art"`) continue the numbers.

## paint
```json paint
{"layer": "underpaint", "strokes": [
  {"brush": "round", "color": "#3b5b8a", "size": 120, "opacity": 0.6, "hardness": 0.2, "points": [[0, 300], [600, 280], [1200, 320], [2048, 300]]}],
 "fills": [{"x": 640, "y": 410, "color": "#f2c9a0", "tolerance": 0.15, "expand": 2, "sample": "merged"}]}
```

## animate
```json animate
{"items": [
  {"preset": "move", "target": "hana", "from": [200, 600], "to": [900, 600], "start": 0, "end": 30, "ease": "ease-out"},
  {"preset": "blink", "target": "eyes", "every": 60, "hold": 3},
  {"preset": "lipsync", "target": "mouth", "text": "Wait for me!", "start": 24, "end": 60}
]}
```

## render
```json render
{"frame": 12, "size": 768, "grid": true}
```
```json render
{"frames": [0, 12, 24, 36, 48, 60], "size": 1200}
```
```json render
{"target": "hana", "padding": 24}
```

## library
```json library
{"action": "import", "path": "/Users/me/refs/hana-turnaround.png", "name": "hana ref"}
```
```json library
{"action": "save", "targets": ["hana"], "name": "Hana", "tags": ["character"], "notes": "mouth and eyes are switch groups"}
```
```json library
{"action": "place", "item": "hana", "scene": "shot-02", "x": 760, "y": 850, "scale": 0.55}
```
`x, y` is where the first root's own origin goes (a rig's feet); anchor
`bbox` or `center` aims the saved bounds instead. Ids stay unless taken.

## export · job
```json export
{"kind": "gif", "scene": "shot-01", "size": 640, "fps": 12, "loop": true, "wait": 120}
```
```json job
{"action": "wait", "id": "j_k3f9a2m", "timeout": 120}
```

## history · review
```json history
{"action": "checkpoint", "name": "before lighting pass"}
```
```json history
{"action": "undo"}
```
```json review
{"action": "request", "scene": "shot-01", "frame": 24, "message": "Is the run readable?", "wait": 300}
```

## skills · ext · film
```json skills
{"action": "read", "name": "anime-production"}
```
```json ext
{"action": "call", "server": "image-gen", "tool": "generate", "args": {"prompt": "dusk city skyline, watercolour"}, "place": {"scene": "bg-01", "x": 0, "y": 0, "w": 1920}}
```
```json film
{"action": "audio_add", "path": "/Users/me/audio/theme.mp3", "start": 0, "gain_db": -6, "name": "theme"}
```
"##;

const EDIT: &str = r##"# edit — batch ops

`edit {scene?, expect_rev?, message?, ops: [...]}`. Ops apply in order to a
copy of the scene; if any fails, nothing changes and the error names it
(`ops[3].set.colour`). One call = one undo step = one revision. The result
reads `rev 42 · created sky · changed sun · deleted old-sketch · scene:
duration 96 · camera keys` (the parts that apply) plus warnings.

## Nodes
- **create** `{node, parent?, index?, above?, below?}` — `node` is node JSON;
  groups may nest `children` (a whole character in one op). Placement:
  `parent` (default top level), then `index` (0 = bottom, -1 = top, default
  top) or `above` / `below` a sibling.
- **update** `{target | targets, set}` — props by path: `x`, `fill`,
  `stroke.width`, `shadow.color`, `scale` (sets both axes).
- **delete** `{target | targets}` — also drops the nodes' keyframes.
- **move** `{target, parent?, index?, above?, below?, to?}` — `to`: `front`,
  `back`, `forward`, `backward`.
- **group** `{targets, name?, id?}` wraps siblings (pivot = content centre);
  **ungroup** `{target}` keeps children in place (transforms are baked).
- **duplicate** `{target, name?, id?, dx?, dy?, parent?}` — deep copy; the
  copies keep their names (the root takes `name` if given) and taken ids are
  renumbered (`sky` → `sky-2`).
- **align** `{targets, to, relative?}` — `left|center|right|top|middle|bottom`
  of the scene frame (or of the `relative` target's bounds).

```json edit
{"scene": "shot-01", "expect_rev": 41, "message": "build Hana's head", "ops": [
  {"op": "create", "parent": "hana", "node": {"type": "group", "name": "head", "x": 180, "y": 120, "children": [
    {"type": "ellipse", "name": "face", "rx": 70, "ry": 80, "fill": "#f6d7c3", "stroke": {"color": "#2a1a1a", "width": 3}},
    {"type": "group", "name": "eyes", "switch": "open", "children": [
      {"type": "group", "name": "open", "children": [
        {"type": "ellipse", "x": -26, "y": -6, "rx": 9, "ry": 13, "fill": "#2a1a1a"},
        {"type": "ellipse", "x": 26, "y": -6, "rx": 9, "ry": 13, "fill": "#2a1a1a"}]},
      {"type": "path", "name": "closed", "d": "M-36 -4 Q-26 2 -16 -4 M16 -4 Q26 2 36 -4", "fill": "none", "stroke": {"color": "#2a1a1a", "width": 3}}]}]}},
  {"op": "update", "target": "sun", "set": {"fill": "#ffcf70", "blur": 2}},
  {"op": "move", "target": "hana", "above": "street"},
  {"op": "duplicate", "target": "tree-1", "name": "tree 3", "dx": 240},
  {"op": "group", "targets": ["arm-l", "hand-l"], "name": "left arm", "id": "arm-left"},
  {"op": "delete", "target": "old-sketch"}
]}
```

## Keyframes
- **key** `{target, prop, frame, value?, ease?}` — `value` defaults to the
  current value; `ease` is the curve to the next key.
- **keys** `{target, prop, keys: [{frame, value, ease?}], replace?}`.
- **unkey** `{target, prop?, frame?}` — one key, a whole prop, or every track.
- **move_key** `{target, prop, from, to}` — retime one key.
- Target `"camera"` keys `x`, `y`, `zoom`, `rotate`.

```json edit
{"ops": [
  {"op": "keys", "target": "hana", "prop": "x", "keys": [{"frame": 0, "value": 200, "ease": "ease-out"}, {"frame": 24, "value": 900}]},
  {"op": "key", "target": "hana", "prop": "rotate", "frame": 12, "value": -6, "ease": "ease-in-out"},
  {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1}, {"frame": 71, "value": 1.15, "ease": "ease-in-out"}]},
  {"op": "move_key", "target": "hana", "prop": "x", "from": 24, "to": 30},
  {"op": "unkey", "target": "hana", "prop": "rotate", "frame": 12}
]}
```

## Scene props
**scene** `{set}` — `name`, `width`, `height`, `fps`, `duration`,
`background`, `camera.x` / `camera.y` / `camera.zoom` / `camera.rotate`,
`shot.action`, `shot.dialogue`, `shot.camera`, `shot.notes`, `shot.status`.

```json edit
{"ops": [{"op": "scene", "set": {"duration": 96, "background": "#000", "shot.dialogue": "HANA: Now!"}}]}
```
A `duration` over 1 on a still makes it a shot (warned) unless `kind` is set
too. Keys past the end give one warning naming the `scene` update that
lengthens it.

## Rules worth knowing
- Unknown props fail with a did-you-mean hint, and props must apply to the
  type (`rx` is for ellipses, `w`/`h` for rects, images and paint layers).
- Ids you choose must be unused and 1–64 chars of `[A-Za-z0-9_-]`; otherwise
  ids come from names (`"tree 3"` → `tree-3`) or the type. A clash with a
  sibling or at the top level counts up (`tree`, `tree-2`, …); one deeper
  takes the parent's id as prefix (`lamp` inside `lamp-2` → `lamp-2-lamp`).
- New `paint` nodes get one empty cel and default to the scene size.
- Locked nodes can still be edited by tools (locks only stop canvas clicks).
- On `conflict` (someone else edited since your `expect_rev`), `read` again
  and redo the batch on the new state.
"##;

const PAINT: &str = r##"# paint — raster layers

`paint` puts pixels on a **paint layer** (a `paint` node). Coordinates are
scene px; layers are scene-sized unless you created them otherwise.

```json paint
{"scene": "painting", "layer": "underpaint", "cel": 0, "expect_rev": 12,
 "strokes": [
   {"brush": "round", "color": "#3b5b8a", "size": 120, "opacity": 0.6, "hardness": 0.2, "points": [[0, 300], [600, 280], [1200, 320], [2048, 300]]},
   {"brush": "pencil", "color": "#222", "size": 4, "points": [[400, 800, 0.3], [420, 760, 0.8], [450, 740, 0.5]]},
   {"brush": "eraser", "size": 60, "points": [[900, 900], [1000, 950]]}],
 "fills": [{"x": 640, "y": 410, "color": "#f2c9a0", "tolerance": 0.15, "expand": 2, "sample": "merged"}],
 "gradient": {"type": "linear", "stops": [[0, "#ffd9a8"], [1, "#6b5ca5"]], "x1": 0, "y1": 0, "x2": 0, "y2": 1},
 "clear": false}
```

## Layers and cels
- `layer` is a paint node id or name. If it does not exist it is **created on
  top** (or under `parent`) at scene size — no separate create needed.
- A layer holds **cels** (drawings). `cel` picks the one you paint on; key the
  layer's `cel` prop (or `animate` cycle with `"prop": "cel"`) for
  frame-by-frame animation.
- Frame by frame in one call per drawing: `cel` = the cel count adds a cel and
  `key: true` shows it from `frame` on (earlier frames keep theirs):

```json paint
{"layer": "hana", "cel": 3, "frame": 4, "key": true,
 "strokes": [{"brush": "ink", "size": 5, "points": [[610, 380], [640, 352], [672, 360]]}]}
```

- Stack layers like a painter: `sketch`, `underpaint`, `flats`, `shadows`
  (blend `multiply`), `light` (blend `screen`), `ink` on top.

## Brushes
| brush | feel | good for |
|---|---|---|
| `round` | soft → hard via `hardness` | block-in, blending, most things |
| `pencil` | grainy, thin | sketches, texture |
| `ink` | hard, pressure → size | line art |
| `marker` | flat, builds to a cap | flats, graphic shading |
| `airbrush` | very soft, low flow | glows, atmosphere |
| `watercolor` | soft with darker edges | washes, backgrounds |
| `chalk` | textured | clouds, foliage, rough texture |
| `eraser` | removes paint | cleanup, cut-back highlights |
| `blur` | softens paint under it | soft edges, depth of field |

Options: `size` px, `opacity` (whole stroke), `flow` (per dab, builds up),
`hardness` 0–1, `spacing` (share of size), `smoothing` 0–1, `color`. Points
are `[x, y]` or `[x, y, pressure]` with pressure 0–1 (affects size and flow).
Give curves enough points (every 20–60 px).

## Fills
`fills` flood-fill from a point. `tolerance` 0–1 is how different a pixel may
be and still be filled; `expand` grows the fill (px) so it tucks under lines.
`sample: "merged"` finds the region using **all** visible layers — the
cel-paint workflow: ink on a top layer, then fill flats on a layer *below* it.

```json paint
{"layer": "flats", "fills": [
  {"x": 820, "y": 410, "color": "#f6d7c3", "sample": "merged", "expand": 2},
  {"x": 860, "y": 700, "color": "#3d5a80", "sample": "merged", "expand": 2}]}
```

## Gradient and clear
`gradient` paints over the whole layer or over `rect` `[x, y, w, h]`; its
coordinates are 0–1 of that area. `clear: true` erases the layer and
`clear: [x, y, w, h]` erases a rect.

```json paint
{"layer": "sky", "clear": true, "gradient": {"type": "radial", "cx": 0.7, "cy": 0.3, "r": 0.8, "stops": [[0, "#fff3d6"], [1, "#e58f65"]]}}
```

`polygons` `[{points, color, opacity, feather}]` fill clean anti-aliased
shapes (`feather` px softens the edge) — cel shadows and graphic shapes.

**Order inside one call:** clear → gradient → fills → polygons → strokes, or
`order` (`["strokes", "fills"]` fills inside an outline just drawn). One call
is one undo step, so put a whole pass (dozens of strokes) in one call, then
`render`.
"##;

const ANIMATION: &str = r##"# Animation

Shots have `fps` (default 24) and a `duration` in frames; frames are 0-based.
Numbers, colours, `[x, y]` and same-structure path data interpolate; `switch`,
`cel`, `text`, `visible` and `blend` hold until the next key.

## Keys and eases
A track animates one prop of one node (or of the camera). `ease` is the curve
**from this key to the next**: `linear` (default), `hold`, `ease`, `ease-in`,
`ease-out`, `ease-in-out`, `back-in`, `back-out`, `back-in-out`,
`elastic-out`, `bounce-out`, `cubic-bezier(x1,y1,x2,y2)`. Before the first key
the first value holds; after the last, the last. A keyed prop overrides its
static value.

```json edit
{"ops": [{"op": "keys", "target": "ball", "prop": "y", "keys": [
  {"frame": 0, "value": 200, "ease": "ease-in"}, {"frame": 12, "value": 800, "ease": "ease-out"}, {"frame": 24, "value": 200}]}]}
```

## Presets (`animate`)
Each item compiles to ordinary keys you can later edit. Keys a preset writes
replace that prop's existing keys inside `[start, end]`; an `end` past the
shot is clamped, with a warning naming the `scene` update that lengthens it.
Stills cannot animate: the error's hint is the `scene` update (a `duration`)
that makes one a shot.

| preset | does | defaults |
|---|---|---|
| `move` | x/y `from` → `to` | from = current position, 0.5 s, ease-in-out |
| `fade_in` / `fade_out` | opacity 0 ↔ current | 0.5 s, ease-out / ease-in |
| `pop` | scale 0 → 1.12× → 1× | 1/3 s |
| `bob` | sine-like up/down on `y` (or `prop`) | amplitude 6 px, period 1 s, rest of the shot |
| `shake` | decaying jolts every 2 frames on a node or the camera | amplitude 10 px, 0.5 s, ends at rest |
| `blink` | switch group `open` → `closed` for `hold` frames | every 3 s (jittered), hold 3 |
| `lipsync` | mouth switch group from `text` | shapes closed/half/open; starts and ends closed |
| `pan` / `zoom` | camera x/y or zoom | from = current, rest of the shot, ease-in-out |
| `cycle` | step through `values` (switch names, cels, …) | every 2 frames (on twos), hold |
| `spin` | rotate by `turns` × 360° | 1 turn, rest of the shot, linear |
| `typewriter` | types `text` on in place: `reveal` 0 → every character | 2 frames per letter at 24 fps, linear (drag the end key to retime) |
| `tether` | bakes a path's `d` between two moving ends (`from`/`to`: node, `{node, at}` or `[x, y]`) | sag 0, step 1, rest of the shot, linear |

`bob` and `shake` add to motion already there; the others set values.
`tether` keys are baked from where the ends move now: run it again after
changing their motion (in the same call, after the moves, is fine).

```json animate
{"scene": "shot-01", "items": [
  {"preset": "move", "target": "hana", "from": [200, 600], "to": [900, 600], "start": 0, "end": 30, "ease": "ease-out"},
  {"preset": "fade_in", "target": "title", "start": 0, "end": 12},
  {"preset": "pop", "target": "star", "start": 10, "end": 22},
  {"preset": "bob", "target": "hana", "amplitude": 6, "period": 24, "start": 30, "end": 71},
  {"preset": "blink", "target": "eyes", "open": "open", "closed": "closed", "every": 60, "hold": 3},
  {"preset": "lipsync", "target": "mouth", "text": "Wait for me!", "start": 24, "end": 60, "shapes": ["closed", "half", "open"]},
  {"preset": "cycle", "target": "legs", "prop": "switch", "values": ["a", "b", "c", "b"], "every": 3, "start": 0, "end": 30},
  {"preset": "spin", "target": "wheel", "turns": 2, "start": 0, "end": 48},
  {"preset": "typewriter", "target": "caption", "text": "Once upon a time", "start": 0, "end": 36},
  {"preset": "tether", "target": "kite-string", "from": "kite", "to": {"node": "hana", "at": [40, -120]}, "sag": 30}
]}
```

## Lipsync and blinks
Build the mouth as a switch group with children `closed`, `half`, `open`
(optionally `round` for o/u/w). The text becomes a hold-keyed shape timeline:
vowels a/o open, e/i half, u/w round (or half), m/b/p closed, pauses closed at
spaces and punctuation, each shape held at least 2 frames. Japanese kana work
too. `blink` needs `open`/`closed` children (and `half` if you name one).

## Timing that reads well
- 24 fps; animate **on twos** (a new drawing every 2 frames) for an anime
  feel, on ones for fast action, on threes for limited animation.
- Hold key poses 6–12 frames; ease out of a pose and into the next.
- Anticipation before big moves (a small opposite move), overshoot after
  (`back-out`), follow-through on hair and cloth (later, smaller keys).
- Replacement animation: switch groups (mouths, eyes, hands, run-cycle
  drawings) keyed with `hold`; paint cels via `cel`.

## Check it
```json render
{"frames": [0, 6, 12, 18, 24, 30, 36, 42], "size": 1200}
```
`read` with `"keys": true` lists every key when something moves unexpectedly;
`render` with `"onion": true` shows neighbouring keyed frames.
"##;

const CAMERA: &str = r##"# Camera

Every scene has a 2D camera: `camera.x` / `camera.y` is the world point shown
at the centre of the frame, `zoom` 1 = 100%, `rotate` in degrees. A new
scene's camera is centred (`x = width / 2`, `y = height / 2`), so world
coordinates equal frame px until you move it.

## Keying the camera
Use target `"camera"` with props `x`, `y`, `zoom`, `rotate`:

```json edit
{"ops": [
  {"op": "keys", "target": "camera", "prop": "x", "keys": [{"frame": 0, "value": 700, "ease": "ease-in-out"}, {"frame": 71, "value": 1200}]},
  {"op": "keys", "target": "camera", "prop": "zoom", "keys": [{"frame": 0, "value": 1, "ease": "ease-in-out"}, {"frame": 71, "value": 1.15}]}
]}
```

Or presets:

```json animate
{"items": [
  {"preset": "pan", "from": [700, 540], "to": [1200, 540], "start": 0, "end": 71, "ease": "ease-in-out"},
  {"preset": "zoom", "from": 1, "to": 1.3, "start": 0, "end": 71},
  {"preset": "shake", "target": "camera", "amplitude": 12, "start": 40, "end": 52}
]}
```

`shake` samples whatever the camera is already doing, adds decaying jolts
every 2 frames and ends exactly back on that motion.

## Multiplane parallax
Top-level nodes with `parallax` < 1 move less than the camera (depth): sky
0.1, far hills 0.3, midground 0.6, street 1, foreground 1.3. `parallax: 0`
pins a layer to the screen — titles, subtitles, UI.

```json edit
{"ops": [
  {"op": "update", "target": "sky", "set": {"parallax": 0.1}},
  {"op": "update", "target": "hills", "set": {"parallax": 0.3}},
  {"op": "update", "target": "fg-bushes", "set": {"parallax": 1.3}},
  {"op": "update", "target": "title", "set": {"parallax": 0}}
]}
```

## Shot language
| move | how |
|---|---|
| pan | key `camera.x` (or the `pan` preset); paint backgrounds wider than the frame |
| tilt | key `camera.y` |
| push in / pull out | key `zoom` 1 → 1.15 slowly, ease-in-out |
| impact | `shake` 8–20 px for 6–12 frames, plus a 2-frame white flash |
| dutch angle | `rotate` 5–10° |
| follow | key camera x/y along with the character's motion |

Backgrounds must cover the frame at every camera position: for a 500 px pan
make them at least 500 px wider than the frame; for zoom below 1 make them
larger still. Render the first and last frame of every camera move to check
the edges:

```json render
{"frames": [0, 71], "size": 768}
```
"##;

const ANIME: &str = r##"# Anime production

A short is a project of **shots** played in storyboard order, plus stills for
character sheets and backgrounds. Read the skill first:
`skills {"action":"read","name":"anime-production"}`.

## 1. Set up
```json project
{"action": "create", "name": "Sakura Run", "template": "anime", "fps": 24, "brief": "Logline: Hana chases the last train at dusk. Style: clean cel characters, soft painted backgrounds, warm dusk palette."}
```
The anime template gives a character-sheet still and three empty shots.

## 2. Character sheet and rig
Build each character on the sheet as one group with named parts so shots can
reuse and animate it: `hana` → `body`, `head` → `eyes` (switch: `open`,
`half`, `closed`) and `mouth` (switch: `closed`, `half`, `open`), arms and
legs as groups with pivots at the joints. Then save it:

```json library
{"action": "save", "targets": ["hana"], "name": "Hana", "tags": ["character"], "notes": "eyes/mouth are switch groups; arms pivot at the shoulders"}
```

## 3. Storyboard
One shot per camera setup, with action, dialogue and camera notes; dialogue
becomes subtitles and drives the timing.

```json scene
{"action": "create", "name": "Platform", "kind": "shot", "duration": 96, "shot": {"action": "Hana bursts onto the platform", "dialogue": "HANA: Wait for me!", "camera": "low angle, slow push in"}}
```

## 4. Layout and backgrounds
Paint or draw backgrounds in depth layers with parallax (see `guide camera`),
then place characters from the library (`x, y` = where the rig's root, its
feet, stands; leave both out to keep the saved position):

```json library
{"action": "place", "item": "hana", "scene": "shot-02", "x": 400, "y": 900}
```

## 5. Key poses, then motion
Pose with `edit` keys (key poses 6–12 frames apart), then layer presets:

```json animate
{"scene": "shot-02", "items": [
  {"preset": "move", "target": "hana", "from": [200, 620], "to": [980, 600], "start": 0, "end": 24, "ease": "ease-out"},
  {"preset": "cycle", "target": "legs", "values": ["run-1", "run-2", "run-3", "run-4"], "every": 2, "start": 0, "end": 24},
  {"preset": "blink", "target": "eyes", "half": "half"},
  {"preset": "lipsync", "target": "mouth", "text": "Wait for me!", "start": 30, "end": 66},
  {"preset": "zoom", "from": 1, "to": 1.12, "start": 0, "end": 95}
]}
```
With a voice track, `film {"action":"audio_levels","scene":"shot-02"}` gives the
loudness of every frame: open the mouth where it rises, land beats on peaks.

## 6. Effects
```json draw
{"scene": "shot-02", "name": "impact fx", "shapes": [
  {"kind": "speed_lines", "x": 980, "y": 560, "count": 70, "r1": 260, "r2": 1400, "color": "#ffffff", "width": 8, "opacity": 0.9},
  {"kind": "burst", "x": 980, "y": 560, "rays": 18, "r1": 140, "r2": 320, "fill": "#fff6c8"},
  {"kind": "bubble", "style": "shout", "x": 1180, "y": 120, "w": 480, "h": 200, "tail": [1040, 420], "text": "WAIT!"},
  {"kind": "sparkle", "x": 1500, "y": 300, "r1": 40}
]}
```
Impact frame: 2 frames of white (key `opacity` on a full-frame rect) plus a
camera `shake`. Speed lines, bursts, sparkles and emotion marks sell energy
cheaply; thought bubbles use `"style": "thought"`.

## 7. Review, film, export
```json review
{"action": "request", "scene": "shot-02", "frame": 30, "message": "Does the run read? Timing OK before I clean up?", "wait": 300}
```
```json film
{"action": "subtitles", "enabled": true}
```
```json export
{"kind": "film", "format": "mp4", "size": 1920, "wait": 600}
```

## Timing cheatsheet (24 fps)
Blink 3–4 frames · head turn 6–10 · walk step 12 (on twos) · run step 8 ·
mouth shapes hold ≥ 2 · hold a reaction 12–24 · cut on action · a
3-second shot is 72 frames.
"##;

const PAINTING: &str = r##"# Painting workflow

For paintings use a still with paint layers (the `painting` template gives a
2048×1536 canvas with one layer). Read
`skills {"action":"read","name":"painting"}` for craft notes.

## Passes
1. **Composition** — a few big shapes and values only. Render at 512 px: does
   it read as a thumbnail?
2. **Block-in** on `underpaint` — big soft `round` brush (size 150–400,
   hardness 0.2, opacity 0.6–0.8), dark to light.
3. **Colour and light** — layers above: `shadows` (blend multiply), `light`
   (blend screen or overlay), glows with `airbrush`.
4. **Edges and detail** — smaller, harder brushes only where the eye goes.
5. **Texture** — `chalk`, `watercolor`, `pencil`, sparingly.
6. **Line art** (illustration) — `ink` brush with pressure, or vector `draw` ink.

```json paint
{"scene": "painting", "layer": "underpaint", "gradient": {"type": "linear", "stops": [[0, "#f6c69a"], [0.55, "#c9798a"], [1, "#4a3b6b"]]},
 "strokes": [
   {"brush": "round", "color": "#2f2a45", "size": 380, "opacity": 0.7, "hardness": 0.15, "points": [[0, 1100], [700, 1040], [1400, 1080], [2048, 1020]]},
   {"brush": "round", "color": "#ffe2b0", "size": 260, "opacity": 0.5, "hardness": 0.1, "points": [[1450, 420], [1520, 460]]}]}
```

## Layer setup
```json edit
{"scene": "painting", "ops": [
  {"op": "create", "node": {"type": "paint", "name": "shadows", "blend": "multiply", "opacity": 0.8}},
  {"op": "create", "node": {"type": "paint", "name": "light", "blend": "screen"}},
  {"op": "create", "node": {"type": "paint", "name": "ink"}}
]}
```

## Cel colouring (anime style)
1. Ink clean lines on `ink` (top layer).
2. Make `flats` *below* it.
3. Fill each region with `"sample": "merged"` and `"expand": 2`.
4. Shade on a multiply layer with hard-edged `marker` shapes; add highlights.

```json paint
{"layer": "flats", "fills": [{"x": 1010, "y": 620, "color": "#f2c9a0", "sample": "merged", "expand": 2, "tolerance": 0.2}]}
```

## Vector + raster
Vector nodes stay crisp and animatable; paint layers carry texture and
atmosphere. A common split: painted background, vector characters (`draw`
SVG or ink), painted lighting layer on top.

```json draw
{"scene": "painting", "name": "moon", "shapes": [{"kind": "ring", "x": 1600, "y": 300, "r1": 120, "r2": 112, "fill": "#fff8e0", "opacity": 0.8}]}
```

## Tips
- Values first, colour second. Squint test: `render` at 256 px.
- One pass on one layer per call keeps undo meaningful.
- Pressure (the third number) gives tapered, lively strokes.
- Big brushes for big shapes; detail only where you want attention.
- Checkpoint before risky overpainting:

```json history
{"action": "checkpoint", "name": "before overpaint"}
```
"##;

const EXPORT: &str = r##"# Export

`export` writes files and returns a **job**. Add `wait` (seconds) to block
until it is done and get the path; otherwise follow it with `job`.

| kind | formats | notes |
|---|---|---|
| `image` | `png`, `jpeg`, `webp` | one frame (`frame`, default 0) |
| `svg` | — | vector frame; paint layers embedded as images |
| `gif` | — | `fps`, `loop`; keep `size` ≤ 800 for small files |
| `apng` | — | lossless animated PNG |
| `video` | `mp4`, `webm` | needs ffmpeg |
| `film` | `mp4`, `webm`, `gif` | all shots in storyboard order + audio + subtitles |
| `frames` | `png` | numbered PNGs in a folder; `range` |
| `sprite_sheet` | — | `columns`; `size` per frame |

`size` is the longest edge in px (default: the scene size), or `scale`
multiplies it (`2` = 2x); exports are 16–8192 px. `background: false` keeps
transparency (not video). `range` is `[first, last]` frames. Output goes to
`<project>/exports/` unless `out` is an absolute path.

```json export
{"kind": "image", "scene": "painting", "format": "png", "size": 2048, "wait": 60}
```
```json export
{"kind": "gif", "scene": "shot-01", "size": 640, "fps": 12, "loop": true}
```
```json export
{"kind": "video", "scene": "shot-01", "format": "mp4", "size": 1920, "wait": 300}
```
```json export
{"kind": "frames", "scene": "shot-01", "format": "png", "range": [0, 23]}
```
```json export
{"kind": "sprite_sheet", "scene": "shot-01", "columns": 8, "size": 256}
```
```json export
{"kind": "film", "format": "mp4", "size": 1920, "wait": 900, "out": "/Users/me/Movies/sakura-run.mp4"}
```

## Jobs
```json job
{"action": "list"}
```
```json job
{"action": "get", "id": "j_k3f9a2m"}
```
```json job
{"action": "cancel", "id": "j_k3f9a2m"}
```

## Before exporting
- `render` a contact sheet of the shot first — it is much cheaper than an export.
- Film: check the shot order and audio with `film {"action":"get"}` and turn
  subtitles on when shots have dialogue. `render {"film": true, "at": [2, 5]}`
  shows film frames (seconds, or film `frames`) as the export draws them.
- No ffmpeg? Use `gif`, `apng` or `frames`; the film falls back to gif.
- A shot exports at its own fps unless you pass `fps` (12 fps keeps GIFs small).
"##;

const SKILLS: &str = r##"# Skills

Skills are folders with a `SKILL.md` (front matter `name`, `description`)
and optional reference files. Built-ins cover the studio, painting, line art
and colour, character design, storyboarding, animation timing, backgrounds,
colour scripts, effects and full anime production. The person can add their
own, and projects can carry project skills.

## Use them
```json skills
{"action": "list"}
```
```json skills
{"action": "read", "name": "anime-production"}
```
```json skills
{"action": "file", "name": "storyboarding", "path": "references/shot-types.md"}
```
Read the relevant skill **before** starting that kind of work: it holds the
studio's conventions and craft notes, and it is cheaper than trial and error.

## Save what you learn
When you work out a reusable technique (a lighting recipe, a rig layout, an
effect), save it so the next session can use it:

```json skills
{"action": "create", "name": "neon-signs", "description": "How to paint glowing neon signs in this studio", "body": "# Neon signs\n\n1. Draw the tube as a path with a 6 px stroke.\n2. Duplicate it twice below: blur 6 and blur 18, opacity 0.6.\n3. Add an airbrush glow on a screen layer.\n"}
```

## SKILL.md format
```markdown
---
name: neon-signs
description: How to paint glowing neon signs in this studio
---
# Neon signs
When to use it, the steps, tool-call examples, pitfalls.
```

## Writing good skills
- One technique or workflow per skill; lead with when to use it.
- Include tool-call JSON that works as written (ids, sizes, eases).
- Note the pitfalls you hit and how you fixed them.
- Keep it short: an agent reads the whole file before working.
"##;

const EXT: &str = r##"# External tools (ext)

The person can connect external MCP servers in the app (image generators,
reference search, audio, 3D…). You reach them through `ext`; only the person
can add servers.

```json ext
{"action": "servers"}
```
```json ext
{"action": "tools", "server": "image-gen"}
```
```json ext
{"action": "describe", "server": "image-gen", "tool": "generate"}
```
```json ext
{"action": "call", "server": "image-gen", "tool": "generate", "args": {"prompt": "rainy neon alley, painterly, wide shot", "width": 1920, "height": 1080}, "place": {"scene": "bg-01", "x": 0, "y": 0, "w": 1920}}
```

## How results come back
- Text results are returned as they are.
- Images in results are saved as project **assets** (hashes in the result).
  With `place` they are dropped into the scene as image nodes; otherwise
  place them later:

```json library
{"action": "place_asset", "asset": "3f2a9c0d1e4b5a6978c0d1e2f3a4b5c6", "x": 0, "y": 0, "w": 1920}
```

## Good habits
- `describe` before the first `call` to learn the tool's arguments.
- External calls can be slow or cost money, and the person may have to
  approve them: decide what you need, generate once, then refine in the studio.
- Generated images are raster: paint over them on a layer above, or keep them
  as references on a hidden, locked layer (`"visible": false`, `"locked": true`).
- Say in your message what you generated and why — the person sees the call.
- If a server is missing, ask the person to connect it (Connections area).

## When a call fails
- The server's own error text comes back as the tool error. `timeout` means
  it took too long: ask for less (smaller size, fewer images) or try later.
- `server` takes the id or the name (any case, if unique); `not_found` hints
  the closest server and lists them all. If two servers share a name, pass
  the id. List `tools` again when a tool is not found.
"##;

const TIPS: &str = r##"# Tips for working fast and well

## Fewer, bigger calls
- One `edit` with many ops is one undo step and one round trip. Build a whole
  character, background layer or animation pass per call.
- `draw` a full SVG illustration in one call instead of node by node.
- `paint` a whole pass (20–60 strokes) per call, then look.

## Look cheaply, look often
- `render` at 512–768 px after each pass; `frames` gives a contact sheet of an
  animation in one image.
- `"grid": true` (or a step like `"grid": 100`) overlays coordinates so you
  can place things exactly.
- `region` zooms into detail; `target` frames one node.
- `read` with `target` and `depth` keeps outlines short (`depth: 1` = the
  top-level nodes); use `full` and `keys` only when you need them. A read
  stays under ~12 KB: big groups print one summary line and long lists a
  `… N more` line, each naming the `read` (`target`, `offset`, `limit`) that
  lists the rest. `target: "camera"` with `keys` prints the camera moves.

## Stay in sync
- Note `rev` from `read` and pass `expect_rev`; on `conflict`, read again.
- The person may be editing at the same time — prefer targeted updates over
  deleting and recreating.
- Choose stable, readable ids on create (`hana`, `sky`, `title`).

## Errors are instructions
Errors name the failing item and include a hint, e.g. `not_found at
ops[1].target: no node "skyy" in scene "Rooftop" — hint: did you mean "sky"?`
Nothing in the batch was applied: fix that item and resend.

## Safety nets
- `history` checkpoint before risky rework; `undo` reverts your own last change.
- `review` at milestones; read unread comments when you start a session.

```json history
{"action": "checkpoint", "name": "before lighting pass"}
```
```json review
{"action": "comments", "unread": true}
```

## Craft defaults
- Work big to small: composition → shapes → values → colour → detail.
- Name nodes and group by object (character, prop, depth layer).
- Set pivots where things rotate (shoulders, hinges) before animating.
- Keep the brief (`project` info) in mind; ask with `review` rather than
  guessing at taste.

```json render
{"frame": 0, "size": 768, "grid": 100}
```
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_overview() {
        assert_eq!(guide(None).unwrap(), guide(Some("overview")).unwrap());
        assert!(guide(Some("Animate")).unwrap().starts_with("# Animation"));
    }

    #[test]
    fn unknown_topic_hints() {
        let e = guide(Some("camra")).unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::NotFound);
        let hint = e.hint.unwrap();
        assert!(hint.contains("\"camera\"") && hint.contains("overview"), "{hint}");
    }
}
