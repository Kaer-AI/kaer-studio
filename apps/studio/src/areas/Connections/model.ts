/**
 * Connections data: external MCP servers through the `ext` tool.
 *
 * Shapes relied on (parsed tolerantly):
 * - `ext servers` data / `connections` events: `[...]` or `{servers|connections: [...]}`
 *   of rows `{id, name, transport: stdio|http|sse, command, args | url, summary,
 *   enabled, trusted, state: disabled|connecting|ready|error, error?: string,
 *   tools: <count> (or Tool[]), server?: {name, version}}`.
 * - `ext tools {server}` data: `[...]` or `{tools: [...]}` of
 *   `{name, title?, description?, inputSchema|input_schema|schema?}`.
 * - `ext describe {server, tool}` data: `{server, tool: "<name>", title,
 *   description, input_schema, annotations}` (or `{tool: {…}}`).
 * - `ext log {id, lines?}` data: `{lines|stderr|log: string[]}`, a string, or the text.
 *
 * Agent actions (servers, tools, describe, call) take `server`; person-only
 * actions (add, remove, enable, disable, restart, trust, untrust, log) take `id`.
 */
import { call, type ToolImage } from "../../lib/api";
import { isRecord, listOf, num, objectOf, str } from "../../shell/feedback";

/** Connection state. */
export type ConnState = "ready" | "connecting" | "error" | "disabled";

/** How a connection is reached, for the edit sheet. Secret values (env,
 * headers, URL credentials) come back redacted as `***`; sending `***` back
 * keeps the stored value. */
export interface ConnectionSpec {
  transport: "stdio" | "http" | "sse";
  command: string;
  args: string[];
  env: Record<string, string>;
  url: string;
  headers: Record<string, string>;
}

/** One external server row. */
export interface Connection {
  id: string;
  name: string;
  kind: string;
  summary: string;
  spec: ConnectionSpec;
  enabled: boolean;
  trusted: boolean;
  state: ConnState;
  message?: string;
  toolCount: number | null;
  tools: ExtTool[];
  serverName?: string;
  serverVersion?: string;
  instructions?: string;
}

/** A tool on an external server. */
export interface ExtTool {
  name: string;
  title?: string;
  description?: string;
  schema: unknown;
}

/** Parse a ConnectionState (`{state, message}` or a bare string). */
export function toConnState(raw: unknown, enabled = true): { state: ConnState; message?: string } {
  const r = isRecord(raw) ? raw : null;
  const s = (typeof raw === "string" ? raw : r ? str(r.state) ?? str(r.kind) : undefined)?.toLowerCase();
  const message = r ? str(r.message) ?? (isRecord(r.error) ? str(r.error.message) : str(r.error)) : undefined;
  if (s === "ready" || s === "connected" || s === "ok") return { state: "ready" };
  if (s === "connecting" || s === "starting" || s === "reconnecting") return { state: "connecting" };
  if (s === "disabled" || s === "off") return { state: "disabled" };
  if (s === "error" || s === "failed" || message) return { state: "error", message };
  return { state: enabled ? "connecting" : "disabled" };
}

/** Normalise a tool. */
export function toTool(raw: unknown): ExtTool | null {
  if (!isRecord(raw)) return null;
  const name = str(raw.name) ?? str(raw.tool);
  if (!name) return null;
  return {
    name,
    title: str(raw.title) ?? (isRecord(raw.annotations) ? str(raw.annotations.title) : undefined),
    description: str(raw.description),
    schema: raw.inputSchema ?? raw.input_schema ?? raw.schema ?? null,
  };
}

function stringMap(v: unknown): Record<string, string> {
  const out: Record<string, string> = {};
  if (isRecord(v)) for (const [k, x] of Object.entries(v)) if (typeof x === "string") out[k] = x;
  return out;
}

/** The transport fields of a row: flat (`ext servers`) or under `spec.transport`. */
function toSpec(raw: Record<string, unknown>, transport: Record<string, unknown> | null, kind: string): ConnectionSpec {
  const src = transport ?? raw;
  return {
    transport: kind === "http" || kind === "sse" ? kind : "stdio",
    command: str(src.command) ?? "",
    args: Array.isArray(src.args) ? src.args.filter((a): a is string => typeof a === "string") : [],
    env: stringMap(src.env),
    url: str(src.url) ?? "",
    headers: stringMap(src.headers),
  };
}

/** Normalise a snapshot row. */
export function toConnection(raw: unknown): Connection | null {
  if (!isRecord(raw)) return null;
  const id = str(raw.id) ?? str(raw.name);
  if (!id) return null;
  const enabled = raw.enabled !== false;
  const st = toConnState(raw.state, enabled);
  const message = st.message ?? str(raw.error);
  const tools = listOf(raw.tools).map(toTool).filter((t): t is ExtTool => t !== null);
  const spec = isRecord(raw.spec) ? raw.spec : null;
  const transport = spec && isRecord(spec.transport) ? spec.transport : null;
  const server = isRecord(raw.server) ? raw.server : null;
  const kind = str(raw.kind) ?? str(raw.transport) ?? (transport ? str(transport.type) : undefined) ?? (str(raw.url) ? "http" : "stdio");
  return {
    id,
    name: str(raw.name) ?? id,
    kind,
    summary: str(raw.summary) ?? str(raw.command) ?? str(raw.url) ?? (transport ? str(transport.command) ?? str(transport.url) ?? "" : ""),
    spec: toSpec(raw, transport, kind),
    enabled,
    trusted: raw.trusted === true,
    state: enabled ? st.state : "disabled",
    message,
    toolCount: num(raw.tool_count) ?? num(raw.tools_count) ?? num(raw.tools) ?? (Array.isArray(raw.tools) ? tools.length : null),
    tools,
    serverName: server ? str(server.name) : undefined,
    serverVersion: server ? str(server.version) : undefined,
    instructions: str(raw.instructions),
  };
}

/** `ext servers`. */
export async function listConnections(): Promise<Connection[]> {
  const r = await call("ext", { action: "servers" });
  return listOf(r.data, "servers", "connections", "items")
    .map(toConnection)
    .filter((c): c is Connection => c !== null);
}

/** `ext tools {server}`. */
export async function listTools(server: string): Promise<ExtTool[]> {
  const r = await call("ext", { action: "tools", server });
  return listOf(r.data, "tools", "items")
    .map(toTool)
    .filter((t): t is ExtTool => t !== null);
}

/** `ext describe {server, tool}`. */
export async function describeTool(server: string, tool: string): Promise<ExtTool | null> {
  const r = await call("ext", { action: "describe", server, tool });
  const d = r.data;
  return toTool(isRecord(d) && isRecord(d.tool) ? d.tool : d);
}

/** Result of a test call. */
export interface CallOutcome {
  ok: boolean;
  text: string;
  data: unknown;
  images: ToolImage[];
  ms: number;
}

/** `ext call {server, tool, args}`. Throws ToolError on failure. */
export async function testCall(server: string, tool: string, args: Record<string, unknown>): Promise<CallOutcome> {
  const t0 = performance.now();
  const r = await call("ext", { action: "call", server, tool, args });
  return { ok: r.ok, text: r.text, data: r.data, images: r.images, ms: Math.round(performance.now() - t0) };
}

/** `ext log {id, lines?}` → stderr lines (person only). */
export async function readLog(id: string, count?: number): Promise<string[]> {
  const r = await call("ext", { action: "log", id, ...(count ? { lines: count } : {}) });
  const d = r.data;
  if (typeof d === "string") return d.split("\n");
  const lines = listOf(d, "lines", "stderr", "log", "stderr_tail");
  if (lines.length) return lines.map(String);
  return r.text ? r.text.split("\n") : [];
}

/** Person-only actions that take only the server id. */
export type ServerAction = "remove" | "enable" | "disable" | "restart" | "trust" | "untrust";

/** Run a person-only action `{action, id}` on one server; returns the result text. */
export async function serverAction(action: ServerAction, id: string): Promise<string> {
  const r = await call("ext", { action, id });
  return r.text;
}

/** Transport of a new connection (kaer_mcp TransportSpec). */
export type TransportSpec =
  | { type: "stdio"; command: string; args: string[]; env: Record<string, string> }
  | { type: "http"; url: string; headers: Record<string, string> };

/** The flat `ext` fields of a transport. */
function transportFields(transport: TransportSpec): Record<string, unknown> {
  return transport.type === "stdio"
    ? { transport: "stdio", command: transport.command, args: transport.args, env: transport.env }
    : { transport: "http", url: transport.url, headers: transport.headers };
}

/**
 * `ext add` with flat fields: `{name, transport:"stdio", command, args, env}` or
 * `{name, transport:"http", url, headers}`, plus `trusted` when set. Returns {text, id?}.
 */
export async function addConnection(name: string, transport: TransportSpec, trusted = false): Promise<{ text: string; id?: string }> {
  const r = await call("ext", { action: "add", name, ...transportFields(transport), ...(trusted ? { trusted: true } : {}) });
  const d = objectOf(r.data, "connection");
  return { text: r.text, id: d ? str(d.id) : undefined };
}

/**
 * `ext update {id, name, trusted, …transport}`: the whole transport is sent, so
 * env/header lines removed in the sheet are dropped; `***` values keep the
 * stored secret. The server restarts with the new settings. Returns the text.
 */
export async function updateConnection(id: string, name: string, transport: TransportSpec, trusted: boolean): Promise<string> {
  const r = await call("ext", { action: "update", id, name, trusted, ...transportFields(transport) });
  return r.text;
}

/** `ext import {json}` with a standard `mcpServers` config; returns {text, ids}. */
export async function importConnections(json: string): Promise<{ text: string; ids: string[] }> {
  const r = await call("ext", { action: "import", json });
  const ids = listOf(r.data, "ids", "added", "servers").map((x) => (isRecord(x) ? str(x.id) ?? "" : String(x))).filter(Boolean);
  return { text: r.text, ids };
}

/* ------------------------------------------------------------ parsing helpers for the Add sheet */

/** Split a command line into words (double/single quotes group, backslash escapes). */
export function splitArgs(line: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: '"' | "'" | null = null;
  let has = false;
  for (let i = 0; i < line.length; i += 1) {
    const c = line[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < line.length) cur += line[++i];
      else cur += c;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      has = true;
    } else if (c === "\\" && i + 1 < line.length) {
      cur += line[++i];
      has = true;
    } else if (/\s/.test(c)) {
      if (has || cur) out.push(cur);
      cur = "";
      has = false;
    } else {
      cur += c;
      has = true;
    }
  }
  if (has || cur) out.push(cur);
  return out;
}

/** Join words into a command line that splitArgs reads back (quotes words with spaces, quotes or backslashes). */
export function joinArgs(words: string[]): string {
  return words.map((w) => (w === "" || /[\s"'\\]/.test(w) ? `"${w.replace(/["\\]/g, "\\$&")}"` : w)).join(" ");
}

/** `KEY=value` / `Name: value` lines for the sheet's text areas (inverse of parsePairs). */
export function pairsText(pairs: Record<string, string>, sep: "=" | ":"): string {
  return Object.entries(pairs)
    .map(([k, v]) => (sep === "=" ? `${k}=${v}` : `${k}: ${v}`))
    .join("\n");
}

/** Parse `KEY=value` (env) or `Key: value` (headers) lines. Returns pairs plus the 1-based bad lines. */
export function parsePairs(text: string, sep: "=" | ":"): { pairs: Record<string, string>; bad: number[] } {
  const pairs: Record<string, string> = {};
  const bad: number[] = [];
  text.split(/\r?\n/).forEach((raw, i) => {
    const line = raw.trim();
    if (!line || line.startsWith("#")) return;
    const at = line.indexOf(sep);
    const key = at > 0 ? line.slice(0, at).trim() : "";
    if (!key || /\s/.test(key)) {
      bad.push(i + 1);
      return;
    }
    pairs[key] = line.slice(at + 1).trim();
  });
  return { pairs, bad };
}

/** A JSON skeleton for a tool's input schema (required + top-level properties with typed placeholders). */
export function argsSkeleton(schema: unknown): string {
  if (!isRecord(schema) || !isRecord(schema.properties)) return "{}";
  const required = Array.isArray(schema.required) ? schema.required.filter((x): x is string => typeof x === "string") : [];
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(schema.properties)) {
    if (required.length && !required.includes(k)) continue;
    out[k] = placeholder(v);
  }
  return JSON.stringify(out, null, 2);
}

function placeholder(v: unknown): unknown {
  if (!isRecord(v)) return null;
  if (v.default !== undefined) return v.default;
  if (Array.isArray(v.enum) && v.enum.length) return v.enum[0];
  const t = Array.isArray(v.type) ? v.type[0] : v.type;
  switch (t) {
    case "string":
      return "";
    case "number":
    case "integer":
      return 0;
    case "boolean":
      return false;
    case "array":
      return [];
    case "object":
      return {};
    default:
      return null;
  }
}
