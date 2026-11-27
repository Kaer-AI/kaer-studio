---
name: kaer-studio-basics
description: Start here. How to work in Kaer Studio as an agent - context, reading outlines, batched edits, expect_rev, ids and coordinates, the render-check loop, library reuse, reviews, history and exporting - with a 10-step first-piece walkthrough.
tags: [basics, workflow, tools]
---

# Kaer Studio basics

Kaer Studio is a scene editor you drive with a small tool catalog. Everything is
a **scene** (a still or a timed shot) holding a tree of **nodes**, optional
keyframe **tracks** and a **camera**. You change scenes with `edit`, `draw`,
`paint` and `animate`, and you look at them with `read` (text) and `render`
(pixels). Work in short loops: change, look, fix.

## 1. Know where you are

Every call runs against your current project and scene. Start a session with:

```json
{ "action": "info" }
```

That is `project`; it returns size, fps, brief, scenes, palettes and film
summary. Then `scene {"action":"list"}` and open what you need. If the person
has something open in the app you start there; do not switch away from it
without a reason. Pass `scene` explicitly in calls when you juggle several.

Read the brief before drawing anything. If there is no brief and the request is
vague, write one with `project {"action":"update","brief":"…"}` after asking or
deciding: subject, mood, palette, format, length.

`guide` gives short docs on demand (`overview`, `scene`, `edit`, `paint`,
`animation`, `camera`, `anime`, `export`, `tips`). Use it when unsure of a
shape instead of guessing.

## 2. Read before you write

```json
{ "scene": "shot-01", "depth": 2 }
```

That is `read`. The outline lists one node per line, bottom to top, with id,
type, key props, frame-space bounds `[x,y w×h]` and animation summaries.
Use `target` to zoom into a subtree, `frame` to see animated values at a frame,
`keys: true` to list keyframes, `full: true` for every prop. Re-read after
another agent or the person has been working (the `rev` will have moved).

## 3. Coordinates and units

- Pixels; origin at the top-left of the frame; **+x right, +y down**.
- Angles in **degrees, clockwise**.
- Frames are **0-based**: `duration: 72` at 24 fps plays frames 0-71 (3 s).
- `x`,`y` place a node's local origin; rotation and scale happen around `pivot`
  (local px, default geometry centre). Ellipses are centred on their origin;
  rects and images start at their top-left.
- Colours are CSS strings: `#rrggbb`, `#rrggbbaa`, `rgb()`, `hsl()`, names.

## 4. Batch your changes

`edit`, `draw`, `paint` and `animate` take arrays. **One call = one undo step =
one revision.** Build a whole background, a whole character or a whole pass of
keys in one call. A batch is atomic: if `ops[3]` is wrong nothing applies and
the error names `ops[3]` with a hint. Fix that item and resend the batch.

```json
{ "scene": "poster", "message": "block in sky, sun and ground", "ops": [
  { "op": "create", "node": { "id": "sky", "type": "rect", "w": 1920, "h": 1080, "fill": { "type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#ffb88c"], [1, "#2b1d4d"]] } }, "index": 0 },
  { "op": "create", "node": { "id": "sun", "type": "ellipse", "x": 1400, "y": 640, "rx": 110, "ry": 110, "fill": "#ffd27a", "blur": 3 } },
  { "op": "create", "node": { "id": "ground", "type": "rect", "y": 760, "w": 1920, "h": 320, "fill": "#1d2433" } }
] }
```

Always give a short `message`; it is what people see in history.

## 5. Concurrency: expect_rev

Several agents and the person may edit the same scene. Every outline and result
carries `rev`. Pass `expect_rev` on mutating calls when your plan depends on
what you read. On `conflict` the error carries the current revision: re-`read`,
adjust your plan, resend. Never blindly retry the same batch without reading.

## 6. Ids and names

- Choose ids yourself for anything you will touch again: `sky`, `hana`,
  `hana-head`, `bg-far-hills`. Ids are stable, unique per scene, `[A-Za-z0-9_-]`.
- Without an id one is made from `name` (`"Hana head"` gives `hana-head`); a
  clash with a sibling counts up (`hana-head-2`), a clash deeper takes the
  parent's id as prefix.
- Targets accept an id, a name path from the top (`/hana/head/mouth`) or a name
  that is unique in the scene (`mouth`). Paths are how you aim at parts of a
  placed character whose ids were taken in that scene and renamed.
- Group related parts (`bg`, `mid`, `fg`, `hana`) so you can move, hide and
  parallax them together.

## 7. The render-check loop

Never make more than one or two batches without looking.

```json
{ "scene": "poster", "frame": 0, "size": 768 }
```

That is `render`. Defaults are cheap (768 px). Check composition, values and
silhouettes at this size; detail problems are rarely what is wrong. Then:

- `grid: true` overlays labelled coordinates: use it before placing things
  precisely, instead of guessing pixel positions.
- `region: [x, y, w, h]` with `size: 768` zooms on a face or a hand.
- `target: "hana"` frames one node with padding.
- `frames: [0, 12, 24, 36, 48, 60]` renders a labelled contact sheet of an
  animation: the fastest way to check motion, poses and continuity.
- `onion: true` shows previous/next keyed frames in red/green for spacing.

Squint test: render at `size: 256`. If the read is muddy at 256 px it is
muddy at any size; fix values and shapes before detail.

## 8. Library reuse

Save anything you will reuse (characters, props, background pieces) and place
copies instead of rebuilding:

```json
{ "action": "save", "targets": ["hana"], "name": "Hana", "tags": ["character", "rigged"], "notes": "mouth: closed|half|open|wide|smile; eyes: open|half|closed" }

{ "action": "place", "item": "hana", "scene": "shot-02", "x": 400, "y": 900 }
```

`x`, `y` is where the piece's root origin goes (a rig built around its feet
stands there); `"anchor": "center"` or `"bbox"` aims the saved bounds instead,
and leaving `x`, `y` out keeps the saved position (`save`'s hint gives that
call). Ids are kept unless the scene already uses them; a `renamed` line lists
any that changed. Save palettes with
`{"action":"palette","name":"Dusk","colors":[…]}` and reuse their hex values in
every shot so colour stays consistent.

## 9. Ask the person

Use `review` at decision points (look approved, board approved, final cut), not
for every small step:

```json
{ "action": "request", "scene": "shot-01", "frame": 24, "message": "Key pose for the jump. Is the anticipation strong enough?", "wait": 300 }
```

With `wait` you get their decision and note back. Read pinned notes with
`{"action":"comments","unread":true}` at the start of a session and before
final export.

## 10. History and checkpoints

```json
{ "action": "checkpoint", "name": "before lighting pass" }

{ "action": "undo" }

{ "action": "list", "scene": "shot-01", "limit": 20 }
```

`undo` reverts your own last change in the scene (never someone else's unless
you pass an `id`). Checkpoint before risky passes (relighting, re-timing a whole
shot); `restore` goes back. Undo is itself a new revision, so history stays
readable and attributable.

## 11. Exporting

```json
{ "kind": "image", "scene": "poster", "format": "png", "size": 2048, "wait": 120 }

{ "kind": "gif", "scene": "shot-01", "size": 640, "fps": 12, "loop": true, "wait": 120 }

{ "kind": "film", "format": "mp4", "size": 1920, "wait": 600 }
```

Exports run as jobs; `wait` blocks and returns the file path. MP4/WebM need
ffmpeg, and `project info` says whether it is ready: without it a `video` or
mp4/webm `film` export fails with an `unsupported` error that says so; export
`gif`, `apng` or `frames` instead (a `film` with no `format` falls back to GIF
by itself).

## First piece: 10 steps

A 1920×1080 poster "lighthouse at dusk" from nothing.

1. `project {"action":"create","name":"Lighthouse","template":"blank","width":1920,"height":1080,"brief":"Lonely lighthouse at dusk, warm light against cold sea, calm mood"}`.
2. `read` the starting scene to learn its id, size and background.
3. Plan in three depth bands: sky (back), sea + cliff (middle), lighthouse
   (focal point, right third). Write ids before drawing: `sky`, `sea`,
   `cliff`, `tower`, `beam`.
4. One `edit` batch blocks every big shape in flat values: sky gradient,
   sea rect, cliff path, tower rect. No detail.
5. `render` at 768 with `grid: true`. Check that the tower sits near the right
   third (x around 1280) and the horizon is not dead centre (y around 600-700).
6. Fix placement with `update` ops in one batch. Render at 256 for the squint
   test: tower must read as the darkest-against-lightest contrast.
7. Light pass: `sun` glow ellipse with `blur`, a `beam` path with
   `"blend": "screen"` and partial `opacity`, warm window. Render again.
8. Detail pass only where the eye goes (tower top, rocks near it). Leave the
   corners simple.
9. `review {"action":"request", …}` with a question you actually need answered.
10. Apply the note, then `export` PNG at full size and report the path.

## Common failure modes

- Many tiny calls: slow, floods history. Batch per pass.
- Drawing without reading: duplicate ids, wrong parents, editing the wrong scene.
- Never rendering: wrong coordinates (remember +y is down), shapes off frame,
  ellipses placed by their corner instead of centre.
- Detail before values: renders look busy but flat. Block in first.
- Forgetting fills: a shape with a `stroke` and no `fill` gets no fill; one
  with neither is black.
- Animating the wrong prop: `scale` sets both axes; use `scale_x`/`scale_y`
  for squash and stretch.
- Ignoring `warnings` in results: they often explain why something looks off.

## Where to go next

- `painting` for raster painting with the `paint` tool.
- `line-art-and-color` for anime cel line art and flats.
- `character-design` for designing and rigging characters.
- `storyboarding`, `animation-timing`, `backgrounds`, `effects`,
  `color-scripting` for shots.
- `anime-production` for the whole pipeline of a short film.
