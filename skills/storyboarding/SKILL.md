---
name: storyboarding
description: Turning a script into shots - shot sizes, angles, the 180-degree rule, screen direction, continuity and pacing; a shot list as scene create calls with shot metadata; fast thumbnail boards with simple shapes, durations, a rough animatic and contact-sheet review.
tags: [storyboard, shots, camera, continuity, pacing, animatic]
---

# Storyboarding

A storyboard answers three questions per shot: what we see (size, angle,
composition), what happens (action, dialogue) and how long it lasts. Board
fast and rough; boards are for decisions, not for beauty.

## 1. Script to shot list

Read the script beat by beat. One shot = one camera setup and one idea. Start a
new shot when the subject changes, when the emotional beat changes, or when the
size/angle must change to show something new. Write the list first, as text:

```
1  WS   eye level  rooftop at dusk, Hana enters right->left      96f  (4.0 s)
2  MS   low        Hana stops, looks up                          48f  (2.0 s)
3  CU   eye level  Hana: "Wait for me!"                          60f  (2.5 s)
4  WS   high       train pulling away below                      72f  (3.0 s)
```

## 2. Shot sizes

| size | frames | use |
|---|---|---|
| EWS / establishing | world, figure tiny or absent | place and time |
| WS / long | whole body with room around | action, geography |
| FS / full | head to feet fills the height | body language, costume |
| MS / medium | waist up | dialogue, gestures |
| MCU | chest up | conversation with emotion |
| CU | face | emotion, a line that matters |
| ECU | eyes, mouth or a detail | peak intensity |
| insert | an object | information (a letter, a phone) |

In a 1920 × 1080 frame a standing character is about 950 px tall in a FS,
the head is about 300-400 px tall in a CU. Vary sizes between consecutive shots
by at least one step; WS to CU is a strong cut, MS to MS of the same subject a
jump cut.

## 3. Angles

- **Eye level**: neutral. The default.
- **Low angle** (camera below, looking up): power, threat, heroism.
- **High angle** (looking down): vulnerability, smallness, overview.
- **Dutch** (rotated 10-25 degrees, `camera.rotate`): unease, chaos. Use rarely.
- **Over the shoulder (OTS)**: dialogue; the near shoulder frames the far face.
- **POV**: what a character sees; cut to it right after showing them look.
- **Bird's eye / worm's eye**: extremes for spectacle.

## 4. The 180-degree rule and screen direction

Draw an imaginary line between two characters (or along a direction of travel).
Keep every camera on one side of it. Then A stays on the left looking right, B
on the right looking left, in every shot of the scene, and eyelines meet.

- To cross the line on purpose: show the camera move across in one shot, cut to
  a shot exactly on the line (subject walking toward camera), or use a cutaway.
- **Travel direction**: if Hana runs left to right in shot 1 she keeps running
  left to right until she turns on screen. Left-to-right reads as "going
  forward"; right-to-left as "coming back" or "against the odds".
- **Eyelines**: a character looking off-screen right should be answered by a
  shot where the other character looks off-screen left.

Write the line in `notes` ("line: Hana L, Ren R") so other agents board the
same scene consistently.

## 5. Continuity checklist

Between consecutive shots keep: positions and facing, eyelines, props in
hands, costume state, lighting direction and time of day, weather, motion
(cut on action: end shot A mid-movement and start shot B in the same movement,
2-4 frames later).

## 6. Pacing at 24 fps

| moment | typical length |
|---|---|
| fast action cut | 12-36 frames (0.5-1.5 s) |
| normal TV anime shot | 72-120 frames (3-5 s) |
| dialogue line | reading time + 12 frames; about 3 words per second |
| emotional hold / establishing | 96-192 frames (4-8 s) |
| impact frame | 2-4 frames |

Speed up toward a climax (shorter shots), slow down after it (a long hold lets
the audience feel it). Avoid ten shots in a row of the same length.

## 7. Create the shots

A storyboard project gives 6 empty shots; or create them yourself. One `scene`
call per shot, in order, with the shot metadata filled:

```json
{ "action": "create", "name": "Rooftop wide", "kind": "shot", "duration": 96, "background": "#2b2440", "shot": { "number": "1", "action": "Rooftop at dusk. Hana runs in from the right and stops at the railing.", "dialogue": "", "camera": "WS, eye level, static", "notes": "line: Hana faces left all scene", "status": "todo" } }

{ "action": "create", "name": "Hana looks up", "kind": "shot", "duration": 48, "background": "#2b2440", "shot": { "number": "2", "action": "Hana catches her breath and looks up.", "camera": "MS, low angle, slow push in", "status": "todo" }, "after": "rooftop-wide" }

{ "action": "create", "name": "Wait for me", "kind": "shot", "duration": 60, "background": "#2b2440", "shot": { "number": "3", "action": "Hana shouts after the train.", "dialogue": "HANA: Wait for me!", "camera": "CU, eye level", "status": "todo" }, "after": "hana-looks-up" }
```

Dialogue is `NAME: line`, one line per speaker; it becomes the film's subtitles.
Change timing later with
`scene {"action":"update","id":"…","set":{"duration":72}}`, order with
`scene {"action":"reorder","order":[…]}`.

## 8. Thumbnail boards with simple shapes

Board each shot with 5-15 flat shapes: a background tone, a horizon, simple
stand-in figures (ellipse head + rect body), arrows for motion. Three greys and
one accent colour. One `edit` and one `draw` per shot.

```json
{ "scene": "rooftop-wide", "message": "board shot 1", "ops": [
  { "op": "create", "node": { "id": "board", "type": "group", "children": [
    { "name": "sky", "type": "rect", "w": 1920, "h": 1080, "fill": "#6c6480" },
    { "name": "skyline", "type": "path", "d": "M0 640 L220 640 L220 520 L380 520 L380 600 L640 600 L640 470 L800 470 L800 640 L1920 640 L1920 1080 L0 1080 Z", "fill": "#3a3550" },
    { "name": "roof", "type": "rect", "y": 780, "w": 1920, "h": 300, "fill": "#24202f" },
    { "name": "railing", "type": "rect", "x": 300, "y": 700, "w": 900, "h": 10, "fill": "#24202f" },
    { "name": "hana-stand", "type": "group", "x": 1500, "y": 780, "children": [
      { "name": "body", "type": "rect", "x": -40, "y": -230, "w": 80, "h": 230, "r": 30, "fill": "#e0e0e8" },
      { "name": "head", "type": "ellipse", "y": -270, "rx": 38, "ry": 42, "fill": "#e0e0e8" } ] }
  ] } }
] }
```

```json
{ "scene": "rooftop-wide", "parent": "board", "name": "notes",
  "shapes": [
    { "kind": "arrow", "from": [1450, 650], "to": [900, 650], "width": 8 },
    { "kind": "bubble", "x": 1300, "y": 140, "w": 420, "h": 140, "tail": [1480, 470], "text": "(panting)", "fill": "#ffffff", "stroke": "#111111" }
  ] }
```

Render each board at `size: 384`. Composition rules while boarding:

- Rule of thirds: eyes and horizons on third lines (y = 360 or 720), subjects
  on x = 640 or 1280.
- Leave **lead room** in front of a face or a moving subject.
- Keep the horizon level unless the shot is meant to feel wrong.
- Strongest value contrast at the subject.

## 9. Rough animatic

Give each board its main motion so timing can be judged:

```json
{ "scene": "rooftop-wide", "items": [
  { "preset": "move", "target": "hana-stand", "from": [1500, 780], "to": [900, 780], "start": 0, "end": 60, "ease": "ease-out" },
  { "preset": "bob", "target": "hana-stand", "amplitude": 4, "period": 12, "start": 60, "end": 95 }
] }

{ "scene": "hana-looks-up", "items": [
  { "preset": "zoom", "from": 1, "to": 1.12, "start": 0, "end": 47 }
] }
```

Export the film as a GIF (`export {"kind":"film","format":"gif"}`) or watch
shots in the app. Judge rhythm, not drawings.

## 10. Review as contact sheets

- Per shot: `render {"scene": "rooftop-wide", "frames": [0, 30, 60, 95], "size": 1200}`.
- Whole board: render frame 0 of every shot at `size: 384` in storyboard order
  and read them as a strip: sizes vary, screen direction holds, eyelines meet,
  the story is clear without dialogue.
- `film {"action":"get"}` gives the total duration; compare it with the target.
- Ask the person once the board is complete:
  `review {"action":"request","scene":"rooftop-wide","message":"Board v1 for the rooftop sequence: does the pacing work?","wait":300}`.
- Set `shot.status` to `review`, then `done` when approved.

## Common failure modes

- Every shot a medium shot: no rhythm. Alternate sizes.
- Crossing the line by accident: characters seem to swap places.
- Dialogue shots longer than their line: dead air. Line length + 12 frames.
- Over-drawn boards: slow, and they discourage changes. Shapes and arrows.
- Missing establishing shot: the audience does not know where they are.
- Shot metadata left empty: other agents cannot animate the shot without asking.

See `references/shot-types.md` for a compact shot vocabulary with framing
numbers and camera move recipes.
