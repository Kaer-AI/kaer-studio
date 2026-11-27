/**
 * A tiny assertion harness for the panels' pure logic (the app has no test
 * runner). Each `*.test.ts` registers cases with `test()` and ends with
 * `report()`. Run one with:
 *
 *   npx esbuild src/areas/Studio/inspect/anim.test.ts --bundle --platform=node --format=esm --log-level=error | node --input-type=module
 */

type Case = { name: string; fn: () => void | Promise<void> };
const cases: Case[] = [];

/** Register a test case (it may be async). */
export function test(name: string, fn: () => void | Promise<void>): void {
  cases.push({ name, fn });
}

/** Throw when `cond` is false. */
export function ok(cond: unknown, msg: string): void {
  if (!cond) throw new Error(msg);
}

/** Deep equality via JSON (inputs are plain data). */
export function eq(actual: unknown, expected: unknown, msg = "values differ"): void {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${msg}\n  expected ${e}\n  actual   ${a}`);
}

/** Numbers within `eps`. */
export function near(actual: number, expected: number, eps = 1e-6, msg = "numbers differ"): void {
  if (!(Math.abs(actual - expected) <= eps)) throw new Error(`${msg}: expected ${expected}, got ${actual}`);
}

/** Run every case in order (awaiting async ones), print one line each and a summary; exits non-zero on failure under node. */
export async function report(suite: string): Promise<void> {
  let failed = 0;
  for (const c of cases) {
    try {
      await c.fn();
      console.log(`ok   ${suite} › ${c.name}`);
    } catch (e) {
      failed += 1;
      console.log(`FAIL ${suite} › ${c.name}\n  ${e instanceof Error ? e.message : String(e)}`);
    }
  }
  console.log(`${suite}: ${cases.length - failed}/${cases.length} passed`);
  const proc = (globalThis as { process?: { exitCode?: number } }).process;
  if (failed && proc) proc.exitCode = 1;
}
