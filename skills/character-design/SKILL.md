---
name: character-design
description: Designing characters that read and animate - silhouette, shape language, proportions per style, palettes, turnaround and expression sheets - and rigging them for animation with joint pivots, switch groups for mouth and eyes, targetable names and library saves.
tags: [character, design, rig, turnaround, expressions, anime]
---

# Character design

A good character reads as a silhouette, has a clear shape idea, a small
palette, and a rig that other agents can animate by name. Design on a still
scene (`character sheet`), rig on the same scene, save to the library, place
into shots.

## 1. Brief to shape language

Write three words for the personality, then pick the dominant shape:

| shape | reads as | use for |
|---|---|---|
| circle | soft, friendly, young | heroines, mascots, comic relief |
| square | stable, strong, stubborn | protectors, elders, heavies |
| triangle | dynamic, sharp, dangerous | rivals, villains, fast characters |

Mix them: a dominant shape for the whole body, a secondary for the head or
hair, an accent shape for one detail (a triangular hair clip on a round girl).
Vary size: big-medium-small masses, never three equal parts.

## 2. Silhouette first

Block the character as 3-6 flat shapes in one colour and render at 256 px. It
must be recognisable and different from every other character in the cast.
Strong silhouettes have: a distinctive hair shape, a clear gap between arms and
body, one unusual element (scarf, oversized jacket, tail, weapon).

Silhouette test for a finished character: duplicate it, put the copy as the
first child of a masked group with a black rect, render small.

```json
{ "scene": "hana-sheet", "message": "silhouette test", "ops": [
  { "op": "duplicate", "target": "hana", "id": "sil-src", "dx": 0 },
  { "op": "create", "node": { "id": "sil-black", "type": "rect", "w": 1920, "h": 1080, "fill": "#000000" } },
  { "op": "group", "targets": ["sil-src", "sil-black"], "id": "silhouette", "name": "silhouette" },
  { "op": "update", "target": "silhouette", "set": { "mask": true } }
] }
```

Render, judge, then `delete` the `silhouette` group.

## 3. Proportions per style

Height measured in head heights (top of head to chin):

| style | heads tall | eyes | notes |
|---|---|---|---|
| chibi / SD | 2-3 | huge, 1/3 of face height | no neck, stubby limbs |
| cute anime (kids, mascots) | 4-5 | large, low on the face | big head, short legs |
| standard anime teen | 6-7 | eye line at about 55% down the head | long legs, small mouth |
| adult anime | 7-7.5 | smaller, narrower | defined jaw and shoulders |
| heroic / action | 8 | narrow | broad shoulders, long legs |

Landmarks (standard 7 heads): chin at 1, nipples at 2, navel/elbows at 3,
crotch/wrists at 3.5-4, knees at 5, feet at 7. Shoulders about 2 head widths
for men, 1.5 for women. Hands reach mid-thigh.

## 4. Palette per character

5-7 base colours: skin, hair, eyes, 2-3 clothing colours, one accent. Choose
the hair and main costume colour first; they define the character at a glance.
Keep strong value separation between hair, skin and costume (check at 256 px).
Save it:

```json
{ "action": "palette", "name": "Hana", "colors": [
  { "name": "skin", "color": "#f8dccb" },
  { "name": "hair", "color": "#3d3a6b" },
  { "name": "eyes", "color": "#5b8bd9" },
  { "name": "shirt", "color": "#e9eef7" },
  { "name": "skirt", "color": "#c0392b" },
  { "name": "accent", "color": "#f5c542" },
  { "name": "line", "color": "#2b2233" }
] }
```

Each character in a cast needs a different dominant hue; side characters are
less saturated than the leads.

## 5. Turnaround sheet

Four views on one 1920 × 1080 still, centred at x = 240, 720, 1200, 1680:
front, 3/4, side, back. Draw horizontal guide lines first so heights match:

```json
{ "scene": "hana-sheet", "message": "turnaround guides", "ops": [
  { "op": "create", "node": { "id": "guides", "type": "group", "locked": true, "opacity": 0.35, "children": [
    { "name": "top", "type": "rect", "x": 40, "y": 120, "w": 1840, "h": 2, "fill": "#4a7bd0" },
    { "name": "eyes", "type": "rect", "x": 40, "y": 185, "w": 1840, "h": 2, "fill": "#4a7bd0" },
    { "name": "chin", "type": "rect", "x": 40, "y": 240, "w": 1840, "h": 2, "fill": "#4a7bd0" },
    { "name": "waist", "type": "rect", "x": 40, "y": 480, "w": 1840, "h": 2, "fill": "#4a7bd0" },
    { "name": "crotch", "type": "rect", "x": 40, "y": 600, "w": 1840, "h": 2, "fill": "#4a7bd0" },
    { "name": "knees", "type": "rect", "x": 40, "y": 780, "w": 1840, "h": 2, "fill": "#4a7bd0" },
    { "name": "feet", "type": "rect", "x": 40, "y": 960, "w": 1840, "h": 2, "fill": "#4a7bd0" }
  ] } }
] }
```

That is a 7-head figure 840 px tall (one head = 120 px). Every view hits the
same lines. Label views with `text` nodes (`size` 28, `align` `middle`). The
side view decides how far the nose, chest and feet project; the back view
shows hair shape and costume details people forget.

## 6. Expression sheet

6-8 heads, same angle, same size: neutral, happy, sad, angry, surprised,
determined, embarrassed (blush), smirk. Expressions come from three parts:

- **Brows**: angle sells the emotion (inner ends down = angry, up = sad/worried).
- **Eyes**: open, half (tired, smug), closed (happy arcs or pain).
- **Mouth**: closed, half, open, wide, smile.

Build the face as a rig (below) and create each expression by setting
`switch` values and brow `rotate`, then save the good ones as notes in the
library item so animators can reuse them ("angry: brows rotate ±12, eyes open,
mouth wide").

## 7. Rigging for animation

A rig is a group hierarchy whose groups pivot at the joints and whose
replaceable parts are switch groups.

Structure (bottom to top inside `hana`):

```
hana                (group; x,y at the feet centre; pivot [0, 0])
  arm-back          (group; pivot at shoulder)
  leg-back, leg-front
  torso
  head              (group; x,y at the neck; pivot [0, 0])
    hair-back
    face
    eyes            (switch: open | half | closed)
    brows           (group: brow-l, brow-r, each pivot at its inner end)
    mouth           (switch: closed | half | open | wide | smile)
    hair-front
  arm-front         (group; pivot at shoulder) > forearm (pivot at elbow) > hand
```

Rules:

- **Draw each part with its joint at local (0, 0)** and place the group with
  `x`,`y` at the joint in the parent. Set `"pivot": [0, 0]` explicitly; groups
  made with children otherwise pivot at their content centre.
- **Names are the API**: other agents aim at `/hana/head/mouth`. Use exactly
  `head`, `eyes`, `mouth`, `brows`, `arm-front`, `forearm`, `hand`… inside
  every character. Give ids a character prefix (`hana-mouth`) so two characters
  can share a scene.
- **Switch children are named by state**: `closed`, `half`, `open`, `wide`,
  `smile` for mouths; `open`, `half`, `closed` for eyes. The `lipsync` and
  `blink` presets use these names.
- Keep the rig shallow: 3 levels below the character root is plenty.

The head, as one `edit` batch:

```json
{ "scene": "hana-sheet", "message": "rig hana head", "ops": [
  { "op": "create", "parent": "hana", "node": { "id": "hana-head", "name": "head", "type": "group", "x": 0, "y": -540, "pivot": [0, 0], "children": [
    { "id": "hana-hair-back", "name": "hair-back", "type": "path", "d": "M-95 -100 Q-110 40 -70 60 L70 60 Q110 40 95 -100 Q0 -230 -95 -100 Z", "fill": "#3d3a6b" },
    { "id": "hana-face", "name": "face", "type": "ellipse", "x": 0, "y": -90, "rx": 80, "ry": 95, "fill": "#f8dccb", "stroke": { "color": "#2b2233", "width": 5 } },
    { "id": "hana-eyes", "name": "eyes", "type": "group", "switch": "open", "children": [
      { "name": "open", "type": "group", "children": [
        { "type": "ellipse", "x": -32, "y": -100, "rx": 11, "ry": 17, "fill": "#2b2233" },
        { "type": "ellipse", "x": 32, "y": -100, "rx": 11, "ry": 17, "fill": "#2b2233" } ] },
      { "name": "half", "type": "group", "children": [
        { "type": "path", "d": "M-44 -100 Q-32 -108 -20 -100 L-20 -92 Q-32 -96 -44 -92 Z", "fill": "#2b2233" },
        { "type": "path", "d": "M20 -100 Q32 -108 44 -100 L44 -92 Q32 -96 20 -92 Z", "fill": "#2b2233" } ] },
      { "name": "closed", "type": "group", "children": [
        { "type": "path", "d": "M-44 -96 Q-32 -90 -20 -96", "stroke": { "color": "#2b2233", "width": 4, "cap": "round" } },
        { "type": "path", "d": "M20 -96 Q32 -90 44 -96", "stroke": { "color": "#2b2233", "width": 4, "cap": "round" } } ] } ] },
    { "id": "hana-mouth", "name": "mouth", "type": "group", "x": 0, "y": -40, "switch": "closed", "children": [
      { "name": "closed", "type": "path", "d": "M-10 0 Q0 3 10 0", "stroke": { "color": "#2b2233", "width": 3, "cap": "round" } },
      { "name": "half", "type": "ellipse", "rx": 7, "ry": 4, "fill": "#7a2630" },
      { "name": "open", "type": "ellipse", "rx": 10, "ry": 9, "fill": "#7a2630" },
      { "name": "wide", "type": "ellipse", "rx": 15, "ry": 13, "fill": "#7a2630" },
      { "name": "smile", "type": "path", "d": "M-14 -2 Q0 12 14 -2 Q0 4 -14 -2 Z", "fill": "#7a2630" } ] },
    { "id": "hana-hair-front", "name": "hair-front", "type": "path", "d": "M-88 -120 Q-40 -200 0 -185 Q40 -200 88 -120 Q50 -150 20 -125 Q0 -150 -25 -122 Q-55 -150 -88 -120 Z", "fill": "#3d3a6b" }
  ] } }
] }
```

## 8. Test the rig

Key a few test motions, then render a contact sheet:

```json
{ "scene": "hana-sheet", "message": "rig test", "ops": [
  { "op": "keys", "target": "/hana/head", "prop": "rotate", "keys": [{ "frame": 0, "value": 0, "ease": "ease-in-out" }, { "frame": 12, "value": -8, "ease": "ease-in-out" }, { "frame": 24, "value": 0 }] },
  { "op": "keys", "target": "/hana/head/mouth", "prop": "switch", "keys": [{ "frame": 0, "value": "closed" }, { "frame": 6, "value": "open" }, { "frame": 12, "value": "smile" }, { "frame": 18, "value": "wide" }] },
  { "op": "keys", "target": "/hana/head/eyes", "prop": "switch", "keys": [{ "frame": 0, "value": "open" }, { "frame": 20, "value": "closed" }, { "frame": 23, "value": "open" }] }
] }
```

```json
{ "scene": "hana-sheet", "frames": [0, 6, 12, 18, 20, 24], "size": 1200 }
```

Check: the head turns around the neck (not its centre), mouth shapes sit in
the same place, eyes close fully. Then remove the test keys with `unkey` on each
target, or `history undo`.

## 9. Save and place

```json
{ "action": "save", "targets": ["hana"], "name": "Hana", "tags": ["character", "rigged", "lead"], "notes": "7 heads, 840 px tall. origin at feet. switches: /hana/head/mouth closed|half|open|wide|smile, /hana/head/eyes open|half|closed. joints pivot at 0,0." }
```

Placing it in a shot copies the subtree, keeping its ids unless the shot
already uses them (then `hana-head-2`…); names (and so name paths like
`/hana/head/mouth`) stay the same. With the origin at the feet,
`library {"action":"place","item":"hana","scene":"shot-02","x":760,"y":960}`
stands her feet at 760, 960. When several agents animate shots in parallel,
every one of them places the same library item.

## Common failure modes

- Pivots at content centre: arms spin around their middle. Set pivots at joints.
- Mouth shapes drawn at different positions: the mouth jumps while talking.
  Draw every state around the same local origin.
- Unnamed parts: `read` shows `path-14`, nobody can target it. Name everything.
- Too much detail for animation: every line must be redrawn or moved in every
  shot. Simplify costume detail for animated characters.
- Similar silhouettes across the cast: viewers confuse characters in wide shots.

See `references/rig-checklist.md` before saving a rig to the library.
