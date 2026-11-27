# Rig checklist

Run through this before `library save`. A rig that fails one item will cost
every animator (agent or person) time in every shot.

## Structure

- [ ] One root group per character, named after the character (`hana`).
- [ ] Root origin at the feet centre (ground contact), `pivot` `[0, 0]`. Placing
      the character at `y` = ground line then just works.
- [ ] Parts as groups, at most 3 levels below the root.
- [ ] Stacking order bottom to top: back arm, back leg, hair-back, torso, front
      leg, head, front arm. Re-check it for the 3/4 and side views.
- [ ] No stray nodes at the root besides the parts (sketches and guides deleted).

## Joints and pivots

- [ ] Every rotating part is a group whose local (0, 0) is the joint.
- [ ] `pivot` set explicitly to `[0, 0]` on each such group (groups made with
      children otherwise pivot at their content centre).
- [ ] Shoulder, elbow, wrist, hip, knee, neck pivots tested with a rotate key of
      ±30 degrees: nothing detaches, nothing rotates around its middle.
- [ ] Overlaps at joints: the upper part's end is round and covers the lower
      part's start, so rotation never shows a gap.

## Switch groups

- [ ] `mouth` is a switch group with children named exactly `closed`, `half`,
      `open`, `wide`, `smile`.
- [ ] `eyes` is a switch group with children named exactly `open`, `half`,
      `closed` (each child holds both eyes).
- [ ] Every state drawn around the same local origin; flipping through the
      states in a contact sheet shows no jumping.
- [ ] Default `switch` values: mouth `closed`, eyes `open`.
- [ ] Optional switch groups follow the same pattern: `hand-front`
      (`open`, `fist`, `point`), `brows` states, alternative `head` angles
      (`front`, `three-quarter`, `side`).

## Names and ids

- [ ] Names are lowercase-hyphen and standard: `head`, `face`, `eyes`, `brows`,
      `mouth`, `hair-front`, `hair-back`, `torso`, `arm-front`, `forearm`,
      `hand`, `arm-back`, `leg-front`, `leg-back`.
- [ ] Ids carry the character prefix (`hana-head`) so several characters can
      share a scene.
- [ ] `read {"target": "hana", "depth": 3}` shows no auto names like `path-12`
      on parts anyone will animate.
- [ ] Name paths resolve: `/hana/head/mouth`, `/hana/head/eyes`,
      `/hana/arm-front/forearm`.

## Looks

- [ ] Palette saved (`library palette`) and the rig uses exactly its colours.
- [ ] Line weight consistent: silhouette 6-8 px, inner 3-5 px at 1080p.
- [ ] Silhouette test passes at 256 px.

## Motion test (contact sheet)

Key this, render `frames: [0, 6, 12, 18, 24]`, then undo the keys:

```json
{ "scene": "hana-sheet", "message": "rig motion test", "ops": [
  { "op": "keys", "target": "/hana/arm-front", "prop": "rotate", "keys": [{ "frame": 0, "value": 0, "ease": "ease-in-out" }, { "frame": 12, "value": -60, "ease": "ease-in-out" }, { "frame": 24, "value": 0 }] },
  { "op": "keys", "target": "/hana/arm-front/forearm", "prop": "rotate", "keys": [{ "frame": 0, "value": 0, "ease": "ease-in-out" }, { "frame": 12, "value": -45, "ease": "ease-in-out" }, { "frame": 24, "value": 0 }] },
  { "op": "keys", "target": "/hana/head", "prop": "rotate", "keys": [{ "frame": 0, "value": 0, "ease": "ease-in-out" }, { "frame": 12, "value": 10, "ease": "ease-in-out" }, { "frame": 24, "value": 0 }] },
  { "op": "keys", "target": "/hana/head/mouth", "prop": "switch", "keys": [{ "frame": 0, "value": "closed" }, { "frame": 6, "value": "half" }, { "frame": 12, "value": "open" }, { "frame": 18, "value": "wide" }, { "frame": 24, "value": "smile" }] }
] }
```

- [ ] Arm bends at shoulder and elbow, hand follows.
- [ ] Head tilts around the neck.
- [ ] Mouth states line up.

## Library notes

Write notes other agents need, in the `notes` of `library save`:

```json
{ "action": "save", "targets": ["hana"], "name": "Hana", "tags": ["character", "rigged"], "notes": "origin feet centre; 840 px tall (7 heads); mouth closed|half|open|wide|smile; eyes open|half|closed; arm-front > forearm > hand pivots at joints; palette Hana" }
```

- [ ] Height in px and heads.
- [ ] Switch groups and their states.
- [ ] Which parts rotate and their sensible ranges (head ±15, arm -150..40).
- [ ] Palette name.
