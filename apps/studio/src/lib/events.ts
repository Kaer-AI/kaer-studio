/**
 * The `/events` WebSocket (docs/ARCHITECTURE.md, "Events").
 *
 * One shared connection with exponential-backoff reconnect. Messages are JSON
 * objects `{ "type": "<event>", …fields }`; an envelope `{ type, data: {…} }`
 * is accepted too and flattened.
 *
 * ```ts
 * const off = events.subscribe("scene.changed", (e) => refetch(e.project, e.scene));
 * ```
 */
import { useEffect, useRef, useSyncExternalStore } from "react";
import { eventsUrl } from "./api";

/* ------------------------------------------------------------ event union */

/** `hello {version, session}` — first message after connecting. */
export interface HelloEvent {
  type: "hello";
  version: string;
  session: string;
}

/** A scene revision was committed. */
export interface SceneChangedEvent {
  type: "scene.changed";
  project: string;
  scene: string;
  rev: number;
  author: string;
  kind: string;
  summary: string;
  /** Where the change happened (frame px, the camera applied): agent cursors glide here. */
  focus?: [number, number];
  /** The change id in the project's history (absent for changes that make none). */
  txn?: number | string;
  /** Author's session id. */
  session?: string;
  /** Author's colour (agents). */
  color?: string;
  /** Node ids created or changed (flash them). */
  nodes?: string[];
}

/** Scenes added / removed / reordered / renamed in a project. */
export interface SceneListEvent {
  type: "scene.list";
  project: string;
}

/** Project meta, palettes, film or library changed. */
export interface ProjectChangedEvent {
  type: "project.changed";
  project: string;
}

/** The project list changed. */
export interface ProjectsChangedEvent {
  type: "projects.changed";
}

/** Export / render job progress. */
export interface JobEvent {
  type: "job";
  id: string;
  kind: string;
  title: string;
  status: string;
  progress: number;
  message?: string;
  result?: unknown;
}

/** A review request changed state. */
export interface ReviewEvent {
  type: "review";
  project: string;
  id: string;
  status: string;
}

/** A comment was pinned on a scene. */
export interface CommentEvent {
  type: "comment";
  project: string;
  scene: string;
  id: string;
}

/** Agent / client presence. */
export interface SessionEvent {
  type: "session";
  id: string;
  name: string;
  kind: string;
  state: "joined" | "active" | "idle" | "left";
  activity?: string;
  color?: string;
}

/** Built-in assistant stream. Extra fields depend on `event`. */
export interface AssistantEvent {
  type: "assistant";
  thread: string;
  event: "text" | "thinking" | "tool_call" | "tool_result" | "approval" | "usage" | "superseded" | "notice" | "done" | "error";
  [extra: string]: unknown;
}

/** Skills were added, edited, enabled or removed. */
export interface SkillsChangedEvent {
  type: "skills.changed";
}

/** External MCP connection state. */
export interface ConnectionsEvent {
  type: "connections";
  id?: string;
  /** The connection's row (as in `/api/state` `connections`), or `"removed"`. */
  state: unknown;
}

/** Settings changed (theme, assistant, server). */
export interface SettingsChangedEvent {
  type: "settings.changed";
}

/** The stream lagged: refetch everything. */
export interface ResyncEvent {
  type: "resync";
}

/** An agent asks the UI to look somewhere (omitted fields stay as they are). */
export interface FocusEvent {
  type: "focus";
  project?: string;
  scene?: string;
  frame?: number;
  by: string;
}

/** Every server event. */
export type KaerEvent =
  | HelloEvent
  | SceneChangedEvent
  | SceneListEvent
  | ProjectChangedEvent
  | ProjectsChangedEvent
  | JobEvent
  | ReviewEvent
  | CommentEvent
  | SessionEvent
  | AssistantEvent
  | SkillsChangedEvent
  | ConnectionsEvent
  | SettingsChangedEvent
  | ResyncEvent
  | FocusEvent;

/** Event type strings. */
export type KaerEventType = KaerEvent["type"];

/** The event with a given type. */
export type EventOf<T extends KaerEventType> = Extract<KaerEvent, { type: T }>;

const EVENT_TYPES: ReadonlySet<string> = new Set<KaerEventType>([
  "hello",
  "scene.changed",
  "scene.list",
  "project.changed",
  "projects.changed",
  "job",
  "review",
  "comment",
  "session",
  "assistant",
  "skills.changed",
  "connections",
  "settings.changed",
  "resync",
  "focus",
]);

/** Parse one message; unknown or malformed messages yield null. */
export function parseEvent(raw: string): KaerEvent | null {
  let msg: unknown;
  try {
    msg = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof msg !== "object" || msg === null || Array.isArray(msg)) return null;
  const m = msg as Record<string, unknown>;
  const type = typeof m.type === "string" ? m.type : typeof m.event === "string" && !("thread" in m) ? m.event : null;
  if (!type || !EVENT_TYPES.has(type)) return null;
  const data = typeof m.data === "object" && m.data !== null && !Array.isArray(m.data) ? (m.data as Record<string, unknown>) : null;
  return { ...m, ...(data ?? {}), type } as KaerEvent;
}

/* ------------------------------------------------------------ connection */

/** Connection state of the event stream. */
export type ConnectionState = "idle" | "connecting" | "open" | "closed";

type AnyListener = (e: KaerEvent) => void;

/** Reconnect timing. */
export interface BackoffOptions {
  /** First retry delay (ms). Default 500. */
  initial?: number;
  /** Cap (ms). Default 15000. */
  max?: number;
  /** Multiplier. Default 2. */
  factor?: number;
}

/** A self-healing WebSocket event stream. Use the shared {@link events} instance. */
export class EventStream {
  private ws: WebSocket | null = null;
  private listeners = new Map<string, Set<AnyListener>>();
  private stateListeners = new Set<() => void>();
  private _state: ConnectionState = "idle";
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private wanted = false;
  private readonly backoff: Required<BackoffOptions>;
  /** Epoch ms of the next reconnect attempt while closed, else null. */
  nextRetryAt: number | null = null;

  constructor(private readonly url: () => string, backoff: BackoffOptions = {}) {
    this.backoff = { initial: backoff.initial ?? 500, max: backoff.max ?? 15000, factor: backoff.factor ?? 2 };
  }

  /** Current connection state. */
  get state(): ConnectionState {
    return this._state;
  }

  /** Open the stream (idempotent). Reconnects until {@link close}. */
  connect(): void {
    this.wanted = true;
    if (this.ws || this.timer) return;
    this.open();
  }

  /** Close and stop reconnecting. */
  close(): void {
    this.wanted = false;
    this.clearTimer();
    if (this.ws) {
      const ws = this.ws;
      this.ws = null;
      ws.onclose = null;
      ws.close();
    }
    this.setState("idle");
  }

  /** Try now, but only while the stream is wanted (not after {@link close}): sleep and network wake-ups. */
  wake(): void {
    if (this.wanted) this.reconnectNow();
  }

  /** Skip the backoff wait and try now (e.g. the banner's Retry button). */
  reconnectNow(): void {
    this.wanted = true;
    if (this._state === "open" || this._state === "connecting") return;
    this.clearTimer();
    this.attempt = 0;
    this.open();
  }

  /** Listen to one event type, or "*" for all. Returns an unsubscribe function. */
  subscribe<T extends KaerEventType>(type: T, fn: (e: EventOf<T>) => void): () => void;
  subscribe(type: "*", fn: (e: KaerEvent) => void): () => void;
  subscribe(type: string, fn: AnyListener): () => void {
    let set = this.listeners.get(type);
    if (!set) {
      set = new Set();
      this.listeners.set(type, set);
    }
    set.add(fn);
    return () => {
      set!.delete(fn);
    };
  }

  /** Listen to connection state changes. */
  onState(fn: () => void): () => void {
    this.stateListeners.add(fn);
    return () => {
      this.stateListeners.delete(fn);
    };
  }

  /** Deliver an event to listeners as if it came from the server (tests, demos). */
  emit(e: KaerEvent): void {
    for (const key of [e.type, "*"]) {
      const set = this.listeners.get(key);
      if (!set) continue;
      for (const fn of [...set]) {
        try {
          fn(e);
        } catch (err) {
          console.error(`[events] listener for ${e.type} failed`, err);
        }
      }
    }
  }

  private open(): void {
    this.setState("connecting");
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.url());
    } catch {
      this.scheduleRetry();
      return;
    }
    this.ws = ws;
    ws.onopen = () => {
      this.attempt = 0;
      this.nextRetryAt = null;
      this.setState("open");
    };
    ws.onmessage = (msg) => {
      if (typeof msg.data !== "string") return;
      const e = parseEvent(msg.data);
      if (e) this.emit(e);
    };
    ws.onerror = () => {
      /* onclose follows */
    };
    ws.onclose = () => {
      this.ws = null;
      if (this.wanted) this.scheduleRetry();
      else this.setState("idle");
    };
  }

  private scheduleRetry(): void {
    const { initial, max, factor } = this.backoff;
    const base = Math.min(max, initial * factor ** this.attempt);
    const delay = Math.round(base * (0.8 + Math.random() * 0.4));
    this.attempt += 1;
    this.nextRetryAt = Date.now() + delay;
    this.setState("closed");
    this.timer = setTimeout(() => {
      this.timer = null;
      if (this.wanted) this.open();
    }, delay);
  }

  private clearTimer(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.nextRetryAt = null;
  }

  private setState(s: ConnectionState): void {
    if (this._state === s) return;
    this._state = s;
    for (const fn of [...this.stateListeners]) fn();
  }
}

/** The app-wide event stream (`/events` on the resolved server). */
export const events = new EventStream(eventsUrl);

if (typeof window !== "undefined") {
  // Come back quickly after sleep / network changes (a closed stream, e.g. a
  // signed-out window, stays closed).
  window.addEventListener("online", () => events.wake());
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") events.wake();
  });
}

/** React: current connection state of {@link events}. */
export function useConnectionState(): ConnectionState {
  return useSyncExternalStore(
    (fn) => events.onState(fn),
    () => events.state,
    () => "idle",
  );
}

/**
 * React: subscribe to an event type for the component's lifetime. The latest
 * `fn` is always called (no need to memoise it).
 */
export function useEvent<T extends KaerEventType>(type: T | "*", fn: (e: EventOf<T>) => void): void {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    const handler = (e: KaerEvent) => ref.current(e as EventOf<T>);
    return type === "*" ? events.subscribe("*", handler) : events.subscribe(type, handler as (e: EventOf<T>) => void);
  }, [type]);
}
