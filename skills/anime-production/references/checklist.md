# Production checklist

Tick every item before moving to the next stage. Record decisions in the
project brief or in `shot.notes` so other agents see them.

## Brief
- [ ] Logline: who wants what, what is in the way (one sentence).
- [ ] Length target in seconds and frames (24 fps).
- [ ] Look: style, palette mood, references named in words.
- [ ] Characters (1-2), locations (1-3), dialogue budget (3-6 lines).
- [ ] Brief saved with `project update`; person approved or assumptions stated.

## Beats and script
- [ ] 5-7 beats; climax in the last third.
- [ ] Every beat has a visual, not only dialogue.
- [ ] Lines 2-6 words, `NAME: line` format.
- [ ] Read-aloud timing within ±10% of the target.

## Characters
- [ ] Silhouette test passes at 256 px; cast silhouettes differ.
- [ ] Palette saved per character (5-7 colours).
- [ ] Turnaround (front, 3/4, side, back) on the character sheet.
- [ ] Rig: joints pivot at 0,0; `mouth` and `eyes` switch groups with standard
      state names; names targetable (`/hana/head/mouth`).
- [ ] Saved to the library with notes (height, switches, palette).

## Storyboard
- [ ] 8-12 shot scenes, `kind: "shot"`, numbered, with action/dialogue/camera.
- [ ] Sizes vary between cuts; establishing shot present.
- [ ] 180-degree line respected; screen direction consistent.
- [ ] Durations add up to the target (`film get`).
- [ ] Rough animatic watched at speed.
- [ ] Person approved the board.

## Layouts and backgrounds
- [ ] One background per location, saved to the library.
- [ ] Depth groups with parallax (0.1 / 0.3 / 0.6 / 1 / 1.3).
- [ ] Wide enough for each shot's camera move.
- [ ] Colour script made; palette per sequence saved.

## Animation
- [ ] Key poses read as silhouettes (contact sheet per shot).
- [ ] Anticipation, overshoot, follow-through on main actions.
- [ ] No dead holds longer than 2 s (moving holds, blinks).
- [ ] Final keys on `duration - 1` or earlier.
- [ ] Walks: feet do not slide (move speed matches stride).

## Colour, effects, camera
- [ ] Grade group per sequence, `parallax: 0`.
- [ ] Shadow tone and light direction consistent within a sequence.
- [ ] Effects timed to the frame and switched off afterwards.
- [ ] Camera moves eased, inside the shot, no empty edges.

## Sound and text
- [ ] Lip-sync on every on-screen line; mouths close at the end.
- [ ] Blinks on every visible character, offset between characters.
- [ ] Subtitles enabled and identical to the dialogue.
- [ ] Audio clips placed, music under dialogue (-6 to -10 dB).

## Review and delivery
- [ ] Pinned comments read and resolved.
- [ ] Every shot's `shot.status` is `done`.
- [ ] Contact strip of all shots checked for continuity across cuts.
- [ ] Person approved the final cut.
- [ ] Film exported; path reported; poster still exported.

## Multi-agent hygiene
- [ ] Shared pieces only edited by the lead agent.
- [ ] Every batch had a `message`; `expect_rev` used on edits.
- [ ] No agent undid another agent's change without asking.
- [ ] Checkpoint made before the final polish pass (`history checkpoint`).

As a single call to set status when a shot passes all gates:

```json
{ "action": "update", "id": "shot-08", "set": { "shot.status": "done" } }
```
