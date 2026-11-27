/** Tests for lib/format.ts (run: npm test -- format). */
import { eq, report, test } from "../areas/Studio/inspect/selftest";
import { duration, plural, timecode } from "./format";

test("duration: seconds, a frame or two, and minutes", () => {
  eq(duration(72, 24), "3.0s");
  eq(duration(0, 24), "0.0s");
  eq(duration(1, 24), "0.04s");
  eq(duration(2, 24), "0.08s");
  eq(duration(3, 24), "0.1s");
  eq(duration(1536, 24), "1m 04s");
});

test("duration: no '60s' at a minute boundary", () => {
  eq(duration(1439, 24), "1m 00s");
  eq(duration(2870, 24), "2m 00s");
  eq(duration(59.9 * 24, 24), "59.9s");
});

test("plural and timecode", () => {
  eq(plural(1, "frame"), "1 frame");
  eq(plural(2, "frame"), "2 frames");
  eq(plural(1, "ink stroke", "ink strokes"), "1 ink stroke");
  eq(timecode(25, 24), "00:01:01");
});

report("format");
