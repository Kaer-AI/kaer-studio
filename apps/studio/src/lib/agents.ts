/**
 * Agent colours (docs/DESIGN.md): teal, amber, violet, blue, rose, lime,
 * assigned in order of arrival and cycling after six. The person is ink.
 */
import { relativeTime } from "./format";

/** The six agent colours, in assignment order. */
export const AGENT_COLORS = ["#0b9d89", "#d97706", "#7c3aed", "#2563eb", "#e11d48", "#65a30d"] as const;

/** Colour used for the person (resolves per theme). */
export const PERSON_COLOR = "var(--text)";

const assigned = new Map<string, string>();

/**
 * Colour for an agent/session id. The first call for an id assigns the next
 * colour in arrival order; later calls return the same colour.
 */
export function agentColor(id: string): string {
  let c = assigned.get(id);
  if (!c) {
    c = AGENT_COLORS[assigned.size % AGENT_COLORS.length];
    assigned.set(id, c);
  }
  return c;
}

/**
 * Colour for a session: the server's colour when it sent a valid hex, else the
 * arrival-order colour.
 */
export function sessionColor(id: string, serverColor?: string | null): string {
  if (serverColor && /^#[0-9a-f]{3,8}$/i.test(serverColor)) {
    if (!assigned.has(id)) assigned.set(id, serverColor);
    return serverColor;
  }
  return agentColor(id);
}

/** Forget assignments (tests, workspace switch). */
export function resetAgentColors(): void {
  assigned.clear();
}

/** One or two letters for an avatar: "Claude Code" → "CC". */
export function initials(name: string): string {
  const words = name.trim().split(/[\s_-]+/).filter(Boolean);
  if (words.length === 0) return "?";
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return (words[0][0] + words[1][0]).toUpperCase();
}

/** What a session is doing, or for an idle one what it did last and when. */
export function sessionLine(s: { state: string; activity?: string; last_seen_ms?: number }, now: number): string {
  if (s.state !== "idle") return s.activity || "Connected";
  const when = s.last_seen_ms ? relativeTime(s.last_seen_ms, now) : "";
  if (!s.activity) return when ? `Idle · seen ${when}` : "Idle";
  return when ? `Last: ${s.activity} · ${when}` : `Last: ${s.activity}`;
}
