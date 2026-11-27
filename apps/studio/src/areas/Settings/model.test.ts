/** Tests for Settings/model.ts. Run with `npm test -- Settings`. */
import { mergeSettings, modelFits, patchAt } from "./model";

const cases: { name: string; fn: () => void }[] = [];
const test = (name: string, fn: () => void) => cases.push({ name, fn });
function ok(cond: unknown, msg: string): void {
  if (!cond) throw new Error(msg);
}

test("an empty model fits every provider", () => {
  ok(modelFits("anthropic", "") && modelFits("openai", "") && modelFits("mock", ""), "empty should fit");
});

test("Claude names fit only Anthropic", () => {
  ok(modelFits("anthropic", "claude-opus-5-5"), "anthropic");
  ok(!modelFits("openai", "claude-opus-5-5"), "openai");
  ok(!modelFits("mock", "claude-opus-5-5"), "mock");
});

test("other names fit only OpenAI-compatible", () => {
  ok(modelFits("openai", "llama3.1:8b"), "openai");
  ok(!modelFits("anthropic", "llama3.1:8b"), "anthropic");
  ok(!modelFits("openai", "mock"), "mock name on openai");
  ok(modelFits("mock", "mock"), "mock");
});

test("a provider switch patch clears the model and keeps the rest", () => {
  const before = { assistant: { provider: "anthropic", model: "claude-opus-5-5", effort: "high" } };
  const after = mergeSettings(before, patchAt("assistant", { provider: "mock", model: "" }));
  const a = after.assistant as Record<string, unknown>;
  ok(a.provider === "mock", `provider ${String(a.provider)}`);
  ok(a.model === "", `model ${String(a.model)}`);
  ok(a.effort === "high", "effort kept");
});

let failed = 0;
for (const c of cases) {
  try {
    c.fn();
    console.log(`ok   settings › ${c.name}`);
  } catch (e) {
    failed += 1;
    console.log(`FAIL settings › ${c.name}\n  ${e instanceof Error ? e.message : String(e)}`);
  }
}
console.log(`settings: ${cases.length - failed}/${cases.length} passed`);
const proc = (globalThis as { process?: { exitCode?: number } }).process;
if (failed && proc) proc.exitCode = 1;
