/** Settings sections: General, Assistant, Server, Rendering. */
import { useCallback, useEffect, useState } from "react";
import { connectInfo, getServer, regenerateToken, reveal, setSecret, type ConnectInfo } from "../../lib/api";
import { useConnectionState } from "../../lib/events";
import { copyText } from "../../lib/platform";
import { app, toast, useServer, useUi, type ServerStatus, type Theme } from "../../lib/store";
import { refreshState } from "../../lib/sync";
import { Badge, Button, Dot, IconButton, NumberField, Segmented, Select, Sheet, TextInput, Toggle } from "../../ui";
import { chooseTheme } from "../../shell/attention";
import { errorLine, toastError } from "../../shell/feedback";
import { CommitText, Row } from "./fields";
import { getPath, modelFits, type SettingsObj } from "./model";

const STATUS_LABEL: Record<ServerStatus, string> = {
  online: "Connected",
  connecting: "Connecting",
  offline: "Unreachable",
  "signed-out": "Signed out",
};

const STATUS_TONE: Record<ServerStatus, "ok" | "warn" | "danger"> = {
  online: "ok",
  connecting: "warn",
  offline: "danger",
  "signed-out": "danger",
};

/** Props every section gets. */
export interface SectionProps {
  settings: SettingsObj | null;
  save: (path: string, value: unknown, label: string) => Promise<boolean>;
  online: boolean;
}

const s = (v: unknown): string => (typeof v === "string" ? v : "");

/* ------------------------------------------------------------ General */

/** General: workspace path, theme. */
export function GeneralSection({ settings, save, online }: SectionProps) {
  const theme = useUi((u) => u.theme);
  const workspace = useServer((st) => st.workspace);
  const override = s(getPath(settings, "workspace"));
  return (
    <>
      <Row label="Theme" hint="Applies right away on this device and is saved to settings.json.">
        <Segmented<Theme>
          label="Theme"
          size="sm"
          value={theme}
          onChange={chooseTheme}
          options={[
            { value: "system", label: "System", icon: "monitor" },
            { value: "light", label: "Light", icon: "sun" },
            { value: "dark", label: "Dark", icon: "moon" },
          ]}
        />
      </Row>
      <Row label="Workspace" hint="Where projects live. The current folder is in use; a new path applies after a restart." htmlFor="st-workspace">
        <div className="st-stack">
          <div className="st-inline">
            <span className="mono st-value truncate selectable" title={workspace ?? undefined}>
              {workspace ?? "–"}
            </span>
            {workspace && <IconButton icon="folder" label="Show in Finder" size="sm" disabled={!online} onClick={() => void reveal(workspace).catch((err) => toastError(err, "Could not reveal the folder"))} />}
          </div>
          <CommitText
            id="st-workspace"
            mono
            value={override}
            placeholder="Default: ~/Kaer Studio"
            disabled={!online || !settings}
            validate={(v) => (v && !/^(\/|~|[A-Za-z]:[\\/])/.test(v) ? "Use an absolute path" : null)}
            onCommit={(v) => save("workspace", v || null, "workspace")}
          />
        </div>
      </Row>
    </>
  );
}

/* ------------------------------------------------------------ Assistant */

type Provider = "anthropic" | "openai" | "mock";

const PROVIDERS: ReadonlyArray<{ value: Provider; label: string; hint?: string }> = [
  { value: "anthropic", label: "Anthropic", hint: "Messages API" },
  { value: "openai", label: "OpenAI-compatible", hint: "Chat Completions" },
  { value: "mock", label: "Offline demo", hint: "No key" },
];

const EFFORTS = ["low", "medium", "high", "xhigh", "max"] as const;

const DEFAULT_MODEL: Record<Provider, string> = { anthropic: "claude-opus-5-5", openai: "", mock: "mock" };
const BASE_HINT: Record<Provider, string> = { anthropic: "Default: the official API", openai: "e.g. http://127.0.0.1:11434/v1", mock: "Not used" };

/** Secret name for a provider's API key. */
export function secretName(p: Provider): string | null {
  return p === "mock" ? null : `${p}_api_key`;
}

function ApiKeyField({ provider, isSet, onChanged, disabled }: { provider: Provider; isSet: boolean; onChanged: () => void; disabled: boolean }) {
  const name = secretName(provider);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => setValue(""), [provider]);
  if (!name) return <span className="st-muted">No key needed</span>;

  const store = async (v: string | null) => {
    setBusy(true);
    try {
      await setSecret(name, v);
      setValue("");
      toast(v ? "API key saved" : "API key removed", { tone: "ok", duration: 1800 });
      onChanged();
    } catch (err) {
      toastError(err, "Could not save the key");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="st-stack">
      <div className="st-inline">
        <TextInput
          size="sm"
          mono
          type="password"
          value={value}
          disabled={disabled}
          placeholder={isSet ? "•••••••• (set — type to replace)" : "Paste your API key"}
          aria-label={`${provider} API key`}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && value.trim()) void store(value.trim());
          }}
        />
        <Button size="sm" variant="secondary" loading={busy} disabled={disabled || !value.trim()} onClick={() => void store(value.trim())}>
          Save
        </Button>
      </div>
      <div className="st-inline st-note">
        <Dot tone={isSet ? "ok" : "idle"} size={6} />
        <span>{isSet ? "Key is set. It never leaves the engine." : "Not set. Stored only in the config folder, write-only."}</span>
        {isSet && (
          <button type="button" className="st-link" disabled={busy || disabled} onClick={() => void store(null)}>
            Remove
          </button>
        )}
      </div>
    </div>
  );
}

/** Assistant: provider, model, base URL, key, effort, fallbacks. */
export function AssistantSection({ settings, save, online, secrets, reloadSecrets }: SectionProps & { secrets: Record<string, boolean>; reloadSecrets: () => void }) {
  const raw = s(getPath(settings, "assistant.provider"));
  const provider: Provider = raw === "openai" || raw === "mock" ? raw : "anthropic";
  const effort = s(getPath(settings, "assistant.effort")) || "high";
  const fallbacks = getPath(settings, "assistant.fallbacks") !== false;
  const disabled = !online || !settings;
  const key = secretName(provider);
  const model = s(getPath(settings, "assistant.model"));
  // One patch: switching provider also clears a model name the new one can't
  // use. An empty model means "this provider's default" to the engine; null
  // would restore the settings default (a Claude model) for every provider.
  const switchProvider = (v: Provider) => void save("assistant", modelFits(v, model) ? { provider: v } : { provider: v, model: "" }, "provider");
  return (
    <>
      <Row label="Provider">
        <Select<Provider>
          size="sm"
          aria-label="Provider"
          value={provider}
          disabled={disabled}
          onChange={switchProvider}
          options={PROVIDERS.map((p) => ({ value: p.value, label: p.label, hint: p.hint }))}
        />
      </Row>
      <Row label="Model" htmlFor="st-model">
        <CommitText id="st-model" mono value={provider === "mock" ? "" : model} placeholder={DEFAULT_MODEL[provider] || "model name"} disabled={disabled || provider === "mock"} onCommit={(v) => save("assistant.model", v || DEFAULT_MODEL[provider], "model")} />
      </Row>
      <Row label="Base URL" hint={BASE_HINT[provider]} htmlFor="st-base">
        <CommitText
          id="st-base"
          mono
          type="url"
          value={s(getPath(settings, "assistant.base_url"))}
          placeholder={provider === "anthropic" ? "https://api.anthropic.com" : "http://127.0.0.1:8080/v1"}
          disabled={disabled || provider === "mock"}
          validate={(v) => (v && !/^https?:\/\/\S+$/i.test(v) ? "Use an http:// or https:// URL" : null)}
          onCommit={(v) => save("assistant.base_url", v || null, "base URL")}
        />
      </Row>
      <Row label="API key" hint="Write-only.">
        <ApiKeyField provider={provider} isSet={!!(key && secrets[key])} onChanged={reloadSecrets} disabled={disabled} />
      </Row>
      <Row label="Effort" hint="How hard the model thinks before acting. Higher is slower and costs more.">
        <Segmented
          label="Effort"
          size="sm"
          value={effort}
          onChange={(v) => void save("assistant.effort", v, "effort")}
          options={EFFORTS.map((e) => ({ value: e, label: e === "xhigh" ? "X-high" : e[0].toUpperCase() + e.slice(1), disabled }))}
        />
      </Row>
      <Row label="Fallback models" hint="If the model refuses or is overloaded, retry the turn on a fallback model.">
        <Toggle checked={fallbacks} disabled={disabled} onChange={(on) => void save("assistant.fallbacks", on, "fallbacks")} aria-label="Fallback models" />
      </Row>
    </>
  );
}

/* ------------------------------------------------------------ Server */

/** Server: status, port, MCP URL, token copy / regenerate. */
export function ServerSection({ settings, save, online }: SectionProps) {
  const ws = useConnectionState();
  const status = useServer((st) => st.status);
  const [info, setInfo] = useState<ConnectInfo | null>(null);
  const [infoError, setInfoError] = useState<string | null>(null);
  const [reveal, setReveal] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const port = getPath(settings, "server.port");
  const savedPort = typeof port === "number" ? port : info?.port ?? 4777;
  const [portDraft, setPortDraft] = useState(savedPort);
  useEffect(() => setPortDraft(savedPort), [savedPort]);

  const load = useCallback(async () => {
    try {
      setInfo(await connectInfo());
      setInfoError(null);
    } catch (err) {
      setInfoError(errorLine(err, "Could not read connection details"));
    }
  }, []);

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  const copy = async (text: string, what: string) => {
    const ok = await copyText(text);
    toast(ok ? `Copied the ${what}` : "Copy failed", { tone: ok ? "ok" : "danger", duration: 1800 });
  };

  const regenerate = async () => {
    setBusy(true);
    try {
      await regenerateToken();
      await load();
      setConfirm(false);
      toast("New token. Reconnect your agents with the new setup.", { tone: "ok" });
    } catch (err) {
      toastError(err, "Could not regenerate the token");
    } finally {
      setBusy(false);
    }
  };

  const base = getServer().base || location.origin;
  const masked = info ? `${"•".repeat(20)}${info.token.slice(-4)}` : "";

  return (
    <>
      <Row label="Status">
        <div className="st-inline">
          <Dot tone={STATUS_TONE[status]} size={7} />
          <span>{STATUS_LABEL[status]}</span>
          <Badge mono outline>
            events: {ws}
          </Badge>
          <span className="mono st-muted">{base.replace(/^https?:\/\//, "")}</span>
        </div>
      </Row>
      <Row label="Port" hint="127.0.0.1 only. A new port applies after a restart.">
        <NumberField
          aria-label="Port"
          size="sm"
          value={portDraft}
          min={1024}
          max={65535}
          step={1}
          precision={0}
          disabled={!online || !settings}
          onChange={setPortDraft}
          onCommit={(v) => {
            const n = Math.round(v);
            if (n !== savedPort && n >= 1024 && n <= 65535) void save("server.port", n, "port");
          }}
        />
      </Row>
      <Row label="MCP URL" hint="Streamable HTTP endpoint for agents.">
        <div className="st-inline">
          <span className="mono st-value truncate selectable">{info?.mcp_url ?? (infoError ? "–" : "…")}</span>
          {info && <IconButton icon="copy" label="Copy MCP URL" size="sm" onClick={() => void copy(info.mcp_url, "MCP URL")} />}
        </div>
      </Row>
      <Row label="Token" hint="Agents send it as a Bearer token. Regenerating disconnects every agent using the old one.">
        <div className="st-stack">
          <div className="st-inline">
            <span className="mono st-value truncate selectable">{info ? (reveal ? info.token : masked) : infoError ?? "…"}</span>
            {info && (
              <>
                <IconButton icon={reveal ? "eye-off" : "eye"} label={reveal ? "Hide token" : "Show token"} size="sm" active={reveal} onClick={() => setReveal((v) => !v)} />
                <IconButton icon="copy" label="Copy token" size="sm" onClick={() => void copy(info.token, "token")} />
              </>
            )}
          </div>
          <div>
            <Button size="sm" variant="secondary" icon="refresh" disabled={!online || !info} onClick={() => setConfirm(true)}>
              Regenerate token…
            </Button>
          </div>
        </div>
      </Row>
      <Sheet
        open={confirm}
        onClose={() => setConfirm(false)}
        size="sm"
        art={false}
        title="Regenerate the token?"
        description="Every agent and script using the current token stops working until you give it the new one. The app itself stays connected."
        footer={
          <>
            <Button variant="ghost" onClick={() => setConfirm(false)}>
              Cancel
            </Button>
            <Button variant="danger" loading={busy} onClick={() => void regenerate()} data-autofocus="">
              Regenerate
            </Button>
          </>
        }
      />
    </>
  );
}

/* ------------------------------------------------------------ Rendering */

const SIZES = [512, 768, 1024, 1536] as const;

/** Rendering: ffmpeg path + detect, default render size. */
export function RenderingSection({ settings, save, online }: SectionProps) {
  const ffmpeg = useServer((st) => st.ffmpeg);
  const [detecting, setDetecting] = useState(false);
  const size = getPath(settings, "rendering.default_size");
  const current = typeof size === "number" ? size : 768;
  const disabled = !online || !settings;

  const detect = async () => {
    setDetecting(true);
    try {
      await refreshState();
      const f = app.get().server.ffmpeg;
      toast(f.available ? `ffmpeg found${f.path ? ` at ${f.path}` : ""}` : "ffmpeg not found — install it or set its path", { tone: f.available ? "ok" : "warn" });
    } finally {
      setDetecting(false);
    }
  };

  return (
    <>
      <Row label="ffmpeg" hint="Needed for MP4 / WebM video and the film. GIF, APNG and frames work without it." htmlFor="st-ffmpeg">
        <div className="st-stack">
          <div className="st-inline">
            {ffmpeg.available ? (
              <Badge tone="ok">{ffmpeg.version ?? "found"}</Badge>
            ) : (
              <Badge tone="warn" outline>
                not found
              </Badge>
            )}
            {ffmpeg.path && <span className="mono st-value truncate selectable">{ffmpeg.path}</span>}
            <Button size="sm" variant="ghost" icon="refresh" loading={detecting} disabled={!online} onClick={() => void detect()}>
              Detect
            </Button>
          </div>
          <CommitText
            id="st-ffmpeg"
            mono
            value={s(getPath(settings, "rendering.ffmpeg_path"))}
            placeholder="Search PATH"
            disabled={disabled}
            onCommit={async (v) => {
              if (await save("rendering.ffmpeg_path", v || null, "ffmpeg path")) await detect();
            }}
          />
        </div>
      </Row>
      <Row label="Default render size" hint="Longest edge for render previews agents see. Small is fast and cheap.">
        <Segmented
          label="Default render size"
          size="sm"
          value={String(current)}
          onChange={(v) => void save("rendering.default_size", Number(v), "render size")}
          options={(SIZES.includes(current as (typeof SIZES)[number]) ? SIZES : [...SIZES, current].sort((a, b) => a - b)).map((n) => ({ value: String(n), label: String(n), disabled }))}
        />
      </Row>
    </>
  );
}
