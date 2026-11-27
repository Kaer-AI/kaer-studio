/**
 * Safe per-device storage. localStorage can be missing or throw (private
 * windows, blocked site data, quota); every access is wrapped so the UI never
 * crashes because of it.
 */

/** Read and JSON-parse a key; returns `fallback` when missing or unreadable. */
export function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw == null) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

/** JSON-stringify and write a key; failures are ignored. */
export function writeJson(key: string, value: unknown): void {
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* storage unavailable: keep running with in-memory state */
  }
}

/** Remove a key; failures are ignored. */
export function removeKey(key: string): void {
  try {
    window.localStorage.removeItem(key);
  } catch {
    /* ignore */
  }
}

/** Session-scoped string read (used for the server base handed in by URL). */
export function readSession(key: string): string | null {
  try {
    return window.sessionStorage.getItem(key);
  } catch {
    return null;
  }
}

/** Session-scoped string write; failures are ignored. */
export function writeSession(key: string, value: string): void {
  try {
    window.sessionStorage.setItem(key, value);
  } catch {
    /* ignore */
  }
}

/** Remove a session-scoped key; failures are ignored. */
export function removeSession(key: string): void {
  try {
    window.sessionStorage.removeItem(key);
  } catch {
    /* ignore */
  }
}
