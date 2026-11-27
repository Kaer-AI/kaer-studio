/** Theme application: `<html data-theme>` + the resolved light/dark value. */
import { useSyncExternalStore } from "react";
import type { Theme } from "./store";

/** Apply a theme preference to the document root. */
export function applyTheme(theme: Theme): void {
  const root = document.documentElement;
  root.dataset.theme = theme;
  const dark = theme === "dark" || (theme === "system" && prefersDark());
  root.style.colorScheme = dark ? "dark" : "light";
}

function prefersDark(): boolean {
  try {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return false;
  }
}

function subscribe(fn: () => void): () => void {
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  const obs = new MutationObserver(fn);
  obs.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  mq.addEventListener("change", fn);
  return () => {
    mq.removeEventListener("change", fn);
    obs.disconnect();
  };
}

function resolved(): "light" | "dark" {
  const t = document.documentElement.dataset.theme;
  if (t === "light" || t === "dark") return t;
  return prefersDark() ? "dark" : "light";
}

/** React: the theme actually showing ("light" | "dark"). */
export function useResolvedTheme(): "light" | "dark" {
  return useSyncExternalStore(subscribe, resolved, () => "light");
}
