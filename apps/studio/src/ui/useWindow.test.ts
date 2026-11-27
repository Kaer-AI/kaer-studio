/** Tests for the windowing math in ui/useWindow.ts (run: npm test -- useWindow). */
import { eq, ok, report, test } from "../areas/Studio/inspect/selftest";
import { anchoredTop, indexOfKey, scrollerRange, scrollerTopFor, scrollForIndex, topAnchor, visibleRange, windowItems, type ListLayout, type WindowGap } from "./useWindow";

// Most cases: 1,000 rows of 10 px in a 100 px viewport (10 rows in view), overscan 5.
const range = (top: number, view = 100, overscan = 5) => visibleRange(top, view, 10, 1000, overscan);

test("visibleRange: top of the list", () => {
  eq(range(0), { start: 0, end: 15, padTop: 0, padBottom: 9850 });
});

test("visibleRange: middle, overscan on both sides, half-visible rows count", () => {
  eq(range(500), { start: 45, end: 65, padTop: 450, padBottom: 9350 });
  eq(range(505), { start: 45, end: 66, padTop: 450, padBottom: 9340 }, "rows 50 and 60 are each half in view");
});

test("visibleRange: bottom of the list", () => {
  eq(range(9900), { start: 985, end: 1000, padTop: 9850, padBottom: 0 });
});

test("visibleRange: offsets outside the list clamp (elastic overscroll, a list that just shrank)", () => {
  eq(range(-40), range(0));
  eq(range(50000), range(9900));
  eq(range(Number.NaN), range(0));
});

test("visibleRange: empty list", () => {
  eq(visibleRange(0, 100, 10, 0, 5), { start: 0, end: 0, padTop: 0, padBottom: 0 });
  eq(visibleRange(300, 100, 10, -3, 5), { start: 0, end: 0, padTop: 0, padBottom: 0 });
});

test("visibleRange: viewport taller than the content mounts everything", () => {
  eq(visibleRange(0, 500, 10, 12, 5), { start: 0, end: 12, padTop: 0, padBottom: 0 });
  eq(visibleRange(80, 500, 10, 12, 5), { start: 0, end: 12, padTop: 0, padBottom: 0 }, "a stale offset changes nothing");
});

test("visibleRange: overscan clamps to the list and ignores junk", () => {
  eq(visibleRange(20, 50, 10, 100, 1000), { start: 0, end: 100, padTop: 0, padBottom: 0 });
  eq(range(500, 100, 0), { start: 50, end: 60, padTop: 500, padBottom: 9400 });
  eq(range(500, 100, -4), range(500, 100, 0), "negative overscan is none");
  eq(range(500, 100, 2.7), { start: 48, end: 62, padTop: 480, padBottom: 9380 }, "fractional overscan rounds down");
  eq(range(9890, 100, 5), { start: 984, end: 1000, padTop: 9840, padBottom: 0 }, "overscan stops at the last row");
});

test("visibleRange: unmeasured viewport and degenerate rows", () => {
  eq(visibleRange(0, 0, 10, 1000, 5), { start: 0, end: 6, padTop: 0, padBottom: 9940 }, "the row at the offset plus overscan");
  eq(visibleRange(500, 100, 0, 7, 5), { start: 0, end: 7, padTop: 0, padBottom: 0 }, "no row height: mount every row");
});

test("visibleRange: every row in view is mounted and the pads keep the full height", () => {
  for (const [n, view, over] of [
    [1000, 100, 5],
    [37, 260, 0],
    [3, 500, 2],
  ]) {
    for (let top = -30; top <= n * 10 + 30; top += 7) {
      const r = visibleRange(top, view, 10, n, over);
      ok(r.start >= 0 && r.start < r.end && r.end <= n, `bounds at ${top} (${n} rows): ${JSON.stringify(r)}`);
      eq(r.padTop + (r.end - r.start) * 10 + r.padBottom, n * 10, `height at ${top} (${n} rows)`);
      const t = Math.min(Math.max(0, top), Math.max(0, n * 10 - view));
      for (let i = 0; i < n; i += 1) {
        const inView = i * 10 < t + view && i * 10 + 10 > t;
        if (inView) ok(i >= r.start && i < r.end, `row ${i} in view at ${top} but not mounted: ${JSON.stringify(r)}`);
      }
    }
  }
});

test("scrollForIndex: nearest leaves a visible row alone", () => {
  eq(scrollForIndex(55, 500, 100, 10, 1000), 500);
  eq(scrollForIndex(50, 500, 100, 10, 1000), 500, "flush with the top");
  eq(scrollForIndex(59, 500, 100, 10, 1000), 500, "flush with the bottom");
  eq(scrollForIndex(0, -4, 100, 10, 1000), -4, "padding above row 0 in view: no nudge");
});

test("scrollForIndex: nearest lines up the edge a row is beyond", () => {
  eq(scrollForIndex(10, 500, 100, 10, 1000), 100, "above: its top");
  eq(scrollForIndex(70, 500, 100, 10, 1000), 610, "below: its bottom");
  eq(scrollForIndex(60, 505, 100, 10, 1000), 510, "half out at the bottom");
  eq(scrollForIndex(50, 505, 100, 10, 1000), 500, "half out at the top");
  eq(scrollForIndex(3, 0, 5, 10, 1000), 30, "taller than the viewport: its top");
  eq(scrollForIndex(3, 30, 5, 10, 1000), 30, "taller and already at its top");
});

test("scrollForIndex: start / center / end, clamped index, empty list", () => {
  eq(scrollForIndex(70, 500, 100, 10, 1000, "start"), 700);
  eq(scrollForIndex(70, 500, 100, 10, 1000, "center"), 655);
  eq(scrollForIndex(70, 500, 100, 10, 1000, "end"), 610);
  eq(scrollForIndex(5000, 500, 100, 10, 1000), 9900, "past the end: the last row");
  eq(scrollForIndex(-3, 500, 100, 10, 1000), 0, "before the start: the first row");
  eq(scrollForIndex(Number.NaN, 500, 100, 10, 1000), 0);
  eq(scrollForIndex(3, 120, 100, 10, 0), 120, "no rows: unchanged");
});

// The two lists in the app: Layers (26 px rows under 4 px of padding) and the
// Timeline (24 px rows under a 24 px sticky ruler).
const layers: ListLayout = { count: 1203, rowHeight: 26, overscan: 0, offset: 4, header: 0 };
const timeline: ListLayout = { count: 1205, rowHeight: 24, overscan: 0, offset: 24, header: 24 };

test("scrollerRange: list offset and sticky header", () => {
  eq(scrollerRange(0, 520, layers), { start: 0, end: 20, padTop: 0, padBottom: 1183 * 26 }, "row 19 is cut by the bottom edge, row 20 is out");
  eq(scrollerRange(4, 520, layers), { start: 0, end: 20, padTop: 0, padBottom: 1183 * 26 });
  eq(scrollerRange(0, 200, timeline), { start: 0, end: 8, padTop: 0, padBottom: 1197 * 24 }, "176 px of rows under the ruler");
  eq(scrollerRange(100, 200, timeline), { start: 4, end: 12, padTop: 96, padBottom: 1193 * 24 });
});

test("scrollerTopFor: scroller scrollTop that reveals a row", () => {
  eq(scrollerTopFor(5, 0, 520, layers), 0, "in view");
  eq(scrollerTopFor(0, 0, 520, layers), 0, "the top padding stays");
  eq(scrollerTopFor(20, 4, 520, layers), 30, "row 20's bottom on the viewport's");
  eq(scrollerTopFor(0, 30, 520, layers), 4, "row 0's top on the viewport's");
  eq(scrollerTopFor(1202, 0, 520, layers), 4 + 1203 * 26 - 520, "last row");
  eq(scrollerTopFor(12, 100, 200, timeline), 136, "below: bottom edge on the viewport's");
  eq(scrollerTopFor(2, 100, 200, timeline), 48, "above: just under the ruler");
  eq(scrollerTopFor(0, 10, 200, { ...layers, offset: 0 }, "center"), 0, "never negative");
});

const show = (items: Array<number | WindowGap>) => items.map((it) => (typeof it === "number" ? it : `gap ${it.height}`));

test("windowItems: the range between gaps", () => {
  eq(show(windowItems({ start: 3, end: 6 }, [], 10, 10)), ["gap 30", 3, 4, 5, "gap 40"]);
  eq(show(windowItems({ start: 0, end: 4 }, [2], 4, 10)), [0, 1, 2, 3], "everything mounted: no gaps");
  eq(show(windowItems({ start: 0, end: 0 }, [0, 3], 0, 10)), [], "empty list");
});

test("windowItems: pinned rows stay in list order, junk ignored", () => {
  eq(show(windowItems({ start: 40, end: 45 }, [99, 2, 41, 2, -1, 100, 1.5], 100, 10)), ["gap 20", 2, "gap 370", 40, 41, 42, 43, 44, "gap 540", 99]);
  eq(show(windowItems({ start: 5, end: 8 }, [9, 4, 8], 20, 10)), ["gap 40", 4, 5, 6, 7, 8, 9, "gap 100"], "adjacent pins join the range");
  eq(show(windowItems({ start: 0, end: 0 }, [7], 10, 10)), ["gap 70", 7, "gap 20"], "a pin with nothing else mounted");
});

test("windowItems: gaps keep the height and have unique keys", () => {
  const items = windowItems(visibleRange(4000, 100, 10, 1000, 5), [0, 500, 999], 1000, 10);
  const gaps = items.filter((it): it is WindowGap => typeof it !== "number");
  const rows = items.filter((it): it is number => typeof it === "number");
  eq(gaps.reduce((h, g) => h + g.height, 0) + rows.length * 10, 10000);
  eq(new Set(gaps.map((g) => g.key)).size, gaps.length);
  eq(rows, [...rows].sort((a, b) => a - b), "rows in list order");
});

test("topAnchor: the row at the top of the view; none while row 0's top shows", () => {
  eq(topAnchor(0, layers), null, "top of the list");
  eq(topAnchor(4, layers), null, "row 0's top exactly at the viewport's");
  eq(topAnchor(100, layers), { index: 3, delta: 18 }, "96 px into the rows: row 3, 18 px down");
  eq(topAnchor(0, timeline), null);
  eq(topAnchor(100, timeline), { index: 4, delta: 4 }, "under the ruler");
  eq(topAnchor(1e6, layers), { index: 1202, delta: 1e6 - 4 - 1202 * 26 }, "past the end: the last row");
  eq(topAnchor(50, { ...layers, count: 0 }), null, "empty list");
  eq(topAnchor(Number.NaN, layers), null);
});

test("anchoredTop: the scrollTop that puts the anchored row back", () => {
  const a = topAnchor(100, layers);
  ok(a !== null, "anchored");
  if (!a) return;
  eq(anchoredTop(a.index, a.delta, layers), 100, "nothing moved");
  eq(anchoredTop(a.index + 30, a.delta, layers), 100 + 30 * 26, "30 rows added above");
  eq(anchoredTop(a.index - 2, a.delta, layers), 100 - 2 * 26, "2 rows removed above");
  const t = topAnchor(100, timeline);
  ok(t !== null, "anchored");
  if (t) eq(anchoredTop(t.index + 5, t.delta, timeline), 100 + 5 * 24);
  eq(anchoredTop(0, 0, { ...layers, offset: 0, header: 10 }), 0, "never negative");
});

test("indexOfKey: searches outward from where the row was", () => {
  const ids = Array.from({ length: 100 }, (_, i) => `n${i}`);
  const at = (i: number) => ids[i];
  eq(indexOfKey("n40", 40, 100, at), 40);
  eq(indexOfKey("n70", 40, 100, at), 70);
  eq(indexOfKey("n3", 40, 100, at), 3);
  eq(indexOfKey("gone", 40, 100, at), -1);
  eq(indexOfKey("n99", 500, 100, at), 99, "a stale index past the end");
  eq(indexOfKey("n0", -5, 100, at), 0);
  eq(indexOfKey("n0", 0, 0, at), -1, "empty list");
  let calls = 0;
  indexOfKey("n41", 40, 100, (i) => {
    calls += 1;
    return ids[i];
  });
  eq(calls, 2, "a row that moved a little is found without scanning the list");
});

test("anchoring: rows added or removed above leave the same row at the top", () => {
  const before = Array.from({ length: 1000 }, (_, i) => `n${i}`);
  const added = [...before.slice(0, 100), ...Array.from({ length: 50 }, (_, i) => `new${i}`), ...before.slice(100)];
  const removed = before.filter((_, i) => i < 200 || i >= 260);
  const l = { ...layers, count: before.length };
  for (const list of [added, removed]) {
    const a = topAnchor(4 + 500 * 26 + 7, l);
    ok(a !== null, "anchored");
    if (!a) continue;
    const next = { ...l, count: list.length };
    const j = indexOfKey(before[a.index], a.index, list.length, (i) => list[i]);
    const b = topAnchor(anchoredTop(j, a.delta, next), next);
    eq(b && list[b.index], "n500");
    eq(b?.delta, 7);
  }
});

report("useWindow");
