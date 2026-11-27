/**
 * Stroke point simplification before sending: Ramer–Douglas–Peucker over
 * (x, y, pressure × weight), so straight runs collapse while pressure changes
 * that alter the line width survive. Iterative (no recursion depth limits).
 */

/** `[x, y, pressure]` in scene px. */
export type StrokePoint = [number, number, number];

/**
 * Simplify `pts` with tolerance `eps` (scene px). `pressureWeight` maps a
 * pressure change into px (≈ the brush size). Always keeps the end points.
 */
export function simplify(pts: StrokePoint[], eps: number, pressureWeight: number): StrokePoint[] {
  if (pts.length <= 2) return pts.slice();
  const keep = new Uint8Array(pts.length);
  keep[0] = 1;
  keep[pts.length - 1] = 1;
  const stack: [number, number][] = [[0, pts.length - 1]];
  const eps2 = eps * eps;
  while (stack.length > 0) {
    const [a, b] = stack.pop()!;
    let best = -1;
    let bestD = eps2;
    for (let i = a + 1; i < b; i += 1) {
      const d = dist2(pts[i], pts[a], pts[b], pressureWeight);
      if (d > bestD) {
        bestD = d;
        best = i;
      }
    }
    if (best > 0) {
      keep[best] = 1;
      stack.push([a, best], [best, b]);
    }
  }
  const out: StrokePoint[] = [];
  for (let i = 0; i < pts.length; i += 1) if (keep[i]) out.push(pts[i]);
  return out;
}

/** Squared distance from p to segment a–b in (x, y, p·w) space. */
function dist2(p: StrokePoint, a: StrokePoint, b: StrokePoint, w: number): number {
  const ax = a[0];
  const ay = a[1];
  const az = a[2] * w;
  const dx = b[0] - ax;
  const dy = b[1] - ay;
  const dz = b[2] * w - az;
  const px = p[0] - ax;
  const py = p[1] - ay;
  const pz = p[2] * w - az;
  const len2 = dx * dx + dy * dy + dz * dz;
  let t = len2 > 0 ? (px * dx + py * dy + pz * dz) / len2 : 0;
  t = Math.max(0, Math.min(1, t));
  const ex = px - dx * t;
  const ey = py - dy * t;
  const ez = pz - dz * t;
  return ex * ex + ey * ey + ez * ez;
}

/**
 * A point for the wire, rounded: `[x, y]` when the pointer had no pressure
 * (−1; the engine then paints at full strength and simulates ink pressure
 * from speed), else `[x, y, pressure]`.
 */
export function wirePoint(p: StrokePoint): number[] {
  const r = roundPoint(p);
  return r[2] < 0 ? [r[0], r[1]] : r;
}

/** Round a point for the wire (2 decimals for px, 3 for pressure). */
export function roundPoint(p: StrokePoint): StrokePoint {
  return [Math.round(p[0] * 100) / 100, Math.round(p[1] * 100) / 100, Math.round(p[2] * 1000) / 1000];
}
