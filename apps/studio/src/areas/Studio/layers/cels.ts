/**
 * Paint cels (drawings) for frame-by-frame animation. A paint layer holds its
 * drawings in `cels` and shows one by index (`cel`, which animates in steps:
 * each key holds until the next). A new cel is one `edit` that appends it and
 * shows it from a frame on, so earlier frames keep their drawing and later
 * keys keep theirs.
 */
import { findTrack, type EditOp } from "../inspect/anim";
import { patchStudio, studio, tool, type SceneDoc, type SceneNode } from "../state";
import { toast } from "../../../lib/store";
import { afterView, revOf, viewCaughtUp } from "../tools/actions";
import { holdPaint, paintSettled } from "../tools/paint";

/** A stored cel: its id and tile hashes (kept as the server sent them). */
export interface CelData {
  id: string;
  tiles?: Record<string, unknown>;
}

/** The layer's cels (empty for anything that isn't a paint layer). */
export function celsOf(node: SceneNode | null | undefined): CelData[] {
  if (!node || node.type !== "paint" || !Array.isArray(node.cels)) return [];
  return (node.cels as unknown[]).filter((c): c is CelData => typeof c === "object" && c !== null && typeof (c as CelData).id === "string");
}

/** Index of the cel a paint layer shows at `frame` (keys hold until the next one). */
export function celAt(doc: SceneDoc | null | undefined, node: SceneNode, frame: number): number {
  const count = celsOf(node).length;
  let v: unknown = node.cel;
  const t = findTrack(doc, node.id, "cel");
  if (t && t.keys.length > 0) {
    v = t.keys[0].value;
    for (const k of t.keys) {
      if (k.frame > frame) break;
      v = k.value;
    }
  }
  const n = typeof v === "number" && Number.isFinite(v) ? Math.floor(v) : 0;
  return Math.max(0, Math.min(Math.max(0, count - 1), n));
}

/**
 * Frames to ghost for onion skin at `frame`, nearest first: up to `before`
 * earlier and `after` later. On a paint layer with `cel` keys these are where
 * the neighbouring drawings start, so holds (on twos, on threes) ghost real
 * neighbours, not the same drawing again; otherwise the frames either side.
 * Frames outside 0..`last` are left out.
 */
export function onionGhosts(doc: SceneDoc | null | undefined, node: SceneNode | null | undefined, frame: number, last: number, before = 1, after = 1): { prev: number[]; next: number[] } {
  const ok = (f: number) => f >= 0 && f <= last;
  const t = node && node.type === "paint" ? findTrack(doc, node.id, "cel") : undefined;
  if (!node || !t || t.keys.length === 0) {
    const prev: number[] = [];
    const next: number[] = [];
    for (let i = 1; i <= before; i += 1) if (ok(frame - i)) prev.push(frame - i);
    for (let i = 1; i <= after; i += 1) if (ok(frame + i)) next.push(frame + i);
    return { prev, next };
  }
  const count = celsOf(node).length;
  const index = (v: unknown) => Math.max(0, Math.min(Math.max(0, count - 1), typeof v === "number" && Number.isFinite(v) ? Math.floor(v) : 0));
  // Runs of one drawing: a key repeating the drawing before it continues the run.
  const runs: { start: number; drawing: number }[] = [];
  for (const k of [...t.keys].sort((a, b) => a.frame - b.frame)) {
    const d = index(k.value);
    if (runs.length > 0 && runs[runs.length - 1].drawing === d) continue;
    runs.push({ start: k.frame, drawing: d });
  }
  // The run on screen (before the first key, the first drawing shows).
  let cur = 0;
  runs.forEach((r, i) => {
    if (r.start <= frame) cur = i;
  });
  // A run showing the drawing on screen again (A B A) would ghost it over itself.
  const shown = runs[cur]?.drawing;
  const ghost = (r: { start: number; drawing: number }) => ok(r.start) && r.drawing !== shown;
  const prev: number[] = [];
  const next: number[] = [];
  for (let i = cur - 1; i >= 0 && prev.length < before; i -= 1) if (ghost(runs[i])) prev.push(runs[i].start);
  for (let i = cur + 1; i < runs.length && next.length < after; i += 1) if (ghost(runs[i])) next.push(runs[i].start);
  return { prev, next };
}

/** The nearest drawing either side ({@link onionGhosts} with one each). */
export function onionFrames(doc: SceneDoc | null | undefined, node: SceneNode | null | undefined, frame: number, last: number): { prev: number | null; next: number | null } {
  const g = onionGhosts(doc, node, frame, last, 1, 1);
  return { prev: g.prev[0] ?? null, next: g.next[0] ?? null };
}

/** The first unused id after the existing cels (c2, c3, …), like the paint tool's. */
export function newCelId(cels: readonly CelData[]): string {
  const used = new Set(cels.map((c) => c.id));
  let n = cels.length + 1;
  while (used.has(`c${n}`)) n += 1;
  return `c${n}`;
}

/**
 * `edit` ops that show drawing `index` on paint layer `node` from `frame` on
 * and keep what the frames before it show. On a shot: a key at `frame`, plus
 * a key at 0 holding the drawing shown until now when no key comes before
 * `frame` (before its first key a track holds its first value, so a new
 * first key would change those frames too). At frame 0 without keys, or on a
 * still, the layer's own `cel`.
 */
export function showCelOps(doc: SceneDoc | null | undefined, node: SceneNode, frame: number, index: number): EditOp[] {
  const track = findTrack(doc, node.id, "cel");
  const shown = celAt(doc, node, frame);
  if (track && track.keys.length > 0) {
    const first = Math.min(...track.keys.map((k) => k.frame));
    if (frame > 0 && first > frame) return [{ op: "keys", target: node.id, prop: track.prop, keys: [{ frame: 0, value: shown }, { frame, value: index }] }];
    return [{ op: "key", target: node.id, prop: track.prop, frame, value: index }];
  }
  if (frame > 0 && doc?.kind === "shot") return [{ op: "keys", target: node.id, prop: "cel", keys: [{ frame: 0, value: shown }, { frame, value: index }] }];
  return [{ op: "update", target: node.id, set: { cel: index } }];
}

/**
 * `edit` ops that add a cel to `node` and show it from `frame` on: empty, or a
 * copy of the drawing shown there (`copy`). Earlier frames keep their drawing
 * ({@link showCelOps}).
 */
export function newCelOps(doc: SceneDoc | null | undefined, node: SceneNode, frame: number, copy = false): EditOp[] {
  const cels = celsOf(node);
  const id = newCelId(cels);
  const source = cels[celAt(doc, node, frame)];
  const cel: CelData = copy && source ? { ...source, id } : { id };
  const set: Record<string, unknown> = { cels: [...cels, cel] };
  const show = showCelOps(doc, node, frame, cels.length);
  // Showing it is a change of the layer's own `cel`: one update.
  const only = show.length === 1 && show[0].op === "update" ? (show[0].set as Record<string, unknown>) : null;
  if (only) return [{ op: "update", target: node.id, set: { ...set, ...only } }];
  return [{ op: "update", target: node.id, set }, ...show];
}

/** The cel request waiting in the queue (a double press adds one cel, not two). */
let pending: string | null = null;

/**
 * Add a cel to paint layer `id` at the current frame (one undo step); see
 * {@link addCels}.
 */
export function addCel(id: string, copy = false): Promise<boolean> {
  return addCels([id], copy);
}

/**
 * Add a cel to each paint layer in `ids` at the current frame, all in one
 * `edit` (one undo step): line and colour layers selected together stay in
 * step. Requests queue in order with strokes: one made while strokes or
 * another cel are still landing runs after them, at the frame that was on
 * screen when it was made. The call names the view's rev, so a layer someone
 * painted on meanwhile is never overwritten: the person gets a conflict and
 * tries again on the fresh view.
 */
export function addCels(ids: readonly string[], copy = false): Promise<boolean> {
  if (ids.length === 0) return Promise.resolve(false);
  // The frame on screen when asked: the playhead may move on before it runs.
  const frame = studio.get().frame;
  const key = `${ids.join(",")}@${frame}${copy ? "+copy" : ""}`;
  if (pending === key) return Promise.resolve(false);
  pending = key;
  return holdPaint(() => addCelsAt(ids, frame, copy)).finally(() => {
    if (pending === key) pending = null;
  });
}

async function addCelsAt(ids: readonly string[], frame: number, copy: boolean): Promise<boolean> {
  // Strokes asked for earlier land first, on the cel they started on; the
  // view must show our other edits too, or naming its rev would conflict.
  await paintSettled();
  await viewCaughtUp();
  const s = studio.get();
  const view = s.view;
  if (!view) return false;
  const nodes = ids.map((id) => view.scene.nodes[id]).filter((n): n is SceneNode => !!n && n.type === "paint");
  if (nodes.length === 0) return false;
  const ops = nodes.flatMap((n) => newCelOps(view.scene, n, frame, copy));
  const verb = copy ? "Copy drawing to" : "New";
  const what = nodes.length === 1 ? `${verb} cel ${celsOf(nodes[0]).length + 1}` : `${verb} cels on ${nodes.length} layers`;
  const r = await tool("edit", { ops, message: `${what} at frame ${frame}`, expect_rev: view.rev });
  if (!r) return false;
  // What runs next (a queued stroke or cel) works on the view that has this cel.
  await new Promise<void>((resolve) => afterView(revOf(r.data), resolve));
  if (view.scene.kind === "shot" && !s.timeline.onion) {
    toast(`${what} from frame ${frame}`, {
      action: { label: "Show onion skin", run: () => patchStudio((x) => ({ timeline: { ...x.timeline, onion: true } })) },
    });
  }
  return true;
}
