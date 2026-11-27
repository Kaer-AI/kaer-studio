/** Tests for tools/stripLayout.ts (run: npm test -- stripLayout). */
import { eq, report, test } from "../inspect/selftest";
import { stripColumns, stripHeight } from "./stripLayout";

const groups = [0, 0, 0, 1, 1, 1, 1, 1, 2, 2, 2, 3, 3];
const m = { row: 30, sep: 7, pad: 10 };

test("one column: every tool a row, a separator between groups", () => {
  eq(stripHeight(groups, 1, m), 13 * 30 + 3 * 7 + 10);
});

test("two columns: each group rounds up on its own", () => {
  // 3 → 2 rows, 5 → 3, 3 → 2, 2 → 1
  eq(stripHeight(groups, 2, m), 8 * 30 + 3 * 7 + 10);
});

test("columns: the fewest that fit, capped at 4", () => {
  eq(stripColumns(groups, 1000, m), 1);
  eq(stripColumns(groups, 421, m), 1);
  eq(stripColumns(groups, 420, m), 2);
  eq(stripColumns(groups, 312, m), 2);
  eq(stripColumns(groups, 200, m), 3);
  eq(stripColumns(groups, 10, m), 4);
});

report("stripLayout");
