/** Tests for tools/camera.ts cameraOps (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import type { SceneDoc, Track } from "../state";
import { cameraOps } from "./camera";

function shot(tracks: Track[], kind: "shot" | "still" = "shot"): SceneDoc {
  return {
    id: "s",
    name: "s",
    kind,
    width: 200,
    height: 100,
    fps: 24,
    duration: 72,
    camera: { x: 100, y: 50, zoom: 1, rotate: 0 },
    rev: 1,
    roots: [],
    nodes: {},
    tracks,
  } as SceneDoc;
}

const panX: Track = { target: "camera", prop: "x", keys: [{ frame: 0, value: 100 }, { frame: 60, value: 160 }] };

test("a still (or a shot without camera keys) sets the camera once", () => {
  eq(cameraOps(shot([], "still"), 0, { x: 120, y: 50, zoom: 1, rotate: 0 }), [{ op: "scene", set: { "camera.x": 120 } }]);
  eq(cameraOps(shot([]), 30, { x: 120, y: 40, zoom: 1, rotate: 0 }), [{ op: "scene", set: { "camera.x": 120, "camera.y": 40 } }]);
});

test("an animated camera keys every changed prop at the frame; a new track keeps its value at the other keys", () => {
  const ops = cameraOps(shot([panX]), 30, { x: 150, y: 40, zoom: 1, rotate: 0 });
  eq(ops, [
    { op: "key", target: "camera", prop: "x", frame: 30, value: 150 },
    { op: "key", target: "camera", prop: "y", frame: 0, value: 50 },
    { op: "key", target: "camera", prop: "y", frame: 60, value: 50 },
    { op: "key", target: "camera", prop: "y", frame: 30, value: 40 },
  ]);
  eq(cameraOps(shot([panX]), 30, { x: 130, y: 50, zoom: 1, rotate: 0 }), [], "no change, no ops");
});

test("Key camera keys all four props without changing the picture", () => {
  const ops = cameraOps(shot([]), 12, { x: 100, y: 50, zoom: 1, rotate: 0 }, { key: true });
  eq(ops.map((o) => `${o.op} ${String(o.prop)}@${String(o.frame)}=${String(o.value)}`), ["key x@12=100", "key y@12=50", "key zoom@12=1", "key rotate@12=0"]);
});

report("camera");
