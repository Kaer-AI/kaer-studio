/** Connections → tool browser (schemas + test call) and the stderr log. */
import { useCallback, useEffect, useMemo, useState } from "react";
import { imageDataUrl } from "../../lib/api";
import { useEvent } from "../../lib/events";
import { Button, Empty, Field, GridLoader, IconButton, ScrollArea, TextArea, TextInput } from "../../ui";
import { errorLine } from "../../shell/feedback";
import { argsSkeleton, describeTool, listTools, readLog, testCall, type CallOutcome, type Connection, type ExtTool } from "./model";
import { plural } from "../../lib/format";

function pretty(v: unknown): string {
  try {
    return JSON.stringify(v, null, 2) ?? "null";
  } catch {
    return String(v);
  }
}

function TestCall({ server, tool }: { server: string; tool: ExtTool }) {
  const [args, setArgs] = useState(() => argsSkeleton(tool.schema));
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<CallOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);

  const parsed = useMemo((): { ok: true; value: Record<string, unknown> } | { ok: false; message: string } => {
    if (!args.trim()) return { ok: true, value: {} };
    try {
      const v: unknown = JSON.parse(args);
      if (typeof v !== "object" || v === null || Array.isArray(v)) return { ok: false, message: "Arguments must be a JSON object" };
      return { ok: true, value: v as Record<string, unknown> };
    } catch (err) {
      return { ok: false, message: err instanceof Error ? err.message : "Invalid JSON" };
    }
  }, [args]);

  const run = async () => {
    if (!parsed.ok || busy) return;
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      setResult(await testCall(server, tool.name, parsed.value));
    } catch (err) {
      setError(errorLine(err, "The call failed"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="cn-test" aria-label="Test call">
      <Field label="Arguments" hint={<span>JSON · <span className="mono">⌘↩</span> to run</span>} error={parsed.ok ? undefined : parsed.message}>
        <TextArea
          className="cn-mono"
          value={args}
          rows={6}
          autoResize
          maxRows={14}
          onChange={(e) => setArgs(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              void run();
            }
          }}
          spellCheck={false}
        />
      </Field>
      <div className="cn-test__actions">
        <Button size="sm" variant="primary" icon="play" loading={busy} disabled={!parsed.ok} onClick={() => void run()}>
          Run test call
        </Button>
        {result && <span className="cn-test__ms mono">{result.ms} ms</span>}
      </div>
      {error && (
        <div className="cn-result" data-tone="danger" role="alert">
          <pre className="mono selectable">{error}</pre>
        </div>
      )}
      {result && (
        <div className="cn-result">
          {result.text && <pre className="mono selectable">{result.text}</pre>}
          {result.images.length > 0 && (
            <div className="cn-result__images">
              {result.images.map((img, i) => (
                <img key={i} src={imageDataUrl(img)} alt={`Result image ${i + 1}`} />
              ))}
            </div>
          )}
          {result.data != null && (
            <details className="cn-result__data">
              <summary>Structured result</summary>
              <pre className="mono selectable">{pretty(result.data)}</pre>
            </details>
          )}
        </div>
      )}
    </section>
  );
}

/** Tools of one server: list, schema, test call. */
export function ToolBrowser({ conn }: { conn: Connection }) {
  const [tools, setTools] = useState<ExtTool[] | null>(conn.tools.length ? conn.tools : null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<ExtTool | null>(null);
  const [query, setQuery] = useState("");
  const ready = conn.state === "ready";

  const load = useCallback(async () => {
    if (!ready) return;
    try {
      setTools(await listTools(conn.id));
      setError(null);
    } catch (err) {
      setError(errorLine(err, "Could not list tools"));
    }
  }, [conn.id, ready]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!tools || tools.length === 0) return;
    if (!selected || !tools.some((t) => t.name === selected)) setSelected(tools[0].name);
  }, [tools, selected]);

  useEffect(() => {
    if (!selected) return undefined;
    const base = tools?.find((t) => t.name === selected) ?? null;
    setDetail(base);
    if (base && base.schema) return undefined;
    let live = true;
    describeTool(conn.id, selected)
      .then((t) => live && t && setDetail(t))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [selected, tools, conn.id]);

  if (!ready) {
    return (
      <Empty
        size="sm"
        icon="plug"
        title={conn.state === "connecting" ? "Connecting…" : conn.state === "disabled" ? "This connection is off" : "Not connected"}
        description={conn.state === "error" ? conn.message ?? "Check the log for details." : conn.state === "disabled" ? "Turn it on to browse its tools." : "Tools appear once the server answers."}
      />
    );
  }
  if (error && !tools) return <Empty size="sm" icon="warning" title="Couldn’t list tools" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />;
  if (!tools) {
    return (
      <div className="cn-center">
        <GridLoader label="Loading tools" />
      </div>
    );
  }
  if (tools.length === 0) return <Empty size="sm" icon="plug" title="No tools" description="This server is connected but offers no tools." />;

  const q = query.trim().toLowerCase();
  const shown = q ? tools.filter((t) => t.name.toLowerCase().includes(q) || (t.description ?? "").toLowerCase().includes(q)) : tools;

  return (
    <div className="cn-tools">
      <div className="cn-tools__list">
        {tools.length > 8 && (
          <div className="cn-tools__search">
            <TextInput size="sm" icon="search" variant="sunken" placeholder="Filter tools" aria-label="Filter tools" value={query} onChange={(e) => setQuery(e.target.value)} />
          </div>
        )}
        <ScrollArea className="cn-tools__scroll">
          <div role="listbox" aria-label="Tools">
            {shown.map((t) => (
              <button key={t.name} type="button" role="option" aria-selected={t.name === selected} className="cn-tool" onClick={() => setSelected(t.name)}>
                <span className="cn-tool__name mono">{t.name}</span>
                {t.description && <span className="cn-tool__desc">{t.description}</span>}
              </button>
            ))}
          </div>
        </ScrollArea>
      </div>
      <ScrollArea className="cn-tools__detail">
        {detail ? (
          <div className="cn-tool-detail">
            <h3 className="cn-tool-detail__name mono">{detail.name}</h3>
            {detail.title && detail.title !== detail.name && <p className="cn-tool-detail__title">{detail.title}</p>}
            {detail.description && <p className="cn-tool-detail__desc selectable">{detail.description}</p>}
            <details className="cn-schema" open>
              <summary>Input schema</summary>
              <pre className="mono selectable">{detail.schema ? pretty(detail.schema) : "No schema"}</pre>
            </details>
            <TestCall key={`${conn.id}:${detail.name}:${detail.schema ? 1 : 0}`} server={conn.id} tool={detail} />
          </div>
        ) : (
          <div className="cn-center">
            <GridLoader label="Loading tool" />
          </div>
        )}
      </ScrollArea>
    </div>
  );
}

/** stderr log of one server (`ext log`); refreshes on connection events. */
export function LogView({ conn }: { conn: Connection }) {
  const [lines, setLines] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setLines(await readLog(conn.id));
      setError(null);
    } catch (err) {
      setError(errorLine(err, "Could not read the log"));
    } finally {
      setLoading(false);
    }
  }, [conn.id]);

  useEffect(() => {
    void load();
  }, [load]);

  useEvent("connections", (e) => {
    if (!e.id || e.id === conn.id) void load();
  });

  return (
    <div className="cn-log">
      <div className="cn-log__bar">
        <span className="cn-log__label">stderr{lines ? ` · ${plural(lines.filter(Boolean).length, "line")}` : ""}</span>
        <span className="cn-spacer" />
        {loading && <GridLoader size={10} label="Refreshing log" />}
        <IconButton icon="refresh" label="Refresh log" size="sm" onClick={() => void load()} />
      </div>
      {error && !lines ? (
        <Empty size="sm" icon="warning" title="Couldn’t read the log" description={error} />
      ) : lines && lines.filter(Boolean).length === 0 ? (
        <Empty size="sm" icon="terminal" title="Nothing logged" description="Anything the server writes to stderr shows up here." />
      ) : (
        <ScrollArea className="cn-log__body">
          <pre className="mono selectable">{(lines ?? []).join("\n")}</pre>
        </ScrollArea>
      )}
    </div>
  );
}
