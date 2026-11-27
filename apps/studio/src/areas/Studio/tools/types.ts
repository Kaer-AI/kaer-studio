/**
 * The contract between the stage's pointer pipeline and each tool. The stage
 * owns pointer capture, rAF throttling, coalesced samples and panning; a tool
 * only turns gestures into previews and tool calls.
 */
import type { Pt } from "../stage/matrix";

/** One pointer sample in screen px with pressure 0–1, or −1 when the pointer has none (a mouse). */
export interface Sample {
  x: number;
  y: number;
  p: number;
}

/** What a tool gets for each pointer step. */
export interface PointerCtx {
  /** Latest pointer event. */
  e: PointerEvent | MouseEvent;
  /** Screen point (stage px). */
  screen: Pt;
  /** Frame point (view SVG px). */
  frame: Pt;
  /** Screen point at pointer-down. */
  start: Pt;
  /** Frame point at pointer-down. */
  startFrame: Pt;
  /** Samples since the previous step (coalesced events, in order). */
  samples: Sample[];
  shift: boolean;
  alt: boolean;
  /** Cmd on macOS, Ctrl elsewhere. */
  mod: boolean;
}

/** A stage tool. Every method is optional except `down`. */
export interface Tool {
  /** Pointer pressed. Return false to not track the drag. */
  down(c: PointerCtx): void | boolean;
  /** Pointer moved while pressed (rAF-throttled). */
  move?(c: PointerCtx): void;
  /** Pointer released. */
  up?(c: PointerCtx): void;
  /** Gesture interrupted (pointercancel, tool switch, Escape; that Escape then also goes to `key`). */
  cancel?(): void;
  /** Pointer moved with no button (rAF-throttled). */
  hover?(c: PointerCtx): void;
  dblclick?(c: PointerCtx): void;
  /** A key while this tool is active; return true when handled. */
  key?(e: KeyboardEvent): boolean;
  /** CSS cursor while hovering (default crosshair). */
  cursor?(c: PointerCtx | null): string;
  /** The tool was switched away from. */
  deactivate?(): void;
}
