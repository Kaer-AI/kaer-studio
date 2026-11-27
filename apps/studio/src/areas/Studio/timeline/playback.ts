/**
 * Shot playback: prefetch per-frame SVGs (`GET /api/frames`, ~48 frames per
 * chunk) into `studio.playback` and advance the frame from the wall clock at
 * the scene fps (frames are dropped rather than drifting). Loops when
 * `timeline.loop` is on, inside the scene's loop range when one is set. The
 * cache is keyed `project/scene@rev`, so any change invalidates it; an edit by
 * the person pauses playback. Listeners (the shot's sound, ./sound.ts) hear
 * where playback runs from and when it holds ({@link onPlayback}).
 */
import { getFrames } from "../../../lib/api";
import { events } from "../../../lib/events";
import { toast } from "../../../lib/store";
import { setFrame as pushFocusFrame } from "../../../lib/sync";
import { currentTarget, patchStudio, scheduleView, studio, syncFrameToServer } from "../state";
import { playBounds, playStart, wrapFrame, type Bounds } from "./range";

/** Frames per `/api/frames` request. */
export const CHUNK = 48;
/** Chunks kept around the playhead. */
const KEEP_CHUNKS = 6;
/** First retry delay for a failed chunk (doubles per failure, capped). */
const RETRY_MS = 250;
const RETRY_MAX_MS = 4000;
/** Consecutive chunk failures that stop playback. */
const MAX_FAILS = 3;

let cacheKey: string | null = null;
let cache = new Map<number, string>();
const inflight = new Set<number>();
/** Failed chunk starts → failures so far and when the next try is allowed. */
const failed = new Map<number, { count: number; retryAt: number }>();
let failStreak = 0;
let raf = 0;
let t0 = 0;
let startFrame = 0;
let started = false;
/** Waiting for frames (the clock is held on the frame on screen). */
let stalled = false;
/** The frame playback waits for while stalled; time resumes from it when it lands. */
let waitFor = 0;
/** The run end last signalled (seconds), to re-signal when the range changes mid-play. */
let signalledEnd = -1;

/**
 * What playback tells the sound: run from shot time `at` (seconds) and stop at
 * `end` (the loop range's or the shot's end), or hold (paused, or waiting for
 * frames). A wrap or a resume after waiting is a new run.
 */
export type PlaybackSignal = { type: "run"; at: number; end: number } | { type: "hold" };

const listeners = new Set<(s: PlaybackSignal) => void>();

/** Listen to playback runs and holds; returns an unsubscribe function. */
export function onPlayback(fn: (s: PlaybackSignal) => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

function signal(sig: PlaybackSignal): void {
  if (sig.type === "run") signalledEnd = sig.end;
  for (const fn of listeners) {
    try {
      fn(sig);
    } catch {
      /* a listener's failure never stops playback */
    }
  }
}

/** End (seconds) of the frames playback runs over. */
function endOf(b: Bounds, fps: number): number {
  return (b.to + 1) / fps;
}

/** `project/scene@rev` of the open view, or null. */
export function playbackKey(): string | null {
  const s = studio.get();
  const { project, scene } = currentTarget();
  if (!s.view || !project || !scene) return null;
  return `${project}/${scene}@${s.view.rev}${s.view.layout ? "#layout" : ""}`;
}

function shot(): { duration: number; fps: number } | null {
  const doc = studio.get().view?.scene;
  if (!doc || doc.kind !== "shot") return null;
  return { duration: Math.max(1, Math.round(doc.duration || 1)), fps: Math.max(1, doc.fps || 24) };
}

/** Frames playback runs over: the scene's loop range, else the whole shot. */
export function bounds(duration: number): Bounds {
  const s = studio.get();
  return playBounds(s.playRange, s.viewKey, duration);
}

/** Is playback running? */
export function isPlaying(): boolean {
  return studio.get().timeline.playing;
}

function setPlaying(playing: boolean): void {
  patchStudio((s) => (s.timeline.playing === playing ? {} : { timeline: { ...s.timeline, playing } }));
}

/** Drop the cache when the scene or its revision changed. */
function checkKey(): void {
  const key = playbackKey();
  if (key === cacheKey) return;
  cacheKey = key;
  cache = new Map();
  inflight.clear();
  resetFailures();
  studio.update((s) => ({ ...s, playback: { key: null, from: 0, frames: null } }));
}

/** Publish the contiguous cached run around the playhead to `studio.playback`. */
function publish(): void {
  const frame = studio.get().frame;
  let from = frame;
  if (!cache.has(frame)) {
    studio.update((s) => (s.playback.frames === null && s.playback.key === cacheKey ? s : { ...s, playback: { key: cacheKey, from: frame, frames: null } }));
    return;
  }
  while (cache.has(from - 1)) from -= 1;
  let to = frame;
  while (cache.has(to + 1)) to += 1;
  const frames: string[] = [];
  for (let f = from; f <= to; f += 1) frames.push(cache.get(f) ?? "");
  studio.update((s) => ({ ...s, playback: { key: cacheKey, from, frames } }));
}

/** Is `frame` inside the published window? */
function published(frame: number): boolean {
  const p = studio.get().playback;
  return p.key === cacheKey && p.frames !== null && frame >= p.from && frame < p.from + p.frames.length;
}

function trim(frame: number): void {
  const chunks = new Set<number>();
  for (const f of cache.keys()) chunks.add(Math.floor(f / CHUNK));
  if (chunks.size <= KEEP_CHUNKS) return;
  const here = Math.floor(frame / CHUNK);
  const far = [...chunks].sort((a, b) => Math.abs(b - here) - Math.abs(a - here)).slice(0, chunks.size - KEEP_CHUNKS);
  const drop = new Set(far);
  for (const f of [...cache.keys()]) if (drop.has(Math.floor(f / CHUNK))) cache.delete(f);
}

/** Make sure the chunk holding `frame` is cached or on its way. */
function ensure(frame: number): void {
  const s = shot();
  const { project, scene } = currentTarget();
  if (!s || !project || !scene || frame < 0 || frame >= s.duration) return;
  const start = Math.floor(frame / CHUNK) * CHUNK;
  const end = Math.min(s.duration - 1, start + CHUNK - 1);
  if (inflight.has(start) || (cache.has(start) && cache.has(end))) return;
  const f = failed.get(start);
  if (f && performance.now() < f.retryAt) return;
  inflight.add(start);
  const key = cacheKey;
  getFrames(project, scene, start, end, { camera: !studio.get().view?.layout })
    .then((frames) => {
      if (key !== cacheKey) return;
      failed.delete(start);
      failStreak = 0;
      frames.forEach((svg, i) => cache.set(start + i, svg));
      trim(studio.get().frame);
      publish();
    })
    .catch((err: unknown) => {
      // Leave the chunk uncached (playback holds on the last frame it has) and back off.
      if (key === cacheKey) chunkFailed(start, err);
    })
    .finally(() => {
      if (key === cacheKey) inflight.delete(start);
    });
}

/** Forget failed chunks (new revision, or the person pressed play again). */
function resetFailures(): void {
  failed.clear();
  failStreak = 0;
}

/** Record a failed chunk; after MAX_FAILS in a row, stop and say why once. */
function chunkFailed(start: number, err: unknown): void {
  const count = (failed.get(start)?.count ?? 0) + 1;
  failed.set(start, { count, retryAt: performance.now() + Math.min(RETRY_MAX_MS, RETRY_MS * 2 ** (count - 1)) });
  failStreak += 1;
  if (failStreak < MAX_FAILS || !isPlaying()) return;
  pause();
  const why = err instanceof Error && err.message ? err.message : "the frames request failed";
  toast(`Playback stopped: ${why}`, { tone: "danger" });
}

function showFrame(f: number): void {
  if (studio.get().frame !== f) studio.update((s) => ({ ...s, frame: f }));
  if (!published(f)) publish();
}

function tick(now: number): void {
  raf = 0;
  const s = shot();
  if (!s || !isPlaying()) return;
  checkKey();
  const st = studio.get();
  const b = bounds(s.duration);
  const end = endOf(b, s.fps);
  if (stalled) {
    // Hold the frame on screen until the one playback needs lands; resuming
    // on any cached frame would flip between hold and run every frame.
    if (!cache.has(waitFor)) {
      ensure(waitFor);
      raf = requestAnimationFrame(tick);
      return;
    }
    stalled = false;
    startFrame = waitFor;
    t0 = now;
    signal({ type: "run", at: waitFor / s.fps, end });
  }
  const clock = startFrame + Math.floor(((now - t0) * s.fps) / 1000);
  const wrapped = wrapFrame(clock, b, st.timeline.loop);
  if (wrapped === null) {
    showFrame(b.to);
    pause();
    return;
  }
  const target = wrapped;
  if (wrapped !== clock) {
    // Wrapped (or a new range starts later): time from here.
    startFrame = target;
    t0 = now;
    if (cache.has(target)) signal({ type: "run", at: target / s.fps, end });
  }
  if (!cache.has(target)) {
    // Buffering: hold the frame on screen until `target` lands.
    ensure(target);
    stalled = true;
    waitFor = target;
    signal({ type: "hold" });
  } else {
    // The range changed under a run: the sound picks up here.
    if (end !== signalledEnd) signal({ type: "run", at: startFrame / s.fps + (now - t0) / 1000, end });
    showFrame(target);
    ensure(target + CHUNK / 2);
    if (st.timeline.loop && target + CHUNK / 2 >= b.to) ensure(b.from);
  }
  raf = requestAnimationFrame(tick);
}

/** Start playing from the current frame (from 0 when at the end and not looping). */
export function play(): void {
  const s = shot();
  if (!s) return;
  startPlaybackSync();
  checkKey();
  resetFailures();
  const frame = playStart(studio.get().frame, bounds(s.duration));
  showFrame(frame);
  ensure(frame);
  ensure(frame + CHUNK);
  startFrame = frame;
  t0 = performance.now();
  setPlaying(true);
  // Without the first frame yet, the sound starts when it lands (tick).
  stalled = !cache.has(frame);
  waitFor = frame;
  if (!stalled) signal({ type: "run", at: frame / s.fps, end: endOf(bounds(s.duration), s.fps) });
  if (!raf) raf = requestAnimationFrame(tick);
}

/** Stop playing; the stage goes back to the live view at the current frame. */
export function pause(): void {
  if (raf) cancelAnimationFrame(raf);
  raf = 0;
  stalled = false;
  signalledEnd = -1;
  signal({ type: "hold" });
  if (!isPlaying()) return;
  setPlaying(false);
  const frame = studio.get().frame;
  syncFrameToServer(frame);
  scheduleView();
  void pushFocusFrame(frame);
}

/** Play / pause. */
export function togglePlay(): void {
  if (isPlaying()) pause();
  else play();
}

/** Listen for edits by the person (pause) and revision changes (invalidate). Idempotent. */
export function startPlaybackSync(): void {
  if (started) return;
  started = true;
  events.subscribe("scene.changed", (e) => {
    const { project, scene } = currentTarget();
    if (e.project !== project || e.scene !== scene) return;
    if (e.kind === "person" && isPlaying()) pause();
  });
  studio.subscribe(() => {
    if (playbackKey() !== cacheKey && cacheKey !== null) {
      checkKey();
      if (isPlaying()) ensure(studio.get().frame);
    }
  });
}
