# Cel shading reference

Cel shading is graphic: a few hard-edged shapes that describe form and light.
Every shape is a decision; fewer, better shapes beat many timid ones.

## Pick the light first

Write the setup down before painting a single shadow:

- **Key light direction** in screen terms: "upper left, slightly in front".
- **Key colour** (what the lights look like) and **shadow tone** (multiply colour).
- **Rim/back light**: yes or no, which side, colour.

Keep it identical for every character in a shot, and across shots of the same
scene (record it in the shot's `notes`).

## Lighting setups (multiply shadow tone, screen highlight)

| setup | shadow tone (multiply) | highlight (screen) | rim light |
|---|---|---|---|
| clear day | `#c9bce6` | `#fff4dc` | none |
| overcast | `#bfc3d6` | `#f2f2f2` (sparse) | none |
| golden hour | `#d0a0a8` | `#ffe0a8` | warm `#ffb36b`, back side |
| sunset / dusk | `#c49ab4` | `#ffd1a1` | orange `#ff8f5a` |
| night, moonlight | `#7d86c0` | `#cfe0ff` | cool `#9fc3ff` |
| night, street lamp | `#8a7aa6` | `#ffe2a0` | none or cool fill |
| warm interior | `#d9b8a0` | `#fff0d0` | none |
| neon / club | `#6d5a9c` | `#ff9ee8` and `#7ff0ff` | two colours, both sides |

As a `library` palette, ready to save:

```json
{ "action": "palette", "name": "Cel light setups", "colors": [
  { "name": "day-shade", "color": "#c9bce6" },
  { "name": "day-shine", "color": "#fff4dc" },
  { "name": "golden-shade", "color": "#d0a0a8" },
  { "name": "golden-shine", "color": "#ffe0a8" },
  { "name": "dusk-shade", "color": "#c49ab4" },
  { "name": "night-shade", "color": "#7d86c0" },
  { "name": "night-shine", "color": "#cfe0ff" },
  { "name": "interior-shade", "color": "#d9b8a0" }
] }
```

For a second, deeper shadow tone (2-tone shading) multiply the same colour
again on a second layer in the core areas only (under the chin, deep folds,
the inside of the hair mass). Two tones is the maximum for TV-style anime.

## Designing shadow shapes

- **Follow the form**: a cylinder (arm, leg, neck) gets a straight band on the
  far side; a sphere (head, shoulder) a crescent; a box (torso in a shirt)
  whole planes.
- **Cast shadows** are separate shapes: hair fringe on forehead, chin on neck,
  arm on torso. They are the strongest storytelling shadows; never skip the
  neck shadow under the chin.
- **Terminator shape**: make it a clean, slightly angular line with one or two
  intentional jags where forms change (cheekbone, knuckles). Avoid wobbly
  outlines that trace every bump.
- **Proportion**: on a front-lit face shadow covers 10-20% of the face; on a
  side-lit face 40-50%. Avoid exactly 50/50 splits except for drama.
- **Hair**: shadow under each big clump and at the roots near the parting;
  highlight as a broken band at the widest curve of the head.
- **Fabric**: shadows sit in the valleys of folds, pointing to the tension
  points (shoulders, elbows, knees, belt).
- **Eyes**: the upper part of the iris is in the lash shadow; put a darker band
  there, then the big shine on top of it.

## Highlight rules

- Only on surfaces facing the light, and only on glossy materials (hair, eyes,
  lips, metal, plastic, wet skin). Matte cloth gets no highlights.
- Size: 2-15 px at 1080p for a character about 800 px tall.
- One per surface; two on eyes.
- Placement mirrors the light: light from upper left gives highlights on the
  upper left of each form.

## Rim light

A thin band (3-8 px at 1080p) on the edge facing away from the camera, on the
side of the back light. Paint it on a `screen` layer with a hard `round`, or as
`ink` strokes in the rim colour with `"blend": "screen"` set on their group.
Rim light separates a dark character from a dark background; use it in night
and dusk shots.

## Colour holds

A coloured line in place of a black line, used where a hard black edge would be
too heavy: shadow and highlight boundaries, blush, soft folds, the inner lines
of light-coloured clothes. Rules:

- Draw holds as `ink` with the darker of the two colours that meet.
- Size 2-3 px, thinning 0.3 (holds look even).
- Close each hold onto the black line art so merged fills stay inside.

## Debugging fills

| symptom | cause | fix |
|---|---|---|
| colour floods the background | gap in line art | close the gap with a 3-4 px ink stroke, refill |
| white fringe along lines | `expand` too small, or flats above ink | `expand` 2-3; keep flats under ink |
| region stops at a faint line | sketch visible, or low tolerance | hide `sketch`; tolerance 0.15-0.2 |
| fill bleeds through thin lines | tolerance too high | lower to 0.1 |
| speckles in the region | textured brush strokes on another layer | fill on a layer whose neighbours are clean, or paint by hand |

## Review checklist

1. One light direction, one shadow tone per setup.
2. Cast shadows present (neck, fringe, arms).
3. Silhouette still reads with shading hidden.
4. Highlights few, small, on glossy surfaces only.
5. Line art crisp on top; no fringes at 2x zoom (`render` a region).
