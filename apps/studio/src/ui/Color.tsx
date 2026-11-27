import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { hexToHsv, hsvToHex, hueColor, normalizeHex, type Hsva } from "../lib/color";
import { cx } from "../lib/cx";
import type { PlacementString } from "../lib/position";
import { IconButton } from "./Button";
import { useField } from "./Field";
import { PopoverSurface } from "./Popover";
import type { Anchor } from "./floating";

/** Default swatches (neutrals + a warm/cool set). Projects pass their palette instead. */
export const DEFAULT_SWATCHES = [
  "#141414", "#5e5e5e", "#8a8a8a", "#dcdcdc", "#ffffff",
  "#0b9d89", "#2563eb", "#7c3aed", "#e11d48", "#d97706",
];

type EyeDropperCtor = new () => { open: () => Promise<{ sRGBHex: string }> };

function nativeEyedropper(): (() => Promise<string | null>) | null {
  const ED = (window as unknown as { EyeDropper?: EyeDropperCtor }).EyeDropper;
  if (!ED) return null;
  return async () => {
    try {
      const r = await new ED().open();
      return r.sRGBHex;
    } catch {
      return null;
    }
  };
}

/** Props for {@link ColorPicker}. */
export interface ColorPickerProps {
  /** Hex colour (#rgb, #rrggbb, #rrggbbaa). Invalid values show black. */
  value: string;
  onChange: (hex: string) => void;
  /** Called when a drag ends or a swatch / hex is committed. */
  onCommit?: (hex: string) => void;
  /** Show the alpha strip. Default true. */
  alpha?: boolean;
  /** Swatches row (project palette). Default {@link DEFAULT_SWATCHES}; [] hides it. */
  swatches?: readonly string[];
  /**
   * Eyedropper: resolve a colour (e.g. from the stage via `/api/sample`).
   * Default: the browser EyeDropper when available; otherwise the button hides.
   */
  onEyedropper?: () => Promise<string | null> | string | null;
}

const clamp01 = (n: number) => Math.min(1, Math.max(0, n));

/** SV square + hue strip + alpha strip + hex input + swatches + eyedropper. */
export function ColorPicker({ value, onChange, onCommit, alpha = true, swatches = DEFAULT_SWATCHES, onEyedropper }: ColorPickerProps) {
  const [hsv, setHsv] = useState<Hsva>(() => hexToHsv(value) ?? { h: 0, s: 0, v: 0, a: 1 });
  const lastOut = useRef(value);
  const [hex, setHex] = useState(value);

  // Follow external changes without losing hue on greys.
  useEffect(() => {
    if (normalizeHex(value) === normalizeHex(lastOut.current)) return;
    const next = hexToHsv(value);
    if (next) setHsv((prev) => (next.s === 0 || next.v === 0 ? { ...next, h: prev.h } : next));
    lastOut.current = value;
    setHex(value);
  }, [value]);

  const emit = (next: Hsva, commit = false) => {
    const a = alpha ? next.a : 1;
    const out = hsvToHex({ ...next, a });
    setHsv(next);
    setHex(out);
    lastOut.current = out;
    onChange(out);
    if (commit) onCommit?.(out);
  };

  const dropper = onEyedropper ?? nativeEyedropper();
  const pick = async () => {
    if (!dropper) return;
    const c = await dropper();
    const n = c ? hexToHsv(c) : null;
    if (n) emit({ ...n, a: hsv.a }, true);
  };

  return (
    <div className="k-color">
      <SvSquare hsv={hsv} onChange={(n, c) => emit(n, c)} />
      <Strip
        kind="hue"
        value={hsv.h / 360}
        label="Hue"
        valueText={`${Math.round(hsv.h)}°`}
        onChange={(t, c) => emit({ ...hsv, h: t * 360 }, c)}
      />
      {alpha && (
        <Strip
          kind="alpha"
          value={hsv.a}
          label="Opacity"
          valueText={`${Math.round(hsv.a * 100)}%`}
          solid={hsvToHex({ ...hsv, a: 1 })}
          onChange={(t, c) => emit({ ...hsv, a: Math.round(t * 100) / 100 }, c)}
        />
      )}
      <div className="k-color__row">
        <div className="k-input" data-size="sm" data-mono="" style={{ flex: 1 }}>
          <input
            aria-label="Hex colour"
            value={hex}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => setHex(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") (e.target as HTMLInputElement).blur();
            }}
            onBlur={() => {
              const n = hexToHsv(hex);
              if (n) emit(alpha ? n : { ...n, a: 1 }, true);
              else setHex(hsvToHex({ ...hsv, a: alpha ? hsv.a : 1 }));
            }}
          />
        </div>
        {alpha && (
          <span className="mono" style={{ width: 36, textAlign: "right", fontSize: 11, color: "var(--text-3)" }}>
            {Math.round(hsv.a * 100)}%
          </span>
        )}
        {dropper && <IconButton icon="eyedropper" label="Pick from screen" size="sm" onClick={() => void pick()} />}
      </div>
      {swatches.length > 0 && (
        <div className="k-color__swatches" role="group" aria-label="Swatches">
          {swatches.map((s) => (
            <button
              key={s}
              type="button"
              className="k-color__swatch"
              style={{ "--swatch": s } as CSSProperties}
              aria-label={s}
              title={s}
              aria-pressed={normalizeHex(s) === normalizeHex(hex)}
              onClick={() => {
                const n = hexToHsv(s);
                if (n) emit(n, true);
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}

/* Shared pointer-drag helper for the 2D square and 1D strips. */
function usePointerDrag(onMove: (x: number, y: number, done: boolean) => void) {
  const ref = useRef<HTMLDivElement | null>(null);
  const active = useRef(false);
  const at = (e: PointerEvent, done: boolean) => {
    const r = ref.current?.getBoundingClientRect();
    if (!r) return;
    onMove(clamp01((e.clientX - r.left) / r.width), clamp01((e.clientY - r.top) / r.height), done);
  };
  return {
    ref,
    onPointerDown: (e: PointerEvent<HTMLDivElement>) => {
      if (e.button !== 0) return;
      active.current = true;
      e.currentTarget.setPointerCapture(e.pointerId);
      e.currentTarget.focus({ preventScroll: true });
      at(e, false);
    },
    onPointerMove: (e: PointerEvent<HTMLDivElement>) => {
      if (active.current) at(e, false);
    },
    onPointerUp: (e: PointerEvent<HTMLDivElement>) => {
      if (!active.current) return;
      active.current = false;
      at(e, true);
    },
  };
}

function SvSquare({ hsv, onChange }: { hsv: Hsva; onChange: (n: Hsva, commit: boolean) => void }) {
  const drag = usePointerDrag((x, y, done) => onChange({ ...hsv, s: x, v: 1 - y }, done));
  const onKeyDown = (e: KeyboardEvent) => {
    const d = e.shiftKey ? 0.1 : 0.01;
    let { s, v } = hsv;
    if (e.key === "ArrowLeft") s -= d;
    else if (e.key === "ArrowRight") s += d;
    else if (e.key === "ArrowUp") v += d;
    else if (e.key === "ArrowDown") v -= d;
    else return;
    e.preventDefault();
    onChange({ ...hsv, s: clamp01(s), v: clamp01(v) }, true);
  };
  return (
    <div
      {...drag}
      className="k-color__sv"
      style={{ "--hue": hueColor(hsv.h) } as CSSProperties}
      role="slider"
      tabIndex={0}
      aria-label="Saturation and brightness"
      aria-valuetext={`Saturation ${Math.round(hsv.s * 100)}%, brightness ${Math.round(hsv.v * 100)}%`}
      aria-valuenow={Math.round(hsv.s * 100)}
      onKeyDown={onKeyDown}
    >
      <div className="k-color__sv-thumb" style={{ left: `${hsv.s * 100}%`, top: `${(1 - hsv.v) * 100}%`, background: hsvToHex({ ...hsv, a: 1 }) }} />
    </div>
  );
}

function Strip({
  kind,
  value,
  label,
  valueText,
  solid,
  onChange,
}: {
  kind: "hue" | "alpha";
  value: number;
  label: string;
  valueText: string;
  solid?: string;
  onChange: (t: number, commit: boolean) => void;
}) {
  const drag = usePointerDrag((x, _y, done) => onChange(x, done));
  const onKeyDown = (e: KeyboardEvent) => {
    const d = (e.shiftKey ? 10 : 1) / (kind === "hue" ? 360 : 100);
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") onChange(clamp01(value - d), true);
    else if (e.key === "ArrowRight" || e.key === "ArrowUp") onChange(clamp01(value + d), true);
    else return;
    e.preventDefault();
  };
  return (
    <div
      {...drag}
      className={cx("k-color__strip", `k-color__strip--${kind}`)}
      style={solid ? ({ "--solid": solid } as CSSProperties) : undefined}
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={kind === "hue" ? 360 : 100}
      aria-valuenow={Math.round(value * (kind === "hue" ? 360 : 100))}
      aria-valuetext={valueText}
      onKeyDown={onKeyDown}
    >
      <div className="k-color__strip-thumb" style={{ left: `${value * 100}%` }} />
    </div>
  );
}

/** Props for {@link ColorPopover}. */
export interface ColorPopoverProps extends ColorPickerProps {
  open: boolean;
  anchor: Anchor;
  onClose: () => void;
  placement?: PlacementString;
  /** Join to the anchor. Default true. */
  joined?: boolean;
}

/** The picker in a popover anchored to any element. */
export function ColorPopover({ open, anchor, onClose, placement = "bottom-start", joined = true, ...picker }: ColorPopoverProps) {
  return (
    <PopoverSurface open={open} anchor={anchor} onClose={onClose} placement={placement} joined={joined} padded={false} label="Colour" autoFocus={false}>
      <ColorPicker {...picker} />
    </PopoverSurface>
  );
}

/** Props for {@link ColorField}. */
export interface ColorFieldProps extends Omit<ColorPickerProps, "value" | "onChange"> {
  value: string;
  onChange: (hex: string) => void;
  size?: "sm" | "md";
  disabled?: boolean;
  "aria-label"?: string;
  id?: string;
  className?: string;
}

/** Swatch + hex input; the swatch opens the ColorPopover joined to the field. */
export function ColorField({ value, onChange, onCommit, size = "md", disabled, id, className, alpha = true, swatches, onEyedropper, ...aria }: ColorFieldProps) {
  const f = useField();
  const [open, setOpen] = useState(false);
  const [text, setText] = useState(value);
  const wrap = useRef<HTMLDivElement | null>(null);
  const swatchBtn = useRef<HTMLButtonElement | null>(null);
  useEffect(() => setText(value), [value]);
  const parsed = normalizeHex(value);
  const a = parsed && parsed.length === 9 ? Math.round((parseInt(parsed.slice(7), 16) / 255) * 100) : 100;
  return (
    <div ref={wrap} className={cx("k-input k-color-field", className)} data-size={size} data-mono="" data-disabled={disabled ? "" : undefined}>
      <button
        ref={swatchBtn}
        type="button"
        className="k-color-field__swatch"
        style={{ "--swatch": parsed ?? "transparent" } as CSSProperties}
        aria-label="Open colour picker"
        aria-haspopup="dialog"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => setOpen(!open)}
      />
      <input
        id={id ?? f?.id}
        aria-label={aria["aria-label"]}
        aria-describedby={f?.describedBy}
        value={text.replace(/^#/, "").slice(0, 6)}
        spellCheck={false}
        autoComplete="off"
        disabled={disabled}
        onChange={(e) => setText(`#${e.target.value.replace(/^#/, "")}`)}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        }}
        onBlur={() => {
          const n = normalizeHex(text);
          if (!n) {
            setText(value);
            return;
          }
          // Keep the existing alpha when only rgb was typed.
          const out = n.length === 7 && parsed && parsed.length === 9 ? n + parsed.slice(7) : n;
          if (out !== parsed) {
            onChange(out);
            onCommit?.(out);
          }
        }}
      />
      {alpha && a < 100 && <span className="k-color-field__alpha">{a}%</span>}
      <ColorPopover
        open={open}
        anchor={wrap}
        onClose={() => setOpen(false)}
        value={parsed ?? "#000000"}
        onChange={onChange}
        onCommit={onCommit}
        alpha={alpha}
        swatches={swatches}
        onEyedropper={onEyedropper}
      />
    </div>
  );
}
