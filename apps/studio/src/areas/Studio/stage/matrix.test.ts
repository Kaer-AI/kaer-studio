/**
 * Tests for stage/matrix.ts (the app has no test runner). Run with:
 *
 *   npx esbuild src/areas/Studio/stage/matrix.test.ts --bundle --platform=node --format=esm --log-level=error | node --input-type=module
 */
import { about, apply, asBox, asMat, boxFrom, composeNode, decomposeNode, IDENTITY, intersects, invert, mul, nearestTurn, normDeg, rotate, round, scale, translate, unionBoxes, type Mat, type NodeTransform } from "./matrix";

const cases: { name: string; fn: () => void }[] = [];
const test = (name: string, fn: () => void) => cases.push({ name, fn });
function ok(cond: unknown, msg: string): void {
  if (!cond) throw new Error(msg);
}
const near = (a: number, b: number, eps = 1e-6) => Math.abs(a - b) <= eps;
const sameMat = (m: Mat, n: Mat) => m.every((v, i) => near(v, n[i]));

test("rotate is clockwise in y-down space", () => {
  const p = apply(rotate(90), { x: 1, y: 0 });
  ok(near(p.x, 0) && near(p.y, 1), `rotate(90)·(1,0) = ${JSON.stringify(p)}`);
});

test("mul applies the right operand first", () => {
  const p = apply(mul(translate(10, 0), scale(2)), { x: 1, y: 1 });
  ok(near(p.x, 12) && near(p.y, 2), JSON.stringify(p));
});

test("invert round-trips a point", () => {
  const m = mul(translate(3, 4), mul(rotate(33), scale(2, 3)));
  const inv = invert(m);
  ok(inv, "invertible");
  const q = apply(inv!, apply(m, { x: 5, y: -2 }));
  ok(near(q.x, 5) && near(q.y, -2), JSON.stringify(q));
  ok(sameMat(mul(m, inv!), IDENTITY), "m · m⁻¹ = I");
});

test("invert of a singular matrix is null", () => {
  ok(invert(scale(0, 1)) === null, "expected null");
});

test("compose → decompose round-trips (incl. negative scale, winding)", () => {
  const pivot = { x: 40, y: 25 };
  const list: NodeTransform[] = [
    { x: 10, y: 20, rotate: 30, scale_x: 2, scale_y: 0.5 },
    { x: -5, y: 7, rotate: -170, scale_x: -1.5, scale_y: 2 },
    { x: 0, y: 0, rotate: 0, scale_x: 1, scale_y: 1 },
    { x: 100, y: 50, rotate: 370, scale_x: 1, scale_y: -1 },
  ];
  for (const t of list) {
    const m = composeNode(t, pivot);
    const d = decomposeNode(m, pivot, t);
    ok(sameMat(composeNode(d, pivot), m), `rebuild ${JSON.stringify(t)} → ${JSON.stringify(d)}`);
    ok(near(d.rotate, t.rotate), `winding kept: ${t.rotate} vs ${d.rotate}`);
    ok(Math.sign(d.scale_x) === Math.sign(t.scale_x), `scale_x sign kept: ${t.scale_x} vs ${d.scale_x}`);
  }
});

test("decompose without a hint normalises the angle", () => {
  const d = decomposeNode(composeNode({ x: 0, y: 0, rotate: 270, scale_x: 1, scale_y: 1 }, { x: 0, y: 0 }), { x: 0, y: 0 });
  ok(near(d.rotate, -90), `got ${d.rotate}`);
});

test("rotating about the pivot keeps x / y", () => {
  const t0: NodeTransform = { x: 50, y: 60, rotate: 0, scale_x: 1, scale_y: 1 };
  const pivot = { x: 10, y: 10 };
  const local = composeNode(t0, pivot);
  const centre = apply(local, pivot);
  const d = decomposeNode(mul(about(centre, rotate(45)), local), pivot, t0);
  ok(near(d.x, 50) && near(d.y, 60) && near(d.rotate, 45) && near(d.scale_x, 1) && near(d.scale_y, 1), JSON.stringify(d));
});

test("scaling about the opposite corner moves x / y as expected", () => {
  // 100×50 rect with pivot at its centre, doubled in width about its left edge.
  const t0: NodeTransform = { x: 0, y: 0, rotate: 0, scale_x: 1, scale_y: 1 };
  const pivot = { x: 50, y: 25 };
  const next = mul(composeNode(t0, pivot), about({ x: 0, y: 0 }, scale(2, 1)));
  const d = decomposeNode(next, pivot, t0);
  ok(near(d.scale_x, 2) && near(d.scale_y, 1), JSON.stringify(d));
  const right = apply(composeNode(d, pivot), { x: 100, y: 0 });
  ok(near(right.x, 200) && near(right.y, 0), `right edge at ${JSON.stringify(right)}`);
  const left = apply(composeNode(d, pivot), { x: 0, y: 0 });
  ok(near(left.x, 0) && near(left.y, 0), `left edge at ${JSON.stringify(left)}`);
});

test("normDeg / nearestTurn", () => {
  ok(normDeg(180) === 180 && normDeg(-180) === 180 && normDeg(540) === 180 && near(normDeg(-190), 170), "normDeg range (-180, 180]");
  ok(nearestTurn(10, 725) === 730 && nearestTurn(-170, 175) === 190, "nearestTurn");
});

test("boxes: boxFrom, unionBoxes, intersects", () => {
  const a = boxFrom({ x: 10, y: 10 }, { x: 0, y: 0 });
  ok(a.x === 0 && a.y === 0 && a.w === 10 && a.h === 10, JSON.stringify(a));
  const u = unionBoxes([a, { x: 20, y: -5, w: 5, h: 5 }]);
  ok(u && u.x === 0 && u.y === -5 && u.w === 25 && u.h === 15, JSON.stringify(u));
  ok(intersects(a, { x: 10, y: 10, w: 1, h: 1 }), "touching counts");
  ok(!intersects(a, { x: 11, y: 0, w: 1, h: 1 }), "apart");
  ok(unionBoxes([]) === null, "empty union");
});

test("asMat / asBox parse tolerantly", () => {
  ok(asMat([1, 0, 0, 1, "2", 3])?.[4] === 2, "numeric strings accepted");
  ok(asMat([1, 0, 0, 1]) === null && asMat("x") === null && asMat([1, 0, 0, 1, NaN, 0]) === null, "bad matrices rejected");
  const b = asBox([1, 2, 3, 4]);
  ok(b && b.x === 1 && b.h === 4, JSON.stringify(b));
  ok(asBox({ x: 1 }) === null && asBox([1, 2, 3]) === null, "bad boxes rejected");
});

test("round normalises -0", () => {
  ok(Object.is(round(-0.001), 0) && round(1.236) === 1.24 && round(1.2346, 3) === 1.235, "round");
});

let failed = 0;
for (const c of cases) {
  try {
    c.fn();
    console.log(`ok   matrix › ${c.name}`);
  } catch (e) {
    failed += 1;
    console.log(`FAIL matrix › ${c.name}\n  ${e instanceof Error ? e.message : String(e)}`);
  }
}
console.log(`matrix: ${cases.length - failed}/${cases.length} passed`);
const proc = (globalThis as { process?: { exitCode?: number } }).process;
if (failed && proc) proc.exitCode = 1;
