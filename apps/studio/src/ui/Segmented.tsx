import { useRef, type KeyboardEvent, type ReactNode } from "react";
import { Icon, type IconName } from "../icons";
import { cx } from "../lib/cx";
import { Tooltip } from "./Tooltip";

/** One segment. */
export interface SegmentedOption<V extends string = string> {
  value: V;
  label?: ReactNode;
  icon?: IconName;
  /** Tooltip / accessible name (required for icon-only segments). */
  title?: string;
  disabled?: boolean;
}

/** Props for {@link Segmented}. */
export interface SegmentedProps<V extends string = string> {
  value: V;
  onChange: (value: V) => void;
  options: ReadonlyArray<SegmentedOption<V>>;
  size?: "sm" | "md";
  /** Stretch to the container width. */
  full?: boolean;
  /** Accessible name of the group. */
  label?: string;
  className?: string;
}

/** Segmented control (radio group). ← → move the selection. */
export function Segmented<V extends string>({ value, onChange, options, size = "md", full, label, className }: SegmentedProps<V>) {
  const root = useRef<HTMLDivElement | null>(null);
  const onKeyDown = (e: KeyboardEvent) => {
    const enabled = options.filter((o) => !o.disabled);
    const i = enabled.findIndex((o) => o.value === value);
    let next: SegmentedOption<V> | undefined;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") next = enabled[(i + 1) % enabled.length];
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") next = enabled[(i - 1 + enabled.length) % enabled.length];
    if (!next) return;
    e.preventDefault();
    onChange(next.value);
    const idx = options.indexOf(next);
    root.current?.querySelectorAll<HTMLElement>(".k-seg__item")[idx]?.focus();
  };
  return (
    <div ref={root} role="radiogroup" aria-label={label} className={cx("k-seg", className)} data-size={size} data-full={full ? "" : undefined} onKeyDown={onKeyDown}>
      {options.map((o) => {
        const btn = (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={o.value === value}
            aria-label={!o.label ? o.title : undefined}
            tabIndex={o.value === value ? 0 : -1}
            disabled={o.disabled}
            className="k-seg__item"
            onClick={() => onChange(o.value)}
          >
            {o.icon && <Icon name={o.icon} size={size === "sm" ? 14 : 16} />}
            {o.label}
          </button>
        );
        return o.title && !o.label ? (
          <Tooltip key={o.value} label={o.title}>
            {btn}
          </Tooltip>
        ) : (
          btn
        );
      })}
    </div>
  );
}
