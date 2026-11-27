# Design system

Kaer Studio follows the Kaer look: **pure white canvas, neutral greys, one
teal accent, soft graphite in dark mode**. Minimal, compact, organised. The
studio's job is to make agent work visible and steerable without getting in
the way of the art.

## Principles

1. **Three planes, told apart by tone more than lines.** The rail/side panels
   sit a step off the canvas; the stage (where art lives) is the deepest
   plane; raised things (popovers, sheets, the composer) lift off it.
2. **Compact and joined.** Popovers attach to their trigger (shared edge, same
   surface, no gap), group actions into a few labelled sections, rows 26–28 px,
   type 12–13 px. Never a big floating card with a long generic icon list.
3. **One accent.** Kaer teal marks agent activity, focus and the one primary
   action on a surface. Everything else is ink and grey.
4. **Numbers are data.** Coordinates, frames, timecodes and sizes use the mono
   font with tabular numerals.
5. **Agents are visible.** Every agent has a colour, a presence chip, a cursor
   on the stage while it works, and a line in the activity feed. Live work
   shows the 3×3 grid loader, never a spinner or a pulsing dot.
6. **Keyboard first.** Every tool and area has a shortcut; ⌘K finds anything.
7. **Quiet motion.** 120–160 ms ease-out; nothing bounces.

## Tokens

```css
--font: "Inter Variable", Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
--font-display: "Instrument Serif", ui-serif, Georgia, serif;   /* empty states, sheet titles */
--mono: ui-monospace, "SF Mono", Menlo, Consolas, monospace;

/* light */                         /* dark */
--bg:            #ffffff            #181818
--bg-app:        #ffffff            #141414
--rail:          #f7f7f7            #1c1c1e
--panel:         #ffffff            #1f1f1f
--stage:         #f0f0ef            #111111
--sunken:        #f5f5f5            #262626
--hover:         #f2f2f2            #282828
--active:        #ebebeb            #2f2f2f
--border:        #ebebeb            #272727
--border-strong: #dcdcdc            #363636
--text:          #141414            #ededed
--text-2:        #5e5e5e            #adadad
--text-3:        #8a8a8a            #8f8f8f
--accent:        #0b9d89            #2dd4bf     /* Kaer teal */
--accent-ink:    #087565            #5eead4
--accent-soft:   #e2f4f0            rgba(45,212,191,.13)
--danger:        #e5484d            #ff6369
--warn:          #f59e0b            #fbbf24
--ok:            #22c55e            #4ade80
```

Agent colours (presence, cursors, activity): teal `#0b9d89`, amber `#d97706`,
violet `#7c3aed`, blue `#2563eb`, rose `#e11d48`, lime `#65a30d`. Teal is the
built-in assistant's alone; agents and CLI sessions (`kaer-studio call`) take
the others in rotation, in order of arrival. The person is ink (`--text`).

Radii 4 / 6 / 8 / 12. Shadows only on raised surfaces. Hairlines are
`--border`; separators inside panels are tone shifts or 1 px lines at 60%.

## Layout

```
┌──┬─────────────────────────────────────────────────────────────────────┐
│● │ Project ▾ › Shot 03 · Rooftop          ◉◉ 2 agents   ⌘K   Export  │ 40px top bar
├──┼──────────┬───────────────────────────────────────────┬──────────────┤
│◫ │ Layers   │ tool options bar (32px)                    │ Inspect │ AI │
│▦ │          │┌──┐                                        │              │
│◩ │          ││V ││            stage (artboard,             │              │
│◎ │          ││P ││            agent cursors,               │              │
│✦ │          ││B ││            selection)                   │              │
│⌁ │          │└──┘                                         │              │
│⇩ │          ├──────────────────────────────────────────────┤              │
│  │          │ timeline (shots only, collapsible)           │              │
│⚙ │          │                                              │              │
└──┴──────────┴──────────────────────────────────────────────┴──────────────┘
48px rail · 240px left pane · stage · 280px right pane
```

**Rail** (48 px, icons 18 px, tooltips with shortcuts): Studio ⌘1, Board ⌘2,
Library ⌘3, Agents ⌘4, Skills ⌘5, Connections ⌘6, Renders ⌘7; Settings at the
bottom. The Kaer mark at the top opens the project switcher. On macOS the top
bar leaves room for the window buttons.

**Areas are separate.** Each area owns its panes; no area's chrome leaks into
another. Only the rail and top bar are shared.

### Studio
Layers (tree, 26 px rows: eye, lock, type glyph, name, agent dot when an agent
touched it last) · tool strip (V select, H hand, P pen, R rect, O ellipse,
I ink, B brush, E eraser, G fill, T text, K eyedropper, Z zoom) · options bar
for the active tool · stage with artboard, dot grid, rulers off by default,
zoom badge · right pane tabs: **Inspect** (transform, appearance, fill, stroke,
effects, type, animation keys; scene settings when nothing is selected) and
**Assistant** (built-in agent chat bound to this scene) · timeline for shots:
transport, timecode, frame ruler, tracks with key diamonds, onion skin.

### Board
Storyboard grid of 16:9 shot cards (thumbnail, number, title, duration,
status), drag to reorder; detail pane for action / dialogue / camera / notes;
stills shelf; film strip with total runtime and audio lanes; Export film.

### Library
Tabs: Pieces (saved characters/props with thumbnails), Assets (images, audio),
Palettes. Drag onto the stage to place. Import by drop or picker.

### Agents
Connect panel (copy-ready setup for Claude Code, Cursor, any MCP client; stdio
command and HTTP URL + token), live sessions with presence and activity,
activity feed (who did what, when, in which scene; undo per change), review
requests (render + message + Approve / Request changes), assistant threads.

### Skills
Grouped list (Built-in, Yours, Project) with search; reader with rendered
markdown and file list; editor for SKILL.md; enable/disable; copy a built-in to
customise; import a folder.

### Connections
External MCP servers: list with state dot and tool count; add (stdio command
or HTTP URL + headers, or paste a JSON config) and edit; tools browser with
schemas; test call; stderr log; trust toggle for the assistant.

### Renders
Jobs with progress (grid loader while running), outputs gallery with inline
player for GIF/MP4/WebM, reveal in Finder, copy path.

### Settings
General (workspace, theme), Assistant (provider, model, key), Server (port,
token, regenerate), Rendering (ffmpeg, defaults), Shortcuts, About.

## Components

Button (primary = ink pill; accent only for the one key action), IconButton
(28 px), Segmented, Menu (joined to trigger), Sheet (centred, grain-gradient
art header, used for New project / Add connection / confirmations), Tabs
(text tabs with 2 px underline), Field / NumberField (drag the label to scrub),
Slider (thin track), ColorField + ColorPopover (SV square, hue strip, alpha,
hex, project palette swatches, eyedropper), Toggle, Select (compact), Tooltip
(with shortcut), Kbd, GridLoader (3×3, 12 px), Empty (Instrument Serif line +
halftone texture + one action), Toast (bottom-centre, 1 line), Splitter.

## Icons

Own set, 16 px grid, 1.5 px stroke, round caps and joins, `currentColor`.
No icon fonts, no third-party sets.
