/**
 * HTTP client for the studio server (docs/ARCHITECTURE.md, "HTTP API").
 *
 * Server resolution, in order:
 *  1. `window.__KAER__ = { server, code }`, when the host page sets it before
 *     the UI loads;
 *  2. `?server=…` in the page URL (kept for the session, then removed from the
 *     address bar);
 *  3. same origin (dev: the Vite proxy forwards /api, /auth, /assets, /layers,
 *     /files, /mcp and /events to the server).
 *
 * The UI is the person, so it authenticates only with the session cookie
 * (`kaer_session_<port>`, one per server, so two workspaces in one browser
 * keep their own sign-ins), never with the bearer token (that would make it
 * a script). The cookie comes from `GET /auth?code=…`, a one-time code: the
 * release window and `kaer-studio open` load it themselves before the UI; a
 * dev window carries `?code=…` in its URL, which {@link signIn} redeems once,
 * before any other request, and then forgets. Codes come from the server's
 * launch key, which never reaches a page (`POST /auth/code` with a header). A
 * 401 means the cookie is missing or stale, e.g. after a server restart
 * ({@link onSignedOut}).
 */
import { readSession, removeSession, writeSession } from "./storage";

/* ------------------------------------------------------------------ types */

/** The 17 tools in docs/TOOLS.md. */
export type ToolName =
  | "guide"
  | "project"
  | "scene"
  | "read"
  | "edit"
  | "draw"
  | "paint"
  | "animate"
  | "render"
  | "library"
  | "export"
  | "job"
  | "history"
  | "review"
  | "skills"
  | "ext"
  | "film";

/** Stable error codes from kaer-core (`ErrorCode`), plus client-side ones. */
export type ErrorCode =
  | "not_found"
  | "invalid_argument"
  | "conflict"
  | "unsupported"
  | "denied"
  | "timeout"
  | "io"
  | "internal"
  /** The server could not be reached (network error, server down). */
  | "unreachable"
  /** Non-2xx HTTP response without a structured error body. */
  | "http"
  /** The request was aborted by the caller. */
  | "aborted";

/** An image returned by a tool (`render`, `ext`): base64 data with its MIME type. */
export interface ToolImage {
  mime: string;
  data: string;
}

/** Structured error carried by a failed tool result. */
export interface ToolErrorInfo {
  code: ErrorCode;
  message: string;
  hint?: string;
  at?: string;
}

/** The envelope of `POST /api/call/:tool`. */
export interface ToolResult<T = unknown> {
  ok: boolean;
  /** Short text summary (what an agent reads). */
  text: string;
  /** Structured JSON (`structuredContent`). */
  data: T;
  images: ToolImage[];
  error: ToolErrorInfo | null;
}

/** Thrown by every api function on failure. */
export class ToolError extends Error {
  readonly code: ErrorCode;
  readonly hint?: string;
  readonly at?: string;
  /** HTTP status when the failure came from a response. */
  readonly status?: number;

  constructor(info: ToolErrorInfo, status?: number) {
    super(info.message);
    this.name = "ToolError";
    this.code = info.code;
    this.hint = info.hint;
    this.at = info.at;
    this.status = status;
  }

  /** `code at where: message — hint: …`, like the MCP error text. */
  override toString(): string {
    const at = this.at ? ` at ${this.at}` : "";
    const hint = this.hint ? ` — hint: ${this.hint}` : "";
    return `${this.code}${at}: ${this.message}${hint}`;
  }
}

/** A project as listed in `/api/state`. Unknown extra fields are kept in `raw`. */
export interface ProjectSummary {
  id: string;
  name: string;
  template?: string;
  width?: number;
  height?: number;
  fps?: number;
  /** ISO timestamp or epoch ms of the last change, when the server reports it. */
  updated?: string | number;
  scenes?: SceneSummary[];
  /** Number of live scenes (the state list sends a count, not the scenes). */
  sceneCount?: number;
  raw?: Record<string, unknown>;
}

/** A scene as returned by `scene {action:"list"}`. */
export interface SceneSummary {
  id: string;
  name: string;
  kind: "still" | "shot";
  width?: number;
  height?: number;
  fps?: number;
  duration?: number;
  status?: string;
  rev?: number;
  nodes?: number;
}

/** What the person is looking at. */
export interface Focus {
  project: string | null;
  scene: string | null;
  frame: number;
}

/** Session lifecycle states from the `session` event. */
export type SessionState = "joined" | "active" | "idle" | "left";

/** A connected agent / client session (presence). */
export interface Session {
  id: string;
  name: string;
  kind: string;
  state: SessionState;
  activity?: string;
  /** Agent colour (hex). Filled by the store in arrival order when the server sends none. */
  color: string;
  /** Last call or heartbeat (ms since the epoch). */
  last_seen_ms?: number;
}

/** Export / render job. */
export interface Job {
  id: string;
  kind: string;
  title: string;
  status: "queued" | "running" | "done" | "failed" | "cancelled" | string;
  /** 0..1 */
  progress: number;
  message?: string;
  result?: unknown;
}

/** ffmpeg availability as reported by the server. */
export interface FfmpegInfo {
  available: boolean;
  version?: string;
  path?: string;
}

/** Normalised `GET /api/state`. */
export interface StudioState {
  workspace: string | null;
  version: string | null;
  projects: ProjectSummary[];
  focus: Focus;
  /** Agent and script sessions (the person's own session is left out). */
  sessions: Session[];
  jobs: Job[];
  settings: Record<string, unknown>;
  ffmpeg: FfmpegInfo;
  /** External MCP connections: the `ext servers` rows (secrets redacted). */
  connections: Record<string, unknown>[];
}

/** Frame-space geometry of one node in a scene view. */
export interface NodeGeom {
  /** [x, y, w, h] in scene px. */
  bounds: [number, number, number, number];
  /** Local → frame matrix [a, b, c, d, e, f]. */
  ctm: [number, number, number, number, number, number];
  parent_ctm: [number, number, number, number, number, number];
}

/** The camera at one frame: what it looks at (world px), its zoom and turn (degrees). */
export interface CameraAt {
  x: number;
  y: number;
  zoom: number;
  rotate: number;
}

/** `GET /api/scene`: everything the stage needs in one request. */
export interface SceneView<S = Record<string, unknown>> {
  /** Scene JSON (docs/SCENE.md). */
  scene: S;
  rev: number;
  svg: string;
  geom: Record<string, NodeGeom>;
  frame: number;
  /** The camera evaluated at `frame` (servers before the Layout view leave it out). */
  camera_at?: CameraAt;
  /** Set by `getScene`: SVG and geometry are in world px with the camera left out (the Layout view). */
  layout?: boolean;
}

/** Options of the scene and frame reads: `camera: false` asks for the Layout view. */
export type ViewOptions = RequestOptions & { camera?: boolean };

/** One page of `GET /api/activity`. */
export interface ActivityPage {
  /** Newest first. */
  rows: ActivityEntry[];
  /** `before` for the following page; null after the last page. */
  next: number | string | null;
}

/** One row of `GET /api/activity` (a txn without its op payload). */
export interface ActivityEntry {
  id: number | string;
  project?: string;
  scene?: string;
  author?: string;
  kind?: string;
  summary?: string;
  /** ISO timestamp or epoch ms. */
  at?: string | number;
  [extra: string]: unknown;
}

/** Asset metadata returned by `POST /api/upload`. */
export interface AssetMeta {
  hash: string;
  name?: string;
  mime?: string;
  size?: number;
  width?: number;
  height?: number;
  [extra: string]: unknown;
}

/** Common per-request options. */
export interface RequestOptions {
  signal?: AbortSignal;
}

/* ------------------------------------------------------- server + sign-in */

/** Where the server lives. */
export interface ServerInfo {
  /** Origin without trailing slash, or "" for same origin. */
  base: string;
}

declare global {
  interface Window {
    /**
     * Set by the host page before the UI loads: the server, and a one-time
     * sign-in code for it. `key` (older hosts) is ignored and removed.
     */
    __KAER__?: { server?: string; code?: string; key?: string };
  }
}

const SERVER_KEY = "kaer.server.base";
/** Where older builds kept the bearer token; cleared on load. */
const LEGACY_TOKEN_KEY = "kaer.server.token";

function trimSlash(s: string): string {
  return s.replace(/\/+$/, "");
}

/** Accept only http(s) URLs pointing at loopback hosts. */
function sanitizeBase(raw: string | null | undefined): string | null {
  if (!raw) return null;
  try {
    const u = new URL(raw);
    if (u.protocol !== "http:" && u.protocol !== "https:") return null;
    if (!["127.0.0.1", "localhost", "[::1]"].includes(u.hostname)) return null;
    return trimSlash(u.origin);
  } catch {
    return null;
  }
}

/** "" when `base` is this page's origin (or unknown). */
function relativeBase(base: string | null): string {
  return !base || base === location.origin ? "" : base;
}

/** URL parameters that hand the page its server and sign-in (`token` is the older name of `code`, never the bearer token; `key` from older links is only removed). */
const HANDOFF_PARAMS = ["server", "code", "key", "token"] as const;

function resolveServer(): { base: string; launch: string | null } {
  removeSession(LEGACY_TOKEN_KEY);
  const injected = typeof window !== "undefined" ? window.__KAER__ : undefined;
  if (injected && (injected.server || injected.code || injected.key)) {
    const launch = injected.code || null;
    // Read once: the sign-in does not stay on a global.
    delete injected.code;
    delete injected.key;
    return { base: relativeBase(sanitizeBase(injected.server)), launch };
  }
  let base: string | null = null;
  let launch: string | null = null;
  try {
    const params = new URLSearchParams(location.search);
    if (HANDOFF_PARAMS.some((name) => params.has(name))) {
      base = sanitizeBase(params.get("server"));
      if (base) writeSession(SERVER_KEY, base);
      launch = params.get("code") || params.get("token") || null;
      // Keep the sign-in out of the address bar and history.
      for (const name of HANDOFF_PARAMS) params.delete(name);
      const q = params.toString();
      history.replaceState(history.state, "", `${location.pathname}${q ? `?${q}` : ""}${location.hash}`);
    }
  } catch {
    /* ignore malformed URL */
  }
  return { base: relativeBase(base ?? sanitizeBase(readSession(SERVER_KEY))), launch };
}

const resolved = resolveServer();
let server: ServerInfo = { base: resolved.base };
/** The one-time sign-in code this page was opened with, until {@link signIn} takes it. */
let launch: string | null = resolved.launch;

/** The resolved server. */
export function getServer(): ServerInfo {
  return server;
}

/** Override the server (tests, Settings "connect to…"). */
export function setServer(next: ServerInfo): void {
  server = { base: trimSlash(next.base) };
}

/** Absolute or same-origin URL for a server path. */
export function serverUrl(path: string, query?: Record<string, string | number | boolean | null | undefined>): string {
  let url = `${server.base}${path}`;
  if (query) {
    const q = new URLSearchParams();
    for (const [k, v] of Object.entries(query)) {
      if (v === undefined || v === null || v === "") continue;
      q.set(k, String(v));
    }
    const s = q.toString();
    if (s) url += `${url.includes("?") ? "&" : "?"}${s}`;
  }
  return url;
}

/** The `/events` WebSocket URL (the upgrade carries the session cookie). */
export function eventsUrl(): string {
  const httpBase = server.base || location.origin;
  return `${httpBase.replace(/^http/, "ws")}/events`;
}

let signingIn: Promise<boolean> | null = null;

/**
 * Redeem the code this page was opened with, once: `GET /auth?code=…` sets
 * the session cookie. Every request waits for it, and the code is forgotten
 * as soon as it is sent. Resolves true when the server signed this window
 * in; false when there was nothing to redeem or it was refused (the window
 * then runs on the cookie it already has, if any).
 */
export function signIn(): Promise<boolean> {
  if (!signingIn) {
    const cred = launch;
    launch = null;
    signingIn = cred ? redeem(cred) : Promise.resolve(false);
  }
  return signingIn;
}

async function redeem(code: string): Promise<boolean> {
  try {
    const res = await fetch(serverUrl("/auth", { code, next: "/" }), {
      redirect: "manual",
      credentials: "include",
      headers: { Accept: "application/json" },
    });
    // Signed in: the 302 to `next` (an opaque redirect under redirect: "manual").
    if (res.type === "opaqueredirect" || (res.status >= 300 && res.status < 400)) return true;
    console.warn(`[api] the server refused this window's sign-in (HTTP ${res.status})`);
  } catch {
    console.warn("[api] could not reach the server to sign this window in");
  }
  return false;
}

function headers(extra?: Record<string, string>): Record<string, string> {
  return { Accept: "application/json", ...extra };
}

/* ------------------------------------------------------- signed out */

type SignedOutListener = () => void;
const signedOutListeners = new Set<SignedOutListener>();

/**
 * Subscribe to "this window is signed out": a request got 401, so the
 * session cookie is missing or stale (the server restarted, or another
 * window regenerated the token). Launch codes are one-time, so the UI cannot
 * sign itself in again: the person reopens the app or runs `kaer-studio open`.
 */
export function onSignedOut(fn: SignedOutListener): () => void {
  signedOutListeners.add(fn);
  return () => {
    signedOutListeners.delete(fn);
  };
}

/** Tell the listeners, and build the error a 401 throws. */
function signedOut(): ToolError {
  for (const fn of signedOutListeners) fn();
  return new ToolError(
    { code: "denied", message: "This window is signed out of Kaer Studio", hint: "Reopen the app, or run `kaer-studio open`." },
    401,
  );
}

/* ------------------------------------------------------- reachability */

type ReachListener = (reachable: boolean) => void;
const reachListeners = new Set<ReachListener>();
let lastReachable: boolean | null = null;

/** Subscribe to reachability changes (true after any response, false on network errors). */
export function onReachability(fn: ReachListener): () => void {
  reachListeners.add(fn);
  return () => {
    reachListeners.delete(fn);
  };
}

function reportReach(ok: boolean): void {
  if (lastReachable === ok) return;
  lastReachable = ok;
  for (const fn of reachListeners) fn(ok);
}

/* ------------------------------------------------------- core request */

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

const KNOWN_CODES: ReadonlySet<string> = new Set([
  "not_found",
  "invalid_argument",
  "conflict",
  "unsupported",
  "denied",
  "timeout",
  "io",
  "internal",
]);

/** Normalise any error-ish payload (`{code,message,hint,at}`, a string, `{error:…}`). */
export function toErrorInfo(raw: unknown, fallback: string): ToolErrorInfo {
  if (typeof raw === "string") return parseErrorText(raw) ?? { code: "internal", message: raw };
  if (isRecord(raw)) {
    if ("error" in raw && raw.error != null && !("message" in raw)) return toErrorInfo(raw.error, fallback);
    const code = typeof raw.code === "string" && KNOWN_CODES.has(raw.code) ? (raw.code as ErrorCode) : "internal";
    const message = typeof raw.message === "string" ? raw.message : fallback;
    return {
      code,
      message,
      hint: typeof raw.hint === "string" ? raw.hint : undefined,
      at: typeof raw.at === "string" ? raw.at : undefined,
    };
  }
  return { code: "internal", message: fallback };
}

/** Parse "code at where: message — hint: …" (the MCP error text form). */
function parseErrorText(text: string): ToolErrorInfo | null {
  const m = /^([a-z_]+)(?: at ([^:]+))?: (.*?)(?: — hint: (.*))?$/s.exec(text.trim());
  if (!m || !KNOWN_CODES.has(m[1])) return null;
  return { code: m[1] as ErrorCode, at: m[2], message: m[3], hint: m[4] };
}

async function request(path: string, init: RequestInit & { json?: unknown } = {}): Promise<Response> {
  await signIn();
  const { json, ...rest } = init;
  const h = headers(json !== undefined ? { "Content-Type": "application/json" } : undefined);
  let res: Response;
  try {
    res = await fetch(serverUrl(path), {
      ...rest,
      headers: { ...h, ...(rest.headers as Record<string, string> | undefined) },
      body: json !== undefined ? JSON.stringify(json) : rest.body,
      credentials: server.base ? "include" : "same-origin",
    });
  } catch (err) {
    if (err instanceof DOMException && err.name === "AbortError") {
      throw new ToolError({ code: "aborted", message: "Request cancelled" });
    }
    reportReach(false);
    throw new ToolError({
      code: "unreachable",
      message: "Can't reach the studio server",
      hint: "Start it with `kaer-studio serve` or open the desktop app.",
    });
  }
  // A proxy with no upstream answers 502/503/504 (the Vite dev proxy answers an
  // empty text/plain 500): treat those as unreachable, not as tool errors.
  const proxyDown =
    res.status === 500 &&
    (res.headers.get("content-type") ?? "").startsWith("text/plain") &&
    (await res.clone().text().catch(() => "")).trim() === "";
  if (res.status === 502 || res.status === 503 || res.status === 504 || proxyDown) {
    reportReach(false);
    throw new ToolError(
      { code: "unreachable", message: "Can't reach the studio server", hint: "Is `kaer-studio serve` running?" },
      res.status,
    );
  }
  reportReach(true);
  if (res.status === 401) throw signedOut();
  return res;
}

async function readJsonBody(res: Response): Promise<unknown> {
  const text = await res.text();
  if (!text) return null;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return text;
  }
}

async function getJson<T>(path: string, opts?: RequestOptions): Promise<T> {
  const res = await request(path, { method: "GET", signal: opts?.signal });
  const body = await readJsonBody(res);
  if (!res.ok) throw new ToolError(httpError(res, body), res.status);
  return body as T;
}

async function postJson<T>(path: string, json: unknown, opts?: RequestOptions): Promise<T> {
  const res = await request(path, { method: "POST", json, signal: opts?.signal });
  const body = await readJsonBody(res);
  if (!res.ok) throw new ToolError(httpError(res, body), res.status);
  return body as T;
}

function httpError(res: Response, body: unknown): ToolErrorInfo {
  if (body != null && body !== "") {
    const info = toErrorInfo(body, `HTTP ${res.status}`);
    if (info.message) return info;
  }
  if (res.status === 403) {
    return { code: "denied", message: "The server refused this request", hint: "Reopen the app, or run `kaer-studio open`." };
  }
  if (res.status === 404) return { code: "not_found", message: `Not found (${res.url})` };
  return { code: "http", message: `HTTP ${res.status} ${res.statusText}`.trim() };
}

/* ------------------------------------------------------- tools */

/** Coerce whatever the server sent into a {@link ToolResult}. */
function toToolResult<T>(body: unknown): ToolResult<T> {
  const r = isRecord(body) ? body : {};
  const images = Array.isArray(r.images)
    ? r.images.filter(isRecord).map((i) => ({ mime: String(i.mime ?? "image/png"), data: String(i.data ?? "") }))
    : [];
  const ok = r.ok !== false && r.error == null;
  return {
    ok,
    text: typeof r.text === "string" ? r.text : "",
    data: (r.data ?? null) as T,
    images,
    error: ok ? null : toErrorInfo(r.error ?? r.text, "Tool call failed"),
  };
}

/**
 * Call a tool as the person (author "You"). Resolves with the result when
 * `ok`; throws {@link ToolError} on a tool error, HTTP error or network error.
 *
 * ```ts
 * const r = await call<{ id: string }>("project", { action: "create", name: "Sakura Run" });
 * ```
 */
export function call<T = unknown>(tool: ToolName, args: Record<string, unknown> = {}, opts?: RequestOptions): Promise<ToolResult<T>> {
  const run = callNow<T>(tool, args, opts);
  const key = SCENE_REV_TOOLS.has(tool) ? sceneKey(args.project, args.scene) : null;
  if (key) {
    const set = inflightCalls.get(key) ?? new Set<Promise<unknown>>();
    inflightCalls.set(key, set);
    const done = run.then(
      () => undefined,
      () => undefined,
    );
    set.add(done);
    void done.then(() => {
      set.delete(done);
      if (set.size === 0 && inflightCalls.get(key) === set) inflightCalls.delete(key);
    });
  }
  return run;
}

async function callNow<T>(tool: ToolName, args: Record<string, unknown>, opts?: RequestOptions): Promise<ToolResult<T>> {
  const res = await request(`/api/call/${tool}`, { method: "POST", json: args, signal: opts?.signal });
  const body = await readJsonBody(res);
  if (!res.ok && !isRecord(body)) throw new ToolError(httpError(res, body), res.status);
  const result = toToolResult<T>(body);
  if (!res.ok && result.ok) throw new ToolError(httpError(res, body), res.status);
  if (!result.ok) throw new ToolError(result.error ?? { code: "internal", message: "Tool call failed" }, res.status);
  noteRev(tool, args, result.data);
  return result;
}

/** Tools whose result's top-level `rev` is the scene's revision after the call. */
const SCENE_REV_TOOLS: ReadonlySet<ToolName> = new Set<ToolName>(["edit", "draw", "paint", "animate", "library", "history"]);

/** The newest revision this client's own calls left each scene at (`project/scene` → rev). */
const ownRevs = new Map<string, number>();

/** Scene-changing calls this client has sent and not had an answer to, per `project/scene`. */
const inflightCalls = new Map<string, Set<Promise<unknown>>>();

function sceneKey(project: unknown, scene: unknown): string | null {
  return typeof project === "string" && typeof scene === "string" ? `${project}/${scene}` : null;
}

/** Resolves once every scene-changing call this client sent to `scene` so far has answered. */
export function sceneCallsSettled(project: string, scene: string): Promise<void> {
  const set = inflightCalls.get(`${project}/${scene}`);
  if (!set || set.size === 0) return Promise.resolve();
  return Promise.all([...set]).then(() => undefined);
}

function noteRev(tool: ToolName, args: Record<string, unknown>, data: unknown): void {
  if (!SCENE_REV_TOOLS.has(tool) || !isRecord(data)) return;
  const rev = data.rev;
  const key = sceneKey(args.project, typeof data.scene === "string" ? data.scene : args.scene);
  if (typeof rev !== "number" || !Number.isFinite(rev) || !key) return;
  ownRevs.set(key, Math.max(ownRevs.get(key) ?? rev, rev));
}

/**
 * The newest revision this client's own calls left `scene` at (null before
 * any). A call naming a view's rev (`expect_rev`) waits until the view shows
 * it, or it conflicts with this client's own edit still on its way.
 */
export function ownSceneRev(project: string, scene: string): number | null {
  return ownRevs.get(`${project}/${scene}`) ?? null;
}

/* ------------------------------------------------------- state */

function str(v: unknown): string | null {
  return typeof v === "string" && v ? v : null;
}

function num(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

/** Normalise a scene list entry (tolerant of missing fields). */
export function toSceneSummary(raw: unknown): SceneSummary | null {
  if (typeof raw === "string") return { id: raw, name: raw, kind: "still" };
  if (!isRecord(raw)) return null;
  const id = str(raw.id);
  if (!id) return null;
  return {
    id,
    name: str(raw.name) ?? id,
    kind: raw.kind === "shot" ? "shot" : "still",
    width: num(raw.width),
    height: num(raw.height),
    fps: num(raw.fps),
    duration: num(raw.duration),
    status: str(raw.status) ?? (isRecord(raw.shot) ? str(raw.shot.status) ?? undefined : undefined),
    rev: num(raw.rev),
    nodes: num(raw.nodes) ?? num(raw.node_count),
  };
}

/** Normalise a project entry. */
export function toProjectSummary(raw: unknown): ProjectSummary | null {
  if (typeof raw === "string") return { id: raw, name: raw };
  if (!isRecord(raw)) return null;
  // The slug is the project's key in every API call; `id` (p_…) is internal.
  const id = str(raw.slug) ?? str(raw.id);
  if (!id) return null;
  const scenes = Array.isArray(raw.scenes)
    ? raw.scenes.map(toSceneSummary).filter((s): s is SceneSummary => s !== null)
    : undefined;
  return {
    id,
    name: str(raw.name) ?? id,
    template: str(raw.template) ?? undefined,
    width: num(raw.width),
    height: num(raw.height),
    fps: num(raw.fps),
    updated: (typeof raw.updated === "string" || typeof raw.updated === "number" ? raw.updated : undefined) ??
      (typeof raw.updated_at === "string" || typeof raw.updated_at === "number" ? raw.updated_at : undefined),
    scenes,
    sceneCount: num(raw.scenes) ?? scenes?.length,
    raw,
  };
}

/**
 * Normalise a session entry (colour may be empty; the store assigns one).
 * The person's own session (`id`/`kind` "person") is not an agent: null.
 */
export function toSession(raw: unknown): Session | null {
  if (!isRecord(raw)) return null;
  const id = str(raw.id);
  if (!id || id === "person" || raw.kind === "person") return null;
  const state = raw.state;
  const s: Session = {
    id,
    name: str(raw.name) ?? "Agent",
    kind: str(raw.kind) ?? "agent",
    state: state === "joined" || state === "active" || state === "idle" || state === "left" ? state : "idle",
    activity: str(raw.activity) ?? undefined,
    color: str(raw.color) ?? "",
  };
  // Only when sent, so a partial event does not wipe what the store knows.
  if (typeof raw.last_seen_ms === "number") s.last_seen_ms = raw.last_seen_ms;
  return s;
}

/** Normalise a job entry. */
export function toJob(raw: unknown): Job | null {
  if (!isRecord(raw)) return null;
  const id = raw.id != null ? String(raw.id) : null;
  if (!id) return null;
  const p = num(raw.progress) ?? 0;
  return {
    id,
    kind: str(raw.kind) ?? "export",
    title: str(raw.title) ?? str(raw.kind) ?? "Job",
    status: str(raw.status) ?? "queued",
    progress: p > 1 ? p / 100 : p,
    message: str(raw.message) ?? undefined,
    result: raw.result,
  };
}

function toFfmpeg(raw: unknown): FfmpegInfo {
  if (typeof raw === "boolean") return { available: raw };
  if (typeof raw === "string") return { available: true, version: raw };
  if (isRecord(raw)) {
    return {
      available: raw.available !== false && (raw.available === true || !!raw.path || !!raw.version),
      version: str(raw.version) ?? undefined,
      path: str(raw.path) ?? undefined,
    };
  }
  return { available: false };
}

function toFocus(raw: unknown): Focus {
  if (!isRecord(raw)) return { project: null, scene: null, frame: 0 };
  return { project: str(raw.project), scene: str(raw.scene), frame: num(raw.frame) ?? 0 };
}

/** Normalise a raw `/api/state` body. Exported for tests and event handlers. */
export function toStudioState(raw: unknown): StudioState {
  const r = isRecord(raw) ? raw : {};
  const list = <T>(v: unknown, f: (x: unknown) => T | null): T[] =>
    Array.isArray(v) ? v.map(f).filter((x): x is T => x !== null) : [];
  return {
    workspace: str(r.workspace) ?? (isRecord(r.workspace) ? str(r.workspace.path) : null),
    version: str(r.version),
    projects: list(r.projects, toProjectSummary),
    focus: toFocus(r.focus),
    sessions: list(r.sessions, toSession),
    jobs: list(r.jobs, toJob),
    settings: isRecord(r.settings) ? r.settings : {},
    ffmpeg: toFfmpeg(r.ffmpeg),
    connections: Array.isArray(r.connections) ? r.connections.filter(isRecord) : [],
  };
}

/** `GET /api/state`: workspace, projects, focus, sessions, version, ffmpeg, settings, connections. */
export async function getState(opts?: RequestOptions): Promise<StudioState> {
  return toStudioState(await getJson<unknown>("/api/state", opts));
}

/** `GET /api/scene`: scene JSON + SVG + node geometry at a frame. */
export async function getScene<S = Record<string, unknown>>(
  project: string,
  scene: string,
  frame = 0,
  opts?: ViewOptions,
): Promise<SceneView<S>> {
  const { camera = true, ...rest } = opts ?? {};
  const q = new URLSearchParams({ project, scene, frame: String(frame) });
  if (!camera) q.set("camera", "false");
  const view = await getJson<SceneView<S>>(`/api/scene?${q}`, rest);
  // A server without the Layout view ignores `camera` and sends no `camera_at`: its view is the camera's.
  return camera || !view || view.camera_at === undefined ? view : { ...view, layout: true };
}

/** `GET /api/frames`: SVG per frame in [from, to] for playback. */
export async function getFrames(
  project: string,
  scene: string,
  from: number,
  to: number,
  opts?: ViewOptions,
): Promise<string[]> {
  const { camera = true, ...rest } = opts ?? {};
  const q = new URLSearchParams({ project, scene, from: String(from), to: String(to) });
  if (!camera) q.set("camera", "false");
  const body = await getJson<{ frames?: unknown }>(`/api/frames?${q}`, rest);
  return Array.isArray(body?.frames) ? body.frames.map(String) : [];
}

/** `GET /api/sample`: eyedropper colour at a scene point. */
export async function sample(
  project: string,
  scene: string,
  frame: number,
  x: number,
  y: number,
  opts?: RequestOptions,
): Promise<string | null> {
  const q = new URLSearchParams({ project, scene, frame: String(frame), x: String(x), y: String(y) });
  const body = await getJson<{ color?: unknown }>(`/api/sample?${q}`, opts);
  return typeof body?.color === "string" ? body.color : null;
}

/**
 * `GET /api/activity`: one page of recent changes, newest first. Pass the
 * page's `next` as `before` for the following one (a change id within a
 * project, a time across projects: only the server's cursor pages correctly).
 */
export async function activity(
  params: { project?: string; limit?: number; before?: number | string } = {},
  opts?: RequestOptions,
): Promise<ActivityPage> {
  const url = serverUrl("/api/activity", params).slice(server.base.length);
  const body = await getJson<unknown>(url, opts);
  const rows = Array.isArray(body) ? body : isRecord(body) && Array.isArray(body.activity) ? body.activity : isRecord(body) && Array.isArray(body.items) ? body.items : [];
  const next = isRecord(body) && (typeof body.next === "number" || typeof body.next === "string") ? body.next : null;
  return { rows: rows.filter(isRecord) as ActivityEntry[], next };
}

/** `POST /api/focus`: tell the server what the person is looking at (agents default to it). */
export async function setFocus(focus: { project: string | null; scene?: string | null; frame?: number }, opts?: RequestOptions): Promise<void> {
  await postJson<unknown>("/api/focus", { project: focus.project, scene: focus.scene ?? null, frame: focus.frame ?? 0 }, opts);
}

/** `POST /api/reveal`: show a workspace file in Finder / Explorer. */
export async function reveal(path: string, opts?: RequestOptions): Promise<void> {
  await postJson<unknown>("/api/reveal", { path }, opts);
}

/** `POST /api/upload`: raw-body upload into a project's assets. */
export async function upload(file: File | Blob, project: string, name?: string, opts?: RequestOptions): Promise<AssetMeta> {
  const fileName = name ?? (file instanceof File ? file.name : "upload");
  const q = new URLSearchParams({ project, name: fileName });
  const res = await request(`/api/upload?${q}`, {
    method: "POST",
    body: file,
    headers: { "Content-Type": file.type || "application/octet-stream" },
    signal: opts?.signal,
  });
  const body = await readJsonBody(res);
  if (!res.ok) throw new ToolError(httpError(res, body), res.status);
  return (isRecord(body) ? body : { hash: String(body ?? "") }) as AssetMeta;
}

/* ------------------------------------------------------- media URLs */

/** PNG thumbnail URL (cached server-side by rev; pass `rev` to bust the browser cache). */
export function thumbUrl(p: { project: string; scene: string; size?: number; frame?: number; rev?: number }): string {
  return serverUrl("/api/thumb", { project: p.project, scene: p.scene, size: p.size ?? 256, frame: p.frame, v: p.rev });
}

/** Immutable asset bytes. */
export function assetUrl(project: string, hash: string): string {
  return serverUrl(`/assets/${encodeURIComponent(project)}/${encodeURIComponent(hash)}`);
}

/** An asset's bytes, fetched as the person (for decoding audio in the page). */
export async function getAssetBytes(project: string, hash: string, opts?: RequestOptions): Promise<ArrayBuffer> {
  const res = await request(`/assets/${encodeURIComponent(project)}/${encodeURIComponent(hash)}`, { method: "GET", signal: opts?.signal });
  if (!res.ok) throw new ToolError(httpError(res, await readJsonBody(res)), res.status);
  return res.arrayBuffer();
}

/** Composed paint-layer PNG for one cel (`v` busts the cache, e.g. the tile-set hash or rev). */
export function layerUrl(project: string, scene: string, node: string, cel: number, v?: string | number): string {
  return serverUrl(
    `/layers/${encodeURIComponent(project)}/${encodeURIComponent(scene)}/${encodeURIComponent(node)}/${cel}`,
    { v },
  );
}

/** Export / render file inside the workspace. */
export function fileUrl(path: string): string {
  return serverUrl("/files", { path });
}

/** `data:` URL for a tool image. */
export function imageDataUrl(img: ToolImage): string {
  return `data:${img.mime};base64,${img.data}`;
}

/* ------------------------------------------------------- generic + area endpoints */

/** `GET` a JSON endpoint on the studio server (auth, errors and reachability handled). */
export function apiGet<T = unknown>(
  path: string,
  query?: Record<string, string | number | boolean | null | undefined>,
  opts?: RequestOptions,
): Promise<T> {
  const url = query ? serverUrl(path, query).slice(server.base.length) : path;
  return getJson<T>(url, opts);
}

/** `POST` JSON to an endpoint on the studio server. */
export function apiPost<T = unknown>(path: string, json: unknown = {}, opts?: RequestOptions): Promise<T> {
  return postJson<T>(path, json, opts);
}

/** `DELETE` an endpoint on the studio server. */
export async function apiDelete<T = unknown>(path: string, opts?: RequestOptions): Promise<T> {
  const res = await request(path, { method: "DELETE", signal: opts?.signal });
  const body = await readJsonBody(res);
  if (!res.ok) throw new ToolError(httpError(res, body), res.status);
  return body as T;
}

/** An assistant thread in the list. */
export interface AssistantThreadInfo {
  id: string;
  title: string;
  updated_ms: number;
  model?: string;
  project?: string;
}

/** `GET /api/assistant/threads?project`. */
export async function assistantThreads(project?: string | null, opts?: RequestOptions): Promise<AssistantThreadInfo[]> {
  const body = await apiGet<unknown>("/api/assistant/threads", { project: project ?? undefined }, opts);
  const rows = isRecord(body) && Array.isArray(body.threads) ? body.threads : Array.isArray(body) ? body : [];
  return rows.filter(isRecord) as unknown as AssistantThreadInfo[];
}

/** `GET /api/assistant/threads/:id`: the thread with its messages (shape owned by the engine). */
export function assistantThread<T = Record<string, unknown>>(id: string, opts?: RequestOptions): Promise<T> {
  return getJson<T>(`/api/assistant/threads/${encodeURIComponent(id)}`, opts);
}

/** `POST /api/assistant/send` → the thread id; the reply streams as `assistant` events. */
export async function assistantSend(
  req: {
    thread?: string | null;
    project?: string | null;
    scene?: string | null;
    text: string;
    images?: { mime: string; data: string }[];
    selection?: string[];
  },
  opts?: RequestOptions,
): Promise<string> {
  const body = await postJson<unknown>("/api/assistant/send", req, opts);
  return isRecord(body) && typeof body.thread === "string" ? body.thread : String(req.thread ?? "");
}

/** `POST /api/assistant/cancel`. */
export async function assistantCancel(thread: string, opts?: RequestOptions): Promise<void> {
  await postJson<unknown>("/api/assistant/cancel", { thread }, opts);
}

/** `POST /api/assistant/approve`: answer an approval card. */
export async function assistantApprove(thread: string, call: string, decision: "allow" | "always" | "deny", opts?: RequestOptions): Promise<void> {
  await postJson<unknown>("/api/assistant/approve", { thread, call, decision }, opts);
}

/** `DELETE /api/assistant/threads/:id`. */
export async function assistantDelete(thread: string, opts?: RequestOptions): Promise<void> {
  await apiDelete<unknown>(`/api/assistant/threads/${encodeURIComponent(thread)}`, opts);
}

/** `GET /api/settings`: the whole settings.json (typed by the engine; see Settings area). */
export function getSettings<T = Record<string, unknown>>(opts?: RequestOptions): Promise<T> {
  return getJson<T>("/api/settings", opts);
}

/** `POST /api/settings`: deep-merge a patch (null removes a key); returns the new settings. */
export function patchSettings<T = Record<string, unknown>>(patch: Record<string, unknown>, opts?: RequestOptions): Promise<T> {
  return postJson<T>("/api/settings", patch, opts);
}

/** `GET /api/secrets`: which secrets are set, e.g. `{secrets: {anthropic_api_key: true}}` (values never leave the engine). */
export async function getSecrets(opts?: RequestOptions): Promise<Record<string, boolean>> {
  const body = await getJson<unknown>("/api/secrets", opts);
  const map = isRecord(body) && isRecord(body.secrets) ? body.secrets : isRecord(body) ? body : {};
  const out: Record<string, boolean> = {};
  for (const [k, v] of Object.entries(map)) out[k] = Boolean(v);
  return out;
}

/** `POST /api/secrets`: set (or clear with null) one secret. */
export async function setSecret(name: string, value: string | null, opts?: RequestOptions): Promise<void> {
  await postJson<unknown>("/api/secrets", { name, value }, opts);
}

/** How agents connect to this studio (`GET /api/connect`, person only). */
export interface ConnectInfo {
  /** Server origin, e.g. http://127.0.0.1:4777 */
  url: string;
  port: number;
  /** Streamable-HTTP MCP endpoint. */
  mcp_url: string;
  /** Bearer token for MCP clients. */
  token: string;
  /** stdio command for MCP clients that spawn servers. */
  stdio: string;
}

/** `GET /api/connect`. */
export function connectInfo(opts?: RequestOptions): Promise<ConnectInfo> {
  return getJson<ConnectInfo>("/api/connect", opts);
}

/**
 * `POST /api/token/regenerate` → the new bearer token, for agents and scripts
 * (the UI never uses it; the response renews this window's cookie).
 */
export async function regenerateToken(opts?: RequestOptions): Promise<string> {
  const body = await postJson<unknown>("/api/token/regenerate", {}, opts);
  return isRecord(body) && typeof body.token === "string" ? body.token : "";
}
