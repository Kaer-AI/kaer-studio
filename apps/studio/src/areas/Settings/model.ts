/**
 * Settings data: GET/POST /api/settings with optimistic patches, and the
 * secrets "set" map. settings.json shape (kaer-store Settings):
 * `{theme, workspace?, server: {port}, assistant: {provider, model, base_url?,
 * effort, fallbacks}, rendering: {ffmpeg_path?, default_size}, recent_projects}`.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { getSecrets, getSettings, patchSettings } from "../../lib/api";
import { useEvent } from "../../lib/events";
import { toast, useServer } from "../../lib/store";
import { errorLine, isRecord, toastError } from "../../shell/feedback";

/** Loose settings object. */
export type SettingsObj = Record<string, unknown>;

/** Deep-merge `patch` into `base` (null removes a key), like the server does. */
export function mergeSettings(base: SettingsObj, patch: SettingsObj): SettingsObj {
  const out: SettingsObj = { ...base };
  for (const [k, v] of Object.entries(patch)) {
    if (v === null) delete out[k];
    else if (isRecord(v) && isRecord(out[k])) out[k] = mergeSettings(out[k] as SettingsObj, v);
    else out[k] = v;
  }
  return out;
}

/** Read a dotted path: `get(s, "assistant.model")`. */
export function getPath(s: SettingsObj | null, path: string): unknown {
  let cur: unknown = s;
  for (const k of path.split(".")) {
    if (!isRecord(cur)) return undefined;
    cur = cur[k];
  }
  return cur;
}

/** Whether a saved model name works with an assistant provider (Claude names only with Anthropic). */
export function modelFits(provider: "anthropic" | "openai" | "mock", model: string): boolean {
  if (!model) return true;
  if (provider === "mock") return model === "mock";
  const claude = /^claude-/i.test(model);
  return provider === "anthropic" ? claude : !claude && model !== "mock";
}

/** Build a nested patch from a dotted path. */
export function patchAt(path: string, value: unknown): SettingsObj {
  const keys = path.split(".");
  let out: unknown = value;
  for (let i = keys.length - 1; i >= 0; i -= 1) out = { [keys[i]]: out };
  return out as SettingsObj;
}

/** Settings state + an optimistic `save(path, value, label)`. */
export function useSettings() {
  const online = useServer((s) => s.status === "online");
  const [settings, setSettings] = useState<SettingsObj | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const latest = useRef<SettingsObj | null>(null);
  latest.current = settings;

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const s = await getSettings<unknown>();
      setSettings(isRecord(s) ? s : {});
      setError(null);
    } catch (err) {
      setError(errorLine(err, "Could not read settings"));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  useEvent("settings.changed", () => void load());

  const save = useCallback(async (path: string, value: unknown, label: string): Promise<boolean> => {
    const before = latest.current ?? {};
    const patch = patchAt(path, value);
    setSettings(mergeSettings(before, patch));
    try {
      const next = await patchSettings<unknown>(patch);
      if (isRecord(next)) setSettings(next);
      toast(`Saved · ${label}`, { tone: "ok", duration: 1600 });
      return true;
    } catch (err) {
      setSettings(before);
      toastError(err, `Could not save ${label}`);
      return false;
    }
  }, []);

  return { settings, error, loading, online, load, save };
}

/** Which secrets are set (`GET /api/secrets`). */
export function useSecrets() {
  const online = useServer((s) => s.status === "online");
  const [secrets, setSecrets] = useState<Record<string, boolean>>({});
  const load = useCallback(async () => {
    try {
      setSecrets(await getSecrets());
    } catch {
      /* shown as "not set" */
    }
  }, []);
  useEffect(() => {
    if (online) void load();
  }, [online, load]);
  return { secrets, reload: load };
}
