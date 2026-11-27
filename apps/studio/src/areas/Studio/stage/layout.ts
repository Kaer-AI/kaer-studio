/**
 * Layout view helpers. The Layout view shows a scene in world px with the
 * camera left out (`GET /api/scene?camera=false`) and draws the camera's frame
 * over it, so a pan across a wide background or a push-in reads at a glance.
 */
import { CAMERA, cameraValueAt, findTrack } from "../inspect/anim";
import type { SceneDoc, View } from "../state";
import { cameraCorners, type Cam } from "../tools/cameraMath";
import type { Box } from "./matrix";

/** The camera at `frame` (animated values included). */
export function cameraAt(doc: SceneDoc, frame: number): Cam {
  return { x: cameraValueAt(doc, "x", frame), y: cameraValueAt(doc, "y", frame), zoom: cameraValueAt(doc, "zoom", frame), rotate: cameraValueAt(doc, "rotate", frame) };
}

/** The artboard size of `doc` (frame px). */
export function boardOf(doc: SceneDoc): { w: number; h: number } {
  return { w: Math.max(1, Number(doc.width) || 1920), h: Math.max(1, Number(doc.height) || 1080) };
}

/** Frames where the camera's path turns: its keys, and the shot's first and last frame. */
export function cameraStops(doc: SceneDoc): number[] {
  const last = doc.kind === "shot" ? Math.max(0, Math.round(Number(doc.duration) || 1) - 1) : 0;
  const keys = (["x", "y", "zoom", "rotate"] as const).flatMap((p) => findTrack(doc, CAMERA, p)?.keys.map((k) => k.frame) ?? []);
  return [...new Set([0, last, ...keys.filter((f) => f >= 0 && f <= last)])].sort((a, b) => a - b);
}

/**
 * What a fit shows in the Layout view (world px): the artboard, every
 * top-level layer, and the camera's frame at each of its stops.
 */
export function layoutBox(view: View): Box {
  const doc = view.scene;
  const board = boardOf(doc);
  let x0 = 0;
  let y0 = 0;
  let x1 = board.w;
  let y1 = board.h;
  const add = (x: number, y: number) => {
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    x0 = Math.min(x0, x);
    y0 = Math.min(y0, y);
    x1 = Math.max(x1, x);
    y1 = Math.max(y1, y);
  };
  for (const id of doc.roots ?? []) {
    const b = view.geom?.[id]?.bounds;
    if (!b || !(b[2] > 0 || b[3] > 0)) continue;
    add(b[0], b[1]);
    add(b[0] + b[2], b[1] + b[3]);
  }
  for (const f of cameraStops(doc)) for (const p of cameraCorners(cameraAt(doc, f), board)) add(p.x, p.y);
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}
