/**
 * Board data: shot order helpers, shot notes (from `GET /api/scene`), and the
 * film (`film {action:"get"}`) with tolerant parsing and a local fallback
 * computed from the scene list.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { call, getScene, ToolError, type SceneSummary } from "../../lib/api";
import { toast } from "../../lib/store";

/* ------------------------------------------------------------ cards */

/**
 * The frame a card shows: a shot's middle frame, since its first is often
 * still empty (a pop-in or fade-in starts from nothing); a still's only frame.
 */
export function posterFrame(scene: Pick<SceneSummary, "kind" | "duration">): number | undefined {
  const d = Math.round(scene.duration ?? 1);
  return scene.kind === "shot" && d > 1 ? Math.floor((d - 1) / 2) : undefined;
}

/* ------------------------------------------------------------ status */

/** Production statuses (scene `shot.status`). */
export const STATUSES = ["todo", "wip", "review", "done"] as const;
export type ShotStatus = (typeof STATUSES)[number];

export const STATUS_LABEL: Record<ShotStatus, string> = { todo: "To do", wip: "In progress", review: "Review", done: "Done" };
export const STATUS_TONE: Record<ShotStatus, "idle" | "warn" | "accent" | "ok"> = { todo: "idle", wip: "warn", review: "accent", done: "ok" };

export function asStatus(s: string | undefined): ShotStatus {
  return (STATUSES as readonly string[]).includes(s ?? "") ? (s as ShotStatus) : "todo";
}

/* ------------------------------------------------------------ helpers */

function rec(v: unknown): Record<string, unknown> | null {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}
function str(v: unknown): string | undefined {
  return typeof v === "string" ? v : undefined;
}
function num(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

/** One-line error text with hint. */
export function errText(err: unknown, fallback: string): string {
  if (err instanceof ToolError) return err.hint ? `${err.message} — ${err.hint}` : err.message;
  return fallback;
}

/**
 * Full scene order after reordering the shots: shots take the shot slots of
 * the current order in their new sequence; stills keep their positions.
 */
export function mergeOrder(all: readonly SceneSummary[], shotOrder: readonly string[]): string[] {
  const queue = [...shotOrder];
  const out = all.map((s) => (s.kind === "shot" ? queue.shift() ?? s.id : s.id));
  return [...out, ...queue];
}

/** Move `moving` ids so they sit before `beforeIndex` of `order` (index into the original order). */
export function moveIds(order: readonly string[], moving: readonly string[], beforeIndex: number): string[] {
  const set = new Set(moving);
  const kept: string[] = [];
  let insertAt = 0;
  order.forEach((id, i) => {
    if (i === beforeIndex) insertAt = kept.length;
    if (!set.has(id)) kept.push(id);
  });
  if (beforeIndex >= order.length) insertAt = kept.length;
  const moved = order.filter((id) => set.has(id));
  return [...kept.slice(0, insertAt), ...moved, ...kept.slice(insertAt)];
}

/** Apply an optimistic order to a list of scenes (unknown ids are dropped, missing ones appended). */
export function applyOrder(shots: readonly SceneSummary[], order: readonly string[] | null): SceneSummary[] {
  if (!order) return shots.slice();
  const byId = new Map(shots.map((s) => [s.id, s]));
  const out = order.map((id) => byId.get(id)).filter((s): s is SceneSummary => !!s);
  for (const s of shots) if (!order.includes(s.id)) out.push(s);
  return out;
}

/* ------------------------------------------------------------ shot notes */

/** Storyboard notes of a shot (`scene.shot`). */
export interface ShotNotes {
  number: string;
  action: string;
  dialogue: string;
  camera: string;
  notes: string;
  status: ShotStatus;
}

export function toNotes(raw: unknown): ShotNotes {
  const r = rec(raw) ?? {};
  return {
    number: str(r.number) ?? "",
    action: str(r.action) ?? "",
    dialogue: str(r.dialogue) ?? "",
    camera: str(r.camera) ?? "",
    notes: str(r.notes) ?? "",
    status: asStatus(str(r.status)),
  };
}

/** React: the shot notes of one scene, refetched when `rev` changes. */
export function useShotNotes(project: string | null, scene: string | null, rev: number | undefined) {
  const [state, setState] = useState<{ key: string; notes: ShotNotes | null; duration?: number; error: string | null }>({ key: "", notes: null, error: null });
  const key = project && scene ? `${project}/${scene}` : "";
  useEffect(() => {
    if (!project || !scene) return undefined;
    const ctl = new AbortController();
    getScene<Record<string, unknown>>(project, scene, 0, { signal: ctl.signal })
      .then((v) => {
        const s = rec(v.scene) ?? {};
        setState({ key: `${project}/${scene}`, notes: toNotes(s.shot), duration: num(s.duration), error: null });
      })
      .catch((err: unknown) => {
        if (err instanceof ToolError && err.code === "aborted") return;
        setState({ key: `${project}/${scene}`, notes: null, error: errText(err, "Could not load the shot") });
      });
    return () => ctl.abort();
  }, [project, scene, rev]);
  return state.key === key ? state : { key, notes: null, duration: undefined, error: null };
}

/** `scene update {id, set}` as the person. Resolves true on success. */
export async function updateScene(project: string, id: string, set: Record<string, unknown>): Promise<boolean> {
  try {
    await call("scene", { action: "update", project, id, set });
    return true;
  } catch (err) {
    toast(errText(err, "Could not update the shot"), { tone: "danger" });
    return false;
  }
}

/* ------------------------------------------------------------ commits */

/** Default quiet time before a burst of number-field steps is committed. */
export const COMMIT_BURST_MS = 400;

/**
 * Coalesce a burst of commits (e.g. one per arrow-key step) into one call, so
 * a field edit is one tool call and one undo step. `push(v)` defers the commit
 * until `delay` ms pass without another push; `flush()` runs a pending commit
 * now (blur, Enter). A pending commit also runs on unmount. The latest
 * `commit` passed in is the one that runs.
 */
export function useCommitBurst<T>(commit: (v: T) => void, delay = COMMIT_BURST_MS): { push: (v: T) => void; flush: () => void } {
  const fn = useRef(commit);
  useEffect(() => {
    fn.current = commit;
  });
  const pending = useRef<{ v: T } | null>(null);
  const timer = useRef<number | null>(null);
  const flush = useCallback(() => {
    if (timer.current != null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    const p = pending.current;
    pending.current = null;
    if (p) fn.current(p.v);
  }, []);
  const push = useCallback(
    (v: T) => {
      pending.current = { v };
      if (timer.current != null) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(flush, delay);
    },
    [flush, delay],
  );
  useEffect(() => flush, [flush]);
  return useMemo(() => ({ push, flush }), [push, flush]);
}

/* ------------------------------------------------------------ film */

/** An audio clip on the film timeline. */
export interface Clip {
  id: string;
  name: string;
  asset: string;
  /** Film frame. */
  start: number;
  offsetMs: number;
  durationMs?: number;
  /** Length of the source audio (the server probes it), when known. */
  sourceMs?: number;
  gainDb: number;
  /** The lane the film puts it on (agents may set it); the strip keeps it when nothing there overlaps. */
  lane?: number;
}

/** A shot's place in the film. */
export interface FilmShot {
  id: string;
  start: number;
  frames: number;
}

/** The film timeline. */
export interface FilmInfo {
  fps: number;
  total: number;
  shots: FilmShot[];
  audio: Clip[];
  subtitles: boolean;
}

export function toClip(raw: unknown): Clip | null {
  const r = rec(raw);
  const id = r && (str(r.id) ?? undefined);
  if (!r || !id) return null;
  return {
    id,
    name: str(r.name) || id,
    asset: str(r.asset) ?? "",
    start: Math.max(0, Math.round(num(r.start) ?? 0)),
    offsetMs: num(r.offset_ms) ?? 0,
    durationMs: num(r.duration_ms),
    sourceMs: num(r.source_ms),
    gainDb: num(r.gain_db) ?? 0,
    lane: num(r.lane) != null ? Math.max(0, Math.floor(num(r.lane) ?? 0)) : undefined,
  };
}

/** Parse `film get` data; null when it is not film-shaped. */
export function toFilm(raw: unknown, fallbackFps: number): FilmInfo | null {
  const r = rec(raw);
  if (!r) return null;
  const f = rec(r.film) ?? r;
  const fps = num(f.fps) ?? fallbackFps;
  const shotsRaw = Array.isArray(f.shots) ? f.shots : [];
  let cursor = 0;
  const shots: FilmShot[] = [];
  for (const s of shotsRaw) {
    const o = rec(s);
    const id = o && (str(o.id) ?? str(o.scene));
    if (!o || !id) continue;
    const frames = Math.max(0, Math.round(num(o.frames) ?? num(o.duration) ?? 0));
    const start = Math.round(num(o.start) ?? num(o.start_frame) ?? cursor);
    shots.push({ id, start, frames });
    cursor = start + frames;
  }
  const total = Math.round(num(f.total_frames) ?? num(f.total) ?? (typeof f.duration === "number" ? f.duration : undefined) ?? cursor);
  const sub = f.subtitles;
  return {
    fps,
    total: Math.max(total, cursor),
    shots,
    audio: (Array.isArray(f.audio) ? f.audio : Array.isArray(f.clips) ? f.clips : []).map(toClip).filter((c): c is Clip => c !== null),
    subtitles: typeof sub === "boolean" ? sub : rec(sub)?.enabled === true,
  };
}

/** Film layout computed from the scene list (shots retimed to the film fps). */
export function localFilm(shots: readonly SceneSummary[], fps: number, base: FilmInfo | null): FilmInfo {
  let cursor = 0;
  const out: FilmShot[] = shots.map((s) => {
    const sf = s.fps ?? fps;
    const frames = Math.max(0, Math.round(((s.duration ?? 0) * fps) / Math.max(1, sf)));
    const row = { id: s.id, start: cursor, frames };
    cursor += frames;
    return row;
  });
  return { fps, total: cursor, shots: out, audio: base?.audio ?? [], subtitles: base?.subtitles ?? false };
}

/** React: `film get` for a project; `reload()` refetches (debounced by the caller). */
export function useFilm(project: string | null, fps: number) {
  const [film, setFilm] = useState<{ project: string; info: FilmInfo | null; error: string | null } | null>(null);
  const seq = useRef(0);
  const reload = () => {
    if (!project) return;
    const n = ++seq.current;
    call<unknown>("film", { action: "get", project })
      .then((r) => {
        if (n === seq.current) setFilm({ project, info: toFilm(r.data, fps), error: null });
      })
      .catch((err: unknown) => {
        if (n === seq.current) setFilm((prev) => ({ project, info: prev?.project === project ? prev.info : null, error: errText(err, "Could not load the film") }));
      });
  };
  useEffect(() => {
    reload();
    // reload is stable enough per project; fps only changes the fallback.
  }, [project]);
  const current = film && film.project === project ? film : null;
  // Loaded means the film is known: a failed first load leaves audio and subtitles unknown, not empty.
  return { info: current?.info ?? null, error: current?.error ?? null, loaded: !!current?.info, reload, setInfo: (info: FilmInfo) => project && setFilm({ project, info, error: null }) };
}

/** `film {action, …}` as the person; toasts on error. */
export async function filmCall(project: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    const r = await call<unknown>("film", { project, ...args });
    return r.data ?? true;
  } catch (err) {
    toast(errText(err, "Film update failed"), { tone: "danger" });
    return null;
  }
}

/** Highest lane index a clip's own `lane` is honoured on (a bogus value must not make thousands of rows). */
const MAX_LANE = 15;

/**
 * Pack clips into lanes so none overlap: a clip keeps the lane the film puts
 * it on when nothing there overlaps it, the rest go on the first lane with
 * room (by start). Lanes left empty are dropped; each lane is in start order.
 */
export function packLanes(clips: readonly Clip[], lengthOf: (c: Clip) => number): Clip[][] {
  const sorted = clips.slice().sort((a, b) => a.start - b.start || a.id.localeCompare(b.id));
  const spans: { from: number; to: number }[][] = [];
  const lanes: Clip[][] = [];
  const span = (c: Clip) => ({ from: c.start, to: c.start + Math.max(1, lengthOf(c)) });
  const fits = (i: number, s: { from: number; to: number }) => (spans[i] ?? []).every((x) => s.to <= x.from || s.from >= x.to);
  const put = (i: number, c: Clip, s: { from: number; to: number }) => {
    while (lanes.length <= i) {
      lanes.push([]);
      spans.push([]);
    }
    lanes[i].push(c);
    spans[i].push(s);
  };
  const rest: Clip[] = [];
  for (const c of sorted) {
    const s = span(c);
    if (c.lane != null && c.lane <= MAX_LANE && fits(c.lane, s)) put(c.lane, c, s);
    else rest.push(c);
  }
  for (const c of rest) {
    const s = span(c);
    let i = 0;
    while (i < lanes.length && !fits(i, s)) i += 1;
    put(i, c, s);
  }
  return lanes.filter((l) => l.length > 0).map((l) => l.sort((a, b) => a.start - b.start || a.id.localeCompare(b.id)));
}
