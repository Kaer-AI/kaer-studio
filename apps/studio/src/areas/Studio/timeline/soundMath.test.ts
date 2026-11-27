/** Tests for timeline/soundMath.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import { clipLength, peaks, schedule, shotClips, shotCues, wavePath, type ShotClip } from "./soundMath";

const film = {
  fps: 24,
  shots: [
    { id: "s1", start: 0, frames: 72 },
    { id: "s2", start: 72, frames: 96 },
    { id: "s3", start: 168, frames: 96 },
  ],
  audio: [
    { id: "theme", name: "theme", asset: "h1", start: 0, offsetMs: 0, durationMs: 9000, gainDb: -6 },
    { id: "line", name: "line", asset: "h2", start: 180, offsetMs: 500, gainDb: 0 },
    { id: "sting", name: "sting", asset: "h3", start: 24, offsetMs: 1000, sourceMs: 3000, gainDb: 0 },
  ],
};

test("a shot hears the clips that overlap it, in its own seconds", () => {
  const s2 = shotClips(film, "s2", 4);
  eq(s2.map((c) => [c.id, c.at]), [["theme", -3]]);
  eq(Math.round(s2[0].gain * 1000) / 1000, 0.501, "-6 dB");
  const s3 = shotClips(film, "s3", 4);
  eq(s3.map((c) => [c.id, c.at, c.offset, c.length]), [["theme", -7, 0, 9], ["line", 0.5, 0.5, null]]);
  eq(shotClips(film, "nope", 4), [], "not in the film");
  eq(shotClips(film, "s1", 3).map((c) => [c.id, c.at, c.length]), [["theme", 0, 9], ["sting", 1, 2]], "without its own length a clip plays to the end of its source");
  eq(shotClips(film, "s2", 4).some((c) => c.id === "sting"), false, "the sting ends (3 s) before shot 2 starts");
});

test("clips start from the playhead and stop at the range end", () => {
  const c: ShotClip = { id: "a", name: "a", asset: "h", at: 1, offset: 0.5, length: null, gain: 1 };
  eq(clipLength(c, 3), 2.5);
  eq(schedule(c, 3, 0, 10), { delay: 1, offset: 0.5, length: 2.5 }, "not yet: wait");
  eq(schedule(c, 3, 2, 10), { delay: 0, offset: 1.5, length: 1.5 }, "midway");
  eq(schedule(c, 3, 2, 2.5), { delay: 0, offset: 1.5, length: 0.5 }, "cut at the loop end");
  eq(schedule(c, 3, 4, 10), null, "over");
  eq(schedule(c, 3, 0, 1), null, "starts after the range");
});

test("peaks take the loudest sample per column", () => {
  const ch = new Float32Array([0, 0.5, -1, 0.25, 0, 0, 0.1, -0.2]);
  eq(Array.from(peaks([ch], 4, 0, 2, 4)), [0.5, 1, 0, 0.20000000298023224]);
  eq(Array.from(peaks([ch], 4, 0.5, 1, 2)), [1, 0.25], "a window");
  eq(peaks([], 4, 0, 1, 3).length, 3);
});

test("subtitle cues show in the shot they fall in", () => {
  const raw = { film: { subtitles: { explicit: [{ start: 200, end: 252, text: " Made it! " }, { start: 60, end: 80, text: "Go!" }, { start: 10, end: 20, text: "" }] } } };
  // In shot frames (24 fps), rounded: seconds carry float noise.
  const frames = (scene: string, dur: number) => shotCues(film, raw, scene, dur).map((c) => [Math.round(c.from * 24), Math.round(c.to * 24), c.text]);
  eq(frames("s3", 4), [[32, 84, "Made it!"]]);
  eq(frames("s1", 3), [[60, 72, "Go!"]], "clamped to the shot's end");
  eq(frames("s2", 4), [[0, 8, "Go!"]], "a cue across a cut shows in both shots");
  eq(shotCues(film, { film: {} }, "s1", 3), [], "no subtitles");
  // The planned list (dialogue lines too) wins over the explicit cues when the server sends it.
  const planned = { film: { subtitles: { explicit: [{ start: 60, end: 80, text: "Go!" }], planned: [{ start: 2, end: 30, text: "Hana: Wait!", source: "dialogue" }, { start: 60, end: 80, text: "Go!", source: "explicit" }] } } };
  eq(shotCues(film, planned, "s1", 3).map((c) => c.text), ["Hana: Wait!", "Go!"]);
});

test("wavePath: mirrored around the middle, a hairline for silence", () => {
  eq(wavePath([]), "");
  eq(wavePath([1, 0]), "M0.5 0.000L1.5 0.490L1.5 0.510L0.5 1.000Z");
});

report("soundMath");
