/** Tests for the presence chips (run: see areas/Studio/inspect/selftest.ts). */
import type { Session } from "../lib/api";
import { eq, report, test } from "../areas/Studio/inspect/selftest";
import { presenceOf } from "./presence";

const s = (id: string, kind: string, state: Session["state"], name = id): Session => ({ id, name, kind, state, color: "#888888" });

test("assistant sessions merge into one chip in their liveliest state", () => {
  const out = presenceOf([s("a1", "assistant", "idle", "Assistant"), s("cc", "agent", "active", "Claude"), s("a2", "assistant", "active", "Assistant"), s("a3", "assistant", "joined", "Assistant")]);
  eq(out.map((x) => `${x.id}:${x.name}:${x.state}`), ["a2:Assistant:active", "cc:Claude:active"]);
});

test("one assistant thread is still just the Assistant; other agents are left alone", () => {
  const list = [s("cc", "agent", "joined"), s("a1", "assistant", "idle", "Assistant · Sky pass")];
  eq(presenceOf(list).map((x) => `${x.id}:${x.name}`), ["cc:cc", "a1:Assistant"]);
  const agents = [s("cc", "agent", "joined"), s("cx", "agent", "idle")];
  eq(presenceOf(agents), agents);
});

report("presence");
