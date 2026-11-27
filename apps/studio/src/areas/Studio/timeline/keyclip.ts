/**
 * Timeline key editing that isn't a plain retime: copy / paste at the
 * playhead, Alt-drag duplicates and marquee hits. Pure functions over the
 * scene's tracks; Timeline.tsx sends the ops as one `edit` (one undo step).
 */
import type { SceneDoc, Track } from "../state";
import type { EditOp } from "../inspect/anim";

/** One key, addressed by track and frame. */
export interface KeyRef {
  target: string;
  prop: string;
  frame: number;
}

/** A copied key; `offset` counts frames from the earliest copied key. */
export interface ClipKey {
  target: string;
  prop: string;
  offset: number;
  value: unknown;
  ease?: string;
}

function keyAt(tracks: readonly Track[], r: KeyRef) {
  return tracks.find((t) => t.target === r.target && t.prop === r.prop)?.keys.find((k) => k.frame === r.frame) ?? null;
}

/** The keys at `refs` as clipboard entries (missing keys are left out). */
/**
 * The nearest key frame before (`dir` -1) or after (+1) `frame` on the tracks
 * of `targets` (every track when there are none): jumping drawing to drawing.
 */
export function adjacentKey(tracks: readonly Track[], targets: readonly string[], frame: number, dir: -1 | 1): number | null {
  const only = targets.length > 0 ? new Set(targets) : null;
  let best: number | null = null;
  for (const t of tracks) {
    if (only && !only.has(t.target)) continue;
    for (const k of t.keys) {
      if (dir < 0 ? k.frame < frame && (best === null || k.frame > best) : k.frame > frame && (best === null || k.frame < best)) best = k.frame;
    }
  }
  return best;
}

export function copyKeys(tracks: readonly Track[], refs: readonly KeyRef[]): ClipKey[] {
  const found = refs.flatMap((r) => {
    const k = keyAt(tracks, r);
    return k ? [{ r, k }] : [];
  });
  if (found.length === 0) return [];
  const first = Math.min(...found.map((f) => f.r.frame));
  return found
    .map(({ r, k }) => (k.ease ? { target: r.target, prop: r.prop, offset: r.frame - first, value: k.value, ease: k.ease } : { target: r.target, prop: r.prop, offset: r.frame - first, value: k.value }))
    .sort((a, b) => a.offset - b.offset || a.target.localeCompare(b.target) || a.prop.localeCompare(b.prop));
}

export interface PasteOptions {
  /** Shot length in frames: keys landing at or past it are left out. */
  duration: number;
  /** Whether a target (node id or "camera") still exists. */
  exists: (target: string) => boolean;
  /** Selected layers: keys copied from one node go to each of these instead. */
  onto?: readonly string[];
  /** The camera's target id (never retargeted onto nodes). */
  camera?: string;
}

export interface Paste {
  ops: EditOp[];
  keys: KeyRef[];
  /** Keys left out: past the last frame or on a target that is gone. */
  skipped: number;
}

/**
 * `key` ops that paste `clip` with its earliest key at frame `at`. Keys go
 * back to their own targets, or, when every copied key comes from one node
 * and other layers are selected, to each selected layer.
 */
export function pasteOps(clip: readonly ClipKey[], at: number, opts: PasteOptions): Paste {
  const sources = new Set(clip.map((c) => c.target));
  const [only] = sources;
  const onto = (opts.onto ?? []).filter((id) => id !== opts.camera && opts.exists(id));
  const retarget = sources.size === 1 && only !== opts.camera && onto.length > 0 && !onto.includes(only);
  const targets = (c: ClipKey) => (retarget ? onto : [c.target]);
  const ops: EditOp[] = [];
  const keys: KeyRef[] = [];
  let skipped = 0;
  for (const c of clip) {
    const frame = at + c.offset;
    for (const target of targets(c)) {
      if (frame < 0 || frame >= opts.duration || !opts.exists(target)) {
        skipped += 1;
        continue;
      }
      ops.push(c.ease ? { op: "key", target, prop: c.prop, frame, value: c.value, ease: c.ease } : { op: "key", target, prop: c.prop, frame, value: c.value });
      keys.push({ target, prop: c.prop, frame });
    }
  }
  return { ops, keys, skipped };
}

/**
 * `key` ops that copy the keys at `refs` by `delta` frames (Alt-drag),
 * leaving the originals; keys that would land outside the shot are left out.
 */
export function duplicateOps(tracks: readonly Track[], refs: readonly KeyRef[], delta: number, duration: number): Paste {
  if (delta === 0) return { ops: [], keys: [], skipped: 0 };
  const clip = copyKeys(tracks, refs);
  if (clip.length === 0) return { ops: [], keys: [], skipped: 0 };
  const first = Math.min(...refs.filter((r) => keyAt(tracks, r)).map((r) => r.frame));
  return pasteOps(clip, first + delta, { duration, exists: () => true });
}

/** A marquee in lane coordinates: x from frame 0's left edge, y from the first row's top. */
export interface Marquee {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** A timeline row as the marquee sees it. */
export interface MarqueeRow {
  target: string;
  tracks: readonly Track[];
}

/** Keys whose diamonds sit inside the marquee (rows are `rowH` tall, frames `ppf` wide). */
export function keysInMarquee(rows: readonly MarqueeRow[], box: Marquee, rowH: number, ppf: number): KeyRef[] {
  const top = Math.min(box.y0, box.y1);
  const bottom = Math.max(box.y0, box.y1);
  const left = Math.min(box.x0, box.x1);
  const right = Math.max(box.x0, box.x1);
  const first = Math.max(0, Math.floor(top / rowH));
  const last = Math.min(rows.length - 1, Math.floor(bottom / rowH));
  const out: KeyRef[] = [];
  const seen = new Set<string>();
  for (let i = first; i <= last; i++) {
    const row = rows[i];
    for (const t of row.tracks) {
      for (const k of t.keys) {
        const cx = k.frame * ppf + ppf / 2;
        if (cx < left || cx > right) continue;
        const id = `${row.target}\u0001${t.prop}\u0001${k.frame}`;
        if (seen.has(id)) continue;
        seen.add(id);
        out.push({ target: row.target, prop: t.prop, frame: k.frame });
      }
    }
  }
  return out;
}

/**
 * The tracks of `ids` and everything inside them (a selected group retimes
 * its children too); every track when nothing is selected.
 */
export function tracksFor(doc: SceneDoc, ids: readonly string[]): Track[] {
  const tracks = doc.tracks ?? [];
  if (ids.length === 0) return [...tracks];
  const inside = new Set<string>();
  const walk = (id: string) => {
    if (inside.has(id)) return;
    inside.add(id);
    for (const c of doc.nodes[id]?.children ?? []) walk(c);
  };
  ids.forEach(walk);
  return tracks.filter((t) => inside.has(t.target));
}

/** What inserting or removing a frame does. */
export interface FrameShift {
  ops: EditOp[];
  /** Keys moved a frame later or earlier. */
  moved: number;
  /** One-frame holds removed (the next key took their place). */
  dropped: number;
  /** The shot's new length, when it changes. */
  duration: number | null;
}

/**
 * Insert (`delta` 1) or remove (-1) one frame at the playhead `frame` on
 * `tracks`: keys after the playhead move a frame later or earlier, so what
 * shows at the playhead holds a frame longer or shorter (F5 / Shift+F5 in
 * most animation tools). Removing from a one-frame hold drops its key and the
 * next one starts at the playhead. `whole` (nothing selected: every track)
 * also grows or shrinks the shot by a frame; otherwise the shot grows only
 * when a key would land past its end. One replacing `keys` op per changed
 * track keeps values and eases.
 */
export function shiftFramesOps(tracks: readonly Track[], frame: number, delta: 1 | -1, duration: number, whole: boolean): FrameShift {
  const ops: EditOp[] = [];
  let moved = 0;
  let dropped = 0;
  let last = -1;
  for (const t of tracks) {
    if (!t.keys.some((k) => k.frame > frame)) continue;
    const at = new Set(t.keys.map((k) => k.frame));
    const keys: { frame: number; value: unknown; ease?: string }[] = [];
    for (const k of t.keys) {
      if (k.frame < frame) keys.push(k);
      else if (k.frame === frame) {
        if (delta < 0 && at.has(frame + 1)) dropped += 1;
        else keys.push(k);
      } else {
        moved += 1;
        keys.push({ ...k, frame: k.frame + delta });
      }
    }
    for (const k of keys) last = Math.max(last, k.frame);
    ops.push({ op: "keys", target: t.target, prop: t.prop, replace: true, keys: keys.map((k) => (k.ease === undefined ? { frame: k.frame, value: k.value } : { frame: k.frame, value: k.value, ease: k.ease })) });
  }
  let next = duration;
  if (whole) next = Math.max(1, duration + delta);
  else if (delta > 0 && last >= duration) next = last + 1;
  if (next !== duration) ops.push({ op: "scene", set: { duration: next } });
  return { ops, moved, dropped, duration: next !== duration ? next : null };
}

/** One drawing's exposure on a cel track: shown from `from` until `to` (exclusive). */
export interface Hold {
  from: number;
  to: number;
  /** 1-based drawing number (cel index + 1). */
  drawing: number;
}

/**
 * Exposure bars for a `cel` track, like an exposure sheet: each drawing from
 * its key until the next key showing a different drawing (or the end of the
 * shot). Keys repeating the drawing before them continue its bar. The first
 * drawing shows from frame 0 (before its first key a track holds its first
 * value), and with `count` cels a value past the last shows the last, as the
 * stage does.
 */
export function celHolds(track: Track | null | undefined, duration: number, count = Infinity): Hold[] {
  if (!track || track.prop !== "cel") return [];
  const top = Math.max(0, count - 1);
  const out: Hold[] = [];
  for (const k of [...track.keys].sort((a, b) => a.frame - b.frame)) {
    if (k.frame >= duration) break;
    const drawing = Math.min(top, typeof k.value === "number" && Number.isFinite(k.value) ? Math.max(0, Math.floor(k.value)) : 0) + 1;
    const last = out[out.length - 1];
    if (last && last.drawing === drawing) continue;
    if (last) last.to = Math.max(last.from, k.frame);
    out.push({ from: last ? Math.max(0, k.frame) : 0, to: duration, drawing });
  }
  return out.filter((h) => h.to > h.from);
}
