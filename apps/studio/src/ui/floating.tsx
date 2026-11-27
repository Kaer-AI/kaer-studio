/**
 * Floating-surface mechanics shared by Menu, Popover, Select, Tooltip,
 * ColorPopover and ContextMenu: portal, anchored position with flip, joined
 * trigger, dismissal, focus helpers.
 */
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
  type Ref,
  type RefObject,
  type SyntheticEvent,
} from "react";
import { createPortal } from "react-dom";
import { computePosition, type Align, type PlacementString, type RectLike, type Side } from "../lib/position";

/** An element ref, or a virtual anchor (a point for context menus). */
export type Anchor = RefObject<HTMLElement | null> | VirtualAnchor;

/** Anything with a bounding rect; `contextElement` supplies theme and joins. */
export interface VirtualAnchor {
  getBoundingClientRect(): RectLike;
  contextElement?: HTMLElement | null;
}

function isRefObject(a: Anchor): a is RefObject<HTMLElement | null> {
  return "current" in a;
}

/** The DOM element behind an anchor (if any). */
export function anchorElement(a: Anchor | null | undefined): HTMLElement | null {
  if (!a) return null;
  return isRefObject(a) ? a.current : a.contextElement ?? null;
}

function anchorRect(a: Anchor): RectLike | null {
  if (isRefObject(a)) return a.current ? a.current.getBoundingClientRect() : null;
  return a.getBoundingClientRect();
}

/** Options for {@link useFloating}. */
export interface FloatingOptions {
  placement?: PlacementString;
  /** Gap in px. Joined surfaces ignore it and overlap the trigger border by 1 px. */
  offset?: number;
  /** Join to the trigger: shared edge, squared corner, same surface. */
  joined?: boolean;
  /** Make the surface at least as wide (or tall, for left/right) as the anchor. */
  matchSize?: boolean;
  /** Flip to the other side when there is no room. Default true. */
  flip?: boolean;
}

/** Result of {@link useFloating}. */
export interface FloatingState {
  /** Attach to the floating element. */
  ref: (el: HTMLElement | null) => void;
  style: CSSProperties;
  side: Side;
  align: Align;
  /** Theme of the anchor's subtree ("light" | "dark" | undefined) to mirror on the portal. */
  theme: string | undefined;
  /** Data attributes for the floating element. */
  attrs: Record<string, string | undefined>;
  /** Re-measure now. */
  update: () => void;
}

/**
 * Position a floating element next to an anchor while `open`. Re-measures on
 * resize, scroll and size changes; marks a joined anchor with
 * `data-joined="<side>"` so the trigger squares its shared corners.
 */
export function useFloating(open: boolean, anchor: Anchor | null, opts: FloatingOptions = {}): FloatingState {
  const { placement = "bottom-start", offset = 4, joined = false, matchSize = joined, flip = true } = opts;
  const [el, setEl] = useState<HTMLElement | null>(null);
  const [pos, setPos] = useState<{ x: number; y: number; side: Side; align: Align; available: number; join: Record<string, string>; min: number } | null>(null);
  const anchorRef = useRef(anchor);
  anchorRef.current = anchor;

  const update = useCallback(() => {
    const a = anchorRef.current;
    if (!a || !el) return;
    const rect = anchorRect(a);
    if (!rect) return;
    const vertical = placement.startsWith("bottom") || placement.startsWith("top");
    const min = matchSize ? (vertical ? rect.width : rect.height) : 0;
    const box = { width: Math.max(el.offsetWidth, vertical ? min : 0), height: Math.max(el.offsetHeight, vertical ? 0 : min) };
    const p = computePosition(rect, box, {
      placement,
      offset: joined ? -1 : offset,
      viewport: { width: window.innerWidth, height: window.innerHeight },
      flip,
    });
    const join: Record<string, string> = joined
      ? p.side === "bottom" || p.side === "top"
        ? { "--join-x": `${Math.round(rect.left - p.x)}px`, "--join-w": `${Math.round(rect.width)}px` }
        : { "--join-y": `${Math.round(rect.top - p.y)}px`, "--join-h": `${Math.round(rect.height)}px` }
      : {};
    setPos((prev) =>
      prev && prev.x === p.x && prev.y === p.y && prev.side === p.side && prev.align === p.align && prev.available === p.available && prev.min === min && JSON.stringify(prev.join) === JSON.stringify(join)
        ? prev
        : { ...p, join, min },
    );
  }, [el, placement, offset, joined, matchSize, flip]);

  useLayoutEffect(() => {
    if (!open || !el) {
      setPos(null);
      return undefined;
    }
    update();
    let raf = 0;
    const schedule = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(update);
    };
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(schedule);
    ro?.observe(el);
    const aEl = anchorElement(anchorRef.current);
    if (aEl) ro?.observe(aEl);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      ro?.disconnect();
    };
  }, [open, el, update]);

  // Mark the joined trigger.
  const side = pos?.side;
  useEffect(() => {
    if (!open || !joined || !side) return undefined;
    const aEl = anchorElement(anchorRef.current);
    if (!aEl) return undefined;
    aEl.setAttribute("data-joined", side);
    return () => aEl.removeAttribute("data-joined");
  }, [open, joined, side]);

  const aEl = anchorElement(anchor);
  const themed = aEl?.closest<HTMLElement>("[data-theme]")?.dataset.theme;
  const theme = themed === "light" || themed === "dark" ? themed : undefined;

  const vertical = !pos || pos.side === "bottom" || pos.side === "top";
  const style: CSSProperties = pos
    ? {
        left: pos.x,
        top: pos.y,
        ...((vertical
          ? { "--anchor-w": `${Math.round(pos.min)}px`, maxHeight: pos.available }
          : { "--anchor-h": `${Math.round(pos.min)}px` }) as unknown as CSSProperties),
        ...(pos.join as CSSProperties),
      }
    : { left: 0, top: 0, visibility: "hidden" };

  return {
    ref: setEl,
    style,
    side: pos?.side ?? "bottom",
    align: pos?.align ?? "start",
    theme,
    attrs: {
      "data-side": pos?.side,
      "data-align": pos?.align,
      "data-joined": joined ? "" : undefined,
      "data-theme": theme,
    },
    update,
  };
}

/** Render children into document.body. */
export function Portal({ children }: { children: ReactNode }) {
  if (typeof document === "undefined") return null;
  return createPortal(children, document.body);
}

/* ------------------------------------------------------------ dismiss layers */

interface Layer {
  id: number;
  els: () => HTMLElement[];
  onDismiss: (reason: "outside" | "escape") => void;
  escape: boolean;
  outside: boolean;
}

const layers: Layer[] = [];
let layerSeq = 0;
let layerListeners = false;

function installLayerListeners(): void {
  if (layerListeners || typeof document === "undefined") return;
  layerListeners = true;
  document.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    for (let i = layers.length - 1; i >= 0; i -= 1) {
      if (!layers[i].escape) continue;
      e.stopPropagation();
      e.preventDefault();
      layers[i].onDismiss("escape");
      return;
    }
  });
  document.addEventListener(
    "pointerdown",
    (e) => {
      const t = e.target;
      if (!(t instanceof Node)) return;
      if (t instanceof Element && t.closest("[data-dismiss-ignore]")) return;
      // The highest layer that contains the target keeps itself and everything below open.
      let keep = -1;
      for (let i = layers.length - 1; i >= 0; i -= 1) {
        if (layers[i].els().some((el) => el.contains(t))) {
          keep = i;
          break;
        }
      }
      const above = layers.slice(keep + 1).reverse();
      for (const l of above) if (l.outside) l.onDismiss("outside");
    },
    true,
  );
}

/**
 * Register a dismissable layer while `open`: Escape closes the topmost layer
 * only; a pointer-down outside closes every layer above the one that was hit
 * (nested popovers and menus inside sheets behave). Elements marked
 * `data-dismiss-ignore` (toasts) never dismiss.
 */
export function useDismiss(
  open: boolean,
  inside: Array<HTMLElement | null | undefined | (() => HTMLElement | null | undefined)>,
  onDismiss: (reason: "outside" | "escape") => void,
  opts: { escape?: boolean; outside?: boolean } = {},
): void {
  const ref = useRef({ inside, onDismiss });
  ref.current = { inside, onDismiss };
  const { escape = true, outside = true } = opts;
  useEffect(() => {
    if (!open) return undefined;
    installLayerListeners();
    const layer: Layer = {
      id: ++layerSeq,
      els: () => ref.current.inside.map((x) => (typeof x === "function" ? x() : x)).filter((x): x is HTMLElement => !!x),
      onDismiss: (r) => ref.current.onDismiss(r),
      escape,
      outside,
    };
    layers.push(layer);
    return () => {
      const i = layers.findIndex((l) => l.id === layer.id);
      if (i >= 0) layers.splice(i, 1);
    };
  }, [open, escape, outside]);
}

/** True while any dismissable layer (menu, popover, sheet) is open. */
export function hasOpenLayer(): boolean {
  return layers.length > 0;
}

/** Keep an element mounted for `ms` after `open` turns false, for exit animations. */
export function usePresence(open: boolean, ms = 140): { mounted: boolean; state: "open" | "closed" } {
  const [mounted, setMounted] = useState(open);
  useEffect(() => {
    if (open) {
      setMounted(true);
      return undefined;
    }
    const reduce = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const t = setTimeout(() => setMounted(false), reduce ? 0 : ms);
    return () => clearTimeout(t);
  }, [open, ms]);
  return { mounted: open || mounted, state: open ? "open" : "closed" };
}

const TABBABLE =
  'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"]), [contenteditable="true"]';

/** Focusable descendants in DOM order (visible ones only). */
export function tabbables(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(TABBABLE)).filter((el) => el.offsetParent !== null || el === document.activeElement);
}

/**
 * Trap Tab inside `root` while active, focus the first field (or
 * `[data-autofocus]`) on activation, and restore focus on deactivation.
 */
export function useFocusTrap(root: RefObject<HTMLElement | null>, active: boolean): void {
  useEffect(() => {
    if (!active) return undefined;
    const el = root.current;
    if (!el) return undefined;
    const prev = document.activeElement as HTMLElement | null;
    const first = el.querySelector<HTMLElement>("[data-autofocus]") ?? tabbables(el)[0] ?? el;
    requestAnimationFrame(() => first.focus({ preventScroll: true }));
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Tab") return;
      const list = tabbables(el);
      if (list.length === 0) {
        e.preventDefault();
        return;
      }
      const i = list.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? (i <= 0 ? list.length - 1 : i - 1) : i === list.length - 1 ? 0 : i + 1;
      e.preventDefault();
      list[next].focus();
    };
    el.addEventListener("keydown", onKey);
    return () => {
      el.removeEventListener("keydown", onKey);
      if (prev && document.contains(prev)) prev.focus({ preventScroll: true });
    };
  }, [root, active]);
}

/** Merge several refs into one callback ref. */
export function mergeRefs<T>(...refs: Array<Ref<T> | undefined | null>): (value: T | null) => void {
  return (value) => {
    for (const r of refs) {
      if (!r) continue;
      if (typeof r === "function") r(value);
      else (r as { current: T | null }).current = value;
    }
  };
}

/** Call `theirs` then `ours` unless `theirs` prevented default. */
export function composeHandlers<E extends SyntheticEvent>(
  theirs: ((e: E) => void) | undefined,
  ours: (e: E) => void,
): (e: E) => void {
  return (e) => {
    theirs?.(e);
    if (!e.defaultPrevented) ours(e);
  };
}
