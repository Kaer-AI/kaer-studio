/**
 * Pure helpers for a shot's sound: which film clips play under the shot, the
 * loudness per waveform column, and how to start a clip from the playhead.
 * timeline/sound.ts does the decoding and playing.
 */
import type { FilmInfo } from "../../Board/model";

/** A film audio clip as heard in one shot (times in seconds of the shot). */
export interface ShotClip {
  id: string;
  name: string;
  asset: string;
  /** Where the clip starts, from the shot's first frame (negative: it began in an earlier shot). */
  at: number;
  /** Where in the audio file the clip starts. */
  offset: number;
  /** How long the clip plays; null: to the end of the file. */
  length: number | null;
  /** Linear gain (from the clip's dB). */
  gain: number;
}

/** The clips of `film` heard during shot `scene`, which lasts `duration` seconds. */
export function shotClips(film: Pick<FilmInfo, "fps" | "shots" | "audio"> | null, scene: string, duration: number): ShotClip[] {
  if (!film) return [];
  const shot = film.shots.find((s) => s.id === scene);
  if (!shot) return [];
  const fps = Math.max(1, film.fps);
  const start = shot.start / fps;
  const out: ShotClip[] = [];
  for (const c of film.audio) {
    if (!c.asset) continue;
    const at = c.start / fps - start;
    const offset = Math.max(0, (c.offsetMs || 0) / 1000);
    // A clip without its own length plays to the end of the source.
    const length = typeof c.durationMs === "number" && c.durationMs > 0 ? c.durationMs / 1000 : typeof c.sourceMs === "number" && c.sourceMs > 0 ? Math.max(0, c.sourceMs / 1000 - offset) : null;
    if (at >= duration || (length !== null && at + length <= 0)) continue;
    out.push({ id: c.id, name: c.name, asset: c.asset, at, offset, length, gain: 10 ** ((c.gainDb || 0) / 20) });
  }
  return out;
}

/** A subtitle cue heard in a shot (seconds of the shot, clamped to it). */
export interface ShotCue {
  from: number;
  to: number;
  text: string;
}

/**
 * The film's explicit subtitle cues (`subtitles.explicit`, film frames) that
 * fall in shot `scene`, which lasts `duration` seconds, in the shot's seconds.
 */
export function shotCues(film: Pick<FilmInfo, "fps" | "shots"> | null, raw: unknown, scene: string, duration: number): ShotCue[] {
  const shot = film?.shots.find((s) => s.id === scene);
  if (!film || !shot) return [];
  const fps = Math.max(1, film.fps);
  const start = shot.start / fps;
  const r = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>) : null;
  const f = r && typeof r.film === "object" && r.film !== null ? (r.film as Record<string, unknown>) : r;
  const subs = f && typeof f.subtitles === "object" && f.subtitles !== null ? (f.subtitles as Record<string, unknown>) : null;
  // `planned`: every cue the export shows (dialogue lines and explicit cues), when the server sends it.
  const list = subs && Array.isArray(subs.planned) ? subs.planned : subs && Array.isArray(subs.explicit) ? subs.explicit : [];
  const out: ShotCue[] = [];
  for (const c of list) {
    const o = typeof c === "object" && c !== null ? (c as Record<string, unknown>) : null;
    if (!o || typeof o.start !== "number" || typeof o.end !== "number" || typeof o.text !== "string") continue;
    const from = Math.max(0, o.start / fps - start);
    const to = Math.min(duration, o.end / fps - start);
    if (to > from && o.text.trim()) out.push({ from, to, text: o.text.trim() });
  }
  return out.sort((a, b) => a.from - b.from);
}

/** How long a clip plays once its file is known (`fileLength` seconds). */
export function clipLength(clip: ShotClip, fileLength: number): number {
  const rest = Math.max(0, fileLength - clip.offset);
  return clip.length === null ? rest : Math.min(clip.length, rest);
}

/**
 * Starting a clip with the playhead at shot time `t`, playing until shot time
 * `end` (the loop range or shot end): wait `delay`, then play `length` seconds
 * from `offset` in the file. Null when the clip is over (or not yet due before `end`).
 */
export function schedule(clip: ShotClip, fileLength: number, t: number, end: number): { delay: number; offset: number; length: number } | null {
  const len = clipLength(clip, fileLength);
  const stop = Math.min(end, clip.at + len);
  if (stop <= t || clip.at >= end) return null;
  if (t < clip.at) return { delay: clip.at - t, offset: clip.offset, length: stop - clip.at };
  return { delay: 0, offset: clip.offset + (t - clip.at), length: stop - t };
}

/**
 * The loudest sample per column over [`from`, `to`) seconds of the audio
 * (all channels), for a waveform `columns` wide. Long columns sample with a
 * stride so a minute of audio stays fast.
 */
/**
 * SVG path (viewBox `0 0 columns 1`) of a mirrored waveform for `p`. Gamma
 * lifts quiet speech; a hairline marks silence.
 */
export function wavePath(p: ArrayLike<number>): string {
  const h = Array.from(p, (v) => Math.max(0.02, Math.min(1, v ** 0.75)));
  if (h.length === 0) return "";
  const top = h.map((v, i) => `${i === 0 ? "M" : "L"}${i + 0.5} ${((1 - v) / 2).toFixed(3)}`).join("");
  const bottom = h.map((_, i) => `L${h.length - i - 0.5} ${((1 + h[h.length - 1 - i]) / 2).toFixed(3)}`).join("");
  return `${top}${bottom}Z`;
}

export function peaks(channels: readonly Float32Array[], rate: number, from: number, to: number, columns: number): Float32Array {
  const n = Math.max(0, Math.floor(columns));
  const out = new Float32Array(n);
  if (n === 0 || to <= from || channels.length === 0 || rate <= 0) return out;
  const size = channels[0].length;
  const per = ((to - from) * rate) / n;
  for (let b = 0; b < n; b += 1) {
    const s0 = Math.max(0, Math.floor(from * rate + b * per));
    const s1 = Math.min(size, Math.max(s0 + 1, Math.floor(from * rate + (b + 1) * per)));
    const step = Math.max(1, Math.floor((s1 - s0) / 512));
    let m = 0;
    for (const ch of channels) {
      for (let i = s0; i < s1; i += step) {
        const v = Math.abs(ch[i]);
        if (v > m) m = v;
      }
    }
    out[b] = Math.min(1, m);
  }
  return out;
}
