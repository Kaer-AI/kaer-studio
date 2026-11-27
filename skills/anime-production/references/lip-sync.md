# Lip-sync

Mouths move with the words; a viewer forgives simple shapes but not bad timing.
Kaer Studio mouths are switch groups (`closed`, `half`, `open`, `wide`,
`smile`), animated by the `lipsync` preset or by `switch` keys.

## 1. Time the line

1. Take the line from `shot.dialogue` (`HANA: Wait for me!`).
2. Estimate its length: about 3 words per second, 8 frames per word, plus 4-6
   frames for each comma and 8-12 for a full stop or dramatic pause.
3. Place it in the shot: start 6-12 frames after the cut (let the audience find
   the face), end at least 12 frames before the next cut.

"Wait for me!" = 3 words = 24 frames; with a shout, stretch "me" to 12 frames:
start 22, end 58.

If there is recorded audio, use its timing instead: `film {"action":"get"}`
gives the shot's start frame on the film timeline; subtract it from the audio
clip's frame positions to get shot-local frames.

## 2. Preset first

```json
{ "scene": "shot-04", "items": [
  { "preset": "lipsync", "target": "/hana/head/mouth", "text": "Wait for me!", "start": 22, "end": 58, "shapes": ["closed", "half", "open"] }
] }
```

`shapes` lists the mouth states from closed to most open; the preset maps the
text to them across `start`..`end`. Add `wide` as a fourth shape for shouting.

Check with a contact sheet every 2 frames across the line:

```json
{ "scene": "shot-04", "frames": [20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 60], "size": 1400 }
```

## 3. Fix by hand

Adjust specific frames with `switch` keys on the mouth (they hold until the
next key):

```json
{ "scene": "shot-04", "message": "lip-sync accents", "ops": [
  { "op": "key", "target": "/hana/head/mouth", "prop": "switch", "frame": 46, "value": "wide" },
  { "op": "key", "target": "/hana/head/mouth", "prop": "switch", "frame": 56, "value": "half" },
  { "op": "key", "target": "/hana/head/mouth", "prop": "switch", "frame": 59, "value": "closed" }
] }
```

Hand-keying a whole line, sound by sound:

| sound | shape | frames |
|---|---|---|
| M, B, P | closed | 2 (lips must close on these) |
| F, V | half | 2 |
| consonants T, D, S, N, K, G, L | half | 2 |
| E, I | half or open | 2-4 |
| A, O, U stressed | open (wide if shouted) | 3-6 |
| end of line | closed or smile | hold |

"Wait for me!" by hand, starting at 22: W `half` 22, AI `open` 24, T `half` 28,
F `half` 30, OR `open` 32, M `closed` 36, E `wide` 38-52, `half` 54, `closed` 58.

## 4. Rules

- Lead the sound by 1-2 frames: the eye reads the mouth before the ear hears.
- Never change shape on consecutive frames; minimum 2 frames per shape.
- Stressed syllables get the widest shape; unstressed ones barely open.
- Close the mouth for pauses of 6+ frames; do not flap through pauses.
- Head and brows move on the stressed word (a 2-4 degree nod, brows up), which
  sells the line more than the mouth does.
- Off-screen or back-to-camera lines need no lip-sync.
- In wide shots (face under 60 px) use only `closed` / `half`.

## 5. Blinks alongside dialogue

Blink on thought changes: at the start of a line, after a question, on a head
turn. Not mid-word.

```json
{ "scene": "shot-04", "items": [
  { "preset": "blink", "target": "/hana/head/eyes", "open": "open", "closed": "closed", "every": 72, "hold": 3, "start": 8, "end": 59 }
] }
```

## 6. Subtitles

The film's subtitles come from `shot.dialogue`. Keep it identical to what is
spoken, one `NAME: line` per line, and switch them on with
`film {"action":"subtitles","enabled":true}`. A subtitle needs at least 36
frames on screen to be read; if a line is shorter, extend the shot or merge lines.
