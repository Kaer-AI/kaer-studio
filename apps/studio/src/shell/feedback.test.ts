/** Tests for shell/feedback.ts (run: npm test -- feedback). */
import { eq, report, test } from "../areas/Studio/inspect/selftest";
import { firstLine } from "./feedback";

test("firstLine: what happened, without the rev, capitalised", () => {
  eq(firstLine('rev 22 · undid #21 "changed night" in downpour\nmore'), 'Undid #21 "changed night" in downpour');
  eq(firstLine("\n  imported 1 server: paper-textures  \n"), "Imported 1 server: paper-textures");
  eq(firstLine("removed paper-textures"), "Removed paper-textures");
  eq(firstLine("Saved “x”"), "Saved “x”");
});

test("firstLine: the fallback when there is nothing to say", () => {
  eq(firstLine(""), "Done");
  eq(firstLine(null, "Undone"), "Undone");
  eq(firstLine("rev 3 · ", "Saved"), "Saved");
});

report("feedback");
