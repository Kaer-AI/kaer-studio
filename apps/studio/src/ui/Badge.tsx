import type { CSSProperties, ReactNode } from "react";
import { cx } from "../lib/cx";

/** State tones shared by Badge and Dot. */
export type Tone = "neutral" | "accent" | "ok" | "warn" | "danger";

/** Props for {@link Badge}. */
export interface BadgeProps {
  tone?: Tone;
  /** Outline instead of filled. */
  outline?: boolean;
  /** Mono tabular text (counts, versions). */
  mono?: boolean;
  children: ReactNode;
  title?: string;
  className?: string;
}

/** Small 18 px label (status, counts). */
export function Badge({ tone = "neutral", outline, mono, children, title, className }: BadgeProps) {
  return (
    <span className={cx("k-badge", className)} data-tone={tone} data-variant={outline ? "outline" : undefined} data-mono={mono ? "" : undefined} title={title}>
      {children}
    </span>
  );
}

/** Props for {@link Dot}. */
export interface DotProps {
  /** State tone, or "idle" (hollow ring). */
  tone?: Tone | "idle";
  /** Any CSS colour (agent colours); overrides tone. */
  color?: string;
  /** Diameter px. Default 6. */
  size?: number;
  /** Accessible label; decorative when omitted. */
  label?: string;
  className?: string;
}

/** State dot. Never pulses: live work uses GridLoader. */
export function Dot({ tone = "neutral", color, size = 6, label, className }: DotProps) {
  const style = { "--dot": `${size}px`, ...(color ? { "--dot-c": color } : {}) } as CSSProperties;
  return <span className={cx("k-dot", className)} data-tone={tone} style={style} role={label ? "img" : undefined} aria-label={label} aria-hidden={label ? undefined : true} />;
}
