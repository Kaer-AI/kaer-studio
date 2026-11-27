/** Tests for timeline/range.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import { playBounds, playStart, wrapFrame } from "./range";

test("the loop range belongs to its scene and is clamped to the shot", () => {
  eq(playBounds({ key: "p/s", from: 4, to: 12 }, "p/s", 24), { from: 4, to: 12, ranged: true });
  eq(playBounds({ key: "p/s", from: 12, to: 4 }, "p/s", 24), { from: 4, to: 12, ranged: true }, "either order");
  eq(playBounds({ key: "p/s", from: 4, to: 12 }, "p/other", 24), { from: 0, to: 23, ranged: false }, "another scene");
  eq(playBounds({ key: "p/s", from: 20, to: 90 }, "p/s", 24), { from: 20, to: 23, ranged: true }, "past the end");
  eq(playBounds({ key: "p/s", from: 7, to: 7 }, "p/s", 24).ranged, false, "one frame is no range");
  eq(playBounds({ key: "p/s", from: 0, to: 23 }, "p/s", 24).ranged, false, "the whole shot");
  eq(playBounds(null, "p/s", 1), { from: 0, to: 0, ranged: false });
});

test("playback wraps inside the range and starts in it", () => {
  const b = { from: 4, to: 7, ranged: true };
  eq([3, 4, 7, 8, 9, 12].map((t) => wrapFrame(t, b, true)), [4, 4, 7, 4, 5, 4]);
  eq(wrapFrame(8, b, false), null, "no loop: stops past the end");
  eq([0, 4, 5, 7, 20].map((f) => playStart(f, b)), [4, 4, 5, 4, 4]);
  eq(playStart(23, { from: 0, to: 23, ranged: false }), 0, "at the end of the shot starts over");
});

report("range");
