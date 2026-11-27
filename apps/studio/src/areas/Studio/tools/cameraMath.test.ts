/** Tests for tools/cameraMath.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import { apply, chain, rotate, scale, translate, type Mat, type Pt } from "../stage/matrix";
import { cameraCorners, cameraGesture, cameraMatrix, cameraReadout, layoutGesture, wrapDeg, type Cam } from "./cameraMath";

const board = { w: 200, h: 100 };
/** World → frame, as kaer-core builds it. */
const camMat = (c: Cam): Mat => chain(translate(board.w / 2, board.h / 2), scale(c.zoom), rotate(-c.rotate), translate(-c.x, -c.y));
// Cameras are rounded (0.01 px, 0.01°): agree to a tenth of a pixel.
const near = (a: Pt, b: Pt) => Math.abs(a.x - b.x) < 0.1 && Math.abs(a.y - b.y) < 0.1;

/** The new camera shows every world point where the preview puts the old picture. */
function agrees(cam: Cam, out: { cam: Cam; preview: Mat }): boolean {
  return [{ x: 0, y: 0 }, { x: 37, y: -12 }, { x: 150, y: 80 }].every((p) => near(apply(camMat(out.cam), p), apply(out.preview, apply(camMat(cam), p))));
}

test("moving: the picture follows the pointer, at any zoom and turn", () => {
  const cam: Cam = { x: 100, y: 50, zoom: 2, rotate: 30 };
  const out = cameraGesture(cam, "move", board, { x: 10, y: 10 }, { x: 30, y: 5 });
  eq(agrees(cam, out), true);
  const flat = cameraGesture({ x: 100, y: 50, zoom: 1, rotate: 0 }, "move", board, { x: 0, y: 0 }, { x: 40, y: 3 }, { straight: true });
  eq(flat.cam, { x: 60, y: 50, zoom: 1, rotate: 0 }, "Shift keeps it level");
});

test("zooming about the frame centre: drag up to get closer", () => {
  const cam: Cam = { x: 100, y: 50, zoom: 1, rotate: 0 };
  const out = cameraGesture(cam, "zoom", board, { x: 0, y: 0 }, { x: 0, y: 0 }, { dragPx: -160 });
  eq(out.cam.zoom, 2);
  eq(agrees(cam, out), true);
  eq(cameraGesture(cam, "zoom", board, { x: 0, y: 0 }, { x: 0, y: 0 }, { dragPx: 100000 }).cam.zoom, 0.05, "clamped");
});

test("turning: the picture turns with the pointer about the centre", () => {
  const cam: Cam = { x: 100, y: 50, zoom: 1.5, rotate: 10 };
  const out = cameraGesture(cam, "turn", board, { x: 150, y: 50 }, { x: 100, y: 100 });
  eq(out.cam.rotate, -80, "a quarter turn clockwise on screen turns the camera back 90°");
  eq(agrees(cam, out), true);
  eq(wrapDeg(190), -170);
  eq(wrapDeg(-180), 180);
});

test("readouts", () => {
  const cam: Cam = { x: 12.34, y: 6, zoom: 1.234, rotate: -15.56 };
  eq([cameraReadout("move", cam), cameraReadout("zoom", cam), cameraReadout("turn", cam)], ["12.3, 6", "123.4%", "-15.6°"]);
});

test("parallax: layers see the camera scaled by their parallax (kaer-core camera_matrix)", () => {
  const cam: Cam = { x: 140, y: 30, zoom: 1.5, rotate: 20 };
  const pts: Pt[] = [{ x: 0, y: 0 }, { x: 37, y: -12 }, { x: 150, y: 80 }];
  eq(pts.every((p) => near(apply(cameraMatrix(cam, board), p), apply(camMat(cam), p))), true, "p = 1 is the camera");
  eq(pts.every((p) => near(apply(cameraMatrix(cam, board, 0), p), p)), true, "p = 0 does not move");
  // Moving the camera 40 px right moves a half-parallax layer 20 px left on screen (a full one 40).
  const a: Cam = { x: 100, y: 50, zoom: 1, rotate: 0 };
  const b: Cam = { ...a, x: 140 };
  const shift = (p: number) => apply(cameraMatrix(b, board, p), { x: 10, y: 10 }).x - apply(cameraMatrix(a, board, p), { x: 10, y: 10 }).x;
  eq([shift(1), shift(0.5), shift(0)], [-40, -20, 0]);
});

test("layout view: the camera frame's corners are the artboard seen back through the camera", () => {
  const cam: Cam = { x: 140, y: 30, zoom: 1.5, rotate: 20 };
  const art = [{ x: 0, y: 0 }, { x: board.w, y: 0 }, { x: board.w, y: board.h }, { x: 0, y: board.h }];
  const back = cameraCorners(cam, board).map((p) => apply(cameraMatrix(cam, board), p));
  eq(back.every((p, i) => near(p, art[i])), true, "corners land on the artboard's");
  eq(cameraCorners({ x: board.w / 2, y: board.h / 2, zoom: 1, rotate: 0 }, board), art, "the centred camera frames the artboard");
});

test("layout view: the frame follows the pointer, zoom up is closer, a turn spins the frame", () => {
  const cam: Cam = { x: 100, y: 50, zoom: 2, rotate: 10 };
  eq(layoutGesture(cam, "move", { x: 10, y: 10 }, { x: 40, y: 5 }), { ...cam, x: 130, y: 45 });
  eq(layoutGesture(cam, "move", { x: 10, y: 10 }, { x: 40, y: 5 }, { straight: true }), { ...cam, x: 130, y: 50 });
  eq(layoutGesture(cam, "zoom", { x: 0, y: 0 }, { x: 0, y: 0 }, { dragPx: -160 }).zoom, 4);
  // A quarter turn of the pointer about the frame's centre turns the camera a quarter the same way.
  eq(layoutGesture(cam, "turn", { x: 200, y: 50 }, { x: 100, y: 150 }).rotate, 100);
});

report("cameraMath");
