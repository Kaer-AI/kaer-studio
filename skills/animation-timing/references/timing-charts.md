# Timing charts (24 fps)

## Seconds to frames

| seconds | frames | | seconds | frames |
|---|---|---|---|---|
| 0.083 | 2 | | 1.5 | 36 |
| 0.125 | 3 | | 2 | 48 |
| 0.25 | 6 | | 2.5 | 60 |
| 0.333 | 8 | | 3 | 72 |
| 0.5 | 12 | | 4 | 96 |
| 0.75 | 18 | | 5 | 120 |
| 1 | 24 | | 8 | 192 |

A shot of `duration` d plays frames 0 to d-1. Timecode: frame 30 = 1 s + 6 f.

## Spacing by ease

Positions of a move from 0 to 100 over 8 frames (rounded). This is what each
ease does to the in-betweens.

| frame | linear | ease-in | ease-out | ease-in-out | back-out |
|---|---|---|---|---|---|
| 0 | 0 | 0 | 0 | 0 | 0 |
| 1 | 12 | 3 | 20 | 3 | 49 |
| 2 | 25 | 9 | 38 | 13 | 82 |
| 3 | 38 | 19 | 54 | 29 | 101 |
| 4 | 50 | 32 | 68 | 50 | 109 |
| 5 | 62 | 46 | 81 | 71 | 110 |
| 6 | 75 | 62 | 91 | 87 | 106 |
| 7 | 88 | 80 | 97 | 97 | 102 |
| 8 | 100 | 100 | 100 | 100 | 100 |

Close spacing = slow; wide spacing = fast. `back-in` mirrors `back-out` at the
start (dips below 0 first: anticipation built into the ease).

Custom curves: `cubic-bezier(x1,y1,x2,y2)`. Strong ease-out for snappy anime
motion: `cubic-bezier(0.1,0.9,0.2,1)`. Heavy start: `cubic-bezier(0.7,0,0.9,0.4)`.

## Common actions

| action | frames | notes |
|---|---|---|
| blink | 6-8 total | open, half 1, closed 2-3, half 1, open |
| head turn | 6-10 | blink in the middle; ease-in-out; slight dip on an arc |
| quick take (surprise) | 2-4 anticipation + 4-6 take + 12+ hold | squash down, stretch up, settle |
| nod | 8-12 per nod | down fast (ease-in), up slower |
| head shake | 12-16 per left-right | follow-through on hair 2 frames late |
| wave (hand) | 12-16 per back-and-forth | wrist lags the forearm 2 frames |
| point | 4-6 to extend, hold 12+ | overshoot with back-out |
| normal walk | 12 per step, 24 per stride | bob period 12, down on contact +2 frames |
| brisk walk | 8-10 per step | arms swing wider |
| run | 6-8 per step | both feet off the ground 1-2 frames |
| sprint | 4-6 per step | lean forward 10-15 degrees |
| jump | 6-8 crouch, 10-14 up, 10-14 down, 6 recovery | squash on take-off and landing |
| punch | 4-6 wind-up, 2-3 strike, 8+ hold | impact frame at the hit |
| fall over | 12-18 | ease-in to the ground, bounce-out landing |
| sit down | 18-24 | anticipation: look at the seat |
| stand up | 18-24 | lean forward first |
| object thrown | flight distance / 40 px per frame | arc: x linear, y ease-out up / ease-in down |
| door open | 10-16 | ease-out, small overshoot |
| hair settle after stop | 8-12 | back-out, 2-4 frames after the body |
| cloth settle | 12-18 | elastic-out for light fabric |

## Holds

| hold | frames |
|---|---|
| minimum readable pose | 6 |
| key pose in action | 8-12 |
| emotional pose | 12-24 |
| before a cut (let it land) | 12-24 |
| "beat" of silence | 24-48 |

## Twos and threes

To put keyed motion on twos, add a key every 2 frames with `"ease": "hold"`:

```json
{ "scene": "shot-04", "message": "arm swing on twos", "ops": [
  { "op": "keys", "target": "/hana/arm-front", "prop": "rotate", "replace": true, "keys": [
    { "frame": 0, "value": 0, "ease": "hold" }, { "frame": 2, "value": -12, "ease": "hold" }, { "frame": 4, "value": -22, "ease": "hold" },
    { "frame": 6, "value": -30, "ease": "hold" }, { "frame": 8, "value": -36, "ease": "hold" }, { "frame": 10, "value": -39, "ease": "hold" },
    { "frame": 12, "value": -40 }] }
] }
```

The values follow an ease-out spacing (big steps first, small at the end).

## Lip-sync guide

| sound | mouth shape |
|---|---|
| M, B, P | closed |
| F, V | half (lower lip under teeth if drawn) |
| E, I, S, T, D, N, K, G | half |
| A, O, U (stressed) | open |
| shouted A / O | wide |
| pauses, line end | closed |
| warm line end | smile |

Rules: change shape no faster than every 2 frames, lead the audio by 1-2 frames,
emphasise stressed syllables with the widest shape, and close the mouth for
pauses longer than 6 frames.

## Camera

| move | comfortable speed |
|---|---|
| pan | 4-25 px per frame (faster strobes) |
| push in | 0.1-0.3 zoom over 48-120 frames |
| shake | amplitude 4-8 (rumble), 12-24 (impact); 6-12 frames |
| roll | 0.5-1 degrees per frame max |

## Dialogue timing

Speech is about 3 words per second (8 frames per word). Shot length for a line:
lead-in 6-12 frames + words × 8 + tail 12 frames. Example: "Wait for me!" is 3
words: 12 + 24 + 12 = 48 frames.
