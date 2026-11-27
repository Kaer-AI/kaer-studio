/**
 * Timeline (docs/UI.md, shots only; collapsible; resizable): transport,
 * timecode, frame ruler with playhead scrubbing, a camera row and one row per
 * animated node, expandable to one row per prop with key diamonds. Drag keys to
 * retime (`edit move_key`; Alt-drag copies them), drag on empty lanes to
 * marquee-select, ⌘C / ⌘X / ⌘V copy, cut and paste keys at the playhead
 * (./keyclip.ts), Delete removes them (`unkey`), right-click sets the ease
 * (`key` with the same value). Playback lives in ./playback.ts. The film's
 * audio under the shot shows as a sticky Sound strip under the ruler and plays
 * with playback (./sound.ts). Only the rows in or near view are mounted
 * (ui/useWindow); each row holds its name and its lane, so both columns scroll
 * as one.
 */
import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent, type WheelEvent } from "react";
import { Icon } from "../../../icons";
import { isEditableTarget, useHotkeys } from "../../../lib/hotkeys";
import { plural, timecode } from "../../../lib/format";
import { setFrame as pushFocusFrame } from "../../../lib/sync";
import { inSequence } from "../../../lib/sequence";
import { app, setSelection, toast, useUi } from "../../../lib/store";
import { IconButton, Menu, MenuItem, MenuSection, MenuSeparator, MenuSurface, Popover, Segmented, Slider, useWindow, type VirtualAnchor } from "../../../ui";
import { edit, patchStudio, scheduleView, studio, tool, useStudio, type SceneDoc, type Track, type View } from "../state";
import { getScene, type NodeGeom } from "../../../lib/api";
import { afterView, revOf, viewCaughtUp } from "../tools/actions";
import { CAMERA, EASES, easeName, isStepProp, propLabel, trackIndex, type EditOp } from "../inspect/anim";
import { glyphFor } from "../inspect/sections";
import { celsOf } from "../layers/cels";
import { childrenTopFirst } from "../layers/tree";
import { adjacentKey, celHolds, copyKeys, duplicateOps, keysInMarquee, pasteOps, shiftFramesOps, tracksFor, type ClipKey, type KeyRef, type Marquee } from "./keyclip";
import { motionItems, motionMessage, motionSections, motionSpan, motionTarget, motionWarning, slideFrames, strengthOf, STRENGTHS, unionGeom, type MotionChoice, type MotionSpan } from "./motion";
import { bounds, pause, play, startPlaybackSync, togglePlay } from "./playback";
import { playBounds } from "./range";
import { scrubSound, useShotSound, useSound } from "./sound";
import { clipLength, peaks, wavePath, type ShotClip } from "./soundMath";
import "./timeline.css";

const LABEL_W = 168;
const BAR_H = 32;
/** Ruler height (px), sticky over the rows: the CSS (--tl-ruler-h) and the windowing math both use it. */
const RULER_H = 24;
/** Sound strip height (px), sticky under the ruler when the shot has sound. */
const SOUND_H = 36;
/** Track row height (px): the CSS (--tl-row-h) and the windowing math both use it. */
const ROW_H = 24;
const MIN_H = 96;
const MAX_H = 560;
const TAIL_PX = 72;

/* ------------------------------------------------------------------ model */

/** Copied keys (module scope: they survive switching shots, so keys paste across shots). */
let clipboard: ClipKey[] = [];

const kid = (target: string, prop: string, frame: number) => `${target}\u0001${prop}\u0001${frame}`;

function parseKid(id: string): KeyRef {
  const [target, prop, frame] = id.split("\u0001");
  return { target, prop, frame: Number(frame) };
}

/** A timeline row: a target summary (camera / node) or one prop of it. */
interface TrackRow {
  id: string;
  kind: "camera" | "node" | "prop";
  target: string;
  label: string;
  nodeType: string | null;
  tracks: Track[];
  expanded: boolean;
}

/** Animated targets in stack order (camera first), each followed by its prop rows when expanded. */
function buildRows(doc: SceneDoc, expanded: ReadonlySet<string>): TrackRow[] {
  const idx = trackIndex(doc);
  const rows: TrackRow[] = [];
  const add = (target: string, kind: "camera" | "node", label: string, nodeType: string | null) => {
    const tracks = (idx.get(target) ?? []).filter((t) => t.keys.length > 0);
    if (kind === "node" && tracks.length === 0) return;
    const open = expanded.has(target) && tracks.length > 0;
    rows.push({ id: target, kind, target, label, nodeType, tracks, expanded: open });
    if (open) for (const t of tracks) rows.push({ id: `${target}\u0001${t.prop}`, kind: "prop", target, label: propLabel(t.prop), nodeType: null, tracks: [t], expanded: false });
  };
  add(CAMERA, "camera", "Camera", null);
  const seen = new Set<string>();
  const walk = (ids: string[]) => {
    for (const id of ids) {
      if (seen.has(id)) continue;
      seen.add(id);
      const n = doc.nodes[id];
      if (!n) continue;
      add(id, "node", n.name || id, n.type);
      if (n.type === "group") walk(childrenTopFirst(doc, id));
    }
  };
  walk(childrenTopFirst(doc, null));
  return rows;
}

/** Diamonds of a row: frame → keys at that frame (summary rows merge their tracks). */
function rowKeys(row: TrackRow): Map<number, { refs: KeyRef[]; ease: string }> {
  const out = new Map<number, { refs: KeyRef[]; ease: string }>();
  for (const t of row.tracks) {
    for (const k of t.keys) {
      const e = out.get(k.frame);
      const ref = { target: row.target, prop: t.prop, frame: k.frame };
      // Step props (cel, text, visibility…) hold whatever their ease says.
      const ease = isStepProp(t.prop) ? "hold" : easeName(k.ease);
      if (e) {
        e.refs.push(ref);
        if (e.ease !== ease) e.ease = "mixed";
      } else out.set(k.frame, { refs: [ref], ease });
    }
  }
  return out;
}

function findKey(doc: SceneDoc, r: KeyRef) {
  return doc.tracks.find((t) => t.target === r.target && t.prop === r.prop)?.keys.find((k) => k.frame === r.frame) ?? null;
}

/** Ruler label step (frames) so labels sit at least ~48 px apart. */
function rulerStep(ppf: number, fps: number): number {
  const steps = [1, 2, 5, 10, Math.round(fps / 2), fps, fps * 2, fps * 5, fps * 10, fps * 30, fps * 60].filter((s, i, a) => s > 0 && a.indexOf(s) === i).sort((a, b) => a - b);
  return steps.find((s) => s * ppf >= 48) ?? steps[steps.length - 1];
}

/* ------------------------------------------------------------------ frame moves */

function clampFrame(f: number): number {
  const d = studio.get().view?.scene.duration ?? 1;
  return Math.max(0, Math.min(Math.max(0, d - 1), Math.round(f)));
}

/** Move the playhead without a focus round trip per step (scrubbing, stepping). */
function scrubTo(f: number): void {
  const frame = clampFrame(f);
  if (studio.get().frame === frame) return;
  studio.update((s) => ({ ...s, frame }));
  scheduleView();
  // The frame's sound, so dialogue can be found by stepping or scrubbing.
  scrubSound(frame);
}

let focusTimer: number | undefined;
/** Tell the server where the playhead ended up (debounced). */
function settleFrame(): void {
  window.clearTimeout(focusTimer);
  focusTimer = window.setTimeout(() => void pushFocusFrame(studio.get().frame), 120);
}

function step(d: number): void {
  pause();
  scrubTo(studio.get().frame + d);
  settleFrame();
}

/** Jump to the previous / next key of the selected layers (any key when none is selected). */
function jumpKey(dir: -1 | 1): void {
  const s = studio.get();
  const doc = s.view?.scene;
  if (!doc) return;
  const f = adjacentKey(doc.tracks ?? [], app.get().ui.selection, s.frame, dir);
  if (f === null) return;
  pause();
  scrubTo(f);
  settleFrame();
}

/**
 * Home / End: the first or last frame playback runs over (the loop range when
 * one is set). Pressed again there, the shot's own first or last frame.
 */
function jumpEnd(dir: -1 | 1): void {
  const s = studio.get();
  const doc = s.view?.scene;
  if (!doc) return;
  const b = bounds(doc.duration);
  const last = Math.max(0, Math.round(doc.duration) - 1);
  let f = dir < 0 ? b.from : b.to;
  if (b.ranged && s.frame === f) f = dir < 0 ? 0 : last;
  pause();
  scrubTo(f);
  settleFrame();
}

/**
 * Insert (1) or remove (-1) a frame at the playhead: later keys of the
 * selected layers (the whole shot when none is selected) move a frame, so the
 * drawing or pose at the playhead holds a frame longer or shorter. Each press
 * keeps the frame it was made at and runs on the view the previous one left.
 */
function shiftFrames(delta: 1 | -1): void {
  const frame = studio.get().frame;
  void inSequence(() => shiftFramesAt(delta, frame)).catch(() => undefined);
}

async function shiftFramesAt(delta: 1 | -1, frame: number): Promise<void> {
  // The call names the view's rev: wait until it shows our own earlier edits.
  await viewCaughtUp();
  const view = studio.get().view;
  const doc = view?.scene;
  if (!view || !doc || doc.kind !== "shot") return;
  const ids = app.get().ui.selection.filter((id) => !!doc.nodes[id]);
  const whole = ids.length === 0;
  const r = shiftFramesOps(tracksFor(doc, ids), frame, delta, Math.max(1, doc.duration), whole);
  if (r.ops.length === 0) {
    toast(delta > 0 ? `No keys after frame ${frame} on the selected ${ids.length === 1 ? "layer" : "layers"}` : `Nothing to remove after frame ${frame}`);
    return;
  }
  const where = whole ? "" : ids.length === 1 ? ` on ${doc.nodes[ids[0]]?.name ?? "the layer"}` : ` on ${ids.length} layers`;
  const res = await tool("edit", { ops: r.ops, message: `${delta > 0 ? "Insert" : "Remove"} frame at ${frame}${where}`, expect_rev: view.rev });
  if (!res) return;
  await new Promise<void>((resolve) => afterView(revOf(res.data), resolve));
}

/* ------------------------------------------------------------------ transport */

function Transport({ doc, open }: { doc: SceneDoc; open: boolean }) {
  const frame = useStudio((s) => s.frame);
  const tl = useStudio((s) => s.timeline);
  const fps = Math.max(1, doc.fps || 24);
  const toggleOpen = () => patchStudio((s) => ({ timeline: { ...s.timeline, open: !s.timeline.open } }));
  return (
    <div className="tl-bar" role="toolbar" aria-label="Transport">
      <IconButton size="sm" icon={open ? "chevron-down" : "chevron-up"} iconSize={14} label={open ? "Collapse timeline" : "Expand timeline"} onClick={toggleOpen} />
      <span className="tl-bar__sep" />
      <IconButton size="sm" icon="key-prev" iconSize={14} label="Previous key" shortcut="<" onClick={() => jumpKey(-1)} />
      <IconButton size="sm" icon="step-back" iconSize={14} label="Previous frame" shortcut="," onClick={() => step(-1)} />
      <IconButton size="sm" icon={tl.playing ? "pause" : "play"} iconSize={14} label={tl.playing ? "Pause" : "Play"} shortcut="space" active={tl.playing} onClick={togglePlay} />
      <IconButton size="sm" icon="step-forward" iconSize={14} label="Next frame" shortcut="." onClick={() => step(1)} />
      <IconButton size="sm" icon="key-next" iconSize={14} label="Next key" shortcut=">" onClick={() => jumpKey(1)} />
      <IconButton size="sm" icon="loop" iconSize={14} label={tl.loop ? "Loop on" : "Loop off"} active={tl.loop} onClick={() => patchStudio((s) => ({ timeline: { ...s.timeline, loop: !s.timeline.loop } }))} />
      <RangeChip duration={doc.duration} />
      <span className="tl-bar__sep" />
      <span className="tl-tc mono" aria-label={`Frame ${frame} of ${doc.duration}`}>
        {timecode(frame, fps)}
      </span>
      <span className="tl-frame mono">
        {frame}
        <span className="tl-frame__of">/{doc.duration}</span>
      </span>
      <span className="tl-fps mono">{fps} fps</span>
      <span className="tl-bar__fill" />
      <MotionMenu doc={doc} />
      <MuteButton />
      <IconButton
        size="sm"
        icon="onion"
        iconSize={14}
        label={tl.onion ? "Onion skin on" : "Onion skin off"}
        active={tl.onion}
        onClick={() => patchStudio((s) => ({ timeline: { ...s.timeline, onion: !s.timeline.onion } }))}
      />
      <OnionSettings />
    </div>
  );
}

/* ------------------------------------------------------------------ motion presets */

/**
 * Add motion: the engine's `animate` presets for the selected layers, or the
 * camera when none is selected (./motion.ts), from the playhead or over the
 * loop range. One choice is one call, so one ⌘Z removes it.
 */
function MotionMenu({ doc }: { doc: SceneDoc }) {
  const frame = useStudio((s) => s.frame);
  const range = useStudio((s) => s.playRange);
  const key = useStudio((s) => s.viewKey);
  const strength = strengthOf(useStudio((s) => s.timeline.motion));
  const selection = useUi((u) => u.selection);
  const cues = useSound((s) => s.cues);
  const target = motionTarget(doc, selection);
  const span = motionSpan(range, key, doc.duration, frame);
  const sections = motionSections(doc, target, span, cues);
  const where = span.end !== null ? `frames ${span.start}–${span.end}` : `from frame ${span.start}`;
  return (
    <Menu label={`Add motion to ${target.label}`} placement="top-end" trigger={<IconButton size="sm" icon="wand" iconSize={14} label="Add motion" />}>
      <div className="tl-motion-head" role="presentation">
        <span className="tl-motion-head__who truncate">{target.label}</span>
        <span className="tl-motion-head__when mono">{where}</span>
      </div>
      {sections.map((sec) => (
        <MenuSection key={sec.label} label={sec.label}>
          {sec.rows.map((r) => (
            <MenuItem key={r.choice.id} disabled={r.disabled !== null} hint={r.disabled ?? r.hint} textValue={r.choice.label.replace(/[“”]/g, "")} onSelect={() => addMotion(r.choice)}>
              {r.choice.label}
            </MenuItem>
          ))}
        </MenuSection>
      ))}
      <MenuSeparator />
      <MenuSection label="Strength">
        {STRENGTHS.map((o) => (
          <MenuItem key={o.value} checked={strength === o.value} keepOpen onSelect={() => patchStudio((s) => ({ timeline: { ...s.timeline, motion: o.value } }))}>
            {o.label}
          </MenuItem>
        ))}
      </MenuSection>
    </Menu>
  );
}

/** Add `choice` at the playhead of the moment it was picked, after any edit of ours still landing. */
function addMotion(choice: MotionChoice): void {
  const frame = studio.get().frame;
  void inSequence(() => addMotionAt(choice, frame)).catch(() => undefined);
}

interface AnimateData {
  rev?: number;
  tracks?: { first?: number; last?: number }[];
  warnings?: string[];
}

/** Node geometry a choice needs: the open view's, or for slides the union over both ends of the span. */
async function spanGeom(choice: MotionChoice, span: MotionSpan, doc: SceneDoc, view: View): Promise<Readonly<Record<string, NodeGeom>>> {
  const frames = slideFrames(choice, span, doc);
  const key = studio.get().viewKey ?? "";
  const slash = key.indexOf("/");
  if (frames.length === 0 || slash <= 0) return view.geom;
  const project = key.slice(0, slash);
  const scene = key.slice(slash + 1);
  const views = await Promise.all(
    frames.map((f) => (f === view.frame ? Promise.resolve(view.geom) : getScene(project, scene, f).then((v) => v.geom, () => view.geom))),
  );
  return unionGeom(views);
}

async function addMotionAt(choice: MotionChoice, frame: number): Promise<void> {
  await viewCaughtUp();
  const s = studio.get();
  const view = s.view;
  const doc = view?.scene;
  if (!view || !doc || doc.kind !== "shot") return;
  const target = motionTarget(doc, app.get().ui.selection);
  const span = motionSpan(s.playRange, s.viewKey, doc.duration, frame);
  const items = motionItems(choice, doc, target, span, strengthOf(s.timeline.motion), await spanGeom(choice, span, doc, view));
  if (items.length === 0) return;
  const res = await tool<AnimateData>("animate", { items, message: motionMessage(choice, target), expect_rev: view.rev });
  if (!res) return;
  const tracks = res.data?.tracks ?? [];
  const first = Math.min(...tracks.map((t) => t.first ?? span.start));
  const last = Math.max(...tracks.map((t) => t.last ?? span.start));
  const warning = res.data?.warnings?.[0];
  const what = `${choice.label} · ${target.label}`;
  if (warning) toast(`${what}: ${motionWarning(warning)}`, { tone: "warn" });
  else toast(tracks.length > 0 ? `${what} · frames ${first}–${last}` : what, { tone: "ok" });
  await new Promise<void>((resolve) => afterView(revOf(res.data), resolve));
}

function toggleMute(): void {
  patchStudio((s) => ({ timeline: { ...s.timeline, mute: !s.timeline.mute } }));
}

/** Mute the shot's sound (shown only when the film has audio under the shot). */
function MuteButton() {
  const mute = useStudio((s) => s.timeline.mute);
  const has = useSound((s) => s.clips.length > 0);
  if (!has) return null;
  return <IconButton size="sm" icon={mute ? "volume-off" : "volume"} iconSize={14} label={mute ? "Sound muted" : "Mute sound"} active={mute} onClick={toggleMute} />;
}

/* ------------------------------------------------------------------ sound strip */

/** Waveform columns per frame (the SVG stretches to the zoom). */
const WAVE_PER_FRAME = 8;
const WAVE_MAX = 4000;

/** One clip's waveform over the part of it heard in the shot. */
function SoundClip({ clip, buf, failed, duration, fps, ppf, alt }: { clip: ShotClip; buf: AudioBuffer | undefined; failed: string | undefined; duration: number; fps: number; ppf: number; alt: boolean }) {
  const shotLen = duration / fps;
  const len = buf ? clipLength(clip, buf.duration) : (clip.length ?? shotLen - clip.at);
  const from = Math.max(0, clip.at);
  const to = Math.min(shotLen, clip.at + len);
  const cols = Math.max(16, Math.min(WAVE_MAX, Math.round((to - from) * fps * WAVE_PER_FRAME)));
  const path = useMemo(() => {
    if (!buf || to <= from) return null;
    const ch = Array.from({ length: buf.numberOfChannels }, (_, i) => buf.getChannelData(i));
    return wavePath(peaks(ch, buf.sampleRate, clip.offset + (from - clip.at), clip.offset + (to - clip.at), cols));
  }, [buf, clip.offset, clip.at, from, to, cols]);
  if (to <= from) return null;
  const secs = (v: number) => `${v.toFixed(2)} s`;
  return (
    <div
      className="tl-wave"
      data-alt={alt ? "" : undefined}
      data-state={failed ? "failed" : buf ? undefined : "loading"}
      style={{ left: from * fps * ppf, width: (to - from) * fps * ppf }}
      title={`${clip.name} · ${failed ? `can't play: ${failed}` : `${secs(Math.max(0, -clip.at))} into the clip · ${Math.round(20 * Math.log10(clip.gain))} dB`}`}
    >
      {path && (
        <svg className="tl-wave__svg" viewBox={`0 0 ${cols} 1`} preserveAspectRatio="none" aria-hidden="true">
          <path d={path} />
        </svg>
      )}
      <span className="tl-wave__name truncate">{failed ? `${clip.name} · can't play` : buf ? clip.name : `${clip.name} · loading…`}</span>
    </div>
  );
}

/** The playhead inside the sound strip. */
function SoundHead({ ppf }: { ppf: number }) {
  const frame = useStudio((s) => s.frame);
  return <div className="tl-sound__head" style={{ transform: `translateX(${frame * ppf + ppf / 2}px)` }} aria-hidden="true" />;
}

/** Set the open scene's loop range (frames in either order); one frame clears it. */
function setLoopRange(a: number, b: number): void {
  const key = studio.get().viewKey;
  if (!key) return;
  patchStudio({ playRange: a === b ? null : { key, from: Math.min(a, b), to: Math.max(a, b) } });
}

function clearLoopRange(): void {
  patchStudio({ playRange: null });
}

/** The loop range, when one is set: shows its frames, clears on click. */
function RangeChip({ duration }: { duration: number }) {
  const range = useStudio((s) => s.playRange);
  const key = useStudio((s) => s.viewKey);
  const b = playBounds(range, key, duration);
  if (!b.ranged) return null;
  return (
    <button type="button" className="tl-range-chip mono tnum" onClick={clearLoopRange} title="Playback stays inside these frames · click to clear" aria-label={`Loop range frames ${b.from} to ${b.to}, clear`}>
      {b.from}–{b.to}
      <Icon name="close" size={10} />
    </button>
  );
}

const ONION_COUNTS = ["0", "1", "2", "3"] as const;

function count(v: unknown, lo: number, hi: number, dflt: number): number {
  return typeof v === "number" && Number.isFinite(v) ? Math.max(lo, Math.min(hi, Math.round(v))) : dflt;
}

/** How many drawings onion skin ghosts each side, and how strongly. Changing the reach turns it on. */
function OnionSettings() {
  const tl = useStudio((s) => s.timeline);
  const set = (p: Partial<typeof tl>) => patchStudio((s) => ({ timeline: { ...s.timeline, ...p } }));
  const before = count(tl.onionBefore, 1, 3, 1);
  const after = count(tl.onionAfter, 0, 3, 1);
  const opacity = typeof tl.onionOpacity === "number" && Number.isFinite(tl.onionOpacity) ? Math.max(0.1, Math.min(0.8, tl.onionOpacity)) : 0.32;
  return (
    <Popover label="Onion skin" placement="top-end" trigger={<IconButton size="sm" icon="chevron-down" iconSize={12} label="Onion skin settings" className="tl-onion-more" />}>
      <div className="tl-onion-pop">
        <span className="tl-onion-pop__label">Before</span>
        <Segmented size="sm" label="Drawings before" value={String(before)} onChange={(v) => set({ onionBefore: Number(v), onion: true })} options={ONION_COUNTS.slice(1).map((n) => ({ value: n, label: n }))} />
        <span className="tl-onion-pop__label">After</span>
        <Segmented size="sm" label="Drawings after" value={String(after)} onChange={(v) => set({ onionAfter: Number(v), onion: true })} options={ONION_COUNTS.map((n) => ({ value: n, label: n }))} />
        <span className="tl-onion-pop__label">Opacity</span>
        <Slider value={opacity} min={0.1} max={0.8} step={0.01} onChange={(v) => set({ onionOpacity: v })} aria-label="Onion skin opacity" valueText={(v) => `${Math.round(v * 100)}%`} showValue={(v) => `${Math.round(v * 100)}%`} />
        <p className="tl-onion-pop__hint">With a keyed paint layer selected, ghosts are its neighbouring drawings; otherwise the frames either side. Earlier in red, later in green.</p>
      </div>
    </Popover>
  );
}

/* ------------------------------------------------------------------ playhead */

function Playhead({ ppf }: { ppf: number }) {
  const frame = useStudio((s) => s.frame);
  return <div className="tl-playhead" style={{ transform: `translateX(${LABEL_W + frame * ppf + ppf / 2}px)` }} aria-hidden="true" />;
}

/** The playhead's head in the ruler (the line below it is {@link Playhead}). */
function RulerHead({ ppf }: { ppf: number }) {
  const frame = useStudio((s) => s.frame);
  return <div className="tl-head" style={{ transform: `translateX(${frame * ppf + ppf / 2}px)` }} aria-hidden="true" />;
}

/* ------------------------------------------------------------------ body */

interface DragState {
  startX: number;
  ids: string[];
  delta: number;
  moved: boolean;
  /** Alt held: drop copies of the keys instead of moving them. */
  copy: boolean;
  /** Row of the pressed key: kept mounted, its key has the pointer capture. */
  row: string;
}

/** A marquee drag on empty lanes; `base` is the selection it adds to (Shift). */
interface BoxState extends Marquee {
  base: ReadonlySet<string>;
  moved: boolean;
}

function TimelineBody({ doc }: { doc: SceneDoc }) {
  const selection = useUi((u) => u.selection);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [drag, setDrag] = useState<DragState | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; on: "keys" | "lanes" | "ruler"; frame?: number } | null>(null);
  const playRange = useStudio((s) => s.playRange);
  const viewKey = useStudio((s) => s.viewKey);
  const loop = playBounds(playRange, viewKey, doc.duration);
  // Shift-drag on the ruler: the frame the loop range started from.
  const rangeFrom = useRef<number | null>(null);
  const [box, setBox] = useState<BoxState | null>(null);
  const [durDraft, setDurDraft] = useState<number | null>(null);
  const [width, setWidth] = useState(600);
  const [zoom, setZoom] = useState(1);
  // The scroll area, in state so the row window attaches once it exists.
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  // Row that last had focus (a twisty or name button), kept mounted so focus never falls to the page.
  const [focusedRow, setFocusedRow] = useState<string | null>(null);
  const lanes = useRef<HTMLDivElement | null>(null);
  // Frame 0 sits at the ruler's left edge (the lanes start under the sticky label column).
  const ruler = useRef<HTMLDivElement | null>(null);

  // Selected layers show their prop rows (before paint, so the reveal below sees them).
  useLayoutEffect(() => {
    const add = selection.filter((id) => !expanded.has(id));
    if (add.length) setExpanded((e) => new Set([...e, ...add]));
  }, [selection]);

  useLayoutEffect(() => {
    const el = scroller;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, [scroller]);

  const rows = useMemo(() => buildRows(doc, expanded), [doc, expanded]);
  // Mounted wherever they are: the dragged key's row and the focused row.
  const pinned: number[] = [];
  for (const id of [drag?.row, focusedRow]) {
    const i = id ? rows.findIndex((r) => r.id === id) : -1;
    if (i >= 0) pinned.push(i);
  }
  const clips = useSound((s) => s.clips);
  const cues = useSound((s) => s.cues);
  const buffers = useSound((s) => s.buffers);
  const failedAudio = useSound((s) => s.failed);
  const mute = useStudio((s) => s.timeline.mute);
  // Sticky header: the ruler, then the Sound strip when the film has audio here.
  const hasSound = clips.length > 0 || cues.length > 0;
  const headH = RULER_H + (hasSound ? SOUND_H : 0);
  const win = useWindow({ scroller, count: rows.length, rowHeight: ROW_H, offset: headH, header: headH, pinned, keyAt: (i) => rows[i].id });
  const { scrollToIndex } = win;

  // Bring the first selected layer's rows into view when the selection changes
  // (picked on the stage, in Layers or by an agent; with hundreds of animated
  // layers it is otherwise far down the list). Once per selection, after its
  // prop rows open: later edits leave the scroll where the person put it.
  const revealed = useRef<{ selection: string[]; scrollToIndex: typeof scrollToIndex } | null>(null);
  useLayoutEffect(() => {
    const done = revealed.current;
    if (selection.length === 0 || (done && done.selection === selection && done.scrollToIndex === scrollToIndex)) return;
    const i = rows.findIndex((r) => r.kind === "node" && selection.includes(r.target));
    if (i < 0 || !rows[i].expanded) return;
    revealed.current = { selection, scrollToIndex };
    scrollToIndex(i + rows[i].tracks.length);
    scrollToIndex(i);
  }, [selection, rows, scrollToIndex]);
  const duration = Math.max(1, doc.duration);
  const shownDur = durDraft ?? duration;
  const fitPpf = Math.max(2, (width - LABEL_W - TAIL_PX) / duration);
  const ppf = Math.min(64, fitPpf * zoom);
  const laneW = Math.max(shownDur, duration) * ppf + TAIL_PX;
  const fps = Math.max(1, doc.fps || 24);
  const stepF = rulerStep(ppf, fps);

  // Forget selected keys that no longer exist.
  useEffect(() => {
    setSelected((cur) => {
      if (cur.size === 0) return cur;
      const next = new Set([...cur].filter((id) => findKey(doc, parseKid(id))));
      return next.size === cur.size ? cur : next;
    });
  }, [doc]);

  /** Frame under a client x, measured from the ruler's frame-0 edge. */
  const frameAt = (clientX: number) => {
    const r = ruler.current?.getBoundingClientRect();
    if (!r) return 0;
    return Math.max(0, Math.floor((clientX - r.left) / ppf));
  };

  /* ruler scrubbing */
  const onRulerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    // Keep keyboard focus in the timeline so ⌘V / Delete / arrows still act on keys after scrubbing.
    e.preventDefault();
    lanes.current?.focus({ preventScroll: true });
    e.currentTarget.setPointerCapture(e.pointerId);
    if (e.shiftKey) {
      // Shift-drag marks the loop range; a Shift-click clears it.
      rangeFrom.current = Math.min(duration - 1, frameAt(e.clientX));
      return;
    }
    pause();
    scrubTo(frameAt(e.clientX));
  };
  const onRulerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
    if (rangeFrom.current !== null) {
      setLoopRange(rangeFrom.current, Math.min(duration - 1, frameAt(e.clientX)));
      return;
    }
    scrubTo(frameAt(e.clientX));
  };
  const onRulerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (rangeFrom.current !== null) {
      const from = rangeFrom.current;
      rangeFrom.current = null;
      setLoopRange(from, Math.min(duration - 1, frameAt(e.clientX)));
      return;
    }
    settleFrame();
  };
  const onRulerMenu = (e: ReactMouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    setMenu({ x: e.clientX, y: e.clientY, on: "ruler", frame: Math.min(duration - 1, frameAt(e.clientX)) });
  };

  /* key selection + drag */
  const onKeyDown = (row: string, refs: KeyRef[], e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    lanes.current?.focus({ preventScroll: true });
    const ids = refs.map((r) => kid(r.target, r.prop, r.frame));
    const allSel = ids.every((id) => selected.has(id));
    let next: Set<string>;
    if (e.shiftKey) {
      next = new Set(selected);
      if (allSel) ids.forEach((id) => next.delete(id));
      else ids.forEach((id) => next.add(id));
    } else next = allSel ? selected : new Set(ids);
    setSelected(next);
    if (next.size === 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDrag({ startX: e.clientX, ids: [...next], delta: 0, moved: false, copy: e.altKey, row });
  };
  const onKeyMove = (e: PointerEvent<HTMLButtonElement>) => {
    if (!drag) return;
    const raw = Math.round((e.clientX - drag.startX) / ppf);
    const frames = drag.ids.map((id) => parseKid(id).frame);
    const min = Math.min(...frames);
    const max = Math.max(...frames);
    const delta = Math.max(-min, Math.min(duration - 1 - max, raw));
    const moved = drag.moved || Math.abs(e.clientX - drag.startX) > 2;
    if (delta !== drag.delta || moved !== drag.moved || e.altKey !== drag.copy) setDrag({ ...drag, delta, moved, copy: e.altKey });
  };
  const onKeyUp = (e: PointerEvent<HTMLButtonElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    const d = drag;
    setDrag(null);
    if (!d || d.delta === 0) return;
    if (d.copy || e.altKey) void duplicate(d.ids, d.delta);
    else void retime(d.ids, d.delta);
  };

  const retime = async (ids: string[], delta: number) => {
    const refs = ids.map(parseKid).sort((a, b) => (delta > 0 ? b.frame - a.frame : a.frame - b.frame));
    const ops: EditOp[] = refs.map((r) => ({ op: "move_key", target: r.target, prop: r.prop, from: r.frame, to: r.frame + delta }));
    const ok = await edit(ops, refs.length === 1 ? `Retime ${propLabel(refs[0].prop).toLowerCase()} key` : `Retime ${refs.length} keys`);
    if (ok) setSelected(new Set(refs.map((r) => kid(r.target, r.prop, r.frame + delta))));
  };

  /** Alt-drag: copies of the keys `delta` frames away; the copies end up selected. */
  const duplicate = async (ids: string[], delta: number) => {
    const p = duplicateOps(doc.tracks, ids.map(parseKid), delta, duration);
    if (p.ops.length === 0) return;
    const ok = await edit(p.ops, p.keys.length === 1 ? `Copy ${propLabel(p.keys[0].prop).toLowerCase()} key` : `Copy ${p.keys.length} keys`);
    if (ok) setSelected(new Set(p.keys.map((r) => kid(r.target, r.prop, r.frame))));
  };

  const copySelected = (): number => {
    const clip = copyKeys(doc.tracks, [...selected].map(parseKid));
    if (clip.length > 0) clipboard = clip;
    return clip.length;
  };

  /** Paste the copied keys with the earliest one at the playhead (onto the selected layer when they came from one other node). */
  const paste = async () => {
    if (clipboard.length === 0) return;
    const at = studio.get().frame;
    const p = pasteOps(clipboard, at, { duration, exists: (id) => id === CAMERA || !!doc.nodes[id], onto: selection, camera: CAMERA });
    if (p.skipped > 0) toast(p.ops.length === 0 ? `Nothing to paste at frame ${at}: the keys would land past the last frame or their layer is gone` : `${plural(p.skipped, "key")} left out (past the last frame or layer gone)`, { tone: "warn" });
    if (p.ops.length === 0) return;
    const ok = await edit(p.ops, `Paste ${plural(p.keys.length, "key")}`);
    if (ok) setSelected(new Set(p.keys.map((r) => kid(r.target, r.prop, r.frame))));
  };

  const removeSelected = () => {
    if (selected.size === 0) return;
    const refs = [...selected].map(parseKid);
    void edit(
      refs.map((r) => ({ op: "unkey", target: r.target, prop: r.prop, frame: r.frame })),
      refs.length === 1 ? `Remove ${propLabel(refs[0].prop).toLowerCase()} key` : `Remove ${refs.length} keys`,
    );
    setSelected(new Set());
  };

  const setEase = (ease: string) => {
    const ops: EditOp[] = [];
    for (const id of selected) {
      const r = parseKid(id);
      const k = findKey(doc, r);
      if (k) ops.push({ op: "key", target: r.target, prop: r.prop, frame: r.frame, value: k.value, ease });
    }
    if (ops.length) void edit(ops, `Ease ${ease}`);
  };

  const onLanesKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Delete" || e.key === "Backspace") {
      if (selected.size === 0) return;
      e.preventDefault();
      e.stopPropagation();
      removeSelected();
    } else if ((e.key === "ArrowLeft" || e.key === "ArrowRight") && selected.size > 0) {
      e.preventDefault();
      e.stopPropagation();
      const d = (e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? 10 : 1);
      const frames = [...selected].map((id) => parseKid(id).frame);
      const delta = Math.max(-Math.min(...frames), Math.min(duration - 1 - Math.max(...frames), d));
      if (delta !== 0) void retime([...selected], delta);
    } else if (e.key === "Enter") {
      // Select every key at the playhead (keyboard path to retiming).
      e.preventDefault();
      const f = studio.get().frame;
      const at = new Set<string>();
      for (const t of doc.tracks) if (t.keys.some((k) => k.frame === f)) at.add(kid(t.target, t.prop, f));
      setSelected(at);
    } else if (e.key === "Escape" && selected.size > 0) {
      e.preventDefault();
      e.stopPropagation();
      setSelected(new Set());
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      e.stopPropagation();
      selectAll();
    } else if ((e.metaKey || e.ctrlKey) && !e.altKey && (e.key.toLowerCase() === "c" || e.key.toLowerCase() === "x") && selected.size > 0) {
      e.preventDefault();
      e.stopPropagation();
      const n = copySelected();
      if (n > 0 && e.key.toLowerCase() === "x") removeSelected();
      else if (n > 0) toast(`Copied ${plural(n, "key")} · ⌘V pastes at the playhead`);
    } else if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === "v" && clipboard.length > 0) {
      e.preventDefault();
      e.stopPropagation();
      void paste();
    }
  };

  const selectAll = () => {
    const all = new Set<string>();
    for (const t of doc.tracks) for (const k of t.keys) all.add(kid(t.target, t.prop, k.frame));
    setSelected(all);
  };

  /* marquee on empty lanes (lane coordinates: x from frame 0, y from the first row) */
  const laneXY = (e: PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return { x: e.clientX - r.left - LABEL_W, y: e.clientY - r.top };
  };
  const onLanesDown = (e: PointerEvent<HTMLDivElement>) => {
    const t = e.target as HTMLElement;
    if (e.button !== 0 || !(t === e.currentTarget || t.classList.contains("tl-lane"))) return;
    const { x, y } = laneXY(e);
    const base = e.shiftKey ? selected : new Set<string>();
    if (!e.shiftKey) setSelected(base);
    if (x < 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setBox({ x0: x, y0: y, x1: x, y1: y, base, moved: false });
  };
  const onLanesMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!box) return;
    const { x, y } = laneXY(e);
    const moved = box.moved || Math.abs(x - box.x0) > 3 || Math.abs(y - box.y0) > 3;
    const next = { ...box, x1: Math.max(0, x), y1: Math.max(0, y), moved };
    setBox(next);
    if (!moved) return;
    const hit = keysInMarquee(rows, next, ROW_H, ppf);
    setSelected(new Set([...box.base, ...hit.map((r) => kid(r.target, r.prop, r.frame))]));
  };
  const onLanesUp = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    setBox(null);
  };

  const onContext = (refs: KeyRef[], e: ReactMouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const ids = refs.map((r) => kid(r.target, r.prop, r.frame));
    if (!ids.every((id) => selected.has(id))) setSelected(new Set(ids));
    setMenu({ x: e.clientX, y: e.clientY, on: "keys" });
  };

  /* duration handle */
  const onDurDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    setDurDraft(duration);
  };
  const onDurMove = (e: PointerEvent<HTMLDivElement>) => {
    if (durDraft === null) return;
    const r = ruler.current?.getBoundingClientRect();
    if (!r) return;
    setDurDraft(Math.max(1, Math.min(100000, Math.round((e.clientX - r.left) / ppf))));
  };
  const onDurUp = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    const next = durDraft;
    setDurDraft(null);
    if (next !== null && next !== duration) void edit([{ op: "scene", set: { duration: next } }], `Set duration to ${plural(next, "frame")}`);
  };
  const onDurKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const d = (e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? 10 : 1);
    const next = Math.max(1, duration + d);
    if (next !== duration) void edit([{ op: "scene", set: { duration: next } }], `Set duration to ${plural(next, "frame")}`);
  };

  const onWheel = (e: WheelEvent<HTMLDivElement>) => {
    if (!(e.metaKey || e.ctrlKey)) return;
    e.preventDefault();
    setZoom((z) => Math.max(1, Math.min(32, z * Math.pow(1.0015, -e.deltaY))));
  };

  const toggleRow = (target: string) =>
    setExpanded((e) => {
      const n = new Set(e);
      if (n.has(target)) n.delete(target);
      else n.add(target);
      return n;
    });

  const ticks: number[] = [];
  for (let f = 0; f <= Math.max(shownDur, duration); f += stepF) ticks.push(f);
  const menuAnchor: VirtualAnchor | null = menu ? { getBoundingClientRect: () => ({ left: menu.x, top: menu.y, width: 0, height: 0 }), contextElement: lanes.current ?? undefined } : null;
  const selEases = new Set([...selected].map((id) => easeName(findKey(doc, parseKid(id))?.ease)));
  const commonEase = selEases.size === 1 ? [...selEases][0] : null;
  // Keys of step props only (a cel, a text…): there is no curve to pick.
  const onlySteps = selected.size > 0 && [...selected].every((id) => isStepProp(parseKid(id).prop));
  const animatedNodes = rows.some((r) => r.kind === "node");
  const pasteLabel = () => (clipboard.length === 0 ? "Paste keys" : `Paste ${plural(clipboard.length, "key")} at playhead`);

  return (
    <div
      ref={setScroller}
      className="tl-scroll"
      onWheel={onWheel}
      style={
        {
          "--ppf": `${ppf}px`,
          "--label-w": `${LABEL_W}px`,
          "--lane-w": `${laneW}px`,
          "--dur-x": `${shownDur * ppf}px`,
          "--tl-row-h": `${ROW_H}px`,
          "--tl-ruler-h": `${RULER_H}px`,
          "--tl-head-h": `${headH}px`,
        } as CSSProperties
      }
    >
      <div className="tl-grid" style={{ width: LABEL_W + laneW }}>
        <div className="tl-ruler-row">
          <div className="tl-corner">
            <span className="tl-corner__label">{rows.length > 1 ? `${rows.filter((r) => r.kind === "node").length} animated` : "Tracks"}</span>
          </div>
          <div ref={ruler} className="tl-ruler" onPointerDown={onRulerDown} onPointerMove={onRulerMove} onPointerUp={onRulerUp} onPointerCancel={onRulerUp} onContextMenu={onRulerMenu} title="Drag to scrub · Shift-drag to loop a range">
            {loop.ranged && <div className="tl-range" style={{ left: loop.from * ppf, width: (loop.to - loop.from + 1) * ppf }} aria-hidden="true" />}
            {ticks.map((f) => (
              <span key={f} className="tl-tick mono" style={{ left: f * ppf }}>
                {f}
              </span>
            ))}
            <RulerHead ppf={ppf} />
            <div className="tl-dur" style={{ left: shownDur * ppf }} role="slider" aria-label="Shot duration" aria-valuenow={shownDur} aria-valuemin={1} tabIndex={0} onPointerDown={onDurDown} onPointerMove={onDurMove} onPointerUp={onDurUp} onPointerCancel={onDurUp} onKeyDown={onDurKey} title={`Duration ${plural(shownDur, "frame")} — drag to change`}>
              {durDraft !== null && <span className="tl-dur__badge mono">{durDraft}f</span>}
            </div>
          </div>
        </div>
        {hasSound && (
          <div className="tl-sound-row" data-muted={mute ? "" : undefined} style={{ top: RULER_H, height: SOUND_H }}>
            <div className="tl-label tl-sound-label">
              <span className="tl-twisty" />
              <Icon name="music" size={13} className="tl-glyph" />
              <span className="tl-name truncate" title={clips.length > 0 ? clips.map((c) => c.name).join(", ") : "Subtitle cues timed on the Board"}>
                {clips.length === 0 ? "Dialogue" : clips.length === 1 ? "Sound" : `Sound · ${clips.length}`}
              </span>
              {clips.length > 0 && <IconButton size="sm" icon={mute ? "volume-off" : "volume"} iconSize={14} label={mute ? "Sound muted" : "Mute sound"} active={mute} onClick={toggleMute} />}
            </div>
            <div className="tl-sound-lane" onPointerDown={onRulerDown} onPointerMove={onRulerMove} onPointerUp={onRulerUp} onPointerCancel={onRulerUp} onContextMenu={onRulerMenu} title="Drag to scrub and hear the frame · Shift-drag to loop a range">
              {loop.ranged && <div className="tl-range tl-range--soft" style={{ left: loop.from * ppf, width: (loop.to - loop.from + 1) * ppf }} aria-hidden="true" />}
              {clips.map((c, i) => (
                <SoundClip key={c.id} clip={c} buf={buffers[c.asset]} failed={failedAudio[c.asset]} duration={duration} fps={fps} ppf={ppf} alt={i % 2 === 1} />
              ))}
              {cues.map((c) => (
                <span key={`${c.from}-${c.text}`} className="tl-cue truncate" style={{ left: c.from * fps * ppf, width: (c.to - c.from) * fps * ppf }} title={`“${c.text}” · frames ${Math.round(c.from * fps)}–${Math.round(c.to * fps)}`}>
                  {c.text}
                </span>
              ))}
              <SoundHead ppf={ppf} />
            </div>
          </div>
        )}
        <div
          ref={lanes}
          className="tl-rows"
          tabIndex={0}
          role="grid"
          aria-label="Keyframes"
          aria-multiselectable="true"
          aria-rowcount={rows.length}
          onKeyDown={onLanesKey}
          onPointerDown={onLanesDown}
          onPointerMove={onLanesMove}
          onPointerUp={onLanesUp}
          onPointerCancel={onLanesUp}
          onContextMenu={(e) => {
            const t = e.target as HTMLElement;
            if (!(t === e.currentTarget || t.classList.contains("tl-lane"))) return;
            e.preventDefault();
            setMenu({ x: e.clientX, y: e.clientY, on: "lanes" });
          }}
        >
          {win.items.map((it) => {
            // Unmounted rows: one block per run, so the scroll height stays the full list's.
            if (typeof it !== "number") return <div key={it.key} className="tl-gap" style={{ height: it.height }} aria-hidden="true" />;
            const row = rows[it];
            const keys = rowKeys(row);
            return (
              <div key={row.id} className="tl-row" data-kind={row.kind} role="row" aria-rowindex={it + 1} onFocus={() => setFocusedRow(row.id)}>
                <div className="tl-label" role="rowheader">
                  {row.kind !== "prop" && row.tracks.length > 0 ? (
                    <button type="button" className="tl-twisty" aria-label={row.expanded ? `Collapse ${row.label}` : `Expand ${row.label}`} aria-expanded={row.expanded} onClick={() => toggleRow(row.target)}>
                      <Icon name={row.expanded ? "chevron-down" : "chevron-right"} size={12} />
                    </button>
                  ) : (
                    <span className="tl-twisty" />
                  )}
                  {row.kind === "camera" && <Icon name="camera" size={13} className="tl-glyph" />}
                  {row.kind === "node" && <Icon name={glyphFor(row.nodeType ?? "group")} size={13} className="tl-glyph" />}
                  {row.kind === "node" ? (
                    <button type="button" className="tl-name truncate" data-selected={selection.includes(row.target) ? "" : undefined} onClick={() => setSelection([row.target])}>
                      {row.label}
                    </button>
                  ) : (
                    <span className="tl-name truncate">{row.label}</span>
                  )}
                </div>
                <div className="tl-lane" role="gridcell">
                  {celHolds(row.tracks.find((t) => t.prop === "cel"), duration, celsOf(doc.nodes[row.target]).length).map((h, i) => {
                    const w = (h.to - h.from) * ppf;
                    return (
                      <span key={`hold-${h.from}`} className="tl-hold" data-alt={i % 2 === 1 ? "" : undefined} style={{ left: h.from * ppf, width: w }} aria-hidden="true">
                        {w >= ppf / 2 + 20 && (
                          <span className="tl-hold__n mono tnum" style={{ paddingLeft: ppf / 2 + 8 }}>
                            {h.drawing}
                          </span>
                        )}
                      </span>
                    );
                  })}
                  {[...keys.entries()].map(([frame, k]) => {
                    const ids = k.refs.map((r) => kid(r.target, r.prop, r.frame));
                    const isSel = ids.every((id) => selected.has(id));
                    const shift = drag && drag.moved && isSel ? drag.delta : 0;
                    return (
                      <Fragment key={frame}>
                      {shift !== 0 && drag?.copy && <span className="tl-key tl-key--ghost" data-summary={row.kind !== "prop" ? "" : undefined} data-ease={k.ease} style={{ left: frame * ppf + ppf / 2 }} aria-hidden="true" />}
                      <button
                        type="button"
                        tabIndex={-1}
                        className="tl-key"
                        data-selected={isSel ? "" : undefined}
                        data-summary={row.kind !== "prop" ? "" : undefined}
                        data-ease={k.ease}
                        style={{ left: (frame + shift) * ppf + ppf / 2 }}
                        aria-label={`${row.label} key at frame ${frame}${k.ease !== "linear" ? `, ${k.ease}` : ""}`}
                        title={`${row.label} · frame ${frame}${k.ease !== "linear" ? ` · ${k.ease}` : ""}`}
                        onPointerDown={(e) => onKeyDown(row.id, k.refs, e)}
                        onPointerMove={onKeyMove}
                        onPointerUp={onKeyUp}
                        onPointerCancel={onKeyUp}
                        onDoubleClick={() => {
                          pause();
                          scrubTo(frame);
                          settleFrame();
                        }}
                        onContextMenu={(e) => onContext(k.refs, e)}
                      />
                      </Fragment>
                    );
                  })}
                </div>
              </div>
            );
          })}
          {box?.moved && (
            <div
              className="tl-marquee"
              style={{ left: LABEL_W + Math.min(box.x0, box.x1), top: Math.min(box.y0, box.y1), width: Math.abs(box.x1 - box.x0), height: Math.abs(box.y1 - box.y0) }}
              aria-hidden="true"
            />
          )}
          {!animatedNodes && (
            <div className="tl-hint">
              No animated layers yet. Key a field in Inspect<span aria-hidden="true"> (<span className="tl-hint__key" />)</span>, drag keys here to retime, or ask an agent to animate the shot.
            </div>
          )}
        </div>
        <div className="tl-beyond" aria-hidden="true" />
        {loop.ranged && (
          <>
            <div className="tl-outside" style={{ left: LABEL_W, width: loop.from * ppf }} aria-hidden="true" />
            <div className="tl-outside" style={{ left: LABEL_W + (loop.to + 1) * ppf, width: Math.max(0, (duration - loop.to - 1) * ppf) }} aria-hidden="true" />
          </>
        )}
        <Playhead ppf={ppf} />
      </div>
      {menu?.on === "keys" && menuAnchor && (
        <MenuSurface open anchor={menuAnchor} joined={false} label="Keys" initialFocus="selected" onClose={() => setMenu(null)}>
          {!onlySteps && (
            <MenuSection label={selected.size > 1 ? `Ease · ${selected.size} keys` : "Ease to next key"}>
              {EASES.map((e) => (
                <MenuItem key={e} checked={commonEase === e} onSelect={() => setEase(e)}>
                  {e}
                </MenuItem>
              ))}
            </MenuSection>
          )}
          <MenuSection>
            <MenuItem icon="copy" shortcut="mod+c" onSelect={() => void copySelected()}>
              {selected.size > 1 ? `Copy ${selected.size} keys` : "Copy key"}
            </MenuItem>
            <MenuItem icon="paste" shortcut="mod+v" disabled={clipboard.length === 0} hint={clipboard.length > 0 ? `frame ${studio.get().frame}` : undefined} onSelect={() => void paste()}>
              {pasteLabel()}
            </MenuItem>
          </MenuSection>
          <MenuSection>
            <MenuItem icon="trash" danger shortcut="backspace" onSelect={removeSelected}>
              {selected.size > 1 ? `Delete ${selected.size} keys` : "Delete key"}
            </MenuItem>
          </MenuSection>
        </MenuSurface>
      )}
      {menu?.on === "ruler" && menuAnchor && menu.frame !== undefined && (
        <MenuSurface open anchor={menuAnchor} joined={false} label="Loop range" onClose={() => setMenu(null)}>
          <MenuSection label="Loop range">
            <MenuItem icon="loop" onSelect={() => setLoopRange(menu.frame!, loop.ranged ? Math.max(menu.frame! + 1, loop.to) : duration - 1)}>
              {`Loop from frame ${menu.frame}`}
            </MenuItem>
            <MenuItem onSelect={() => setLoopRange(loop.ranged ? Math.min(menu.frame! - 1, loop.from) : 0, menu.frame!)}>{`Loop to frame ${menu.frame}`}</MenuItem>
            <MenuItem disabled={!loop.ranged} onSelect={clearLoopRange}>
              Clear loop range
            </MenuItem>
          </MenuSection>
        </MenuSurface>
      )}
      {menu?.on === "lanes" && menuAnchor && (
        <MenuSurface open anchor={menuAnchor} joined={false} label="Keyframes" onClose={() => setMenu(null)}>
          <MenuSection>
            <MenuItem icon="paste" shortcut="mod+v" disabled={clipboard.length === 0} hint={clipboard.length > 0 ? `frame ${studio.get().frame}` : undefined} onSelect={() => void paste()}>
              {pasteLabel()}
            </MenuItem>
            <MenuItem shortcut="mod+a" onSelect={selectAll}>
              Select all keys
            </MenuItem>
          </MenuSection>
          <MenuSection label={selection.length > 0 ? "Selected layers" : "Whole shot"}>
            <MenuItem shortcut="f5" hint={`frame ${studio.get().frame}`} onSelect={() => shiftFrames(1)}>
              Insert frame
            </MenuItem>
            <MenuItem shortcut="shift+f5" onSelect={() => shiftFrames(-1)}>
              Remove frame
            </MenuItem>
          </MenuSection>
        </MenuSurface>
      )}
    </div>
  );
}

/* ------------------------------------------------------------------ shell */

function ResizeHandle() {
  const start = useRef<{ y: number; h: number } | null>(null);
  const setH = (h: number) => patchStudio((s) => ({ timeline: { ...s.timeline, height: Math.round(Math.max(MIN_H, Math.min(MAX_H, h))) } }));
  return (
    <div
      className="tl-resize"
      role="separator"
      aria-orientation="horizontal"
      aria-label="Resize timeline"
      aria-valuenow={studio.get().timeline.height}
      aria-valuemin={MIN_H}
      aria-valuemax={MAX_H}
      tabIndex={0}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        start.current = { y: e.clientY, h: studio.get().timeline.height };
        document.body.dataset.resizing = "row";
      }}
      onPointerMove={(e) => {
        if (!start.current) return;
        setH(start.current.h - (e.clientY - start.current.y));
      }}
      onPointerUp={(e) => {
        if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
        start.current = null;
        delete document.body.dataset.resizing;
      }}
      onDoubleClick={() => setH(200)}
      onKeyDown={(e) => {
        const d = e.shiftKey ? 32 : 8;
        if (e.key === "ArrowUp") {
          e.preventDefault();
          setH(studio.get().timeline.height + d);
        } else if (e.key === "ArrowDown") {
          e.preventDefault();
          setH(studio.get().timeline.height - d);
        }
      }}
    />
  );
}

/** Space toggles playback unless it was held to pan (a pointer went down meanwhile) or focus is in a control. */
function useSpaceToPlay(): void {
  useEffect(() => {
    let down = false;
    let usedPointer = false;
    const onDown = (ev: globalThis.KeyboardEvent) => {
      if (ev.code !== "Space" || ev.repeat || ev.metaKey || ev.ctrlKey || ev.altKey) return;
      const t = ev.target;
      if (isEditableTarget(t) || (t instanceof HTMLElement && t.closest("button, [role=button], [role=menuitem], [role=menuitemradio], [role=menuitemcheckbox], [role=switch], [role=tab], [role=option], [role=slider]"))) return;
      down = true;
      usedPointer = false;
      if (t === document.body || (t instanceof HTMLElement && t.closest(".tl"))) ev.preventDefault();
    };
    const onPointer = () => {
      if (down) usedPointer = true;
    };
    const onUp = (e: globalThis.KeyboardEvent) => {
      if (e.code !== "Space" || !down) return;
      down = false;
      if (!usedPointer) togglePlay();
    };
    const onBlur = () => {
      down = false;
    };
    window.addEventListener("keydown", onDown);
    window.addEventListener("keyup", onUp);
    window.addEventListener("pointerdown", onPointer, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onDown);
      window.removeEventListener("keyup", onUp);
      window.removeEventListener("pointerdown", onPointer, true);
      window.removeEventListener("blur", onBlur);
    };
  }, []);
}

function TimelineShot({ doc }: { doc: SceneDoc }) {
  const open = useStudio((s) => s.timeline.open);
  const height = useStudio((s) => s.timeline.height);
  useEffect(() => {
    startPlaybackSync();
    return () => pause();
  }, []);
  useEffect(() => () => pause(), [doc.id]);
  useSpaceToPlay();
  useShotSound(doc);
  useHotkeys(
    {
      ",": () => step(-1),
      ".": () => step(1),
      "<": () => jumpKey(-1),
      ">": () => jumpKey(1),
      home: () => jumpEnd(-1),
      end: () => jumpEnd(1),
      f5: () => shiftFrames(1),
      "shift+f5": () => shiftFrames(-1),
    },
    { scope: "global" },
  );
  return (
    <section className="tl" aria-label="Timeline" style={{ height: open ? Math.max(MIN_H, Math.min(MAX_H, height)) : BAR_H }} data-open={open ? "" : undefined}>
      {open && <ResizeHandle />}
      <Transport doc={doc} open={open} />
      {open && <TimelineBody key={doc.id} doc={doc} />}
    </section>
  );
}

/** Timeline under the stage (shots only). Returns null for stills. */
export function Timeline() {
  const doc = useStudio((s) => (s.view?.scene.kind === "shot" ? s.view.scene : null));
  if (!doc) return null;
  return <TimelineShot doc={doc} />;
}

/** Start playback from the current frame (exposed for the stage / commands). */
export { play, pause, togglePlay };
