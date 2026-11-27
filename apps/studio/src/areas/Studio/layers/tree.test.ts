/** Tests for layers/tree.ts (run: see inspect/selftest.ts). */
import type { SceneDoc, SceneNode } from "../state";
import { eq, ok, report, test } from "../inspect/selftest";
import { ancestors, canDrop, dropZone, filterTree, flattenTree, inListOrder, moveOps, rangeIds, rangeStart, topmostOnly } from "./tree";

// Stack (bottom → top): sky, hana { body, face { eye } }, ink(paint, 3 cels), title
function scene(): SceneDoc {
  const n = (id: string, type: SceneNode["type"], extra: Partial<SceneNode> = {}): SceneNode => ({ id, name: id, type, ...extra });
  const nodes: SceneNode[] = [
    n("sky", "rect"),
    n("hana", "group", { children: ["body", "face"] }),
    n("body", "path", { parent: "hana" }),
    n("face", "group", { parent: "hana", children: ["eye"] }),
    n("eye", "ellipse", { parent: "face" }),
    n("ink", "paint", { cels: [{}, {}, {}], cel: 1 }),
    n("title", "text"),
  ];
  return {
    id: "s",
    name: "s",
    kind: "still",
    width: 100,
    height: 100,
    fps: 24,
    duration: 1,
    camera: { x: 50, y: 50, zoom: 1, rotate: 0 },
    rev: 1,
    roots: ["sky", "hana", "ink", "title"],
    nodes: Object.fromEntries(nodes.map((x) => [x.id, x])),
    tracks: [],
  };
}

test("flattenTree lists the top of the stack first and honours expansion", () => {
  const d = scene();
  eq(flattenTree(d, new Set()).map((r) => `${r.kind}:${r.id}`), ["node:title", "node:ink", "cels:ink", "node:hana", "node:sky"]);
  const rows = flattenTree(d, new Set(["hana", "face"]));
  eq(rows.map((r) => `${r.id}@${r.depth}`), ["title@0", "ink@0", "ink@1", "hana@0", "face@1", "eye@2", "body@1", "sky@0"]);
  ok(rows.find((r) => r.id === "hana")?.expanded === true, "hana expanded");
  ok(rows.find((r) => r.id === "face")?.branch === true, "face is a branch");
});

test("flattenTree numbers node rows among their siblings (aria-posinset / aria-setsize)", () => {
  const rows = flattenTree(scene(), new Set(["hana", "face"]));
  eq(rows.map((r) => `${r.kind}:${r.id} ${r.pos}/${r.size}`), ["node:title 1/4", "node:ink 2/4", "cels:ink 0/0", "node:hana 3/4", "node:face 1/2", "node:eye 1/1", "node:body 2/2", "node:sky 4/4"]);
  eq(flattenTree(scene(), new Set()).map((r) => `${r.id} ${r.pos}/${r.size}`), ["title 1/4", "ink 2/4", "ink 0/0", "hana 3/4", "sky 4/4"], "collapsed groups hide their children's sets");
});

test("flattenTree survives a cycle", () => {
  const d = scene();
  d.nodes.face = { ...d.nodes.face, children: ["eye", "hana"] };
  const rows = flattenTree(d, new Set(["hana", "face"]));
  eq(rows.filter((r) => r.id === "hana").length, 1);
});

test("ancestors, ranges and list order", () => {
  const d = scene();
  eq(ancestors(d, "eye"), ["face", "hana"]);
  const rows = flattenTree(d, new Set(["hana"]));
  eq(rangeIds(rows, "sky", "ink"), ["ink", "hana", "face", "body", "sky"], "cel rows are skipped");
  eq(rangeIds(rows, "nope", "ink"), ["ink"]);
  eq(rangeStart("hana", ["sky", "hana"]), "hana", "the clicked row while selected");
  eq(rangeStart(null, ["sky", "ink"]), "ink", "a selection made elsewhere starts at its newest layer");
  eq(rangeStart("face", ["sky"]), "sky", "a row no longer selected is not the start");
  eq(rangeStart("face", []), null);
  eq(inListOrder(d, ["sky", "eye", "title", "ghost"]), ["title", "eye", "sky"]);
  eq(topmostOnly(d, ["eye", "hana", "sky"]), ["hana", "sky"]);
});

test("drop zones: groups take the middle, leaves split in half", () => {
  const d = scene();
  const rows = flattenTree(d, new Set(["hana"]));
  const hana = rows.find((r) => r.id === "hana")!;
  const sky = rows.find((r) => r.id === "sky")!;
  eq(dropZone(hana, 2, 26), "before");
  eq(dropZone(hana, 13, 26), "inside");
  eq(dropZone(hana, 24, 26), "inside", "an open group's lower edge drops into it");
  eq(dropZone({ ...hana, expanded: false }, 24, 26), "after");
  eq(dropZone(sky, 5, 26), "before");
  eq(dropZone(sky, 20, 26), "after");
});

test("canDrop refuses self, own subtree and non-groups", () => {
  const d = scene();
  eq(canDrop(d, ["hana"], "eye", "before"), false);
  eq(canDrop(d, ["hana"], "hana", "after"), false);
  eq(canDrop(d, ["sky"], "title", "inside"), false);
  eq(canDrop(d, ["sky"], "face", "inside"), true);
  eq(canDrop(d, [], "face", "inside"), false);
});

test("moveOps keep the dragged order at the drop point", () => {
  const d = scene();
  // title above ink in the list; both go above sky.
  eq(moveOps(d, ["ink", "title"], "sky", "before"), [
    { op: "move", target: "ink", above: "sky" },
    { op: "move", target: "title", above: "ink" },
  ]);
  eq(moveOps(d, ["title", "sky"], "body", "after"), [
    { op: "move", target: "title", below: "body", parent: "hana" },
    { op: "move", target: "sky", below: "title", parent: "hana" },
  ]);
  eq(moveOps(d, ["sky", "title"], "face", "inside"), [
    { op: "move", target: "sky", parent: "face", to: "front" },
    { op: "move", target: "title", parent: "face", to: "front" },
  ]);
  eq(moveOps(d, ["eye", "face"], "sky", "before"), [{ op: "move", target: "face", above: "sky" }], "children ride with their group");
  eq(moveOps(d, ["title", "eye"], null, "after"), [
    { op: "move", target: "title", parent: "root", index: 0 },
    { op: "move", target: "eye", parent: "root", index: 0 },
  ]);
  eq(moveOps(d, ["ghost"], "sky", "before"), []);
});

test("filterTree: matches under the groups that hold them, top of the stack first", () => {
  const doc = scene();
  const f = filterTree(doc, "EY");
  eq(f.matches, 1);
  eq(
    f.rows.map((r) => `${"  ".repeat(r.depth)}${r.id}${r.match ? "*" : ""}`),
    ["hana", "  face", "    eye*"],
    "eye matches; its groups come along, dimmed",
  );
  ok(f.rows.every((r) => !r.branch && r.kind === "node"), "no twisties, no cel rows");
  eq(f.rows.map((r) => [r.pos, r.size]), [[1, 1], [1, 1], [1, 1]]);
});

test("filterTree: names and ids, groups that match, siblings counted among the shown", () => {
  const doc = scene();
  doc.nodes.title.name = "Opening title";
  eq(filterTree(doc, "open").rows.map((r) => r.id), ["title"], "by name");
  eq(filterTree(doc, "title").rows.map((r) => r.id), ["title"], "by id");
  eq(filterTree(doc, "hana").rows.map((r) => r.id), ["hana"], "a group that matches; its children stay out");
  const e = filterTree(doc, "E");
  eq(e.rows.map((r) => `${r.id}${r.match ? "*" : ""}`), ["title*", "hana", "face*", "eye*"]);
  eq(e.matches, 3);
  eq(e.rows.filter((r) => r.depth === 0).map((r) => [r.pos, r.size]), [[1, 2], [2, 2]], "siblings counted among the shown");
});

test("filterTree: no query or no match shows nothing", () => {
  const doc = scene();
  eq(filterTree(doc, "  ").rows, []);
  eq(filterTree(doc, "zzz"), { rows: [], matches: 0 });
});

report("tree");
