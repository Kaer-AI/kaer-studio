/** Platform facts the UI adapts to (shortcut glyphs, traffic lights, Tauri). */

const nav: Navigator | undefined = typeof navigator === "undefined" ? undefined : navigator;

/** True on macOS (and iPadOS with a keyboard): shortcuts use the Command key. */
export const isMac: boolean = !!nav && /Mac|iPhone|iPad|iPod/i.test(nav.platform || nav.userAgent);

/** True when running inside the Tauri desktop shell. */
export const isTauri: boolean = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/**
 * True when the window draws its own title bar on macOS (Tauri overlay style):
 * the top bar must leave room (~78 px) for the traffic lights. Can be forced in
 * a browser with `?titlebar=overlay` for design review.
 */
export const hasOverlayTitlebar: boolean =
  (isMac && isTauri) ||
  (typeof location !== "undefined" && new URLSearchParams(location.search).get("titlebar") === "overlay");

/**
 * Open a URL in the person's browser, never inside the app window.
 * Only http(s) and mailto links are allowed.
 */
export function openExternal(url: string): void {
  if (!/^(https?:|mailto:)/i.test(url)) return;
  try {
    window.open(url, "_blank", "noopener,noreferrer");
  } catch {
    /* ignore: popup blocked */
  }
}

/** Copy text to the clipboard; resolves false when the platform refuses. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    try {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.setAttribute("readonly", "");
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand("copy");
      ta.remove();
      return ok;
    } catch {
      return false;
    }
  }
}
