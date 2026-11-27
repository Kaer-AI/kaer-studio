/**
 * Keeps the app store in sync with the server: the window's sign-in, then
 * `/api/state` on boot and on reconnect, the `/events` stream for presence,
 * jobs, projects and scenes, and the person's focus. Also hosts the
 * server-backed actions the shell uses.
 */
import {
  call,
  getState,
  onReachability,
  onSignedOut,
  setFocus as postFocus,
  signIn,
  toJob,
  toSceneSummary,
  toSession,
  ToolError,
  type Focus,
  type SceneSummary,
  type Session,
} from "./api";
import { sessionColor } from "./agents";
import { events, type FocusEvent, type JobEvent, type SessionEvent } from "./events";
import { app, patchServer, toast } from "./store";

let booted = false;
let inflight: Promise<void> | null = null;
let rerun = false;

/** Start syncing (idempotent). Called once by main.tsx. */
export function boot(): void {
  if (booted) return;
  booted = true;
  onReachability((ok) => {
    patchServer((s) => {
      if (!ok) return { status: "offline", error: s.error ?? "Server unreachable" };
      // Reaching the server says nothing about this window's session.
      return s.status === "signed-out" ? {} : { status: "online", error: null };
    });
  });
  onSignedOut(() => {
    patchServer({ status: "signed-out", error: "This window is signed out of Kaer Studio" });
    // Its sign-in is spent: stop reconnecting until the person retries.
    events.close();
  });
  events.onState(() => {
    if (events.state === "open") {
      patchServer({ status: "online", error: null });
      void refreshState();
    } else if (events.state === "closed") {
      // Dropped or refused: /api/state tells a server that is down (offline)
      // from one that no longer knows this window (401, signed out).
      void refreshState();
    }
  });
  events.subscribe("hello", (e) => patchServer({ version: e.version || app.get().server.version }));
  events.subscribe("session", applySession);
  events.subscribe("job", applyJob);
  events.subscribe("projects.changed", () => void refreshState());
  events.subscribe("settings.changed", () => void refreshState());
  events.subscribe("resync", () => {
    void refreshState();
    const p = app.get().server.focus.project;
    if (p) void loadScenes(p);
  });
  events.subscribe("project.changed", () => void refreshState());
  events.subscribe("scene.list", (e) => {
    if (e.project === app.get().server.focus.project) void loadScenes(e.project);
  });
  events.subscribe("scene.changed", (e) => {
    patchServer((s) =>
      s.scenesFor === e.project && s.scenes.some((x) => x.id === e.scene)
        ? { scenes: s.scenes.map((x) => (x.id === e.scene ? { ...x, rev: e.rev } : x)) }
        : {},
    );
  });
  events.subscribe("focus", (e) => {
    const prev = app.get().server.focus;
    const focus = focusFrom(prev, e);
    patchServer({ focus });
    if (focus.project && focus.project !== prev.project) void loadScenes(focus.project);
  });
  // The sign-in goes first: requests wait for it, and the stream needs its cookie.
  void signIn().then(() => {
    void refreshState();
    events.connect();
  });
}

/**
 * The focus a `focus` event asks for. Omitted fields keep their value; another
 * project starts at frame 0 on the named scene, else on its first one (which
 * {@link loadScenes} picks).
 */
function focusFrom(prev: Focus, e: FocusEvent): Focus {
  const project = nonEmpty(e.project) ?? prev.project;
  const moved = project !== prev.project;
  const scene = nonEmpty(e.scene) ?? (moved ? null : prev.scene);
  const frame = typeof e.frame === "number" && Number.isFinite(e.frame) ? e.frame : !moved && scene === prev.scene ? prev.frame : 0;
  return { project, scene, frame };
}

function nonEmpty(v: unknown): string | null {
  return typeof v === "string" && v ? v : null;
}

/** Re-read `/api/state` (coalesces concurrent calls). */
export function refreshState(): Promise<void> {
  if (inflight) {
    rerun = true;
    return inflight;
  }
  inflight = (async () => {
    try {
      do {
        rerun = false;
        await loadState();
      } while (rerun);
    } finally {
      inflight = null;
    }
  })();
  return inflight;
}

async function loadState(): Promise<void> {
  try {
    const st = await getState();
    const prev = app.get().server;
    const sessions = mergeSessions(prev.sessions, st.sessions);
    let focus = st.focus;
    // Keep the local focus when the server has none (fresh server) but the project still exists.
    if (!focus.project && prev.focus.project && st.projects.some((p) => p.id === prev.focus.project)) focus = prev.focus;
    if (!focus.project && st.projects.length > 0) focus = { project: st.projects[0].id, scene: null, frame: 0 };
    if (focus.project && !st.projects.some((p) => p.id === focus.project)) {
      focus = { project: st.projects[0]?.id ?? null, scene: null, frame: 0 };
    }
    patchServer({
      status: "online",
      error: null,
      loaded: true,
      workspace: st.workspace,
      version: st.version ?? prev.version,
      projects: st.projects,
      focus,
      sessions,
      jobs: st.jobs.length || !prev.loaded ? st.jobs : prev.jobs,
      settings: st.settings,
      ffmpeg: st.ffmpeg,
    });
    if (focus.project && (focus.project !== prev.scenesFor || prev.scenes.length === 0)) await loadScenes(focus.project);
    if (!focus.project) patchServer({ scenes: [], scenesFor: null });
  } catch (err) {
    const msg = err instanceof ToolError ? err.message : "Server unreachable";
    patchServer({ error: msg, ...(err instanceof ToolError && err.code === "unreachable" ? { status: "offline" as const } : {}) });
  }
}

function mergeSessions(prev: Session[], next: Session[]): Session[] {
  // Arrival order: keep known sessions where they were, append new ones.
  const byId = new Map(next.map((s) => [s.id, s]));
  const out: Session[] = [];
  for (const p of prev) {
    const n = byId.get(p.id);
    if (n) {
      out.push({ ...n, color: sessionColor(n.id, n.color) });
      byId.delete(p.id);
    }
  }
  for (const n of byId.values()) out.push({ ...n, color: sessionColor(n.id, n.color) });
  return out;
}

function applySession(e: SessionEvent): void {
  const s = toSession(e);
  if (!s) return;
  patchServer((srv) => {
    if (s.state === "left") return { sessions: srv.sessions.filter((x) => x.id !== s.id) };
    const color = sessionColor(s.id, e.color);
    // A live event: the agent was seen now, whatever the event carries.
    const seen = { color, last_seen_ms: s.last_seen_ms ?? Date.now() };
    const i = srv.sessions.findIndex((x) => x.id === s.id);
    if (i < 0) return { sessions: [...srv.sessions, { ...s, ...seen }] };
    const sessions = srv.sessions.slice();
    sessions[i] = { ...sessions[i], ...s, ...seen };
    return { sessions };
  });
}

function applyJob(e: JobEvent): void {
  const j = toJob(e);
  if (!j) return;
  patchServer((srv) => {
    const i = srv.jobs.findIndex((x) => x.id === j.id);
    if (i < 0) return { jobs: [j, ...srv.jobs] };
    const jobs = srv.jobs.slice();
    jobs[i] = j;
    return { jobs };
  });
}

/** Load the scene list of a project into `server.scenes`. */
export async function loadScenes(project: string): Promise<SceneSummary[]> {
  try {
    const r = await call<unknown>("scene", { action: "list", project });
    const raw = Array.isArray(r.data)
      ? r.data
      : r.data && typeof r.data === "object" && Array.isArray((r.data as { scenes?: unknown }).scenes)
        ? (r.data as { scenes: unknown[] }).scenes
        : [];
    const scenes = raw.map(toSceneSummary).filter((s): s is SceneSummary => s !== null);
    patchServer((s) => {
      if (s.focus.project !== project) return { scenes, scenesFor: project };
      const scene = s.focus.scene && scenes.some((x) => x.id === s.focus.scene) ? s.focus.scene : scenes[0]?.id ?? null;
      return { scenes, scenesFor: project, focus: { ...s.focus, scene } };
    });
    return scenes;
  } catch {
    return [];
  }
}

/** Switch the person's project (local focus + `POST /api/focus`). */
export async function openProject(id: string): Promise<void> {
  const prev = app.get().server.focus;
  if (prev.project === id) return;
  patchServer({ focus: { project: id, scene: null, frame: 0 }, scenes: [], scenesFor: null });
  const scenes = await loadScenes(id);
  await pushFocus({ project: id, scene: scenes[0]?.id ?? null, frame: 0 });
}

/** Switch the person's scene in the current project. */
export async function openScene(id: string, frame = 0): Promise<void> {
  const f = app.get().server.focus;
  patchServer({ focus: { ...f, scene: id, frame } });
  await pushFocus({ project: f.project, scene: id, frame });
}

/** Set the current frame (no server round trip beyond the focus post). */
export async function setFrame(frame: number): Promise<void> {
  const f = app.get().server.focus;
  if (f.frame === frame) return;
  patchServer({ focus: { ...f, frame } });
  await pushFocus({ ...f, frame });
}

async function pushFocus(f: { project: string | null; scene: string | null; frame: number }): Promise<void> {
  try {
    await postFocus(f);
  } catch {
    /* offline: the banner already says so; focus is re-sent on the next change */
  }
}

/** Project templates (docs/TOOLS.md). */
export type ProjectTemplate = "blank" | "painting" | "anime" | "storyboard";

/** Arguments for {@link createProject}. */
export interface CreateProjectArgs {
  name: string;
  template: ProjectTemplate;
  width: number;
  height: number;
  fps: number;
  brief?: string;
}

/** `project {action:"create"}`, then focus the new project. Throws ToolError. */
export async function createProject(args: CreateProjectArgs): Promise<string> {
  const r = await call<Record<string, unknown> | null>("project", { action: "create", ...args });
  const d = r.data ?? {};
  const nested = d.project && typeof d.project === "object" ? (d.project as Record<string, unknown>) : null;
  const id = String(d.id ?? nested?.id ?? d.slug ?? slugify(args.name));
  await refreshState();
  patchServer({ focus: { project: id, scene: null, frame: 0 }, scenes: [], scenesFor: null });
  const scenes = await loadScenes(id);
  await pushFocus({ project: id, scene: scenes[0]?.id ?? null, frame: 0 });
  toast(`Created ${args.name}`, { tone: "ok" });
  return id;
}

/** Retry now: state + event stream. */
export function retryConnection(): void {
  patchServer({ status: "connecting" });
  events.reconnectNow();
  void refreshState();
}

/** Same slug rule as project ids ("Sakura Run" → "sakura-run"). */
export function slugify(name: string): string {
  return (
    name
      .normalize("NFKD")
      .replace(/[̀-ͯ]/g, "")
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "project"
  );
}
