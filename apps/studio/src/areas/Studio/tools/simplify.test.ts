/**
 * Tests for tools/simplify.ts (the app has no test runner). Run with:
 *
 *   npx esbuild src/areas/Studio/tools/simplify.test.ts --bundle --platform=node --format=esm --log-level=error | node --input-type=module
 */
import { roundPoint, simplify, wirePoint, type StrokePoint } from "./simplify";

const cases: { name: string; fn: () => void }[] = [];
const test = (name: string, fn: () => void) => cases.push({ name, fn });
function ok(cond: unknown, msg: string): void {
  if (!cond) throw new Error(msg);
}

test("a straight run collapses to its end points", () => {
  const line: StrokePoint[] = Array.from({ length: 100 }, (_, i) => [i, i * 0.5, 0.5]);
  const out = simplify(line, 0.5, 10);
  ok(out.length === 2, `kept ${out.length}`);
  ok(out[0] === line[0] && out[1] === line[99], "end points kept");
});

test("a pressure change that alters width survives", () => {
  const pts: StrokePoint[] = Array.from({ length: 100 }, (_, i) => [i, 0, i < 50 ? 0.2 : 0.9]);
  ok(simplify(pts, 0.5, 10).length > 2, "pressure step dropped");
});

test("pressure weight 0 ignores pressure", () => {
  const pts: StrokePoint[] = Array.from({ length: 100 }, (_, i) => [i, 0, i < 50 ? 0.2 : 0.9]);
  ok(simplify(pts, 0.5, 0).length === 2, "pressure should be ignored");
});

test("a corner is kept", () => {
  const pts: StrokePoint[] = [];
  for (let i = 0; i <= 50; i += 1) pts.push([i, 0, 0.5]);
  for (let i = 1; i <= 50; i += 1) pts.push([50, i, 0.5]);
  const out = simplify(pts, 0.5, 10);
  ok(out.length === 3 && out[1][0] === 50 && out[1][1] === 0, JSON.stringify(out));
});

test("small wobble within tolerance is removed, larger kept", () => {
  const wobble: StrokePoint[] = Array.from({ length: 41 }, (_, i) => [i, i % 2 ? 0.2 : 0, 0.5]);
  ok(simplify(wobble, 0.5, 10).length === 2, "wobble kept");
  const zig: StrokePoint[] = Array.from({ length: 41 }, (_, i) => [i, i % 2 ? 3 : 0, 0.5]);
  ok(simplify(zig, 0.5, 10).length === 41, "zigzag lost points");
});

test("short inputs are copied, not shared", () => {
  const one: StrokePoint[] = [[1, 2, 0.5]];
  const out = simplify(one, 1, 1);
  ok(out.length === 1 && out !== one, "copy expected");
  ok(simplify([], 1, 1).length === 0, "empty");
});

test("long strokes do not overflow (iterative)", () => {
  const pts: StrokePoint[] = Array.from({ length: 50_000 }, (_, i) => [i, Math.sin(i / 3) * 10, 0.5]);
  ok(simplify(pts, 0.5, 10).length > 2, "simplified");
});

test("roundPoint: 2 decimals for px, 3 for pressure", () => {
  const p = roundPoint([1.23456, -9.8765, 0.123456]);
  ok(p[0] === 1.23 && p[1] === -9.88 && p[2] === 0.123, JSON.stringify(p));
});

test("wirePoint: no pressure (a mouse) goes as [x, y]; pen pressure stays", () => {
  const mouse = wirePoint([10.004, 20.006, -1]);
  ok(JSON.stringify(mouse) === "[10,20.01]", JSON.stringify(mouse));
  const pen = wirePoint([10, 20, 0.4567]);
  ok(JSON.stringify(pen) === "[10,20,0.457]", JSON.stringify(pen));
});

test("simplify keeps a mouse stroke's missing pressure", () => {
  const line: StrokePoint[] = Array.from({ length: 50 }, (_, i) => [i, i % 2 ? 4 : 0, -1]);
  const out = simplify(line, 0.4, 24).map(wirePoint);
  ok(out.length > 2 && out.every((q) => q.length === 2), JSON.stringify(out.slice(0, 3)));
});

let failed = 0;
for (const c of cases) {
  try {
    c.fn();
    console.log(`ok   simplify › ${c.name}`);
  } catch (e) {
    failed += 1;
    console.log(`FAIL simplify › ${c.name}\n  ${e instanceof Error ? e.message : String(e)}`);
  }
}
console.log(`simplify: ${cases.length - failed}/${cases.length} passed`);
const proc = (globalThis as { process?: { exitCode?: number } }).process;
if (failed && proc) proc.exitCode = 1;
