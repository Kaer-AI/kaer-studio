/** Agents → Threads: the built-in assistant's threads; open one in Studio's Assistant tab. */
import { useCallback, useEffect, useState } from "react";
import { assistantThreads, type AssistantThreadInfo } from "../../lib/api";
import { useEvent } from "../../lib/events";
import { relativeTime } from "../../lib/format";
import { navigate } from "../../lib/router";
import { useServer } from "../../lib/store";
import { Icon } from "../../icons";
import { Empty, GridLoader, IconButton, ListRow } from "../../ui";
import { errorLine } from "../../shell/feedback";

/** Event the Studio assistant listens for to switch threads: `detail.thread`. */
export const OPEN_THREAD_EVENT = "kaer:open-thread";

/**
 * Open a thread in Studio → Assistant: switches the Studio right pane to the
 * Assistant tab, routes to `#/studio?thread=<id>` and dispatches
 * {@link OPEN_THREAD_EVENT} for an already-mounted assistant.
 */
export async function openThread(id: string): Promise<void> {
  try {
    const m = await import("../Studio/state");
    m.patchStudio({ rightTab: "assistant" });
  } catch {
    /* Studio module unavailable: the route still carries the thread */
  }
  navigate("studio", [], id ? { thread: id } : undefined);
  if (id) window.dispatchEvent(new CustomEvent(OPEN_THREAD_EVENT, { detail: { thread: id } }));
}

/** Threads tab. */
export function ThreadsTab() {
  const online = useServer((s) => s.status === "online");
  const project = useServer((s) => s.focus.project);
  const [threads, setThreads] = useState<AssistantThreadInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const list = await assistantThreads(project);
      setThreads([...list].sort((a, b) => (b.updated_ms ?? 0) - (a.updated_ms ?? 0)));
    } catch (err) {
      setError(errorLine(err, "Could not load threads"));
    } finally {
      setLoading(false);
    }
  }, [project]);

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  useEvent("assistant", (e) => {
    if (e.event === "done" && threads && !threads.some((t) => t.id === e.thread)) void load();
  });

  if (!online) return <Empty size="sm" icon="sparkle" title="Threads need the studio server" description="Conversations with the built-in assistant appear here." />;
  if (error && !threads) return <Empty size="sm" icon="warning" title="Couldn’t load threads" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />;
  if (!threads) {
    return (
      <div className="ag-center">
        <GridLoader label="Loading threads" />
      </div>
    );
  }
  if (threads.length === 0) {
    return (
      <Empty
        size="sm"
        icon="sparkle"
        title="No conversations yet"
        description="Ask the built-in assistant from the Studio’s Assistant tab. Its threads are kept per project."
        action={{ label: "Open the assistant", icon: "sparkle", variant: "secondary", onClick: () => void openThread("") }}
      />
    );
  }
  return (
    <div className="ag-threads">
      <div className="ag-toolbar">
        <span className="ag-toolbar__label">
          {threads.length} thread{threads.length === 1 ? "" : "s"}
        </span>
        <span className="ag-toolbar__spacer" />
        {loading && <GridLoader size={10} label="Refreshing" />}
        <IconButton icon="refresh" label="Refresh" size="sm" onClick={() => void load()} />
      </div>
      <div role="list" aria-label="Assistant threads" className="ag-thread-list">
        {threads.map((t) => (
          <ListRow
            key={t.id}
            role="listitem"
            tabIndex={0}
            leading={<Icon name="comment" size={14} />}
            description={[t.model, t.updated_ms ? relativeTime(t.updated_ms) : null].filter(Boolean).join(" · ")}
            trailing={<Icon name="chevron-right" size={14} />}
            onClick={() => void openThread(t.id)}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                void openThread(t.id);
              }
            }}
          >
            {t.title || "Untitled thread"}
          </ListRow>
        ))}
      </div>
    </div>
  );
}
