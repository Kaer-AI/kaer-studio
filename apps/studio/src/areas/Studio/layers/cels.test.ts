/** Tests for layers/cels.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import type { SceneDoc, SceneNode, Track } from "../state";
import { celAt, celsOf, newCelId, newCelOps, onionFrames, onionGhosts, showCelOps } from "./cels";

const ink = { id: "c1", tiles: { "0,0": "aa", "1,0": "bb" } };
const layer = (extra: Partial<SceneNode> = {}): SceneNode => ({ id: "hana", name: "hana", type: "paint", w: 64, h: 64, cels: [ink, { id: "c2", tiles: {} }], cel: 0, ...extra });

function doc(tracks: Track[], node: SceneNode): SceneDoc {
  return {
    id: "shot",
    name: "shot",
    kind: "shot",
    width: 64,
    height: 64,
    fps: 24,
    duration: 48,
    camera: { x: 32, y: 32, zoom: 1, rotate: 0 },
    rev: 3,
    roots: [node.id],
    nodes: { [node.id]: node },
    tracks,
  } as SceneDoc;
}

const onTwos: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 2, value: 1 }, { frame: 4, value: 0 }] };

test("the shown cel holds from each key to the next", () => {
  const n = layer();
  const d = doc([onTwos], n);
  eq([0, 1, 2, 3, 4, 40].map((f) => celAt(d, n, f)), [0, 0, 1, 1, 0, 0]);
  eq(celAt(doc([], layer({ cel: 1 })), layer({ cel: 1 }), 9), 1, "static cel without a track");
  eq(celAt(doc([], layer({ cel: 7 })), layer({ cel: 7 }), 0), 1, "clamped to the last cel");
  eq(celsOf({ id: "r", name: "r", type: "rect" }), [], "not a paint layer");
});

test("new cel ids skip used ones", () => {
  eq(newCelId([{ id: "c1" }, { id: "c3" }]), "c4");
  eq(newCelId([{ id: "c1" }]), "c2");
  eq(newCelId([]), "c1");
});

test("a new cel at a later frame keys the old drawing before it", () => {
  const n = layer();
  eq(newCelOps(doc([], n), n, 6), [
    { op: "update", target: "hana", set: { cels: [ink, { id: "c2", tiles: {} }, { id: "c3" }] } },
    { op: "keys", target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 6, value: 2 }] },
  ]);
});

test("with a cel track, one key shows the new cel and later keys stay", () => {
  const n = layer();
  eq(newCelOps(doc([onTwos], n), n, 3)[1], { op: "key", target: "hana", prop: "cel", frame: 3, value: 2 });
});

test("a new cel before a track's first key keeps the frames before it", () => {
  const n = layer();
  const late: Track = { target: "hana", prop: "cel", keys: [{ frame: 10, value: 1 }, { frame: 20, value: 0 }] };
  eq(newCelOps(doc([late], n), n, 4)[1], { op: "keys", target: "hana", prop: "cel", keys: [{ frame: 0, value: 1 }, { frame: 4, value: 2 }] }, "frames 0-3 still show drawing 2");
  eq(newCelOps(doc([late], n), n, 10)[1], { op: "key", target: "hana", prop: "cel", frame: 10, value: 2 }, "on the first key: one key");
});

test("stepping the drawing changes it from the playhead on", () => {
  const n = layer();
  eq(showCelOps(doc([], n), n, 5, 1), [{ op: "keys", target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 5, value: 1 }] }], "no track: frames before keep theirs");
  eq(showCelOps(doc([], n), n, 0, 1), [{ op: "update", target: "hana", set: { cel: 1 } }], "at frame 0: the layer's own cel");
  eq(showCelOps(doc([onTwos], n), n, 3, 0), [{ op: "key", target: "hana", prop: "cel", frame: 3, value: 0 }], "a track: one key");
  const still = { ...doc([], n), kind: "still" } as SceneDoc;
  eq(showCelOps(still, n, 5, 1), [{ op: "update", target: "hana", set: { cel: 1 } }], "a still has no keys");
});

test("at frame 0 without a track the new cel becomes the static one", () => {
  const n = layer();
  eq(newCelOps(doc([], n), n, 0), [{ op: "update", target: "hana", set: { cels: [ink, { id: "c2", tiles: {} }, { id: "c3" }], cel: 2 } }]);
});

test("copying starts the new cel from the drawing shown at the frame", () => {
  const n = layer();
  const ops = newCelOps(doc([onTwos], n), n, 1, true);
  eq((ops[0].set as { cels: unknown[] }).cels[2], { id: "c3", tiles: { "0,0": "aa", "1,0": "bb" } });
});

test("onion skin ghosts the neighbouring drawings, not repeated frames", () => {
  const three = layer({ cels: [ink, { id: "c2", tiles: {} }, { id: "c3", tiles: {} }] });
  const keys: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 2, value: 1 }, { frame: 4, value: 1 }, { frame: 6, value: 2 }] };
  const d = doc([keys], three);
  eq(onionFrames(d, three, 0, 47), { prev: null, next: 2 }, "first drawing");
  eq(onionFrames(d, three, 3, 47), { prev: 0, next: 6 }, "inside a hold");
  eq(onionFrames(d, three, 5, 47), { prev: 0, next: 6 }, "a key repeating the drawing is part of it");
  eq(onionFrames(d, three, 9, 47), { prev: 2, next: null }, "after the last key: the run starts at its first key");
  eq(onionFrames(d, three, 1, 47), { prev: null, next: 2 });
});

test("onion skin leaves out runs showing the drawing on screen", () => {
  const n = layer();
  const aba: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 4, value: 1 }, { frame: 8, value: 0 }, { frame: 12, value: 1 }] };
  eq(onionGhosts(doc([aba], n), n, 9, 47, 2, 2), { prev: [4], next: [12] }, "drawing 1 at frame 0 is the one on screen");
});

test("onion skin without cel keys shows the frames either side", () => {
  const n = layer();
  eq(onionFrames(doc([], n), n, 5, 47), { prev: 4, next: 6 });
  eq(onionFrames(doc([], n), n, 0, 47), { prev: null, next: 1 });
  eq(onionFrames(doc([], n), n, 47, 47), { prev: 46, next: null });
  eq(onionFrames(doc([], n), null, 3, 47), { prev: 2, next: 4 }, "no paint layer");
});

test("onion skin can ghost several drawings each side, nearest first", () => {
  const four = layer({ cels: [ink, { id: "c2", tiles: {} }, { id: "c3", tiles: {} }, { id: "c4", tiles: {} }] });
  const keys: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 2, value: 1 }, { frame: 4, value: 1 }, { frame: 6, value: 2 }, { frame: 8, value: 3 }, { frame: 40, value: 0 }] };
  const d = doc([keys], four);
  eq(onionGhosts(d, four, 7, 47, 3, 2), { prev: [2, 0], next: [8, 40] }, "the run 2-5 is one drawing");
  eq(onionGhosts(d, four, 7, 20, 1, 3), { prev: [2], next: [8] }, "past the last frame is left out");
  eq(onionGhosts(doc([], four), four, 1, 47, 3, 0), { prev: [0], next: [] }, "without keys: frames either side, clamped");
});

test("line and colour layers get their new cels in one edit", () => {
  const line = layer();
  const color = layer({ id: "hana-color", name: "colour", cels: [{ id: "c1", tiles: {} }] });
  const d = { ...doc([onTwos], line), roots: ["hana", "hana-color"], nodes: { hana: line, "hana-color": color } } as SceneDoc;
  const ops = [line, color].flatMap((n) => newCelOps(d, n, 3));
  eq(ops.length, 4, "an update and a key or keys for each layer");
  eq(ops[1], { op: "key", target: "hana", prop: "cel", frame: 3, value: 2 }, "the keyed layer adds one key");
  eq(ops[3], { op: "keys", target: "hana-color", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 3, value: 1 }] }, "the unkeyed layer keys its old drawing too");
});

report("cels");
