/** Tests for lib/fuzzy.ts (run: npm test -- fuzzy). */
import { eq, ok, report, test } from "../areas/Studio/inspect/selftest";
import { fuzzyFilter, fuzzyMatch } from "./fuzzy";

interface Row {
  title: string;
  keywords: string[];
}

const rows: Row[] = [
  { title: "New project…", keywords: ["create", "project"] },
  { title: "Moonlit Ferry", keywords: ["moonlit-ferry", "project", "open"] },
  { title: "Sakura Run", keywords: ["sakura-run", "project", "open"] },
  { title: "Shot 2", keywords: ["shot-02", "shot"] },
  { title: "Moon glow", keywords: ["brush"] },
];
const find = (q: string) => fuzzyFilter(rows, q, (r) => [r.title, ...r.keywords]).map((m) => m.item.title);

test("a query matches in order, substrings and word starts first", () => {
  ok(fuzzyMatch("mf", "Moonlit Ferry") !== null, "initials");
  eq(fuzzyMatch("fm", "Moonlit Ferry"), null);
  eq(find("moon"), ["Moonlit Ferry", "Moon glow"]);
});

test("several words may match different keys, in any order", () => {
  eq(find("project moonlit"), ["Moonlit Ferry"]);
  eq(find("moonlit project"), ["Moonlit Ferry"]);
  eq(find("project sak"), ["Sakura Run"]);
  eq(find("shot 2"), ["Shot 2"]);
});

test("every word must match", () => {
  eq(find("project nowhere"), []);
  eq(find("brush ferry"), []);
});

test("the prefix alone lists every project, and a whole-query match outranks word matches", () => {
  eq(find("project ").slice(0, 3), ["New project…", "Moonlit Ferry", "Sakura Run"]);
  const titles = fuzzyFilter([{ title: "moon river", keywords: [] }, { title: "River", keywords: ["moon"] }], "moon river", (r) => [r.title, ...r.keywords]);
  eq(titles.map((m) => m.item.title), ["moon river", "River"]);
});

test("the title highlights the words found in it", () => {
  const [m] = fuzzyFilter(rows, "project moon", (r) => [r.title, ...r.keywords]);
  eq(m.item.title, "Moonlit Ferry");
  eq(m.match.indexes, [0, 1, 2, 3]);
});

report("fuzzy");
