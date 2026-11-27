/**
 * Motion presets for people (the Timeline's Add motion menu): which of the
 * engine's `animate` presets fit the selected layers (or the camera when none
 * is selected), and the `animate` items one choice sends. Pure: the menu and
 * its tests share it.
 *
 * Each choice starts at the playhead and runs for the preset's own length
 * (half a second for a fade in, to the end of the shot for a loop), or over
 * the loop range when one is set. Exits (Fade out, Slide out) instead finish
 * on the last frame: the shot's last half second (second for a slide), or the
 * whole loop range. Slides move a layer in from (or out past) the nearer side
 * edge of the frame, measured from its frame-space bounds. Lip sync instead follows a line of dialogue
 * timed on the Board (a subtitle cue in the shot). One call adds the keys for
 * every selected layer, so one ⌘Z removes them all.
 */
import type { NodeGeom } from "../../../lib/api";
import { celsOf } from "../layers/cels";
import type { SceneDoc, SceneNode } from "../state";
import { playBounds, type PlayRange } from "./range";
import type { ShotCue } from "./soundMath";

export type Strength = "subtle" | "normal" | "strong";

export const STRENGTHS: { value: Strength; label: string }[] = [
  { value: "subtle", label: "Subtle" },
  { value: "normal", label: "Normal" },
  { value: "strong", label: "Strong" },
];

/** How long a choice runs when no loop range is set (a cue: its own frames). */
type Span =
  | { kind: "secs"; secs: number }
  /** The last `secs` of the shot (an exit), whatever the playhead. */
  | { kind: "tail"; secs: number }
  | { kind: "rest" }
  | { kind: "text" }
  /** A line timed on the Board (subtitle cue): its own frames. */
  | { kind: "cue"; start: number; end: number; text: string }
  /** A line from the shot's dialogue notes: from the playhead (or over the loop range), as long as it takes to say. */
  | { kind: "line"; text: string };

export interface MotionChoice {
  /** Stable id (menu key, tests). */
  id: string;
  /** Engine preset name. */
  preset: string;
  label: string;
  section: string;
  span: Span;
  /** Fewest frames from start to end the preset accepts (engine `frames(min_len)`). */
  minLen: number;
}

const FADE: Span = { kind: "secs", secs: 0.5 };

const NODE_CHOICES: MotionChoice[] = [
  { id: "fade_in", preset: "fade_in", label: "Fade in", section: "Enter and exit", span: FADE, minLen: 1 },
  { id: "fade_out", preset: "fade_out", label: "Fade out", section: "Enter and exit", span: { kind: "tail", secs: 0.5 }, minLen: 1 },
  { id: "pop", preset: "pop", label: "Pop in", section: "Enter and exit", span: { kind: "secs", secs: 1 / 3 }, minLen: 2 },
  { id: "slide_in", preset: "move", label: "Slide in", section: "Enter and exit", span: { kind: "secs", secs: 1 }, minLen: 2 },
  { id: "slide_out", preset: "move", label: "Slide out", section: "Enter and exit", span: { kind: "tail", secs: 1 }, minLen: 2 },
  { id: "bob", preset: "bob", label: "Bob", section: "Loops", span: { kind: "rest" }, minLen: 2 },
  { id: "shake", preset: "shake", label: "Shake", section: "Loops", span: FADE, minLen: 2 },
  { id: "spin", preset: "spin", label: "Spin", section: "Loops", span: { kind: "rest" }, minLen: 1 },
  { id: "cels", preset: "cycle", label: "Play drawings on twos", section: "Drawings", span: { kind: "rest" }, minLen: 0 },
  { id: "poses", preset: "cycle", label: "Cycle poses", section: "Poses", span: { kind: "rest" }, minLen: 0 },
  { id: "blink", preset: "blink", label: "Blink", section: "Poses", span: { kind: "rest" }, minLen: 5 },
  { id: "lipsync", preset: "lipsync", label: "Lip sync", section: "Poses", span: { kind: "rest" }, minLen: 4 },
  { id: "typewriter", preset: "typewriter", label: "Typewriter", section: "Text", span: { kind: "text" }, minLen: 1 },
];

const CAMERA_CHOICES: MotionChoice[] = [
  { id: "zoom_in", preset: "zoom", label: "Zoom in", section: "Camera moves", span: { kind: "rest" }, minLen: 1 },
  { id: "zoom_out", preset: "zoom", label: "Zoom out", section: "Camera moves", span: { kind: "rest" }, minLen: 1 },
  { id: "drift", preset: "bob", label: "Handheld drift", section: "Camera moves", span: { kind: "rest" }, minLen: 2 },
  { id: "camera_shake", preset: "shake", label: "Shake", section: "Camera moves", span: FADE, minLen: 2 },
];

const AMPLITUDE: Record<string, Record<Strength, number>> = {
  bob: { subtle: 3, normal: 6, strong: 14 },
  shake: { subtle: 5, normal: 10, strong: 22 },
  drift: { subtle: 4, normal: 8, strong: 16 },
  camera_shake: { subtle: 6, normal: 12, strong: 26 },
};
const ZOOM: Record<Strength, number> = { subtle: 1.1, normal: 1.25, strong: 1.5 };
const TURNS: Record<Strength, number> = { subtle: 0.5, normal: 1, strong: 2 };

/** Names of a group's children (a switch group shows one of them). */
function childNames(doc: SceneDoc, node: SceneNode): string[] {
  return (node.children ?? []).map((c) => doc.nodes[c]?.name ?? "").filter(Boolean);
}

/** Why `choice` does not fit `node` (null when it does). */
function unfit(choice: MotionChoice, doc: SceneDoc, node: SceneNode): string | null {
  // Lip sync rows are "lipsync:<cue>".
  switch (choice.id.split(":")[0]) {
    case "cels":
      return node.type === "paint" && celsOf(node).length >= 2 ? null : "paint layers with 2+ drawings";
    case "poses":
      return node.type === "group" && (node.children?.length ?? 0) >= 2 ? null : "groups of 2+ poses";
    case "blink": {
      const names = node.type === "group" ? childNames(doc, node) : [];
      return names.includes("open") && names.includes("closed") ? null : "a group with open and closed layers";
    }
    case "typewriter":
      return node.type === "text" ? null : "text layers";
    case "lipsync": {
      const names = node.type === "group" ? childNames(doc, node) : [];
      return ["closed", "half", "open"].every((n) => names.includes(n)) ? null : "a group with closed, half and open mouths";
    }
    case "slide_in":
    case "slide_out":
      return doc.tracks.some((t) => t.target === node.id && (t.prop === "x" || t.prop === "y")) ? "layers that are not moving yet" : null;
    default:
      return null;
  }
}

export interface MotionTarget {
  /** Selected layers that exist in the scene; empty = the camera. */
  ids: string[];
  /** "Moon", "3 layers" or "Camera". */
  label: string;
}

export function motionTarget(doc: SceneDoc, selection: readonly string[]): MotionTarget {
  const ids = selection.filter((id) => !!doc.nodes[id]);
  if (ids.length === 0) return { ids, label: "Camera" };
  if (ids.length === 1) return { ids, label: doc.nodes[ids[0]].name || ids[0] };
  return { ids, label: `${ids.length} layers` };
}

/** Frames a choice runs over: the loop range, else the playhead plus the preset's own length. */
export interface MotionSpan {
  start: number;
  /** Null: the engine's default end for the preset. */
  end: number | null;
}

/** The loop range of the open scene when one is set, else the playhead with each preset's own length. */
export function motionSpan(range: PlayRange | null | undefined, key: string | null, duration: number, frame: number): MotionSpan {
  const b = playBounds(range, key, duration);
  return b.ranged ? { start: b.from, end: b.to } : { start: Math.max(0, Math.round(frame)), end: null };
}

/** A persisted strength, checked. */
export function strengthOf(v: unknown): Strength {
  return v === "subtle" || v === "strong" ? v : "normal";
}

/** The first frame a choice starts on: a cue's own, an exit's tail when no range is set, else the span's. */
export function spanStart(choice: MotionChoice, span: MotionSpan, doc: SceneDoc): number {
  if (choice.span.kind === "cue") return choice.span.start;
  if (choice.span.kind === "tail" && span.end === null) {
    const last = Math.max(0, doc.duration - 1);
    return Math.max(0, last - Math.max(1, Math.round(Math.max(1, doc.fps || 24) * choice.span.secs)));
  }
  return span.start;
}

/** The last frame a choice reaches (for hints and the room check). */
export function spanEnd(choice: MotionChoice, span: MotionSpan, doc: SceneDoc): number {
  const last = Math.max(0, doc.duration - 1);
  if (choice.span.kind === "cue") return Math.min(choice.span.end, last);
  if (span.end !== null) return Math.min(span.end, last);
  const fps = Math.max(1, doc.fps || 24);
  switch (choice.span.kind) {
    case "secs":
      return Math.min(last, span.start + Math.max(1, Math.round(fps * choice.span.secs)));
    case "tail":
    case "rest":
    case "text":
    case "line":
      return last;
  }
}

export interface MotionRow {
  choice: MotionChoice;
  /** "½ s", "to end", "12–36". */
  hint: string;
  /** Why it cannot run, shown in its place ("needs 3+ frames"); null when it can. */
  disabled: string | null;
}

export interface MotionSection {
  label: string;
  rows: MotionRow[];
}

function secsLabel(secs: number): string {
  return secs === 0.5 ? "½ s" : secs < 0.5 ? "⅓ s" : `${secs} s`;
}

function lengthHint(choice: MotionChoice, span: MotionSpan): string {
  if (choice.span.kind === "cue") return `${choice.span.start}–${choice.span.end}`;
  if (span.end !== null) return `${span.start}–${span.end}`;
  switch (choice.span.kind) {
    case "secs":
      return secsLabel(choice.span.secs);
    case "tail":
      return `last ${secsLabel(choice.span.secs)}`;
    case "rest":
      return "to end";
    case "text":
      return "per letter";
    case "line":
      return "as spoken";
  }
}

/**
 * The menu's sections for `target`: every choice that fits at least one of
 * the selected layers (all of them for the camera), disabled with a reason
 * when the span has no room for it.
 */
export function motionSections(doc: SceneDoc, target: MotionTarget, span: MotionSpan, cues: readonly ShotCue[] = []): MotionSection[] {
  const nodes = target.ids.map((id) => doc.nodes[id]);
  const fitting = nodes.length === 0 ? CAMERA_CHOICES : NODE_CHOICES.filter((c) => nodes.some((n) => unfit(c, doc, n) === null));
  const choices = fitting.flatMap((c) => (c.id === "lipsync" ? lipsyncChoices(c, doc, cues) : [c]));
  const sections: MotionSection[] = [];
  for (const choice of choices) {
    const start = spanStart(choice, span, doc);
    const room = spanEnd(choice, span, doc) - start;
    const noCue = choice.id === "lipsync";
    const disabled =
      doc.kind !== "shot"
        ? "needs a shot"
        : noCue
          ? "needs dialogue on the Board"
          : start > doc.duration - 1
            ? "past the end"
            : room < choice.minLen
              ? `needs ${choice.minLen + 1}+ frames`
              : null;
    const row: MotionRow = { choice, hint: lengthHint(choice, span), disabled };
    const at = sections.find((s) => s.label === choice.section);
    if (at) at.rows.push(row);
    else sections.push({ label: choice.section, rows: [row] });
  }
  return sections;
}

/** Longest line shown in a menu row before it is cut with "…". */
const CUE_CHARS = 24;

const clean = (t: string) => t.replace(/\s+/g, " ").trim();
const shorten = (t: string) => (t.length > CUE_CHARS ? `${t.slice(0, CUE_CHARS - 1).trimEnd()}…` : t);

/**
 * The spoken lines of a shot's dialogue notes (the Board's Dialogue field):
 * one per line, without a leading "Name:" speaker or stage directions in
 * brackets.
 */
export function dialogueLines(doc: SceneDoc): string[] {
  const raw = doc.shot?.dialogue;
  if (typeof raw !== "string") return [];
  return raw
    .split(/\n+/)
    .map((l) => clean(l.replace(/^\s*[^:]{1,32}:\s+/, "").replace(/[([][^)\]]*[)\]]/g, "")))
    .filter((l) => /[\p{L}\p{N}]/u.test(l));
}

/**
 * One Lip sync row per line of dialogue: lines timed on the Board (subtitle
 * cues, shot seconds → frames) at their frames, then the shot's dialogue
 * notes not timed yet, from the playhead. The bare choice (shown disabled)
 * when the shot has none.
 */
function lipsyncChoices(base: MotionChoice, doc: SceneDoc, cues: readonly ShotCue[]): MotionChoice[] {
  const fps = Math.max(1, doc.fps || 24);
  const last = Math.max(0, doc.duration - 1);
  const timed: MotionChoice[] = [];
  cues.forEach((c, i) => {
    const text = clean(c.text);
    if (!text) return;
    const start = Math.max(0, Math.min(last, Math.round(c.from * fps)));
    const end = Math.max(start, Math.min(last, Math.round(c.to * fps) - 1));
    timed.push({ ...base, id: `lipsync:cue-${i}`, label: `Lip sync “${shorten(text)}”`, span: { kind: "cue", start, end, text } });
  });
  const said = new Set(timed.map((c) => (c.span.kind === "cue" ? c.span.text.toLowerCase() : "")));
  const notes = dialogueLines(doc)
    .filter((text) => !said.has(text.toLowerCase()))
    .map((text, i): MotionChoice => ({ ...base, id: `lipsync:line-${i}`, label: `Lip sync “${shorten(text)}”`, span: { kind: "line", text } }));
  const rows = [...timed, ...notes];
  return rows.length > 0 ? rows : [base];
}

/** Gap (frame px) left between a slid-off layer and the frame edge. */
const SLIDE_MARGIN = 24;

/**
 * Where a layer slides from (in) or to (out): its own x/y moved so its
 * frame-space bounds clear the nearer side edge, converted into its parent's
 * space with the inverse of the parent transform. Null without geometry.
 */
function slideItem(choice: MotionChoice, doc: SceneDoc, n: SceneNode, g: NodeGeom | undefined, frames: Record<string, number>): Record<string, unknown> | null {
  if (!g) return null;
  const [bx, , bw] = g.bounds;
  const [a, b, c, d] = g.parent_ctm;
  const det = a * d - b * c;
  if (!Number.isFinite(det) || Math.abs(det) < 1e-9) return null;
  const left = bx + bw / 2 < doc.width / 2;
  const dx = left ? -(bx + bw) - SLIDE_MARGIN : doc.width - bx + SLIDE_MARGIN;
  // Inverse of the linear part [a c; b d] applied to (dx, 0).
  const px = (d * dx) / det;
  const py = (-b * dx) / det;
  const x = typeof n.x === "number" ? n.x : 0;
  const y = typeof n.y === "number" ? n.y : 0;
  const home = [round(x), round(y)];
  const off = [round(x + px), round(y + py)];
  const inward = choice.id === "slide_in";
  return { preset: "move", target: n.id, from: inward ? off : home, to: inward ? home : off, ease: inward ? "ease-out" : "ease-in", ...frames };
}

/**
 * Frames whose node geometry a slide needs (both ends: text that types on or a
 * scale key can change a layer's size mid-span), or [] for other choices.
 */
export function slideFrames(choice: MotionChoice, span: MotionSpan, doc: SceneDoc): number[] {
  if (choice.id !== "slide_in" && choice.id !== "slide_out") return [];
  return [...new Set([spanStart(choice, span, doc), spanEnd(choice, span, doc)])];
}

/** Per-node union of bounds across views (matrices from the first view holding the node). */
export function unionGeom(views: readonly Readonly<Record<string, NodeGeom>>[]): Record<string, NodeGeom> {
  const out: Record<string, NodeGeom> = {};
  for (const view of views) {
    for (const [id, g] of Object.entries(view)) {
      const had = out[id];
      if (!had) {
        out[id] = { ...g, bounds: [...g.bounds] };
        continue;
      }
      const [ax, ay, aw, ah] = had.bounds;
      const [bx, by, bw, bh] = g.bounds;
      const x0 = Math.min(ax, bx);
      const y0 = Math.min(ay, by);
      had.bounds = [x0, y0, Math.max(ax + aw, bx + bw) - x0, Math.max(ay + ah, by + bh) - y0];
    }
  }
  return out;
}

/**
 * The `animate` items for `choice` on `target` (one per layer it fits; the
 * camera when none is selected). `geom` (node geometry over the span, see
 * `slideFrames`) places slides.
 */
export function motionItems(
  choice: MotionChoice,
  doc: SceneDoc,
  target: MotionTarget,
  span: MotionSpan,
  strength: Strength,
  geom: Readonly<Record<string, NodeGeom>> = {},
): Record<string, unknown>[] {
  const frames: Record<string, number> =
    span.end !== null
      ? { start: span.start, end: span.end }
      : choice.span.kind === "tail"
        ? { start: spanStart(choice, span, doc), end: Math.max(0, doc.duration - 1) }
        : { start: span.start };
  const nodes = target.ids.map((id) => doc.nodes[id]).filter((n) => unfit(choice, doc, n) === null);
  if (target.ids.length === 0) {
    const zoom = doc.camera?.zoom || 1;
    switch (choice.id) {
      case "zoom_in":
        return [{ preset: "zoom", to: round(zoom * ZOOM[strength]), ...frames }];
      case "zoom_out":
        return [{ preset: "zoom", to: round(zoom / ZOOM[strength]), ...frames }];
      case "drift":
        return [{ preset: "bob", target: "camera", amplitude: AMPLITUDE.drift[strength], period: Math.max(4, Math.round((doc.fps || 24) * 2)), ...frames }];
      case "camera_shake":
        return [{ preset: "shake", target: "camera", amplitude: AMPLITUDE.camera_shake[strength], ...frames }];
      default:
        return [];
    }
  }
  if (choice.span.kind === "cue") {
    const { start, end, text } = choice.span;
    return nodes.map((n) => ({ preset: "lipsync", target: n.id, text, start, end }));
  }
  if (choice.span.kind === "line") {
    const text = choice.span.text;
    return nodes.map((n) => ({ preset: "lipsync", target: n.id, text, ...frames }));
  }
  if (choice.id === "slide_in" || choice.id === "slide_out") {
    // Slides end where the span ends: `move` defaults to half a second otherwise.
    const end = spanEnd(choice, span, doc);
    return nodes.flatMap((n): Record<string, unknown>[] => {
      const item = slideItem(choice, doc, n, geom[n.id], { ...frames, end });
      return item ? [item] : [];
    });
  }
  return nodes.map((n) => {
    const item: Record<string, unknown> = { preset: choice.preset, target: n.id, ...frames };
    switch (choice.id) {
      case "bob":
      case "shake":
        item.amplitude = AMPLITUDE[choice.id][strength];
        break;
      case "spin":
        item.turns = TURNS[strength];
        break;
      case "cels":
        item.prop = "cel";
        item.every = 2;
        break;
      case "poses":
        item.prop = "switch";
        item.every = Math.max(2, Math.round((doc.fps || 24) / 4));
        break;
    }
    return item;
  });
}

/** History message for a choice: "Fade in Moon", "Bob 3 layers", "Camera zoom in". */
export function motionMessage(choice: MotionChoice, target: MotionTarget): string {
  if (target.ids.length === 0) return `Camera ${choice.label.toLowerCase()}`;
  return `${choice.label} · ${target.label}`;
}

function round(v: number): number {
  return Math.round(v * 1000) / 1000;
}

/**
 * An `animate` warning without the request bookkeeping a person does not need:
 * "items[0]: …", or a folded "3 entries (items[0] … items[2]): …" with its "(×3)".
 */
export function motionWarning(w: string): string {
  return w
    .replace(/^items\[\d+\]:\s*/, "")
    .replace(/^\d[\d,]* entries \([^)]*\):\s*/, "")
    .replace(/\s*\((?:×\d[\d,]*|\d[\d,]* in all)\)$/, "");
}
