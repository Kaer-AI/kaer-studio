/**
 * Windowed lists: mount only the rows of a long list of fixed-height rows that
 * are in or near the scroller's viewport. Gaps stand in for the other rows, so
 * the scroll height, the scrollbar and the DOM order stay as if every row were
 * mounted. Pinned rows (focus, an open editor, a drag source) stay mounted
 * wherever they are, in their place in the list.
 *
 * The math is pure and unit-tested (useWindow.test.ts). The hook reads the
 * scroller on scroll and resize only, never while rendering, and re-renders
 * only when the mounted range changes.
 *
 * ```tsx
 * const win = useWindow({ scroller, count: rows.length, rowHeight: ROW_H, pinned: [focused] });
 * win.items.map((it) =>
 *   typeof it === "number" ? <Row key={rows[it].id} row={rows[it]} /> : <div key={it.key} style={{ height: it.height }} aria-hidden="true" />,
 * );
 * ```
 */
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";

/** Rows `[start, end)` to mount, and the height of the rows around them. */
export interface WindowRange {
  /** First mounted row. */
  start: number;
  /** One past the last mounted row. */
  end: number;
  /** Height of the rows above `start` (px). */
  padTop: number;
  /** Height of the rows from `end` on (px). */
  padBottom: number;
}

/**
 * The rows of a `count`-row list (`rowHeight` px each) that a viewport
 * `viewportHeight` px tall shows when scrolled `scrollTop` px past the top of
 * row 0, plus `overscan` rows on each side, clamped to the list. An offset
 * before the list (elastic overscroll) shows the first rows; one past the end
 * (the list just shrank) the last. An unmeasured (0 px) viewport still mounts
 * the row at the offset; a non-positive row height mounts every row.
 */
export function visibleRange(scrollTop: number, viewportHeight: number, rowHeight: number, count: number, overscan = 0): WindowRange {
  const n = count > 0 ? Math.floor(count) : 0;
  if (n === 0) return { start: 0, end: 0, padTop: 0, padBottom: 0 };
  if (!(rowHeight > 0)) return { start: 0, end: n, padTop: 0, padBottom: 0 };
  const view = viewportHeight > 0 ? viewportHeight : 0;
  const extra = overscan > 0 ? Math.floor(overscan) : 0;
  const top = Math.min(Math.max(0, scrollTop || 0), Math.max(0, n * rowHeight - view));
  const first = Math.min(n - 1, Math.floor(top / rowHeight));
  const last = Math.max(first + 1, Math.ceil((top + view) / rowHeight));
  const start = Math.max(0, first - extra);
  const end = Math.min(n, last + extra);
  return { start, end, padTop: start * rowHeight, padBottom: (n - end) * rowHeight };
}

/** How a row is brought into view: the least scrolling that shows it whole, or lined up with the top, centre or bottom. */
export type ScrollAlign = "nearest" | "start" | "center" | "end";

/**
 * The scroll offset (px past the top of row 0, as in {@link visibleRange})
 * that shows row `index` (clamped to the list). "nearest" returns `scrollTop`
 * unchanged when the row is already wholly in view, else lines up the edge it
 * is beyond (its top when it is taller than the viewport). The result may lie
 * outside the scrollable range; the scroller clamps it.
 */
export function scrollForIndex(index: number, scrollTop: number, viewportHeight: number, rowHeight: number, count: number, align: ScrollAlign = "nearest"): number {
  const top = Number.isFinite(scrollTop) ? scrollTop : 0;
  const n = count > 0 ? Math.floor(count) : 0;
  if (n === 0 || !(rowHeight > 0)) return top;
  const i = Math.min(n - 1, Math.max(0, Math.floor(index) || 0));
  const view = viewportHeight > 0 ? viewportHeight : 0;
  const rowTop = i * rowHeight;
  const rowBottom = rowTop + rowHeight;
  if (align === "start") return rowTop;
  if (align === "end") return rowBottom - view;
  if (align === "center") return rowTop - (view - rowHeight) / 2;
  if (rowTop < top || (rowHeight > view && rowTop !== top)) return rowTop;
  if (rowBottom > top + view && rowHeight <= view) return rowBottom - view;
  return top;
}

/** Where a list sits in its scroller and how its rows are sized (px). */
export interface ListLayout {
  /** Rows in the list. */
  count: number;
  /** Height of every row. */
  rowHeight: number;
  /** Rows mounted beyond each edge of the viewport. */
  overscan: number;
  /** Where row 0 starts in the scroller's content (padding or content above the rows). */
  offset: number;
  /** Height of a sticky header over the top of the viewport. */
  header: number;
}

/** {@link visibleRange} for a scroller at `scrollTop` that is `clientHeight` px tall. */
export function scrollerRange(scrollTop: number, clientHeight: number, l: ListLayout): WindowRange {
  return visibleRange(scrollTop - l.offset + l.header, clientHeight - l.header, l.rowHeight, l.count, l.overscan);
}

/** The scroller's `scrollTop` that shows row `index` ({@link scrollForIndex}); `scrollTop` itself when no scrolling is needed. Never negative. */
export function scrollerTopFor(index: number, scrollTop: number, clientHeight: number, l: ListLayout, align: ScrollAlign = "nearest"): number {
  const from = scrollTop - l.offset + l.header;
  const to = scrollForIndex(index, from, clientHeight - l.header, l.rowHeight, l.count, align);
  return to === from ? scrollTop : Math.max(0, to + l.offset - l.header);
}

/** The row at the top of a scroller's view, and how far (px) the view starts past that row's top. */
export interface TopAnchor {
  index: number;
  delta: number;
}

/**
 * The row at the top of the view of a scroller at `scrollTop` (under any sticky
 * header), and how far past its top the view starts: what should stay put when
 * rows above it come or go. Null while the first row's top is in view (rows added
 * at the top should then show) and for an empty list.
 */
export function topAnchor(scrollTop: number, l: ListLayout): TopAnchor | null {
  const n = l.count > 0 ? Math.floor(l.count) : 0;
  const y = (Number.isFinite(scrollTop) ? scrollTop : 0) - l.offset + l.header;
  if (n === 0 || !(l.rowHeight > 0) || !(y > 0)) return null;
  const index = Math.min(n - 1, Math.floor(y / l.rowHeight));
  return { index, delta: y - index * l.rowHeight };
}

/** The scroller's `scrollTop` that puts an anchored row, now at `index`, back where {@link topAnchor} found it. */
export function anchoredTop(index: number, delta: number, l: ListLayout): number {
  return Math.max(0, index * l.rowHeight + delta + l.offset - l.header);
}

/** Index of the row keyed `key` among `count` rows, searching outward from `near` (where it last was); -1 when it is gone. */
export function indexOfKey(key: string, near: number, count: number, keyAt: (index: number) => string): number {
  const n = count > 0 ? Math.floor(count) : 0;
  if (n === 0) return -1;
  const c = Math.min(n - 1, Math.max(0, Math.floor(near) || 0));
  for (let d = 0; c + d < n || c - d >= 0; d += 1) {
    if (c + d < n && keyAt(c + d) === key) return c + d;
    if (d > 0 && c - d >= 0 && keyAt(c - d) === key) return c - d;
  }
  return -1;
}

/** Empty space standing in for a run of unmounted rows. */
export interface WindowGap {
  /**
   * React key, from the gap's first row: unique among a list's gaps, never a
   * row id, and a keyed gap always starts at the same row, so its element
   * never moves when the window shifts (nothing for scroll anchoring to chase).
   */
  key: string;
  /** Height (px). */
  height: number;
}

/**
 * What a windowed list mounts, in list order: the indices of `range` and of
 * `pinned` rows outside it, with a {@link WindowGap} for every run of rows in
 * between. Pinned indices outside the list, duplicates and non-integers are ignored.
 */
export function windowItems(range: Pick<WindowRange, "start" | "end">, pinned: readonly number[], count: number, rowHeight: number): Array<number | WindowGap> {
  const n = count > 0 ? Math.floor(count) : 0;
  const start = Math.min(n, Math.max(0, range.start));
  const end = Math.min(n, Math.max(start, range.end));
  const extra = [...new Set(pinned)].filter((i) => Number.isInteger(i) && i >= 0 && i < n && (i < start || i >= end)).sort((a, b) => a - b);
  const runs: Array<[number, number]> = [];
  for (const i of extra) if (i < start) runs.push([i, i + 1]);
  if (end > start) runs.push([start, end]);
  for (const i of extra) if (i >= end) runs.push([i, i + 1]);
  const out: Array<number | WindowGap> = [];
  let at = 0;
  const gapTo = (to: number) => {
    if (to > at) out.push({ key: `\u0001gap${at}`, height: (to - at) * rowHeight });
  };
  for (const [from, to] of runs) {
    gapTo(from);
    for (let i = from; i < to; i += 1) out.push(i);
    at = to;
  }
  gapTo(n);
  return out;
}

/** Options for {@link useWindow}. */
export interface WindowOptions {
  /** The scrolling element. Pass the element itself (a callback ref into state) so the hook attaches once it exists. */
  scroller: HTMLElement | null;
  /** Rows in the list. */
  count: number;
  /** Height of every row (px); the rows' CSS must use the same constant. */
  rowHeight: number;
  /** Rows mounted beyond each edge of the viewport. Default 8. */
  overscan?: number;
  /** Where row 0 starts in the scroller's content (px): padding or content above the rows. Default 0. */
  offset?: number;
  /** Height of a sticky header over the top of the viewport (px). Default 0. */
  header?: number;
  /** Rows that stay mounted wherever they are: keyboard focus, an open editor, a drag source. */
  pinned?: readonly number[];
  /**
   * Each row's stable key (a node id). Given, rows that come or go above the view
   * (an agent adding layers, a group opening) leave the rows on screen where they
   * are, unless the first row's top is in view, where new rows show. The browser's
   * own scroll anchoring is turned off for the scroller: it cannot follow a row
   * that unmounts, so it held the view for small changes and not for big ones.
   */
  keyAt?: (index: number) => string;
}

/** Result of {@link useWindow}. */
export interface ListWindow extends WindowRange {
  /** What to mount, in list order: row indices, and gaps for the rows in between. */
  items: Array<number | WindowGap>;
  /** Scroll so row `index` is in view. Works by index, so the row need not be mounted; stable while the scroller is. */
  scrollToIndex: (index: number, align?: ScrollAlign) => void;
}

interface Metrics {
  top: number;
  height: number;
}

/** The row at the top of the view, by key, and how far the view starts past its top. */
interface KeyedAnchor extends TopAnchor {
  key: string;
}

const NO_PINS: readonly number[] = [];

function sameRange(a: Metrics, b: Metrics, l: ListLayout): boolean {
  const x = scrollerRange(a.top, a.height, l);
  const y = scrollerRange(b.top, b.height, l);
  return x.start === y.start && x.end === y.end;
}

function keyedAnchor(top: number, l: ListLayout, keyAt: ((index: number) => string) | undefined): KeyedAnchor | null {
  const a = keyAt ? topAnchor(top, l) : null;
  return a && keyAt ? { ...a, key: keyAt(a.index) } : null;
}

/** Window a list of `count` fixed-height rows inside `scroller`. */
export function useWindow({ scroller, count, rowHeight, overscan = 8, offset = 0, header = 0, pinned = NO_PINS, keyAt }: WindowOptions): ListWindow {
  const layout: ListLayout = { count, rowHeight, overscan, offset, header };
  // Scroller metrics the mounted range comes from. Replaced only when the range moves,
  // so scrolling within a row (or sideways) renders nothing.
  const [shown, setShown] = useState<Metrics>({ top: 0, height: 0 });
  // Latest metrics; committed metrics, layout and keys. For the listeners and scrollToIndex.
  const live = useRef<Metrics>(shown);
  const committed = useRef(shown);
  const latest = useRef(layout);
  const keys = useRef(keyAt);
  // The row at the top of the view by the last scroll (or list change): kept in place when rows above it come or go.
  const anchor = useRef<KeyedAnchor | null>(null);
  useLayoutEffect(() => {
    latest.current = layout;
    committed.current = shown;
    keys.current = keyAt;
  });

  useLayoutEffect(() => {
    if (!scroller) return undefined;
    const sync = (top: number, height: number, now: boolean) => {
      const m = { top, height };
      live.current = m;
      anchor.current = keyedAnchor(top, latest.current, keys.current);
      if (sameRange(committed.current, m, latest.current)) return;
      // From a scroll or resize event, mount the rows before this frame paints, not a frame later.
      if (now) flushSync(() => setShown(m));
      else setShown(m);
    };
    const onScroll = () => sync(scroller.scrollTop, live.current.height, true);
    const onResize = () => sync(scroller.scrollTop, scroller.clientHeight, true);
    // With keys the hook anchors the view itself (below); the browser's anchoring would move it twice.
    const anchoring = scroller.style.overflowAnchor;
    if (keys.current) scroller.style.overflowAnchor = "none";
    sync(scroller.scrollTop, scroller.clientHeight, false);
    scroller.addEventListener("scroll", onScroll, { passive: true });
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(onResize);
    ro?.observe(scroller);
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      ro?.disconnect();
      scroller.style.overflowAnchor = anchoring;
    };
  }, [scroller]);

  // Rows came or went above the view (the anchored key is no longer at its index):
  // scroll by as much, before paint, so the rows on screen stay where they were.
  useLayoutEffect(() => {
    const a = anchor.current;
    if (!scroller || !keyAt) {
      anchor.current = null;
      return;
    }
    if (a && a.index < layout.count && keyAt(a.index) === a.key) return;
    const at = a ? indexOfKey(a.key, a.index, layout.count, keyAt) : -1;
    if (a && at >= 0) {
      const target = anchoredTop(at, a.delta, layout);
      if (scroller.scrollTop !== target) scroller.scrollTop = target;
      const m = { top: scroller.scrollTop, height: live.current.height };
      live.current = m;
      if (!sameRange(shown, m, layout)) setShown(m);
    }
    // Re-anchor on the new list (the anchored row itself may be gone: then the view stays at its offset).
    anchor.current = keyedAnchor(live.current.top, layout, keyAt);
  });

  // `shown` follows the scroller only when the range moves under the layout of the
  // time, so it can be stale for another layout: a 1-row list keeps its unmeasured
  // {0, 0}. Once the list changes (rows added or removed, another offset), take the
  // latest metrics before paint, or a list that grew under a still viewport would
  // mount only the overscan.
  useLayoutEffect(() => {
    const m = live.current;
    if (m !== shown && !sameRange(shown, m, layout)) setShown(m);
    // `layout` is rebuilt every render: its fields are the dependencies.
  }, [count, rowHeight, overscan, offset, header]);

  const scrollToIndex = useCallback(
    (index: number, align: ScrollAlign = "nearest") => {
      if (!scroller) return;
      const l = latest.current;
      // In view by the last scroll event: done, without reading layout.
      if (align === "nearest" && scrollerTopFor(index, live.current.top, live.current.height, l) === live.current.top) return;
      // The browser may have moved the scroller since that event (clamped after a shrink, scroll anchoring): measure.
      const top = scroller.scrollTop;
      const height = scroller.clientHeight;
      const target = scrollerTopFor(index, top, height, l, align);
      if (target !== top) scroller.scrollTop = target;
      // Mount the rows there in this render rather than after the scroll event.
      const m = { top: scroller.scrollTop, height };
      live.current = m;
      // Anchor to the new view now: a list change before the scroll event must not pull it back.
      anchor.current = keyedAnchor(m.top, l, keys.current);
      setShown((prev) => (sameRange(prev, m, l) ? prev : m));
    },
    [scroller],
  );

  const range = scrollerRange(shown.top, shown.height, layout);
  return { ...range, items: windowItems(range, pinned, count, rowHeight), scrollToIndex };
}
