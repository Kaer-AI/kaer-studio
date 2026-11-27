/**
 * Animation helpers shared by Inspect and the Timeline: track lookup, eases,
 * value interpolation and evaluation at a frame (mirrors kaer-core `anim`), and
 * the edit ops that set, key and unkey props as the person.
 *
 * Track props follow docs/SCENE.md: node props (`x`, `scale`, `stroke.width`,
 * `fill`, …) and camera props on target `"camera"` (`x` or `camera.x`).
 */
import type { Key, SceneDoc, SceneNode, Track } from "../state";

/** The camera's track target. */
export const CAMERA = "camera";

/** Ease names offered in menus (docs/SCENE.md, Animation). */
export const EASES = [
  "linear",
  "hold",
  "ease",
  "ease-in",
  "ease-out",
  "ease-in-out",
  "back-in",
  "back-out",
  "back-in-out",
  "elastic-out",
  "bounce-out",
] as const;

/* ------------------------------------------------------------------ track index */

/** Tracks grouped by target, cached per `tracks` array (one pass per scene revision). */
const indexCache = new WeakMap<Track[], Map<string, Track[]>>();

/** Tracks of a scene grouped by target (stable order). */
export function trackIndex(doc: SceneDoc | null | undefined): Map<string, Track[]> {
  const tracks = doc?.tracks;
  if (!Array.isArray(tracks)) return new Map();
  let idx = indexCache.get(tracks);
  if (!idx) {
    idx = new Map();
    for (const t of tracks) {
      if (!t || typeof t.target !== "string" || !Array.isArray(t.keys)) continue;
      const list = idx.get(t.target);
      if (list) list.push(t);
      else idx.set(t.target, [t]);
    }
    indexCache.set(tracks, idx);
  }
  return idx;
}

/** Props that a track named `prop` animates (`scale` drives both axes; camera props drop `camera.`). */
function aliases(target: string, prop: string): string[] {
  if (target === CAMERA) {
    const short = prop.replace(/^camera\./, "");
    return [short, `camera.${short}`];
  }
  if (prop === "scale_x" || prop === "scale_y") return [prop, "scale"];
  return [prop];
}

/** The track animating `prop` of `target`, if any. */
export function findTrack(doc: SceneDoc | null | undefined, target: string, prop: string): Track | null {
  const list = trackIndex(doc).get(target);
  if (!list) return null;
  const names = aliases(target, prop);
  for (const n of names) {
    const t = list.find((x) => x.prop === n && x.keys.length > 0);
    if (t) return t;
  }
  return null;
}

/** The prop name to key for a field: the existing track's name when one exists (so `scale` stays `scale`). */
export function keyProp(doc: SceneDoc | null | undefined, target: string, prop: string): string {
  return findTrack(doc, target, prop)?.prop ?? (target === CAMERA ? prop.replace(/^camera\./, "") : prop);
}

/** The key exactly at `frame`, if any. */
export function keyAt(track: Track | null | undefined, frame: number): Key | null {
  if (!track) return null;
  return track.keys.find((k) => k.frame === frame) ?? null;
}

/** Key state of one field: `key` (key at this frame), `anim` (animated, no key here), or `none`. */
export type KeyState = "key" | "anim" | "none";

/** Key state of `prop` on `target` at `frame`. */
export function keyState(doc: SceneDoc | null | undefined, target: string, prop: string, frame: number): KeyState {
  const t = findTrack(doc, target, prop);
  if (!t) return "none";
  return keyAt(t, frame) ? "key" : "anim";
}

/** Combined key state for several targets (filled only when every target has a key here). */
export function keyStateAll(doc: SceneDoc | null | undefined, targets: string[], prop: string, frame: number): KeyState {
  let anyAnim = false;
  let allKey = targets.length > 0;
  for (const t of targets) {
    const s = keyState(doc, t, prop, frame);
    if (s !== "none") anyAnim = true;
    if (s !== "key") allKey = false;
  }
  return allKey ? "key" : anyAnim ? "anim" : "none";
}

/* ------------------------------------------------------------------ eases */

function cubicBezier(x1: number, y1: number, x2: number, y2: number, t: number): number {
  const bx = (s: number) => 3 * (1 - s) * (1 - s) * s * x1 + 3 * (1 - s) * s * s * x2 + s * s * s;
  const by = (s: number) => 3 * (1 - s) * (1 - s) * s * y1 + 3 * (1 - s) * s * s * y2 + s * s * s;
  const dx = (s: number) => 3 * (1 - s) * (1 - s) * x1 + 6 * (1 - s) * s * (x2 - x1) + 3 * s * s * (1 - x2);
  let s = t;
  for (let i = 0; i < 8; i += 1) {
    const err = bx(s) - t;
    if (Math.abs(err) < 1e-7) return by(s);
    const d = dx(s);
    if (Math.abs(d) < 1e-7) break;
    s = Math.min(1, Math.max(0, s - err / d));
  }
  let lo = 0;
  let hi = 1;
  s = t;
  for (let i = 0; i < 40; i += 1) {
    const x = bx(s);
    if (Math.abs(x - t) < 1e-7) break;
    if (x < t) lo = s;
    else hi = s;
    s = (lo + hi) / 2;
  }
  return by(s);
}

function bounceOut(t: number): number {
  const n1 = 7.5625;
  const d1 = 2.75;
  if (t < 1 / d1) return n1 * t * t;
  if (t < 2 / d1) {
    const u = t - 1.5 / d1;
    return n1 * u * u + 0.75;
  }
  if (t < 2.5 / d1) {
    const u = t - 2.25 / d1;
    return n1 * u * u + 0.9375;
  }
  const u = t - 2.625 / d1;
  return n1 * u * u + 0.984375;
}

/** Canonical ease name (`undefined` and aliases → linear etc.). */
export function easeName(e: string | undefined | null): string {
  const t = (e ?? "").trim().toLowerCase().replace(/_/g, "-");
  if (!t || t === "linear") return "linear";
  if (t === "step" || t === "steps" || t === "constant") return "hold";
  return t;
}

/** Map progress `t` (0..1) through an ease (docs/SCENE.md names; unknown names are linear). */
export function ease(name: string | undefined, t: number): number {
  const x = Math.min(1, Math.max(0, t));
  const n = easeName(name);
  switch (n) {
    case "linear":
      return x;
    case "hold":
      return x >= 1 ? 1 : 0;
    case "ease":
      return cubicBezier(0.25, 0.1, 0.25, 1, x);
    case "ease-in":
      return cubicBezier(0.42, 0, 1, 1, x);
    case "ease-out":
      return cubicBezier(0, 0, 0.58, 1, x);
    case "ease-in-out":
      return cubicBezier(0.42, 0, 0.58, 1, x);
    case "back-in": {
      const c1 = 1.70158;
      return (c1 + 1) * x * x * x - c1 * x * x;
    }
    case "back-out": {
      const c1 = 1.70158;
      return 1 + (c1 + 1) * (x - 1) ** 3 + c1 * (x - 1) ** 2;
    }
    case "back-in-out": {
      const c2 = 1.70158 * 1.525;
      return x < 0.5 ? ((2 * x) ** 2 * ((c2 + 1) * 2 * x - c2)) / 2 : ((2 * x - 2) ** 2 * ((c2 + 1) * (x * 2 - 2) + c2) + 2) / 2;
    }
    case "elastic-out": {
      if (x === 0 || x === 1) return x;
      const c4 = (2 * Math.PI) / 3;
      return 2 ** (-10 * x) * Math.sin((x * 10 - 0.75) * c4) + 1;
    }
    case "bounce-out":
      return bounceOut(x);
    default: {
      const m = /^cubic-bezier\(([^)]*)\)$/.exec(n);
      if (m) {
        const v = m[1].split(",").map((p) => Number(p.trim()));
        if (v.length === 4 && v.every(Number.isFinite)) return cubicBezier(v[0], v[1], v[2], v[3], x);
      }
      return x;
    }
  }
}

/* ------------------------------------------------------------------ interpolation */

/** Parse `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` → [r, g, b, a] (0..255), else null. */
export function parseHexColor(s: string): [number, number, number, number] | null {
  const m = /^#([0-9a-f]{3,8})$/i.exec(s.trim());
  if (!m) return null;
  let h = m[1];
  if (h.length === 3 || h.length === 4) h = [...h].map((c) => c + c).join("");
  if (h.length !== 6 && h.length !== 8) return null;
  const n = (i: number) => parseInt(h.slice(i, i + 2), 16);
  return [n(0), n(2), n(4), h.length === 8 ? n(6) : 255];
}

function hex2(n: number): string {
  return Math.round(Math.min(255, Math.max(0, n))).toString(16).padStart(2, "0");
}

/** [r, g, b, a] → `#rrggbb` (or `#rrggbbaa` when not opaque). */
export function toHexColor(c: [number, number, number, number]): string {
  const base = `#${hex2(c[0])}${hex2(c[1])}${hex2(c[2])}`;
  return Math.round(c[3]) >= 255 ? base : base + hex2(c[3]);
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** Interpolate two prop values at eased progress `t` (numbers, hex colours, number arrays, objects; else hold). */
export function interpolate(a: unknown, b: unknown, t: number): unknown {
  if (t <= 0) return a;
  if (t >= 1) return b;
  if (typeof a === "number" && typeof b === "number") return a + (b - a) * t;
  if (typeof a === "string" && typeof b === "string") {
    const ca = parseHexColor(a);
    const cb = parseHexColor(b);
    if (ca && cb) return toHexColor([0, 1, 2, 3].map((i) => ca[i] + (cb[i] - ca[i]) * t) as [number, number, number, number]);
    return a;
  }
  if (Array.isArray(a) && Array.isArray(b) && a.length === b.length) {
    return a.map((x, i) => interpolate(x, b[i], t));
  }
  if (isRecord(a) && isRecord(b)) {
    const out: Record<string, unknown> = { ...a };
    for (const k of Object.keys(b)) out[k] = k in a ? interpolate(a[k], b[k], t) : b[k];
    return out;
  }
  return a;
}

/** Value of a track at `frame` (holds before the first and after the last key). */
/** Props that step from key to key instead of interpolating (kaer-core `Anim::Step`). */
const STEP_PROPS = new Set(["blend", "visible", "stroke.cap", "stroke.join", "stroke.dash", "mask", "switch", "fill_rule", "text", "font", "weight", "italic", "align", "asset", "cel"]);

/** True for a prop whose keys hold until the next one (never interpolated). */
export function isStepProp(prop: string): boolean {
  return STEP_PROPS.has(prop);
}

export function trackValue(track: Track, frame: number): unknown {
  const keys = track.keys;
  if (keys.length === 0) return undefined;
  if (frame <= keys[0].frame) return keys[0].value;
  const last = keys[keys.length - 1];
  if (frame >= last.frame) return last.value;
  // Binary search for the key at or before `frame`.
  let lo = 0;
  let hi = keys.length - 1;
  while (lo < hi - 1) {
    const mid = (lo + hi) >> 1;
    if (keys[mid].frame <= frame) lo = mid;
    else hi = mid;
  }
  const k0 = keys[lo];
  if (STEP_PROPS.has(track.prop)) return k0.value;
  const k1 = keys[lo + 1];
  const span = k1.frame - k0.frame;
  const p = span > 0 ? (frame - k0.frame) / span : 1;
  return interpolate(k0.value, k1.value, ease(k0.ease, p));
}

/* ------------------------------------------------------------------ prop values */

/** A node's stroke as an object (shorthand colour, `"none"` and missing all normalise). */
export interface StrokeValue {
  color: unknown;
  width: number;
  cap: string;
  join: string;
  dash: number[];
  dash_offset: number;
}

/** Normalise any stroke form; null = no stroke. */
export function strokeOf(v: unknown): StrokeValue | null {
  if (v == null || v === "none" || v === false) return null;
  if (typeof v === "string") return { color: v, width: 2, cap: "round", join: "round", dash: [], dash_offset: 0 };
  if (!isRecord(v)) return null;
  return {
    color: v.color ?? "#000000",
    width: typeof v.width === "number" ? v.width : 2,
    cap: typeof v.cap === "string" ? v.cap : "round",
    join: typeof v.join === "string" ? v.join : "round",
    dash: Array.isArray(v.dash) ? v.dash.filter((x): x is number => typeof x === "number") : [],
    dash_offset: typeof v.dash_offset === "number" ? v.dash_offset : 0,
  };
}

/** A node's shadow as an object; null = none. */
export interface ShadowValue {
  dx: number;
  dy: number;
  blur: number;
  color: string;
}

/** Normalise a shadow value. */
export function shadowOf(v: unknown): ShadowValue | null {
  if (!isRecord(v)) return null;
  return {
    dx: typeof v.dx === "number" ? v.dx : 0,
    dy: typeof v.dy === "number" ? v.dy : 4,
    blur: typeof v.blur === "number" ? v.blur : 8,
    color: typeof v.color === "string" ? v.color : "#00000066",
  };
}

/** Static default of a prop when the node omits it (kaer-core defaults). */
function defaultOf(node: SceneNode, prop: string): unknown {
  switch (prop) {
    case "x":
    case "y":
    case "rotate":
    case "blur":
    case "r":
    case "letter_spacing":
    case "cel":
      return 0;
    case "scale":
    case "scale_x":
    case "scale_y":
    case "opacity":
    case "parallax":
      return 1;
    case "visible":
      return true;
    case "locked":
      return false;
    case "blend":
      return "normal";
    case "fill":
      return "none";
    case "size":
      return 48;
    case "weight":
      return 400;
    case "line_height":
      return 1.2;
    case "align":
      return "start";
    case "pivot":
      return null;
    default:
      return node.type === "text" && prop === "font" ? "Inter, Helvetica, Arial, sans-serif" : undefined;
  }
}

/** Static (un-animated) value of a prop path on a node. */
export function staticValue(node: SceneNode, prop: string): unknown {
  if (prop === "scale") return node.scale_x ?? 1;
  const dot = prop.indexOf(".");
  if (dot > 0) {
    const outer = prop.slice(0, dot);
    const inner = prop.slice(dot + 1);
    if (outer === "stroke") {
      const s = strokeOf(node.stroke);
      return s ? (s as unknown as Record<string, unknown>)[inner] : undefined;
    }
    if (outer === "shadow") {
      const s = shadowOf(node.shadow);
      return s ? (s as unknown as Record<string, unknown>)[inner] : undefined;
    }
    const o = node[outer];
    return isRecord(o) ? o[inner] : undefined;
  }
  const v = node[prop];
  return v === undefined ? defaultOf(node, prop) : v;
}

/** Value of `prop` on a node at `frame`: the track when animated, else the static value. */
export function valueAt(doc: SceneDoc | null | undefined, node: SceneNode, prop: string, frame: number): unknown {
  const t = findTrack(doc, node.id, prop);
  if (t) {
    const v = trackValue(t, frame);
    if (v !== undefined) {
      // A whole-object track (stroke / shadow) answers sub-props too.
      return v;
    }
  }
  if (prop.includes(".")) {
    const outer = prop.slice(0, prop.indexOf("."));
    const whole = findTrack(doc, node.id, outer);
    if (whole) {
      const v = trackValue(whole, frame);
      const inner = prop.slice(prop.indexOf(".") + 1);
      const norm = outer === "stroke" ? strokeOf(v) : outer === "shadow" ? shadowOf(v) : isRecord(v) ? v : null;
      if (norm) return (norm as unknown as Record<string, unknown>)[inner];
    }
  }
  return staticValue(node, prop);
}

/** Camera prop value at `frame` (`x`, `y`, `zoom`, `rotate`). */
export function cameraValueAt(doc: SceneDoc, prop: "x" | "y" | "zoom" | "rotate", frame: number): number {
  const t = findTrack(doc, CAMERA, prop);
  const v = t ? trackValue(t, frame) : undefined;
  if (typeof v === "number") return v;
  const c = doc.camera ?? { x: doc.width / 2, y: doc.height / 2, zoom: 1, rotate: 0 };
  const s = c[prop];
  if (typeof s === "number" && Number.isFinite(s)) return s;
  // Missing fields default like the engine's centred camera.
  return prop === "zoom" ? 1 : prop === "x" ? doc.width / 2 : prop === "y" ? doc.height / 2 : 0;
}

/** Structural equality for prop values (numbers within 1e-9). */
export function sameValue(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a === "number" && typeof b === "number") return Math.abs(a - b) < 1e-9;
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => sameValue(x, b[i]));
  if (isRecord(a) && isRecord(b)) {
    const ka = Object.keys(a);
    if (ka.length !== Object.keys(b).length) return false;
    return ka.every((k) => sameValue(a[k], b[k]));
  }
  return false;
}

/** The shared value of `prop` across nodes at `frame`, or `{mixed: true}`. */
export function sharedValue(doc: SceneDoc | null | undefined, nodes: SceneNode[], prop: string, frame: number): { value: unknown; mixed: boolean } {
  if (nodes.length === 0) return { value: undefined, mixed: false };
  const first = valueAt(doc, nodes[0], prop, frame);
  for (let i = 1; i < nodes.length; i += 1) {
    if (!sameValue(first, valueAt(doc, nodes[i], prop, frame))) return { value: first, mixed: true };
  }
  return { value: first, mixed: false };
}

/* ------------------------------------------------------------------ edit ops */

/** One `edit` op (docs/TOOLS.md). */
export type EditOp = Record<string, unknown>;

/**
 * Ops that set `prop` to `value` on each target: a key at `frame` where the prop
 * is animated (`key: true` forces keys), a plain update elsewhere (batched).
 */
export function setPropOps(doc: SceneDoc | null | undefined, targets: string[], prop: string, value: unknown, frame: number, opts: { key?: boolean } = {}): EditOp[] {
  const plain: string[] = [];
  const ops: EditOp[] = [];
  for (const id of targets) {
    if (opts.key || findTrack(doc, id, prop)) ops.push({ op: "key", target: id, prop: keyProp(doc, id, prop), frame, value });
    else plain.push(id);
  }
  if (plain.length === 1) ops.unshift({ op: "update", target: plain[0], set: { [prop]: value } });
  else if (plain.length > 1) ops.unshift({ op: "update", targets: plain, set: { [prop]: value } });
  return ops;
}

/** Ops that toggle a key at `frame`: remove the keys when every target has one, else add the missing ones. */
export function toggleKeyOps(doc: SceneDoc | null | undefined, targets: string[], prop: string, frame: number): EditOp[] {
  const state = keyStateAll(doc, targets, prop, frame);
  if (state === "key") {
    return targets.map((id) => ({ op: "unkey", target: id, prop: keyProp(doc, id, prop), frame }));
  }
  const ops: EditOp[] = [];
  for (const id of targets) {
    if (keyState(doc, id, prop, frame) === "key") continue;
    const kp = keyProp(doc, id, prop);
    const op: EditOp = { op: "key", target: id, prop: kp, frame };
    // Key what is on screen (the interpolated value), not the static stored one.
    const value = keyValueAt(doc, id, kp, frame);
    if (value !== undefined) op.value = value;
    ops.push(op);
  }
  return ops;
}

/** The value a new key at `frame` should hold: the prop as evaluated there (undefined lets the engine default it). */
function keyValueAt(doc: SceneDoc | null | undefined, target: string, prop: string, frame: number): unknown {
  if (!doc) return undefined;
  if (target === CAMERA) {
    const p = prop.replace(/^camera\./, "");
    return p === "x" || p === "y" || p === "zoom" || p === "rotate" ? cameraValueAt(doc, p, frame) : undefined;
  }
  const node = doc.nodes[target];
  return node ? valueAt(doc, node, prop, frame) : undefined;
}

/** Short prop label for messages and rows (`stroke.width` → `stroke width`). */
export function propLabel(prop: string): string {
  const p = prop.replace(/^camera\./, "");
  const named: Record<string, string> = {
    x: "X",
    y: "Y",
    rotate: "Rotate",
    scale: "Scale",
    scale_x: "Scale X",
    scale_y: "Scale Y",
    pivot: "Pivot",
    opacity: "Opacity",
    zoom: "Zoom",
    d: "Path",
    cel: "Cel",
    switch: "Switch",
    reveal: "Letters shown",
  };
  return named[p] ?? p.replace(/[._]/g, " ").replace(/^\w/, (c) => c.toUpperCase());
}
