/** Agents → Connect: copy-ready MCP setup for common clients (GET /api/connect). */
import { useCallback, useEffect, useMemo, useState } from "react";
import { connectInfo, type ConnectInfo } from "../../lib/api";
import { copyText } from "../../lib/platform";
import { toast, useServer } from "../../lib/store";
import { Button, Empty, GridLoader, IconButton, Segmented } from "../../ui";
import { errorLine } from "../../shell/feedback";

type Client = "claude" | "cursor" | "vscode" | "codex" | "other";

const CLIENTS: ReadonlyArray<{ value: Client; label: string }> = [
  { value: "claude", label: "Claude Code" },
  { value: "cursor", label: "Cursor" },
  { value: "vscode", label: "VS Code" },
  { value: "codex", label: "Codex" },
  { value: "other", label: "Other" },
];

/** One copy-ready block. */
interface Block {
  title: string;
  /** Where it goes (file path or "Terminal"). */
  where: string;
  /** The real text (copied). */
  code: string;
  /** What is shown (token masked until revealed). */
  shown: string;
}

const NAME = "kaer-studio";

/** Mask all but the last 4 characters. */
export function maskToken(token: string): string {
  if (!token) return "";
  return `${"•".repeat(Math.min(24, Math.max(8, token.length - 4)))}${token.slice(-4)}`;
}

function stdioParts(stdio: string): { command: string; args: string[] } {
  const parts = (stdio || "kaer-studio mcp").trim().split(/\s+/);
  return { command: parts[0] ?? "kaer-studio", args: parts.slice(1) };
}

function json(v: unknown): string {
  return JSON.stringify(v, null, 2);
}

/** Build the blocks for a client with a given token text (real or masked). */
function blocksFor(client: Client, info: ConnectInfo, token: string): Array<Omit<Block, "shown">> {
  const { command, args } = stdioParts(info.stdio);
  const auth = { Authorization: `Bearer ${token}` };
  switch (client) {
    case "claude":
      return [
        { title: "Over HTTP (this running studio)", where: "Terminal", code: `claude mcp add --transport http ${NAME} ${info.mcp_url} --header "Authorization: Bearer ${token}"` },
        { title: "Over stdio (starts or joins the studio)", where: "Terminal", code: `claude mcp add ${NAME} -- ${[command, ...args].join(" ")}` },
      ];
    case "cursor":
      return [{ title: "Add to Cursor", where: "~/.cursor/mcp.json", code: json({ mcpServers: { [NAME]: { url: info.mcp_url, headers: auth } } }) }];
    case "vscode":
      return [{ title: "Add to VS Code", where: ".vscode/mcp.json", code: json({ servers: { [NAME]: { type: "http", url: info.mcp_url, headers: auth } } }) }];
    case "codex":
      return [
        {
          title: "Add to Codex",
          where: "~/.codex/config.toml",
          code: `[mcp_servers.${NAME}]\ncommand = ${JSON.stringify(command)}\nargs = [${args.map((a) => JSON.stringify(a)).join(", ")}]`,
        },
      ];
    case "other":
      return [
        { title: "Streamable HTTP", where: "mcpServers JSON", code: json({ mcpServers: { [NAME]: { type: "http", url: info.mcp_url, headers: auth } } }) },
        { title: "stdio", where: "mcpServers JSON", code: json({ mcpServers: { [NAME]: { command, args } } }) },
      ];
  }
}

function CodeBlock({ block }: { block: Block }) {
  const copy = async () => {
    const ok = await copyText(block.code);
    toast(ok ? `Copied: ${block.title}` : "Copy failed", { tone: ok ? "ok" : "danger", duration: 1800 });
  };
  return (
    <figure className="ag-code">
      <figcaption className="ag-code__head">
        <span className="ag-code__title">{block.title}</span>
        <span className="ag-code__where mono">{block.where}</span>
        <IconButton icon="copy" label="Copy" size="sm" onClick={() => void copy()} />
      </figcaption>
      <pre className="ag-code__body mono selectable">
        <code>{block.shown}</code>
      </pre>
    </figure>
  );
}

/** Connect tab. */
export function ConnectTab() {
  const online = useServer((s) => s.status === "online");
  const [info, setInfo] = useState<ConnectInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [client, setClient] = useState<Client>("claude");
  const [reveal, setReveal] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setInfo(await connectInfo());
    } catch (err) {
      setError(errorLine(err, "Could not read the connection details"));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  const blocks = useMemo<Block[]>(() => {
    if (!info) return [];
    const real = blocksFor(client, info, info.token);
    const shown = blocksFor(client, info, reveal ? info.token : maskToken(info.token));
    return real.map((b, i) => ({ ...b, shown: shown[i]?.code ?? b.code }));
  }, [info, client, reveal]);

  if (!online) {
    return <Empty size="sm" icon="plug" title="The studio server is offline" description="Connection details appear once the server is running." />;
  }
  if (loading && !info) {
    return (
      <div className="ag-center">
        <GridLoader label="Loading connection details" />
      </div>
    );
  }
  if (error && !info) {
    return <Empty size="sm" icon="warning" title="Couldn’t load connection details" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />;
  }
  if (!info) return null;

  return (
    <div className="ag-connect">
      <p className="ag-lead">
        Agents use the same 17 tools you do. They join the scene you have open, with their own colour and cursor.
      </p>
      <dl className="ag-facts">
        <dt>MCP URL</dt>
        <dd className="mono selectable">{info.mcp_url}</dd>
        <dt>Token</dt>
        <dd>
          <span className="mono selectable ag-token">{reveal ? info.token : maskToken(info.token)}</span>
          <IconButton icon={reveal ? "eye-off" : "eye"} label={reveal ? "Hide token" : "Show token"} size="sm" active={reveal} onClick={() => setReveal((v) => !v)} />
          <IconButton
            icon="copy"
            label="Copy token"
            size="sm"
            onClick={() => void copyText(info.token).then((ok) => toast(ok ? "Copied the token" : "Copy failed", { tone: ok ? "ok" : "danger", duration: 1800 }))}
          />
        </dd>
        <dt>stdio</dt>
        <dd className="mono selectable">{info.stdio || "kaer-studio mcp"}</dd>
      </dl>
      <div className="ag-connect__clients">
        <Segmented<Client> label="MCP client" value={client} onChange={setClient} options={CLIENTS} size="sm" />
        <Button size="sm" variant="ghost" icon="refresh" onClick={() => void load()} loading={loading}>
          Refresh
        </Button>
      </div>
      {blocks.map((b) => (
        <CodeBlock key={`${client}:${b.title}`} block={b} />
      ))}
      <p className="ag-note">The token gives full access to this studio. Regenerate it in Settings → Server if it leaks.</p>
    </div>
  );
}
