/**
 * Assistant state: the project's thread list, the open thread, and a
 * transcript per thread built from the persisted messages
 * (`GET /api/assistant/threads/:id`) plus the live `assistant` event stream
 * (text, thinking, tool_call, tool_result, approval, usage, superseded,
 * notice, done, error). Shapes are parsed tolerantly.
 */
import {
  assistantCancel,
  assistantDelete,
  assistantSend,
  assistantThread,
  assistantThreads,
  ToolError,
  type AssistantThreadInfo,
} from "../../../lib/api";
import { events, type AssistantEvent } from "../../../lib/events";
import { readJson, writeJson } from "../../../lib/storage";
import { createStore, toast, useStore } from "../../../lib/store";
import { studio } from "../state";

/* ------------------------------------------------------------------ model */

/** Where a tool call stands. */
export type ToolStatus = "running" | "waiting" | "done" | "error" | "denied" | "cancelled";

/** A tool call row. */
export interface ToolItem {
  kind: "tool";
  key: number;
  id: string;
  name: string;
  input: unknown;
  status: ToolStatus;
  preview: string;
  /** data: URLs of render thumbnails. */
  images: string[];
}

/** An approval card for an external tool call. */
export interface ApprovalItem {
  kind: "approval";
  key: number;
  id: string;
  name: string;
  input: unknown;
  reason: string;
  decided: "allow" | "always" | "deny" | null;
}

/** One transcript entry. */
export type Item =
  | { kind: "user"; key: number; text: string; images: string[]; context: string[] }
  | { kind: "text"; key: number; text: string }
  | { kind: "thinking"; key: number; text: string }
  | { kind: "notice"; key: number; text: string }
  | { kind: "error"; key: number; text: string }
  | ToolItem
  | ApprovalItem;

/** Token counts from `usage` events. */
export interface UsageInfo {
  input: number;
  output: number;
}

/** One thread's transcript. */
export interface ThreadView {
  items: Item[];
  running: boolean;
  loaded: boolean;
  loading: boolean;
  error: string | null;
  /** Index where the current provider turn started (`superseded` drops back to it). */
  turnStart: number;
  usage: UsageInfo | null;
}

/** Key of the transcript of a thread that has no id yet. */
export const NEW_THREAD = "__new__";

export interface AssistantState {
  /** Project the thread list belongs to. */
  project: string | null;
  threads: AssistantThreadInfo[];
  threadsLoading: boolean;
  threadsError: string | null;
  /** Open thread id; null = a new thread on the next send. */
  current: string | null;
  views: Record<string, ThreadView>;
}

export const assistant = createStore<AssistantState>({
  project: null,
  threads: [],
  threadsLoading: false,
  threadsError: null,
  current: null,
  views: {},
});

/** React: select from the assistant store. */
export function useAssistant<T>(sel: (s: AssistantState) => T, equal?: (a: T, b: T) => boolean): T {
  return useStore(assistant, sel, equal);
}

let seq = 1;
const nextKey = () => seq++;

const emptyView = (): ThreadView => ({ items: [], running: false, loaded: false, loading: false, error: null, turnStart: 0, usage: null });

function patchView(id: string, fn: (v: ThreadView) => ThreadView): void {
  assistant.update((s) => ({ ...s, views: { ...s.views, [id]: fn(s.views[id] ?? emptyView()) } }));
}

function errText(e: unknown): string {
  if (e instanceof ToolError) return e.hint ? `${e.message} — ${e.hint}` : e.message;
  return e instanceof Error ? e.message : String(e);
}

/* ------------------------------------------------------------------ parsing */

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** `data:` URL from `{media_type, data_b64}` or `{mime, data}`. */
export function imageUrl(raw: unknown): string | null {
  if (!isRecord(raw)) return null;
  const mime = typeof raw.media_type === "string" ? raw.media_type : typeof raw.mime === "string" ? raw.mime : "image/png";
  const data = typeof raw.data_b64 === "string" ? raw.data_b64 : typeof raw.data === "string" ? raw.data : null;
  if (!data) return null;
  return data.startsWith("data:") ? data : `data:${mime};base64,${data}`;
}

const SUMMARY_PREFIX = "This conversation was summarized";

/** Status word of the engine's display (`running|approval|done|error|denied|cancelled`). */
function toolStatus(raw: unknown, isError: unknown, fallback: ToolStatus): ToolStatus {
  switch (raw) {
    case "running":
    case "done":
    case "error":
    case "denied":
    case "cancelled":
      return raw;
    case "approval":
    case "waiting":
      return "waiting";
    default:
      return isError === true ? "error" : isError === false ? "done" : fallback;
  }
}

/** Context strings for a user bubble from the engine's `{project, scene, rev, frame, selection}`. */
function contextLines(ctx: unknown, nameOf: (id: string) => string): string[] {
  if (!isRecord(ctx)) return [];
  const sel = Array.isArray(ctx.selection) ? ctx.selection.filter((x): x is string => typeof x === "string") : [];
  return sel.length ? [`Selected: ${sel.map(nameOf).join(", ")}`] : [];
}

/** A finished reply's ending as a transcript line (cancelled, failed, step limit). */
function endingItem(reason: string, message: string, cancelled: boolean): Item | null {
  if (cancelled || reason === "cancelled") return { kind: "notice", key: nextKey(), text: "Stopped." };
  if (message) return { kind: reason === "error" || reason === "refusal" ? "error" : "notice", key: nextKey(), text: message };
  if (reason === "max_steps") return { kind: "notice", key: nextKey(), text: "Stopped after the step limit. Send a message to continue." };
  return null;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/**
 * Turn a thread's stored messages into transcript items. Reads the engine's
 * display form (`{role:"user", text, images, context}` /
 * `{role:"assistant", parts, stop_reason, message}`) and, tolerantly, provider
 * style `{role, content: [blocks]}` messages.
 */
export function itemsFromMessages(messages: unknown[], nameOf: (id: string) => string = (id) => id): Item[] {
  const items: Item[] = [];
  const tools = new Map<string, ToolItem>();
  for (const m of messages) {
    if (!isRecord(m)) continue;
    const role = m.role;
    if (role === "user" && typeof m.text === "string") {
      const images = Array.isArray(m.images) ? m.images.map(imageUrl).filter((u): u is string => !!u) : [];
      if (m.text.trim().startsWith(SUMMARY_PREFIX)) items.push({ kind: "notice", key: nextKey(), text: "Earlier messages were summarised to save context." });
      else if (m.text || images.length) items.push({ kind: "user", key: nextKey(), text: m.text, images, context: contextLines(m.context, nameOf) });
      continue;
    }
    if (role === "assistant" && Array.isArray(m.parts)) {
      for (const p of m.parts) {
        if (!isRecord(p)) continue;
        if (p.type === "text" && str(p.text).trim()) items.push({ kind: "text", key: nextKey(), text: str(p.text) });
        else if (p.type === "thinking" && str(p.text).trim()) items.push({ kind: "thinking", key: nextKey(), text: str(p.text) });
        else if (p.type === "error" && str(p.text)) items.push({ kind: "error", key: nextKey(), text: str(p.text) });
        else if (p.type === "tool") {
          items.push({
            kind: "tool",
            key: nextKey(),
            id: str(p.call) || str(p.id),
            name: str(p.name) || "tool",
            input: p.input ?? {},
            status: toolStatus(p.status, p.is_error, "done"),
            preview: str(p.text).slice(0, 600),
            images: Array.isArray(p.images) ? p.images.map(imageUrl).filter((u): u is string => !!u) : [],
          });
        }
      }
      const end = endingItem(str(m.stop_reason), str(m.message), false);
      // The live `error` event already left an error part with the same text.
      const last = items[items.length - 1];
      if (end && !(end.kind === "error" && last?.kind === "error" && last.text === end.text)) items.push(end);
      continue;
    }
    const blocks = Array.isArray(m.content) ? m.content : typeof m.content === "string" ? [{ type: "text", text: m.content }] : [];
    if (role === "user") {
      const texts: string[] = [];
      const context: string[] = [];
      const images: string[] = [];
      for (const b of blocks) {
        if (!isRecord(b)) continue;
        if (b.type === "text" && typeof b.text === "string") {
          const t = b.text.trim();
          if (t.startsWith("<context>")) context.push(t.replace(/^<context>\s*|\s*<\/context>$/g, ""));
          else if (t.startsWith(SUMMARY_PREFIX)) items.push({ kind: "notice", key: nextKey(), text: "Earlier messages were summarised to save context." });
          else texts.push(b.text);
        } else if (b.type === "image") {
          const u = imageUrl(b.source ?? b);
          if (u) images.push(u);
        } else if (b.type === "tool_result") {
          const id = typeof b.tool_use_id === "string" ? b.tool_use_id : "";
          const t = tools.get(id);
          if (!t) continue;
          const content = Array.isArray(b.content) ? b.content : typeof b.content === "string" ? [{ type: "text", text: b.content }] : [];
          t.preview = content
            .filter((c): c is Record<string, unknown> => isRecord(c) && c.type === "text")
            .map((c) => String(c.text ?? ""))
            .join("\n")
            .slice(0, 600);
          t.images = content.filter((c) => isRecord(c) && c.type === "image").map((c) => imageUrl(isRecord(c) ? c.source ?? c : c)).filter((u): u is string => !!u);
          t.status = b.is_error === true ? "error" : "done";
        }
      }
      if (texts.length || images.length) items.push({ kind: "user", key: nextKey(), text: texts.join("\n\n"), images, context });
    } else if (role === "assistant") {
      for (const b of blocks) {
        if (!isRecord(b)) continue;
        if (b.type === "text" && typeof b.text === "string" && b.text.trim()) items.push({ kind: "text", key: nextKey(), text: b.text });
        else if (b.type === "thinking" && typeof b.thinking === "string" && b.thinking.trim()) items.push({ kind: "thinking", key: nextKey(), text: b.thinking });
        else if (b.type === "tool_use") {
          const t: ToolItem = { kind: "tool", key: nextKey(), id: String(b.id ?? ""), name: String(b.name ?? "tool"), input: b.input ?? {}, status: "cancelled", preview: "", images: [] };
          tools.set(t.id, t);
          items.push(t);
        }
      }
    }
  }
  return items;
}

/** Messages array out of whatever `GET /api/assistant/threads/:id` returns. */
function messagesOf(body: unknown): unknown[] {
  if (Array.isArray(body)) return body;
  if (!isRecord(body)) return [];
  if (Array.isArray(body.messages)) return body.messages;
  if (isRecord(body.thread)) return messagesOf(body.thread);
  return [];
}

/* ------------------------------------------------------------------ events */

function pushOrAppend(items: Item[], kind: "text" | "thinking", text: string): Item[] {
  const last = items[items.length - 1];
  if (last && last.kind === kind) {
    const next = items.slice();
    next[next.length - 1] = { ...last, text: last.text + text };
    return next;
  }
  return [...items, { kind, key: nextKey(), text }];
}

function updateTool(items: Item[], id: string, fn: (t: ToolItem) => ToolItem): Item[] {
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const it = items[i];
    if (it.kind === "tool" && it.id === id) {
      const next = items.slice();
      next[i] = fn(it);
      return next;
    }
  }
  return items;
}

const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);

/** Token counts from the engine's `Usage` (cache reads and writes count as input). */
function toUsage(raw: unknown): UsageInfo | null {
  if (!isRecord(raw)) return null;
  return { input: num(raw.input_tokens) + num(raw.cache_read_tokens) + num(raw.cache_write_tokens), output: num(raw.output_tokens) };
}

/** Apply one live event to a thread's transcript. */
export function applyEvent(v: ThreadView, e: AssistantEvent): ThreadView {
  const s = (k: string) => (typeof e[k] === "string" ? (e[k] as string) : "");
  // The engine names the tool call `call`; `id` is accepted too.
  const callId = () => s("call") || s("id");
  switch (e.event) {
    case "text":
      return { ...v, running: true, items: pushOrAppend(v.items, "text", s("text")) };
    case "thinking":
      return { ...v, running: true, items: pushOrAppend(v.items, "thinking", s("text")) };
    case "tool_call": {
      const id = callId();
      if (v.items.some((it) => it.kind === "tool" && it.id === id)) return v;
      return { ...v, running: true, items: [...v.items, { kind: "tool", key: nextKey(), id, name: s("name") || "tool", input: e.input ?? {}, status: "running", preview: "", images: [] }] };
    }
    case "tool_result": {
      const imgs = Array.isArray(e.images) ? e.images.map(imageUrl).filter((u): u is string => !!u) : [];
      const preview = (s("text_preview") || s("text")).slice(0, 600);
      const status = toolStatus(e.status, e.is_error, "done");
      const id = callId();
      let items = updateTool(v.items, id, (t) => ({ ...t, status, preview, images: imgs }));
      if (items === v.items) {
        items = [...v.items, { kind: "tool", key: nextKey(), id, name: s("name") || "tool", input: {}, status, preview, images: imgs }];
      }
      return { ...v, items, turnStart: items.length };
    }
    case "approval": {
      const id = callId();
      if (v.items.some((it) => it.kind === "approval" && it.id === id)) return v;
      const items = updateTool(v.items, id, (t) => ({ ...t, status: "waiting" }));
      return { ...v, items: [...items, { kind: "approval", key: nextKey(), id, name: s("name") || "tool", input: e.input ?? {}, reason: s("summary") || s("reason"), decided: null }] };
    }
    case "usage":
      return { ...v, usage: toUsage(isRecord(e.total) ? e.total : isRecord(e.turn) ? e.turn : {}) };
    case "superseded":
      return { ...v, items: v.items.slice(0, Math.min(v.turnStart, v.items.length)) };
    case "done": {
      const items = v.items.map((it) => (it.kind === "tool" && (it.status === "running" || it.status === "waiting") ? { ...it, status: "cancelled" as const } : it));
      const end = endingItem(s("stop_reason"), s("message"), e.cancelled === true);
      const last = items[items.length - 1];
      const extra: Item[] = end && !(end.kind === "error" && last?.kind === "error" && last.text === end.text) ? [end] : [];
      return { ...v, running: false, items: [...items, ...extra], turnStart: items.length + extra.length };
    }
    case "error": {
      const last = v.items[v.items.length - 1];
      const text = s("message") || "The assistant hit an error.";
      if (last && last.kind === "error" && last.text === text) return { ...v, running: false };
      return { ...v, running: false, items: [...v.items, { kind: "error", key: nextKey(), text }] };
    }
    default: {
      // `notice` and future events with a message.
      const msg = s("message");
      return msg ? { ...v, items: [...v.items, { kind: "notice", key: nextKey(), text: msg }] } : v;
    }
  }
}

/**
 * A thread's view once `GET /api/assistant/threads/:id` answered. A run's
 * reply is stored only when the run ends, so the stored transcript is
 * followed by what arrived during the load while a run is in flight (the
 * engine's `running`, deltas still streaming) or a message was sent; an idle
 * thread's stored transcript already holds the deltas of a run that ended.
 * `running` and `usage` come from the engine, so a thread opened mid-run
 * shows Stop before its next delta. `ended`: a `done` arrived during the
 * load, so a `running` answer is older than that.
 */
export function loadedView(v: ThreadView, body: unknown, stored: Item[], ended = false): ThreadView {
  const doc = isRecord(body) ? body : {};
  const live = doc.running === true;
  const merge = live || v.running || v.items.some((it) => it.kind === "user");
  return {
    ...v,
    loading: false,
    loaded: true,
    running: v.running || (live && !ended),
    usage: v.usage ?? toUsage(doc.usage),
    items: merge ? [...stored, ...v.items] : stored,
    turnStart: merge ? stored.length + v.turnStart : stored.length,
  };
}

/** Same item for React: same kind and the same call id or text. */
function sameItem(a: Item, b: Item): boolean {
  if (a.kind !== b.kind) return false;
  if ((a.kind === "tool" || a.kind === "approval") && (b.kind === "tool" || b.kind === "approval")) return a.id === b.id;
  return "text" in a && "text" in b && a.text === b.text;
}

/**
 * `next` with the keys of the matching items of `prev` (position by
 * position), so a reload after a run keeps rows that were open open.
 */
export function keepKeys(prev: Item[], next: Item[]): Item[] {
  return next.map((it, i) => (prev[i] && sameItem(prev[i], it) ? { ...it, key: prev[i].key } : it));
}

/**
 * A run event reaching a loaded, idle thread: someone else (another window,
 * an agent) started that run, so this window never showed its message. The
 * stored transcript holds both once the run is done.
 */
export function foreignRun(v: ThreadView | undefined, e: AssistantEvent): boolean {
  return !!v && v.loaded && !v.running && e.event !== "done" && e.event !== "error";
}

/* ------------------------------------------------------------------ actions */

const lastThreadKey = (project: string) => `kaer.assistant.thread.${project}`;

/** Threads loaded while a run was in flight: the engine stores its reply when it ends, so they reload on `done`. */
const partial = new Set<string>();
/** `done` events seen per thread, so a load can tell that a run ended while it was in flight. */
const doneCount = new Map<string, number>();
const dones = (id: string): number => doneCount.get(id) ?? 0;

/** A thread body's stored messages as transcript items (selected node ids shown by name). */
function storedItems(body: unknown): Item[] {
  const nodes = studio.get().view?.scene.nodes;
  return itemsFromMessages(messagesOf(body), (n) => nodes?.[n]?.name || n);
}

/**
 * Load the thread list for a project and pick the open thread: `open` when
 * the list holds it; else, when switching projects or when none is open, the
 * remembered or newest one.
 */
export async function loadThreads(project: string | null, opts: { keepCurrent?: boolean; open?: string } = {}): Promise<void> {
  if (!project) {
    assistant.update((s) => ({ ...s, project: null, threads: [], current: null, threadsError: null, threadsLoading: false }));
    return;
  }
  const switching = assistant.get().project !== project;
  assistant.update((s) => ({ ...s, project, threadsLoading: true, threadsError: null, ...(switching ? { threads: [], current: null } : {}) }));
  try {
    const list = (await assistantThreads(project))
      .filter((t) => t && typeof t.id === "string")
      .sort((a, b) => (b.updated_ms ?? 0) - (a.updated_ms ?? 0));
    if (assistant.get().project !== project) return;
    assistant.update((s) => {
      let current = s.current;
      if (opts.open && list.some((t) => t.id === opts.open)) current = opts.open;
      else if (switching || (!opts.keepCurrent && current === null && !s.views[NEW_THREAD]?.items.length)) {
        const remembered = readJson<string | null>(lastThreadKey(project), null);
        current = remembered && list.some((t) => t.id === remembered) ? remembered : list[0]?.id ?? null;
      }
      return { ...s, threads: list, threadsLoading: false, current };
    });
    const cur = assistant.get().current;
    if (cur) void openThread(cur);
  } catch (e) {
    if (assistant.get().project !== project) return;
    assistant.update((s) => ({ ...s, threadsLoading: false, threadsError: errText(e) }));
  }
}

/** Open (and load if needed) a thread; null starts a new one. */
export async function openThread(id: string | null): Promise<void> {
  const project = assistant.get().project;
  assistant.update((s) => ({ ...s, current: id }));
  if (project) writeJson(lastThreadKey(project), id);
  if (!id) return;
  const v = assistant.get().views[id];
  if (v && (v.loaded || v.loading || v.running)) return;
  patchView(id, (x) => ({ ...x, loading: true, error: null }));
  const seen = dones(id);
  try {
    const body = await assistantThread(id);
    const ended = dones(id) !== seen;
    const items = storedItems(body);
    patchView(id, (x) => loadedView(x, body, items, ended));
    // The stored transcript lacks the reply of a run in flight: reload when it
    // is done, or now when one ended while this answer was on its way.
    if (assistant.get().views[id]?.running) partial.add(id);
    else if (ended) void reloadThread(id);
  } catch (e) {
    patchView(id, (x) => ({ ...x, loading: false, error: errText(e) }));
  }
}

/**
 * Replace a transcript loaded mid-run with the stored one, which holds the
 * whole run once `done` is announced (the engine saves first). A thread that
 * runs again keeps its live transcript until that run is done.
 */
async function reloadThread(id: string): Promise<void> {
  try {
    const body = await assistantThread(id);
    const view = assistant.get().views[id];
    if (!view) return;
    if (view.running || (isRecord(body) && body.running === true)) {
      partial.add(id);
      return;
    }
    const stored = storedItems(body);
    patchView(id, (x) => {
      const items = keepKeys(x.items, stored);
      return { ...x, items, turnStart: items.length };
    });
  } catch {
    /* keep the live transcript */
  }
}

/** A message to send. */
export interface Outgoing {
  text: string;
  images: { mime: string; data: string }[];
  selection: string[];
  /** Names shown on the user's bubble for the selection context. */
  selectionNames: string[];
  project: string | null;
  scene: string | null;
}

/** Send a message on the open thread (or a new one). */
export async function send(msg: Outgoing): Promise<boolean> {
  const st = assistant.get();
  const thread = st.current;
  const key = thread ?? NEW_THREAD;
  const user: Item = {
    kind: "user",
    key: nextKey(),
    text: msg.text,
    images: msg.images.map((i) => `data:${i.mime};base64,${i.data}`),
    context: msg.selectionNames.length ? [`Selected: ${msg.selectionNames.join(", ")}`] : [],
  };
  patchView(key, (v) => ({ ...v, loaded: true, running: true, error: null, items: [...v.items, user], turnStart: v.items.length + 1 }));
  if (!thread) {
    pendingEvents.clear();
    pendingNew = true;
  }
  try {
    const id = await assistantSend({ thread, project: msg.project, scene: msg.scene, text: msg.text, images: msg.images.length ? msg.images : undefined, selection: msg.selection });
    if (!thread) {
      // Without an id in the reply, fall back to the only thread that streamed meanwhile.
      const adopt = id || pendingEvents.only();
      if (adopt) adoptNew(adopt);
      else endPending();
    }
    void loadThreads(assistant.get().project, { keepCurrent: true });
    return true;
  } catch (e) {
    if (!thread) endPending();
    patchView(key, (v) => ({ ...v, running: false, items: [...v.items, { kind: "error", key: nextKey(), text: errText(e) }] }));
    return false;
  }
}

/** Stop the open thread's run. */
export async function stop(): Promise<void> {
  const id = assistant.get().current;
  if (!id) return;
  try {
    await assistantCancel(id);
  } catch (e) {
    toast(errText(e), { tone: "danger" });
  }
}

/** Delete a thread (irreversible) and open the next one. */
export async function removeThread(id: string): Promise<void> {
  try {
    await assistantDelete(id);
  } catch (e) {
    toast(errText(e), { tone: "danger" });
    return;
  }
  partial.delete(id);
  doneCount.delete(id);
  assistant.update((s) => {
    const views = { ...s.views };
    delete views[id];
    const threads = s.threads.filter((t) => t.id !== id);
    return { ...s, views, threads, current: s.current === id ? threads[0]?.id ?? null : s.current };
  });
  const cur = assistant.get().current;
  const project = assistant.get().project;
  if (project) writeJson(lastThreadKey(project), cur);
  if (cur) void openThread(cur);
}

/** Mark an approval card as answered. */
export function markDecided(thread: string, call: string, decided: "allow" | "always" | "deny"): void {
  patchView(thread, (v) => ({ ...v, items: v.items.map((it) => (it.kind === "approval" && it.id === call ? { ...it, decided } : it)) }));
}

/* ------------------------------------------------------------------ live stream */

/**
 * Live events for threads the store has no view for, held while a new thread's
 * send is in flight: once the send returns the new id, that id's events are
 * replayed into its transcript and the rest (other windows' runs) dropped.
 */
export class PendingEvents {
  private byThread = new Map<string, AssistantEvent[]>();
  private size = 0;
  private readonly cap: number;

  /** `cap`: most events held in all (a runaway stream cannot grow memory unbounded). */
  constructor(cap = 4000) {
    this.cap = cap;
  }

  /** Hold an event (beyond the cap, later events are dropped). */
  push(e: AssistantEvent): void {
    if (this.size >= this.cap) return;
    const list = this.byThread.get(e.thread);
    if (list) list.push(e);
    else this.byThread.set(e.thread, [e]);
    this.size += 1;
  }

  /** The held events of `thread` (in arrival order); clears everything. */
  take(thread: string): AssistantEvent[] {
    const out = this.byThread.get(thread) ?? [];
    this.clear();
    return out;
  }

  /** The single thread with held events, or null. */
  only(): string | null {
    return this.byThread.size === 1 ? [...this.byThread.keys()][0] : null;
  }

  /** Drop everything held. */
  clear(): void {
    this.byThread.clear();
    this.size = 0;
  }
}

let pendingNew = false;
const pendingEvents = new PendingEvents();

/** The new-thread send ended without an id: stop holding events. */
function endPending(): void {
  pendingNew = false;
  pendingEvents.clear();
}

/** The new thread got its id: move its transcript there, replay its held events and open it. */
function adoptNew(id: string): void {
  pendingNew = false;
  const held = pendingEvents.take(id);
  assistant.update((s) => {
    const fresh = s.views[NEW_THREAD];
    if (!fresh) return s.current === null ? { ...s, current: id } : s;
    const views = { ...s.views };
    delete views[NEW_THREAD];
    const existing = views[id];
    // Events may have arrived for the id first: keep the user message first.
    const base = existing ? { ...existing, items: [...fresh.items, ...existing.items.filter((i) => i.kind !== "user")], loaded: true } : fresh;
    views[id] = held.reduce(applyEvent, base);
    return { ...s, views, current: s.current === null ? id : s.current };
  });
  const project = assistant.get().project;
  if (project) writeJson(lastThreadKey(project), assistant.get().current);
}

let started = false;

/** Subscribe to `assistant` events (idempotent). */
export function startAssistantSync(): void {
  if (started) return;
  started = true;
  events.subscribe("assistant", (e) => {
    if (typeof e.thread !== "string" || !e.thread) return;
    const st = assistant.get();
    if (!st.views[e.thread] && pendingNew) {
      // Maybe the new thread (its id is not known until the send returns); hold it.
      pendingEvents.push(e);
      if (e.event === "done") void loadThreads(st.project, { keepCurrent: true });
      return;
    }
    if (!st.views[e.thread]) {
      // A thread we are not showing (another window, or not loaded yet): refresh the list on completion.
      if (e.event === "done") void loadThreads(st.project, { keepCurrent: true });
      return;
    }
    if (foreignRun(st.views[e.thread], e)) partial.add(e.thread);
    patchView(e.thread, (v) => applyEvent(v, e));
    if (e.event !== "done") return;
    doneCount.set(e.thread, dones(e.thread) + 1);
    if (partial.delete(e.thread)) void reloadThread(e.thread);
    void loadThreads(assistant.get().project, { keepCurrent: true });
  });
}

/** Cancel a send that never got going (used by tests / resets). */
export function resetNewThread(): void {
  endPending();
  assistant.update((s) => {
    const views = { ...s.views };
    delete views[NEW_THREAD];
    return { ...s, views };
  });
}
