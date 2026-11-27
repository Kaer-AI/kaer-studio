/**
 * A window can outlive the UI build it loaded: the studio server is updated
 * or restarted with a new build while the window stays open. Areas load
 * lazily, so the next area opened asks for a chunk the server no longer has.
 * `newerBuild()` tells that case apart from a missing server or a real bug by
 * comparing the entry script the server serves now with the one this page
 * runs; `reloadOnce()` then loads the new build, at most once per 30 s so a
 * chunk that is really missing cannot loop.
 */

const KEY = "kaer.reloadedForBuild";
const MIN_GAP_MS = 30_000;

/** The entry script of an HTML page: the `src` of its first `<script type="module">`. */
export function entryFromHtml(html: string): string | null {
  for (const m of html.matchAll(/<script\b([^>]*)>/gi)) {
    const attrs = m[1];
    if (!/\btype\s*=\s*["']?module\b/i.test(attrs)) continue;
    const src = /\bsrc\s*=\s*["']([^"']+)["']/i.exec(attrs);
    if (src) return src[1];
  }
  return null;
}

/** A failed dynamic import (Chromium, WebKit and Firefox word it differently). */
export function isLoadError(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return /dynamically imported module|importing a module script failed|error loading dynamically imported module|unable to preload css|failed to fetch/i.test(message);
}

/** Whether the server now serves a different build than this page runs (false when unreachable or unknown). */
export async function newerBuild(): Promise<boolean> {
  const mine = document.querySelector('script[type="module"][src]')?.getAttribute("src") ?? null;
  if (!mine) return false;
  try {
    const res = await fetch(`${location.pathname}?build=${Date.now()}`, { cache: "no-store", credentials: "same-origin" });
    if (!res.ok) return false;
    const theirs = entryFromHtml(await res.text());
    return theirs !== null && theirs !== mine;
  } catch {
    return false;
  }
}

/** Reload the page unless it already reloaded for a new build in the last 30 s. True when a reload started. */
export function reloadOnce(now = Date.now()): boolean {
  let last = 0;
  try {
    last = Number(sessionStorage.getItem(KEY)) || 0;
  } catch {
    // storage blocked: still reload, the gap check just cannot apply
  }
  if (now - last < MIN_GAP_MS) return false;
  try {
    sessionStorage.setItem(KEY, String(now));
  } catch {
    // see above
  }
  location.reload();
  return true;
}

/**
 * Wrap a lazy import: when it fails because the server now serves a newer
 * build, reload into it (the promise then never settles, so nothing flashes);
 * otherwise rethrow for the error boundary.
 */
export function loadFresh<T>(load: () => Promise<T>): () => Promise<T> {
  return () =>
    load().catch(async (err: unknown) => {
      if (isLoadError(err) && (await newerBuild()) && reloadOnce()) return new Promise<T>(() => {});
      throw err;
    });
}
