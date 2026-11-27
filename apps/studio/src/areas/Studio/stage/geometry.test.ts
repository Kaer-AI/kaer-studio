/** Tests for transformOps in stage/geometry.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import { studio, type SceneNode, type Track } from "../state";
import { transformOps, type NodeFrame } from "./geometry";
import { composeNode, IDENTITY, type NodeTransform } from "./matrix";

const FRAME = 12;
const sun: SceneNode = { id: "sun", name: "sun", type: "ellipse", rx: 10, ry: 10 };
const shown: NodeTransform = { x: 0, y: 0, rotate: 0, scale_x: 1.5, scale_y: 1.5 };
const grow: Track = { target: "sun", prop: "scale", keys: [{ frame: 0, value: 1, ease: "ease-in-out" }, { frame: 24, value: 2 }] };
const copied = [{ frame: 0, value: 1, ease: "ease-in-out" }, { frame: 24, value: 2 }];

/** transformOps for `sun` (shown at 1.5×) moved to `to`, with these tracks. */
function opsFor(tracks: Track[], to: Partial<NodeTransform>): Record<string, unknown>[] {
  studio.update((s) => ({
    ...s,
    frame: FRAME,
    view: {
      scene: {
        id: "shot",
        name: "shot",
        kind: "shot",
        width: 100,
        height: 100,
        fps: 24,
        duration: 48,
        camera: { x: 50, y: 50, zoom: 1, rotate: 0 },
        rev: 1,
        roots: ["sun"],
        nodes: { sun },
        tracks,
      },
      rev: 1,
      svg: "",
      geom: {},
      frame: FRAME,
    },
  }));
  const pivot = { x: 0, y: 0 };
  const f: NodeFrame = { id: "sun", node: sun, ctm: IDENTITY, parent: IDENTITY, local: IDENTITY, pivot, shown, box: null };
  return transformOps([f], new Map([["sun", composeNode({ ...shown, ...to }, pivot)]]));
}

test("static props become one update", () => {
  eq(opsFor([], { x: 5, scale_x: 3 }), [{ op: "update", target: "sun", set: { x: 5, scale_x: 3 } }]);
});

test("animated props are keyed at the current frame", () => {
  const ops = opsFor([{ target: "sun", prop: "x", keys: [{ frame: 0, value: 0 }] }], { x: 5, y: 2 });
  eq(ops, [
    { op: "key", target: "sun", prop: "x", frame: FRAME, value: 5 },
    { op: "update", target: "sun", set: { y: 2 } },
  ]);
});

test("a uniform drag keeps keying the uniform scale track", () => {
  eq(opsFor([grow], { scale_x: 3, scale_y: 3 }), [{ op: "key", target: "sun", prop: "scale", frame: FRAME, value: 3 }]);
});

test("a one-axis drag splits the scale track and keeps the other factor", () => {
  eq(opsFor([grow], { scale_x: 3 }), [
    { op: "keys", target: "sun", prop: "scale_x", keys: copied, replace: true },
    { op: "keys", target: "sun", prop: "scale_y", keys: copied, replace: true },
    { op: "unkey", target: "sun", prop: "scale" },
    { op: "key", target: "sun", prop: "scale_x", frame: FRAME, value: 3 },
  ]);
});

test("an axis track applied after the scale track keeps its own keys", () => {
  const own: Track = { target: "sun", prop: "scale_x", keys: [{ frame: 0, value: 1.5 }] };
  eq(opsFor([grow, own], { scale_y: 3 }), [
    { op: "keys", target: "sun", prop: "scale_y", keys: copied, replace: true },
    { op: "unkey", target: "sun", prop: "scale" },
    { op: "key", target: "sun", prop: "scale_y", frame: FRAME, value: 3 },
  ]);
  eq(
    opsFor([own, grow], { scale_x: 3 })[0],
    { op: "keys", target: "sun", prop: "scale_x", keys: copied, replace: true },
    "an axis track the scale track overrides takes its keys",
  );
});

test("a resize that keys the scale keys its position shift, holding the old position", () => {
  eq(opsFor([grow], { scale_x: 3, scale_y: 3, x: -15 }), [
    {
      op: "keys",
      target: "sun",
      prop: "x",
      keys: [
        { frame: 0, value: 0, ease: "ease-in-out" },
        { frame: FRAME, value: -15 },
        { frame: 24, value: 0 },
      ],
    },
    { op: "key", target: "sun", prop: "scale", frame: FRAME, value: 3 },
  ]);
});

test("a rotation about another point keys the orbit when rotate is animated", () => {
  const spin: Track = { target: "sun", prop: "rotate", keys: [{ frame: 0, value: 0 }, { frame: 48, value: 90 }] };
  eq(opsFor([spin], { rotate: 30, x: 4, y: -2 }), [
    { op: "keys", target: "sun", prop: "x", keys: [{ frame: 0, value: 0 }, { frame: FRAME, value: 4 }, { frame: 48, value: 0 }] },
    { op: "keys", target: "sun", prop: "y", keys: [{ frame: 0, value: 0 }, { frame: FRAME, value: -2 }, { frame: 48, value: 0 }] },
    { op: "key", target: "sun", prop: "rotate", frame: FRAME, value: 30 },
  ]);
});

test("moving a node with animated scale stays a static update", () => {
  eq(opsFor([grow], { x: 5, y: 1 }), [{ op: "update", target: "sun", set: { x: 5, y: 1 } }]);
});

test("a resize of a node with static scale stays one update", () => {
  const slide: Track = { target: "sun", prop: "y", keys: [{ frame: 0, value: 0 }] };
  eq(opsFor([slide], { scale_x: 3, x: -15 }), [{ op: "update", target: "sun", set: { x: -15, scale_x: 3 } }]);
});

report("geometry");
