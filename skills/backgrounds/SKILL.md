---
name: backgrounds
description: Backgrounds and layouts for shots - horizon and vanishing points, multiplane depth with parallax, atmospheric colour shift, time-of-day recipes, reusable background scenes and when to paint versus build vector art with draw svg.
tags: [backgrounds, perspective, parallax, multiplane, environment, lighting]
---

# Backgrounds

A background sets place, time and mood, and gives characters a stage. It must
support the characters: lower contrast and detail than them, with the strongest
contrast near where the action is.

## 1. Layout first

Before drawing, decide from the shot metadata: shot size and angle, where the
characters stand, where they move, and the camera move. Then fix:

- **Horizon line** = camera eye height. Eye level: y = 540-650 in a 1080 frame.
  Low angle: horizon low (y 750-950). High angle: horizon high (y 100-300) or
  above the frame.
- **Ground line** where the characters' feet are (their `y` if rigged at the feet).
- **Vanishing points** on the horizon.

Draw guides as a locked, semi-transparent group and delete it when done:

```json
{ "scene": "shot-01", "message": "layout guides", "ops": [
  { "op": "create", "node": { "id": "guides", "type": "group", "locked": true, "opacity": 0.5, "children": [
    { "name": "horizon", "type": "rect", "x": 0, "y": 600, "w": 1920, "h": 2, "fill": "#ff3b6b" },
    { "name": "to-vp-left", "type": "path", "d": "M1300 1080 L-600 600 M1300 200 L-600 600", "stroke": { "color": "#3b8bff", "width": 2 } },
    { "name": "to-vp-right", "type": "path", "d": "M1300 1080 L3400 600 M1300 200 L3400 600", "stroke": { "color": "#3bff8b", "width": 2 } }
  ] } }
] }
```

## 2. Perspective

- **One-point**: one VP on the horizon, usually inside the frame. Corridors,
  streets seen head-on, train interiors. Calm, symmetrical, strong focus.
- **Two-point**: two VPs on the horizon, usually outside the frame (x < 0 and
  x > 1920). Building corners, rooms seen at an angle. Keep the VPs far apart
  (at least 1.5 frame widths) or boxes look distorted.
- **Three-point**: add a vertical VP far above (looking up) or below (looking
  down). Towers, cliffs, dramatic low and high angles.

Point maths: a point a fraction `t` of the way from P to a vanishing point V is
`P + t × (V − P)`. Use it to compute window rows and roof edges: every edge
going into depth must point at a VP. Verticals stay vertical in one- and
two-point perspective. Check with `render {"grid": true}`.

## 3. Multiplane depth

Split the background into top-level groups by distance and give each a
`parallax`. The camera moves; layers with lower parallax move less.

| layer | parallax | contents |
|---|---|---|
| `sky` | 0.1 | gradient, sun or moon, far clouds |
| `far` | 0.3 | mountains, distant skyline |
| `mid` | 0.6 | hills, buildings across the street |
| `stage` | 1 | the ground the characters stand on, props |
| `fg` | 1.3 | foreground leaves, railings, poles (blurred) |

Only top-level nodes use `parallax`. Characters live at 1 (or inside `stage`).
Layers must be wider than the frame by the distance they travel:
`extra width = camera travel × parallax + 200 px margin`. A 600 px pan needs a
`mid` layer 1920 + 360 + 200 = 2480 px wide and a `fg` layer 1920 + 780 + 200.

Blur the foreground 4-10 px and darken it; it frames the shot and sells depth.

## 4. Atmospheric colour shift

Each layer further back is lighter, less saturated, lower in contrast, and
closer to the sky colour. The fastest way: a haze rect in the sky colour
between depth layers, `opacity` 0.15-0.35, more haze further back.

```json
{ "scene": "shot-01", "message": "haze between layers", "ops": [
  { "op": "create", "node": { "id": "haze-far", "type": "rect", "x": -200, "y": 0, "w": 2400, "h": 1080, "fill": "#9fb7d9", "opacity": 0.35, "parallax": 0.3 }, "above": "far" },
  { "op": "create", "node": { "id": "haze-mid", "type": "rect", "x": -200, "y": 0, "w": 2400, "h": 1080, "fill": "#9fb7d9", "opacity": 0.15, "parallax": 0.6 }, "above": "mid" }
] }
```

Use a vertical gradient haze (`fill` linear, opaque at the horizon, transparent
higher up) for ground fog. At night the haze colour is dark blue, not grey.

## 5. Time-of-day recipes

Sky gradients top to bottom (`x1 0, y1 0, x2 0, y2 1`), key light, shadows:

| time | sky stops | key light | shadows | notes |
|---|---|---|---|---|
| morning | `#8fc3ef` → `#e9f2f7` → `#fff1d6` | low, warm white | long, blue-grey `#7d8db3` | soft contrast, mist in valleys |
| noon | `#3f86d8` → `#9cc9f0` | high, white | short, dark, cool | highest contrast, saturated colours |
| golden hour | `#5d7fc9` → `#f7b267` → `#f79d65` | low, orange `#ffb36b` | long, purple `#6b5a8e` | rim light on characters |
| dusk | `#2b1d4d` → `#a2577e` → `#ff9e7a` | from the horizon | soft, violet | first lights in windows |
| night | `#070b1f` → `#16224a` → `#2c3d6e` | moon, cool `#cfe0ff`; lamps warm `#ffd27a` | deep blue `#1a1f3d` | glows with screen blend |
| overcast | `#9aa5b1` → `#c9cfd4` | flat, diffuse | barely visible | low saturation, wet ground reflections |

Night sky as a node:

```json
{ "scene": "shot-01", "message": "night sky", "ops": [
  { "op": "create", "node": { "id": "sky", "type": "group", "parallax": 0.1, "children": [
    { "name": "gradient", "type": "rect", "x": -200, "y": 0, "w": 2400, "h": 1080, "fill": { "type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#070b1f"], [0.6, "#16224a"], [1, "#2c3d6e"]] } },
    { "name": "moon", "type": "ellipse", "x": 1450, "y": 220, "rx": 60, "ry": 60, "fill": "#eef3ff", "shadow": { "dx": 0, "dy": 0, "blur": 40, "color": "#cfe0ffaa" } }
  ] } }
] }
```

## 6. Vector backgrounds with draw svg

Clean anime backgrounds (buildings, interiors, props) are fastest as SVG in one
`draw` call. Shapes become editable nodes; use single quotes inside the SVG.

```json
{ "scene": "shot-01", "name": "far", "x": -200, "y": 380,
  "svg": "<svg viewBox='0 0 2400 700'><g fill='#1d2747'><path d='M0 700V320h140v-60h90v60h60V200h120v500z'/><path d='M410 700V280h80v-40h40v40h90V360h70v340z'/><path d='M690 700V150h110v-50h30v50h120v600z'/><path d='M950 700V300h200v400z'/><path d='M1150 700V240h90v-40h60v40h70v460z'/><path d='M1370 700V330h160v370z'/><path d='M1530 700V180h130v520z'/><path d='M1660 700V290h120v-30h50v30h70v410z'/><path d='M1900 700V230h140v470z'/><path d='M2040 700V310h360v390z'/></g></svg>" }
```

Then set its depth: `edit {"ops":[{"op":"update","target":"far","set":{"parallax":0.3}}]}`.
Add lit windows as small rects in a group with a warm fill, and a glow copy of
that group with `blur` 6 and `"blend": "screen"`.

## 7. Painted backgrounds

Paint when the subject is organic (clouds, foliage, water, light) or the shot
is a slow, beautiful establishing shot. Use one paint layer per depth band, each
as a top-level node with its `parallax` (create them with `edit`, paint with
`paint`). Follow the `painting` skill: values first, big brushes, detail only
where the characters are. A common hybrid: vector buildings + painted sky +
painted texture on a `multiply` layer over the vector shapes.

## 8. Reusable background scenes

Build a location once as a still scene (`bg-rooftop`), with top-level depth
groups, then save it and place it in every shot set there:

```json
{ "action": "save", "targets": ["sky", "far", "mid", "stage", "fg"], "name": "Rooftop dusk", "tags": ["background", "rooftop", "dusk"], "notes": "horizon y 600; ground y 900; parallax sky 0.1 far 0.3 mid 0.6 stage 1 fg 1.3; 2600 px wide" }

{ "action": "place", "item": "rooftop-dusk", "scene": "shot-02" }
```

Without `x`, `y` the groups land where they were saved, as top-level nodes
keeping their ids (a `renamed` line lists any the shot already used). Re-check `parallax` on them and re-frame per shot by
moving the camera, not the background.

## 9. Checks

1. `render {"size": 768}` with characters in place: the characters read first.
2. Squint at 256 px: background values group into 2-3 masses; no busy area
   behind a face.
3. Camera move: `render {"frames": [0, 36, 71], "size": 1200}`. No layer edge
   comes into frame; near layers move more than far ones.
4. Perspective: `grid: true`; edges converge on the VPs, verticals vertical.
5. Lighting direction matches the characters' shading (see the shot notes).

## Common failure modes

- Background as contrasty and detailed as the characters: they get lost.
  Lower contrast behind the action, detail toward the frame edges sparingly.
- Layers exactly frame-sized: camera moves reveal empty edges.
- All layers at parallax 1: flat camera moves. Use the depth table.
- Horizon cutting through a character's neck or eyes: move it.
- Mismatched light: sun from the left in the background, shadows on the left
  of the characters. Decide light per scene and note it.
- Pure grey haze: atmosphere takes the sky colour.
