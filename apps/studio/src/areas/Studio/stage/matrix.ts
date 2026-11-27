/**
 * 2D affine maths for the stage. Matrices are `[a, b, c, d, e, f]` like SVG
 * and kaer-core: x' = a·x + c·y + e, y' = b·x + d·y + f. Angles are degrees,
 * clockwise on screen (+y down).
 */

/** An affine matrix `[a, b, c, d, e, f]`. */
export type Mat = readonly [number, number, number, number, number, number];

/** A point. */
export interface Pt {
  x: number;
  y: number;
}

/** An axis-aligned rectangle. */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const IDENTITY: Mat = [1, 0, 0, 1, 0, 0];

/** `m · n`: apply `n` first, then `m`. */
export function mul(m: Mat, n: Mat): Mat {
  return [
    m[0] * n[0] + m[2] * n[1],
    m[1] * n[0] + m[3] * n[1],
    m[0] * n[2] + m[2] * n[3],
    m[1] * n[2] + m[3] * n[3],
    m[0] * n[4] + m[2] * n[5] + m[4],
    m[1] * n[4] + m[3] * n[5] + m[5],
  ];
}

/** Multiply left to right: `chain(a, b, c)` = a · b · c. */
export function chain(...ms: Mat[]): Mat {
  return ms.reduce((acc, m) => mul(acc, m), IDENTITY);
}

/** Inverse, or null when singular. */
export function invert(m: Mat): Mat | null {
  const det = m[0] * m[3] - m[1] * m[2];
  if (!Number.isFinite(det) || Math.abs(det) < 1e-12) return null;
  const a = m[3] / det;
  const b = -m[1] / det;
  const c = -m[2] / det;
  const d = m[0] / det;
  return [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])];
}

export function translate(x: number, y: number): Mat {
  return [1, 0, 0, 1, x, y];
}

export function scale(sx: number, sy: number = sx): Mat {
  return [sx, 0, 0, sy, 0, 0];
}

/** Clockwise rotation in degrees (screen space, +y down). */
export function rotate(deg: number): Mat {
  const r = (deg * Math.PI) / 180;
  const c = Math.cos(r);
  const s = Math.sin(r);
  return [c, s, -s, c, 0, 0];
}

/** `m` applied about the point `p`: translate(p) · m · translate(-p). */
export function about(p: Pt, m: Mat): Mat {
  return chain(translate(p.x, p.y), m, translate(-p.x, -p.y));
}

export function apply(m: Mat, p: Pt): Pt {
  return { x: m[0] * p.x + m[2] * p.y + m[4], y: m[1] * p.x + m[3] * p.y + m[5] };
}

/** Apply without the translation (for deltas). */
export function applyVec(m: Mat, p: Pt): Pt {
  return { x: m[0] * p.x + m[2] * p.y, y: m[1] * p.x + m[3] * p.y };
}

/** `matrix(a b c d e f)` for an SVG transform attribute. */
export function toSvg(m: Mat): string {
  return `matrix(${m.map((v) => fmt(v, 6)).join(" ")})`;
}

/** CSS `matrix(a, b, c, d, e, f)`. */
export function toCss(m: Mat): string {
  return `matrix(${m.map((v) => fmt(v, 6)).join(",")})`;
}

/** Corners of a box mapped through `m` (tl, tr, br, bl). */
export function corners(m: Mat, b: Box): [Pt, Pt, Pt, Pt] {
  return [apply(m, { x: b.x, y: b.y }), apply(m, { x: b.x + b.w, y: b.y }), apply(m, { x: b.x + b.w, y: b.y + b.h }), apply(m, { x: b.x, y: b.y + b.h })];
}

/** Axis-aligned bounds of points. */
export function boundsOf(pts: readonly Pt[]): Box | null {
  if (pts.length === 0) return null;
  let x0 = Infinity;
  let y0 = Infinity;
  let x1 = -Infinity;
  let y1 = -Infinity;
  for (const p of pts) {
    if (p.x < x0) x0 = p.x;
    if (p.y < y0) y0 = p.y;
    if (p.x > x1) x1 = p.x;
    if (p.y > y1) y1 = p.y;
  }
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/** Union of boxes. */
export function unionBoxes(boxes: readonly Box[]): Box | null {
  const pts: Pt[] = [];
  for (const b of boxes) pts.push({ x: b.x, y: b.y }, { x: b.x + b.w, y: b.y + b.h });
  return boundsOf(pts);
}

/** True when two boxes overlap (touching counts). */
export function intersects(a: Box, b: Box): boolean {
  return a.x <= b.x + b.w && b.x <= a.x + a.w && a.y <= b.y + b.h && b.y <= a.y + a.h;
}

/** Box from two corner points. */
export function boxFrom(a: Pt, b: Pt): Box {
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(b.x - a.x), h: Math.abs(b.y - a.y) };
}

/** Transform props of a node (docs/SCENE.md). */
export interface NodeTransform {
  x: number;
  y: number;
  rotate: number;
  scale_x: number;
  scale_y: number;
}

/**
 * Local → parent matrix of a node: translate(x,y) · translate(pivot) · rotate
 * · scale · translate(-pivot), as kaer-core builds it.
 */
export function composeNode(t: NodeTransform, pivot: Pt): Mat {
  return chain(translate(t.x, t.y), about(pivot, mul(rotate(t.rotate), scale(t.scale_x, t.scale_y))));
}

/**
 * Split a local → parent matrix into node transform props around `pivot`.
 * Skew cannot be represented and is dropped. `hint` (the previous props)
 * keeps the sign of scale_x and the rotation winding continuous.
 */
export function decomposeNode(m: Mat, pivot: Pt, hint?: NodeTransform): NodeTransform {
  const [a, b, c, d] = m;
  let sx = Math.hypot(a, b);
  let rot = sx < 1e-12 ? 0 : (Math.atan2(b, a) * 180) / Math.PI;
  let sy = sx < 1e-12 ? Math.hypot(c, d) : (a * d - b * c) / sx;
  if (hint && hint.scale_x < 0 && sx > 0) {
    sx = -sx;
    sy = -sy;
    rot += 180;
  }
  if (hint) rot = nearestTurn(rot, hint.rotate);
  else rot = normDeg(rot);
  // Linear part as rebuilt from (rot, sx, sy): M = R · S.
  const lin = mul(rotate(rot), scale(sx, sy));
  const mp = applyVec(lin, pivot);
  return { x: m[4] - pivot.x + mp.x, y: m[5] - pivot.y + mp.y, rotate: rot, scale_x: sx, scale_y: sy };
}

/** Angle in (-180, 180]. */
export function normDeg(deg: number): number {
  let r = deg % 360;
  if (r > 180) r -= 360;
  if (r <= -180) r += 360;
  return r;
}

/** `deg` plus a multiple of 360 that lands nearest `ref`. */
export function nearestTurn(deg: number, ref: number): number {
  const k = Math.round((ref - deg) / 360);
  return deg + k * 360;
}

/** Uniform scale factor of a matrix (sqrt of |det|). */
export function scaleFactor(m: Mat): number {
  return Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2]));
}

/** Round to `p` decimals, normalising -0. */
export function round(v: number, p = 2): number {
  const k = 10 ** p;
  const r = Math.round(v * k) / k;
  return Object.is(r, -0) ? 0 : r;
}

function fmt(v: number, p: number): string {
  if (!Number.isFinite(v)) return "0";
  return String(round(v, p));
}

/** Parse `[a,b,c,d,e,f]` from unknown JSON. */
export function asMat(v: unknown): Mat | null {
  if (!Array.isArray(v) || v.length !== 6) return null;
  const out = v.map(Number);
  return out.every(Number.isFinite) ? (out as unknown as Mat) : null;
}

/** Parse `[x, y, w, h]` from unknown JSON. */
export function asBox(v: unknown): Box | null {
  if (!Array.isArray(v) || v.length !== 4) return null;
  const [x, y, w, h] = v.map(Number);
  return [x, y, w, h].every(Number.isFinite) ? { x, y, w, h } : null;
}
