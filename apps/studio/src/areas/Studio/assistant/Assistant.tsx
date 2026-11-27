/**
 * Assistant tab (docs/UI.md, Right pane): the built-in agent bound to the open
 * scene. Thread switcher, streaming transcript (text, collapsed thinking, tool
 * rows with the grid loader and inline renders), approval cards, composer with
 * image attach and ⌘Enter, stop, model label, and a setup card without a key.
 */
import { useEffect, useMemo, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from "react";
import { Icon } from "../../../icons";
import { assistantApprove, getSecrets, getSettings, ToolError } from "../../../lib/api";
import { useEvent } from "../../../lib/events";
import { plural, relativeTime } from "../../../lib/format";
import { isMac } from "../../../lib/platform";
import { currentRoute, hrefFor, navigate, useRoute } from "../../../lib/router";
import { shallowEqual, toast, useServer, useUi } from "../../../lib/store";
import { Button, Empty, GridLoader, IconButton, Markdown, Menu, MenuItem, MenuSection, MenuSeparator } from "../../../ui";
import { OPEN_THREAD_EVENT } from "../../Agents/Threads";
import { useStudio } from "../state";
import {
  assistant,
  loadThreads,
  markDecided,
  NEW_THREAD,
  openThread,
  removeThread,
  resetNewThread,
  send,
  startAssistantSync,
  stop,
  useAssistant,
  type ApprovalItem,
  type Item,
  type ToolItem,
} from "./store";
import "./assistant.css";

/* ------------------------------------------------------------------ settings / key */

interface AssistantSettings {
  provider: string;
  model: string;
  baseUrl: string | null;
}

function readAssistantSettings(raw: unknown): AssistantSettings | null {
  const a = raw && typeof raw === "object" ? (raw as { assistant?: unknown }).assistant : null;
  if (!a || typeof a !== "object") return null;
  const r = a as Record<string, unknown>;
  return {
    provider: typeof r.provider === "string" ? r.provider : "anthropic",
    model: typeof r.model === "string" ? r.model : "",
    baseUrl: typeof r.base_url === "string" && r.base_url ? r.base_url : null,
  };
}

/** Assistant settings (from /api/state, else /api/settings) and which keys are set. */
function useProvider(): { settings: AssistantSettings | null; secrets: Record<string, boolean> | null; error: string | null } {
  const fromState = useServer((s) => readAssistantSettings(s.settings), shallowEqual);
  const online = useServer((s) => s.status === "online");
  const [fetched, setFetched] = useState<AssistantSettings | null>(null);
  const [secrets, setSecrets] = useState<Record<string, boolean> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  useEvent("settings.changed", () => setTick((t) => t + 1));
  useEffect(() => {
    if (!online) return;
    let live = true;
    getSecrets()
      .then((s) => {
        if (!live) return;
        setSecrets(s);
        setError(null);
      })
      .catch((e: unknown) => {
        if (live) setError(e instanceof ToolError ? e.message : String(e));
      });
    if (!fromState) {
      getSettings()
        .then((s) => {
          if (live) setFetched(readAssistantSettings(s));
        })
        .catch(() => undefined);
    }
    return () => {
      live = false;
    };
  }, [online, tick, fromState === null]); // refetch on reconnect and on settings.changed
  return { settings: fromState ?? fetched, secrets, error };
}

function needsKey(settings: AssistantSettings | null, secrets: Record<string, boolean> | null): boolean {
  if (!secrets) return false;
  const provider = settings?.provider ?? "anthropic";
  if (provider === "mock") return false;
  if (provider === "openai") return !secrets.openai_api_key && !settings?.baseUrl;
  return !secrets.anthropic_api_key;
}

/** Default model when Anthropic is chosen without one (kaer_agent::anthropic::DEFAULT_MODEL). */
const ANTHROPIC_DEFAULT_MODEL = "claude-opus-5-5";

/** The composer's model label: the offline demo by name, else the saved model or the provider's default. */
export function modelLabel(settings: AssistantSettings | null): string {
  if (!settings) return "";
  if (settings.provider === "mock") return "Offline demo";
  return settings.model || (settings.provider === "openai" ? "" : ANTHROPIC_DEFAULT_MODEL);
}

function SetupCard() {
  return (
    <div className="asst-setup">
      <Icon name="key" size={16} />
      <div className="asst-setup__body">
        <p className="asst-setup__title">Connect a model</p>
        <p className="asst-setup__text">Add an Anthropic or OpenAI-compatible key in Settings. It stays on this machine.</p>
        <Button size="sm" variant="primary" iconRight="chevron-right" onClick={() => navigate("settings", ["assistant"])}>
          Open Settings
        </Button>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ transcript */

/** Array inputs a tool row counts: key, one, many. */
const COUNTED: [string, string, string][] = [
  ["ops", "op", "ops"],
  ["items", "item", "items"],
  ["strokes", "stroke", "strokes"],
  ["shapes", "shape", "shapes"],
  ["ink", "ink stroke", "ink strokes"],
  ["frames", "frame", "frames"],
  ["fills", "fill", "fills"],
];

function summarise(name: string, input: unknown): string {
  if (!input || typeof input !== "object" || Array.isArray(input)) return "";
  const r = input as Record<string, unknown>;
  const parts: string[] = [];
  if (typeof r.action === "string") parts.push(r.action);
  if (name === "ext" && typeof r.server === "string") parts.push(`${r.server}${typeof r.tool === "string" ? `/${r.tool}` : ""}`);
  for (const [k, one, many] of COUNTED) {
    const v = r[k];
    if (Array.isArray(v)) parts.push(plural(v.length, one, many));
  }
  if (typeof r.frame === "number") parts.push(`f${r.frame}`);
  if (typeof r.target === "string") parts.push(r.target);
  if (typeof r.topic === "string") parts.push(r.topic);
  if (typeof r.name === "string" && parts.length < 2) parts.push(r.name);
  return parts.slice(0, 3).join(" · ");
}

function prettyJson(v: unknown): string {
  try {
    const s = JSON.stringify(v, null, 2) ?? "";
    return s.length > 4000 ? `${s.slice(0, 4000)}\n…` : s;
  } catch {
    return String(v);
  }
}

function ToolRow({ item }: { item: ToolItem }) {
  const [open, setOpen] = useState(false);
  const [zoom, setZoom] = useState<string | null>(null);
  const summary = summarise(item.name, item.input);
  const status =
    item.status === "running" ? (
      <GridLoader size={10} label="Running" />
    ) : item.status === "waiting" ? (
      <Icon name="info" size={12} label="Waiting for approval" />
    ) : item.status === "error" ? (
      <Icon name="warning" size={12} label="Failed" />
    ) : item.status === "cancelled" ? (
      <Icon name="stop" size={12} label="Stopped" />
    ) : item.status === "denied" ? (
      <Icon name="stop" size={12} label="Denied" />
    ) : (
      <Icon name="check" size={12} label="Done" />
    );
  return (
    <div className="asst-tool" data-status={item.status}>
      <button type="button" className="asst-tool__head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="asst-tool__status">{status}</span>
        <span className="asst-tool__name mono">{item.name}</span>
        {summary && <span className="asst-tool__sum truncate">{summary}</span>}
        <Icon name={open ? "chevron-down" : "chevron-right"} size={12} className="asst-tool__chev" />
      </button>
      {open && (
        <div className="asst-tool__detail">
          <pre className="asst-pre mono selectable">{prettyJson(item.input)}</pre>
          {item.preview && <pre className="asst-pre asst-pre--out mono selectable">{item.preview}</pre>}
        </div>
      )}
      {item.images.length > 0 && (
        <div className="asst-tool__imgs">
          {item.images.map((src, i) => (
            <button key={i} type="button" className="asst-thumb" data-zoom={zoom === src ? "" : undefined} aria-label={zoom === src ? "Shrink render" : "Enlarge render"} onClick={() => setZoom(zoom === src ? null : src)}>
              <img src={src} alt={`${item.name} result ${i + 1}`} draggable={false} />
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function ApprovalCard({ item, thread }: { item: ApprovalItem; thread: string }) {
  const [busy, setBusy] = useState(false);
  const decide = async (d: "allow" | "always" | "deny") => {
    setBusy(true);
    try {
      await assistantApprove(thread, item.id, d);
      markDecided(thread, item.id, d);
    } catch (e) {
      toast(e instanceof ToolError ? e.message : String(e), { tone: "danger" });
    } finally {
      setBusy(false);
    }
  };
  const target = summarise(item.name, item.input) || item.name;
  return (
    <div className="asst-approval" role="group" aria-label={`Approve ${target}`}>
      <div className="asst-approval__head">
        <Icon name="plug" size={14} />
        <span>
          Run <span className="mono">{target}</span>?
        </span>
      </div>
      {item.reason && <p className="asst-approval__reason">{item.reason}</p>}
      {item.decided ? (
        <p className="asst-approval__done">{item.decided === "deny" ? "Denied" : item.decided === "always" ? "Always allowed" : "Allowed"}</p>
      ) : (
        <div className="asst-approval__actions">
          <Button size="sm" variant="primary" disabled={busy} onClick={() => void decide("allow")}>
            Allow
          </Button>
          <Button size="sm" variant="secondary" disabled={busy} onClick={() => void decide("always")}>
            Always
          </Button>
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void decide("deny")}>
            Deny
          </Button>
        </div>
      )}
    </div>
  );
}

function Thinking({ text, live }: { text: string; live: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="asst-thinking">
      <button type="button" className="asst-thinking__head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name={open ? "chevron-down" : "chevron-right"} size={12} />
        Thinking
        {live && <GridLoader size={10} label="Thinking" />}
      </button>
      {open && <p className="asst-thinking__text selectable">{text}</p>}
    </div>
  );
}

function ItemView({ item, thread, live }: { item: Item; thread: string; live: boolean }) {
  switch (item.kind) {
    case "user":
      return (
        <div className="asst-user selectable">
          {item.context.length > 0 && <div className="asst-user__ctx">{item.context.join(" · ")}</div>}
          {item.text && <p className="asst-user__text">{item.text}</p>}
          {item.images.length > 0 && (
            <div className="asst-user__imgs">
              {item.images.map((src, i) => (
                <img key={i} src={src} alt={`Attachment ${i + 1}`} draggable={false} />
              ))}
            </div>
          )}
        </div>
      );
    case "text":
      return <Markdown className="asst-text" source={item.text} compact />;
    case "thinking":
      return <Thinking text={item.text} live={live} />;
    case "tool":
      return <ToolRow item={item} />;
    case "approval":
      return <ApprovalCard item={item} thread={thread} />;
    case "notice":
      return <p className="asst-notice">{item.text}</p>;
    case "error":
      return (
        <p className="asst-error" role="alert">
          <Icon name="warning" size={12} />
          {item.text}
        </p>
      );
  }
}

function NewThreadEmpty() {
  return <Empty size="sm" icon="sparkle" title="Ask the assistant" description="It works on this scene with the same tools your agents use. Try “Block in a dusk sky behind the city.”" />;
}

function Transcript({ threadKey }: { threadKey: string }) {
  const view = useAssistant((s) => s.views[threadKey] ?? null);
  const scroller = useRef<HTMLDivElement | null>(null);
  const stick = useRef(true);
  const items = view?.items ?? [];
  useEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [items]);
  useEffect(() => {
    stick.current = true;
  }, [threadKey]);
  if (!view && threadKey === NEW_THREAD) return <NewThreadEmpty />;
  if (!view || (view.loading && items.length === 0)) {
    return (
      <div className="asst-center">
        <GridLoader label="Loading thread" />
      </div>
    );
  }
  if (view.error && items.length === 0) return <Empty size="sm" icon="warning" title="Couldn't open this thread" description={view.error} />;
  if (items.length === 0) return <NewThreadEmpty />;
  const last = items[items.length - 1];
  const working = view.running && !(last.kind === "text" || last.kind === "thinking" || (last.kind === "tool" && last.status === "running") || (last.kind === "approval" && !last.decided));
  return (
    <div
      ref={scroller}
      className="asst-log"
      role="log"
      aria-live="polite"
      aria-busy={view.running}
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
      }}
    >
      {items.map((it, i) => (
        <ItemView key={it.key} item={it} thread={threadKey} live={view.running && i === items.length - 1} />
      ))}
      {working && (
        <div className="asst-working">
          <GridLoader size={10} label="Working" />
          Working…
        </div>
      )}
    </div>
  );
}

/* ------------------------------------------------------------------ composer */

const MAX_IMAGES = 6;
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;

interface Attachment {
  name: string;
  mime: string;
  data: string;
}

function readImage(file: File): Promise<Attachment | null> {
  return new Promise((resolve) => {
    if (!file.type.startsWith("image/")) return resolve(null);
    if (file.size > MAX_IMAGE_BYTES) {
      toast(`${file.name || "Image"} is over 8 MB`, { tone: "warn" });
      return resolve(null);
    }
    const r = new FileReader();
    r.onload = () => {
      const url = typeof r.result === "string" ? r.result : "";
      const comma = url.indexOf(",");
      resolve(comma > 0 ? { name: file.name || "image", mime: file.type, data: url.slice(comma + 1) } : null);
    };
    r.onerror = () => resolve(null);
    r.readAsDataURL(file);
  });
}

function Composer({ running, disabled, model }: { running: boolean; disabled: boolean; model: string }) {
  const [text, setText] = useState("");
  const [images, setImages] = useState<Attachment[]>([]);
  const [dragOver, setDragOver] = useState(false);
  const [excluded, setExcluded] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const selection = useUi((u) => u.selection);
  const names = useStudio((s) => selection.map((id) => s.view?.scene.nodes[id]?.name ?? id), shallowEqual);
  const focus = useServer((s) => s.focus, shallowEqual);
  const file = useRef<HTMLInputElement | null>(null);
  const area = useRef<HTMLTextAreaElement | null>(null);
  const selKey = selection.join(",");
  const withSelection = selection.length > 0 && excluded !== selKey;

  const addFiles = async (files: Iterable<File>) => {
    const list = [...files].filter((f) => f.type.startsWith("image/"));
    if (list.length === 0) return;
    const read = (await Promise.all(list.map(readImage))).filter((x): x is Attachment => x !== null);
    setImages((cur) => {
      const next = [...cur, ...read];
      if (next.length > MAX_IMAGES) toast(`Up to ${MAX_IMAGES} images per message`, { tone: "warn" });
      return next.slice(0, MAX_IMAGES);
    });
  };

  const submit = async () => {
    const t = text.trim();
    if ((!t && images.length === 0) || running || disabled || sending) return;
    setSending(true);
    const ok = await send({
      text: t,
      images: images.map((i) => ({ mime: i.mime, data: i.data })),
      selection: withSelection ? selection : [],
      selectionNames: withSelection ? names : [],
      project: focus.project,
      scene: focus.scene,
    });
    setSending(false);
    if (ok) {
      setText("");
      setImages([]);
    }
    area.current?.focus();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      void submit();
    } else if (e.key === "Escape" && running) {
      e.preventDefault();
      void stop();
    }
  };
  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = [...e.clipboardData.files].filter((f) => f.type.startsWith("image/"));
    if (files.length === 0) return;
    e.preventDefault();
    void addFiles(files);
  };
  const onDrop = (e: DragEvent<HTMLDivElement>) => {
    setDragOver(false);
    if (!e.dataTransfer.files.length) return;
    e.preventDefault();
    void addFiles(e.dataTransfer.files);
  };

  const canSend = (text.trim().length > 0 || images.length > 0) && !disabled && !sending;
  return (
    <div
      className="asst-composer"
      data-drag={dragOver ? "" : undefined}
      onDragOver={(e) => {
        if ([...e.dataTransfer.types].includes("Files")) {
          e.preventDefault();
          setDragOver(true);
        }
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragOver(false);
      }}
      onDrop={onDrop}
    >
      {(withSelection || images.length > 0) && (
        <div className="asst-composer__chips">
          {withSelection && (
            <span className="asst-chip" title={names.join(", ")}>
              <Icon name="layers" size={12} />
              <span className="truncate">{selection.length === 1 ? names[0] : `${selection.length} layers`}</span>
              <button type="button" className="asst-chip__x" aria-label="Don't send the selection" onClick={() => setExcluded(selKey)}>
                <Icon name="close" size={10} />
              </button>
            </span>
          )}
          {images.map((img, i) => (
            <span key={i} className="asst-attach">
              <img src={`data:${img.mime};base64,${img.data}`} alt={img.name} draggable={false} />
              <button type="button" className="asst-attach__x" aria-label={`Remove ${img.name}`} onClick={() => setImages((cur) => cur.filter((_, j) => j !== i))}>
                <Icon name="close" size={10} />
              </button>
            </span>
          ))}
        </div>
      )}
      <textarea
        ref={area}
        className="asst-input"
        aria-label="Message the assistant"
        placeholder={disabled ? "Connect a model to start" : "Ask for a change, a pass, a shot…"}
        rows={2}
        value={text}
        disabled={disabled}
        onChange={(e) => {
          setText(e.target.value);
          const t = e.currentTarget;
          t.style.height = "auto";
          t.style.height = `${Math.min(t.scrollHeight, 180)}px`;
        }}
        onKeyDown={onKeyDown}
        onPaste={onPaste}
      />
      <div className="asst-composer__bar">
        <IconButton size="sm" icon="image" iconSize={14} label="Attach image" disabled={disabled} onClick={() => file.current?.click()} />
        <input
          ref={file}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          multiple
          hidden
          onChange={(e) => {
            if (e.target.files) void addFiles(e.target.files);
            e.target.value = "";
          }}
        />
        <span className="asst-model mono truncate" title={model ? `Model: ${model}` : undefined}>
          {model}
        </span>
        {running ? (
          <Button size="sm" variant="secondary" icon="stop" onClick={() => void stop()}>
            Stop
          </Button>
        ) : (
          <Button size="sm" variant="primary" icon="send" disabled={!canSend} loading={sending} kbd="mod+enter" aria-label={`Send (${isMac ? "⌘" : "Ctrl+"}Enter)`} onClick={() => void submit()}>
            Send
          </Button>
        )}
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ header */

function ThreadBar({ running }: { running: boolean }) {
  const threads = useAssistant((s) => s.threads);
  const current = useAssistant((s) => s.current);
  const [confirm, setConfirm] = useState(false);
  const title = current ? threads.find((t) => t.id === current)?.title || "Untitled thread" : "New thread";
  useEffect(() => setConfirm(false), [current]);
  if (confirm && current) {
    return (
      <div className="asst-bar asst-bar--confirm" role="alertdialog" aria-label="Delete thread">
        <span className="truncate">Delete “{title}”? This can't be undone.</span>
        <Button size="sm" variant="danger" onClick={() => void removeThread(current).then(() => setConfirm(false))}>
          Delete
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setConfirm(false)}>
          Cancel
        </Button>
      </div>
    );
  }
  return (
    <div className="asst-bar">
      <Menu
        label="Threads"
        trigger={
          <button type="button" className="asst-threads" aria-label={`Thread: ${title}`}>
            <span className="truncate">{title}</span>
            {running && <GridLoader size={10} label="Running" />}
            <Icon name="chevron-down" size={12} />
          </button>
        }
      >
        <MenuItem
          icon="plus"
          onSelect={() => {
            resetNewThread();
            void openThread(null);
          }}
        >
          New thread
        </MenuItem>
        {threads.length > 0 && <MenuSeparator />}
        {threads.length > 0 && (
          <MenuSection label="Recent">
            {threads.slice(0, 30).map((t) => (
              <MenuItem key={t.id} checked={t.id === current} hint={t.updated_ms ? relativeTime(t.updated_ms) : undefined} textValue={t.title} onSelect={() => void openThread(t.id)}>
                {t.title || "Untitled thread"}
              </MenuItem>
            ))}
          </MenuSection>
        )}
      </Menu>
      <IconButton
        size="sm"
        icon="plus"
        iconSize={14}
        label="New thread"
        onClick={() => {
          resetNewThread();
          void openThread(null);
        }}
      />
      <IconButton size="sm" icon="trash" iconSize={14} label="Delete thread" disabled={!current || running} onClick={() => setConfirm(true)} />
    </div>
  );
}

/* ------------------------------------------------------------------ tab */

/** Drop `?thread` from the address (no history entry), so a remount does not force that thread again. */
function clearThreadQuery(): void {
  const { area, path, query } = currentRoute();
  if (!query.has("thread")) return;
  const rest = new URLSearchParams(query);
  rest.delete("thread");
  history.replaceState(history.state, "", hrefFor(area, path, Object.fromEntries(rest)));
}

/**
 * Open the thread `#/studio?thread=<id>` names (Agents → Threads) when this
 * project's thread list holds it, in place of the remembered one.
 */
async function openRouteThread(project: string, id: string): Promise<void> {
  await loadThreads(project, { open: id });
  if (assistant.get().project === project) clearThreadQuery();
}

/** The Assistant tab body. */
export function Assistant() {
  const project = useServer((s) => s.focus.project);
  const online = useServer((s) => s.status === "online");
  const current = useAssistant((s) => s.current);
  const threadsError = useAssistant((s) => s.threadsError);
  const running = useAssistant((s) => s.views[s.current ?? NEW_THREAD]?.running ?? false);
  const routeThread = useRoute().query.get("thread");
  const { settings, secrets } = useProvider();
  const missingKey = needsKey(settings, secrets);

  useEffect(() => startAssistantSync(), []);
  // Agents → Threads asks an already-mounted assistant to switch threads.
  useEffect(() => {
    const onOpen = (e: Event) => {
      const id = (e as CustomEvent<{ thread?: unknown }>).detail?.thread;
      if (typeof id === "string" && id) void openThread(id);
    };
    window.addEventListener(OPEN_THREAD_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_THREAD_EVENT, onOpen);
  }, []);
  useEffect(() => {
    if (!online) return;
    if (project && routeThread) void openRouteThread(project, routeThread);
    else if (assistant.get().project !== project) void loadThreads(project);
  }, [project, online, routeThread]);
  const threadKey = useMemo(() => current ?? NEW_THREAD, [current]);

  if (!project) return <Empty size="sm" icon="sparkle" title="No project open" description="Open a project to talk to the assistant about it." />;
  if (!online && !secrets) return <Empty size="sm" icon="warning" title="Server offline" description="The assistant runs in the studio server. It will be back when the server is." />;
  return (
    <div className="asst">
      <ThreadBar running={running} />
      {threadsError && !current ? (
        <div className="asst-body">
          <Empty
            size="sm"
            icon="warning"
            title="Assistant unavailable"
            description={threadsError}
            action={{ label: "Retry", icon: "refresh", onClick: () => void loadThreads(project) }}
          />
        </div>
      ) : (
        <div className="asst-body">
          {missingKey && <SetupCard />}
          <Transcript threadKey={threadKey} />
        </div>
      )}
      <Composer running={running} disabled={missingKey} model={modelLabel(settings)} />
    </div>
  );
}
