---
name: painting
description: Raster painting with the paint tool - thumbnails, value block-in, colour, form, edges and detail; brush choice and sizes for a 2048 px canvas; a layer plan with blend-mode glazes; lighting, atmosphere and a critique loop, with a full dusk-landscape example.
tags: [painting, paint, brushes, lighting, color]
---

# Painting

Paint like a painter, not a printer: big shapes and values first, colour
second, edges and detail last. Every pass is one `paint` call per layer (one
undo step), followed by a small `render`.

## Order of work

1. **Thumbnails** - 3 compositions as flat value shapes, judged at 256 px.
2. **Value block-in** - 3-4 values over the whole canvas, no detail.
3. **Colour** - hue and temperature over the values (keep the values).
4. **Form** - light side, shadow side, core shadow, reflected light.
5. **Edges** - hard where the eye should go, soft and lost elsewhere.
6. **Detail** - only near the focal point; texture last.
7. **Glazes** - unify colour and light with blend-mode layers.

Do not skip to step 6. A painting with good values and bad detail reads; a
painting with good detail and bad values does not.

## Layer plan

Create the layers once, in one `edit`, bottom to top. Paint layers are nodes, so
`blend` and `opacity` work on them like on anything else.

```json
{ "scene": "painting", "message": "layer plan", "ops": [
  { "op": "create", "node": { "id": "underpaint", "type": "paint", "w": 2048, "h": 1536 }, "index": 0 },
  { "op": "create", "node": { "id": "forms", "type": "paint", "w": 2048, "h": 1536 } },
  { "op": "create", "node": { "id": "details", "type": "paint", "w": 2048, "h": 1536 } },
  { "op": "create", "node": { "id": "shadow-glaze", "type": "paint", "w": 2048, "h": 1536, "blend": "multiply", "opacity": 0.6 } },
  { "op": "create", "node": { "id": "light-glaze", "type": "paint", "w": 2048, "h": 1536, "blend": "screen", "opacity": 0.7 } }
] }
```

| layer | holds | typical tools |
|---|---|---|
| `underpaint` | sky gradient, big value masses | `gradient`, round 150-400 |
| `forms` | planes of light and shadow | round 40-150, hardness 0.4-0.7 |
| `details` | edges, accents, texture | round/ink 3-20, pencil 2-6, chalk |
| `shadow-glaze` (multiply) | cool shadow tint, darkening corners | airbrush 300-800, opacity 0.2-0.5 |
| `light-glaze` (screen) | glows, sun bloom, rim light | airbrush 200-600, opacity 0.2-0.5 |

Other useful modes on glaze layers: `overlay` (boost contrast and saturation in
the mid-tones), `color` (recolour without changing values), `soft-light`
(gentle lift or drop). Keep glaze layer `opacity` between 0.3 and 0.8 and tune
it with `edit update` instead of repainting.

## Brushes and sizes (2048 × 1536 canvas)

| brush | use for | size px | other settings |
|---|---|---|---|
| `round` soft | block-in, gradients of light | 150-400 | hardness 0.1-0.3, opacity 0.5-0.8 |
| `round` firm | planes, shapes | 30-150 | hardness 0.6-0.9 |
| `airbrush` | atmosphere, glows, glazes | 200-800 | opacity 0.1-0.35 |
| `watercolor` | clouds, soft washes | 80-250 | opacity 0.3-0.6 |
| `chalk` | rock, bark, ground texture | 20-80 | opacity 0.4-0.8 |
| `marker` | graphic flat shapes | 20-120 | builds up to its cap |
| `pencil` | grass, hair strands, sketch | 2-6 | pressure as 3rd point value |
| `ink` | crisp silhouettes, branches | 3-20 | pressure drives width |
| `eraser` | cut back shapes, carve edges | any | hardness controls edge |

Scale linearly for other canvas sizes (a 1024 px canvas uses half the sizes).
Points are scene px; the optional third number is pressure 0-1. Use 4-12
points per stroke; more points do not make better strokes, `smoothing` does.

## Values first

Decide the value plan before any colour: what is lightest (usually the light
source or the focal point), what is darkest (usually the nearest foreground
shape), and keep everything else in 2 middle values. Paint the block-in in
near-greys or a single hue so you are judging value only.

Check with a 256 px render: the focal point must be the strongest value
contrast in the picture. If two areas compete, darken or lighten the loser.

## Colour rules

- One dominant light colour. Warm light gives cool shadows and the reverse.
- Shadows: darker, shifted toward the ambient (sky) colour, slightly less
  saturated than the light side. Do not paint shadows with black or grey.
- Keep a dominant hue family (60%), a secondary (30%), an accent (10%). The
  accent goes at the focal point.
- Saturation peaks at the edge between light and shadow (the terminator), not in
  the lights.
- Reuse a saved palette (`library {"action":"list","kind":"palettes"}`); save a
  new one once a painting works.

## Form and lighting

Every form has: light side, half-tone, core shadow (darkest band right at the
terminator), reflected light (never as bright as the half-tone), cast shadow
(hard near the contact point, softer and lighter further away). Ambient
occlusion: darkest accents where forms touch (feet on ground, rock on rock).

## Atmospheric perspective

Each step back in depth: value moves 10-15% toward the sky value, saturation
drops about 20%, contrast and edge hardness drop, hue shifts toward the sky
colour. The nearest layer keeps the darkest darks and the hardest edges.

## Edges

- Hard edges: focal point, silhouettes in front, cast shadow near contact.
- Soft edges: turning forms, distant shapes, out-of-focus areas.
- Lost edges: where two similar values meet; let them merge.
Soften with a big low-opacity `airbrush` stroke along the edge, or erase with a
soft `eraser` (hardness 0.1). Sharpen with a small hard `round` or `ink`.

## Worked example: dusk landscape

Template `painting` gives a 2048 × 1536 still; read it to learn its id (shown
here as `painting`). Create the layer plan above first.

Pass 1, sky and value masses on `underpaint` (gradient then strokes; the order
inside one call is clear, gradient, fills, strokes):

```json
{ "scene": "painting", "layer": "underpaint",
  "gradient": { "type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#2e3266"], [0.45, "#8d6aa0"], [0.62, "#f29d7a"], [0.7, "#ffcf94"], [1, "#2a2438"]] },
  "strokes": [
    { "brush": "round", "color": "#8a7aa8", "size": 180, "opacity": 0.85, "hardness": 0.3,
      "points": [[0, 980], [320, 930], [700, 960], [1050, 905], [1450, 950], [1800, 915], [2048, 940]] },
    { "brush": "round", "color": "#5a4b78", "size": 240, "opacity": 0.9, "hardness": 0.4,
      "points": [[0, 1130], [400, 1080], [820, 1120], [1240, 1060], [1650, 1110], [2048, 1080]] },
    { "brush": "round", "color": "#251e36", "size": 360, "opacity": 1, "hardness": 0.5,
      "points": [[0, 1400], [500, 1340], [1000, 1390], [1500, 1330], [2048, 1380]] },
    { "brush": "round", "color": "#1b1628", "size": 300, "opacity": 1, "hardness": 0.5,
      "points": [[0, 1536], [1024, 1520], [2048, 1536]] }
  ] }
```

Render at 512 and check: four clear bands, sky lightest near the horizon,
foreground darkest. If the far hills are as dark as the middle ones, lighten
them toward the sky now.

Pass 2, the sun and planes of the middle ground on `forms`:

```json
{ "scene": "painting", "layer": "forms",
  "strokes": [
    { "brush": "round", "color": "#fff3d1", "size": 150, "opacity": 1, "hardness": 0.95, "points": [[1460, 840], [1462, 841]] },
    { "brush": "round", "color": "#b48aa0", "size": 60, "opacity": 0.6, "hardness": 0.7,
      "points": [[1100, 905], [1250, 925], [1400, 940], [1600, 930]] },
    { "brush": "round", "color": "#6e5684", "size": 50, "opacity": 0.7, "hardness": 0.7,
      "points": [[1150, 1065], [1350, 1080], [1550, 1095], [1750, 1100]] },
    { "brush": "watercolor", "color": "#f7b48a", "size": 140, "opacity": 0.45,
      "points": [[200, 420], [520, 380], [860, 410], [1160, 370]] },
    { "brush": "watercolor", "color": "#c27f98", "size": 110, "opacity": 0.4,
      "points": [[1300, 300], [1600, 270], [1900, 310]] }
  ] }
```

The lit planes face the sun (right), so the light colour sits on the right
flanks of the hills. Clouds take the sky's colours, brighter on the sun side.

Pass 3, detail only near the focal point on `details`: a lone tree silhouette
on the middle ridge, grass against the sky, a path that leads the eye in.

```json
{ "scene": "painting", "layer": "details",
  "strokes": [
    { "brush": "ink", "color": "#1d1729", "size": 14, "points": [[1310, 1070, 1], [1312, 990, 0.8], [1318, 930, 0.5]] },
    { "brush": "ink", "color": "#1d1729", "size": 6, "points": [[1316, 960, 0.7], [1350, 935, 0.5], [1380, 925, 0.2]] },
    { "brush": "ink", "color": "#1d1729", "size": 6, "points": [[1314, 980, 0.7], [1280, 950, 0.5], [1255, 942, 0.2]] },
    { "brush": "round", "color": "#2b2340", "size": 70, "opacity": 0.95, "hardness": 0.8, "points": [[1290, 925], [1340, 905], [1380, 918]] },
    { "brush": "pencil", "color": "#120e1c", "size": 3, "points": [[180, 1330, 0.9], [186, 1290, 0.6], [194, 1262, 0.2]] },
    { "brush": "pencil", "color": "#120e1c", "size": 3, "points": [[210, 1335, 0.9], [214, 1300, 0.6], [226, 1276, 0.2]] },
    { "brush": "chalk", "color": "#3b3050", "size": 40, "opacity": 0.7,
      "points": [[620, 1536], [760, 1430], [900, 1370], [1080, 1320], [1240, 1260]] }
  ] }
```

Pass 4, glazes: a cool multiply into the foreground corners, a warm screen
bloom around the sun.

```json
{ "scene": "painting", "layer": "shadow-glaze",
  "strokes": [
    { "brush": "airbrush", "color": "#6a5a9a", "size": 700, "opacity": 0.35, "points": [[0, 1536], [300, 1450], [0, 1200]] },
    { "brush": "airbrush", "color": "#6a5a9a", "size": 600, "opacity": 0.3, "points": [[2048, 1536], [1800, 1460]] }
  ] }

{ "scene": "painting", "layer": "light-glaze",
  "strokes": [
    { "brush": "airbrush", "color": "#ff9a5c", "size": 700, "opacity": 0.35, "points": [[1460, 840], [1470, 845]] },
    { "brush": "airbrush", "color": "#ffcf94", "size": 260, "opacity": 0.4, "points": [[1460, 840], [1462, 842]] },
    { "brush": "airbrush", "color": "#ff9a5c", "size": 300, "opacity": 0.2, "points": [[1100, 920], [1460, 930], [1800, 925]] }
  ] }
```

Tune the glazes without repainting:

```json
{ "scene": "painting", "message": "tune glazes", "ops": [
  { "op": "update", "target": "shadow-glaze", "set": { "opacity": 0.5 } },
  { "op": "update", "target": "light-glaze", "set": { "opacity": 0.6 } }
] }
```

Then `render {"size": 768}` for the whole image and
`render {"region": [1100, 700, 600, 450], "size": 600}` for the focal area.

## Critique loop

After every pass, render at 256 and 768 and answer, in this order:

1. Where does the eye land first? Is that the focal point?
2. Do the values group into 3-4 clear masses? (squint at 256 px)
3. Is the light consistent: one direction, one colour, shadows cooler?
4. Does depth read: far layers lighter, softer, less saturated?
5. Are hard edges only where they matter?
6. Is any area busier than the focal point? Simplify it.

Fix the first failing item only, then render again. Checkpoint
(`history {"action":"checkpoint"}`) before a big correction so you can compare.

## Common failure modes

- Uniform brush size everywhere: the result looks mechanical. Vary size 3x
  between neighbouring strokes.
- Too many points or tiny strokes for big areas: use `gradient` and huge
  brushes for masses.
- Black shadows: mix the shadow colour from the ambient light instead.
- Everything saturated: saturation only means something next to grey.
- Glazes at full opacity: they flatten the image. Stay at 0.3-0.6.
- Painting details on the underpaint: you cannot change them later. Keep
  detail on its own layer; erase with the `eraser` brush there.
- Forgetting `cel`: paint layers default to cel 0; only animation needs others.
