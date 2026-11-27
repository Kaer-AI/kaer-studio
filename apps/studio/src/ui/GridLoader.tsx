import type { CSSProperties } from "react";
import { cx } from "../lib/cx";

/** Props for {@link GridLoader}. */
export interface GridLoaderProps {
  /** Overall size in px. Default 12. */
  size?: number;
  /** Colour (CSS). Default the accent. */
  color?: string;
  /** Accessible label. Default "Working". */
  label?: string;
  className?: string;
}

/**
 * The only loading indicator: a 3×3 grid of squares lighting up in a
 * diagonal wave. Static under prefers-reduced-motion.
 */
export function GridLoader({ size = 12, color, label = "Working", className }: GridLoaderProps) {
  const gap = size >= 16 ? 2 : 1;
  const style = { "--gl-size": `${size}px`, "--gl-gap": `${gap}px`, color } as CSSProperties;
  return (
    <span className={cx("k-grid-loader", className)} style={style} role="status" aria-label={label}>
      {Array.from({ length: 9 }, (_, i) => (
        <i key={i} style={{ "--d": (i % 3) + Math.floor(i / 3) } as CSSProperties} />
      ))}
    </span>
  );
}
