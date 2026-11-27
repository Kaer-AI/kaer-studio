import type { ComponentPropsWithRef, ReactNode } from "react";
import { Icon, type IconName } from "../icons";
import { cx } from "../lib/cx";
import type { PlacementString } from "../lib/position";
import { GridLoader } from "./GridLoader";
import { Kbd } from "./Kbd";
import { Tooltip } from "./Tooltip";

/** Button styles: `primary` ink pill, `accent` for the one key action, `secondary`, `ghost`, `danger`. */
export type ButtonVariant = "primary" | "accent" | "secondary" | "ghost" | "danger";

/** Props for {@link Button}. */
export interface ButtonProps extends Omit<ComponentPropsWithRef<"button">, "children"> {
  variant?: ButtonVariant;
  /** sm = 24 px, md = 28 px. Default md. */
  size?: "sm" | "md";
  /** Leading icon. */
  icon?: IconName;
  /** Trailing icon (e.g. chevron-down for menus). */
  iconRight?: IconName;
  /** Shortcut hint shown inside the button. */
  kbd?: string;
  /** Shows the grid loader and disables the button. */
  loading?: boolean;
  children?: ReactNode;
}

/** Text button. */
export function Button({ variant = "secondary", size = "md", icon, iconRight, kbd, loading, disabled, className, children, type = "button", ...rest }: ButtonProps) {
  const iconSize = size === "sm" ? 14 : 16;
  return (
    <button
      type={type}
      className={cx("k-btn", className)}
      data-variant={variant}
      data-size={size}
      data-icon-only={!children && (icon || iconRight) ? "" : undefined}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      {...rest}
    >
      {loading ? <GridLoader size={10} color="currentColor" /> : icon ? <Icon name={icon} size={iconSize} /> : null}
      {children}
      {kbd && <Kbd combo={kbd} plain className="k-btn-kbd" />}
      {iconRight && <Icon name={iconRight} size={iconSize} />}
    </button>
  );
}

/** Props for {@link IconButton}. */
export interface IconButtonProps extends Omit<ComponentPropsWithRef<"button">, "children"> {
  icon: IconName;
  /** Accessible name and tooltip text. */
  label: string;
  /** Shortcut shown in the tooltip. */
  shortcut?: string;
  /** sm = 24, md = 28 (default), lg = 32. */
  size?: "sm" | "md" | "lg";
  /** Toggle state (sets aria-pressed). */
  active?: boolean;
  /** Pressed colour: neutral (default) or accent. */
  tone?: "neutral" | "accent";
  /** Icon size in px. Default 16 (18 for lg). */
  iconSize?: number;
  tooltipPlacement?: PlacementString;
  /** Hide the tooltip (label still used for accessibility). */
  noTooltip?: boolean;
}

/** Square icon-only button with a tooltip. */
export function IconButton({ icon, label, shortcut, size = "md", active, tone, iconSize, tooltipPlacement, noTooltip, className, type = "button", ...rest }: IconButtonProps) {
  const btn = (
    <button
      type={type}
      className={cx("k-icon-btn", className)}
      data-size={size}
      data-tone={tone}
      aria-label={label}
      aria-pressed={active === undefined ? undefined : active}
      {...rest}
    >
      <Icon name={icon} size={iconSize ?? (size === "lg" ? 18 : 16)} />
    </button>
  );
  if (noTooltip) return btn;
  return (
    <Tooltip label={label} shortcut={shortcut} placement={tooltipPlacement}>
      {btn}
    </Tooltip>
  );
}
