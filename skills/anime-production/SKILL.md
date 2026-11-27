---
name: anime-production
description: End-to-end pipeline for a complete anime short - brief, beat sheet, script, character rigs, storyboard, backgrounds, key poses, in-betweens, colour, camera, lip-sync, subtitles and audio, review with the person, export - with a 30-60 s template, quality gates and multi-agent parallelisation.
tags: [anime, production, pipeline, film, short, workflow]
---

# Anime production

This is the whole pipeline for a 30-60 second anime short, from a one-line idea
to an exported film. Each stage has a **quality gate**: do not start the next
stage until the gate passes. Stages link to the craft skills; read them when you
reach the stage.

```
brief -> beats -> script -> characters + rigs -> storyboard -> layouts/BGs
      -> key poses -> in-betweens -> colour/compositing -> camera
      -> lip-sync + blinks -> subtitles + audio -> review -> export
```

## 0. Set up

```json
{ "action": "create", "name": "Last Train", "template": "anime", "width": 1920, "height": 1080, "fps": 24, "brief": "Logline: a girl races across a night city to return a lost ticket before the last train leaves. 40 s, hopeful, cel-shaded TV anime look, night blues with warm lamp light." }
```

The `anime` template gives a character-sheet still and three empty shots. Read
`project {"action":"info"}` and `review {"action":"comments"}` before planning.

## 1. Brief and logline

The brief fixes: logline (one sentence: who wants what, what is in the way),
length (30-60 s), tone, look (reference style, palette mood), characters (1-2 for
a short), locations (1-3), dialogue (little; 3-6 lines), ending image.
**Gate:** the person approves the brief (`review request` with `wait`), or the
request was explicit enough that you can state your assumptions in one line.

## 2. Beat sheet

5-7 beats with target lengths, written into the brief or a note:

| beat | job | share of runtime |
|---|---|---|
| hook | an image that raises a question | 8-10% |
| setup | who, where, what they want | 15% |
| turn | the problem appears | 10% |
| push | the attempt, rising energy | 25-30% |
| climax | the peak moment | 10-15% |
| resolution | the result, emotion lands | 15% |
| button | a final small beat (a smile, a joke) | 5-8% |

**Gate:** every beat has a clear visual; the climax is in the last third.

## 3. Script with dialogue

Per beat: what we see (action lines, present tense, visual), and dialogue as
`NAME: line`. Short lines (2-6 words) read better as subtitles and are easier to
lip-sync. About 3 words per second; a 40 s short rarely needs more than 40 words.
**Gate:** read the script aloud with timings; total within ±10% of the target.

## 4. Characters and rigs

Follow `character-design`: silhouette, palette, turnaround on the character
sheet, then a rig with joint pivots and switch groups (`mouth`
closed|half|open|wide|smile, `eyes` open|half|closed). Save each character to
the library. Follow `line-art-and-color` for ink and flats if the style is cel.
**Gate:** the rig checklist (`character-design`, `references/rig-checklist.md`)
passes; a rig-test contact sheet looks right; palettes saved.

## 5. Storyboard

Follow `storyboarding`. Create one shot scene per board panel with full
`shot` metadata and durations. Use `references/shot-template.json` as the
starting structure (8-12 shots). Thumbnail with simple shapes; add a rough
animatic (main moves, camera).
**Gate:** board contact strip reads as a story without dialogue; film duration
(`film {"action":"get"}`) within ±10% of the target; person approves the board.

## 6. Layouts and backgrounds

Follow `backgrounds` and `color-scripting`. Build each location once as a still
with depth groups (`sky`, `far`, `mid`, `stage`, `fg`) and `parallax`, save to
the library, place into every shot set there. Make the colour script now and
save a palette per sequence.
**Gate:** every shot has its background placed, horizon and ground line match
the board, layers wide enough for the camera move, colour script approved.

## 7. Key poses

Place the character from the library into each shot (`library place`), then key
the story poses only: start pose, extremes, end pose. Use `hold` eases so the
animatic shows clean pose-to-pose:

```json
{ "scene": "shot-03", "message": "key poses", "ops": [
  { "op": "keys", "target": "hana", "prop": "x", "keys": [{ "frame": 0, "value": 1500, "ease": "hold" }, { "frame": 18, "value": 1180, "ease": "hold" }, { "frame": 40, "value": 760, "ease": "hold" }, { "frame": 71, "value": 700 }] },
  { "op": "keys", "target": "/hana/head", "prop": "rotate", "keys": [{ "frame": 0, "value": 0, "ease": "hold" }, { "frame": 40, "value": -10, "ease": "hold" }, { "frame": 71, "value": -4 }] },
  { "op": "keys", "target": "/hana/arm-front", "prop": "rotate", "keys": [{ "frame": 0, "value": 10, "ease": "hold" }, { "frame": 18, "value": -40, "ease": "hold" }, { "frame": 40, "value": -110, "ease": "hold" }] }
] }
```

**Gate:** `render {"frames": [0, 18, 40, 71], "size": 1200}`: every key pose reads
as a silhouette, staging is clear, screen direction matches the board.

## 8. In-betweens

Follow `animation-timing`. Replace the `hold` eases with real eases, add
breakdowns (the in-between pose that defines the arc), anticipation, overshoot
and follow-through (secondary parts 2-4 frames late). Character motion on twos
where the style wants it; cycles for walks and runs.
**Gate:** `onion: true` renders show smooth spacing; a 480 px GIF of the shot
plays without pops; no limb rotates around the wrong pivot.

## 9. Colour and compositing

Apply the sequence grade group (`parallax: 0`, `soft-light` tint, `screen`
light spill, `multiply` vignette) from `color-scripting`, cel shadows and
highlights on characters per lighting setup, effects from `effects`.
**Gate:** all shots of a sequence look like one place and time at 256 px side
by side; characters' colours stay recognisable.

## 10. Camera

Camera moves from the board's `shot.camera`: `pan`, `zoom`, `shake`, or camera
keys. Start moves 6-12 frames after the cut, end before the next, `ease-in-out`.
**Gate:** no empty edges at any frame (`render frames` first, middle, last).

## 11. Lip-sync and blinks

See `references/lip-sync.md`. `lipsync` preset per line on the speaking
character's mouth, starting 1-2 frames before the line; `blink` every 60-96
frames on every visible character, offset between characters.
**Gate:** every dialogue line has mouth motion that ends closed; no character
goes more than 5 s without blinking.

## 12. Subtitles and audio

Dialogue in each shot's `shot.dialogue` becomes subtitles. Add music and sound
on the film timeline:

```json
{ "action": "get" }

{ "action": "audio_add", "path": "/abs/path/theme.mp3", "start": 0, "gain_db": -8, "name": "theme" }

{ "action": "subtitles", "enabled": true }
```

`film get` returns each shot's start frame; a sound effect for shot 8's impact at
its frame 40 goes at `start` = shot 8 start + 40. Keep music 6-10 dB under
dialogue. Only use audio files the person provided or approved.
**Gate:** subtitles appear in the right shots; audio starts and ends cleanly.

## 13. Review loop with the person

Ask at the gates that matter (brief, board, first animated shot, final cut),
with a specific question and a frame that shows it:

```json
{ "action": "request", "scene": "shot-08", "frame": 40, "message": "Climax impact frame. Is the hit strong enough, or should the shake be bigger?", "wait": 600 }
```

Apply notes, re-render the same frames, and say what changed. Read pinned notes
with `{"action":"comments","unread":true}` before each review round. Set
`shot.status` to `review` when you ask and `done` when approved.

## 14. Export

```json
{ "kind": "film", "format": "mp4", "size": 1920, "wait": 600 }
```

Without ffmpeg export `"format": "gif"` at `size: 960`, or `frames` per shot.
Also export a poster still of the best frame:
`{"kind": "image", "scene": "shot-09", "format": "png", "size": 1920}`.
**Gate:** the job finished without errors, the first and last frames of the
film render correctly, and the person has the file path.

## 30-60 s short template

`references/shot-template.json` holds 11 shot `scene create` calls totalling
936 frames (39 s). The rhythm:

| # | size | beat | frames | seconds |
|---|---|---|---|---|
| 1 | EWS | hook: the place | 96 | 4.0 |
| 2 | WS | setup: hero introduced | 96 | 4.0 |
| 3 | MS | setup: the want | 72 | 3.0 |
| 4 | CU | turn: the problem (line) | 60 | 2.5 |
| 5 | INS | turn: the object | 48 | 2.0 |
| 6 | WS | push: the attempt starts | 72 | 3.0 |
| 7 | MS | push: faster | 36 | 1.5 |
| 8 | FS | climax: the peak (impact) | 48 | 2.0 |
| 9 | CU | resolution: emotion (line) | 120 | 5.0 |
| 10 | WS | resolution: the result | 144 | 6.0 |
| 11 | title | button + title card | 144 | 6.0 |

Scale by adding push shots (for 60 s) or merging 6-7 (for 30 s); keep the long
holds at 9-10.

## Working with several agents

A short parallelises well by shot once the shared pieces exist.

1. **Lead agent** (first, alone): brief, beats, script, board, colour script,
   characters + rigs, backgrounds, grade groups, palettes. Everything shared
   goes into the library with clear names and notes.
2. **Shot agents** (in parallel, one shot each): place library pieces, animate,
   composite, lip-sync their shot only. They never edit the library items or
   other shots; if a shared piece is wrong they report it to the lead.
3. **Rules**: read before writing; `expect_rev` on every mutating call; one
   `message` per batch saying what and why; undo only your own changes
   (`history undo` without `id`); update `shot.status` (`wip`, `review`).
4. **Lead review**: contact sheet of every shot, check continuity across cuts
   (screen direction, positions at cut points, lighting), then the person's
   review, then export.

Name things the same way everywhere: shot scenes `shot-01`…, characters by name,
groups `bg`, `fx-…`, `grade`. Per-author history makes it clear who changed what.

## Common failure modes

- Animating before the board is approved: weeks of work in the wrong shots.
- Characters rebuilt per shot instead of placed from the library: they drift.
- Too much dialogue: subtitles fly by, lip-sync dominates. Show, don't tell.
- Every shot the same length: no rhythm. Use the template's long and short shots.
- Final export without a last review: notes pinned by the person get missed.

References: `references/checklist.md` (gates as a checklist),
`references/lip-sync.md`, `references/shot-template.json`.
