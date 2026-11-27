/**
 * Small helpers shared by the shell and the person-facing areas: one-line
 * error text, the first line of a tool result, tolerant record readers.
 */
import { ToolError } from "../lib/api";
import { toast } from "../lib/store";

/** One line for a failure: `message — hint` (tool errors), else a fallback. */
export function errorLine(err: unknown, fallback = "Something went wrong"): string {
  if (err instanceof ToolError) return err.hint ? `${err.message} — ${err.hint}` : err.message;
  if (err instanceof Error && err.message) return err.message;
  return fallback;
}

/** Toast a failure as one danger line. Aborted requests stay silent. */
export function toastError(err: unknown, fallback?: string): void {
  if (err instanceof ToolError && err.code === "aborted") return;
  toast(errorLine(err, fallback), { tone: "danger" });
}

/**
 * The first non-empty line of a tool's text, for a toast: what happened,
 * without the leading `rev N · ` agents read, starting with a capital
 * ("rev 22 · undid #21 …" → "Undid #21 …").
 */
export function firstLine(text: string | null | undefined, fallback = "Done"): string {
  const line = (text ?? "").split("\n").find((l) => l.trim().length > 0);
  const said = line ? line.trim().replace(/^rev \d+ ·\s*/, "") : "";
  return said ? said[0].toUpperCase() + said.slice(1) : fallback;
}

/** Narrow to a plain object. */
export function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** Non-empty string or undefined. */
export function str(v: unknown): string | undefined {
  return typeof v === "string" && v.length > 0 ? v : undefined;
}

/** Finite number or undefined. */
export function num(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

/** The array at the first matching key of `data` (or `data` itself when it is an array). */
export function listOf(data: unknown, ...keys: string[]): unknown[] {
  if (Array.isArray(data)) return data;
  if (!isRecord(data)) return [];
  for (const k of keys) {
    const v = data[k];
    if (Array.isArray(v)) return v;
  }
  return [];
}

/** `data[key]` when it is an object, else `data` itself when it is an object. */
export function objectOf(data: unknown, ...keys: string[]): Record<string, unknown> | null {
  if (!isRecord(data)) return null;
  for (const k of keys) {
    const v = data[k];
    if (isRecord(v)) return v;
  }
  return data;
}
