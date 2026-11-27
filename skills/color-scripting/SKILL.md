---
name: color-scripting
description: Planning colour across a whole film - emotional arc to palettes per sequence, one key frame per shot, a colour-script sheet, saving palettes, contact-sheeting the film, and applying the plan with gradients, overlays and blend modes.
tags: [color, color-script, palette, mood, grading, film]
---

# Colour scripting

A colour script is the film's colour plan: a strip of small key frames, one per
shot or sequence, that shows how colour carries the emotion from start to end.
Make it after the storyboard and before final backgrounds, and keep it as a
still scene everyone can read.

## 1. Map the emotional arc

List the sequences and rate each one's intensity (1-5) and feeling:

```
seq 1  shots 1-3   morning routine      calm 1        -> light, soft, warm-neutral
seq 2  shots 4-6   the missed train     tension 3     -> cooler, more contrast
seq 3  shots 7-9   the chase            climax 5      -> saturated complements, darkest darks
seq 4  shots 10-11 reunion at sunset    release 2     -> warm, glowing, low contrast
```

Colour follows the curve: saturation and contrast rise with intensity and fall
after the climax. Save the strongest colour for the climax; if every scene is
saturated, none is.

## 2. Emotion to colour

| feeling | hue | value key | saturation | contrast |
|---|---|---|---|---|
| calm, safe | warm neutrals, soft greens | high (light) | low-mid | low |
| joy | warm yellows, oranges, sky blue | high | high | mid |
| melancholy | blue, blue-violet | mid-low | low | low |
| loneliness | cool, one small warm light | low | low | high locally |
| tension | complementary pairs (teal/orange, red/green) | mid-low | mid | high |
| danger | red accents in dark cool surroundings | low | high accents | high |
| nostalgia | amber, sepia | mid | low | low |
| wonder | violet, cyan, gold | mid | high | mid, glowing |
| release, hope | dawn pinks and golds | high | mid | low |

Also use temperature shifts across a cut: cool shot to warm shot feels like
relief; warm to cold feels like a blow.

## 3. Palettes per sequence

Five colours per sequence: sky/ambient, shadow, mid, light, accent. Save each
one so every agent painting that sequence uses the same values:

```json
{ "action": "palette", "name": "Seq 1 morning calm", "colors": [
  { "name": "ambient", "color": "#e9e4d8" },
  { "name": "shadow", "color": "#8a8fa8" },
  { "name": "mid", "color": "#c9b79c" },
  { "name": "light", "color": "#fff3dc" },
  { "name": "accent", "color": "#e8a85c" }
] }

{ "action": "palette", "name": "Seq 3 chase climax", "colors": [
  { "name": "ambient", "color": "#13253f" },
  { "name": "shadow", "color": "#0a1020" },
  { "name": "mid", "color": "#2f6f86" },
  { "name": "light", "color": "#ffb347" },
  { "name": "accent", "color": "#ff3d3d" }
] }
```

Character palettes stay the same across the film; the sequence palette changes
the light and shadow they sit in (see `line-art-and-color` for shadow tones per
lighting setup).

## 4. The colour-script sheet

One still scene (`color-script`, 1920 × 1080) with a grid of key frames. Each
key frame is 4-8 flat shapes: sky, ground, the main mass, the character as a
simple shape, the light source. No detail; this is about colour and value.

```json
{ "action": "create", "name": "Color script", "kind": "still", "background": "#1a1a1a" }
```

```json
{ "scene": "color-script", "message": "key frames seq 1-4", "ops": [
  { "op": "create", "node": { "id": "kf-01", "type": "group", "x": 40, "y": 60, "children": [
    { "name": "sky", "type": "rect", "w": 420, "h": 236, "fill": { "type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#cfe3f2"], [1, "#fff3dc"]] } },
    { "name": "ground", "type": "rect", "y": 160, "w": 420, "h": 76, "fill": "#c9b79c" },
    { "name": "hana", "type": "rect", "x": 250, "y": 110, "w": 22, "h": 60, "r": 10, "fill": "#e8a85c" },
    { "name": "label", "type": "text", "y": 250, "text": "1-3 morning calm", "size": 22, "fill": "#dddddd" } ] } },
  { "op": "create", "node": { "id": "kf-02", "type": "group", "x": 500, "y": 60, "children": [
    { "name": "sky", "type": "rect", "w": 420, "h": 236, "fill": "#7f93a8" },
    { "name": "platform", "type": "rect", "y": 150, "w": 420, "h": 86, "fill": "#3e4a5c" },
    { "name": "train", "type": "rect", "x": 0, "y": 80, "w": 300, "h": 70, "fill": "#2a3140" },
    { "name": "hana", "type": "rect", "x": 340, "y": 100, "w": 22, "h": 60, "r": 10, "fill": "#e8a85c" },
    { "name": "label", "type": "text", "y": 250, "text": "4-6 missed train", "size": 22, "fill": "#dddddd" } ] } },
  { "op": "create", "node": { "id": "kf-03", "type": "group", "x": 960, "y": 60, "children": [
    { "name": "sky", "type": "rect", "w": 420, "h": 236, "fill": "#13253f" },
    { "name": "street", "type": "rect", "y": 140, "w": 420, "h": 96, "fill": "#0a1020" },
    { "name": "lamp", "type": "ellipse", "x": 300, "y": 70, "rx": 40, "ry": 40, "fill": "#ffb347", "blur": 8 },
    { "name": "hana", "type": "rect", "x": 120, "y": 90, "w": 22, "h": 60, "r": 10, "fill": "#ff3d3d" },
    { "name": "label", "type": "text", "y": 250, "text": "7-9 chase", "size": 22, "fill": "#dddddd" } ] } },
  { "op": "create", "node": { "id": "kf-04", "type": "group", "x": 1420, "y": 60, "children": [
    { "name": "sky", "type": "rect", "w": 420, "h": 236, "fill": { "type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#6d5a9c"], [0.6, "#f7a072"], [1, "#ffd59e"]] } },
    { "name": "sun", "type": "ellipse", "x": 210, "y": 150, "rx": 50, "ry": 50, "fill": "#fff1c9", "blur": 4 },
    { "name": "ground", "type": "rect", "y": 170, "w": 420, "h": 66, "fill": "#5a3d5c" },
    { "name": "label", "type": "text", "y": 250, "text": "10-11 reunion", "size": 22, "fill": "#dddddd" } ] } }
] }
```

Render it at 768 and read it left to right as a story: does the colour alone
tell calm, worry, danger, release? Then at 256: the value key of each frame
should differ where the mood differs.

## 5. Contact-sheet the film

Once shots exist, check the real film against the script: render a middle frame
of every shot at `size: 256` in storyboard order (one `render` per shot, e.g.
`{"scene": "shot-04", "frame": 36, "size": 256}`) and compare with the
colour-script strip. Fix the outlier shots, not the script, unless the person
agrees to change the plan. Put the approved sheet in front of the person with
`review {"action":"request","scene":"color-script","frame":0,"message":"Colour script v1: does the arc feel right?","wait":300}`.

## 6. Applying the plan: overlays and blend modes

Grade a shot with a screen-fixed group on top (`parallax: 0`, so camera moves do
not shift it). Keep characters recognisable: low-opacity `soft-light` and
`overlay` change mood without changing their colours much; `color` at high
opacity recolours everything (use only for flashbacks and dreams).

```json
{ "scene": "shot-08", "message": "grade: chase night", "ops": [
  { "op": "create", "node": { "id": "grade", "type": "group", "parallax": 0, "children": [
    { "name": "tint", "type": "rect", "w": 1920, "h": 1080, "fill": "#2f6f86", "blend": "soft-light", "opacity": 0.45 },
    { "name": "warm-key", "type": "rect", "w": 1920, "h": 1080, "fill": { "type": "radial", "cx": 0.75, "cy": 0.25, "r": 0.6, "stops": [[0, "#ffb34799"], [1, "#ffb34700"]] }, "blend": "screen" },
    { "name": "vignette", "type": "rect", "w": 1920, "h": 1080, "fill": { "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.75, "stops": [[0.55, "#ffffff"], [1, "#4a4a6a"]] }, "blend": "multiply" }
  ] } }
] }
```

| effect | node | blend | opacity |
|---|---|---|---|
| overall tint | full-frame rect | `soft-light` or `overlay` | 0.2-0.5 |
| warm/cool light spill | radial gradient rect | `screen` | 0.3-0.7 |
| darkening, vignette | radial gradient white to dark | `multiply` | 0.6-1 |
| flashback / dream | rect in sepia `#c8a46e` | `color` | 0.5-0.8 |
| night conversion of a day background | `#1d2a5c` rect | `multiply` | 0.6-0.8, then add warm lights with `screen` |

## 7. Colour that changes inside a shot

Fills interpolate between keys, so light can change over time: sunset deepening,
a lamp switching on, a mood turning.

```json
{ "scene": "shot-10", "message": "sunset deepens", "ops": [
  { "op": "keys", "target": "/grade/tint", "prop": "fill", "keys": [{ "frame": 0, "value": "#f7a072", "ease": "ease-in-out" }, { "frame": 119, "value": "#8f5aa0" }] },
  { "op": "keys", "target": "/grade/tint", "prop": "opacity", "keys": [{ "frame": 0, "value": 0.25, "ease": "ease-in-out" }, { "frame": 119, "value": 0.45 }] }
] }
```

## Rules of thumb

- One dominant temperature per sequence; the accent is the opposite temperature.
- Contrast is a budget: highest at the climax, lowest at the start and end.
- Same location, same time: same palette in every shot (save it, reuse it).
- Hue shifts between sequences should be visible in a 256 px strip.
- Keep skin readable: check faces after grading with `render {"target": "hana"}`.

## Common failure modes

- Grading every shot separately by eye: the film flickers. Use saved palettes
  and the same `grade` group per sequence (save it to the library, place it).
- Grade group not screen-fixed: it slides with the camera. `parallax: 0`.
- Overlays at full opacity: muddy, flat images.
- Climax not the most intense colour moment: the film peaks too early.
