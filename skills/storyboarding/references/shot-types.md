# Shot types and camera moves

Numbers are for a 1920 × 1080 frame and a standing character about 7 heads
tall. "Head" = the character's head height on screen.

## Sizes

| code | name | framing | head on screen | typical use |
|---|---|---|---|---|
| EWS | extreme wide | landscape, figure < 10% of height | < 15 px | establish place, scale, isolation |
| WS | wide / long | full figure with lots of space | 40-80 px | geography, entrances, action |
| FS | full | head to toe, small margins | 120-140 px | body language, costume, fights |
| MWS | medium wide (cowboy) | mid-thigh up | 160-200 px | walking dialogue, group shots |
| MS | medium | waist up | 220-260 px | dialogue, gestures |
| MCU | medium close-up | chest up | 300-380 px | emotional dialogue |
| CU | close-up | face, top of head may crop | 450-650 px | reaction, important line |
| ECU | extreme close-up | eyes, mouth, hand | > 900 px | peak moment, detail |
| INS | insert | an object fills the frame | n/a | information |

Headroom: in MS-CU keep the eyes on the upper third line (y = 360); crop the top
of the head rather than leaving a gap above it in CU.

## Angles and their meaning

| angle | camera | effect |
|---|---|---|
| eye level | at the eyes | neutral, honest |
| low | below the subject, looking up | power, threat, awe |
| high | above, looking down | weakness, loneliness |
| bird's eye | straight down | pattern, fate, maps |
| worm's eye | ground level, up | monumental, comic exaggeration |
| dutch | tilted 10-25 degrees | tension, madness, disorientation |
| OTS | behind one character's shoulder | dialogue, relationship |
| POV | through a character's eyes | identification, suspense |

## Two-character coverage (dialogue)

Standard pattern for a conversation, all on one side of the line:

1. Two-shot (MWS) establishing who is where.
2. OTS on A (B's shoulder frame-left if B is on the left).
3. OTS on B (reverse).
4. Clean singles (MCU) as emotion rises.
5. CU for the key line; return to the two-shot to release tension.

## Camera moves

Write moves in `shot.camera` and build them with `animate` presets or camera
keys. At 24 fps:

| move | how | typical numbers |
|---|---|---|
| push in (dolly in) | `zoom` 1 to 1.1-1.3 | over 48-120 frames, ease-in-out |
| pull out | `zoom` 1.3 to 1 | reveal context |
| pan | `pan` camera x | 200-600 px over 48-96 frames |
| tilt | `pan` camera y | look up a tower: y 900 to 300 |
| track / follow | camera x keyed with the subject's x | same ease as the subject |
| shake | `shake` on camera | amplitude 6-20 px, 6-12 frames |
| rack focus | `blur` keys on near and far layers | 0 to 6 px over 12 frames |
| dutch roll | camera `rotate` keys | 0 to 12 degrees |

```json
{ "scene": "hana-looks-up", "items": [
  { "preset": "zoom", "from": 1, "to": 1.2, "start": 0, "end": 47 }
] }

{ "scene": "tower-reveal", "items": [
  { "preset": "pan", "from": [960, 900], "to": [960, 320], "start": 0, "end": 95, "ease": "ease-in-out" }
] }
```

Follow shot with parallax (camera keys; layers with `parallax` < 1 move less):

```json
{ "scene": "run-follow", "message": "follow camera", "ops": [
  { "op": "keys", "target": "camera", "prop": "x", "keys": [{ "frame": 0, "value": 960, "ease": "ease-in" }, { "frame": 24, "value": 1100 }, { "frame": 95, "value": 2400 }] },
  { "op": "keys", "target": "hana", "prop": "x", "keys": [{ "frame": 0, "value": 900, "ease": "ease-in" }, { "frame": 24, "value": 1040 }, { "frame": 95, "value": 2340 }] }
] }
```

Rack focus from the near flower to Hana:

```json
{ "scene": "garden-cu", "message": "rack focus", "ops": [
  { "op": "keys", "target": "fg-flower", "prop": "blur", "keys": [{ "frame": 24, "value": 0, "ease": "ease-in-out" }, { "frame": 36, "value": 8 }] },
  { "op": "keys", "target": "hana", "prop": "blur", "keys": [{ "frame": 24, "value": 6, "ease": "ease-in-out" }, { "frame": 36, "value": 0 }] }
] }
```

## Transitions between shots

| transition | meaning | length |
|---|---|---|
| straight cut | continuous time | 0 |
| cut on action | smooth continuity | 0, movement overlaps 2-4 frames |
| match cut | link two ideas by shape or motion | 0 |
| fade to black | end of a sequence, time passes | 12-24 frames out, 12-24 in |
| cross-dissolve | time passes softly | 12-24 frames |
| wipe | playful scene change | 8-16 frames |
| smash cut | shock, comedy | 0, big contrast in sound or size |

Fades and wipes are built inside the shots (see the `effects` skill).

## Board notation

In `shot.camera` use the codes above: "MS, low, push in 1.0 to 1.15". In
`shot.notes` record the line of action and anything continuity-critical:
"line: Hana L / Ren R; Hana holds the ticket in her right hand".
