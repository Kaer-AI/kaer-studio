---
name: line-art-and-color
description: Anime cel workflow - low-opacity sketch, clean vector line art with draw ink (size, thinning, taper), flats under the ink with merged-sample fills and expand, one-tone multiply shadows, screen highlights, colour holds and character palettes.
tags: [anime, line-art, ink, cel, color, flats]
---

# Line art and colour (anime cel workflow)

The classic cel stack, bottom to top:

```
sketch       paint layer, opacity 0.3 (hidden when inking is done)
flats        paint layer: one flat colour per region, UNDER the ink
shade        group, blend multiply: one-tone cel shadows, clipped to the flats
highlights   paint layer, blend screen: small hard shines
ink          group of vector ink strokes (draw ink), always on top
```

Flats go under the ink so fills can tuck under the lines (`expand`) and the
anti-aliased line edges never show gaps. Ink stays vector: sharp at any size,
editable, animatable.

## 1. Set up the stack

```json
{ "scene": "hana-sheet", "message": "cel layer stack", "ops": [
  { "op": "create", "node": { "id": "sketch", "type": "paint", "opacity": 0.3 } },
  { "op": "create", "node": { "id": "flats", "type": "paint" } },
  { "op": "create", "node": { "id": "shadows", "type": "paint" } },
  { "op": "create", "node": { "id": "highlights", "type": "paint", "blend": "screen" } },
  { "op": "create", "node": { "id": "ink", "type": "group", "children": [] } }
] }
```

Paint layers default to the scene size. `shadows` is painted in step 5 and
then wrapped in a `shade` group that clips it to the flats.

## 2. Sketch

Rough, fast, light. Use `pencil` 3-5 px or `round` 4-8 px with hardness 0.8,
in a non-black colour (blue `#4a7bd0` or red `#d05a4a`) so the ink is easy to
tell apart. Start with construction: head circle, centre line, eye line, then
gesture line of the body. 20-40 strokes is enough.

```json
{ "scene": "hana-sheet", "layer": "sketch",
  "strokes": [
    { "brush": "pencil", "color": "#4a7bd0", "size": 4, "points": [[880, 300], [862, 370], [880, 450], [960, 500], [1040, 450], [1058, 370], [1040, 300], [960, 262], [880, 300]] },
    { "brush": "pencil", "color": "#4a7bd0", "size": 3, "points": [[960, 262], [962, 380], [960, 500]] },
    { "brush": "pencil", "color": "#4a7bd0", "size": 3, "points": [[870, 395], [960, 400], [1050, 395]] }
  ] }
```

Render at 768 and fix proportions now, while it is cheap.

## 3. Clean line art with ink

`draw` with `ink` turns pressure strokes into filled vector paths. Settings for
a character about 800 px tall in a 1920 × 1080 frame:

| line | size | thinning | taper |
|---|---|---|---|
| outer silhouette | 6-8 | 0.5 | 0.6 |
| inner forms (jaw, folds, hair clumps) | 3-5 | 0.6 | 0.7 |
| details (lashes, hair strands, creases) | 2-3 | 0.7 | 0.8 |
| eyes upper lash line | 6-9 | 0.4 | 0.5 |

- Line colour: very dark, slightly warm or tinted (`#2b2233`), not pure black.
- Pressure: start and end strokes light (0.2-0.4), press in the middle (0.8-1).
  That plus `taper` gives the swelling anime line.
- **Thick outside, thin inside**: silhouettes heavier than interior lines.
- **Close every region** that will get a flat colour. Overlap stroke ends by
  4-6 px at joints; gaps of 2 px or more leak fills.
- 6-15 points per stroke, along the curve, evenly spaced.

```json
{ "scene": "hana-sheet", "parent": "ink", "name": "face",
  "ink": [
    { "points": [[884, 300, 0.3], [864, 366, 0.8], [874, 438, 1], [912, 484, 0.8], [962, 502, 0.4]], "size": 7, "color": "#2b2233", "thinning": 0.5, "taper": 0.6 },
    { "points": [[1036, 300, 0.3], [1056, 366, 0.8], [1046, 438, 1], [1008, 484, 0.8], [958, 502, 0.4]], "size": 7, "color": "#2b2233", "thinning": 0.5, "taper": 0.6 },
    { "points": [[900, 392, 0.3], [922, 382, 0.9], [946, 386, 0.6]], "size": 8, "color": "#2b2233", "thinning": 0.4, "taper": 0.5 },
    { "points": [[974, 386, 0.6], [998, 382, 0.9], [1020, 392, 0.3]], "size": 8, "color": "#2b2233", "thinning": 0.4, "taper": 0.5 },
    { "points": [[948, 462, 0.3], [960, 466, 0.7], [972, 462, 0.3]], "size": 3, "color": "#2b2233", "thinning": 0.7, "taper": 0.8 }
  ] }
```

Group ink by part (`face`, `hair`, `body`, `arm-l`), one `draw` call per part,
so parts can be rigged later (see `character-design`). The call above makes
group `face` with strokes `face-stroke-1` … `face-stroke-5`; give a stroke a
`name` (`"name": "jaw"`) when you will aim at it later. Hide the sketch when the
ink is complete:
`edit {"ops":[{"op":"update","target":"sketch","set":{"visible":false}}]}`.

## 4. Flats (fills under the ink)

`paint` `fills` with `"sample": "merged"` flood-fills a region bounded by the
line art on other layers, and writes the colour into the target layer.

```json
{ "scene": "hana-sheet", "layer": "flats",
  "fills": [
    { "x": 960, "y": 430, "color": "#f8dccb", "tolerance": 0.15, "expand": 2, "sample": "merged" },
    { "x": 960, "y": 280, "color": "#3d3a6b", "tolerance": 0.15, "expand": 2, "sample": "merged" },
    { "x": 960, "y": 620, "color": "#e9eef7", "tolerance": 0.15, "expand": 2, "sample": "merged" },
    { "x": 960, "y": 700, "color": "#c0392b", "tolerance": 0.15, "expand": 2, "sample": "merged" }
  ] }
```

- Click points must be inside the region, at least 5 px from any line. Use
  `render {"grid": true}` or the `read` bounds to pick them.
- `tolerance` 0.1-0.2; higher swallows soft line edges, lower leaves halos.
- `expand` 2-3 px tucks the colour under the line so no white fringe shows.
- Hide the sketch first: with `sample: "merged"` its lines also bound fills.
- A **leak** (colour flooding the background or a neighbour) means a gap in
  the ink. Undo the paint call (`history {"action":"undo"}`), find the gap with
  `render {"region": […], "size": 600}`, close it with a short ink stroke,
  fill again.
- Tiny regions (eye highlights, buttons) are faster with a small hard `round`
  stroke than with a fill.

## 5. One-tone cel shadows

Anime shading uses **one shadow tone** multiplied over every flat. That keeps
all materials lit by the same light. Typical multiply colours: day
`#c9bce6`, sunset `#c49ab4`, night `#7d86c0`, warm interior `#d9b8a0`.

Paint shadow shapes with a hard brush (`round`, hardness 1) or with merged fills
inside colour-hold lines (below). Decide the light direction first (example:
key light from the upper left), then put shadow on the opposite side of each
form, under the chin, under the hair fringe, inside folds.

```json
{ "scene": "hana-sheet", "layer": "shadows",
  "strokes": [
    { "brush": "round", "color": "#c9bce6", "size": 40, "hardness": 1, "points": [[1030, 330], [1040, 400], [1020, 460], [980, 490]] },
    { "brush": "round", "color": "#c9bce6", "size": 26, "hardness": 1, "points": [[900, 498], [960, 512], [1020, 498]] }
  ] }
```

Then clip the shadows to the flats and multiply the whole group (blend on the
group, not inside it, because a masked group is composited on its own):

```json
{ "scene": "hana-sheet", "message": "clip shadows to flats", "ops": [
  { "op": "duplicate", "target": "flats", "id": "flats-mask", "name": "flats mask" },
  { "op": "move", "target": "shadows", "above": "flats-mask" },
  { "op": "group", "targets": ["flats-mask", "shadows"], "name": "shade", "id": "shade" },
  { "op": "update", "target": "shade", "set": { "mask": true, "blend": "multiply" } },
  { "op": "move", "target": "shade", "below": "highlights" }
] }
```

The first child (`flats-mask`) masks the rest by its alpha, so stray shadow
strokes outside the character disappear. Redo the mask copy if the flats change.

## 6. Highlights

Small, hard, few: hair band (a broken arc across the hair following the head
curve), eye shines (two per eye: a big one at the top on the light side, a
small one opposite), lip and nose tip, metal and glass edges.

```json
{ "scene": "hana-sheet", "layer": "highlights",
  "strokes": [
    { "brush": "round", "color": "#fff4dc", "size": 10, "hardness": 1, "points": [[900, 262], [930, 250], [962, 246]] },
    { "brush": "round", "color": "#ffffff", "size": 9, "hardness": 1, "points": [[916, 396], [917, 397]] },
    { "brush": "round", "color": "#ffffff", "size": 9, "hardness": 1, "points": [[990, 396], [991, 397]] }
  ] }
```

Screen with a warm off-white keeps the highlight inside the local colour. Keep
the highlights layer below `ink` so lines stay crisp on top.

## 7. Colour holds

A colour hold is a line drawn in a colour instead of black: it bounds a shadow
or highlight region without a visible black line. Draw holds with `ink` in the
shadow tone (or the flat colour) into a separate `holds` group under `ink`, then
fill between them with merged fills on the shadow layer. Typical holds: the
shadow edge on a face, the edge of a hair highlight band, soft folds in fabric.
Delete or hide the hold group afterwards only if it stays visible as a seam.

## 8. Palettes

Save one palette per character with named slots, and reuse the exact hex values
in every shot:

```json
{ "action": "palette", "name": "Hana", "colors": [
  { "name": "line", "color": "#2b2233" },
  { "name": "skin", "color": "#f8dccb" },
  { "name": "hair", "color": "#3d3a6b" },
  { "name": "eyes", "color": "#5b8bd9" },
  { "name": "shirt", "color": "#e9eef7" },
  { "name": "skirt", "color": "#c0392b" },
  { "name": "shade-day", "color": "#c9bce6" },
  { "name": "shine", "color": "#fff4dc" }
] }
```

Rules: limit a character to 5-7 base colours; one saturated accent; skin a
little warmer and lighter than you think; hair and clothes separate clearly in
value (check the flats in a greyscale-ish render at 256 px).

## Checks

1. Render at 768: every region filled, no white fringes along lines.
2. `render {"region": [x, y, 400, 400], "size": 800}` on the face and hands:
   no leaks, line weight thick outside, thin inside.
3. Hide `shade` and `highlights` (`visible: false`): the flats alone must read.
4. One light direction across shadows and highlights.

## Common failure modes

- Flats above the ink: lines look thin and fringed. Move `flats` below `ink`.
- Fill leaks: open line ends. Close gaps, then refill.
- Sketch layer visible during fills: its lines split regions oddly.
- Shadows with many tones: looks painterly, not cel. One tone per lighting setup.
- Pure black lines and pure white highlights everywhere: harsh. Tint both.
- Ink strokes with uniform pressure: lifeless. Vary pressure 0.3 to 1.

See `references/cel-shading.md` for shadow shape design and lighting setups.
