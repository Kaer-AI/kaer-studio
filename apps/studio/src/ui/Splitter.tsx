import { useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { cx } from "../lib/cx";
import { setPanelSize, useUi } from "../lib/store";

/** Props for {@link Splitter}. */
export interface SplitterProps {
  /** "vertical" = a vertical line between side-by-side panes (drag left/right). */
  orientation: "vertical" | "horizontal";
  size: number;
  min: number;
  max: number;
  /** +1 when dragging right/down grows the pane, −1 when it shrinks it (pane on the end side). */
  sign: 1 | -1;
  /** Live size while dragging. */
  onResize: (size: number) => void;
  /** Final size (pointer up, key press, reset). */
  onCommit: (size: number) => void;
  /** Double-click / Enter resets to this. */
  defaultSize?: number;
  label?: string;
  className?: string;
}

/** A 1 px hairline handle with a 7 px hit area. Arrows ±8 px (Shift ±32), double-click resets. */
export function Splitter({ orientation, size, min, max, sign, onResize, onCommit, defaultSize, label = "Resize", className }: SplitterProps) {
  const drag = useRef<{ start: number; size: number; last: number } | null>(null);
  const [dragging, setDragging] = useState(false);
  const clamp = (n: number) => Math.round(Math.min(max, Math.max(min, n)));
  const axis = (e: PointerEvent) => (orientation === "vertical" ? e.clientX : e.clientY);

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { start: axis(e), size, last: size };
    setDragging(true);
    document.body.dataset.resizing = orientation === "vertical" ? "col" : "row";
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    const next = clamp(d.size + (axis(e) - d.start) * sign);
    if (next !== d.last) {
      d.last = next;
      onResize(next);
    }
  };
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    drag.current = null;
    setDragging(false);
    delete document.body.dataset.resizing;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (d) onCommit(d.last);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    const step = e.shiftKey ? 32 : 8;
    const grow = orientation === "vertical" ? ["ArrowRight", "ArrowLeft"] : ["ArrowDown", "ArrowUp"];
    let next: number | null = null;
    if (e.key === grow[0]) next = clamp(size + step * sign);
    else if (e.key === grow[1]) next = clamp(size - step * sign);
    else if (e.key === "Home") next = min;
    else if (e.key === "End") next = max;
    else if (e.key === "Enter" && defaultSize != null) next = clamp(defaultSize);
    if (next == null) return;
    e.preventDefault();
    onResize(next);
    onCommit(next);
  };
  return (
    <div
      role="separator"
      aria-orientation={orientation}
      aria-label={label}
      aria-valuenow={size}
      aria-valuemin={min}
      aria-valuemax={max}
      tabIndex={0}
      className={cx("k-splitter", className)}
      data-dragging={dragging ? "" : undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
      onDoubleClick={() => {
        if (defaultSize == null) return;
        onResize(clamp(defaultSize));
        onCommit(clamp(defaultSize));
      }}
      onKeyDown={onKeyDown}
    />
  );
}

/** Props for {@link SplitView}. */
export interface SplitViewProps {
  /** Persistence key in `ui.panels` ("studio.left"). */
  id: string;
  /** Where the sized pane sits: "start" (left/top) or "end" (right/bottom). */
  side: "start" | "end";
  /** "horizontal" = panes side by side (default); "vertical" = stacked. */
  direction?: "horizontal" | "vertical";
  defaultSize: number;
  min?: number;
  max?: number;
  /** The sized pane. */
  pane: ReactNode;
  /** Hide the sized pane (keeps its size for later). */
  collapsed?: boolean;
  /** The flexible rest. */
  children: ReactNode;
  paneClassName?: string;
  className?: string;
  /** Accessible name of the handle. */
  label?: string;
}

/** Two panes with a persisted, resizable size. Nest SplitViews for three-pane layouts. */
export function SplitView({ id, side, direction = "horizontal", defaultSize, min = 120, max = 640, pane, collapsed, children, paneClassName, className, label }: SplitViewProps) {
  const stored = useUi((u) => u.panels[id]);
  const [live, setLive] = useState<number | null>(null);
  const size = Math.min(max, Math.max(min, live ?? stored ?? defaultSize));
  const horizontal = direction === "horizontal";
  const paneEl = (
    <div key="pane" className={cx("k-split__pane", paneClassName)} style={horizontal ? { width: size } : { height: size }} hidden={collapsed}>
      {pane}
    </div>
  );
  const handle = collapsed ? null : (
    <Splitter
      key="handle"
      orientation={horizontal ? "vertical" : "horizontal"}
      size={size}
      min={min}
      max={max}
      sign={side === "start" ? 1 : -1}
      defaultSize={defaultSize}
      label={label}
      onResize={setLive}
      onCommit={(n) => {
        setLive(null);
        setPanelSize(id, n);
      }}
    />
  );
  const rest = (
    <div key="rest" className="k-split__rest">
      {children}
    </div>
  );
  // Same element order and keys whether collapsed or not, so nothing remounts.
  return (
    <div className={cx("k-split", className)} data-direction={direction}>
      {side === "start" ? [paneEl, handle, rest] : [rest, handle, paneEl]}
    </div>
  );
}
