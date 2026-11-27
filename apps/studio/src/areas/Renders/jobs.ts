/**
 * Export jobs as the Renders area, the Board's film export and the top-bar
 * Export menu see them: a module store fed by `job {action:"list"}`, the
 * `job` event stream (raw, so errors and results survive) and `/api/state`.
 *
 * Shapes are parsed tolerantly (kaer-export `JobInfo`: id, kind, title,
 * status, progress, message?, result?: {path, paths, bytes, mime, width,
 * height, frames, duration_s, warnings}, error?: {code, message, hint, at},
 * created_ms, started_ms?, finished_ms?). Tool results (`job`, `export`)
 * carry the same fields flat: the result's keys sit beside `id`, no `result`.
 * Exports this window queued toast again when they end (done or failed).
 */
import { call, toErrorInfo, ToolError, type Job, type ToolErrorInfo } from "../../lib/api";
import { events } from "../../lib/events";
import { createStore, shallowEqual, toast, useServer, useStore } from "../../lib/store";
import { navigate } from "../../lib/router";

/* ------------------------------------------------------------ types */

/** What a finished export produced. */
export interface JobOutput {
  /** Main file (or folder for `frames`). */
  path: string | null;
  /** Every file written (frames, sidecars). */
  paths: string[];
  bytes?: number;
  mime?: string;
  width?: number;
  height?: number;
  frames?: number;
  durationS?: number;
  warnings: string[];
}

/** One job row. */
export interface JobRow {
  id: string;
  kind: string;
  title: string;
  status: string;
  /** 0..1 */
  progress: number;
  message?: string;
  output: JobOutput | null;
  error: ToolErrorInfo | null;
  created?: number;
  finished?: number;
}

/** Statuses that will not change any more. */
export const TERMINAL = new Set(["done", "failed", "cancelled"]);

/** True while a job is queued or running. */
export function isLive(j: { status: string }): boolean {
  return !TERMINAL.has(j.status);
}

/* ------------------------------------------------------------ parsing */

function rec(v: unknown): Record<string, unknown> | null {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}
function str(v: unknown): string | undefined {
  return typeof v === "string" && v ? v : undefined;
}
function num(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

/** Normalise a job result (`JobResult`, a bare path string, or `{file}`). */
export function toOutput(raw: unknown): JobOutput | null {
  if (typeof raw === "string" && raw) return { path: raw, paths: [raw], warnings: [] };
  const r = rec(raw);
  if (!r) return null;
  const paths = Array.isArray(r.paths) ? r.paths.filter((p): p is string => typeof p === "string" && !!p) : [];
  const path = str(r.path) ?? str(r.file) ?? paths[0] ?? null;
  if (!path && paths.length === 0) return null;
  return {
    path,
    paths: paths.length ? paths : path ? [path] : [],
    bytes: num(r.bytes),
    mime: str(r.mime),
    width: num(r.width),
    height: num(r.height),
    frames: num(r.frames),
    durationS: num(r.duration_s),
    warnings: Array.isArray(r.warnings) ? r.warnings.filter((w): w is string => typeof w === "string") : [],
  };
}

/** A job's output: the nested `result` (`JobInfo`, job events) or the flat result fields of tool results. */
function outputOf(r: Record<string, unknown>): JobOutput | null {
  return toOutput(r.result ?? (r.path != null || r.paths != null ? r : null));
}

/** Normalise a raw job (`JobInfo`, a job event, a tool result's flat job, or `{job: …}`). */
export function toJobRow(raw: unknown): JobRow | null {
  const outer = rec(raw);
  if (!outer) return null;
  const r = rec(outer.job) ?? outer;
  const id = r.id != null ? String(r.id) : r.job_id != null ? String(r.job_id) : "";
  if (!id) return null;
  const p = num(r.progress) ?? 0;
  const status = str(r.status) ?? "queued";
  const err = r.error != null ? toErrorInfo(r.error, "Export failed") : null;
  return {
    id,
    kind: str(r.kind) ?? "export",
    title: str(r.title) ?? str(r.kind) ?? "Export",
    status,
    progress: Math.min(1, Math.max(0, p > 1 ? p / 100 : p)),
    message: str(r.message),
    output: outputOf(r),
    error: err ?? (status === "failed" && str(r.message) ? { code: "internal", message: str(r.message)! } : null),
    created: num(r.created_ms),
    finished: num(r.finished_ms),
  };
}

function fromStoreJob(j: Job): JobRow {
  return {
    id: j.id,
    kind: j.kind,
    title: j.title,
    status: j.status,
    progress: j.progress,
    message: j.message,
    output: toOutput(j.result),
    error: j.status === "failed" && j.message ? { code: "internal", message: j.message } : null,
  };
}

/** Merge two views of the same job: newer status wins, known fields are kept. */
function mergeRow(a: JobRow | undefined, b: JobRow): JobRow {
  if (!a) return b;
  if (TERMINAL.has(a.status) && !TERMINAL.has(b.status)) return a;
  return {
    ...a,
    ...b,
    message: b.message ?? a.message,
    output: b.output ?? a.output,
    error: b.error ?? a.error,
    created: b.created ?? a.created,
    finished: b.finished ?? a.finished,
  };
}

/* ------------------------------------------------------------ store */

interface JobsState {
  byId: Record<string, JobRow>;
  /** Arrival order (newest first). */
  order: string[];
  loaded: boolean;
  loading: boolean;
  error: string | null;
}

const jobs = createStore<JobsState>({ byId: {}, order: [], loaded: false, loading: false, error: null });

/** Put one job into the store (from an event, a list or an export result). */
export function upsertJob(row: JobRow): void {
  const prev = jobs.get().byId[row.id];
  const next = mergeRow(prev, row);
  if (prev && shallowEqual(prev, next)) return;
  jobs.update((s) => ({ ...s, byId: { ...s.byId, [row.id]: next }, order: s.byId[row.id] ? s.order : [row.id, ...s.order] }));
  announceEnd(prev, next);
}

/** Exports this window queued with a toast: a second toast says how each one ended, wherever the person is. */
const announce = new Set<string>();

function announceEnd(prev: JobRow | undefined, next: JobRow | undefined): void {
  if (!next || !announce.has(next.id) || !TERMINAL.has(next.status) || (prev && TERMINAL.has(prev.status))) return;
  announce.delete(next.id);
  const view = { label: "View", run: () => navigate("renders", [next.id]) };
  if (next.status === "done") {
    const file = next.output?.path?.split(/[\\/]/).pop();
    toast(file ? `Exported ${file}` : `Exported: ${next.title}`, { tone: "ok", action: view });
  } else if (next.status === "failed") {
    toast(`Export failed: ${next.error?.message ?? next.title}`, { tone: "danger", action: view });
  }
}

let wired = false;
function wire(): void {
  if (wired) return;
  wired = true;
  events.subscribe("job", (e) => {
    const row = toJobRow(e);
    if (row) upsertJob(row);
  });
  events.onState(() => {
    if (events.state === "open") void refreshJobs();
  });
}

/** Re-read `job {action:"list"}` into the store. */
export async function refreshJobs(): Promise<void> {
  wire();
  if (jobs.get().loading) return;
  jobs.update((s) => ({ ...s, loading: true }));
  try {
    const r = await call<unknown>("job", { action: "list" });
    const d = r.data;
    const list = Array.isArray(d) ? d : Array.isArray(rec(d)?.jobs) ? (rec(d)!.jobs as unknown[]) : [];
    const rows = list.map(toJobRow).filter((x): x is JobRow => x !== null);
    const before = jobs.get().byId;
    jobs.update((s) => {
      const byId = { ...s.byId };
      for (const row of rows) byId[row.id] = mergeRow(byId[row.id], row);
      const listed = rows.map((x) => x.id);
      const rest = s.order.filter((id) => !listed.includes(id));
      return { byId, order: [...rest.filter((id) => isLive(byId[id])), ...listed, ...rest.filter((id) => !isLive(byId[id]))], loaded: true, loading: false, error: null };
    });
    // Ended while the event stream was away (a reconnect re-lists).
    for (const row of rows) announceEnd(before[row.id], jobs.get().byId[row.id]);
  } catch (err) {
    jobs.update((s) => ({ ...s, loading: false, loaded: true, error: err instanceof ToolError ? err.message : "Could not list jobs" }));
  }
}

/** Sort: live jobs first, then newest first (created, else arrival). */
function sortRows(rows: JobRow[], order: string[]): JobRow[] {
  const pos = new Map(order.map((id, i) => [id, i]));
  return rows.slice().sort((a, b) => {
    const la = isLive(a) ? 0 : 1;
    const lb = isLive(b) ? 0 : 1;
    if (la !== lb) return la - lb;
    if (a.created != null && b.created != null && a.created !== b.created) return b.created - a.created;
    return (pos.get(a.id) ?? 1e9) - (pos.get(b.id) ?? 1e9) || a.id.localeCompare(b.id);
  });
}

/** React: every known job (store + `server.jobs`), live first. */
export function useJobs(): { rows: JobRow[]; loaded: boolean; error: string | null } {
  wire();
  const state = useStore(jobs, (s) => s);
  const serverJobs = useServer((s) => s.jobs);
  const merged: Record<string, JobRow> = { ...state.byId };
  const order = [...state.order];
  for (const j of serverJobs) {
    const known = merged[j.id];
    merged[j.id] = known ? mergeRow(fromStoreJob(j), known) : fromStoreJob(j);
    if (!known) order.push(j.id);
  }
  return { rows: sortRows(Object.values(merged), order), loaded: state.loaded, error: state.error };
}

/** React: one job by id (null until known). */
export function useJob(id: string | null): JobRow | null {
  const { rows } = useJobs();
  return id ? rows.find((r) => r.id === id) ?? null : null;
}

/** Cancel a running or queued job. */
export async function cancelJob(id: string): Promise<void> {
  try {
    const r = await call<unknown>("job", { action: "cancel", id });
    const row = toJobRow(r.data);
    if (row) upsertJob(row);
  } catch (err) {
    toast(errorLine(err, "Cancel failed"), { tone: "danger" });
  }
}

/* ------------------------------------------------------------ export */

/** One-line error for a toast: message plus hint. */
export function errorLine(err: unknown, fallback: string): string {
  if (err instanceof ToolError) return err.hint ? `${err.message} — ${err.hint}` : err.message;
  return fallback;
}

/**
 * Queue an `export` job as the person. Returns the job id (or null on error,
 * after a toast). The job is put into the store right away so inline progress
 * shows before the first event.
 */
export async function startExport(args: Record<string, unknown>, label: string, opts: { toast?: boolean } = {}): Promise<string | null> {
  wire();
  try {
    const r = await call<unknown>("export", args);
    const row = toJobRow(r.data) ?? jobFromText(r.text, label);
    if (opts.toast !== false) {
      toast(`Export queued: ${label}`, {
        tone: "accent",
        action: { label: "View", run: () => navigate("renders", row ? [row.id] : []) },
      });
      // A second toast when it ends (after this one, even when it is done already).
      if (row) announce.add(row.id);
    }
    if (row) upsertJob({ ...row, title: row.title === row.kind || row.title === "Export" ? label : row.title });
    return row?.id ?? null;
  } catch (err) {
    toast(errorLine(err, "Export failed"), { tone: "danger" });
    return null;
  }
}

/** Fallback when data carries no job: read `job_12` out of the text line. */
function jobFromText(text: string, label: string): JobRow | null {
  const m = /\b(job_[A-Za-z0-9]+)\b/.exec(text);
  return m ? { id: m[1], kind: "export", title: label, status: "queued", progress: 0, output: null, error: null } : null;
}

/* ------------------------------------------------------------ media */

/** How an output is shown in the viewer. */
export type MediaKind = "image" | "video" | "audio" | "svg" | "folder" | "file";

const EXT_KIND: Record<string, MediaKind> = {
  png: "image",
  apng: "image",
  jpg: "image",
  jpeg: "image",
  webp: "image",
  gif: "image",
  svg: "svg",
  mp4: "video",
  webm: "video",
  mov: "video",
  mp3: "audio",
  wav: "audio",
  ogg: "audio",
  m4a: "audio",
  flac: "audio",
  aac: "audio",
};

/** File extension of a path, lower case ("" when none). */
export function extOf(path: string): string {
  const base = baseName(path);
  const i = base.lastIndexOf(".");
  return i > 0 ? base.slice(i + 1).toLowerCase() : "";
}

/** Last path segment. */
export function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** Media kind of an output, by mime then extension. */
export function mediaKind(o: JobOutput): MediaKind {
  const mime = o.mime ?? "";
  if (mime === "inode/directory") return "folder";
  if (mime === "image/svg+xml") return "svg";
  if (mime.startsWith("image/")) return "image";
  if (mime.startsWith("video/")) return "video";
  if (mime.startsWith("audio/")) return "audio";
  const path = o.path ?? o.paths[0] ?? "";
  const k = EXT_KIND[extOf(path)];
  if (k) return k;
  if (o.paths.length > 1 && !extOf(path)) return "folder";
  return "file";
}

/** Image files inside a folder output (frames), in order. */
export function framePaths(o: JobOutput): string[] {
  return o.paths.filter((p) => EXT_KIND[extOf(p)] === "image");
}
