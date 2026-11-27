/**
 * Connections area: external MCP servers the person connected. Rows (state,
 * name, transport, tool count, trust, enable), Add sheet, tool browser with a
 * test call, stderr log, edit / restart / remove. Live on `connections` events.
 * `#/connections/add` opens the Add sheet.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { useEvent } from "../../lib/events";
import { navigate, useRoute } from "../../lib/router";
import { toast, useServer } from "../../lib/store";
import { Badge, Button, Dot, Empty, GridLoader, IconButton, ScrollArea, SplitView, Tabs, tabPanelProps, Toggle, Tooltip } from "../../ui";
import { errorLine, firstLine, toastError } from "../../shell/feedback";
import { AddConnectionSheet } from "./AddSheet";
import { listConnections, serverAction, toConnState, type Connection, type ServerAction } from "./model";
import { LogView, ToolBrowser } from "./ToolBrowser";
import "./connections.css";

const STATE_LABEL: Record<Connection["state"], string> = { ready: "Connected", connecting: "Connecting", error: "Error", disabled: "Off" };

function StateMark({ c }: { c: Connection }) {
  if (c.state === "connecting") return <GridLoader size={9} label="Connecting" />;
  return <Dot tone={c.state === "ready" ? "ok" : c.state === "error" ? "danger" : "idle"} size={7} label={STATE_LABEL[c.state]} />;
}

function Row({ c, selected, onSelect, onAction }: { c: Connection; selected: boolean; onSelect: () => void; onAction: (a: ServerAction) => void }) {
  return (
    <div className="cn-row" role="option" aria-selected={selected} tabIndex={selected ? 0 : -1} data-id={c.id} onClick={onSelect} onKeyDown={(e) => (e.key === "Enter" ? onSelect() : undefined)}>
      <span className="cn-row__state">
        <StateMark c={c} />
      </span>
      <span className="cn-row__main">
        <span className="cn-row__name">{c.name}</span>
        <span className="cn-row__meta">
          <span className="cn-row__kind">{c.kind}</span>
          {c.toolCount != null && c.state === "ready" && <span className="mono">{c.toolCount} {c.toolCount === 1 ? "tool" : "tools"}</span>}
          {c.state === "error" && <span className="cn-row__err">{c.message ?? "error"}</span>}
        </span>
      </span>
      <span className="cn-row__toggles" onClick={(e) => e.stopPropagation()}>
        <Tooltip label={c.trusted ? "Trusted: the assistant calls it without asking" : "The assistant asks before each call"}>
          <button type="button" className="cn-trust" aria-pressed={c.trusted} aria-label={`Trust ${c.name}`} onClick={() => onAction(c.trusted ? "untrust" : "trust")}>
            {c.trusted ? "Trusted" : "Ask"}
          </button>
        </Tooltip>
        <Toggle checked={c.enabled} onChange={(on) => onAction(on ? "enable" : "disable")} aria-label={`${c.enabled ? "Turn off" : "Turn on"} ${c.name}`} />
      </span>
    </div>
  );
}

/** Connections: external MCP servers. */
export default function Connections() {
  const { path } = useRoute();
  const online = useServer((s) => s.status === "online");
  const [conns, setConns] = useState<Connection[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  // The edited row stays set while the sheet animates closed.
  const [editing, setEditing] = useState<Connection | null>(null);
  const [editOpen, setEditOpen] = useState(false);
  const [tab, setTab] = useState<"tools" | "log">("tools");
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const timer = useRef<number | undefined>(undefined);

  const load = useCallback(async (): Promise<Connection[] | null> => {
    try {
      const list = await listConnections();
      setConns(list);
      setError(null);
      return list;
    } catch (err) {
      setError(errorLine(err, "Could not list connections"));
      return null;
    }
  }, []);

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  useEvent("connections", (e) => {
    if (e.id) {
      const st = toConnState(e.state);
      setConns((prev) => prev?.map((c) => (c.id === e.id ? { ...c, state: c.enabled || st.state === "disabled" ? st.state : c.state, message: st.message } : c)) ?? prev);
    }
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void load(), 250);
  });

  useEffect(() => {
    if (path[0] === "add") {
      setAdding(true);
      navigate("connections");
    }
  }, [path]);

  useEffect(() => {
    if (!conns || conns.length === 0) return;
    if (!selected || !conns.some((c) => c.id === selected)) setSelected(conns[0].id);
  }, [conns, selected]);

  const current = conns?.find((c) => c.id === selected) ?? null;

  useEffect(() => setConfirmRemove(false), [selected]);

  const act = async (c: Connection, action: ServerAction) => {
    const optimistic: Partial<Connection> =
      action === "trust" ? { trusted: true } : action === "untrust" ? { trusted: false } : action === "enable" ? { enabled: true, state: "connecting" } : action === "disable" ? { enabled: false, state: "disabled" } : action === "restart" ? { state: c.enabled ? "connecting" : c.state } : {};
    const before = c;
    setConns((prev) => prev?.map((x) => (x.id === c.id ? { ...x, ...optimistic } : x)) ?? prev);
    setBusy(action);
    try {
      const text = await serverAction(action, c.id);
      toast(firstLine(text, `${c.name}: ${action}`), { duration: 2000 });
      if (action === "remove") {
        setConfirmRemove(false);
        setSelected(null);
      }
      void load();
    } catch (err) {
      setConns((prev) => prev?.map((x) => (x.id === c.id ? before : x)) ?? prev);
      toastError(err, `Could not ${action} ${c.name}`);
    } finally {
      setBusy(null);
    }
  };

  const list = (
    <div className="pane cn-list">
      <div className="cn-list__head">
        <span className="cn-list__title">Connections</span>
        {conns && <span className="mono cn-list__count">{conns.length}</span>}
        <span className="cn-spacer" />
        <Button size="sm" variant="secondary" icon="plus" disabled={!online} onClick={() => setAdding(true)}>
          Add
        </Button>
      </div>
      <ScrollArea className="cn-list__body" fade>
        {!online ? (
          <Empty size="sm" icon="connections" title="Offline" description="Connections run inside the studio server." />
        ) : error && !conns ? (
          <Empty size="sm" icon="warning" title="Couldn’t list connections" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />
        ) : !conns ? (
          <div className="cn-center">
            <GridLoader label="Loading connections" />
          </div>
        ) : conns.length === 0 ? (
          <div className="cn-list__none">No servers yet.</div>
        ) : (
          <div
            role="listbox"
            aria-label="Connections"
            onKeyDown={(e) => {
              if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
              e.preventDefault();
              const i = conns.findIndex((c) => c.id === selected);
              const next = conns[e.key === "ArrowDown" ? Math.min(conns.length - 1, i + 1) : Math.max(0, i - 1)];
              if (!next) return;
              setSelected(next.id);
              e.currentTarget.querySelector<HTMLElement>(`[data-id="${CSS.escape(next.id)}"]`)?.focus();
            }}
          >
            {conns.map((c) => (
              <Row key={c.id} c={c} selected={c.id === selected} onSelect={() => setSelected(c.id)} onAction={(a) => void act(c, a)} />
            ))}
          </div>
        )}
      </ScrollArea>
    </div>
  );

  return (
    <div className="cn">
      <SplitView id="connections.list" side="start" defaultSize={300} min={240} max={440} label="Resize connection list" pane={list}>
        <div className="cn-main">
          {current ? (
            <div className="cn-detail">
              <header className="cn-detail__head">
                <div className="cn-detail__title">
                  <StateMark c={current} />
                  <h1 className="cn-detail__name">{current.name}</h1>
                  <Badge outline mono>
                    {current.kind}
                  </Badge>
                  {current.serverName && (
                    <span className="cn-detail__server mono">
                      {current.serverName}
                      {current.serverVersion ? ` ${current.serverVersion}` : ""}
                    </span>
                  )}
                  <span className="cn-spacer" />
                  <IconButton
                    icon="edit"
                    label={`Edit ${current.name}`}
                    size="sm"
                    disabled={busy !== null || !online}
                    onClick={() => {
                      setEditing(current);
                      setEditOpen(true);
                    }}
                  />
                  <IconButton icon="refresh" label="Restart" size="sm" disabled={busy !== null || !current.enabled} onClick={() => void act(current, "restart")} />
                  <IconButton icon="trash" label={`Remove ${current.name}`} size="sm" disabled={busy !== null} onClick={() => setConfirmRemove(true)} />
                </div>
                <div className="cn-detail__summary mono selectable">{current.summary || current.id}</div>
                <p className="cn-detail__ref">
                  Agents call it by its id <code className="mono selectable">{current.id}</code>
                  {current.name !== current.id && (
                    <>
                      {" "}or its name <code className="mono selectable">{current.name}</code>
                    </>
                  )}
                  .
                </p>
                {current.state === "error" && current.message && (
                  <p className="cn-detail__error" role="alert">
                    {current.message}
                  </p>
                )}
                {confirmRemove && (
                  <div className="cn-confirm" role="alertdialog" aria-label={`Remove ${current.name}?`}>
                    <span>Remove {current.name}? Agents lose its tools.</span>
                    <span className="cn-spacer" />
                    <Button size="sm" variant="ghost" onClick={() => setConfirmRemove(false)}>
                      Cancel
                    </Button>
                    <Button size="sm" variant="danger" loading={busy === "remove"} onClick={() => void act(current, "remove")} autoFocus>
                      Remove
                    </Button>
                  </div>
                )}
              </header>
              <Tabs<"tools" | "log">
                id="cn-detail"
                label="Connection"
                size="sm"
                value={tab}
                onChange={setTab}
                items={[
                  { value: "tools", label: "Tools", count: current.state === "ready" ? current.toolCount ?? undefined : undefined },
                  { value: "log", label: "Log" },
                ]}
              />
              <div className="cn-detail__body" {...tabPanelProps("cn-detail", tab)}>
                {tab === "tools" ? <ToolBrowser key={`${current.id}:${current.state}`} conn={current} /> : <LogView key={current.id} conn={current} />}
              </div>
            </div>
          ) : conns && conns.length === 0 ? (
            <Empty
              icon="connections"
              title="Plug in more tools"
              description="Connect MCP servers (image generators, references, search). You and your agents can call their tools; the assistant asks first unless you trust them."
              action={{ label: "Add a connection", icon: "plus", onClick: () => setAdding(true) }}
            />
          ) : (
            <Empty icon="connections" title="Pick a connection" description="Browse its tools, test a call and read its log." />
          )}
        </div>
      </SplitView>
      <AddConnectionSheet
        open={adding}
        onClose={() => setAdding(false)}
        onDone={(r) => {
          setAdding(false);
          toast(firstLine(r.text, "Connection added"), { tone: "ok" });
          void load().then((list) => {
            const id = r.ids[0];
            if (id && list?.some((c) => c.id === id)) setSelected(id);
          });
        }}
      />
      <AddConnectionSheet
        open={editOpen}
        editing={editing}
        onClose={() => setEditOpen(false)}
        onDone={(r) => {
          setEditOpen(false);
          toast(firstLine(r.text, "Connection saved"), { tone: "ok" });
          void load();
        }}
      />
    </div>
  );
}
