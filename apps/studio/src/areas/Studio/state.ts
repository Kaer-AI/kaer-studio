/**
 * Studio state shared by the stage, tools, layers, inspector, assistant and
 * timeline: the current scene view (SVG + geometry), the frame, the viewport,
 * tool options, agent cursors and change flashes. docs/UI.md (Studio).
 *
 * The view refetches on `scene.changed` for the open scene, coalesced per
 * animation frame; the previous view stays until the new one arrives.
 */
import { call, getScene, ownSceneRev, sceneCallsSettled, ToolError, type NodeGeom, type SceneView, type ToolName, type ToolResult } from "../../lib/api";
import { events } from "../../lib/events";
import { app, createStore, patchServer, toast, useStore } from "../../lib/store";
import { setFrame as pushFrame } from "../../lib/sync";
import type { Strength } from "./timeline/motion";

/* ------------------------------------------------------------------ model */

/** A keyframe (docs/SCENE.md). */
export interface Key {
  frame: number;
  value: unknown;
  ease?: string;
}

/** A track: one prop of one node (or `camera`). */
export interface Track {
  target: string;
  prop: string;
  keys: Key[];
}

/** A node as the server sends it: common props + type props (flat). */
export interface SceneNode {
  id: string;
  name: string;
  type: "group" | "rect" | "ellipse" | "path" | "text" | "image" | "paint";
  parent?: string | null;
  children?: string[];
  x?: number;
  y?: number;
  rotate?: number;
  scale_x?: number;
  scale_y?: number;
  pivot?: [number, number] | null;
  opacity?: number;
  blend?: string;
  visible?: boolean;
  locked?: boolean;
  [prop: string]: unknown;
}

/** The scene document (docs/SCENE.md). */
export interface SceneDoc {
  id: string;
  name: string;
  kind: "still" | "shot";
  width: number;
  height: number;
  fps: number;
  duration: number;
  background?: string | null;
  camera: { x: number; y: number; zoom: number; rotate: number };
  shot?: Record<string, unknown>;
  rev: number;
  roots: string[];
  nodes: Record<string, SceneNode>;
  tracks: Track[];
  meta?: Record<string, unknown>;
}

export type View = SceneView<SceneDoc>;

/** Screen = scene × zoom + (x, y), in stage-element pixels. */
export interface Viewport {
  zoom: number;
  x: number;
  y: number;
}

export type BrushPreset = "round" | "pencil" | "ink" | "marker" | "airbrush" | "watercolor" | "chalk" | "blur" | "eraser";

export interface BrushOptions {
  preset: BrushPreset;
  size: number;
  opacity: number;
  hardness: number;
  flow: number;
  /** Stabiliser string, 0–1 of {@link STABILIZE_MAX_PX} (brush and eraser). */
  stabilize: number;
}

export interface InkOptions {
  size: number;
  thinning: number;
  smoothing: number;
  taper: number;
}

export interface FillOptions {
  tolerance: number;
  expand: number;
  sample: "layer" | "merged";
}

export interface ShapeOptions {
  /** Stroke width for pen/rect/ellipse (0 = no stroke). */
  strokeWidth: number;
  /** Stroke colour. */
  stroke: string;
  /** Fill shapes with the current colour. */
  filled: boolean;
}

export interface TextOptions {
  font: string;
  size: number;
  weight: number;
}

/** An agent's cursor on the stage (scene coordinates). */
export interface AgentCursor {
  session: string;
  name: string;
  color: string;
  x: number;
  y: number;
  /** Last update (ms). Cursors fade after 4 s idle. */
  at: number;
}

/** A 600 ms outline flash on changed nodes. */
export interface Flash {
  id: string;
  color: string;
  at: number;
}

export interface StudioState {
  /** Latest view of the open scene (kept while a newer one loads). */
  view: View | null;
  /** `project/scene` the view belongs to. */
  viewKey: string | null;
  loading: boolean;
  error: string | null;
  /** Current frame (shots). */
  frame: number;
  /** null = fit on next layout. */
  viewport: Viewport | null;
  /** Bump to request a fit. */
  fitRequest: number;
  /** Current colour (fill / brush / ink). */
  color: string;
  /** The last two colours painted, filled or drawn with, newest first: X swaps between them. */
  usedColors: string[];
  brush: BrushOptions;
  eraserSize: number;
  ink: InkOptions;
  fill: FillOptions;
  shape: ShapeOptions;
  text: TextOptions;
  /** Group entered with double-click (selection happens inside it). */
  activeGroup: string | null;
  /** Node under the pointer. */
  hover: string | null;
  rightTab: "inspect" | "assistant";
  /** Left pane: the layer tree, or the project's pieces and images to drag onto the stage. */
  leftTab: "layers" | "library";
  /** Safe-area guides on the artboard (action 90%, title 80%, centre mark). */
  guides: boolean;
  /**
   * Layout view: the stage shows the scene in world px with the camera left
   * out and draws the camera's frame over it (`view.layout` says whether the
   * view on screen is one).
   */
  layout: boolean;
  /** What a plain drag does with the Camera tool. */
  cameraMode: "move" | "zoom" | "turn";
  timeline: {
    open: boolean;
    height: number;
    playing: boolean;
    loop: boolean;
    onion: boolean;
    /** Onion skin: drawings ghosted before (1–3) and after (0–3) the playhead. */
    onionBefore: number;
    onionAfter: number;
    /** Onion skin strength of the nearest ghosts (0.1–0.8); farther ones fade. */
    onionOpacity: number;
    /** The shot's sound (film clips under it) is silenced. */
    mute: boolean;
    /** Size of the Add motion presets (bob height, shake, zoom, spin turns). */
    motion: Strength;
  };
  cursors: Record<string, AgentCursor>;
  flashes: Flash[];
  /** Last author per node (agent dot in Layers). */
  touchedBy: Record<string, { name: string; color: string; kind: string }>;
  /**
   * Playback frames (timeline owns): SVGs for frames `from..from+frames.length`
   * of the scene `key` (`project/scene@rev`). While `timeline.playing`, the stage
   * shows `frames[frame - from]` instead of `view.svg` when present.
   */
  playback: { key: string | null; from: number; frames: string[] | null };
  /** Playback loop range of one scene (`key` = `project/scene`), for this session; see timeline/range.ts. */
  playRange: { key: string; from: number; to: number } | null;
}

const OPTS_KEY = "kaer.studio.v1";

function loadOptions(): Partial<StudioState> {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(OPTS_KEY);
    if (!raw) return {};
    const v = JSON.parse(raw) as Partial<StudioState>;
    const out: Partial<StudioState> = {};
    if (typeof v.color === "string") out.color = v.color;
    if (Array.isArray(v.usedColors)) out.usedColors = v.usedColors.filter((c): c is string => typeof c === "string").slice(0, 2);
    if (v.brush && typeof v.brush === "object") out.brush = { ...DEFAULT_BRUSH, ...v.brush };
    if (typeof v.eraserSize === "number") out.eraserSize = v.eraserSize;
    if (v.ink && typeof v.ink === "object") out.ink = { ...DEFAULT_INK, ...v.ink };
    if (v.fill && typeof v.fill === "object") out.fill = { ...DEFAULT_FILL, ...v.fill };
    if (v.shape && typeof v.shape === "object") out.shape = { ...DEFAULT_SHAPE, ...v.shape };
    if (v.text && typeof v.text === "object") out.text = { ...DEFAULT_TEXT, ...v.text };
    if (v.rightTab === "inspect" || v.rightTab === "assistant") out.rightTab = v.rightTab;
    if (v.leftTab === "layers" || v.leftTab === "library") out.leftTab = v.leftTab;
    if (typeof v.guides === "boolean") out.guides = v.guides;
    if (typeof v.layout === "boolean") out.layout = v.layout;
    if (v.timeline && typeof v.timeline === "object") out.timeline = { ...DEFAULT_TIMELINE, ...v.timeline, playing: false };
    return out;
  } catch {
    return {};
  }
}

const DEFAULT_BRUSH: BrushOptions = { preset: "round", size: 24, opacity: 1, hardness: 0.6, flow: 1, stabilize: 0 };
const DEFAULT_INK: InkOptions = { size: 6, thinning: 0.6, smoothing: 0.5, taper: 0.5 };
const DEFAULT_FILL: FillOptions = { tolerance: 0.15, expand: 2, sample: "merged" };
const DEFAULT_SHAPE: ShapeOptions = { strokeWidth: 0, stroke: "#141414", filled: true };
const DEFAULT_TEXT: TextOptions = { font: "Inter", size: 48, weight: 600 };
const DEFAULT_TIMELINE: StudioState["timeline"] = { open: true, height: 200, playing: false, loop: true, onion: false, onionBefore: 1, onionAfter: 1, onionOpacity: 0.32, mute: false, motion: "normal" };

export const studio = createStore<StudioState>({
  view: null,
  viewKey: null,
  loading: false,
  error: null,
  frame: 0,
  viewport: null,
  fitRequest: 0,
  color: "#141414",
  usedColors: [],
  brush: DEFAULT_BRUSH,
  eraserSize: 48,
  ink: DEFAULT_INK,
  fill: DEFAULT_FILL,
  shape: DEFAULT_SHAPE,
  text: DEFAULT_TEXT,
  activeGroup: null,
  hover: null,
  rightTab: "inspect",
  leftTab: "layers",
  guides: false,
  layout: false,
  cameraMode: "move",
  timeline: DEFAULT_TIMELINE,
  cursors: {},
  flashes: [],
  touchedBy: {},
  playback: { key: null, from: 0, frames: null },
  playRange: null,
  ...loadOptions(),
});

/** React: select from the Studio store. */
export function useStudio<T>(selector: (s: StudioState) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(studio, selector, equal);
}

/** Patch the Studio store (persists tool options). */
export function patchStudio(patch: Partial<StudioState> | ((s: StudioState) => Partial<StudioState>)): void {
  studio.update((s) => ({ ...s, ...(typeof patch === "function" ? patch(s) : patch) }));
  scheduleSave();
}

/** Note a colour just painted, filled or drawn with (the pair X swaps between). */
export function noteColorUsed(color: string): void {
  const used = studio.get().usedColors;
  if (used[0] === color) return;
  patchStudio({ usedColors: [color, ...used.filter((c) => c !== color)].slice(0, 2) });
}

/** The colour X switches to: the other of the last two used, or the last used after picking a new one. */
export function otherColor(s: Pick<StudioState, "color" | "usedColors"> = studio.get()): string | null {
  const [last, before] = s.usedColors;
  const next = s.color === last ? before : last;
  return next && next !== s.color ? next : null;
}

/** X: line colour ↔ fill colour without the picker. False when there is no other colour yet. */
export function swapColor(): boolean {
  const next = otherColor();
  if (!next) return false;
  patchStudio({ color: next });
  return true;
}

let saveTimer: number | undefined;
function scheduleSave(): void {
  if (typeof window === "undefined") return;
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    const s = studio.get();
    try {
      localStorage.setItem(
        OPTS_KEY,
        JSON.stringify({ color: s.color, usedColors: s.usedColors, brush: s.brush, eraserSize: s.eraserSize, ink: s.ink, fill: s.fill, shape: s.shape, text: s.text, rightTab: s.rightTab, leftTab: s.leftTab, guides: s.guides, layout: s.layout, timeline: s.timeline }),
      );
    } catch {
      /* storage unavailable */
    }
  }, 300);
}

/* ------------------------------------------------------------------ helpers */

/** The open project slug and scene id (from the person's focus). */
export function currentTarget(): { project: string | null; scene: string | null } {
  const f = app.get().server.focus;
  return { project: f.project, scene: f.scene };
}

/** A node of the current view. */
export function nodeOf(id: string): SceneNode | null {
  return studio.get().view?.scene.nodes[id] ?? null;
}

/** Geometry of a node in the current view. */
export function geomOf(id: string): NodeGeom | null {
  return studio.get().view?.geom[id] ?? null;
}

/** Tracks animating `target`. */
export function tracksOf(target: string): Track[] {
  return studio.get().view?.scene.tracks.filter((t) => t.target === target) ?? [];
}

/**
 * Call a tool on the open project/scene as the person. Errors become a toast
 * (one line with the hint) and resolve to null.
 */
export async function tool<T = unknown>(name: ToolName, args: Record<string, unknown> = {}, opts: { quiet?: boolean; scene?: boolean } = {}): Promise<ToolResult<T> | null> {
  const { project, scene } = currentTarget();
  const full: Record<string, unknown> = { ...args };
  if (project && full.project === undefined) full.project = project;
  if (scene && opts.scene !== false && full.scene === undefined) full.scene = scene;
  try {
    return await call<T>(name, full);
  } catch (e) {
    if (!opts.quiet) toast(e instanceof ToolError ? oneLine(e) : String(e), { tone: "danger" });
    return null;
  }
}

/**
 * The newest revision this client's own calls left the open scene at (null
 * before any). A call that names the view's rev (`expect_rev`) waits for the
 * stage to show it first, or it would conflict with this client's own edit.
 */
export function ownRev(): number | null {
  const { project, scene } = currentTarget();
  return project && scene ? ownSceneRev(project, scene) : null;
}

/** Resolves once this client's scene-changing calls to the open scene so far have answered. */
export function ownCallsSettled(): Promise<void> {
  const { project, scene } = currentTarget();
  return project && scene ? sceneCallsSettled(project, scene) : Promise.resolve();
}

/** `edit` on the open scene: one undo step. */
export function edit(ops: Record<string, unknown>[], message?: string): Promise<ToolResult<{ rev?: number; created?: string[] }> | null> {
  return tool("edit", message ? { ops, message } : { ops });
}

function oneLine(e: ToolError): string {
  return e.hint ? `${e.message} — ${e.hint}` : e.message;
}

/* ------------------------------------------------------------------ view loading */

let inflight = false;
let again = false;
let scheduled = false;

/** Fetch the view for the current focus + frame (coalesced; keeps the old view meanwhile). */
export function loadView(): void {
  if (inflight) {
    again = true;
    return;
  }
  const { project, scene } = currentTarget();
  if (!project || !scene) {
    studio.update((s) => ({ ...s, view: null, viewKey: null, loading: false, error: null }));
    return;
  }
  const key = `${project}/${scene}`;
  const frame = studio.get().frame;
  const layout = studio.get().layout;
  inflight = true;
  studio.update((s) => ({ ...s, loading: true }));
  getScene<SceneDoc>(project, scene, frame, { camera: !layout })
    .then((view) => {
      const now = currentTarget();
      if (`${now.project}/${now.scene}` !== key) return; // focus moved meanwhile
      if (layout && !view.layout && studio.get().layout) {
        // An older server ignores `camera=false`: say so once and stay in the camera view.
        patchStudio({ layout: false });
        toast("This server has no Layout view yet: update Kaer Studio", { tone: "warn" });
      }
      studio.update((s) => {
        const changedScene = s.viewKey !== key;
        return {
          ...s,
          view,
          viewKey: key,
          loading: false,
          error: null,
          viewport: changedScene ? null : s.viewport,
          activeGroup: changedScene ? null : s.activeGroup,
        };
      });
      // The server clamps a frame past the end: follow it, unless the playhead
      // moved while this view loaded (stepping fast must not snap back).
      if (view.frame !== frame && studio.get().frame === frame) studio.update((s) => ({ ...s, frame: view.frame }));
      // Drop selected ids that no longer exist.
      const sel = app.get().ui.selection;
      const kept = sel.filter((id) => id in view.scene.nodes);
      if (kept.length !== sel.length) app.update((s) => ({ ...s, ui: { ...s.ui, selection: kept } }));
    })
    .catch((e: unknown) => {
      studio.update((s) => ({ ...s, loading: false, error: e instanceof ToolError ? oneLine(e) : String(e) }));
    })
    .finally(() => {
      inflight = false;
      if (again) {
        again = false;
        loadView();
      }
    });
}

/** Coalesce refetches to one per animation frame. */
export function scheduleView(): void {
  if (scheduled) return;
  scheduled = true;
  const run = () => {
    scheduled = false;
    loadView();
  };
  if (typeof requestAnimationFrame === "function") requestAnimationFrame(run);
  else setTimeout(run, 16);
}

/** Go to a frame (clamped to the shot), refetch the view, tell the server. */
export function setStudioFrame(frame: number): void {
  const doc = studio.get().view?.scene;
  const max = doc && doc.kind === "shot" ? Math.max(0, doc.duration - 1) : 0;
  const f = Math.max(0, Math.min(max, Math.round(frame)));
  if (f === studio.get().frame) return;
  studio.update((s) => ({ ...s, frame: f }));
  scheduleView();
  void pushFrame(f);
}

/** Camera view ↔ Layout view (the camera left out, its frame drawn over the world). */
export function toggleLayout(): void {
  patchStudio((s) => ({ layout: !s.layout }));
  loadView();
}

/** Request a fit-to-stage on the next layout. */
export function requestFit(): void {
  studio.update((s) => ({ ...s, viewport: null, fitRequest: s.fitRequest + 1 }));
}

/* ------------------------------------------------------------------ live updates */

let started = false;

/** Start listening (idempotent; the Studio area calls it on mount). */
export function startStudioSync(): void {
  if (started) return;
  started = true;
  // Follow focus changes (project/scene switches from anywhere).
  let lastKey = "";
  app.subscribe(() => {
    const s = app.get();
    const key = `${s.server.focus.project}/${s.server.focus.scene}`;
    if (key !== lastKey) {
      lastKey = key;
      studio.update((st) => ({ ...st, frame: s.server.focus.frame ?? 0, cursors: {}, flashes: [], touchedBy: {} }));
      loadView();
    }
  });
  events.subscribe("scene.changed", (e) => {
    const { project, scene } = currentTarget();
    if (e.project !== project || e.scene !== scene) return;
    const now = Date.now();
    if (e.kind && e.kind !== "person") {
      const color = e.color || "#0b9d89";
      const session = e.session ?? e.author ?? "agent";
      studio.update((s) => {
        const cursors = { ...s.cursors };
        if (e.focus) cursors[session] = { session, name: e.author ?? "Agent", color, x: e.focus[0], y: e.focus[1], at: now };
        const touchedBy = { ...s.touchedBy };
        const flashes = s.flashes.filter((f) => now - f.at < 600);
        for (const id of e.nodes ?? []) {
          touchedBy[id] = { name: e.author ?? "Agent", color, kind: e.kind ?? "agent" };
          flashes.push({ id, color, at: now });
        }
        return { ...s, cursors, touchedBy, flashes };
      });
    }
    scheduleView();
  });
  events.subscribe("hello", () => scheduleView());
  // Server came back: refetch.
  events.onState(() => {
    if (events.state === "open") scheduleView();
  });
  loadView();
}

/** Keep the focus frame in the server mirror in step (used by playback). */
export function syncFrameToServer(frame: number): void {
  patchServer((s) => ({ focus: { ...s.focus, frame } }));
}
