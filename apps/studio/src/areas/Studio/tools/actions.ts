/**
 * Stage actions shared by tools and shortcuts: selection, transform commits
 * (one `edit` = one undo step), nudging, delete / duplicate / group /
 * ungroup, group entry, paint-layer targeting and the helpers that read ids
 * and revisions out of tool results.
 */
import { app, setSelection, shallowEqual, toast } from "../../../lib/store";
import { edit, ownCallsSettled, ownRev, studio, type SceneNode } from "../state";
import { chainOf, childrenOf, ctmOf, nodeFrame, parentCtmOf, parentOf, transformOps, type NodeFrame } from "../stage/geometry";
import { selectableAtLevel } from "../stage/hit";
import { applyVec, decomposeNode, invert, mul, translate, type Mat, type NodeTransform, type Pt } from "../stage/matrix";
import { artboard, cameraMat, patchStage, stage } from "../stage/store";
import { live, previewTransform, restoreAll } from "../stage/svgDom";

/* ------------------------------------------------------------ results */

/** Ids a tool result says it created (tolerant of shape). */
/** The top-level nodes a `library place` made (`roots`, else `root`, else the first created id). */
export function placedRoots(data: unknown): string[] {
  const d = data && typeof data === "object" ? (data as Record<string, unknown>) : {};
  if (Array.isArray(d.roots)) {
    const roots = d.roots.filter((x): x is string => typeof x === "string" && x !== "");
    if (roots.length > 0) return roots;
  }
  if (typeof d.root === "string" && d.root) return [d.root];
  return createdIds(data).slice(0, 1);
}

export function createdIds(data: unknown): string[] {
  const out: string[] = [];
  const push = (v: unknown) => {
    if (typeof v === "string" && v && !out.includes(v)) out.push(v);
    else if (v && typeof v === "object" && typeof (v as { id?: unknown }).id === "string") push((v as { id: string }).id);
  };
  if (!data || typeof data !== "object") return out;
  const d = data as Record<string, unknown>;
  for (const key of ["created", "ids", "nodes", "roots"]) {
    const v = d[key];
    if (Array.isArray(v)) v.forEach(push);
  }
  for (const key of ["id", "group", "node", "root"]) push(d[key]);
  return out;
}

/** The revision a tool result reports, if any. */
export function revOf(data: unknown): number | null {
  if (!data || typeof data !== "object") return null;
  const r = (data as { rev?: unknown }).rev;
  return typeof r === "number" && Number.isFinite(r) ? r : null;
}

/**
 * Resolves once this client's edits to the open scene have answered and the
 * stage shows them (see {@link ownRev}), so a call naming the view's rev does
 * not conflict with an edit of ours still on its way; gives up after `timeout` ms.
 */
export async function viewCaughtUp(timeout = 4000): Promise<void> {
  const until = performance.now() + timeout;
  let timer = 0;
  await Promise.race([ownCallsSettled(), new Promise<void>((resolve) => (timer = window.setTimeout(resolve, timeout)))]);
  window.clearTimeout(timer);
  const rev = ownRev();
  const shown = stage.get().shown?.rev ?? -1;
  if (rev === null || shown >= rev) return;
  await new Promise<void>((resolve) => afterView(rev, resolve, Math.max(0, until - performance.now())));
}

/**
 * Run `fn` once the stage shows a view at revision `rev` or later (or any
 * newer view when `rev` is unknown), images loaded; gives up after `timeout` ms.
 */
export function afterView(rev: number | null, fn: () => void, timeout = 4000): void {
  const start = stage.get().shown;
  if (rev !== null && start && start.rev >= rev) {
    fn();
    return;
  }
  let done = false;
  const finish = () => {
    if (done) return;
    done = true;
    off();
    window.clearTimeout(timer);
    fn();
  };
  const off = stage.subscribe(() => {
    const v = stage.get().shown;
    if (!v || v === start || (start && v.seq === start.seq)) return;
    if (rev === null || v.rev >= rev) finish();
  });
  const timer = window.setTimeout(finish, timeout);
}

/* ------------------------------------------------------------ previews */

/** A node's live preview: local → parent (DOM) and local → frame (overlay). */
interface PreviewEntry {
  token: number;
  local: Mat;
  frame: Mat;
}

/** Live previews by node id; each belongs to one gesture (its token). */
const previews = new Map<string, PreviewEntry>();
/** Gesture tokens, keyed by the frames snapshot the gesture works on. */
const tokens = new WeakMap<NodeFrame[], number>();
let lastToken = 0;

function tokenOf(frames: NodeFrame[]): number {
  let t = tokens.get(frames);
  if (t === undefined) {
    lastToken += 1;
    t = lastToken;
    tokens.set(frames, t);
  }
  return t;
}

/** Re-apply live previews when a newer view's DOM is mounted mid-gesture. */
let shownSeq: number | null = null;
stage.subscribe(() => {
  const v = stage.get().shown;
  const seq = v ? v.seq : null;
  if (seq === shownSeq) return;
  shownSeq = seq;
  const d = live.scene;
  if (d && previews.size > 0) for (const [id, p] of previews) previewTransform(d, id, p.local);
});

function publishPreview(): void {
  if (previews.size === 0) {
    patchStage({ preview: null });
    return;
  }
  const overlay: Record<string, Mat> = {};
  for (const [id, p] of previews) overlay[id] = p.frame;
  patchStage({ preview: overlay });
}

/**
 * Drop a gesture's live preview (DOM + overlay); without `frames`, every
 * preview. Previews of other gestures stay, re-applied to the DOM in case a
 * newer view was mounted meanwhile.
 */
export function clearPreview(frames?: NodeFrame[]): void {
  const d = live.scene;
  if (!frames) {
    previews.clear();
    if (d) restoreAll(d);
    publishPreview();
    return;
  }
  const token = tokenOf(frames);
  for (const [id, p] of [...previews]) {
    if (p.token !== token) continue;
    previews.delete(id);
    if (d) previewTransform(d, id, null);
  }
  if (d) for (const [id, p] of previews) previewTransform(d, id, p.local);
  publishPreview();
}

/* ------------------------------------------------------------ selection */

/** Current selection. */
export function selection(): string[] {
  return app.get().ui.selection;
}

/** Select ids (no-op when unchanged). */
export function select(ids: string[]): void {
  if (!shallowEqual(selection(), ids)) setSelection(ids);
}

/** Selected ids that are not inside another selected node (for batch ops). */
export function topSelection(ids: string[] = selection()): string[] {
  const set = new Set(ids);
  return ids.filter((id) => {
    let p = parentOf(id);
    while (p) {
      if (set.has(p)) return false;
      p = parentOf(p);
    }
    return true;
  });
}

/** Set the entered group (null = top level). */
export function setActiveGroup(id: string | null): void {
  studio.update((s) => (s.activeGroup === id ? s : { ...s, activeGroup: id }));
}

/** Select every node at the current level. */
export function selectAll(): void {
  select(selectableAtLevel());
}

/** Enter the selected group and select its children. Returns false when not a group. */
export function enterSelectedGroup(): boolean {
  const ids = selection();
  const n = ids.length === 1 ? nodeOfView(ids[0]) : null;
  if (!n || n.type !== "group") return false;
  setActiveGroup(n.id);
  select(childrenOf(n.id).filter((c) => nodeOfView(c)?.visible !== false));
  return true;
}

/** Escape on the stage: leave the group, else clear the selection. */
export function escapeStage(): boolean {
  const g = studio.get().activeGroup;
  if (g) {
    const up = parentOf(g);
    setActiveGroup(up && nodeOfView(up)?.type === "group" ? up : null);
    select([g]);
    return true;
  }
  if (selection().length > 0) {
    select([]);
    return true;
  }
  return false;
}

function nodeOfView(id: string): SceneNode | null {
  return studio.get().view?.scene.nodes?.[id] ?? null;
}

/** Parent for new nodes: the entered group when it still exists. */
export function newParent(): string | null {
  const g = studio.get().activeGroup;
  return g && nodeOfView(g)?.type === "group" ? g : null;
}

/* ------------------------------------------------------------ transforms */

/**
 * Transforms committed but not yet on screen: the committed local matrix
 * (and props) per node. Until the matching view is shown, new gestures
 * start from these instead of the stale view geometry, so a quick second
 * drag or nudge builds on the first instead of overwriting it.
 */
const pending = new Map<string, { token: number; local: Mat; shown: NodeTransform }>();

function dropPending(token: number): void {
  for (const [id, p] of [...pending]) if (p.token === token) pending.delete(id);
}

/**
 * Commit new local matrices for nodes as one `edit`. The DOM preview stays
 * until the matching view arrives (or is undone on failure).
 */
export async function commitTransforms(frames: NodeFrame[], next: Map<string, Mat>, verb: string): Promise<void> {
  const ops = transformOps(frames, next);
  if (ops.length === 0) {
    clearPreview(frames);
    return;
  }
  const token = tokenOf(frames);
  for (const f of frames) {
    const m = next.get(f.id);
    if (m) pending.set(f.id, { token, local: m, shown: decomposeNode(m, f.pivot, f.shown) });
  }
  const names = frames.map((f) => f.node.name || f.id);
  const message = `${verb} ${names.length === 1 ? names[0] : `${names.length} layers`}`;
  const res = await edit(ops, message);
  if (!res) {
    dropPending(token);
    clearPreview(frames);
    return;
  }
  afterView(revOf(res.data), () => {
    dropPending(token);
    clearPreview(frames);
  });
}

/** Apply a preview: local matrices to the DOM, frame matrices to the overlay. */
export function showPreview(frames: NodeFrame[], next: Map<string, Mat>): void {
  const d = live.scene;
  const token = tokenOf(frames);
  for (const f of frames) {
    const m = next.get(f.id);
    if (!m) continue;
    if (d) previewTransform(d, f.id, m);
    previews.set(f.id, { token, local: m, frame: mul(f.parent, m) });
  }
  publishPreview();
}

/** Snapshot frames for the transformable nodes of a selection. */
export function framesFor(ids: string[]): NodeFrame[] {
  const out: NodeFrame[] = [];
  for (const id of topSelection(ids)) {
    const n = nodeOfView(id);
    if (!n || n.locked) continue;
    const f = gestureFrame(id);
    if (f) out.push(f);
  }
  return out;
}

function hasPending(id: string): boolean {
  if (pending.size === 0) return false;
  return chainOf(id).some((x) => pending.has(x));
}

/** A node's frame, with committed-but-unshown transforms of it and its ancestors applied. */
function gestureFrame(id: string): NodeFrame | null {
  const f = nodeFrame(id);
  if (!f || !hasPending(id)) return f;
  const parent = correctedParent(id);
  const ctm = correctedCtm(id);
  const inv = parent ? invert(parent) : null;
  if (!parent || !ctm || !inv) return f;
  const local = mul(inv, ctm);
  const shown = pending.get(id)?.shown ?? decomposeNode(local, f.pivot, f.shown);
  return { ...f, ctm, parent, local, shown };
}

/** Parent → frame matrix of a node, corrected for pending ancestors. */
function correctedParent(id: string, depth = 0): Mat | null {
  const parent = parentOf(id);
  if (parent && depth < 64 && hasPending(parent)) return correctedCtm(parent, depth + 1);
  return parentCtmOf(id);
}

/** Local → frame matrix of a node, corrected for pending transforms. */
function correctedCtm(id: string, depth = 0): Mat | null {
  const parent = correctedParent(id, depth);
  if (!parent) return null;
  const p = pending.get(id);
  if (p) return mul(parent, p.local);
  const ctm = ctmOf(id);
  const pc = parentCtmOf(id);
  const pinv = pc ? invert(pc) : null;
  if (!ctm || !pinv) return null;
  return mul(parent, mul(pinv, ctm));
}

/** Local matrices after moving every frame by a frame-space delta. */
export function movedBy(frames: NodeFrame[], d: Pt): Map<string, Mat> {
  const next = new Map<string, Mat>();
  for (const f of frames) {
    const inv = invert(f.parent);
    if (!inv) continue;
    const pd = applyVec(inv, d);
    next.set(f.id, mul(translate(pd.x, pd.y), f.local));
  }
  return next;
}

/* ------------------------------------------------------------ nudge */

const nudgeState: { frames: NodeFrame[]; d: Pt; timer: number | undefined; key: string } = { frames: [], d: { x: 0, y: 0 }, timer: undefined, key: "" };

/** Arrow-key nudge by scene px (world); bursts are debounced into one edit. */
export function nudge(wx: number, wy: number): void {
  const { x: dx, y: dy } = applyVec(cameraMat(), { x: wx, y: wy });
  const ids = selection();
  if (ids.length === 0) return;
  const key = ids.join("|");
  if (nudgeState.key !== key || nudgeState.frames.length === 0) {
    flushNudge();
    nudgeState.frames = framesFor(ids);
    nudgeState.d = { x: 0, y: 0 };
    nudgeState.key = key;
  }
  if (nudgeState.frames.length === 0) return;
  nudgeState.d = { x: nudgeState.d.x + dx, y: nudgeState.d.y + dy };
  showPreview(nudgeState.frames, movedBy(nudgeState.frames, nudgeState.d));
  window.clearTimeout(nudgeState.timer);
  nudgeState.timer = window.setTimeout(flushNudge, 400);
}

/** Commit a pending nudge now. */
export function flushNudge(): void {
  window.clearTimeout(nudgeState.timer);
  nudgeState.timer = undefined;
  const { frames, d } = nudgeState;
  nudgeState.frames = [];
  nudgeState.key = "";
  if (frames.length === 0 || (d.x === 0 && d.y === 0)) return;
  void commitTransforms(frames, movedBy(frames, d), "nudge");
}

/* ------------------------------------------------------------ node ops */

/** Delete the selection. */
export async function deleteSelection(): Promise<void> {
  const ids = topSelection().filter((id) => !nodeOfView(id)?.locked);
  if (ids.length === 0) return;
  const res = await edit([{ op: "delete", targets: ids }], `Delete ${ids.length === 1 ? nodeOfView(ids[0])?.name ?? ids[0] : `${ids.length} layers`}`);
  if (res) select([]);
}

/** Duplicate the selection (offset 16 px) and select the copies. */
export async function duplicateSelection(): Promise<void> {
  const ids = topSelection();
  if (ids.length === 0) return;
  const res = await edit(
    ids.map((target) => ({ op: "duplicate", target, dx: 16, dy: 16 })),
    `Duplicate ${ids.length === 1 ? nodeOfView(ids[0])?.name ?? ids[0] : `${ids.length} layers`}`,
  );
  const made = res ? createdIds(res.data) : [];
  if (made.length > 0) select(made);
}

/** Group the selection. */
export async function groupSelection(): Promise<void> {
  const ids = topSelection();
  if (ids.length === 0) return;
  const res = await edit([{ op: "group", targets: ids, name: nextName("Group") }], `Group ${ids.length} layers`);
  const made = res ? createdIds(res.data) : [];
  if (made.length > 0) select([made[0]]);
}

/** Ungroup selected groups and select their former children. */
export async function ungroupSelection(): Promise<void> {
  const groups = topSelection().filter((id) => nodeOfView(id)?.type === "group");
  if (groups.length === 0) return;
  const kids = groups.flatMap((g) => childrenOf(g));
  const res = await edit(
    groups.map((target) => ({ op: "ungroup", target })),
    `ungroup ${groups.length === 1 ? nodeOfView(groups[0])?.name ?? groups[0] : `${groups.length} groups`}`,
  );
  if (res) {
    if (groups.includes(studio.get().activeGroup ?? "")) setActiveGroup(null);
    afterView(revOf(res.data), () => {
      const nodes = studio.get().view?.scene.nodes ?? {};
      select(kids.filter((k) => k in nodes));
    });
  }
}

/* ------------------------------------------------------------ paint layers */

/** The paint layer the brush, eraser and fill paint on: the selected one. */
export function paintTarget(): string | null {
  for (const id of selection()) if (nodeOfView(id)?.type === "paint") return id;
  return null;
}

/**
 * Paint on `id`. Already selected (line and colour picked together for
 * frame-by-frame), it moves to the front so the selection stays: Shift+N
 * still adds a cel to each. Otherwise it becomes the selection.
 */
export function setPaintTarget(id: string): void {
  const sel = selection();
  select(sel.includes(id) ? [id, ...sel.filter((s) => s !== id)] : [id]);
}

/** Every selected paint layer, in selection order. */
export function paintTargets(): string[] {
  return selection().filter((id) => nodeOfView(id)?.type === "paint");
}

/** Paint layers of the scene, top of the stack first. */
export function paintLayers(): SceneNode[] {
  const view = studio.get().view;
  if (!view) return [];
  const out: SceneNode[] = [];
  const walk = (ids: string[]) => {
    for (let i = ids.length - 1; i >= 0; i -= 1) {
      const n = view.scene.nodes?.[ids[i]];
      if (!n) continue;
      if (n.type === "paint") out.push(n);
      if (n.type === "group") walk(n.children ?? []);
    }
  };
  walk(view.scene.roots ?? []);
  return out;
}

/**
 * "<base> N" for a new layer ("Ellipse 3", "Ink 2"): one past the highest
 * number on a "<base> N" name in the scene, so layers made one after another
 * read apart in Layers and the timeline.
 */
export function nextName(base: string): string {
  const nodes = studio.get().view?.scene.nodes ?? {};
  const prefix = `${base} `;
  let max = 0;
  for (const n of Object.values(nodes)) {
    const name = n?.name ?? "";
    if (!name.startsWith(prefix)) continue;
    const rest = name.slice(prefix.length);
    if (/^\d{1,6}$/.test(rest)) max = Math.max(max, Number(rest));
  }
  return `${base} ${max + 1}`;
}

/**
 * The line-art group the Ink tool adds strokes to: the one selected node when
 * it is a group of paths only (what Ink makes), else null (a new group).
 */
export function lineArtTarget(): string | null {
  const sel = selection();
  if (sel.length !== 1) return null;
  const n = nodeOfView(sel[0]);
  const kids = n?.type === "group" ? n.children ?? [] : [];
  if (kids.length === 0) return null;
  return kids.every((k) => nodeOfView(k)?.type === "path") ? sel[0] : null;
}

/** "Paint N" for a new paint layer: one past the paint layers here, skipping names in use. */
export function nextPaintName(): string {
  const layers = paintLayers();
  const used = new Set(layers.map((n) => n.name));
  let n = layers.length + 1;
  while (used.has(`Paint ${n}`)) n += 1;
  return `Paint ${n}`;
}

/** Create a scene-size paint layer on top (or in the entered group) and select it. */
export async function createPaintLayer(): Promise<string | null> {
  const { w, h } = artboard();
  const name = nextPaintName();
  const parent = newParent();
  const op: Record<string, unknown> = { op: "create", node: { type: "paint", name, w: Math.round(w), h: Math.round(h) } };
  if (parent) op.parent = parent;
  const res = await edit([op], `Add paint layer ${name}`);
  const id = res ? createdIds(res.data)[0] ?? null : null;
  if (id) {
    select([id]);
    toast(`${name} added — paint away`, { tone: "ok", duration: 1800 });
  }
  patchStage({ paintOffer: null });
  return id;
}

/** True while the stage is mid-gesture (keyboard shortcuts wait). */
export function busy(): boolean {
  const s = stage.get();
  return s.gesture !== null || s.text !== null;
}
