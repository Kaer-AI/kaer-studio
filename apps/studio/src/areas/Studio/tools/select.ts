/**
 * Select tool (V): click / Shift-click / marquee selection, group entry by
 * double-click, and move / scale / rotate with a live DOM preview committed
 * as one `edit` on pointer-up.
 */
import { studio } from "../state";
import { handleCursor, handlePoint, selectionBox, selZone, type Handle, type NodeFrame, type SelBox } from "../stage/geometry";
import { nodesInBox, pickAt, resolvePick } from "../stage/hit";
import { about, apply, boxFrom, invert, mul, rotate, round, scale, scaleFactor, type Mat, type Pt } from "../stage/matrix";
import { patchStage, screenToFrame, stage } from "../stage/store";
import {
  clearPreview,
  commitTransforms,
  flushNudge,
  framesFor,
  movedBy,
  select,
  selection,
  setActiveGroup,
  showPreview,
} from "./actions";
import { startTextEdit } from "./text";
import type { PointerCtx, Tool } from "./types";

/** Rotate cursor (cursor art: black arrow with a white outline). */
export const ROTATE_CURSOR =
  `url("data:image/svg+xml,${encodeURIComponent(
    "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><g fill='none' stroke-linecap='round' stroke-linejoin='round'><path d='M6 15a7 7 0 1 0 2.5-9.2' stroke='white' stroke-width='4'/><path d='M6 15a7 7 0 1 0 2.5-9.2' stroke='black' stroke-width='1.6'/><path d='M8.8 2.6 8.4 6.1l3.5.5' stroke='white' stroke-width='4'/><path d='M8.8 2.6 8.4 6.1l3.5.5' stroke='black' stroke-width='1.6'/></g></svg>",
  )}") 12 12, crosshair`;

type Gesture =
  | { kind: "pending"; ids: string[]; click: string | null }
  | { kind: "move"; frames: NodeFrame[] }
  | { kind: "scale"; frames: NodeFrame[]; sel: SelBox; handle: Handle }
  | { kind: "rotate"; frames: NodeFrame[]; centre: Pt; a0: number; base: number; single: boolean }
  | { kind: "marquee"; base: string[] };

let g: Gesture | null = null;

function startTransform(kind: "scale" | "rotate", sel: SelBox, c: PointerCtx, handle: Handle): void {
  const frames = framesFor(selection());
  if (frames.length === 0) return;
  if (kind === "scale") {
    g = { kind, frames, sel, handle };
  } else {
    const single = frames.length === 1 && sel.single === frames[0].id;
    const centre = single ? apply(frames[0].ctm, frames[0].pivot) : apply(sel.mat, handlePoint(sel, { u: 0.5, v: 0.5 }));
    const base = single ? (Math.atan2(frames[0].ctm[1], frames[0].ctm[0]) * 180) / Math.PI : 0;
    g = { kind, frames, centre, a0: angle(centre, c.startFrame), base, single };
  }
  patchStage({ gesture: kind });
}

function angle(c: Pt, p: Pt): number {
  return (Math.atan2(p.y - c.y, p.x - c.x) * 180) / Math.PI;
}

function down(c: PointerCtx): boolean {
  flushNudge();
  const ids = selection();
  // Hit the box where it is drawn: a just-committed transform shows as a preview until its view lands.
  const sel = ids.length > 0 ? selectionBox(ids, stage.get().preview) : null;
  const zone = sel ? selZone(sel, c.screen) : null;
  if (sel && zone?.kind === "handle") {
    startTransform("scale", sel, c, zone.handle);
    return true;
  }
  if (sel && zone?.kind === "rotate") {
    startTransform("rotate", sel, c, zone.corner);
    return true;
  }
  let pick = pickAt(c.e.clientX, c.e.clientY);
  if (pick?.outside) {
    setActiveGroup(null);
    pick = resolvePick(pick.deep, null);
  }
  if (c.shift) {
    if (!pick) {
      g = { kind: "marquee", base: ids };
      return true;
    }
    const next = ids.includes(pick.id) ? ids.filter((x) => x !== pick.id) : [...ids, pick.id];
    select(next);
    g = next.includes(pick.id) ? { kind: "pending", ids: next, click: null } : null;
    return true;
  }
  if (zone?.kind === "inside" && (!pick || ids.includes(pick.id))) {
    g = { kind: "pending", ids, click: pick?.id ?? null };
    return true;
  }
  if (pick) {
    if (!ids.includes(pick.id)) select([pick.id]);
    const now = ids.includes(pick.id) ? ids : [pick.id];
    g = { kind: "pending", ids: now, click: pick.id };
    return true;
  }
  if (studio.get().activeGroup) setActiveGroup(null);
  select([]);
  g = { kind: "marquee", base: [] };
  return true;
}

function move(c: PointerCtx): void {
  if (!g) return;
  if (g.kind === "pending") {
    if (Math.hypot(c.screen.x - c.start.x, c.screen.y - c.start.y) < 3) return;
    const frames = framesFor(g.ids);
    if (frames.length === 0) {
      g = null;
      return;
    }
    g = { kind: "move", frames };
    patchStage({ gesture: "move" });
  }
  const cur = g;
  switch (cur.kind) {
    case "move": {
      let d = { x: c.frame.x - c.startFrame.x, y: c.frame.y - c.startFrame.y };
      if (c.shift) d = Math.abs(d.x) >= Math.abs(d.y) ? { x: d.x, y: 0 } : { x: 0, y: d.y };
      showPreview(cur.frames, movedBy(cur.frames, d));
      patchStage({ readout: { x: c.screen.x, y: c.screen.y, text: `${round(d.x, 1)}, ${round(d.y, 1)}` } });
      break;
    }
    case "scale":
      scaleStep(cur, c);
      break;
    case "rotate":
      rotateStep(cur, c);
      break;
    case "marquee": {
      const box = boxFrom(c.start, c.screen);
      patchStage({ marquee: box, gesture: "marquee" });
      const a = screenToFrame({ x: box.x, y: box.y });
      const b = screenToFrame({ x: box.x + box.w, y: box.y + box.h });
      const hits = nodesInBox(boxFrom(a, b));
      const base = cur.base;
      select(c.shift ? [...base, ...hits.filter((h) => !base.includes(h))] : hits);
      break;
    }
    default:
      break;
  }
}

function factor(q: number, a: number, h: number): number {
  const span = h - a;
  if (Math.abs(span) < 1e-9) return 1;
  const f = (q - a) / span;
  if (!Number.isFinite(f)) return 1;
  if (Math.abs(f) < 0.01) return f < 0 ? -0.01 : 0.01;
  return f;
}

function scaleStep(s: Extract<Gesture, { kind: "scale" }>, c: PointerCtx): void {
  const inv = invert(s.sel.mat);
  if (!inv) return;
  const q = apply(inv, c.frame);
  const h = s.handle;
  const hp = handlePoint(s.sel, h);
  const ap = c.alt ? handlePoint(s.sel, { u: 0.5, v: 0.5 }) : handlePoint(s.sel, { u: 1 - h.u, v: 1 - h.v });
  let fx = h.u === 0.5 ? 1 : factor(q.x, ap.x, hp.x);
  let fy = h.v === 0.5 ? 1 : factor(q.y, ap.y, hp.y);
  if (c.shift) {
    if (h.u !== 0.5 && h.v !== 0.5) {
      const m = Math.max(Math.abs(fx), Math.abs(fy));
      fx = Math.sign(fx) * m;
      fy = Math.sign(fy) * m;
    } else if (h.u === 0.5) fx = Math.abs(fy);
    else fy = Math.abs(fx);
  }
  const t = about(ap, scale(fx, fy));
  const next = new Map<string, Mat>();
  for (const f of s.frames) {
    if (s.sel.single === f.id) {
      next.set(f.id, mul(f.local, t));
    } else {
      const pinv = invert(f.parent);
      if (pinv) next.set(f.id, mul(pinv, mul(t, f.ctm)));
    }
  }
  showPreview(s.frames, next);
  const sf = scaleFactor(s.sel.mat);
  patchStage({ readout: { x: c.screen.x, y: c.screen.y, text: `${Math.round(Math.abs(s.sel.box.w * fx) * sf)} × ${Math.round(Math.abs(s.sel.box.h * fy) * sf)}` } });
}

function rotateStep(r: Extract<Gesture, { kind: "rotate" }>, c: PointerCtx): void {
  let delta = angle(r.centre, c.frame) - r.a0;
  if (c.shift) {
    if (r.single) delta = Math.round((r.base + delta) / 15) * 15 - r.base;
    else delta = Math.round(delta / 15) * 15;
  }
  const t = about(r.centre, rotate(delta));
  const next = new Map<string, Mat>();
  for (const f of r.frames) {
    const pinv = invert(f.parent);
    if (pinv) next.set(f.id, mul(pinv, mul(t, f.ctm)));
  }
  showPreview(r.frames, next);
  const shown = r.single ? r.frames[0].shown.rotate + delta : delta;
  patchStage({ readout: { x: c.screen.x, y: c.screen.y, text: `${round(((shown % 360) + 360) % 360, 1)}°` } });
}

function up(c: PointerCtx): void {
  const cur = g;
  g = null;
  patchStage({ gesture: null, readout: null, marquee: null });
  if (!cur) return;
  switch (cur.kind) {
    case "pending":
      if (cur.click && !c.shift && cur.ids.length > 1) select([cur.click]);
      break;
    case "move":
    case "scale":
    case "rotate": {
      const preview = stage.get().preview;
      if (!preview) return;
      const next = new Map<string, Mat>();
      for (const f of cur.frames) {
        const m = preview[f.id];
        const pinv = invert(f.parent);
        if (m && pinv) next.set(f.id, mul(pinv, m));
      }
      void commitTransforms(cur.frames, next, cur.kind);
      break;
    }
    default:
      break;
  }
}

function cancel(): void {
  if (g && (g.kind === "move" || g.kind === "scale" || g.kind === "rotate")) clearPreview(g.frames);
  g = null;
  patchStage({ gesture: null, readout: null, marquee: null });
}

function hover(c: PointerCtx): void {
  const ids = selection();
  const sel = ids.length > 0 ? selectionBox(ids, stage.get().preview) : null;
  const zone = sel ? selZone(sel, c.screen) : null;
  let cursor = "default";
  if (sel && zone?.kind === "handle") cursor = handleCursor(sel, zone.handle);
  else if (zone?.kind === "rotate") cursor = ROTATE_CURSOR;
  patchStage({ cursor });
  const pick = zone?.kind === "handle" || zone?.kind === "rotate" ? null : pickAt(c.e.clientX, c.e.clientY);
  const hoverId = pick?.id ?? null;
  studio.update((s) => (s.hover === hoverId ? s : { ...s, hover: hoverId }));
}

function dblclick(c: PointerCtx): void {
  const pick = pickAt(c.e.clientX, c.e.clientY);
  if (!pick) return;
  const nodes = studio.get().view?.scene.nodes ?? {};
  const n = nodes[pick.id];
  if (!n) return;
  if (n.type === "group") {
    setActiveGroup(pick.id);
    const inner = resolvePick(pick.deep, pick.id);
    select([inner.id]);
    return;
  }
  if (n.type === "text") startTextEdit(pick.id);
}

/** The Select tool. */
export const selectTool: Tool = {
  down,
  move,
  up,
  cancel,
  hover,
  dblclick,
  cursor: () => stage.get().cursor || "default",
  deactivate: () => {
    cancel();
    studio.update((s) => (s.hover === null ? s : { ...s, hover: null }));
  },
};
