import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { cx } from "../lib/cx";

/** Props for {@link Slider}. */
export interface SliderProps {
  value: number;
  onChange: (value: number) => void;
  /** Called when a drag or key press ends. */
  onCommit?: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  "aria-label"?: string;
  /** Text for screen readers ("45%"). */
  valueText?: (v: number) => string;
  /** Show the value to the right in mono. */
  showValue?: boolean | ((v: number) => string);
  className?: string;
}

/** Thin-track slider. Arrows ±step (Shift ×10), Home/End to the ends. */
export function Slider({ value, onChange, onCommit, min = 0, max = 1, step = 0.01, disabled, valueText, showValue, className, ...aria }: SliderProps) {
  const track = useRef<HTMLDivElement | null>(null);
  const [dragging, setDragging] = useState(false);
  const span = max - min || 1;
  const pct = Math.min(1, Math.max(0, (value - min) / span)) * 100;
  const snap = (v: number) => {
    const s = Math.round((v - min) / step) * step + min;
    return Number(Math.min(max, Math.max(min, s)).toFixed(10));
  };
  const fromPointer = (clientX: number) => {
    const r = track.current?.getBoundingClientRect();
    if (!r || r.width === 0) return value;
    return snap(min + ((clientX - r.left) / r.width) * span);
  };
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    const v = fromPointer(e.clientX);
    if (v !== value) onChange(v);
    (e.currentTarget.querySelector(".k-slider__thumb") as HTMLElement | null)?.focus({ preventScroll: true });
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    const v = fromPointer(e.clientX);
    if (v !== value) onChange(v);
  };
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    onCommit?.(fromPointer(e.clientX));
  };
  const onKeyDown = (e: KeyboardEvent) => {
    const big = e.shiftKey ? 10 : 1;
    let v: number | null = null;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") v = snap(value + step * big);
    else if (e.key === "ArrowLeft" || e.key === "ArrowDown") v = snap(value - step * big);
    else if (e.key === "PageUp") v = snap(value + step * 10);
    else if (e.key === "PageDown") v = snap(value - step * 10);
    else if (e.key === "Home") v = min;
    else if (e.key === "End") v = max;
    if (v == null) return;
    e.preventDefault();
    if (v !== value) onChange(v);
    onCommit?.(v);
  };
  const shown = typeof showValue === "function" ? showValue(value) : showValue ? String(Number(value.toFixed(2))) : null;
  const slider = (
    <div
      className={cx("k-slider", !shown && className)}
      data-dragging={dragging ? "" : undefined}
      data-disabled={disabled ? "" : undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
    >
      <div ref={track} className="k-slider__track">
        <div className="k-slider__fill" style={{ width: `${pct}%` }} />
        <div
          className="k-slider__thumb"
          style={{ left: `${pct}%` }}
          role="slider"
          tabIndex={disabled ? -1 : 0}
          aria-label={aria["aria-label"]}
          aria-valuemin={min}
          aria-valuemax={max}
          aria-valuenow={value}
          aria-valuetext={valueText?.(value)}
          aria-disabled={disabled || undefined}
          onKeyDown={onKeyDown}
        />
      </div>
    </div>
  );
  if (!shown) return slider;
  return (
    <div className={cx("k-slider-row", className)}>
      {slider}
      <span className="k-slider-row__value">{shown}</span>
    </div>
  );
}
