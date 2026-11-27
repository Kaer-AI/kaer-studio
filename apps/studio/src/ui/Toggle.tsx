import type { ReactNode } from "react";
import { cx } from "../lib/cx";

/** Props for {@link Toggle}. */
export interface ToggleProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** Visible label to the right; when absent pass `aria-label`. */
  label?: ReactNode;
  "aria-label"?: string;
  disabled?: boolean;
  id?: string;
  className?: string;
}

/** On/off switch (role="switch"). Accent when on. */
export function Toggle({ checked, onChange, label, disabled, id, className, ...aria }: ToggleProps) {
  return (
    <button
      type="button"
      role="switch"
      id={id}
      aria-checked={checked}
      aria-label={aria["aria-label"]}
      disabled={disabled}
      className={cx("k-toggle", className)}
      onClick={() => onChange(!checked)}
    >
      <span className="k-toggle__track">
        <span className="k-toggle__knob" />
      </span>
      {label && <span>{label}</span>}
    </button>
  );
}
