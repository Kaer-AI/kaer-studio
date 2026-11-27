/**
 * Pure camera-gesture math for the Camera tool (./camera.ts). The stage shows
 * what the camera sees: frame = T(centre) · S(zoom) · R(-rotate) · T(-camera) · world.
 * A gesture changes the camera so the picture follows the pointer; the same
 * change as a frame-space matrix previews it.
 */
import { about, chain, rotate, scale, translate, applyVec, type Mat, type Pt } from "../stage/matrix";

export interface Cam {
  x: number;
  y: number;
  zoom: number;
  rotate: number;
}

/** Drag moves the camera, or zooms it (drag up = closer), or turns it about the frame centre. */
export type CamMode = "move" | "zoom" | "turn";

export const ZOOM_MIN = 0.05;
export const ZOOM_MAX = 50;
/** Vertical drag (frame px … screen px, see caller) that doubles the zoom. */
const ZOOM_PER_DOUBLE = 160;

const round = (v: number, d: number) => Math.round(v * 10 ** d) / 10 ** d;

/** Normalise degrees to (-180, 180]. */
export function wrapDeg(d: number): number {
  let a = d % 360;
  if (a <= -180) a += 360;
  if (a > 180) a -= 360;
  return a;
}

/**
 * The camera after a gesture from `start` to `now`, and the frame-space
 * matrix that previews it. Points are frame px (the artboard's space);
 * `dragPx` is the screen-px vertical drag for zooming (so zoom speed does not
 * depend on the stage zoom). `straight` keeps a move on one axis.
 */
export function cameraGesture(
  cam: Cam,
  mode: CamMode,
  board: { w: number; h: number },
  start: Pt,
  now: Pt,
  opts: { dragPx?: number; straight?: boolean } = {},
): { cam: Cam; preview: Mat } {
  const centre = { x: board.w / 2, y: board.h / 2 };
  const zoom = cam.zoom || 1;
  if (mode === "zoom") {
    const f = 2 ** (-(opts.dragPx ?? now.y - start.y) / ZOOM_PER_DOUBLE);
    const z = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom * f));
    return { cam: { ...cam, zoom: round(z, 4) }, preview: about(centre, scale(z / zoom)) };
  }
  if (mode === "turn") {
    const a0 = Math.atan2(start.y - centre.y, start.x - centre.x);
    const a1 = Math.atan2(now.y - centre.y, now.x - centre.x);
    const turn = ((a1 - a0) * 180) / Math.PI;
    // The picture turns with the pointer: the camera turns the other way.
    return { cam: { ...cam, rotate: round(wrapDeg(cam.rotate - turn), 2) }, preview: about(centre, rotate(turn)) };
  }
  let dx = now.x - start.x;
  let dy = now.y - start.y;
  if (opts.straight) {
    if (Math.abs(dx) >= Math.abs(dy)) dy = 0;
    else dx = 0;
  }
  // c' = c − R(rotate)·d / zoom keeps every world point moving by d on screen.
  const w = applyVec(rotate(cam.rotate), { x: dx / zoom, y: dy / zoom });
  return { cam: { ...cam, x: round(cam.x - w.x, 2), y: round(cam.y - w.y, 2) }, preview: translate(dx, dy) };
}

/**
 * World → frame matrix of the camera as a top-level layer with parallax `p`
 * sees it (kaer-core geom.rs camera_matrix): offset, zoom and turn scale with
 * `p`, so a far layer (p < 1) moves less than the camera.
 */
export function cameraMatrix(cam: Cam, board: { w: number; h: number }, p = 1): Mat {
  const w2 = board.w / 2;
  const h2 = board.h / 2;
  const zoom = 1 + ((cam.zoom || 1) - 1) * p;
  return chain(translate(w2, h2), scale(zoom), rotate(-cam.rotate * p), translate(-(w2 + (cam.x - w2) * p), -(h2 + (cam.y - h2) * p)));
}

/** Readout for a gesture. */
export function cameraReadout(mode: CamMode, cam: Cam): string {
  if (mode === "zoom") return `${round(cam.zoom * 100, 1)}%`;
  if (mode === "turn") return `${round(cam.rotate, 1)}°`;
  return `${round(cam.x, 1)}, ${round(cam.y, 1)}`;
}

/**
 * Corners of what the camera sees, in world px (top-left, top-right,
 * bottom-right, bottom-left): the artboard through the inverse of
 * `cameraMatrix` at parallax 1, for the Layout view's camera frame.
 */
export function cameraCorners(cam: Cam, board: { w: number; h: number }): Pt[] {
  const zoom = cam.zoom || 1;
  const r = rotate(cam.rotate);
  const w2 = board.w / 2;
  const h2 = board.h / 2;
  return [
    [-w2, -h2],
    [w2, -h2],
    [w2, h2],
    [-w2, h2],
  ].map(([x, y]) => {
    const v = applyVec(r, { x: x / zoom, y: y / zoom });
    return { x: round(cam.x + v.x, 3), y: round(cam.y + v.y, 3) };
  });
}

/**
 * The camera after a gesture in the Layout view, where the stage shows the
 * world and the camera's frame moves instead of the picture: a move carries
 * the frame with the pointer, a zoom works as in the camera view (up is
 * closer, so the frame shrinks), a turn spins the frame about its centre with
 * the pointer. Points are world px.
 */
export function layoutGesture(cam: Cam, mode: CamMode, start: Pt, now: Pt, opts: { dragPx?: number; straight?: boolean } = {}): Cam {
  const zoom = cam.zoom || 1;
  if (mode === "zoom") {
    const f = 2 ** (-(opts.dragPx ?? now.y - start.y) / ZOOM_PER_DOUBLE);
    return { ...cam, zoom: round(Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom * f)), 4) };
  }
  if (mode === "turn") {
    const a0 = Math.atan2(start.y - cam.y, start.x - cam.x);
    const a1 = Math.atan2(now.y - cam.y, now.x - cam.x);
    return { ...cam, rotate: round(wrapDeg(cam.rotate + ((a1 - a0) * 180) / Math.PI), 2) };
  }
  let dx = now.x - start.x;
  let dy = now.y - start.y;
  if (opts.straight) {
    if (Math.abs(dx) >= Math.abs(dy)) dy = 0;
    else dx = 0;
  }
  return { ...cam, x: round(cam.x + dx, 2), y: round(cam.y + dy, 2) };
}
