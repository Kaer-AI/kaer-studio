import {
  cloneElement,
  createContext,
  isValidElement,
  useCallback,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactElement,
  type ReactNode,
  type SyntheticEvent,
} from "react";
import { Icon, type IconName } from "../icons";
import { cx } from "../lib/cx";
import type { PlacementString } from "../lib/position";
import { Kbd } from "./Kbd";
import { mergeRefs, Portal, useDismiss, useFloating, type Anchor, type VirtualAnchor } from "./floating";

/* ------------------------------------------------------------ context */

interface MenuCtx {
  /** Close the menu (focus returns to the trigger). */
  close: () => void;
}

const MenuContext = createContext<MenuCtx | null>(null);

/** Inside a Menu: `close()` it from custom content. */
export function useMenu(): MenuCtx {
  return useContext(MenuContext) ?? { close: () => undefined };
}

/* ------------------------------------------------------------ surface */

/** Which item gets focus when the surface opens. */
export type MenuInitialFocus = "first" | "last" | "selected" | "menu";

/** Props for {@link MenuSurface}. */
export interface MenuSurfaceProps {
  open: boolean;
  anchor: Anchor;
  onClose: (reason: "select" | "escape" | "outside" | "tab") => void;
  children: ReactNode;
  placement?: PlacementString;
  /** Join to the trigger (default true for element anchors). */
  joined?: boolean;
  /** Accessible name of the menu. */
  label?: string;
  id?: string;
  initialFocus?: MenuInitialFocus;
  /** Element that gets focus back on select/escape. */
  returnFocus?: HTMLElement | null;
  className?: string;
  style?: CSSProperties;
}

const ITEM_SELECTOR = '[role^="menuitem"]:not([disabled]):not([aria-disabled="true"])';

function items(root: HTMLElement | null): HTMLElement[] {
  return root ? Array.from(root.querySelectorAll<HTMLElement>(ITEM_SELECTOR)) : [];
}

/**
 * The menu list itself, positioned against an anchor. `Menu`, `Select` and
 * `ContextMenu` are built on it; use it directly for custom triggers.
 * Keyboard: ↑ ↓ Home End, typeahead, Enter/Space, Escape, Tab.
 */
export function MenuSurface({
  open,
  anchor,
  onClose,
  children,
  placement = "bottom-start",
  joined = true,
  label,
  id,
  initialFocus = "first",
  returnFocus,
  className,
  style,
}: MenuSurfaceProps) {
  const fl = useFloating(open, anchor, { placement, joined, offset: 4 });
  const root = useRef<HTMLDivElement | null>(null);
  const typed = useRef({ text: "", at: 0 });

  const finish = useCallback(
    (reason: "select" | "escape" | "outside" | "tab") => {
      onClose(reason);
      if (reason !== "outside" && returnFocus) returnFocus.focus({ preventScroll: true });
    },
    [onClose, returnFocus],
  );

  useDismiss(open, [() => root.current, () => (anchor && "current" in anchor ? anchor.current : null)], (r) => finish(r));

  // Initial focus once positioned.
  const positioned = fl.style.visibility !== "hidden";
  useEffect(() => {
    if (!open || !positioned) return;
    const el = root.current;
    if (!el) return;
    const list = items(el);
    let target: HTMLElement | undefined;
    if (initialFocus === "first") target = list[0];
    else if (initialFocus === "last") target = list[list.length - 1];
    else if (initialFocus === "selected") target = list.find((i) => i.getAttribute("aria-checked") === "true") ?? list[0];
    (target ?? el).focus({ preventScroll: false });
    // Runs on open only: focus must not jump while the person navigates.
  }, [open, positioned]);

  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") return; // handled by the dismiss layer
    const list = items(root.current);
    const i = list.indexOf(document.activeElement as HTMLElement);
    const focusAt = (n: number) => list[(n + list.length) % list.length]?.focus();
    e.stopPropagation();
    switch (e.key) {
      case "ArrowDown":
        e.preventDefault();
        focusAt(i + 1);
        return;
      case "ArrowUp":
        e.preventDefault();
        focusAt(i < 0 ? -1 : i - 1);
        return;
      case "Home":
      case "PageUp":
        e.preventDefault();
        focusAt(0);
        return;
      case "End":
      case "PageDown":
        e.preventDefault();
        focusAt(-1);
        return;
      case "Tab":
        e.preventDefault();
        finish("tab");
        return;
      default:
        break;
    }
    if (e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey) {
      const now = Date.now();
      typed.current = { text: now - typed.current.at > 500 ? e.key : typed.current.text + e.key, at: now };
      const q = typed.current.text.toLowerCase();
      const ordered = [...list.slice(i + 1), ...list.slice(0, i + 1)];
      const pick = (q.length > 1 ? [list[i], ...ordered] : ordered).find((el) => el && (el.dataset.label ?? el.textContent ?? "").trim().toLowerCase().startsWith(q));
      pick?.focus();
    }
  };

  if (!open) return null;
  return (
    <Portal>
      <MenuContext.Provider value={{ close: () => finish("select") }}>
        <div
          ref={mergeRefs(root, fl.ref)}
          id={id}
          role="menu"
          aria-label={label}
          tabIndex={-1}
          className={cx("k-floating k-menu", className)}
          style={{ ...fl.style, ...style }}
          {...fl.attrs}
          onKeyDown={onKeyDown}
          onPointerLeave={() => {
            if (root.current && root.current.contains(document.activeElement)) root.current.focus({ preventScroll: true });
          }}
        >
          {children}
        </div>
      </MenuContext.Provider>
    </Portal>
  );
}

/* ------------------------------------------------------------ Menu (trigger + surface) */

/** Props for {@link Menu}. */
export interface MenuProps {
  /** The trigger element (Button, IconButton…); gets ref, click and ARIA props. */
  trigger: ReactElement;
  /** MenuItem / MenuSection / MenuSeparator. */
  children: ReactNode;
  placement?: PlacementString;
  /** Join the surface to the trigger. Default true. */
  joined?: boolean;
  /** Controlled open state. */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Accessible name of the menu. */
  label?: string;
  className?: string;
  style?: CSSProperties;
  /** Initial focus when opened by pointer. Default "menu" (no highlight). */
  pointerFocus?: MenuInitialFocus;
}

type TriggerProps = {
  ref?: unknown;
  onClick?: (e: ReactMouseEvent) => void;
  onKeyDown?: (e: ReactKeyboardEvent) => void;
  "aria-haspopup"?: string;
  "aria-expanded"?: boolean;
  "aria-controls"?: string;
};

/** A dropdown menu joined to its trigger. */
export function Menu({ trigger, children, placement, joined = true, open: openProp, onOpenChange, label, className, style, pointerFocus = "menu" }: MenuProps) {
  const [openState, setOpenState] = useState(false);
  const open = openProp ?? openState;
  const [focusMode, setFocusMode] = useState<MenuInitialFocus>("first");
  const anchor = useRef<HTMLElement | null>(null);
  const id = useId();
  const setOpen = (v: boolean) => {
    if (openProp === undefined) setOpenState(v);
    onOpenChange?.(v);
  };

  if (!isValidElement(trigger)) return null;
  const p = trigger.props as TriggerProps;
  const el = cloneElement(trigger as ReactElement<TriggerProps>, {
    ref: mergeRefs(p.ref as never, anchor),
    "aria-haspopup": "menu",
    "aria-expanded": open,
    "aria-controls": open ? id : undefined,
    onClick: (e: ReactMouseEvent) => {
      p.onClick?.(e);
      if (e.defaultPrevented) return;
      setFocusMode(e.detail === 0 ? "first" : pointerFocus);
      setOpen(!open);
    },
    onKeyDown: (e: ReactKeyboardEvent) => {
      p.onKeyDown?.(e);
      if (e.defaultPrevented) return;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        setFocusMode(e.key === "ArrowUp" ? "last" : "first");
        setOpen(true);
      }
    },
  });

  return (
    <>
      {el}
      <MenuSurface
        open={open}
        anchor={anchor}
        onClose={() => setOpen(false)}
        placement={placement}
        joined={joined}
        label={label}
        id={id}
        initialFocus={focusMode}
        returnFocus={anchor.current}
        className={className}
        style={style}
      >
        {children}
      </MenuSurface>
    </>
  );
}

/* ------------------------------------------------------------ items */

/** Props for {@link MenuItem}. */
export interface MenuItemProps {
  children: ReactNode;
  icon?: IconName;
  /** Shortcut combo shown on the right. */
  shortcut?: string;
  /** Short secondary text on the right (counts, sizes). */
  hint?: ReactNode;
  onSelect?: () => void;
  disabled?: boolean;
  danger?: boolean;
  /** Check state: renders a check column and role menuitemradio/checkbox. */
  checked?: boolean;
  /** "radio" (default when `checked` is set) or "checkbox". */
  kind?: "radio" | "checkbox";
  /** Keep the menu open after selecting (checkbox lists). */
  keepOpen?: boolean;
  /** Typeahead text when children is not plain text. */
  textValue?: string;
}

/** One 28 px menu row. */
export function MenuItem({ children, icon, shortcut, hint, onSelect, disabled, danger, checked, kind = "radio", keepOpen, textValue }: MenuItemProps) {
  const { close } = useMenu();
  const role = checked === undefined ? "menuitem" : kind === "checkbox" ? "menuitemcheckbox" : "menuitemradio";
  return (
    <button
      type="button"
      role={role}
      aria-checked={checked === undefined ? undefined : checked}
      tabIndex={-1}
      disabled={disabled}
      className="k-menu-item"
      data-danger={danger ? "" : undefined}
      data-label={textValue ?? (typeof children === "string" ? children : undefined)}
      onPointerMove={(e: SyntheticEvent<HTMLButtonElement>) => {
        if (document.activeElement !== e.currentTarget) e.currentTarget.focus({ preventScroll: true });
      }}
      onClick={() => {
        onSelect?.();
        if (!keepOpen) close();
      }}
    >
      {checked !== undefined && <span className="k-menu-item__check">{checked && <Icon name="check" size={14} />}</span>}
      {icon && <Icon name={icon} size={16} />}
      <span className="k-menu-item__label">{children}</span>
      {hint != null && <span className="k-menu-item__hint mono">{hint}</span>}
      {shortcut && <Kbd combo={shortcut} plain />}
    </button>
  );
}

/** Props for {@link MenuSection}. */
export interface MenuSectionProps {
  /** Small heading above the group. */
  label?: string;
  children: ReactNode;
}

/** A labelled group of items. */
export function MenuSection({ label, children }: MenuSectionProps) {
  const id = useId();
  return (
    <div role="group" aria-labelledby={label ? id : undefined}>
      {label && (
        <div id={id} className="k-menu-label" role="presentation">
          {label}
        </div>
      )}
      {children}
    </div>
  );
}

/** Hairline between groups. */
export function MenuSeparator() {
  return <div role="separator" className="k-menu-sep" />;
}

/* ------------------------------------------------------------ ContextMenu */

/** Props for {@link ContextMenu}. */
export interface ContextMenuProps {
  /** Menu content (MenuItem…), or a function of the event target for row-aware menus. */
  menu: ReactNode | ((target: EventTarget | null) => ReactNode);
  /** One element; right-click (or Shift+F10 / the context-menu key) on it opens the menu. */
  children: ReactElement;
  label?: string;
  disabled?: boolean;
}

type CtxChildProps = { ref?: unknown; onContextMenu?: (e: ReactMouseEvent) => void; onKeyDown?: (e: ReactKeyboardEvent) => void };

/** Right-click menu at the pointer, reusing MenuSurface. */
export function ContextMenu({ menu, children, label, disabled }: ContextMenuProps) {
  const [state, setState] = useState<{ x: number; y: number; target: EventTarget | null; keyboard: boolean } | null>(null);
  const host = useRef<HTMLElement | null>(null);
  if (!isValidElement(children)) return null;
  const p = children.props as CtxChildProps;
  const anchor: VirtualAnchor | null = state
    ? { getBoundingClientRect: () => ({ left: state.x, top: state.y, width: 0, height: 0 }), contextElement: host.current }
    : null;
  const el = cloneElement(children as ReactElement<CtxChildProps>, {
    ref: mergeRefs(p.ref as never, host),
    onContextMenu: (e: ReactMouseEvent) => {
      p.onContextMenu?.(e);
      if (disabled || e.defaultPrevented) return;
      e.preventDefault();
      setState({ x: e.clientX, y: e.clientY, target: e.target, keyboard: false });
    },
    onKeyDown: (e: ReactKeyboardEvent) => {
      p.onKeyDown?.(e);
      if (disabled || e.defaultPrevented) return;
      if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
        e.preventDefault();
        const r = (e.target as HTMLElement).getBoundingClientRect();
        setState({ x: r.left + 8, y: r.top + r.height, target: e.target, keyboard: true });
      }
    },
  });
  return (
    <>
      {el}
      {state && anchor && (
        <MenuSurface
          open
          anchor={anchor}
          joined={false}
          placement="bottom-start"
          label={label}
          initialFocus={state.keyboard ? "first" : "menu"}
          returnFocus={state.keyboard && state.target instanceof HTMLElement ? state.target : null}
          onClose={() => setState(null)}
        >
          {typeof menu === "function" ? menu(state.target) : menu}
        </MenuSurface>
      )}
    </>
  );
}
