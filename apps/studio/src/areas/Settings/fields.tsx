/** Settings row + commit-on-blur text field. */
import { useEffect, useState, type ReactNode } from "react";
import { TextInput } from "../../ui";

/** One labelled settings row: label + hint on the left, control on the right. */
export function Row({ label, hint, children, htmlFor }: { label: ReactNode; hint?: ReactNode; children: ReactNode; htmlFor?: string }) {
  return (
    <div className="st-row">
      <div className="st-row__text">
        <label className="st-row__label" htmlFor={htmlFor}>
          {label}
        </label>
        {hint && <div className="st-row__hint">{hint}</div>}
      </div>
      <div className="st-row__control">{children}</div>
    </div>
  );
}

/** Text field that commits on Enter / blur (Escape reverts). `onCommit` gets the trimmed value. */
export function CommitText({
  id,
  value,
  placeholder,
  mono,
  disabled,
  type = "text",
  validate,
  onCommit,
  "aria-label": ariaLabel,
}: {
  id?: string;
  value: string;
  placeholder?: string;
  mono?: boolean;
  disabled?: boolean;
  type?: "text" | "url" | "number";
  validate?: (v: string) => string | null;
  onCommit: (v: string) => void | Promise<unknown>;
  "aria-label"?: string;
}) {
  const [draft, setDraft] = useState(value);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => setDraft(value), [value]);

  const commit = () => {
    const v = draft.trim();
    if (v === value.trim()) return;
    const bad = validate?.(v) ?? null;
    setProblem(bad);
    if (bad) return;
    void onCommit(v);
  };

  return (
    <div className="st-field">
      <TextInput
        id={id}
        size="sm"
        mono={mono}
        type={type}
        value={draft}
        placeholder={placeholder}
        disabled={disabled}
        invalid={!!problem}
        aria-label={ariaLabel}
        spellCheck={false}
        autoComplete="off"
        onChange={(e) => {
          setDraft(e.target.value);
          if (problem) setProblem(null);
        }}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            commit();
          } else if (e.key === "Escape") {
            setDraft(value);
            setProblem(null);
          }
        }}
      />
      {problem && (
        <div className="st-field__error" role="alert">
          {problem}
        </div>
      )}
    </div>
  );
}
