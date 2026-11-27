/** Tests for Board/filmPlay.ts (run: see Studio/inspect/selftest.ts). */
import { eq, report, test } from "../Studio/inspect/selftest";
import { cueAt, filmFramesOf, locate, ownFrames, planOf, shotJump, type PlayShot } from "./filmPlay";

const shots: PlayShot[] = [
  { id: "a", name: "A", start: 0, frames: 48, fps: 24 },
  { id: "b", name: "B", start: 48, frames: 24, fps: 12 },
  { id: "c", name: "C", start: 72, frames: 24, fps: 24 },
];

test("a film frame falls in a shot, at the shot's own frame", () => {
  eq(locate(shots, 0, 24), { index: 0, local: 0 });
  eq(locate(shots, 47, 24), { index: 0, local: 47 });
  eq(locate(shots, 48, 24), { index: 1, local: 0 });
  eq(locate(shots, 51, 24), { index: 1, local: 1 }, "a 12 fps shot holds each frame for two film frames");
  eq(locate(shots, 95, 24), { index: 2, local: 23 });
  eq(locate(shots, 96, 24), null, "past the end");
  eq(locate(shots, -1, 24), null);
});

test("a fetched run of a shot's frames fills the film frames that show them", () => {
  eq(filmFramesOf(shots[1], 24, 0, 1), [{ film: 48, local: 0 }, { film: 49, local: 0 }, { film: 50, local: 1 }, { film: 51, local: 1 }]);
  eq(filmFramesOf(shots[2], 24, 22, 40).map((x) => x.film), [94, 95]);
  eq(ownFrames(shots[1], 24), 12);
});

test("the cue on screen is the latest one that started", () => {
  const cues = [{ from: 1, to: 3, text: "one" }, { from: 2, to: 4, text: "two" }];
  eq(cueAt(cues, 0.5), null);
  eq(cueAt(cues, 1.5)?.text, "one");
  eq(cueAt(cues, 2.5)?.text, "two");
  eq(cueAt(cues, 4), null, "ends are exclusive");
});

test("previous / next shot", () => {
  eq(shotJump(shots, 10, 1, 24), 48);
  eq(shotJump(shots, 80, 1, 24), null, "no shot after the last");
  eq(shotJump(shots, 60, -1, 24), 48, "back to this shot's start");
  eq(shotJump(shots, 49, -1, 24), 0, "near the start: the previous shot");
  eq(shotJump(shots, 2, -1, 24), 0);
});

test("the plan reads film get: shots with names and fps, clips and cues in film seconds", () => {
  const raw = {
    fps: 24,
    width: 1280,
    height: 720,
    total_frames: 96,
    shots: [
      { id: "s1", name: "Park", start_frame: 0, frames: 48, fps: 24 },
      { id: "s2", name: "Run", start_frame: 48, frames: 48, fps: 12 },
      { id: "s0", name: "Empty", start_frame: 96, frames: 0 },
    ],
    audio: [{ id: "a", name: "theme", asset: "h", start: 24, offset_ms: 0, duration_ms: null, source_ms: 2000, gain_db: 0 }],
    subtitles: { enabled: true, explicit: [{ start: 60, end: 72, text: "Go!" }] },
  };
  const p = planOf(raw);
  eq(p && p.shots.map((s) => [s.id, s.name, s.start, s.frames, s.fps]), [["s1", "Park", 0, 48, 24], ["s2", "Run", 48, 48, 12]], "empty shots are left out");
  eq(p && [p.fps, p.total, p.width, p.height, p.subtitles], [24, 96, 1280, 720, true]);
  eq(p && p.clips.map((c) => [c.id, c.at, c.length]), [["a", 1, 2]]);
  eq(p && p.cues.map((c) => [c.from, c.to, c.text]), [[2.5, 3, "Go!"]]);
  eq(planOf("nope"), null);
});

report("filmPlay");
