import type { Session } from "../lib/api";

const LIVELY: Record<string, number> = { active: 3, joined: 2, idle: 1 };

/**
 * Agent sessions as presence chips. The in-app assistant opens one engine
 * session per thread (named "Assistant · <thread>"); they show as a single
 * "Assistant" chip in its liveliest state, so the bar lists agents rather
 * than threads (Agents ▸ Sessions keeps the thread names).
 */
export function presenceOf(sessions: Session[]): Session[] {
  const assistants = sessions.filter((s) => s.kind === "assistant");
  if (assistants.length === 0) return sessions;
  const lead = assistants.reduce((a, b) => ((LIVELY[b.state] ?? 0) > (LIVELY[a.state] ?? 0) ? b : a));
  const merged: Session = { ...lead, name: "Assistant" };
  const first = sessions.indexOf(assistants[0]);
  const out = sessions.filter((s) => s.kind !== "assistant");
  out.splice(Math.min(first, out.length), 0, merged);
  return out;
}
