/**
 * Keyboard shortcuts.
 *
 * Combos are strings like `"mod+k"`, `"mod+shift+z"`, `"v"`, `"escape"`,
 * `"?"`. `mod` is Command on macOS and Ctrl elsewhere. Several alternatives:
 * `["mod+z", "ctrl+z"]`.
 *
 * Bindings are scoped. `global` bindings are active unless an exclusive scope
 * (a modal) is open; bindings in a named scope are active while that scope is
 * on the scope stack above any exclusive scope; scope `"*"` is always active.
 * Plain keys are ignored while typing in a text field unless `inputs: true`.
 *
 * ```tsx
 * useHotkeys({ v: () => setTool("select"), "mod+z": () => undo() }, { scope: "studio" });
 * ```
 */
import { useEffect, useRef } from "react";
import { isMac } from "./platform";

/** Handler; return `false` to let the event continue to other bindings. */
export type HotkeyHandler = (e: KeyboardEvent) => void | boolean;

/** Options for {@link bindHotkey} / {@link useHotkeys}. */
export interface HotkeyOptions {
  /** Scope name; default "global". "*" is always active. */
  scope?: string;
  /** Fire while focus is in a text input: true always, false never, default only for chords (mod/ctrl/alt). */
  inputs?: boolean;
  /** Call preventDefault when handled. Default true. */
  preventDefault?: boolean;
  /** Disable without unbinding. Default true. */
  enabled?: boolean;
}

/** A parsed combo. */
export interface ParsedCombo {
  key: string;
  mod: boolean;
  ctrl: boolean;
  meta: boolean;
  alt: boolean;
  shift: boolean;
}

const ALIASES: Record<string, string> = {
  esc: "escape",
  return: "enter",
  del: "delete",
  up: "arrowup",
  down: "arrowdown",
  left: "arrowleft",
  right: "arrowright",
  plus: "+",
  spacebar: "space",
  " ": "space",
  cmd: "meta",
  command: "meta",
  option: "alt",
  opt: "alt",
  control: "ctrl",
};

/** Parse `"mod+shift+k"`. */
export function parseCombo(combo: string): ParsedCombo {
  const parts = combo
    .toLowerCase()
    .split(/\+(?!$)/)
    .map((p) => ALIASES[p.trim()] ?? p.trim());
  const out: ParsedCombo = { key: "", mod: false, ctrl: false, meta: false, alt: false, shift: false };
  for (const p of parts) {
    if (p === "mod") out.mod = true;
    else if (p === "ctrl") out.ctrl = true;
    else if (p === "meta") out.meta = true;
    else if (p === "alt") out.alt = true;
    else if (p === "shift") out.shift = true;
    else out.key = p;
  }
  return out;
}

/** Normalised key names for an event (by `key` and by physical `code`). */
function eventKeys(e: KeyboardEvent): string[] {
  const k = e.key === " " ? "space" : e.key.toLowerCase();
  const keys = [k];
  if (e.code.startsWith("Key")) keys.push(e.code.slice(3).toLowerCase());
  else if (e.code.startsWith("Digit")) keys.push(e.code.slice(5));
  return keys;
}

const isSymbol = (k: string) => k.length === 1 && !/[a-z0-9]/.test(k);

/** True when the event matches the combo exactly (modifiers included). */
export function matchesCombo(e: KeyboardEvent, c: ParsedCombo): boolean {
  if (!eventKeys(e).includes(c.key)) return false;
  const wantCtrl = c.ctrl || (c.mod && !isMac);
  const wantMeta = c.meta || (c.mod && isMac);
  if (e.ctrlKey !== wantCtrl || e.metaKey !== wantMeta || e.altKey !== c.alt) return false;
  // Shifted symbols ("?", "+") imply shift; don't require it to be spelled out.
  if (!isSymbol(c.key) && e.shiftKey !== c.shift) return false;
  return true;
}

/** True when focus is in something you type into. */
export function isEditableTarget(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  if (t.isContentEditable) return true;
  if (t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement) return true;
  if (t instanceof HTMLInputElement) {
    return !["checkbox", "radio", "button", "submit", "reset", "range", "color", "file"].includes(t.type);
  }
  return t.getAttribute("role") === "textbox";
}

/* ------------------------------------------------------------ scopes */

interface ScopeEntry {
  name: string;
  exclusive: boolean;
  token: number;
}

const scopes: ScopeEntry[] = [];
let scopeToken = 0;

/** Push a scope (an exclusive scope suspends everything below it). Returns pop. */
export function pushScope(name: string, opts: { exclusive?: boolean } = {}): () => void {
  const entry: ScopeEntry = { name, exclusive: !!opts.exclusive, token: ++scopeToken };
  scopes.push(entry);
  return () => {
    const i = scopes.findIndex((s) => s.token === entry.token);
    if (i >= 0) scopes.splice(i, 1);
  };
}

function isScopeActive(scope: string): boolean {
  if (scope === "*") return true;
  for (let i = scopes.length - 1; i >= 0; i -= 1) {
    if (scopes[i].name === scope) return true;
    if (scopes[i].exclusive) return false;
  }
  return scope === "global";
}

/** React: keep a scope pushed while `active`. */
export function useHotkeyScope(name: string, active = true, opts: { exclusive?: boolean } = {}): void {
  const exclusive = !!opts.exclusive;
  useEffect(() => (active ? pushScope(name, { exclusive }) : undefined), [name, active, exclusive]);
}

/* ------------------------------------------------------------ bindings */

interface Binding {
  combos: ParsedCombo[];
  handler: HotkeyHandler;
  scope: string;
  /** true: always in inputs; false: never; undefined: only chords (mod/ctrl/alt). */
  inputs: boolean | undefined;
  preventDefault: boolean;
  enabled: boolean;
  seq: number;
}

const bindings: Binding[] = [];
let bindSeq = 0;
let listening = false;

function onKeyDown(e: KeyboardEvent): void {
  if (e.defaultPrevented || e.isComposing) return;
  const editable = isEditableTarget(e.target);
  // Newest binding first, so a focused panel can override a global key.
  for (let i = bindings.length - 1; i >= 0; i -= 1) {
    const b = bindings[i];
    if (!b.enabled || !isScopeActive(b.scope)) continue;
    const combo = b.combos.find((c) => matchesCombo(e, c));
    if (!combo) continue;
    const hasChord = combo.mod || combo.ctrl || combo.meta || combo.alt;
    if (editable && !(b.inputs === true || (b.inputs === undefined && hasChord))) continue;
    const r = b.handler(e);
    if (r === false) continue;
    if (b.preventDefault) e.preventDefault();
    return;
  }
}

function ensureListener(): void {
  if (listening || typeof window === "undefined") return;
  window.addEventListener("keydown", onKeyDown);
  listening = true;
}

/** Bind one or more combos. Returns an unbind function. */
export function bindHotkey(combo: string | string[], handler: HotkeyHandler, opts: HotkeyOptions = {}): () => void {
  ensureListener();
  const b: Binding = {
    combos: (Array.isArray(combo) ? combo : [combo]).map(parseCombo),
    handler,
    scope: opts.scope ?? "global",
    inputs: opts.inputs,
    preventDefault: opts.preventDefault ?? true,
    enabled: opts.enabled ?? true,
    seq: ++bindSeq,
  };
  bindings.push(b);
  return () => {
    const i = bindings.findIndex((x) => x.seq === b.seq);
    if (i >= 0) bindings.splice(i, 1);
  };
}

/**
 * React: bind a map of combo → handler for the component's lifetime. Handlers
 * may change every render; the binding always calls the latest one.
 */
export function useHotkeys(map: Record<string, HotkeyHandler>, opts: HotkeyOptions = {}): void {
  const ref = useRef(map);
  ref.current = map;
  const combos = Object.keys(map).join("|");
  const { scope, inputs, preventDefault, enabled } = opts;
  useEffect(() => {
    if (enabled === false) return undefined;
    const offs = combos
      .split("|")
      .filter(Boolean)
      .map((c) => bindHotkey(c, (e) => ref.current[c]?.(e), { scope, inputs, preventDefault }));
    return () => offs.forEach((off) => off());
  }, [combos, scope, inputs, preventDefault, enabled]);
}

/* ------------------------------------------------------------ display */

const MAC_GLYPHS: Record<string, string> = {
  mod: "⌘",
  meta: "⌘",
  ctrl: "⌃",
  alt: "⌥",
  shift: "⇧",
  enter: "↩",
  escape: "Esc",
  backspace: "⌫",
  delete: "⌦",
  tab: "⇥",
  arrowup: "↑",
  arrowdown: "↓",
  arrowleft: "←",
  arrowright: "→",
  space: "Space",
};

const PC_NAMES: Record<string, string> = {
  mod: "Ctrl",
  ctrl: "Ctrl",
  meta: "Win",
  alt: "Alt",
  shift: "Shift",
  enter: "Enter",
  escape: "Esc",
  backspace: "Backspace",
  delete: "Del",
  tab: "Tab",
  arrowup: "↑",
  arrowdown: "↓",
  arrowleft: "←",
  arrowright: "→",
  space: "Space",
};

/** Keys of a combo for display (`["⌘", "K"]` on macOS, `["Ctrl", "K"]` elsewhere). */
export function comboKeys(combo: string): string[] {
  const c = parseCombo(combo);
  const names = isMac ? MAC_GLYPHS : PC_NAMES;
  const out: string[] = [];
  if (c.ctrl) out.push(names.ctrl);
  if (c.alt) out.push(names.alt);
  if (c.shift) out.push(names.shift);
  if (c.mod) out.push(names.mod);
  if (c.meta) out.push(names.meta);
  const key = names[c.key] ?? (c.key.length === 1 ? c.key.toUpperCase() : c.key.charAt(0).toUpperCase() + c.key.slice(1));
  out.push(key);
  return out;
}

/** A combo as one string: "⌘K" on macOS, "Ctrl+K" elsewhere. */
export function formatCombo(combo: string): string {
  return comboKeys(combo).join(isMac ? "" : "+");
}
