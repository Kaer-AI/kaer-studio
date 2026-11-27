import type { ComponentPropsWithRef, CSSProperties, ReactNode } from "react";
import { cx } from "../lib/cx";

/** Props for {@link ListRow}. */
export interface ListRowProps extends Omit<ComponentPropsWithRef<"div">, "children"> {
  /** Leading slot (icon, eye/lock toggles, swatch). */
  leading?: ReactNode;
  /** Main label (truncates). */
  children: ReactNode;
  /** Muted text after the label. */
  description?: ReactNode;
  /** Trailing slot (counts, agent dot, actions). */
  trailing?: ReactNode;
  /** Show the trailing slot only on hover / focus. */
  trailingOnHover?: boolean;
  /** Selected (accent-soft background, aria-selected). */
  selected?: boolean;
  /** Current / active without selection (grey). */
  active?: boolean;
  /** Dimmed text (hidden layers). */
  muted?: boolean;
  /** Tree depth (12 px per level). */
  indent?: number;
  /** sm = 26 px, md = 28 px. */
  size?: "sm" | "md";
  /** Hover feedback + pointer handlers. Default true when onClick is set. */
  interactive?: boolean;
}

/**
 * The 26–28 px row used by layer trees, lists and pickers. It is a `div` so it
 * can hold buttons in its slots; give it a role (option, treeitem, row) and
 * tabIndex where it is focusable.
 */
export function ListRow({ leading, children, description, trailing, trailingOnHover, selected, active, muted, indent, size = "md", interactive, className, style, ...rest }: ListRowProps) {
  const hover = interactive ?? !!rest.onClick;
  return (
    <div
      className={cx("k-row", className)}
      data-size={size}
      data-selected={selected ? "" : undefined}
      aria-selected={rest.role && ["option", "treeitem", "row", "gridcell", "tab"].includes(rest.role) ? !!selected : undefined}
      data-active={active ? "" : undefined}
      data-muted={muted ? "" : undefined}
      data-interactive={hover ? "" : undefined}
      style={indent ? ({ "--indent": indent, ...style } as CSSProperties) : style}
      {...rest}
    >
      {leading != null && <span className="k-row__lead">{leading}</span>}
      <span className="k-row__main">
        <span className="k-row__label">{children}</span>
        {description != null && <span className="k-row__desc">{description}</span>}
      </span>
      {trailing != null && (
        <span className="k-row__trail" data-hover={trailingOnHover ? "" : undefined}>
          {trailing}
        </span>
      )}
    </div>
  );
}
