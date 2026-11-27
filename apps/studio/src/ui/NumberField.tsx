import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { cx } from "../lib/cx";
import { useField } from "./Field";

/** Props for {@link NumberField}. */
export interface NumberFieldProps {
  value: number;
  /** Called live while scrubbing / stepping and on commit. */
  onChange: (value: number) => void;
  /** Called once when an edit ends (blur, Enter, pointer up) — use for undoable writes. */
  onCommit?: (value: number) => void;
  /** Short scrub label inside the field ("X", "W", "°"). Drag it to scrub. */
  label?: ReactNode;
  /** Unit suffix ("px", "%", "f"). */
  unit?: string;
  min?: number;
  max?: number;
  /** Arrow / scrub step. Default 1. Shift ×10, Alt ×0.1. */
  step?: number;
  /** Decimal places shown. Default from step (0 for integer steps). */
  precision?: number;
  /** Pixels of drag per step. Default 2. */
  pixelsPerStep?: number;
  size?: "sm" | "md";
  disabled?: boolean;
  /** Show this text when the value is mixed (multi-selection). */
  mixed?: boolean;
  "aria-label"?: string;
  id?: string;
  className?: string;
}

/** Evaluate a tiny arithmetic expression (numbers, + - * / and parentheses). Null when invalid. */
export function evalExpression(src: string): number | null {
  const s = src.replace(/,/g, ".").replace(/\s+/g, "");
  if (!s || /[^0-9.+\-*/()e]/i.test(s)) return null;
  let i = 0;
  const peek = () => s[i];
  const num = (): number | null => {
    const m = /^(\d+\.?\d*|\.\d+)(e[+-]?\d+)?/i.exec(s.slice(i));
    if (!m) return null;
    i += m[0].length;
    return parseFloat(m[0]);
  };
  const factor = (): number | null => {
    if (peek() === "-") {
      i += 1;
      const f = factor();
      return f == null ? null : -f;
    }
    if (peek() === "+") {
      i += 1;
      return factor();
    }
    if (peek() === "(") {
      i += 1;
      const v = expr();
      if (peek() !== ")") return null;
      i += 1;
      return v;
    }
    return num();
  };
  const term = (): number | null => {
    let v = factor();
    while (v != null && (peek() === "*" || peek() === "/")) {
      const op = s[i++];
      const r = factor();
      if (r == null) return null;
      v = op === "*" ? v * r : v / r;
    }
    return v;
  };
  const expr = (): number | null => {
    let v = term();
    while (v != null && (peek() === "+" || peek() === "-")) {
      const op = s[i++];
      const r = term();
      if (r == null) return null;
      v = op === "+" ? v + r : v - r;
    }
    return v;
  };
  const v = expr();
  return v != null && i === s.length && Number.isFinite(v) ? v : null;
}

function decimals(step: number): number {
  if (Number.isInteger(step)) return 0;
  const s = String(step);
  return s.includes("e-") ? Number(s.split("e-")[1]) : (s.split(".")[1] ?? "").length;
}

/**
 * Compact numeric field: drag the label to scrub, arrows ±step (Shift ×10,
 * Alt ×0.1), type an expression ("120*2"), Enter commits, Escape reverts.
 */
export function NumberField({
  value,
  onChange,
  onCommit,
  label,
  unit,
  min = -Infinity,
  max = Infinity,
  step = 1,
  precision,
  pixelsPerStep = 2,
  size = "md",
  disabled,
  mixed,
  id,
  className,
  ...aria
}: NumberFieldProps) {
  const f = useField();
  const digits = precision ?? decimals(step);
  const fmt = (n: number) => (Number.isFinite(n) ? String(Number(n.toFixed(digits))) : "");
  const clamp = (n: number) => Math.min(max, Math.max(min, n));
  const round = (n: number) => Number(clamp(n).toFixed(digits));
  const [text, setText] = useState(mixed ? "" : fmt(value));
  const [editing, setEditing] = useState(false);
  const [scrubbing, setScrubbing] = useState(false);
  const drag = useRef<{ x: number; start: number; last: number; moved: boolean } | null>(null);
  const input = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!editing) setText(mixed ? "" : fmt(value));
    // `fmt` only depends on `digits`, which is listed.
  }, [value, editing, mixed, digits]);

  const mult = (e: { shiftKey: boolean; altKey: boolean }) => (e.shiftKey ? 10 : e.altKey ? 0.1 : 1);

  const commitText = () => {
    setEditing(false);
    const v = evalExpression(text);
    if (v == null) {
      setText(mixed ? "" : fmt(value));
      return;
    }
    const next = round(v);
    setText(fmt(next));
    if (next !== value) onChange(next);
    onCommit?.(next);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      const base = evalExpression(text) ?? value;
      const next = round(base + (e.key === "ArrowUp" ? 1 : -1) * step * mult(e));
      setText(fmt(next));
      onChange(next);
      onCommit?.(next);
    } else if (e.key === "Enter") {
      e.preventDefault();
      commitText();
      input.current?.select();
    } else if (e.key === "Escape") {
      if (editing) {
        e.preventDefault();
        e.stopPropagation();
        setEditing(false);
        setText(mixed ? "" : fmt(value));
        input.current?.blur();
      }
    }
  };

  const onPointerDown = (e: PointerEvent<HTMLSpanElement>) => {
    if (disabled || e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, start: value, last: value, moved: false };
  };
  const onPointerMove = (e: PointerEvent<HTMLSpanElement>) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    if (!d.moved && Math.abs(dx) < 2) return;
    if (!d.moved) {
      d.moved = true;
      setScrubbing(true);
      document.body.dataset.resizing = "col";
    }
    const next = round(d.start + Math.round(dx / pixelsPerStep) * step * mult(e));
    if (next !== d.last) {
      d.last = next;
      onChange(next);
    }
  };
  const endDrag = (e: PointerEvent<HTMLSpanElement>) => {
    const d = drag.current;
    drag.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    delete document.body.dataset.resizing;
    setScrubbing(false);
    if (!d) return;
    if (d.moved) onCommit?.(d.last);
    else input.current?.focus();
  };

  return (
    <div
      className={cx("k-input k-num", className)}
      data-size={size}
      data-scrubbing={scrubbing ? "" : undefined}
      data-disabled={disabled ? "" : undefined}
      data-invalid={f?.invalid ? "" : undefined}
    >
      {label != null && (
        <span className="k-num__label" aria-hidden="true" onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={endDrag} onPointerCancel={endDrag}>
          {label}
        </span>
      )}
      <input
        ref={input}
        id={id ?? f?.id}
        type="text"
        inputMode="decimal"
        role="spinbutton"
        aria-label={aria["aria-label"]}
        aria-valuenow={mixed ? undefined : value}
        aria-valuemin={Number.isFinite(min) ? min : undefined}
        aria-valuemax={Number.isFinite(max) ? max : undefined}
        aria-describedby={f?.describedBy}
        placeholder={mixed ? "Mixed" : undefined}
        disabled={disabled}
        value={text}
        spellCheck={false}
        autoComplete="off"
        onFocus={(e) => {
          setEditing(true);
          e.currentTarget.select();
        }}
        onChange={(e) => setText(e.target.value)}
        onBlur={commitText}
        onKeyDown={onKeyDown}
      />
      {unit && <span className="k-num__unit">{unit}</span>}
    </div>
  );
}
