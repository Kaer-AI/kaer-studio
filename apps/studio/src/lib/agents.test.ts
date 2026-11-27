/** Tests for lib/agents.ts (run: npm test -- agents). */
import { eq, report, test } from "../areas/Studio/inspect/selftest";
import { sessionLine } from "./agents";

const now = Date.UTC(2026, 10, 27, 12, 0, 0);

test("sessionLine: working sessions show what they do", () => {
  eq(sessionLine({ state: "active", activity: "rendering shot-03" }, now), "rendering shot-03");
  eq(sessionLine({ state: "joined" }, now), "Connected");
});

test("sessionLine: idle sessions say what they did last and when", () => {
  eq(sessionLine({ state: "idle", activity: "rendering shot-03", last_seen_ms: now - 5 * 60_000 }, now), "Last: rendering shot-03 · 5m ago");
  eq(sessionLine({ state: "idle", activity: "reading" }, now), "Last: reading");
  eq(sessionLine({ state: "idle", last_seen_ms: now - 2 * 3600_000 }, now), "Idle · seen 2h ago");
  eq(sessionLine({ state: "idle" }, now), "Idle");
});

report("agents");
