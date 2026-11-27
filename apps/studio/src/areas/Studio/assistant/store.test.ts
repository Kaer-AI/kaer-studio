/** Tests for the assistant transcript model (run: see inspect/selftest.ts). */
import type { AssistantEvent } from "../../../lib/events";
import { eq, ok, report, test } from "../inspect/selftest";
import { applyEvent, foreignRun, imageUrl, keepKeys, itemsFromMessages, loadedView, PendingEvents, type Item, type ThreadView } from "./store";

const view = (): ThreadView => ({ items: [], running: true, loaded: true, loading: false, error: null, turnStart: 0, usage: null });
const ev = (event: AssistantEvent["event"], data: Record<string, unknown> = {}): AssistantEvent => ({ type: "assistant", thread: "t1", event, ...data });
const run = (events: AssistantEvent[], from = view()) => events.reduce(applyEvent, from);
const shape = (items: Item[]) =>
  items.map((it) => {
    switch (it.kind) {
      case "tool":
        return `tool:${it.name}:${it.status}`;
      case "approval":
        return `approval:${it.id}`;
      default:
        return `${it.kind}:${it.text}`;
    }
  });

test("text and thinking deltas merge into the last item", () => {
  const v = run([ev("thinking", { text: "Hm" }), ev("thinking", { text: "m." }), ev("text", { text: "Hel" }), ev("text", { text: "lo" })]);
  eq(shape(v.items), ["thinking:Hmm.", "text:Hello"]);
  ok(v.running, "still running");
});

test("tool calls run, finish with the engine's status and carry thumbnails", () => {
  const v = run([
    ev("tool_call", { call: "c1", name: "edit", input: { ops: [] } }),
    ev("tool_call", { call: "c1", name: "edit", input: { ops: [] } }),
    ev("tool_result", { call: "c1", name: "edit", is_error: false, status: "done", text: "rev 4", images: [{ mime: "image/png", data: "AAAA" }] }),
    ev("tool_call", { call: "c2", name: "render" }),
    ev("tool_result", { call: "c2", name: "render", is_error: true, status: "denied", text: "The person declined" }),
  ]);
  eq(shape(v.items), ["tool:edit:done", "tool:render:denied"]);
  const t = v.items[0];
  ok(t.kind === "tool" && t.preview === "rev 4" && t.images[0] === "data:image/png;base64,AAAA", "preview and image");
  eq(v.turnStart, 2, "the next provider turn starts after the result");
});

test("superseded drops only the current provider turn", () => {
  const v = run([ev("text", { text: "first" }), ev("tool_call", { call: "c1", name: "scene" }), ev("tool_result", { call: "c1", status: "done" }), ev("text", { text: "draft" }), ev("superseded")]);
  eq(shape(v.items), ["text:first", "tool:scene:done"]);
});

test("approval cards wait, then done settles unfinished calls", () => {
  let v = run([ev("tool_call", { call: "c9", name: "ext", input: { action: "call", server: "img", tool: "gen" } }), ev("approval", { call: "c9", name: "ext", summary: "external tool" })]);
  eq(shape(v.items), ["tool:ext:waiting", "approval:c9"]);
  const card = v.items[1];
  ok(card.kind === "approval" && card.reason === "external tool" && card.decided === null, "card fields");
  v = applyEvent(v, ev("approval", { call: "c9", name: "ext" }));
  eq(v.items.length, 2, "duplicate approval ignored");
  v = applyEvent(v, ev("done", { stop_reason: "cancelled", cancelled: true, message: null }));
  eq(shape(v.items), ["tool:ext:cancelled", "approval:c9", "notice:Stopped."]);
  ok(!v.running, "not running after done");
});

test("errors are not repeated by done", () => {
  const v = run([ev("error", { message: "rate limited" }), ev("done", { stop_reason: "error", message: "rate limited" })]);
  eq(shape(v.items), ["error:rate limited"]);
  eq(shape(run([ev("done", { stop_reason: "max_steps" })]).items), ["notice:Stopped after the step limit. Send a message to continue."]);
  eq(shape(run([ev("done", { stop_reason: "end_turn", message: null })]).items), []);
});

test("usage sums cached input", () => {
  const v = run([ev("usage", { turn: {}, total: { input_tokens: 10, cache_read_tokens: 5, cache_write_tokens: 1, output_tokens: 7 } })]);
  eq(v.usage, { input: 16, output: 7 });
});

test("a thread opened mid-run runs, keeps its history and the stored usage", () => {
  const loading: ThreadView = { ...view(), running: false, loaded: false, loading: true };
  const stored = itemsFromMessages([{ role: "user", text: "dusk sky" }]);
  const body = { running: true, usage: { input_tokens: 3, cache_read_tokens: 2, cache_write_tokens: 0, output_tokens: 4 }, messages: [] };
  const quiet = loadedView(loading, body, stored);
  ok(quiet.running && quiet.loaded && !quiet.loading, "running before any delta");
  eq(quiet.usage, { input: 5, output: 4 });
  eq(quiet.turnStart, 1);
  const streamed = loadedView(run([ev("text", { text: "On it" }), ev("tool_call", { call: "c1", name: "edit" }), ev("tool_result", { call: "c1", status: "done" })], loading), body, stored);
  eq(shape(streamed.items), ["user:dusk sky", "text:On it", "tool:edit:done"], "deltas that streamed while loading follow the stored messages");
  eq(streamed.turnStart, 3);
  ok(!loadedView(loading, { running: false }, stored).running, "idle thread");
  eq(loadedView(loading, {}, stored).usage, null);
});

test("a run that ends during the load settles on the stored transcript", () => {
  const loading: ThreadView = { ...view(), running: false, loaded: false, loading: true };
  const before = itemsFromMessages([{ role: "user", text: "dusk sky" }]);
  const saved = itemsFromMessages([{ role: "user", text: "dusk sky" }, { role: "assistant", parts: [{ type: "text", text: "Done" }], stop_reason: "end_turn" }]);
  const finished = run([ev("text", { text: "Done" }), ev("done", { stop_reason: "end_turn" })], loading);
  const idle = loadedView(finished, { running: false }, saved, true);
  eq(shape(idle.items), ["user:dusk sky", "text:Done"], "an answer read after the save already holds the deltas");
  ok(!idle.running, "idle after done");
  eq(idle.turnStart, 2);
  ok(!loadedView(finished, { running: true }, before, true).running, "a done during the load outranks an older running answer");
  ok(loadedView(run([ev("text", { text: "Do" })], loading), { running: false }, before).running, "deltas still streaming keep it running");
  const failed: ThreadView = { ...loading, items: [{ kind: "user", key: 1, text: "again", images: [], context: [] }, { kind: "error", key: 2, text: "offline" }] };
  eq(shape(loadedView(failed, { running: false }, before).items), ["user:dusk sky", "user:again", "error:offline"], "a message sent during the load is kept");
});

test("imageUrl accepts both image shapes", () => {
  eq(imageUrl({ mime: "image/jpeg", data: "QQ" }), "data:image/jpeg;base64,QQ");
  eq(imageUrl({ media_type: "image/webp", data_b64: "QQ" }), "data:image/webp;base64,QQ");
  eq(imageUrl({ mime: "image/png" }), null);
  eq(imageUrl("x"), null);
});

test("itemsFromMessages reads the engine's display messages", () => {
  const items = itemsFromMessages(
    [
      { role: "user", text: "make it pop", images: [{ mime: "image/png", data: "AA" }], context: { project: "p", scene: "s", selection: ["sun"] }, ts: 1 },
      {
        role: "assistant",
        parts: [
          { type: "thinking", text: "plan" },
          { type: "text", text: "On it." },
          { type: "tool", call: "c1", name: "edit", summary: "edit · 1 op", input: { ops: [{}] }, status: "done", text: "ok", images: [] },
          { type: "tool", call: "c2", name: "ext", summary: "ext call", input: {}, status: "approval", text: "" },
          { type: "error", text: "boom" },
        ],
        stop_reason: "error",
        message: "boom",
      },
      { role: "assistant", parts: [], stop_reason: "cancelled", message: null },
    ],
    (id) => (id === "sun" ? "Sun" : id),
  );
  eq(shape(items), ["user:make it pop", "thinking:plan", "text:On it.", "tool:edit:done", "tool:ext:waiting", "error:boom", "notice:Stopped."]);
  const u = items[0];
  ok(u.kind === "user" && u.context[0] === "Selected: Sun" && u.images[0] === "data:image/png;base64,AA", "user context and image");
});

test("itemsFromMessages tolerates provider-style messages", () => {
  const items = itemsFromMessages([
    { role: "user", content: [{ type: "text", text: "<context>scene s</context>" }, { type: "text", text: "hi" }] },
    { role: "assistant", content: [{ type: "tool_use", id: "u1", name: "scene", input: {} }] },
    { role: "user", content: [{ type: "tool_result", tool_use_id: "u1", content: "done", is_error: false }] },
    { role: "assistant", content: "plain" },
    null,
  ]);
  eq(shape(items), ["user:hi", "tool:scene:done", "text:plain"]);
  const u = items[0];
  ok(u.kind === "user" && u.context[0] === "scene s", "context block stripped");
  const t = items[1];
  ok(t.kind === "tool" && t.preview === "done", "string tool_result content");
});

test("pending events replay only the adopted thread, in order", () => {
  const p = new PendingEvents(3);
  const on = (thread: string, text: string): AssistantEvent => ({ type: "assistant", thread, event: "text", text });
  p.push(on("other", "x"));
  eq(p.only(), "other");
  p.push(on("mine", "Hel"));
  p.push(on("mine", "lo"));
  p.push(on("mine", "!"));
  eq(p.only(), null, "two threads held");
  const held = p.take("mine");
  eq(held.map((e) => e.text), ["Hel", "lo"], "capped at 3 events");
  eq(shape(run(held).items), ["text:Hello"]);
  eq(p.take("other"), [], "take clears everything");
});

test("a run another window started on an idle thread is reloaded when it ends", () => {
  const idle = { ...view(), running: false };
  ok(foreignRun(idle, ev("text", { text: "Hi" })), "a delta on an idle thread");
  ok(foreignRun(idle, ev("tool_call", { call: "c1", name: "edit" })), "a tool call on an idle thread");
  ok(!foreignRun(view(), ev("text", { text: "Hi" })), "this window's own run is running already");
  ok(!foreignRun(idle, ev("done")), "done itself does not start a run");
  ok(!foreignRun({ ...idle, loaded: false }, ev("text", { text: "Hi" })), "a thread still loading merges on load");
  ok(!foreignRun(undefined, ev("text", { text: "Hi" })), "a thread not shown");
});

test("a reload keeps the keys of unchanged rows", () => {
  const live = run([ev("thinking", { text: "Plan." }), ev("tool_call", { call: "c1", name: "read" }), ev("text", { text: "Done" })]);
  const stored = run([ev("thinking", { text: "Plan." }), ev("tool_call", { call: "c1", name: "read" }), ev("text", { text: "Done, and more" })]);
  const kept = keepKeys(live.items, stored.items);
  eq(kept.map((it) => it.key === live.items[kept.indexOf(it)].key), [true, true, false], "thinking and tool keep their keys; changed text gets a new one");
  eq(shape(kept), shape(stored.items), "content is the stored one");
});

report("assistant");
