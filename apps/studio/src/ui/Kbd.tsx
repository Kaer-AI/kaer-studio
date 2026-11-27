import type { ReactNode } from "react";
import { comboKeys, formatCombo } from "../lib/hotkeys";
import { cx } from "../lib/cx";

/** Props for {@link Kbd}. */
export interface KbdProps {
  /** A hotkey combo ("mod+k"); rendered per platform (⌘K / Ctrl+K). */
  combo?: string;
  /** Literal content when not using `combo`. */
  children?: ReactNode;
  /** No key caps, just text (menus, tooltips on dark). */
  plain?: boolean;
  className?: string;
}

/** Keyboard shortcut display. */
export function Kbd({ combo, children, plain, className }: KbdProps) {
  const keys = combo ? comboKeys(combo) : null;
  return (
    <span className={cx("k-kbd", className)} data-plain={plain ? "" : undefined} aria-label={combo ? formatCombo(combo) : undefined}>
      {keys ? keys.map((k, i) => <kbd key={i}>{k}</kbd>) : <kbd>{children}</kbd>}
    </span>
  );
}
