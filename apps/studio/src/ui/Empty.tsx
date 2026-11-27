import type { ReactNode } from "react";
import { Icon, type IconName } from "../icons";
import { cx } from "../lib/cx";
import { Button, type ButtonVariant } from "./Button";

/** Props for {@link Empty}. */
export interface EmptyProps {
  /** One Instrument Serif line. */
  title: ReactNode;
  /** One or two plain sentences under it. */
  description?: ReactNode;
  /** Small glyph above the title. */
  icon?: IconName;
  /** The one action. */
  action?: { label: string; onClick: () => void; icon?: IconName; variant?: ButtonVariant; kbd?: string };
  /** Custom content instead of / after the action. */
  children?: ReactNode;
  /** Fill the parent and centre. */
  fill?: boolean;
  size?: "sm" | "md";
  className?: string;
}

/** Empty state: serif line, halftone texture, one action. */
export function Empty({ title, description, icon, action, children, fill = true, size = "md", className }: EmptyProps) {
  return (
    <div className={cx("k-empty", className)} data-fill={fill ? "" : undefined} data-size={size}>
      {icon && (
        <div className="k-empty__icon" aria-hidden="true">
          <Icon name={icon} size={18} />
        </div>
      )}
      <h2 className="k-empty__title">{title}</h2>
      {description && <p className="k-empty__body">{description}</p>}
      {action && (
        <div className="k-empty__action">
          <Button variant={action.variant ?? "primary"} icon={action.icon} kbd={action.kbd} onClick={action.onClick}>
            {action.label}
          </Button>
        </div>
      )}
      {children}
    </div>
  );
}
