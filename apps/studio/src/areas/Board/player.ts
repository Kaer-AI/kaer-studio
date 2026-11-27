/**
 * Film preview playback: every shot in film order at the film fps, frames
 * fetched ahead of the playhead (`GET /api/frames`, per shot, in chunks),
 * the film's audio played in step (./FilmPreview.tsx draws it). Like shot
 * playback, the clock drops frames rather than drifting and holds while it
 * waits for frames; the sound holds with it.
 */
import { getFrames } from "../../lib/api";
import { addClips, decode, playClips, stopVoices, type Voices } from "../Studio/timeline/audio";
import { filmFramesOf, locate, ownFrames, type FilmPlan } from "./filmPlay";

/** Shot frames per `/api/frames` request. */
const CHUNK = 24;
/** Film frames fetched ahead of the playhead. */
const AHEAD = 72;
/** Film frames kept behind the playhead (stepping back stays instant). */
const BEHIND = 48;
/** Failed requests in a row that stop playback. */
const MAX_FAILS = 3;

/** What the preview shows. */
export interface PlayerView {
  frame: number;
  playing: boolean;
  /** Waiting for the frame on screen to arrive. */
  waiting: boolean;
  /** The frame's SVG (null until it arrives). */
  svg: string | null;
  /** Why playback stopped, when it failed. */
  error: string | null;
  /** Audio clips still decoding. */
  decoding: number;
}

export class FilmPlayer {
  private view: PlayerView = { frame: 0, playing: false, waiting: false, svg: null, error: null, decoding: 0 };
  private readonly listeners = new Set<() => void>();
  /** Film frame → SVG. */
  private cache = new Map<number, string>();
  /** `shot#chunk` requests in flight. */
  private readonly inflight = new Set<string>();
  private fails = 0;
  /** Bumped when frames go stale (a shot changed) so late answers are dropped. */
  private epoch = 0;
  private buffers: Record<string, AudioBuffer> = {};
  private readonly voices: Voices = new Set();
  private muted = false;
  private raf = 0;
  private t0 = 0;
  private startFrame = 0;
  private stalled = false;
  /** The frame playback waits for while stalled; time resumes from it when it lands. */
  private waitFor = 0;
  private disposed = false;

  constructor(
    private readonly project: string,
    readonly plan: FilmPlan,
  ) {
    const assets = [...new Set(plan.clips.map((c) => c.asset))];
    this.patch({ decoding: assets.length });
    for (const hash of assets) {
      decode(project, hash)
        .then((buf) => {
          if (this.disposed) return;
          this.buffers = { ...this.buffers, [hash]: buf };
          // Decoded mid-play: start this asset's clips where the playhead is; the rest play on.
          if (this.view.playing && !this.stalled && !this.muted) {
            addClips(this.plan.clips.filter((c) => c.asset === hash), this.buffers, this.clockSeconds(), this.plan.total / this.plan.fps, this.voices);
          }
        })
        .catch(() => undefined)
        .finally(() => {
          if (!this.disposed) this.patch({ decoding: Math.max(0, this.view.decoding - 1) });
        });
    }
    // Frames are fetched by the first seek or play (wherever the preview opens).
  }

  get(): PlayerView {
    return this.view;
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => {
      this.listeners.delete(fn);
    };
  }

  private patch(p: Partial<PlayerView>): void {
    const next = { ...this.view, ...p };
    if ((Object.keys(p) as (keyof PlayerView)[]).every((k) => next[k] === this.view[k])) return;
    this.view = next;
    for (const fn of this.listeners) fn();
  }

  /* -------------------------------------------------------------- frames */

  /** Fetch the chunk holding film frame `frame` unless it is cached or on its way. */
  private ensure(frame: number): void {
    const { plan } = this;
    if (this.disposed || frame < 0 || frame >= plan.total || this.cache.has(frame)) return;
    const at = locate(plan.shots, frame, plan.fps);
    if (!at) return;
    const shot = plan.shots[at.index];
    const from = Math.floor(at.local / CHUNK) * CHUNK;
    const to = Math.min(ownFrames(shot, plan.fps) - 1, from + CHUNK - 1);
    const key = `${shot.id}#${from}`;
    if (this.inflight.has(key)) return;
    this.inflight.add(key);
    const epoch = this.epoch;
    getFrames(this.project, shot.id, from, to)
      .then((svgs) => {
        if (this.disposed || epoch !== this.epoch) return;
        this.fails = 0;
        for (const { film, local } of filmFramesOf(shot, plan.fps, from, to)) {
          const svg = svgs[local - from];
          if (typeof svg === "string" && svg) this.cache.set(film, svg);
        }
        this.trim();
        if (this.cache.has(this.view.frame)) this.patch({ svg: this.cache.get(this.view.frame) ?? null, waiting: this.view.playing && this.stalled });
      })
      .catch((err: unknown) => {
        if (this.disposed || epoch !== this.epoch) return;
        this.fails += 1;
        if (this.fails >= MAX_FAILS) {
          this.pause();
          this.patch({ error: err instanceof Error && err.message ? err.message : "Frames could not be loaded" });
        }
      })
      .finally(() => {
        this.inflight.delete(key);
      });
  }

  /** Fetch around the playhead: the frame, then ahead. */
  private prefetch(frame: number): void {
    this.ensure(frame);
    for (let f = frame + CHUNK / 2; f <= frame + AHEAD; f += CHUNK / 2) this.ensure(Math.min(this.plan.total - 1, f));
  }

  private trim(): void {
    if (this.cache.size <= AHEAD + BEHIND + CHUNK * 2) return;
    const here = this.view.frame;
    for (const f of [...this.cache.keys()]) if (f < here - BEHIND || f > here + AHEAD + CHUNK) this.cache.delete(f);
  }

  /** Drop a shot's frames (it changed); the frame on screen refetches. */
  invalidate(shotId: string): void {
    const shot = this.plan.shots.find((s) => s.id === shotId);
    if (!shot) return;
    this.epoch += 1;
    this.inflight.clear();
    for (let f = shot.start; f < shot.start + shot.frames; f += 1) this.cache.delete(f);
    this.prefetch(this.view.frame);
  }

  /* -------------------------------------------------------------- sound */

  private clockSeconds(): number {
    return (this.startFrame + ((performance.now() - this.t0) * this.plan.fps) / 1000) / this.plan.fps;
  }

  private runSound(at: number): void {
    if (this.muted) {
      stopVoices(this.voices);
      return;
    }
    playClips(this.plan.clips, this.buffers, at, this.plan.total / this.plan.fps, this.voices);
  }

  setMuted(muted: boolean): void {
    this.muted = muted;
    if (muted) stopVoices(this.voices);
    else if (this.view.playing && !this.stalled) this.runSound(this.clockSeconds());
  }

  /* -------------------------------------------------------------- clock */

  private show(frame: number): void {
    this.patch({ frame, svg: this.cache.get(frame) ?? null });
  }

  private readonly tick = (now: number): void => {
    this.raf = 0;
    if (!this.view.playing || this.disposed) return;
    const { plan } = this;
    if (this.stalled) {
      // Hold the frame on screen until the one playback needs lands; resuming
      // on any cached frame would flip between hold and run every frame.
      if (!this.cache.has(this.waitFor)) {
        this.prefetch(this.waitFor);
        this.raf = requestAnimationFrame(this.tick);
        return;
      }
      this.stalled = false;
      this.startFrame = this.waitFor;
      this.t0 = now;
      this.runSound(this.waitFor / plan.fps);
      this.patch({ waiting: false });
    }
    const clock = this.startFrame + Math.floor(((now - this.t0) * plan.fps) / 1000);
    if (clock >= plan.total) {
      this.show(plan.total - 1);
      this.pause();
      return;
    }
    if (!this.cache.has(clock)) {
      // Waiting: hold the frame on screen; time resumes from `clock` when it lands.
      this.prefetch(clock);
      this.hold(clock);
    } else {
      if (clock !== this.view.frame) this.show(clock);
      this.prefetch(clock);
    }
    this.raf = requestAnimationFrame(this.tick);
  };

  /** Stop the clock and the sound until `frame` arrives. */
  private hold(frame: number): void {
    this.waitFor = frame;
    if (this.stalled) return;
    this.stalled = true;
    stopVoices(this.voices);
    this.patch({ waiting: true });
  }

  play(): void {
    if (this.disposed || this.plan.total === 0) return;
    const from = this.view.frame >= this.plan.total - 1 ? 0 : this.view.frame;
    this.fails = 0;
    this.patch({ error: null, playing: true });
    this.show(from);
    this.prefetch(from);
    this.startFrame = from;
    this.t0 = performance.now();
    this.stalled = false;
    if (this.cache.has(from)) {
      this.patch({ waiting: false });
      this.runSound(from / this.plan.fps);
    } else this.hold(from);
    if (!this.raf) this.raf = requestAnimationFrame(this.tick);
  }

  pause(): void {
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.stalled = false;
    stopVoices(this.voices);
    this.patch({ playing: false, waiting: false });
  }

  toggle(): void {
    if (this.view.playing) this.pause();
    else this.play();
  }

  /** Jump to film frame `frame` (playing on from there when playing). */
  seek(frame: number): void {
    if (this.disposed) return;
    const f = Math.max(0, Math.min(this.plan.total - 1, Math.round(frame)));
    this.show(f);
    this.prefetch(f);
    if (!this.view.playing) return;
    this.startFrame = f;
    this.t0 = performance.now();
    if (this.cache.has(f)) {
      this.stalled = false;
      this.patch({ waiting: false });
      this.runSound(f / this.plan.fps);
    } else this.hold(f);
  }

  step(delta: number): void {
    this.pause();
    this.seek(this.view.frame + delta);
  }

  dispose(): void {
    this.pause();
    this.disposed = true;
    this.listeners.clear();
    this.cache.clear();
  }
}
