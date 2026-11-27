/**
 * The playback loop range: frames playback stays inside, set by Shift-dragging
 * the ruler (or its menu), kept per scene for the session. Pure helpers; the
 * range itself lives in `studio.playRange`.
 */

/** A loop range as stored: the `project/scene` it belongs to and its frames (inclusive). */
export interface PlayRange {
  key: string;
  from: number;
  to: number;
}

/** Frames playback runs over. */
export interface Bounds {
  from: number;
  to: number;
  /** True when a loop range narrows the shot. */
  ranged: boolean;
}

/** The scene's loop range clamped to the shot (at least two frames), else the whole shot. */
export function playBounds(range: PlayRange | null | undefined, key: string | null, duration: number): Bounds {
  const last = Math.max(0, Math.round(duration) - 1);
  const whole = { from: 0, to: last, ranged: false };
  if (!range || !key || range.key !== key || !Number.isFinite(range.from) || !Number.isFinite(range.to)) return whole;
  const from = Math.max(0, Math.min(last, Math.round(Math.min(range.from, range.to))));
  const to = Math.max(0, Math.min(last, Math.round(Math.max(range.from, range.to))));
  if (to <= from || (from === 0 && to === last)) return whole;
  return { from, to, ranged: true };
}

/**
 * Where the clock says playback is (`target`), kept inside `b`: wrapped to
 * the start when looping, `null` past the end when not.
 */
export function wrapFrame(target: number, b: Bounds, loop: boolean): number | null {
  if (target < b.from) return b.from;
  if (target <= b.to) return target;
  if (!loop) return null;
  return b.from + ((target - b.from) % (b.to - b.from + 1));
}

/** Where play starts: the playhead, unless it is outside the range or on its last frame. */
export function playStart(frame: number, b: Bounds): number {
  return frame < b.from || frame >= b.to ? b.from : frame;
}
