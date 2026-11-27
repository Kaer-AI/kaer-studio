/** Tests for timeline/motion.ts (run: npm test -- motion). */
import { eq, ok, report, test } from "../inspect/selftest";
import type { SceneDoc, SceneNode } from "../state";
import { motionItems, motionMessage, motionSections, motionTarget, motionWarning, slideFrames, spanEnd, spanStart, unionGeom } from "./motion";

function node(id: string, type: SceneNode["type"], extra: Partial<SceneNode> = {}): SceneNode {
  return { id, name: id[0].toUpperCase() + id.slice(1), type, ...extra };
}

const nodes: Record<string, SceneNode> = {
  moon: node("moon", "ellipse"),
  ink: node("ink", "paint", { cels: [{ id: "c0" }, { id: "c1" }, { id: "c2" }] }),
  sketch: node("sketch", "paint", { cels: [{ id: "c0" }] }),
  eyes: node("eyes", "group", { children: ["open", "closed"] }),
  open: { ...node("open", "path"), name: "open", parent: "eyes" },
  closed: { ...node("closed", "path"), name: "closed", parent: "eyes" },
  title: node("title", "text", { text: "Once" }),
  mouth: node("mouth", "group", { children: ["m-closed", "m-half", "m-open"] }),
  "m-closed": { ...node("m-closed", "path"), name: "closed", parent: "mouth" },
  "m-half": { ...node("m-half", "path"), name: "half", parent: "mouth" },
  "m-open": { ...node("m-open", "path"), name: "open", parent: "mouth" },
};

const doc: SceneDoc = {
  id: "shot-01", name: "Shot 1", kind: "shot", width: 1920, height: 1080, fps: 24, duration: 72,
  camera: { x: 960, y: 540, zoom: 1, rotate: 0 }, rev: 3, roots: ["moon", "ink", "sketch", "eyes", "title"], nodes, tracks: [],
};

const ids = (secs: ReturnType<typeof motionSections>) => secs.flatMap((s) => s.rows.map((r) => r.choice.id));

test("the target: selected layers that exist, else the camera", () => {
  eq(motionTarget(doc, []).label, "Camera");
  eq(motionTarget(doc, ["gone"]).ids, []);
  eq(motionTarget(doc, ["moon"]).label, "Moon");
  eq(motionTarget(doc, ["moon", "ink", "gone"]).label, "2 layers");
});

test("choices follow what the layers are", () => {
  const at0 = { start: 0, end: null };
  eq(ids(motionSections(doc, motionTarget(doc, ["moon"]), at0)), ["fade_in", "fade_out", "pop", "slide_in", "slide_out", "bob", "shake", "spin"]);
  ok(ids(motionSections(doc, motionTarget(doc, ["ink"]), at0)).includes("cels"), "paint with 3 drawings plays them");
  ok(!ids(motionSections(doc, motionTarget(doc, ["sketch"]), at0)).includes("cels"), "one drawing: nothing to play");
  const eyes = ids(motionSections(doc, motionTarget(doc, ["eyes"]), at0));
  ok(eyes.includes("blink") && eyes.includes("poses"), "open/closed group blinks and cycles");
  ok(ids(motionSections(doc, motionTarget(doc, ["title"]), at0)).includes("typewriter"), "text types");
  eq(ids(motionSections(doc, motionTarget(doc, []), at0)), ["zoom_in", "zoom_out", "drift", "camera_shake"]);
  eq(motionSections(doc, motionTarget(doc, ["moon"]), at0).map((s) => s.label), ["Enter and exit", "Loops"]);
});

test("hints and room: preset length from the playhead, the loop range when set", () => {
  const rows = motionSections(doc, motionTarget(doc, ["moon"]), { start: 10, end: null }).flatMap((s) => s.rows);
  eq(rows.find((r) => r.choice.id === "fade_in")?.hint, "½ s");
  eq(rows.find((r) => r.choice.id === "pop")?.hint, "⅓ s");
  eq(rows.find((r) => r.choice.id === "bob")?.hint, "to end");
  const fade = rows.find((r) => r.choice.id === "fade_in")!.choice;
  eq(spanEnd(fade, { start: 10, end: null }, doc), 22);
  eq(spanEnd(fade, { start: 70, end: null }, doc), 71);
  const ranged = motionSections(doc, motionTarget(doc, ["moon"]), { start: 20, end: 40 }).flatMap((s) => s.rows);
  ok(ranged.every((r) => r.hint === "20–40" && r.disabled === null), "every row runs over the range");
  const last = motionSections(doc, motionTarget(doc, ["moon"]), { start: 71, end: null }).flatMap((s) => s.rows);
  eq(last.find((r) => r.choice.id === "bob")?.disabled, "needs 3+ frames");
  eq(last.find((r) => r.choice.id === "fade_in")?.disabled, "needs 2+ frames");
  const still = motionSections({ ...doc, kind: "still", duration: 1 }, motionTarget(doc, ["moon"]), { start: 0, end: null }).flatMap((s) => s.rows);
  ok(still.every((r) => r.disabled !== null), "a still cannot animate");
});

test("exits finish on the last frame: the shot's last half second, or the loop range", () => {
  const t = motionTarget(doc, ["moon"]);
  const rows = motionSections(doc, t, { start: 0, end: null }).flatMap((s) => s.rows);
  const out = rows.find((r) => r.choice.id === "fade_out")!;
  eq(out.hint, "last ½ s");
  eq(spanStart(out.choice, { start: 0, end: null }, doc), 59);
  eq(spanEnd(out.choice, { start: 0, end: null }, doc), 71);
  eq(motionItems(out.choice, doc, t, { start: 0, end: null }, "normal"), [{ preset: "fade_out", target: "moon", start: 59, end: 71 }]);
  eq(motionItems(out.choice, doc, t, { start: 20, end: 40 }, "normal"), [{ preset: "fade_out", target: "moon", start: 20, end: 40 }]);
  const atLast = motionSections(doc, t, { start: 71, end: null }).flatMap((s) => s.rows);
  eq(atLast.find((r) => r.choice.id === "fade_out")?.disabled, null);
});

test("slides: in from (out past) the nearer side edge, in the parent's space", () => {
  const moving: SceneDoc = { ...doc, nodes: { ...nodes, moon: { ...nodes.moon, x: 300, y: 200 } }, tracks: [{ target: "ink", prop: "x", keys: [] }] as SceneDoc["tracks"] };
  const t = motionTarget(moving, ["moon"]);
  const rows = motionSections(moving, t, { start: 0, end: null }).flatMap((s) => s.rows);
  const slideIn = rows.find((r) => r.choice.id === "slide_in")!;
  const slideOut = rows.find((r) => r.choice.id === "slide_out")!;
  eq([slideIn.hint, slideOut.hint], ["1 s", "last 1 s"]);
  // Moon's frame bounds 200..400 wide (left half): the left edge. Parent scaled 2× (a camera zoom): half the offset.
  const geom = { moon: { bounds: [200, 100, 200, 200] as [number, number, number, number], ctm: [2, 0, 0, 2, 0, 0] as [number, number, number, number, number, number], parent_ctm: [2, 0, 0, 2, 0, 0] as [number, number, number, number, number, number] } };
  eq(motionItems(slideIn.choice, moving, t, { start: 10, end: null }, "normal", geom), [
    { preset: "move", target: "moon", from: [88, 200], to: [300, 200], ease: "ease-out", start: 10, end: 34 },
  ]);
  eq(motionItems(slideOut.choice, moving, t, { start: 10, end: null }, "normal", geom), [
    { preset: "move", target: "moon", from: [300, 200], to: [88, 200], ease: "ease-in", start: 47, end: 71 },
  ]);
  // Right half: out past the right edge (1920 - 1500 + 24 = 444 frame px → 222).
  const right = { moon: { ...geom.moon, bounds: [1500, 100, 200, 200] as [number, number, number, number] } };
  eq(motionItems(slideIn.choice, moving, t, { start: 0, end: null }, "normal", right)[0].from, [522, 200]);
  // No geometry, nothing to send; a layer already moving is not offered a slide.
  eq(motionItems(slideIn.choice, moving, t, { start: 0, end: null }, "normal"), []);
  ok(!ids(motionSections(moving, motionTarget(moving, ["ink"]), { start: 0, end: null })).includes("slide_in"), "ink's x is keyed");
});
test("slides measure both ends of the span: text typing on grows mid-slide", () => {
  const rows = motionSections(doc, motionTarget(doc, ["moon"]), { start: 0, end: null }).flatMap((s) => s.rows);
  const slideIn = rows.find((r) => r.choice.id === "slide_in")!.choice;
  const slideOut = rows.find((r) => r.choice.id === "slide_out")!.choice;
  const fade = rows.find((r) => r.choice.id === "fade_in")!.choice;
  eq(slideFrames(slideIn, { start: 10, end: null }, doc), [10, 34]);
  eq(slideFrames(slideOut, { start: 0, end: null }, doc), [47, 71]);
  eq(slideFrames(fade, { start: 0, end: null }, doc), []);
  const m = [1, 0, 0, 1, 0, 0] as [number, number, number, number, number, number];
  const empty = { cap: { bounds: [954, 900, 0, 0] as [number, number, number, number], ctm: m, parent_ctm: m } };
  const full = { cap: { bounds: [780, 880, 350, 40] as [number, number, number, number], ctm: m, parent_ctm: m }, other: { bounds: [0, 0, 1, 1] as [number, number, number, number], ctm: m, parent_ctm: m } };
  const u = unionGeom([empty, full]);
  eq(u.cap.bounds, [780, 880, 350, 40]);
  eq(u.other.bounds, [0, 0, 1, 1]);
  eq(empty.cap.bounds, [954, 900, 0, 0]);
});

test("items: one per fitting layer, strength sets the size", () => {
  const t = motionTarget(doc, ["moon", "ink"]);
  const bob = motionSections(doc, t, { start: 0, end: null }).flatMap((s) => s.rows).find((r) => r.choice.id === "bob")!.choice;
  eq(motionItems(bob, doc, t, { start: 5, end: null }, "strong"), [
    { preset: "bob", target: "moon", start: 5, amplitude: 14 },
    { preset: "bob", target: "ink", start: 5, amplitude: 14 },
  ]);
  const cels = motionSections(doc, t, { start: 0, end: null }).flatMap((s) => s.rows).find((r) => r.choice.id === "cels")!.choice;
  eq(motionItems(cels, doc, t, { start: 0, end: 23 }, "normal"), [{ preset: "cycle", target: "ink", start: 0, end: 23, prop: "cel", every: 2 }]);
  eq(motionMessage(cels, t), "Play drawings on twos · 2 layers");
});

test("camera items: zoom from the current zoom, drift and shake on the camera", () => {
  const cam = motionTarget({ ...doc, camera: { ...doc.camera, zoom: 1.2 } }, []);
  const secs = motionSections(doc, cam, { start: 0, end: null }).flatMap((s) => s.rows);
  const pick = (id: string) => secs.find((r) => r.choice.id === id)!.choice;
  const d2 = { ...doc, camera: { ...doc.camera, zoom: 1.2 } };
  eq(motionItems(pick("zoom_in"), d2, cam, { start: 0, end: null }, "normal"), [{ preset: "zoom", to: 1.5, start: 0 }]);
  eq(motionItems(pick("zoom_out"), d2, cam, { start: 0, end: null }, "normal"), [{ preset: "zoom", to: 0.96, start: 0 }]);
  eq(motionItems(pick("drift"), doc, cam, { start: 0, end: null }, "subtle"), [{ preset: "bob", target: "camera", amplitude: 4, period: 48, start: 0 }]);
  eq(motionMessage(pick("camera_shake"), cam), "Camera shake");
});

test("lip sync: one row per line of dialogue in the shot, timed by the cue", () => {
  const t = motionTarget(doc, ["mouth"]);
  const none = motionSections(doc, t, { start: 0, end: null }).flatMap((s) => s.rows).filter((r) => r.choice.preset === "lipsync");
  eq(none.map((r) => [r.choice.label, r.disabled]), [["Lip sync", "needs dialogue on the Board"]]);
  const cues = [
    { from: 0.5, to: 2, text: "Wait for me!" },
    { from: 2.5, to: 3, text: "Made it... just in time, I think, maybe!" },
  ];
  const rows = motionSections(doc, t, { start: 40, end: 50 }, cues).flatMap((s) => s.rows).filter((r) => r.choice.preset === "lipsync");
  eq(rows.map((r) => [r.choice.label, r.hint, r.disabled]), [
    ["Lip sync “Wait for me!”", "12–47", null],
    ["Lip sync “Made it... just in time…”", "60–71", null],
  ]);
  // Untimed lines from the shot's dialogue notes, after the timed ones; a line already timed is not repeated.
  const noted = { ...doc, shot: { dialogue: "Mio: I hope it reaches you.\nKai: (quietly) Wait for me!\n(Both look up.)" } };
  const both = motionSections(noted, t, { start: 30, end: null }, cues).flatMap((s) => s.rows).filter((r) => r.choice.preset === "lipsync");
  eq(both.map((r) => [r.choice.label, r.hint]), [
    ["Lip sync “Wait for me!”", "12–47"],
    ["Lip sync “Made it... just in time…”", "60–71"],
    ["Lip sync “I hope it reaches you.”", "as spoken"],
  ]);
  eq(motionItems(both[2].choice, noted, t, { start: 30, end: null }, "normal"), [{ preset: "lipsync", target: "mouth", text: "I hope it reaches you.", start: 30 }]);
  eq(motionItems(rows[0].choice, doc, t, { start: 40, end: 50 }, "normal"), [{ preset: "lipsync", target: "mouth", text: "Wait for me!", start: 12, end: 47 }]);
  ok(!ids(motionSections(doc, motionTarget(doc, ["eyes"]), { start: 0, end: null }, cues)).some((id) => id.startsWith("lipsync")), "eyes have no mouth shapes");
});

test("warnings read without request bookkeeping, folded or not", () => {
  eq(motionWarning("items[0]: end 200 is past the end of the shot"), "end 200 is past the end of the shot");
  eq(motionWarning("3 entries (items[0] … items[2]): end 200 is past the end of the shot (×3)"), "end 200 is past the end of the shot");
  eq(motionWarning("1,200 entries (items[0], items[3]): no effect (12 in all)"), "no effect");
  eq(motionWarning("camera zoom keyed at 0"), "camera zoom keyed at 0");
});

report("motion");
