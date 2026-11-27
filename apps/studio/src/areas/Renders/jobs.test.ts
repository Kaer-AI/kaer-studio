/** Tests for job parsing in Renders/jobs.ts (run: see Studio/inspect/selftest.ts). */
import { eq, report, test } from "../Studio/inspect/selftest";
import { toJobRow } from "./jobs";

const MP4 = "/studio/dusk/exports/shot.mp4";

test("tool results carry the output flat", () => {
  const row = toJobRow({ id: "j1", kind: "export", title: "shot · MP4", status: "done", progress: 1, created_ms: 5, path: MP4, bytes: 2048, mime: "video/mp4", width: 1920, height: 1080, frames: 48, duration_s: 2 });
  eq(row?.output, { path: MP4, paths: [MP4], bytes: 2048, mime: "video/mp4", width: 1920, height: 1080, frames: 48, durationS: 2, warnings: [] });
});

test("a flat frames job lists every file", () => {
  const files = ["/studio/dusk/exports/f/0000.png", "/studio/dusk/exports/f/0001.png"];
  const row = toJobRow({ id: "j2", status: "done", progress: 1, path: "/studio/dusk/exports/f", paths: files, warnings: ["frame 1 is empty"] });
  eq(row?.output?.path, "/studio/dusk/exports/f");
  eq(row?.output?.paths, files);
  eq(row?.output?.warnings, ["frame 1 is empty"]);
});

test("job events and state nest the output under result", () => {
  const row = toJobRow({ job: { id: "j3", status: "done", progress: 1, result: { path: MP4, paths: [MP4], mime: "video/mp4" } } });
  eq(row?.output?.path, MP4);
  eq(row?.output?.mime, "video/mp4");
});

test("an unfinished job has no output yet", () => {
  eq(toJobRow({ id: "j4", status: "queued", progress: 0 })?.output, null);
  eq(toJobRow({ id: "j5", status: "running", progress: 0.4, result: null })?.output, null);
});

report("jobs");
