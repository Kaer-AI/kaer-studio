/**
 * Attention signals for the Rail: failed jobs the person has not looked at
 * (cleared when they open Renders) and the theme preference shared with
 * settings.json.
 */
import { useEffect } from "react";
import { patchSettings } from "../lib/api";
import { app, createStore, setTheme, useServer, useStore, type Theme } from "../lib/store";

const seenFailed = createStore<ReadonlySet<string>>(new Set());

/** Mark every currently failed job as seen (called while Renders is open). */
export function markFailedJobsSeen(): void {
  const failed = app.get().server.jobs.filter((j) => j.status === "failed").map((j) => j.id);
  seenFailed.update((s) => (failed.every((id) => s.has(id)) ? s : new Set([...s, ...failed])));
}

/** React: failed jobs not yet seen. */
export function useUnseenFailedJobs(): number {
  const seen = useStore(seenFailed, (s) => s);
  return useServer((s) => s.jobs.filter((j) => j.status === "failed" && !seen.has(j.id)).length);
}

/** Choose a theme: applies live and saves it to settings.json (best effort). */
export function chooseTheme(theme: Theme): void {
  setTheme(theme);
  if (app.get().server.status !== "online") return;
  patchSettings({ theme }).catch(() => undefined);
}

/** Cycle system → light → dark. */
export function toggleTheme(): void {
  const t = app.get().ui.theme;
  chooseTheme(t === "system" ? "light" : t === "light" ? "dark" : "system");
}

/** React (App): adopt the theme from settings.json when it changes on the server. */
export function useServerTheme(): void {
  const theme = useServer((s) => s.settings.theme);
  useEffect(() => {
    if ((theme === "system" || theme === "light" || theme === "dark") && theme !== app.get().ui.theme) setTheme(theme);
  }, [theme]);
}
