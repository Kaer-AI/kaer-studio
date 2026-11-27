/** Tests for timeline/keyclip.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import type { SceneDoc, Track } from "../state";
import { adjacentKey, celHolds, copyKeys, duplicateOps, keysInMarquee, pasteOps, shiftFramesOps, tracksFor } from "./keyclip";

const tracks: Track[] = [
  { target: "ball", prop: "y", keys: [{ frame: 0, value: 100, ease: "ease-out" }, { frame: 12, value: 400 }, { frame: 24, value: 100 }] },
  { target: "ball", prop: "x", keys: [{ frame: 0, value: 0 }, { frame: 24, value: 600 }] },
  { target: "camera", prop: "zoom", keys: [{ frame: 6, value: 1.2 }] },
];
const alive = (id: string) => id === "ball" || id === "box" || id === "camera";

test("copy keeps values and eases, frames relative to the first key", () => {
  eq(copyKeys(tracks, [{ target: "ball", prop: "y", frame: 12 }, { target: "ball", prop: "y", frame: 0 }, { target: "ball", prop: "x", frame: 0 }]), [
    { target: "ball", prop: "x", offset: 0, value: 0 },
    { target: "ball", prop: "y", offset: 0, value: 100, ease: "ease-out" },
    { target: "ball", prop: "y", offset: 12, value: 400 },
  ]);
  eq(copyKeys(tracks, [{ target: "ball", prop: "y", frame: 5 }]), [], "a missing key copies nothing");
});

test("paste lands the first key on the playhead, one key op per key", () => {
  const clip = copyKeys(tracks, [{ target: "ball", prop: "y", frame: 0 }, { target: "ball", prop: "y", frame: 12 }]);
  eq(pasteOps(clip, 30, { duration: 48, exists: alive }), {
    ops: [
      { op: "key", target: "ball", prop: "y", frame: 30, value: 100, ease: "ease-out" },
      { op: "key", target: "ball", prop: "y", frame: 42, value: 400 },
    ],
    keys: [
      { target: "ball", prop: "y", frame: 30 },
      { target: "ball", prop: "y", frame: 42 },
    ],
    skipped: 0,
  });
});

test("keys past the last frame or on a deleted target are left out and counted", () => {
  const clip = copyKeys(tracks, [{ target: "ball", prop: "y", frame: 0 }, { target: "ball", prop: "y", frame: 24 }]);
  const p = pasteOps(clip, 30, { duration: 48, exists: alive });
  eq(p.keys, [{ target: "ball", prop: "y", frame: 30 }]);
  eq(p.skipped, 1);
  eq(pasteOps(clip, 0, { duration: 48, exists: () => false }).skipped, 2, "gone target");
});

test("keys from one node paste onto the selected layers instead", () => {
  const clip = copyKeys(tracks, [{ target: "ball", prop: "y", frame: 12 }]);
  eq(pasteOps(clip, 4, { duration: 48, exists: alive, onto: ["box"] }).ops, [{ op: "key", target: "box", prop: "y", frame: 4, value: 400 }]);
  eq(pasteOps(clip, 4, { duration: 48, exists: alive, onto: ["ball", "box"] }).ops, [{ op: "key", target: "ball", prop: "y", frame: 4, value: 400 }], "the source among the selection keeps its own target");
  const cam = copyKeys(tracks, [{ target: "camera", prop: "zoom", frame: 6 }]);
  eq(pasteOps(cam, 2, { duration: 48, exists: alive, onto: ["box"], camera: "camera" }).ops, [{ op: "key", target: "camera", prop: "zoom", frame: 2, value: 1.2 }], "camera keys stay on the camera");
});

test("alt-drag duplicates by the drag delta and keeps the originals", () => {
  eq(duplicateOps(tracks, [{ target: "ball", prop: "y", frame: 12 }, { target: "ball", prop: "x", frame: 0 }], 30, 48).ops, [
    { op: "key", target: "ball", prop: "x", frame: 30, value: 0 },
    { op: "key", target: "ball", prop: "y", frame: 42, value: 400 },
  ]);
  eq(duplicateOps(tracks, [{ target: "ball", prop: "y", frame: 12 }], 0, 48).ops, [], "no move, no copy");
});

test("marquee picks keys whose diamond centre is inside, per row band", () => {
  const rows = [
    { target: "camera", tracks: [tracks[2]] },
    { target: "ball", tracks: [tracks[0], tracks[1]] },
  ];
  // ppf 10: frame f's centre at 10f + 5. Row 1 spans y 24–48.
  eq(keysInMarquee(rows, { x0: 0, y0: 30, x1: 130, y1: 40 }, 24, 10), [
    { target: "ball", prop: "y", frame: 0 },
    { target: "ball", prop: "y", frame: 12 },
    { target: "ball", prop: "x", frame: 0 },
  ]);
  eq(keysInMarquee(rows, { x0: 70, y0: 40, x1: 50, y1: 2 }, 24, 10), [{ target: "camera", prop: "zoom", frame: 6 }], "reversed corners");
  eq(keysInMarquee(rows, { x0: 0, y0: 200, x1: 500, y1: 300 }, 24, 10), [], "below the last row");
});

test("previous / next key: the selected layers' keys, else every key", () => {
  const tracks: Track[] = [
    { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 4, value: 1 }, { frame: 8, value: 2 }] },
    { target: "sun", prop: "x", keys: [{ frame: 2, value: 0 }, { frame: 6, value: 9 }] },
  ];
  eq([adjacentKey(tracks, ["hana"], 5, -1), adjacentKey(tracks, ["hana"], 5, 1)], [4, 8]);
  eq([adjacentKey(tracks, [], 5, -1), adjacentKey(tracks, [], 5, 1)], [4, 6], "nothing selected: any key");
  eq([adjacentKey(tracks, ["hana"], 0, -1), adjacentKey(tracks, ["hana"], 8, 1)], [null, null], "none past the ends");
  eq(adjacentKey(tracks, ["moon"], 3, 1), null, "a selection without keys");
});

const cels: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 2, value: 1 }, { frame: 3, value: 2 }, { frame: 6, value: 3 }] };

test("insert frame: the drawing at the playhead holds one frame longer", () => {
  const r = shiftFramesOps([cels], 2, 1, 24, false);
  eq(r.ops, [{ op: "keys", target: "hana", prop: "cel", replace: true, keys: [{ frame: 0, value: 0 }, { frame: 2, value: 1 }, { frame: 4, value: 2 }, { frame: 7, value: 3 }] }]);
  eq([r.moved, r.dropped, r.duration], [2, 0, null]);
  eq(shiftFramesOps([cels], 6, 1, 24, false).ops, [], "nothing after the playhead");
});

test("remove frame: shortens the hold, a one-frame hold gives way to the next drawing", () => {
  const inHold = shiftFramesOps([cels], 4, -1, 24, false);
  eq((inHold.ops[0].keys as { frame: number }[]).map((k) => k.frame), [0, 2, 3, 5]);
  const single = shiftFramesOps([cels], 2, -1, 24, false);
  eq(single.ops[0].keys, [{ frame: 0, value: 0 }, { frame: 2, value: 2 }, { frame: 5, value: 3 }]);
  eq([single.moved, single.dropped], [2, 1]);
});

test("frame shifts keep eases, grow the shot when keys pass its end, and retime the whole shot with nothing selected", () => {
  const eased = shiftFramesOps(tracks.slice(0, 1), 0, 1, 25, false);
  eq(eased.ops, [{ op: "keys", target: "ball", prop: "y", replace: true, keys: [{ frame: 0, value: 100, ease: "ease-out" }, { frame: 13, value: 400 }, { frame: 25, value: 100 }] }, { op: "scene", set: { duration: 26 } }]);
  eq(eased.duration, 26);
  const whole = shiftFramesOps(tracks, 12, -1, 25, true);
  eq(whole.ops.map((o) => o.op), ["keys", "keys", "scene"], "y and x move, camera zoom at 6 stays, the shot shrinks");
  eq(whole.duration, 24);
});

test("tracks for a selection include what is inside selected groups", () => {
  const d = {
    nodes: { g: { id: "g", name: "g", type: "group", children: ["ball"] }, ball: { id: "ball", name: "ball", type: "ellipse" }, hana: { id: "hana", name: "hana", type: "paint" } },
    tracks: [...tracks, cels],
  } as unknown as SceneDoc;
  eq(tracksFor(d, ["g"]).map((t) => `${t.target}.${t.prop}`), ["ball.y", "ball.x"]);
  eq(tracksFor(d, []).length, 4, "nothing selected: every track, the camera too");
});

test("cel holds read like an exposure sheet", () => {
  eq(celHolds(cels, 24), [{ from: 0, to: 2, drawing: 1 }, { from: 2, to: 3, drawing: 2 }, { from: 3, to: 6, drawing: 3 }, { from: 6, to: 24, drawing: 4 }]);
  const repeat: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 0 }, { frame: 4, value: 0 }, { frame: 8, value: 1 }, { frame: 30, value: 2 }] };
  eq(celHolds(repeat, 24), [{ from: 0, to: 8, drawing: 1 }, { from: 8, to: 24, drawing: 2 }], "a repeated drawing continues its bar; keys past the end are left out");
  eq(celHolds(tracks[0], 24), [], "only cel tracks");
  const late: Track = { target: "hana", prop: "cel", keys: [{ frame: 10, value: 1 }, { frame: 16, value: 0 }] };
  eq(celHolds(late, 24), [{ from: 0, to: 16, drawing: 2 }, { from: 16, to: 24, drawing: 1 }], "the first drawing shows from frame 0");
  const past: Track = { target: "hana", prop: "cel", keys: [{ frame: 0, value: 1 }, { frame: 6, value: 5 }, { frame: 12, value: 9 }] };
  eq(celHolds(past, 24, 2), [{ from: 0, to: 24, drawing: 2 }], "values past the last cel show the last cel, one bar");
});

report("keyclip");
