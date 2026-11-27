/** Formatting for data shown in the UI (always render these with the `.mono` class). */

const pad = (n: number, w = 2) => String(Math.max(0, Math.floor(n))).padStart(w, "0");

/**
 * Timecode for a 0-based frame at `fps`: `MM:SS:FF`, or `HH:MM:SS:FF` when
 * `hours` is true or the time reaches an hour.
 */
export function timecode(frame: number, fps: number, opts: { hours?: boolean } = {}): string {
  const f = Math.max(0, Math.floor(Number.isFinite(frame) ? frame : 0));
  const rate = Math.max(1, Math.round(Number.isFinite(fps) ? fps : 24));
  const totalSeconds = Math.floor(f / rate);
  const ff = f % rate;
  const ss = totalSeconds % 60;
  const mm = Math.floor(totalSeconds / 60) % 60;
  const hh = Math.floor(totalSeconds / 3600);
  const frames = pad(ff, String(rate - 1).length);
  if (opts.hours || hh > 0) return `${pad(hh)}:${pad(mm)}:${pad(ss)}:${frames}`;
  return `${pad(mm)}:${pad(ss)}:${frames}`;
}

/** Seconds for a frame count: `72 @ 24` → `"3.0s"`; minutes past 60 s: `"1m 04s"`. */
export function duration(frames: number, fps: number): string {
  const rate = Math.max(1, fps || 24);
  const s = Math.max(0, frames) / rate;
  // A frame or two at 24 fps is 0.04–0.08 s: "0.0s" would read as nothing.
  if (s > 0 && s < 0.1) return `${s.toFixed(2)}s`;
  if (s < 59.95) return `${s.toFixed(1)}s`;
  const whole = Math.round(s);
  return `${Math.floor(whole / 60)}m ${pad(whole % 60)}s`;
}

/** Human bytes: 0 B, 980 B, 1.2 KB, 34 MB, 1.05 GB (1 KB = 1024 B). */
export function bytes(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "–";
  if (n < 1024) return `${Math.round(n)} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  const digits = v < 10 ? 2 : v < 100 ? 1 : 0;
  return `${Number(v.toFixed(digits))} ${units[i]}`;
}

/** Parse an ISO string, epoch seconds or epoch ms into ms (NaN when invalid). */
export function toMillis(t: string | number | Date): number {
  if (t instanceof Date) return t.getTime();
  if (typeof t === "number") return t < 1e12 ? t * 1000 : t;
  return Date.parse(t);
}

/**
 * Relative time: "just now", "42s ago", "5m ago", "3h ago", "yesterday",
 * "4d ago", then a short date ("Mar 4", or "Mar 4, 2024" in other years).
 */
export function relativeTime(t: string | number | Date, now: number = Date.now()): string {
  const ms = toMillis(t);
  if (!Number.isFinite(ms)) return "";
  const diff = Math.round((now - ms) / 1000);
  if (diff < 0) return diff > -60 ? "just now" : shortDate(ms, now);
  if (diff < 10) return "just now";
  if (diff < 60) return `${diff}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  if (diff < 172800) return "yesterday";
  if (diff < 604800) return `${Math.floor(diff / 86400)}d ago`;
  return shortDate(ms, now);
}

function shortDate(ms: number, now: number): string {
  const d = new Date(ms);
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return d.toLocaleDateString(undefined, sameYear ? { month: "short", day: "numeric" } : { month: "short", day: "numeric", year: "numeric" });
}

/** "1920×1080". */
export function size(w?: number, h?: number): string {
  if (!w || !h) return "";
  return `${w}×${h}`;
}

/** Percentage 0..1 → "42%". */
export function percent(p: number): string {
  return `${Math.round(Math.max(0, Math.min(1, p || 0)) * 100)}%`;
}

/** Fixed-precision number without trailing zeros: 1.50 → "1.5", 2 → "2". */
export function num(n: number, precision = 2): string {
  if (!Number.isFinite(n)) return "–";
  return String(Number(n.toFixed(precision)));
}

/** A count with its noun: "1 shot", "3 shots" (pass `many` for irregular plurals). */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}
