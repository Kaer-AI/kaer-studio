/**
 * Pressure tools: Ink (I) → `draw {ink}` vector line art; Brush (B) and
 * Eraser (E) → `paint {strokes}` on the selected paint layer with a live
 * canvas preview; Fill (G) → `paint {fills}`. Strokes use coalesced pointer
 * samples, are simplified, and are sent in scene (world) px.
 */
import { noteColorUsed, studio, tool } from "../state";
import { setSequencer } from "../../../lib/sequence";
import { addSamples, beginStroke, cancelStroke, clearPending, endStroke } from "../stage/brushCanvas";
import { apply, invert, scaleFactor, type Mat, type Pt } from "../stage/matrix";
import { cameraMat, dom, editable, patchStage, stage, viewport } from "../stage/store";
import { chainOf, parentCtmOf } from "../stage/geometry";
import { afterView, lineArtTarget, newParent, nextName, paintTarget, revOf, select, selection } from "./actions";
import { roundPoint, simplify, wirePoint, type StrokePoint } from "./simplify";
import { Stabilizer } from "./stabilize";
import type { PointerCtx, Sample, Tool } from "./types";

/* ------------------------------------------------------------ sampling */

interface Mapper {
  /** screen → world */
  toWorld(s: Sample): StrokePoint;
  /** screen → frame */
  toFrame(s: Sample): Pt;
  /** world px per screen px */
  worldPerScreen: number;
  /** screen px per world px */
  screenPerWorld: number;
  /**
   * The playhead frame when the stroke began (picks the cel and layer pose):
   * the frame the person is on, even while the stage still loads it after a
   * quick step, so a stroke right after "New cel" lands on the new cel.
   */
  frame: number;
}

/**
 * World → frame matrix for a layer: the camera of its top-level ancestor
 * (parallax included). The engine maps paint points through the layer's
 * world transform without a camera, so world = inv(camera) · frame.
 */
function layerCamera(layer: string): Mat {
  const chain = chainOf(layer);
  const root = chain[chain.length - 1];
  return (root ? parentCtmOf(root) : null) ?? cameraMat();
}

/** Freeze the screen → world mapping for one stroke (on `layer`, else top level at parallax 1). */
function mapper(layer?: string): Mapper {
  const v = viewport();
  const st = studio.get();
  const cam: Mat = layer ? layerCamera(layer) : cameraMat();
  const inv = invert(cam);
  const cs = scaleFactor(cam) || 1;
  return {
    toFrame: (s) => ({ x: (s.x - v.x) / v.zoom, y: (s.y - v.y) / v.zoom }),
    toWorld: (s) => {
      const f = { x: (s.x - v.x) / v.zoom, y: (s.y - v.y) / v.zoom };
      const w = inv ? apply(inv, f) : f;
      return [w.x, w.y, clampP(s.p)];
    },
    worldPerScreen: 1 / (v.zoom * cs),
    screenPerWorld: v.zoom * cs,
    frame: st.frame,
  };
}

/** Pressure for the wire: 0.05–1, or −1 when the pointer had none. */
function clampP(p: number): number {
  return Number.isFinite(p) && p >= 0 ? Math.max(0.05, Math.min(1, p)) : -1;
}

/**
 * Paint and ink calls in flight. Their previews clear once all of them are on
 * screen; `paintSettled` waits for the same moment (a new cel must not race a
 * stroke still landing on the old one).
 */
let inflight = 0;
let maxRev: number | null = null;
/** A call in this batch changed the scene: wait for the view that shows it. */
let landed = false;
const clears = new Set<() => void>();
let waiters: (() => void)[] = [];
/** Paint calls waiting at the gate (their previews must stay up). */
let queued = 0;
/** Paint calls go out after this settles: a new cel being added. */
let gate: Promise<unknown> = Promise.resolve();

/**
 * Queue `fn` (adding a cel) in order with paint calls: it runs after the paint
 * calls and cels asked for before it, and paint calls asked for after it wait
 * for it, so a stroke drawn right after "New cel" lands on the new cel.
 */
export function holdPaint<T>(fn: () => Promise<T>): Promise<T> {
  const run = gate.then(fn);
  gate = run.catch(() => undefined);
  return run;
}

// Undo, redo and frame inserts queue behind strokes and cels: they run once
// everything asked for before them has landed and the stage shows it.
setSequencer((fn) => holdPaint(async () => {
  await paintSettled();
  return fn();
}));

/** Send a paint call once no new cel is being added; counted in flight from then on. */
function sendPaint(args: Record<string, unknown>) {
  queued += 1;
  return gate.then(() => {
    queued -= 1;
    inflight += 1;
    return tool("paint", args);
  });
}

function settle(rev: number | null, clear: () => void): void {
  if (rev !== null) maxRev = maxRev === null ? rev : Math.max(maxRev, rev);
  landed = true;
  drop(clear);
}

/** A call failed: nothing to wait for from it. */
function failed(clear: () => void): void {
  drop(clear);
}

/** Bumped each time the last call in flight lands: only the newest landing's view settles the queue. */
let landing = 0;

function drop(clear: () => void): void {
  clears.add(clear);
  inflight = Math.max(0, inflight - 1);
  if (inflight > 0) return;
  const mine = (landing += 1);
  const finish = () => {
    // A newer call landed since (its view is still on the way) or one is in flight.
    if (mine !== landing || inflight > 0) return;
    maxRev = null;
    landed = false;
    // Strokes still at the gate keep every preview up; the last of them clears.
    if (queued === 0) {
      const cs = [...clears];
      clears.clear();
      for (const c of cs) c();
    }
    const ws = waiters;
    waiters = [];
    for (const w of ws) w();
  };
  if (landed) afterView(maxRev, finish);
  else finish();
}

/** Longest wait for paint calls to settle: a call that never answers must not block every step queued behind it. */
const SETTLE_MAX_MS = 10_000;

/**
 * Resolves once no paint, fill or ink call is in flight (sent) and the stage
 * shows their result, or after {@link SETTLE_MAX_MS}.
 */
export function paintSettled(): Promise<void> {
  if (inflight === 0 && !landed) return Promise.resolve();
  return new Promise((resolve) => {
    const timer = window.setTimeout(done, SETTLE_MAX_MS);
    function done() {
      window.clearTimeout(timer);
      resolve();
    }
    waiters.push(done);
  });
}

/* ------------------------------------------------------------ ink */

/**
 * Where a stroke goes. Strokes build up one line-art layer, like paint on a
 * paint layer: the selected line-art group, else the "Ink N" group a stroke
 * still in flight is creating (strokes drawn meanwhile join it), else a new
 * "Ink N" group (in the entered group), which is then selected so the next
 * strokes join it. Esc (nothing selected) starts a new layer.
 */
type InkDest = { group: string } | { pending: PendingInk } | { parent: string | null };

interface PendingInk {
  parent: string | null;
  /** The new group's id once its call answers (null: it failed). */
  id: Promise<string | null>;
}

let pendingInk: PendingInk | null = null;

function inkDest(): InkDest {
  if (pendingInk) return { pending: pendingInk };
  const group = lineArtTarget();
  return group ? { group } : { parent: newParent() };
}

/** The layer whose camera maps the stroke (parallax): the target group, or the new group's parent. */
function destLayer(d: InkDest): string | undefined {
  if ("group" in d) return d.group;
  return ("pending" in d ? d.pending.parent : d.parent) ?? undefined;
}

function drawnGroup(res: { data: unknown } | null): string | null {
  const d = res?.data as { group?: unknown } | undefined;
  return typeof d?.group === "string" ? d.group : null;
}

let ink: { m: Mapper; pts: StrokePoint[]; frame: Pt[]; dest: InkDest } | null = null;

function inkWidth(m: Mapper): number {
  return Math.max(1, studio.get().ink.size * m.screenPerWorld);
}

/** Send one stroke to its destination (see {@link InkDest}). */
function sendInk(dest: InkDest, stroke: Record<string, unknown>) {
  const fresh = (parent: string | null) => ({ name: nextName("Ink"), ...(parent ? { parent } : {}), ink: [stroke] });
  if ("group" in dest) return tool("draw", { group: dest.group, ink: [stroke] });
  if ("pending" in dest) return dest.pending.id.then((id) => tool("draw", id ? { group: id, ink: [stroke] } : fresh(dest.pending.parent)));
  const call = tool("draw", fresh(dest.parent));
  const before = selection().join("\n");
  const pending: PendingInk = { parent: dest.parent, id: call.then(drawnGroup) };
  pendingInk = pending;
  void call.then((res) => {
    const id = drawnGroup(res);
    const done = () => {
      if (pendingInk === pending) pendingInk = null;
    };
    if (!res || !id) return done();
    afterView(revOf(res.data), () => {
      done();
      // Unless the person picked something else meanwhile, the new layer takes the next strokes.
      if (selection().join("\n") === before) select([id]);
    });
  });
  return call;
}

export const inkTool: Tool = {
  down(c) {
    if (!editable()) return false;
    const dest = inkDest();
    const m = mapper(destLayer(dest));
    ink = { m, pts: [], frame: [], dest };
    for (const s of c.samples) {
      ink.pts.push(m.toWorld(s));
      ink.frame.push(m.toFrame(s));
    }
    patchStage({ gesture: "draw", draft: { kind: "ink", points: ink.frame.slice(), width: inkWidth(m) / viewport().zoom, color: studio.get().color } });
    return true;
  },
  move(c) {
    if (!ink) return;
    for (const s of c.samples) {
      ink.pts.push(ink.m.toWorld(s));
      ink.frame.push(ink.m.toFrame(s));
    }
    patchStage({ draft: { kind: "ink", points: ink.frame.slice(), width: inkWidth(ink.m) / viewport().zoom, color: studio.get().color } });
  },
  up() {
    const s = ink;
    ink = null;
    patchStage({ gesture: null, draft: null });
    if (!s || s.pts.length === 0) return;
    const o = studio.get().ink;
    const color = studio.get().color;
    const pts = s.pts.length === 1 ? [s.pts[0], [s.pts[0][0] + 0.01, s.pts[0][1], s.pts[0][2]] as StrokePoint] : s.pts;
    const points = simplify(pts, 0.4 * s.m.worldPerScreen, o.size).map(wirePoint);
    const preview = { points: s.frame, width: inkWidth(s.m) / viewport().zoom, color };
    patchStage({ inks: [...stage.get().inks, preview] });
    inflight += 1;
    noteColorUsed(color);
    void sendInk(s.dest, { points, size: o.size, color, thinning: o.thinning, smoothing: o.smoothing, taper: o.taper }).then((res) => {
      if (!res) {
        patchStage({ inks: stage.get().inks.filter((x) => x !== preview) });
        failed(() => {});
        return;
      }
      settle(revOf(res.data), () => patchStage({ inks: [] }));
    });
  },
  cancel() {
    ink = null;
    patchStage({ gesture: null, draft: null });
  },
  cursor: () => "crosshair",
};

/* ------------------------------------------------------------ brush / eraser */

/**
 * How much of a solid stroke a textured preset leaves on average (the engine's
 * pencil grain, chalk breakup and watercolour wash, kaer-render paint/brush.rs):
 * the live preview is solid, so it is drawn this much lighter to land close to
 * the painted result.
 */
const PREVIEW_COVERAGE: Partial<Record<string, number>> = { pencil: 0.6, chalk: 0.85, watercolor: 0.6 };

let paint: { m: Mapper; layer: string; pts: StrokePoint[]; eraser: boolean; st: Stabilizer } | null = null;

/** Pointer samples through the stabiliser: the brush samples to draw. */
function steady(st: Stabilizer, samples: readonly Sample[]): Sample[] {
  const out: Sample[] = [];
  for (const x of samples) {
    const b = st.push(x);
    if (b) out.push(b);
  }
  return out;
}

function eraserColor(): string {
  const v = dom.root ? getComputedStyle(dom.root).getPropertyValue("--bg").trim() : "";
  return v || "white";
}

function offer(c: PointerCtx): void {
  patchStage({ paintOffer: { x: c.screen.x, y: c.screen.y } });
}

function strokeTool(eraser: boolean): Tool {
  return {
    down(c) {
      if (!editable()) return false;
      const layer = paintTarget();
      if (!layer) {
        offer(c);
        return false;
      }
      const m = mapper(layer);
      const s = studio.get();
      const size = eraser ? s.eraserSize : s.brush.size;
      // Preview: the eraser and blur show as the page colour (blur faintly, like frosted glass); paint as itself.
      const blur = !eraser && s.brush.preset === "blur";
      beginStroke(
        eraser
          ? { color: eraserColor(), size: size * m.screenPerWorld, hardness: 0.7, flow: 1, opacity: 0.9 }
          : blur
            ? { color: eraserColor(), size: size * m.screenPerWorld, hardness: 0.3, flow: 1, opacity: 0.35 }
            : { color: s.color, size: size * m.screenPerWorld, hardness: s.brush.hardness, flow: s.brush.flow, opacity: s.brush.opacity * (PREVIEW_COVERAGE[s.brush.preset] ?? 1) },
      );
      const st = Stabilizer.of(s.brush.stabilize ?? 0);
      const first = steady(st, c.samples);
      addSamples(first);
      paint = { m, layer, eraser, st, pts: first.map((x) => m.toWorld(x)) };
      patchStage({ gesture: "draw", paintOffer: null });
      return true;
    },
    move(c) {
      if (!paint) return;
      const brush = steady(paint.st, c.samples);
      addSamples(brush);
      for (const x of brush) paint.pts.push(paint.m.toWorld(x));
    },
    up(c) {
      const p = paint;
      paint = null;
      patchStage({ gesture: null });
      if (p) {
        // A stabilised line still ends where the pointer let go.
        const tail = [...steady(p.st, c.samples), ...p.st.finish(c.screen)];
        addSamples(tail);
        for (const x of tail) p.pts.push(p.m.toWorld(x));
      }
      if (!p || p.pts.length === 0) {
        cancelStroke();
        return;
      }
      endStroke();
      const s = studio.get();
      const size = p.eraser ? s.eraserSize : s.brush.size;
      const points = simplify(p.pts, 0.4 * p.m.worldPerScreen, size).map(wirePoint);
      const stroke = p.eraser
        ? { brush: "eraser", size, points }
        : s.brush.preset === "blur"
          ? { brush: "blur", size, opacity: s.brush.opacity, points }
          : { brush: s.brush.preset === "eraser" ? "round" : s.brush.preset, color: s.color, size, opacity: s.brush.opacity, hardness: s.brush.hardness, flow: s.brush.flow, points };
      if ("color" in stroke && stroke.color) noteColorUsed(stroke.color);
      void sendPaint({ layer: p.layer, frame: p.m.frame, strokes: [stroke] }).then((res) => {
        if (!res) {
          failed(clearPending);
          return;
        }
        settle(revOf(res.data), clearPending);
      });
    },
    cancel() {
      paint = null;
      cancelStroke();
      patchStage({ gesture: null });
    },
    cursor: () => "none",
  };
}

export const brushTool = strokeTool(false);
export const eraserTool = strokeTool(true);

/* ------------------------------------------------------------ fill */

export const fillTool: Tool = {
  down(c) {
    if (!editable()) return false;
    const layer = paintTarget();
    if (!layer) {
      offer(c);
      return false;
    }
    const m = mapper(layer);
    const [x, y] = roundPoint(m.toWorld({ x: c.screen.x, y: c.screen.y, p: 1 }));
    const s = studio.get();
    noteColorUsed(s.color);
    void sendPaint({ layer, frame: m.frame, fills: [{ x, y, color: s.color, tolerance: s.fill.tolerance, expand: s.fill.expand, sample: s.fill.sample }] }).then((res) =>
      res ? settle(revOf(res.data), () => {}) : failed(() => {}),
    );
    return false;
  },
  cursor: () => "crosshair",
};
