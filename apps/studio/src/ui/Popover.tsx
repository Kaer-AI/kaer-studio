import {
  cloneElement,
  isValidElement,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type ReactElement,
  type ReactNode,
} from "react";
import { cx } from "../lib/cx";
import type { PlacementString } from "../lib/position";
import { mergeRefs, Portal, tabbables, useDismiss, useFloating, type Anchor } from "./floating";

/** Props for {@link PopoverSurface}. */
export interface PopoverSurfaceProps {
  open: boolean;
  anchor: Anchor;
  onClose: (reason: "escape" | "outside" | "close") => void;
  children: ReactNode;
  placement?: PlacementString;
  /** Join to the trigger (default true). */
  joined?: boolean;
  /** Accessible name. */
  label?: string;
  id?: string;
  /** Move focus into the popover on open (first field or [data-autofocus]). Default true. */
  autoFocus?: boolean;
  /** Focus target after Escape. */
  returnFocus?: HTMLElement | null;
  /** Wrap children in the padded body. Default true. */
  padded?: boolean;
  className?: string;
  style?: CSSProperties;
}

/** A positioned dialog surface (same mechanics as menus). */
export function PopoverSurface({
  open,
  anchor,
  onClose,
  children,
  placement = "bottom-start",
  joined = true,
  label,
  id,
  autoFocus = true,
  returnFocus,
  padded = true,
  className,
  style,
}: PopoverSurfaceProps) {
  const fl = useFloating(open, anchor, { placement, joined, offset: 6 });
  const root = useRef<HTMLDivElement | null>(null);
  useDismiss(open, [() => root.current, () => (anchor && "current" in anchor ? anchor.current : null)], (r) => {
    onClose(r);
    if (r === "escape" && returnFocus) returnFocus.focus({ preventScroll: true });
  });
  const positioned = fl.style.visibility !== "hidden";
  useEffect(() => {
    if (!open || !positioned || !autoFocus || !root.current) return;
    const el = root.current;
    const target = el.querySelector<HTMLElement>("[data-autofocus]") ?? tabbables(el)[0] ?? el;
    target.focus({ preventScroll: true });
    // Runs on open only.
  }, [open, positioned]);
  if (!open) return null;
  return (
    <Portal>
      <div
        ref={mergeRefs(root, fl.ref)}
        id={id}
        role="dialog"
        aria-label={label}
        tabIndex={-1}
        className={cx("k-floating k-popover", className)}
        style={{ ...fl.style, ...style }}
        {...fl.attrs}
      >
        {padded ? <div className="k-popover__body">{children}</div> : children}
      </div>
    </Portal>
  );
}

/** Props for {@link Popover}. */
export interface PopoverProps extends Omit<PopoverSurfaceProps, "open" | "anchor" | "onClose" | "children" | "id"> {
  /** The trigger element; gets ref, click and ARIA props. */
  trigger: ReactElement;
  /** Content, or a render function receiving `close`. */
  children: ReactNode | ((close: () => void) => ReactNode);
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}

type TriggerProps = { ref?: unknown; onClick?: (e: ReactMouseEvent) => void; "aria-haspopup"?: string; "aria-expanded"?: boolean; "aria-controls"?: string };

/** A popover joined to its trigger: click to toggle, Escape / click outside to close. */
export function Popover({ trigger, children, open: openProp, onOpenChange, ...surface }: PopoverProps) {
  const [openState, setOpenState] = useState(false);
  const open = openProp ?? openState;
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
    "aria-haspopup": "dialog",
    "aria-expanded": open,
    "aria-controls": open ? id : undefined,
    onClick: (e: ReactMouseEvent) => {
      p.onClick?.(e);
      if (!e.defaultPrevented) setOpen(!open);
    },
  });
  const close = () => setOpen(false);
  return (
    <>
      {el}
      <PopoverSurface {...surface} id={id} open={open} anchor={anchor} returnFocus={anchor.current} onClose={close}>
        {typeof children === "function" ? children(close) : children}
      </PopoverSurface>
    </>
  );
}
