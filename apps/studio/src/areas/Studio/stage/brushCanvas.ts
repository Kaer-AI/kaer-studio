/**
 * Live brush preview on two screen-space canvases: `live` holds the stroke in
 * progress (shown at the stroke opacity), `pending` holds strokes sent to the
 * server until the scene refetch with the painted pixels lands.
 */
import type { Sample } from "../tools/types";

/** Dab style in screen px. */
export interface DabStyle {
  color: string;
  /** Diameter at full pressure, screen px. */
  size: number;
  hardness: number;
  flow: number;
  opacity: number;
}

const bc: {
  live: HTMLCanvasElement | null;
  pending: HTMLCanvasElement | null;
  dpr: number;
  style: DabStyle | null;
  sprite: HTMLCanvasElement | null;
  last: Sample | null;
  carry: number;
} = { live: null, pending: null, dpr: 1, style: null, sprite: null, last: null, carry: 0 };

/** Register the canvases (null on unmount). */
export function attachBrushCanvases(live: HTMLCanvasElement | null, pending: HTMLCanvasElement | null): void {
  bc.live = live;
  bc.pending = pending;
}

/** Match the canvases to the stage size (clears them). */
export function resizeBrushCanvases(w: number, h: number): void {
  bc.dpr = Math.min(2, window.devicePixelRatio || 1);
  for (const c of [bc.live, bc.pending]) {
    if (!c) continue;
    const pw = Math.max(1, Math.round(w * bc.dpr));
    const ph = Math.max(1, Math.round(h * bc.dpr));
    if (c.width !== pw || c.height !== ph) {
      c.width = pw;
      c.height = ph;
    }
    c.style.width = `${w}px`;
    c.style.height = `${h}px`;
  }
}

function makeSprite(style: DabStyle): HTMLCanvasElement {
  const d = Math.max(2, Math.min(1024, Math.ceil(style.size * bc.dpr)));
  const c = document.createElement("canvas");
  c.width = d;
  c.height = d;
  const ctx = c.getContext("2d");
  if (ctx) {
    const r = d / 2;
    const g = ctx.createRadialGradient(r, r, 0, r, r, r);
    const hard = Math.min(0.98, Math.max(0, style.hardness));
    g.addColorStop(0, style.color);
    g.addColorStop(hard, style.color);
    g.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.arc(r, r, r, 0, Math.PI * 2);
    ctx.fill();
  }
  return c;
}

/** Start a stroke. */
export function beginStroke(style: DabStyle): void {
  bc.style = style;
  bc.sprite = makeSprite(style);
  bc.last = null;
  bc.carry = 0;
  if (bc.live) {
    bc.live.getContext("2d")?.clearRect(0, 0, bc.live.width, bc.live.height);
    bc.live.style.opacity = String(Math.max(0.05, Math.min(1, style.opacity)));
  }
}

function dab(ctx: CanvasRenderingContext2D, s: Sample): void {
  const style = bc.style;
  const sprite = bc.sprite;
  if (!style || !sprite) return;
  // No pressure (a mouse) paints at full size, as the engine does.
  const p = s.p < 0 ? 1 : Math.max(0, Math.min(1, s.p));
  const d = style.size * (0.45 + 0.55 * p) * bc.dpr;
  ctx.drawImage(sprite, s.x * bc.dpr - d / 2, s.y * bc.dpr - d / 2, d, d);
}

/** Add samples (screen px) to the stroke in progress. */
export function addSamples(samples: Sample[]): void {
  const ctx = bc.live?.getContext("2d");
  const style = bc.style;
  if (!ctx || !style) return;
  ctx.globalAlpha = Math.max(0.02, Math.min(1, style.flow));
  const step = Math.max(0.75, style.size * 0.12);
  for (const s of samples) {
    const last = bc.last;
    if (!last) {
      dab(ctx, s);
      bc.last = s;
      continue;
    }
    const dist = Math.hypot(s.x - last.x, s.y - last.y);
    let t = step - bc.carry;
    while (t <= dist) {
      const k = t / dist;
      dab(ctx, { x: last.x + (s.x - last.x) * k, y: last.y + (s.y - last.y) * k, p: last.p + (s.p - last.p) * k });
      t += step;
    }
    bc.carry = dist - (t - step);
    bc.last = s;
  }
}

/** Finish the stroke: move it to the pending canvas. */
export function endStroke(): void {
  const live = bc.live;
  const pending = bc.pending;
  const style = bc.style;
  if (live && pending && style) {
    const ctx = pending.getContext("2d");
    if (ctx) {
      ctx.globalAlpha = Math.max(0.05, Math.min(1, style.opacity));
      ctx.drawImage(live, 0, 0);
      ctx.globalAlpha = 1;
    }
    live.getContext("2d")?.clearRect(0, 0, live.width, live.height);
  }
  bc.style = null;
  bc.sprite = null;
  bc.last = null;
}

/** Drop the stroke in progress. */
export function cancelStroke(): void {
  const live = bc.live;
  live?.getContext("2d")?.clearRect(0, 0, live.width, live.height);
  bc.style = null;
  bc.sprite = null;
  bc.last = null;
}

/** Clear strokes waiting for the refetch. */
export function clearPending(): void {
  const p = bc.pending;
  p?.getContext("2d")?.clearRect(0, 0, p.width, p.height);
}
