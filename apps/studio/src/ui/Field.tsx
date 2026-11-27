import { createContext, useContext, useId, useLayoutEffect, useRef, type ComponentPropsWithRef, type ReactNode } from "react";
import { Icon, type IconName } from "../icons";
import { cx } from "../lib/cx";
import { mergeRefs } from "./floating";

interface FieldCtx {
  id: string;
  describedBy?: string;
  invalid: boolean;
}

const FieldContext = createContext<FieldCtx | null>(null);

/** Inside a Field: the control id and ARIA wiring. */
export function useField(): FieldCtx | null {
  return useContext(FieldContext);
}

/** Props for {@link Field}. */
export interface FieldProps {
  label?: ReactNode;
  /** Muted help text under the control. */
  hint?: ReactNode;
  /** Error text (replaces the hint, marks the control invalid). */
  error?: ReactNode;
  /** Label to the left (fixed width via --field-label-w) instead of above. */
  inline?: boolean;
  /** Explicit control id; generated otherwise. */
  id?: string;
  children: ReactNode;
  className?: string;
}

/** Label + control + hint/error. Controls inside pick up the id automatically. */
export function Field({ label, hint, error, inline, id, children, className }: FieldProps) {
  const auto = useId();
  const ctrl = id ?? auto;
  const msgId = `${ctrl}-msg`;
  const msg = error || hint;
  return (
    <FieldContext.Provider value={{ id: ctrl, describedBy: msg ? msgId : undefined, invalid: !!error }}>
      <div className={cx("k-field", className)} data-inline={inline ? "" : undefined}>
        {label && (
          <label className="k-field__label" htmlFor={ctrl}>
            {label}
          </label>
        )}
        {children}
        {msg && (
          <div id={msgId} className={error ? "k-field__error" : "k-field__hint"} role={error ? "alert" : undefined}>
            {msg}
          </div>
        )}
      </div>
    </FieldContext.Provider>
  );
}

/** Props for {@link TextInput}. */
export interface TextInputProps extends Omit<ComponentPropsWithRef<"input">, "size"> {
  size?: "sm" | "md";
  /** Leading icon. */
  icon?: IconName;
  /** Trailing content (unit, button). */
  trailing?: ReactNode;
  /** Monospace, tabular numbers. */
  mono?: boolean;
  /** Filled grey instead of outlined. */
  variant?: "outline" | "sunken";
  invalid?: boolean;
  /** Class on the wrapper. */
  className?: string;
}

/** Single-line text input (28 px). */
export function TextInput({ size = "md", icon, trailing, mono, variant = "outline", invalid, className, id, disabled, ...rest }: TextInputProps) {
  const f = useField();
  const bad = invalid ?? f?.invalid;
  return (
    <div className={cx("k-input", className)} data-size={size} data-variant={variant} data-mono={mono ? "" : undefined} data-invalid={bad ? "" : undefined} data-disabled={disabled ? "" : undefined}>
      {icon && <Icon name={icon} size={size === "sm" ? 14 : 16} />}
      <input
        id={id ?? f?.id}
        aria-invalid={bad || undefined}
        aria-describedby={f?.describedBy}
        disabled={disabled}
        spellCheck={mono ? false : undefined}
        autoComplete="off"
        {...rest}
      />
      {trailing}
    </div>
  );
}

/** Props for {@link TextArea}. */
export interface TextAreaProps extends ComponentPropsWithRef<"textarea"> {
  /** Grow with content up to `maxRows`. */
  autoResize?: boolean;
  maxRows?: number;
  invalid?: boolean;
  variant?: "outline" | "sunken";
  className?: string;
}

/** Multi-line text input. */
export function TextArea({ autoResize, maxRows = 12, invalid, variant = "outline", className, id, ref, value, disabled, ...rest }: TextAreaProps) {
  const f = useField();
  const bad = invalid ?? f?.invalid;
  const el = useRef<HTMLTextAreaElement | null>(null);
  useLayoutEffect(() => {
    const t = el.current;
    if (!autoResize || !t) return;
    t.style.height = "auto";
    const line = parseFloat(getComputedStyle(t).lineHeight) || 20;
    t.style.height = `${Math.min(t.scrollHeight, line * maxRows)}px`;
  }, [autoResize, maxRows, value]);
  return (
    <div className={cx("k-input k-input--area", className)} data-variant={variant} data-invalid={bad ? "" : undefined} data-disabled={disabled ? "" : undefined}>
      <textarea
        ref={mergeRefs(ref, el)}
        id={id ?? f?.id}
        aria-invalid={bad || undefined}
        aria-describedby={f?.describedBy}
        value={value}
        disabled={disabled}
        rows={autoResize ? 1 : rest.rows}
        {...rest}
      />
    </div>
  );
}
