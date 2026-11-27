/**
 * Brush stabiliser ("pulled string"): the brush point trails the pointer and
 * moves only when the pointer is more than `radius` screen px away, dragged
 * along the line between them. Hand jitter smaller than the string never
 * reaches the stroke and corners round off in proportion to the radius. It
 * works on distance, not time, so fast and slow hands get the same line. A
 * short moving average over the pulled points then irons out the fine
 * side-to-side wobble the string only shrinks.
 */
import type { Sample } from "./types";

/** String length in screen px at 100 % (the options show 0–100 %). */
export const STABILIZE_MAX_PX = 48;

export class Stabilizer {
  private at: Sample | null = null;
  private recent: Sample[] = [];

  /** `radius`: string length (screen px); `window`: pulled points averaged (1 = none). */
  constructor(
    readonly radius: number,
    readonly window = 1,
  ) {}

  /** The stabiliser for a 0–1 strength (the options' percentage). */
  static of(strength: number): Stabilizer {
    const s = Math.max(0, Math.min(1, Number.isFinite(strength) ? strength : 0));
    return new Stabilizer(s * STABILIZE_MAX_PX, 1 + Math.round(s * 6));
  }

  /** The brush sample for a pointer sample, or null while the pointer is inside the string. */
  push(s: Sample): Sample | null {
    const at = this.at;
    if (!at || this.radius <= 0) {
      this.at = s;
      return this.smooth(s);
    }
    const dx = s.x - at.x;
    const dy = s.y - at.y;
    const d = Math.hypot(dx, dy);
    if (d <= this.radius) return null;
    const k = (d - this.radius) / d;
    const next = { x: at.x + dx * k, y: at.y + dy * k, p: s.p };
    this.at = next;
    return this.smooth(next);
  }

  private smooth(b: Sample): Sample {
    if (this.window <= 1) return b;
    this.recent.push(b);
    if (this.recent.length > this.window) this.recent.shift();
    let x = 0;
    let y = 0;
    for (const r of this.recent) {
      x += r.x;
      y += r.y;
    }
    return { x: x / this.recent.length, y: y / this.recent.length, p: b.p };
  }

  /**
   * On release: the point that finishes the line where the pointer let go
   * (pressure kept from the brush, since a lifting pen reads near zero), or
   * nothing when the brush is already there.
   */
  finish(s: { x: number; y: number }): Sample[] {
    const at = this.at;
    if (!at || this.radius <= 0 || Math.hypot(s.x - at.x, s.y - at.y) < 0.5) return [];
    const end = { x: s.x, y: s.y, p: at.p };
    this.at = end;
    this.recent = [];
    return [end];
  }
}
