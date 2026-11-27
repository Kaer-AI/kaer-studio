import { useRef, type KeyboardEvent, type ReactNode } from "react";
import { cx } from "../lib/cx";

/** One tab. */
export interface TabItem<V extends string = string> {
  value: V;
  label: ReactNode;
  /** Small mono count after the label. */
  count?: number;
  disabled?: boolean;
}

/** Props for {@link Tabs}. */
export interface TabsProps<V extends string = string> {
  /** Prefix for tab/panel ids (pair with {@link tabPanelProps}). */
  id: string;
  value: V;
  onChange: (value: V) => void;
  items: ReadonlyArray<TabItem<V>>;
  size?: "sm" | "md";
  /** Accessible name of the tab list. */
  label?: string;
  className?: string;
  /** Extra content at the end of the bar (actions). */
  end?: ReactNode;
}

const tabId = (id: string, v: string) => `${id}-tab-${v}`;
const panelId = (id: string, v: string) => `${id}-panel-${v}`;

/** Props to spread on the panel for a tab: `<div {...tabPanelProps("inspect", "layers")}>`. */
export function tabPanelProps(id: string, value: string) {
  return { role: "tabpanel" as const, id: panelId(id, value), "aria-labelledby": tabId(id, value), tabIndex: 0 };
}

/** Text tabs with a 2 px underline. ← → Home End move between tabs. */
export function Tabs<V extends string>({ id, value, onChange, items, size = "md", label, className, end }: TabsProps<V>) {
  const list = useRef<HTMLDivElement | null>(null);
  const onKeyDown = (e: KeyboardEvent) => {
    const enabled = items.filter((t) => !t.disabled);
    const i = enabled.findIndex((t) => t.value === value);
    let next: TabItem<V> | undefined;
    if (e.key === "ArrowRight") next = enabled[(i + 1) % enabled.length];
    else if (e.key === "ArrowLeft") next = enabled[(i - 1 + enabled.length) % enabled.length];
    else if (e.key === "Home") next = enabled[0];
    else if (e.key === "End") next = enabled[enabled.length - 1];
    if (!next) return;
    e.preventDefault();
    onChange(next.value);
    list.current?.querySelector<HTMLElement>(`#${CSS.escape(tabId(id, next.value))}`)?.focus();
  };
  return (
    <div ref={list} role="tablist" aria-label={label} className={cx("k-tabs", className)} data-size={size} onKeyDown={onKeyDown}>
      {items.map((t) => (
        <button
          key={t.value}
          type="button"
          role="tab"
          id={tabId(id, t.value)}
          aria-controls={panelId(id, t.value)}
          aria-selected={t.value === value}
          tabIndex={t.value === value ? 0 : -1}
          disabled={t.disabled}
          className="k-tab"
          onClick={() => onChange(t.value)}
        >
          {t.label}
          {t.count != null && <span className="k-tab__count">{t.count}</span>}
        </button>
      ))}
      {end && <div style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: 4 }}>{end}</div>}
    </div>
  );
}
