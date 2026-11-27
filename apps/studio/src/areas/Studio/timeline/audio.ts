/**
 * Sound in the browser, shared by the shot's sound strip (./sound.ts) and the
 * Board's film preview: one AudioContext, assets decoded once (fetched with
 * the session's auth), and sets of voices started and stopped together.
 */
import { getAssetBytes } from "../../../lib/api";
import { schedule, type ShotClip } from "./soundMath";

let ctx: AudioContext | null = null;

/** The page's audio context (created on first use; resumed by whoever plays). */
export function audioContext(): AudioContext | null {
  if (ctx) return ctx;
  const C = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!C) return null;
  ctx = new C({ latencyHint: "interactive" });
  return ctx;
}

/** Decoded assets kept (a few minutes of stereo audio is tens of MB). */
const DECODED_MAX = 8;
const decoded = new Map<string, Promise<AudioBuffer>>();

/** Decode an asset once (fetched with the session's auth); failures are not cached. */
export function decode(project: string, hash: string): Promise<AudioBuffer> {
  const key = `${project}/${hash}`;
  const hit = decoded.get(key);
  if (hit) {
    decoded.delete(key);
    decoded.set(key, hit);
    return hit;
  }
  const p = getAssetBytes(project, hash).then((bytes) => {
    // An offline context decodes without an audio device or a user gesture.
    const off = new OfflineAudioContext(1, 1, 44100);
    return off.decodeAudioData(bytes);
  });
  decoded.set(key, p);
  p.catch(() => {
    if (decoded.get(key) === p) decoded.delete(key);
  });
  while (decoded.size > DECODED_MAX) decoded.delete(decoded.keys().next().value as string);
  return p;
}

/** A set of sources played and stopped together (the shot's, the film preview's). */
export type Voices = Set<AudioScheduledSourceNode>;

/** Stop every source in `voices`. */
export function stopVoices(voices: Voices): void {
  for (const s of voices) {
    try {
      s.stop();
    } catch {
      /* already stopped */
    }
    s.disconnect();
  }
  voices.clear();
}

/** Make sure the context runs (it starts suspended, and WebKit interrupts it after a call or backgrounding). */
export function wake(c: AudioContext): void {
  if (c.state !== "running" && c.state !== "closed") c.resume().catch(() => undefined);
}

/**
 * Play `clips` (times on their own timeline, in seconds) from `at` up to
 * `end` into `voices`, stopping what those voices were playing. Clips whose
 * audio is not decoded yet are skipped.
 */
export function playClips(clips: readonly ShotClip[], buffers: Readonly<Record<string, AudioBuffer>>, at: number, end: number, voices: Voices): void {
  stopVoices(voices);
  addClips(clips, buffers, at, end, voices);
}

/**
 * Like {@link playClips} without stopping anything: for clips whose audio
 * just finished decoding while the others play on.
 */
export function addClips(clips: readonly ShotClip[], buffers: Readonly<Record<string, AudioBuffer>>, at: number, end: number, voices: Voices): void {
  if (clips.length === 0) return;
  const c = audioContext();
  if (!c) return;
  wake(c);
  const now = c.currentTime + 0.01;
  for (const clip of clips) {
    const buf = buffers[clip.asset];
    if (!buf) continue;
    const plan = schedule(clip, buf.duration, at, end);
    if (plan) startVoice(voices, buf, clip.gain, now + plan.delay, plan.offset, plan.length);
  }
}

/**
 * Start `buf` at context time `when` from `offset` for `length` seconds into
 * `voices` (`fade` > 0 ramps the gain in and out, for short snippets).
 */
export function startVoice(voices: Voices, buf: AudioBuffer, gain: number, when: number, offset: number, length: number, fade = 0): AudioScheduledSourceNode | null {
  const c = audioContext();
  if (!c || length <= 0) return null;
  const src = c.createBufferSource();
  src.buffer = buf;
  const g = c.createGain();
  if (fade > 0) {
    // Short fades keep a frame-long snippet from clicking.
    g.gain.setValueAtTime(0, when);
    g.gain.linearRampToValueAtTime(gain, when + fade);
    g.gain.setValueAtTime(gain, Math.max(when + fade, when + length - fade));
    g.gain.linearRampToValueAtTime(0, when + length);
  } else g.gain.value = gain;
  src.connect(g).connect(c.destination);
  src.start(when, Math.max(0, offset), length);
  voices.add(src);
  src.onended = () => {
    voices.delete(src);
    src.disconnect();
    g.disconnect();
  };
  return src;
}
