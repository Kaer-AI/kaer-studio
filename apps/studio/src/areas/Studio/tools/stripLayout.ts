/**
 * How many columns the tool strip needs to fit the stage's height. Each tool
 * group starts a new row (with a separator line above it), so a group of 3
 * in 2 columns takes 2 rows. Pure: ToolStrip and its tests share it.
 */
export interface StripMetrics {
  /** One tool row: button height plus the gap. */
  row: number;
  /** One separator: line, margins and gap. */
  sep: number;
  /** Padding and border, top and bottom. */
  pad: number;
}

/** Height of the strip with `cols` columns. */
export function stripHeight(groups: readonly number[], cols: number, m: StripMetrics): number {
  const counts = new Map<number, number>();
  for (const g of groups) counts.set(g, (counts.get(g) ?? 0) + 1);
  let rows = 0;
  for (const n of counts.values()) rows += Math.ceil(n / cols);
  return rows * m.row + Math.max(0, counts.size - 1) * m.sep + m.pad;
}

/** Fewest columns (1–4) whose strip fits in `room` px; 4 when none does. */
export function stripColumns(groups: readonly number[], room: number, m: StripMetrics): number {
  for (let cols = 1; cols < 4; cols++) if (stripHeight(groups, cols, m) <= room) return cols;
  return 4;
}
