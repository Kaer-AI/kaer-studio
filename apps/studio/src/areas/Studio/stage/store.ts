/**
 * Stage-local state (not shared with the panels): the stage element, its
 * size, interaction drafts and previews, and the coordinate helpers every
 * tool uses.
 *
 * Spaces:
 * - screen: CSS px relative to the stage element's top-left;
 * - frame: the view SVG's user space (artboard px, camera applied; in the
 *   Layout view the camera is left out, so frame = world);
 * - world: scene px of top-level nodes (frame = camera · world);
 * - parent: a node's parent space (world for top-level nodes).
 */
import type { CameraAt } from "../../../lib/api";
import { createStore, useStore } from "../../../lib/store";
import { studio, type SceneDoc, type View, type Viewport } from "../state";
import { layoutBox } from "./layout";
import { apply, asMat, chain, invert, IDENTITY, rotate, scale, translate, type Box, type Mat, type Pt } from "./matrix";

/** A pen anchor in parent space: `out` is the outgoing handle (in = mirrored). */
export interface PenAnchor {
  x: number;
  y: number;
  out: Pt | null;
}

/** What the overlay draws while a tool is mid-gesture. */
export type Draft =
  | { kind: "rect" | "ellipse"; parent: Mat; box: Box }
  | { kind: "pen"; parent: Mat; anchors: PenAnchor[]; hover: Pt | null; dragging: boolean; closing: boolean }
  | { kind: "ink"; points: Pt[]; width: number; color: string };

/** Inline text editing session. */
export interface TextEdit {
  /** Existing node being edited, or null for a new one. */
  node: string | null;
  /** Local → frame matrix of the text origin. */
  mat: Mat;
  /** Parent-space position for a new node. */
  at: Pt;
  parent: string | null;
  text: string;
  font: string;
  size: number;
  weight: number;
  color: string;
  align: "start" | "middle" | "end";
  lineHeight: number;
}

export interface StageState {
  /** Stage element size (CSS px). */
  size: { w: number; h: number };
  /** Pointer position over the stage (screen), null when outside. */
  pointer: Pt | null;
  /** Current gesture, for cursors. */
  gesture: null | "pan" | "move" | "scale" | "rotate" | "marquee" | "draw" | "zoom" | "camera";
  /** Marquee (screen). */
  marquee: Box | null;
  /** Zoom-tool rectangle (screen). */
  zoomRect: Box | null;
  /** Live transform preview: node id → new local → frame matrix. */
  preview: Record<string, Mat> | null;
  draft: Draft | null;
  text: TextEdit | null;
  /** "Brush needs a paint layer" card at this screen point. */
  paintOffer: Pt | null;
  /** Waiting for a stage click to pick a colour (ColorPicker eyedropper). */
  picking: boolean;
  /** Space is held over the stage (temporary hand). */
  space: boolean;
  /** Something droppable is over the stage. */
  dropping: boolean;
  /** CSS cursor for the stage. */
  cursor: string;
  /** Small gesture readout near the pointer (size, angle). */
  readout: { x: number; y: number; text: string } | null;
  /** Ink strokes sent but not yet in the view (frame px). */
  inks: { points: Pt[]; width: number; color: string }[];
  /** The view now on screen (after its images loaded), or null. */
  shown: { rev: number; seq: number } | null;
  /** Layout view: the camera a Camera-tool gesture is making (drawn until its view lands). */
  camDraft: CameraAt | null;
}

export const stage = createStore<StageState>({
  size: { w: 0, h: 0 },
  pointer: null,
  gesture: null,
  marquee: null,
  zoomRect: null,
  preview: null,
  draft: null,
  text: null,
  paintOffer: null,
  picking: false,
  space: false,
  dropping: false,
  cursor: "default",
  readout: null,
  inks: [],
  shown: null,
  camDraft: null,
});

/** React: select from the stage store. */
export function useStage<T>(selector: (s: StageState) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(stage, selector, equal);
}

/** Patch the stage store (no-op when nothing changes). */
export function patchStage(patch: Partial<StageState>): void {
  stage.update((s) => {
    for (const k of Object.keys(patch) as (keyof StageState)[]) {
      if (!Object.is(s[k], patch[k])) return { ...s, ...patch };
    }
    return s;
  });
}

/* ------------------------------------------------------------ elements */

/** DOM handles the stage registers on mount. */
export const dom: { root: HTMLDivElement | null; scene: HTMLDivElement | null } = { root: null, scene: null };

/** Client (viewport) → stage screen coordinates. */
export function clientToScreen(clientX: number, clientY: number): Pt {
  const r = dom.root?.getBoundingClientRect();
  return r ? { x: clientX - r.left, y: clientY - r.top } : { x: clientX, y: clientY };
}

/* ------------------------------------------------------------ viewport */

export const MIN_ZOOM = 0.02;
export const MAX_ZOOM = 64;
/** Fit padding: left leaves room for the tool strip. */
const FIT_PAD = { top: 48, right: 48, bottom: 48, left: 72 };

/** Artboard size of the current view (frame px). */
export function artboard(view: View | null = studio.get().view): { w: number; h: number } {
  const s = view?.scene;
  return { w: Math.max(1, Number(s?.width) || 1920), h: Math.max(1, Number(s?.height) || 1080) };
}

/** What a fit shows (frame px): the artboard, or in the Layout view the whole layout and the camera's path. */
export function fitBox(view: View | null = studio.get().view): Box {
  if (view?.layout) return layoutBox(view);
  const b = artboard(view);
  return { x: 0, y: 0, w: b.w, h: b.h };
}

/** The viewport that fits `box` (default: `fitBox`) into the stage. */
export function fitViewport(size = stage.get().size, box: Box = fitBox()): Viewport {
  const aw = Math.max(1, size.w - FIT_PAD.left - FIT_PAD.right);
  const ah = Math.max(1, size.h - FIT_PAD.top - FIT_PAD.bottom);
  const zoom = clampZoom(Math.min(aw / Math.max(1, box.w), ah / Math.max(1, box.h)));
  return {
    zoom,
    x: FIT_PAD.left + (aw - box.w * zoom) / 2 - box.x * zoom,
    y: FIT_PAD.top + (ah - box.h * zoom) / 2 - box.y * zoom,
  };
}

/** Current viewport (fit when none is set yet). */
export function viewport(): Viewport {
  return studio.get().viewport ?? fitViewport();
}

/** True while the viewport is the automatic fit (refit on stage resize). */
export const autoFit = { on: true };

/** Replace the viewport (shared store, not persisted). `fitted` marks an automatic fit. */
export function setViewport(v: Viewport, fitted = false): void {
  if (!Number.isFinite(v.zoom) || !Number.isFinite(v.x) || !Number.isFinite(v.y)) return;
  autoFit.on = fitted;
  studio.update((s) => {
    const o = s.viewport;
    if (o && o.zoom === v.zoom && o.x === v.x && o.y === v.y) return s;
    return { ...s, viewport: v };
  });
}

export function clampZoom(z: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, z));
}

/** Zoom to `zoom` keeping the screen point `at` (default: stage centre) fixed. */
export function zoomTo(zoom: number, at?: Pt): void {
  const v = viewport();
  const size = stage.get().size;
  const p = at ?? { x: size.w / 2, y: size.h / 2 };
  const z = clampZoom(zoom);
  const fx = (p.x - v.x) / v.zoom;
  const fy = (p.y - v.y) / v.zoom;
  setViewport({ zoom: z, x: p.x - fx * z, y: p.y - fy * z });
}

/** Multiply the zoom by `factor` about `at`. */
export function zoomBy(factor: number, at?: Pt): void {
  zoomTo(viewport().zoom * factor, at);
}

/** Next zoom step up/down through familiar stops. */
export function zoomStep(dir: 1 | -1, at?: Pt): void {
  const stops = [0.02, 0.05, 0.1, 0.125, 0.25, 0.333, 0.5, 0.667, 1, 1.5, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64];
  const z = viewport().zoom;
  const next = dir > 0 ? stops.find((s) => s > z * 1.001) : [...stops].reverse().find((s) => s < z / 1.001);
  zoomTo(next ?? z, at);
}

/** Pan by a screen delta. */
export function panBy(dx: number, dy: number): void {
  const v = viewport();
  setViewport({ zoom: v.zoom, x: v.x + dx, y: v.y + dy });
}

/** Fit the artboard. */
export function zoomFit(): void {
  setViewport(fitViewport(), true);
}

/** Zoom so the frame-space box fills the stage. */
export function zoomToBox(b: Box): void {
  const size = stage.get().size;
  if (b.w < 1 || b.h < 1 || size.w < 1) return;
  const z = clampZoom(Math.min((size.w - 96) / b.w, (size.h - 96) / b.h));
  setViewport({ zoom: z, x: size.w / 2 - (b.x + b.w / 2) * z, y: size.h / 2 - (b.y + b.h / 2) * z });
}

/** Frame → screen matrix. */
export function viewMat(v: Viewport = viewport()): Mat {
  return [v.zoom, 0, 0, v.zoom, v.x, v.y];
}

export function screenToFrame(p: Pt, v: Viewport = viewport()): Pt {
  return { x: (p.x - v.x) / v.zoom, y: (p.y - v.y) / v.zoom };
}

export function frameToScreen(p: Pt, v: Viewport = viewport()): Pt {
  return { x: p.x * v.zoom + v.x, y: p.y * v.zoom + v.y };
}

/* ------------------------------------------------------------ camera + parents */

/**
 * World → frame matrix of top-level nodes at parallax 1. Taken from the
 * geometry of such a node when there is one (exact at this frame, animated
 * camera included), else built from the scene camera like kaer-core.
 */
export function cameraMat(view: View | null = studio.get().view): Mat {
  if (!view || view.layout) return IDENTITY;
  const doc = view.scene;
  for (const id of doc.roots ?? []) {
    const n = doc.nodes?.[id];
    const par = n && typeof n.parallax === "number" ? n.parallax : 1;
    if (par !== 1) continue;
    const m = asMat(view.geom?.[id]?.parent_ctm);
    if (m) return m;
  }
  return docCamera(doc);
}

function docCamera(doc: SceneDoc): Mat {
  const cam = doc.camera ?? { x: doc.width / 2, y: doc.height / 2, zoom: 1, rotate: 0 };
  const w2 = (Number(doc.width) || 0) / 2;
  const h2 = (Number(doc.height) || 0) / 2;
  const zoom = Number.isFinite(cam.zoom) && cam.zoom !== 0 ? cam.zoom : 1;
  // 0 is a real position: only a missing value means the centre (as in cameraValueAt).
  const x = Number.isFinite(Number(cam.x)) ? Number(cam.x) : w2;
  const y = Number.isFinite(Number(cam.y)) ? Number(cam.y) : h2;
  return chain(translate(w2, h2), scale(zoom), rotate(-(Number(cam.rotate) || 0)), translate(-x, -y));
}

/** Parent space → frame matrix for children of `parent` (null = top level). */
export function parentSpace(parent: string | null, view: View | null = studio.get().view): Mat {
  if (parent && view) {
    const m = asMat(view.geom?.[parent]?.ctm);
    if (m) return m;
  }
  return cameraMat(view);
}

/** Frame point → parent space of `parent`. */
export function frameToParent(p: Pt, parent: string | null): Pt {
  const inv = invert(parentSpace(parent));
  return inv ? apply(inv, p) : p;
}

/** Frame point → world (scene px of top-level nodes). */
export function frameToWorld(p: Pt): Pt {
  const inv = invert(cameraMat());
  return inv ? apply(inv, p) : p;
}

/** Screen point → world. */
export function screenToWorld(p: Pt): Pt {
  return frameToWorld(screenToFrame(p));
}

/** True when the stage shows something editable (a view, not playback). */
export function editable(): boolean {
  const s = studio.get();
  return !!s.view && !(s.timeline.playing && s.view.scene.kind === "shot");
}
