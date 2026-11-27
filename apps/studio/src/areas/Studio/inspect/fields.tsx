/**
 * Inspect building blocks: sections, rows, the key diamond and bound fields
 * (number, colour, select, segmented, toggle, text). Every field previews
 * locally while it is being edited and commits once when the edit ends.
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { cx } from "../../../lib/cx";
import { ColorField, IconButton, NumberField, Segmented, Select, TextArea, TextInput, Toggle, type SegmentedOption, type SelectOption } from "../../../ui";
import { Icon } from "../../../icons";
import { sameValue, type KeyState } from "./anim";
import { asNumber, asString, type Binding } from "./bindings";

/* ------------------------------------------------------------------ layout */

/** A titled, collapsible group of rows. Open state is remembered per title for the session. */
const openSections = new Map<string, boolean>();

export function Section({ title, children, actions, defaultOpen = true }: { title: string; children: ReactNode; actions?: ReactNode; defaultOpen?: boolean }) {
  const [open, setOpen] = useState(() => openSections.get(title) ?? defaultOpen);
  const toggle = () => {
    openSections.set(title, !open);
    setOpen(!open);
  };
  return (
    <section className="insp-sec" data-open={open ? "" : undefined}>
      <div className="insp-sec__head">
        <button type="button" className="insp-sec__title" aria-expanded={open} onClick={toggle}>
          <Icon name={open ? "chevron-down" : "chevron-right"} size={12} />
          {title}
        </button>
        {actions && <div className="insp-sec__actions">{actions}</div>}
      </div>
      {open && <div className="insp-sec__body">{children}</div>}
    </section>
  );
}

/** One labelled row: a label column, then the controls (cells with their key diamonds). */
export function Row({ label, children, wide }: { label?: ReactNode; children: ReactNode; wide?: boolean }) {
  return (
    <div className={cx("insp-row", wide && "insp-row--wide")}>
      <span className="insp-row__label">{label}</span>
      <div className="insp-row__ctl">{children}</div>
    </div>
  );
}

/* ------------------------------------------------------------------ key diamond */

/** Key diamond: filled = key at this frame, outline = animated, faint = static. Click toggles a key. */
export function KeyDiamond({ state, onToggle, label }: { state: KeyState | null; onToggle?: () => void; label: string }) {
  if (state == null || !onToggle) return null;
  const title = state === "key" ? `Remove ${label} key` : `Add ${label} key`;
  return (
    <button type="button" className="insp-key" data-state={state} aria-label={title} aria-pressed={state === "key"} title={title} onClick={onToggle}>
      <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true">
        <path d="M5 0.9 9.1 5 5 9.1 0.9 5Z" />
      </svg>
    </button>
  );
}

/** Key diamond for a binding. */
export function BindingKey({ b, label }: { b: Binding; label: string }) {
  return <KeyDiamond state={b.key} onToggle={b.toggleKey} label={label} />;
}

/* ------------------------------------------------------------------ drafts */

/**
 * Local value while a field is being edited: shown instead of the server value
 * until the server catches up (or the edit is abandoned).
 */
export function useDraft<T>(value: T): [T | undefined, (v: T | undefined) => void] {
  const [draft, setDraft] = useState<{ v: T } | undefined>(undefined);
  const serverKey = JSON.stringify(value ?? null);
  const last = useRef(serverKey);
  useEffect(() => {
    if (last.current !== serverKey) {
      last.current = serverKey;
      setDraft(undefined);
    }
  }, [serverKey]);
  return [draft?.v, (v) => setDraft(v === undefined ? undefined : { v })];
}

/* ------------------------------------------------------------------ number */

export interface NumPropProps {
  b: Binding;
  /** Scrub label inside the field ("X", "°"). */
  label: ReactNode;
  /** Accessible name. */
  name: string;
  unit?: string;
  step?: number;
  precision?: number;
  min?: number;
  max?: number;
  /** Display = value × scale (opacity 0..1 shown as %). */
  scale?: number;
  /** Value shown when the prop is missing. */
  fallback?: number;
  /** Map the committed number back into the prop value (e.g. into a pivot pair). */
  toValue?: (n: number) => unknown;
  /** Read the number out of a compound value. */
  fromValue?: (v: unknown) => number | null;
  disabled?: boolean;
}

/** Number field bound to a prop: scrub, arrows, expressions; one edit per finished change. */
export function NumProp({ b, label, name, unit, step = 1, precision, min, max, scale = 1, fallback = 0, toValue, fromValue, disabled }: NumPropProps) {
  const raw = fromValue ? fromValue(b.value) : asNumber(b.value, Number.NaN);
  const server = raw == null || !Number.isFinite(raw) ? fallback : raw * scale;
  const [draft, setDraft] = useDraft<number>(server);
  const shown = draft ?? server;
  const unknown = raw == null || !Number.isFinite(raw);
  return (
    <NumberField
      size="sm"
      label={label}
      aria-label={name}
      unit={unit}
      step={step}
      precision={precision}
      min={min}
      max={max}
      disabled={disabled}
      mixed={(b.mixed || unknown) && draft === undefined}
      value={shown}
      onChange={(v) => setDraft(v)}
      onCommit={(v) => {
        if (!b.mixed && !unknown && sameValue(v, server)) {
          setDraft(undefined);
          return;
        }
        const n = v / scale;
        void b.commit(toValue ? toValue(n) : n).then((ok) => {
          if (!ok) setDraft(undefined);
        });
      }}
    />
  );
}

/* ------------------------------------------------------------------ colour */

/** Colour field bound to a prop; live preview while picking, one edit on commit. */
export function ColorProp({ b, name, disabled, alpha = true }: { b: Binding; name: string; disabled?: boolean; alpha?: boolean }) {
  const server = b.mixed ? "" : asString(b.value, "");
  const [draft, setDraft] = useDraft<string>(server);
  return (
    <div className="insp-color">
      <ColorField
        size="sm"
        aria-label={name}
        alpha={alpha}
        disabled={disabled}
        value={draft ?? server}
        onChange={(v) => setDraft(v)}
        onCommit={(v) => {
          void b.commit(v).then((ok) => {
            if (!ok) setDraft(undefined);
          });
        }}
      />
      {b.mixed && draft === undefined && <span className="insp-mixed">Mixed</span>}
    </div>
  );
}

/* ------------------------------------------------------------------ choices */

/** Select bound to a string prop. */
export function SelectProp<V extends string>({ b, options, name, disabled }: { b: Binding; options: ReadonlyArray<SelectOption<V>>; name: string; disabled?: boolean }) {
  const v = b.mixed ? null : (String(b.value ?? "") as V);
  return <Select size="sm" aria-label={name} value={options.some((o) => o.value === v) ? v : null} placeholder={b.mixed ? "Mixed" : "–"} options={options} disabled={disabled} onChange={(x) => void b.commit(x)} />;
}

/** Segmented control bound to a string prop. */
export function SegProp<V extends string>({ b, options, name }: { b: Binding; options: ReadonlyArray<SegmentedOption<V>>; name: string }) {
  const v = b.mixed ? ("" as V) : (String(b.value ?? "") as V);
  return <Segmented size="sm" full label={name} value={v} options={options} onChange={(x) => void b.commit(x)} />;
}

/** Toggle bound to a boolean prop. */
export function ToggleProp({ b, name, label }: { b: Binding; name: string; label?: ReactNode }) {
  const v = b.value === true;
  return <Toggle aria-label={name} label={label ?? (b.mixed ? "Mixed" : undefined)} checked={!b.mixed && v} onChange={(x) => void b.commit(x)} />;
}

/* ------------------------------------------------------------------ text */

/** Single-line text bound to a prop; commits on Enter / blur, Escape reverts. */
export function TextProp({ b, name, placeholder, mono, transform }: { b: Binding; name: string; placeholder?: string; mono?: boolean; transform?: (s: string) => unknown }) {
  const server = b.mixed ? "" : asString(b.value, b.value == null ? "" : String(b.value));
  const d = useTextDraft(server);
  return (
    <TextInput
      size="sm"
      aria-label={name}
      mono={mono}
      value={d.text}
      placeholder={b.mixed ? "Mixed" : placeholder}
      onFocus={d.onFocus}
      onChange={(e) => d.change(e.target.value)}
      onBlur={() =>
        d.finish((t) => {
          void b.commit(transform ? transform(t) : t).then((ok) => {
            if (!ok) d.reset();
          });
        })
      }
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          (e.target as HTMLInputElement).blur();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          d.cancel();
          (e.target as HTMLInputElement).blur();
        }
      }}
    />
  );
}

/** Multi-line text bound to a prop; commits on blur or ⌘Enter, Escape reverts. */
export function TextAreaProp({ b, name, placeholder, rows = 2 }: { b: Binding; name: string; placeholder?: string; rows?: number }) {
  const server = b.mixed ? "" : asString(b.value);
  const d = useTextDraft(server);
  return (
    <TextArea
      className="insp-textarea"
      aria-label={name}
      autoResize
      maxRows={10}
      rows={rows}
      value={d.text}
      placeholder={b.mixed ? "Mixed" : placeholder}
      onFocus={d.onFocus}
      onChange={(e) => d.change(e.target.value)}
      onBlur={() =>
        d.finish((t) => {
          void b.commit(t).then((ok) => {
            if (!ok) d.reset();
          });
        })
      }
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          (e.target as HTMLTextAreaElement).blur();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          d.cancel();
          (e.target as HTMLTextAreaElement).blur();
        }
      }}
    />
  );
}

/**
 * Draft state for a text field bound to a server value. The draft lives in a
 * ref as well as state so blur (which can fire synchronously inside a keydown
 * handler, before React re-renders) always sees the latest text. Blur is the
 * single commit point: Enter just blurs, Escape marks the edit cancelled first.
 */
function useTextDraft(server: string) {
  const [text, setText] = useState(server);
  const draft = useRef(server);
  const serverRef = useRef(server);
  const editing = useRef(false);
  const cancelled = useRef(false);
  serverRef.current = server;
  useEffect(() => {
    if (!editing.current) {
      draft.current = server;
      setText(server);
    }
  }, [server]);
  const set = (t: string) => {
    draft.current = t;
    setText(t);
  };
  return {
    text,
    onFocus: () => {
      editing.current = true;
      cancelled.current = false;
    },
    change: set,
    /** Restore the server value (after a failed commit). */
    reset: () => set(serverRef.current),
    /** Revert the draft; the following blur commits nothing. */
    cancel: () => {
      cancelled.current = true;
      set(serverRef.current);
    },
    /** End the edit: commit the draft once if it changed and was not cancelled. */
    finish: (commit: (t: string) => void) => {
      editing.current = false;
      if (cancelled.current) {
        cancelled.current = false;
        return;
      }
      const t = draft.current;
      if (t !== serverRef.current) commit(t);
    },
  };
}

/** Small icon action in a section header. */
export function SectionAction({ icon, label, onClick, active }: { icon: Parameters<typeof IconButton>[0]["icon"]; label: string; onClick: () => void; active?: boolean }) {
  return <IconButton size="sm" icon={icon} label={label} active={active} onClick={onClick} iconSize={14} />;
}
