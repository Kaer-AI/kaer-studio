/**
 * A shot's sound: the film's audio clips heard under the open shot (their
 * timing is set on the Board), decoded once per asset, drawn as a waveform
 * strip in the timeline and played in step with playback. Stepping or
 * scrubbing plays the frame's sound, for lip-sync. `timeline.mute` silences it.
 * Pure timing math lives in ./soundMath.ts, the audio runtime in ./audio.ts.
 */
import { useEffect } from "react";
import { call } from "../../../lib/api";
import { useEvent } from "../../../lib/events";
import { createStore, useStore } from "../../../lib/store";
import { toFilm } from "../../Board/model";
import { studio, useStudio, type SceneDoc } from "../state";
import { onPlayback, type PlaybackSignal } from "./playback";
import { addClips, audioContext, decode, playClips, startVoice, stopVoices, wake, type Voices } from "./audio";
import { clipLength, schedule, shotClips, shotCues, type ShotClip, type ShotCue } from "./soundMath";

export interface ShotSound {
  /** `project/scene` the clips are for (null: none loaded). */
  key: string | null;
  /** Shot fps the clips were placed with. */
  fps: number;
  clips: ShotClip[];
  /** Subtitle cues timed in the film that fall in the shot. */
  cues: ShotCue[];
  /** Decoded audio by asset hash (missing: still decoding, or failed). */
  buffers: Readonly<Record<string, AudioBuffer>>;
  /** Assets that could not be fetched or decoded, with why. */
  failed: Readonly<Record<string, string>>;
}

const EMPTY: ShotSound = { key: null, fps: 24, clips: [], cues: [], buffers: {}, failed: {} };

/** The open shot's sound. */
export const sound = createStore<ShotSound>(EMPTY);

/** React: a slice of the open shot's sound. */
export function useSound<T>(selector: (s: ShotSound) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(sound, selector, equal);
}

/* ------------------------------------------------------------------ loading */

let loadSeq = 0;
/** Retries after a failed film fetch (then it waits for the next change). */
const RETRY_MS = [500, 2000];

/** `a` when it holds the same data as `b` (keeps references stable so nothing restarts). */
function same<T>(prev: T, next: T): T {
  return JSON.stringify(prev) === JSON.stringify(next) ? prev : next;
}

/** Load the clips of `project`'s film under shot `scene` and decode their audio. */
async function load(project: string, scene: string, doc: Pick<SceneDoc, "duration" | "fps">, attempt = 0): Promise<void> {
  const n = ++loadSeq;
  const key = `${project}/${scene}`;
  const fps = Math.max(1, doc.fps || 24);
  const seconds = Math.max(1, doc.duration) / fps;
  let clips: ShotClip[] = [];
  let cues: ShotCue[] = [];
  try {
    const r = await call<unknown>("film", { action: "get", project });
    const film = toFilm(r.data, fps);
    clips = shotClips(film, scene, seconds);
    cues = shotCues(film, r.data, scene, seconds);
  } catch {
    if (n !== loadSeq) return;
    // Keep what the shot had; try again shortly (a later change reloads anyway).
    if (sound.get().key !== key) sound.update(() => ({ ...EMPTY, key, fps }));
    const wait = RETRY_MS[attempt];
    if (wait !== undefined) {
      setTimeout(() => {
        if (n === loadSeq) void load(project, scene, doc, attempt + 1);
      }, wait);
    }
    return;
  }
  if (n !== loadSeq) return;
  sound.update((s) => {
    const kept = s.key === key;
    return { key, fps, clips: kept ? same(s.clips, clips) : clips, cues: kept ? same(s.cues, cues) : cues, buffers: kept ? s.buffers : {}, failed: {} };
  });
  for (const hash of new Set(clips.map((c) => c.asset))) {
    if (sound.get().buffers[hash]) continue;
    decode(project, hash).then(
      (buf) => {
        if (n !== loadSeq) return;
        sound.update((s) => {
          // A clip whose length was unknown may turn out to end before the shot.
          const kept = s.clips.filter((c) => c.asset !== hash || c.at + clipLength(c, buf.duration) > 0);
          return { ...s, clips: kept.length === s.clips.length ? s.clips : kept, buffers: { ...s.buffers, [hash]: buf } };
        });
      },
      (err: unknown) => {
        const why = err instanceof Error && err.message ? err.message : "could not be decoded";
        if (n === loadSeq) sound.update((s) => ({ ...s, failed: { ...s.failed, [hash]: why } }));
      },
    );
  }
}

/**
 * React (mounted with the shot's timeline): keep `sound` on the open shot's
 * clips, reloading when the film or the shot's length changes.
 */
export function useShotSound(doc: SceneDoc): void {
  const viewKey = useStudio((s) => s.viewKey);
  const slash = viewKey ? viewKey.indexOf("/") : -1;
  const project = slash > 0 && viewKey ? viewKey.slice(0, slash) : null;
  const scene = slash > 0 && viewKey ? viewKey.slice(slash + 1) : null;
  const reload = () => {
    if (project && scene) void load(project, scene, doc);
  };
  useEffect(() => {
    startSoundSync();
    // Another shot: drop the last one's sound now, not when the fetch lands.
    if (project && scene && sound.get().key !== `${project}/${scene}`) {
      stopAll();
      sound.update(() => EMPTY);
    }
    reload();
  }, [project, scene, doc.duration, doc.fps]);
  useEffect(
    () => () => {
      loadSeq += 1;
      stopAll();
      sound.update(() => EMPTY);
    },
    [],
  );
  useEvent("project.changed", (e) => {
    if (e.project === project) reload();
  });
  useEvent("scene.list", (e) => {
    if (e.project === project) reload();
  });
}

/* ------------------------------------------------------------------ playing */

/** Sources playing now (playback, or a scrub snippet). */
const live: Voices = new Set();
let synced = false;
/** Where playback last asked the sound to run from (to restart it when clips change mid-play). */
let running: { at: number; started: number; end: number } | null = null;

function muted(): boolean {
  return studio.get().timeline.mute === true;
}

/** Stop the shot's sound. */
export function stopAll(): void {
  stopVoices(live);
}

/** Play every clip from shot time `at` (seconds) up to `end`. */
function runFrom(at: number, end: number): void {
  stopAll();
  running = { at, started: performance.now(), end };
  if (muted()) return;
  const s = sound.get();
  playClips(s.clips, s.buffers, at, end, live);
}

/** Where the playhead is now in shot seconds, from the last run signal. */
function runningAt(): number | null {
  if (!running) return null;
  return running.at + (performance.now() - running.started) / 1000;
}

function onSignal(sig: PlaybackSignal): void {
  if (sig.type === "hold") {
    running = null;
    stopAll();
    return;
  }
  runFrom(sig.at, sig.end);
}

/**
 * Play frame `frame`'s sound (a frame long, at least ~70 ms so it can be
 * heard), for stepping and scrubbing while paused. A newer frame cuts the last.
 */
export function scrubSound(frame: number): void {
  if (running || muted()) return;
  const s = sound.get();
  if (s.clips.length === 0) return;
  const c = audioContext();
  if (!c) return;
  wake(c);
  stopAll();
  const fps = Math.max(1, s.fps);
  const at = frame / fps;
  const len = Math.max(1 / fps, 0.07);
  const now = c.currentTime + 0.005;
  for (const clip of s.clips) {
    const buf = s.buffers[clip.asset];
    if (!buf) continue;
    const plan = schedule(clip, buf.duration, at, at + len);
    if (plan && plan.delay === 0) startVoice(live, buf, clip.gain, now, plan.offset, plan.length, 0.006);
  }
}

/** Follow playback and mute changes. Idempotent. */
function startSoundSync(): void {
  if (synced) return;
  synced = true;
  onPlayback(onSignal);
  let wasMuted = muted();
  let clips = sound.get().clips;
  let buffers = sound.get().buffers;
  const resume = () => {
    const at = runningAt();
    if (at !== null && running) runFrom(at, running.end);
  };
  studio.subscribe(() => {
    const m = muted();
    if (m === wasMuted) return;
    wasMuted = m;
    if (m) stopAll();
    else resume();
  });
  sound.subscribe(() => {
    const s = sound.get();
    if (s.clips === clips && s.buffers === buffers) return;
    const moved = s.clips !== clips;
    const before = buffers;
    clips = s.clips;
    buffers = s.buffers;
    // A clip moved on the Board mid-play: restart from the playhead.
    if (moved) return resume();
    // Audio finished decoding mid-play: start just those clips; the rest play on.
    const at = runningAt();
    if (at === null || !running || muted()) return;
    const fresh = s.clips.filter((c) => s.buffers[c.asset] && !before[c.asset]);
    addClips(fresh, s.buffers, at, running.end, live);
  });
}
