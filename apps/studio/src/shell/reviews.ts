/**
 * Review requests (`review` tool) shared by the Agents area and the Rail's
 * pending badge. Loaded for the focused project and kept fresh by `review`
 * events (which may come from any project).
 *
 * Shapes are parsed tolerantly: `review list` data may be an array or
 * `{reviews: [...]}`; a review's render may be an asset hash, a workspace path,
 * a URL, base64 data or absent (then the scene thumbnail at `frame` is shown).
 */
import { assetUrl, call, fileUrl, thumbUrl } from "../lib/api";
import { events } from "../lib/events";
import { toMillis } from "../lib/format";
import { app, createStore, useStore } from "../lib/store";
import { isRecord, listOf, num, objectOf, str } from "./feedback";

/** Normalised review status. */
export type ReviewStatus = "pending" | "approved" | "changes" | "other";

/** A review request as the UI shows it. */
export interface Review {
  id: string;
  project: string;
  scene?: string;
  frame: number;
  message: string;
  status: ReviewStatus;
  /** Raw status string from the server (shown when `other`). */
  rawStatus: string;
  author?: string;
  session?: string;
  color?: string;
  /** Epoch ms / ISO when requested. */
  created?: string | number;
  /** The person's note on a decision. */
  note?: string;
  /** Image URL for the card. */
  image?: string;
}

const HASH = /^[0-9a-f]{32,64}$/i;

function normStatus(s: string): ReviewStatus {
  const v = s.toLowerCase();
  if (["pending", "open", "requested", "waiting", "new"].includes(v)) return "pending";
  if (["approved", "approve", "accepted", "ok"].includes(v)) return "approved";
  if (["changes", "changes_requested", "request_changes", "rejected", "changes-requested"].includes(v)) return "changes";
  return "other";
}

function imageFrom(raw: unknown, project: string): string | undefined {
  if (typeof raw === "string" && raw) {
    if (/^(https?:|data:|blob:)/.test(raw) || raw.startsWith("/")) {
      return raw.startsWith("/") && !raw.startsWith("/api") && !raw.startsWith("/assets") ? fileUrl(raw) : raw;
    }
    if (HASH.test(raw)) return assetUrl(project, raw);
    return fileUrl(raw);
  }
  if (isRecord(raw)) {
    const data = str(raw.data);
    if (data) return `data:${str(raw.mime) ?? "image/png"};base64,${data}`;
    return imageFrom(raw.url ?? raw.hash ?? raw.asset ?? raw.path, project);
  }
  return undefined;
}

/** Normalise one review (null when it has no id). */
export function toReview(raw: unknown, fallbackProject: string | null): Review | null {
  if (!isRecord(raw)) return null;
  const id = raw.id != null ? String(raw.id) : "";
  const project = str(raw.project) ?? fallbackProject ?? "";
  if (!id || !project) return null;
  const rawStatus = str(raw.status) ?? str(raw.decision) ?? "pending";
  const scene = str(raw.scene);
  const frame = num(raw.frame) ?? 0;
  const author = str(raw.author) ?? str(raw.agent) ?? str(raw.by) ?? (isRecord(raw.caller) ? str(raw.caller.name) : undefined);
  const image =
    imageFrom(raw.image ?? raw.render ?? raw.asset ?? raw.render_asset ?? raw.thumb ?? raw.image_url, project) ??
    (scene ? thumbUrl({ project, scene, frame, size: 768 }) : undefined);
  return {
    id,
    project,
    scene,
    frame,
    message: str(raw.message) ?? str(raw.text) ?? "",
    status: normStatus(rawStatus),
    rawStatus,
    author,
    session: str(raw.session),
    color: str(raw.color),
    created: (typeof raw.created === "string" || typeof raw.created === "number" ? raw.created : undefined) ??
      (typeof raw.created_at === "string" || typeof raw.created_at === "number" ? raw.created_at : undefined) ??
      (typeof raw.at === "string" || typeof raw.at === "number" ? raw.at : undefined),
    note: str(raw.note) ?? str(raw.decision_note),
    image,
  };
}

/** Reviews known to the UI. */
export interface ReviewsState {
  byId: Record<string, Review>;
  loading: boolean;
  error: string | null;
  /** Project the last list was for. */
  loadedFor: string | null;
}

/** The review store. */
export const reviewStore = createStore<ReviewsState>({ byId: {}, loading: false, error: null, loadedFor: null });

function upsert(list: Review[], replaceProject?: string): void {
  reviewStore.update((s) => {
    const byId: Record<string, Review> = {};
    for (const [k, v] of Object.entries(s.byId)) if (v.project !== replaceProject) byId[k] = v;
    for (const r of list) byId[r.id] = r;
    return { ...s, byId };
  });
}

/** `review list` for a project (default: the focused one). */
export async function loadReviews(project: string | null = app.get().server.focus.project): Promise<void> {
  if (!project) return;
  reviewStore.update((s) => ({ ...s, loading: true, error: null }));
  try {
    const r = await call("review", { action: "list", project });
    const list = listOf(r.data, "reviews", "items")
      .map((x) => toReview(x, project))
      .filter((x): x is Review => x !== null);
    upsert(list, project);
    reviewStore.update((s) => ({ ...s, loading: false, loadedFor: project }));
  } catch (err) {
    const msg = err instanceof Error ? err.message : "Could not load reviews";
    reviewStore.update((s) => ({ ...s, loading: false, error: msg, loadedFor: project }));
  }
}

async function loadOne(project: string, id: string): Promise<void> {
  try {
    const r = await call("review", { action: "get", project, id });
    const rv = toReview(objectOf(r.data, "review"), project);
    if (rv) upsert([rv]);
  } catch {
    /* the next list refresh catches up */
  }
}

/** Decision values sent to `review {action:"decide"}`. */
export type Decision = "approve" | "changes";

/**
 * `review {action:"decide", project, id, status: "approved"|"changes", note?}`
 * (person only). Returns the result text.
 */
export async function decideReview(r: Review, decision: Decision, note?: string): Promise<string> {
  const status = decision === "approve" ? "approved" : "changes";
  const res = await call("review", { action: "decide", project: r.project, id: r.id, status, ...(note ? { note } : {}) });
  const next = toReview(objectOf(res.data, "review"), r.project);
  upsert([next && next.id === r.id ? next : { ...r, status, rawStatus: status, note: note || r.note }]);
  return res.text;
}

/** Drop reviews of projects not in `keep` (deleted or no longer listed). */
export function pruneReviews(keep: ReadonlySet<string>): void {
  const s = reviewStore.get();
  if (Object.values(s.byId).every((r) => keep.has(r.project))) return;
  reviewStore.update((st) => {
    const byId: Record<string, Review> = {};
    for (const [k, v] of Object.entries(st.byId)) if (keep.has(v.project)) byId[k] = v;
    return { ...st, byId, loadedFor: st.loadedFor && keep.has(st.loadedFor) ? st.loadedFor : null };
  });
}

/** Drop every review of `project` (after it was deleted). */
export function forgetProjectReviews(project: string): void {
  const keep = new Set(Object.values(reviewStore.get().byId).map((r) => r.project));
  keep.delete(project);
  pruneReviews(keep);
}

let started = false;

/** Keep reviews fresh (idempotent): focus project changes, `review` events, reconnects. */
export function startReviewSync(): void {
  if (started) return;
  started = true;
  let lastProject: string | null = null;
  let lastProjects: unknown = null;
  app.subscribe(() => {
    const { focus, status, loaded, projects } = app.get().server;
    if (loaded && projects !== lastProjects) {
      lastProjects = projects;
      pruneReviews(new Set(projects.map((p) => p.id)));
    }
    if (status === "online" && focus.project && focus.project !== lastProject) {
      lastProject = focus.project;
      void loadReviews(focus.project);
    }
  });
  events.subscribe("review", (e) => {
    const known = reviewStore.get().byId[e.id];
    if (known) upsert([{ ...known, status: normStatus(e.status), rawStatus: e.status }]);
    void loadOne(e.project, e.id);
  });
  events.subscribe("resync", () => void loadReviews());
  events.onState(() => {
    if (events.state === "open") void loadReviews();
  });
}

/** Reviews newest first (stable by id when times are missing). */
export function sortedReviews(s: ReviewsState): Review[] {
  return Object.values(s.byId).sort((a, b) => {
    const ta = a.created != null ? toMillis(a.created) || 0 : 0;
    const tb = b.created != null ? toMillis(b.created) || 0 : 0;
    return tb - ta || b.id.localeCompare(a.id);
  });
}

/** React: number of pending reviews (Rail badge). */
export function usePendingReviewCount(): number {
  return useStore(reviewStore, (s) => Object.values(s.byId).filter((r) => r.status === "pending").length);
}

/** React: the review store. */
export function useReviews<T>(selector: (s: ReviewsState) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(reviewStore, selector, equal);
}
