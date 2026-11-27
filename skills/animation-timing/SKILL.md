---
name: animation-timing
description: Timing and spacing with keyframes at 24 fps - the 12 principles as keys and eases (anticipation, overshoot, slow in/out, arcs, follow-through, squash and stretch), ones/twos/threes, holds and moving holds, cycles, lip-sync, blinks and camera moves.
tags: [animation, timing, keyframes, easing, cycles, lipsync]
---

# Animation timing

**Timing** is how many frames an action takes; **spacing** is how far things
move between frames (set by eases). Good animation is mostly holds, clear key
poses and well-chosen eases, not lots of keys.

## Frame maths (24 fps)

- frames = seconds × 24. 1 s = 24 f, 0.5 s = 12 f, 0.25 s = 6 f, 1/3 s = 8 f.
- Frames are 0-based: a 72-frame shot runs 0-71. Put final keys on
  `duration - 1`, not `duration`.
- An `ease` on a key shapes the motion **from that key to the next one**.
- Hold = two keys with the same value; or `"ease": "hold"` to jump at the next key.

Useful durations: blink 6-8 f total, head turn 6-10 f, a quick take 8-12 f,
a wave cycle 12-16 f, a walk step 12 f, a run step 6 f, a punch 4-6 f,
a dialogue word about 8 f.

## Ones, twos and threes

- **Ones** (new value every frame): interpolated keys play on ones. Use for
  camera moves, fast action, effects, anything sliding.
- **Twos** (new pose every 2 frames): the anime/hand-drawn look for character
  motion. Use paint cels or switch groups with `cycle` `every: 2`, or keys with
  `"ease": "hold"` every 2 frames.
- **Threes**: limited animation, talking heads, background crowds. Cheaper,
  choppier; fine for subtle motion.

Mixing is normal: character on twos, camera on ones. Fast motion on twos
strobes; switch it to ones.

## The principles as keys

**Slow in / slow out** - `ease-in-out` between resting poses; `ease-out` when
something starts fast and settles (a throw landing); `ease-in` when something
starts slow and speeds up (a fall).

**Anticipation** - a small opposite move first. Either key it (crouch 6 frames
before a jump) or use `back-in`, which dips backwards before going.

**Overshoot and settle** - `back-out` goes past the target and returns;
`elastic-out` wobbles (springy, cartoony); `bounce-out` for drops onto a
surface.

**Arcs** - natural motion follows curves. Key `x` and `y` separately with
different eases: horizontal `linear`, vertical `ease-out` going up and `ease-in`
coming down gives a parabola. Rotation around a joint pivot also makes arcs.

**Follow-through and overlap** - secondary parts (hair, scarf, forearm, tail)
copy the main motion 2-4 frames later, with overshoot. Same values, keys
shifted later.

**Squash and stretch** - key `scale_x` and `scale_y` in opposite directions,
keeping volume (scale_x × scale_y ≈ 1): squash 1.3 × 0.75 on impact, stretch
0.85 × 1.2 while moving fast. Put the `pivot` at the contact point (bottom
centre) so the squash stays on the ground.

**Timing and exaggeration** - fewer frames = heavier impact, faster feel. Push
extreme poses 20-30% further than feels natural; at speed they read as normal.

**Staging and appeal** - one action at a time, readable silhouette in each key
pose (check with `render frames`).

## Example: bouncing ball (arcs, ease, squash)

Ball `ball` (ellipse, `pivot` at its bottom: `[0, 40]` for `ry` 40). One bounce
cycle of 24 frames from the top at y 300 to the floor at y 900:

```json
{ "scene": "ball-test", "message": "bounce with squash", "ops": [
  { "op": "keys", "target": "ball", "prop": "x", "keys": [{ "frame": 0, "value": 300 }, { "frame": 47, "value": 1500 }] },
  { "op": "keys", "target": "ball", "prop": "y", "keys": [
    { "frame": 0, "value": 300, "ease": "ease-in" }, { "frame": 12, "value": 900, "ease": "ease-out" },
    { "frame": 24, "value": 420, "ease": "ease-in" }, { "frame": 36, "value": 900, "ease": "ease-out" }, { "frame": 47, "value": 560 }] },
  { "op": "keys", "target": "ball", "prop": "scale_y", "keys": [
    { "frame": 9, "value": 1 }, { "frame": 11, "value": 1.2 }, { "frame": 12, "value": 0.7 }, { "frame": 14, "value": 1.1 }, { "frame": 16, "value": 1 },
    { "frame": 33, "value": 1 }, { "frame": 35, "value": 1.15 }, { "frame": 36, "value": 0.8 }, { "frame": 38, "value": 1 }] },
  { "op": "keys", "target": "ball", "prop": "scale_x", "keys": [
    { "frame": 9, "value": 1 }, { "frame": 11, "value": 0.85 }, { "frame": 12, "value": 1.35 }, { "frame": 14, "value": 0.92 }, { "frame": 16, "value": 1 },
    { "frame": 33, "value": 1 }, { "frame": 35, "value": 0.88 }, { "frame": 36, "value": 1.22 }, { "frame": 38, "value": 1 }] }
] }
```

Check with `render {"frames": [0, 6, 10, 12, 14, 18, 24], "size": 1200, "onion": true}`:
spacing wide near the floor, tight at the top; squash only on the contact frame.

## Example: jump with anticipation and follow-through

```json
{ "scene": "shot-05", "message": "jump", "ops": [
  { "op": "keys", "target": "hana", "prop": "y", "keys": [
    { "frame": 0, "value": 900, "ease": "ease-in-out" }, { "frame": 8, "value": 930, "ease": "ease-out" },
    { "frame": 20, "value": 640, "ease": "ease-in" }, { "frame": 32, "value": 900, "ease": "back-out" }, { "frame": 40, "value": 900 }] },
  { "op": "keys", "target": "hana", "prop": "scale_y", "keys": [
    { "frame": 0, "value": 1 }, { "frame": 8, "value": 0.9 }, { "frame": 11, "value": 1.08 }, { "frame": 20, "value": 1 },
    { "frame": 32, "value": 0.92 }, { "frame": 36, "value": 1 }] },
  { "op": "keys", "target": "/hana/hair-back", "prop": "rotate", "keys": [
    { "frame": 3, "value": 0 }, { "frame": 11, "value": -6 }, { "frame": 23, "value": 8, "ease": "back-out" }, { "frame": 35, "value": -3, "ease": "ease-out" }, { "frame": 42, "value": 0 }] }
] }
```

The crouch (frames 0-8) is the anticipation; the hair keys are the body's keys
shifted 3 frames later with overshoot (follow-through).

## Holds and moving holds

A dead hold (nothing changes for 2+ seconds) makes a character look like a
drawing. In a hold, keep something alive:

- a 1-2 degree head drift or a 2-4 px body drift with `ease-in-out`,
- a `bob` of amplitude 2-3 px and period 48-72 (breathing),
- blinks.

```json
{ "scene": "shot-03", "items": [
  { "preset": "bob", "target": "hana", "amplitude": 3, "period": 60, "start": 0, "end": 119 },
  { "preset": "blink", "target": "/hana/head/eyes", "open": "open", "closed": "closed", "every": 72, "hold": 3, "start": 10, "end": 119 }
] }
```

Hold key poses at least 6-8 frames so the audience can read them; big
emotional poses 12-24 frames.

## Cycles

Replacement cycles use switch groups (vector poses) or paint cels:

```json
{ "scene": "shot-06", "items": [
  { "preset": "cycle", "target": "/hana/legs", "prop": "switch", "values": ["contact", "down", "pass", "up"], "every": 3, "start": 0, "end": 95 },
  { "preset": "bob", "target": "hana", "amplitude": 6, "period": 12, "start": 0, "end": 95 },
  { "preset": "move", "target": "hana", "from": [200, 900], "to": [1700, 900], "start": 0, "end": 95 }
] }
```

Four poses × 3 frames = one step in 12 frames (a normal walk; the second step
mirrors it). Brisk walk: `every: 2` (8 frames per step). Run: 4 poses on twos
with feet off the ground in two of them. The body bob period equals the step
length. `move` with `linear` ease keeps the feet from sliding; match the
distance per step to the stride length.

Paint-cel cycles: draw cels 0..n on one paint layer (`cel` in `paint`), then
`cycle` with `"prop": "cel"` and numeric `values`.

## Lip-sync and blinks

```json
{ "scene": "shot-03", "items": [
  { "preset": "lipsync", "target": "/hana/head/mouth", "text": "Wait for me!", "start": 22, "end": 58, "shapes": ["closed", "half", "open"] }
] }
```

- Start the mouth 1-2 frames **before** the line is heard; end on `closed`.
- About 3 words per second (8 frames per word); a 3-word line needs 24-36 frames.
- Each mouth shape holds at least 2 frames; fewer reads as jitter.
- Shouts use `wide`; happy lines can end on `smile`.

Blinks: every 2-4 s, 2-3 frames closed (`hold`). Blink on head turns and on
cuts of thought. Never blink both characters in sync.

## Camera moves

Start camera moves 6-12 frames after the cut and end them before the next cut,
always `ease-in-out` unless following fast action. Pushes of 10-20% feel
cinematic; more is a zoom. Keep pans under about 25 px per frame at 24 fps or
the background strobes.

## Check the timing

1. Contact sheet of the key frames: `render {"frames": [0, 8, 20, 32, 40], "size": 1200}`.
2. `onion: true` on a frame between keys: spacing should change smoothly.
3. Export a quick GIF at `size: 480`, `fps: 24` and watch it at full speed.
4. Ask: can I read each key pose? Does each action have anticipation, action,
   and follow-through? Is anything moving at constant speed by accident?

## Common failure modes

- Everything `linear`: robotic. Use eases on almost every key.
- Keys on every frame: unreadable, hard to change. Key extremes and breakdowns.
- Final key at `duration`: the shot ends before reaching it.
- Overlap missing: everything stops on the same frame. Offset secondary parts.
- Holds too short: poses flash by. 6-8 frames minimum.
- Squash without volume: scale_y down without scale_x up looks like shrinking.

See `references/timing-charts.md` for frame tables, spacing charts and timing
for common actions.
