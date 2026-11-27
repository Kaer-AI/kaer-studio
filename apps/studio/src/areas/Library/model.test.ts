/** Tests for palette name checks in Library/model.ts (run: see Studio/inspect/selftest.ts). */
import { ok, report, test } from "../Studio/inspect/selftest";
import { paletteTaken, type Palette } from "./model";

const all: Palette[] = [
  { id: "warm", name: "Warm", colors: [] },
  { id: "dusk-2", name: "Night", colors: [] },
  { id: "emile", name: "Émile", colors: [] },
];

test("a name is taken by another palette's name in any ASCII case or by its id", () => {
  ok(paletteTaken(all, "warm"), "name in lower case");
  ok(paletteTaken(all, "WARM"), "name in upper case");
  ok(paletteTaken(all, "dusk-2"), "another palette's id");
  ok(!paletteTaken(all, "Dusk-2"), "ids match exactly");
  ok(!paletteTaken(all, "Sunset"), "a free name");
});

test("a palette does not clash with itself", () => {
  ok(!paletteTaken(all, "WARM", "warm"), "its own name in another case");
  ok(!paletteTaken(all, "warm", "warm"), "its own id");
  ok(paletteTaken(all, "night", "warm"), "another palette still clashes");
});

test("only ASCII letters fold, as in the engine", () => {
  ok(!paletteTaken(all, "émile"), "É and é differ");
  ok(paletteTaken(all, "Émile"), "the same name");
});

report("palettes");
