/** Tests for stage/layout.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import type { SceneDoc, View } from "../state";
import { cameraAt, cameraStops, layoutBox } from "./layout";

const doc = {
  id: "s",
  name: "S",
  kind: "shot",
  width: 200,
  height: 100,
  fps: 24,
  duration: 25,
  roots: ["bg", "kid"],
  nodes: { bg: { id: "bg", type: "rect" }, kid: { id: "kid", type: "rect" } },
  camera: { x: 100, y: 50, zoom: 1, rotate: 0 },
  tracks: [{ target: "camera", prop: "x", keys: [{ frame: 0, value: 100 }, { frame: 12, value: 300 }] }],
} as unknown as SceneDoc;

const m = [1, 0, 0, 1, 0, 0] as [number, number, number, number, number, number];
const view = {
  scene: doc,
  rev: 1,
  svg: "",
  frame: 0,
  layout: true,
  geom: { bg: { bounds: [0, 0, 400, 100], ctm: m, parent_ctm: m }, kid: { bounds: [50, 20, 0, 0], ctm: m, parent_ctm: m } },
} as unknown as View;

test("the camera's stops: its keys and the shot's ends", () => {
  eq(cameraStops(doc), [0, 12, 24]);
  eq(cameraStops({ ...doc, kind: "still", tracks: [] } as SceneDoc), [0]);
  eq(cameraAt(doc, 12), { x: 300, y: 50, zoom: 1, rotate: 0 });
});

test("a Layout-view fit covers the layers and every place the camera goes", () => {
  // The background runs to 400; the camera pans its frame to x 200..400.
  eq(layoutBox(view), { x: 0, y: 0, w: 400, h: 100 });
  const zoomedOut = { ...view, scene: { ...doc, camera: { x: 100, y: 50, zoom: 0.5, rotate: 0 }, tracks: [] } } as unknown as View;
  // At 50% the frame is twice the artboard about its centre (the background still reaches 400).
  eq(layoutBox(zoomedOut), { x: -100, y: -50, w: 500, h: 200 });
});

report("layout");
