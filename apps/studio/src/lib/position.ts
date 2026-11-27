/**
 * Anchored positioning for menus, popovers and tooltips: place a floating box
 * on a side of an anchor rect, flip when it does not fit, shift to stay in the
 * viewport. Pure functions; the React hook lives in ui/useFloating.ts.
 */

/** Side of the anchor the floating box sits on. */
export type Side = "top" | "bottom" | "left" | "right";
/** Alignment along that side. */
export type Align = "start" | "center" | "end";

/** `"bottom-start"`, `"right-start"`, `"top"` … */
export type PlacementString = Side | `${Side}-${Align}`;

/** Minimal rect shape (DOMRect works). */
export interface RectLike {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Inputs for {@link computePosition}. */
export interface PositionOptions {
  placement: PlacementString;
  /** Gap between anchor and box in px (negative overlaps; joined popovers use -1). */
  offset: number;
  /** Viewport size. */
  viewport: { width: number; height: number };
  /** Keep this far from viewport edges. Default 8. */
  padding?: number;
  /** Flip to the opposite side when it fits better. Default true. */
  flip?: boolean;
}

/** Output of {@link computePosition}. */
export interface Position {
  x: number;
  y: number;
  side: Side;
  align: Align;
  /** Height available on the chosen side (use as max-height). */
  available: number;
}

/** Split a placement string. */
export function parsePlacement(p: PlacementString): { side: Side; align: Align } {
  const [side, align] = p.split("-") as [Side, Align | undefined];
  return { side, align: align ?? "center" };
}

const opposite: Record<Side, Side> = { top: "bottom", bottom: "top", left: "right", right: "left" };

function mainSpace(side: Side, a: RectLike, vp: { width: number; height: number }, pad: number): number {
  switch (side) {
    case "bottom":
      return vp.height - (a.top + a.height) - pad;
    case "top":
      return a.top - pad;
    case "right":
      return vp.width - (a.left + a.width) - pad;
    case "left":
      return a.left - pad;
  }
}

function alignOffset(align: Align, anchorStart: number, anchorSize: number, size: number): number {
  if (align === "start") return anchorStart;
  if (align === "end") return anchorStart + anchorSize - size;
  return anchorStart + (anchorSize - size) / 2;
}

const clamp = (n: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, n));

/** Compute where a `box`-sized element goes next to `anchor`. */
export function computePosition(anchor: RectLike, box: { width: number; height: number }, opts: PositionOptions): Position {
  const pad = opts.padding ?? 8;
  const vp = opts.viewport;
  let { side, align } = parsePlacement(opts.placement);
  const vertical = side === "top" || side === "bottom";
  const need = (vertical ? box.height : box.width) + opts.offset;

  if (opts.flip !== false) {
    const here = mainSpace(side, anchor, vp, pad);
    const there = mainSpace(opposite[side], anchor, vp, pad);
    if (here < need && there > here) side = opposite[side];
  }

  let x: number;
  let y: number;
  if (vertical) {
    y = side === "bottom" ? anchor.top + anchor.height + opts.offset : anchor.top - box.height - opts.offset;
    x = alignOffset(align, anchor.left, anchor.width, box.width);
    // Swap start/end alignment before shifting, so joined corners stay joined.
    if (align === "start" && x + box.width > vp.width - pad) {
      align = "end";
      x = alignOffset(align, anchor.left, anchor.width, box.width);
    } else if (align === "end" && x < pad) {
      align = "start";
      x = alignOffset(align, anchor.left, anchor.width, box.width);
    }
    x = clamp(x, pad, Math.max(pad, vp.width - pad - box.width));
  } else {
    x = side === "right" ? anchor.left + anchor.width + opts.offset : anchor.left - box.width - opts.offset;
    y = alignOffset(align, anchor.top, anchor.height, box.height);
    if (align === "start" && y + box.height > vp.height - pad) {
      align = "end";
      y = alignOffset(align, anchor.top, anchor.height, box.height);
    }
    y = clamp(y, pad, Math.max(pad, vp.height - pad - box.height));
  }
  const available = Math.max(80, mainSpace(side, anchor, vp, pad) - opts.offset);
  return { x: Math.round(x), y: Math.round(y), side, align, available: vertical ? available : vp.height - pad * 2 };
}
