/** Tests for inspect/anim.ts (run: see selftest.ts). */
import type { SceneDoc, SceneNode } from "../state";
import { ease, findTrack, interpolate, keyProp, keyStateAll, parseHexColor, setPropOps, sharedValue, toggleKeyOps, trackValue, valueAt } from "./anim";
import { eq, near, ok, report, test } from "./selftest";

function doc(nodes: SceneNode[], tracks: SceneDoc["tracks"]): SceneDoc {
  return {
    id: "shot-01",
    name: "Shot",
    kind: "shot",
    width: 1920,
    height: 1080,
    fps: 24,
    duration: 48,
    camera: { x: 960, y: 540, zoom: 1, rotate: 0 },
    rev: 1,
    roots: nodes.map((n) => n.id),
    nodes: Object.fromEntries(nodes.map((n) => [n.id, n])),
    tracks,
  };
}

const sun: SceneNode = { id: "sun", name: "sun", type: "ellipse", x: 100, rx: 10, ry: 10, fill: "#ff0000" };
const sky: SceneNode = { id: "sky", name: "sky", type: "rect", w: 10, h: 10, opacity: 0.5 };

test("eases hit both ends and stay monotone where expected", () => {
  for (const e of ["linear", "ease", "ease-in", "ease-out", "ease-in-out", "back-out", "bounce-out", "elastic-out", "cubic-bezier(0.2,0,0.2,1)"]) {
    near(ease(e, 0), 0, 1e-6, `${e}(0)`);
    near(ease(e, 1), 1, 1e-6, `${e}(1)`);
  }
  near(ease("linear", 0.25), 0.25);
  eq(ease("hold", 0.99), 0);
  ok(ease("ease-in", 0.5) < 0.5, "ease-in starts slow");
  ok(ease("ease-out", 0.5) > 0.5, "ease-out starts fast");
  near(ease("unknown-curve", 0.3), 0.3, 1e-9, "unknown eases are linear");
});

test("trackValue holds outside the keys and interpolates between them", () => {
  const t = { target: "sun", prop: "x", keys: [{ frame: 10, value: 0 }, { frame: 20, value: 100, ease: "hold" }, { frame: 30, value: 200 }] };
  eq(trackValue(t, 0), 0);
  near(trackValue(t, 15) as number, 50);
  eq(trackValue(t, 25), 100, "hold keeps the value until the next key");
  eq(trackValue(t, 30), 200);
  eq(trackValue(t, 99), 200);
});

test("step props hold each key until the next", () => {
  const cel = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 2, value: 1 }, { frame: 4, value: 2 }] };
  eq([1, 2, 3, 4, 9].map((f) => trackValue(cel, f)), [0, 1, 1, 2, 2]);
  eq(trackValue({ target: "title", prop: "weight", keys: [{ frame: 0, value: 400 }, { frame: 10, value: 700 }] }, 5), 400);
  eq(trackValue({ target: "line", prop: "stroke.dash", keys: [{ frame: 0, value: [8, 4] }, { frame: 10, value: [2, 2] }] }, 5), [8, 4]);
});

test("colours and arrays interpolate", () => {
  eq(interpolate("#000000", "#ffffff", 0.5), "#808080");
  eq(parseHexColor("#f00"), [255, 0, 0, 255]);
  eq(interpolate([0, 0], [10, 20], 0.5), [5, 10]);
  eq(interpolate("tomato", "#fff", 0.5), "tomato", "unknown colour forms hold");
});

test("findTrack: scale drives scale_x/scale_y, camera props accept both names", () => {
  const d = doc([sun], [
    { target: "sun", prop: "scale", keys: [{ frame: 0, value: 1 }, { frame: 10, value: 2 }] },
    { target: "camera", prop: "camera.zoom", keys: [{ frame: 0, value: 1 }] },
  ]);
  eq(findTrack(d, "sun", "scale_x")?.prop, "scale");
  eq(keyProp(d, "sun", "scale_y"), "scale", "keys go to the existing track");
  eq(findTrack(d, "camera", "zoom")?.prop, "camera.zoom");
  eq(keyProp(d, "camera", "x"), "x");
  near(valueAt(d, sun, "scale_x", 5) as number, 1.5);
});

test("valueAt uses defaults and nested stroke props", () => {
  const n: SceneNode = { id: "p", name: "p", type: "path", stroke: "#123456" };
  const d = doc([n], []);
  eq(valueAt(d, n, "opacity", 0), 1);
  eq(valueAt(d, n, "stroke.color", 0), "#123456");
  eq(valueAt(d, n, "stroke.width", 0), 2);
  eq(valueAt(d, n, "blend", 0), "normal");
});

test("setPropOps keys animated props and batches the rest", () => {
  const d = doc([sun, sky], [{ target: "sun", prop: "x", keys: [{ frame: 0, value: 100 }, { frame: 10, value: 200 }] }]);
  eq(setPropOps(d, ["sun", "sky"], "x", 5, 4), [
    { op: "update", target: "sky", set: { x: 5 } },
    { op: "key", target: "sun", prop: "x", frame: 4, value: 5 },
  ]);
  eq(setPropOps(d, ["sky", "sun"], "y", 7, 0), [{ op: "update", targets: ["sky", "sun"], set: { y: 7 } }]);
});

test("toggleKeyOps removes keys only when every target has one", () => {
  const d = doc([sun, sky], [
    { target: "sun", prop: "x", keys: [{ frame: 4, value: 1 }] },
    { target: "sky", prop: "x", keys: [{ frame: 8, value: 1 }] },
  ]);
  eq(keyStateAll(d, ["sun", "sky"], "x", 4), "anim");
  eq(toggleKeyOps(d, ["sun", "sky"], "x", 4), [{ op: "key", target: "sky", prop: "x", frame: 4, value: 1 }]);
  eq(toggleKeyOps(d, ["sun"], "x", 4), [{ op: "unkey", target: "sun", prop: "x", frame: 4 }]);
  eq(keyStateAll(d, ["sun"], "opacity", 4), "none");
});

test("toggleKeyOps keys the interpolated value at the frame", () => {
  const d = doc([sun, sky], [
    { target: "sun", prop: "x", keys: [{ frame: 0, value: 200, ease: "linear" }, { frame: 30, value: 900, ease: "linear" }] },
    { target: "camera", prop: "zoom", keys: [{ frame: 0, value: 1, ease: "linear" }, { frame: 10, value: 2, ease: "linear" }] },
  ]);
  const [op] = toggleKeyOps(d, ["sun"], "x", 12);
  eq(op.op, "key");
  near(op.value as number, 480);
  eq(toggleKeyOps(d, ["sky"], "opacity", 3), [{ op: "key", target: "sky", prop: "opacity", frame: 3, value: 0.5 }]);
  const [cam] = toggleKeyOps(d, ["camera"], "zoom", 5);
  near(cam.value as number, 1.5);
  eq(toggleKeyOps(d, ["camera"], "x", 5), [{ op: "key", target: "camera", prop: "x", frame: 5, value: 960 }]);
});

test("sharedValue reports mixed values", () => {
  const d = doc([sun, sky], []);
  eq(sharedValue(d, [sun, sky], "x", 0).mixed, true);
  eq(sharedValue(d, [sun, sky], "rotate", 0), { value: 0, mixed: false });
});

report("anim");
