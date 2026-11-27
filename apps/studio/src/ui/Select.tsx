import { useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Icon, type IconName } from "../icons";
import { cx } from "../lib/cx";
import type { PlacementString } from "../lib/position";
import { useField } from "./Field";
import { MenuItem, MenuSection, MenuSurface, type MenuInitialFocus } from "./Menu";

/** One option. */
export interface SelectOption<V extends string = string> {
  value: V;
  label: ReactNode;
  icon?: IconName;
  /** Right-aligned secondary text. */
  hint?: ReactNode;
  /** Section heading this option belongs to (consecutive options share one). */
  group?: string;
  disabled?: boolean;
  /** Typeahead text when `label` is not a string. */
  textValue?: string;
}

/** Props for {@link Select}. */
export interface SelectProps<V extends string = string> {
  value: V | null;
  onChange: (value: V) => void;
  options: ReadonlyArray<SelectOption<V>>;
  placeholder?: string;
  size?: "sm" | "md";
  /** Outlined (default) or ghost (toolbar). */
  variant?: "outline" | "ghost";
  disabled?: boolean;
  placement?: PlacementString;
  "aria-label"?: string;
  id?: string;
  className?: string;
}

/** Compact select built on Menu: joined list, check on the current value, typeahead. */
export function Select<V extends string>({ value, onChange, options, placeholder = "Select…", size = "md", variant = "outline", disabled, placement, id, className, ...aria }: SelectProps<V>) {
  const f = useField();
  const [open, setOpen] = useState(false);
  const [focus, setFocus] = useState<MenuInitialFocus>("selected");
  const anchor = useRef<HTMLButtonElement | null>(null);
  const listId = useId();
  const current = options.find((o) => o.value === value) ?? null;

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setFocus("selected");
      setOpen(true);
    }
  };

  // Group consecutive options by `group`.
  const groups: Array<{ label?: string; items: Array<SelectOption<V>> }> = [];
  for (const o of options) {
    const last = groups[groups.length - 1];
    if (last && last.label === o.group) last.items.push(o);
    else groups.push({ label: o.group, items: [o] });
  }

  return (
    <>
      <button
        ref={anchor}
        type="button"
        id={id ?? f?.id}
        role="combobox"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-label={aria["aria-label"]}
        aria-describedby={f?.describedBy}
        disabled={disabled}
        className={cx("k-select", className)}
        data-size={size}
        data-variant={variant}
        onClick={() => {
          setFocus("selected");
          setOpen(!open);
        }}
        onKeyDown={onKeyDown}
      >
        {current?.icon && <Icon name={current.icon} size={size === "sm" ? 14 : 16} />}
        <span className="k-select__value" data-placeholder={current ? undefined : ""}>
          {current ? current.label : placeholder}
        </span>
        <Icon name="chevron-down" size={14} />
      </button>
      <MenuSurface open={open} anchor={anchor} onClose={() => setOpen(false)} placement={placement} id={listId} initialFocus={focus} returnFocus={anchor.current} label={aria["aria-label"]}>
        {groups.map((g, gi) => {
          const rows = g.items.map((o) => (
            <MenuItem
              key={o.value}
              icon={o.icon}
              hint={o.hint}
              disabled={o.disabled}
              checked={o.value === value}
              textValue={o.textValue}
              onSelect={() => {
                if (o.value !== value) onChange(o.value);
              }}
            >
              {o.label}
            </MenuItem>
          ));
          return g.label ? (
            <MenuSection key={`${g.label}-${gi}`} label={g.label}>
              {rows}
            </MenuSection>
          ) : (
            <div key={`g-${gi}`}>{rows}</div>
          );
        })}
      </MenuSurface>
    </>
  );
}
