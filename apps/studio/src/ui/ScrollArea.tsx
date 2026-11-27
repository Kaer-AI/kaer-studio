import { useEffect, useRef, type ComponentPropsWithRef } from "react";
import { cx } from "../lib/cx";
import { mergeRefs } from "./floating";

/** Props for {@link ScrollArea}. */
export interface ScrollAreaProps extends ComponentPropsWithRef<"div"> {
  /** Scroll axis. Default "y". */
  axis?: "x" | "y" | "both";
  /** Soft fade at edges that have more content (uses --scroll-bg, default --panel). */
  fade?: boolean;
}

/** Scroll container with thin scrollbars and optional edge fades. */
export function ScrollArea({ axis = "y", fade, className, ref, children, ...rest }: ScrollAreaProps) {
  const el = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    const node = el.current;
    if (!fade || !node) return undefined;
    const update = () => {
      const top = node.scrollTop <= 1;
      const bottom = node.scrollTop + node.clientHeight >= node.scrollHeight - 1;
      node.toggleAttribute("data-top", top);
      node.toggleAttribute("data-bottom", bottom);
    };
    update();
    node.addEventListener("scroll", update, { passive: true });
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    ro?.observe(node);
    return () => {
      node.removeEventListener("scroll", update);
      ro?.disconnect();
    };
  }, [fade]);
  return (
    <div ref={mergeRefs(ref, el)} className={cx("k-scroll", className)} data-axis={axis} data-fade={fade ? "" : undefined} {...rest}>
      {children}
    </div>
  );
}
