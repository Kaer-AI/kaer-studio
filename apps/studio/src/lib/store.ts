/**
 * Tiny typed external store (useSyncExternalStore) + the app store.
 *
 * ```ts
 * const projects = useApp((s) => s.server.projects);
 * setTheme("dark");
 * toast("Exported shot-01.mp4", { tone: "ok" });
 * ```
 *
 * Server state mirrors `/api/state` and is kept fresh by lib/sync.ts. UI state
 * is per device; theme, tool and panel sizes persist in localStorage.
 */
import { useCallback, useRef, useSyncExternalStore } from "react";
import type { FfmpegInfo, Focus, Job, ProjectSummary, SceneSummary, Session } from "./api";
import { readJson, writeJson } from "./storage";

/* ------------------------------------------------------------ generic store */

/** A minimal observable store. */
export interface Store<S> {
  /** Current snapshot (treat as immutable). */
  get(): S;
  /** Replace the state with `next(prev)`. Listeners run only when the reference changes. */
  update(next: (prev: S) => S): void;
  /** Listen to changes; returns an unsubscribe function. */
  subscribe(fn: () => void): () => void;
}

/** Create a store. */
export function createStore<S>(initial: S): Store<S> {
  let state = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => state,
    update(next) {
      const n = next(state);
      if (Object.is(n, state)) return;
      state = n;
      for (const fn of [...listeners]) fn();
    },
    subscribe(fn) {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
  };
}

/** Shallow equality for arrays and plain objects (use as `useStore` comparator for derived lists). */
export function shallowEqual<T>(a: T, b: T): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) return false;
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i += 1) if (!Object.is(a[i], b[i])) return false;
    return true;
  }
  const ka = Object.keys(a);
  const kb = Object.keys(b);
  if (ka.length !== kb.length) return false;
  for (const k of ka) {
    if (!Object.is((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k])) return false;
  }
  return true;
}

/**
 * Subscribe a component to a slice of a store. Re-renders only when the
 * selected value changes under `equal` (default `Object.is`), so selectors may
 * build new arrays/objects when paired with {@link shallowEqual}.
 */
export function useStore<S, T>(store: Store<S>, selector: (s: S) => T, equal: (a: T, b: T) => boolean = Object.is): T {
  const sel = useRef({ selector, equal });
  sel.current = { selector, equal };
  const cache = useRef<{ state: S; selector: (s: S) => T; value: T } | null>(null);
  const getSnapshot = useCallback(() => {
    const state = store.get();
    const { selector: fn, equal: eq } = sel.current;
    const c = cache.current;
    if (c && Object.is(c.state, state) && c.selector === fn) return c.value;
    let value = fn(state);
    if (c && eq(c.value, value)) value = c.value;
    cache.current = { state, selector: fn, value };
    return value;
  }, [store]);
  return useSyncExternalStore(store.subscribe, getSnapshot, getSnapshot);
}

/* ------------------------------------------------------------ app state */

/** Areas reachable by hash route. `kitchen` is the dev-only primitives page. */
export type Area = "studio" | "board" | "library" | "agents" | "skills" | "connections" | "renders" | "settings" | "kitchen";

/** Theme preference. `system` follows the OS. */
export type Theme = "system" | "light" | "dark";

/** Server reachability; `signed-out`: reachable, but it no longer knows this window (401). */
export type ServerStatus = "connecting" | "online" | "offline" | "signed-out";

/** Stage tools (docs/DESIGN.md, Studio tool strip). */
export type ToolId = "select" | "hand" | "camera" | "pen" | "rect" | "ellipse" | "ink" | "brush" | "eraser" | "bucket" | "text" | "eyedropper" | "zoom";

/** Toast tones. */
export type ToastTone = "neutral" | "accent" | "ok" | "warn" | "danger";

/** One toast line. */
export interface Toast {
  id: number;
  message: string;
  tone: ToastTone;
  /** Auto-dismiss after this many ms (0 = sticky). */
  duration: number;
  action?: { label: string; run: () => void };
}

/** Mirror of the server (`/api/state` + events). */
export interface ServerSlice {
  status: ServerStatus;
  /** Last connection / state error, for the banner. */
  error: string | null;
  /** True once `/api/state` answered at least once. */
  loaded: boolean;
  workspace: string | null;
  version: string | null;
  projects: ProjectSummary[];
  focus: Focus;
  /** Connected sessions in arrival order, with agent colours. */
  sessions: Session[];
  jobs: Job[];
  settings: Record<string, unknown>;
  ffmpeg: FfmpegInfo;
  /** Scenes of `focus.project` in storyboard order. */
  scenes: SceneSummary[];
  /** Project id `scenes` belongs to. */
  scenesFor: string | null;
}

/** Per-device UI state. */
export interface UiSlice {
  area: Area;
  theme: Theme;
  /** Selected node ids on the stage. */
  selection: string[];
  tool: ToolId;
  /** Persisted pane sizes by key (px), e.g. `"studio.left": 240`. */
  panels: Record<string, number>;
  palette: { open: boolean; query: string };
  /** Open app-level sheet id (e.g. "create-project"), or null. */
  sheet: string | null;
  toasts: Toast[];
}

/** The whole app state. */
export interface AppState {
  server: ServerSlice;
  ui: UiSlice;
}

const UI_KEY = "kaer.ui.v1";

interface PersistedUi {
  theme?: Theme;
  tool?: ToolId;
  panels?: Record<string, number>;
}

function loadUi(): PersistedUi {
  const raw = readJson<PersistedUi>(UI_KEY, {});
  const out: PersistedUi = {};
  if (raw && (raw.theme === "light" || raw.theme === "dark" || raw.theme === "system")) out.theme = raw.theme;
  if (raw && typeof raw.tool === "string") out.tool = raw.tool;
  if (raw && raw.panels && typeof raw.panels === "object") {
    out.panels = {};
    for (const [k, v] of Object.entries(raw.panels)) if (typeof v === "number" && Number.isFinite(v)) out.panels[k] = v;
  }
  return out;
}

const persisted = typeof window === "undefined" ? {} : loadUi();

/** Initial state (exported for tests). */
export function initialState(): AppState {
  return {
    server: {
      status: "connecting",
      error: null,
      loaded: false,
      workspace: null,
      version: null,
      projects: [],
      focus: { project: null, scene: null, frame: 0 },
      sessions: [],
      jobs: [],
      settings: {},
      ffmpeg: { available: false },
      scenes: [],
      scenesFor: null,
    },
    ui: {
      area: "studio",
      theme: persisted.theme ?? "system",
      selection: [],
      tool: persisted.tool ?? "select",
      panels: persisted.panels ?? {},
      palette: { open: false, query: "" },
      sheet: null,
      toasts: [],
    },
  };
}

/** The app store. Prefer the hooks and actions below over touching it directly. */
export const app = createStore<AppState>(initialState());

// Persist the per-device slice when it changes.
let lastPersist: PersistedUi = {};
app.subscribe(() => {
  const { theme, tool, panels } = app.get().ui;
  if (theme === lastPersist.theme && tool === lastPersist.tool && panels === lastPersist.panels) return;
  lastPersist = { theme, tool, panels };
  writeJson(UI_KEY, lastPersist);
});

/** Select from the app store: `useApp((s) => s.ui.theme)`. */
export function useApp<T>(selector: (s: AppState) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(app, selector, equal);
}

/** Select from the server slice. */
export function useServer<T>(selector: (s: ServerSlice) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(app, (s) => selector(s.server), equal);
}

/** Select from the UI slice. */
export function useUi<T>(selector: (s: UiSlice) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(app, (s) => selector(s.ui), equal);
}

/** Patch the server slice. */
export function patchServer(patch: Partial<ServerSlice> | ((s: ServerSlice) => Partial<ServerSlice>)): void {
  app.update((s) => {
    const p = typeof patch === "function" ? patch(s.server) : patch;
    return { ...s, server: { ...s.server, ...p } };
  });
}

/** Patch the UI slice. */
export function patchUi(patch: Partial<UiSlice> | ((s: UiSlice) => Partial<UiSlice>)): void {
  app.update((s) => {
    const p = typeof patch === "function" ? patch(s.ui) : patch;
    return { ...s, ui: { ...s.ui, ...p } };
  });
}

/* ------------------------------------------------------------ derived hooks */

/** The focused project summary (or null). */
export function useCurrentProject(): ProjectSummary | null {
  return useServer((s) => s.projects.find((p) => p.id === s.focus.project) ?? null);
}

/** The focused scene summary (or null). */
export function useCurrentScene(): SceneSummary | null {
  return useServer((s) => (s.scenesFor === s.focus.project ? s.scenes.find((x) => x.id === s.focus.scene) ?? null : null));
}

/** Sessions that have not left, in arrival order. */
export function useSessions(): Session[] {
  return useServer((s) => s.sessions.filter((x) => x.state !== "left"), shallowEqual);
}

/* ------------------------------------------------------------ UI actions */

/** Set the theme preference (applied to <html data-theme> by the shell). */
export function setTheme(theme: Theme): void {
  patchUi({ theme });
}

/** Set the active stage tool. */
export function setTool(tool: ToolId): void {
  patchUi({ tool });
}

/** Replace the stage selection. */
export function setSelection(ids: string[]): void {
  patchUi((u) => (shallowEqual(u.selection, ids) ? {} : { selection: [...ids] }));
}

/** Persist a pane size (px). */
export function setPanelSize(key: string, px: number): void {
  patchUi((u) => (u.panels[key] === px ? {} : { panels: { ...u.panels, [key]: Math.round(px) } }));
}

/** Open the command palette, optionally pre-filled. */
export function openPalette(query = ""): void {
  patchUi({ palette: { open: true, query } });
}

/** Close the command palette. */
export function closePalette(): void {
  patchUi((u) => (u.palette.open ? { palette: { open: false, query: "" } } : {}));
}

/** Open an app-level sheet by id ("create-project"). */
export function openSheet(id: string): void {
  patchUi({ sheet: id });
}

/** Close the app-level sheet. */
export function closeSheet(): void {
  patchUi({ sheet: null });
}

let toastSeq = 1;
const MAX_TOASTS = 4;

/** Options for {@link toast}. */
export interface ToastOptions {
  tone?: ToastTone;
  /** ms before auto-dismiss; 0 keeps it until dismissed. Default 3200 (5200 for danger). */
  duration?: number;
  action?: { label: string; run: () => void };
}

/** Show a one-line toast at the bottom centre. Returns its id. */
export function toast(message: string, opts: ToastOptions = {}): number {
  const id = toastSeq++;
  const tone = opts.tone ?? "neutral";
  const t: Toast = { id, message, tone, duration: opts.duration ?? (tone === "danger" ? 5200 : 3200), action: opts.action };
  patchUi((u) => ({ toasts: [...u.toasts, t].slice(-MAX_TOASTS) }));
  return id;
}

/** Dismiss a toast. */
export function dismissToast(id: number): void {
  patchUi((u) => (u.toasts.some((t) => t.id === id) ? { toasts: u.toasts.filter((t) => t.id !== id) } : {}));
}
