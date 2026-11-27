/**
 * Vector drawing tools: Pen (P) commits a `path`, Rect (R) and Ellipse (O)
 * commit shapes, each as one `edit create` in the entered group or at the top
 * level. Styles come from the Studio shape options and current colour.
 */
import { edit, noteColorUsed, studio } from "../state";
import { apply, round, type Box, type Pt } from "../stage/matrix";
import { frameToParent, parentSpace, patchStage, stage, viewport, type PenAnchor } from "../stage/store";
import { createdIds, newParent, nextName, select } from "./actions";
import type { Tool } from "./types";

/* ------------------------------------------------------------ style */

/** Fill / stroke props for a new shape from the options. */
export function shapeStyle(kind: "rect" | "ellipse" | "path"): Record<string, unknown> {
  const s = studio.get();
  const sh = s.shape;
  const out: Record<string, unknown> = {};
  const stroke = sh.strokeWidth > 0;
  if (sh.filled) out.fill = s.color;
  else out.fill = "none";
  if (stroke) out.stroke = { color: sh.stroke, width: sh.strokeWidth };
  if (!sh.filled && !stroke) {
    // Never create something invisible.
    if (kind === "path") out.stroke = { color: s.color, width: 2 };
    else out.fill = s.color;
  }
  if (out.fill === s.color || (out.stroke as { color?: string } | undefined)?.color === s.color) noteColorUsed(s.color);
  return out;
}

async function create(node: Record<string, unknown>, parent: string | null, message: string): Promise<void> {
  const op: Record<string, unknown> = { op: "create", node };
  if (parent) op.parent = parent;
  const res = await edit([op], message);
  const made = res ? createdIds(res.data) : [];
  if (made.length > 0) select([made[0]]);
}

/* ------------------------------------------------------------ rect / ellipse */

let shape: { kind: "rect" | "ellipse"; parent: string | null; start: Pt; box: Box } | null = null;

function shapeBox(start: Pt, cur: Pt, shift: boolean, alt: boolean): Box {
  let dx = cur.x - start.x;
  let dy = cur.y - start.y;
  if (shift) {
    const m = Math.max(Math.abs(dx), Math.abs(dy));
    dx = (dx < 0 ? -1 : 1) * m;
    dy = (dy < 0 ? -1 : 1) * m;
  }
  if (alt) return { x: start.x - Math.abs(dx), y: start.y - Math.abs(dy), w: Math.abs(dx) * 2, h: Math.abs(dy) * 2 };
  return { x: Math.min(start.x, start.x + dx), y: Math.min(start.y, start.y + dy), w: Math.abs(dx), h: Math.abs(dy) };
}

function shapeTool(kind: "rect" | "ellipse"): Tool {
  return {
    down(c) {
      const parent = newParent();
      const start = frameToParent(c.frame, parent);
      shape = { kind, parent, start, box: { x: start.x, y: start.y, w: 0, h: 0 } };
      patchStage({ gesture: "draw", draft: { kind, parent: parentSpace(parent), box: shape.box } });
      return true;
    },
    move(c) {
      if (!shape) return;
      const cur = frameToParent(c.frame, shape.parent);
      shape.box = shapeBox(shape.start, cur, c.shift, c.alt);
      patchStage({
        draft: { kind, parent: parentSpace(shape.parent), box: shape.box },
        readout: { x: c.screen.x, y: c.screen.y, text: `${Math.round(shape.box.w)} × ${Math.round(shape.box.h)}` },
      });
    },
    up(c) {
      const s = shape;
      shape = null;
      patchStage({ gesture: null, draft: null, readout: null });
      if (!s) return;
      const dragged = Math.hypot(c.screen.x - c.start.x, c.screen.y - c.start.y) >= 3;
      const b = dragged ? s.box : { x: s.start.x, y: s.start.y, w: 100, h: 100 };
      if (b.w < 0.5 || b.h < 0.5) return;
      const style = shapeStyle(kind);
      if (kind === "rect") {
        void create({ type: "rect", name: nextName("Rectangle"), x: round(b.x), y: round(b.y), w: round(b.w), h: round(b.h), ...style }, s.parent, "add rectangle");
      } else {
        void create(
          { type: "ellipse", name: nextName("Ellipse"), x: round(b.x + b.w / 2), y: round(b.y + b.h / 2), rx: round(b.w / 2), ry: round(b.h / 2), ...style },
          s.parent,
          "add ellipse",
        );
      }
    },
    cancel() {
      shape = null;
      patchStage({ gesture: null, draft: null, readout: null });
    },
    cursor: () => "crosshair",
  };
}

export const rectTool = shapeTool("rect");
export const ellipseTool = shapeTool("ellipse");

/* ------------------------------------------------------------ pen */

const pen: { anchors: PenAnchor[]; parent: string | null; dragging: boolean; hover: Pt | null } = { anchors: [], parent: null, dragging: false, hover: null };

function penDraft(closing = false): void {
  if (pen.anchors.length === 0) {
    patchStage({ draft: null });
    return;
  }
  patchStage({ draft: { kind: "pen", parent: parentSpace(pen.parent), anchors: pen.anchors.slice(), hover: pen.hover, dragging: pen.dragging, closing } });
}

/** Snap `p` to 45° steps around `from`. */
function snap45(from: Pt, p: Pt): Pt {
  const dx = p.x - from.x;
  const dy = p.y - from.y;
  const len = Math.hypot(dx, dy);
  const a = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
  return { x: from.x + Math.cos(a) * len, y: from.y + Math.sin(a) * len };
}

/** Screen distance between two parent-space points. */
function screenDist(a: Pt, b: Pt): number {
  const m = parentSpace(pen.parent);
  const pa = apply(m, a);
  const pb = apply(m, b);
  return Math.hypot(pa.x - pb.x, pa.y - pb.y) * viewport().zoom;
}

function mirror(a: PenAnchor): Pt | null {
  return a.out ? { x: 2 * a.x - a.out.x, y: 2 * a.y - a.out.y } : null;
}

/** SVG path data for anchors, relative to `o`. */
export function penPath(anchors: PenAnchor[], closed: boolean, o: Pt = { x: 0, y: 0 }): string {
  if (anchors.length === 0) return "";
  const f = (p: Pt) => `${round(p.x - o.x)} ${round(p.y - o.y)}`;
  const seg = (a: PenAnchor, b: PenAnchor) => {
    const c1 = a.out;
    const c2 = mirror(b);
    if (!c1 && !c2) return `L${f(b)}`;
    return `C${f(c1 ?? a)} ${f(c2 ?? b)} ${f(b)}`;
  };
  let d = `M${f(anchors[0])}`;
  for (let i = 1; i < anchors.length; i += 1) d += seg(anchors[i - 1], anchors[i]);
  if (closed && anchors.length > 2) d += `${seg(anchors[anchors.length - 1], anchors[0])}Z`;
  return d;
}

function penFinish(closed: boolean): void {
  const anchors = pen.anchors;
  const parent = pen.parent;
  pen.anchors = [];
  pen.dragging = false;
  pen.hover = null;
  patchStage({ draft: null, gesture: null });
  if (anchors.length < 2) return;
  const o = { x: anchors[0].x, y: anchors[0].y };
  const node = { type: "path", name: nextName("Path"), x: round(o.x), y: round(o.y), d: penPath(anchors, closed, { x: round(o.x), y: round(o.y) }), ...shapeStyle("path") };
  void create(node, parent, "add path");
}

function penCancel(): void {
  pen.anchors = [];
  pen.dragging = false;
  pen.hover = null;
  patchStage({ draft: null, gesture: null });
}

export const penTool: Tool = {
  down(c) {
    if (pen.anchors.length === 0) pen.parent = newParent();
    let p = frameToParent(c.frame, pen.parent);
    const last = pen.anchors[pen.anchors.length - 1];
    if (pen.anchors.length >= 2 && screenDist(p, pen.anchors[0]) <= 8) {
      penFinish(true);
      return false;
    }
    if (last && c.shift) p = snap45(last, p);
    if (last && screenDist(p, last) < 2) return false;
    pen.anchors.push({ x: p.x, y: p.y, out: null });
    pen.dragging = true;
    patchStage({ gesture: "draw" });
    penDraft();
    return true;
  },
  move(c) {
    const a = pen.anchors[pen.anchors.length - 1];
    if (!a || !pen.dragging) return;
    const p = frameToParent(c.frame, pen.parent);
    a.out = screenDist(p, a) > 2 ? p : null;
    penDraft();
  },
  up() {
    pen.dragging = false;
    penDraft();
  },
  hover(c) {
    if (pen.anchors.length === 0) return;
    let p = frameToParent(c.frame, pen.parent);
    const last = pen.anchors[pen.anchors.length - 1];
    if (c.shift) p = snap45(last, p);
    pen.hover = p;
    penDraft(pen.anchors.length >= 2 && screenDist(p, pen.anchors[0]) <= 8);
  },
  dblclick() {
    penFinish(false);
  },
  key(e) {
    if (pen.anchors.length === 0) return false;
    if (e.key === "Enter") {
      penFinish(false);
      return true;
    }
    if (e.key === "Escape") {
      penCancel();
      return true;
    }
    if (e.key === "Backspace" || e.key === "Delete") {
      pen.anchors.pop();
      if (pen.anchors.length === 0) penCancel();
      else penDraft();
      return true;
    }
    return false;
  },
  cancel() {
    pen.dragging = false;
  },
  cursor: () => "crosshair",
  deactivate() {
    if (pen.anchors.length >= 2) penFinish(false);
    else penCancel();
  },
};

/** True while the pen has an unfinished path. */
export function penActive(): boolean {
  return pen.anchors.length > 0 || stage.get().draft?.kind === "pen";
}
