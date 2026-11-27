/**
 * Node geometry on the stage: frame matrices from the view's `geom` (DOM as a
 * fallback), local boxes, pivots, displayed transform props, selection boxes
 * and handles, and turning new local matrices into one `edit` batch.
 */
import { studio, tracksOf, type Key, type SceneNode, type Track, type View } from "../state";
import {
  apply,
  asMat,
  boundsOf,
  corners,
  decomposeNode,
  invert,
  IDENTITY,
  mul,
  round,
  type Box,
  type Mat,
  type NodeTransform,
  type Pt,
} from "./matrix";
import { viewMat } from "./store";
import { live, localBox, type SceneDom } from "./svgDom";

/* ------------------------------------------------------------ tree */

let parentsFor: View | null = null;
let parents = new Map<string, string | null>();

/** node id → parent id (null for top level), cached per view. */
export function parentMap(view: View | null = studio.get().view): Map<string, string | null> {
  if (view === parentsFor) return parents;
  const out = new Map<string, string | null>();
  if (view) {
    const nodes = view.scene.nodes ?? {};
    for (const id of view.scene.roots ?? []) out.set(id, null);
    for (const [id, n] of Object.entries(nodes)) {
      for (const c of n.children ?? []) out.set(c, id);
      if (!out.has(id)) out.set(id, typeof n.parent === "string" ? n.parent : null);
    }
  }
  parentsFor = view;
  parents = out;
  return out;
}

/** Parent id of a node. */
export function parentOf(id: string): string | null {
  return parentMap().get(id) ?? null;
}

/** Ancestors from the node up to the top level, node first. */
export function chainOf(id: string): string[] {
  const out: string[] = [];
  const map = parentMap();
  let cur: string | null = id;
  let guard = 0;
  while (cur && guard++ < 256) {
    out.push(cur);
    cur = map.get(cur) ?? null;
  }
  return out;
}

/** Children of a group (or the top-level roots), bottom → top. */
export function childrenOf(parent: string | null, view: View | null = studio.get().view): string[] {
  if (!view) return [];
  if (!parent) return view.scene.roots ?? [];
  return view.scene.nodes?.[parent]?.children ?? [];
}

/** True when the node or one of its ancestors is locked. */
export function isLocked(id: string): boolean {
  const nodes = studio.get().view?.scene.nodes ?? {};
  return chainOf(id).some((x) => nodes[x]?.locked === true);
}

/* ------------------------------------------------------------ matrices */

/** Local → frame matrix of a node. */
export function ctmOf(id: string, d: SceneDom | null = live.scene): Mat | null {
  const g = asMat(studio.get().view?.geom?.[id]?.ctm);
  if (g) return g;
  return domCtm(id, d);
}

/** Parent-local → frame matrix of a node. */
export function parentCtmOf(id: string, d: SceneDom | null = live.scene): Mat | null {
  const g = asMat(studio.get().view?.geom?.[id]?.parent_ctm);
  if (g) return g;
  const el = d?.nodes.get(id);
  const parent = el?.parentElement;
  if (!parent || !d) return null;
  return relCtm(parent as unknown as SVGGraphicsElement, d.root);
}

function domCtm(id: string, d: SceneDom | null): Mat | null {
  const el = d?.nodes.get(id);
  if (!el || !d) return null;
  return relCtm(el, d.root);
}

function relCtm(el: SVGGraphicsElement, root: SVGSVGElement): Mat | null {
  try {
    const m = el.getScreenCTM?.();
    const r = root.getScreenCTM();
    if (!m || !r) return null;
    const rm: Mat = [r.a, r.b, r.c, r.d, r.e, r.f];
    const inv = invert(rm);
    if (!inv) return null;
    // Frame space = the root's user space, independent of zoom/crop.
    return mul(inv, [m.a, m.b, m.c, m.d, m.e, m.f]);
  } catch {
    return null;
  }
}

/** Local geometry box, falling back to the frame bounds mapped back. */
export function localBoxOf(id: string, d: SceneDom | null = live.scene): Box | null {
  const b = d ? localBox(d, id) : null;
  if (b) return b;
  const geom = studio.get().view?.geom?.[id];
  const ctm = asMat(geom?.ctm);
  const inv = ctm ? invert(ctm) : null;
  const fb = geom?.bounds;
  if (!inv || !Array.isArray(fb) || fb.length !== 4) return null;
  const [x, y, w, h] = fb.map(Number);
  return boundsOf(corners(inv, { x, y, w, h }));
}

/** Frame-space bounds of a node (stroke included, from geom). */
export function frameBoundsOf(id: string): Box | null {
  const b = studio.get().view?.geom?.[id]?.bounds;
  if (Array.isArray(b) && b.length === 4) {
    const [x, y, w, h] = b.map(Number);
    if ([x, y, w, h].every(Number.isFinite)) return { x, y, w, h };
  }
  const m = ctmOf(id);
  const lb = localBoxOf(id);
  return m && lb ? boundsOf(corners(m, lb)) : null;
}

/* ------------------------------------------------------------ transform props */

/** Rough text block size as kaer-core estimates it (pivot of text nodes). */
function textBox(n: SceneNode): Box {
  const text = typeof n.text === "string" ? n.text : "";
  const size = num(n.size, 48);
  const lh = num(n.line_height, 1.2);
  const ls = num(n.letter_spacing, 0);
  const lines = text.split("\n");
  const maxChars = Math.max(0, ...lines.map((l) => [...l].length));
  const w = maxChars * (size * 0.56 + ls);
  const h = (Math.max(1, lines.length) - 1) * size * lh + size * 1.2;
  const x = n.align === "middle" ? -w / 2 : n.align === "end" ? -w : 0;
  return { x, y: 0, w, h };
}

/** The pivot used for rotate/scale, in local px (kaer-core `pivot_of`). */
export function pivotOf(n: SceneNode, d: SceneDom | null = live.scene): Pt {
  if (Array.isArray(n.pivot) && n.pivot.length === 2 && n.pivot.every((v) => Number.isFinite(Number(v)))) {
    return { x: Number(n.pivot[0]), y: Number(n.pivot[1]) };
  }
  switch (n.type) {
    case "rect":
    case "image":
    case "paint":
      return { x: num(n.w, 0) / 2, y: num(n.h, 0) / 2 };
    case "path": {
      const b = d ? localBox(d, n.id) : null;
      return b ? { x: b.x + b.w / 2, y: b.y + b.h / 2 } : { x: 0, y: 0 };
    }
    case "text": {
      const b = textBox(n);
      return { x: b.x + b.w / 2, y: b.y + b.h / 2 };
    }
    default:
      return { x: 0, y: 0 };
  }
}

/** Stored transform props of a node (defaults applied). */
export function storedTransform(n: SceneNode): NodeTransform {
  const s = typeof n.scale === "number" ? n.scale : undefined;
  return {
    x: num(n.x, 0),
    y: num(n.y, 0),
    rotate: num(n.rotate, 0),
    scale_x: num(n.scale_x, s ?? 1),
    scale_y: num(n.scale_y, s ?? 1),
  };
}

/** Everything needed to transform one node. */
export interface NodeFrame {
  id: string;
  node: SceneNode;
  /** local → frame */
  ctm: Mat;
  /** parent → frame */
  parent: Mat;
  /** local → parent (displayed at this frame) */
  local: Mat;
  pivot: Pt;
  /** Displayed transform props at this frame. */
  shown: NodeTransform;
  box: Box | null;
}

/** Snapshot a node for a transform gesture. */
export function nodeFrame(id: string): NodeFrame | null {
  const node = studio.get().view?.scene.nodes?.[id];
  if (!node) return null;
  const ctm = ctmOf(id);
  const parent = parentCtmOf(id);
  if (!ctm || !parent) return null;
  const inv = invert(parent);
  if (!inv) return null;
  const local = mul(inv, ctm);
  const pivot = pivotOf(node);
  const shown = decomposeNode(local, pivot, storedTransform(node));
  return { id, node, ctm, parent, local, pivot, shown, box: localBoxOf(id) };
}

const EPS = { x: 0.005, y: 0.005, rotate: 0.005, scale_x: 0.00005, scale_y: 0.00005 };
const DIGITS = { x: 2, y: 2, rotate: 2, scale_x: 4, scale_y: 4 };
const PROPS = ["x", "y", "rotate", "scale_x", "scale_y"] as const;
const AXES = ["scale_x", "scale_y"] as const;
type Axis = (typeof AXES)[number];

function isAxis(k: (typeof PROPS)[number]): k is Axis {
  return k === "scale_x" || k === "scale_y";
}

/**
 * `edit` ops for new local matrices: one `update` per node with the props
 * that changed; props that are animated get a key at the current frame
 * instead (so the change shows). When a resize or rotation keys the node's
 * scale or rotation, the position shift that comes with it (the fixed edge
 * or the orbit) is keyed too, holding the old position at those tracks' other
 * key frames, so poses at other key frames stay where they were.
 */
export function transformOps(frames: NodeFrame[], next: Map<string, Mat>): Record<string, unknown>[] {
  const ops: Record<string, unknown>[] = [];
  const frame = studio.get().frame;
  for (const f of frames) {
    const m = next.get(f.id);
    if (!m) continue;
    const t = decomposeNode(m, f.pivot, f.shown);
    const tracks = tracksOf(f.id);
    const scaled = tracks.some((tr) => tr.prop === "scale");
    const changed = PROPS.filter((k) => Math.abs(t[k] - f.shown[k]) > EPS[k]);
    const holds = poseKeyFrames(tracks, changed, scaled, frame);
    const set: Record<string, number> = {};
    for (const k of changed) {
      if (scaled && isAxis(k)) continue;
      const v = round(t[k], DIGITS[k]);
      if (tracks.some((tr) => tr.prop === k)) ops.push({ op: "key", target: f.id, prop: k, frame, value: v });
      else if (holds.length > 0 && (k === "x" || k === "y")) ops.push({ op: "keys", target: f.id, prop: k, keys: heldKeys(holds, frame, round(f.shown[k], DIGITS[k]), v) });
      else set[k] = v;
    }
    const axes = changed.filter(isAxis);
    if (scaled && axes.length > 0) ops.push(...scaleTrackOps(f.id, tracks, t, axes, frame));
    if (Object.keys(set).length > 0) ops.push({ op: "update", target: f.id, set });
  }
  return ops;
}

/**
 * Key frames (other than `frame`) of the rotation and scale tracks this
 * change keys; empty when it keys neither (a plain move stays an update).
 */
function poseKeyFrames(tracks: Track[], changed: readonly (typeof PROPS)[number][], scaled: boolean, frame: number): Key[] {
  const keyed = changed.filter((k) => (k === "rotate" || isAxis(k)) && (tracks.some((tr) => tr.prop === k) || (scaled && isAxis(k))));
  if (keyed.length === 0) return [];
  const driving = tracks.filter((tr) => (keyed as string[]).includes(tr.prop) || (tr.prop === "scale" && keyed.some(isAxis)));
  const byFrame = new Map<number, Key>();
  for (const tr of driving) for (const k of tr.keys) if (k.frame !== frame && !byFrame.has(k.frame)) byFrame.set(k.frame, k);
  return [...byFrame.values()].sort((a, b) => a.frame - b.frame);
}

/** Keys holding `old` at each pose key frame and `value` at `frame`. */
function heldKeys(holds: readonly Key[], frame: number, old: number, value: number): Record<string, unknown>[] {
  const keys = holds.map((k) => keyInput({ ...k, value: old }));
  keys.push({ frame, value });
  return keys.sort((a, b) => (a.frame as number) - (b.frame as number));
}

/**
 * Scale keys for a node with a uniform "scale" track. A uniform result keys
 * "scale" when that track drives both axes. Anything else splits it first:
 * each axis it drives (no own track, or one applied before it) gets a copy of
 * its keys, the "scale" track goes, then the changed axes are keyed, so a
 * one-axis drag keeps the other factor and its animation.
 */
function scaleTrackOps(id: string, tracks: Track[], t: NodeTransform, changed: readonly Axis[], frame: number): Record<string, unknown>[] {
  const at = tracks.findIndex((tr) => tr.prop === "scale");
  const driven = AXES.filter((k) => tracks.findIndex((tr) => tr.prop === k) < at);
  if (driven.length === AXES.length && Math.abs(t.scale_x - t.scale_y) <= EPS.scale_x) {
    return [{ op: "key", target: id, prop: "scale", frame, value: round(t.scale_x, DIGITS.scale_x) }];
  }
  const ops: Record<string, unknown>[] = driven.map((prop) => ({ op: "keys", target: id, prop, keys: tracks[at].keys.map(keyInput), replace: true }));
  ops.push({ op: "unkey", target: id, prop: "scale" });
  for (const k of changed) ops.push({ op: "key", target: id, prop: k, frame, value: round(t[k], DIGITS[k]) });
  return ops;
}

/** A stored key as `edit` keys-op input (ease left out when linear). */
function keyInput(k: Key): Record<string, unknown> {
  return k.ease ? { frame: k.frame, value: k.value, ease: k.ease } : { frame: k.frame, value: k.value };
}

/* ------------------------------------------------------------ selection box */

/** A selection outline: `box` in its own space, mapped to frame by `mat`. */
export interface SelBox {
  mat: Mat;
  box: Box;
  /** The one node when the box is oriented to it. */
  single: string | null;
}

/** The selection box (oriented for one node, axis-aligned for several). */
export function selectionBox(ids: readonly string[], preview: Record<string, Mat> | null): SelBox | null {
  const boxes: { id: string; mat: Mat; box: Box }[] = [];
  for (const id of ids) {
    const mat = preview?.[id] ?? ctmOf(id);
    const box = localBoxOf(id);
    if (mat && box) boxes.push({ id, mat, box });
  }
  if (boxes.length === 0) return null;
  if (boxes.length === 1) return { mat: boxes[0].mat, box: boxes[0].box, single: boxes[0].id };
  const pts: Pt[] = [];
  for (const b of boxes) pts.push(...corners(b.mat, b.box));
  const box = boundsOf(pts);
  return box ? { mat: IDENTITY, box, single: null } : null;
}

/** A resize handle: position in box units (0, 0.5, 1). */
export interface Handle {
  id: "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
  u: number;
  v: number;
}

export const HANDLES: readonly Handle[] = [
  { id: "nw", u: 0, v: 0 },
  { id: "n", u: 0.5, v: 0 },
  { id: "ne", u: 1, v: 0 },
  { id: "e", u: 1, v: 0.5 },
  { id: "se", u: 1, v: 1 },
  { id: "s", u: 0.5, v: 1 },
  { id: "sw", u: 0, v: 1 },
  { id: "w", u: 0, v: 0.5 },
];

/** A handle's point in box space. */
export function handlePoint(sel: SelBox, h: { u: number; v: number }): Pt {
  return { x: sel.box.x + sel.box.w * h.u, y: sel.box.y + sel.box.h * h.v };
}

/** Box space → screen. */
export function selToScreen(sel: SelBox): Mat {
  return mul(viewMat(), sel.mat);
}

/** Screen-space corners of the selection (tl, tr, br, bl). */
export function selCorners(sel: SelBox): [Pt, Pt, Pt, Pt] {
  return corners(selToScreen(sel), sel.box);
}

/** What the pointer is over on the selection. */
export type SelZone = { kind: "handle"; handle: Handle } | { kind: "rotate"; corner: Handle } | { kind: "inside" } | null;

const HANDLE_R = 6;
const ROTATE_R = 22;

/** Hit-test the selection overlay at a screen point. */
export function selZone(sel: SelBox, p: Pt): SelZone {
  const m = selToScreen(sel);
  const inv = invert(m);
  if (!inv) return null;
  const [tl, tr, , bl] = corners(m, sel.box);
  const wide = Math.hypot(tr.x - tl.x, tr.y - tl.y) >= 24;
  const tall = Math.hypot(bl.x - tl.x, bl.y - tl.y) >= 24;
  for (const h of HANDLES) {
    if ((h.u === 0.5 && !wide) || (h.v === 0.5 && !tall)) continue;
    const s = apply(m, handlePoint(sel, h));
    if (Math.hypot(s.x - p.x, s.y - p.y) <= HANDLE_R) return { kind: "handle", handle: h };
  }
  const local = apply(inv, p);
  const b = sel.box;
  const inside = local.x >= b.x && local.x <= b.x + b.w && local.y >= b.y && local.y <= b.y + b.h;
  if (!inside) {
    for (const h of HANDLES) {
      if (h.u === 0.5 || h.v === 0.5) continue;
      const s = apply(m, handlePoint(sel, h));
      if (Math.hypot(s.x - p.x, s.y - p.y) <= ROTATE_R) return { kind: "rotate", corner: h };
    }
    return null;
  }
  return { kind: "inside" };
}

/** CSS resize cursor for a handle, following the box's on-screen rotation. */
export function handleCursor(sel: SelBox, h: Handle): string {
  const m = selToScreen(sel);
  const c = apply(m, handlePoint(sel, { u: 0.5, v: 0.5 }));
  const p = apply(m, handlePoint(sel, h));
  const deg = ((Math.atan2(p.y - c.y, p.x - c.x) * 180) / Math.PI + 360) % 180;
  const names = ["ew-resize", "nwse-resize", "ns-resize", "nesw-resize"];
  return names[Math.round(deg / 45) % 4];
}

function num(v: unknown, d: number): number {
  const n = typeof v === "number" ? v : Number(v);
  return Number.isFinite(n) ? n : d;
}
