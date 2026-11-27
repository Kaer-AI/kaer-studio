# UI behaviour

How each area of the app behaves. Visual rules live in docs/DESIGN.md; the API
in docs/ARCHITECTURE.md. Everything the UI changes goes through
`POST /api/call/:tool` as the person, so it is undoable, attributed ("You") and
visible to agents.

## Studio

### Stage
- Shows `GET /api/scene?project&scene&frame` → `{svg, geom}` inline (the SVG is
  the render). Refetch on `scene.changed` for the open scene, coalesced per
  animation frame; keep the old view until the new one arrives (no flash).
- Artboard centred on a stage-tone background with a subtle dot grid; frame
  edge is a hairline. Zoom badge bottom-left (click → 100 %, fit, 200 %, and
  Safe-area guides `⌘;`: action safe 90 %, title safe 80 %, centre mark; saved
  with the tool options, and Layout view).
- Layout view (`Shift+C`, the zoom menu, or Layout in the Camera tool's options
  bar; saved with the tool options): the stage asks for
  `GET /api/scene?…&camera=false` (and `/api/frames?…&camera=false` for
  playback and onion skin), so the SVG and `geom` are in world px with the
  camera left out, and shows past the artboard. The camera's frame (from
  `camera_at`, or the camera's tracks at the playhead during playback) is drawn
  over it with the outside dimmed and a "Camera · 150% · 12°" label; it
  follows playback, so a pan across a wide background or a push-in reads at a
  glance. Entering or leaving refits the viewport (the layers, the artboard
  and every camera key). Selection, moves, paint and ink work as usual (world
  px). With the Camera tool a drag carries the frame with the pointer, Alt-drag
  zooms it (up = closer, the frame shrinks), ⌘-drag spins it about its centre;
  release commits the same `edit` as in the camera view. A chip next to the zoom
  badge says the stage is in the Layout view and goes back. A server without
  `camera=false` (no `camera_at` in the view) gets a toast and stays in the
  camera's view.
- Pan: Space-drag, middle-drag, H tool, trackpad scroll. Zoom: ⌘/Ctrl+scroll,
  pinch, Z tool, `⌘0` fit, `⌘1` 100 %, `⌘+`/`⌘−`. Zoom about the pointer.
- Hit-testing via the `data-node` groups: click selects the top-level node under
  the pointer (or the child inside the group you entered with double-click,
  Escape leaves the group). Shift-click toggles, drag on empty stage = marquee.
- Selection overlay in screen space from `geom` (bounds + ctm): 1 px accent box,
  8 resize handles, a rotate zone just outside the corners. Drag moves; handles
  scale about the opposite corner (Shift keeps ratio, Alt from centre); rotate
  snaps 15° with Shift. Preview locally by transforming the node's `<g>`; on
  pointer-up commit once with `edit update` (one undo step). Animated props are
  keyed at the current frame instead; a one-axis drag on a uniform `scale`
  track splits it into `scale_x`/`scale_y` and keeps the other axis's keys.
  When a resize or rotation keys scale or rotation, the position shift that
  comes with it is keyed too, holding the old position at those tracks' other
  key frames, so other key poses don't move; a plain move of a static
  position stays one update. Arrows nudge 1 px, Shift 10 px (debounced into
  one edit).
- Agent cursors: on `scene.changed` with `focus` from an agent, its cursor
  (agent colour, name label) glides 160 ms ease-out to the point; changed nodes
  flash a 1 px outline in that colour for 600 ms; cursors fade after 4 s idle.

### Tools (strip on the left of the stage; options bar above it)

On a short stage the strip folds into two or more columns (each tool group
starts a row) so every tool stays above the zoom chip.

| key | tool | behaviour |
|---|---|---|
| V | Select | as above |
| H | Hand | pan |
| P | Pen | click = corner, drag = smooth point; Enter/double-click finish, Esc cancel; Shift snaps 45°; commits a `path` |
| R / O | Rect / Ellipse | drag to create, Shift = square/circle, Alt from centre |
| T | Text | click to place, edit inline, commit a `text` node on blur/⌘Enter |
| I | Ink | pointer stroke → `draw {ink:[…]}` (vector line art) into one line-art layer: the selected one (a group of paths), else a new "Ink N" group that is then selected, so the next strokes join it (Esc starts a new layer); a pen sends its pressure, a mouse none (the engine then simulates pressure from speed) |
| B | Brush | on a paint layer: pointer stroke → `paint {strokes:[…]}`; a pen sends its pressure, a mouse none (full strength); live preview on an overlay canvas until the scene refetch lands |
| E | Eraser | `paint` with brush `eraser` |
| G | Fill | `paint {fills:[{x, y, color, tolerance, expand, sample}]}` |
| K | Eyedropper | `GET /api/sample` → current colour |
| Z | Zoom | click in, Alt-click out, drag = zoom to rect |
| C | Camera | drag on the stage moves the shot's camera (Shift keeps it level), Alt-drag zooms it (up = in), ⌘-drag turns it about the frame centre; Move / Zoom / Turn in the options bar set the plain drag. The stage shows the result live; the preview moves each top-level layer by its parallax; release commits one `edit`: keys at the playhead when the camera is animated (a prop keyed for the first time also keeps its value at the camera's other keys, so only this frame changes), else a `scene` set of `camera.*`. A new drag waits until the last one's view has landed |

Options bar (32 px) shows the active tool's settings, after the paint layer
the raster tools paint on (the first selected one; picking another selected
layer there keeps the selection, so line and colour still take Shift+N
together): colour swatch (opens
ColorPopover with project palettes), size, opacity, ink thinning/taper, fill
tolerance/expand/sample. Brush, fill and ink share the one colour; a small
swatch beside it is the other of the last two colours used, and X (or a click
on it) swaps to it, so line and fill colours alternate without the picker.
The brush keeps colour, size and opacity in the bar;
its preset (Round, Pencil, Ink, Marker, Airbrush, Watercolour, Chalk, Blur) and
the less-used hardness, flow and stabilizer sit in the "Brush ▾" popover (↑ ↓
Home End pick a preset). The stabilizer (also in the Eraser options, shared) is
a pulled string up to 48 screen px plus a short moving average: the brush
trails the pointer, hand wobble never reaches the line, and the stroke still
ends where the pointer lets go. Blur softens what is already painted: it sends brush `blur` without
a colour, shows Strength (its opacity) and has no hardness or flow. In a bar
under 600 px (the minimum window with both panes open) labels move to
tooltips, the colour shows as its swatch, New paint layer and Key camera as
their icons, separators and the camera readout go, each slider folds into a
button showing its value (click for the slider), and number fields shrink to
the digits they need, so every control stays in view. Settings still wider than the bar fade at the cut
edge and scroll sideways with the wheel.
Brush or ink on a non-paint selection offers to create a paint layer.
The Camera options show the camera at the playhead (x, y · zoom · turn), Key camera
(shots: keys x, y, zoom and turn at the playhead in one change) and Reset (back to
the frame centre, 100 %, 0°; keyed when animated). Each drag, key and reset is one undo step.

### Left pane — Layers and Library
The pane's header switches between two tabs: Layers (the tree below) and
Library.

Library holds the project's pieces and images, as in the Library area, with a
search over names, tags and notes and a count per group. Drag a piece or an
image onto the stage to place it where it drops, or click it to place it in
the scene's centre; either way it is one `library place` (bounds centred on the
point) and what was placed is selected. Drop image files on the pane or the
stage, or use Import images, to add them. Empty groups say how to fill them
(Save to library in the layer menu; drop or import images). The Library area
(⌘3) manages everything else: assets of every kind and palettes.

Tree of nodes, top of the list = top of the stack. 26 px rows: eye, lock,
type glyph, name (double-click to rename), agent dot when an agent touched it
last. New layers get numbered names ("Ellipse 3", "Group 2", "Ink 1", "Paint 2")
so they read apart here and in the timeline. Drag to reorder/reparent (`edit move`). Context menu: group, ungroup,
duplicate, delete, save to library, bring forward/back. Selection syncs with
the stage; Shift-click selects a range from the last clicked row, or from the
newest selected layer when the selection came from the stage, a new layer or
an agent. New paint layers are numbered (Paint 2, Paint 3…). Paint layers show their cels as a sub-row: the cel shown at the
playhead (n/N), previous/next, and in shots "+" (New cel) and copy (start the
new cel from this drawing).

Frame-by-frame drawing: in a shot, Shift+N (or "+" on the cel row or in the
Brush, Eraser and Fill options) adds an empty cel to each selected paint layer
(line and colour stay in step; the row "+" adds to that row only) and keys
`cel` to show it from the playhead on, so earlier frames keep their drawing
(frame 0 without a `cel` track just swaps the static cel). It is one `edit`,
one undo step, naming the view's rev: a layer changed meanwhile gets a
conflict, never an overwrite. Cel requests queue in order with strokes: strokes drawn before
Shift+N land on the old cel, strokes drawn after it on the new one, and each
request keeps the frame it was made at even when the next step comes first.
Strokes paint the cel shown at the playhead frame. `cel` (like every step
prop: text, visibility, blend…) holds each key until the next. With a keyed
paint layer selected, onion skin ghosts its previous and next drawings (where
they start, so holds on twos or threes never ghost the same drawing, nor a run
showing the drawing on screen); with anything else, the frames either side.
With layers selected the ghosts show only those layers, so a still background
is not tinted over the frame; with nothing selected, whole frames. Onion skin ▾
beside the toggle sets how many drawings it ghosts (1–3 before, 0–3 after;
changing it turns onion skin on) and its opacity; earlier ghosts are tinted
red, later ones green, and each fades with distance from the playhead. A
ghost that draws the same as the frame on screen (for the ghosted layers, or
the whole frame) is left out, so a hold never tints the drawing it holds. Ghost
frames fetched at the current revision are reused while stepping back and
forth; missing neighbours are fetched in one request.

Only the rows in or near view are mounted, so scenes with thousands of layers
stay fast. Rows that agents add or remove above the view leave the rows on
screen where they are (at the very top, new rows show). Filter (the search
button or ⌘F in the pane) narrows the tree to layers whose name or id
contains the text, under their groups (dimmed); Enter selects every match,
Escape clears the filter and brings the selection into view; opening another
scene clears it too. Reordering is
off while filtering.

### Right pane — Inspect | Assistant
- **Inspect** with a selection: Transform (x, y, rotate, scale, pivot,
  opacity), Appearance (blend, visible), Switch on groups of two or more
  children (Shows: all children or one by name; key it for blinks, mouth
  shapes and poses, which hold until the next key), Fill (colour / gradient editor), Stroke
  (colour, width, cap, join, dash), Effects (blur, shadow), Type (text, font,
  size, weight, align, line height, letter spacing), Animation (tracks on the
  node). Each animatable field has a key diamond: filled = key at this frame,
  outline = animated, click toggles a key at the current frame. Multi-selection
  shows shared fields (mixed values blank). No selection: scene settings
  (name, size, fps, duration, background, camera, shot notes).
- **Assistant**: the built-in agent bound to the open scene. Streaming text,
  collapsible tool rows (grid loader while running, render thumbnails inline),
  approval cards (Allow / Always / Deny) for untrusted external tools, composer
  with image attach and ⌘Enter, stop button, thread switcher, model label.
  Without a key: a short setup card linking to Settings → Assistant.

### Timeline (shots only, collapsible, resizable)
Transport (play/pause `Space`, step `,` `.`, previous / next key `<` `>` on the
selected layers or any layer when none is selected, `Home` / `End` to the first
or last frame of the loop range (again: of the shot), loop, fps), timecode (mono;
in a narrow timeline the fps label, then the frame counter, give way so the
controls never wrap), frame ruler, playhead scrubbing, rows per animated node → per prop with key
diamonds (drag to retime → `edit move_key`, Alt-drag copies; drag on empty
lanes to marquee-select, Shift adds; ⌘C / ⌘X / ⌘V copy, cut and paste keys with
the earliest one at the playhead, onto the selected layer when the keys came
from one other node, also across shots; ←/→ nudge, Delete removes; right-click
sets the ease or pastes; keys of step props such as `cel` show as holds and
have no ease to pick; a paint layer's `cel` keys also draw exposure bars, one
per drawing numbered like an exposure sheet, on its row and its Cel row),
onion-skin toggle. Selecting a layer (on the stage, in Layers or by an agent)
opens its prop rows and scrolls the timeline to them once; later edits leave
the scroll alone. Each paste or copy is one `edit`
(one undo step); keys that would land past the last frame are left out with a
note. F5 / Shift+F5 (or right-click on the lanes) insert or remove a frame at
the playhead: later keys of the selected layers (and what is inside selected
groups) move a frame, so the drawing or pose at the playhead holds one frame
longer or shorter; removing from a one-frame hold drops its key so the next
drawing starts there. With nothing selected the whole shot retimes and grows
or shrinks by a frame; otherwise it grows only when a key would pass its end.
Presses queue: each runs on the result of the one before, at the frame it was
made at. ⌘Z / ⇧⌘Z queue the same way and wait for strokes still landing, so
⌘Z ⌘Z undoes two changes and ⌘Z right after a stroke undoes that stroke.
Playback prefetches `GET /api/frames` and swaps SVGs at the scene fps.
Shift-drag on the ruler sets a loop range (right-click the ruler: Loop from /
to this frame, Clear); playback stays inside it, starting at its first frame
when the playhead is outside, frames outside it are dimmed, and a chip in the
transport shows it (click to clear). The range belongs to the scene and lasts
the session.
Add motion (wand, transport) puts the `animate` presets in a person's hands:
with layers selected, fade in / out, pop in, slide in / out, bob, shake and
spin (a slide moves the layer in from, or out past, the nearer side edge of the
frame over one second, measured at both ends of the slide so text that types
on still clears the frame; layers whose position is already keyed are not
offered it); play
drawings on twos for a paint layer with two or more cels; cycle poses and
blink for a switch group (blink needs children named open and closed); lip
sync for a mouth group (children closed, half and open), one row per line of
dialogue: lines timed on the Board run at their cue's frames, lines from the
shot's Dialogue notes (without the "Name:" speaker or bracketed directions)
from the playhead for as long as they take to say; typewriter for text (keys
`reveal`, shown as a "Letters shown" row, so centred text types on in place). With nothing selected it moves the camera: zoom in / out,
handheld drift, shake. Each runs from the playhead for the preset's own length
(half a second for a fade in, to the end of the shot for a loop), or over the
loop range when one is set; Fade out and Slide out are exits, so they end on
the last frame instead (the shot's last half second or second, or the whole
loop range). The menu shows which. Strength (subtle, normal,
strong) sets the size (bob height, shake, zoom, spin turns) and is remembered.
One choice is one `animate` call for every selected layer it fits, so one ⌘Z
removes it; a toast names the frames it covered.
When the film has audio under the shot (Board audio lanes, `film audio_*`), a
Sound strip sticks under the ruler with each clip's waveform where it falls in
the shot; it follows clip changes live. Playback plays the sound in step (from
the playhead, cut at the loop range's end, restarted on each loop and after
waiting for frames). Stepping (, .) or dragging on the ruler or the strip plays
the frame's sound, for lip-sync; Shift-drag on the strip loops a phrase. The
speaker button (transport and strip) mutes it and is remembered. Subtitle cues
timed on the Board (`film subtitles` cues) show as pills along the strip at
their frames; a shot with cues but no audio gets the strip as Dialogue.

## Board
Grid of 16:9 shot cards (thumbnail of the middle frame, number, title, duration, status dot), drag
to reorder (`scene reorder`). Selecting a card opens the detail pane (action,
dialogue, camera, notes, status, duration → `scene update`). Film strip at the
bottom (shot segments sized by duration, each led by its middle-frame thumbnail)
with total runtime and audio lanes (`film audio_*`; each clip draws its
waveform, decoded in the page like the Studio timeline's sound strip), subtitle toggle,
Export film (job progress inline). Preview opens the whole film full-window,
from the selected shot: every shot in order at the film fps with the film's
audio and (when on) the explicit subtitle cues, frames fetched ahead per shot;
a timeline of shot segments and clips to scrub, Space, ←/→ frame, [ / ] shot,
Home / End, M mute, Esc. A shot edited meanwhile refetches its frames; a film
change reloads where the playhead is. Stills shelf for non-shot scenes.

## Library
Tabs Pieces / Assets / Palettes. Drag a piece onto the stage → `library place`
at the drop point; assets → `library place_asset`. Import by drop or picker
(`/api/upload`). Palettes editable inline (swatch grid, names).

## Agents
- **Connect**: copy-ready setup for Claude Code (`claude mcp add --transport http
  kaer-studio http://127.0.0.1:<port>/mcp --header "Authorization: Bearer <token>"`),
  stdio (`kaer-studio mcp`), and a JSON snippet for other MCP clients.
- **Sessions**: presence chips with state and activity line; an idle agent
  shows what it did last and when ("Last: rendering shot-03 · 5m ago"). Each
  assistant thread is its own row ("Assistant · <thread title>"); the top
  bar shows them as one "Assistant" chip in its liveliest state.
- **Activity**: feed from `/api/activity` + events (who, what, when, scene,
  undo button per change: the person's or an agent's; it counts as the
  person's undo, so ⇧⌘Z in that scene brings the change back).
- **Reviews**: cards with the render, the agent's message, Approve / Request
  changes (+ note) → `review decide`.
- **Threads**: assistant threads.
- `#/agents` with no tab opens Reviews when something is waiting, else
  Sessions when an agent is connected, else Connect, and writes that tab into
  the route (replacing the entry), so the view stays put when the last review
  is decided or an agent leaves.

## Skills
Grouped list (Built-in, Yours, Project) with search; reader with rendered
markdown + file list; editor for SKILL.md; enable/disable; "Customise" copies a
built-in into Yours; New skill (title, name, description, body; the title
becomes the `# heading` unless the body starts with one); import a folder.
Deleting a copy of a built-in brings the built-in back and keeps it open.
Saving sends the revision the editor opened (`skills update {rev}`): when
SKILL.md changed on disk meanwhile (another editor, an agent) the save is
refused with "Load current text" instead of overwriting it. Skill folders that
could not be loaded (bad front matter, unreadable files) are listed above the
list with the message, its location, the fix and the folder's path.

## Connections
External MCP servers: rows with state dot, tool count, trust toggle; Add sheet
(stdio command or HTTP URL + headers, or paste JSON; the name defaults to one
derived from the command or host); Edit sheet (same fields prefilled, secrets
shown as `***` and kept unless retyped; saving restarts the server via
`ext update`); restart, remove; tool browser with schemas and a test call;
stderr log. The detail says how agents name the server: its id, or its name
when that differs (`ext` resolves either).

## Renders
Jobs with progress (grid loader while running), outputs gallery with inline
player (images, GIF/APNG, MP4/WebM via `/files`), reveal in Finder, copy path.

## Settings
General (workspace, theme), Assistant (provider: Anthropic, OpenAI-compatible
or the offline demo that needs no key; model, base URL, key (write-only),
effort, refusal fallback; switching provider clears a model name the new one
can't use), Server (port, token copy/regenerate, MCP URL), Rendering (ffmpeg
path + detect, default sizes), Shortcuts, About.

## Global
`⌘K` palette (areas, commands, projects, scenes, skills), `⌘1…7` areas,
`⌘Z` / `⇧⌘Z` undo/redo the person's own changes (with none in the scene, a
toast points to Agents ▸ Activity, where any change, an agent's too, has an
Undo), toasts for results and errors (one line: what happened, without the
`rev N ·` agents read; errors with the hint), connection banner when the
server is unreachable. Projects that share a name show their id in the
project menu and ⌘K. Areas load on first open: a window left open while the
server was updated reloads into the new build when it opens an area it has
not loaded yet (at most once per 30 s), and an area that cannot load or
throws shows a panel with Reload while the rail, top bar and other areas
keep working.

Export (`⇧⌘E`, top bar) exports the frame, shot, whole film, frames, a sprite
sheet or SVG: format, size (scene size, 2× scene size, a longest edge in px or
custom), frame range, fps and loop where they apply. On a still (a scene that
is not a shot) the frame choice reads Image and has no frame to pick. It starts an `export`
job and toasts a link to Renders, then toasts again when it ends (the file's
name, or why it failed); MP4 and WebM are disabled with a hint when
ffmpeg is not found.
