import { cloneElement, isValidElement, useEffect, useId, useRef, useState, type ReactElement, type ReactNode, type SyntheticEvent } from "react";
import type { PlacementString } from "../lib/position";
import { Kbd } from "./Kbd";
import { mergeRefs, Portal, useFloating } from "./floating";

/** Props for {@link Tooltip}. */
export interface TooltipProps {
  /** Tooltip text. Falsy disables the tooltip. */
  label: ReactNode;
  /** Shortcut combo shown as a Kbd ("mod+1"). */
  shortcut?: string;
  placement?: PlacementString;
  /** Delay before showing (ms). Default 500; instant while another tooltip was just open. */
  delay?: number;
  /** A single element that accepts ref + pointer/focus handlers. */
  children: ReactElement;
}

const WARM_MS = 400;
let lastHiddenAt = 0;

type ChildProps = {
  ref?: unknown;
  onPointerEnter?: (e: SyntheticEvent) => void;
  onPointerLeave?: (e: SyntheticEvent) => void;
  onPointerDown?: (e: SyntheticEvent) => void;
  onFocus?: (e: SyntheticEvent) => void;
  onBlur?: (e: SyntheticEvent) => void;
  "aria-describedby"?: string;
};

/** Hover/focus tooltip with an optional shortcut. 500 ms delay. */
export function Tooltip({ label, shortcut, placement = "bottom", delay = 500, children }: TooltipProps) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLElement | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const id = useId();
  const fl = useFloating(open, anchor, { placement, offset: 6 });

  const clear = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  const show = () => {
    clear();
    const warm = Date.now() - lastHiddenAt < WARM_MS;
    if (warm) setOpen(true);
    else timer.current = setTimeout(() => setOpen(true), delay);
  };
  const hide = () => {
    clear();
    setOpen((was) => {
      if (was) lastHiddenAt = Date.now();
      return false;
    });
  };

  useEffect(() => clear, []);
  useEffect(() => {
    if (!open) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open]);

  if (!isValidElement(children)) return children;
  if (!label) return children;
  const p = children.props as ChildProps;
  const wrap = (theirs: ((e: SyntheticEvent) => void) | undefined, ours: () => void) => (e: SyntheticEvent) => {
    theirs?.(e);
    ours();
  };
  const child = cloneElement(children as ReactElement<ChildProps>, {
    ref: mergeRefs(p.ref as never, anchor),
    onPointerEnter: wrap(p.onPointerEnter, show),
    onPointerLeave: wrap(p.onPointerLeave, hide),
    onPointerDown: wrap(p.onPointerDown, hide),
    onFocus: wrap(p.onFocus, () => {
      if (anchor.current?.matches(":focus-visible")) show();
    }),
    onBlur: wrap(p.onBlur, hide),
    "aria-describedby": open ? id : p["aria-describedby"],
  });

  return (
    <>
      {child}
      {open && (
        <Portal>
          <div ref={fl.ref} id={id} role="tooltip" className="k-tooltip" style={fl.style} data-theme={fl.theme}>
            <span>{label}</span>
            {shortcut && <Kbd combo={shortcut} />}
          </div>
        </Portal>
      )}
    </>
  );
}
