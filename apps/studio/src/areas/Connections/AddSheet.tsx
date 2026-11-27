/**
 * Connections → Add sheet: stdio command, HTTP URL + headers, or a pasted
 * mcpServers JSON. With `editing` it is the Edit sheet for one connection:
 * prefilled, no JSON tab, saved with `ext update`.
 */
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { Button, Field, Segmented, Sheet, TextArea, TextInput, Toggle } from "../../ui";
import { errorLine } from "../../shell/feedback";
import { addConnection, importConnections, joinArgs, pairsText, parsePairs, splitArgs, updateConnection, type Connection, type TransportSpec } from "./model";

type Mode = "stdio" | "http" | "json";

const JSON_PLACEHOLDER = `{
  "mcpServers": {
    "image-gen": { "command": "npx", "args": ["-y", "some-mcp-server"] }
  }
}`;

/** What the Add sheet created. */
export interface AddResult {
  text: string;
  ids: string[];
}

/** File names too generic to name a server by; their folder names it instead. */
const GENERIC_FILES = new Set(["server", "index", "main", "mcp", "cli", "app", "run"]);

/** A name suggested from the command (package or script) or the URL host. */
function deriveName(mode: Mode, command: string, url: string): string {
  if (mode === "stdio") {
    const words = splitArgs(command);
    const pkg = words.find((w, i) => i > 0 && !w.startsWith("-")) ?? words[0] ?? "";
    const parts = pkg.replace(/^@[^/]+\//, "").replace(/[@:].*$/, "").split("/").filter(Boolean);
    const file = (parts.pop() ?? "").replace(/\.(py|js|mjs|cjs|ts|rb|sh)$/i, "");
    return GENERIC_FILES.has(file.toLowerCase()) && parts.length ? parts[parts.length - 1] : file;
  }
  try {
    return new URL(url).hostname.split(".")[0] ?? "";
  } catch {
    return "";
  }
}

function jsonError(text: string): string | null {
  if (!text.trim()) return null;
  try {
    const v: unknown = JSON.parse(text);
    if (typeof v !== "object" || v === null) return "Expected a JSON object";
    return null;
  } catch (err) {
    return err instanceof Error ? err.message : "Invalid JSON";
  }
}

/** Add (or, with `editing`, edit) connection sheet. */
export function AddConnectionSheet({ open, onClose, onDone, editing = null }: { open: boolean; onClose: () => void; onDone: (r: AddResult) => void; editing?: Connection | null }) {
  const [mode, setMode] = useState<Mode>("stdio");
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [env, setEnv] = useState("");
  const [url, setUrl] = useState("");
  const [headers, setHeaders] = useState("");
  const [json, setJson] = useState("");
  const [trusted, setTrusted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    const spec = editing?.spec;
    setMode(spec && spec.transport !== "stdio" ? "http" : "stdio");
    setName(editing?.name ?? "");
    setCommand(spec?.command ? joinArgs([spec.command, ...spec.args]) : "");
    setEnv(spec ? pairsText(spec.env, "=") : "");
    setUrl(spec?.url ?? "");
    setHeaders(spec ? pairsText(spec.headers, ":") : "");
    setJson("");
    setTrusted(editing?.trusted ?? false);
    setBusy(false);
    setError(null);
    // Prefill once per opening: later snapshots of the same row (state
    // changes) must not overwrite what the person is typing.
  }, [open, editing?.id]);

  const envParsed = useMemo(() => parsePairs(env, "="), [env]);
  const headersParsed = useMemo(() => parsePairs(headers, ":"), [headers]);
  const jsonProblem = useMemo(() => jsonError(json), [json]);
  // The derived name is only a suggestion (placeholder): typing replaces it
  // instead of appending to it.
  const suggested = deriveName(mode, command, url).trim();
  const finalName = name.trim() || suggested;
  const urlProblem = mode === "http" && url.trim() && !/^https?:\/\/\S+$/i.test(url.trim()) ? "Use an http:// or https:// URL" : null;

  const ready =
    mode === "json"
      ? !!json.trim() && !jsonProblem
      : mode === "stdio"
        ? !!finalName && splitArgs(command).length > 0 && envParsed.bad.length === 0
        : !!finalName && !!url.trim() && !urlProblem && headersParsed.bad.length === 0;

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    try {
      if (mode === "json" && !editing) {
        const r = await importConnections(json.trim());
        onDone({ text: r.text, ids: r.ids });
      } else {
        let transport: TransportSpec;
        if (mode === "stdio") {
          const [cmd, ...args] = splitArgs(command);
          transport = { type: "stdio", command: cmd ?? "", args, env: envParsed.pairs };
        } else {
          transport = { type: "http", url: url.trim(), headers: headersParsed.pairs };
        }
        if (editing) {
          const text = await updateConnection(editing.id, finalName, transport, trusted);
          onDone({ text, ids: [editing.id] });
        } else {
          const r = await addConnection(finalName, transport, trusted);
          onDone({ text: r.text, ids: r.id ? [r.id] : [] });
        }
      }
    } catch (err) {
      setError(errorLine(err, editing ? "Could not save the connection" : "Could not add the connection"));
      setBusy(false);
    }
  };

  return (
    <Sheet
      open={open}
      onClose={onClose}
      title={editing ? `Edit ${editing.name}` : "Add a connection"}
      description={
        editing
          ? "Saving restarts the server with these settings. Secret values show as ***; leave them to keep them."
          : "An MCP server that gives you and your agents more tools. It runs with your permissions."
      }
      art="add-connection"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="accent" loading={busy} disabled={!ready} onClick={() => void submit()}>
            {editing ? "Save" : mode === "json" ? "Import" : "Add connection"}
          </Button>
        </>
      }
    >
      <form
        className="cn-form"
        onSubmit={(e) => void submit(e)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void submit();
        }}
      >
        <Segmented<Mode>
          label="Connection type"
          full
          value={mode}
          onChange={(m) => {
            setMode(m);
            setError(null);
          }}
          options={[
            { value: "stdio", label: "Command", icon: "terminal" },
            { value: "http", label: "HTTP URL", icon: "link" },
            ...(editing ? [] : [{ value: "json" as const, label: "Paste JSON", icon: "copy" as const }]),
          ]}
        />
        {mode === "stdio" && (
          <>
            <Field label="Command" hint="The program and its arguments, as you would type them">
              <TextInput data-autofocus="" mono value={command} placeholder="npx -y @scope/some-mcp-server --flag" onChange={(e) => setCommand(e.target.value)} spellCheck={false} autoComplete="off" />
            </Field>
            <Field label="Environment" hint="One KEY=value per line" error={envParsed.bad.length ? `Line ${envParsed.bad.join(", ")}: use KEY=value` : undefined}>
              <TextArea className="cn-mono" value={env} rows={3} placeholder={"API_KEY=…"} onChange={(e) => setEnv(e.target.value)} spellCheck={false} />
            </Field>
          </>
        )}
        {mode === "http" && (
          <>
            <Field label="URL" error={urlProblem ?? undefined}>
              <TextInput data-autofocus="" mono value={url} placeholder="https://example.com/mcp" onChange={(e) => setUrl(e.target.value)} spellCheck={false} autoComplete="off" />
            </Field>
            <Field label="Headers" hint="One Name: value per line" error={headersParsed.bad.length ? `Line ${headersParsed.bad.join(", ")}: use Name: value` : undefined}>
              <TextArea className="cn-mono" value={headers} rows={3} placeholder={"Authorization: Bearer …"} onChange={(e) => setHeaders(e.target.value)} spellCheck={false} />
            </Field>
          </>
        )}
        {mode !== "json" && (
          <div className="cn-form__row">
            <Field label="Name" hint="Agents call the server by this name">
              <TextInput value={name} placeholder={suggested || "image-gen"} onChange={(e) => setName(e.target.value)} maxLength={64} />
            </Field>
            <Field label="Assistant">
              <Toggle checked={trusted} onChange={setTrusted} label="Trusted" aria-label="Let the assistant call this server without asking" />
            </Field>
          </div>
        )}
        {mode === "json" && (
          <Field label="mcpServers JSON" hint="The config block other MCP clients use (Claude Desktop, Cursor, VS Code)" error={jsonProblem ?? undefined}>
            <TextArea data-autofocus="" className="cn-mono" value={json} rows={9} placeholder={JSON_PLACEHOLDER} onChange={(e) => setJson(e.target.value)} spellCheck={false} />
          </Field>
        )}
        {error && (
          <p className="cn-form__error" role="alert">
            {error}
          </p>
        )}
        <button type="submit" hidden aria-hidden="true" tabIndex={-1} />
      </form>
    </Sheet>
  );
}
