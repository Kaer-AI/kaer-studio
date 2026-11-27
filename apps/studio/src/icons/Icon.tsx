import type { SVGProps } from "react";
import { GLYPHS, type IconName } from "./glyphs";

/** Props for {@link Icon}. */
export interface IconProps extends Omit<SVGProps<SVGSVGElement>, "name" | "ref"> {
  /** Glyph to draw. */
  name: IconName;
  /** Rendered size in px (square). Default 16. The stroke stays 1.5 px at any size. */
  size?: number;
  /** Accessible label. Without it the icon is decorative (aria-hidden). */
  label?: string;
}

/**
 * One icon from the Kaer set: 16 px grid, 1.5 px stroke, round caps/joins,
 * `currentColor`. Colour it with CSS `color`.
 */
export function Icon({ name, size = 16, label, style, ...rest }: IconProps) {
  const stroke = (1.5 * 16) / size;
  return (
    <svg
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={stroke}
      strokeLinecap="round"
      strokeLinejoin="round"
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      focusable="false"
      data-icon={name}
      style={style}
      {...rest}
    >
      {GLYPHS[name]}
    </svg>
  );
}

/** Props for {@link KaerMark}. */
export interface KaerMarkProps {
  /** Rendered size in px. Default 24. */
  size?: number;
  /** Accessible label; decorative when omitted. */
  label?: string;
}

/** The full-colour Kaer brand mark (ink tile, white K, teal dot). Same art as public/kaer.svg. */
export function KaerMark({ size = 24, label }: KaerMarkProps) {
  return (
    <svg
      viewBox="0 0 64 64"
      width={size}
      height={size}
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      className="k-mark"
    >
      <rect width="64" height="64" rx="14" fill="var(--k-mark-tile, #141414)" />
      <path
        d="M20 16v32M20 33l17-17M27 27l17 21"
        stroke="var(--k-mark-ink, #fff)"
        strokeWidth="5.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        fill="none"
      />
      <circle cx="46" cy="18" r="4" fill="#2dd4bf" />
    </svg>
  );
}
