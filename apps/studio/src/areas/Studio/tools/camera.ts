/**
 * Camera tool (C): frame the scene by moving its camera on the stage. A drag
 * moves the camera so the picture follows the pointer (Shift keeps it level),
 * Alt-drag zooms (up is closer), ⌘-drag turns it about the frame centre; the
 * options bar picks what a plain drag does. On a shot whose camera is
 * animated the change is a key at the playhead (a prop keyed for the first
 * time keeps its value at the camera's other keys), otherwise it sets the
 * camera for the whole scene. One `edit` per gesture; the stage previews it by
 * moving the top-level layers' groups (each with its parallax) until the new
 * view lands. In the Layout view the picture stays put and the camera's frame
 * moves instead: a drag carries the frame with the pointer, a turn spins it
 * about its centre.
 */
import { toast } from "../../../lib/store";
import { CAMERA, findTrack, keyProp, setPropOps, type EditOp } from "../inspect/anim";
import { cameraAt } from "../stage/layout";
import { edit, studio, type SceneDoc } from "../state";
import { ctmOf, parentCtmOf } from "../stage/geometry";
import { invert, mul, type Mat } from "../stage/matrix";
import { live, previewTransform, restoreAll, type SceneDom } from "../stage/svgDom";
import { patchStage, stage, viewport } from "../stage/store";
import { cameraGesture, cameraMatrix, cameraReadout, layoutGesture, type Cam, type CamMode } from "./cameraMath";
import type { PointerCtx, Tool } from "./types";

const PROPS = ["x", "y", "zoom", "rotate"] as const;

export { cameraAt };

/**
 * `edit` ops that make the camera `next` at `frame`. On a shot whose camera is
 * animated (or with `key`) every changed prop is keyed at `frame`; a prop
 * keyed for the first time also gets its current value at the camera's other
 * key frames, so only this frame's camera changes. Otherwise one `scene` set.
 */
export function cameraOps(doc: SceneDoc, frame: number, next: Cam, opts: { key?: boolean } = {}): EditOp[] {
  const cur = cameraAt(doc, frame);
  const animated = PROPS.some((p) => findTrack(doc, CAMERA, p));
  const keyed = doc.kind === "shot" && (opts.key === true || animated);
  const keyFrames = keyed ? [...new Set(PROPS.flatMap((p) => findTrack(doc, CAMERA, p)?.keys.map((k) => k.frame) ?? []))].filter((f) => f !== frame) : [];
  const set: Record<string, number> = {};
  const ops: EditOp[] = [];
  for (const p of PROPS) {
    const changed = Math.abs(next[p] - cur[p]) > 1e-9;
    if (!changed && !opts.key) continue;
    if (keyed) {
      if (changed && !findTrack(doc, CAMERA, p)) {
        for (const f of keyFrames) ops.push({ op: "key", target: CAMERA, prop: keyProp(doc, CAMERA, p), frame: f, value: cur[p] });
      }
      ops.push(...setPropOps(doc, [CAMERA], p, next[p], frame, { key: true }));
    } else if (changed) set[`camera.${p}`] = next[p];
  }
  if (Object.keys(set).length > 0) ops.unshift({ op: "scene", set });
  return ops;
}

interface Drag {
  mode: CamMode;
  cam: Cam;
  board: { w: number; h: number };
  frame: number;
  /** The stage shows the world (Layout view): the camera's frame moves, not the picture. */
  layout: boolean;
  next: Cam | null;
  /** Where a turn is measured from (null: the press was too close to the centre; set once the pointer leaves it). */
  anchor: { x: number; y: number } | null;
  /** Each top-level layer's matrices (and parallax) on the DOM the preview started on. */
  base: { dom: SceneDom; mats: Map<string, { ctm: Mat; parentInv: Mat; p: number }> } | null;
}

let drag: Drag | null = null;
/** A committed gesture whose new view has not landed yet (another drag would start from the old camera). */
let pending: { since: number; rev: number | null } | null = null;
/** Screen px around the frame centre where a turn has no direction yet. */
const TURN_DEAD_PX = 12;
/** Give up waiting for a committed view after this long (a failed refresh must not block the tool). */
const PENDING_MAX_MS = 3000;

function busy(): boolean {
  if (!pending) return false;
  const rev = studio.get().view?.rev ?? 0;
  if ((pending.rev !== null && rev >= pending.rev) || performance.now() - pending.since > PENDING_MAX_MS) pending = null;
  return pending !== null;
}

function modeFor(c: PointerCtx): CamMode {
  if (c.alt) return "zoom";
  if (c.mod) return "turn";
  return studio.get().cameraMode;
}

/** Matrices of the top-level layers on the mounted scene (taken before any preview). */
function baseFor(dom: SceneDom, doc: SceneDoc): NonNullable<Drag["base"]> {
  const mats = new Map<string, { ctm: Mat; parentInv: Mat; p: number }>();
  for (const id of doc.roots ?? []) {
    const ctm = ctmOf(id, dom);
    const parent = parentCtmOf(id, dom);
    const parentInv = parent ? invert(parent) : null;
    const par = doc.nodes?.[id]?.parallax;
    if (ctm && parentInv) mats.set(id, { ctm, parentInv, p: typeof par === "number" && Number.isFinite(par) ? par : 1 });
  }
  return { dom, mats };
}

/** Show the camera `next` on the stage: each top-level layer moves as its parallax sees the change. */
function preview(d: Drag, next: Cam): void {
  const dom = live.scene;
  const doc = studio.get().view?.scene;
  if (!dom || !doc) return;
  if (!d.base || d.base.dom !== dom) d.base = baseFor(dom, doc);
  const byP = new Map<number, Mat | null>();
  for (const [id, { ctm, parentInv, p }] of d.base.mats) {
    if (!byP.has(p)) {
      const inv = invert(cameraMatrix(d.cam, d.board, p));
      byP.set(p, inv ? mul(cameraMatrix(next, d.board, p), inv) : null);
    }
    const m = byP.get(p);
    if (m) previewTransform(dom, id, mul(parentInv, mul(m, ctm)));
  }
}

function clearPreview(): void {
  if (live.scene) restoreAll(live.scene);
  patchStage({ camDraft: null });
}

/** Keep the Layout view's frame draft until the view at `rev` (or later) is on screen. */
function clearDraftAt(rev: number): void {
  const done = () => (studio.get().view?.rev ?? 0) >= rev;
  if (done()) {
    patchStage({ camDraft: null });
    return;
  }
  const off = studio.subscribe(() => {
    if (!done()) return;
    off();
    if (!drag) patchStage({ camDraft: null });
  });
  window.setTimeout(() => {
    off();
    if (!drag) patchStage({ camDraft: null });
  }, PENDING_MAX_MS);
}

export const cameraTool: Tool = {
  down(c) {
    const s = studio.get();
    const doc = s.view?.scene;
    // The last gesture's view is still on its way: starting from the old camera would undo it.
    if (!doc || !s.view || busy()) return false;
    const board = { w: Number(doc.width) || 1, h: Number(doc.height) || 1 };
    const layout = s.view.layout === true;
    drag = { mode: modeFor(c), cam: cameraAt(doc, s.frame), board, frame: s.frame, layout, next: null, anchor: null, base: null };
    drag.anchor = outsideCentre(c.startFrame, centreOf(drag)) ? c.startFrame : null;
    patchStage({ gesture: "camera" });
    return true;
  },
  move(c) {
    if (!drag) return;
    if (studio.get().frame !== drag.frame) {
      // The playhead moved under the drag (playback started): the camera to change is gone.
      cameraTool.cancel?.();
      return;
    }
    let start = c.startFrame;
    if (drag.mode === "turn") {
      // Near the centre a turn has no direction: measure it from where the pointer leaves that zone.
      if (!drag.anchor) {
        if (outsideCentre(c.frame, centreOf(drag))) drag.anchor = c.frame;
        return;
      }
      start = drag.anchor;
    }
    const opts = { dragPx: c.screen.y - c.start.y, straight: c.shift };
    if (drag.layout) {
      drag.next = layoutGesture(drag.cam, drag.mode, start, c.frame, opts);
      patchStage({ camDraft: drag.next, readout: { x: c.screen.x, y: c.screen.y, text: cameraReadout(drag.mode, drag.next) } });
      return;
    }
    const out = cameraGesture(drag.cam, drag.mode, drag.board, start, c.frame, opts);
    drag.next = out.cam;
    preview(drag, out.cam);
    patchStage({ readout: { x: c.screen.x, y: c.screen.y, text: cameraReadout(drag.mode, out.cam) } });
  },
  up() {
    const d = drag;
    drag = null;
    patchStage({ gesture: null, readout: null });
    const doc = studio.get().view?.scene;
    if (!d || !d.next || !doc) {
      clearPreview();
      return;
    }
    const ops = cameraOps(doc, d.frame, d.next);
    if (ops.length === 0) {
      clearPreview();
      return;
    }
    const keyed = ops.some((o) => o.op === "key");
    const what = d.mode === "zoom" ? "Zoom camera" : d.mode === "turn" ? "Turn camera" : "Move camera";
    // The preview stays until the new view replaces it (or the edit fails).
    const mine = { since: performance.now(), rev: null as number | null };
    pending = mine;
    void edit(ops, keyed ? `${what} (key at frame ${d.frame})` : what).then((r) => {
      if (pending !== mine) return;
      const rev = r?.data?.rev;
      if (r && typeof rev === "number") {
        mine.rev = rev;
        if (d.layout) clearDraftAt(rev);
      } else {
        pending = null;
        if (!drag) clearPreview();
      }
    });
  },
  cancel() {
    drag = null;
    patchStage({ gesture: null, readout: null });
    clearPreview();
  },
  cursor: () => (stage.get().gesture === "camera" ? "grabbing" : "move"),
};

/** What a turn spins about (frame px): the artboard's centre, or in the Layout view the camera's. */
function centreOf(d: Drag): { x: number; y: number } {
  return d.layout ? { x: d.cam.x, y: d.cam.y } : { x: d.board.w / 2, y: d.board.h / 2 };
}

/** Whether frame point `p` is outside the dead zone around `centre` (TURN_DEAD_PX on screen). */
function outsideCentre(p: { x: number; y: number }, centre: { x: number; y: number }): boolean {
  const r = TURN_DEAD_PX / Math.max(1e-6, viewport().zoom);
  return Math.hypot(p.x - centre.x, p.y - centre.y) >= r;
}

/** Key the whole camera at the playhead (a shot's camera move starts here). */
export function keyCamera(): void {
  const s = studio.get();
  const doc = s.view?.scene;
  if (!doc) return;
  if (doc.kind !== "shot") {
    toast("Only a shot's camera animates");
    return;
  }
  void edit(cameraOps(doc, s.frame, cameraAt(doc, s.frame), { key: true }), `Key camera at frame ${s.frame}`);
}

/** Put the camera back on the artboard: centred, 100%, level (a key when animated). */
export function resetCamera(): void {
  const s = studio.get();
  const doc = s.view?.scene;
  if (!doc) return;
  const ops = cameraOps(doc, s.frame, { x: (Number(doc.width) || 0) / 2, y: (Number(doc.height) || 0) / 2, zoom: 1, rotate: 0 });
  if (ops.length > 0) void edit(ops, "Reset camera");
}
