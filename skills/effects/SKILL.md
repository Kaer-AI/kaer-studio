---
name: effects
description: Anime effects with real tool calls - speed lines, impact frames, glows, rain, snow and sparkles, smears, camera shake, flashes and transitions (fades, wipes and irises with masks) - with timing and the usual mistakes.
tags: [effects, fx, anime, transitions, particles, impact]
---

# Effects

Effects sell energy, weather and time. Rules that apply to all of them: keep
effects on their own top-level groups (named `fx-…`), time them to the action
(they start on or 1 frame after the event), and check with a contact sheet
because most effects only exist for a few frames.

## Speed lines

Radial lines focus on a subject during fast action or shock; parallel lines show
direction of travel. Make two or three variants and swap them on twos so the
lines shimmer.

```json
{ "scene": "shot-07", "message": "fx group", "ops": [
  { "op": "create", "node": { "id": "fx-speed", "type": "group", "parallax": 0, "children": [] } }
] }
```

```json
{ "scene": "shot-07", "parent": "fx-speed", "name": "lines-a",
  "shapes": [{ "kind": "speed_lines", "x": 960, "y": 540, "count": 60, "r1": 320, "r2": 1300, "color": "#ffffff", "width": 3 }] }

{ "scene": "shot-07", "parent": "fx-speed", "name": "lines-b",
  "shapes": [{ "kind": "speed_lines", "x": 960, "y": 540, "count": 72, "r1": 360, "r2": 1300, "color": "#ffffff", "width": 2 }] }
```

```json
{ "scene": "shot-07", "message": "speed lines shimmer", "ops": [
  { "op": "update", "target": "fx-speed", "set": { "switch": "lines-a", "opacity": 0.85 } }
] }

{ "scene": "shot-07", "items": [
  { "preset": "cycle", "target": "fx-speed", "prop": "switch", "values": ["lines-a", "lines-b"], "every": 2, "start": 0, "end": 47 },
  { "preset": "fade_out", "target": "fx-speed", "start": 40, "end": 47 }
] }
```

Centre `x`,`y` on the subject's face or the impact point; `r1` (inner radius)
leaves the subject clear. White lines on dark backgrounds, dark lines
(`#1a1a1a`) on light ones. For a dramatic background swap, hide the background
(`visible` keys) and put the lines over a flat colour.

## Impact frames

An impact frame is 2-4 frames of graphic, high-contrast imagery at the moment of
a hit: inverted colours, black and white, a burst shape. Then cut back with a
camera shake.

```json
{ "scene": "shot-08", "message": "impact frame at 40", "ops": [
  { "op": "create", "node": { "id": "fx-impact", "type": "group", "parallax": 0, "visible": false, "children": [
    { "name": "invert", "type": "rect", "w": 1920, "h": 1080, "fill": "#ffffff", "blend": "difference" } ] } },
  { "op": "keys", "target": "fx-impact", "prop": "visible", "keys": [{ "frame": 0, "value": false }, { "frame": 40, "value": true }, { "frame": 43, "value": false }] }
] }
```

```json
{ "scene": "shot-08", "parent": "fx-impact", "name": "burst",
  "shapes": [{ "kind": "burst", "x": 1100, "y": 480, "rays": 18, "r1": 80, "r2": 900, "fill": "#000000" }] }

{ "scene": "shot-08", "items": [
  { "preset": "shake", "target": "camera", "amplitude": 18, "start": 43, "end": 53 }
] }
```

Timing: anticipation 4-6 frames, impact frame 2-4 frames, shake 8-12 frames
decaying, then hold. Add a white flash (below) on the first frame after.

## Flash

```json
{ "scene": "shot-08", "message": "white flash", "ops": [
  { "op": "create", "node": { "id": "fx-flash", "type": "rect", "w": 1920, "h": 1080, "fill": "#ffffff", "blend": "screen", "opacity": 0, "parallax": 0 } },
  { "op": "keys", "target": "fx-flash", "prop": "opacity", "keys": [{ "frame": 43, "value": 1, "ease": "ease-out" }, { "frame": 49, "value": 0 }] }
] }
```

## Glows

Glow = a blurred, brighter copy behind or over the source with `screen`.

```json
{ "scene": "shot-03", "message": "lamp glow", "ops": [
  { "op": "duplicate", "target": "lamp", "id": "lamp-glow", "name": "lamp glow" },
  { "op": "update", "target": "lamp-glow", "set": { "blur": 24, "blend": "screen", "opacity": 0.8, "scale": 1.6 } },
  { "op": "create", "node": { "id": "lamp-halo", "type": "ellipse", "x": 1450, "y": 300, "rx": 260, "ry": 260, "blend": "screen", "opacity": 0.5,
    "fill": { "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.5, "stops": [[0, "#ffd27a"], [1, "#ffd27a00"]] } } }
] }
```

Small glows: a `shadow` with `dx` 0, `dy` 0, `blur` 12-30 and a bright colour.
Pulse a glow with `bob`-like opacity keys (0.6 to 0.9 over 24 frames,
`ease-in-out`). Glow colour is lighter and more saturated than the source.

## Rain

Anime rain is 2-3 drawings of streaks cycled on twos, plus splashes.

1. Make three groups `rain-a`, `rain-b`, `rain-c` under `fx-rain`, each with
   40-80 thin streaks (paths like `M0 0 L-12 60`, stroke 2 px, colour
   `#c8d6f0`, `opacity` 0.5), at different random positions per group.
2. Tilt all streaks the same way (wind), shorter and fainter for far rain.
3. Cycle them:

```json
{ "scene": "shot-04", "items": [
  { "preset": "cycle", "target": "fx-rain", "prop": "switch", "values": ["rain-a", "rain-b", "rain-c"], "every": 2, "start": 0, "end": 95 }
] }
```

Two rain layers (near: longer, brighter, parallax 1.2; far: short, faint,
parallax 0.5) give depth. Add a blue-grey `multiply` grade and wet highlights
on the ground.

## Snow and floating particles

Snow falls slowly with sideways drift. Each flake: a small ellipse (r 3-8), a
`move` downward over 72-144 frames with a different start, and a `bob` for
drift. Offset start frames so they never move in sync.

```json
{ "scene": "shot-09", "items": [
  { "preset": "move", "target": "flake-1", "from": [300, -20], "to": [260, 1100], "start": 0, "end": 120 },
  { "preset": "bob", "target": "flake-1", "amplitude": 12, "period": 48, "start": 0, "end": 120 },
  { "preset": "move", "target": "flake-2", "from": [820, -60], "to": [790, 1100], "start": 14, "end": 143 },
  { "preset": "bob", "target": "flake-2", "amplitude": 10, "period": 56, "start": 14, "end": 143 },
  { "preset": "move", "target": "flake-3", "from": [1500, -30], "to": [1460, 1100], "start": 30, "end": 140 },
  { "preset": "bob", "target": "flake-3", "amplitude": 14, "period": 40, "start": 30, "end": 140 }
] }
```

Vary size with depth (big and blurred = near, small and sharp = far). 30-60
flakes are enough on screen; batch all creates in one `edit` and all presets in
one `animate`.

## Sparkles

```json
{ "scene": "shot-11", "parent": "fx-sparkle", "name": "sparkles",
  "shapes": [
    { "kind": "star", "x": 900, "y": 380, "points": 4, "r1": 26, "r2": 6, "fill": "#fff6d8" },
    { "kind": "star", "x": 1040, "y": 330, "points": 4, "r1": 18, "r2": 4, "fill": "#fff6d8" },
    { "kind": "star", "x": 980, "y": 460, "points": 4, "r1": 14, "r2": 3, "fill": "#fff6d8" }
  ] }
```

Animate each star with `pop` at offset starts (2-4 frames apart), `spin`
of 0.25 turns, and `fade_out` 6-10 frames later. A soft glow copy behind
(blur 6, screen) makes them shine.

## Smears

A smear is 1-2 frames where a fast-moving part is stretched along its path.
Fake it with scale and blur keys on the frames between two far-apart poses:

```json
{ "scene": "shot-07", "message": "arm smear", "ops": [
  { "op": "keys", "target": "/hana/arm-front", "prop": "scale_x", "keys": [{ "frame": 30, "value": 1 }, { "frame": 31, "value": 1.6, "ease": "hold" }, { "frame": 33, "value": 1 }] },
  { "op": "keys", "target": "/hana/arm-front", "prop": "blur", "keys": [{ "frame": 30, "value": 0 }, { "frame": 31, "value": 6, "ease": "hold" }, { "frame": 33, "value": 0 }] }
] }
```

Or draw a dedicated smear shape (a tapered `ink` stroke in the part's colour
along the motion arc) on its own node and key its `visible` for the 1-2 frames.

## Camera shake

`shake` on `camera`: rumble amplitude 4-8 over 24+ frames; impact 12-24 over
8-12 frames. Shake after the hit, never before. Combine with speed lines or a
flash, not with a slow push in on the same frames.

## Transitions

Fade to black at the end of a shot (a black rect fading in), fade from black at
the start of the next:

```json
{ "scene": "shot-06", "message": "fade to black", "ops": [
  { "op": "create", "node": { "id": "fx-fade", "type": "rect", "w": 1920, "h": 1080, "fill": "#000000", "opacity": 0, "parallax": 0 } }
] }

{ "scene": "shot-06", "items": [
  { "preset": "fade_in", "target": "fx-fade", "start": 60, "end": 71 }
] }
```

Wipe: a masked group whose first child (the mask) slides across and reveals the
rest. The incoming picture goes inside the group, above the mask rect.

```json
{ "scene": "shot-06", "message": "wipe to the station", "ops": [
  { "op": "create", "node": { "id": "fx-wipe", "type": "group", "mask": true, "parallax": 0, "children": [
    { "id": "wipe-mask", "name": "mask", "type": "rect", "x": -1920, "w": 1920, "h": 1080, "fill": "#ffffff" },
    { "id": "wipe-in", "name": "incoming", "type": "rect", "w": 1920, "h": 1080, "fill": "#2b2440" } ] } },
  { "op": "keys", "target": "wipe-mask", "prop": "x", "keys": [{ "frame": 56, "value": -1920, "ease": "ease-in-out" }, { "frame": 71, "value": 0 }] }
] }
```

Replace `incoming` with the next shot's background (place it from the library
into the group). Iris out: make the mask an `ellipse` centred on the subject and
key its `scale` from 3 to 0 (with `fill` on the outside drawn as a black rect
underneath the group).

Crossfade between shots inside one scene: key `opacity` of the outgoing group
from 1 to 0 over 12-24 frames with `ease-in-out`.

## Checks

1. `render {"frames": [38, 39, 40, 41, 42, 43, 44, 46], "size": 1200}` around the
   event: the effect lands on the right frame and clears on time.
2. Effects never cover the face at the key moment unless that is the point.
3. Export a GIF at 480 px and watch it at speed: impact frames should feel like
   a punch, not a glitch (2-4 frames, not 1, not 8).

## Common failure modes

- Effects permanently visible: no `visible` or `opacity` keys turning them off.
- Particles all moving in sync: offset start frames and periods.
- Too many nodes: 300 raindrops as separate nodes. Use 3 cycled drawings.
- Shake on ones with huge amplitude: unreadable. Keep it short and decaying.
- Glow with `normal` blend: grey smudge instead of light. Use `screen`.
- Fx groups moving with the camera when they should be screen-fixed: `parallax: 0`.
