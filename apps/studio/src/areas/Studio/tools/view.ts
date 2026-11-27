/**
 * Viewing tools: Hand (H) pans, Zoom (Z) zooms (click in, Alt-click out,
 * drag a rectangle), Eyedropper (K) samples the frame into the current colour.
 * Also the "pick from stage" hook the colour picker's eyedropper uses.
 */
import { sample } from "../../../lib/api";
import { toast } from "../../../lib/store";
import { currentTarget, patchStudio, studio } from "../state";
import { boardOf, cameraAt } from "../stage/layout";
import { apply, boxFrom } from "../stage/matrix";
import { cameraMatrix } from "./cameraMath";
import { panBy, patchStage, screenToFrame, stage, zoomBy, zoomToBox } from "../stage/store";
import type { PointerCtx, Tool } from "./types";

/* ------------------------------------------------------------ hand */

let last: { x: number; y: number } | null = null;

/** Pan gesture (Hand tool, Space-drag, middle-drag). */
export const panGesture = {
  start(c: PointerCtx): void {
    last = { x: c.screen.x, y: c.screen.y };
    patchStage({ gesture: "pan" });
  },
  move(c: PointerCtx): void {
    if (!last) return;
    panBy(c.screen.x - last.x, c.screen.y - last.y);
    last = { x: c.screen.x, y: c.screen.y };
  },
  end(): void {
    last = null;
    patchStage({ gesture: null });
  },
};

export const handTool: Tool = {
  down(c) {
    panGesture.start(c);
    return true;
  },
  move: (c) => panGesture.move(c),
  up: () => panGesture.end(),
  cancel: () => panGesture.end(),
  cursor: () => (stage.get().gesture === "pan" ? "grabbing" : "grab"),
};

/* ------------------------------------------------------------ zoom */

export const zoomTool: Tool = {
  down() {
    patchStage({ gesture: "zoom" });
    return true;
  },
  move(c) {
    if (Math.hypot(c.screen.x - c.start.x, c.screen.y - c.start.y) < 4) return;
    patchStage({ zoomRect: boxFrom(c.start, c.screen) });
  },
  up(c) {
    const rect = stage.get().zoomRect;
    patchStage({ gesture: null, zoomRect: null });
    if (rect && rect.w > 4 && rect.h > 4) {
      const a = screenToFrame({ x: rect.x, y: rect.y });
      const b = screenToFrame({ x: rect.x + rect.w, y: rect.y + rect.h });
      zoomToBox(boxFrom(a, b));
      return;
    }
    zoomBy(c.alt ? 0.5 : 2, c.screen);
  },
  cancel: () => patchStage({ gesture: null, zoomRect: null }),
  cursor: (c) => (c?.alt ? "zoom-out" : "zoom-in"),
};

/* ------------------------------------------------------------ eyedropper */

/**
 * Sample the frame at a frame-space point (null when unavailable). The server
 * samples what the camera sees: in the Layout view the stage point (world px)
 * goes through the camera first, and a point outside its frame has no colour.
 */
export async function sampleAt(fx: number, fy: number): Promise<string | null> {
  const { project, scene } = currentTarget();
  if (!project || !scene) return null;
  const s = studio.get();
  if (s.view?.layout) {
    const doc = s.view.scene;
    const board = boardOf(doc);
    const p = apply(cameraMatrix(cameraAt(doc, s.frame), board), { x: fx, y: fy });
    if (p.x < 0 || p.y < 0 || p.x > board.w || p.y > board.h) {
      toast("Pick inside the camera's frame (the Layout view samples what the camera sees)", { tone: "warn" });
      return null;
    }
    fx = p.x;
    fy = p.y;
  }
  try {
    return await sample(project, scene, s.frame, Math.round(fx * 100) / 100, Math.round(fy * 100) / 100);
  } catch {
    toast("Couldn't sample the colour here", { tone: "warn" });
    return null;
  }
}

export const eyedropperTool: Tool = {
  down(c) {
    void sampleAt(c.frame.x, c.frame.y).then((color) => {
      if (color) patchStudio({ color });
    });
    return false;
  },
  cursor: () => "crosshair",
};

/* ------------------------------------------------------------ pick from stage */

let picker: ((color: string | null) => void) | null = null;

/** Wait for the next stage click and resolve with the colour there (null on Escape). */
export function pickFromStage(): Promise<string | null> {
  cancelPick();
  patchStage({ picking: true });
  return new Promise((resolve) => {
    picker = resolve;
  });
}

/** True while a colour pick is pending. */
export function picking(): boolean {
  return picker !== null;
}

/** Resolve a pending pick at a frame point. */
export function finishPick(fx: number, fy: number): void {
  const done = picker;
  if (!done) return;
  picker = null;
  patchStage({ picking: false });
  void sampleAt(fx, fy).then(done);
}

/** Cancel a pending pick. */
export function cancelPick(): void {
  const done = picker;
  picker = null;
  patchStage({ picking: false });
  done?.(null);
}
