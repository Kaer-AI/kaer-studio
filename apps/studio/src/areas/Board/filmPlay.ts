/**
 * Pure helpers for the film preview (./FilmPreview.tsx): where a film frame
 * falls (which shot, which of its own frames), and the subtitle on screen.
 */
import { shotClips, shotCues, type ShotClip, type ShotCue } from "../Studio/timeline/soundMath";
import { toFilm, type FilmShot } from "./model";

/** A shot in the preview: its place in the film (film frames) and its own fps. */
export interface PlayShot extends FilmShot {
  name: string;
  fps: number;
}

/** The shot showing film frame `frame` and the shot's own frame there; null past the end. */
export function locate(shots: readonly PlayShot[], frame: number, filmFps: number): { index: number; local: number } | null {
  if (frame < 0) return null;
  for (let i = 0; i < shots.length; i += 1) {
    const s = shots[i];
    if (frame >= s.start && frame < s.start + s.frames) {
      // A shot at another fps is retimed: its own frame at the same moment.
      const local = Math.floor(((frame - s.start) * Math.max(1, s.fps)) / Math.max(1, filmFps) + 1e-9);
      return { index: i, local };
    }
  }
  return null;
}

/** Film frames of shot `s` that show its own frames `from`..`to`, each with that frame. */
export function filmFramesOf(s: PlayShot, filmFps: number, from: number, to: number): Array<{ film: number; local: number }> {
  const out: Array<{ film: number; local: number }> = [];
  const ratio = Math.max(1, s.fps) / Math.max(1, filmFps);
  for (let f = s.start; f < s.start + s.frames; f += 1) {
    const local = Math.floor((f - s.start) * ratio + 1e-9);
    if (local > to) break;
    if (local >= from) out.push({ film: f, local });
  }
  return out;
}

/** The shot's own frame count (its film frames at its own fps). */
export function ownFrames(s: PlayShot, filmFps: number): number {
  return Math.max(1, Math.round((s.frames * Math.max(1, s.fps)) / Math.max(1, filmFps)));
}

/** The cue on screen at `t` seconds (the latest that started), or null. */
export function cueAt(cues: readonly ShotCue[], t: number): ShotCue | null {
  let hit: ShotCue | null = null;
  for (const c of cues) if (t >= c.from && t < c.to) hit = c;
  return hit;
}

/** Index of the shot to jump to from `frame` (`dir` -1: this shot's start, or the previous one's when already near it). */
export function shotJump(shots: readonly PlayShot[], frame: number, dir: -1 | 1, filmFps: number): number | null {
  if (shots.length === 0) return null;
  const here = locate(shots, frame, filmFps)?.index ?? (frame < 0 ? 0 : shots.length - 1);
  if (dir > 0) return here + 1 < shots.length ? shots[here + 1].start : null;
  // Back: to the start of this shot, or the previous shot when within its first few frames.
  const s = shots[here];
  if (frame - s.start > Math.max(2, Math.round(filmFps / 4))) return s.start;
  return here > 0 ? shots[here - 1].start : 0;
}

/** Everything the preview plays, from `film get`. */
export interface FilmPlan {
  fps: number;
  total: number;
  width: number;
  height: number;
  shots: PlayShot[];
  /** Audio clips on the film's timeline (seconds from the film's start). */
  clips: ShotClip[];
  /** Explicit subtitle cues (seconds), shown when subtitles are on. */
  cues: ShotCue[];
  subtitles: boolean;
}

const FILM = "\u0000film";

/** The preview plan from `film get` data; null when it is not film-shaped. */
export function planOf(raw: unknown, fallbackFps = 24): FilmPlan | null {
  const film = toFilm(raw, fallbackFps);
  if (!film) return null;
  const r = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>) : {};
  const f = typeof r.film === "object" && r.film !== null ? (r.film as Record<string, unknown>) : r;
  const meta = new Map<string, { name: string; fps: number; w?: number; h?: number }>();
  for (const s of Array.isArray(f.shots) ? f.shots : []) {
    const o = typeof s === "object" && s !== null ? (s as Record<string, unknown>) : null;
    if (!o || typeof o.id !== "string") continue;
    const size = Array.isArray(o.size) ? o.size : [];
    meta.set(o.id, {
      name: typeof o.name === "string" && o.name ? o.name : o.id,
      fps: typeof o.fps === "number" && o.fps > 0 ? o.fps : film.fps,
      w: typeof size[0] === "number" ? size[0] : undefined,
      h: typeof size[1] === "number" ? size[1] : undefined,
    });
  }
  const shots: PlayShot[] = film.shots.filter((s) => s.frames > 0).map((s) => ({ ...s, name: meta.get(s.id)?.name ?? s.id, fps: meta.get(s.id)?.fps ?? film.fps }));
  const first = shots.length > 0 ? meta.get(shots[0].id) : undefined;
  const width = typeof f.width === "number" && f.width > 0 ? f.width : (first?.w ?? 1920);
  const height = typeof f.height === "number" && f.height > 0 ? f.height : (first?.h ?? 1080);
  const total = Math.max(film.total, ...shots.map((s) => s.start + s.frames));
  // The whole film as one "shot", so clip and cue times are film seconds.
  const whole = { fps: film.fps, shots: [{ id: FILM, start: 0, frames: total }], audio: film.audio };
  const seconds = total / Math.max(1, film.fps);
  return { fps: film.fps, total, width, height, shots, clips: shotClips(whole, FILM, seconds), cues: shotCues(whole, raw, FILM, seconds), subtitles: film.subtitles };
}
