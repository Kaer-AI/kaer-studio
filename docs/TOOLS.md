# Tools

Kaer Studio exposes one small set of tools. The same tools serve MCP agents
(`/mcp`, `kaer-studio mcp`), the CLI (`kaer-studio call <tool> '<json>'`), the
built-in assistant, and the app's own UI (`POST /api/call/<tool>`). Anything a
person can do in the UI, an agent can do with these tools.

## Conventions

- **Context.** Every caller has a current project and scene. Most tools take
  optional `project` and `scene`; when omitted they use the caller's current
  ones. A new agent session starts on whatever the person has open in the app
  (or the most recent project). `project {action:"open"}` and
  `scene {action:"open"}` switch it.
- **Batching.** `edit`, `paint`, `draw` and `animate` take arrays. One call =
  one undoable step = one revision. Prefer one big call to many small ones.
- **Atomic.** A batch either fully applies or fails with an error naming the
  failing item (`ops[3].set.colour`) and a hint.
- **Concurrency.** Mutating tools accept `expect_rev`; if the scene moved past it,
  the call fails with `conflict` and the current revision so you can re-read.
- **Looking.** `render` returns a PNG/JPEG you can see. Render small (default
  768 px) and often; use `frames` for a contact sheet of an animation and
  `grid: true` to read coordinates off the image.
- **Results.** Text first (short, for the model), plus structured JSON
  (`structuredContent`) for programs. Errors set `isError` and read
  `code at where: message — hint: …`.
- **Budgets.** Text stays short however big the project gets. Long lists end
  with a `… N more (listed a–b of N): <call>` line naming the call (with
  `offset`) that lists the rest; long id lists read `created 1,203: night,
  rain, streak-1 … streak-1200, splashes`; repeated warnings fold into one line
  (`1,200 nodes (streak-1 … streak-1200): fill defaulted … (set "fill" to
  fill them)`), at most 10 (`+N more warnings`). Structured data keeps every
  row for the person (the app); agents get the listed page.

## Catalog

| tool | does | mutates |
|---|---|---|
| `guide` | Docs on demand: overview, scene model, tools, recipes | no |
| `project` | List, create, open, update, delete projects | yes |
| `scene` | List, create, open, update, duplicate, delete, reorder scenes (shots & stills) | yes |
| `read` | Outline of a scene: ids, types, key props, bounds, animation | no |
| `edit` | Batch of node / key / scene ops | yes |
| `draw` | Insert SVG markup, ink strokes, or generated shapes as nodes | yes |
| `paint` | Raster brush strokes, fills, gradients, clears on a paint layer | yes |
| `animate` | Keyframe presets (move, fade, pop, bob, shake, blink, lipsync, pan, zoom, cycle, spin, typewriter, tether) | yes |
| `render` | See a frame, a region, a node, or a contact sheet of frames | no* |
| `library` | Assets (import images/audio), saved pieces (characters/props), palettes | yes |
| `export` | PNG/JPEG/WebP/SVG stills, GIF/APNG/MP4/WebM animation, frames, sprite sheets, the film | job |
| `job` | List, wait for, cancel export jobs | — |
| `history` | Undo, redo, list changes, checkpoints | yes |
| `review` | Ask the person to review; read their comments | yes |
| `skills` | List and read craft skills; save new ones | yes |
| `ext` | Use tools from external MCP servers the person connected | depends |
| `film` | Shot order, audio clips, subtitles for the whole film | yes |

\* `render` with `save: true` writes a file.

---

### guide

`{ topic? }` — topics: `overview` (default), `scene`, `tools`, `edit`, `paint`,
`animation`, `camera`, `anime`, `painting`, `export`, `skills`, `ext`, `tips`.

### project

```json
{ "action": "list", "offset": 40 }
{ "action": "create", "name": "Sakura Run", "template": "anime", "width": 1920, "height": 1080, "fps": 24, "brief": "logline / style notes" }
{ "action": "open", "id": "sakura-run", "scene": "shot-02" }
{ "action": "info" }
{ "action": "update", "name": "…", "brief": "…", "width": 1920, "height": 1080, "fps": 24, "background": "#fff" }
{ "action": "delete", "id": "sakura-run" }
{ "action": "trash" }
{ "action": "restore", "id": "sakura-run-1764140000000" }
```

Templates: `blank` (one still), `painting` (one 2048×1536 still with a paint
layer, id `paint`, named "Paint 1"), `anime` (a character-sheet still + 3 empty 3 s shots), `storyboard` (6
empty 2 s shots). `create` also opens the project (its first scene) and
returns `{id, name, template, width, height, fps, background, scenes, open}`.
`open` takes an optional `scene` (default: the first). `info` returns settings,
brief, scenes (the first 40, then `… N more: scene {"action":"list",
"project":…,"offset":40}`; data adds `scene_count`), palettes, film, library
and open-review counts. `id` and `project` are interchangeable; both default to
your current project. `list` and `trash` show 40 entries a page (`offset`).

`delete` is for the person only: it moves the project to the workspace trash.
`trash` lists entries; `restore` takes an entry name (or the old id, newest
entry first) and brings the project back under its id.

### scene

```json
{ "action": "list", "offset": 50 }
{ "action": "create", "name": "Rooftop", "kind": "shot", "duration": 72, "width": 1920, "height": 1080, "fps": 24, "background": "#101820", "shot": { "action": "…", "dialogue": "…" }, "after": "shot-01" }
{ "action": "create", "kind": "still", "name": "Title card", "index": 0 }
{ "action": "open", "id": "shot-02" }
{ "action": "update", "id": "shot-02", "set": { "duration": 96, "shot.status": "review" } }
{ "action": "update", "id": "shot-02", "name": "Rooftop", "duration": 96, "shot": { "status": "wip" } }
{ "action": "duplicate", "id": "shot-02", "name": "Rooftop B" }
{ "action": "delete", "id": "shot-02" }
{ "action": "restore", "id": "shot-02" }
{ "action": "reorder", "order": ["shot-01", "shot-03", "shot-02"] }
```

`create` opens the new scene. Size/fps/background default to the project's;
`kind` defaults to `shot` when `duration` or `shot` is given (shots default to
3 s). Ids come from the name, or continue `shot-NN` / `still-NN`; `after` or
`index` place it in the storyboard. `update` sets scene props by path (top-level
`name`, `duration`, … and `shot {}` also work) as one undoable change; values
it already has are no change. `duplicate` deep-copies right after the source.
`delete` is soft (`restore` brings it back). `reorder` takes ids in the new
order; ids left out keep their relative order after them. `id` and `scene` are
interchangeable. `list` returns `{project, scenes: [{id, name, kind, width,
height, fps, duration, status, rev, nodes, order}], current, deleted}` in
storyboard order, 50 a page for agents (`offset`; the text ends with the
`… N more` call). Changes to the list announce `scene.list`. Giving a still a
`duration` over 1 (here or with an `edit` scene op) makes it a shot unless
`kind` is set too: `updated poster: duration, kind` and the warning `poster is
now a shot: stills have one frame; it now plays in the film`. A shorter
`duration` that leaves keys past the end warns as `edit` does (`keys at 12–24
(sun.x, sun.y) are past the end of board (10 frames: 0–9) — lengthen it with
scene {"action":"update","id":"board","duration":25}`).

### read

```json
{ "scene": "shot-01", "target": "hana", "depth": 2, "frame": 12, "full": false, "keys": false }
{ "scene": "shot-01", "targets": ["hana", "sky"] }
{ "scene": "shot-01", "target": "rain", "offset": 40, "limit": 40 }
{ "scene": "shot-01", "depth": 1 }
{ "scene": "shot-01", "target": "camera", "keys": true }
```

Returns a compact outline (see `kaer-core::outline`) with frame-space bounds
(whole px), evaluated at `frame` (shots; clamped with a warning):

```
scene shot-01 "Rooftop" shot 1920×1080 @24fps 72f (3.0s) rev 41 bg #101820 cam 960,540 ×1 · frame 12
- sky (rect) w=1920 h=1080 fill=linear-gradient [0,0 1920×1080]
- hana (group) x=820 y=300 [780,280 360×760] anim: x(3)
  - mouth (group) switch=open of closed|half|open [910,402 40×18]
```

With `target`/`targets` the header is one line, `scene shot-01 rev 41 · frame
12` (the frame on shots only). A node's `"name"` follows its id when it
differs from it. `full: true` lists every prop (and every name); `keys: true`
lists every keyframe (60 per track, then `+N more (frames a–b)`). `depth`
counts the levels shown: `1` = the top-level nodes (or the target and its
children), `2` one level more; groups cut by depth end in `children=N`.

**Budget.** A read stays under about 12 KB. A group of more than 40 children,
or one that no longer fits, prints one summary line instead of its children,
and the top-level list (or a lone target's children) stops with a `… N more`
line; each names the read that lists what it left out, and the last line
counts it:

```
- rain (group) [0,-1 1207×42]
  … 1,200 children: 1,200 path, 1,200 animated; streak-1 … streak-1200 — read {"scene":"shot-01","target":"rain","limit":40}
not shown: 1,200 of 1,205 nodes — each … line names the read that lists them
```

`offset`/`limit` page the top-level nodes, or the children of one `target` (a
target with more than 40 children lists 40 by default); the page ends with
`… N more children of rain (listed 41–80 of 1,200): … — read {…,"offset":80}`,
or `… listed a–b of N …; earlier: read {…}` on the last page. They do not
combine with several `targets`. A read that fits, with no group over 40
children, prints every node as before.

`target: "camera"` (also in `targets`) prints the camera at the frame,
`camera x=960 y=540 zoom=1 rotate=0` plus `anim: zoom(2)`; with `keys`, its
tracks: `camera zoom: 24=1 ease-in-out, 48=1.5`.

Structured output: `{scene: {id, name, kind, width, height, fps, duration,
rev, background}, frame, nodes: [{id, type, name, parent, bounds: [x, y, w, h]
| null}], omitted?, camera?}` — `nodes` are the nodes shown, in outline order;
`omitted` counts those left out; `camera` `{x, y, zoom, rotate}` when targeted.
`full: true` adds `doc` (the evaluated scene JSON, or `{roots, nodes, tracks}`
for `target`/`targets`, or only the shown nodes when the read was cut).

### edit

```json
{ "scene": "shot-01", "expect_rev": 41, "message": "block in the skyline", "ops": [
  { "op": "create", "node": { "id": "sky", "type": "rect", "w": 1920, "h": 1080, "fill": { "type": "linear", "stops": [[0, "#ffb88c"], [1, "#2b1d4d"]] } }, "index": 0 },
  { "op": "create", "parent": "hana", "node": { "type": "group", "name": "mouth", "switch": "closed", "children": [
      { "type": "path", "name": "closed", "d": "M0 0 Q10 3 20 0", "stroke": { "color": "#3a1f1f", "width": 3 } },
      { "type": "ellipse", "name": "open", "rx": 9, "ry": 7, "fill": "#7a2630" } ] } },
  { "op": "update", "target": "sun", "set": { "fill": "#ffcf70", "blur": 2 } },
  { "op": "update", "targets": ["tree-1", "tree-2"], "set": { "opacity": 0.8 } },
  { "op": "delete", "target": "old-sketch" },
  { "op": "move", "target": "hana", "above": "street" },
  { "op": "move", "target": "cloud", "parent": "sky-group", "to": "front" },
  { "op": "group", "targets": ["arm-l", "hand-l"], "name": "left arm", "id": "arm-left" },
  { "op": "ungroup", "target": "temp" },
  { "op": "duplicate", "target": "tree-1", "name": "tree 3", "dx": 240 },
  { "op": "key", "target": "hana", "prop": "x", "frame": 0, "value": 200, "ease": "ease-out" },
  { "op": "keys", "target": "camera", "prop": "zoom", "keys": [{ "frame": 0, "value": 1 }, { "frame": 71, "value": 1.15, "ease": "ease-in-out" }] },
  { "op": "unkey", "target": "hana", "prop": "x", "frame": 0 },
  { "op": "move_key", "target": "hana", "prop": "x", "from": 24, "to": 30 },
  { "op": "scene", "set": { "duration": 96, "background": "#000", "shot.dialogue": "HANA: Now!" } },
  { "op": "align", "targets": ["title"], "to": "center" }
] }
```

Text: `rev 42 · created sky, mouth · changed sun, tree-1 · deleted old-sketch ·
scene: background #000, duration 96 · camera keys` (the parts that apply; a
scene value over 24 chars, multi-line or an object shows only its key, e.g.
`shot.dialogue`, and null reads `none`; with none of these parts the line
reads `1 op` / `N ops`) plus warning lines; a batch that changes nothing reads
`rev 41 (no change)`. Past 12 created ids the line gives the count and runs
(`created 1,203: night, rain, streak-1 … streak-1200, splashes`); identical
per-node warnings fold into one line. A `scene` op giving a still a `duration`
over 1 makes it a shot (warned, as `scene update` does) unless it also sets
`kind`. Keys past the end of the scene, checked against the batch's final
length (also on a batch that changes nothing), give one warning: `keys at
6–24 (sun.x, sun.y) are past the end of board (1 frame) — make it a shot with
scene {"action":"update","id":"board","duration":25}`, or on a shot `a key at
30 (ball.x) is past the end of walk (24 frames: 0–23) — lengthen it with
scene {…}`.

Ids made from a name or type (`create`, `group`, a named `duplicate`) are the
base when free; a clash with a sibling or at the top level counts up
(`tree-2`), a clash elsewhere takes the parent's id as prefix (a part `lamp`
inside group `lamp-2` is `lamp-2-lamp`). `duplicate` copies keep their names;
only ids are renumbered (`sky` → `sky-2`).

After camera keys or camera settings change, a few frames of the changed span (first, last,
every ~12) are checked: `camera shows past the artwork on the left at frames
0–12 (by up to 60 px) — keep camera x ≥ 960 there or widen the artwork`, one
line per side (`zoom in (camera zoom ≥ 1.2)` when both sides show).
Structured: `{rev, txn, noop, created, changed, deleted, scene, warnings,
focus}` (`scene`: the changed scene props as shown, e.g. `["background #101820",
"fps 30"]`; `focus` is the frame-space point of the last created or changed
node).

### draw

Insert vector art in one call. Everything lands in one new group (`name`, under
`parent`, at `index` or `above`/`below` a sibling) — or straight into an
existing group named by `group` (a new name creates it, so repeated calls build
up one line-art group).

```json
{ "scene": "shot-01", "parent": "bg", "name": "skyline", "x": 0, "y": 400,
  "svg": "<svg viewBox='0 0 1920 680'><path d='M0 680V300h120v-80h60…' fill='#1d2433'/></svg>" }
{ "group": "hana-lines", "ink": [ { "points": [[100,200,0.4],[140,210,0.9],[190,260,0.6]], "size": 8, "color": "#1a1a1a", "taper": 0.6 } ] }
{ "shapes": [
  { "kind": "star", "x": 300, "y": 200, "points": 5, "r1": 60, "r2": 26, "fill": "#ffd700" },
  { "kind": "polygon", "x": 500, "y": 200, "sides": 6, "r": 50 },
  { "kind": "burst", "x": 960, "y": 540, "rays": 24, "r1": 120, "r2": 600, "fill": "#fff" },
  { "kind": "speed_lines", "x": 960, "y": 540, "count": 60, "r1": 300, "r2": 1200, "stroke": "#ffffff", "stroke_width": 3 },
  { "kind": "bubble", "x": 1200, "y": 160, "w": 420, "h": 160, "tail": [1100, 330], "text": "Wait for me!", "fill": "#fff", "stroke": "#111" },
  { "kind": "arrow", "from": [100, 100], "to": [400, 300], "width": 6 }
] }
```

- `svg`: any SVG; groups, shapes, paths, text, gradients and transforms become
  editable nodes (shapes become paths). `x`,`y`,`scale` place the result.
  Embedded raster images (`data:` URIs) become project assets — the scene only
  holds their hashes; external files and URLs are never read.
  `text_as_paths: true` outlines all text (needs system fonts). No anonymous
  wrapper groups: an element's transform is baked in and a wrapper's opacity
  (multiplied) and blend move onto it; a group is kept only for a clip,
  several children sharing opacity or blend, or an only child with its own
  blend (`<g opacity="0.5"><rect style="mix-blend-mode:multiply"/></g>` stays
  group > rect).
- `ink`: variable-width brush strokes as filled vector paths — clean line art
  that stays sharp and animatable. Points are `[x, y, pressure 0–1]` in scene px.
  Options: `size`, `color`, `thinning` (0–1, how much pressure narrows),
  `smoothing`, `streamline`, `taper` (0–1 share of the length, or
  `taper_start`/`taper_end` in px), plus path props such as `opacity`, `name`,
  `id`. One path per stroke; `merge: true` puts strokes with the same colour
  and props into one path.
- `shapes`: `star`, `polygon`, `burst`, `speed_lines`, `bubble`
  (`speech`/`oval`/`shout`/`thought`), `arrow`, `ring`, `sparkle`, `heart`,
  `sunburst`; node props (`stroke`, `opacity`, `id`…) pass through. Every
  kind takes `fill` (alias `color`); the line kinds (`arrow`, `speed_lines`)
  also take `stroke` for that colour and `stroke_width` for `width` (or
  `stroke: {color, width}`). Two names for one field must agree. An unknown
  field lists the kind's fields, e.g. `arrow fields: from, to, width, head,
  head_width, bend, double, stroke_width (= width), fill (or color, stroke)`.
- Inside a group, the new group holds svg, then shapes, then ink (top).
  Coordinates are scene px; drawing into a moved group maps them into its space.
- Ids: the new group claims its id (from `name`) before its content. Unnamed
  ink strokes are `<group>-stroke-N`, one past the highest N in use;
  other content takes its id from its name by the `edit` rule (a bubble's
  `body` in group `bubble-2` is `bubble-2-body`).
- Result: `rev 12 · drew 3 ink strokes into new group hana-lines (ids
  hana-lines-stroke-1 … hana-lines-stroke-3) · bounds [96,196,104,70]` (runs of
  3+ numbered ids as `a … b`, at most 8 entries, then `+N more`); data `{rev,
  group, created_group, ids, nodes, bounds, assets, warnings}`.

### paint

Raster painting on a `paint` layer. Coordinates are scene px.

```json
{ "scene": "painting", "layer": "underpaint", "cel": 0, "expect_rev": 12,
  "strokes": [
    { "brush": "round", "color": "#3b5b8a", "size": 120, "opacity": 0.6, "hardness": 0.2,
      "points": [[0, 300], [600, 280], [1200, 320], [2048, 300]] },
    { "brush": "pencil", "color": "#222", "size": 4, "points": [[400,800,0.3],[420,760,0.8],[450,740,0.5]] },
    { "brush": "eraser", "size": 60, "points": [[900, 900], [1000, 950]] } ],
  "fills": [ { "x": 640, "y": 410, "color": "#f2c9a0", "tolerance": 0.15, "expand": 2, "sample": "merged" } ],
  "gradient": { "type": "linear", "stops": [[0, "#ffd9a8"], [1, "#6b5ca5"]], "x1": 0, "y1": 0, "x2": 0, "y2": 1 },
  "clear": false }
```

- `layer` targets a paint layer by id or name (default: the topmost paint
  layer). A name that does not exist, or `new_layer: true`, creates a layer at
  scene size on top, under `parent`, or `above`/`below` a node — in the same
  undo step (`paint`, `paint-2`, … when unnamed).
- `cel` (default: the cel shown at `frame`, default 0) picks the drawing;
  `cel` equal to the number of cels adds a new one. Scene px map through the
  layer's position at `frame`.
- `key: true` also shows that cel from `frame` on, in the same undo step
  (frame-by-frame: one call per drawing). A `cel` track gets a key at `frame`
  (plus a key at 0 holding the old drawing when its first key is after it);
  without one, a shot past frame 0 keys `{0: cel shown now, frame: cel}`, and
  frame 0 or a still sets the layer's `cel`. Nothing when it already shows
  there. Result adds `keyed cel 3 at frame 4` (`set layer cel to 3`, `cel 3
  already shown at frame 4`); data `keyed: {frame, cel}` or null. A key past
  the end of the shot warns with the `scene` update that lengthens it.

```json
{ "layer": "hana", "cel": 3, "frame": 4, "key": true,
  "strokes": [ { "brush": "ink", "size": 5, "points": [[610, 380], [640, 352], [672, 360]] } ] }
```
- Brushes: `round` (soft/hard via `hardness`), `pencil` (grainy, thin), `ink`
  (hard, pressure → size), `marker` (flat, builds to a cap), `airbrush` (very
  soft, low flow), `watercolor` (soft with darker edges), `chalk` (textured),
  `eraser`, `blur` (softens the paint under it). Options: `size`, `opacity`,
  `flow`, `hardness`, `spacing`, `smoothing`, `color`. Pressure is the
  optional third number per point.
- Stroke defaults: `round` brush, `#000000`, size per brush (round 24, pencil
  4, ink 6, marker 20, airbrush 80, watercolor 48, chalk 28, eraser 40, blur
  32).
- `polygons` `[{points, color, opacity, feather}]` fill anti-aliased shapes
  (scene px, closed for you; `feather` px softens the edge).
- `fills` flood-fill from a point. `sample`: `layer` (default) or `merged`
  (fill regions bounded by line art on other layers — the anime cel-paint
  workflow; put flats on a layer *under* the ink: `"below": "ink"`). `tolerance`
  0–1 (default 0.15), `expand` grows the fill (px, default 0; merged 2; max 64)
  so it tucks under lines.
- `gradient` paints a gradient over the layer (or `rect` `[x,y,w,h]` in scene
  px; `units: "user"` for layer px), `clear: true` erases the layer and
  `clear: [x,y,w,h]` a rect.
- Order: clear → gradient → fills → polygons → strokes, or `order`.
- Only 256 px tiles whose pixels changed are stored; undo swaps the old tile
  hashes back. Result: `rev 31 · painted 1 fill, 12 strokes on paint (cel 0) ·
  9 tiles · bounds [14,44 212×112]`; data `{rev, layer, cel, tiles_changed, bounds,
  created, new_cel, size, cached, keyed, warnings}`.

### animate

High-level keyframe presets. Each item adds keys; one call is one undo step.

```json
{ "scene": "shot-01", "items": [
  { "preset": "move", "target": "hana", "from": [200, 600], "to": [900, 600], "start": 0, "end": 30, "ease": "ease-out" },
  { "preset": "fade_in", "target": "title", "start": 0, "end": 12 },
  { "preset": "fade_out", "target": "title", "start": 60, "end": 72 },
  { "preset": "pop", "target": "star", "start": 10, "end": 22 },
  { "preset": "bob", "target": "hana", "amplitude": 6, "period": 24, "start": 0, "end": 72 },
  { "preset": "shake", "target": "camera", "amplitude": 12, "start": 40, "end": 52 },
  { "preset": "blink", "target": "eyes", "open": "open", "closed": "closed", "every": 60, "hold": 3, "start": 0, "end": 120 },
  { "preset": "lipsync", "target": "mouth", "text": "Wait for me!", "start": 24, "end": 60, "shapes": ["closed", "half", "open"] },
  { "preset": "pan", "from": [700, 540], "to": [1200, 540], "start": 0, "end": 72, "ease": "ease-in-out" },
  { "preset": "zoom", "from": 1, "to": 1.3, "start": 0, "end": 72 },
  { "preset": "cycle", "target": "legs", "prop": "switch", "values": ["a", "b", "c", "b"], "every": 3, "start": 0, "end": 72 },
  { "preset": "spin", "target": "wheel", "turns": 2, "start": 0, "end": 48 },
  { "preset": "typewriter", "target": "caption", "text": "Once upon a time", "start": 0, "end": 36 },
  { "preset": "tether", "target": "kite-string", "from": "kite", "to": { "node": "hana", "at": [40, -120] }, "sag": 30 }
] }
```

`cycle` with `prop: "cel"` plays paint cels; `every: 2` animates on twos.
`typewriter` keys the text node's `reveal` linearly from 0 to its character
count (default 2 frames per letter at 24 fps): the whole text is laid out from
the start, so a centred line types on in place. A `text` that differs becomes
the node's text in the same step (a `text` key at `start` when the text is
keyed); an old-style `text` track of growing prefixes is removed. Result
`typewriter caption: reveal 0→16 over 0–36`.
`tether` bakes a path's `d` between two moving ends: `from`/`to` are a node
(anchored at its pivot if set, else the centre of its content box), `{node,
at: [x, y]}` (a point in the node's own px) or `[x, y]` (a fixed point in
scene px, before the camera). It samples every `step` frames (default 1) plus
the last, from `start` (0) to `end` (the rest of the shot), writes linear
`d` keys like `M300 600 Q210 330 120 60` in the path's own space, and drops
samples that stay on the line between their neighbours (a steady pull gives
2 keys). `sag` px (default 0) droops the middle below the chord. It sees keys
earlier items in the same call wrote (move the kite, then tether, in one
call). Result `tether kite-string: d 0–71, 2 keys` plus `hint: tether keys
are baked from where the ends are now; run tether again after changing their
motion (sag is a fixed droop in px)`; it warns when the path has a fill, no
stroke, a rotate/scale about its default pivot, an end with another
`parallax`, or a scale of 0 at some frames.

Stills cannot animate: `unsupported at scene`, hint `make it a shot with a
duration: scene {"action":"update","id":"poster","duration":72}`. An `end`
past the shot is clamped with a warning (`items[0]: end 500 is past the end
of the shot (frames 0–119); clamped to 119 — lengthen it with scene
{…,"duration":501}`); a `start` past it fails at `items[0].start` with that
`scene` update as the hint. A number in `from`/`to` given as text fails with
hint `a plain JSON number, without quotes or units`; other fields fail the
schema check (`"items[0].turns" expects a number, got "2"`).

Result: `rev 14 · move hana: x, y 0–30 · fade_in title: opacity 0–12` (up to
4 items inline, within 160 chars); up to 10 items: `animated 6 items, 9
tracks` plus one `- …` line each; more: `animated 13 items (12 bob, 1 spin),
13 tracks, frames 0–60` and `targets: a, b, … +N more` (8 ids). `blink`
reads `blink eyes: 4 blinks at 23, 61, 98, 140` (6 frames, then `+N more`).
Data `{rev, items, tracks: [{target, prop, keys, first, last}], warnings}`
(`items` lists every item). Keys past the end warn as in `edit`. Camera
presets (`pan`, `zoom`, camera `shake`) check a few frames
of their span and warn per side where the frame shows past the top-level
artwork (as `edit` does). `lipsync` gives a consonant cluster between two
vowels of the same shape its own short shape (closed between e/i/u, half
between a/o; m/b/p always close), so "fireflies" moves instead of holding
half open; still on twos.

### render

```json
{ "scene": "shot-01", "frame": 12, "size": 768, "format": "png", "grid": false }
{ "frames": [0, 12, 24, 36, 48, 60], "size": 1200 }
{ "region": [700, 200, 600, 600], "size": 600 }
{ "target": "hana", "padding": 24 }
{ "targets": ["hana", "kite"], "camera": false }
{ "frame": 30, "onion": true }
{ "frame": 0, "save": true, "size": 1920 }
{ "frame": 12, "sample": [[120, 80], [960, 540]], "image": false }
{ "film": true, "at": [0.5, 4, 9.25] }
```

Returns one image and `frame 12 · 768x432 · rev 44` (plus `saved <path>`).
`sample` (≤ 64 `[x, y]` frame px, one frame) adds a line per point,
`sample 120,80 #1d2433 alpha 1`, and data `samples [{x, y, color, alpha}]`;
`image: false` returns only those. `film: true` draws film frames exactly as
the film export does (shots in storyboard order, subtitles burned in when
on) in one sheet: `frames` are film frames, or `at` gives seconds; text
`film frames … · <w>x<h> · 240f @24fps · subtitles on` plus `- 12 (0.5s):
shot-01 f12 · "subtitle"` per cell; data `{film, frames, cells: [{frame, time,
shot, shot_frame, subtitle}], width, height, format, total_frames, fps,
subtitles, path?}`.
`size` is the longest edge (default 768, max 4096; the returned image is at
most 2048, a saved file is full size). `frames` (≤ 64) renders in parallel into
one contact sheet labelled with frame numbers (`columns` optional). `region`
zooms into frame px; `target`/`targets` frame the union of those nodes' bounds
plus `padding` (default 16). `grid: true` (or a step in px) overlays labelled
coordinates. `onion: true` ghosts the previous and next keyed frames in
red/green. `camera: false` shows the stage without the camera;
`background: false` renders transparent. `save: true` writes a unique file in
`<project>/renders/`. Data: `{scene, frame, rev, width, height, format, view,
scale, grid?, frames?, onion?, path?}`.

### library

```json
{ "action": "list", "kind": "items" }                      // items | assets | palettes (default: all)
{ "action": "list", "kind": "assets", "offset": 40 }
{ "action": "import", "path": "/abs/path/ref.png", "name": "reference" }
{ "action": "import", "url": "https://…/texture.jpg" }
{ "action": "import", "data": "<base64>", "mime": "image/png", "name": "gen-01" }
{ "action": "place_asset", "asset": "<hash>", "x": 100, "y": 100, "w": 800 }
{ "action": "save", "targets": ["hana"], "name": "Hana", "tags": ["character"], "notes": "rig: mouth/eyes switch groups" }
{ "action": "place", "item": "hana", "scene": "shot-02", "x": 760, "y": 850, "scale": 0.55 }
{ "action": "place", "item": "logo", "anchor": "center", "x": 960, "y": 540 }
{ "action": "place", "item": "rooftop-dusk", "scene": "shot-03" }
{ "action": "delete", "item": "hana" }
{ "action": "palette", "name": "Dusk", "colors": ["#ffb88c", { "name": "shadow", "color": "#2b1d4d" }] }
{ "action": "palette_delete", "name": "Dusk" }
```

`import` takes one of `path` (absolute), `url` (http/https only, ≤ 64 MB,
30 s, image/audio/video content types, no cookies; local addresses only for
the person) or `data` (base64 or a `data:` URI). Identical bytes dedupe to the
same hash. A `url` or `data` import that is not an image, audio or video file
is refused before anything is stored (`… is not an image, audio or video file
(<mime>)`). A `path` is resolved first (symlinks, `..`); anything inside the
workspace's `.kaer` folder or Kaer's config folder fails with `denied at
path` (`… is inside Kaer's private folder …, which holds tokens and keys`)
before it is read. `list` shows 40 entries per section
(colours: 24 per palette) and ends a cut section with `… N more (listed 1–40
of N): library {"action":"list","kind":"assets","offset":40}` (with `project`
when the call named one). Items and palettes are matched by exact id first,
then by name in any case.

`place_asset` adds an image node at its natural size (shrunk to fit the
scene) unless `w`/`h`/`scale` say otherwise; `x, y` is its top-left (`anchor`
`origin` or `bbox`, the default) or its centre (`anchor: "center"`). `save`
stores a deep copy of the targets (`target` for one) with their animation and
a thumbnail: `saved item hana "Hana" · 4 nodes · 201x100` (whole px; `list`
rows read the same) plus a `hint:` with the `place` call that puts it back
where it was. Saving the same name again replaces it, while a different name
always gets its own id (`item` names the one to replace).

`place` copies the saved roots straight under `parent` (default top level; no
wrapper group), with their keys. `anchor` says what `x, y` set: `origin`
(default) the first root's own `x, y` at frame 0 (a rig's root sits at its
feet), `bbox` the saved bounds' top-left, `center` their centre (without saved
bounds both act as `origin`). An axis left out keeps its saved position, so a
call without `x, y` puts the piece back where it was saved. `scale`
multiplies each root's scale about its pivot (keys follow). Ids are kept
where free; only taken ones become `mouth-2`…, and names are kept, so name
paths like `/kai/head/mouth` still resolve. Text: `rev 3 · placed kai: root
kai at 760,850 ×0.55 (4 nodes) · bounds [705,640,111,210]` (the root's
resulting scale, left out when 1; `, other roots a, b` for several, 8 then
`+N more`), plus `renamed (ids were taken): mouth→mouth-2, …` only when ids
clashed. Data `{rev, item, root, x, y, scale, scale_y?, anchor, roots,
created, ids, renamed, bounds}`: `x, y` and `scale` are the first root's
results, `ids` maps every old id to its new one, `renamed` only the changed
ones, `bounds` is null for an item saved without bounds. Library and palette
changes emit `project.changed`. `place` and `place_asset` take `expect_rev`
and `message` like `edit`.

### export

```json
{ "kind": "image", "scene": "painting", "format": "png", "size": 2048 }
{ "kind": "gif", "scene": "shot-01", "size": 640, "fps": 12, "loop": true }
{ "kind": "video", "scene": "shot-01", "format": "mp4", "size": 1920 }
{ "kind": "film", "format": "mp4", "size": 1920 }
{ "kind": "frames", "scene": "shot-01", "format": "png", "range": [0, 23] }
{ "kind": "sprite_sheet", "scene": "shot-01", "columns": 8, "size": 256 }
{ "kind": "svg", "scene": "logo" }
{ "wait": 120, "out": "/abs/path/file.mp4" }
```

Kinds: `image` (`png`/`jpeg`/`webp`), `svg` (portable: images inlined as data
URIs), `gif`, `apng`, `video` (`mp4`/`webm`, needs ffmpeg), `film` (all shots
in storyboard order + audio + subtitles, `.srt` and `.vtt` written next to it;
mp4/webm need ffmpeg, without a `format` it falls back to gif), `frames`
(numbered PNGs in a folder), `sprite_sheet`. Default kind: `image` for a
still, `video` for a shot (gif without ffmpeg). `size` is the longest edge
(default: the scene's) or `scale` multiplies it (`2` = 2x; not both); the
result must be 16–8192 px (a `scale` outside it fails naming the scales that
fit, e.g. `use scale 0.03–12.8 here`).
`background: false` exports transparent (png/webp/apng/gif/frames/sheet;
video ignores it with a warning). Returns
`job_3 queued · gif shot-01-gif.gif → <path>` at once; with `wait` (seconds, max 3600)
it blocks and returns `job_3 done · … · 640x360 · 72f 3.00s · 1.2 MB` and the
path. Default output: `<project>/exports/<scene>-<kind>.<ext>`, never
overwriting (`-2`, `-3`, …). `out` is an absolute file or folder; agents may
only write inside the workspace. ffmpeg comes from Settings › Rendering ›
ffmpeg path or `PATH`.

### job

```json
{ "action": "list" }
{ "action": "get", "id": "job_3" }
{ "action": "wait", "id": "job_3", "timeout": 60 }
{ "action": "cancel", "id": "job_3" }
```

`wait` returns when the job finishes or after `timeout` seconds (default 60,
max 3600) with the job still running. A failed job returns its error. `list`
shows 20 jobs a page (`offset`; a `… N more` line names the next call).

### history

```json
{ "action": "list", "scene": "shot-01", "limit": 20 }
{ "action": "list", "author": "me", "before": 480 }
{ "action": "undo" }                    // your own last change in this scene
{ "action": "undo", "id": 482 }         // a specific change (anyone's)
{ "action": "redo" }                    // your own last undo in this scene
{ "action": "checkpoint", "name": "before lighting pass" }
{ "action": "checkpoint", "name": "hana pose", "scene": "shot-02" }
{ "action": "checkpoints" }
{ "action": "restore", "checkpoint": 7 }
```

`list` covers the whole project unless `scene` is given, newest first:
`#41 shot-02 rev 18 · Claude Code · animate hana walk · 2m ago · undone by #45`;
`next` (and `older: before N` in the text) pages back; `limit` defaults to 20
(max 200). Undo and redo are per author. Plain `undo` steps back through your
own changes and never reverts an undo (it says which undo it skipped; `undo
{id}` of that undo brings the change back). Undo and redo refuse with
`conflict` to wipe later changes to the same tiles, props or nodes, naming
them, with the hint to undo those first (newest first) or pass `force: true`
(the result then says `forced over later #38, #41`). A `checkpoint`
snapshots the whole project, or one scene with `scene`.
`restore` brings every scene in it back as one undoable change per scene
(deleted scenes are undeleted, purged ones recreated; scenes newer than the
checkpoint are kept). `checkpoints` takes `limit` (default 20, max 200) and `before`
(an id) like `list`; when older ones remain its first line adds `· N older:
before <id>` (and data `next`).

### review

```json
{ "action": "request", "scene": "shot-01", "frame": 24, "message": "Is the run readable?", "wait": 300 }
{ "action": "list", "status": "pending" }
{ "action": "get", "id": "rv_…", "wait": 120 }
{ "action": "comments", "unread": true }
```

`request` renders the frame (1024 px, stored as an asset) and puts a card in
front of the person. With `wait` (seconds, or `true` = 600; max 1800;
`timeout` is an alias) it
blocks until they approve or ask for changes and returns
`rv_… approved · shot-01 f24 · "…" · after 42s` and their note; on timeout it
says `still pending` (not an error) and how to wait again. `comments` returns
the person's open notes pinned on scenes (`scene` to filter, `resolved: true`
to include done ones); `unread: true` returns only notes this agent has not
seen. `list` and `comments` show 30 a page (`offset`; the `… N more` line
repeats the filters). The person decides, comments, resolves and deletes comments in the app
(`decide`, `comment`, `resolve`, `delete_comment` are person-only).

### skills

```json
{ "action": "list" }
{ "action": "read", "name": "anime-production" }
{ "action": "file", "name": "anime-production", "path": "references/checklist.md" }
{ "action": "create", "name": "neon-signs", "description": "How to paint glowing neon in this studio", "body": "…markdown…" }
{ "action": "create", "name": "house-style", "description": "This film's line weights and palette", "body": "…", "scope": "project" }
```

Skills are folders with a `SKILL.md` (front matter `name`, `description`).
Built-in skills cover the studio, painting, line art & colour, character
design, storyboarding, animation timing, backgrounds, colour scripts, effects
and full anime production. People add their own; agents may save new ones.

- `list` groups skills by source: `builtin`, `user` (the person's, every
  project) and `project` (inside the project folder, `skills/`). A skill of the
  same name in a later group shadows the earlier one. Skills the person turned
  off are hidden from agents. The text describes at most 60 skills, then names
  the rest (`+N more, by name …: a, b, …`; `data` has every row). Rows are
  `{name, title, description, source, enabled, shadowed, tags, files, rev}`
  (`path` for the person). Skill folders that
  cannot load (a broken `SKILL.md`, a folder name that is not a skill name)
  are listed after the skills, the first 5 in text (`+N more`), all in
  `data.problems`: `[{folder, source, error: {code, message, hint, at}}]`.
- `read {name}` returns the `SKILL.md` body and the skill's file list; `file
  {name, path}` returns one reference file (text, up to 1 MB).
- `create` saves a new skill: `scope` `user` (default) or `project`; names are
  lowercase words joined by `-`. Creating over an existing name is a conflict.
- The person edits, deletes, enables, disables, copies and imports skills in
  the app (`update`, `delete`, `enable`, `disable`, `copy`, `import` are
  person-only). Every change emits `skills.changed`. `update {name,
  description?, body?, tags?, rev?}`: with the `rev` of the row it was read
  from, an update fails with `conflict` at `rev` (naming the current rev; hint:
  read the skill again) when `SKILL.md` changed since, so a newer hand edit is
  never overwritten.

### ext

```json
{ "action": "servers" }
{ "action": "tools", "server": "image-gen" }
{ "action": "describe", "server": "image-gen", "tool": "generate" }
{ "action": "call", "server": "image-gen", "tool": "generate", "args": { "prompt": "…" }, "place": { "scene": "bg-01", "x": 0, "y": 0, "w": 1920 } }
```

External MCP servers the person connected in the app (Settings > Connections).

- `server` takes an id, the exact name, or a name that is unique ignoring
  case. Two servers with that name fail with `invalid_argument` (`2 servers
  are named "X"`, hint `pass an id: …`); an unknown one is `not_found` with a
  did-you-mean and the list (`did you mean "textures" (id test-tools)?
  servers: test-tools "textures", …`), or `no servers are connected; the
  person adds them in the app (Connections)`.
- `servers` reads `1 server · 1 ready`, then one line each:
  `test-tools "textures" ready · 3 tools · trusted` (the `"name"` only when it
  is more than the id spelled out), with state `ready`, `connecting`,
  `error: …` or `disabled` (data rows: `{id, name, transport, state, error,
  tools, trusted, enabled}`; command lines, URLs, env and headers stay with
  the person).
  `tools {server?}` lists tool names and one-line descriptions (all ready
  servers when `server` is left out), plus the server's own instructions;
  40 tools a page (`offset`; a `… N more` line names the next call).
  `servers` lists 40 and `describe` 40 args in text (data has them all).
- `describe {server, tool}` returns the input schema; `call` checks `args`
  against it before sending (errors point at `args.<field>`).
- Results: `textures/generate ok` or `textures/generate failed: …` (the
  server's name, or its id when another server shares the name; history and
  call errors use the same label), then the text as it came. Images and audio
  are saved as project assets named after the label and tool
  (`textures-generate`; hashes in the result, the label in data
  `server_name`) and images are shown to the model small.
  With `place {scene, x, y, w | h}` images become image nodes in one commit
  (centred and fitted to the frame by default; the result says the new rev).
- The person adds, edits, removes, enables, disables, restarts, imports,
  trusts and reads logs of servers in the app (person-only actions). In the
  built-in assistant, calls to servers the person has not trusted wait for
  their approval.

### film

```json
{ "action": "get" }
{ "action": "audio_add", "path": "/abs/theme.mp3", "start": 0, "gain_db": -6, "name": "theme" }
{ "action": "audio_update", "id": "au_…", "start": 48, "lane": 1 }
{ "action": "audio_remove", "id": "au_…" }
{ "action": "subtitles", "enabled": true }
{ "action": "subtitles", "dialogue": false, "cues": [{ "start": 0, "end": 48, "text": "Long ago…" }] }
{ "action": "audio_levels", "scene": "shot-02" }
{ "action": "audio_levels", "from": 2000, "to": 2400 }
```

`get` returns the plan: shots in order with start frames and durations, total
runtime, audio clips (lane, start, gain) and subtitle state. Audio `start` and
cue `start`/`end` are film frames at the project fps. Cues come from each
shot's dialogue (one line per cue, spread over the shot; `dialogue: false`
turns that off) plus explicit `cues`. `enabled: true` burns them into the
export; `.srt`/`.vtt` files are written with every film export. Reorder shots
with `scene {action:"reorder"}`; export with `export {kind:"film"}`.

`get` data: `subtitles {enabled, dialogue, cues, dialogue_cues, explicit:
[{start, end, text}], planned: [{start, end, text, source, shot}]}`.
`explicit` is what `subtitles` stored; `planned` is every cue the export shows,
in time order: `source` `"dialogue"` (timed from the shot's dialogue, speaker
labels dropped) or `"explicit"`, `shot` the shot it starts in (`null` past
the end), frames as for `cues` (at most 2,000; `planned_more` counts the rest).
An `audio_add` with a path or asset that is not audio fails with
`invalid_argument` at `path`/`asset` before it is recorded in the project
(a path whose name is not audio, before it is read); a `path` inside
the workspace's `.kaer` folder or Kaer's config folder is `denied` (as for
`library import`).

`audio_levels {scene?, from?, to?}` measures the film's mixed audio (every
clip at its start, offset, duration and gain, as the export mixes it): the RMS
loudness of each frame on a 60 dB scale, 0 (silent) to 1 (full scale). Without
`scene`, frames are film frames; with a shot, its own frames at its fps. `to`
is exclusive (default: the end); at most 2,000 frames per call, then a
`N more: film {"action":"audio_levels",…,"from":2000}` line that is the next
call. Text has one line per second (`0:02 f48 85 85 …`, two-digit levels) and
the peak; data is `{fps, from, to, scene, levels, next}`.
Mouths open where levels rise; beats sit on peaks. WAV (PCM or float) is read
directly; other formats need the ffmpeg the export uses.
