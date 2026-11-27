/**
 * Agents → Activity: recent changes (GET /api/activity) plus live
 * `scene.changed` events. Every change (the person's or an agent's) gets an
 * Undo button → `history {action:"undo", project, scene, id}`: the person's
 * undo, so ⇧⌘Z (redo) in that scene brings the change back.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { activity as fetchActivity, call, ToolError, type ActivityEntry } from "../../lib/api";
import { sessionColor } from "../../lib/agents";
import { useEvent } from "../../lib/events";
import { relativeTime, toMillis } from "../../lib/format";
import { navigate } from "../../lib/router";
import { toast, useServer } from "../../lib/store";
import { openProject, openScene } from "../../lib/sync";
import { Button, Empty, GridLoader, IconButton, Segmented } from "../../ui";
import { errorLine, firstLine, num, str, toastError } from "../../shell/feedback";

/** One feed row. */
export interface FeedItem {
  /** `project:txn` (txn ids are per project). */
  key: string;
  txn: number | string;
  project?: string;
  scene?: string;
  author: string;
  kind?: string;
  summary: string;
  at: number;
  color?: string;
  session?: string;
  /** The person made it. */
  mine: boolean;
  /** Undone in this session (or reported by the server). */
  undone: boolean;
}

const PAGE = 40;

/** Normalise an activity row or a scene.changed event. */
export function toFeedItem(e: ActivityEntry | Record<string, unknown>): FeedItem | null {
  const txn = (e.txn ?? e.id) as number | string | undefined;
  if (txn == null || txn === "") return null;
  const project = str(e.project);
  const author = str(e.author) ?? str(e.by) ?? "Someone";
  const callerKind = str(e.caller) ?? str(e.author_kind) ?? str(e.caller_kind);
  const at = e.at ?? e.time ?? e.created ?? e.ts;
  return {
    key: `${project ?? ""}:${String(txn)}`,
    txn,
    project,
    scene: str(e.scene),
    author,
    kind: str(e.kind),
    summary: str(e.summary) ?? str(e.message) ?? str(e.kind) ?? "Changed",
    at: typeof at === "string" || typeof at === "number" ? toMillis(at) || Date.now() : Date.now(),
    color: str(e.color),
    session: str(e.session),
    mine: author === "You" || callerKind === "person",
    undone: e.undone === true || e.undone_by != null,
  };
}

/** The current time, refreshed every `ms` (for relative times). */
export function useNowTick(ms: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(t);
  }, [ms]);
  return now;
}

/** Activity tab. */
export function ActivityTab() {
  const online = useServer((s) => s.status === "online");
  const focusProject = useServer((s) => s.focus.project);
  const projects = useServer((s) => s.projects);
  const sessions = useServer((s) => s.sessions);
  const [scope, setScope] = useState<"project" | "all">("project");
  const [items, setItems] = useState<FeedItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The server's cursor for the next older page (null: no more). */
  const [cursor, setCursor] = useState<number | string | null>(null);
  const [undoing, setUndoing] = useState<string | null>(null);
  const now = useNowTick(30_000);
  const project = scope === "project" ? focusProject : null;

  const load = useCallback(
    async (before?: number | string) => {
      setLoading(true);
      setError(null);
      try {
        const page = await fetchActivity({ project: project ?? undefined, limit: PAGE, before });
        const fresh = page.rows.map(toFeedItem).filter((x): x is FeedItem => x !== null);
        setItems((prev) => {
          const base = before == null ? [] : prev;
          const seen = new Set(base.map((x) => x.key));
          return [...base, ...fresh.filter((x) => !seen.has(x.key))];
        });
        setCursor(page.next);
      } catch (err) {
        setError(errorLine(err, "Could not load activity"));
      } finally {
        setLoading(false);
      }
    },
    [project],
  );

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  useEvent("scene.changed", (e) => {
    if (project && e.project !== project) return;
    const item = toFeedItem(e as unknown as Record<string, unknown>);
    if (!item) return;
    setItems((prev) => (prev.some((x) => x.key === item.key) ? prev : [item, ...prev]));
  });

  const nameOf = useMemo(() => new Map(projects.map((p) => [p.id, p.name])), [projects]);

  const colorOf = (it: FeedItem): string => {
    if (it.mine) return "var(--text)";
    if (it.session) return sessionColor(it.session, it.color);
    const s = sessions.find((x) => x.name === it.author);
    return s?.color ?? it.color ?? "var(--text-3)";
  };

  const undo = async (it: FeedItem) => {
    if (!it.project || !it.scene) return;
    setUndoing(it.key);
    try {
      const id = typeof it.txn === "number" ? it.txn : num(Number(it.txn)) ?? it.txn;
      const r = await call("history", { action: "undo", project: it.project, scene: it.scene, id });
      setItems((prev) => prev.map((x) => (x.key === it.key ? { ...x, undone: true } : x)));
      toast(firstLine(r.text, "Undone"), { duration: 2200 });
    } catch (err) {
      // Later changes touched the same things: the engine's hint names a history call, for agents.
      if (err instanceof ToolError && err.code === "conflict") toast(`${err.message}. Undo the later changes first.`, { tone: "warn", duration: 6000 });
      else toastError(err, "Could not undo that change");
    } finally {
      setUndoing(null);
    }
  };

  const open = async (it: FeedItem) => {
    if (!it.project) return;
    await openProject(it.project);
    if (it.scene) await openScene(it.scene);
    navigate("studio");
  };

  return (
    <div className="ag-activity">
      <div className="ag-toolbar">
        <Segmented<"project" | "all">
          label="Scope"
          size="sm"
          value={scope}
          onChange={setScope}
          options={[
            { value: "project", label: "This project", disabled: !focusProject },
            { value: "all", label: "All projects" },
          ]}
        />
        <span className="ag-toolbar__spacer" />
        <IconButton icon="refresh" label="Refresh" size="sm" onClick={() => void load()} disabled={!online || loading} />
      </div>
      {!online ? (
        <Empty size="sm" icon="history" title="Activity needs the studio server" description="Changes by you and your agents show up here once it is running." />
      ) : error && items.length === 0 ? (
        <Empty size="sm" icon="warning" title="Couldn’t load activity" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />
      ) : loading && items.length === 0 ? (
        <div className="ag-center">
          <GridLoader label="Loading activity" />
        </div>
      ) : items.length === 0 ? (
        <Empty size="sm" icon="history" title="Nothing has changed yet" description="Every edit by you or an agent lands here, newest first." />
      ) : (
        <ol className="ag-feed" aria-label="Recent changes">
          {items.map((it) => (
            <li key={it.key} className="ag-feed__row" data-undone={it.undone ? "" : undefined}>
              <span className="ag-feed__dot" style={{ background: colorOf(it) }} aria-hidden="true" />
              <div className="ag-feed__main">
                <div className="ag-feed__line">
                  <span className="ag-feed__who" style={it.mine ? undefined : { color: colorOf(it) }}>
                    {it.author}
                  </span>
                  <span className="ag-feed__what">{it.summary}</span>
                </div>
                <div className="ag-feed__meta">
                  {it.project && (
                    <button type="button" className="ag-link" onClick={() => void open(it)}>
                      {scope === "all" ? `${nameOf.get(it.project) ?? it.project}${it.scene ? " · " : ""}` : ""}
                      {it.scene ?? ""}
                    </button>
                  )}
                  <span className="mono">#{String(it.txn)}</span>
                  <time dateTime={new Date(it.at).toISOString()}>{relativeTime(it.at, now)}</time>
                  {it.undone && <span>undone</span>}
                </div>
              </div>
              {!it.undone && it.scene && (
                <Button size="sm" variant="ghost" icon="undo" loading={undoing === it.key} onClick={() => void undo(it)} aria-label={it.mine ? `Undo: ${it.summary}` : `Undo ${it.author}’s change: ${it.summary}`}>
                  Undo
                </Button>
              )}
            </li>
          ))}
        </ol>
      )}
      {items.length > 0 && cursor != null && (
        <div className="ag-more">
          <Button size="sm" variant="ghost" loading={loading} onClick={() => void load(cursor ?? undefined)}>
            Load older
          </Button>
        </div>
      )}
    </div>
  );
}
