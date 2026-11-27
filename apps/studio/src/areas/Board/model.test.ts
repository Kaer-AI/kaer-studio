/** Tests for Board/model.ts lane packing (run: see Studio/inspect/selftest.ts). */
import { eq, report, test } from "../Studio/inspect/selftest";
import { packLanes, posterFrame, toClip, type Clip } from "./model";

const clip = (id: string, start: number, lane?: number): Clip => ({ id, name: id, asset: "h", start, offsetMs: 0, gainDb: 0, lane });
const ids = (lanes: Clip[][]) => lanes.map((l) => l.map((c) => c.id));
const len = () => 10;

test("clips that overlap go on separate lanes, by start", () => {
  eq(ids(packLanes([clip("b", 5), clip("a", 0), clip("c", 12)], len)), [["a", "c"], ["b"]]);
});

test("a clip keeps the lane the film puts it on", () => {
  eq(ids(packLanes([clip("a", 0), clip("b", 20, 1)], len)), [["a"], ["b"]], "lane 1 although lane 0 has room");
  eq(ids(packLanes([clip("a", 0, 0), clip("b", 5, 0)], len)), [["a"], ["b"]], "an overlap on its lane moves it to one with room");
  eq(ids(packLanes([clip("a", 0, 3)], len)), [["a"]], "empty lanes before it are dropped");
  eq(ids(packLanes([clip("z", 30, 0), clip("a", 0)], len)), [["a", "z"]], "each lane in start order");
});

test("the film's lane is read from the clip", () => {
  eq(toClip({ id: "x", asset: "h", start: 4, lane: 2 })?.lane, 2);
  eq(toClip({ id: "x", asset: "h", start: 4 })?.lane, undefined);
});

test("cards show a shot's middle frame and a still's only frame", () => {
  eq(posterFrame({ kind: "shot", duration: 72 }), 35);
  eq(posterFrame({ kind: "shot", duration: 2 }), 0);
  eq(posterFrame({ kind: "shot", duration: 1 }), undefined);
  eq(posterFrame({ kind: "still" }), undefined);
});

report("model");
